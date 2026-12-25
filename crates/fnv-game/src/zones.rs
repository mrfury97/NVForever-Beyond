//! Encounter zones in the game: a zone's level is set when its first cell loads, and the
//! leveled lists of every actor and container placed there are read at the reference's
//! level from then on (docs/spec-notes/encounter-zones.md; the rules are
//! `fnv_sim::zones`).

use crate::data::ActorDef;
use crate::game::Game;
use fnv_sim::zones::LevelAt;
use fnv_sim::FormId;
use serde::Serialize;

/// What a cell load did to levels: a zone's level set, or a leveled actor fixed at a
/// level (for the engine's log and its drawn actors).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LevelNews {
    /// `zone` was entered for the first time: its level is now `level` (its minimum
    /// `min_level`, the player at `player_level`).
    Zone { zone: FormId, level: u16, min_level: i8, player_level: u16 },
    /// The placed actor `actor`, whose template chain meets the leveled list `list`, was
    /// fixed at `at` and stands for `base` (the end of its template chain); `at_display` is what it stood for at the fixed level 1 used before
    /// encounter zones were read (for the log: which actors the zones changed).
    Actor { actor: FormId, list: FormId, at: LevelAt, base: Option<FormId>, at_display: Option<FormId>, zone: Option<FormId> },
}

/// News kept untaken at most.
const MAX_NEWS: usize = 4096;

impl<'a> Game<'a> {
    /// The player's level as leveled lists read it.
    fn list_player_level(&self) -> u16 {
        self.player_level().clamp(1.0, f64::from(u16::MAX)) as u16
    }

    /// Tell the world the player's level, for its item rolls (`World::set_player_level`;
    /// not locks, and not saved). `self.world` is the played world during a game
    /// turn (the engine's `script::with_world`); called outside one it reaches only the
    /// stand-in, and the next tick puts it right.
    pub fn sync_player_level(&mut self) {
        self.world.set_player_level(self.list_player_level());
    }

    /// The encounter zone's current level, once visited (`None` before first entry).
    /// With `bNoLockEncounterZoneLevels` enabled, a visited zone recomputes its level
    /// against the current player level (respecting `min_level` and `Match PC Below
    /// Minimum Level`, including session `SetZoneMinLevel` / `SetZoneFlag` overrides)
    /// instead of staying frozen at its first-visit level [design: docs/design/tweaks.md].
    pub fn zone_level(&self, zone: FormId) -> Option<u16> {
        let locked = self.world.zone_level(zone)?;
        if self.tweaks.no_lock_encounter_zone_levels {
            let def = self.world.effective_zone_def(zone).unwrap_or_default();
            Some(fnv_sim::zones::level_on_entry(&def, self.list_player_level()))
        } else {
            Some(locked)
        }
    }

    /// The level `r` reads leveled lists at (`fnv_sim::World::level_at_with_zone_lock`):
    /// fixed when its cell was loaded, else what it would be fixed at now (recomputing a
    /// zone's level against the current player level when `bNoLockEncounterZoneLevels` is
    /// enabled).
    pub fn leveled_at(&self, r: FormId) -> LevelAt {
        self.world.level_at_with_zone_lock(r, self.list_player_level(), !self.tweaks.no_lock_encounter_zone_levels)
    }

    /// The reference whose FormID seeds the leveled picks of `r`: itself until
    /// ResurrectActor rolled them again (`fnv_sim::leveled::roll_seed`, `crate::resurrect`),
    /// as the engine's drawn actor and the carried items are seeded. Every group of data
    /// then comes from the same pick (docs/spec-notes/actors.md §1.3).
    pub fn pick_seed(&self, r: FormId) -> FormId {
        fnv_sim::leveled::roll_seed(r, self.extra.get(&r).map_or(0, |e| e.rolls))
    }

    /// The actor base that supplies a group of the data of `r` (placed with `base`), its
    /// leveled lists read at its level with its pick seed
    /// ([`crate::data::GameData::template_source_at`]).
    pub fn template_source(&self, base: FormId, r: FormId, from_template: fn(&ActorDef) -> bool) -> Option<(FormId, &'a ActorDef)> {
        self.runtime_template_source(base, self.pick_seed(r), self.leveled_at(r), from_template)
    }

