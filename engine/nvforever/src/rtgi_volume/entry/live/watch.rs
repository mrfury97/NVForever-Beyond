//! Whether the light of a room changed enough to light it again (docs/design/rtgi-live.md "What
//! starts a round") [design]: the light of each frame held against the last one accepted, from plain
//! values. A lamp that comes or goes, or goes dark or bright, counts at once; a lasting change of its
//! numbers once that lamp's (or the ambient's, a directional's) same new numbers have held for
//! [`HOLD`] frames, and not again within [`GAP`]; a lamp
//! that keeps moving is held at its accepted place until it rests ([`REST`]); the part of a colour
//! that follows the clock is taken once a game hour.

use crate::rtgi_collect::assemble::LampSeen;
use crate::rtgi_collect::capture::{LampRow, LightSeen};
use bevy::prelude::Entity;
use nvf_rtgi::Directional;
use std::collections::HashMap;

/// A part of a light's brightest channel, of a lamp's range, or of a unit direction, that a change
/// has to pass to count (the prototype's, `rt-game-3009` live.rs `PART`).
pub(super) const PART: f32 = 1e-3;
/// Seconds a lamp has to rest before its new place counts (as the prototype's doors, 0.4 s).
pub(super) const REST: f32 = 0.4;
/// Frames the same changed numbers (within [`PART`] of each other) have to hold before they count:
/// what one frame shows and the next takes back, or a colour that keeps cycling, starts no work.
pub(super) const HOLD: u32 = 3;
/// Seconds between two lights accepted for their numbers at the least: what changes slowly but
/// without end (a colour cycling over seconds) is a round every half second at the most.
pub(super) const GAP: f32 = 0.5;
/// [design, #8342] Switches of one lamp taken within [`GAP`]: a switch off and back on both at
/// once; a lamp that keeps flipping waits for the gap after them.
pub(super) const FLIPS: u32 = 2;
/// Game hours that one frame may move the clock before it is a jump (a wait, a time set): normal play
/// moves it about a ten-thousandth an hour a frame [observed: TimeScale 30, sky.rs].
const JUMP: f32 = 0.25;

/// Why a light was accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    /// A lamp or a directional came or went.
    Members,
    /// A lamp went dark or bright, or became a spot or a point.
    Switched,
    /// Its numbers, a change that held.
    Values,
    /// The Pip-Boy light (8L's transient lane alone).
    Torch(Torch),
}

impl Change {
    pub(super) fn text(self) -> &'static str {
        match self {
            Change::Members => "a lamp came or went",
            Change::Switched => "a lamp went dark or bright",
            Change::Values => "a lasting change of the lamps' numbers",
            Change::Torch(t) => t.text(),
        }
    }
}

/// What the Pip-Boy light did (8L's [`TorchWatch`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Torch {
    Came,
    Went,
    Moved,
    Turned,
    Rested,
    Power,
    /// The lane was refused for the visit: the light is left out from now on.
    LeftOut,
    /// The Pip-Boy bounce switched off by its play-test key: the light left out until it is on.
    SwitchedOff,
}

impl Torch {
    fn text(self) -> &'static str {
        match self {
            Torch::Came => "the Pip-Boy light came",
            Torch::Went => "the Pip-Boy light went",
            Torch::Moved => "the Pip-Boy light moved",
            Torch::Turned => "the Pip-Boy light turned",
            Torch::Rested => "the Pip-Boy light came to rest",
            Torch::Power => "the Pip-Boy light changed power",
            Torch::LeftOut => "the Pip-Boy light left out, the transient lane refused for this visit",
            Torch::SwitchedOff => "the Pip-Boy light left out, its bounce switched off",
        }
    }
}

