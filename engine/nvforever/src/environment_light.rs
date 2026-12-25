//! The views' environment light (#6467 slice 1; docs/design/graphics-enhanced.md §3.29)
//! [design]: which (diffuse, specular) pair of cubes Bevy's `EnvironmentMapLight` holds on each
//! view and light probe, and at what intensity. This module is the component's one writer: no
//! other code inserts, changes or removes it on a view or probe (the source test
//! `no_other_file_writes_the_light` reads every file of nvforever and nvf_assets for it; what
//! it cannot see is listed in its notes, a clone of a light read elsewhere and inserted
//! foremost; Bevy's own insert on scene_cube.rs's filter entities is in vendor/, and they are
//! no view). NVForever's
//! own rendering: the original draws no image-based light and no ambient reflection
//! (docs/design/layer3.md); nothing here describes it.
//!
//! - **The table** ([`table`]): for a view, by the run's lighting, the view's kind, the run's
//!   rows and whether the mount has a reflecting set ([`Key`]), the pairs it may hold in order
//!   of preference; the first one available in the frame is the one given, and an empty row
//!   means no light. The rows are what the five writers of the light before this module did
//!   between them (physical_ibl.rs `update_physical_ibl`, nvf_assets reflection_cube.rs
//!   `attach_lights`, reflection_sky.rs's removal of an inherited light, scene_cube.rs's binds
//!   and fall-backs, and through `attach_lights` the room probes'), written down as data, so
//!   slice 1 changed no picture; slice 3a adds the scene capture under Physical lighting (two
//!   rows, marked below):
//!   - with the display-value lighting the world camera holds the synthetic cube (black
//!     diffuse, the cube's specular) where reflections are on ([`Key::on`]), the scene capture
//!     in its place where the scene cube is installed, and nothing otherwise; a room probe
//!     holds its own cube; the water mirror, a scope's lens, mod RTT cameras and the capture camera hold none;
//!   - under Physical lighting the world camera, the water mirror, mod RTT cameras and a scope's lens hold the
//!     sky's diffuse and specular cubes (physical_ibl.rs); with reflections on the world
//!     camera's synthetic specular is paired beside the sky's diffuse once some fill of it is
//!     on the GPU (#5367, #6124, #6954); where the scene cube is installed the bound capture
//!     takes the synthetic specular's place beside the sky's diffuse (slice 3a), so only the
//!     specular is replaced; no room probe exists there (reflection_sky.rs `produce`);
//!   - under Physical lighting the capture camera holds the sky's own pair (slice 3a), so the
//!     scene it draws takes the sky's light as the main view does; no row of the capture
//!     camera holds the synthetic cube or a capture, in either lighting, and it carries no
//!     `ReflectionCube`, so a capture never sees itself. Authored metals in the capture
//!     reflect the sky's specular cube under Physical lighting; with the display-value
//!     lighting the camera has no light and their metallic is held at 0 there [design];
//!   - a view with a cube of its own and no other part (the reflection field's camera A,
//!     nvf_assets pbr_field/reflect.rs) holds that cube in either lighting.
//! - **Intensity** ([`intensity`]): `light_unit()`, the synthetic cube's unit (nvf_assets
//!   `ReflectionCube`, "Units"), on every pair holding a cube's specular; the sky's own pair
//!   takes the visual preset's scale, bounded at 1 ([`view_ibl_intensity`]), except on the
//!   capture camera, which keeps `light_unit()` under every preset [design: the unit of the
//!   world camera whose cube is paired, the state a capture starts from, so the captured
//!   scene's ambient is what the main view's surfaces get; a choice, not a guarantee: after
//!   a fall-back whose synthetic fill is not yet on the GPU the world camera can hold the
//!   sky's pair at the preset's scale while faces still draw at the unit]. A view's intensity
//!   is written only past a thousandth of it, or whenever it differs where the target is
//!   `light_unit()` itself ([`ibl_intensity_needs_write`]).
//! - **Units of a bound capture**: a captured texel is what the light loop computes for the
//!   surface times the capture camera's `view.exposure`, and the capture camera and the world
//!   camera both keep Bevy's default `Exposure` (nothing inserts another); bound at
//!   `light_unit()` = 1 / that exposure, a mirror writes what the main view writes for the
//!   same surface before tone mapping, in either lighting, with no gain correction [design:
//!   the arithmetic, term by term; the per-view differences of the capture under Physical
//!   lighting are listed in scene_cube.rs's module notes, "Units"]. The synthetic cube under
//!   Physical lighting is not in those units: its texels are display values with the
//!   directional light's gain divided out (reflection_sky.rs `directional`), so a switch
//!   between it and a capture (a room's first capture, every fall-back; both instant, as
//!   with the display-value lighting) can show as a step in brightness [hypothesis on its
//!   size: not measured].
//! - **When a pair is available** ([`Avail`], decided each frame in PostUpdate):
//!   - the sky's own pair: the sky's cubes published ([`SkyLight`], physical_ibl.rs) and the
//!     view a 3D camera;
//!   - the sky's diffuse with the synthetic specular: the sky's cubes, the reflection gate
//!     installed (nvforever lights.rs) and some fill of the view's cube on the GPU
//!     (`ReflectionCube::on_gpu`, #6954: a refill or a fade keeps the pair);
//!   - the synthetic pair: the gate installed and the view's cube's last fill on the GPU
//!     (`ReflectionCube::ready`), or the cube shown on the view before ([`EnvironmentLight`]'s
//!     latch, kept until the view's cube is another or the view goes): a view keeps its cube
//!     through a refill, and a fall-back from the scene capture shows the synthetic cube
//!     whether or not its refill is written, as before. Deliberately as main: the latch is set
//!     when the capture is shown too, on the cube the view holds then, which may not be
//!     uploaded yet (a cube replaced under a bound capture), and a fall-back then shows that
//!     cube, as main's scene_cube.rs `drive` did by inserting `ReflectionCube::light()` at its
//!     blend-failure and room-change fall-backs whatever the cube's state. So a view never draws
//!     with an empty cube on its first attach; after a capture it holds no more than main did;
//!   - the scene capture: the view has a cube and the capture is bound on it
//!     ([`CapturedLight`], scene_cube.rs);
//!   - the sky's diffuse with the scene capture (Physical lighting): the sky's cubes, the
//!     reflection gate installed, a cube on the view and the capture bound on it. The gate is
//!     required: without its pairing edit (lights.rs, `NVF_LIGHTS_PAIRING`) every fragment
//!     adds the view's specular, so every surface would mirror the scene; with it only the
//!     authored fragments that opt in read it, as for the synthetic specular.
//! - **Writing** ([`write_lights`], the one system that inserts, changes or removes the
//!   component on a view or probe): no pair, the light removed; a pair on a view without a
//!   light, inserted; otherwise only the fields that differ are assigned, so a frame that keeps
//!   the light does not mark it changed. The producers publish what they have instead:
//!   physical_ibl.rs the sky's cubes and the preset's scale ([`SkyLight`], Update),
//!   scene_cube.rs the bound capture ([`CapturedLight`], PostUpdate, in
//!   [`EnvironmentLightSystems::Publish`]); the synthetic cubes publish themselves as their
//!   `ReflectionCube` component.
//! - **Log**: `reflection cube: attached to <view> (generation <n>, intensity <v>)` when a
//!   view without a light is given the synthetic pair, and `...; paired with physical diffuse
//!   IBL)` when the synthetic specular takes the sky's beside the sky's diffuse, not when it
//!   comes back after a scene capture ([`tells_pairing`]; the lines of nvf_assets
//!   `attach_lights` before); `physical PBR: the sky's image-based light is
//!   attached to a world camera` once, at the first insert of the sky's diffuse (physical_ibl.rs's
//!   line before); the reflection gate's error once when it failed and a view has a cube;
//!   `environment light: <view> <entity>: diffuse <d>, specular <s>, intensity <v> (was ...)`
//!   at each change of a view's pair (info for the world camera, debug for the others, a lens
//!   being made at every raise); `environment light summary: ...` at exit.

