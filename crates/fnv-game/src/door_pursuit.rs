//! A fighter follows the player through a load door (#5580;
//! docs/spec-notes/combat-door-pursuit.md).
//!
//! The original's `LvlFiendGun`, fighting the player outdoors, came into the Prospector
//! Saloon 1.7 s after the player went through its door, and fought on inside [observed:
//! capture `combat_load_door`, npc-behaviour-compare.md §17.1]. Here the player's crossing
//! notes each actor pursuing the player near the door ([`Game::note_door_pursuers`], from
//! the same place [`Game::bring_teammates`] is called); the AI runs a noted pursuer to the
//! door (`fnv_ai::Ai::door_pursuit_step`), and [`Game::door_pursuit_tick`] moves it to the
//! destination door's marker once it is due. It arrives as a brought-along teammate does
//! ([`Game::brought_along`], [`Game::leave_foes_behind`]), its fight kept.

use std::collections::BTreeMap;

use fnv_sim::FormId;

use crate::awareness::State;
use crate::detection::Band;
use crate::game::Game;
use crate::package::PackageType;

/// How long after the player's crossing a pursuer that has reached the door comes through
/// it, seconds of `Game::time` [observed: 1.7 s, one run, `combat_load_door`, §17.1].
pub const DOOR_PURSUIT_DELAY: f64 = 1.7;

/// How near the door a walking pursuer counts as there, game units, flat [our choice: a
/// little more than the AI's arrival distances, so that a door on a step is reached].
pub const DOOR_PURSUIT_REACH: f32 = 128.0;

/// The pace the latest due time assumes for a pursuer's way to the door, units/s: one
/// [`DOOR_PURSUIT_DELAY`] plus its flat distance at this pace [our choice: a little above a
/// person's walk, below most runs, so a pursuer the AI walks normally gets there first].
pub const DOOR_PURSUIT_RUN_SPEED: f32 = 300.0;

/// A pursuer that came through a load door after the player is not taken through another
/// for this long, seconds [our choice, against door thrashing (#3224)].
pub const DOOR_PURSUIT_COOLDOWN: f64 = 3.0;

/// Room kept on arrival: the marker is taken when nobody stands this near it, else the
/// pursuer is put this far apart beside it, game units [our choice: about two bodies'
/// width, as the engine's `BROUGHT_APART`].
pub const DOOR_PURSUIT_APART: f32 = 64.0;

/// `fCombatSearchCheckDoorDistance` when the load order has none [observed: the running
/// game reported 1536, §17.1]; read as how near the door a fighter must stand to follow
/// [hypothesis: the setting's name].
pub const CHECK_DOOR_DISTANCE: f32 = 1536.0;

/// A pursuit noted at the player's crossing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorPursuit {
    /// The door the player went through, on the pursuer's side.
    pub door: FormId,
    /// Where the door puts whoever goes through: its destination cell and marker.
    pub cell: Option<FormId>,
    pub pos: [f32; 3],
    pub heading: f32,
    /// The space the player went into (`Game::space_of` reading).
    pub space: FormId,
    /// No earlier than this it comes through once at the door; no later than `latest`.
    pub earliest: f64,
    pub latest: f64,
    /// It has reached the door (`fnv_ai`'s walk said so).
    pub at_door: bool,
    /// Noted across a seamless door (`Game::complete_door_crossing`, where the place left
    /// stays staged): dropped eagerly on step-back or flight before due time, leaving
    /// classic load-door due-time evaluation unchanged [design].
    pub seamless: bool,
}

/// The pursuits: noted, and when each actor last came through. Not saved (fights are not
/// saved).
#[derive(Debug, Clone, Default)]
pub struct DoorPursuits {
    pub noted: BTreeMap<FormId, DoorPursuit>,
    pub came_through: BTreeMap<FormId, f64>,
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Game<'_> {
    /// The player went through the classic load door `door`, from `from` (cell and position
    /// before the crossing): each actor pursuing the player near `door` is noted (module
    /// notes; combat-door-pursuit.md §2). Returns how many.
    pub fn note_door_pursuers(&mut self, door: FormId, from: Option<(Option<FormId>, [f32; 3])>) -> usize {
        self.note_door_pursuers_mode(door, from, false)
    }

