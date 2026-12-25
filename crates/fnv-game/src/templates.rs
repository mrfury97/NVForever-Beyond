//! Actor templates: which record supplies a group of an actor's data
//! (docs/spec-notes/factions.md §2 and §3).
//!
//! An actor base (NPC_, CREA) with a template (`TPLT`) takes each group of data whose
//! ACBS template flag is set from the template, which may do the same with its own
//! template [documented: xEdit hides a group's fields when its flag is set; GECK wiki
//! GetActorTemplateFlag names the flags]. A template can be a leveled actor list (LVLN,
//! LVLC), and so can the base of a placed actor; the list stands for one of its entries.
//! Which entry is a choice of this engine, see [`Picks`].

use crate::data::{ActorDef, GameData, LeveledActorDef};
use fnv_sim::zones::LevelAt;
use fnv_sim::{leveled, FormId};
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;
use std::collections::HashMap;

/// Template chains and nested lists longer than this are cut off (a cycle).
const MAX_DEPTH: usize = 16;

/// The level leveled actor lists are read at where no reference level is given (tools,
/// a base alone): a level-1 player, as the static display's
/// (`fnv_actor::resolve::DISPLAY_LEVEL`; docs/spec-notes/actors.md §2.1). In a game each
/// reference reads them at its own level (`fnv_sim::zones`, [`crate::game::Game::leveled_at`];
/// docs/spec-notes/encounter-zones.md).
pub const LEVELED_ACTOR_LEVEL: u16 = 1;

/// The entries a pick chooses from: those at or under `level`, all of them with
/// "Calculate from all levels", else those of the highest such level
/// (docs/spec-notes/actors.md §2.1, as leveled items in simulation.md §4).
pub fn leveled_pool(list: &LeveledActorDef, level: u16) -> Vec<FormId> {
    leveled_pool_at(list, LevelAt::plain(level))
}

/// [`leveled_pool`] at a reference's level: with the level modifier Easy every eligible
/// entry is in the pool (docs/spec-notes/encounter-zones.md §3).
pub fn leveled_pool_at(list: &LeveledActorDef, at: LevelAt) -> Vec<FormId> {
    let level = at.level;
    let eligible = list.entries.iter().filter(|e| e.0 <= level);
    if at.all(list.all_levels) {
        return eligible.map(|e| e.1).collect();
    }
    let top = eligible.clone().map(|e| e.0).max();
    eligible.filter(|e| Some(e.0) == top).map(|e| e.1).collect()
}

/// Pinned leveled-list picks for one actor seed: each leveled actor list FormID met along
/// the actor's base / `TPLT` chain mapped to its resolved entry (`None` when the list was
/// empty or rolled Chance none).
pub type ActorPicks = std::collections::BTreeMap<FormId, Option<FormId>>;

/// The leveled choices of one placed actor: uniform from [`leveled_pool`] at the
/// reference's level, from a random stream seeded by the reference's FormID, each list
/// picked once [hypothesis: an NVForever choice, not the game's roll; the same seed,
/// level, pool and order as the actor drawn for the reference, `fnv_actor::resolve`, so
/// the two name the same entry].
pub struct Picks {
    reference: FormId,
    at: LevelAt,
    /// Seeded at the first list: most chains meet none.
    rng: Option<ChaCha8Rng>,
    picked: Vec<(FormId, FormId)>,
    /// Lists whose pool was empty or whose Chance none came up: they stand for no actor.
    none: Vec<FormId>,
}

impl Picks {
    pub fn new(reference: FormId) -> Self {
        Self::at(reference, LevelAt::plain(LEVELED_ACTOR_LEVEL))
    }

    /// Picks read at the level `at` (the reference's, `fnv_sim::zones`).
    pub fn at(reference: FormId, at: LevelAt) -> Self {
        Picks { reference, at, rng: None, picked: Vec::new(), none: Vec::new() }
    }

    /// The lists picked so far and their picks, in order.
    pub fn picked(&self) -> &[(FormId, FormId)] {
        &self.picked
    }

    /// Consume the recorded picks (including empty / Chance-none outcomes as `None`) into
    /// a pinned-pick map. Empty when no leveled list was met.
    pub fn into_map(self) -> ActorPicks {
        let mut out = ActorPicks::new();
        for (list, pick) in self.picked {
            out.insert(list, Some(pick));
        }
        for list in self.none {
            out.entry(list).or_insert(None);
        }
        out
    }

    fn pick_pinned(&mut self, id: FormId, pinned: Option<&ActorPicks>) -> Option<Option<FormId>> {
        if let Some(&(_, p)) = self.picked.iter().find(|p| p.0 == id) {
            return Some(Some(p));
        }
        if self.none.contains(&id) {
            return Some(None);
        }
        let &p = pinned?.get(&id)?;
        match p {
            Some(entry) => self.picked.push((id, entry)),
            None => self.none.push(id),
        }
        Some(p)
    }

