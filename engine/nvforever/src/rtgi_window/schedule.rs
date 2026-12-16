//! The window's plain arithmetic [design] (#3009 exterior S4, rtgi-volume.md "The exterior window:
//! driver"): which point is where, when the window moves and by how much, what of an old texture an
//! overlapping new one keeps, and in what order the points are solved. No device, no world: the
//! driver (driver.rs, render.rs) carries out what is decided here.
//!
//! Points are named by their place, their world position over the spacing (`nvf_rtgi::Place`), and
//! numbered within a window x fastest, then up, then z ([`index`], [`place`]): the number is the
//! point's in `Points::window` (the driver hands it the places in that order) and so in the kernel's
//! words of what it wrote (`Live::out`).

use bevy::math::Vec3;
use nvf_rtgi::{Directional, V3};
use std::ops::Range;

/// A window's place, as `nvf_rtgi::Place`: multiples of the spacing.
pub(crate) type Place = [i32; 3];

/// [design] The camera may stray this many spacings from the window's anchor across (x or z) before
/// the window moves, and this many up or down.
pub(crate) const STRAY_ACROSS: i32 = 8;
pub(crate) const STRAY_UP: i32 = 4;
/// [design] The window moves in steps of this many spacings.
pub(crate) const STEP: i32 = 8;
/// [design] Spacings the camera moves before the points not solved yet are ordered again, nearest
/// first.
pub(crate) const REORDER: f32 = 4.0;

/// The number of the point at `at` in a window of `dims` points from `low`; none outside.
pub(crate) fn index(low: Place, dims: [u32; 3], at: Place) -> Option<usize> {
    let o: [Option<u32>; 3] = std::array::from_fn(|k| u32::try_from(i64::from(at[k]) - i64::from(low[k])).ok().filter(|o| *o < dims[k]));
    let [Some(x), Some(y), Some(z)] = o else { return None };
    Some(x as usize + dims[0] as usize * (y as usize + dims[1] as usize * z as usize))
}

/// The place of point number `i` of a window of `dims` points from `low`.
pub(crate) fn place(low: Place, dims: [u32; 3], i: usize) -> Place {
    let (dx, dy) = (dims[0] as usize, dims[1] as usize);
    let (x, y, z) = (i % dx, (i / dx) % dy, i / (dx * dy));
    [low[0] + x as i32, low[1] + y as i32, low[2] + z as i32]
}

/// Every place of the window, in their numbers' order.
pub(crate) fn places(low: Place, dims: [u32; 3]) -> Vec<Place> {
    let n = dims.iter().map(|d| *d as usize).product();
    (0..n).map(|i| place(low, dims, i)).collect()
}

/// The point nearest to `p` (Bevy's world), in spacings.
pub(crate) fn point_of(p: Vec3, spacing: f32) -> Place {
    std::array::from_fn(|k| (p[k] / spacing).round() as i32)
}

/// The world position (Bevy's) of the place `p`: each part times the spacing.
pub(crate) fn world_of(p: Place, spacing: f32) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) * spacing
}

/// Where the camera stands in a window from `low`: the middle across, `below` points above the
/// bottom (the window's shape puts the camera there, `WindowShape::low_point`).
pub(crate) fn anchor(low: Place, dims: [u32; 3], below: i32) -> Place {
    [low[0] + (dims[0] / 2) as i32, low[1] + below, low[2] + (dims[2] / 2) as i32]
}

/// The window's next low for a camera at the point `camera`: none while it is within
/// [`STRAY_ACROSS`] of the anchor across (each of x and z) and [`STRAY_UP`] up or down; else the
/// window moved by whole [`STEP`]s on each axis the camera strayed on, nearest to the camera
/// (which then stands within half a step of the anchor on that axis).
pub(crate) fn recentre(low: Place, dims: [u32; 3], below: i32, camera: Place) -> Option<Place> {
    let at = anchor(low, dims, below);
    let mut out = low;
    let mut moved = false;
    for (k, stray) in [(0, STRAY_ACROSS), (1, STRAY_UP), (2, STRAY_ACROSS)] {
        let d = camera[k] - at[k];
        if d.abs() > stray {
            // Rounded to the nearest step: the remainder is at most half a step, under each stray.
            let steps = (d as f32 / STEP as f32).round() as i32;
            out[k] += steps * STEP;
            moved = true;
        }
    }
    moved.then_some(out)
}

/// The part two windows of the same dimensions share, as texels: where it starts in the old
/// window's texture and in the new one's (in a slab, past its shell), and its size, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Overlap {
    pub from: [u32; 3],
    pub to: [u32; 3],
    pub size: [u32; 3],
}

