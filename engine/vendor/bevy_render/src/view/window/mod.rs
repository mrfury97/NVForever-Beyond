use crate::renderer::wgpu_wrapper;
use crate::sync_world::{MainEntity, RenderEntity, SyncToRenderWorld};
use crate::{camera::extract_cameras, renderer::RenderQueue};
use crate::{
    render_resource::{SurfaceTexture, TextureView},
    renderer::{RenderAdapter, RenderDevice, RenderInstance},
    Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
};
use bevy_app::{App, Plugin};
use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use bevy_log::{debug, info, warn};

/// NVForever HDR output (nvforever hdr.rs): an fp16 scRGB surface is asked for. Read when the
/// window's surface is made, and again every frame: a change reconfigures the surface live.
pub static NVF_HDR_SURFACE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// NVForever HDR output: the window's surface is fp16 scRGB now.
pub static NVF_HDR_SURFACE_ACTIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// NVForever HDR output: a window's surface has been made, so `NVF_HDR_SURFACE_ACTIVE` holds.
pub static NVF_HDR_SURFACE_DECIDED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// NVForever HDR output (#6256): whether a surface offers an HDR output the game can draw, as
/// the colour spaces it offers `Rgba16Float` in. Only extended linear sRGB (scRGB) counts:
/// `SurfaceColorSpace::Auto` falls back to plain sRGB for `Rgba16Float` when scRGB is not
/// offered [documented: wgpu-core 30.0.1 `device/surface_config.rs`
/// `resolve_auto_color_space`], and plain sRGB clips values above 1.0, so an fp16 format alone
/// is no HDR. A surface that offers fp16 only in PQ (`Bt2100Pq`) or another colour space stays
/// SDR: the game has no PQ encode (docs/design/hdr-output.md "Linux").
pub fn nvf_hdr_color_space(fp16_color_spaces: wgpu::SurfaceColorSpaces) -> Option<wgpu::SurfaceColorSpace> {
    fp16_color_spaces
        .contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR)
        .then_some(wgpu::SurfaceColorSpace::ExtendedSrgbLinear)
}

/// NVForever HDR output (#6256): the colour space a surface of `format` is configured with:
/// scRGB, asked for by name, for the fp16 HDR surface; `Auto` (sRGB) for the SDR formats.
/// Both are tested in nvforever `hdr.rs` (this crate is not a workspace member).
pub fn nvf_color_space(format: TextureFormat) -> wgpu::SurfaceColorSpace {
    if format == TextureFormat::Rgba16Float {
        wgpu::SurfaceColorSpace::ExtendedSrgbLinear
    } else {
        wgpu::SurfaceColorSpace::Auto
    }
}

/// NVForever HDR output (#9326): the window may be on another screen now, so what its surface
/// offers is read again on the next frame, and the surface configured again if its format has to
/// change (nvforever hdr.rs sets it; [`extract_windows`] takes it).
pub static NVF_SURFACE_RECHECK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// NVForever HDR output (#9326), test aid: the surface counts as offering no fp16 from now on,
/// as with `NVF_PLAY_TEST_SDR_SURFACE=1`, but switched during the run (nvforever hdr.rs).
pub static NVF_TEST_SDR_SURFACE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// NVForever HDR output (#9326): the formats a window's surface is given ([`nvf_surface_formats`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvfSurfaceFormats {
    /// The format the surface is configured with: fp16 (scRGB), or `sdr`.
    pub format: TextureFormat,
    /// The SDR format, kept while HDR is on.
    pub sdr: TextureFormat,
    /// The surface offers an HDR output the game can draw ([`nvf_hdr_color_space`]).
    pub fp16: bool,
}

/// NVForever HDR output (#9326): the formats for a surface that offers `offered`, and
/// `Rgba16Float` in `fp16_color_spaces`, with HDR output `asked` for or not. A surface's offer
/// is its screen's, so this is asked when the surface is made and again whenever it is
/// configured again. `sdr_now` (the SDR format in use) stays while it is offered; otherwise an
/// sRGB format, else the first offered, as upstream picks at the start. `None`: the surface
/// offers nothing (its capabilities could not be read, e.g. a lost surface).
/// Tested in nvforever `hdr.rs` (this crate is not a workspace member).
pub fn nvf_surface_formats(
    asked: bool,
    offered: &[TextureFormat],
    fp16_color_spaces: wgpu::SurfaceColorSpaces,
    sdr_now: Option<TextureFormat>,
) -> Option<NvfSurfaceFormats> {
    let first = *offered.first()?;
    // Prefer sRGB formats for surfaces, but fall back to first available format if no sRGB formats are available.
    // Rgba8UnormSrgb and Bgra8UnormSrgb and the only sRGB formats wgpu exposes that we can use for surfaces.
    let sdr = sdr_now.filter(|f| offered.contains(f)).unwrap_or_else(|| {
        let srgb = |f: &&TextureFormat| matches!(f, TextureFormat::Rgba8UnormSrgb | TextureFormat::Bgra8UnormSrgb);
        offered.iter().find(srgb).copied().unwrap_or(first)
    });
    let fp16 = nvf_hdr_color_space(fp16_color_spaces).is_some();
    let format = if asked && fp16 { TextureFormat::Rgba16Float } else { sdr };
    Some(NvfSurfaceFormats { format, sdr, fp16 })
}

/// NVForever HDR output (#9326): `configuration` for `format`, with the colour space and the
/// sRGB view format that go with it. The view format, when it is another than `format`.
pub fn nvf_set_format(configuration: &mut SurfaceConfiguration, format: TextureFormat) -> Option<TextureFormat> {
    let view_format = (!format.is_srgb()).then(|| format.add_srgb_suffix());
    configuration.format = format;
    configuration.view_formats = view_format.into_iter().collect();
    configuration.color_space = nvf_color_space(format);
    view_format
}