/// [design, 8L] Units the Pip-Boy light moves, and degrees it turns, from the accepted pose before
/// it is a light at once (a quarter of a grid step; a sliver of its cone).
pub(super) const TORCH_MOVED: f32 = 16.0;
pub(super) const TORCH_TURNED_DEG: f32 = 2.0;
/// Still: within this many units and degrees of the pose the rest began at (its anchor, not the last
/// frame's: a slow pan or a sway that adds up leaves it, #8342).
const TORCH_STILL: f32 = 0.5;
const TORCH_STILL_DEG: f32 = 0.1;
/// [design, #8342] Units and degrees a resting pose has to be off the accepted one before it counts:
/// wider than the stillness itself, so a pose that rests within a sway of the accepted one is not
/// taken again and again.
pub(super) const TORCH_REST_MOVED: f32 = 2.0 * TORCH_STILL;
pub(super) const TORCH_REST_DEG: f32 = 2.5 * TORCH_STILL_DEG;
/// Seconds still before a resting pose (off the accepted one by [`TORCH_REST_MOVED`] or
/// [`TORCH_REST_DEG`]) counts.
pub(super) const TORCH_SETTLE: f32 = 0.1;
/// A part of its brightest channel its power changes by before it counts, held [`HOLD`] frames.
pub(super) const TORCH_POWER: f32 = 0.1;

fn length(v: &[f32; 3]) -> f32 {
    v.iter().map(|c| c * c).sum::<f32>().sqrt()
}

fn distance(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    length(&std::array::from_fn(|k| a[k] - b[k]))
}

/// Degrees between two facings (of a spot; none, none: 0).
fn degrees(a: Option<[f32; 3]>, b: Option<[f32; 3]>) -> f32 {
    match (a, b) {
        (Some(a), Some(b)) => {
            let dot = (0..3).map(|k| a[k] * b[k]).sum::<f32>() / (length(&a) * length(&b)).max(f32::MIN_POSITIVE);
            dot.clamp(-1.0, 1.0).acos().to_degrees()
        }
        (None, None) => 0.0,
        _ => 180.0,
    }
}

/// The Pip-Boy light as 8L's transient lane watches it [design]: held against the last accepted
/// (jitter under the thresholds never adds up to work; a slow creep crosses them in the end). It
/// comes and goes at once, moves and turns at once past [`TORCH_MOVED`] and [`TORCH_TURNED_DEG`],
/// its resting pose counts once still for [`TORCH_SETTLE`], its power once it has been off the accepted
/// one by [`TORCH_POWER`] and more for [`HOLD`] frames in a row (a pose taken meanwhile keeps the power accepted). No gap and no rest of a lamp's: the opposite of the
/// room's lamps.
#[derive(Clone, Debug, Default)]
pub(super) struct TorchWatch {
    accepted: Option<LampSeen>,
    /// The pose the present stillness began at (its anchor): still while within [`TORCH_STILL`]
    /// and [`TORCH_STILL_DEG`] of it.
    last: Option<LampSeen>,
    still: f32,
    /// Consecutive frames the power has been off the accepted one by [`TORCH_POWER`] and more.
    power_held: u32,
    left_out: bool,
    /// Left out by the switch (not a refusal): taken in again when it is on.
    switched: bool,
    /// The switch's presses as the watch last met them (a press it never met, as in a pause of the
    /// writes, made what it accepted stale).
    gen: u32,
    /// What it accepted is stale: its next frame states the light again (it comes, or it went).
    restate: bool,
}

impl TorchWatch {
    pub(super) fn accepted(&self) -> Option<LampSeen> {
        self.accepted
    }

    /// The lane refused for the visit: the light left out from now on (a light at once if it was in).
    pub(super) fn leave_out(&mut self) -> Option<Torch> {
        if std::mem::replace(&mut self.left_out, true) {
            return None;
        }
        self.last = None;
        self.accepted.take().map(|_| Torch::LeftOut)
    }

    /// The Pip-Boy bounce switched off: the light left out while it is (a light at once if it was
    /// in, whose round closes the episode as any light without it does).
    pub(super) fn switch_off(&mut self) -> Option<Torch> {
        if self.left_out {
            return None;
        }
        self.switched = true;
        self.leave_out().map(|_| Torch::SwitchedOff)
    }

