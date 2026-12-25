//! The window's scene [design]: what the rays of the probes near the camera can meet outdoors. On
//! the main thread, [`take`] reads one frame: the shapes of the loaded exterior cells whose box
//! meets the window's box grown by [`MARGIN`], small clutter left out ([`SMALLEST`]), and the LAND
//! records under that box, and the light of that frame (`Lighting::seen_window`: the ambient, the
//! directionals and the lamps of those cells whose sphere meets the box). On a worker, [`build`]
//! reads the files again, adds the landscape (one mesh a cell, rtgi_collect/land.rs), puts it
//! together as an interior's room is (`rtgi_collect::assemble`, which makes the light a solve takes)
//! and makes the ray scene (`nvf_rtgi::prepare`). No GPU work. The window's kernel reads how much
//! open sky each probe sees and bounces the sun and the lamps (rtgi-volume.md "The exterior window:
//! the sun"); the driver samples the sky and fixtures while the scene is installed.
//!
//! What `assemble` asks of a room that a window has not: a floor (the navmeshes' triangles, from
//! which an interior's seeds and fit are made) and rooms. A window passes none of either: an empty
//! floor is an empty `Floor` and no seeds (`nvf_rtgi::Floor::new` takes any number of triangles), and
//! the window's points are on its own grid, not flooded from seeds. Its `Collected::seeds` and
//! `floor` are empty and unused.
//!
//! Left out in this first version (contract): the full-detail ring (draw only), distant objects and
//! their LOD, SpeedTrees (not NIF shapes), actors and effects, see-through shapes.

use crate::rtgi_collect::assemble::{assemble, Files, LampSeen, Limits, MeshSeen, Observed, PartSeen, Seen, Stop, Tally, WINDOW_SAMPLING};
use crate::rtgi_collect::capture::{Bounds, Capture, CaptureLimits, Census, WindowScope};
use crate::rtgi_collect::land::{self, LandHeights};
use crate::world::{Streamer, WorldData};
use bevy::prelude::*;
use nvf_rtgi::{Cancel, EmissionSample, LightState, PreparedScene, SceneLimits, V3};
use nvf_rtgi_live::Tables;
use std::collections::HashSet;

/// [design] How far beyond the window's box shapes are taken (contract: 2,048 units): what a probe
/// at its edge sees close by.
pub(crate) const MARGIN: f32 = 2048.0;
/// [design] The least box diagonal of a shape kept (contract: 50 units): a can, a bottle, a stone
/// hides little sky.
pub(crate) const SMALLEST: f32 = 50.0;
/// [design] The linear grey that an opaque surface's texture stands for when textures are not read
/// for it ([`WindowLimits::opaque_textures`]): the base colour times this.
pub(crate) const UNTEXTURED: f32 = 0.4;

/// The window's points [design, contract]: on world multiples of `spacing` (so scrolling never
/// moves a point), `points` along x, up and z, from `below` under the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowShape {
    pub spacing: f32,
    pub points: [u32; 3],
    pub below: f32,
}

impl Default for WindowShape {
    /// 64 units apart, 64 x 24 x 64 points, from 512 under the camera to about 1,024 over it.
    fn default() -> WindowShape {
        WindowShape { spacing: 64.0, points: [64, 24, 64], below: 512.0 }
    }
}

impl WindowShape {
    /// The window's lowest point around `camera` (Bevy's world): across, half the points on
    /// either side of the camera's multiple of the spacing; up, the multiple at or under `below`
    /// beneath it.
    pub(crate) fn low_point(&self, camera: Vec3) -> Vec3 {
        let s = self.spacing;
        let across = |c: f32, n: u32| ((c / s).floor() - (n / 2) as f32) * s;
        Vec3::new(across(camera.x, self.points[0]), ((camera.y - self.below) / s).floor() * s, across(camera.z, self.points[2]))
    }

