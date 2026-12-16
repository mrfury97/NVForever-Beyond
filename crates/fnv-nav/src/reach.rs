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

use crate::graph::{EdgeKind, NavGraph, NONE};
use std::collections::HashMap;

/// The walkable areas joined by drops and doors ([`NavGraph::drop_door_links`]).
#[derive(Debug, Default)]
pub(crate) struct DropDoorLinks {
    /// For each area, the other areas a downward ledge link or a door from it lands in.
    out: HashMap<u32, Vec<u32>>,
    /// A link lands on a usable triangle with no area label (a navmesh with no space):
    /// the labels do not cover every way, so the check answers nothing [design].
    unlabelled: bool,
}

impl NavGraph {
    /// The links of [`DropDoorLinks`], built from the current area labels on first use
    /// and dropped whenever they are relabelled ([`NavGraph::compute_areas`],
    /// [`NavGraph::recompute_areas_for_spaces`]). One pass over the triangles' edges and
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
            for (t, tri) in self.tris.iter().enumerate() {
                for e in 0..3 {
                    if tri.kind[e] == EdgeKind::LedgeDown && tri.next[e] != NONE {
                        add(&mut links, t as u32, tri.next[e]);
                    }
                }
            }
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