use bevy::light::EnvironmentMapLight;
use bevy::prelude::*;
use nvf_assets::reflection_cube::{GateState, ReflectionCube};
use std::collections::HashMap;

use crate::fly::FlyCam;
use crate::codemod_render_fx::CodemodRttCamera;
use crate::reflection::ReflectionCamera;
use crate::reflection_sky::room_probes::RoomProbe;
use crate::scene_cube::SceneCubeCamera;
use crate::scope_view::LensCamera;
use crate::sky::light_unit;

/// The run's lighting (graphics-enhanced.md §3.25), fixed at the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Lighting {
    /// The display-value lighting, the default.
    Display,
    /// The Physical lighting row.
    Physical,
}

/// What a view is to the table (module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ViewKind {
    /// The world camera (`FlyCam`).
    World,
    /// A 3D scope's lens camera (scope_view.rs `LensCamera`).
    Scope,
    /// A Code Mod render-to-texture camera.
    ModRtt,
    /// The water mirror's camera (reflection.rs `ReflectionCamera`).
    WaterMirror,
    /// The scene cube's capture camera (scene_cube.rs `SceneCubeCamera`).
    SceneCapture,
    /// A room's light probe (reflection_sky/room_probes.rs `RoomProbe`).
    RoomProbe,
    /// Any other entity with a reflection cube of its own (the reflection field's camera A).
    OwnCube,
}

