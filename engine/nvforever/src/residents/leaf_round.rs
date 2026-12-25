//! The way round a door's open leaf (#9287) [design: our own rule; how the original's
//! actors get round one is not known].
//!
//! The navmesh runs through a doorway and knows nothing of where the leaf stands once it
//! has swung open. An actor whose way runs into the leaf, or that has got between the leaf
//! and the wall beside the opening, was turned aside a few times and then put down past
//! what blocked it ([`super::Advice::Skip`]). Here a short walk round the leaf is looked
//! for first: over the leaf's corners and the middle of the opening to a place further on
//! along the path, every stretch one its body can walk
//! ([`fnv_phys::PhysWorld::character_way`]). It is looked for as soon as the actor finds
//! itself stuck, and once when it has opened a door whose leaf came to rest across its
//! way. With no such walk the stuck rule goes on as before.
//!
//! The walk is kept beside the path, not in it: Follow packages plan a new path every half
//! second, from where the actor is.
//!
//! Log: `actor … walks round the open leaf of …`.

use super::{unstuck, Advice, Unstuck};
use bevy::log::info;
use fnv_nav::{Follower, NavGraph, Place, Space, Walker};
use nvf_play::doors::Doors;
use nvf_play::phys::PhysState;
use std::collections::HashMap;

/// How far on along the path the walk may join it again, game units, first choice first
/// [design: past the leaf of the widest gate seen, 200 units, then less].
const REJOIN: [f32; 3] = [240.0, 160.0, 80.0];
/// A leaf this near to the straight way there may be what the actor is stuck at, game units
/// [design: a body's width and a little more].
const NEAR: f32 = 64.0;
/// What the walk keeps from the leaf beyond the body's radius, game units, the wider first
/// [design: 14 leaves room to cut a corner; 5 for a narrow opening].
const CLEAR: [f32; 2] = [14.0, 5.0];
/// The longest walk round, game units [design: up and down both sides of a 260-unit gate
/// and on to the path].
const LONGEST: f32 = 800.0;
/// The most stretches tried for one walk [design: bounds the cost of a search, which is
/// made once an actor is stuck].
const STRETCHES: usize = 48;
/// A leaf's part shorter than this is no leaf (a handle), game units [design].
const LEAF_SHORTEST: f32 = 32.0;
/// After no walk was found the next is looked for this much later, seconds [design: at the
/// stuck rule's next detour].
const LOOK_AGAIN: f32 = 1.5;
/// After a walk that got stuck itself, the stuck rule alone for this long, seconds [design:
/// over its four detours and its skip].
const GIVEN_UP: f32 = 10.0;
/// A point of the walk counts as reached within this, game units [design].
const REACHED: f32 = 8.0;

/// A walk round an open leaf under way.
struct Round {
    door: u32,
    space: Space,
    points: Vec<[f32; 3]>,
    /// The point walked to.
    at: usize,
    /// Given up at this time (elapsed seconds).
    until: f32,
    /// Where the actor's path went when this was planned.
    goal: Option<Place>,
    /// The corner of the path walked to from the walk's end: its leg, index and place.
    then: (usize, usize, [f32; 3]),
}

/// The walks round open leaves, by actor.
#[derive(Default)]
pub(super) struct LeafRounds {
    walks: HashMap<u32, Round>,
    /// No walk is looked for until this time.
    wait: HashMap<u32, f32>,
    /// The door an actor has just opened, its leaf to be looked at.
    opened: HashMap<u32, u32>,
}