    /// The Pip-Boy bounce on, after `gen` presses of its switch: a light the switch left out is
    /// watched again from nothing, so that its next frame with the light comes and begins an
    /// episode. One accepted before a press the watch never met (the switch pressed off and on
    /// while the writes were paused: its light may not have been handed on) is kept, and its next
    /// frame states it again: the light comes again if it is there, or goes if it was put out
    /// meanwhile (the render world may have it). One a refusal left out stays out.
    pub(super) fn switch_on(&mut self, gen: u32) {
        let stale = std::mem::replace(&mut self.gen, gen) != gen;
        if self.left_out && !self.switched {
            return;
        }
        if std::mem::take(&mut self.switched) {
            (self.left_out, self.last, self.accepted, self.still, self.power_held) = (false, None, None, 0.0, 0);
        } else if stale {
            self.restate = true;
        }
    }

    /// A frame's Pip-Boy light (none while it is off), `dt` seconds after the last: why it is
    /// accepted, if it is.
    pub(super) fn frame(&mut self, now: Option<LampSeen>, dt: f32) -> Option<Torch> {
        if self.left_out {
            return None;
        }
        // Stated again after a press the watch never met: there, it comes again at once; gone, it
        // goes below as it would.
        if std::mem::take(&mut self.restate) {
            if let Some(n) = now {
                (self.last, self.accepted, self.still, self.power_held) = (Some(n), Some(n), 0.0, 0);
                return Some(Torch::Came);
            }
        }
        let (now, was) = match (now, self.accepted) {
            (None, None) => {
                self.last = None;
                return None;
            }
            (Some(_), None) => {
                (self.last, self.still, self.power_held, self.accepted) = (now, 0.0, 0, now);
                return Some(Torch::Came);
            }
            (None, Some(_)) => {
                (self.last, self.still, self.power_held, self.accepted) = (None, 0.0, 0, None);
                return Some(Torch::Went);
            }
            (Some(n), Some(w)) => (n, w),
        };
        // Still against the anchor of this rest, not the last frame: what creeps away from it
        // (a slow pan, a sway that adds up) starts its rest again from where it is (#8342).
        let still = self.last.is_some_and(|l| distance(&l.position, &now.position) < TORCH_STILL && degrees(l.cone.map(|c| c.0), now.cone.map(|c| c.0)) < TORCH_STILL_DEG);
        if still {
            self.still += dt.max(0.0);
        } else {
            (self.last, self.still) = (Some(now), 0.0);
        }
        let facing = |l: &LampSeen| l.cone.map(|c| c.0);
        // Its power first: a change has to hold, whatever the pose does meanwhile.
        // Consecutive frames off the accepted power by a tenth and more.
        let off = apart(&now.display, &was.display) >= TORCH_POWER * size(&was.display).max(f32::MIN_POSITIVE);
        self.power_held = if off { self.power_held + 1 } else { 0 };
        let powered = self.power_held >= HOLD;
        let posed = if distance(&now.position, &was.position) >= TORCH_MOVED {
            Some(Torch::Moved)
        } else if degrees(facing(&now), facing(&was)) >= TORCH_TURNED_DEG {
            Some(Torch::Turned)
        } else if self.still >= TORCH_SETTLE && (distance(&now.position, &was.position) >= TORCH_REST_MOVED || degrees(facing(&now), facing(&was)) >= TORCH_REST_DEG) {
            Some(Torch::Rested)
        } else {
            None
        };
        if posed.is_none() && !powered {
            return None;
        }
        // A pose is taken at once; the power accepted stays until its own change has held (a
        // flicker in the frame of a turn does not enter the light).
        let mut taken = now;
        if powered {
            self.power_held = 0;
        } else {
            taken.display = was.display;
        }
        (self.still, self.accepted) = (0.0, Some(taken));
        Some(posed.unwrap_or(Torch::Power))
    }
}

/// The game's clock as live updates see it: another hour, or a jump, makes another epoch, in which
/// the colours that follow the clock are taken again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Clock {
    hour: Option<f32>,
    pub(super) epoch: u64,
}