/// The run's rows the table reads, fixed at the start (main.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Rows {
    /// Reflections on authored materials not Off.
    pub reflections: bool,
    /// Authored materials on.
    pub authored: bool,
    /// The scene cube installed (scene_cube.rs `run_mode` some: the row's Scene or the
    /// developer aid).
    pub scene: bool,
}

/// One row's key (module notes, "The table").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub lighting: Lighting,
    pub view: ViewKind,
    pub rows: Rows,
    /// The mount has an authored set with an `_orm` (nvf_assets
    /// `authored::mount_has_reflecting_sets`), fixed at the start. Asked only under Physical
    /// lighting (main.rs): with the display-value lighting it is taken as true, since every
    /// pair the table gives there holds the synthetic cube or a capture bound in its place,
    /// and reflection_sky.rs makes that cube only where the mount has such a set (`decide`).
    pub reflecting_sets: bool,
}

impl Key {
    /// Reflections on: both rows and a reflecting set in the mount, the case in which the world
    /// camera gets a synthetic cube in either lighting (reflection_sky.rs `run_switch` and
    /// `decide`).
    pub(crate) fn on(&self) -> bool {
        self.rows.reflections && self.rows.authored && self.reflecting_sets
    }
}

/// A light's diffuse cube.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Diffuse {
    /// The synthetic pair's black 1x1 cube (nvf_assets `ReflectionCube::diffuse`): the ambient
    /// stays the game's flat colour.
    Black,
    /// The sky's diffuse cube (physical_ibl.rs).
    Sky,
}

/// A light's specular cube.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Specular {
    /// The sky's specular cube (physical_ibl.rs).
    Sky,
    /// The view's own synthetic cube (nvf_assets `ReflectionCube::specular`; reflection_sky.rs
    /// fills the world camera's and the room probes').
    Analytic,
    /// The scene capture's shown cube (scene_cube.rs).
    Captured,
}

/// A (diffuse, specular) pair.
pub(crate) type Pair = (Diffuse, Specular);

/// The pairs a view may hold, in order of preference (module notes, "The table"); empty: no
/// light.
pub(crate) fn table(key: Key) -> &'static [Pair] {
    use Diffuse::{Black, Sky};
    use Lighting::{Display, Physical};
    use ViewKind::*;
    let on = key.on();
    match (key.lighting, key.view) {
        (_, OwnCube) => &[(Black, Specular::Analytic)],
        (Display, World) if !on => &[],
        (Display, World) if key.rows.scene => &[(Black, Specular::Captured), (Black, Specular::Analytic)],
        (Display, World) => &[(Black, Specular::Analytic)],
        (Display, RoomProbe) if on => &[(Black, Specular::Analytic)],
        (Display, RoomProbe | Scope | ModRtt | WaterMirror | SceneCapture) => &[],
        // The last pair holds only before the sky's first rebuild, which the first frame makes;
        // no black pair with the capture is added: a capture is shown only beside the sky's
        // diffuse (slice 3a).
        (Physical, World) if on && key.rows.scene => &[(Sky, Specular::Captured), (Sky, Specular::Analytic), (Sky, Specular::Sky), (Black, Specular::Analytic)],
        (Physical, World) if on => &[(Sky, Specular::Analytic), (Sky, Specular::Sky), (Black, Specular::Analytic)],
        (Physical, World | Scope | ModRtt | WaterMirror) => &[(Sky, Specular::Sky)],
        // The capture camera exists only where the scene cube is installed (scene_cube.rs
        // `run_mode`), so its row asks nothing of the rows (slice 3a).
        (Physical, SceneCapture) => &[(Sky, Specular::Sky)],
        // No room probe exists under Physical lighting (reflection_sky.rs `produce`).
        (Physical, RoomProbe) => &[],
    }
}

