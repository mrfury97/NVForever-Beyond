//! The render world's side of the entry (docs/design/rtgi-entry.md "The device"): stage one's
//! answer, once a device, with its handles for the entry's thread; the kernels, made once on a
//! thread of their own; and the word back, from an issued draw of a pipeline that reads the volume
//! with the solved request's texture (bevy_pbr's `NvfRtgiDrawn`): its first draw, and the steady
//! stretch of frames drawn with it after that, up to lost.rs `SHOWN_SECS` (#8069).

use super::super::admit::{stage_one, FORMAT, LIVE_USAGE};
use super::live::{LiveCounts, Owned, RoomShown};
use super::lost::{Present, Run};
use super::super::gpu::{reads, RtgiGpu};
use super::super::plan::Key;
use super::super::{driver_rule, hook_state, DriverRule, HookState, Place, KNOWN_CRASH_WHY};
use super::visit::SOLVED;
use bevy::pbr::{MeshPipelineViewLayouts, NvfRtgiDrawWatch};
use bevy::prelude::*;
use bevy::render::render_resource::{CachedPipelineState, CachedRenderPipelineId, PipelineCache, RENDER_DEVICE_API_GATE};
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderQueue};
use bevy::render::view::{DeferredSwapchain, ExtractedWindow, SWAPCHAIN_WAITS};
use bevy::render::RenderSystems;
use nvf_rtgi_live::{Budget, Kernel, Target};
use std::sync::{Arc, Mutex, PoisonError, RwLockReadGuard};
use std::time::{Duration, Instant};

/// The device's handles, and the kernels once made.
#[derive(Clone)]
pub(super) struct Gpu {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
}

/// What the two worlds share.
#[derive(Default)]
pub(super) struct Shared {
    /// Stage one's answer; none until asked.
    pub(super) capability: Option<Result<(), String>>,
    pub(super) gpu: Option<Gpu>,
    /// The reach and the moments kernels; none while they are made.
    pub(super) kernels: Option<Result<[Arc<Kernel>; 2], String>>,
    /// The last solved request an issued reader's draw was bound with.
    pub(super) acked: Option<(Place, u64)>,
    /// The steady stretch the held solved request was drawn in ([`heard`]), for the admitted room's
    /// lost-room guard (lost.rs `UntilShown`, #8069). Written only when the visit whose stretch is
    /// long enough changes (`Run::finished`): what the main world reads of it.
    pub(super) run: Run,
    /// The visit whose light the render world ended, and why (plan.rs `Why`).
    pub(super) ended: Option<(Place, String)>,
    /// The visit whose admitted line the main world has said (entry.rs `conclude`), for the RT
    /// effects' contact count, which waits for it ([`Link::admitted`]).
    pub(super) admitted: Option<Place>,
    /// Test aid: stage one says no.
    pub(super) refuse: bool,
    /// The kernels' thread was started.
    kernels_asked: bool,
    /// Live updates are asked for (entry/live.rs); the device's answer to them, apart from stage
    /// one's: a refusal takes the live updates away alone; and their kernel, made after the other two.
    pub(super) live_wanted: bool,
    pub(super) live: Option<Result<(), String>>,
    pub(super) texture_kernel: Option<Result<Arc<Kernel>, String>>,
    /// Rooms the entry's thread kept for live updates, for the render world alone to take.
    pub(super) kept: Vec<Owned>,
    /// The entry's ceiling, which live updates draw on too.
    pub(super) budget: Budget,
    pub(super) counts: LiveCounts,
    /// The round on in the render world after its first batch, while it is unfinished (for the
    /// travel aid), and since when no live batch was recorded (since the first room's points were
    /// made, before any).
    pub(super) round_on: Option<(Place, u64)>,
    pub(super) quiet_since: Option<Instant>,
    /// The visit whose transient lane (8L, live.rs) the render world refused: the main world
    /// leaves the Pip-Boy light out of its light from then on.
    pub(super) lane_refused: Option<Place>,
    /// 8L's full lane: the visit whose far sweep is unfinished after a ring is whole (for the turn
    /// aid), its far points left, its cursor and its points.
    pub(super) sweep_open: Option<(Place, usize, usize, usize)>,
    /// The live room for the debug line (entry.rs `debug_line`), written by the render world a few
    /// times a second; none without one.
    pub(super) shown: Option<RoomShown>,
}