impl Clock {
    pub(super) fn step(&mut self, hour: Option<f32>) -> u64 {
        let Some(h) = hour.filter(|h| h.is_finite()) else { return self.epoch };
        if let Some(was) = self.hour {
            let moved = (h - was).rem_euclid(24.0);
            if was.floor() != h.floor() || (moved > JUMP && moved < 24.0 - JUMP) {
                self.epoch += 1;
            }
        }
        self.hour = Some(h);
        self.epoch
    }
}

/// A lamp's place and, of a spot, where it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    position: [f32; 3],
    facing: Option<[f32; 3]>,
}

impl Pose {
    fn of(l: &LampSeen) -> Pose {
        Pose { position: l.position, facing: l.cone.map(|c| c.0) }
    }

    /// Whether it moved from `was`, by [`PART`] of its range (a unit at the least) or of a unit direction.
    fn moved(&self, was: &Pose, range: f32) -> bool {
        let facing = match (self.facing, was.facing) {
            (Some(a), Some(b)) => apart(&a, &b) > PART,
            (a, b) => a.is_some() != b.is_some(),
        };
        facing || apart(&self.position, &was.position) > PART * range.abs().max(1.0)
    }
}

/// A lamp's rest: the place it last stopped at, and for how long it has stayed within it.
#[derive(Clone, Copy, Debug)]
struct Rest {
    at: Pose,
    still: f32,
}

fn size(v: &[f32; 3]) -> f32 {
    v.iter().fold(0.0f32, |m, c| m.max(c.abs()))
}

fn apart(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    size(&std::array::from_fn(|k| a[k] - b[k]))
}

/// Within [`PART`] of the brighter; black stays black.
fn same_display(a: &[f32; 3], b: &[f32; 3]) -> bool {
    apart(a, b) <= PART * size(a).max(size(b))
}

fn dark(d: &[f32; 3]) -> bool {
    size(d) == 0.0
}

fn same_lamp(a: &LampSeen, b: &LampSeen) -> bool {
    let range = a.range.abs().max(b.range.abs());
    let cone = match (a.cone, b.cone) {
        (Some((d, i, o)), Some((e, j, p))) => apart(&d, &e) <= PART && (i - j).abs() <= PART && (o - p).abs() <= PART,
        (None, None) => true,
        _ => false,
    };
    cone && same_display(&a.display, &b.display) && (a.range - b.range).abs() <= PART * range && apart(&a.position, &b.position) <= PART * range.max(1.0)
}

/// A lamp went dark or bright, or became a spot or a point ([`Change::Switched`]).
fn switched(a: &LampSeen, b: &LampSeen) -> bool {
    dark(&a.display) != dark(&b.display) || a.cone.is_some() != b.cone.is_some()
}

fn same_directional(a: &Directional, b: &Directional) -> bool {
    same_display(&a.display.0, &b.display.0) && apart(&a.to_source.0, &b.to_source.0) <= PART
}

/// How `now` differs from `was`, both with their lamps by entity and their directionals in order.
pub(super) fn differs(now: &LightSeen, was: &LightSeen) -> Option<Change> {
    let members = now.lamps.len() != was.lamps.len() || now.directionals.len() != was.directionals.len() || now.lamps.iter().zip(&was.lamps).any(|(a, b)| a.entity != b.entity);
    if members {
        return Some(Change::Members);
    }
    let pairs = || now.lamps.iter().zip(&was.lamps).map(|(a, b)| (&a.lamp, &b.lamp));
    let directionals = || now.directionals.iter().zip(&was.directionals);
    if pairs().any(|(a, b)| switched(a, b)) || directionals().any(|(a, b)| dark(&a.display.0) != dark(&b.display.0)) {
        return Some(Change::Switched);
    }
    let same = same_display(&now.ambient, &was.ambient) && pairs().all(|(a, b)| same_lamp(a, b)) && directionals().all(|(a, b)| same_directional(a, b));
    (!same).then_some(Change::Values)
}

/// The lamps by entity, the directionals in one order: as they are compared.
fn ordered(mut l: LightSeen) -> LightSeen {
    l.lamps.sort_by_key(|r| r.entity);
    l.directionals.sort_by_key(|d| (d.to_source.0.map(f32::to_bits), d.display.0.map(f32::to_bits)));
    l
}