    /// The player crossed the seamless load door `door`, from `from` (cell and position
    /// before the crossing): any stale seamless pursuit is dropped immediately, then each
    /// actor pursuing the player near `door` is noted with eager step-back cancellation
    /// (`DoorPursuit::seamless = true`) [design]. Returns how many.
    pub fn note_seamless_door_pursuers(&mut self, door: FormId, from: Option<(Option<FormId>, [f32; 3])>) -> usize {
        self.note_door_pursuers_mode(door, from, true)
    }

    fn note_door_pursuers_mode(&mut self, door: FormId, from: Option<(Option<FormId>, [f32; 3])>, seamless: bool) -> usize {
        self.cancel_stale_door_pursuits();
        let Some((Some(from_cell), _)) = from else { return 0 };
        let Some(placed) = self.world.placed.get(door) else { return 0 };
        let Some(tp) = placed.teleport else { return 0 };
        let door_at = self.world.peek(door).map_or(placed.pos, |s| s.pos);
        let left = self.world.placed.world_of(from_cell).unwrap_or(from_cell);
        let dest_cell = self.world.placed.get(tp.door).and_then(|d| d.cell);
        let dest_cell = dest_cell.map(|c| self.world.placed.exterior_cell_at(c, tp.pos).unwrap_or(c));
        let Some(space) = self.space_of(FormId::PLAYER_REF) else { return 0 };
        if space == left {
            return 0;
        }
        let reach = crate::combat::setting(self, "fCombatSearchCheckDoorDistance", CHECK_DOOR_DISTANCE as f64) as f32;
        let now = self.time;
        let candidates: Vec<FormId> = self.awareness.actors.keys().copied().collect();
        let mut noted = 0;
        for actor in candidates {
            if actor == FormId::PLAYER_REF || self.door_pursuits.noted.contains_key(&actor) {
                continue;
            }
            if self.door_pursuits.came_through.get(&actor).is_some_and(|t| now - t < DOOR_PURSUIT_COOLDOWN) {
                continue;
            }
            if !self.pursues_player(actor) {
                continue;
            }
            let Some(at) = self.world.peek(actor).map(|s| s.pos).or_else(|| self.world.placed.get(actor).map(|p| p.pos)) else { continue };
            if self.space_of(actor) != Some(left) {
                continue;
            }
            let away = flat(at, door_at);
            if away > reach || !self.may_pursue_through_doors(actor) {
                continue;
            }
            let earliest = now + DOOR_PURSUIT_DELAY;
            let latest = earliest + f64::from(away / DOOR_PURSUIT_RUN_SPEED);
            self.door_pursuits.noted.insert(actor, DoorPursuit { door, cell: dest_cell, pos: tp.pos, heading: tp.rot[2], space, earliest, latest, at_door: false, seamless });
            tracing::info!("door pursuit: {actor}, {away:.0} units from {door}, follows the player through it in {:.1} to {:.1} s", earliest - now, latest - now);
            noted += 1;
        }
        noted
    }

    /// Whether `actor` fights the player and had them detected at the last measurement:
    /// Combat state, the player its combat target (combat-door-pursuit.md §2 item 1).
    fn pursues_player(&self, actor: FormId) -> bool {
        let Some(aw) = self.awareness.get(actor) else { return false };
        aw.state == State::Combat && aw.combat_target().is_some_and(|(t, tgt)| t == FormId::PLAYER_REF && tgt.band == Band::Detected)
    }