/// NVForever HDR output (#6256): the colour spaces the surface offers fp16 in, from
/// `format_capabilities`, which also lists formats offered only in colour spaces `Auto` never
/// picks. Test aid `NVF_PLAY_TEST_SDR_SURFACE=1`: none, so HDR asked for stays SDR on any
/// machine (smoke `hdr-sdr-fallback`; switched during a run, [`NVF_TEST_SDR_SURFACE`]). Test
/// aid `NVF_PLAY_TEST_NO_SCRGB=1`: sRGB only (smoke `hdr-fp16-no-scrgb`).
fn nvf_fp16_spaces(caps: &wgpu::SurfaceCapabilities) -> wgpu::SurfaceColorSpaces {
    let aid = |name: &str| std::env::var(name).is_ok_and(|v| v.trim() == "1");
    if NVF_TEST_SDR_SURFACE.load(core::sync::atomic::Ordering::Relaxed) || aid("NVF_PLAY_TEST_SDR_SURFACE") {
        wgpu::SurfaceColorSpaces::empty()
    } else if aid("NVF_PLAY_TEST_NO_SCRGB") {
        wgpu::SurfaceColorSpaces::SRGB
    } else {
        caps.color_spaces(TextureFormat::Rgba16Float)
    }
}

/// NVForever HDR output: why HDR asked for stays SDR on a surface offering fp16 in `spaces`.
fn nvf_warn_no_hdr(spaces: wgpu::SurfaceColorSpaces) {
    if spaces.is_empty() {
        bevy_log::warn!("hdr: this surface offers no Rgba16Float; staying SDR");
    } else {
        bevy_log::warn!("hdr: this surface offers Rgba16Float only in {spaces:?}, not extended linear sRGB (scRGB); staying SDR");
    }
}

use bevy_utils::default;
use bevy_window::{
    CompositeAlphaMode, PresentMode, PrimaryWindow, RawHandleWrapper, Window, WindowClosing,
};
use core::num::NonZero;
use wgpu::{
    SurfaceConfiguration, SurfaceTargetUnsafe, TextureFormat, TextureUsages, TextureViewDescriptor,
};

pub mod screenshot;

use screenshot::ScreenshotPlugin;

pub struct WindowRenderPlugin;

impl Plugin for WindowRenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ScreenshotPlugin);

        // We need to sync the window entity in the render world
        // We can't use [`SyncComponentPlugin`] because it would introduce `bevy_render` as
        // a dependency to `bevy_window`
        {
            app.add_observer(|trigger: On<Add<Window>>, mut commands: Commands| {
                commands
                    .entity(trigger.entity)
                    .insert(SyncToRenderWorld::default());
            });

            // The primary window gets added before this plugin so we can't rely on the observer
            let _ = app.world_mut().run_system_once(
                |mut commands: Commands, windows: Query<Entity, With<Window>>| {
                    for entity in &windows {
                        commands.entity(entity).insert(SyncToRenderWorld::default());
                    }
                },
            );
        }

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                // NVForever (2026-11-13): see `HoldSurfaceReconfigure`.
                .init_resource::<HoldSurfaceReconfigure>()
                .add_systems(ExtractSchedule, extract_windows.before(extract_cameras))
                .add_systems(
                    Render,
                    create_surfaces
                        .run_if(need_surface_configuration)
                        .before(prepare_windows),
                )
                .add_systems(Render, prepare_windows.in_set(RenderSystems::PrepareViews));
        }
    }
}

#[derive(Component)]
pub struct ExtractedWindow {
    pub physical_width: u32,
    pub physical_height: u32,
    pub present_mode: PresentMode,
    pub desired_maximum_frame_latency: Option<NonZero<u32>>,
    /// Note: this will not always be the swap chain texture view. When taking a screenshot,
    /// this will point to an alternative texture instead to allow for copying the render result
    /// to CPU memory.
    pub swap_chain_texture_view: Option<TextureView>,
    pub swap_chain_texture: Option<SurfaceTexture>,
    pub swap_chain_texture_format: Option<TextureFormat>,
    /// This is an srgb view of [`ExtractedWindow::swap_chain_texture_format`]
    /// so that in shaders we are always in linear space.
    pub swap_chain_texture_view_format: Option<TextureFormat>,
    pub size_changed: bool,
    pub present_mode_changed: bool,
    pub alpha_mode: CompositeAlphaMode,
    /// Whether this window needs an initial buffer commit.
    ///
    /// On Wayland, windows must present at least once before they are shown.
    /// See <https://wayland.app/protocols/xdg-shell#xdg_surface>
    pub needs_initial_present: bool,
    /// NVForever HDR output (#9326): HDR output is asked for ([`NVF_HDR_SURFACE`]) this frame.
    pub nvf_hdr_asked: bool,
    /// NVForever HDR output (#9326): read again what the surface offers this frame: the HDR row
    /// changed, or the window's screen did ([`NVF_SURFACE_RECHECK`]).
    pub nvf_recheck: bool,
}

/// NVForever (2026-11-13): while `true`, no window's surface is reconfigured: a size or
/// present-mode change, or an outdated surface, is marked instead ([`SurfaceData`]'s outdated
/// mark) and [`create_surfaces`] reconfigures it on the first frame after the hold is released;
/// [`prepare_windows`] gives an outdated window no image that frame. NVForever's DLSS Frame
/// Generation holds it for the frame it presents with DLSS-G off before a window change (DLSS-G
/// must be off before the swapchain changes). Upstream behaviour while `false`, the default.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldSurfaceReconfigure(pub bool);

/// NVForever (2026-11-08): time the render thread spent in the swapchain's calls, presents and
/// takes (`get_current_texture`), since the start: a measuring aid (frame generation's log).
pub struct SwapchainWaits {
    present_nanos: core::sync::atomic::AtomicU64,
    presents: core::sync::atomic::AtomicU64,
    acquire_nanos: core::sync::atomic::AtomicU64,
    acquires: core::sync::atomic::AtomicU64,
    /// NVForever (2026-12-14, #8069): takes through [`SurfaceGuard::acquire`] that gave no image.
    misses: core::sync::atomic::AtomicU64,
}

impl SwapchainWaits {
    fn add_present(&self, d: core::time::Duration) {
        use core::sync::atomic::Ordering::Relaxed;
        self.present_nanos.fetch_add(d.as_nanos() as u64, Relaxed);
        self.presents.fetch_add(1, Relaxed);
    }

