//! The thin surface buffer (#6151, docs/design/graphics-enhanced.md §3.28): slice S1, the
//! plumbing, slice S2, the reflection pass's targets and their writers, and slice S3, its first
//! reader. [design] Extra colour targets that the main opaque pass of the world camera writes
//! beside the picture, for screen-space passes that need what the depth cannot give. The targets
//! are listed once, in vendored bevy_core_pipeline's `NVF_SURFACE_BUFFER_TARGETS`; their encoding
//! is nvf_assets `surface_buffer.wesl`'s: the normal, roughness and a mark, and the weight the
//! forward shading gave the view's reflection cube, written by the NIF main pass where it read the
//! cube (an authored material, nvf_assets nif_material.wesl). Since #8634 slice a every opaque
//! material of the main opaque pass (the NIF material, the landscape, grass, trees, the code mods'
//! material and Bevy's own) writes its lit normal and roughness, mark 0, and the bounce light's
//! kind in target 1's alpha (`Kind`, the tests' mirror); unlit, first-person, blended and transmissive draws, and
//! the sky, write zero ("no data"). When the buffer is on is unchanged by that slice.
//!
//! The readers: the screen-space reflections ([`reflect`], the row Screen-space reflections
//! (experimental), off in every preset), and the developer view ([`view`], its developer aid). The
//! buffer is on while the row runs ([`reflect::running`]: the row on and the world camera with a
//! reflection cube this run), or a developer aid forces it ([`AID`], or the view's, [`view::AID`];
//! builds with `dev-aids`, as every developer aid, crate::dev_aids).
//!
//! - **Off** (the row off, or no cube, and no aid: every preset): this module adds one start line
//!   and no system, component, key bit, shader def, target or texture; the pipelines and the
//!   composed shaders are main's (nvf-shader-tests `surface_buffer`, the tests below).
//! - **On**: at each extraction the world camera's view gets bevy_core_pipeline's
//!   `NvfSurfaceBuffer` when [`decide`] says so (HDR, a perspective projection, and the
//!   targets' formats able to take the view's sample count), which gives its mesh pipelines
//!   bevy_pbr's key bit `NVF_SURFACE_BUFFER` the same frame (and with it the targets and the
//!   def), and [`prepare`] fills it, the size of the view's main texture ([`descriptors`]): on a
//!   single-sample view one texture a target, which readers bind; on a multisampled view
//!   (the presets' default) a target with the view's sample count and a single-sample texture
//!   it is resolved into, which readers bind (bevy_core_pipeline `NvfSurfaceBuffer::reader_view`
//!   either way; how it is resolved is the target's `NvfSurfaceResolve`: both targets keep sample
//!   0, copied by [`resolve`] right after the opaque pass). A change of multisampling while
//!   playing gives the textures of the new count at the next frame and specialises the opaque
//!   pipelines again.
//! - **One line** says the decision and why, at the start and again when it changes.
//! - **The world camera off** (the main menu, a minimised window): Bevy takes the view's
//!   extracted camera away but leaves its `ViewTarget`, so [`prepare`] lets the textures go
//!   (the texture cache frees them a few frames later) while the component, and with it the
//!   pipelines' key bit, stays; the camera back, they are made again before its first pass. One
//!   line each way ([`held_change`]).

use bevy::camera::Hdr;
use bevy::core_pipeline::core_3d::{NvfSurfaceBuffer, NvfSurfaceResolve, NvfSurfaceTarget, NvfSurfaceTexture, NVF_SURFACE_BUFFER_TARGETS};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::{
    Extent3d, TextureDescriptor, TextureDimension, TextureFormat, TextureFormatFeatureFlags, TextureFormatFeatures, TextureUsages,
};
use bevy::render::camera::ExtractedCamera;
use bevy::render::renderer::{RenderAdapter, RenderDevice};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::TextureCache;
use bevy::render::view::ViewTarget;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::fly::FlyCam;

pub(crate) mod flashlight_deferred;
pub(crate) mod reflect;
pub(crate) mod resolve;
pub(crate) mod skin_sss;
pub(crate) mod ssr_pbr;
pub(crate) mod view;
pub(crate) mod wetness;

/// The developer aid: `1` puts the buffer on the world camera's view where [`decide`] allows,
/// whatever the row says (with no reader but the developer view's, if its aid is set too);
/// unset, empty or `0` leaves it to the row. Read once at the start.
pub(crate) const AID: &str = "NVF_PLAY_DEBUG_SURFACE_BUFFER";

/// Whether the aid's value asks for the buffer; `Err` with the warning for an unknown value
/// (which leaves it off).
fn asked(value: Option<&str>) -> Result<bool, String> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(false),
        Some("1") => Ok(true),
        Some(other) => Err(format!("{AID}={other:?} is not 1 or 0; the surface buffer stays off")),
    }
}

/// Why a view has no surface buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Nothing reads it: the reflections not running (the row off, or no cube) and no aid set.
    NoReader,
    /// A target's format cannot be drawn with, or resolved from, this many samples a pixel on
    /// this adapter (8x is not guaranteed for every format).
    SamplesUnsupported(u32),
    /// The view's main texture is not HDR.
    NotHdr,
    /// The view's projection is not a perspective one.
    NotPerspective,
}

/// Whether the world camera's view gets the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    On,
    Off(Why),
}

/// The rule for a view [design, plan of #6151 §5; multisampled views since the owner's
/// decision of 2026-12-12]: asked for (`asked`: the reflections running, or an aid's force:
/// [`asked_at_start`]), the targets' formats able to take its sample count
/// (`samples_supported`), HDR, perspective.
pub(crate) fn decide(asked: bool, samples: u32, samples_supported: bool, hdr: bool, perspective: bool) -> Decision {
    if !asked {
        Decision::Off(Why::NoReader)
    } else if !samples_supported {
        Decision::Off(Why::SamplesUnsupported(samples))
    } else if !hdr {
        Decision::Off(Why::NotHdr)
    } else if !perspective {
        Decision::Off(Why::NotPerspective)
    } else {
        Decision::On
    }
}

