//! A cheap answer, before the safe-drop retry (#2532) searches triangles, to "can the
//! goal be reached at all with every drop and every door?" (#3273).
//!
//! The ordinary search ([`NavGraph::find_path`] without drops) settles most unreachable
//! goals at once, from the walkable areas and the doors between them. The retry with safe
//! drops cannot use those labels (a drop joins areas they keep apart), so it ran A* over
//! everything walking, drops and doors reach: up to `max_expanded` (400,000) triangles,
//! about 95 ms, for goals nothing leads to [observed 2026-11-21, issue #3273: a group in
//! WastelandNV near (-24358, 28603) bound for about (-28508, 32620), 15 such searches in
//! one soak lap].
//!
//! Here the walkable areas are joined by every downward ledge link and every door,
//! whatever its height, lock, state or the actor's limits: a graph that over-approximates
//! what any safe-drop search can walk ([design]). When it gives no way from the start's
//! area to the goal's, no search can find one, so the retry is skipped; when it gives one,
//! the retry runs as before and its result is unchanged.

use crate::graph::{NavGraph, NONE};
use crate::path::PathParams;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The walkable areas joined by drops and doors ([`NavGraph::drop_door_links`]).
#[derive(Debug, Default)]
pub(crate) struct DropDoorLinks {
    /// For each area, the other areas a downward ledge link or a door from it lands in.
    out: HashMap<u32, Vec<u32>>,
    /// A link lands on a usable triangle with no area label (a navmesh with no space):
    /// the labels do not cover every way, so the check answers nothing [design].
    unlabelled: bool,
    /// The downward ledge edges (triangle, edge) leaving each area for another one, in the
    /// order of [`NavGraph::ledge_down_edges`].
    downs: HashMap<u32, Vec<(u32, u8)>>,
    /// The climbs the same.
    ups: HashMap<u32, Vec<(u32, u8)>>,
    /// The downward ledge edges, and the climbs, that land in each area from another one.
    downs_into: HashMap<u32, Vec<(u32, u8)>>,
    ups_into: HashMap<u32, Vec<(u32, u8)>>,
}

/// The ledge links one search may use, as one-way links between walkable areas
/// ([design, #5547]): safe drops; with [`PathParams::ledges`] every drop and the climbs
/// within reach (#9493). Links stay within a space, so a route over these and the doors
/// keeps every leg's A* to one space.
///
/// Whether the actor may use a link is asked only for the areas the search comes to
/// ([design, #8592]). Asking it of every ledge of the load order, for every search, took
/// about 19 ms a search however short the way [observed 2026-12-17, issue #8592: eight
/// ghouls alarmed in one frame, 163 ms].
pub(crate) struct Drops<'a> {
    graph: &'a NavGraph,
    p: &'a PathParams,
    /// [`Drops::reach`]'s answers so far.
    reached: RefCell<HashMap<u32, Rc<[u32]>>>,
    /// How many ledge edges were asked about (for the tests).
    pub(crate) asked: Cell<usize>,
    /// Doors checked before those that lead away from the goal are left out
    /// ([`crate::path::REVERSE_DOOR_CHECK_AFTER`]; the tests set their own).
    pub(crate) prune_after: usize,
}