/// The light of a visit's room: the entry's, the one accepted last, and what decides the next.
#[derive(Debug)]
pub(super) struct Watch {
    entry: LightSeen,
    accepted: LightSeen,
    /// Changes of numbers waiting, each lamp's, the ambient's and each directional's on its own: the
    /// last frame's numbers, and for how many frames they have held. One that keeps changing holds
    /// its own back, and no other.
    lamps_held: HashMap<Entity, (LampSeen, u32)>,
    ambient_held: Option<([f32; 3], u32)>,
    directionals_held: Vec<Option<(Directional, u32)>>,
    /// Seconds since a light was last accepted for its numbers.
    since: f32,
    rest: HashMap<Entity, Rest>,
    /// The emittance factors, as taken in `epoch`.
    clock: HashMap<Entity, [f32; 3]>,
    epoch: u64,
    /// Each lamp's switches (dark or bright, spot or point) accepted: seconds since the first of
    /// its window, and how many in it. One that keeps flipping (a light driven by its model's
    /// loop) is [`FLIPS`] rounds every [`GAP`] at the most (#8342); a switch off and back on is
    /// both taken at once.
    flipped: HashMap<Entity, (f32, u32)>,
}

impl Watch {
    /// From the light the entry was solved in (taken in the frame of its capture), in `epoch`.
    pub(super) fn new(entry: LightSeen, epoch: u64) -> Watch {
        // The lamps as captured, the light the entry was solved in; the factor cached is the one that
        // was on each lamp then, so a frame with nothing changed gives the same light.
        let entry = ordered(entry);
        let clock = entry.lamps.iter().filter_map(|r| Some((r.entity, r.emitted?.factor))).collect();
        let rest = entry.lamps.iter().map(|r| (r.entity, Rest { at: Pose::of(&r.lamp), still: REST })).collect();
        Watch { accepted: entry.clone(), entry, lamps_held: HashMap::new(), ambient_held: None, directionals_held: Vec::new(), since: GAP, rest, clock, epoch, flipped: HashMap::new() }
    }

    pub(super) fn accepted(&self) -> &LightSeen {
        &self.accepted
    }

    /// The light accepted is the entry's, within [`PART`]: its round gives the entry's volume again.
    pub(super) fn as_entry(&self) -> bool {
        differs(&self.accepted, &self.entry).is_none()
    }