/// Whether every target's format can be drawn with `samples` samples a pixel and, past one,
/// resolved, given what the adapter says of a format: a target the pass resolves (`Average`)
/// needs the format's resolve; one that keeps sample 0 (`FirstSample`) is read as a
/// multisampled texture instead, which a format that can be multisampled allows.
pub(crate) fn samples_supported(samples: u32, features: impl Fn(TextureFormat) -> TextureFormatFeatures) -> bool {
    samples <= 1
        || NVF_SURFACE_BUFFER_TARGETS.iter().all(|t| {
            let f = features(t.format).flags;
            f.sample_count_supported(samples) && (t.resolve != NvfSurfaceResolve::Average || f.contains(TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE))
        })
}

/// The textures of target `target` at a main texture of `size` drawn with `samples` samples:
/// the multisampled attachment (only past one sample; drawn into, and with `Average` its
/// samples discarded after the pass's resolve, so it is no texture binding, with `FirstSample`
/// stored and read by [`resolve`]) and the single-sample texture readers bind (the attachment
/// itself at one sample, the resolve's result past one).
pub(crate) fn descriptors(target: &NvfSurfaceTarget, size: Extent3d, samples: u32) -> (Option<TextureDescriptor<'static>>, TextureDescriptor<'static>) {
    let resolved = TextureDescriptor {
        label: Some(target.label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: target.format,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let multisampled = (samples > 1).then(|| match target.resolve {
        NvfSurfaceResolve::Average => TextureDescriptor { sample_count: samples, usage: TextureUsages::RENDER_ATTACHMENT, ..resolved.clone() },
        NvfSurfaceResolve::FirstSample => TextureDescriptor { sample_count: samples, usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING, ..resolved.clone() },
    });
    (multisampled, resolved)
}

/// The bytes the buffer's textures take at a main texture of `width` x `height` drawn with
/// `samples` samples: each target's samples, and past one sample its resolve texture as well.
pub(crate) fn bytes_at(width: u32, height: u32, samples: u32) -> u64 {
    let per_pixel: u64 = NVF_SURFACE_BUFFER_TARGETS.iter().map(|t| u64::from(t.format.block_copy_size(None).unwrap_or(0))).sum();
    let layers = if samples > 1 { u64::from(samples) + 1 } else { 1 };
    per_pixel * layers * u64::from(width) * u64::from(height)
}

/// Consumers that request the surface buffer (G-buffer). Adding a new screen-space pass
/// (Phases G3-G5: SSGI, universal PBR SSR, SSS, DLSS-RR, wetness) flips its flag here so the
/// buffer allocates once and shares all three MRT targets across every active reader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceBufferConsumers {
    pub reflections: bool,
    pub ssr_universal: bool,
    pub debug_aid: bool,
    pub debug_view: bool,
    pub ssgi: bool,
    pub sss: bool,
    pub dlss_rr: bool,
    pub wetness: bool,
    pub flashlight: bool,
    pub studio_inspect: bool,
}

impl SurfaceBufferConsumers {
    /// Whether any consumer requires the surface buffer this run.
    pub(crate) fn any(self) -> bool {
        self.reflections
            || self.ssr_universal
            || self.debug_aid
            || self.debug_view
            || self.ssgi
            || self.sss
            || self.dlss_rr
            || self.wetness
            || self.flashlight
            || self.studio_inspect
    }

    /// Human-readable reader summary for startup/change logging.
    pub(crate) fn describe(self) -> String {
        let mut names: Vec<String> = Vec::new();
        if self.reflections {
            names.push("the screen-space reflections".to_string());
        }
        if self.ssr_universal {
            names.push("universal PBR SSR".to_string());
        }
        if self.ssgi {
            names.push("SSGI".to_string());
        }
        if self.sss {
            names.push("subsurface scattering".to_string());
        }
        if self.dlss_rr {
            names.push("DLSS Ray Reconstruction".to_string());
        }
        if self.wetness {
            names.push("screen-space wetness".to_string());
        }
        if self.flashlight {
            names.push("deferred PBR flashlight".to_string());
        }
        if self.studio_inspect {
            names.push("live studio inspector".to_string());
        }
        if self.debug_view {
            names.push(format!("the developer view ({})", view::AID));
        }
        match names.len() {
            0 => format!("none, forced by the developer aid {AID}"),
            1 => names.remove(0),
            2 => format!("{} and {}", names[0], names[1]),
            _ => {
                let last = names.pop().unwrap();
                format!("{}, and {last}", names.join(", "))
            }
        }
    }
}

/// Runtime-toggleable G-buffer readers driven from live graphics settings and the `shader_overlay`.
/// Extracted every frame into the render world so toggling SSGI, universal PBR SSR, screen-space
/// wetness, or a live G-buffer debug view dynamically allocates or releases the 3 MRT targets.
#[derive(Resource, ExtractResource, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct SurfaceBufferLiveConsumers {
    pub ssgi: bool,
    pub ssr_universal: bool,
    pub wetness: bool,
    pub sss: bool,
    pub flashlight: bool,
    pub studio_inspect: bool,
    pub debug_view: Option<view::Channel>,
}

impl SurfaceBufferLiveConsumers {
    pub(crate) fn any_live(self) -> bool {
        self.ssgi
            || self.ssr_universal
            || self.wetness
            || self.sss
            || self.flashlight
            || self.studio_inspect
            || self.debug_view.is_some()
    }
}

/// Fast atomic mirror of [`SurfaceBufferLiveConsumers::any_live`] read by `graphics::apply`
/// (which sits at Bevy's 16-parameter limit) so live G-buffer consumers always ensure `Hdr` is on.
static LIVE_HDR_WANTED: AtomicBool = AtomicBool::new(false);
static LIVE_VRAM_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_VRAM_WIDTH: AtomicU32 = AtomicU32::new(0);
static LIVE_VRAM_HEIGHT: AtomicU32 = AtomicU32::new(0);
static LIVE_VRAM_SAMPLES: AtomicU32 = AtomicU32::new(0);

pub(crate) fn live_hdr_wanted() -> bool {
    LIVE_HDR_WANTED.load(Ordering::Relaxed)
}