    fn pick(&mut self, id: FormId, list: &LeveledActorDef) -> Option<FormId> {
        if let Some(&(_, p)) = self.picked.iter().find(|p| p.0 == id) {
            return Some(p);
        }
        if self.none.contains(&id) {
            return None;
        }
        let pool = leveled_pool_at(list, self.at);
        if pool.is_empty() {
            self.none.push(id);
            return None;
        }
        let rng = self.rng.get_or_insert_with(|| ChaCha8Rng::seed_from_u64(u64::from(self.reference.0)));
        // Chance none, rolled only when above 0, so lists without one pick as before, and
        // before the entry, as `fnv_actor::resolve` does (docs/spec-notes/actor-flags.md
        // §6) [documented: GECK wiki LeveledItem, "The chance that the leveled list will
        // not generate an item"; hypothesis: actor lists alike].
        if fnv_sim::leveled::rolls_none(rng, list.chance_none) {
            self.none.push(id);
            return None;
        }
        let p = pool[leveled::below(rng, pool.len() as u32) as usize];
        self.picked.push((id, p));
        Some(p)
    }
}

struct TemplateWalk<'a> {
    id: FormId,
    def: std::borrow::Cow<'a, ActorDef>,
    last_static: Option<(FormId, &'a ActorDef)>,
}

impl GameData {
    /// The actor base `id` stands for: itself, or the entry picked from a leveled actor
    /// list, through nested lists. `None` for a form that is neither, and for a list with
    /// no entry at the level.
    pub fn actor_base(&self, id: FormId, picks: &mut Picks) -> Option<FormId> {
        self.actor_base_with(id, picks, &|_| None)
    }

    /// Existing selection with optional runtime actor-list definitions.
    pub fn actor_base_with(&self, id: FormId, picks: &mut Picks, lists: &impl Fn(FormId) -> Option<LeveledActorDef>) -> Option<FormId> {
        self.actor_base_with_pinned(id, picks, lists, None)
    }

