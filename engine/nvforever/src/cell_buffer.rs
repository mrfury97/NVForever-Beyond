//! The cell buffer: which cells the player left recently enough to be "still buffered in
//! memory", for the AI's process levels (`fnv_ai::process`, docs/design/actor-behaviour.md
//! §5.9).
//!
//! - Actors in exterior cells "not currently loaded, but which have recently been
//!   visited by the player and are still buffered in memory" are at the original's
//!   Mid-High level (updated about every 18 s); actors in cells "neither currently loaded
//!   nor buffered" at Low (about every 120 s); entering a casino puts the Strip's exterior
//!   actors at Mid-High [documented: GECK wiki (JIP) GetActorsByProcessingLevel].
//! - The buffers' sizes are INI settings: `uExterior Cell Buffer=36`, `uInterior Cell
//!   Buffer=3` with `uGridsToLoad=5` [observed: the owner's install, Fallout_default.ini
//!   and Fallout.ini].
//! - What a buffer holds [hypothesis]: the cells drawn most recently, the drawn ones
//!   included (36 = the 5 × 5 loaded cells and the 11 left last; the interior buffer is
//!   the interior the player is in and the two before). An interior does not touch the
//!   exterior buffer (the Strip example) nor the other way round.
//! - Actors in "interior cells that have not been visited, but are accessible through
//!   teleport doors within player's loaded cell grid" are at Mid-Low, and "once actor's
//!   level goes up to Mid-Low, it never seems to go back to Low" (Chet in Goodsprings)
//!   [documented: same page]. Its rate is "unknown at this time" [documented:
//!   GetActorProcessingLevel]: here such an interior counts as buffered, every 18 s
//!   [design: the rate those actors had before the Low level existed]. The interiors are
//!   the destinations of the load doors placed in the exterior cells drawn this session.
//! - An actor walking out of the loaded area (or, already out, into another cell) takes
//!   the cell it walks into into the buffer, as if drawn then [hypothesis: an actor being
//!   processed keeps its surroundings in memory; design: otherwise an actor walking out
//!   of the grid into cells never drawn would drop at once to the 120 s rate, which left
//!   Sunny Smiles's dog behind her]. Such a cell leaves the buffer like any other.

use fnv_extender::traits::*;
use bevy::prelude::*;
use fnv_nav::Space;
use std::collections::HashMap;

use crate::world::{Streamer, WorldData};
use fnv_sim::{FormId, RefTable};
use std::collections::HashSet;

/// Exterior cells kept [observed: `uExterior Cell Buffer`, Fallout_default.ini].
pub const EXTERIOR_CELLS: usize = 36;
/// Interior cells kept [observed: `uInterior Cell Buffer`, Fallout_default.ini].
pub const INTERIOR_CELLS: usize = 3;

/// The cells drawn most recently (module notes).
#[derive(Debug, Default)]
pub struct CellBuffer {
    /// Exterior cells (worldspace, grid square) and interior cells, with the frame each
    /// was last drawn in.
    exterior: HashMap<(u32, (i32, i32)), u64>,
    interior: HashMap<u32, u64>,
    frame: u64,
    /// Interiors behind previously drawn exterior doors (Mid-Low) and child
    /// worldspaces behind currently drawn exterior or interior doors [design, #3052].
    behind_doors: HashSet<u32>,
    behind_worlds: HashSet<u32>,
    child_worlds_enabled: bool,
    doors_seen: HashSet<(u32, (i32, i32))>,
    door_sources: HashSet<Key>,
    next_door_sources: HashSet<Key>,
    /// Cells actors walked into this frame ([`CellBuffer::carry`]), taken in at the next
    /// [`CellBuffer::remember`].
    carried: std::sync::Mutex<Vec<Key>>,
}

impl CellBuffer {
    /// The cells kept: exterior grid squares by worldspace, and interiors.
    pub fn cells(&self) -> (impl Iterator<Item = (u32, (i32, i32))> + '_, impl Iterator<Item = u32> + '_) {
        (self.exterior.keys().copied(), self.interior.keys().copied())
    }

    /// The cells drawn in this frame: an interior, or the exterior grid squares of
    /// worldspace `world`.
    pub fn remember(&mut self, world: u32, interior: Option<u32>, exterior: impl Iterator<Item = (i32, i32)>) {
        self.frame += 1;
        let carried = self.carried.get_mut().map(std::mem::take).unwrap_or_default();
        for k in carried {
            match k {
                Key::Exterior(w, c) => self.exterior.insert((w, c), self.frame),
                Key::Interior(i) => self.interior.insert(i, self.frame),
            };
        }
        match interior {
            Some(i) => {
                self.interior.insert(i, self.frame);
            }
            None => {
                for c in exterior {
                    self.exterior.insert((world, c), self.frame);
                }
            }
        }
        keep_newest(&mut self.exterior, EXTERIOR_CELLS);
        keep_newest(&mut self.interior, INTERIOR_CELLS);
    }

