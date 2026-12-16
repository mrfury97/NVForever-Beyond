//! Quest objective targets: which targets of the objectives shown and not done pass their
//! conditions, and the door outdoors at which a target indoors is marked
//! (docs/spec-notes/quests-dialogue.md §2, "Target conditions"; ESM gap audit row 17).
//!
//! - A target's conditions run with the **target reference as subject** and no target
//!   [documented: GECK wiki Quest Objectives Tab, "the conditions are applied to the quest
//!   target", "Run on Target is invalid"; observed: the masters' subject-run `GetDead` /
//!   `GetDisabled` items on targets name no reference].
//! - The engine evaluates them for its markers as they change; the console's
//!   ShowQuestTargets and MoveToQuestTarget when called.

use crate::game::Game;
use fnv_sim::{FormId, World};

/// One target of an objective shown and not done, and whether its conditions pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetCheck {
    pub quest: FormId,
    pub objective: i32,
    /// The target's place in the objective's list (record order).
    pub index: usize,
    pub target: FormId,
    /// "Compass Marker Ignores Locks".
    pub ignores_locks: bool,
    /// The conditions pass: the target is marked.
    pub shown: bool,
}

impl Game<'_> {
    /// Every target of `quest`'s objectives shown and not done (objectives by index,
    /// targets in record order), each with whether its conditions pass now. A target
    /// with no reference (none set, or one the load order lacks) is left out.
    pub fn check_quest_targets(&mut self, quest: FormId) -> Vec<TargetCheck> {
        let data = self.data;
        let Some(def) = data.quests.get(&quest) else { return Vec::new() };
        // A co-op guest's: the host's objectives (`Game::coop_host_quest`).
        let open: Vec<i32> = match &self.coop_host_quest {
            Some(h) if self.coop_guest && h.quest == quest => h.objectives.iter().filter(|(_, done)| !**done).map(|(i, _)| *i).collect(),
            _ if self.coop_guest => return Vec::new(),
            _ => {
                let Some(state) = self.quests.get(&quest) else { return Vec::new() };
                state.objectives.iter().filter(|(_, o)| o.displayed && !o.completed).map(|(i, _)| *i).collect()
            }
        };
        let mut out = Vec::new();
        for objective in open {
            // The scripts' target list when they changed it (`crate::nvse_jip10`): a
            // record's target keeps its conditions, an added one has none [hypothesis].
            if self.objective_targets_changed(quest, objective) {
                let record = def.objectives.get(&objective).map(|d| d.targets.clone()).unwrap_or_default();
                for (index, target) in self.objective_targets(quest, objective).into_iter().enumerate() {
                    let t = record.iter().find(|t| t.target == Some(target));
                    let label = format!("QUST {quest} objective {objective} target {index}");
                    let shown = t.is_none_or(|t| self.conditions_pass(&t.conditions, Some(target), None, &label));
                    out.push(TargetCheck { quest, objective, index, target, ignores_locks: t.is_some_and(|t| t.ignores_locks), shown });
                }
                continue;
            }
            for (index, t) in def.objectives.get(&objective).into_iter().flat_map(|d| d.targets.iter().enumerate()) {
                let Some(target) = t.target else { continue };
                let label = format!("QUST {quest} objective {objective} target {index}");
                let shown = self.conditions_pass(&t.conditions, Some(target), None, &label);
                out.push(TargetCheck { quest, objective, index, target, ignores_locks: t.ignores_locks, shown });
            }
        }
        out
    }

    /// The doors outdoors (in an exterior cell) that lead into the interior `cell`, in
    /// FormID order.
    pub fn doors_into(&self, cell: FormId) -> Vec<FormId> {
        let refs = self.world.placed;
        refs.refs
            .iter()
            .filter(|(_, d)| {
                d.teleport.is_some_and(|t| refs.get(t.door).is_some_and(|inside| inside.cell == Some(cell)))
                    && d.cell.is_some_and(|c| refs.cell_world.contains_key(&c))
            })
            .map(|(id, _)| *id)
            .collect()
    }
}