/// The intensity of `pair` on a `view` and whether it is exact ([`view_ibl_intensity`]): the
/// sky's own pair takes the visual preset's `scale`, except on the capture camera; every pair
/// holding a cube's specular, and the capture camera's, `light_unit()` (module notes,
/// "Intensity").
pub(crate) fn intensity(view: ViewKind, pair: Pair, scale: f32) -> (f32, bool) {
    view_ibl_intensity(scale, pair != (Diffuse::Sky, Specular::Sky) || view == ViewKind::SceneCapture)
}

/// The intensity of a view's environment map light, and whether it is exact (the
/// unscaled `light_unit()`, for [`ibl_intensity_needs_write`]). A view whose reflection cube is
/// paired keeps `light_unit()`, the cube's own unit (nvf_assets `ReflectionCube`, "Units"): the
/// visual preset's `sky`/`ambient` scale is not applied to it, so the cube's reflections keep
/// their calibration (review of #6124). Bevy's `EnvironmentMapLight` has one intensity for its
/// diffuse and specular maps, so on that view the sky's diffuse cube stays unscaled too. Every
/// other view takes the preset's scale, but no more than [`UNPAIRED_IBL_SCALE_MAX`]: a preset
/// may dim the sky's light there, never raise it past what a paired view holds [design].
pub(crate) fn view_ibl_intensity(scale: f32, paired: bool) -> (f32, bool) {
    let scale = if paired { 1.0 } else { scale.min(UNPAIRED_IBL_SCALE_MAX) };
    if scale == 1.0 {
        (light_unit(), true)
    } else {
        (light_unit() * scale, false)
    }
}

/// The most a visual preset's `sky × ambient` scale (physical_ibl.rs `ibl_preset_scale`, up to
/// 4) raises the sky's image-based light on a view without a paired reflection cube: 1, the
/// unit a paired view keeps under every preset ([`view_ibl_intensity`]). Without a material
/// pack (or without one with `_orm` sets) no cube pairs, and under Physical lighting this light
/// is the whole fill on every surface, with no pack occlusion map to hold it back: a scale
/// of 2 to 4 there flattens the sun's shading under a bright fill, the likely amplifier of
/// the blow-out in #7711's picture taken under a visual preset [hypothesis]. Holding it at
/// the paired unit means no view is lit brighter by the sky's light without a pack than with
/// one; a preset's darker fill still applies [design].
///
/// The bound holds on every unpaired view, not only in runs without a pack [design]. Only the
/// world camera (`FlyCam`) is ever given a cube (reflection_sky.rs `decide`), and it pairs
/// only with Reflections on authored materials and Authored materials both on, an authored
/// (`_orm`) set in the mount, the reflection pairing installed, and the cube's first fill on
/// the GPU ([`table`]). So the bound also applies to a player with a pack who turns
/// either row off, or whose pack has no `_orm` sets (the world camera then unpaired), and
/// always to the water reflection camera (reflection.rs `ReflectionCamera`) and a 3D scope's
/// lens camera (scope_view.rs `LensCamera`), which never carry a cube. Before the bound those
/// views took a brightening preset's scale up to 4; for the reflection and lens cameras beside
/// a paired world camera that lit them brighter than the main view they sit in, a mismatch
/// the bound removes.
pub(crate) const UNPAIRED_IBL_SCALE_MAX: f32 = 1.0;