/// What windows of `dims` points from `old` and from `new` share; none where they meet nowhere.
pub(crate) fn overlap(old: Place, new: Place, dims: [u32; 3]) -> Option<Overlap> {
    let mut o = Overlap { from: [0; 3], to: [0; 3], size: [0; 3] };
    for k in 0..3 {
        let (lo, hi) = (old[k].max(new[k]), (i64::from(old[k]) + i64::from(dims[k])).min(i64::from(new[k]) + i64::from(dims[k])));
        let size = hi - i64::from(lo);
        if size <= 0 {
            return None;
        }
        // The shell's texel first.
        o.from[k] = (lo - old[k]) as u32 + 1;
        o.to[k] = (lo - new[k]) as u32 + 1;
        o.size[k] = size as u32;
    }
    Some(o)
}

/// The four copies of an overlap, one a slab: their origins in the old texture and the new one and
/// their size, in texels of the atlas (slabs one after another along z, `dims[2] + 2` apart).
pub(crate) fn slab_copies(o: &Overlap, dims: [u32; 3], slabs: u32) -> Vec<([u32; 3], [u32; 3], [u32; 3])> {
    let step = dims[2] + 2;
    (0..slabs).map(|s| ([o.from[0], o.from[1], o.from[2] + s * step], [o.to[0], o.to[1], o.to[2] + s * step], o.size)).collect()
}

/// What a point's texels are of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum State {
    /// Never solved: its texels are 0 (the stock light).
    Never,
    /// Solved in an earlier scene: kept until it is solved again.
    Stale,
    /// Solved in this scene.
    Fresh,
}

/// The order the window's points are solved in, a frame's batches at a time [design]: passes, each
/// taking every point once; a pass takes the points never solved first, then the stale ones, then
/// the others, each group nearest to the camera first (to a quarter of a spacing, [`BUCKETS`]).
/// While points not solved in this scene are left and the camera has moved [`REORDER`] spacings,
/// the order is made again from where it stands. After a scene swap every point is stale
/// ([`Schedule::stale_all`]): a pass starts again. A pass that ends with the order by distance alone
/// (made while every point was in one state) and the camera within [`REORDER`] of where it was made
/// keeps it: the same order, not made or written again, so a player who stands costs no order.
#[derive(Clone, Debug)]
pub(crate) struct Schedule {
    pub low: Place,
    pub dims: [u32; 3],
    pub state: Vec<State>,
    /// The pass's order (points' numbers), and how many points of it were taken so far (a count of
    /// points, not of batches: a batch size that changes in the middle of a pass, as a relight's
    /// does, then repeats a few points and skips none).
    pub order: Vec<u32>,
    pub next: u32,
    /// Where the order was made from (in spacings), and whether the device has it yet.
    pub from: Option<Vec3>,
    pub written: bool,
    /// The order is by distance alone: made while every point was in one state.
    pub plain: bool,
    /// Passes ended.
    pub passes: u64,
}

/// [design] The order's steps of nearness a spacing (a quarter of one each), and the most of them:
/// a point further off than that counts as that far.
pub(crate) const BUCKETS: f32 = 4.0;
const MOST_BUCKETS: usize = 1 << 14;

impl Schedule {
    pub(crate) fn new(low: Place, dims: [u32; 3]) -> Schedule {
        let n = dims.iter().map(|d| *d as usize).product();
        Schedule { low, dims, state: vec![State::Never; n], order: Vec::new(), next: 0, from: None, written: false, plain: false, passes: 0 }
    }

    pub(crate) fn len(&self) -> usize {
        self.state.len()
    }

    /// The same points' states in a window from `low`: those of the places both have kept (their
    /// texels are copied over), the others never solved; a pass starts again.
    pub(crate) fn moved(&self, low: Place) -> Schedule {
        let mut out = Schedule::new(low, self.dims);
        for (i, s) in out.state.iter_mut().enumerate() {
            if let Some(j) = index(self.low, self.dims, place(low, self.dims, i)) {
                *s = self.state[j];
            }
        }
        out.passes = self.passes;
        out
    }

    /// Another scene: what was solved is stale; a pass starts again.
    pub(crate) fn stale_all(&mut self) {
        for s in self.state.iter_mut().filter(|s| **s == State::Fresh) {
            *s = State::Stale;
        }
        self.order.clear();
    }

    /// How many points are in each state: never, stale, fresh.
    pub(crate) fn counts(&self) -> [usize; 3] {
        let mut c = [0; 3];
        for s in &self.state {
            c[*s as usize] += 1;
        }
        c
    }

    /// The share of the pass done, 0..1.
    pub(crate) fn sweep(&self) -> f32 {
        if self.order.is_empty() {
            return 0.0;
        }
        (self.next as f32 / self.order.len() as f32).min(1.0)
    }

    /// Whether every point is in one state.
    fn one_state(&self) -> bool {
        self.state.iter().all(|s| Some(s) == self.state.first())
    }

