//! The room taken apart for the RT effects' own structure (slice S2, docs/design/rt-shadows.md "S2")
//! [design]: of the bounce light's tables (nvf_rtgi_live `Tables`, the room's primitives with those
//! without an alpha test first), each shape's runs of primitives with what the capture saw of it, and
//! which make the effects' static copy, the light fixtures, the housings beside a lamp and each shape
//! that may move. Pure; the tables and the room's own structure are not touched (its order is the
//! solver's).
//!
//! A scene instance's triangles are numbered together, in the instances' order
//! (`PreparedScene::instance_firsts`), and the tables keep that order within each of their two kinds
//! (`Tables` puts the primitives without an alpha test first, each kind in the scene's order), so a
//! shape's primitives are one run of each kind at the most.

use crate::light_shadows::FIXTURE_RADIUS;
use crate::rtgi_collect::assemble::{Moves, Part};
use crate::rtgi_volume::Place;
use bevy::math::Vec3;
use bevy::prelude::{info, warn, Entity};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// [design] The most shapes that are placed on their own. Past it the effects' structure is refused
/// (the lamps go back to ALC): every shape that may move past it counts, a fixture's too (which stays
/// classed among the fixtures), whatever the shapes' order.
pub(crate) const MOST_MOVABLES: usize = 4096;

/// Primitives `first..first + count` of the room's tables, all of one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) first: u32,
    pub(crate) count: u32,
    /// Alpha-tested (the second kind of the tables).
    pub(crate) alpha: bool,
}

/// A shape of the room (a scene instance with triangles): its entity and reference in the main world,
/// what may move it, whether it is a fixture's, a DOOR's, a housing beside a lamp; its runs; where it
/// was when the room was captured and its mesh's box.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shape {
    pub(crate) entity: Entity,
    pub(crate) reference: u32,
    pub(crate) moves: Moves,
    pub(crate) fixture: bool,
    /// Its reference's base is a DOOR record (the door check probes these alone).
    pub(crate) door: bool,
    /// Small (ALC's size test: its bounding sphere no larger than `FIXTURE_RADIUS`), unmarked and
    /// static: it may be a housing of any lamp, at the capture or later (ALC's per-lamp rule,
    /// light_shadows.rs `skip_fixtures`): the shader passes it for a ray toward a lamp within
    /// `FIXTURE_MARGIN` of its box, wherever that lamp is then; other lamps' rays meet it.
    pub(crate) housing: bool,
    pub(crate) runs: Vec<Run>,
    pub(crate) then: [[f32; 4]; 3],
    pub(crate) local_box: Option<([f32; 3], [f32; 3])>,
}

impl Shape {
    /// Whether it may move: by what the capture saw, or its reference repositioned since.
    pub(crate) fn may_move(&self, promoted: &BTreeSet<u32>) -> bool {
        self.moves != Moves::No || promoted.contains(&self.reference)
    }
}

/// The room as the effects' structure takes it: its shapes in the scene's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RoomParts {
    pub(crate) shapes: Vec<Shape>,
    /// All the room's primitives.
    pub(crate) primitives: u32,
    /// Of each reference its shapes' numbers.
    pub(crate) by_reference: std::collections::BTreeMap<u32, Vec<usize>>,
}

/// Which shapes go where in one structure.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Classes {
    /// The static copy: every primitive of a shape that does not move and is neither a fixture's nor
    /// a housing, as runs in the tables' order (those without an alpha test first).
    pub(crate) statics: Vec<Run>,
    /// The light fixtures' shapes that do not move (and any fixture past the most).
    pub(crate) fixtures: Vec<Run>,
    /// The housings' shapes, each placed on its own (their numbers in `shapes`).
    pub(crate) housings: Vec<usize>,
    /// The shapes that may move, each placed on its own (their numbers in `shapes`).
    pub(crate) movables: Vec<usize>,
    /// Shapes that may move past [`MOST_MOVABLES`], fixtures' among them: the structure is refused.
    pub(crate) left: usize,
}

impl RoomParts {
    /// Primitives in runs of these.
    pub(crate) fn count(runs: &[Run]) -> u32 {
        runs.iter().map(|r| r.count).sum()
    }