/// The actor asking, and where it is.
pub(super) struct Asks<'a> {
    pub id: u32,
    pub feet: [f32; 3],
    pub walker: &'a Walker,
    pub now: f32,
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl LeafRounds {
    /// Actor `id` has opened `door` and walks on through it.
    pub fn opened(&mut self, id: u32, door: u32) {
        self.opened.insert(id, door);
    }

    /// The way of `who`'s walk round a leaf, and how much of it is left; `None` with none
    /// under way. One that is done moves `f` on to where it joins the path.
    pub fn way(&mut self, who: &Asks, doors: &Doors, f: &mut Follower) -> Option<([f32; 2], f32)> {
        let r = self.walks.get_mut(&who.id)?;
        let same_goal = match (r.goal, f.destination()) {
            (Some(a), Some(b)) => a.space == b.space && flat(a.pos, b.pos) <= fnv_nav::follow::SAME_TRIP,
            _ => false,
        };
        let stray = flat(who.feet, r.points[r.at]) > LONGEST;
        if who.now > r.until || r.space != who.walker.space || !same_goal || stray || doors.is_open(r.door) != Some(true) {
            self.walks.remove(&who.id);
            return None;
        }
        while r.at < r.points.len() {
            let (from, q) = (r.points[r.at - 1], r.points[r.at]);
            let d = flat(who.feet, q);
            let past = (who.feet[0] - q[0]) * (q[0] - from[0]) + (who.feet[1] - q[1]) * (q[1] - from[1]) >= 0.0;
            if d > REACHED && !(past && d < 2.0 * REACHED) {
                let left = d + r.points[r.at..].windows(2).map(|w| flat(w[0], w[1])).sum::<f32>();
                return Some(([(q[0] - who.feet[0]) / d, (q[1] - who.feet[1]) / d], left));
            }
            r.at += 1;
        }
        // On the path again, unless a new one was planned meanwhile.
        let (leg, next, corner) = r.then;
        if f.leg == leg && f.path.legs.get(leg).and_then(|l| l.points.get(next)) == Some(&corner) {
            f.next = f.next.max(next);
        }
        self.walks.remove(&who.id);
        None
    }

    /// What `rule` advises `who`, heading `dir`, with the walks round open leaves: stuck,
    /// or with a leaf just opened across its way, it sets off on one if there is one.
    #[allow(clippy::too_many_arguments)]
    pub fn advise(&mut self, who: &Asks, rule: Option<&mut Unstuck>, dir: [f32; 2], dt: f32, f: &Follower, nav: &NavGraph, doors: &Doors, phys: &mut PhysState) -> Advice {
        let opened = self.opened.remove(&who.id);
        let Some(rule) = rule else { return Advice::Head(dir) };
        let detours = rule.detours;
        let advice = rule.advise_moved(who.feet, dir, dt);
        let stuck = rule.detours > detours || advice == Advice::Skip;
        if self.walks.contains_key(&who.id) {
            if stuck {
                // The walk round got stuck too: what stops it is not the leaf.
                self.walks.remove(&who.id);
                self.wait.insert(who.id, who.now + GIVEN_UP);
            }
            return advice;
        }
        if !(stuck || opened.is_some()) || self.wait.get(&who.id).is_some_and(|&t| who.now < t) {
            return advice;
        }
        self.wait.remove(&who.id);
        let Some(r) = plan(who, f, nav, doors, phys, opened.filter(|_| !stuck)) else {
            if stuck {
                self.wait.insert(who.id, who.now + LOOK_AGAIN);
            }
            return advice;
        };
        let length: f32 = r.points.windows(2).map(|w| flat(w[0], w[1])).sum();
        info!(
            "actor {:08X} walks round the open leaf of {:08X} from ({:.0}, {:.0}, {:.0}), {length:.0} units by {} corners",
            who.id, r.door, who.feet[0], who.feet[1], who.feet[2], r.points.len() - 2
        );
        *rule = unstuck(rule.speed);
        let to = r.points[1];
        let d = flat(who.feet, to).max(1e-3);
        self.walks.insert(who.id, r);
        Advice::Head([(to[0] - who.feet[0]) / d, (to[1] - who.feet[1]) / d])
    }
}

/// The walk for `who` round the open leaf that keeps it from its path `f`, or `None` when
/// no open leaf stands near its way, nothing solid does, or there is no walk round.
/// `opened`: only the leaf of that door, and only when the straight way runs into it.
fn plan(who: &Asks, f: &Follower, nav: &NavGraph, doors: &Doors, phys: &mut PhysState, opened: Option<u32>) -> Option<Round> {
    let leg = f.path.legs.get(f.leg).filter(|l| l.space == who.walker.space)?;
    let (height, radius) = phys.npcs.get(&who.id).map(|b| (b.ch.params.height, b.ch.params.radius))?;
    let feet = who.feet;
    // The open leaves about, once for all the places to join the path at.
    let reach = REJOIN[0] + NEAR;
    let mut leaves: Vec<(u32, [[f32; 2]; 4])> = Vec::new();
    for door in doors.ids().filter(|&d| opened.is_none_or(|o| o == d) && doors.is_open(d) == Some(true)) {
        for part in phys.world.ref_keyframed_boxes(door) {
            let long = side(part.corners, 0).max(side(part.corners, 1));
            if long >= LEAF_SHORTEST && part.z.0 < feet[2] + height && part.z.1 > feet[2] && to_box(feet, feet, part.corners) <= reach {
                leaves.push((door, part.corners));
            }
        }
    }
    if leaves.is_empty() {
        return None;
    }
    for c in f.skip_candidates(feet, &REJOIN).into_iter().filter(|c| c.along > 0.0) {
        let Some(to) = nav.skip_surface(leg, &c) else { continue };
        let mut near: Vec<(f32, u32, [[f32; 2]; 4])> = leaves.iter().map(|&(d, b)| (to_box(feet, to, b), d, b)).filter(|l| l.0 <= NEAR).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.truncate(2);
        let Some(&(_, door, _)) = near.first() else { continue };
        match phys.npc_way(who.id, feet, to) {
            // Nothing solid in the way: another actor stands there, or it is on its way.
            Ok(_) => return None,
            Err(by) if opened.is_some_and(|o| !by.iter().any(|b| matches!(b, fnv_phys::world::Owner::Ref { form_id, .. } if *form_id == o))) => return None,
            Err(_) => {}
        }
        for clear in CLEAR {
            let mut via: Vec<[f32; 2]> = near.iter().flat_map(|l| corners_off(l.2, radius + clear)).collect();
            via.extend(near.iter().filter_map(|l| nav.in_place.get(&l.1)).map(|d| d.centre()).map(|c| [c[0], c[1]]));
            if let Some(points) = shortest(phys, who.id, feet, to, &via) {
                let length: f32 = points.windows(2).map(|w| flat(w[0], w[1])).sum();
                let until = who.now + 2.0 + 3.0 * length / who.walker.moving_speed().max(1.0);
                let corner = *leg.points.get(c.next)?;
                return Some(Round { door, space: leg.space, points, at: 1, until, goal: f.destination(), then: (f.leg, c.next, corner) });
            }
        }
    }
    None
}