    /// Runtime template selection when the caller holds the played world's level
    /// and seed, rather than the script world's between-turn stand-in.
    pub fn runtime_template_source(&self, base: FormId, seed: FormId, at: LevelAt, from_template: fn(&ActorDef) -> bool) -> Option<(FormId, &'a ActorDef)> {
        let data: &'a crate::data::GameData = self.data;
        data.template_source_at_with_pinned(base, seed, at, from_template, &|id| self.actor_list_override(id), self.pinned_actor_picks.get(&seed))
    }

    /// Like [`Game::template_source`], returning only the resolved FormID so
    /// runtime-only overlay actors resolve cleanly without requiring a static borrow.
    pub fn template_source_id(&self, base: FormId, r: FormId, from_template: fn(&ActorDef) -> bool) -> Option<FormId> {
        self.runtime_template_source_id(base, self.pick_seed(r), self.leveled_at(r), from_template)
    }

    /// Like [`Game::runtime_template_source`], returning only the resolved FormID.
    pub fn runtime_template_source_id(&self, base: FormId, seed: FormId, at: LevelAt, from_template: fn(&ActorDef) -> bool) -> Option<FormId> {
        self.data.template_source_id_at_with_pinned(base, seed, at, from_template, &|id| self.actor_list_override(id), self.pinned_actor_picks.get(&seed))
    }

    /// The creature whose own Is Ghost, Invulnerable and Immobile flags `r` (placed with
    /// `base`) has, its leveled lists read at its level with its pick seed
    /// ([`crate::data::GameData::own_flags_source_at_with`]).
    pub fn own_flags_source(&self, base: FormId, r: FormId) -> Option<(FormId, &'a ActorDef)> {
        let data: &'a crate::data::GameData = self.data;
        let seed = self.pick_seed(r);
        data.own_flags_source_at_with_pinned(base, seed, self.leveled_at(r), &|id| self.actor_list_override(id), self.pinned_actor_picks.get(&seed))
    }

    /// The actor base whose name `r` (placed with `base`) is shown by, at its level.
    pub fn display_base(&self, base: FormId, r: FormId) -> FormId {
        self.template_source_id(base, r, |d| d.template_base).unwrap_or(base)
    }

    /// Minor actor flags from the same runtime list view as drawing and gameplay, through
    /// the "Use Model/Animation" template as [`crate::data::GameData::minor_flags`], with
    /// the session's SetActorBaseFlags overrides.
    pub fn runtime_minor_flags(&self, base: FormId, seed: FormId, at: LevelAt) -> crate::templates::MinorFlags {
        use crate::actor_values::acbs;
        self.data
            .template_source_resolved_at_with_pinned(base, seed, at, |d| d.template_model, &|id| self.actor_list_override(id), self.pinned_actor_picks.get(&seed))
            .map_or(Default::default(), |(id, d)| {
                let crea = &d.sig == b"CREA";
                crate::templates::MinorFlags {
                    not_pushable: self.acbs_flag(id, &d, acbs::NOT_PUSHABLE, |d| d.not_pushable),
                    no_head_track: self.acbs_flag(id, &d, acbs::NO_HEAD_TRACK, |d| d.no_head_track),
                    no_head: crea && self.acbs_flag(id, &d, acbs::NO_HEAD, |d| d.no_head),
                    no_right_arm: crea && self.acbs_flag(id, &d, acbs::NO_RIGHT_ARM, |d| d.no_right_arm),
                    no_left_arm: crea && self.acbs_flag(id, &d, acbs::NO_LEFT_ARM, |d| d.no_left_arm),
                }
            })
    }

    /// Whether actor `r` has ACBS Not Pushable (bit 27) as it runs now (its template chain
    /// at its level, a SetActorBaseFlags change included): nothing pushes it aside, neither
    /// the player nor other actors [documented: GECK wiki, Animation Tab: "Not Pushable:
    /// Cannot be pushed by the player, NPCs or other forces"; actor-fields.md §1].
    pub fn not_pushable(&self, r: FormId) -> bool {
        crate::functions::base_of(self, r).is_some_and(|base| self.runtime_minor_flags(base, self.pick_seed(r), self.leveled_at(r)).not_pushable)
    }

    /// The base form whose voice type `r` (placed with `base`) speaks with: the "Traits"
    /// source of its template chain, at its level, so an actor whose traits come from a
    /// leveled list speaks with the voice of the entry picked for it (the one whose race
    /// and sex it shows; docs/spec-notes/voice.md §7). `base` itself for a talking
    /// activator or an actor without such a template. `GetIsVoiceType` reads the same
    /// source (`Game::traits_def`), so a line chosen for a voice is played in that voice.
    pub fn voice_base(&self, base: FormId, r: FormId) -> FormId {
        self.voice_base_in(&self.world, base, r)
    }