    /// The box of the window's points around `camera`, their outer ones on its faces.
    pub(crate) fn bounds_at(&self, camera: Vec3) -> Bounds {
        let low = self.low_point(camera);
        let span = Vec3::new(self.points[0] as f32 - 1.0, self.points[1] as f32 - 1.0, self.points[2] as f32 - 1.0) * self.spacing;
        Bounds { min: low, max: low + span }
    }
}

/// What the main thread reads of one frame for a window: plain data, for the worker.
#[derive(Clone, Debug)]
pub(crate) struct Taken {
    pub observed: Observed,
    pub census: Census,
    /// The exterior grid squares under the box, with their LAND records.
    pub lands: Vec<((i32, i32), u32)>,
    /// The window's points' box, and the box shapes and landscape are taken from.
    pub window: Bounds,
    pub gathered: Bounds,
    /// Where the camera stood (Bevy's world): the scene's check below it ([`Footing`]).
    pub camera: Vec3,
}

/// The window around `camera` (Bevy's world) as drawn in this frame, on the main thread (`Last`, as
/// `Capture` asks): the loaded exterior cells' shapes ([`Capture::take_box`]) and the LAND records
/// of the grid squares the gathered box meets. Refused: an interior, a box that is no number or
/// over too many cells, and the capture's refusals.
pub(crate) fn take(camera: Vec3, shape: &WindowShape, capture: &Capture, streamer: &Streamer, world: &WorldData, limits: &WindowLimits, include_sources: bool) -> Result<Taken, String> {
    if streamer.interior.is_some() {
        return Err("an interior is loaded".into());
    }
    let window = shape.bounds_at(camera);
    let gathered = window.grown(MARGIN);
    let lands = land::cells_meeting(&gathered)?.into_iter().filter_map(|g| world.grid_cell(g).and_then(|c| c.land).map(|l| (g, l))).collect();
    let (observed, census) = capture.take_box(&scope(streamer, gathered), &limits.capture, include_sources)?;
    Ok(Taken { observed, census, lands, window, gathered, camera })
}

/// Scope light to the loaded exterior cells and the installed scene's gathering bounds.
pub(super) fn scope(streamer: &Streamer, bounds: Bounds) -> WindowScope {
    // The interior's key is never an exterior grid square (world.rs `Streamer::loaded`).
    let cells: HashSet<Entity> = streamer.loaded.iter().filter(|(g, _)| **g != (i32::MIN, i32::MIN)).map(|(_, e)| *e).collect();
    WindowScope { cells, bounds, smallest: SMALLEST }
}

/// [design] The most a window's scene may be. Larger than a room's (`Limits::default`): a window
/// meets parts of up to nine cells.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WindowLimits {
    /// Every shape drawn outdoors is looked at, the 5 x 5 cells', the full-detail ring's and the
    /// distant objects' alike, before most are left out: more candidates than a room's.
    pub capture: CaptureLimits,
    pub assembly: Limits,
    pub scene: SceneLimits,
    /// Opaque surfaces' textures are read for their colour; else only emitters' textures and those of surfaces that test
    /// their alpha are (a fence's, leaves'), the others' colour their base times [`UNTEXTURED`].
    /// Off by default: open sky does not depend on a colour, and the textures are most of the bytes.
    pub opaque_textures: bool,
}

impl Default for WindowLimits {
    fn default() -> WindowLimits {
        WindowLimits {
            capture: CaptureLimits { candidates: 200_000, live_bytes: 8 << 20, ..CaptureLimits::default() },
            assembly: Limits { sampling: Some(WINDOW_SAMPLING), instances: 40_000, triangles: 2_000_000, bytes: 256 << 20, ..Limits::default() },
            scene: SceneLimits::default(),
            opaque_textures: false,
        }
    }
}

/// What a window's scene came to, for the driver's line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WindowSummary {
    /// Shapes' instances (the landscape's not among them), and their distinct meshes.
    pub placed: usize,
    pub unique: usize,
    /// Of all the instances, the landscape's with them; and the landscape's alone.
    pub triangles: usize,
    pub terrain_triangles: usize,
    pub terrain_cells: usize,
    /// Grid squares under the box whose LAND has no heights.
    pub lands_missing: usize,
    /// Arrays and texels read and copied; the ray scene as it is held.
    pub input_bytes: usize,
    pub scene_bytes: usize,
    pub census: Census,
    pub tally: Tally,
    /// The landscape's corners as built: their box in Bevy's world (y its height range).
    pub landscape: Option<Bounds>,
    /// Where the camera stood, and what the scene has under it, on the CPU.
    pub camera: Vec3,
    pub footing: Option<Footing>,
}