/// The door a marker for a target indoors stands at: of `doors` in the world now
/// ([`door_there`]), the first that is not locked in `world`, else the first; with
/// `ignores_locks` the first [hypothesis: the Objectives Tab's path "will attempt to avoid
/// locked doors if possible"; NVForever picks one door, quests-dialogue.md §2]. `None`
/// when none of `doors` is there.
pub fn marker_door(world: &World, doors: &[FormId], ignores_locks: bool) -> Option<FormId> {
    let mut there = doors.iter().copied().filter(|&d| door_there(world, d));
    let first = there.clone().next();
    if ignores_locks {
        return first;
    }
    there.find(|d| !door_locked(world, *d)).or(first)
}

/// The door is in the world now: enabled (with its enable parents) and not deleted. A
/// marker never leads through a disabled door: Nellis's hangar has two pairs of doors on
/// the same spot, one into each version of the hangar, and the marker for Loyal led
/// through the disabled pair, so it pointed at the hangar door outside and back out of it
/// inside (issue #2566) [hypothesis: the original's marker path takes only doors that
/// are there]. The world map's door outdoors ([`marker_door`]) leaves such doors out too.
pub fn door_there(world: &World, door: FormId) -> bool {
    world.peek(door).is_none_or(|s| !s.deleted()) && world.is_enabled(door).unwrap_or(true)
}

/// The door outdoors where the world map marks a target in the interior `cell`: one of
/// `direct`, the doors outdoors straight into it ([`marker_door`]), else the door outdoors
/// that starts the shortest way to it through other interiors ([`DoorGraph::outdoor_door`],
/// #2458).
pub fn outdoor_marker_door(world: &World, graph: &DoorGraph, direct: &[FormId], cell: FormId, ignores_locks: bool) -> Option<FormId> {
    marker_door(world, direct, ignores_locks).or_else(|| graph.outdoor_door(world, Place::of_cell(world.placed, cell), ignores_locks))
}

/// [design, #2538] The applicable lock, including the load door's partner (`World::lock_of`).
fn door_locked(world: &World, door: FormId) -> bool {
    world.lock_of(door).is_some_and(|l| l.locked)
}

/// Where a reference is, for the doors between places: an interior cell, or a worldspace
/// (its exterior cells are one place).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Place {
    Interior(FormId),
    World(FormId),
}

impl Place {
    /// The place of a reference in `cell`.
    pub fn of_cell(refs: &fnv_sim::RefTable, cell: FormId) -> Place {
        refs.cell_world.get(&cell).map_or(Place::Interior(cell), |&w| Place::World(w))
    }
}

/// Places joined by their load doors (REFR XTEL): from each place, the doors in it and
/// the place each leads to, in FormID order. Built once from the placed references.
#[derive(Debug, Clone, Default)]
pub struct DoorGraph {
    pub edges: std::collections::BTreeMap<Place, Vec<(FormId, Place)>>,
}

/// A quest marker leads through at most this many doors [design].
pub const MARKER_DOORS_MAX: usize = 8;

/// One breadth-first search over a [`DoorGraph`] from one place through the doors one
/// test allows, kept so that several targets share it: it goes on only as far as the
/// next target asked for needs. The way to a place is the one
/// [`DoorGraph::path`]'s search finds: the same places are reached in the same order,
/// each by the first door that reaches it, and a place [`MARKER_DOORS_MAX`] doors away
/// is not gone on from. Unlike that search, a door is tested only when it leads
/// somewhere not yet reached, and a way is kept as one step back per place instead of a
/// copy of the whole way per place reached.
#[derive(Debug)]
struct WaySearch {
    from: Place,
    /// Each place reached: the place and door it was reached from.
    back: std::collections::HashMap<Place, (Place, FormId)>,
    seen: std::collections::HashSet<Place>,
    frontier: std::collections::VecDeque<(Place, usize)>,
}

impl WaySearch {
    fn new(from: Place) -> WaySearch {
        WaySearch {
            from,
            back: Default::default(),
            seen: std::iter::once(from).collect(),
            frontier: std::iter::once((from, 0)).collect(),
        }
    }

    /// The doors from `from` to `to`, empty when they are the same place; `open` must be
    /// the same test on every call of one search.
    fn path_to(&mut self, graph: &DoorGraph, to: Place, open: &dyn Fn(FormId) -> bool) -> Option<Vec<FormId>> {
        if to == self.from {
            return Some(Vec::new());
        }
        while !self.back.contains_key(&to) {
            let (place, depth) = self.frontier.pop_front()?;
            if depth >= MARKER_DOORS_MAX {
                continue;
            }
            for &(door, next) in graph.edges.get(&place).into_iter().flatten() {
                if self.seen.contains(&next) || !open(door) {
                    continue;
                }
                self.seen.insert(next);
                self.back.insert(next, (place, door));
                self.frontier.push_back((next, depth + 1));
            }
        }
        let mut doors = Vec::new();
        let mut at = to;
        while at != self.from {
            let (prev, door) = self.back[&at];
            doors.push(door);
            at = prev;
        }
        doors.reverse();
        Some(doors)
    }
}