    fn add_acquire(&self, d: core::time::Duration) {
        use core::sync::atomic::Ordering::Relaxed;
        self.acquire_nanos.fetch_add(d.as_nanos() as u64, Relaxed);
        self.acquires.fetch_add(1, Relaxed);
    }

    /// (nanoseconds in presents, presents, nanoseconds in takes, takes) so far.
    pub fn totals(&self) -> (u64, u64, u64, u64) {
        use core::sync::atomic::Ordering::Relaxed;
        (self.present_nanos.load(Relaxed), self.presents.load(Relaxed), self.acquire_nanos.load(Relaxed), self.acquires.load(Relaxed))
    }

    /// NVForever (2026-12-14, #8069): the takes through [`SurfaceGuard::acquire`] (a presenter
    /// thread's: deferred present, frame generation) that gave no image so far (a timeout,
    /// occluded, lost or outdated). Bevy's own takes in [`prepare_windows`] are not counted: a
    /// window that got no image there draws no view.
    pub fn misses(&self) -> u64 {
        self.misses.load(core::sync::atomic::Ordering::Relaxed)
    }
}

pub static SWAPCHAIN_WAITS: SwapchainWaits = SwapchainWaits {
    present_nanos: core::sync::atomic::AtomicU64::new(0),
    presents: core::sync::atomic::AtomicU64::new(0),
    acquire_nanos: core::sync::atomic::AtomicU64::new(0),
    acquires: core::sync::atomic::AtomicU64::new(0),
    misses: core::sync::atomic::AtomicU64::new(0),
};

/// `get_current_texture`, its time added to [`SWAPCHAIN_WAITS`].
fn timed_get_current_texture(surface: &wgpu::Surface<'static>) -> wgpu::CurrentSurfaceTexture {
    let _inside = crate::nvf_waits::ACQUIRE.enter();
    let started = std::time::Instant::now();
    let texture = surface.get_current_texture();
    SWAPCHAIN_WAITS.add_acquire(started.elapsed());
    texture
}

/// NVForever (2026-11-08): a window whose swapchain images Bevy does not take. [`prepare_windows`]
/// gives such a window a stand-in texture of its own (the surface's size and format, one of
/// [`STAND_INS`] used in turn) as its view, so the frame is recorded and submitted without
/// touching the surface; whoever set the component takes the images and presents them, through
/// [`SurfaceData::shared`] (NVForever's frame generation does it on a thread of its own).
#[derive(Component, Default)]
pub struct DeferredSwapchain {
    stand_ins: [Option<StandIn>; STAND_INS],
    /// The stand-in this frame draws into.
    current: usize,
    /// NVForever (2026-11-09): [`prepare_windows`] gave the window a stand-in since
    /// [`DeferredSwapchain::take_stand_in`] last took one.
    fresh: core::sync::atomic::AtomicBool,
}

/// How many stand-ins a [`DeferredSwapchain`] uses in turn: the frame being drawn and two whose
/// copy into the window may still be waiting.
pub const STAND_INS: usize = 3;

struct StandIn {
    texture: crate::render_resource::Texture,
    view: TextureView,
    width: u32,
    height: u32,
    format: TextureFormat,
}

impl DeferredSwapchain {
    /// This frame's stand-in (its view in the window's view format), when there is one.
    pub fn stand_in(&self) -> Option<(&crate::render_resource::Texture, &TextureView)> {
        self.stand_ins[self.current].as_ref().map(|s| (&s.texture, &s.view))
    }

    /// NVForever (2026-11-09): [`DeferredSwapchain::stand_in`], once per frame drawn: `None`
    /// until [`prepare_windows`] gives the window its next stand-in (a frame it passed the
    /// window over has last frame's, which whoever presents has taken already).
    pub fn take_stand_in(&self) -> Option<(&crate::render_resource::Texture, &TextureView)> {
        self.fresh.swap(false, core::sync::atomic::Ordering::Relaxed).then(|| self.stand_in()).flatten()
    }

    /// The next stand-in for this frame, made or remade for the surface's size and format.
    fn prepare(&mut self, render_device: &RenderDevice, width: u32, height: u32, format: TextureFormat) -> TextureView {
        self.current = (self.current + 1) % STAND_INS;
        *self.fresh.get_mut() = true;
        let slot = &mut self.stand_ins[self.current];
        if slot.as_ref().is_none_or(|s| s.width != width || s.height != height || s.format != format) {
            let view_format = format.add_srgb_suffix();
            let texture = render_device.create_texture(&wgpu::TextureDescriptor {
                label: Some("deferred_swapchain_stand_in"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
                view_formats: if view_format == format { &[] } else { core::slice::from_ref(&view_format) },
            });
            let view = texture.create_view(&TextureViewDescriptor { format: Some(view_format), ..default() });
            *slot = Some(StandIn { texture, view, width, height, format });
        }
        slot.as_ref().unwrap().view.clone()
    }
}

/// NVForever (2026-11-08): a window's surface for a thread of its own to take images from and
/// present ([`DeferredSwapchain`]). Taking and presenting happen under [`SharedSurface::lock`],
/// which [`create_surfaces`] also takes to reconfigure the surface.
///
/// NVForever (2026-11-09): the holder never configures the surface. wgpu-core 30's
/// `configure_surface` waits for the GPU and fails (`GpuWaitTimeout`, a validation error) when
/// another thread submits meanwhile, and the render thread keeps submitting; an outdated
/// surface is marked instead ([`SurfaceGuard::acquire`]) and [`create_surfaces`] reconfigures it
/// on the render thread, under the lock. It also keeps the window, as Bevy's [`RawHandleWrapper`]
/// beside [`SurfaceData`] does, so the window outlives the surface (`create_surface_unsafe`'s
/// contract) however long the holder keeps it.
#[derive(Clone)]
pub struct SharedSurface {
    surface: std::sync::Arc<WgpuSurface>,
    state: std::sync::Arc<SurfaceShare>,
    /// NVForever (2026-11-09): after `surface`, so it is dropped after it.
    _window: RawHandleWrapper,
}

/// NVForever (2026-11-09): what a window's [`SurfaceData`] shares with [`SharedSurface`]
/// holders: the configuration as they see it, the lock they take the surface's images under,
/// and whether one of them found the surface outdated.
struct SurfaceShare {
    configuration: std::sync::Mutex<SurfaceConfiguration>,
    outdated: core::sync::atomic::AtomicBool,
}

/// The surface while [`SharedSurface::lock`] is held.
pub struct SurfaceGuard<'a> {
    surface: &'a wgpu::Surface<'static>,
    configuration: std::sync::MutexGuard<'a, SurfaceConfiguration>,
    outdated: &'a core::sync::atomic::AtomicBool,
}