pub(crate) fn live_vram_snapshot() -> (u64, u32, u32, u32) {
    (
        LIVE_VRAM_BYTES.load(Ordering::Relaxed),
        LIVE_VRAM_WIDTH.load(Ordering::Relaxed),
        LIVE_VRAM_HEIGHT.load(Ordering::Relaxed),
        LIVE_VRAM_SAMPLES.load(Ordering::Relaxed),
    )
}

fn sync_live_hdr_flag(live: Res<SurfaceBufferLiveConsumers>) {
    LIVE_HDR_WANTED.store(live.any_live(), Ordering::Relaxed);
}

/// The screen-space bounce light's kind derived from target 1's 8-bit material flags
/// (#8634, nvf_assets surface_buffer.wesl `KIND_*`, `nvf_surface_bounce`) [design].
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// No data: the sky (cleared), unlit/emissive, first-person, blended or transmissive shapes.
    NoData = 0,
    /// Grass, leaf cards and tree billboards (`FLAG_FOLIAGE`).
    Foliage = 1,
    /// Kept for a later writer.
    #[allow(dead_code)]
    Kept = 2,
    /// Every other opaque or alpha-tested lit surface (`FLAG_VALID`).
    Solid = 3,
}

#[cfg(test)]
impl Kind {
    pub(crate) fn of_flags(flags: u8) -> Kind {
        const FLAG_VALID: u8 = 1;
        const FLAG_FOLIAGE: u8 = 16;
        const FLAG_EMISSIVE: u8 = 32;
        const FLAG_FIRST_PERSON: u8 = 64;
        if (flags & FLAG_VALID) == 0 || (flags & (FLAG_FIRST_PERSON | FLAG_EMISSIVE)) != 0 {
            Kind::NoData
        } else if (flags & FLAG_FOLIAGE) != 0 {
            Kind::Foliage
        } else {
            Kind::Solid
        }
    }
}

/// Live VRAM footprint of the surface buffer's allocated render targets (updated in [`prepare`];
/// 0 when no view currently holds textures). Note: Vulkan render-target pool memory is already
/// counted automatically in `memory_budget::VramDomainBudget` via `pools.render_targets`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceBufferVram {
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub samples: u32,
}
/// Whether the buffer is asked for at the start: the reflections running (the row on with a
/// cube), the aid's force, or the developer view's.
#[cfg(test)]
pub(crate) fn asked_at_start(reflections: bool, aid: bool, view: bool) -> bool {
    SurfaceBufferConsumers { reflections, debug_aid: aid, debug_view: view, ..default() }.any()
}

/// Who reads the buffer, for the line: the reflection pass where it runs, the developer view
/// where its aid is set, else the aid's force alone.
#[cfg(test)]
pub(crate) fn readers(reflections: bool, view: bool) -> String {
    SurfaceBufferConsumers { reflections, debug_view: view, ..default() }.describe()
}

/// The start line, and the line when the decision changes. `size`: the view's main texture;
/// `samples`: its sample count; `readers`: [`readers`].
pub(crate) fn line(decision: Decision, size: Option<UVec2>, samples: u32, readers: &str) -> String {
    match decision {
        Decision::On => {
            let formats: Vec<String> = NVF_SURFACE_BUFFER_TARGETS.iter().map(|t| format!("{:?}", t.format)).collect();
            let case = if samples > 1 { format!("MSAA {samples}x with resolve") } else { "single-sample".to_string() };
            let size = match size {
                Some(s) => format!("{:.1} MB at {}x{}", bytes_at(s.x, s.y, samples) as f64 / 1e6, s.x, s.y),
                None => "the size not known yet".to_string(),
            };
            format!("surface buffer: on ({case}; targets {}; {size}; readers: {readers})", formats.join(", "))
        }
        Decision::Off(Why::NoReader) => "surface buffer: off: no reader".to_string(),
        Decision::Off(Why::SamplesUnsupported(n)) => format!("surface buffer: off: its formats cannot take {n}x multisampling on this adapter"),
        Decision::Off(Why::NotHdr) => "surface buffer: off: the view is not HDR".to_string(),
        Decision::Off(Why::NotPerspective) => "surface buffer: off: the view is not perspective".to_string(),
    }
}

pub(crate) struct SurfaceBufferPlugin;

impl Plugin for SurfaceBufferPlugin {
    fn build(&self, app: &mut App) {
        let forced = match asked(crate::dev_aids::var(AID).as_deref()) {
            Ok(on) => on,
            Err(warning) => {
                warn!("{warning}");
                false
            }
        };
        // The developer view puts the buffer on too: it has nothing to show without it.
        let shown = match view::asked(crate::dev_aids::var(view::AID).as_deref()) {
            Ok(shown) => shown,
            Err(warning) => {
                warn!("{warning}");
                None
            }
        };
        let reflections = reflect::running();
        let startup_consumers = SurfaceBufferConsumers { reflections, debug_aid: forced, debug_view: shown.is_some(), ..default() };
        app.init_resource::<SurfaceBufferLiveConsumers>()
            .add_plugins(ExtractResourcePlugin::<SurfaceBufferLiveConsumers>::default())
            .add_systems(PostUpdate, sync_live_hdr_flag);
        if !startup_consumers.any() {
            // Preserve the exact startup line when no startup reader is active (smoke tests rely
            // on it); live readers (SSGI, universal SSR, wetness, overlay debug views) still
            // attach dynamically on demand at zero idle cost.
            app.add_systems(Startup, || info!("{}", line(Decision::Off(Why::NoReader), None, 1, "")));
        }
        // The passes' shaders, loaded as `embedded://nvforever/<file>` (registered only where the
        // asset plugin is, as scope_view.rs does for minimal test apps).
        if app.world().contains_resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>() {
            bevy::asset::embedded_asset!(app, "surface_buffer_resolve.wesl");
            bevy::asset::embedded_asset!(app, "surface_buffer_view.wesl");
            bevy::asset::embedded_asset!(app, "surface_buffer_count.wesl");
            bevy::asset::embedded_asset!(app, "surface_reflections.wesl");
            bevy::asset::embedded_asset!(app, "surface_reflections_check.wesl");
            bevy::asset::embedded_asset!(app, "surface_reflections_downsample.wesl");
            bevy::asset::embedded_asset!(app, "surface_reflections_view.wesl");
            bevy::asset::embedded_asset!(app, "surface_ssr_pbr.wesl");
            bevy::asset::embedded_asset!(app, "surface_wetness.wesl");
            bevy::asset::embedded_asset!(app, "surface_skin_sss.wesl");
            bevy::asset::embedded_asset!(app, "surface_flashlight.wesl");
            bevy::asset::embedded_asset!(app, "live_studio_inspect.wesl");
        }
        ssr_pbr::build_main(app);
        wetness::build_main(app);
        skin_sss::build_main(app);
        flashlight_deferred::build_main(app);
        if let Some(channel) = shown {
            view::build_main(app, channel);
        }
        let pass = reflections.then(reflect::PassSettings::from_aids);
        if let Some(pass) = pass {
            reflect::build_main(app, pass);
        }
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .insert_resource(StartupConsumers(startup_consumers))
            .init_resource::<SurfaceBufferVram>()
            .add_systems(ExtractSchedule, extract)
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources));
        resolve::build(render_app);
        wetness::build_render(render_app);
        flashlight_deferred::build_render(render_app);
        skin_sss::build_render(render_app);
        ssr_pbr::build_render(render_app);
        if let Some(channel) = shown {
            view::build_render(render_app, channel);
        } else {
            view::build_live_render(render_app);
        }
        if let Some(pass) = pass {
            reflect::build_render(render_app, pass);
        }
    }
}