    /// [`Game::voice_base`] with `r`'s level read from `world`: for callers that hold the
    /// world themselves between frames (the engine, `script::with_world`).
    pub fn voice_base_in(&self, world: &fnv_sim::World, base: FormId, r: FormId) -> FormId {
        let at = world.level_at_with_zone_lock(r, self.list_player_level(), !self.tweaks.no_lock_encounter_zone_levels);
        // Seeded as the drawn actor and its carried items are: by the reference until
        // ResurrectActor rolled its picks again, so a resurrected actor speaks with the
        // voice of the entry it now shows.
        let seed = fnv_sim::leveled::roll_seed(r, self.extra.get(&r).map_or(0, |e| e.rolls));
        self.data
            .template_source_id_at_with_pinned(base, seed, at, |d| d.template_traits, &|id| self.actor_list_override(id), self.pinned_actor_picks.get(&seed))
            .unwrap_or(base)
    }

    /// Merge `picks` into `self.pinned_actor_picks[seed]`, preserving any existing list
    /// pins for `seed` and bumping `actor_picks_gen` only when at least one list is newly
    /// pinned.
    fn merge_pinned_picks(&mut self, seed: FormId, picks: crate::templates::ActorPicks) {
        if picks.is_empty() {
            return;
        }
        let entry = self.pinned_actor_picks.entry(seed).or_default();
        let mut changed = false;
        for (list, pick) in picks {
            entry.entry(list).or_insert_with(|| {
                changed = true;
                pick
            });
        }
        if changed {
            self.actor_picks_gen += 1;
        }
    }

    /// Record and pin every leveled actor list pick met along `base`'s linear `TPLT` chain
    /// for `seed` at `at` (no-op for non-leveled actors).
    pub fn pin_actor_picks_at(&mut self, base: FormId, seed: FormId, at: LevelAt) {
        let existing = self.pinned_actor_picks.get(&seed);
        let picks = self.data.record_actor_picks_at_with(base, seed, at, &|id| self.actor_list_override(id), existing);
        self.merge_pinned_picks(seed, picks);
    }

    /// Collect `(base, seed, at)` for every loaded actor in `world` (placed actors in
    /// `self.loaded_cells`, placed actors relocated into `self.loaded_cells`, and live
    /// created actors).
    fn collect_loaded_actor_pins(&self, world: &fnv_sim::World) -> Vec<(FormId, FormId, LevelAt)> {
        let player_level = self.list_player_level();
        let lock = !self.tweaks.no_lock_encounter_zone_levels;
        let mut out = Vec::new();
        if !self.loaded_cells.is_empty() {
            for &cell in &self.loaded_cells {
                let Some(refs) = world.placed.by_cell.get(&cell) else { continue };
                for &r in refs {
                    // A reference with live state (deleted, or moved to another cell) is the
                    // next loop's, which reads where it is now [design: jojokengly's review
                    // of #8911].
                    if world.peek(r).is_some() {
                        continue;
                    }
                    let Some(p) = world.placed.get(r) else { continue };
                    if !matches!(&p.sig, b"ACHR" | b"ACRE") {
                        continue;
                    }
                    let at = world.level_at_with_zone_lock(r, player_level, lock);
                    out.push((p.base, self.pick_seed(r), at));
                }
            }
            for (r, s) in world.changed() {
                if r >= FormId::FIRST_DYNAMIC || s.deleted() || !s.cell.is_some_and(|c| self.loaded_cells.contains(&c)) {
                    continue;
                }
                let Some(p) = world.placed.get(r).filter(|p| matches!(&p.sig, b"ACHR" | b"ACRE")) else {
                    continue;
                };
                let at = world.level_at_with_zone_lock(r, player_level, lock);
                out.push((p.base, self.pick_seed(r), at));
            }
        }
        for (r, s) in world.created() {
            if s.deleted() || !matches!(self.data.sig(s.base).as_ref(), Some(b"NPC_" | b"CREA" | b"LVLN" | b"LVLC")) {
                continue;
            }
            let at = world.level_at_with_zone_lock(r, player_level, lock);
            out.push((s.base, self.pick_seed(r), at));
        }
        out
    }