impl SharedSurface {
    pub fn lock(&self) -> SurfaceGuard<'_> {
        SurfaceGuard {
            surface: &self.surface,
            configuration: self.state.configuration.lock().unwrap_or_else(std::sync::PoisonError::into_inner),
            outdated: &self.state.outdated,
        }
    }
}

impl SurfaceGuard<'_> {
    /// The surface's format and the sRGB view of it that windows draw through.
    pub fn formats(&self) -> (TextureFormat, TextureFormat) {
        (self.configuration.format, self.configuration.format.add_srgb_suffix())
    }

    /// The next image; `None` when the window has none to give (occluded, a timeout, lost, or
    /// outdated). NVForever (2026-11-09): an outdated or lost surface is not configured here but
    /// marked for [`create_surfaces`], which reconfigures it on the render thread before the next
    /// frame is prepared; the images until then are skipped.
    pub fn acquire(&self) -> Option<wgpu::SurfaceTexture> {
        let image = match timed_get_current_texture(self.surface) {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(t),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.outdated.store(true, core::sync::atomic::Ordering::Relaxed);
                None
            }
            _ => None,
        };
        // NVForever (2026-12-14, #8069): counted for [`SwapchainWaits::misses`].
        if image.is_none() {
            SWAPCHAIN_WAITS.misses.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        image
    }

    /// Present `texture`, its time added to [`SWAPCHAIN_WAITS`].
    pub fn present(&self, queue: &wgpu::Queue, texture: wgpu::SurfaceTexture) {
        let started = std::time::Instant::now();
        let _inside = crate::nvf_waits::PRESENT.enter();
        queue.present(texture);
        SWAPCHAIN_WAITS.add_present(started.elapsed());
    }
}

impl ExtractedWindow {
    fn set_swapchain_texture(&mut self, frame: wgpu::SurfaceTexture) {
        self.swap_chain_texture_view_format = Some(frame.texture.format().add_srgb_suffix());
        let texture_view_descriptor = TextureViewDescriptor {
            format: self.swap_chain_texture_view_format,
            ..default()
        };
        self.swap_chain_texture_view = Some(TextureView::from(
            frame.texture.create_view(&texture_view_descriptor),
        ));
        self.swap_chain_texture = Some(SurfaceTexture::from(frame));
    }

    fn has_swapchain_texture(&self) -> bool {
        self.swap_chain_texture_view.is_some() && self.swap_chain_texture.is_some()
    }

    pub fn present(&mut self, queue: &RenderQueue) {
        if let Some(surface_texture) = self.swap_chain_texture.take() {
            // TODO(clean): winit docs recommends calling pre_present_notify before this.
            // though `present()` doesn't present the frame, it schedules it to be presented
            // by wgpu.
            // https://docs.rs/winit/0.29.9/wasm32-unknown-unknown/winit/window/struct.Window.html#method.pre_present_notify
            let started = std::time::Instant::now();
            let _inside = crate::nvf_waits::PRESENT.enter();
            surface_texture.present(queue);
            SWAPCHAIN_WAITS.add_present(started.elapsed());
        }
    }
}

/// NVForever (2026-11-13): public, so a system can be ordered before or after it (DLSS Frame
/// Generation sets its mode off before a closing window's surface is removed here).
pub fn extract_windows(
    mut commands: Commands,
    mut extracted_windows: Query<&mut ExtractedWindow>,
    mut closing: Extract<MessageReader<WindowClosing>>,
    windows: Extract<Query<(RenderEntity, &Window, &RawHandleWrapper, Has<PrimaryWindow>)>>,
    mut removed: Extract<RemovedComponents<RawHandleWrapper>>,
    mut removed_primary: Extract<RemovedComponents<PrimaryWindow>>,
    mapper: Extract<Query<&RenderEntity>>,
) {
    // NVForever HDR output (#9326): taken once a frame, so every system of the frame sees the same.
    let nvf_hdr_asked = NVF_HDR_SURFACE.load(core::sync::atomic::Ordering::Relaxed);
    let nvf_recheck = NVF_SURFACE_RECHECK.swap(false, core::sync::atomic::Ordering::Relaxed);
    for (render_entity, window, handle, is_primary) in windows.iter() {
        if is_primary {
            commands.entity(render_entity).insert(PrimaryWindow);
        }

        let (new_width, new_height) = (
            window.resolution.physical_width().max(1),
            window.resolution.physical_height().max(1),
        );

        let Ok(mut extracted_window) = extracted_windows.get_mut(render_entity) else {
            commands.entity(render_entity).insert((
                ExtractedWindow {
                    physical_width: new_width,
                    physical_height: new_height,
                    present_mode: window.present_mode,
                    desired_maximum_frame_latency: window.desired_maximum_frame_latency,
                    swap_chain_texture: None,
                    swap_chain_texture_view: None,
                    size_changed: false,
                    swap_chain_texture_format: None,
                    swap_chain_texture_view_format: None,
                    present_mode_changed: false,
                    alpha_mode: window.composite_alpha_mode,
                    needs_initial_present: true,
                    nvf_hdr_asked,
                    nvf_recheck: false,
                },
                handle.clone(),
            ));
            continue;
        };

        if extracted_window.swap_chain_texture.is_none() {
            // If we called present on the previous swap-chain texture last update,
            // then drop the swap chain frame here, otherwise we can keep it for the
            // next update as an optimization. `prepare_windows` will only acquire a new
            // swap chain texture if needed.
            extracted_window.swap_chain_texture_view = None;
        }

        // NVForever HDR output (#9326).
        extracted_window.nvf_recheck = nvf_recheck || nvf_hdr_asked != extracted_window.nvf_hdr_asked;
        extracted_window.nvf_hdr_asked = nvf_hdr_asked;

        extracted_window.size_changed = new_width != extracted_window.physical_width
            || new_height != extracted_window.physical_height;
        extracted_window.present_mode_changed =
            window.present_mode != extracted_window.present_mode;

        if extracted_window.size_changed {
            debug!(
                "Window size changed from {}x{} to {}x{}",
                extracted_window.physical_width,
                extracted_window.physical_height,
                new_width,
                new_height
            );
            extracted_window.physical_width = new_width;
            extracted_window.physical_height = new_height;
        }

        if extracted_window.present_mode_changed {
            debug!(
                "Window Present Mode changed from {:?} to {:?}",
                extracted_window.present_mode, window.present_mode
            );
            extracted_window.present_mode = window.present_mode;
        }
    }

    // Remove the components instead of despawn the synced render entity here:
    // `RawHandleWrapper` removal is not necessarily
    // terminal. On Android the native window is destroyed (and its handle removed) when the app
    // suspends, but the window entity survives and is given a new handle on resume. Despawning
    // would leave the `SubEntity` on the main world entity pointing at a dead entity, and the
    // next round of extraction would panic when reusing it.
    //
    // The render entity is only ever despawned by the entity sync system once the main world
    // window entity is actually destroyed. Here we only tear down the surface and drop the
    // extracted window data; extraction and `create_surfaces` will recreate them whenever the
    // window has a (new) `RawHandleWrapper` again.
    for closing_window in closing.read() {
        if let Ok(render_entity) = mapper.get(closing_window.window) {
            commands
                .entity(render_entity.entity())
                .remove::<(ExtractedWindow, RawHandleWrapper, SurfaceData)>();
        }
    }
    for removed_window in removed.read() {
        if let Ok(render_entity) = mapper.get(removed_window) {
            commands
                .entity(render_entity.entity())
                .remove::<(ExtractedWindow, RawHandleWrapper, SurfaceData)>();
        }
    }
    for removed_window in removed_primary.read() {
        if let Ok(render_entity) = mapper.get(removed_window) {
            commands
                .entity(render_entity.entity())
                .remove::<PrimaryWindow>();
        }
    }
}