    /// Existing selection with optional runtime actor-list definitions and pinned picks.
    pub fn actor_base_with_pinned(
        &self,
        mut id: FormId,
        picks: &mut Picks,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> Option<FormId> {
        for _ in 0..MAX_DEPTH {
            if self.actors.contains_key(&id) || self.runtime_actor(id).is_some() {
                return Some(id);
            }
            if let Some(resolved) = picks.pick_pinned(id, pinned) {
                id = resolved?;
                continue;
            }
            let edited = lists(id);
            let runtime_entries = self.runtime_leveled_actor_entries(id);
            let base_list = edited.as_ref().or_else(|| self.leveled_actors.get(&id))?;
            if runtime_entries.is_empty() {
                id = picks.pick(id, base_list)?;
            } else {
                let mut merged = base_list.clone();
                for (actor_base, level, count) in runtime_entries {
                    merged.entries.push((level, actor_base));
                    merged.counts.push(count);
                }
                id = picks.pick(id, &merged)?;
            }
        }
        None
    }

    /// Walk `base`'s linear `TPLT` chain at `at` (preserving any existing `pinned` picks)
    /// and record every leveled actor list pick encountered. Non-leveled actors whose
    /// `TPLT` chain hits no leveled list return an empty map on the fast path.
    pub fn record_actor_picks_at_with(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> ActorPicks {
        let mut picks = Picks::at(reference, at);
        let Some(mut id) = self.actor_base_with_pinned(base, &mut picks, lists, pinned) else {
            return picks.into_map();
        };
        for _ in 0..MAX_DEPTH {
            let Some(def) = self.actor_def_cow(id) else {
                break;
            };
            let Some(t) = def.template else {
                break;
            };
            let Some(next) = self.actor_base_with_pinned(t, &mut picks, lists, pinned) else {
                break;
            };
            if next == id {
                break;
            }
            id = next;
        }
        picks.into_map()
    }

    /// The actor base that supplies a group of the data of `reference`, placed with
    /// `base`: follow `TPLT` from the base while the current actor's template flag for
    /// the group (`from_template`) is set. An actor whose template is missing, or a list
    /// with nothing to pick, keeps its own data.
    pub fn template_source(&self, base: FormId, reference: FormId, from_template: fn(&ActorDef) -> bool) -> Option<(FormId, &ActorDef)> {
        self.template_source_at(base, reference, LevelAt::plain(LEVELED_ACTOR_LEVEL), from_template)
    }

    /// [`GameData::template_source`] with leveled lists read at `at` (the reference's
    /// level in a game, [`crate::game::Game::leveled_at`]).
    pub fn template_source_at(&self, base: FormId, reference: FormId, at: LevelAt, from_template: fn(&ActorDef) -> bool) -> Option<(FormId, &ActorDef)> {
        self.template_source_at_with(base, reference, at, from_template, &|_| None)
    }

    fn is_defined_actor(&self, id: FormId) -> bool {
        self.actors.contains_key(&id) || self.runtime_overlay_actor(id).is_some()
    }

    fn actor_def_cow(&self, id: FormId) -> Option<std::borrow::Cow<'_, ActorDef>> {
        self.runtime_overlay_actor(id)
            .map(std::borrow::Cow::Owned)
            .or_else(|| self.actors.get(&id).map(std::borrow::Cow::Borrowed))
    }

    fn walk_template_chain<'a>(
        &'a self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        step: impl Fn(&ActorDef) -> Option<FormId>,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> Option<TemplateWalk<'a>> {
        let mut picks = Picks::at(reference, at);
        let mut id = self.actor_base_with_pinned(base, &mut picks, lists, pinned)?;
        let mut def = self.actor_def_cow(id)?;
        let mut last_static = self.actors.get(&id).map(|d| (id, d));
        for _ in 0..MAX_DEPTH {
            let Some(next) = step(&def).and_then(|t| self.actor_base_with_pinned(t, &mut picks, lists, pinned)) else {
                break;
            };
            let Some(next_def) = self.actor_def_cow(next) else {
                break;
            };
            id = next;
            def = next_def;
            if let Some(static_def) = self.actors.get(&next) {
                last_static = Some((next, static_def));
            }
        }
        Some(TemplateWalk { id, def, last_static })
    }

    /// Resolve `base` along its flagged `TPLT` chain, including runtime-only overlay actors.
    pub(crate) fn template_source_resolved_at_with(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        from_template: fn(&ActorDef) -> bool,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
    ) -> Option<(FormId, std::borrow::Cow<'_, ActorDef>)> {
        self.template_source_resolved_at_with_pinned(base, reference, at, from_template, lists, None)
    }

    /// Resolve `base` along its flagged `TPLT` chain with optional pinned leveled picks.
    pub(crate) fn template_source_resolved_at_with_pinned(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        from_template: fn(&ActorDef) -> bool,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> Option<(FormId, std::borrow::Cow<'_, ActorDef>)> {
        self.walk_template_chain(
            base,
            reference,
            at,
            |d| d.template.filter(|_| from_template(d)),
            lists,
            pinned,
        )
        .map(|walk| (walk.id, walk.def))
    }

    /// Like [`GameData::template_source_at_with`], returning only the resolved FormID so
    /// runtime-only overlay actors resolve cleanly without requiring a static borrow.
    pub fn template_source_id_at_with(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        from_template: fn(&ActorDef) -> bool,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
    ) -> Option<FormId> {
        self.template_source_id_at_with_pinned(base, reference, at, from_template, lists, None)
    }

    /// Like [`GameData::template_source_id_at_with`], consulting `pinned` before live lists.
    pub fn template_source_id_at_with_pinned(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        from_template: fn(&ActorDef) -> bool,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> Option<FormId> {
        self.template_source_resolved_at_with_pinned(base, reference, at, from_template, lists, pinned)
            .map(|(id, _)| id)
    }

    /// Runtime variant of template selection; actor definitions remain borrowed
    /// from the load order, while list edits affect the existing seeded choices.
    pub fn template_source_at_with(&self, base: FormId, reference: FormId, at: LevelAt, from_template: fn(&ActorDef) -> bool, lists: &impl Fn(FormId) -> Option<LeveledActorDef>) -> Option<(FormId, &ActorDef)> {
        self.template_source_at_with_pinned(base, reference, at, from_template, lists, None)
    }

    /// Like [`GameData::template_source_at_with`], consulting `pinned` before live lists.
    pub fn template_source_at_with_pinned(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        from_template: fn(&ActorDef) -> bool,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> Option<(FormId, &ActorDef)> {
        self.walk_template_chain(
            base,
            reference,
            at,
            |d| d.template.filter(|_| from_template(d)),
            lists,
            pinned,
        )
        .and_then(|walk| walk.last_static)
    }

    /// The creature whose own Is Ghost, Invulnerable and Immobile flags `reference` (placed with
    /// `base`) has: an actor template's Base Data does not supply them, but a leveled
    /// list's pick stands for the actor, so `TPLT` is followed only while it names a
    /// list and the Base Data flag is set (a spawn base whose list picked the
    /// placeholder is a ghost, dead-on-spawn.md §4.1; `VHDYesMan` keeps its own
    /// Invulnerable over `VMQTopsYesMan`) [hypothesis for the list case; observed for the
    /// actor case: docs/spec-notes/actor-flags.md §3, #6518].
    pub fn own_flags_source_at_with(&self, base: FormId, reference: FormId, at: LevelAt, lists: &impl Fn(FormId) -> Option<LeveledActorDef>) -> Option<(FormId, &ActorDef)> {
        self.own_flags_source_at_with_pinned(base, reference, at, lists, None)
    }

    /// Like [`GameData::own_flags_source_at_with`], consulting `pinned` before live lists.
    pub fn own_flags_source_at_with_pinned(
        &self,
        base: FormId,
        reference: FormId,
        at: LevelAt,
        lists: &impl Fn(FormId) -> Option<LeveledActorDef>,
        pinned: Option<&ActorPicks>,
    ) -> Option<(FormId, &ActorDef)> {
        self.walk_template_chain(
            base,
            reference,
            at,
            |d| d.template.filter(|t| d.template_base && !self.is_defined_actor(*t)),
            lists,
            pinned,
        )
        .and_then(|walk| walk.last_static)
    }

    /// The actor record a base form's NVSE getters read a group from, with no reference
    /// and so no leveled pick: follow `TPLT` from `base` through actor records while the
    /// group's flag (`from_template`) is set [observed: tmpl2 in #1057]. A chain that
    /// reaches a leveled list or a missing template stops at the last actor record
    /// reached, as `template_source_at` keeps it for a missing form; for a list named by
    /// the base itself that is the base's own record, whose factions and spells the
    /// original answers [observed: tmpl1; its class and race through a list match no
    /// record, docs/spec-notes/actors.md §2.2]. A list further along the chain is not
    /// observed [hypothesis]. A cycle gives `base`.
    pub fn base_template_source(&self, base: FormId, from_template: fn(&ActorDef) -> bool) -> FormId {
        npc_template_end(&self.actors, base, from_template)
    }

    /// Whether `reference`, placed with `base`, is flagged No VATS Melee on its own record
    /// (docs/spec-notes/actor-flags.md §1; `Game::no_vats_melee`), a leveled base read at
    /// `at` (the reference's level, `Game::leveled_at`: the actor drawn for it).
    pub fn no_vats_melee(&self, base: FormId, reference: FormId, at: LevelAt) -> bool {
        self.template_source_resolved_at_with(base, reference, at, |_| false, &|_| None)
            .is_some_and(|(_, d)| d.no_vats_melee)
    }

    /// The Model/Animation source's (template flag "Model/Animation") ACBS flags of
    /// `reference`, placed with `base`, for pushing, head tracking and dismemberment
    /// (actor-fields.md §1): Not Pushable and No Rotating To Head-track sit on the
    /// Animation tab, No Head and No Left/Right Arm on the creatures' Model List tab, and
    /// "Use Model/Animation" supplies those tabs as it does Flies and the Blood flags
    /// [documented: GECK wiki Category:NPC and Category:Creatures, Template Data, "Each
    /// checkbox corresponds to a tab"; Animation Tab; Model List Tab; issue #7380]. All
    /// clear without a definition. Leveled lists are read at `at` (the reference's level).
    pub fn minor_flags(&self, base: FormId, reference: FormId, at: LevelAt) -> MinorFlags {
        self.template_source_resolved_at_with(base, reference, at, |d| d.template_model, &|_| None)
            .map_or(MinorFlags::default(), |(_, d)| MinorFlags {
                not_pushable: d.not_pushable,
                no_head_track: d.no_head_track,
                no_head: d.no_head,
                no_right_arm: d.no_right_arm,
                no_left_arm: d.no_left_arm,
            })
    }

    /// Whether hits on `reference`, placed with `base`, leave no blood spray and no blood
    /// decal (actor-flags.md §2; `Game::no_blood`), leveled lists read at `at`.
    pub fn no_blood(&self, base: FormId, reference: FormId, at: LevelAt) -> (bool, bool) {
        self.template_source_resolved_at_with(base, reference, at, |d| d.template_model, &|_| None)
            .map_or((false, false), |(_, d)| (d.no_blood_spray, d.no_blood_decal))
    }

    /// The actor base whose Model/Animation data `reference` (placed with `base`) has, its
    /// leveled lists read at `at`: the record its impact material (`NAM4`), a creature's
    /// impact data set (`CNAM`) and its sounds are read from (docs/spec-notes/actors.md
    /// §1.3). `base` itself when the chain cannot be followed.
    pub fn model_base_at(&self, base: FormId, reference: FormId, at: LevelAt) -> FormId {
        self.template_source_id_at_with(base, reference, at, |d| d.template_model, &|_| None)
            .unwrap_or(base)
    }

    /// The factions and ranks of `reference`, placed with `base`, as the records give
    /// them: the `SNAM` list of the "Factions" source of its template chain.
    pub fn base_factions(&self, base: FormId, reference: FormId) -> &[(FormId, i8)] {
        self.base_factions_at(base, reference, LevelAt::plain(LEVELED_ACTOR_LEVEL))
    }

    /// [`GameData::base_factions`] at the level `at`.
    pub fn base_factions_at(&self, base: FormId, reference: FormId, at: LevelAt) -> &[(FormId, i8)] {
        self.template_source_at(base, reference, at, |d| d.template_factions).map_or(&[], |(_, d)| &d.factions)
    }

    /// The actor base whose name `reference` (placed with `base`) is shown by: the
    /// "Base Data" source of its template chain (the name is base data: an actor with the
    /// flag has no FULL of its own [observed: VSpawnTier2GeckoMed 0x00156777, shown as
    /// "Gecko", the FULL of the entry its template VEncTier2GeckoMed leads to, owner's
    /// playtest list 4 item 20]). `base` itself when the chain cannot be followed.
    pub fn display_base(&self, base: FormId, reference: FormId) -> FormId {
        self.display_base_at(base, reference, LevelAt::plain(LEVELED_ACTOR_LEVEL))
    }

    /// [`GameData::display_base`] at the level `at`.
    pub fn display_base_at(&self, base: FormId, reference: FormId, at: LevelAt) -> FormId {
        self.template_source_id_at_with(base, reference, at, |d| d.template_base, &|_| None)
            .unwrap_or(base)
    }

    /// The placed actors whose carried items are another actor base's than their own:
    /// the "Inventory" source of the template chain, or the entry a placed leveled list
    /// stands for ([`GameData::template_source`]), for `fnv_sim::World::set_inventory_sources`.
    pub fn inventory_sources(&self, placed: &fnv_sim::RefTable) -> std::collections::BTreeMap<FormId, FormId> {
        self.inventory_sources_at(placed, |r| (r, LevelAt::plain(LEVELED_ACTOR_LEVEL)))
    }

    /// [`GameData::inventory_sources`] with each reference's picks made as `pick(reference)`
    /// says: the seed (the reference, or its ResurrectActor roll seed, `Game::pick_seed`)
    /// and the level its leveled lists are read at.
    pub fn inventory_sources_at(&self, placed: &fnv_sim::RefTable, pick: impl Fn(FormId) -> (FormId, LevelAt)) -> std::collections::BTreeMap<FormId, FormId> {
        let mut out = std::collections::BTreeMap::new();
        for (&r, p) in &placed.refs {
            if !matches!(&p.sig, b"ACHR" | b"ACRE") {
                continue;
            }
            let (seed, at) = pick(r);
            if let Some(source) = self.template_source_id_at_with(p.base, seed, at, |d| d.template_inventory, &|_| None) {
                if source != p.base {
                    out.insert(r, source);
                }
            }
        }
        out
    }

    /// Every actor base `id` can stand for or take the group from, whatever the picks:
    /// the ends of the template chain through every entry of every list on the way (for
    /// surveys: whether the pick matters).
    pub fn template_sources_any_pick(&self, id: FormId, from_template: fn(&ActorDef) -> bool) -> Vec<FormId> {
        let mut out = Vec::new();
        self.sources_into(id, from_template, 0, &mut std::collections::HashSet::new(), &mut out);
        out.sort();
        out.dedup();
        out
    }

    /// Every actor base `id` can reach along its template chain while the group's flag
    /// (`from_template`) is set, through every entry of every list on the way, whatever
    /// the picks: the ends ([`GameData::template_sources_any_pick`]) and also the actors
    /// on the way, each of which is kept when its template's list yields no entry at the
    /// reference's level ([`GameData::template_source_at_with`]). For indexes that must
    /// not miss a group the runtime can resolve to (scripts, `GameData::build`).
    pub fn template_chain_any_pick(&self, id: FormId, from_template: fn(&ActorDef) -> bool) -> Vec<FormId> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut todo = vec![(id, 0usize)];
        while let Some((id, depth)) = todo.pop() {
            if depth > 2 * MAX_DEPTH || !seen.insert(id) {
                continue;
            }
            if let Some(def) = self.actors.get(&id) {
                out.push(id);
                if let Some(t) = def.template.filter(|_| from_template(def)) {
                    todo.push((t, depth + 1));
                }
            } else if let Some(list) = self.leveled_actors.get(&id) {
                todo.extend(list.entries.iter().map(|&(_, e)| (e, depth + 1)));
            }
        }
        out.sort();
        out
    }

    /// Each id is followed once (`seen`): a list naming itself, or lists naming each
    /// other many times over (a broken mod), would otherwise be walked exponentially.
    fn sources_into(&self, id: FormId, from_template: fn(&ActorDef) -> bool, depth: usize, seen: &mut std::collections::HashSet<FormId>, out: &mut Vec<FormId>) {
        if depth > 2 * MAX_DEPTH || !seen.insert(id) {
            return;
        }
        if let Some(def) = self.actors.get(&id) {
            match def.template.filter(|t| from_template(def) && (self.actors.contains_key(t) || self.leveled_actors.contains_key(t))) {
                Some(t) => self.sources_into(t, from_template, depth + 1, seen, out),
                None => out.push(id),
            }
        } else if let Some(list) = self.leveled_actors.get(&id) {
            for &(_, e) in &list.entries {
                self.sources_into(e, from_template, depth + 1, seen, out);
            }
        }
    }
}

/// An actor's minor ACBS flags ([`GameData::minor_flags`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MinorFlags {
    pub not_pushable: bool,
    pub no_head_track: bool,
    pub no_head: bool,
    pub no_right_arm: bool,
    pub no_left_arm: bool,
}

impl MinorFlags {
    /// Whether a part at body location `location` (BPTD part type: 1–2 head, 13 brain, 3–4
    /// left arm, 5–6 right arm) is one the actor has not got, so it cannot be cut off.
    pub fn lacks(&self, location: i32) -> bool {
        match location {
            1 | 2 | 13 => self.no_head,
            3 | 4 => self.no_left_arm,
            5 | 6 => self.no_right_arm,
            _ => false,
        }
    }
}

/// [`GameData::base_template_source`] over the actor records alone.
fn npc_template_end(actors: &HashMap<FormId, ActorDef>, base: FormId, from_template: fn(&ActorDef) -> bool) -> FormId {
    let mut id = base;
    for _ in 0..MAX_DEPTH {
        let Some(def) = actors.get(&id) else { return base };
        match def.template.filter(|_| from_template(def)) {
            Some(t) if actors.contains_key(&t) => id = t,
            _ => return id,
        }
    }
    base
}

#[cfg(test)]
mod base_template_tests {
    use super::*;

    const LIST: FormId = FormId(0x900);

    fn npc(template: Option<u32>, packages: bool) -> ActorDef {
        ActorDef { template: template.map(FormId), template_packages: packages, ..ActorDef::default() }
    }

    fn end(actors: &[(u32, ActorDef)], base: u32) -> FormId {
        let map = actors.iter().map(|(id, d)| (FormId(*id), d.clone())).collect();
        npc_template_end(&map, FormId(base), |d| d.template_packages)
    }

    #[test]
    fn the_chain_runs_while_the_flag_is_set_and_stops_at_a_clear_flag() {
        let a = [(1, npc(Some(2), true)), (2, npc(Some(3), true)), (3, npc(Some(4), false)), (4, npc(None, false))];
        assert_eq!(end(&a, 1), FormId(3));
        assert_eq!(end(&a, 3), FormId(3));
    }

    #[test]
    fn a_list_or_a_missing_template_keeps_the_last_record_reached() {
        let a = [(1, npc(Some(LIST.0), true)), (2, npc(Some(1), true)), (5, npc(Some(6), true)), (7, npc(Some(5), true))];
        assert_eq!(end(&a, 1), FormId(1));
        assert_eq!(end(&a, 2), FormId(1));
        assert_eq!(end(&a, 7), FormId(5));
    }

    #[test]
    fn a_cycle_gives_the_base() {
        let a = [(1, npc(Some(2), true)), (2, npc(Some(1), true))];
        assert_eq!(end(&a, 1), FormId(1));
        assert_eq!(end(&a, 2), FormId(2));
    }
}

#[cfg(test)]
mod minor_flag_tests {
    use super::*;

    #[test]
    fn a_creature_without_a_head_or_arms_lacks_those_parts() {
        let f = MinorFlags { no_head: true, no_left_arm: true, ..MinorFlags::default() };
        assert!(f.lacks(1) && f.lacks(2) && f.lacks(13));
        assert!(f.lacks(3) && f.lacks(4));
        assert!(!f.lacks(5) && !f.lacks(0) && !f.lacks(7));
        assert!(!MinorFlags::default().lacks(1));
    }
}

#[cfg(test)]
mod runtime_overlay_template_tests {
    use super::*;
    use crate::game::{Game, GameConfig};
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Entry, Item, ItemKind};
    use fnv_sim::refs::PlacedRef;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    const CELL: FormId = FormId(0x9001);
    const REF: FormId = FormId(0x9002);
    const AUTHORED_NPC: FormId = FormId(0x9010);
    const STATIC_TARGET: FormId = FormId(0x9011);
    const LEVEL_LIST: FormId = FormId(0x9020);
    const RUNTIME_NPC: FormId = FormId(0xFF00_0001);
    const RUNTIME_ITEM: FormId = FormId(0xFF00_0002);
    const STATIC_ITEM: FormId = FormId(0x9030);
    const MISSING_ID: FormId = FormId(0x9999);

    fn placed(id: FormId, sig: &[u8; 4], base: FormId, cell: FormId) -> PlacedRef {
        PlacedRef {
            id,
            sig: *sig,
            edid: None,
            base,
            cell: Some(cell),
            stored_in: Some(cell),
            plugin: 0,
            flags: 0,
            in_persistent_group: false,
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: None,
            count: None,
            ammo: None,
            health: None,
            owner: None,
            lock: None,
            teleport: None,
            enable_parent: None,
            linked: None,
            patrol_idle: None,
            patrol_topic: None,
            merchant_container: None,
            marker_reputation: None,
            open_by_default: false,
            primitive: None,
            activate_parents: vec![],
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

    fn base_item(id: FormId) -> BaseForm {
        BaseForm {
            id,
            sig: *b"MISC",
            edid: None,
            name: None,
            script: None,
            prompt: None,
            voice_filter: false,
            data: BaseData::Item(Item::minimal(ItemKind::Misc, Some(1), Some(1.0))),
        }
    }

    fn base_actor(id: FormId, entries: Vec<Entry>) -> BaseForm {
        BaseForm {
            id,
            sig: *b"NPC_",
            edid: None,
            name: None,
            script: None,
            prompt: None,
            voice_filter: false,
            data: BaseData::Actor(ActorBase { entries, attributes: None }),
        }
    }

    fn empty_env() -> (GameData, FormStore, RefTable) {
        let lo = LoadOrder::new(&[]).unwrap();
        let schema = Schema::default();
        let mut forms = FormStore::build(&lo, &schema);
        let mut refs = RefTable::build(&lo, &schema);
        let mut data = GameData::build(&lo, &schema, FunctionTable::default(), &serde_json::json!({}), &refs);
        forms.bases.insert(STATIC_ITEM, base_item(STATIC_ITEM));
        forms.bases.insert(
            AUTHORED_NPC,
            base_actor(AUTHORED_NPC, Vec::new()),
        );
        forms.bases.insert(
            STATIC_TARGET,
            base_actor(STATIC_TARGET, vec![Entry::new(STATIC_ITEM, 2)]),
        );
        refs.refs.insert(REF, placed(REF, b"ACHR", AUTHORED_NPC, CELL));
        refs.by_cell.insert(CELL, vec![REF]);
        data.actors.insert(
            AUTHORED_NPC,
            ActorDef {
                sig: *b"NPC_",
                template: Some(LEVEL_LIST),
                template_inventory: true,
                ..Default::default()
            },
        );
        data.actors.insert(STATIC_TARGET, ActorDef { sig: *b"NPC_", ..Default::default() });
        data.leveled_actors.insert(LEVEL_LIST, LeveledActorDef::default());
        (data, forms, refs)
    }

    #[test]
    fn runtime_overlay_npc_as_sole_tplt_winner_resolves_inherited_inventory_without_panic() {
        let (data, forms, refs) = empty_env();
        data.upsert_runtime_form_meta(
            RUNTIME_NPC,
            *b"NPC_",
            Some("RuntimeWinner".to_string()),
            Some("Runtime Winner".to_string()),
            Some(ActorDef { sig: *b"NPC_", ..Default::default() }),
        );
        data.add_runtime_leveled_actor(LEVEL_LIST, 1, RUNTIME_NPC, 1, 1);
        forms.upsert_runtime_base(base_item(RUNTIME_ITEM));
        forms.upsert_runtime_base(base_actor(
            RUNTIME_NPC,
            vec![Entry::new(RUNTIME_ITEM, 3)],
        ));

        let at = LevelAt::plain(1);
        assert_eq!(
            data.template_source_id_at_with(AUTHORED_NPC, REF, at, |d| d.template_inventory, &|_| None),
            Some(RUNTIME_NPC)
        );
        // `template_source_at_with` cannot borrow into the overlay RwLock, so it falls back
        // safely without panicking on `self.actors[&t]`.
        assert_eq!(
            data.template_source_at_with(AUTHORED_NPC, REF, at, |d| d.template_inventory, &|_| None)
                .map(|(id, _)| id),
            Some(AUTHORED_NPC)
        );
        assert_eq!(data.inventory_sources(&refs).get(&REF).copied(), Some(RUNTIME_NPC));

        let mut game = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        game.fix_cell_levels(CELL);
        assert_eq!(game.world.item_count(REF, RUNTIME_ITEM).unwrap(), 3);
    }

    #[test]
    fn static_npc_template_control_works_identically() {
        let (mut data, forms, refs) = empty_env();
        data.leveled_actors.insert(
            LEVEL_LIST,
            LeveledActorDef {
                entries: vec![(1, STATIC_TARGET)],
                counts: vec![1],
                ..Default::default()
            },
        );
        let at = LevelAt::plain(1);
        assert_eq!(
            data.template_source_at_with(AUTHORED_NPC, REF, at, |d| d.template_inventory, &|_| None)
                .map(|(id, _)| id),
            Some(STATIC_TARGET)
        );
        assert_eq!(
            data.template_source_id_at_with(AUTHORED_NPC, REF, at, |d| d.template_inventory, &|_| None),
            Some(STATIC_TARGET)
        );
        let mut game = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        game.fix_cell_levels(CELL);
        assert_eq!(game.world.item_count(REF, STATIC_ITEM).unwrap(), 2);
    }

    #[test]
    fn ineligible_runtime_overlay_entry_falls_back_to_eligible_static_or_self() {
        let (mut data, _, _) = empty_env();
        data.upsert_runtime_form_meta(
            RUNTIME_NPC,
            *b"NPC_",
            None,
            None,
            Some(ActorDef { sig: *b"NPC_", ..Default::default() }),
        );
        data.add_runtime_leveled_actor(LEVEL_LIST, 1, RUNTIME_NPC, 10, 1);

        // No eligible entry at level 1 -> keeps AUTHORED_NPC.
        let at_low = LevelAt::plain(1);
        assert_eq!(
            data.template_source_id_at_with(AUTHORED_NPC, REF, at_low, |d| d.template_inventory, &|_| None),
            Some(AUTHORED_NPC)
        );

        // Add eligible static entry at level 1 -> falls back to STATIC_TARGET at level 1.
        data.leveled_actors.insert(
            LEVEL_LIST,
            LeveledActorDef {
                entries: vec![(1, STATIC_TARGET)],
                counts: vec![1],
                ..Default::default()
            },
        );
        assert_eq!(
            data.template_source_id_at_with(AUTHORED_NPC, REF, at_low, |d| d.template_inventory, &|_| None),
            Some(STATIC_TARGET)
        );
        assert_eq!(
            data.template_source_at_with(AUTHORED_NPC, REF, at_low, |d| d.template_inventory, &|_| None)
                .map(|(id, _)| id),
            Some(STATIC_TARGET)
        );
        // At level 10, the higher-level runtime-only entry wins.
        let at_high = LevelAt::plain(10);
        assert_eq!(
            data.template_source_id_at_with(AUTHORED_NPC, REF, at_high, |d| d.template_inventory, &|_| None),
            Some(RUNTIME_NPC)
        );
    }

    #[test]
    fn missing_template_target_and_own_flags_runtime_actor_do_not_panic() {
        let (mut data, _, _) = empty_env();
        data.actors.insert(
            AUTHORED_NPC,
            ActorDef {
                sig: *b"NPC_",
                template: Some(MISSING_ID),
                template_inventory: true,
                template_base: true,
                ..Default::default()
            },
        );
        let at = LevelAt::plain(1);
        assert_eq!(
            data.template_source_at_with(AUTHORED_NPC, REF, at, |d| d.template_inventory, &|_| None)
                .map(|(id, _)| id),
            Some(AUTHORED_NPC)
        );
        assert_eq!(
            data.template_source_id_at_with(AUTHORED_NPC, REF, at, |d| d.template_inventory, &|_| None),
            Some(AUTHORED_NPC)
        );
        assert_eq!(
            data.own_flags_source_at_with(AUTHORED_NPC, REF, at, &|_| None).map(|(id, _)| id),
            Some(AUTHORED_NPC)
        );
        assert_eq!(
            data.template_source_id_at_with(MISSING_ID, REF, at, |d| d.template_inventory, &|_| None),
            None
        );

        // Runtime-only actor directly named as TPLT or via LVLC in own_flags_source_at_with
        // must not panic on `self.actors[&t]`.
        data.upsert_runtime_form_meta(
            RUNTIME_NPC,
            *b"CREA",
            None,
            None,
            Some(ActorDef { sig: *b"CREA", is_ghost: true, ..Default::default() }),
        );
        data.actors.insert(
            AUTHORED_NPC,
            ActorDef {
                sig: *b"CREA",
                template: Some(RUNTIME_NPC),
                template_base: true,
                ..Default::default()
            },
        );
        assert_eq!(
            data.own_flags_source_at_with(AUTHORED_NPC, REF, at, &|_| None).map(|(id, _)| id),
            Some(AUTHORED_NPC)
        );

        data.actors.insert(
            AUTHORED_NPC,
            ActorDef {
                sig: *b"CREA",
                template: Some(LEVEL_LIST),
                template_base: true,
                ..Default::default()
            },
        );
        data.add_runtime_leveled_actor(LEVEL_LIST, 1, RUNTIME_NPC, 1, 1);
        assert_eq!(
            data.own_flags_source_at_with(AUTHORED_NPC, REF, at, &|_| None).map(|(id, _)| id),
            Some(AUTHORED_NPC)
        );
    }
}