/// The shortest walk for actor `id` from `from` to `to` over any of `via`, each stretch
/// one its body can walk; the first and last points are the ends.
fn shortest(phys: &mut PhysState, id: u32, from: [f32; 3], to: [f32; 3], via: &[[f32; 2]]) -> Option<Vec<[f32; 3]>> {
    // Places 0 (the start), then `via`, then the end; a place's height is where the way to
    // it ends.
    let mut at: Vec<[f32; 3]> = vec![from];
    at.extend(via.iter().map(|v| [v[0], v[1], from[2]]));
    at.push(to);
    let end = at.len() - 1;
    let mut best = vec![(f32::INFINITY, 0usize); at.len()];
    let mut done = vec![false; at.len()];
    best[0].0 = 0.0;
    let mut tries = 0;
    loop {
        // The place whose way on to the end could be shortest (A*).
        let rest = |i: usize| best[i].0 + flat(at[i], at[end]);
        let i = (0..at.len()).filter(|&i| !done[i] && rest(i) <= LONGEST).min_by(|&a, &b| rest(a).total_cmp(&rest(b)))?;
        if i == end {
            break;
        }
        done[i] = true;
        for j in 1..at.len() {
            let len = best[i].0 + flat(at[i], at[j]);
            if done[j] || len >= best[j].0 || (i == 0 && j == end) {
                continue;
            }
            tries += 1;
            if tries > STRETCHES {
                return None;
            }
            if let Ok(feet) = phys.npc_way(id, at[i], at[j]) {
                best[j] = (len, i);
                at[j] = feet;
            }
        }
    }
    let (mut way, mut i) = (vec![at[end]], end);
    while i != 0 {
        i = best[i].1;
        way.push(at[i]);
    }
    way.reverse();
    Some(way)
}

/// The length of side `k` (0 or 1) of a box seen from above.
fn side(b: [[f32; 2]; 4], k: usize) -> f32 {
    (b[k + 1][0] - b[k][0]).hypot(b[k + 1][1] - b[k][1])
}

/// The corners of a box seen from above, `off` further out along both of its sides.
fn corners_off(b: [[f32; 2]; 4], off: f32) -> [[f32; 2]; 4] {
    let axis = |k: usize| {
        let len = side(b, k).max(1e-3);
        [(b[k + 1][0] - b[k][0]) / len * off, (b[k + 1][1] - b[k][1]) / len * off]
    };
    let (u, v) = (axis(0), axis(1));
    let out = |i: usize, su: f32, sv: f32| [b[i][0] + su * u[0] + sv * v[0], b[i][1] + su * u[1] + sv * v[1]];
    [out(0, -1.0, -1.0), out(1, 1.0, -1.0), out(2, 1.0, 1.0), out(3, -1.0, 1.0)]
}

/// How far the line `a`–`b` passes from a box, seen from above (0: through or in it).
fn to_box(a: [f32; 3], b: [f32; 3], c: [[f32; 2]; 4]) -> f32 {
    let (a, b) = ([a[0], a[1]], [b[0], b[1]]);
    let cross = |o: [f32; 2], p: [f32; 2], q: [f32; 2]| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    let sides: Vec<f32> = (0..4).map(|i| cross(c[i], c[(i + 1) % 4], a)).collect();
    if sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0) {
        return 0.0;
    }
    let point = |p: [f32; 2], s: [f32; 2], e: [f32; 2]| {
        let d = [e[0] - s[0], e[1] - s[1]];
        let l2 = d[0] * d[0] + d[1] * d[1];
        let t = if l2 > 1e-6 { (((p[0] - s[0]) * d[0] + (p[1] - s[1]) * d[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
        (p[0] - s[0] - t * d[0]).hypot(p[1] - s[1] - t * d[1])
    };
    (0..4)
        .map(|i| {
            let (s, e) = (c[i], c[(i + 1) % 4]);
            if cross(a, b, s) * cross(a, b, e) < 0.0 && cross(s, e, a) * cross(s, e, b) < 0.0 {
                return 0.0;
            }
            point(a, s, e).min(point(b, s, e)).min(point(s, a, b)).min(point(e, a, b))
        })
        .fold(f32::INFINITY, f32::min)
}

#[cfg(test)]
#[path = "leaf_round_tests.rs"]
mod tests;