// TODO: what lifetime should this be?
wgpu_wrapper!(struct WgpuSurface(wgpu::Surface<'static>));

#[derive(Component)]
pub struct SurfaceData {
    surface: std::sync::Arc<WgpuSurface>,
    configuration: SurfaceConfiguration,
    /// NVForever HDR output: the surface's SDR format, and whether it offers fp16 in scRGB
    /// (as last read: at every reconfigure, #9326).
    nvf_sdr_format: TextureFormat,
    nvf_fp16: bool,
    texture_view_format: Option<TextureFormat>,
    /// NVForever (2026-11-08): the configuration as [`SharedSurface`] holders see it, and the
    /// lock they take the surface's images under. NVForever (2026-11-09): with whether a holder
    /// found the surface outdated.
    shared: std::sync::Arc<SurfaceShare>,
    /// NVForever (2026-11-09): the window the surface was made on, for [`SharedSurface`] holders
    /// (after `surface`, so it is dropped after it).
    window: RawHandleWrapper,
}

impl SurfaceData {
    /// NVForever (2026-11-08): the surface for a thread of its own ([`DeferredSwapchain`]).
    pub fn shared(&self) -> SharedSurface {
        SharedSurface { surface: self.surface.clone(), state: self.shared.clone(), _window: self.window.clone() }
    }

    /// The present modes of the existing surface, without creating another native surface.
    #[cfg(target_vendor = "apple")]
    pub fn supported_present_modes(&self, adapter: &RenderAdapter) -> Vec<wgpu::PresentMode> {
        self.surface.get_capabilities(adapter).present_modes
    }

    /// NVForever (2026-11-09): a [`SharedSurface`] holder found the surface outdated.
    fn outdated(&self) -> bool {
        self.shared.outdated.load(core::sync::atomic::Ordering::Relaxed)
    }

    /// NVForever HDR output: the HDR row asks for a surface other than the one this has, or what
    /// the surface offers has to be read again (#9326).
    fn nvf_hdr_changed(&self, window: &ExtractedWindow) -> bool {
        let want = window.nvf_hdr_asked && self.nvf_fp16;
        window.nvf_recheck || want != (self.configuration.format == TextureFormat::Rgba16Float)
    }

    /// NVForever HDR output (#9326): the format for what the surface offers now is another than
    /// the one it is configured with.
    fn nvf_format_stale(&self, adapter: &RenderAdapter, asked: bool) -> bool {
        let caps = self.surface.get_capabilities(adapter);
        nvf_surface_formats(asked, &caps.formats, nvf_fp16_spaces(&caps), Some(self.nvf_sdr_format))
            .is_some_and(|f| f.format != self.configuration.format)
    }

    /// NVForever (2026-11-13): whether [`create_surfaces`] would reconfigure the surface this
    /// frame: `window`'s size or present mode changed, or the surface is marked outdated (also
    /// by a [`HoldSurfaceReconfigure`] that held a change back). NVForever (#9326): or its
    /// format may change (the HDR row, another screen).
    pub fn reconfigure_pending(&self, window: &ExtractedWindow) -> bool {
        window.size_changed || window.present_mode_changed || self.outdated() || self.nvf_hdr_changed(window)
    }

    /// NVForever (2026-11-13): marks the surface outdated, so [`create_surfaces`] reconfigures it
    /// when no [`HoldSurfaceReconfigure`] holds.
    fn hold_back(&self) {
        self.shared.outdated.store(true, core::sync::atomic::Ordering::Relaxed);
    }
}

/// (re)configures window surfaces, and obtains a swapchain texture for rendering.
///
/// NOTE: `get_current_texture` in `prepare_windows` can take a long time if the GPU workload is
/// the performance bottleneck. This can be seen in profiles as multiple prepare-set systems all
/// taking an unusually long time to complete, and all finishing at about the same time as the
/// `prepare_windows` system. Improvements in bevy are planned to avoid this happening when it
/// should not but it will still happen as it is easy for a user to create a large GPU workload
/// relative to the GPU performance and/or CPU workload.
/// This can be caused by many reasons, but several of them are:
/// - GPU workload is more than your current GPU can manage
/// - Error / performance bug in your custom shaders
/// - wgpu was unable to detect a proper GPU hardware-accelerated device given the chosen
///   [`Backends`](crate::settings::Backends), [`WgpuLimits`](crate::settings::WgpuLimits),
///   and/or [`WgpuFeatures`](crate::settings::WgpuFeatures). For example, on Windows currently
///   `DirectX 11` is not supported by wgpu 0.12 and so if your GPU/drivers do not support Vulkan,
///   it may be that a software renderer called "Microsoft Basic Render Driver" using `DirectX 12`
///   will be chosen and performance will be very poor. This is visible in a log message that is
///   output during renderer initialization.
///   Another alternative is to try to use [`ANGLE`](https://github.com/gfx-rs/wgpu#angle) and
///   [`Backends::GL`](crate::settings::Backends::GL) with the `gles` feature enabled if your
///   GPU/drivers support `OpenGL 4.3` / `OpenGL ES 3.0` or later.
pub fn prepare_windows(
    mut windows: Query<(MainEntity, &mut ExtractedWindow, Option<&SurfaceData>, Option<&mut DeferredSwapchain>)>,
    render_device: Res<RenderDevice>,
    sorted_cameras: Res<crate::camera::SortedCameras>,
    // NVForever (2026-11-13): an outdated surface is not configured here while this holds.
    hold: Option<Res<HoldSurfaceReconfigure>>,
    // NVForever HDR output (#9326): what an outdated surface offers now.
    render_adapter: Res<RenderAdapter>,
    #[cfg(target_os = "linux")] render_instance: Res<RenderInstance>,
) {
    for (main_entity, mut window, maybe_surface_data, deferred) in &mut windows {
        // Skip acquiring a swap-chain texture for windows that no camera
        // targets. This avoids a wasted clear pass in
        // `handle_uncovered_swap_chains` that triggers a DMA-fence fd leak on
        // Adreno 740 (Quest 3). The exception is windows that still need their
        // initial present (required on Wayland).
        let is_camera_target = sorted_cameras.0.iter().any(|c| {
            matches!(
                &c.target,
                Some(bevy_camera::NormalizedRenderTarget::Window(w)) if w.entity() == main_entity
            ) && matches!(c.output_mode, bevy_camera::CameraOutputMode::Write { .. })
        });
        if !is_camera_target && !window.needs_initial_present {
            continue;
        }

        let Some(surface_data) = maybe_surface_data else {
            continue;
        };

        // NVForever (2026-11-08): the frame goes to a stand-in; another thread takes the image.
        // An image Bevy still holds (taken before the window was deferred) is used and
        // presented as usual for this one frame.
        if let Some(mut deferred) = deferred {
            if window.swap_chain_texture.is_some() {
                continue;
            }
            let format = surface_data.configuration.format;
            let view = deferred.prepare(&render_device, surface_data.configuration.width, surface_data.configuration.height, format);
            window.swap_chain_texture_view = Some(view);
            window.swap_chain_texture_view_format = Some(format.add_srgb_suffix());
            window.swap_chain_texture_format = Some(format);
            continue;
        }

        // We didn't present the previous frame, so we can keep using our existing swapchain texture.
        if window.has_swapchain_texture() && !window.size_changed && !window.present_mode_changed {
            continue;
        }

        // A recurring issue is hitting `wgpu::SurfaceError::Timeout` on certain Linux
        // mesa driver implementations. This seems to be a quirk of some drivers.
        // We'd rather keep panicking when not on Linux mesa, because in those case,
        // the `Timeout` is still probably the symptom of a degraded unrecoverable
        // application state.
        // see https://github.com/bevyengine/bevy/pull/5957
        // and https://github.com/gfx-rs/wgpu/issues/1218
        #[cfg(target_os = "linux")]
        let may_erroneously_timeout = || {
            bevy_tasks::IoTaskPool::get().scope(|scope| {
                scope.spawn(async {
                    render_instance
                        .enumerate_adapters(wgpu::Backends::VULKAN)
                        .await
                        .iter()
                        .any(|adapter| {
                            let name = adapter.get_info().name;
                            name.starts_with("Radeon")
                                || name.starts_with("AMD")
                                || name.starts_with("Intel")
                        })
                });
            })[0]
        };

        let surface = &surface_data.surface;
        match timed_get_current_texture(surface) {
            wgpu::CurrentSurfaceTexture::Success(surface_texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => {
                window.set_swapchain_texture(surface_texture);
            }
            #[cfg(target_os = "linux")]
            wgpu::CurrentSurfaceTexture::Timeout if may_erroneously_timeout() => {
                bevy_log::trace!(
                    "Couldn't get swap chain texture. This is probably a quirk \
                        of your Linux GPU driver, so it can be safely ignored."
                );
            }
            // NVForever (2026-11-13, updated 2026-11-25 #3393): while a hold is on, marked for
            // `create_surfaces` instead, and the window gets no image this frame; treat `Lost`
            // the same as `Outdated` (matching `SurfaceGuard::acquire`) so a mode switch or
            // handoff loss reconfigures the surface instead of leaving it unconfigured.
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost
                if hold.as_ref().is_some_and(|h| h.0) =>
            {
                surface_data.hold_back();
            }
            // NVForever HDR output (#9326): the screen the window is on now does not offer the
            // configured format (moved from an HDR screen to an SDR one), so configuring it as it
            // is would fail on every frame. `create_surfaces` gives it the right one next frame;
            // this frame the window gets no image.
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost
                if surface_data.nvf_format_stale(&render_adapter, window.nvf_hdr_asked) =>
            {
                surface_data.hold_back();
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                render_device.configure_surface(surface, &surface_data.configuration);
                let frame = match surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(surface_texture)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => surface_texture,
                    variant => {
                        // This is a common occurrence on X11 and Xwayland with NVIDIA drivers
                        // when opening and resizing the window.
                        warn!(
                            "Couldn't get swap chain texture after configuring. Cause: '{variant:?}'"
                        );
                        continue;
                    }
                };
                window.set_swapchain_texture(frame);
            }
            wgpu::CurrentSurfaceTexture::Occluded => {}
            other => {
                bevy_log::error!("Couldn't get swap chain texture: {other:?}");
            }
        }
        window.swap_chain_texture_format = Some(surface_data.configuration.format);
    }
}

pub fn need_surface_configuration(windows: Query<(&ExtractedWindow, Option<&SurfaceData>)>) -> bool {
    for (window, surface_data) in &windows {
        // NVForever (2026-11-09): or a surface a `SharedSurface` holder found outdated.
        if surface_data.is_none_or(|s| s.outdated() || s.nvf_hdr_changed(window)) || window.size_changed || window.present_mode_changed {
            return true;
        }
    }
    false
}

// 2 is wgpu's default/what we've been using so far.
// 1 is the minimum, but may cause lower framerates due to the cpu waiting for the gpu to finish
// all work for the previous frame before starting work on the next frame, which then means the gpu
// has to wait for the cpu to finish to start on the next frame.
const DEFAULT_DESIRED_MAXIMUM_FRAME_LATENCY: u32 = 2;

/// Creates window surfaces.
pub fn create_surfaces(
    mut commands: Commands,
    // By accessing a NonSend resource, we tell the scheduler to put this system on the main thread,
    // which is necessary for some OS's
    #[cfg(any(target_os = "macos", target_os = "ios"))] _marker: bevy_ecs::system::NonSendMarker,
    mut windows: Query<(
        Entity,
        &mut ExtractedWindow,
        &RawHandleWrapper,
        Option<&mut SurfaceData>,
    )>,
    render_instance: Res<RenderInstance>,
    render_adapter: Res<RenderAdapter>,
    render_device: Res<RenderDevice>,
    // NVForever (2026-11-13): a change is marked, not applied, while this holds.
    hold: Option<Res<HoldSurfaceReconfigure>>,
) {
    for (entity, mut window, handle, mut maybe_surface_data) in &mut windows {
        let Some(data) = maybe_surface_data.as_mut() else {
            let surface_target = SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(handle.get_display_handle()),
                raw_window_handle: handle.get_window_handle(),
            };
            // SAFETY: The window handles in ExtractedWindows will always be valid objects to create surfaces on
            let surface = unsafe {
                // NOTE: On some OSes this MUST be called from the main thread.
                // As of wgpu 0.15, only fallible if the given window is a HTML canvas and obtaining a WebGPU or WebGL2 context fails.
                render_instance
                    .create_surface_unsafe(surface_target)
                    .expect("Failed to create wgpu surface")
            };
            let caps = surface.get_capabilities(&render_adapter);
            let present_mode = present_mode(&window, &caps);
            // NVForever HDR output (#6256): fp16 counts only in scRGB (`nvf_hdr_color_space`).
            let nvf_fp16_spaces = nvf_fp16_spaces(&caps);
            let nvf_hdr = window.nvf_hdr_asked || std::env::var("NVF_HDR").is_ok_and(|v| v.trim() == "1");
            if nvf_hdr {
                info!("hdr: surface offers {:?}", caps.format_capabilities);
            }
            // NVForever HDR output (nvforever hdr.rs): with HDR asked for, an fp16 surface in
            // scRGB (extended linear sRGB), asked for by name (`nvf_color_space`, #6256), where it
            // is offered; else the SDR format, which is also kept for a live switch back.
            let nvf_formats = nvf_surface_formats(nvf_hdr, &caps.formats, nvf_fp16_spaces, None)
                .expect("No supported formats for surface");
            let format = nvf_formats.format;
            let nvf_active = format == TextureFormat::Rgba16Float;
            NVF_HDR_SURFACE_ACTIVE.store(nvf_active, core::sync::atomic::Ordering::Relaxed);
            if nvf_active {
                bevy_log::info!("hdr: window surface Rgba16Float (scRGB)");
            } else if nvf_hdr {
                nvf_warn_no_hdr(nvf_fp16_spaces);
            }
            NVF_HDR_SURFACE_DECIDED.store(true, core::sync::atomic::Ordering::Relaxed);
            let texture_view_format = if !format.is_srgb() {
                Some(format.add_srgb_suffix())
            } else {
                None
            };
            let configuration = SurfaceConfiguration {
                format,
                width: window.physical_width,
                height: window.physical_height,
                // NVForever (2026-12-03): `COPY_DST` lets a deferred presenter copy the
                // finished stand-in into the image bit for bit (deferred_present.rs); left
                // out where the surface does not offer it.
                usage: TextureUsages::RENDER_ATTACHMENT
                    | if caps.usages.contains(TextureUsages::COPY_DST) { TextureUsages::COPY_DST } else { TextureUsages::empty() },
                present_mode,
                desired_maximum_frame_latency: window
                    .desired_maximum_frame_latency
                    .map(NonZero::<u32>::get)
                    .unwrap_or(DEFAULT_DESIRED_MAXIMUM_FRAME_LATENCY),
                alpha_mode: match window.alpha_mode {
                    CompositeAlphaMode::Auto => wgpu::CompositeAlphaMode::Auto,
                    CompositeAlphaMode::Opaque => wgpu::CompositeAlphaMode::Opaque,
                    CompositeAlphaMode::PreMultiplied => wgpu::CompositeAlphaMode::PreMultiplied,
                    CompositeAlphaMode::PostMultiplied => wgpu::CompositeAlphaMode::PostMultiplied,
                    CompositeAlphaMode::Inherit => wgpu::CompositeAlphaMode::Inherit,
                },
                view_formats: match texture_view_format {
                    Some(format) => vec![format],
                    None => vec![],
                },
                color_space: nvf_color_space(format),
            };

            render_device.configure_surface(&surface, &configuration);
            // NVForever HDR output (#6256): what the surface was configured with.
            if nvf_hdr {
                bevy_log::info!("hdr: window surface configured as {:?} in colour space {:?}", configuration.format, configuration.color_space);
            }

            // NVForever (2026-11-08): the surface in an `Arc` and the share, for `SharedSurface`;
            // NVForever (2026-11-09): with the window the surface was made on.
            commands.entity(entity).insert(SurfaceData {
                surface: std::sync::Arc::new(WgpuSurface::new(surface)),
                shared: std::sync::Arc::new(SurfaceShare {
                    configuration: std::sync::Mutex::new(configuration.clone()),
                    outdated: core::sync::atomic::AtomicBool::new(false),
                }),
                window: handle.clone(),
                configuration,
                texture_view_format,
                nvf_sdr_format: nvf_formats.sdr,
                nvf_fp16: nvf_formats.fp16,
            });
            continue;
        };

        // NVForever (2026-11-09): also when a `SharedSurface` holder found the surface outdated,
        // which can happen with the window's size unchanged (alt-tab, a display mode or HDR
        // change); the holder does not configure it itself.
        let nvf_reconfigure = window.size_changed || window.present_mode_changed || data.outdated();
        if nvf_reconfigure || data.nvf_hdr_changed(&window) {
            // NVForever (2026-11-13): held back for a later frame (`HoldSurfaceReconfigure`).
            if hold.as_ref().is_some_and(|h| h.0) {
                data.hold_back();
                continue;
            }
            // NVForever HDR output (#9326): the formats are read again at every reconfigure, as the
            // window may be on another screen: fp16 scRGB where HDR is asked for and offered,
            // else an SDR format. A surface that offers nothing keeps what it has.
            let caps = data.surface.get_capabilities(&render_adapter);
            let nvf_fp16_spaces = nvf_fp16_spaces(&caps);
            let nvf_formats = nvf_surface_formats(window.nvf_hdr_asked, &caps.formats, nvf_fp16_spaces, Some(data.nvf_sdr_format));
            if let Some(formats) = nvf_formats {
                data.nvf_sdr_format = formats.sdr;
                data.nvf_fp16 = formats.fp16;
            }
            let nvf_new_format = nvf_formats.map(|f| f.format).filter(|f| *f != data.configuration.format);
            if window.nvf_hdr_asked && nvf_formats.is_some_and(|f| !f.fp16) && (window.nvf_recheck || nvf_new_format.is_some()) {
                nvf_warn_no_hdr(nvf_fp16_spaces);
            }
            // Asked again only because of the HDR row or the screen, and the format stays.
            if !nvf_reconfigure && nvf_new_format.is_none() {
                continue;
            }
            // normally this is dropped on present but we double check here to be safe as failure to
            // drop it will cause validation errors in wgpu
            drop(window.swap_chain_texture.take());
            #[cfg_attr(
                target_arch = "wasm32",
                expect(clippy::drop_non_drop, reason = "texture views are not drop on wasm")
            )]
            drop(window.swap_chain_texture_view.take());

            data.configuration.width = window.physical_width;
            data.configuration.height = window.physical_height;
            data.configuration.present_mode = present_mode(&window, &caps);
            // NVForever (2026-12-13, #7875): which present mode a change of the window's
            // present mode took, of the ones the surface offers.
            if window.present_mode_changed {
                bevy_log::info!("window surface present mode: {:?} asked, {:?} taken (the surface offers {:?})", window.present_mode, data.configuration.present_mode, caps.present_modes);
            }
            // NVForever HDR output: the HDR row changed, or the window's screen (#9326): the
            // surface takes fp16 scRGB or its SDR format, with no restart (nvforever hdr.rs).
            if let Some(format) = nvf_new_format {
                let hdr = format == TextureFormat::Rgba16Float;
                data.texture_view_format = nvf_set_format(&mut data.configuration, format);
                NVF_HDR_SURFACE_ACTIVE.store(hdr, core::sync::atomic::Ordering::Relaxed);
                bevy_log::info!("hdr: window surface now {format:?} in colour space {:?} ({})", data.configuration.color_space, if hdr { "scRGB" } else { "SDR" });
            }
            // NVForever (2026-11-08): not while a thread holding the surface takes or presents.
            let mut shared = data.shared.configuration.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // NVForever (2026-11-09): cleared under the lock, which holders set it under.
            data.shared.outdated.store(false, core::sync::atomic::Ordering::Relaxed);
            render_device.configure_surface(&data.surface, &data.configuration);
            *shared = data.configuration.clone();
        }
    }
}

