//! Co-op replication: players in one game in different places, far apart [design: step 1
//! and the AI half of step 2 of the multi-area plan].
//!
//! The host's game simulates each guest's surroundings as it does its own while the
//! guest is away from it:
//!
//! - **Scripts, OnLoad and packages**: the cells around each guest are in
//!   `Game::loaded_cells` with the host's (`Game::set_coop_cells`).
//! - **The AI's high process**: the residents there walk, take up their packages and
//!   fight every frame (`Streamer::coop_areas`, `residents::simulated`), on the navmesh:
//!   the host's physics covers its own cells only, so there is no collision there.
//! - **Drawing**: each guest draws its own surroundings (its own streamer), with the
//!   host's actors there where the host's AI has them (`Residents::simulated_undrawn`,
//!   sent on the actor stream as the drawn ones are, `share_npcs`).
//!
//! A guest in the host's drawn cells adds nothing. Doors and fast travel move only the
//! one who uses them; a script moving the host's player takes everyone (`leash`).

use super::*;
use fnv_nav::Space;
use std::collections::BTreeSet;

/// Exterior cells searched each way from a guest's cell: three cells cover the actor
/// stream's [`super::replication::REACH`] (9000 units) even when the guest stands at the
/// edge of its cell, before filtering by exact cell distance.
const AROUND: i32 = 3;
/// How often the areas' cost is logged, seconds.
const LOG_EVERY: f32 = 10.0;

/// The host's record of its guests' areas.
#[derive(Default)]
pub(super) struct Areas {
    /// Each guest away from the host: its place and centre cell (exterior grid).
    last: Vec<(u8, Place, (i32, i32))>,
    last_log: f32,
    frames: u32,
    frame_secs: f32,
    /// Seconds since the last cost line in the poses of the residents the AI moves, in the
    /// whole of `share_npcs` (those included) and in the far fights.
    pub(super) poses_secs: f64,
    pub(super) share_secs: f64,
    pub(super) far_secs: f64,
    /// `Residents::ai_seconds` at the last cost line.
    ai_secs: f64,
}