/// The objective paths from one place to several targets ([`DoorGraph::path`] for each),
/// sharing one search without locked doors and one through any door that is there.
/// The world must not change between the calls of one `DoorWays`.
/// GetCurrentQuestObjectiveTeleportLinks ran a new search per target, each testing every
/// door it met, and cost about 540 µs a call on average, up to 31 ms [observed:
/// 2026-12-12, the script profiler, 244 plugins].
#[derive(Debug)]
pub struct DoorWays<'g> {
    graph: &'g DoorGraph,
    unlocked: WaySearch,
    any: WaySearch,
}

impl<'g> DoorWays<'g> {
    pub fn new(graph: &'g DoorGraph, from: Place) -> DoorWays<'g> {
        DoorWays { graph, unlocked: WaySearch::new(from), any: WaySearch::new(from) }
    }

    /// The same as `graph.path(world, from, to, ignores_locks)`.
    pub fn path(&mut self, world: &World, to: Place, ignores_locks: bool) -> Option<Vec<FormId>> {
        if !ignores_locks {
            if let Some(path) = self.unlocked.path_to(self.graph, to, &|d| door_there(world, d) && !door_locked(world, d)) {
                return Some(path);
            }
        }
        self.any.path_to(self.graph, to, &|d| door_there(world, d))
    }
}

impl DoorGraph {
    /// The complete door sequence for an objective, including an empty sequence
    /// when both references are in the same place. Use the marker's existing
    /// bounded search and lock preference; the caller appends the target itself.
    pub fn path(&self, world: &World, from: Place, to: Place, ignores_locks: bool) -> Option<Vec<FormId>> {
        if !ignores_locks {
            if let Some(path) = self.search_path(from, to, |d| door_there(world, d) && !door_locked(world, d)) {
                return Some(path);
            }
        }
        self.search_path(from, to, |d| door_there(world, d))
    }

    fn search_path(&self, from: Place, to: Place, open: impl Fn(FormId) -> bool) -> Option<Vec<FormId>> {
        self.search_from(&[from], to, open)
    }

    /// Breadth-first from every place of `starts` at once: the doors of the shortest way
    /// to `to` (at most [`MARKER_DOORS_MAX`]) through doors `open` allows, the first door
    /// standing in one of `starts`; empty when `to` is one of them.
    fn search_from(&self, starts: &[Place], to: Place, open: impl Fn(FormId) -> bool) -> Option<Vec<FormId>> {
        if starts.contains(&to) { return Some(Vec::new()); }
        let mut seen: std::collections::BTreeSet<Place> = starts.iter().copied().collect();
        let mut frontier: std::collections::VecDeque<(Place, Vec<FormId>)> = starts.iter().map(|&p| (p, Vec::new())).collect();
        while let Some((place, path)) = frontier.pop_front() {
            if path.len() >= MARKER_DOORS_MAX { continue; }
            for &(door, next) in self.edges.get(&place).into_iter().flatten() {
                if !open(door) || !seen.insert(next) { continue; }
                let mut path = path.clone();
                path.push(door);
                if next == to { return Some(path); }
                frontier.push_back((next, path));
            }
        }
        None
    }

    /// The door outdoors (standing in a worldspace) where the world map marks a target
    /// indoors at `to`: the first door of the shortest way into `to` from any worldspace
    /// (at most [`MARKER_DOORS_MAX`] doors, only doors in the world: [`door_there`]), a way without locked doors when there is one
    /// unless `ignores_locks`; `None` for a target outdoors or one no way leads to. A target
    /// several doors deep (Colonel Moore in Hoover Dam's power plant, #2458) is so marked
    /// at the door outdoors its building starts from [hypothesis: the original's world map
    /// marker for such a target, observer-checks.md question 179].
    pub fn outdoor_door(&self, world: &World, to: Place, ignores_locks: bool) -> Option<FormId> {
        if matches!(to, Place::World(_)) {
            return None;
        }
        let worlds: Vec<Place> = self.edges.keys().copied().filter(|p| matches!(p, Place::World(_))).collect();
        let first = |open: &dyn Fn(FormId) -> bool| self.search_from(&worlds, to, open).and_then(|p| p.first().copied());
        if !ignores_locks {
            if let Some(d) = first(&|d| door_there(world, d) && !door_locked(world, d)) {
                return Some(d);
            }
        }
        first(&|d| door_there(world, d))
    }