    /// Items 3 and 4 of combat-door-pursuit.md §2: alive, enabled, free, not fleeing, not
    /// with the player, opens doors, not held by a Guard that continues during combat.
    fn may_pursue_through_doors(&mut self, actor: FormId) -> bool {
        if !self.present(actor) || self.is_dead(actor) || self.extra.get(&actor).is_some_and(|e| e.dead || e.restrained) {
            return false;
        }
        if self.with_player(actor) || self.cant_open_doors(actor) || self.awareness.tactics.flights.contains_key(&actor) {
            return false;
        }
        let guards = self.current_package(actor).and_then(|p| self.package_def(&p)).is_some_and(|d| d.ty == PackageType::Guard);
        !(guards && self.continues_during_combat(actor))
    }

    /// The door `actor` is to follow the player through, while noted
    /// ([`Game::note_door_pursuers`]).
    pub fn door_pursuit(&self, actor: FormId) -> Option<FormId> {
        self.door_pursuits.noted.get(&actor).map(|p| p.door)
    }

    /// `actor`'s walk has reached the door it follows the player through: it comes
    /// through once [`DOOR_PURSUIT_DELAY`] has passed.
    pub fn door_pursuit_reached(&mut self, actor: FormId) {
        if let Some(p) = self.door_pursuits.noted.get_mut(&actor) {
            p.at_door = true;
        }
    }

    /// Whether a noted pursuit still holds: the actor is alive, enabled, free, still in
    /// combat with the player, has not already entered the destination space, and the
    /// player is still in the destination space. Seamless pursuits also exclude actors
    /// that started fleeing while waiting in the staged place [design].
    fn pursuit_valid(&self, actor: FormId, p: &DoorPursuit) -> bool {
        let fights = self.awareness.get(actor).is_some_and(|a| a.state.in_combat() && a.targets.contains_key(&FormId::PLAYER_REF));
        let alive = self.present(actor) && !self.is_dead(actor) && !self.extra.get(&actor).is_some_and(|e| e.dead || e.restrained);
        let fleeing = p.seamless && self.awareness.tactics.flights.contains_key(&actor);
        fights
            && alive
            && !fleeing
            && self.space_of(FormId::PLAYER_REF) == Some(p.space)
            && self.space_of(actor) != Some(p.space)
    }

    /// Drop any noted **seamless** pursuit (`DoorPursuit::seamless`) that no longer holds
    /// (the player stepped back across the seamless door or moved on, or the pursuer died,
    /// was disabled/restrained, started fleeing, left combat, or already reached the
    /// destination space) [design]. Classic load-door pursuits (`seamless == false`) are
    /// left to their due-time check in [`Game::door_pursuit_tick`]. Returns how many were
    /// dropped.
    pub fn cancel_stale_door_pursuits(&mut self) -> usize {
        if self.door_pursuits.noted.is_empty() {
            return 0;
        }
        let stale: Vec<(FormId, FormId)> = self
            .door_pursuits
            .noted
            .iter()
            .filter(|&(&actor, p)| p.seamless && !self.pursuit_valid(actor, p))
            .map(|(&actor, p)| (actor, p.door))
            .collect();
        let dropped = stale.len();
        for (actor, door) in stale {
            self.door_pursuits.noted.remove(&actor);
            tracing::info!("door pursuit: {actor} does not follow through {door} (the fight or the player's place changed)");
        }
        dropped
    }

    /// Each frame ([`Game::tick`]): pursuits that no longer hold are dropped immediately,
    /// and the pursuers due come through their door (module notes). Returns those moved.
    pub fn door_pursuit_tick(&mut self) -> Vec<FormId> {
        let now = self.time;
        if !self.door_pursuits.came_through.is_empty() {
            self.door_pursuits.came_through.retain(|_, t| now - *t < DOOR_PURSUIT_COOLDOWN);
        }
        if self.door_pursuits.noted.is_empty() {
            return Vec::new();
        }
        self.cancel_stale_door_pursuits();
        let due: Vec<(FormId, DoorPursuit)> = self.door_pursuits.noted.iter().filter(|(_, p)| now >= p.latest || (p.at_door && now >= p.earliest)).map(|(a, p)| (*a, *p)).collect();
        let mut moved = Vec::new();
        for (actor, p) in due {
            self.door_pursuits.noted.remove(&actor);
            if !self.pursuit_valid(actor, &p) {
                tracing::info!("door pursuit: {actor} does not follow through {} (the fight or the player's place changed)", p.door);
                continue;
            }
            let at = self.door_pursuit_place(&p, &moved);
            let cell = p.cell.map(|c| self.world.placed.exterior_cell_at(c, at).unwrap_or(c));
            let Ok(s) = self.world.get(actor) else { continue };
            (s.cell, s.pos, s.rot) = (cell, at, [0.0, 0.0, p.heading]);
            self.note_relocated(actor, cell, at);
            self.leave_foes_behind(actor);
            self.brought_along.insert(actor);
            self.door_pursuits.came_through.insert(actor, now);
            tracing::info!("door pursuit: {actor} follows the player through {} to ({:.0}, {:.0}, {:.0})", p.door, at[0], at[1], at[2]);
            moved.push(actor);
        }
        moved
    }