/// The host's side, each frame: the guests' surroundings join what it simulates.
#[allow(clippy::type_complexity)]
pub(super) fn coop_areas(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    mut streamer: ResMut<Streamer>,
    (mut script, residents, world, loc): (Option<ResMut<nvf_play::script::ScriptState>>, Option<Res<Residents>>, Option<Res<WorldData>>, Option<Res<Location>>),
) {
    let coop = &mut *coop;
    let hosting = coop.link.as_ref().is_some_and(|l| l.is_host());
    let game = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    let (Some(game), Some(world), Some(loc), true) = (game, world, loc, hosting) else {
        if !streamer.coop_areas.is_empty() {
            streamer.coop_areas.clear();
        }
        return;
    };
    let here = place_of(&loc);
    let mut areas = Vec::new();
    let mut now_list = Vec::new();
    let mut cells = BTreeSet::new();
    for (&id, p) in coop.peers.iter().filter(|(_, p)| !p.lost) {
        let Some((_, s)) = p.samples.back() else { continue };
        let centre = fnv_world::cell_of(s.feet[0], s.feet[1]);
        match s.place {
            Place::Interior(c) => {
                if here == s.place {
                    continue;
                }
                areas.push(fnv_ai::LoadedArea { space: Space::Interior(c), cells: Default::default() });
                cells.insert(FormId(c));
            }
            Place::Exterior(w) => {
                let same_world = here == s.place && w == world.world && streamer.interior.is_none();
                // In the host's drawn cells: simulated there already.
                if same_world && streamer.loaded.contains_key(&centre) {
                    continue;
                }
                let around: BTreeSet<_> = exterior_cells_within_reach(s.feet, super::replication::REACH)
                    .into_iter()
                    .filter(|c| !same_world || !streamer.loaded.contains_key(c))
                    .collect();
                if around.is_empty() {
                    continue;
                }
                areas.push(fnv_ai::LoadedArea { space: Space::World(w), cells: around });
                if let Some(c) = game.world.placed.world_grid.get(&FormId(w)).and_then(|g| g.get(&centre)) {
                    cells.insert(*c);
                }
            }
        }
        now_list.push((id, s.place, centre));
    }
    if now_list != coop.areas.last {
        for (id, place, centre) in &now_list {
            if !coop.areas.last.iter().any(|(i, p, c)| i == id && p == place && c == centre) {
                info!("co-op areas: player {} is away from the host, in {}: its surroundings are simulated here", id + 1, place_name(&world, *place, *centre));
            }
        }
        for (id, ..) in coop.areas.last.iter().filter(|(i, ..)| !now_list.iter().any(|(j, ..)| j == i)) {
            info!("co-op areas: player {} is back in the host's area (or gone)", id + 1);
        }
        coop.areas.last = now_list;
    }
    if streamer.coop_areas != areas {
        streamer.coop_areas = areas;
    }
    game.set_coop_cells(cells);
    // The cost: frame time, the process's memory and each area's actors, now and then.
    let a = &mut coop.areas;
    a.frames += 1;
    a.frame_secs += time.delta_secs();
    let now = time.elapsed_secs();
    if now - a.last_log >= LOG_EVERY {
        let undrawn = residents.as_deref().map(|r| r.simulated_undrawn(&world, &streamer)).unwrap_or_default();
        let per: Vec<String> = streamer
            .coop_areas
            .iter()
            .zip(&a.last)
            .map(|(area, (id, place, centre))| {
                let n = undrawn.iter().filter(|x| area.holds(x.2, x.3)).count();
                format!("player {} in {}: {n} actors simulated undrawn", id + 1, place_name(&world, *place, *centre))
            })
            .collect();
        info!(
            "co-op areas: {} away from the host; host frame avg {:.2} ms over {} frames; private memory {} MB; script cells {}{}{}",
            per.len(),
            1000.0 * a.frame_secs / a.frames.max(1) as f32,
            a.frames,
            private_mb().map_or("?".into(), |m| m.to_string()),
            game.loaded_cells.len(),
            if per.is_empty() { "" } else { "; " },
            per.join("; ")
        );
        // What of it these actors cost, for a before and after (#9598).
        let ms = |s: f64| 1000.0 * s / f64::from(a.frames.max(1));
        let ai = residents.as_deref().map_or(0.0, |r| r.ai_seconds);
        info!(
            "co-op cost: per frame: residents' AI {:.3} ms, their poses {:.3} ms, NPC states {:.3} ms (poses included), far fights {:.3} ms; {} actors simulated undrawn",
            ms((ai - a.ai_secs).max(0.0)),
            ms(a.poses_secs),
            ms(a.share_secs),
            ms(a.far_secs),
            undrawn.len()
        );
        (a.ai_secs, a.poses_secs, a.share_secs, a.far_secs) = (ai, 0.0, 0.0, 0.0);
        a.last_log = now;
        a.frames = 0;
        a.frame_secs = 0.0;
    }
}

/// Exterior grid cells around `feet` whose nearest horizontal point lies within `reach`
/// game units, always including the guest's own centre cell.
fn exterior_cells_within_reach(feet: [f32; 3], reach: f32) -> BTreeSet<(i32, i32)> {
    let centre = fnv_world::cell_of(feet[0], feet[1]);
    let mut cells = BTreeSet::new();
    cells.insert(centre);
    let r = reach.max(0.0);
    let reach_sq = r * r;
    for dx in -AROUND..=AROUND {
        for dy in -AROUND..=AROUND {
            let cx = centre.0 + dx;
            let cy = centre.1 + dy;
            let min_x = cx as f32 * fnv_world::CELL_SIZE;
            let min_y = cy as f32 * fnv_world::CELL_SIZE;
            let nx = feet[0].clamp(min_x, min_x + fnv_world::CELL_SIZE);
            let ny = feet[1].clamp(min_y, min_y + fnv_world::CELL_SIZE);
            let ddx = nx - feet[0];
            let ddy = ny - feet[1];
            if ddx * ddx + ddy * ddy <= reach_sq {
                cells.insert((cx, cy));
            }
        }
    }
    cells
}