    /// The shapes' places in one structure: those whose reference is `promoted` (repositioned since
    /// the capture) may move too; at most `most` are placed on their own.
    pub(crate) fn classes(&self, promoted: &BTreeSet<u32>, most: usize) -> Classes {
        let mut out = Classes::default();
        let (mut statics, mut fixtures) = (Vec::new(), Vec::new());
        for (i, s) in self.shapes.iter().enumerate() {
            if s.runs.is_empty() {
                continue;
            }
            if s.may_move(promoted) {
                if out.movables.len() < most {
                    out.movables.push(i);
                } else {
                    out.left += 1;
                    if s.fixture {
                        fixtures.extend(&s.runs);
                    } else {
                        statics.extend(&s.runs);
                    }
                }
            } else if s.fixture {
                fixtures.extend(&s.runs);
            } else if s.housing {
                out.housings.push(i);
            } else {
                statics.extend(&s.runs);
            }
        }
        let started = crate::lamp_probe::on().then(std::time::Instant::now);
        let runs_in = (statics.len() + fixtures.len()) as u64;
        out.statics = merged(statics);
        out.fixtures = merged(fixtures);
        if let Some(t) = started {
            use crate::lamp_probe::{add, K};
            add(K::SplitMergeNs, t.elapsed().as_nanos() as u64);
            add(K::SplitClasses, 1);
            add(K::SplitRunsIn, runs_in);
            add(K::SplitRunsOut, (out.statics.len() + out.fixtures.len()) as u64);
        }
        out
    }

    /// The shapes placed on their own by what may move them: doors, other rigs, physics, items, and
    /// those repositioned since.
    pub(crate) fn kinds(&self, c: &Classes) -> [usize; 5] {
        let n = |m: Moves| c.movables.iter().filter(|i| self.shapes[**i].moves == m).count();
        [n(Moves::Door), n(Moves::Rig), n(Moves::Physics), n(Moves::Item), n(Moves::No)]
    }
}

/// Runs in the tables' order, those that touch merged.
fn merged(mut runs: Vec<Run>) -> Vec<Run> {
    runs.sort_by_key(|r| r.first);
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs {
        match out.last_mut() {
            Some(l) if l.alpha == r.alpha && l.first + l.count == r.first => l.count += r.count,
            _ => out.push(r),
        }
    }
    out
}

/// Adds primitive `p` to a list of runs: the last one grows where `p` follows it and is of its kind.
fn push(runs: &mut Vec<Run>, p: u32, alpha: bool) {
    match runs.last_mut() {
        Some(r) if r.alpha == alpha && r.first + r.count == p => r.count += 1,
        _ => runs.push(Run { first: p, count: 1, alpha }),
    }
}

/// Whether a shape at `then` with its mesh's box is small enough to be a housing of a lamp: ALC's size
/// test for a shape not marked as a fixture (light_shadows.rs `fixture_gap`: its box's half sides,
/// scaled, no longer than `FIXTURE_RADIUS`). Whether a lamp is within the margin of it is the shader's
/// to judge, against the lamp where it is then.
pub(crate) fn is_small(then: &[[f32; 4]; 3], local_box: Option<([f32; 3], [f32; 3])>) -> bool {
    let Some((lo, hi)) = local_box else { return false };
    let to_world = super::effects::affine(then);
    if !to_world.is_finite() || to_world.matrix3.determinant().abs() < 1e-12 {
        return false;
    }
    let m = to_world.matrix3;
    let scale = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    let radius = ((Vec3::from(hi) - Vec3::from(lo)) * 0.5 * scale).length();
    radius <= FIXTURE_RADIUS
}

/// The room's parts: `firsts` of each scene instance its first triangle and the number of triangles
/// last (`PreparedScene::instance_firsts`), `primitive` of each of the scene's triangles its
/// primitive in the tables (nvf_rtgi_live `Kept::primitive`), `opaque` the tables' primitives without
/// an alpha test, `parts` each instance's shape in the scene's order (rtgi_collect `Collected::parts`).
/// Refused where these do not agree.
#[cfg(test)]
pub(crate) fn split(firsts: &[u32], primitive: &[u32], opaque: u32, parts: &[Part]) -> Result<RoomParts, String> {
    split_until(firsts, primitive, opaque, parts, &|| false)
}

