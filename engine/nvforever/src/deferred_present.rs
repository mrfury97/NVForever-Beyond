//! The window's image off the render thread (Neon plan item 5): the window draws into a
//! [`DeferredSwapchain`] stand-in, and a thread of its own takes the window's image, copies
//! the stand-in into it and presents it. The render thread no longer waits for the image in
//! `prepare_windows`; the wait moves to the presenter, which overlaps the next frame's
//! recording. The image is not touched: the copy is bit for bit (same size and format, no
//! sampling, `COPY_DST` on the surface where the device offers it), so the window shows the
//! pixels the render target holds.
//!
//! The settings row Deferred present (Display › Frame Generation and Latency) switches it,
//! off by default [design: the owner, 2026-12-06: an experimental row, so the frame of input
//! delay is the player's choice]; the render app reads the row every frame, so it switches
//! live. The test aid `NVF_TEST_DEFERRED_PRESENT=1`/`=0` wins over the row, so A/B runs differ
//! only in it.
//!
//! One window, one frame in flight. Off while frame generation owns the window's present
//! (its presenter copies generated frames into the same stand-ins) and while latency
//! reduction (Reflex/anti-lag) is on: its markers describe the render thread's own present,
//! which this path does not make. Screenshots still read the render target, so they capture
//! the frame itself.
//!
//! The present mode does not turn it off: the one measurement so far
//! (docs/spec-notes/deferred-present.md §3) was taken with `AutoNoVsync` and showed a gain,
//! so a bypass without vsync waits for an A/B under both kinds of mode (#6865). [`decide`]
//! holds the order: latency reduction, then the aid, then the row; the log names the path
//! and the primary window's present mode, for that A/B.

use bevy::prelude::*;
use bevy::render::render_resource::Texture;
use bevy::render::renderer::{render_system, RenderDevice, RenderQueue};
use bevy::render::view::{prepare_windows, DeferredSwapchain, SharedSurface, SurfaceData};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::window::PrimaryWindow;
use std::sync::mpsc;

/// The settings row `deferred-present` (`settings.rs`): the render app's extraction reads it
/// every frame, so the row switches the presenter live. Off at the start (the owner's
/// 2026-12-06 decision: an experimental row, so the frame of input delay is the player's
/// choice), which `bool`'s own default gives.
#[derive(Resource, Default)]
pub struct DeferredPresent {
    pub on: bool,
}

/// What the render app should do this frame, less the modes that own the window's present.
#[derive(Resource, Default)]
struct Wanted {
    on: bool,
    /// Frame generation owns the window's present (its presenter, or DLSS-G's swapchain).
    frame_gen: bool,
    /// `NVF_TEST_DEFERRED_PRESENT=1`/`=0`: wins over the row ([`DeferredPresent`]).
    forced: Option<bool>,
    /// The last [`Path`] logged, so the log names the path at start-up and on each change.
    logged: Option<Path>,
}

/// Which way the window's image goes this frame, and why ([`decide`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Path {
    /// Latency reduction is on: its markers need the render thread's own present.
    OffLatency,
    /// `NVF_TEST_DEFERRED_PRESENT=0`.
    OffForced,
    /// The settings row is off (the default).
    OffRow,
    /// `NVF_TEST_DEFERRED_PRESENT=1`, whatever the row and the present mode say.
    OnForced,
    /// The row is on.
    OnRow,
}

impl Path {
    fn on(self) -> bool {
        matches!(self, Path::OnForced | Path::OnRow)
    }

    fn reason(self) -> &'static str {
        match self {
            Path::OffLatency => "off: latency reduction is on",
            Path::OffForced => "off: NVF_TEST_DEFERRED_PRESENT=0",
            Path::OffRow => "off: the settings row is off",
            Path::OnForced => "on: NVF_TEST_DEFERRED_PRESENT=1",
            Path::OnRow => "on: the settings row is on",
        }
    }
}

/// The path this frame takes, frame generation aside (`manage` guards that). Latency reduction
/// wins over everything, then the test aid, then the row [design: #6865].
fn decide(row_on: bool, forced: Option<bool>, latency_on: bool) -> Path {
    if latency_on {
        return Path::OffLatency;
    }
    match forced {
        Some(true) => Path::OnForced,
        Some(false) => Path::OffForced,
        None if !row_on => Path::OffRow,
        None => Path::OnRow,
    }
}