    pub fn build(refs: &fnv_sim::RefTable) -> DoorGraph {
        let mut edges: std::collections::BTreeMap<Place, Vec<(FormId, Place)>> = Default::default();
        for (&id, d) in &refs.refs {
            let (Some(t), Some(cell)) = (d.teleport, d.cell) else { continue };
            let Some(dest) = refs.get(t.door).and_then(|o| o.cell) else { continue };
            edges.entry(Place::of_cell(refs, cell)).or_default().push((id, Place::of_cell(refs, dest)));
        }
        DoorGraph { edges }
    }

    /// The door of `from` that starts the way to `to` through the fewest doors (at most
    /// [`MARKER_DOORS_MAX`]) that are in the world ([`door_there`]): a way without locked
    /// doors when there is one, unless
    /// `ignores_locks` [hypothesis: the Objectives Tab's marker "will attempt to avoid
    /// locked doors if possible" (GECK wiki), applied to every door on the way].
    pub fn first_door(&self, world: &World, from: Place, to: Place, ignores_locks: bool) -> Option<FormId> {
        if !ignores_locks {
            if let Some(d) = self.search(from, to, |d| door_there(world, d) && !door_locked(world, d)) {
                return Some(d);
            }
        }
        self.search(from, to, |d| door_there(world, d))
    }