/// [`split`], given up once `cancel` says so (looked at every 64 Ki primitives).
pub(crate) fn split_until(firsts: &[u32], primitive: &[u32], opaque: u32, parts: &[Part], cancel: &dyn Fn() -> bool) -> Result<RoomParts, String> {
    let given_up = |i: usize| i.is_multiple_of(1 << 16) && cancel();
    let n = primitive.len();
    if firsts.len() != parts.len() + 1 {
        return Err(format!("{} instances' firsts for {} parts", firsts.len().saturating_sub(1), parts.len()));
    }
    if firsts.first() != Some(&0) || firsts.windows(2).any(|w| w[0] > w[1]) || firsts.last().copied() != Some(n as u32) {
        return Err(format!("the instances' firsts do not count up to the {n} triangles"));
    }
    if opaque as usize > n {
        return Err(format!("{opaque} primitives without an alpha test of {n}"));
    }
    // Of each primitive its scene triangle; each once.
    let mut order = vec![u32::MAX; n];
    for (tri, p) in primitive.iter().enumerate() {
        if given_up(tri) {
            return Err("given up (the room was let go)".into());
        }
        match order.get_mut(*p as usize) {
            Some(o) if *o == u32::MAX => *o = tri as u32,
            _ => return Err(format!("triangle {tri}: primitive {p} not there or twice")),
        }
    }
    let mut shapes: Vec<Shape> = parts
        .iter()
        .map(|p| {
            let s = p.seen;
            let housing = !s.fixture && s.moves == Moves::No && is_small(&p.world_from_local, p.local_box);
            Shape { entity: s.entity, reference: s.reference, moves: s.moves, fixture: s.fixture, door: s.door, housing, runs: Vec::new(), then: p.world_from_local, local_box: p.local_box }
        })
        .collect();
    for (p, tri) in order.iter().enumerate() {
        if given_up(p) {
            return Err("given up (the room was let go)".into());
        }
        // The instance whose triangles hold `tri`: the last whose first is at most it.
        let i = firsts.partition_point(|f| *f <= *tri) - 1;
        push(&mut shapes[i].runs, p as u32, p as u32 >= opaque);
    }
    let mut by_reference: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, s) in shapes.iter().enumerate() {
        by_reference.entry(s.reference).or_default().push(i);
    }
    Ok(RoomParts { shapes, primitives: n as u32, by_reference })
}

/// The room's parts as their thread hands them on (none yet: still at work; then the parts or why not).
pub(crate) type PartsSlot = Arc<Mutex<Option<Result<Arc<RoomParts>, String>>>>;

/// What the room is taken apart from, beside its kept room: shared with the entry's worker, never
/// copied (its instances' first triangles taken out of the prepared scene, its parts moved).
#[derive(Clone)]
pub(crate) struct PartsInputs {
    pub(crate) place: Place,
    pub(crate) firsts: Arc<Vec<u32>>,
    pub(crate) parts: Arc<Vec<Part>>,
}

/// A taking apart under way (or done): its slot, and the flag that stops it, set when this is let go
/// with its room (a visit left: an obsolete scan stops; its result was its room's alone anyway).
pub(crate) struct PartsWork {
    pub(crate) slot: PartsSlot,
    cancel: Arc<AtomicBool>,
}