/// Relative change of the environment map's intensity below which it is not written again
/// (a write marks the view's `EnvironmentMapLight` changed): a thousandth, far below what
/// shows. The intensity is about `light_unit()` (~1,000), so the absolute 1e-3 it had was a
/// write on nearly every frame a visual preset's lighting blend moved [design].
pub(crate) const IBL_INTENSITY_STEP: f32 = 1e-3;

/// Whether the view's environment map intensity `current` is to be set to `target`: when
/// `exact` (no visual preset scale: the target is `light_unit()` itself) whenever the two
/// differ, so Default always lands on the unscaled value bit for bit; otherwise when they
/// differ by more than [`IBL_INTENSITY_STEP`] of the larger.
pub(crate) fn ibl_intensity_needs_write(current: f32, target: f32, exact: bool) -> bool {
    if exact || !current.is_finite() || !target.is_finite() {
        return current != target;
    }
    (current - target).abs() > IBL_INTENSITY_STEP * current.abs().max(target.abs())
}

impl ViewKind {
    const ALL: [ViewKind; 7] = [ViewKind::World, ViewKind::Scope, ViewKind::ModRtt, ViewKind::WaterMirror, ViewKind::SceneCapture, ViewKind::RoomProbe, ViewKind::OwnCube];

    fn name(self) -> &'static str {
        match self {
            ViewKind::World => "world camera",
            ViewKind::Scope => "scope",
            ViewKind::ModRtt => "mod RTT",
            ViewKind::WaterMirror => "water mirror",
            ViewKind::SceneCapture => "scene capture",
            ViewKind::RoomProbe => "room probe",
            ViewKind::OwnCube => "own cube",
        }
    }
}

/// What a view is, from its parts: the world camera first, then the water mirror, a scope's
/// lens, the capture camera, a room probe, a mod RTT camera, and last any other entity with a cube of its own.
/// None: not a view the table knows (a minigame's, menu's or minimap's camera; never given a
/// light).
pub(crate) fn classify(world: bool, water: bool, lens: bool, capture: bool, probe: bool, cube: bool, rtt: bool) -> Option<ViewKind> {
    if world {
        Some(ViewKind::World)
    } else if water {
        Some(ViewKind::WaterMirror)
    } else if lens {
        Some(ViewKind::Scope)
    } else if capture {
        Some(ViewKind::SceneCapture)
    } else if probe {
        Some(ViewKind::RoomProbe)
    } else if rtt {
        Some(ViewKind::ModRtt)
    } else if cube {
        Some(ViewKind::OwnCube)
    } else {
        None
    }
}

/// What one view can be given this frame (module notes, "When a pair is available").
#[derive(Clone, Copy, Default)]
pub(crate) struct Avail<'a> {
    /// The sky's (diffuse, specular) cubes, when published and the view is a 3D camera.
    pub sky: Option<(&'a Handle<Image>, &'a Handle<Image>)>,
    /// The view's own synthetic cube.
    pub cube: Option<&'a ReflectionCube>,
    /// The reflection gate is installed.
    pub gate: bool,
    /// The view showed this cube before (the latch).
    pub latched: bool,
    /// The scene capture's shown cube, when it is bound on this view.
    pub captured: Option<&'a Handle<Image>>,
}

impl Avail<'_> {
    /// Whether `pair` can be given now.
    pub(crate) fn has(&self, pair: Pair) -> bool {
        match pair {
            (Diffuse::Sky, Specular::Sky) => self.sky.is_some(),
            (Diffuse::Sky, Specular::Analytic) => self.sky.is_some() && self.gate && self.cube.is_some_and(ReflectionCube::on_gpu),
            (Diffuse::Black, Specular::Analytic) => self.gate && self.cube.is_some_and(|c| c.ready() || self.latched),
            (Diffuse::Black, Specular::Captured) => self.cube.is_some() && self.captured.is_some(),
            (Diffuse::Sky, Specular::Captured) => self.sky.is_some() && self.gate && self.cube.is_some() && self.captured.is_some(),
            (Diffuse::Black, Specular::Sky) => false,
        }
    }

    /// The (diffuse, specular) images of `pair`, when it can be given now.
    pub(crate) fn compose(&self, pair: Pair) -> Option<(Handle<Image>, Handle<Image>)> {
        if !self.has(pair) {
            return None;
        }
        let diffuse = match pair.0 {
            Diffuse::Sky => self.sky?.0,
            Diffuse::Black => &self.cube?.diffuse,
        };
        let specular = match pair.1 {
            Specular::Sky => self.sky?.1,
            Specular::Analytic => &self.cube?.specular,
            Specular::Captured => self.captured?,
        };
        Some((diffuse.clone(), specular.clone()))
    }
}