    /// A frame's light, `dt` seconds after the last, in the clock's `epoch`: why it is accepted, if
    /// it is. Nothing is accepted that is within [`PART`] of the last accepted light, however long
    /// it creeps there: it is held against that one, not the last frame's.
    pub(super) fn frame(&mut self, now: LightSeen, dt: f32, epoch: u64) -> Option<Change> {
        let mut now = ordered(now);
        if epoch != self.epoch {
            self.clock.clear();
            self.epoch = epoch;
        }
        let present: Vec<Entity> = now.lamps.iter().map(|r| r.entity).collect();
        self.rest.retain(|e, _| present.binary_search(e).is_ok());
        self.flipped.retain(|e, _| present.binary_search(e).is_ok());
        for (t, _) in self.flipped.values_mut() {
            *t += dt.max(0.0);
        }
        for row in &mut now.lamps {
            // Its power, visibility and the exposure as they are; the source's factor as taken.
            if let Some(e) = row.emitted {
                let factor = *self.clock.entry(row.entity).or_insert(e.factor);
                row.lamp.display = e.display(factor);
            }
            self.rest_lamp(row, dt);
        }
        self.since += dt.max(0.0);
        let Some(change) = differs(&now, &self.accepted) else {
            self.forget_held();
            return None;
        };
        if change == Change::Switched {
            // The lamps that switched; where each of them has had its [`FLIPS`] in the present
            // [`GAP`] (no directional among them), it waits: taken once the gap has passed, as it
            // then stands.
            let switched: Vec<Entity> = now.lamps.iter().zip(&self.accepted.lamps).filter(|(a, b)| switched(&a.lamp, &b.lamp)).map(|(a, _)| a.entity).collect();
            let directional = now.directionals.iter().zip(&self.accepted.directionals).any(|(a, b)| dark(&a.display.0) != dark(&b.display.0));
            if !directional && !switched.is_empty() && switched.iter().all(|e| self.flipped.get(e).is_some_and(|(t, n)| *t < GAP && *n >= FLIPS)) {
                return None;
            }
            for e in switched {
                let f = self.flipped.entry(e).or_insert((0.0, 0));
                *f = if f.0 < GAP && f.1 > 0 { (f.0, f.1 + 1) } else { (0.0, 1) };
            }
        }
        if change != Change::Values {
            self.forget_held();
            self.accepted = now;
            return Some(change);
        }
        // The same members: each part that changed counts once its own new numbers have held.
        let mut next = self.accepted.clone();
        let mut ready = false;
        for (i, row) in now.lamps.iter().enumerate() {
            if same_lamp(&row.lamp, &next.lamps[i].lamp) {
                self.lamps_held.remove(&row.entity);
                continue;
            }
            let h = self.lamps_held.entry(row.entity).or_insert((row.lamp, 0));
            *h = if same_lamp(&row.lamp, &h.0) { (row.lamp, h.1 + 1) } else { (row.lamp, 1) };
            if h.1 >= HOLD {
                next.lamps[i] = *row;
                ready = true;
            }
        }
        if same_display(&now.ambient, &next.ambient) {
            self.ambient_held = None;
        } else {
            let h = self.ambient_held.get_or_insert((now.ambient, 0));
            *h = if same_display(&now.ambient, &h.0) { (now.ambient, h.1 + 1) } else { (now.ambient, 1) };
            if h.1 >= HOLD {
                next.ambient = now.ambient;
                ready = true;
            }
        }
        self.directionals_held.resize(now.directionals.len(), None);
        for (i, d) in now.directionals.iter().enumerate() {
            if same_directional(d, &next.directionals[i]) {
                self.directionals_held[i] = None;
                continue;
            }
            let h = self.directionals_held[i].get_or_insert((*d, 0));
            *h = if same_directional(d, &h.0) { (*d, h.1 + 1) } else { (*d, 1) };
            if h.1 >= HOLD {
                next.directionals[i] = *d;
                ready = true;
            }
        }
        if !ready || self.since < GAP {
            return None;
        }
        self.since = 0.0;
        self.accepted = next;
        // What was taken is the accepted one now; what still waits keeps its count.
        let accepted = &self.accepted;
        self.lamps_held.retain(|e, h| accepted.lamps.binary_search_by_key(e, |r| r.entity).is_ok_and(|i| !same_lamp(&h.0, &accepted.lamps[i].lamp)));
        if self.ambient_held.is_some_and(|h| same_display(&h.0, &accepted.ambient)) {
            self.ambient_held = None;
        }
        for (h, d) in self.directionals_held.iter_mut().zip(&accepted.directionals) {
            if h.is_some_and(|h| same_directional(&h.0, d)) {
                *h = None;
            }
        }
        Some(Change::Values)
    }

    fn forget_held(&mut self) {
        self.lamps_held.clear();
        self.ambient_held = None;
        self.directionals_held.clear();
    }

    /// The restless-lamp rule: a lamp that moved in the last [`REST`] seconds is taken at its
    /// accepted place (a new one at its own).
    fn rest_lamp(&mut self, row: &mut LampRow, dt: f32) {
        let pose = Pose::of(&row.lamp);
        let rest = self.rest.entry(row.entity).or_insert(Rest { at: pose, still: 0.0 });
        if pose.moved(&rest.at, row.lamp.range) {
            *rest = Rest { at: pose, still: 0.0 };
        } else {
            rest.still += dt.max(0.0);
        }
        if rest.still >= REST {
            return;
        }
        let Ok(i) = self.accepted.lamps.binary_search_by_key(&row.entity, |r| r.entity) else { return };
        let held = Pose::of(&self.accepted.lamps[i].lamp);
        row.lamp.position = held.position;
        if let (Some(cone), Some(facing)) = (row.lamp.cone.as_mut(), held.facing) {
            cone.0 = facing;
        }
    }
}