/// Startup consumers locked in at plugin build time (authored SSR + dev aids).
#[derive(Resource, Clone, Copy)]
struct StartupConsumers(SurfaceBufferConsumers);

/// Give the world camera's view the buffer, or take it away, by [`decide`]; inserted here at
/// extraction, so bevy_pbr sets the key bit the same frame. Says the decision when it changes.
#[allow(clippy::type_complexity)]
fn extract(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, &Camera, &Msaa, Has<Hdr>, &Projection), With<FlyCam>>>,
    with_buffer: Query<Entity, With<NvfSurfaceBuffer>>,
    adapter: Res<RenderAdapter>,
    startup: Res<StartupConsumers>,
    live: Option<Res<SurfaceBufferLiveConsumers>>,
    mut said: Local<Option<(Decision, u32)>>,
) {
    let live = live.as_deref().copied().unwrap_or_default();
    let combined = SurfaceBufferConsumers {
        reflections: startup.0.reflections,
        ssr_universal: live.ssr_universal,
        debug_aid: startup.0.debug_aid,
        debug_view: startup.0.debug_view || live.debug_view.is_some(),
        ssgi: live.ssgi,
        sss: startup.0.sss || live.sss,
        dlss_rr: startup.0.dlss_rr,
        wetness: live.wetness,
        flashlight: live.flashlight,
        studio_inspect: live.studio_inspect,
    };
    let asked = combined.any();
    // Avoid duplicating the startup "off: no reader" line on frame 1 when nothing is active.
    if said.is_none() && !startup.0.any() {
        *said = Some((Decision::Off(Why::NoReader), 0));
    }
    let mut wanted = Vec::new();
    for (entity, camera, msaa, hdr, projection) in &cameras {
        let samples = msaa.samples();
        let supported = samples_supported(samples, |format| adapter.get_texture_format_features(format));
        let decision = decide(asked, samples, supported, hdr, matches!(projection, Projection::Perspective(_)));
        let log_key = (decision, if decision == Decision::On { samples } else { 0 });
        // Said again when the sample count changes too: the case and the size are in the line.
        if *said != Some(log_key) {
            let readers = if asked { combined.describe() } else { String::new() };
            info!("{}", line(decision, camera.physical_target_size(), samples, &readers));
            *said = Some(log_key);
        }
        if decision == Decision::On {
            wanted.push(entity);
            if !with_buffer.contains(entity) {
                commands.entity(entity).try_insert(NvfSurfaceBuffer::default());
            }
        }
    }
    for entity in &with_buffer {
        if !wanted.contains(&entity) {
            commands.entity(entity).try_remove::<NvfSurfaceBuffer>();
        }
    }
}

/// A change in what a view holds while its camera comes and goes ([`held_change`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// The camera is off this frame and the view held textures: they are let go.
    Released,
    /// The camera is back after they were let go: they are made again.
    Back,
}

impl Held {
    /// The line, for `what` (whose textures).
    pub(crate) fn line(self, what: &str) -> String {
        match self {
            Held::Released => format!("{what}: the world camera is off: its textures released"),
            Held::Back => format!("{what}: the world camera is back: its textures made again"),
        }
    }
}

/// What changes this frame: `holds`, whether the view holds textures from an earlier frame;
/// `released`, whether they were let go for an earlier camera-off; `camera`, whether the view has
/// an extracted camera this frame. A camera off from the start (the main menu first) holds
/// nothing and says nothing.
pub(crate) fn held_change(holds: bool, released: bool, camera: bool) -> Option<Held> {
    match (camera, holds, released) {
        (false, true, _) => Some(Held::Released),
        (true, _, true) => Some(Held::Back),
        _ => None,
    }
}