/// The first of `pairs` (a row of [`table`]) that `avail` has.
pub(crate) fn choose(pairs: &[Pair], avail: &Avail) -> Option<Pair> {
    pairs.iter().copied().find(|&pair| avail.has(pair))
}

/// The run's state the table reads (main.rs), fixed at the start.
#[derive(Resource, Clone, Copy)]
pub(crate) struct EnvironmentLightRun {
    pub lighting: Lighting,
    pub rows: Rows,
    pub reflecting_sets: bool,
    /// The reflection gate's state: nvf_assets `reflection_cube::gate_state` in the game; tests
    /// give their own, so none touches the process-wide gate.
    pub gate: fn() -> GateState,
}

impl EnvironmentLightRun {
    /// The table's key for a view of `view`'s kind in this run.
    pub(crate) fn key(&self, view: ViewKind) -> Key {
        Key { lighting: self.lighting, view, rows: self.rows, reflecting_sets: self.reflecting_sets }
    }

    /// Whether the capture camera is given a light in this run ([`table`]): under Physical
    /// lighting, the sky's pair; with the display-value lighting, none. scene_cube.rs `drive`
    /// draws no face while a lit capture camera does not hold it yet.
    pub(crate) fn capture_lit(&self) -> bool {
        !table(self.key(ViewKind::SceneCapture)).is_empty()
    }
}

/// The sky's light as physical_ibl.rs publishes it (Update), under Physical lighting only.
#[derive(Resource, Clone, Debug, PartialEq)]
pub(crate) struct SkyLight {
    /// The sky's (diffuse, specular) cubes, once made.
    pub cubes: Option<(Handle<Image>, Handle<Image>)>,
    /// The cubes' rebuilds so far, the first included.
    pub rebuilds: u64,
    /// The visual preset's scale on the sky's light now (physical_ibl.rs `preset_scale`).
    pub scale: f32,
}

impl Default for SkyLight {
    fn default() -> Self {
        SkyLight { cubes: None, rebuilds: 0, scale: 1.0 }
    }
}

/// The scene capture bound on a view (scene_cube.rs, PostUpdate): the world camera and the
/// shown cube; none while the synthetic cube is shown. The shown cube takes the synthetic
/// cube's specular place on that view, beside the synthetic pair's black diffuse with the
/// display-value lighting and beside the sky's diffuse under Physical lighting ([`table`]).
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub(crate) struct CapturedLight {
    pub bound: Option<(Entity, Handle<Image>)>,
    /// The capture's finished refreshes so far.
    pub refresh: u64,
}

/// The producers' publishing, then the writing (PostUpdate).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum EnvironmentLightSystems {
    Publish,
    Write,
}

/// The summary's counts: the changes of a view's pair by view kind and by the specular taken
/// (sky, analytic, captured, none), and what of the sources was seen.
#[derive(Default)]
struct Counts {
    by_view: [u64; 7],
    by_specular: [u64; 4],
    sky_rebuilds: u64,
    last_rebuilds: u64,
    analytic_generations: u64,
    capture_refreshes: u64,
    last_refresh: u64,
}

/// The writer's state.
#[derive(Resource, Default)]
pub(crate) struct EnvironmentLight {
    /// The latch: the cube a view showed with the synthetic pair or the capture (module notes).
    shown: HashMap<Entity, AssetId<Image>>,
    /// The pair each view was given last.
    sources: HashMap<Entity, Pair>,
    /// Each cube's generation last seen while it was not fading.
    generations: HashMap<Entity, u64>,
    sky_logged: bool,
    /// How often the gate's failure was told (once at most).
    gate_told: u32,
    counts: Counts,
}