    /// An actor walked into the cell at `feet` in `space`: the cell counts as buffered
    /// from now (module notes).
    pub fn carry(&self, space: Space, feet: [f32; 3]) {
        if let Ok(mut c) = self.carried.lock() {
            c.push(key(space, feet));
        }
    }

    /// Retain historical exterior-to-interior buffering. With `child_worlds` (the
    /// `child-world-door-handoff` row, off by default), child worldspaces also count while
    /// one of the currently drawn cells has a load door to them [design, #3052].
    pub fn note_doors(
        &mut self,
        refs: &RefTable,
        world: u32,
        interior: Option<u32>,
        exterior: impl Iterator<Item = (i32, i32)>,
        persistent_by_grid: &HashMap<(i32, i32), Vec<u32>>,
        child_worlds: bool,
    ) {
        let next = &mut self.next_door_sources;
        next.clear();
        match interior {
            Some(cell) => { next.insert(Key::Interior(cell)); }
            None => next.extend(exterior.map(|xy| Key::Exterior(world, xy))),
        }
        if self.door_sources == *next && self.child_worlds_enabled == child_worlds {
            return;
        }

        std::mem::swap(&mut self.door_sources, next);
        self.child_worlds_enabled = child_worlds;
        self.behind_worlds.clear();
        for &source in &self.door_sources {
            let (cell, persistent, note_interior) = match source {
                Key::Interior(cell) => (Some(FormId(cell)), None, false),
                Key::Exterior(world, xy) => (
                    refs.world_grid.get(&FormId(world)).and_then(|grid| grid.get(&xy)).copied(),
                    persistent_by_grid.get(&xy),
                    self.doors_seen.insert((world, xy)),
                ),
            };
            let cell_refs = cell.and_then(|cell| refs.by_cell.get(&cell)).into_iter().flatten().map(|&id| (id, note_interior));
            let persistent_refs = persistent.into_iter().flatten().map(|&id| (FormId(id), false));
            for (door, note_interior) in cell_refs.chain(persistent_refs) {
                let Some(to) = refs.get(door).and_then(|p| p.teleport.as_ref()).and_then(|t| refs.teleport_cell(t)) else {
                    continue;
                };
                match refs.world_of(to) {
                    None if note_interior => { self.behind_doors.insert(to.0); }
                    Some(dest) if child_worlds
                        && !matches!(source, Key::Exterior(world, _) if dest.0 == world)
                        && refs.world_parents.contains_key(&dest) =>
                    {
                        self.behind_worlds.insert(dest.0);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether the cell at `feet` in `space` is buffered, including the door destinations
    /// described in [`Self::note_doors`].
    pub fn holds(&self, space: Space, feet: [f32; 3]) -> bool {
        if self.carried.lock().is_ok_and(|c| c.contains(&key(space, feet))) {
            return true;
        }
        match space {
            Space::Interior(c) => self.interior.contains_key(&c) || self.behind_doors.contains(&c),
            Space::World(w) => self.exterior.contains_key(&(w, fnv_world::cell_of(feet[0], feet[1]))) || self.behind_worlds.contains(&w),
        }
    }

    #[cfg(test)]
    fn len(&self) -> (usize, usize) {
        (self.exterior.len(), self.interior.len())
    }
}

/// A cell of the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Exterior(u32, (i32, i32)),
    Interior(u32),
}

fn key(space: Space, feet: [f32; 3]) -> Key {
    match space {
        Space::Interior(c) => Key::Interior(c),
        Space::World(w) => Key::Exterior(w, fnv_world::cell_of(feet[0], feet[1])),
    }
}

/// Drop the oldest entries beyond `n` (among cells left in the same frame, any).
fn keep_newest<K: Copy + Eq + std::hash::Hash>(m: &mut HashMap<K, u64>, n: usize) {
    if m.len() <= n {
        return;
    }
    let mut by_age: Vec<(u64, K)> = m.iter().map(|(k, f)| (*f, *k)).collect();
    by_age.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
    for (_, k) in &by_age[n..] {
        m.remove(k);
    }
}

/// Note the cells drawn this frame (after `world::stream`), and the interiors behind
/// their doors (the placed references: the played game's, else the residents' own).
pub fn remember(mut streamer: ResMut<Streamer>, world: Res<WorldData>, sim: Option<Res<nvf_play::sim::SimState>>, residents: Option<ResMut<crate::residents::Residents>>, handoff: Option<Res<nvf_play::door_handoff::ChildWorldHandoff>>) {
    let refs: Option<&'static RefTable> = match sim {
        Some(s) => Some(s.refs),
        None => residents.and_then(|mut r| r.own_game().map(|g| g.world.placed)),
    };
    let s = &mut *streamer;
    // The loading screen's placeholder key is no cell.
    let drawn = s.loaded.keys().copied().filter(|&(x, _)| x != i32::MIN);
    if let Some(refs) = refs {
        s.buffer.note_doors(refs, world.world, s.interior, drawn.clone(), &world.persistent_by_grid, handoff.is_some_and(|h| h.on));
    }
    s.buffer.remember(world.world, s.interior, drawn);
}

/// Tell the scripts' game the cells kept, when they change (GetBufferedCells,
/// GetCellBuffered; `fnv_extender::nvse_jip12`): the exterior squares as their cells.
pub fn tell_game(streamer: Res<Streamer>, script: Option<ResMut<nvf_play::script::ScriptState>>, mut told: Local<Vec<(u32, (i32, i32))>>, mut told_in: Local<Vec<u32>>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    let (ext, int) = streamer.buffer.cells();
    let (mut ext, mut int): (Vec<_>, Vec<_>) = (ext.collect(), int.collect());
    ext.sort_unstable();
    int.sort_unstable();
    if *told == ext && *told_in == int {
        return;
    }
    let g = &mut rt.game;
    let mut cells: std::collections::BTreeSet<fnv_sim::FormId> = int.iter().map(|&c| fnv_sim::FormId(c)).collect();
    for &(w, xy) in &ext {
        if let Some(c) = g.world.placed.world_grid.get(&fnv_sim::FormId(w)).and_then(|grid| grid.get(&xy)) {
            cells.insert(*c);
        }
    }
    g.set_buffered_cells(cells);
    (*told, *told_in) = (ext, int);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(x0: i32, y0: i32) -> impl Iterator<Item = (i32, i32)> {
        (-2..=2).flat_map(move |dx| (-2..=2).map(move |dy| (x0 + dx, y0 + dy)))
    }

    fn feet(c: (i32, i32)) -> [f32; 3] {
        [c.0 as f32 * 4096.0 + 100.0, c.1 as f32 * 4096.0 + 100.0, 0.0]
    }

    #[test]
    fn cells_left_stay_until_newer_ones_push_them_out() {
        let mut b = CellBuffer::default();
        b.remember(7, None, grid(0, 0));
        // One step north: the southern row (y = -2) is no longer drawn, but buffered.
        b.remember(7, None, grid(0, 1));
        assert!(b.holds(Space::World(7), feet((0, -2))));
        assert_eq!(b.len().0, 30);
        // More steps: 25 drawn and 11 left, the oldest go.
        b.remember(7, None, grid(0, 2));
        assert_eq!(b.len().0, 35);
        b.remember(7, None, grid(0, 3));
        assert_eq!(b.len().0, 36);
        b.remember(7, None, grid(0, 4));
        assert!(!b.holds(Space::World(7), feet((0, -2))), "pushed out");
        assert!(b.holds(Space::World(7), feet((0, 0))), "a row left later is still in");
        assert!(!b.holds(Space::World(8), feet((0, 3))), "another worldspace");
    }

    #[test]
    fn a_cell_an_actor_walks_into_is_buffered_until_newer_ones_push_it_out() {
        let mut b = CellBuffer::default();
        b.remember(7, None, grid(0, 0));
        assert!(!b.holds(Space::World(7), feet((0, -3))));
        b.carry(Space::World(7), feet((0, -3)));
        assert!(b.holds(Space::World(7), feet((0, -3))), "at once");
        b.remember(7, None, grid(0, 0));
        assert!(b.holds(Space::World(7), feet((0, -3))), "kept");
        for y in 1..=4 {
            b.remember(7, None, grid(0, y));
        }
        assert!(!b.holds(Space::World(7), feet((0, -3))), "pushed out");
    }

    #[test]
    fn an_interior_keeps_the_exterior_buffer_and_three_interiors_are_kept() {
        let mut b = CellBuffer::default();
        b.remember(7, None, grid(0, 0));
        for i in 1..=4 {
            b.remember(7, Some(100 + i), std::iter::empty());
        }
        assert!(b.holds(Space::World(7), feet((2, 2))), "the exterior stays buffered");
        assert!(!b.holds(Space::Interior(101), [0.0; 3]));
        assert!((102..=104).all(|i| b.holds(Space::Interior(i), [0.0; 3])));
    }

    /// #3052: a load door from a drawn exterior cell into a child worldspace (one with a
    /// parent worldspace) marks that child worldspace buffered (Mid-Low, as interiors behind
    /// doors are) without adding cells to `cells()` (`GetBufferedCells`). An exit door from
    /// that child worldspace back to a root worldspace (no parent) must NOT mark the root
    /// worldspace buffered, preserving `EXTERIOR_CELLS` eviction.
    #[test]
    fn a_worldspace_behind_a_load_door_counts_as_buffered() {
        use fnv_sim::refs::{PlacedRef, Teleport};
        let mut refs = RefTable::default();
        let (w_main, w_oasis) = (FormId(0x10), FormId(0x20));
        let (c_main, c_oasis) = (FormId(0x100), FormId(0x200));
        let (d_main, d_oasis) = (FormId(0x1000), FormId(0x2000));
        refs.world_parents.insert(w_oasis, w_main);
        refs.cell_world.insert(c_main, w_main);
        refs.cell_world.insert(c_oasis, w_oasis);
        refs.world_grid.entry(w_main).or_default().insert((0, 0), c_main);
        refs.world_grid.entry(w_oasis).or_default().insert((0, 0), c_oasis);
        let door = |id, cell, to| PlacedRef {
            id,
            sig: *b"REFR",
            edid: None,
            base: FormId(0x50),
            cell: Some(cell),
            stored_in: Some(cell),
            plugin: 0,
            flags: 0,
            in_persistent_group: true,
            pos: [100.0, 100.0, 0.0],
            rot: [0.0; 3],
            scale: None,
            count: None,
            ammo: None,
            health: None,
            owner: None,
            lock: None,
            teleport: Some(Teleport { door: to, pos: [100.0, 100.0, 0.0], rot: [0.0; 3], no_alarm: false }),
            enable_parent: None,
            linked: None,
            patrol_idle: None,
            patrol_topic: None,
            merchant_container: None,
            marker_reputation: None,
            open_by_default: false,
            primitive: None,
            activate_parents: Vec::new(),
            parent_activate_only: false,
            ignored_by_sandbox: false,
            prompt: None,
            radiation: None,
            radius: None,
            encounter_zone: None,
            level_modifier: None,
            map_marker: None,
            radio: None,
        };
        refs.refs.insert(d_main, door(d_main, c_main, d_oasis));
        refs.refs.insert(d_oasis, door(d_oasis, c_oasis, d_main));
        refs.by_cell.entry(c_main).or_default().push(d_main);
        refs.by_cell.entry(c_oasis).or_default().push(d_oasis);

        // The `child-world-door-handoff` row off (its default): the door counts for nothing.
        let mut off = CellBuffer::default();
        off.note_doors(&refs, w_main.0, None, std::iter::once((0, 0)), &HashMap::new(), false);
        assert!(!off.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]), "row off: the child worldspace is not buffered");

        let mut b = off;
        assert!(!b.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]));
        b.note_doors(&refs, w_main.0, None, std::iter::once((0, 0)), &HashMap::new(), true);
        assert!(b.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]));
        assert!(!b.holds(Space::World(w_main.0), [100.0, 100.0, 0.0]));
        assert_eq!(b.len(), (0, 0), "GetBufferedCells stays unchanged");

        // The same cells stay loaded when the player switches the row off.
        b.note_doors(&refs, w_main.0, None, std::iter::once((0, 0)), &HashMap::new(), false);
        assert!(!b.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]));

        // Leave the source grid, then return from an interior with its own door to Oasis.
        b.note_doors(&refs, w_main.0, None, std::iter::once((1, 0)), &HashMap::new(), true);
        assert!(!b.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]));
        let interior = FormId(0x300);
        let interior_door = FormId(0x3000);
        refs.refs.insert(interior_door, door(interior_door, interior, d_oasis));
        refs.by_cell.insert(interior, vec![interior_door]);
        b.note_doors(&refs, w_main.0, Some(interior.0), std::iter::empty(), &HashMap::new(), true);
        assert!(b.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]));

        // Looking at the exit door from child worldspace `w_oasis` back to root worldspace
        // `w_main` must NOT pin `w_main` in `behind_worlds`.
        b.note_doors(&refs, w_oasis.0, None, std::iter::once((0, 0)), &HashMap::new(), true);
        assert!(!b.holds(Space::World(w_main.0), [100.0, 100.0, 0.0]), "root worldspace gate cell not pinned by behind_worlds");
        assert!(!b.holds(Space::World(w_oasis.0), [100.0, 100.0, 0.0]), "leaving the interior evicts Oasis");
        assert!(!b.holds(Space::World(w_main.0), feet((10, 10))), "distant root worldspace cell not buffered");
        // Exterior LRU eviction (`EXTERIOR_CELLS = 36`) still applies to `w_main`.
        for y in 0..=4 {
            b.remember(w_main.0, None, grid(0, y));
        }
        assert!(!b.holds(Space::World(w_main.0), feet((0, -2))), "evicted root worldspace cell stays unbuffered");
    }
}