    /// Breadth-first over the places from `from`: the first door of the shortest way to
    /// `to` through doors that `open` allows; doors in FormID order, so ties go to the
    /// lowest.
    pub fn search(&self, from: Place, to: Place, open: impl Fn(FormId) -> bool) -> Option<FormId> {
        if from == to {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        seen.insert(from);
        let mut frontier: Vec<(Place, FormId)> = Vec::new();
        for &(d, next) in self.edges.get(&from).into_iter().flatten() {
            if open(d) && seen.insert(next) {
                if next == to {
                    return Some(d);
                }
                frontier.push((next, d));
            }
        }
        for _ in 1..MARKER_DOORS_MAX {
            let mut next_frontier = Vec::new();
            for (place, first) in frontier {
                for &(d, next) in self.edges.get(&place).into_iter().flatten() {
                    if open(d) && seen.insert(next) {
                        if next == to {
                            return Some(first);
                        }
                        next_frontier.push((next, first));
                    }
                }
            }
            if next_frontier.is_empty() {
                return None;
            }
            frontier = next_frontier;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worldspace W with a building B (two floors B1, B2) and a cave C entered from W.
    fn graph() -> DoorGraph {
        let (w, b1, b2, c) = (Place::World(FormId(1)), Place::Interior(FormId(10)), Place::Interior(FormId(11)), Place::Interior(FormId(20)));
        let mut g = DoorGraph::default();
        g.edges.insert(w, vec![(FormId(0x100), b1), (FormId(0x101), c)]);
        g.edges.insert(b1, vec![(FormId(0x110), w), (FormId(0x111), b2)]);
        g.edges.insert(b2, vec![(FormId(0x120), b1)]);
        g.edges.insert(c, vec![(FormId(0x130), w)]);
        g
    }

    #[test]
    fn a_marker_leads_through_the_first_door_of_the_shortest_way() {
        let g = graph();
        let (w, b2, c) = (Place::World(FormId(1)), Place::Interior(FormId(11)), Place::Interior(FormId(20)));
        // From the cave to the building's upper floor: out of the cave first.
        assert_eq!(g.search(c, b2, |_| true), Some(FormId(0x130)));
        // From outside: the building's door, two floors below the target.
        assert_eq!(g.search(w, b2, |_| true), Some(FormId(0x100)));
        // Upstairs to the cave: down first.
        assert_eq!(g.search(b2, c, |_| true), Some(FormId(0x120)));
        // There already, and a door shut on the only way.
        assert_eq!(g.search(c, c, |_| true), None);
        assert_eq!(g.search(w, b2, |d| d != FormId(0x111)), None);
    }

    #[test]
    fn objective_paths_keep_all_doors_and_do_not_walk_cycles() {
        let g = graph();
        let cave = Place::Interior(FormId(20));
        let upstairs = Place::Interior(FormId(11));
        assert_eq!(g.search_path(cave, upstairs, |_| true), Some(vec![FormId(0x130), FormId(0x100), FormId(0x111)]));
        assert_eq!(g.search_path(cave, cave, |_| true), Some(vec![]));
        assert_eq!(g.search_path(cave, upstairs, |d| d != FormId(0x111)), None);
        assert_eq!(g.search_path(cave, Place::Interior(FormId(999)), |_| true), None);
    }

    /// One shared search gives each target the path a search of its own gives, asked in
    /// any order, through the same doors, with the door limit (a chain of interiors
    /// longer than [`MARKER_DOORS_MAX`]) and places no way leads to.
    #[test]
    fn a_shared_search_finds_the_paths_one_search_per_target_finds() {
        let mut g = graph();
        // A chain W -> I0 -> I1 -> ... -> I11 behind door 0x200 + k, and a back door.
        let w = Place::World(FormId(1));
        let chain: Vec<Place> = (0..12).map(|k| Place::Interior(FormId(100 + k))).collect();
        g.edges.get_mut(&w).unwrap().push((FormId(0x200), chain[0]));
        for (k, pair) in chain.windows(2).enumerate() {
            g.edges.insert(pair[0], vec![(FormId(0x201 + k as u32), pair[1]), (FormId(0x300 + k as u32), w)]);
        }
        let mut places: Vec<Place> = g.edges.keys().copied().collect();
        places.extend(chain.iter().copied());
        places.push(Place::Interior(FormId(999)));
        places.push(Place::World(FormId(2)));
        places.sort();
        places.dedup();
        let tests: [&dyn Fn(FormId) -> bool; 4] = [&|_| true, &|d| d != FormId(0x111), &|d| d != FormId(0x100) && d != FormId(0x205), &|d| d.0 % 3 != 0];
        for open in tests {
            for &from in &places {
                let mut shared = WaySearch::new(from);
                // Forwards, then backwards over the same search: answers do not depend on
                // what was asked before.
                for &to in places.iter().chain(places.iter().rev()) {
                    assert_eq!(shared.path_to(&g, to, open), g.search_path(from, to, open), "{from:?} -> {to:?}");
                }
            }
        }
        // The limit holds: I11 is 12 doors from W, I7 is 8.
        assert_eq!(WaySearch::new(w).path_to(&g, chain[11], &|_| true), None);
        assert_eq!(WaySearch::new(w).path_to(&g, chain[7], &|_| true).map(|p| p.len()), Some(8));
    }

    /// `DoorWays::path`, one per start place and shared by every target, gives what
    /// `DoorGraph::path` gives for each, with and without "ignores locks".
    #[test]
    fn door_ways_give_the_objective_paths_of_door_graph_path() {
        let forms = fnv_sim::FormStore::default();
        let placed = fnv_sim::RefTable::default();
        let world = World::new(&forms, &placed, fnv_sim::SimConfig::default());
        let g = graph();
        let mut places: Vec<Place> = g.edges.keys().copied().collect();
        places.push(Place::Interior(FormId(999)));
        for &from in &places {
            let mut ways = DoorWays::new(&g, from);
            for &to in places.iter().chain(places.iter().rev()) {
                for ignores_locks in [false, true] {
                    assert_eq!(ways.path(&world, to, ignores_locks), g.path(&world, from, to, ignores_locks), "{from:?} -> {to:?}");
                }
            }
        }
    }

    #[test]
    fn a_target_several_doors_deep_is_marked_outdoors_at_its_buildings_door() {
        let g = graph();
        let upstairs = Place::Interior(FormId(11));
        // Upstairs is two doors from outside: the building's door outdoors (#2458).
        assert_eq!(g.search_from(&[Place::World(FormId(1))], upstairs, |_| true).and_then(|p| p.first().copied()), Some(FormId(0x100)));
        let worlds = [Place::World(FormId(1)), Place::World(FormId(2))];
        assert_eq!(g.search_from(&worlds, upstairs, |_| true), Some(vec![FormId(0x100), FormId(0x111)]));
        assert_eq!(g.search_from(&worlds, Place::World(FormId(2)), |_| true), Some(vec![]));
    }
}