    /// Where a pursuer comes out: on the marker when nobody (the player, a pursuer that came
    /// through lately) stands within [`DOOR_PURSUIT_APART`] of it, else beside it, left then right,
    /// a step further for each (as `followers::BESIDE` puts teammates).
    fn door_pursuit_place(&self, p: &DoorPursuit, others: &[FormId]) -> [f32; 3] {
        let taken: Vec<[f32; 3]> = std::iter::once(FormId::PLAYER_REF).chain(others.iter().copied()).chain(self.door_pursuits.came_through.keys().copied()).filter(|&r| self.space_of(r) == Some(p.space)).filter_map(|r| self.world.peek(r).map(|s| s.pos).or_else(|| self.world.placed.get(r).map(|p| p.pos))).collect();
        // A unit's slack, so a place exactly a step from another counts as free.
        let free = |q: [f32; 3]| !taken.iter().any(|t| flat(*t, q) < DOOR_PURSUIT_APART - 1.0);
        let h = p.heading;
        (0..16u32)
            .map(|n| {
                if n == 0 {
                    return p.pos;
                }
                let k = n - 1;
                let side = if k % 2 == 0 { -1.0 } else { 1.0 } * DOOR_PURSUIT_APART * (1 + k / 2) as f32;
                [p.pos[0] + h.cos() * side, p.pos[1] - h.sin() * side, p.pos[2]]
            })
            .find(|q| free(*q))
            .unwrap_or(p.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::awareness::{Awareness, Target};
    use crate::combat_group::Flight;
    use crate::data::{ActorDef, GameData};
    use crate::game::{Game, GameConfig};
    use crate::package::{flags, PackageDef, PackageType};
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::refs::{PlacedRef, RefTable, Teleport};
    use fnv_sim::{FormStore, SimConfig, World};

    const CELL_A: FormId = FormId(0x0001_0001);
    const CELL_B: FormId = FormId(0x0001_0002);
    const DOOR_AB: FormId = FormId(0x0002_0001);
    const DOOR_BA: FormId = FormId(0x0002_0002);
    const NPC_BASE: FormId = FormId(0x0003_0001);
    const CREA_BASE: FormId = FormId(0x0003_0002);
    const PURSUER: FormId = FormId(0x0004_0001);
    const FAR_FIGHTER: FormId = FormId(0x0004_0002);
    const CREATURE: FormId = FormId(0x0004_0003);
    const GUARD: FormId = FormId(0x0004_0004);
    const UNSEEN: FormId = FormId(0x0004_0005);
    const BYSTANDER: FormId = FormId(0x0004_0006);
    const PKG_GUARD: FormId = FormId(0x0005_0001);

    struct Fixture {
        data: GameData,
        forms: FormStore,
        refs: RefTable,
    }

    fn placed(id: FormId, sig: [u8; 4], base: FormId, cell: FormId, pos: [f32; 3], teleport: Option<Teleport>) -> PlacedRef {
        PlacedRef {
            id,
            sig,
            edid: None,
            base,
            cell: Some(cell),
            stored_in: Some(cell),
            plugin: 0,
            flags: 0,
            in_persistent_group: true,
            pos,
            rot: [0.0; 3],
            scale: None,
            count: None,
            ammo: None,
            health: None,
            owner: None,
            lock: None,
            teleport,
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
        }
    }

    fn fixture() -> Fixture {
        let plugins: &[fnv_esm::Plugin] = &[];
        let lo = LoadOrder::new(plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let mut refs = RefTable::build(&lo, &schema);
        let door_ab = placed(DOOR_AB, *b"REFR", FormId(0x0006_0001), CELL_A, [100.0, 0.0, 0.0], Some(Teleport { door: DOOR_BA, pos: [200.0, 0.0, 0.0], rot: [0.0, 0.0, 0.0], no_alarm: false }));
        let door_ba = placed(DOOR_BA, *b"REFR", FormId(0x0006_0001), CELL_B, [200.0, 0.0, 0.0], Some(Teleport { door: DOOR_AB, pos: [100.0, 0.0, 0.0], rot: [0.0, 0.0, std::f32::consts::PI], no_alarm: false }));
        for r in [
            door_ab,
            door_ba,
            placed(PURSUER, *b"ACHR", NPC_BASE, CELL_A, [350.0, 0.0, 0.0], None),
            placed(FAR_FIGHTER, *b"ACHR", NPC_BASE, CELL_A, [2000.0, 0.0, 0.0], None),
            placed(CREATURE, *b"ACRE", CREA_BASE, CELL_A, [250.0, 0.0, 0.0], None),
            placed(GUARD, *b"ACHR", NPC_BASE, CELL_A, [250.0, 50.0, 0.0], None),
            placed(UNSEEN, *b"ACHR", NPC_BASE, CELL_A, [250.0, -50.0, 0.0], None),
            placed(BYSTANDER, *b"ACHR", NPC_BASE, CELL_A, [400.0, 0.0, 0.0], None),
        ] {
            refs.refs.insert(r.id, r);
        }
        let mut data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        data.actors.insert(NPC_BASE, ActorDef { sig: *b"NPC_", ..Default::default() });
        data.actors.insert(CREA_BASE, ActorDef { sig: *b"CREA", cant_open_doors: true, ..Default::default() });
        data.package_defs.insert(
            PKG_GUARD,
            PackageDef {
                ty: PackageType::Guard,
                flags: flags::CONTINUE_DURING_COMBAT,
                ..Default::default()
            },
        );
        Fixture { data, forms, refs }
    }

    fn game(f: &Fixture) -> Game<'_> {
        let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
        let p = g.world.get(FormId::PLAYER_REF).unwrap();
        (p.cell, p.pos) = (Some(CELL_A), [120.0, 0.0, 0.0]);
        g
    }

    fn set_fighting(g: &mut Game, actor: FormId, state: State, band: Band) {
        let mut aw = Awareness { state, ..Default::default() };
        aw.targets.insert(
            FormId::PLAYER_REF,
            Target { band, value: if band == Band::Detected { 100.0 } else { 20.0 }, at: [120.0, 0.0, 0.0], detected: (band == Band::Detected).then_some(g.time), hidden_since: None },
        );
        g.awareness.actors.insert(actor, aw);
    }

    fn seamless_cross(g: &mut Game, door: FormId, to_cell: FormId, to_pos: [f32; 3]) {
        let from = g.world.peek(FormId::PLAYER_REF).map(|p| (p.cell, p.pos));
        let p = g.world.get(FormId::PLAYER_REF).unwrap();
        (p.cell, p.pos) = (Some(to_cell), to_pos);
        g.complete_door_crossing(door, Some(to_cell), from);
    }

    #[test]
    fn seamless_crossing_notes_pursuer_and_moves_it_after_delay() {
        let f = fixture();
        let mut g = game(&f);
        set_fighting(&mut g, PURSUER, State::Combat, Band::Detected);
        // Also track an extra foe left behind in CELL_A so we verify leave_foes_behind
        // while the player remains the active combat target.
        let aw = g.awareness.actors.get_mut(&PURSUER).unwrap();
        aw.fighting = Some(FormId::PLAYER_REF);
        aw.targets.insert(
            BYSTANDER,
            Target { band: Band::Detected, value: 50.0, at: [400.0, 0.0, 0.0], detected: Some(0.0), hidden_since: None },
        );

        seamless_cross(&mut g, DOOR_AB, CELL_B, [200.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB));

        // Before `earliest`, even after reaching the door, it does not cross yet.
        g.door_pursuit_reached(PURSUER);
        g.time = DOOR_PURSUIT_DELAY - 0.1;
        assert!(g.door_pursuit_tick().is_empty());
        assert_eq!(g.cell_of(PURSUER), Some(CELL_A));

        // At `earliest`, it comes through into CELL_B beside the player, keeping the fight.
        g.time = DOOR_PURSUIT_DELAY;
        let moved = g.door_pursuit_tick();
        assert_eq!(moved, vec![PURSUER]);
        assert_eq!(g.cell_of(PURSUER), Some(CELL_B));
        assert!(g.brought_along.contains(&PURSUER));
        assert_eq!(g.door_pursuit(PURSUER), None);
        let aw = g.awareness.get(PURSUER).unwrap();
        assert!(aw.targets.contains_key(&FormId::PLAYER_REF));
        assert!(!aw.targets.contains_key(&BYSTANDER), "foes left in the staged place are forgotten");
        let pos = g.world.peek(PURSUER).unwrap().pos;
        assert!(flat(pos, [200.0, 0.0, 0.0]) >= DOOR_PURSUIT_APART - 1.0, "kept apart from the player: {pos:?}");
    }

    #[test]
    fn stepping_back_across_seamless_door_before_due_cancels_pursuit_immediately() {
        let f = fixture();
        let mut g = game(&f);
        set_fighting(&mut g, PURSUER, State::Combat, Band::Detected);

        seamless_cross(&mut g, DOOR_AB, CELL_B, [200.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB));

        // Player steps right back through the seamless partner door before earliest/latest.
        g.time = 0.4;
        seamless_cross(&mut g, DOOR_BA, CELL_A, [100.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), None, "pursuit cancelled immediately on step-back");
        assert!(!g.door_pursuits.came_through.contains_key(&PURSUER), "cancelled pursuit must not incur cooldown");
        assert_eq!(g.cell_of(PURSUER), Some(CELL_A));

        // Crossing out again right after notes the pursuer fresh.
        g.time = 0.8;
        seamless_cross(&mut g, DOOR_AB, CELL_B, [200.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB));
    }

    #[test]
    fn player_returning_without_door_crossing_cancels_pursuit_on_first_tick_before_due() {
        let f = fixture();
        let mut g = game(&f);
        set_fighting(&mut g, PURSUER, State::Combat, Band::Detected);

        seamless_cross(&mut g, DOOR_AB, CELL_B, [200.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB));

        // Player returns to CELL_A at t = 0.2 (well before DOOR_PURSUIT_DELAY = 1.7 s).
        g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_A);
        g.time = 0.2;
        assert!(g.door_pursuit_tick().is_empty());
        assert_eq!(g.door_pursuit(PURSUER), None, "cancelled on first tick without waiting for earliest/latest");
    }

    #[test]
    fn seamless_door_pursuit_respects_cooldown_against_door_thrashing() {
        let f = fixture();
        let mut g = game(&f);
        set_fighting(&mut g, PURSUER, State::Combat, Band::Detected);

        // Pursuer follows into CELL_B at t = 1.7 s.
        seamless_cross(&mut g, DOOR_AB, CELL_B, [200.0, 0.0, 0.0]);
        g.door_pursuit_reached(PURSUER);
        g.time = DOOR_PURSUIT_DELAY;
        assert_eq!(g.door_pursuit_tick(), vec![PURSUER]);
        assert_eq!(g.cell_of(PURSUER), Some(CELL_B));

        // Player steps back into CELL_A within DOOR_PURSUIT_COOLDOWN (3 s): pursuer stays in CELL_B.
        g.time = DOOR_PURSUIT_DELAY + DOOR_PURSUIT_COOLDOWN - 0.5;
        seamless_cross(&mut g, DOOR_BA, CELL_A, [100.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), None, "blocked by DOOR_PURSUIT_COOLDOWN");

        // Once cooldown has elapsed, crossing back into CELL_B then out into CELL_A allows pursuit again.
        g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_B);
        g.time = DOOR_PURSUIT_DELAY + DOOR_PURSUIT_COOLDOWN + 0.1;
        seamless_cross(&mut g, DOOR_BA, CELL_A, [100.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_BA), "eligible again after cooldown expires");
    }