impl Drop for PartsWork {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// The room taken apart on a thread of its own (started by the render world once it took the kept
/// room, after the entry's result was handed on), from `inputs` and the kept room's per-triangle map
/// (`primitive`, shared) and opaque count; one line when done.
pub(crate) fn start(inputs: PartsInputs, primitive: Arc<Vec<u32>>, opaque: u32) -> PartsWork {
    let slot = PartsSlot::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let (into, stop) = (slot.clone(), cancel.clone());
    let work = move || {
        let start = std::time::Instant::now();
        let p = inputs.place;
        let made = split_until(&inputs.firsts, &primitive, opaque, &inputs.parts, &|| stop.load(Ordering::Relaxed));
        let made = match made {
            Ok(parts) => {
                let c = parts.classes(&BTreeSet::new(), MOST_MOVABLES);
                info!(
                    "rt shadows: {:08X} visit {}: the room taken apart for the effects in {:.1} ms: {} shapes placed on their own, {} small shapes judged as housings, {} fixture primitives, {} static primitives",
                    p.cell,
                    p.travels,
                    start.elapsed().as_secs_f64() * 1e3,
                    c.movables.len(),
                    c.housings.len(),
                    RoomParts::count(&c.fixtures),
                    RoomParts::count(&c.statics)
                );
                Ok(Arc::new(parts))
            }
            Err(why) => {
                if !stop.load(Ordering::Relaxed) {
                    warn!("rt shadows: {:08X} visit {}: the room was not taken apart for the effects: {why}", p.cell, p.travels);
                }
                Err(why)
            }
        };
        *into.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
    };
    if let Err(e) = std::thread::Builder::new().name("rt shadows parts".into()).spawn(work) {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Err(format!("no thread to take the room apart on: {e}")));
    }
    PartsWork { slot, cancel }
}