fn present_mode(window: &ExtractedWindow, caps: &wgpu::SurfaceCapabilities) -> wgpu::PresentMode {
    let present_mode = match window.present_mode {
        PresentMode::Fifo => wgpu::PresentMode::Fifo,
        PresentMode::FifoRelaxed => wgpu::PresentMode::FifoRelaxed,
        PresentMode::Mailbox => wgpu::PresentMode::Mailbox,
        PresentMode::Immediate => wgpu::PresentMode::Immediate,
        PresentMode::AutoVsync => wgpu::PresentMode::AutoVsync,
        PresentMode::AutoNoVsync => wgpu::PresentMode::AutoNoVsync,
    };
    let fallbacks = match present_mode {
        wgpu::PresentMode::AutoVsync => {
            &[wgpu::PresentMode::FifoRelaxed, wgpu::PresentMode::Fifo][..]
        }
        wgpu::PresentMode::AutoNoVsync => &[
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Fifo,
        ][..],
        wgpu::PresentMode::Mailbox => &[
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Fifo,
        ][..],
        // Always end in FIFO to make sure it's always supported
        x => &[x, wgpu::PresentMode::Fifo][..],
    };
    let new_present_mode = fallbacks
        .iter()
        .copied()
        .find(|fallback| caps.present_modes.contains(fallback))
        // NVForever (2026-12-13, #7875): a surface that reports no present modes (its
        // capabilities not read, e.g. a lost surface) gets FIFO, which every Vulkan surface must
        // offer, with a warning; upstream panics (`unreachable!`).
        .unwrap_or_else(|| {
            bevy_log::warn!(
                "window surface offers none of {fallbacks:?} for {:?} (it offers {:?}): FIFO",
                window.present_mode, &caps.present_modes
            );
            wgpu::PresentMode::Fifo
        });
    if new_present_mode != present_mode && fallbacks.contains(&present_mode) {
        info!("PresentMode {present_mode:?} requested but not available. Falling back to {new_present_mode:?}");
    }
    new_present_mode
}