impl EnvironmentLight {
    fn line(&self) -> String {
        let c = &self.counts;
        let views: Vec<String> = ViewKind::ALL.iter().zip(c.by_view).map(|(v, n)| format!("{} {n}", v.name())).collect();
        format!(
            "pair changes by view: {}; by specular: sky {}, analytic {}, captured {}, none {}; sky rebuilds seen {}, analytic generations seen while not fading {}, capture refreshes seen {}",
            views.join(", "),
            c.by_specular[0],
            c.by_specular[1],
            c.by_specular[2],
            c.by_specular[3],
            c.sky_rebuilds,
            c.analytic_generations,
            c.capture_refreshes
        )
    }
}

fn words(pair: Option<Pair>) -> (&'static str, &'static str) {
    let diffuse = match pair.map(|p| p.0) {
        None => "none",
        Some(Diffuse::Black) => "black",
        Some(Diffuse::Sky) => "sky",
    };
    let specular = match pair.map(|p| p.1) {
        None => "none",
        Some(Specular::Sky) => "sky",
        Some(Specular::Analytic) => "analytic",
        Some(Specular::Captured) => "captured",
    };
    (diffuse, specular)
}

/// Whether a view's change from `before` to `want` is told as `reflection cube: attached ...;
/// paired with physical diffuse IBL)` (module notes, "Log"): the synthetic specular taking the
/// sky's beside the sky's diffuse on a view that had a light, but not its return after a scene
/// capture (a fall-back), so the line keeps its meaning and its count in runs without the
/// capture.
fn tells_pairing(had: bool, before: Option<Pair>, want: Option<Pair>) -> bool {
    had && want == Some((Diffuse::Sky, Specular::Analytic)) && before != want && before != Some((Diffuse::Sky, Specular::Captured))
}

/// The views and probes the table knows (module notes).
type Views<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Has<Camera3d>,
        Has<FlyCam>,
        Has<ReflectionCamera>,
        Has<LensCamera>,
        Has<SceneCubeCamera>,
        Has<RoomProbe>,
        Has<CodemodRttCamera>,
        Option<&'static ReflectionCube>,
        Option<Mut<'static, EnvironmentMapLight>>,
    ),
    Or<(With<FlyCam>, With<ReflectionCamera>, With<LensCamera>, With<SceneCubeCamera>, With<RoomProbe>, With<CodemodRttCamera>, With<ReflectionCube>)>,
>;

