//! Obstacles: placed objects whose base is flagged Obstacle (record header bit 25 of STAT,
//! MSTT, ACTI, SCOL, CONT and LIGH [documented: xEdit wbDefinitionsFNV.pas flag lists;
//! schemas/fnv]) "dynamically cut the navmesh in game preventing actors from walking into
//! it" [documented: GECK wiki Activator, Flags].
//!
//! The navmesh is made in the editor around what stands in the cell, so an object that
//! is always there already has its hole. What the cut adds is for objects that come and
//! go: NVForever learns the references that can be enabled or disabled (Initially
//! Disabled, or with an enable parent) [hypothesis: the cut matters for those;
//! FalloutNV.esm places 59,925 obstacle references, mostly rocks and cliffs whose bounds
//! are far larger than their shape, and 149 that can come and go: sandbags, guard rails,
//! force fields, box cars, observed 2026-10-24], and cuts for one only while it is
//! enabled and the navmesh was made without it:
//!
//! - one placed Initially Disabled was not there;
//! - one placed enabled (under an enable parent: it comes and goes with the parent,
//!   whatever state the parent starts in) stood there when the navmesh was made, so the
//!   navmesh already goes round it (or through it, where its bounds are larger than its
//!   shape) [hypothesis; observed 2026-10-28: the sandbag 0x00168F64 at Hoover Dam,
//!   placed enabled under the enable parent VMQ03aGrahamRadioREF, has navmesh triangles
//!   under its bounds that join Colonel Moore's patrol points 0x001377C5 and 0x001377C6
//!   on her way to Kimball's podium; cut, they split the deck and she never reached it],
//! - unless the navmesh runs unbroken under the middle of its footprint and is fine
//!   enough there that it would have had a hole for it: then it was made for the time
//!   the object is gone. "The middle": at least [`COVERED`] of a grid of points over the
//!   middle of its placed bounds seen from above (a box a quarter as wide and as deep,
//!   [`MIDDLE`]) lie on the triangles it would cut; "fine enough": those triangles
//!   together are at most [`MAX_SPREAD`] times its footprint's area [engine choice,
//!   issue #5341; observed 2026-12-11 over FalloutNV.esm and its add-ons with
//!   `fnvtool nav obstacles`: Lonesome Road's car wrecks `CarStack04` 0x04008914 and
//!   `Car01HulkBodyStatic` 0x04003EFE, placed enabled under the warhead
//!   `NVDLC04Road01ExitBarrierWarhead01REF` whose script disables it when it is blown
//!   up, have the Divide's road navmesh under their middles, spread 2.4 and 1.1. Of
//!   the 33 Hoover Dam obstacles placed and starting enabled none has more than 0.44 of
//!   its middle on the navmesh but `SandbagStraight` 0x0013BC20 (spread 7.3); the
//!   toxic barrels of the REPCONN basement with their middles on it lie in triangles
//!   15.7 and 16.3 times their footprint, one more and Dead Money's force-field volumes
//!   stand upright in the bounds' frame, so their footprints are lines and their spread
//!   has no bound (docs/spec-notes/navmesh.md §4c)].
//!
//! The cut takes the triangles under the reference's bounds (OBND, placed and scaled),
//! seen from above, whose heights meet the bounds from 64 units under the base to
//! [`TOP_CLEAR`] under the top [engine choice: a triangle near the top is on the object,
//! not under it] (docs/spec-notes/navmesh.md §7).
//!
//! An obstacle whose placed bounds are wider than an exterior cell ([`MAX_SIDE`]) cuts
//! nothing [engine choice; observed 2026-11-17: of the 197 come-and-go obstacles of
//! FalloutNV.esm and its add-ons and the 393 of Tale of Two Wastelands' load order only
//! the two landing vertibirds of Fallout 3's MQ05, MQ05VertibirdLandREF and
//! Mq05VertibirdLandREF02 (base MQ05VertibirdLandACT, OBND 12,146 by 12,885), are wider,
//! the next 4,633 by 2,444 and placed enabled]. Such bounds hold an animated activator's
//! whole flight, not where it comes to stand: cut, the vertibirds took the Jefferson
//! Memorial's ground from the Enclave troops they bring and from the player at the
//! intake pipe (issue #2846) [hypothesis: in the original the troops leave the vertibirds
//! and fight around the memorial].

use crate::doors::{box_overlaps, Bounds, InPlaceDoor};
use crate::graph::{NavGraph, Space};
use fnv_esm::{LoadOrder, Schema};
use fnv_world::WorldIndex;
use std::collections::HashMap;

/// The header flag's name in the schema (`header_flags`).
pub const OBSTACLE_FLAG: &str = "Obstacle";

/// A triangle this near the bounds' top or above is not cut [engine choice].
pub const TOP_CLEAR: f32 = 32.0;