    /// The order made from `eye` (in spacings): by state, then by distance in steps of
    /// 1 / [`BUCKETS`] of a spacing, then by number. A counting sort over the states and the
    /// steps: one look at each point, no comparison sort, the order's buffer kept.
    fn reorder(&mut self, eye: Vec3) {
        let n = self.len();
        let [dx, dy, dz] = self.dims.map(|d| d as usize);
        let mut steps = Vec::with_capacity(n);
        let mut most = 0;
        for z in 0..dz {
            for y in 0..dy {
                for x in 0..dx {
                    let p = Vec3::new((self.low[0] + x as i32) as f32, (self.low[1] + y as i32) as f32, (self.low[2] + z as i32) as f32);
                    let step = (((p - eye).length() * BUCKETS) as usize).min(MOST_BUCKETS - 1);
                    most = most.max(step);
                    steps.push(step as u32);
                }
            }
        }
        let width = most + 1;
        let key = |i: usize, step: u32| self.state[i] as usize * width + step as usize;
        let mut at = vec![0u32; 3 * width + 1];
        for (i, step) in steps.iter().enumerate() {
            at[key(i, *step) + 1] += 1;
        }
        // Each key's first slot: the count of the keys before it.
        let mut sum = 0;
        for a in at.iter_mut() {
            sum += *a;
            *a = sum;
        }
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        order.resize(n, 0);
        for (i, step) in steps.iter().enumerate() {
            let k = key(i, *step);
            order[at[k] as usize] = i as u32;
            at[k] += 1;
        }
        self.order = order;
        self.plain = self.one_state();
        self.next = 0;
        self.from = Some(eye);
        self.written = false;
    }

    /// The batches due this frame: up to `count` batches of `batch` points from the order, the
    /// camera at `eye` (in spacings), from the batch the points taken so far end in. A new pass, or
    /// an order made again, comes first where it is due ([`Schedule::written`] then false: the
    /// device is to have it before these batches). Nothing is counted solved here:
    /// [`Schedule::solved`] does that once the batches go to the device with the order written.
    pub(crate) fn due(&mut self, eye: Vec3, batch: u32, count: u32) -> Range<u32> {
        let batch = batch.max(1);
        let len = self.len() as u32;
        if self.order.len() != self.len() || self.next >= len {
            let ended = !self.order.is_empty() && self.next >= len;
            if ended {
                self.passes += 1;
            }
            if ended && self.plain && self.from.is_some_and(|f| f.distance(eye) <= REORDER) && self.one_state() {
                self.next = 0;
            } else {
                self.reorder(eye);
            }
        } else if self.from.is_some_and(|f| f.distance(eye) > REORDER) && self.state.iter().any(|s| *s != State::Fresh) {
            self.reorder(eye);
        }
        let start = self.next / batch;
        start..(start + count.max(1)).min(len.div_ceil(batch))
    }

    /// The points of `batches` (of `batch` points each) counted solved: fresh, and the pass on past
    /// them.
    pub(crate) fn solved(&mut self, batches: Range<u32>, batch: u32) {
        let (batch, len) = (batch.max(1), self.len() as u32);
        for b in batches.clone() {
            let (lo, hi) = ((b * batch).min(len) as usize, ((b + 1) * batch).min(len) as usize);
            for i in &self.order[lo..hi] {
                self.state[*i as usize] = State::Fresh;
            }
        }
        if !batches.is_empty() {
            self.next = self.next.max((batches.end * batch).min(len));
        }
    }

    /// [`Schedule::due`] and [`Schedule::solved`] at once: this frame's batches, counted solved.
    #[cfg(test)]
    pub(crate) fn take(&mut self, eye: Vec3, batch: u32, count: u32) -> Range<u32> {
        let batches = self.due(eye, batch, count);
        self.solved(batches.clone(), batch);
        batches
    }
}

/// [design] How far the exterior's light moves before the window's kernel takes it again (the
/// exterior window's sun, #3009): of the ambient's and each directional's display value and of each
/// directional's direction, a part that moved by more than this times (1 + the larger of the two's
/// largest part). The sun turns about 0.1 degree a second at the game's default speed, so its
/// direction passes the step about every second; a lightning flash passes it at once.
pub(crate) const SKY_STEP: f32 = 1e-3;

/// Whether the exterior's light moved from `was` to `now` (each its ambient and its directionals)
/// past [`SKY_STEP`]: another number of directionals always has.
pub(crate) fn sky_moved(was: (V3, &[Directional]), now: (V3, &[Directional])) -> bool {
    let far = |a: V3, b: V3| (a - b).max_abs() > SKY_STEP * (1.0 + a.max_abs().max(b.max_abs()));
    was.1.len() != now.1.len() || far(was.0, now.0) || was.1.iter().zip(now.1).any(|(a, b)| far(a.display, b.display) || far(a.to_source, b.to_source))
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