/// Give each view the first available pair of its row ([`table`], [`choose`]) at its
/// [`intensity`], and log the changes (module notes, "Writing", "Log").
pub(crate) fn write_lights(
    mut commands: Commands,
    run: Res<EnvironmentLightRun>,
    sky: Res<SkyLight>,
    captured: Res<CapturedLight>,
    mut state: ResMut<EnvironmentLight>,
    mut views: Views,
    mut live: Local<Vec<Entity>>,
) {
    let state = &mut *state;
    let gate = (run.gate)();
    if sky.rebuilds != state.counts.last_rebuilds {
        state.counts.last_rebuilds = sky.rebuilds;
        state.counts.sky_rebuilds += 1;
    }
    if captured.refresh != state.counts.last_refresh {
        state.counts.last_refresh = captured.refresh;
        state.counts.capture_refreshes += 1;
    }
    live.clear();
    let mut any_cube = false;
    for (entity, camera3d, world, water, lens, capture, probe, rtt, cube, light) in &mut views {
        any_cube |= cube.is_some();
        let Some(view) = classify(world, water, lens, capture, probe, cube.is_some(), rtt) else { continue };
        live.push(entity);
        let cube_id = cube.map(|c| c.specular.id());
        // The latch goes with the cube it was set for.
        if state.shown.get(&entity).is_some_and(|id| Some(*id) != cube_id) {
            state.shown.remove(&entity);
        }
        if let Some(c) = cube.filter(|c| !c.fading()) {
            if state.generations.insert(entity, c.generation()) != Some(c.generation()) {
                state.counts.analytic_generations += 1;
            }
        }
        let avail = Avail {
            sky: sky.cubes.as_ref().filter(|_| camera3d).map(|(d, s)| (d, s)),
            cube,
            gate: gate == GateState::Installed,
            latched: cube_id.is_some_and(|id| state.shown.get(&entity) == Some(&id)),
            captured: captured.bound.as_ref().filter(|(e, _)| *e == entity).map(|(_, h)| h),
        };
        let want = choose(table(run.key(view)), &avail);
        if let (Some((Diffuse::Black, _)), Some(id)) = (want, cube_id) {
            state.shown.insert(entity, id);
        }
        let had = light.is_some();
        let (value, exact) = want.map_or((0.0, true), |pair| intensity(view, pair, sky.scale));
        match (want.and_then(|pair| avail.compose(pair)), light) {
            (None, Some(_)) => {
                commands.entity(entity).remove::<EnvironmentMapLight>();
            }
            (None, None) => {}
            (Some((diffuse_map, specular_map)), None) => {
                commands.entity(entity).insert(EnvironmentMapLight {
                    diffuse_map,
                    specular_map,
                    intensity: value,
                    rotation: Quat::IDENTITY,
                    affects_lightmapped_mesh_diffuse: true,
                });
            }
            // Read through the shared deref; assigned (which marks the light changed) only
            // where a field differs.
            (Some((diffuse_map, specular_map)), Some(mut light)) => {
                if light.diffuse_map != diffuse_map {
                    light.diffuse_map = diffuse_map;
                }
                if light.specular_map != specular_map {
                    light.specular_map = specular_map;
                }
                if ibl_intensity_needs_write(light.intensity, value, exact) {
                    light.intensity = value;
                }
            }
        }
        let before = state.sources.get(&entity).copied();
        if want != before {
            state.counts.by_view[ViewKind::ALL.iter().position(|v| *v == view).unwrap_or(0)] += 1;
            state.counts.by_specular[match want.map(|p| p.1) {
                Some(Specular::Sky) => 0,
                Some(Specular::Analytic) => 1,
                Some(Specular::Captured) => 2,
                None => 3,
            }] += 1;
            let ((d, s), (was_d, was_s)) = (words(want), words(before));
            let line = format!("environment light: {} {entity}: diffuse {d}, specular {s}, intensity {value:.4} (was diffuse {was_d}, specular {was_s})", view.name());
            if view == ViewKind::World {
                info!("{line}");
            } else {
                debug!("{line}");
            }
            match want {
                Some(pair) => state.sources.insert(entity, pair),
                None => state.sources.remove(&entity),
            };
        }
        let generation = cube.map_or(0, ReflectionCube::generation);
        if !had && want == Some((Diffuse::Black, Specular::Analytic)) {
            info!("reflection cube: attached to {entity} (generation {generation}, intensity {:.4})", light_unit());
        }
        if tells_pairing(had, before, want) {
            info!("reflection cube: attached to {entity} (generation {generation}, intensity {:.4}; paired with physical diffuse IBL)", light_unit());
        }
        if !had && want.is_some_and(|(d, _)| d == Diffuse::Sky) && !state.sky_logged {
            state.sky_logged = true;
            info!("physical PBR: the sky's image-based light is attached to a world camera");
        }
    }
    if gate == GateState::Failed && any_cube && state.gate_told == 0 {
        state.gate_told += 1;
        error!("reflection cube: the reflection gate is not installed; no cube is attached in this run");
    }
    state.shown.retain(|e, _| live.contains(e));
    state.sources.retain(|e, _| live.contains(e));
    state.generations.retain(|e, _| live.contains(e));
}

/// The exit summary (Last, on the app's exit): one line, `environment light summary: ...`.
fn report(mut exit: MessageReader<AppExit>, state: Res<EnvironmentLight>) {
    if exit.read().last().is_none() {
        return;
    }
    info!("environment light summary: {}", state.line());
}

/// The views' environment light (module notes), with the run's state; added in every run
/// (main.rs), the reflection field's included.
pub(crate) struct EnvironmentLightPlugin(pub EnvironmentLightRun);

impl Plugin for EnvironmentLightPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.0)
            .init_resource::<SkyLight>()
            .init_resource::<CapturedLight>()
            .init_resource::<EnvironmentLight>()
            .configure_sets(PostUpdate, EnvironmentLightSystems::Write.after(EnvironmentLightSystems::Publish))
            .add_systems(PostUpdate, write_lights.in_set(EnvironmentLightSystems::Write).after(nvf_assets::reflection_cube::advance_fades))
            .add_systems(Last, report);
    }
}

#[cfg(test)]
mod tests;