/// Placed bounds wider than this along x or y (an exterior cell's side, game units) cut
/// nothing (module notes) [engine choice].
pub const MAX_SIDE: f32 = 4096.0;

/// The share of [`Obstacle::cover`]'s points on the navmesh from which an obstacle present
/// at the game's start may be taken as absent when the navmesh was made, so it cuts while
/// enabled (module notes, with [`MAX_SPREAD`]) [engine choice, issue #5341].
pub const COVERED: f32 = 0.9;

/// The most [`ObstacleCut::spread`] of an obstacle present at the game's start that cuts
/// (module notes) [engine choice, issue #5341].
pub const MAX_SPREAD: f32 = 4.0;

/// [`Obstacle::cover`] looks at the middle of the footprint: a box this share of its
/// width and depth, with the same centre [engine choice].
pub const MIDDLE: f32 = 0.25;

/// [`Obstacle::cover`] samples a grid of this many points along each side [engine choice].
const COVER_GRID: usize = 4;

/// How far under the bounds' base a triangle is still cut [engine choice, as a door's
/// triangles, `crate::doors`].
const BELOW: f32 = 64.0;

/// An obstacle reference as placed.
#[derive(Debug, Clone, PartialEq)]
pub struct Obstacle {
    pub reference: u32,
    pub space: Space,
    pub position: [f32; 3],
    /// Row-major rotation (`fnv_world::transform::ref_rotation`).
    pub rotation: [f32; 9],
    pub scale: f32,
    /// The base's OBND corners in the model's frame.
    pub bounds: Bounds,
    /// Not Initially Disabled (its own flag; under an enable parent its state follows the
    /// parent's, [`NavGraph::learn_obstacles`]).
    pub initially_enabled: bool,
}

impl Obstacle {
    /// The same box as a door's, for the shared geometry (`crate::doors`).
    fn shape(&self) -> InPlaceDoor {
        InPlaceDoor { door: self.reference, space: self.space, position: self.position, rotation: self.rotation, scale: self.scale, bounds: self.bounds }
    }

    /// Whether its placed bounds are wider than [`MAX_SIDE`] along x or y (the model's
    /// own axes, scaled): such an obstacle cuts nothing (module notes).
    pub fn too_wide(&self) -> bool {
        let (lo, hi) = self.bounds;
        (0..2).any(|k| (hi[k] - lo[k]) * self.scale > MAX_SIDE)
    }

    /// Whether the obstacle cuts triangle `t` (corners): never when [`Obstacle::too_wide`].
    pub fn cuts(&self, t: [[f32; 3]; 3]) -> bool {
        if self.too_wide() {
            return false;
        }
        let s = self.shape();
        box_overlaps(s.footprint(), s.z_range(), t, BELOW, TOP_CLEAR)
    }

    /// The share of a [`COVER_GRID`]-square grid of points over the middle of its
    /// footprint ([`MIDDLE`]; seen from above, each point in the middle of its square)
    /// that lie on one of the triangles `tris` (corners): 1 when the navmesh runs
    /// unbroken under it, less where it has a hole for the object (module notes).
    pub fn cover(&self, tris: &[[[f32; 3]; 3]]) -> f32 {
        let f = self.shape().footprint();
        let (u, v) = ([f[1][0] - f[0][0], f[1][1] - f[0][1]], [f[3][0] - f[0][0], f[3][1] - f[0][1]]);
        let mut on = 0;
        for i in 0..COVER_GRID {
            for j in 0..COVER_GRID {
                let at = |k: usize| 0.5 + MIDDLE * ((k as f32 + 0.5) / COVER_GRID as f32 - 0.5);
                let (a, b) = (at(i), at(j));
                let p = [f[0][0] + a * u[0] + b * v[0], f[0][1] + a * u[1] + b * v[1]];
                on += tris.iter().any(|t| in_triangle(p, t)) as usize;
            }
        }
        on as f32 / (COVER_GRID * COVER_GRID) as f32
    }

    /// The area of its footprint seen from above (placed and scaled).
    pub fn footprint_area(&self) -> f32 {
        let f = self.shape().footprint();
        ((f[1][0] - f[0][0]) * (f[3][1] - f[0][1]) - (f[1][1] - f[0][1]) * (f[3][0] - f[0][0])).abs()
    }
}

/// Whether point `p` lies on triangle `t` seen from above (edges included).
fn in_triangle(p: [f32; 2], t: &[[f32; 3]; 3]) -> bool {
    let side = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
    let eps = 1e-3;
    s.iter().all(|&x| x >= -eps) || s.iter().all(|&x| x <= eps)
}

