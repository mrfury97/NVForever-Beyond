//! Long ways round: what the direct way over the navmesh is closed by, for the log
//! (issue #9535). Nothing here changes a path.
//!
//! A path far longer than the straight line between its ends may be all the ground allows,
//! or something shut or dear on the direct way: an obstacle that cuts the navmesh
//! ([`crate::obstacles`]), a door that opens in place and is closed to the actor, a navmesh
//! switched off, or a kind of triangle the actor keeps off or pays more for. One more search
//! with all of that open finds the direct way, and what it crosses is the answer.

use crate::graph::{EdgeKind, NavGraph, NONE};
use crate::path::{Path, PathParams, Place, SNAP_RADIUS};
use crate::record::tri_flags;
use serde::Serialize;

/// A path within one space is a long way round when it is more than this many times as
/// long as the straight line between its ends, and [`DETOUR_EXTRA`] longer [design, #9535:
/// it only decides what is logged].
pub const DETOUR_TIMES: f32 = 4.0;
/// See [`DETOUR_TIMES`]; game units (two exterior cells) [design].
pub const DETOUR_EXTRA: f32 = 8192.0;
/// The most triangles the search for the direct way looks at [design]: a direct way is
/// short, and this is some 10 ms.
const DIRECT_BUDGET: usize = 50_000;

/// The way there would be with everything open ([`NavGraph::direct_way`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DirectWay {
    pub length: f32,
    /// Enabled obstacles that cut it (references).
    pub obstacles: Vec<u32>,
    /// Doors on it that open in place and are closed to the actor (references).
    pub doors: Vec<u32>,
    /// Navmeshes on it that are switched off.
    pub navmeshes: Vec<u32>,
    /// Triangles it crosses that are closed to a large creature, when the actor is one.
    pub large: usize,
    /// Water triangles, closed to the actor or costing it more than land.
    pub water: usize,
    /// Triangles steeper than the actor climbs.
    pub steep: usize,
    /// Edges narrower than the actor's clearance.
    pub narrow: usize,
    /// Triangles in places it keeps away from ([`PathParams::avoid`]).
    pub avoided: usize,
}

/// Whether `path` is a long way round ([`DETOUR_TIMES`]) from `from` to `to`.
pub fn is_detour(path: &Path, from: Place, to: Place) -> bool {
    let straight = (0..3).map(|i| (from.pos[i] - to.pos[i]).powi(2)).sum::<f32>().sqrt();
    from.space == to.space && path.legs.len() == 1 && path.length > straight * DETOUR_TIMES && path.length > straight + DETOUR_EXTRA
}

impl NavGraph {
    /// The way from `from` to `to` in one space with everything open that may be closed to
    /// an actor with `p`, and what it crosses that is closed or dear to it. `None` when the
    /// navmesh has no such way within [`DIRECT_BUDGET`] triangles: then nothing that opens
    /// or closes is to blame.
    pub fn direct_way(&self, from: Place, to: Place, p: &PathParams) -> Option<DirectWay> {
        if from.space != to.space {
            return None;
        }
        let open = PathParams {
            through_closed: true,
            preferred_cost: 1.0,
            water_cost: 1.0,
            avoid: Vec::new(),
            avoid_cost: 1.0,
            // The narrowest the actor's own search ever asks for.
            radius: p.fallback.as_ref().map_or(p.radius, |f| f.radius.min(p.radius)),
            max_expanded: DIRECT_BUDGET,
            fallback: None,
            ..p.clone()
        };
        let (start, s_at) = self.nearest(from.space, from.pos, SNAP_RADIUS)?;
        let (goal, g_at) = self.nearest(to.space, to.pos, SNAP_RADIUS)?;
        let leg = self.leg_in_space(start, s_at, goal, g_at, from.space, &open)?;
        let mut out = DirectWay {
            length: leg.points.windows(2).map(|w| (0..3).map(|i| (w[0][i] - w[1][i]).powi(2)).sum::<f32>().sqrt()).sum(),
            obstacles: Vec::new(),
            doors: Vec::new(),
            navmeshes: Vec::new(),
            large: 0,
            water: 0,
            steep: 0,
            narrow: 0,
            avoided: 0,
        };
        for (i, &t) in leg.corridor.iter().enumerate() {
            let tri = &self.tris[t as usize];
            if self.cut.get(t as usize).is_some_and(|&c| c > 0) {
                out.obstacles.extend(self.obstacles.iter().filter(|(_, o)| o.cuts_now() && o.tris.contains(&t)).map(|(&r, _)| r));
            }
            if !self.door_tri_open(t, p) {
                out.doors.extend(self.door_tris.get(&t).into_iter().flatten().filter(|&&d| !self.in_place_door_open(d, p)));
            }
            let mesh = self.mesh_of(t);
            if !mesh.enabled {
                out.navmeshes.push(mesh.form_id);
            }
            out.large += usize::from(p.large && tri.has(tri_flags::NO_LARGE_CREATURES));
            out.water += usize::from(tri.has(tri_flags::WATER) && (!p.water || p.water_cost > 1.0));
            out.steep += usize::from(p.max_slope_deg.is_some_and(|m| self.up[t as usize] < m.to_radians().cos() - 1e-4));
            let c = self.centre(t);
            out.avoided += usize::from(p.avoid_cost > 1.0 && p.avoid.iter().any(|(at, r)| (0..3).map(|i| (at[i] - c[i]).powi(2)).sum::<f32>() <= r * r));
            if let Some(&n) = leg.corridor.get(i + 1) {
                let width = |e: usize| {
                    let (a, b) = self.portal(t, e);
                    (a[0] - b[0]).hypot(a[1] - b[1])
                };
                let rim = |k: usize| self.boundary_vertex[tri.v[k] as usize];
                out.narrow += usize::from((0..3).any(|e| tri.next[e] == n && n != NONE && tri.kind[e] != EdgeKind::Boundary && rim(e) && rim((e + 1) % 3) && width(e) < p.radius));
            }
        }
        for list in [&mut out.obstacles, &mut out.doors, &mut out.navmeshes] {
            list.sort_unstable();
            list.dedup();
        }
        Some(out)
    }
}