    /// Pin leveled picks for every actor currently loaded in `self.world` that has none
    /// yet; lists an actor already has a pin for keep it (a saved pin among them).
    pub fn pin_loaded_actors(&mut self) {
        let targets = self.collect_loaded_actor_pins(&self.world);
        for (base, seed, at) in targets {
            self.pin_actor_picks_at(base, seed, at);
        }
    }

    /// The pins of [`Game::pinned_actor_picks`] by reference, for a save
    /// (`GameSnapshot::actor_picks`): each pick seed goes back to the reference whose seed
    /// it is now ([`Game::pick_seed`], from its `extra` rolls, which the save keeps too), so
    /// the saved key is a FormID a load order remap can move. A seed no reference has now
    /// (a roll ResurrectActor 0 replaced) is left out, and so is a reference `kept` refuses
    /// (one the save does not hold) [design].
    pub(crate) fn saved_actor_picks(&self, kept: impl Fn(FormId) -> bool) -> std::collections::BTreeMap<FormId, crate::templates::ActorPicks> {
        if self.pinned_actor_picks.is_empty() {
            return Default::default();
        }
        let rolled: std::collections::HashMap<FormId, FormId> =
            self.extra.iter().filter(|(_, e)| e.rolls > 0).map(|(&r, e)| (fnv_sim::leveled::roll_seed(r, e.rolls), r)).collect();
        self.pinned_actor_picks
            .iter()
            .filter(|(_, picks)| !picks.is_empty())
            .filter_map(|(&seed, picks)| {
                let r = rolled.get(&seed).copied().or_else(|| (self.pick_seed(seed) == seed).then_some(seed))?;
                kept(r).then(|| (r, picks.clone()))
            })
            .collect()
    }

    /// Put a save's pins back (`GameSnapshot::actor_picks`), each under its reference's
    /// pick seed: `Game::restore` calls this once the saved `extra` (the rolls) is in
    /// place and before anything reads a template chain or pins again, so an actor whose
    /// carried items were rolled from its pick before a list edit keeps that pick for its
    /// body, name and stats too (#8384) [design].
    pub(crate) fn restore_actor_picks(&mut self, saved: &std::collections::BTreeMap<FormId, crate::templates::ActorPicks>) {
        for (&r, picks) in saved.iter().filter(|(_, picks)| !picks.is_empty()) {
            let seed = self.pick_seed(r);
            self.pinned_actor_picks.insert(seed, picks.clone());
        }
        if !saved.is_empty() {
            self.actor_picks_gen += 1;
        }
    }

    /// Merge leveled picks recorded when the renderer drew an actor's body before the game
    /// saw its cell (`ActorWorld::drawn_picks`).
    pub fn pin_drawn_actor_picks(&mut self, seed: FormId, picks: crate::templates::ActorPicks) {
        self.merge_pinned_picks(seed, picks);
    }

    /// Forget the pinned picks of `r`'s current pick seed (a cell reset respawning a dead
    /// actor with the Respawn flag, `crate::respawn`). Only that and ResurrectActor 0
    /// forget a pin: an actor whose cell unloads keeps its pins, and they are saved; a
    /// living actor keeps them for the rest of the game [design].
    pub fn unpin_actor_picks(&mut self, r: FormId) {
        self.unpin_seed(self.pick_seed(r));
    }

    /// Forget the pinned picks of `seed`, bumping `actor_picks_gen` if present.
    pub fn unpin_seed(&mut self, seed: FormId) {
        if self.pinned_actor_picks.remove(&seed).is_some() {
            self.actor_picks_gen += 1;
        }
    }

    /// Pinned leveled actor picks keyed by actor pick seed.
    pub fn pinned_actor_picks(&self) -> &std::collections::HashMap<FormId, crate::templates::ActorPicks> {
        &self.pinned_actor_picks
    }

    /// Generation bumped whenever [`Game::pinned_actor_picks`] changes.
    pub fn actor_picks_gen(&self) -> u64 {
        self.actor_picks_gen
    }