fn place_name(world: &WorldData, place: Place, centre: (i32, i32)) -> String {
    match place {
        Place::Interior(c) => crate::nav::space_name(world, Space::Interior(c)),
        Place::Exterior(w) => format!("{} cell {:?}", crate::nav::space_name(world, Space::World(w)), centre),
    }
}

/// This process's private bytes, MB.
#[cfg(windows)]
pub(crate) fn private_mb() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a zeroed counters struct of the size given, filled by the call for this
    // process's own pseudo handle.
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb) };
    (ok != 0).then_some(c.PrivateUsage as u64 >> 20)
}

#[cfg(not(windows))]
pub(crate) fn private_mb() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_at_cell_center_includes_only_25_cells_within_reach() {
        let half = fnv_world::CELL_SIZE * 0.5;
        let cells = exterior_cells_within_reach([half, half, 0.0], replication::REACH);
        assert_eq!(cells.len(), 25);
        assert!(cells.iter().all(|&(cx, cy)| cx.abs() <= 2 && cy.abs() <= 2), "no ring-3 cells: {cells:?}");
        for dx in -2..=2 {
            for dy in -2..=2 {
                assert!(cells.contains(&(dx, dy)), "missing ({dx}, {dy})");
            }
        }
    }

    #[test]
    fn guest_near_east_and_northeast_edge_includes_only_nearby_ring3_strip() {
        let s = fnv_world::CELL_SIZE;
        // Near East edge (vertically centred): East ring-3 middle strip only, not West/North/South ring-3 or far West corners.
        let east = exterior_cells_within_reach([s - 1.0, s * 0.5, 0.0], replication::REACH);
        assert!(east.len() < 49, "got {} cells", east.len());
        assert_eq!(east.len(), 26);
        assert!(east.contains(&(3, 0)));
        assert!(east.contains(&(3, 1)));
        assert!(east.contains(&(3, -1)));
        assert!(!east.contains(&(3, 2)));
        assert!(!east.contains(&(3, -2)));
        assert!(!east.contains(&(-3, 0)));
        assert!(!east.contains(&(0, 3)));
        assert!(!east.contains(&(0, -3)));
        assert!(!east.contains(&(-2, 2)));
        assert!(!east.contains(&(-2, -2)));

        // Near North-East corner: only the adjacent (3, 0..=1) and (0..=1, 3) ring-3 strips, not opposite sides or far corners.
        let ne = exterior_cells_within_reach([s - 1.0, s - 1.0, 0.0], replication::REACH);
        assert!(ne.len() < 49, "got {} cells", ne.len());
        assert_eq!(ne.len(), 24);
        assert!(ne.contains(&(3, 0)));
        assert!(ne.contains(&(3, 1)));
        assert!(ne.contains(&(0, 3)));
        assert!(ne.contains(&(1, 3)));
        assert!(!ne.contains(&(3, 3)));
        assert!(!ne.contains(&(3, 2)));
        assert!(!ne.contains(&(2, 3)));
        assert!(!ne.contains(&(3, -1)));
        assert!(!ne.contains(&(-1, 3)));
        assert!(!ne.contains(&(-3, 0)));
        assert!(!ne.contains(&(0, -3)));
        assert!(!ne.contains(&(-2, -2)));
        assert!(!ne.contains(&(-2, 2)));
        assert!(!ne.contains(&(2, -2)));
    }

    #[test]
    fn guest_centre_cell_is_always_included_at_zero_reach() {
        let cells = exterior_cells_within_reach([-70000.0, 2000.0, 100.0], 0.0);
        let centre = fnv_world::cell_of(-70000.0, 2000.0);
        assert_eq!(cells, BTreeSet::from([centre]));
    }
}