/// The buffer's textures ([`descriptors`]) at the view's main texture's size and sample count
/// (under an upscaler the main pass draws a smaller rectangle of it, and the buffer is written
/// there alone). The texture cache keeps them from frame to frame; a new sample count asks for
/// other textures, and the ones no longer asked for are dropped by the cache. A view without an
/// extracted camera this frame (the camera off, or its window minimised: Bevy keeps its
/// `ViewTarget`) asks for none and drops its own, so the cache frees them; the component stays,
/// so the opaque pipelines keep their key bit and nothing is specialised again on its return. So
/// does a view still extracted that has no `ViewTarget` this frame (vendored bevy_render
/// `prepare_view_targets` takes it away while the window's swap-chain texture is not acquired:
/// Alt-Tab, a fullscreen switch), as reflect.rs `prepare` does: let go without a line (the lines
/// speak of the camera, which is still on) and made again without one when it is back (#8336;
/// until then the query left such a view out and its textures stayed held).
pub(crate) fn prepare(
    mut views: Query<(Option<&ViewTarget>, &mut NvfSurfaceBuffer, Has<ExtractedCamera>)>,
    mut textures: ResMut<TextureCache>,
    mut vram: ResMut<SurfaceBufferVram>,
    device: Res<RenderDevice>,
    mut released: Local<bool>,
) {
    let mut total_bytes = 0u64;
    let mut last_dims = (0u32, 0u32, 0u32);
    for (target, mut buffer, camera) in &mut views {
        if let Some(change) = held_change(!buffer.textures.is_empty(), *released, camera) {
            info!("{}", change.line("surface buffer"));
            *released = change == Held::Released;
        }
        let Some(target) = target.filter(|_| camera) else {
            buffer.textures.clear();
            continue;
        };
        let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
        let size = target.main_texture().size();
        buffer.textures = NVF_SURFACE_BUFFER_TARGETS
            .iter()
            .map(|t| {
                let (multisampled, resolved) = descriptors(t, size, samples);
                NvfSurfaceTexture {
                    multisampled: multisampled.map(|d| textures.get(&device, d)),
                    resolved: textures.get(&device, resolved),
                }
            })
            .collect();
        total_bytes += bytes_at(size.width, size.height, samples);
        last_dims = (size.width, size.height, samples);
    }
    vram.bytes = total_bytes;
    vram.width = last_dims.0;
    vram.height = last_dims.1;
    vram.samples = last_dims.2;
    LIVE_VRAM_BYTES.store(total_bytes, Ordering::Relaxed);
    LIVE_VRAM_WIDTH.store(last_dims.0, Ordering::Relaxed);
    LIVE_VRAM_HEIGHT.store(last_dims.1, Ordering::Relaxed);
    LIVE_VRAM_SAMPLES.store(last_dims.2, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::material::RenderPhaseType;
    use bevy::pbr::{
        check_views_need_specialization, nvf_drawn_in_main_opaque_pass, nvf_main_pass_phase, nvf_surface_buffer_fragment,
        nvf_surface_buffer_writes_off, MeshPipelineKey, ViewKeyCache, NVF_SURFACE_BUFFER_DEF,
    };
    use bevy::render::camera::DirtySpecializations;
    use bevy::render::render_resource::{ColorTargetState, ColorWrites, FragmentState, RenderPipelineDescriptor, TextureFormat};
    use bevy::render::sync_world::MainEntity;
    use bevy::render::view::{ExtractedView, RetainedViewEntity};
    use bevy::shader::ShaderDefVal;

    #[test]
    fn the_aid_asks_with_1_alone() {
        assert_eq!(asked(None), Ok(false));
        assert_eq!(asked(Some("")), Ok(false));
        assert_eq!(asked(Some("0")), Ok(false));
        assert_eq!(asked(Some("1")), Ok(true));
        assert_eq!(asked(Some(" 1 ")), Ok(true));
        assert!(asked(Some("on")).is_err());
    }

    /// The row running (with a cube) asks for the buffer; the aids force it as before.
    #[test]
    fn the_row_or_an_aid_asks() {
        assert!(!asked_at_start(false, false, false), "the row off (every preset) and no aid: off");
        assert!(asked_at_start(true, false, false), "the row on with a cube: on in a release build too");
        assert!(asked_at_start(false, true, false), "the aid forces it");
        assert!(asked_at_start(false, false, true), "the developer view forces it");
        assert_eq!(readers(true, false), "the screen-space reflections");
        assert_eq!(readers(true, true), format!("the screen-space reflections and the developer view ({})", view::AID));
        assert_eq!(readers(false, false), format!("none, forced by the developer aid {AID}"));
    }

    #[test]
    fn decides_per_view() {
        assert_eq!(decide(false, 1, true, true, true), Decision::Off(Why::NoReader), "nothing asked: off whatever the view");
        assert_eq!(decide(true, 1, true, true, true), Decision::On);
        assert_eq!(decide(true, 4, true, true, true), Decision::On, "multisampled views get it too");
        assert_eq!(decide(true, 8, true, true, true), Decision::On);
        assert_eq!(decide(true, 8, false, false, false), Decision::Off(Why::SamplesUnsupported(8)), "the formats are said first");
        assert_eq!(decide(true, 1, true, false, true), Decision::Off(Why::NotHdr));
        assert_eq!(decide(true, 4, true, true, false), Decision::Off(Why::NotPerspective));
    }

    /// The two targets keep sample 0 (`FirstSample`): drawing with the sample count is enough,
    /// no resolve of the format is needed.
    #[test]
    fn the_samples_need_drawing_and_resolving() {
        let with = |flags: TextureFormatFeatureFlags| move |_| TextureFormatFeatures { allowed_usages: TextureUsages::all(), flags };
        let x4 = TextureFormatFeatureFlags::MULTISAMPLE_X4;
        let resolve = TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE;
        assert!(NVF_SURFACE_BUFFER_TARGETS.iter().all(|t| t.resolve == NvfSurfaceResolve::FirstSample));
        assert!(samples_supported(1, with(TextureFormatFeatureFlags::empty())), "one sample needs nothing");
        assert!(samples_supported(4, with(x4 | resolve)));
        assert!(samples_supported(4, with(x4)), "sample 0 is kept by a pass of our own, not the format's resolve");
        assert!(!samples_supported(8, with(x4 | resolve)), "no 8x");
        assert!(samples_supported(8, with(TextureFormatFeatureFlags::MULTISAMPLE_X8)));
    }

    /// One line each way: let go when the camera goes off, made again when it is back; nothing
    /// while it stays as it was.
    #[test]
    fn the_held_lines() {
        assert_eq!(held_change(true, false, true), None, "held, the camera on: as every frame");
        assert_eq!(held_change(false, false, true), None, "the first frame: nothing held yet, nothing let go");
        assert_eq!(held_change(false, false, false), None, "the camera off from the start: nothing to let go");
        assert_eq!(held_change(true, false, false), Some(Held::Released));
        assert_eq!(held_change(false, true, false), None, "already released");
        assert_eq!(held_change(false, true, true), Some(Held::Back));
    }

    /// A view still extracted without its `ViewTarget` this frame (the swap-chain texture not
    /// acquired) is still visited, so its textures are let go (#8336): the query takes the target
    /// as optional, and a view without one clears its textures as a camera-off does.
    #[test]
    fn a_view_without_its_target_lets_its_textures_go() {
        let source = include_str!("surface_buffer.rs").replace("\r\n", "\n");
        let start = source.find("pub(crate) fn prepare(").expect("prepare");
        let body = &source[start..start + source[start..].find("\n}\n").expect("prepare's end")];
        assert!(body.contains("Query<(Option<&ViewTarget>, &mut NvfSurfaceBuffer, Has<ExtractedCamera>)>"), "{body}");
        assert!(body.contains("let Some(target) = target.filter(|_| camera) else {\n            buffer.textures.clear();\n            continue;\n        };"), "{body}");
        assert_eq!(Held::Released.line("surface buffer"), "surface buffer: the world camera is off: its textures released");
        assert_eq!(Held::Back.line("surface buffer"), "surface buffer: the world camera is back: its textures made again");
    }

    #[test]
    fn the_lines() {
        assert_eq!(line(Decision::Off(Why::NoReader), None, 1, ""), "surface buffer: off: no reader");
        assert_eq!(line(Decision::Off(Why::SamplesUnsupported(8)), None, 8, ""), "surface buffer: off: its formats cannot take 8x multisampling on this adapter");
        let on = line(Decision::On, Some(UVec2::new(1920, 1080)), 1, "the screen-space reflections");
        assert_eq!(on, "surface buffer: on (single-sample; targets Rgb10a2Unorm, Rgba8Unorm, Rgba8Unorm; 24.9 MB at 1920x1080; readers: the screen-space reflections)");
        let on = line(Decision::On, Some(UVec2::new(1920, 1080)), 4, "the screen-space reflections");
        assert!(on.starts_with("surface buffer: on (MSAA 4x with resolve; targets Rgb10a2Unorm, Rgba8Unorm, Rgba8Unorm; 124.4 MB at 1920x1080;"), "{on}");
    }

    #[test]
    fn consumer_registry_tracks_readers() {
        let none = SurfaceBufferConsumers::default();
        assert!(!none.any());
        let future = SurfaceBufferConsumers { reflections: true, ssgi: true, dlss_rr: true, ..default() };
        assert!(future.any());
        assert_eq!(future.describe(), "the screen-space reflections, SSGI, and DLSS Ray Reconstruction");
    }

    /// Three 4-byte targets (Rgb10a2Unorm, Rgba8Unorm, Rgba8Unorm = 12 bytes a sample together):
    /// the samples, plus a resolve texture past one sample.
    #[test]
    fn bytes_per_resolution() {
        assert_eq!(NVF_SURFACE_BUFFER_TARGETS.len(), 3);
        assert_eq!(TextureFormat::Rgb10a2Unorm.block_copy_size(None), Some(4));
        assert_eq!(TextureFormat::Rgba8Unorm.block_copy_size(None), Some(4));
        let (hd, uhd) = (1920 * 1080u64, 3840 * 2160u64);
        assert_eq!(bytes_at(1920, 1080, 1), 12 * hd); // 24.9 MB
        assert_eq!(bytes_at(3840, 2160, 1), 12 * uhd); // 99.5 MB
        assert_eq!(bytes_at(1920, 1080, 2), 12 * hd * 3); // 74.6 MB
        assert_eq!(bytes_at(1920, 1080, 4), 12 * hd * 5); // 124.4 MB
        assert_eq!(bytes_at(3840, 2160, 4), 12 * uhd * 5); // 497.7 MB
        assert_eq!(bytes_at(1920, 1080, 8), 12 * hd * 9); // 223.9 MB
        assert_eq!(bytes_at(3840, 2160, 8), 12 * uhd * 9); // 895.8 MB
    }

    /// A single-sample view: one texture a target, drawn into and bound by readers. A
    /// multisampled view: the attachment with the view's sample count, stored and bound by the
    /// first-sample resolve, and a single-sample texture of the same size and format that the
    /// resolve draws and readers bind.
    #[test]
    fn target_descriptors_per_sample_count() {
        let size = Extent3d { width: 1280, height: 720, depth_or_array_layers: 1 };
        for target in NVF_SURFACE_BUFFER_TARGETS {
            let (none, single) = descriptors(target, size, 1);
            assert!(none.is_none());
            assert_eq!((single.sample_count, single.size, single.format), (1, size, target.format));
            assert_eq!(single.usage, TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING);
            for samples in [2, 4, 8] {
                let (multisampled, resolved) = descriptors(target, size, samples);
                let multisampled = multisampled.expect("an attachment with the view's samples");
                assert_eq!((multisampled.sample_count, multisampled.size, multisampled.format), (samples, size, target.format));
                assert_eq!(multisampled.usage, TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING, "drawn into, then read by the resolve");
                assert_eq!(resolved, single, "the resolve texture is the single-sample view's texture");
            }
        }
    }

    /// The list of targets and `FragmentOutput`'s members under the def agree: one
    /// `nvf_surface_<n>` member a target, at locations 1, 2, ... in the list's order; and the
    /// first-person shapes' own output struct (nvf-assets nif_material.wesl) has the same members.
    #[test]
    fn the_targets_match_forward_io() {
        for (file, start_at) in [
            (include_str!("../../vendor/bevy_pbr/src/render/forward_io.wesl"), "struct FragmentOutput {"),
            (include_str!("../../nvf-assets/src/nif_material.wesl"), "struct FirstPersonOutput {"),
        ] {
            let source = file.replace("\r\n", "\n");
            let start = source.find(start_at).expect(start_at);
            let body = &source[start..start + source[start..].find("\n}").expect("its end")];
            let lines: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.starts_with("//")).collect();
            let members: Vec<&str> = lines.iter().copied().filter(|l| l.contains("nvf_surface_")).collect();
            assert_eq!(members.len(), NVF_SURFACE_BUFFER_TARGETS.len(), "{start_at} {members:?}");
            for (n, member) in members.iter().enumerate() {
                assert_eq!(*member, format!("@location({}) nvf_surface_{n}: vec4<f32>,", n + 1));
                let at = lines.iter().position(|l| l == member).unwrap();
                assert_eq!(lines[at - 1], format!("@if({NVF_SURFACE_BUFFER_DEF})"), "the member is under the def");
            }
        }
        for (n, target) in NVF_SURFACE_BUFFER_TARGETS.iter().enumerate() {
            assert_eq!(target.label, format!("nvf_surface_{n}"));
        }
        // The encoding's formats (nvf-assets surface_buffer.wesl): 10-10-10-2 for the normal,
        // roughness and mark, 8 bits a channel for weight + flags, and 8 bits a channel for
        // approximate sRGB albedo + metallic.
        assert_eq!(NVF_SURFACE_BUFFER_TARGETS[0].format, TextureFormat::Rgb10a2Unorm);
        assert_eq!(NVF_SURFACE_BUFFER_TARGETS[1].format, TextureFormat::Rgba8Unorm);
        assert_eq!(NVF_SURFACE_BUFFER_TARGETS[2].format, TextureFormat::Rgba8Unorm);
    }

    /// The bounce light's kind (#8634): derived from target 1's 8-bit material flags.
    #[test]
    fn the_bounce_kind_matches_the_shader() {
        let shader = include_str!("../../nvf-assets/src/surface_buffer.wesl").replace("\r\n", "\n");
        for (name, kind) in [("KIND_NONE", Kind::NoData), ("KIND_FOLIAGE", Kind::Foliage), ("KIND_SOLID", Kind::Solid)] {
            assert!(shader.contains(&format!("const {name}: u32 = {}u;", kind as u8)), "{name}");
        }
        assert!(shader.contains("fn nvf_surface_1_with_flags(w: vec3<f32>, flags: u32) -> vec4<f32>"));
        assert!(shader.contains("fn nvf_surface_bounce(t1: vec4<f32>) -> u32"));
        assert_eq!(Kind::of_flags(0), Kind::NoData);
        assert_eq!(Kind::of_flags(1), Kind::Solid);
        assert_eq!(Kind::of_flags(1 | 16), Kind::Foliage);
        assert_eq!(Kind::of_flags(1 | 32), Kind::NoData);
        assert_eq!(Kind::of_flags(1 | 64), Kind::NoData);
        assert_eq!(Kind::of_flags(1 | 128), Kind::Solid);
    }

    fn fragment(key: MeshPipelineKey) -> (Vec<ShaderDefVal>, Vec<Option<ColorTargetState>>) {
        let mut defs = vec![ShaderDefVal::from("VERTEX_UVS")];
        let mut targets = vec![Some(ColorTargetState { format: TextureFormat::Rgba16Float, blend: None, write_mask: ColorWrites::ALL })];
        nvf_surface_buffer_fragment(key, &mut defs, &mut targets);
        (defs, targets)
    }

    /// Off: no def, no target, the pipeline Bevy made. On: the def and one target a list entry.
    #[test]
    fn the_bit_adds_the_targets_and_the_def_and_nothing_without_it() {
        let (defs, targets) = fragment(MeshPipelineKey::empty() | MeshPipelineKey::NVF_RT_EFFECTS | MeshPipelineKey::DEPTH_PREPASS);
        assert_eq!(defs, vec![ShaderDefVal::from("VERTEX_UVS")]);
        assert_eq!(targets.len(), 1);

        let (defs, targets) = fragment(MeshPipelineKey::NVF_SURFACE_BUFFER);
        assert_eq!(defs, vec![ShaderDefVal::from("VERTEX_UVS"), ShaderDefVal::from(NVF_SURFACE_BUFFER_DEF)]);
        assert_eq!(targets.len(), 1 + NVF_SURFACE_BUFFER_TARGETS.len());
        for (target, want) in targets[1..].iter().zip(NVF_SURFACE_BUFFER_TARGETS) {
            assert_eq!(target, &Some(ColorTargetState { format: want.format, blend: None, write_mask: ColorWrites::ALL }));
        }
    }

    /// The opt-out (no caller since the first-person shapes write "no data" themselves) keeps the
    /// targets (a pipeline names every attachment of its pass) and writes none of them; the main
    /// target is untouched, and without the bit nothing changes.
    #[test]
    fn writes_off_keeps_the_targets_unwritten() {
        let descriptor = |key| {
            let (shader_defs, targets) = fragment(key);
            RenderPipelineDescriptor { fragment: Some(FragmentState { shader_defs, targets, ..default() }), ..default() }
        };
        let mut on = descriptor(MeshPipelineKey::NVF_SURFACE_BUFFER);
        nvf_surface_buffer_writes_off(&mut on, MeshPipelineKey::NVF_SURFACE_BUFFER);
        let targets = &on.fragment.as_ref().unwrap().targets;
        assert_eq!(targets.len(), 1 + NVF_SURFACE_BUFFER_TARGETS.len());
        assert_eq!(targets[0].as_ref().unwrap().write_mask, ColorWrites::ALL);
        assert!(targets[1..].iter().all(|t| t.as_ref().unwrap().write_mask == ColorWrites::empty()));

        let mut off = descriptor(MeshPipelineKey::empty());
        let before = off.fragment.as_ref().unwrap().targets.clone();
        nvf_surface_buffer_writes_off(&mut off, MeshPipelineKey::empty());
        assert_eq!(off.fragment.as_ref().unwrap().targets, before);
    }

    /// The phase rule the specialization and the queue share (plan of #6151, risk 3): only what
    /// the main opaque pass draws keeps the bit.
    #[test]
    fn only_opaque_phases_keep_the_bit() {
        use RenderPhaseType::*;
        let drawn = |alpha, phase, transmission| nvf_drawn_in_main_opaque_pass(nvf_main_pass_phase(alpha, phase, transmission));
        for transmission in [false, true] {
            assert!(drawn(AlphaMode::Opaque, Opaque, transmission));
            assert!(drawn(AlphaMode::AlphaToCoverage, Opaque, transmission));
            assert!(drawn(AlphaMode::Mask(0.5), AlphaMask, transmission));
            for alpha in [AlphaMode::Blend, AlphaMode::Premultiplied, AlphaMode::Add, AlphaMode::Multiply] {
                assert!(!drawn(alpha, Transparent, transmission), "{alpha:?}");
            }
        }
        // A material that reads the transmission texture or renders before transmission (water,
        // refracting shapes, marks under them) is transmissive on a view with
        // `ScreenSpaceTransmission` (every Camera3d, nvf-assets nif_material.rs) ...
        assert!(!drawn(AlphaMode::Opaque, Transmissive, true));
        assert!(!drawn(AlphaMode::Blend, Transmissive, true));
        // ... and drawn by its alpha mode on a view without it.
        assert!(drawn(AlphaMode::Opaque, Transmissive, false));
        assert!(!drawn(AlphaMode::Blend, Transmissive, false));
    }

    fn extracted(view: RetainedViewEntity) -> ExtractedView {
        ExtractedView {
            retained_view_entity: view,
            clip_from_view: Mat4::IDENTITY,
            world_from_view: GlobalTransform::default(),
            clip_from_world: None,
            target_format: TextureFormat::Rgba16Float,
            viewport: UVec4::ZERO,
            color_grading: default(),
            invert_culling: false,
        }
    }

    /// The buffer's bit is bit 35, followed by skylighting (mesh.rs `LAST_FLAG`, which the packed fields
    /// start above: bits 37 to 57), and every packed field keeps the values put in it with every flag
    /// set, the bit included.
    #[test]
    fn surface_and_skylighting_are_distinct_below_the_packed_fields() {
        assert_eq!(MeshPipelineKey::NVF_SURFACE_BUFFER.bits(), 1 << 35);
        assert_eq!(MeshPipelineKey::NVF_SKYLIGHTING.bits(), 1 << 36);
        assert_eq!(MeshPipelineKey::LAST_FLAG, MeshPipelineKey::NVF_SKYLIGHTING);
        let flags = MeshPipelineKey::from_bits_retain((MeshPipelineKey::LAST_FLAG.bits() << 1) - 1);
        assert_eq!(flags.bits() & MeshPipelineKey::ALL_RESERVED_BITS.bits(), 0, "flags below the fields");
        assert_eq!(MeshPipelineKey::ALL_RESERVED_BITS.bits().trailing_zeros(), 37, "the fields start right above the bit");
        assert!(MeshPipelineKey::ALL_RESERVED_BITS.bits() < 1 << 58, "the fields end at bit 57, below the base mesh key's");
        let fields = [
            MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE,
            MeshPipelineKey::TONEMAP_METHOD_PBR_NEUTRAL,
            MeshPipelineKey::SHADOW_FILTER_METHOD_TEMPORAL,
            MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC,
            MeshPipelineKey::SCREEN_SPACE_SPECULAR_TRANSMISSION_ULTRA,
        ];
        for samples in [1, 2, 4, 8] {
            for format in [TextureFormat::Rgba16Float, TextureFormat::Bgra8UnormSrgb, TextureFormat::Rg11b10Ufloat] {
                let key = fields.iter().fold(flags | MeshPipelineKey::from_msaa_samples(samples) | MeshPipelineKey::from_target_format(format), |k, f| k | *f);
                assert_eq!((key.msaa_samples(), key.target_format()), (samples, format));
                assert_eq!(key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS), fields[0]);
                assert_eq!(key.intersection(MeshPipelineKey::TONEMAP_METHOD_RESERVED_BITS), fields[1]);
                assert_eq!(key.intersection(MeshPipelineKey::SHADOW_FILTER_METHOD_RESERVED_BITS), fields[2]);
                assert_eq!(key.intersection(MeshPipelineKey::VIEW_PROJECTION_RESERVED_BITS), fields[3]);
                assert_eq!(key.intersection(MeshPipelineKey::SCREEN_SPACE_SPECULAR_TRANSMISSION_RESERVED_BITS), fields[4]);
                assert!(key.contains(flags), "every flag kept");
            }
        }
    }

    /// bevy_pbr's view key takes the bit from the component, whatever the view's sample count,
    /// and a view without the component has the key it had without this module.
    #[test]
    fn the_view_key_has_the_bit_with_the_component() {
        let mut world = World::new();
        let spawn = |world: &mut World, msaa: Msaa, buffer: bool| {
            let view = RetainedViewEntity::new(MainEntity::from(world.spawn_empty().id()), None, 0);
            let mut entity = world.spawn((extracted(view), msaa));
            if buffer {
                entity.insert(NvfSurfaceBuffer::default());
            }
            view
        };
        let plain = spawn(&mut world, Msaa::Off, false);
        let with = spawn(&mut world, Msaa::Off, true);
        let multisampled = spawn(&mut world, Msaa::Sample4, true);
        let plain_multisampled = spawn(&mut world, Msaa::Sample4, false);
        world.init_resource::<ViewKeyCache>();
        world.init_resource::<DirtySpecializations>();
        world.run_system_cached(check_views_need_specialization).unwrap();
        let key = |view| world.resource::<ViewKeyCache>()[&view];
        assert!(!key(plain).contains(MeshPipelineKey::NVF_SURFACE_BUFFER));
        assert_eq!(key(with), key(plain) | MeshPipelineKey::NVF_SURFACE_BUFFER);
        assert!(!key(plain_multisampled).contains(MeshPipelineKey::NVF_SURFACE_BUFFER));
        assert_eq!(key(multisampled), key(plain_multisampled) | MeshPipelineKey::NVF_SURFACE_BUFFER, "a multisampled view takes it too");
        assert_eq!(key(multisampled).msaa_samples(), 4, "with its sample count, which every attachment's pipeline state shares");
    }
}