/// A presenter thread that stopped or could not start: no more threads this run, as
/// `frame_gen`'s presenters give the window back once one fails.
#[derive(Resource, Default)]
struct Failed(bool);

/// One drawn frame's stand-in, handed to the presenter thread.
struct Frame {
    texture: Texture,
}

/// The presenter thread of the window it was started for.
#[derive(Resource)]
struct Presenter {
    window: Entity,
    jobs: Option<mpsc::SyncSender<Frame>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Presenter {
    /// Close the channel and wait for the thread: it presents what it holds, then ends.
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn install(app: &mut App) {
    app.init_resource::<DeferredPresent>();
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    let forced = match std::env::var("NVF_TEST_DEFERRED_PRESENT").as_deref() {
        Ok("1") => Some(true),
        Ok("0") => Some(false),
        _ => None,
    };
    render
        .insert_resource(Wanted { on: false, frame_gen: false, forced, logged: None })
        .init_resource::<Failed>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(Render, manage.in_set(RenderSystems::PrepareViews).before(prepare_windows))
        .add_systems(Render, hand_over.in_set(RenderSystems::Render).after(render_system));
}

/// The rows, less the modes that cannot have this path ([`decide`]): latency reduction's
/// markers describe the render thread's own present, and frame generation has its own
/// presenter or swapchain. The primary window's present mode is read for the log only.
fn extract(
    row: Extract<Option<Res<DeferredPresent>>>,
    latency: Extract<Option<Res<crate::anti_lag::LatencyReduction>>>,
    frame_gen: Extract<Option<Res<crate::frame_gen::FrameGeneration>>>,
    primary: Extract<Query<&Window, With<PrimaryWindow>>>,
    mut wanted: ResMut<Wanted>,
) {
    let row_on = row.as_ref().is_some_and(|row| row.on);
    let latency_on = latency.as_ref().is_some_and(|latency| latency.active());
    let present = primary.iter().next().map(|window| window.present_mode);
    wanted.frame_gen = frame_gen.as_ref().is_some_and(|frame_gen| frame_gen.kind != crate::frame_gen::FrameGenKind::Off);
    let path = decide(row_on, wanted.forced, latency_on);
    wanted.on = path.on();
    if wanted.logged != Some(path) {
        let mode = present.map_or_else(|| "no window".to_owned(), |mode| format!("{mode:?}"));
        bevy::log::info!("deferred present: {} (present mode {mode})", path.reason());
        wanted.logged = Some(path);
    }
}

/// Start, keep or stop the presenter so the window follows [`Wanted`] and frame generation.
#[allow(clippy::too_many_arguments)]
fn manage(
    mut commands: Commands,
    wanted: Res<Wanted>,
    failed: Res<Failed>,
    presenter: Option<Res<Presenter>>,
    // Every window with a surface: what the presenter can be started for.
    windows: Query<(Entity, &SurfaceData, Has<DeferredSwapchain>)>,
    // Every window, surface or not: whether the presenter's own window is still there.
    all_windows: Query<(Option<&SurfaceData>, Has<DeferredSwapchain>)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    // Frame generation has its own presenter, or DLSS-G its own swapchain, on this window.
    let frame_gen_on = wanted.frame_gen;
    let want = wanted.on && !frame_gen_on;
    if let Some(presenter) = &presenter {
        let window = presenter.window;
        let state = all_windows.get(window).ok();
        let surface = state.and_then(|(surface, _)| surface);
        if !want || surface.is_none() {
            commands.remove_resource::<Presenter>();
            // Frame generation inserts its own stand-in ring; that one stays.
            if !frame_gen_on && state.is_some() {
                commands.entity(window).remove::<DeferredSwapchain>();
            }
            let why = if frame_gen_on {
                "frame generation took the window"
            } else if state.is_none() {
                "the window closed"
            } else {
                "the row, the test aid or latency reduction"
            };
            bevy::log::info!("deferred present: off ({why}); the window is presented as before");
            return;
        }
        if !state.is_some_and(|(_, deferred)| deferred) {
            commands.entity(window).insert(DeferredSwapchain::default());
        }
        return;
    }
    if !want || failed.0 {
        return;
    }
    let Some((entity, surface, deferred)) = windows.iter().next() else { return };
    if deferred {
        return;
    }
    // A rendezvous: the render thread waits only until the presenter has taken the frame
    // (before it acquires), so at most one frame is in flight beyond the one drawn.
    let (jobs, received) = mpsc::sync_channel(0);
    let shared = surface.shared();
    let device = device.wgpu_device().clone();
    let queue = (**queue).clone();
    match std::thread::Builder::new()
        .name("nvf-deferred-present".into())
        .spawn(move || run(&received, &shared, &device, &queue))
    {
        Ok(thread) => {
            commands.insert_resource(Presenter { window: entity, jobs: Some(jobs), thread: Some(thread) });
            commands.entity(entity).insert(DeferredSwapchain::default());
            bevy::log::info!("deferred present: on (the window's image is taken off the render thread)");
        }
        Err(e) => {
            bevy::log::warn!("deferred present: the presenter thread could not start ({e}); keeping Bevy's path");
            commands.insert_resource(Failed(true));
        }
    }
}

/// After the frame is recorded and submitted: hand its stand-in to the presenter.
fn hand_over(mut commands: Commands, windows: Query<(Entity, &DeferredSwapchain)>, presenter: Option<Res<Presenter>>) {
    let Some(presenter) = presenter else { return };
    let Some(jobs) = &presenter.jobs else { return };
    for (entity, deferred) in &windows {
        if entity != presenter.window {
            continue;
        }
        let Some((texture, _view)) = deferred.take_stand_in() else { continue };
        if jobs.send(Frame { texture: texture.clone() }).is_err() {
            // The presenter ended: give the window back to Bevy's path rather than leave it
            // drawing into a stand-in nobody presents.
            commands.insert_resource(Failed(true));
            commands.remove_resource::<Presenter>();
            commands.entity(entity).remove::<DeferredSwapchain>();
        }
    }
}

fn run(received: &mpsc::Receiver<Frame>, surface: &SharedSurface, device: &wgpu::Device, queue: &wgpu::Queue) {
    let mut blit = crate::frame_gen::Blit::default();
    while let Ok(frame) = received.recv() {
        let guard = surface.lock();
        let (format, view_format) = guard.formats();
        let Some(image) = guard.acquire() else { continue };
        // A frame from before a resize or a format change is not shown (the window keeps its
        // last image); the next frame, prepared for the new surface, is.
        if frame.texture.format() != format || frame.texture.size() != image.texture.size() {
            continue;
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("deferred_present_copy") });
        if image.texture.usage().contains(wgpu::TextureUsages::COPY_DST) {
            // Bit for bit: same format and size, no sampling, no colour conversion, alpha kept.
            encoder.copy_texture_to_texture(frame.texture.as_image_copy(), image.texture.as_image_copy(), frame.texture.size());
        } else {
            // A surface that does not offer COPY_DST: the nearest 1:1 blit (same format).
            let target = image.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(view_format), ..default() });
            let source = frame.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(view_format), ..default() });
            // The stand-in holds the window's own values (Bevy drew into it through the window's
            // view format), so this is a plain copy, not the main texture's HDR conversion.
            blit.draw(device, &mut encoder, &source, &target, view_format, None, "deferred_present_blit");
        }
        queue.submit([encoder.finish()]);
        guard.present(queue, image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_turns_it_on() {
        assert_eq!(decide(true, None, false), Path::OnRow);
        assert!(decide(true, None, false).on());
        assert_eq!(decide(false, None, false), Path::OffRow);
        assert!(!decide(false, None, false).on());
    }

    #[test]
    fn the_test_aid_wins_over_the_row() {
        for row in [false, true] {
            assert_eq!(decide(row, Some(true), false), Path::OnForced, "row {row}");
            assert_eq!(decide(row, Some(false), false), Path::OffForced, "row {row}");
        }
    }

    #[test]
    fn latency_reduction_wins_over_everything() {
        for row in [false, true] {
            for forced in [None, Some(true), Some(false)] {
                let path = decide(row, forced, true);
                assert_eq!(path, Path::OffLatency, "row {row} forced {forced:?}");
                assert!(!path.on());
            }
        }
    }
}