impl<'a> Drops<'a> {
    pub(crate) fn new(graph: &'a NavGraph, p: &'a PathParams) -> Drops<'a> {
        Drops { graph, p, reached: RefCell::default(), asked: Cell::new(0), prune_after: crate::path::REVERSE_DOOR_CHECK_AFTER }
    }

    /// Those of `edges` the actor may take.
    fn open<'e>(&'e self, edges: Option<&'e Vec<(u32, u8)>>) -> impl Iterator<Item = (u32, u32)> + 'e {
        edges.into_iter().flatten().filter_map(|&(t, e)| {
            self.asked.set(self.asked.get() + 1);
            self.graph.passable(t, e as usize, self.p).map(|n| (t, n))
        })
    }

    /// `area` and every area reached from it by these links, nearest first.
    pub(crate) fn reach(&self, area: u32) -> Rc<[u32]> {
        if let Some(r) = self.reached.borrow().get(&area) {
            return r.clone();
        }
        let links = self.graph.drop_door_links();
        let mut out = vec![area];
        let mut seen = HashSet::from([area]);
        let mut at = 0;
        while at < out.len() {
            let from = out[at];
            let ups = links.ups.get(&from).filter(|_| self.p.ledges);
            for (_, n) in self.open(links.downs.get(&from)).chain(self.open(ups)) {
                let b = self.graph.area[n as usize];
                if seen.insert(b) {
                    out.push(b);
                }
            }
            at += 1;
        }
        let out: Rc<[u32]> = out.into();
        self.reached.borrow_mut().insert(area, out.clone());
        out
    }

    /// The areas one of these links leads from into `area`.
    pub(crate) fn leading_to(&self, area: u32) -> Vec<u32> {
        let links = self.graph.drop_door_links();
        let ups = links.ups_into.get(&area).filter(|_| self.p.ledges);
        self.open(links.downs_into.get(&area)).chain(self.open(ups)).map(|(t, _)| self.graph.area[t as usize]).collect()
    }
}

impl NavGraph {
    /// The links of [`DropDoorLinks`], built from the current area labels on first use
    /// and dropped whenever they are relabelled ([`NavGraph::compute_areas`],
    /// [`NavGraph::recompute_areas_for_spaces`]). One pass over the ledge edges and
    /// the doors, far less than one search of the whole mesh.
    pub(crate) fn drop_door_links(&self) -> &DropDoorLinks {
        self.drop_door_links_cache.get_or_init(|| {
            let mut links = DropDoorLinks::default();
            let add = |links: &mut DropDoorLinks, from: u32, to: u32| {
                let a = self.area.get(from as usize).copied().unwrap_or(NONE);
                if a == NONE {
                    return;
                }
                let b = self.area.get(to as usize).copied().unwrap_or(NONE);
                if b == NONE {
                    links.unlabelled |= (to as usize) < self.tris.len() && self.usable(to);
                    return;
                }
                if a != b {
                    let list = links.out.entry(a).or_default();
                    if !list.contains(&b) {
                        list.push(b);
                    }
                }
            };
            for &(t, e) in &self.ledge_down_edges {
                add(&mut links, t, self.tris[t as usize].next[e as usize]);
            }
            let across = |edges: &[(u32, u8)], out: &mut HashMap<u32, Vec<(u32, u8)>>, into: &mut HashMap<u32, Vec<(u32, u8)>>| {
                for &(t, e) in edges {
                    let (a, b) = (self.area[t as usize], self.area[self.tris[t as usize].next[e as usize] as usize]);
                    // Nothing goes over from, or onto, a cut or switched-off triangle.
                    if a != NONE && b != NONE && a != b {
                        out.entry(a).or_default().push((t, e));
                        into.entry(b).or_default().push((t, e));
                    }
                }
            };
            across(&self.ledge_down_edges, &mut links.downs, &mut links.downs_into);
            across(&self.ledge_up_edges, &mut links.ups, &mut links.ups_into);
            for (&from, list) in &self.doors {
                for d in list {
                    add(&mut links, from, d.to);
                }
            }
            links
        })
    }

    /// Whether triangle `goal` provably cannot be reached from triangle `start` even with
    /// every drop counted safe and every door open ([`DropDoorLinks`]). `false` when a way
    /// may exist or the labels cannot tell (either end, or a link's landing, unlabelled).
    pub(crate) fn no_drop_or_door_reaches(&self, start: u32, goal: u32) -> bool {
        let area = |t: u32| self.area.get(t as usize).copied().unwrap_or(NONE);
        let (a_s, a_g) = (area(start), area(goal));
        if a_s == NONE || a_g == NONE || a_s == a_g {
            return false;
        }
        let links = self.drop_door_links();
        if links.unlabelled {
            return false;
        }
        let mut seen = std::collections::HashSet::from([a_s]);
        let mut queue = vec![a_s];
        while let Some(a) = queue.pop() {
            for &b in links.out.get(&a).map_or(&[][..], Vec::as_slice) {
                if b == a_g {
                    return false;
                }
                if seen.insert(b) {
                    queue.push(b);
                }
            }
        }
        true
    }
}