impl Shared {
    /// A failure to make the kernels, latched as the device's answer: from then on no visit warms
    /// or takes its room (visit.rs), where it would otherwise capture and prepare it and only then
    /// fail at [`Link::wait_for_kernels`] (#7337). The reason the first time, for the one line and
    /// the settings page; none before the kernels' answer, when they were made, or once latched.
    pub(super) fn latch_kernels(&mut self) -> Option<String> {
        let Some(Err(why)) = &self.kernels else { return None };
        if matches!(self.capability, Some(Err(_))) {
            return None;
        }
        let why = format!("the kernels: {why}");
        (self.capability, self.gpu) = (Some(Err(why.clone())), None);
        Some(why)
    }
}

#[derive(Resource, Clone, Default)]
pub(crate) struct Link(pub(super) Arc<Mutex<Shared>>);

impl Link {
    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The visit whose admitted line the main world has said, read in the render world
    /// (rt_shadows/render.rs `may_count`).
    pub(crate) fn admitted(&self) -> Option<Place> {
        self.lock().admitted
    }

    /// The handles and the kernels for the entry's thread, waited for there (never in a frame) up to
    /// the deadline.
    pub(super) fn wait_for_kernels(&self, deadline: Instant, cancel: &(dyn Fn() -> bool + Sync)) -> Result<(Gpu, [Arc<Kernel>; 2]), String> {
        loop {
            {
                let s = self.lock();
                match (&s.gpu, &s.kernels) {
                    (Some(gpu), Some(Ok(k))) => return Ok((gpu.clone(), k.clone())),
                    (_, Some(Err(why))) => return Err(format!("the kernels: {why}")),
                    _ => {}
                }
            }
            if cancel() || Instant::now() >= deadline {
                return Err("the kernels were not made in time".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The read side of the gate that pipeline creation and the poll thread hold (gpu_poll.rs), around
/// each driver call of the entry's thread.
pub(super) fn gate() -> RwLockReadGuard<'static, ()> {
    RENDER_DEVICE_API_GATE.read().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn add(render_app: &mut bevy::app::SubApp, link: Link) {
    render_app
        .insert_resource(link)
        .init_resource::<NvfRtgiDrawWatch>()
        .init_resource::<Heard>()
        .add_systems(bevy::render::Render, (watch.in_set(RenderSystems::Prepare), (answer, heard).in_set(RenderSystems::Cleanup)));
}

/// The device's handles, as stage one needs them.
#[derive(bevy::ecs::system::SystemParam)]
struct Device<'w> {
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    adapter: Option<Res<'w, RenderAdapter>>,
    layouts: Option<Res<'w, MeshPipelineViewLayouts>>,
    /// Its driver cache, kept on disk (pipeline_disk_cache.rs), for the kernels too.
    pipelines: Option<Res<'w, PipelineCache>>,
}

/// Once a frame: stage one, once the lighting hook is known (a hook that failed refuses it); and
/// what 5b's extraction ended.
fn answer(link: Res<Link>, gpu: Device, state: Option<Res<RtgiGpu>>, mut told: Local<Option<(Place, u64)>>) {
    let mut s = link.lock();
    // [observed 2026-11-26, smoke, three games loading at once] Made cold the kernels took 2.6 s,
    // and a first visit ran out of its limit waiting for them: they are made as soon as the device
    // has ray queries, before the rest of stage one (the hook) can be asked.
    if !s.kernels_asked && !s.refuse {
        if let (Some(device), Some(adapter)) = (gpu.device.as_deref().filter(|d| nvf_rtgi_live::supported(d.wgpu_device()).is_ok()), gpu.adapter.as_deref()) {
            s.kernels_asked = true;
            // [design, #8069] Not on an adapter the known-crash rule refuses (admit.rs
            // `driver_rule`; stage one below says the refusal): nothing of the bounce light's is
            // made there. Asked only of a device with ray queries, as the filter above.
            if driver_rule(&adapter.get_info()) != DriverRule::KnownCrash {
                if s.live_wanted {
                    let live = live_writes(adapter.get_texture_format_features(FORMAT), &device.limits());
                    match &live {
                        Ok(()) => info!("rtgi live: the device: admitted (stores to {FORMAT:?}, a storage texture in a stage)"),
                        Err(why) => info!("rtgi live: the device: refused, {why}; the entry light alone, no live updates"),
                    }
                    s.live = Some(live);
                }
                let cache = gpu.pipelines.as_deref().and_then(PipelineCache::wgpu_pipeline_cache).cloned();
                if let Err(e) = make_kernels(link.clone(), device.wgpu_device().clone(), cache) {
                    s.kernels = Some(Err(e));
                }
            }
        }
    }
    if s.capability.is_none() && hook_state() != HookState::Pending {
        if let (Some(device), Some(queue), Some(adapter), Some(layouts)) = (&gpu.device, &gpu.queue, &gpu.adapter, &gpu.layouts) {
            // The known-crash rule (#8069) after the ray queries, which the device's features answer
            // with nothing made: a device without them is refused by stage one as before, and the
            // page says no ray tracing there.
            let rule = driver_rule(&adapter.get_info());
            let rays = crate::rt_settings::has_ray_queries(device.wgpu_device());
            let known_crash = !s.refuse && hook_state() != HookState::Failed && rays && rule == DriverRule::KnownCrash;
            let answer = if s.refuse {
                Err("test aid NVF_PLAY_DEBUG_RTGI_ENTRY_UNSUPPORTED".to_string())
            } else if hook_state() == HookState::Failed {
                Err("the lighting hook is not installed".to_string())
            } else if known_crash {
                Err(KNOWN_CRASH_WHY.to_string())
            } else {
                stage_one(device, adapter, layouts)
            };
            // The rule's adapter admitted anyway: by the developer aid or the player's key, each
            // its own line (admit.rs `DriverRule::admitted_anyway`).
            if let Some(line) = rule.admitted_anyway().filter(|_| answer.is_ok()) {
                info!("rtgi entry: the device: {line}");
            }
            // For the settings page (rt_settings.rs): the device's answer (a test aid's refusal as
            // a short one, the known-crash rule's as its own); a hook that failed is none.
            if s.refuse || hook_state() != HookState::Failed {
                let rays = s.refuse || rays;
                let page = if known_crash { crate::rt_settings::Answer::KnownCrash } else { crate::rt_settings::Answer::of_result(&answer, rays) };
                crate::rt_settings::heard(crate::rt_settings::Feature::Bounce, page);
            }
            match &answer {
                Ok(()) => {
                    info!("rtgi entry: the device: admitted (ray queries, the kernels' limits, the lighting hook, the fullest view's layout and the format)");
                    s.gpu = Some(Gpu { device: device.wgpu_device().clone(), queue: wgpu::Queue::clone(queue) });
                }
                Err(why) => info!("rtgi entry: the device: refused, {why}; stock light in every interior, nothing taken"),
            }
            s.capability = Some(answer);
        }
    }
    // The kernels' answer comes on their own thread, before or after stage one's: a failure is the
    // device's refusal, said once ([`Shared::latch_kernels`]). Made only where the device has ray
    // queries, so the page says the short kind.
    if let Some(why) = s.latch_kernels() {
        info!("rtgi entry: the device: refused, {why}; stock light in every interior, nothing taken");
        if hook_state() != HookState::Failed {
            crate::rt_settings::heard(crate::rt_settings::Feature::Bounce, crate::rt_settings::Answer::Short);
        }
    }
    let Some(state) = state else { return };
    s.ended = state.ended.map(|(place, why)| (place, format!("{why:?}")));
    // The visit whose solved request the render world holds, said once: what the smoke keys by visit.
    let held = state.held.as_ref().and_then(|h| word(Some(h.key), true));
    if let Some((place, _)) = held.filter(|h| Some(*h) != *told) {
        info!("rtgi entry: {:08X} visit {}: its volume bound in the render world", place.cell, place.travels);
    }
    *told = held;
}

/// The word: the solved request of `held`, whose texture a watched reader's issued draw was bound
/// with (bevy_pbr's `NvfRtgiDrawn`, the last command of its `DrawMaterial`).
pub(super) fn word(held: Option<Key>, drawn_with_it: bool) -> Option<(Place, u64)> {
    let key = held.filter(|k| k.solved && k.revision == SOLVED)?;
    drawn_with_it.then_some((key.place, key.revision))
}

/// The render world's own copy of what [`heard`] last told the main world, and of the reader set
/// [`watch`] last built [design, #8069]: read every frame without the link's lock, which is taken
/// only in a frame whose word changes or whose stretch becomes long enough (or another visit's).
/// [`heard`] is the only writer of [`Shared::acked`] and [`Shared::run`].
#[derive(Resource, Default)]
struct Heard {
    acked: Option<(Place, u64)>,
    run: Run,
    /// The presents and the takes that gave no image so far (bevy_render `SWAPCHAIN_WAITS`), at
    /// the last frame: what a presenter thread did since is told apart from them.
    presents: u64,
    misses: u64,
    /// The pipeline cache's size, and whether some of its pipelines were waiting, when the reader
    /// set was last built; none while nothing is watched.
    built: Option<(usize, bool)>,
}

/// Whether the held solved request's draws are watched: until its first draw is said, and then
/// while its steady stretch is followed, up to lost.rs `SHOWN_SECS` (#8069). `held`, its word as
/// [`word`] gives it with a draw (none: no solved request held).
pub(super) fn watched(held: Option<(Place, u64)>, acked: Option<(Place, u64)>, run: Run) -> bool {
    held.is_some_and(|w| acked != Some(w) || !run.shown(w.0))
}

/// Whether the reader set built at `built` (the cache's size and whether some pipelines were
/// waiting) is still the cache's at `now`: the same size, and no pipeline waiting then or now (a
/// pipeline that became ready since was waiting when the set was built).
pub(super) fn readers_current(built: Option<(usize, bool)>, now: (usize, bool)) -> bool {
    built.is_some_and(|(size, waited)| size == now.0 && !waited && !now.1)
}

/// Before the frame is drawn: the pipelines to watch, those ready that read the volume, while the
/// held solved request is [`watched`]; none otherwise, and nothing is watched. Built again only
/// when the pipeline cache may have changed ([`readers_current`]). No lock of the link.
fn watch(state: Option<Res<RtgiGpu>>, cache: Res<PipelineCache>, mut watch: ResMut<NvfRtgiDrawWatch>, mut mine: ResMut<Heard>) {
    let held = state.as_deref().and_then(|s| s.held.as_ref()).and_then(|h| word(Some(h.key), true));
    if !watched(held, mine.acked, mine.run) {
        if !watch.readers.is_empty() {
            watch.readers.clear();
        }
        mine.built = None;
        return;
    }
    let now = (cache.pipelines().count(), cache.waiting_pipelines().next().is_some());
    if readers_current(mine.built, now) {
        return;
    }
    mine.built = Some(now);
    let ready = cache.pipelines().enumerate().filter(|(_, p)| matches!(p.state, CachedPipelineState::Ok(_)) && reads(&p.descriptor));
    watch.readers = ready.map(|(i, _)| CachedRenderPipelineId::new(i)).collect();
}

/// After the frame was drawn: the word, where a watched reader's issued draw was bound with the
/// held texture. A frame that drew none (no view, every reader's draw skipped) says nothing. The
/// steady stretch of frames drawn with it and handed to the surface ([`Shared::run`], lost.rs `Run`,
/// with the time read here): on a
/// window whose images a presenter thread takes (`DeferredSwapchain`: deferred present, frame
/// generation) the frame is drawn into a stand-in whatever the surface does, so what that thread
/// presented and failed to take since the last frame is read too ([`Present`]). The link is locked
/// only in a frame whose word changed or whose stretch became long enough.
fn heard(link: Res<Link>, state: Option<Res<RtgiGpu>>, watch: Res<NvfRtgiDrawWatch>, deferred: Query<(), (With<ExtractedWindow>, With<DeferredSwapchain>)>, mut mine: ResMut<Heard>) {
    let drawn = watch.drawn.lock().unwrap_or_else(PoisonError::into_inner).take();
    let held = state.as_deref().and_then(|s| s.held.as_ref());
    let said = held.and_then(|h| word(Some(h.key), drawn == Some(h.texture().id())));
    let (presents, misses) = (SWAPCHAIN_WAITS.totals().1, SWAPCHAIN_WAITS.misses());
    let present = if deferred.is_empty() {
        Present::Own
    } else {
        Present::Deferred { presented: presents.saturating_sub(mine.presents), missed: misses.saturating_sub(mine.misses) }
    };
    (mine.presents, mine.misses) = (presents, misses);
    let run = mine.run.after(said.map(|(place, _)| place), present, Instant::now());
    let acked = said.filter(|w| mine.acked != Some(*w));
    let finished = run.finished() != mine.run.finished();
    mine.run = run;
    if !finished && acked.is_none() {
        return;
    }
    let mut s = link.lock();
    s.run = run;
    if let Some(w) = acked {
        (mine.acked, s.acked) = (Some(w), Some(w));
    }
}

/// Whether live updates can write the volume's texture: the format's features as the adapter has
/// them and the device's limits (`nvf_rtgi_live::live_writes`), and the usages the texture is made
/// with ([`LIVE_USAGE`]).
pub(super) fn live_writes(features: wgpu::TextureFormatFeatures, limits: &wgpu::Limits) -> Result<(), String> {
    nvf_rtgi_live::live_writes(features, limits)?;
    if !features.allowed_usages.contains(LIVE_USAGE) {
        return Err(format!("{FORMAT:?} is not allowed {LIVE_USAGE:?}"));
    }
    Ok(())
}

/// Whether the live updates' kernel is made after the entry's two (`made`: they were): where live
/// updates were admitted, and not where the device's answer is already a refusal (#8342: nothing
/// would use it, and its build takes seconds on a thread under the gate).
pub(super) fn spawns_live(made: bool, live: Option<&Result<(), String>>, capability: Option<&Result<(), String>>) -> bool {
    made && matches!(live, Some(Ok(()))) && !matches!(capability, Some(Err(_)))
}

/// The two kernels, each on a thread of its own at once, under the gate as Bevy's pipelines are
/// made; in no list of pipelines (`nvf_rtgi_live::Kernel`) but through the renderer's driver cache
/// where it has one (`cache`, kept on disk by pipeline_disk_cache.rs), so that a start after the
/// first finds them there; then, where live updates were admitted, theirs on another thread, so
/// that an entry never waits for it ([observed 2026-11-26] a cold build of a kernel took 1.2-2.6
/// s; [observed 2026-11-28] 1.4-2.2 s for the two on every start, the driver's own cache not
/// answering). Made at once, the two take about the longer one's time, not both. An error where
/// no thread is to be had.
fn make_kernels(link: Link, device: wgpu::Device, cache: Option<wgpu::PipelineCache>) -> Result<(), String> {
    std::thread::Builder::new().name("rtgi entry kernels".into()).spawn(move || {
        let start = Instant::now();
        let made = |target: Target| {
            let _gate = gate();
            Kernel::cached(&device, target, cache.as_ref()).map(Arc::new)
        };
        let kernels = std::thread::scope(|s| {
            let moments = std::thread::Builder::new().name("rtgi entry kernel".into()).spawn_scoped(s, || made(Target::Moments));
            let reach = made(Target::Reach);
            let moments = match moments {
                Ok(handle) => handle.join().unwrap_or_else(|_| Err("the moments kernel's thread panicked".into())),
                // No second thread: made here after the first.
                Err(_) => made(Target::Moments),
            };
            Ok::<_, String>([reach?, moments?])
        });
        info!("rtgi entry: the kernels: {:.1} ms on a thread of their own ({})", start.elapsed().as_secs_f64() * 1e3, kernels.as_ref().map_or_else(String::as_str, |_| "made"));
        if kernels.is_ok() {
            crate::pipeline_disk_cache::outside_pipelines_made();
        }
        let live = {
            let s = link.lock();
            spawns_live(kernels.is_ok(), s.live.as_ref(), s.capability.as_ref())
        };
        link.lock().kernels = Some(kernels);
        if live {
            let theirs = link.clone();
            let made = std::thread::Builder::new().name("rtgi live kernel".into()).spawn(move || {
                let start = Instant::now();
                let kernel = {
                    let _gate = gate();
                    Kernel::cached(&device, Target::Texture, cache.as_ref()).map(Arc::new)
                };
                info!("rtgi live: the kernel: {:.1} ms on a thread of its own ({})", start.elapsed().as_secs_f64() * 1e3, kernel.as_ref().map_or_else(String::as_str, |_| "made"));
                if kernel.is_ok() {
                    crate::pipeline_disk_cache::outside_pipelines_made();
                }
                theirs.lock().texture_kernel = Some(kernel);
            });
            if let Err(e) = made {
                link.lock().texture_kernel = Some(Err(format!("no thread: {e}")));
            }
        }
    })
    .map(|_| ())
    .map_err(|e| format!("no thread: {e}"))
}