/// An obstacle the graph knows: the triangles it cuts and whether it is enabled now.
#[derive(Debug, Clone, PartialEq)]
pub struct ObstacleCut {
    pub tris: Vec<u32>,
    pub enabled: bool,
    /// Not Initially Disabled ([`Obstacle::initially_enabled`]): the navmesh was made
    /// with it standing, so it never cuts, unless the navmesh runs under its
    /// footprint's middle in triangles not much larger than it ([`ObstacleCut::cover`],
    /// [`ObstacleCut::spread`]; module notes).
    pub placed_enabled: bool,
    /// [`Obstacle::cover`] of its triangles.
    pub cover: f32,
    /// The area of its triangles seen from above over its footprint's
    /// ([`Obstacle::footprint_area`]).
    pub spread: f32,
}

impl ObstacleCut {
    /// Whether the navmesh was made without it, so it cuts while enabled: Initially
    /// Disabled, or not with the navmesh under its footprint's middle
    /// ([`COVERED`]) in triangles not much larger than it ([`MAX_SPREAD`]).
    pub fn ever_cuts(&self) -> bool {
        !self.placed_enabled || (self.cover >= COVERED && self.spread <= MAX_SPREAD)
    }

    /// Whether it cuts its triangles now: enabled, and absent when the navmesh was made.
    pub fn cuts_now(&self) -> bool {
        self.enabled && self.ever_cuts()
    }
}

/// Every obstacle reference of the load order that can be enabled or disabled (module
/// notes), in the space of its cell, with its base's bounds (deleted references and bases
/// without bounds left out).
pub fn obstacles(lo: &LoadOrder, schema: &Schema, ix: &WorldIndex) -> Vec<Obstacle> {
    use fnv_world::fields::{winner, Fields};
    use fnv_world::placed::ref_flags::{DELETED, INITIALLY_DISABLED};
    use rayon::prelude::*;
    let mut ids: Vec<(u32, u32)> = ix.refs.iter().filter(|(_, e)| &e.sig == b"REFR").map(|(&r, e)| (r, e.cell)).collect();
    ids.sort_unstable();
    // Cheap tests first: the reference's own flags and XESP, then its base's header.
    let found: Vec<(u32, u32, u32)> = ids
        .par_iter()
        .filter_map(|&(r, cell)| {
            let (pi, rec) = winner(lo, r)?;
            if rec.header.flags & DELETED != 0 {
                return None;
            }
            let f = Fields::new(rec, pi, schema).ok()?;
            if rec.header.flags & INITIALLY_DISABLED == 0 && f.raw(b"XESP").is_none() {
                return None;
            }
            let base = f.formid(b"NAME", lo)?;
            let b = winner(lo, base)?.1;
            schema.header_flag(&b.header.sig, OBSTACLE_FLAG).is_some_and(|m| b.header.flags & m != 0).then_some((r, cell, base))
        })
        .collect();
    let mut bases: HashMap<u32, Option<Bounds>> = HashMap::new();
    let mut out = Vec::new();
    for (r, cell, base) in found {
        let Some(c) = ix.cells.get(&cell) else { continue };
        let Some(pl) = fnv_world::placed::placement(lo, schema, r) else { continue };
        let bounds = *bases.entry(base).or_insert_with(|| record_bounds(lo, schema, base));
        let Some(bounds) = bounds else { continue };
        let space = match c.world {
            Some(w) => Space::World(w),
            None => Space::Interior(c.form_id),
        };
        out.push(Obstacle {
            reference: r,
            space,
            position: pl.position,
            rotation: fnv_world::transform::ref_rotation(pl.rotation),
            scale: pl.scale,
            bounds,
            initially_enabled: !pl.initially_disabled(),
        });
    }
    out
}

/// A record's OBND corners (min, max), when it has bounds that are not empty.
fn record_bounds(lo: &LoadOrder, schema: &Schema, fid: u32) -> Option<Bounds> {
    use fnv_world::fields::{num, winner, Fields};
    let (pi, r) = winner(lo, fid)?;
    let f = Fields::new(r, pi, schema).ok()?;
    let b = f.get(b"OBND")?;
    let corner = |k: &str| -> Option<[f32; 3]> {
        let c = b.get(k)?;
        Some([num(c, "x")? as f32, num(c, "y")? as f32, num(c, "z")? as f32])
    };
    let (lo, hi) = (corner("min")?, corner("max")?);
    (0..3).all(|k| hi[k] > lo[k]).then_some((lo, hi))
}