/// The references repositioned since the capture (`moved`) that make the structure anew: those of a
/// shape that does not move yet. The promoted set with them, where there are any.
pub(crate) fn promote(parts: &RoomParts, promoted: &BTreeSet<u32>, moved: impl IntoIterator<Item = u32>) -> Option<BTreeSet<u32>> {
    let mut next = promoted.clone();
    for r in moved {
        let still = |i: &usize| parts.shapes.get(*i).is_some_and(|s| !s.runs.is_empty() && !s.may_move(promoted));
        if !next.contains(&r) && parts.by_reference.get(&r).is_some_and(|shapes| shapes.iter().any(still)) {
            next.insert(r);
        }
    }
    (next.len() > promoted.len()).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtgi_collect::assemble::PartSeen;

    fn part(n: u32, moves: Moves, fixture: bool) -> Part {
        let world_from_local = [[1.0, 0.0, 0.0, 1000.0 * n as f32], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        // Larger than ALC's radius: no housing (the housing test makes small ones).
        Part { seen: PartSeen { entity: Entity::from_raw_u32(n + 1).unwrap(), reference: 0x100 + n, fixture, moves, door: moves == Moves::Door }, world_from_local, local_box: Some(([0.0; 3], [300.0; 3])) }
    }

    /// The tables' rule (nvf_rtgi_live `Tables`): primitives without an alpha test first, each kind
    /// in the scene's order. Of each scene triangle its primitive, and the number without the test.
    fn tables(alpha: &[bool]) -> (Vec<u32>, u32) {
        let opaque: Vec<usize> = (0..alpha.len()).filter(|t| !alpha[*t]).collect();
        let tested: Vec<usize> = (0..alpha.len()).filter(|t| alpha[*t]).collect();
        let mut primitive = vec![0; alpha.len()];
        for (p, t) in opaque.iter().chain(&tested).enumerate() {
            primitive[*t] = p as u32;
        }
        (primitive, opaque.len() as u32)
    }

    /// Five shapes of 3, 2, 0, 2 and 3 triangles; the second a door, the fourth a fixture, the last
    /// clutter; some of each with an alpha test.
    fn room() -> (Vec<u32>, Vec<u32>, u32, Vec<Part>) {
        let firsts = vec![0, 3, 5, 5, 7, 10];
        let alpha = [false, true, false, false, true, false, false, true, false, true];
        let (primitive, opaque) = tables(&alpha);
        let parts = vec![part(0, Moves::No, false), part(1, Moves::Door, false), part(2, Moves::Rig, false), part(3, Moves::No, true), part(4, Moves::Physics, false)];
        (firsts, primitive, opaque, parts)
    }

    fn expand(runs: &[Run]) -> Vec<(u32, bool)> {
        runs.iter().flat_map(|r| (r.first..r.first + r.count).map(move |p| (p, r.alpha))).collect()
    }

    /// Every primitive in exactly one place: the static copy, the fixtures, a housing or one movable;
    /// a shape's runs are its own triangles' primitives (one run of each kind), the static copy holds
    /// none of a shape that may move, a fixture's go to the fixtures, a shape without triangles is none.
    #[test]
    fn every_primitive_once_movables_out_of_the_static_copy() {
        let (firsts, primitive, opaque, parts) = room();
        let r = split(&firsts, &primitive, opaque, &parts).unwrap();
        let c = r.classes(&BTreeSet::new(), MOST_MOVABLES);
        let shape_runs = |i: &usize| r.shapes[*i].runs.clone();
        let mut all: Vec<u32> = expand(&c.statics).into_iter().chain(expand(&c.fixtures)).chain(c.movables.iter().chain(&c.housings).flat_map(|i| expand(&shape_runs(i)))).map(|(p, _)| p).collect();
        all.sort_unstable();
        assert_eq!(all, (0..10).collect::<Vec<u32>>());
        for (p, alpha) in expand(&c.statics).into_iter().chain(expand(&c.fixtures)).chain(c.movables.iter().flat_map(|i| expand(&shape_runs(i)))) {
            assert_eq!(alpha, p >= opaque);
        }
        let of = |instance: usize| -> Vec<u32> {
            let mut v: Vec<u32> = (firsts[instance]..firsts[instance + 1]).map(|t| primitive[t as usize]).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(c.movables, vec![1, 4], "the door and the clutter; the rig without triangles is none");
        assert_eq!((r.shapes[1].moves, r.shapes[1].entity, r.shapes[1].reference), (Moves::Door, Entity::from_raw_u32(2).unwrap(), 0x101));
        let mut door: Vec<u32> = expand(&r.shapes[1].runs).into_iter().map(|(p, _)| p).collect();
        door.sort_unstable();
        assert_eq!(door, of(1));
        assert!(r.shapes.iter().all(|s| s.runs.len() <= 2 && s.runs.iter().filter(|r| r.alpha).count() <= 1));
        let mut fixture: Vec<u32> = expand(&c.fixtures).into_iter().map(|(p, _)| p).collect();
        fixture.sort_unstable();
        assert_eq!(fixture, of(3));
        let statics: Vec<u32> = expand(&c.statics).into_iter().map(|(p, _)| p).collect();
        assert!(of(1).iter().chain(&of(3)).chain(&of(4)).all(|p| !statics.contains(p)), "no door, fixture or clutter primitive in the static copy");
        assert_eq!(r.shapes[1].then, parts[1].world_from_local);
        assert_eq!(r.kinds(&c), [1, 0, 1, 0, 0]);
        assert_eq!((RoomParts::count(&c.statics), RoomParts::count(&c.fixtures), r.primitives, c.left), (3, 2, 10, 0));
        assert!(c.statics.windows(2).all(|w| w[0].first + w[0].count <= w[1].first && (w[0].alpha <= w[1].alpha)));
    }

    /// Past the most, every shape that may move is counted (the structure is refused), a fixture's
    /// too, which stays among the fixtures, never in the static copy.
    #[test]
    fn past_the_most_the_structure_is_refused_and_fixtures_stay_fixtures() {
        let (firsts, primitive, opaque, mut parts) = room();
        let r = split(&firsts, &primitive, opaque, &parts).unwrap();
        let c = r.classes(&BTreeSet::new(), 1);
        assert_eq!((c.movables.len(), c.left), (1, 1));
        parts[4] = part(4, Moves::Physics, true);
        let r = split(&firsts, &primitive, opaque, &parts).unwrap();
        let c = r.classes(&BTreeSet::new(), 1);
        assert_eq!((c.movables, c.left), (vec![1], 1), "a fixture past the most counts toward the refusal");
        assert_eq!(RoomParts::count(&c.fixtures), 5, "the fixture's 2 and the moving fixture's 3: still a fixture");
        assert_eq!(RoomParts::count(&c.statics), 3);
        // Whatever the order: the fixture first, the door past the most.
        let mut swapped = parts.clone();
        swapped.swap(1, 4);
        let r = split(&firsts, &primitive, opaque, &swapped).unwrap();
        assert_eq!(r.classes(&BTreeSet::new(), 1).left, 1);
    }

    /// A room of static shapes alone is one opaque run and one alpha-tested run: the room's own two
    /// geometries.
    #[test]
    fn a_static_room_is_the_rooms_own_two_runs() {
        let (firsts, primitive, opaque, _) = room();
        let parts: Vec<Part> = (0..5).map(|n| part(n, Moves::No, false)).collect();
        let c = split(&firsts, &primitive, opaque, &parts).unwrap().classes(&BTreeSet::new(), MOST_MOVABLES);
        assert_eq!(c.statics, vec![Run { first: 0, count: opaque, alpha: false }, Run { first: opaque, count: 10 - opaque, alpha: true }]);
    }

    /// ALC's size test: a small unmarked static shape is a housing whatever lamp is near it at the
    /// capture (a lamp moved or enabled beside it later is judged by the shader); one larger than the
    /// radius is static; a marked fixture stays a fixture; a small shape that may move is a movable.
    #[test]
    fn a_small_static_shape_is_a_housing() {
        let (firsts, primitive, opaque, mut parts) = room();
        for p in &mut parts {
            p.local_box = Some(([0.0; 3], [1.0; 3]));
        }
        let r = split(&firsts, &primitive, opaque, &parts).unwrap();
        assert!(r.shapes[0].housing, "small, static, no lamp near it at the capture");
        assert!(!r.shapes[3].housing, "a fixture is a fixture's");
        assert!(!r.shapes[1].housing, "a door moves: a movable, judged at its pose");
        let c = r.classes(&BTreeSet::new(), MOST_MOVABLES);
        assert_eq!(c.housings, vec![0]);
        assert!(c.statics.is_empty());
        let big = [[200.0, 0.0, 0.0, 0.0], [0.0, 200.0, 0.0, 0.0], [0.0, 0.0, 200.0, 0.0]];
        assert!(!is_small(&big, Some(([0.0; 3], [1.0; 3]))), "larger than the radius: a room piece");
        assert!(is_small(&big, Some(([0.0; 3], [0.5; 3]))), "half sides of 50 scaled: within 128");
        assert!(!is_small(&big, None));
    }

    /// A taking apart given up when asked (its room let go) says so and makes nothing.
    #[test]
    fn a_taking_apart_stops_when_its_room_is_let_go() {
        let (firsts, primitive, opaque, parts) = room();
        assert!(split_until(&firsts, &primitive, opaque, &parts, &|| true).is_err());
        assert!(split_until(&firsts, &primitive, opaque, &parts, &|| false).is_ok());
    }

    /// A reference repositioned after the capture makes its static shapes movable; one already movable
    /// or not in the room changes nothing.
    #[test]
    fn a_repositioned_reference_is_promoted() {
        let (firsts, primitive, opaque, parts) = room();
        let r = split(&firsts, &primitive, opaque, &parts).unwrap();
        let none = BTreeSet::new();
        assert_eq!(promote(&r, &none, [0x101, 0x999]), None, "the door moves already; 0x999 is not here");
        let next = promote(&r, &none, [0x100]).unwrap();
        assert_eq!(next, BTreeSet::from([0x100]));
        let c = r.classes(&next, MOST_MOVABLES);
        assert_eq!(c.movables, vec![0, 1, 4]);
        assert!(c.statics.is_empty());
        assert_eq!(r.kinds(&c)[4], 1, "one placed on its own for its repositioning");
        assert_eq!(promote(&r, &next, [0x100]), None);
    }

    /// Inputs that do not agree are refused.
    #[test]
    fn disagreeing_inputs_are_refused() {
        let (firsts, primitive, opaque, parts) = room();
        assert!(split(&firsts[1..], &primitive, opaque, &parts).is_err());
        assert!(split(&firsts, &primitive[1..], opaque, &parts).is_err());
        assert!(split(&firsts, &primitive, 11, &parts).is_err());
        let mut twice = primitive.clone();
        twice[0] = twice[1];
        assert!(split(&firsts, &twice, opaque, &parts).is_err());
        assert!(split(&firsts, &primitive, opaque, &parts[1..]).is_err());
    }
}