    #[test]
    fn seamless_door_pursuit_respects_distance_cant_open_doors_guard_flee_and_detection() {
        let f = fixture();
        let mut g = game(&f);
        set_fighting(&mut g, PURSUER, State::Combat, Band::Detected);
        set_fighting(&mut g, FAR_FIGHTER, State::Combat, Band::Detected);
        set_fighting(&mut g, CREATURE, State::Combat, Band::Detected);
        set_fighting(&mut g, GUARD, State::Combat, Band::Detected);
        set_fighting(&mut g, UNSEEN, State::Lost, Band::Hidden);
        g.extra.entry(GUARD).or_default().script_package = Some(PKG_GUARD);
        g.evaluate_package(GUARD);

        seamless_cross(&mut g, DOOR_AB, CELL_B, [200.0, 0.0, 0.0]);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB), "eligible fighter noted");
        assert_eq!(g.door_pursuit(FAR_FIGHTER), None, "beyond fCombatSearchCheckDoorDistance");
        assert_eq!(g.door_pursuit(CREATURE), None, "cant_open_doors creature stays behind");
        assert_eq!(g.door_pursuit(GUARD), None, "Guard with Continue During Combat stays behind");
        assert_eq!(g.door_pursuit(UNSEEN), None, "Lost/unseen fighter stays behind");

        // If the noted pursuer starts fleeing before arrival, the next tick drops the pursuit.
        g.awareness.tactics.flights.insert(PURSUER, Flight { from: FormId::PLAYER_REF, from_at: [120.0, 0.0, 0.0], since: 0.4, spot: None, arrived: None, cornered: None, forced: false });
        g.time = 0.5;
        assert!(g.door_pursuit_tick().is_empty());
        assert_eq!(g.door_pursuit(PURSUER), None, "fleeing actor drops door pursuit");
    }

    #[test]
    fn classic_load_door_pursuit_keeps_due_time_evaluation_unchanged() {
        let f = fixture();
        let mut g = game(&f);
        set_fighting(&mut g, PURSUER, State::Combat, Band::Detected);

        let from = g.world.peek(FormId::PLAYER_REF).map(|p| (p.cell, p.pos));
        let p = g.world.get(FormId::PLAYER_REF).unwrap();
        (p.cell, p.pos) = (Some(CELL_B), [200.0, 0.0, 0.0]);
        assert_eq!(g.note_door_pursuers(DOOR_AB, from), 1);
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB));
        assert!(!g.door_pursuits.noted[&PURSUER].seamless);

        // Temporarily leaving CELL_B before earliest/latest does not eagerly drop a classic
        // load-door pursuit; it is checked when due, matching pre-seamless behaviour.
        g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_A);
        g.time = 0.5;
        assert!(g.door_pursuit_tick().is_empty());
        assert_eq!(g.door_pursuit(PURSUER), Some(DOOR_AB), "classic pursuit stays until due time");

        // Returning to CELL_B before due time lets the classic pursuit complete as before.
        g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_B);
        g.door_pursuit_reached(PURSUER);
        g.time = DOOR_PURSUIT_DELAY;
        assert_eq!(g.door_pursuit_tick(), vec![PURSUER]);
        assert_eq!(g.cell_of(PURSUER), Some(CELL_B));
    }
}