/// A stamp for [`NavGraph::obstacles_stamp`] that no graph of this process had.
fn next_obstacles_stamp() -> u64 {
    static STAMPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    STAMPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl NavGraph {
    /// Changes when the obstacles or their enabled states change ([`NavGraph::set_obstacles`],
    /// [`NavGraph::sync_obstacles`]): each change takes a number no graph of this process
    /// had, so two graphs (or one graph before and after) with the same stamp have the
    /// same obstacles in the same states. 0 while none was learnt. A writer of the public
    /// `obstacles` map other than these two must not exist (none does:
    /// docs/spec-notes/navmesh.md §4c; issue #1430).
    pub fn obstacles_stamp(&self) -> u64 {
        self.obstacles_stamp
    }

    /// Learn the obstacles: the triangles each cuts (those its bounds stand on); each is
    /// enabled as `enabled` says. Replaces what was learnt before. An obstacle no
    /// triangle lies under is left out.
    pub fn set_obstacles(&mut self, list: Vec<Obstacle>, enabled: impl Fn(&Obstacle) -> bool) {
        self.obstacles_stamp = next_obstacles_stamp();
        self.obstacles.clear();
        for o in list {
            let (lo, hi) = o.bounds;
            let reach = o.scale.max(0.0) * (0..3).map(|k| lo[k].abs().max(hi[k].abs())).fold(0.0, f32::max) * 1.5;
            let tris: Vec<u32> = self.triangles_near(o.space, o.position[0], o.position[1], reach).into_iter().filter(|&t| o.cuts(self.corners(t))).collect();
            if !tris.is_empty() {
                let on = enabled(&o);
                let live: Vec<[[f32; 3]; 3]> = tris.iter().filter(|&&t| !self.tris[t as usize].has(crate::record::tri_flags::DELETED)).map(|&t| self.corners(t)).collect();
                let cover = o.cover(&live);
                let spread = live.iter().map(|t| 0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])).abs()).sum::<f32>() / o.footprint_area().max(1.0);
                self.obstacles.insert(o.reference, ObstacleCut { tris, enabled: on, placed_enabled: o.initially_enabled, cover, spread });
            }
        }
        self.recut();
    }

    /// [`NavGraph::set_obstacles`] with the load order's obstacles, each enabled as at the
    /// game's start: its own flag, or under an enable parent the chain's root as placed,
    /// turned over by each "opposite" link (`crate::graph::authored_enabled`, the rule of
    /// `fnv_sim::World::is_enabled`; the engine's poll keeps it in line after).
    pub fn learn_obstacles(&mut self, lo: &LoadOrder, schema: &Schema, ix: &WorldIndex) {
        self.set_obstacles(obstacles(lo, schema, ix), |o| crate::graph::authored_enabled(lo, schema, o.reference));
    }

    /// Bring the obstacles' enabled states in line with `states` (reference, enabled);
    /// references the graph does not know are ignored. Returns the obstacles that
    /// changed; the walkable areas are worked out again when any did.
    pub fn sync_obstacles(&mut self, states: impl IntoIterator<Item = (u32, bool)>) -> Vec<u32> {
        let mut changed = Vec::new();
        let mut may_recut = false;
        for (r, on) in states {
            if let Some(o) = self.obstacles.get_mut(&r) {
                if o.enabled != on {
                    o.enabled = on;
                    changed.push(r);
                    may_recut |= o.ever_cuts();
                }
            }
        }
        if !changed.is_empty() {
            self.obstacles_stamp = next_obstacles_stamp();
            if may_recut {
                self.recut();
            }
        }
        changed
    }

    /// The triangles cut now by enabled obstacles ([`ObstacleCut::cuts_now`]).
    pub fn cut_triangles(&self) -> usize {
        self.cut.iter().filter(|&&c| c > 0).count()
    }

    /// Count the cutting obstacles over each triangle ([`ObstacleCut::cuts_now`]) and,
    /// when that changed, work out the areas again for the affected spaces [design].
    fn recut(&mut self) {
        let before = std::mem::take(&mut self.cut);
        if self.obstacles.values().any(ObstacleCut::cuts_now) {
            self.cut.resize(self.tris.len(), 0);
            for o in self.obstacles.values().filter(|o| o.cuts_now()) {
                for &t in &o.tris {
                    if let Some(c) = self.cut.get_mut(t as usize) {
                        *c = c.saturating_add(1);
                    }
                }
            }
        }
        let mut dirty_spaces = Vec::new();
        for i in 0..self.cut.len().max(before.len()) {
            let was_cut = before.get(i).is_some_and(|&n| n != 0);
            let is_cut = self.cut.get(i).is_some_and(|&n| n != 0);
            if was_cut == is_cut {
                continue;
            }
            let tri = &self.tris[i];
            if tri.has(crate::record::tri_flags::DELETED) || !self.meshes[tri.mesh as usize].enabled {
                continue;
            }
            let Some(space) = self.space_of_tri(i as u32) else {
                self.compute_areas();
                return;
            };
            dirty_spaces.push(space);
        }
        dirty_spaces.sort_unstable();
        dirty_spaces.dedup();
        self.recompute_areas_for_spaces(&dirty_spaces);
    }
}