/// [design] How far under the ground met straight below the camera the CPU's check point is (one
/// spacing of the window), and its rays (the window's default).
pub(crate) const FOOTING_BELOW: f32 = 64.0;
pub(crate) const FOOTING_RAYS: usize = 256;

/// What the ray scene has straight under the camera, by the CPU's tracer (`nvf_rtgi`): the first
/// surface a ray down meets, and the open sky of a point [`FOOTING_BELOW`] under it, which the
/// kernel's window mode takes as its reference (`nvf_rtgi::sky`). Under a landscape that faces up,
/// that point sees the landscape's back above it and nothing below: inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Footing {
    /// The height (Bevy y) of the surface met, and whether its front faces the camera.
    pub ground: f32,
    pub front: bool,
    pub below: nvf_rtgi::Sky,
}

impl Footing {
    /// The scene's footing under `camera`; none where a ray straight down meets nothing.
    pub(crate) fn of(scene: &PreparedScene, camera: Vec3) -> Option<Footing> {
        let down = nvf_rtgi::Ray::new(nvf_rtgi::V3(camera.to_array()), nvf_rtgi::V3::new(0.0, -1.0, 0.0));
        let hit = scene.transport(&down, f32::INFINITY)?;
        let ground = hit.p.0[1];
        let at = nvf_rtgi::V3::new(camera.x, ground - FOOTING_BELOW, camera.z);
        Some(Footing { ground, front: hit.front, below: nvf_rtgi::sky(scene, at, &nvf_rtgi::directions(FOOTING_RAYS)) })
    }
}

impl WindowSummary {
    /// Instances a mesh: how much sharing the shapes' meshes saves.
    pub(crate) fn sharing(&self) -> f32 {
        self.placed as f32 / self.unique.max(1) as f32
    }
}

impl std::fmt::Display for WindowSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (c, mib) = (&self.census, |b: usize| b as f64 / f64::from(1 << 20));
        write!(
            f,
            "{} placed instances of {} meshes ({:.1} a mesh, {} files, {} copied), {} triangles ({} of the landscape in {} cells, {} without heights), {:.1} MiB read, scene {:.1} MiB; of {} shapes: {} outside the box, {} clutter, {} with a transform that is no number, {} elsewhere, {} see-through, {} actors and effects, {} unseen; {} grey and {} white textures, {} emitters",
            self.placed,
            self.unique,
            self.sharing(),
            self.tally.files,
            self.tally.live,
            self.triangles,
            self.terrain_triangles,
            self.terrain_cells,
            self.lands_missing,
            mib(self.input_bytes),
            mib(self.scene_bytes),
            c.candidates,
            c.outside,
            c.clutter,
            c.unplaced,
            c.elsewhere,
            c.see_through,
            c.actors_and_effects,
            c.unseen,
            self.tally.grey,
            self.tally.white,
            self.tally.emitters,
        )?;
        match self.landscape {
            Some(b) => write!(f, "; landscape y {:.0}..{:.0} over x {:.0}..{:.0}, z {:.0}..{:.0}", b.min.y, b.max.y, b.min.x, b.max.x, b.min.z, b.max.z)?,
            None => write!(f, "; no landscape")?,
        }
        let c = self.camera;
        write!(f, "; camera ({:.0}, {:.0}, {:.0}): ", c.x, c.y, c.z)?;
        match self.footing {
            Some(g) => write!(
                f,
                "straight down a {} at y {:.0}; {FOOTING_BELOW} under it on the CPU {} hits, {} backs, S0 {:.2}, {}",
                if g.front { "front" } else { "back" },
                g.ground,
                g.below.hits,
                g.below.backs,
                g.below.s0,
                if g.below.inside() { "inside" } else { "not inside" },
            ),
            None => write!(f, "nothing straight down"),
        }
    }
}