    /// `cell` comes into the loaded area: its encounter zone gets its level if it has none,
    /// and the actors and containers placed there are fixed at their level
    /// (`fnv_sim::zones`). A placed actor whose carried items come from a leveled pick takes
    /// them from the pick at that level, unless they were rolled already.
    pub(crate) fn fix_cell_levels(&mut self, cell: FormId) {
        self.world.set_no_lock_encounter_zone_levels(self.tweaks.no_lock_encounter_zone_levels);
        let player_level = self.list_player_level();
        let placed = self.world.placed;
        // A script's zone for the cell or its worldspace first (`nvse_jg5::cell_zone`).
        let mut zones: Vec<FormId> = self.world.cell_zone_of(cell).into_iter().collect();
        let refs: Vec<FormId> = placed.by_cell.get(&cell).cloned().unwrap_or_default();
        for &r in &refs {
            zones.extend(self.world.ref_own_zone(r));
        }
        for z in zones {
            if let Some(level) = self.world.enter_zone(z, player_level) {
                self.zone_levels_set += 1;
                let min_level = self.zone(z).map_or(0, |d| d.min_level);
                self.push_level_news(LevelNews::Zone { zone: z, level, min_level, player_level });
            }
        }
        for r in refs {
            self.fix_ref_level(r, player_level, false);
        }
    }

    /// Fix the level of the placed actor or container `r` (when not fixed yet). `reroll`:
    /// its carried items are about to be rolled again, so their source follows the new
    /// pick even though they were rolled before.
    fn fix_ref_level(&mut self, r: FormId, player_level: u16, reroll: bool) {
        let placed = self.world.placed;
        let Some(p) = placed.get(r) else { return };
        let actor = matches!(&p.sig, b"ACHR" | b"ACRE");
        if !actor && self.world.forms.sig(p.base) != Some(*b"CONT") {
            return;
        }
        let base = p.base;
        let fixed = self.world.fix_level(r, player_level);
        if !actor {
            return;
        }
        let at = fixed.unwrap_or_else(|| self.leveled_at(r));
        let seed = self.pick_seed(r);
        self.pin_actor_picks_at(base, seed, at);
        let Some(at) = fixed else { return };
        // Carried items not rolled yet come from the pick at this level.
        if reroll || self.world.peek(r).is_none() {
            let source = self.template_source_id(base, r, |d| d.template_inventory).filter(|&s| s != base);
            self.world.set_inventory_source(r, source);
        }
        let (resolved, list) = self.chain_end(base, crate::templates::Picks::at(seed, at), self.pinned_actor_picks.get(&seed));
        if let Some(list) = list {
            let (at_display, _) = self.chain_end(base, crate::templates::Picks::new(seed), None);
            self.push_level_news(LevelNews::Actor { actor: r, list, at, base: resolved, at_display, zone: self.world.zone_of(r) });
        }
    }

    /// The actor at the end of `base`'s template chain (every `TPLT` followed, whatever the
    /// flags), with `picks`; and the first leveled list met on the way (`None`: the chain
    /// meets none, the level does not matter to it).
    fn chain_end(
        &self,
        base: FormId,
        mut picks: crate::templates::Picks,
        pinned: Option<&crate::templates::ActorPicks>,
    ) -> (Option<FormId>, Option<FormId>) {
        let lists = |id| self.actor_list_override(id);
        let mut id = self.data.actor_base_with_pinned(base, &mut picks, &lists, pinned);
        for _ in 0..16 {
            let Some(next) = id
                .and_then(|i| self.data.runtime_actor(i))
                .and_then(|d| d.template)
                .and_then(|t| self.data.actor_base_with_pinned(t, &mut picks, &lists, pinned))
            else {
                break;
            };
            if Some(next) == id {
                break;
            }
            id = Some(next);
        }
        (id, picks.picked().first().map(|p| p.0))
    }

    /// `r` is made anew by a cell reset: its level is fixed again at the player's level
    /// now (its zone's level stays as it was unless `bNoLockEncounterZoneLevels` is on).
    pub(crate) fn refix_level(&mut self, r: FormId) {
        self.world.set_no_lock_encounter_zone_levels(self.tweaks.no_lock_encounter_zone_levels);
        self.world.unfix_level(r);
        let player_level = self.list_player_level();
        self.fix_ref_level(r, player_level, true);
    }

    /// Keep `n` for [`Game::take_level_news`] (at most [`MAX_NEWS`]: a caller that never
    /// takes them does not grow the list for ever).
    fn push_level_news(&mut self, n: LevelNews) {
        if self.level_news.len() < MAX_NEWS {
            self.level_news.push(n);
        }
    }

    /// The zone levels set and leveled actors fixed since the last call.
    pub fn take_level_news(&mut self) -> Vec<LevelNews> {
        std::mem::take(&mut self.level_news)
    }
}