/// A window's ray scene, and its light as taken (the lamps of its cells, the ambient and the
/// directionals of that frame).
pub(crate) struct Window {
    pub scene: PreparedScene,
    pub light: LightState,
    /// The canonical lamp rows as seen in world space, before the scene's origin is subtracted.
    pub lamps: Vec<LampSeen>,
    pub summary: WindowSummary,
}

/// Opaque surfaces without their textures: the base colour times [`UNTEXTURED`] instead.
fn untextured(observed: &mut Observed) {
    for m in observed.materials.iter_mut().filter(|m| !m.emits()) {
        m.glow = None;
        if m.cutoff <= 0.0 && m.texture.is_some() {
            m.texture = None;
            for c in &mut m.base[..3] {
                *c *= UNTEXTURED;
            }
        }
    }
}

/// The identity, as three rows of four.
const IDENTITY: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// The landscape of `lands` added to what was seen: one copied mesh a grid square, in the world
/// already, with the landscape's material. Returns the cells made, their triangles and the squares
/// without heights, and the box of the corners made. `cancel` is asked before each.
fn add_landscape(observed: &mut Observed, lands: &[((i32, i32), u32)], heights: &impl LandHeights, cancel: Cancel) -> Result<(usize, usize, usize, Option<Bounds>), Stop> {
    let material = observed.materials.len();
    observed.materials.push(land::material());
    let (mut cells, mut triangles, mut missing, mut corners) = (0, 0, 0, None::<Bounds>);
    for (grid, record) in lands {
        if cancel() {
            return Err(Stop::Cancelled);
        }
        let Some(h) = heights.heights(*record) else {
            missing += 1;
            continue;
        };
        let mesh = land::cell_mesh(*grid, &h).map_err(Stop::Refused)?;
        triangles += mesh.indices.len() / 3;
        cells += 1;
        for p in mesh.positions.iter().map(|p| Vec3::from(*p)) {
            corners = Some(corners.map_or(Bounds { min: p, max: p }, |b| Bounds { min: b.min.min(p), max: b.max.max(p) }));
        }
        observed.instances.push(Seen { reference: land::REFERENCE, mesh: observed.meshes.len(), material, world_from_local: IDENTITY, part: PartSeen::default() });
        observed.meshes.push(MeshSeen::Live(mesh));
    }
    Ok((cells, triangles, missing, corners))
}

/// On a worker: the window's scene of what [`take`] read, the files read again through `files`
/// (the shapes' blocks and the textures that rays read, the LAND heights), put together and made
/// into a ray scene on `threads` threads. `cancel` as `assemble` and `prepare` ask it.
///
/// The scene and its lamps are in a frame of their own [design]: Bevy's world less `origin` (the
/// driver gives a multiple of the window's spacing near the camera, so the window's points stay
/// on whole multiples in it, `jobs::window_points`). Far from the world's origin (Jacobstown's
/// game y is about 98,000) the shapes' and the landscape's corners would otherwise pass the
/// kernel's tables' bound (nvf-rtgi-live tables.rs `FAR`, 1e5) and every scene be refused; in the
/// local frame they stay within the gathered box's size of 0, and the floats are finer too. The
/// summary (the landscape's box, the camera, the footing's height) stays in Bevy's world.
/// `Vec3::ZERO` keeps Bevy's world.
pub(crate) fn build(taken: Taken, origin: Vec3, files: &(impl Files + LandHeights), limits: &WindowLimits, threads: usize, cancel: Cancel) -> Result<Window, Stop> {
    let Taken { mut observed, census, lands, camera, .. } = taken;
    if !limits.opaque_textures {
        untextured(&mut observed);
    }
    let (terrain_cells, terrain_triangles, lands_missing, landscape) = add_landscape(&mut observed, &lands, files, cancel)?;
    // No floor and no rooms (module notes).
    let collected = assemble(observed, Vec::new(), files, &limits.assembly, cancel)?;
    // One instance and one mesh a landscape cell: no two cells' meshes are equal (their corners
    // differ), and no landscape is an actor's by its record (no reference is FormID 0).
    let s = &collected.scene;
    let mut summary = WindowSummary {
        placed: s.instances.len().saturating_sub(terrain_cells),
        unique: s.meshes.len().saturating_sub(terrain_cells),
        triangles: collected.tally.triangles,
        terrain_triangles,
        terrain_cells,
        lands_missing,
        input_bytes: collected.tally.bytes,
        census,
        tally: collected.tally,
        landscape,
        camera,
        ..WindowSummary::default()
    };
    let (mut input, mut light) = (collected.scene, collected.light);
    local(&mut input, &mut light, origin);
    let mut scene = nvf_rtgi::prepare(input, &limits.scene, threads, cancel).map_err(|e| if cancel() { Stop::Cancelled } else { Stop::Refused(format!("the scene: {e}")) })?;
    let mut samples = collected.emission_samples;
    local_emission_samples(&mut samples, V3(origin.to_array()));
    scene.set_emission_samples(samples).map_err(Stop::Refused)?;
    summary.scene_bytes = scene.stats().bytes;
    summary.footing = Footing::of(&scene, camera - origin).map(|f| Footing { ground: f.ground + origin.y, ..f });
    Ok(Window { scene, light, lamps: collected.lamps, summary })
}

pub(super) fn local_emission_samples(samples: &mut Vec<EmissionSample>, origin: V3) {
    samples.retain_mut(|sample| {
        sample.position = sample.position - origin;
        Tables::supports_position(sample.position)
    });
}

#[cfg(test)]
#[test]
fn emission_positions_are_bounded_in_the_local_frame() {
    let origin = V3::new(131_072.0, 0.0, 0.0);
    let sample = EmissionSample { position: origin + V3::new(1.0, 2.0, 3.0), normal: V3::new(0.0, 1.0, 0.0), area: 8.0, radiance: V3::new(0.8, 0.1, 0.1), two_sided: false };
    let mut samples = vec![sample, EmissionSample { position: V3::ZERO, ..sample }];
    local_emission_samples(&mut samples, origin);
    assert_eq!(samples, vec![EmissionSample { position: V3::new(1.0, 2.0, 3.0), ..sample }]);
}

/// The scene's instances and lamps moved into the frame of `origin` (Bevy's world less it): each
/// instance's translation and each lamp's position less `origin`; the directionals are directions
/// and stay. A translation far out (an f32 already rounded to its step there) less an origin near
/// it comes out exact.
pub(crate) fn local(scene: &mut nvf_rtgi::SceneInput, light: &mut LightState, origin: Vec3) {
    if origin == Vec3::ZERO {
        return;
    }
    for i in &mut scene.instances {
        for (r, o) in i.world_from_local.iter_mut().zip(origin.to_array()) {
            r[3] -= o;
        }
    }
    local_lamps(light, origin);
}

pub(super) fn local_lamps(light: &mut LightState, origin: Vec3) {
    for l in &mut light.lamps {
        l.position = nvf_rtgi::V3((Vec3::from(l.position.0) - origin).to_array());
    }
}

#[cfg(test)]
mod material_tests {
    use super::*;
    use nvf_rtgi::Material;

    #[test]
    fn emitters_keep_their_textures_and_colour() {
        let dark = Material { texture: Some(0), glow: Some(1), ..Material::default() };
        let sign = Material { unlit: true, ..dark };
        let screen = Material { emission: [0.0, 1.0, 0.0], ..dark };
        let mut seen = Observed { materials: vec![dark, sign, screen], ..Observed::default() };
        untextured(&mut seen);
        assert_eq!(seen.materials[0].base, [UNTEXTURED, UNTEXTURED, UNTEXTURED, 1.0]);
        assert_eq!((seen.materials[0].texture, seen.materials[0].glow), (None, None));
        assert_eq!(seen.materials[1..], [sign, screen]);
    }
}
