//! An actor's authored abilities and the enchantments of what it wears, as active
//! effects (docs/spec-notes/aid-items.md §13).
//!
//! - Authored abilities ([`Game::give_abilities`]): the actor effects of type Ability in
//!   the SPLO list of the actor's record (or of the template that supplies its "Actor
//!   Effect List") and of its race join the actor's spell list once, the first time
//!   the actor is processed (loaded, or asked about by a script), so RemoveSpell takes
//!   them away and they are saved with it. A race change (the character creator) swaps
//!   the race's abilities. The abilities in the list are active while the actor is
//!   loaded ([`Game::sync_abilities`]).
//! - Perks' abilities ([`Game::sync_perk_abilities`], `crate::perks`): the Ability
//!   effects of the player's perks and traits join the player's list while the perk is
//!   held, and leave it with the perk; a teammate's teammate perks give theirs to the
//!   teammate while it is one ([`Game::held_perks`]).
//! - The engine's own ability ([`ENGINE_ABILITIES`]): `HeadCrippleEffect` joins the list
//!   of every actor but the player with its authored ones (docs/spec-notes/crippled-limbs.md
//!   §2).
//! - Worn enchantments ([`Game::sync_worn`]): the object effect (ENCH of type Apparel)
//!   of each equipped armour piece is active on the loaded wearer while it is equipped,
//!   and ends when it is unequipped or leaves the inventory.
//! - Effects of abilities and worn enchantments whose conditions fail stay listed but
//!   inactive (no value change, no script) and their conditions are checked again
//!   every second ([`Game::recheck_conditions`]). So are those of a spell's effects that
//!   last (a duration above 0), whether their conditions passed when it was cast or not;
//!   an instant one that fails is dropped: the masters' `PlayerConcussed`, which
//!   `GenericScript` casts on the player while the head is whole and keeps on for ten
//!   years, takes Perception only while the head is crippled [hypothesis: as the
//!   abilities'; docs/spec-notes/crippled-limbs.md §2].

use crate::game::Game;

/// The keys of the session's cached actor-effect lists (`OtherState::jip8.actor_effects`,
/// `OtherState::generic` code 6), by the source each resolves to: a plugin form's key
/// under itself and its template chain's end; clone keys apart, resolved on each use
/// ([`Game::note_splo_key`]). Not saved, as the lists are not.
#[derive(Debug, Default)]
pub struct SploKeys {
    pub(crate) by_source: std::collections::HashMap<FormId, Vec<FormId>>,
    pub(crate) clones: Vec<FormId>,
}
use fnv_sim::form::{FormId, FormMap};
use std::collections::BTreeSet;

type ActiveAbilitiesMap = FormMap<Vec<FormId>>;
type ActiveWornMap = FormMap<Vec<(FormId, FormId)>>;
type IndexedEffects<'a> = (&'a ActiveAbilitiesMap, &'a ActiveWornMap);

/// Incremental cache for [`Game::effects_actors`]: authored placements in loaded cells,
/// created and relocated actors bucketed by their current cell, and actors with dispelled
/// abilities. Kept in sync with `World::take_touched_refs` and
/// [`Game::note_dispelled_ability`] [design].
pub(crate) struct PlacedEffectActors<'a> {
    placed: &'a fnv_sim::RefTable,
    world_id: u64,
    cells: BTreeSet<FormId>,
    actors: BTreeSet<FormId>,
    actor_cells: ActorCellBuckets,
    dispelled_actors: BTreeSet<FormId>,
}

impl PlacedEffectActors<'_> {
    fn update_actor_cells(&mut self, world: &mut fnv_sim::World<'_>) {
        for actor in world.take_touched_refs() {
            self.actor_cells.set(actor, world.peek(actor).and_then(|state| actor_bucket_cell(world, actor, state)));
        }
    }

    fn bucket_actors_in<'a>(&'a self, cells: &'a BTreeSet<FormId>) -> impl Iterator<Item = FormId> + 'a {
        cells.iter().filter_map(|cell| self.actor_cells.by_cell.get(cell)).flatten().copied()
    }
}

fn actor_bucket_cell(world: &fnv_sim::World<'_>, actor: FormId, state: &fnv_sim::world::RefState) -> Option<FormId> {
    let cell = state.cell.filter(|_| !state.deleted())?;
    let indexed = if actor >= FormId::FIRST_DYNAMIC {
        crate::ai::is_actor_base(world.forms, state.base)
    } else {
        world.placed.get(actor).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE") && p.cell != Some(cell))
    };
    indexed.then_some(cell)
}

#[derive(Default)]
struct ActorCellBuckets {
    cell_of: FormMap<FormId>,
    by_cell: FormMap<BTreeSet<FormId>>,
}

impl ActorCellBuckets {
    fn set(&mut self, actor: FormId, cell: Option<FormId>) {
        if self.cell_of.get(&actor).copied() == cell {
            return;
        }
        if let Some(previous) = self.cell_of.remove(&actor) {
            if let Some(actors) = self.by_cell.get_mut(&previous) {
                actors.remove(&actor);
                if actors.is_empty() {
                    self.by_cell.remove(&previous);
                }
            }
        }
        if let Some(cell) = cell {
            self.cell_of.insert(actor, cell);
            self.by_cell.entry(cell).or_default().insert(actor);
        }
    }
}

/// SPEL SPIT type "Ability" [documented: schema `combat.json` SPIT].
pub const SPELL_ABILITY: i64 = 4;
/// ENCH ENIT type "Weapon" [documented: schema `combat.json`; observed: all 59 WEAP EITM of
/// FalloutNV.esm name one of this type].
pub const ENCHANTMENT_WEAPON: u32 = 2;
/// ENCH ENIT type "Apparel" [documented: schema `combat.json`; observed: all 186 ARMO EITM of
/// FalloutNV.esm name one of this type, all 59 WEAP EITM one of type 2 Weapon].
pub const ENCHANTMENT_APPAREL: u32 = 3;
/// Seconds between checks of an ability's or a worn enchantment's conditions
/// [hypothesis: no source gives the interval].
pub const CONDITION_INTERVAL: f64 = 1.0;

/// Abilities no record lists that every actor but the player has: "Head Crippled",
/// Perception −4 while its Perception Condition is at 0 or below [observed: FalloutNV.esm
/// SPEL `HeadCrippleEffect` 0x00067572, type Ability, effect Reduced Perception 4 with
/// the condition GetActorValue PerceptionCondition <= 0; no RACE or NPC_ lists it;
/// hypothesis: the engine gives it to the actors, as the game's help text says the
/// head's crippling affects the player and enemies alike]. Not the player: the
/// masters' `GenericScript` (SCPT 0x00032DF1) casts `PlayerConcussed` on the player
/// whenever the player lacks its Concussion effect, and that spell carries the same
/// Perception −4 under the same condition, so the player's comes from the data
/// [observed] (docs/spec-notes/crippled-limbs.md §2).
pub const ENGINE_ABILITIES: [&str; 1] = ["HeadCrippleEffect"];

impl Game<'_> {
    /// The race whose abilities the actor has: the character creator's choice for the
    /// player, else the record's (template flag "Traits").
    pub fn ability_race(&self, r: FormId) -> Option<FormId> {
        // AgeRace's change included (`crate::appearance`).
        self.actor_race(r)
    }

    /// The abilities among a list of actor effects: type Ability only. An SPLO entry of
    /// type Actor Effect (Ruthless, the Tunnelers' DT spells, SporeCarrierRegen, auras
    /// with an area) is not on the actor [observed 2026-10-30, capture o4_00_probe:
    /// placed copies of a Tunneler, a Hulking Tunneler, a spore carrier and a Hoover Dam
    /// legionary read IsSpellTarget 0 for their Actor Effect spells and their DT, Heal Rate
    /// and Melee Damage at the base value, while the spore carrier's Ability
    /// SporeCarrierPoisonResist read IsSpellTarget 1 and Poison Resistance base 20 + 100;
    /// docs/spec-notes/area-effects.md §3].
    fn abilities_of<'s>(&'s self, spells: &'s [FormId]) -> impl Iterator<Item = FormId> + 's {
        spells.iter().copied().filter(|&s| self.spell_type(s) == Some(SPELL_ABILITY))
    }

    /// Resolve the non-player actor base that supplies `r`'s actor-effect list (`SPLO`,
    /// following the `ACBS` "Actor Effect List" template flag), whether `r` is a placed
    /// reference or an actor base form itself. Returns `None` for the player (unique,
    /// kept per-reference [design]) and non-actor forms (including cloned non-actors).
    pub(crate) fn resolve_spells_source(&self, r: FormId) -> Option<FormId> {
        if r == FormId::PLAYER_REF || r == FormId::PLAYER_BASE {
            return None;
        }
        if let Some(b) = crate::functions::base_of(self, r) {
            let src = if self.data.actors.contains_key(&b) {
                self.data.base_template_source(b, |d| d.template_spells)
            } else {
                self.template_source(b, r, |d| d.template_spells).map_or(b, |(id, _)| id)
            };
            return (src != FormId::PLAYER_BASE && crate::functions::actor::is_actor_base(self, src)).then_some(src);
        }
        crate::functions::actor::is_actor_base(self, r)
            .then(|| self.data.base_template_source(r, |d| d.template_spells))
            .filter(|&src| src != FormId::PLAYER_BASE)
    }

    /// The actor base an `AddSpell` on `r` lands on: a reference's own base form, or `r`
    /// when it is an actor base itself; never the record its "Actor Effect List" template
    /// flag names [documented: `schemas/script/notes.json` `AddSpell`, "the effect lands on
    /// the base object"; hypothesis: the original keeps it with the reference's own base.
    /// The case behind it is the mod Securitrons On Alert, whose script calls `AddSpell` on
    /// Victor (base `Victor`, the flag set, template `VSecuritronMk1TEMPLATE`): landing on
    /// the template gave the spell's face to every Securitron reading its effects from that
    /// template, and the mod is written for only Victor to show it]. A base that is no
    /// actor record of its own (a leveled pick, or a clone not in `data.actors`) keeps
    /// `resolve_spells_source`'s answer, so a clone still uses the template.
    ///
    /// Known gap: with a two-step chain (A takes its list from B, B from C), a spell added
    /// on a B reference is saved on B, and A's actors read only A and C, so they miss it
    /// (before, every addition went to C). Rare in the shipped data.
    /// `None` for the player and for forms that are no actors.
    pub(crate) fn own_spells_base(&self, r: FormId) -> Option<FormId> {
        if r == FormId::PLAYER_REF || r == FormId::PLAYER_BASE {
            return None;
        }
        let own = match crate::functions::base_of(self, r) {
            Some(b) if self.data.actors.contains_key(&b) => b,
            Some(_) => return self.resolve_spells_source(r),
            None => r,
        };
        (own != FormId::PLAYER_BASE && crate::functions::actor::is_actor_base(self, own)).then_some(own)
    }

    /// The saved `AddSpell` additions that reach an actor whose own base is `own` and
    /// whose actor-effect list comes from `src`: those made on its own base, then those
    /// made on the template record itself (which every actor reading it shares).
    pub(crate) fn added_base_spells(&self, own: Option<FormId>, src: Option<FormId>) -> Vec<FormId> {
        let mut out: Vec<FormId> = Vec::new();
        for k in [own, src.filter(|s| Some(*s) != own)].into_iter().flatten() {
            for &s in self.forms.base_spells.get(&k).into_iter().flatten() {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        out
    }

    /// Persist `spell` (`SPEL`) into `FormChanges::base_spells[src]` (deduplicated) and
    /// keep any cached session SPLO lists (`other.jip8.actor_effects`, `other.generic[(6, ..)]`)
    /// resolving to `src` synchronized in the same session.
    ///
    /// The cached lists that resolve to `src` are found through their index
    /// (`OtherState::splo_keys`, [`Game::note_splo_key`]), not by resolving every cached
    /// key's template chain on each call: with 13,431 cached keys that walk cost 2.3 ms a
    /// call, 1.6-2.2 s over the first 45 s of play in a 250-plugin load order whose quest
    /// script gives an ability to every actor in range [observed: Tracy and the script
    /// profiler, AddSpell 950 calls].
    pub(crate) fn record_base_spell(&mut self, src: FormId, spell: FormId) {
        let list = self.forms.base_spells.entry(src).or_default();
        if !list.contains(&spell) {
            list.push(spell);
        }
        let index = &self.other.splo_keys;
        let mut keys: Vec<FormId> = index.by_source.get(&src).cloned().unwrap_or_default();
        keys.extend(index.clones.iter().copied().filter(|&k| k == src || self.data.base_template_source(self.unclone(k), |d| d.template_spells) == src));
        for k in keys {
            if let Some(cached) = self.other.jip8.actor_effects.get_mut(&k) {
                if !cached.contains(&spell) {
                    cached.push(spell);
                }
            }
            if let Some(cached) = self.other.generic.get_mut(&(6, k)) {
                if !cached.contains(&spell) {
                    cached.push(spell);
                }
            }
        }
    }

    /// Index a key just inserted into `other.jip8.actor_effects` or `other.generic` code 6,
    /// for [`Game::record_base_spell`]: under itself and under the source of its "Actor
    /// Effect List" (its template chain's end), which no plugin form changes in a session.
    /// A clone's original can change (a clone deleted and its ID given to a new one), so a
    /// clone key is kept apart and resolved again on each call, as every key was before.
    pub fn note_splo_key(&mut self, k: FormId) {
        if self.clones.contains_key(&k) {
            let clones = &mut self.other.splo_keys.clones;
            if !clones.contains(&k) {
                clones.push(k);
            }
            return;
        }
        let source = self.data.base_template_source(k, |d| d.template_spells);
        for s in [k, source] {
            let keys = self.other.splo_keys.by_source.entry(s).or_default();
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    }

    /// If `spell` is in `FormChanges::base_spells` for `r`'s source (non-player ref),
    /// record it in `RefExtra::removed_spells` so `sync_base_spells` does not re-add it.
    pub(crate) fn note_removed_base_spell(&mut self, r: FormId, spell: FormId) {
        if self.forms.base_spells.is_empty() || r == FormId::PLAYER_REF {
            return;
        }
        if crate::functions::base_of(self, r).is_none() {
            return;
        }
        let from_base = self.added_base_spells(self.own_spells_base(r), self.resolve_spells_source(r)).contains(&spell);
        if from_base {
            let e = self.extra.entry(r).or_default();
            if !e.removed_spells.contains(&spell) {
                e.removed_spells.push(spell);
            }
        }
    }

    /// Effective base actor-effect list (`SPLO`) for `base` (following `template_spells`),
    /// merging authored record `SPLO` entries with saved `AddSpell` base additions
    /// (`FormChanges::base_spells`) without duplicates.
    pub fn base_spell_list(&self, base: FormId) -> Vec<FormId> {
        let src = self.data.base_template_source(base, |d| d.template_spells);
        let mut out = self.data.actors.get(&src).map(|d| d.spells.clone()).unwrap_or_default();
        for s in self.added_base_spells(Some(base), Some(src)) {
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// Propagate any saved `AddSpell` base additions (`FormChanges::base_spells`) onto
    /// placed/created actor reference `r`, skipping spells explicitly removed from `r`
    /// via `RemoveSpell`. Abilities activate via `sync_abilities`; non-ability spells
    /// apply immediately if not already active.
    pub(crate) fn sync_base_spells(&mut self, r: FormId) {
        if self.forms.base_spells.is_empty() || r == FormId::PLAYER_REF {
            return;
        }
        if crate::functions::base_of(self, r).is_none() {
            return;
        }
        let added = self.added_base_spells(self.own_spells_base(r), self.resolve_spells_source(r));
        if added.is_empty() {
            return;
        }
        let missing: Vec<FormId> = {
            let ex = self.extra.get(&r);
            added
                .iter()
                .copied()
                .filter(|s| {
                    !ex.is_some_and(|e| e.spells.contains(s) || e.removed_spells.contains(s))
                })
                .collect()
        };
        if missing.is_empty() {
            return;
        }
        let e = self.extra.entry(r).or_default();
        for &spell in &missing {
            e.spells.push(spell);
        }
        for spell in missing {
            if self.spell_type(spell) != Some(SPELL_ABILITY)
                && !self.effects.iter().any(|ef| ef.target == r && ef.source == spell && ef.permanent && ef.worn.is_none())
            {
                self.apply_magic_item(r, spell, None, true);
            }
        }
    }

    /// The abilities of the actor's record: the SPLO list of the record that supplies
    /// its actor effects (template flag "Actor Effect List") [documented: schema ACBS
    /// template flags; observed: GSVictorRef's base Victor sets the flag and its
    /// template VSecuritronMk1TEMPLATE lists the same three abilities].
    pub fn record_abilities(&self, r: FormId) -> Vec<FormId> {
        self.def_following(r, |d| d.template_spells).map_or_else(Vec::new, |d| self.abilities_of(&d.spells).collect())
    }

    /// The abilities of a race (RACE SPLO).
    pub fn race_abilities(&self, race: Option<FormId>) -> Vec<FormId> {
        race.and_then(|r| self.data.race_spells.get(&r)).map_or_else(Vec::new, |l| self.abilities_of(l).collect())
    }

    /// Whether an actor's abilities and worn enchantments are on it: the player always,
    /// another actor while it is enabled in a loaded cell [observed: capture abilities-1:
    /// GSVictorRef, RexREF and LilyRef out of the loaded area read IsSpellTarget 0 and no
    /// modifier for their abilities, Victor loaded 1 and DT 20; hypothesis for disabled
    /// actors].
    pub fn effects_loaded(&self, r: FormId) -> bool {
        r == FormId::PLAYER_REF || (self.present(r) && self.cell_of(r).is_some_and(|c| self.loaded_cells.contains(&c)))
    }

    /// Put an actor's authored abilities in its spell list the first time it is
    /// processed, and its race's again after a race change. Not for references that are
    /// no actor. The effects follow in [`Game::sync_abilities`].
    pub fn give_abilities(&mut self, r: FormId) {
        let has_override = r != FormId::PLAYER_REF
            && (self.extra.get(&r).is_some_and(|e| e.race.is_some()) || self.itr_race(r).is_some());
        if r != FormId::PLAYER_REF {
            if !has_override
                && self
                    .extra
                    .get(&r)
                    .is_some_and(|e| e.abilities_given && e.ability_race_matches_base)
            {
                self.sync_base_spells(r);
                return;
            }
            if self.def_following(r, |d| d.template_spells).is_none() {
                self.sync_base_spells(r);
                return;
            }
        }
        let race = self.ability_race(r);
        let (given, had_race) = self.extra.get(&r).map_or((false, None), |e| (e.abilities_given, e.ability_race));
        if given && had_race == race {
            if r != FormId::PLAYER_REF && !has_override {
                if let Some(e) = self.extra.get_mut(&r) {
                    e.ability_race_matches_base = true;
                }
            }
            self.sync_base_spells(r);
            return;
        }
        let own = self.record_abilities(r);
        // A new race: the old race's abilities go (unless the record has them too).
        let gone: Vec<FormId> = if given { self.race_abilities(had_race).into_iter().filter(|s| !own.contains(s)).collect() } else { Vec::new() };
        let mut add = if given { Vec::new() } else { own };
        add.extend(self.race_abilities(race));
        if !given && r != FormId::PLAYER_REF {
            add.extend(ENGINE_ABILITIES.iter().filter_map(|e| self.data.by_edid(e)).filter(|s| self.data.spell_types.get(s) == Some(&SPELL_ABILITY)));
        }
        let e = self.extra.entry(r).or_default();
        e.abilities_given = true;
        e.ability_race = race;
        e.ability_race_matches_base = r != FormId::PLAYER_REF && !has_override;
        e.spells.retain(|s| !gone.contains(s));
        for spell in add {
            if !e.spells.contains(&spell) {
                e.spells.push(spell);
            }
        }
        for spell in gone {
            self.dispel(r, None, |e| e.source == spell && e.worn.is_none());
        }
        self.sync_base_spells(r);
    }

    /// The abilities [`Game::give_abilities`] gave `r` from its record and race (its
    /// leveled pick's, when it stands for one); none before they are given, and none for
    /// the player.
    pub(crate) fn given_pick_abilities(&self, r: FormId) -> Vec<FormId> {
        let Some(e) = self.extra.get(&r).filter(|e| e.abilities_given && r != FormId::PLAYER_REF) else { return Vec::new() };
        let mut out = self.record_abilities(r);
        out.extend(self.race_abilities(e.ability_race));
        out
    }

    /// ResurrectActor rolled `r`'s leveled pick again (`crate::resurrect`, #7044): `old`
    /// ([`Game::given_pick_abilities`] before the roll) that the new pick's record and race
    /// do not give leave its spell list and their effects end; the new pick's that the old
    /// one did not give join it (their effects follow in [`Game::sync_abilities`]). An
    /// ability both picks give stays as it was, removed or dispelled. The spell list keeps
    /// no mark of where an entry came from, so a script's AddSpell of an ability the old
    /// pick also gave goes with it, as with a race change in [`Game::give_abilities`];
    /// any other spell a script added stays.
    pub(crate) fn regive_pick_abilities(&mut self, r: FormId, old: &[FormId]) {
        if r == FormId::PLAYER_REF || !self.extra.get(&r).is_some_and(|e| e.abilities_given) {
            return;
        }
        let race = self.ability_race(r);
        let mut new = self.record_abilities(r);
        new.extend(self.race_abilities(race));
        let gone: Vec<FormId> = old.iter().copied().filter(|s| !new.contains(s)).collect();
        let added: Vec<FormId> = new.into_iter().filter(|s| !old.contains(s)).collect();
        let e = self.extra.entry(r).or_default();
        e.ability_race = race;
        if gone.is_empty() && added.is_empty() {
            return;
        }
        e.spells.retain(|s| !gone.contains(s));
        e.dispelled.retain(|s| !gone.contains(s));
        for &spell in &added {
            if !e.spells.contains(&spell) {
                e.spells.push(spell);
            }
        }
        let names = |l: &[FormId]| l.iter().map(|&s| self.data.name(s)).collect::<Vec<_>>().join(", ");
        tracing::info!("resurrect: {r}: its new pick's abilities [{}] replace the old pick's [{}]", names(added.as_slice()), names(gone.as_slice()));
        for spell in gone {
            self.dispel(r, None, |e| e.source == spell && e.worn.is_none());
        }
    }

    /// ResurrectActor 0 (`crate::resurrect`, #7395): the spells scripts added leave
    /// `r`'s spell list and their effects end; what its record and race give it (and the
    /// engine's own abilities) stays. A spell a script added to its base
    /// (`FormChanges::base_spells`) is marked removed so it is not given back
    /// [hypothesis: reported in #7395 from capture t4b_07, not committed:
    /// JasonBrightGlowSpell added with AddSpell to a spawned GSSettlerAAM, IsSpellTarget 1
    /// to 0 after ResurrectActor 0; the same for addictions and other spell types, the
    /// capture tried an ability only].
    pub(crate) fn drop_added_spells(&mut self, r: FormId) {
        if r == FormId::PLAYER_REF {
            return;
        }
        let mut keep = self.record_abilities(r);
        keep.extend(self.race_abilities(self.ability_race(r)));
        keep.extend(ENGINE_ABILITIES.iter().filter_map(|e| self.data.by_edid(e)));
        let gone: Vec<FormId> = self.extra.get(&r).map_or_else(Vec::new, |e| e.spells.iter().copied().filter(|s| !keep.contains(s)).collect());
        // Added to its base and not yet given to it: it must not come later either.
        let from_base: Vec<FormId> = self.resolve_spells_source(r).and_then(|src| self.forms.base_spells.get(&src)).map_or_else(Vec::new, |l| l.iter().copied().filter(|s| !keep.contains(s)).collect());
        if gone.is_empty() && from_base.is_empty() {
            return;
        }
        if let Some(e) = self.extra.get_mut(&r) {
            e.spells.retain(|s| !gone.contains(s));
            e.dispelled.retain(|s| !gone.contains(s));
        }
        for &spell in gone.iter().chain(&from_base) {
            self.note_removed_base_spell(r, spell);
        }
        let names = gone.iter().map(|&s| self.data.name(s)).collect::<Vec<_>>().join(", ");
        tracing::info!("resurrect: {r}: the spells scripts added go: [{names}]");
        for spell in gone {
            self.dispel(r, None, |e| e.source == spell && e.worn.is_none());
        }
    }

    /// What `r`'s active abilities add to actor value `code`, together.
    pub fn ability_value(&self, r: FormId, code: u16) -> f64 {
        self.effects.iter().filter(|e| e.target == r && !e.inactive && self.is_ability_effect(e)).filter_map(|e| e.change.as_ref()).filter(|c| c.code == code).map(|c| c.amount).sum()
    }

    /// Whether an effect is an ability's (an effect of a listed spell of type Ability).
    pub fn is_ability_effect(&self, e: &crate::game::ActiveEffect) -> bool {
        e.permanent && e.worn.is_none() && self.spell_type(e.source) == Some(SPELL_ABILITY)
    }

    /// The abilities in an actor's spell list are active while it is loaded: each one
    /// without its effects starts (unless a Dispel took it off while loaded), and they
    /// all end when the actor is not loaded [observed: abilities-1; hypothesis: an
    /// ability added with AddSpell to an actor out of the loaded area waits for it the
    /// same way, and a dispelled one comes back when the actor is loaded again].
    pub fn sync_abilities(&mut self, r: FormId) {
        if !self.effects_loaded(r) {
            let mut ids: Vec<u32> = Vec::new();
            for e in &self.effects {
                if e.target == r && self.is_ability_effect(e) {
                    ids.push(e.id);
                }
            }
            if !ids.is_empty() {
                self.dispel(r, None, |e| ids.contains(&e.id));
            }
            if let Some(x) = self.extra.get_mut(&r) {
                x.dispelled.clear();
            }
            return;
        }
        let Some(x) = self.extra.get(&r) else { return };
        // The sources of `r`'s permanent effects that are not a worn item's, read in one
        // walk of every active effect (and only when `r` lists an ability), not one walk
        // per ability in its spell list. IsSpellTarget and IsSpellTargetAlt sync their
        // subject first, and cost 11 and 16 µs a call [observed: 2026-12-12, the script
        // profiler on a 244-plugin load order, 4.3 and 2.7 calls a frame]; these walks,
        // one per ability (many on the player, perks and traits included), are most of
        // it [hypothesis: read from the code, not timed apart].
        let effects = &self.effects;
        let mut have: Option<Vec<FormId>> = None;
        let mut missing: Vec<FormId> = Vec::new();
        for &s in &x.spells {
            if self.spell_type(s) == Some(SPELL_ABILITY) && !x.dispelled.contains(&s) {
                let have = have.get_or_insert_with(|| effects.iter().filter(|e| e.target == r && e.permanent && e.worn.is_none()).map(|e| e.source).collect());
                if !have.contains(&s) {
                    missing.push(s);
                }
            }
        }
        for spell in missing {
            self.apply_magic_item(r, spell, None, true);
        }
    }

    /// Record that `r` has at least one dispelled ability in `RefExtra::dispelled` so the
    /// incremental [`Game::effects_actors`] cache tracks it until unloaded.
    pub(crate) fn note_dispelled_ability(&mut self, r: FormId) {
        if let Some(cache) = self.placed_effect_actors.as_mut() {
            cache.dispelled_actors.insert(r);
        }
    }

    /// Session `SetObjectEffect` override for `form` (or its already-uncloned `orig`),
    /// avoiding heap allocation when `field_overrides` is empty and skipping a duplicate
    /// lookup when `form` is not a clone.
    fn object_effect_override_with_orig(&self, form: FormId, orig: FormId) -> Option<Option<FormId>> {
        if self.field_overrides.is_empty() {
            return None;
        }
        let val = self.field_overrides.get(&(form, "EITM/".to_string())).or_else(|| {
            (orig != form).then(|| self.field_overrides.get(&(orig, "EITM/".to_string()))).flatten()
        })?;
        match val {
            fnv_script::vm::XVal::Ref(0) => Some(None),
            fnv_script::vm::XVal::Ref(id) => Some(Some(FormId(*id))),
            _ => None,
        }
    }

    /// Session `SetObjectEffect` override for `form` (or its `TempCloneForm` original):
    /// `None` when untouched this session, `Some(None)` when explicitly cleared to 0,
    /// `Some(Some(ench))` when overridden to an enchantment FormID.
    pub fn object_effect_override(&self, form: FormId) -> Option<Option<FormId>> {
        self.object_effect_override_with_orig(form, self.unclone(form))
    }

    /// Effective object effect (`EITM`) of a form (`ARMO`, `WEAP`, `EXPL`, …), preferring
    /// a live `SetObjectEffect` session override on the form or its `TempCloneForm`
    /// original before falling back to authored record data. Returns `None` when cleared
    /// to 0 by `SetObjectEffect`.
    pub fn object_effect(&self, form: FormId) -> Option<FormId> {
        let orig = self.unclone(form);
        if let Some(override_effect) = self.object_effect_override_with_orig(form, orig) {
            return override_effect;
        }
        if let Some(&ench) = self.data.armor_enchantments.get(&orig) {
            return Some(ench);
        }
        // `GameData::build` indexes every authored `ARMO` `EITM` into `armor_enchantments`,
        // so a miss on an `ARMO` needs no `record_field` lookup.
        if self.data.sig(orig) == Some(*b"ARMO") {
            return None;
        }
        match self.data.record_field(orig, "EITM", "") {
            Some(serde_json::Value::String(s)) if s.starts_with("0x") => {
                u32::from_str_radix(&s[2..], 16).ok().filter(|&id| id != 0).map(FormId)
            }
            _ => None,
        }
    }

    /// Snapshot `source`'s effective object effect (`EITM`) onto its `TempCloneForm`
    /// `clone` so pre-clone overrides carry over while post-clone edits on `source` stay
    /// isolated from `clone` (including clone-of-clone chains) [design].
    pub fn snapshot_object_effect(&mut self, source: FormId, clone: FormId) {
        let orig = self.unclone(source);
        if !matches!(self.data.sig(orig).as_ref(), Some(b"ARMO" | b"WEAP" | b"EXPL")) {
            return;
        }
        let eff = self.object_effect(source);
        self.field_overrides.insert((clone, "EITM/".into()), fnv_script::vm::XVal::Ref(eff.map_or(0, |e| e.0)));
    }

    /// Apply a `SetObjectEffect` override for an `ARMO`, `WEAP`, or `EXPL` form (including
    /// `TempCloneForm` clones) [documented: GECK wiki SetObjectEffect]. Refuses unsupported
    /// base types or mismatched enchantment kinds without mutating state. For `ARMO`, clears
    /// stale worn-dispel state on change and resyncs loaded actors' worn enchantments.
    pub fn set_object_effect(&mut self, form: FormId, effect: Option<FormId>) -> bool {
        let orig = self.unclone(form);
        let want = match self.data.sig(orig).as_ref() {
            Some(b"ARMO") => ENCHANTMENT_APPAREL,
            Some(b"WEAP" | b"EXPL") => ENCHANTMENT_WEAPON,
            _ => return false,
        };
        if !effect.is_none_or(|e| self.data.enchantment_types.get(&e) == Some(&want)) {
            return false;
        }
        let previous = self.object_effect(form);
        self.field_overrides.insert((form, "EITM/".into()), fnv_script::vm::XVal::Ref(effect.map_or(0, |e| e.0)));
        if self.data.sig(orig) == Some(*b"ARMO") && previous != effect {
            let clones: Vec<FormId> = self.extra.values().flat_map(|x| x.worn_dispelled.iter().copied()).collect();
            let key = "EITM/".to_string();
            let matching: std::collections::HashSet<FormId> = clones
                .into_iter()
                .filter(|&item| item == form || (self.unclone(item) == form && !self.field_overrides.contains_key(&(item, key.clone()))))
                .collect();
            if !matching.is_empty() {
                for x in self.extra.values_mut() {
                    x.worn_dispelled.retain(|item| !matching.contains(item));
                }
            }
            self.sync_loaded_actor_effects();
        }
        true
    }

    /// The enchanted armour an actor wears: (item, its Apparel enchantment). Reads the
    /// inventory as it is; one not yet made (an actor never loaded) wears nothing.
    pub fn worn_enchantments(&self, r: FormId) -> Vec<(FormId, FormId)> {
        let Some(inv) = self.world.peek(r).and_then(|s| s.inventory.as_ref()) else { return Vec::new() };
        let mut out: Vec<(FormId, FormId)> = Vec::new();
        for item in inv.equipped() {
            let orig = self.unclone(item);
            if self.data.sig(orig) != Some(*b"ARMO") {
                continue;
            }
            let ench = match self.object_effect_override_with_orig(item, orig) {
                Some(override_effect) => override_effect,
                None => self.data.armor_enchantments.get(&orig).copied(),
            };
            if let Some(ench) = ench.filter(|e| self.data.enchantment_types.get(e) == Some(&ENCHANTMENT_APPAREL) && self.data.effect_items.contains_key(e)) {
                out.push((item, ench));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The worn enchantments' effects follow what the actor has equipped: an item's
    /// enchantment starts when it is worn and ends (its finish blocks run) when it is
    /// not [documented: GECK wiki ActorValue, armour's object effects alter stats "until
    /// you take the armor off"; hypothesis: they begin at once].
    ///
    /// An enchantment a Dispel took off stays off while that item stays equipped
    /// [observed: abilities-1, the gambler hat's enchantment dispelled while worn was
    /// gone until the hat was equipped again]; on an actor not loaded none is active
    /// [hypothesis: as abilities].
    pub fn sync_worn(&mut self, r: FormId) {
        let worn = self.worn_enchantments(r);
        let has_dispelled = if let Some(x) = self.extra.get_mut(&r) {
            if !x.worn_dispelled.is_empty() {
                x.worn_dispelled.retain(|i| worn.iter().any(|w| w.0 == *i));
            }
            !x.worn_dispelled.is_empty()
        } else {
            false
        };
        // `r`'s worn items' effects, read once: whether there are any decides the early
        // way out, and the list is what is compared below (was two walks of every active
        // effect; `Game::sync_abilities` has the IsSpellTarget cost, observed 2026-12-12).
        let mut have: Vec<(FormId, FormId)> = self.effects.iter().filter(|e| e.target == r).filter_map(|e| Some((e.worn?, e.source))).collect();
        if worn.is_empty() && have.is_empty() {
            return;
        }
        let loaded = self.effects_loaded(r);
        let wanted: Vec<(FormId, FormId)> = if !loaded {
            Vec::new()
        } else if !has_dispelled {
            worn
        } else {
            let off = self.extra.get(&r).map(|x| x.worn_dispelled.as_slice()).unwrap_or(&[]);
            worn.into_iter().filter(|w| !off.contains(&w.0)).collect()
        };
        have.sort();
        have.dedup();
        for &(item, ench) in &have {
            if !wanted.contains(&(item, ench)) {
                self.dispel(r, None, |e| e.worn == Some(item) && e.source == ench);
            }
        }
        for &(item, ench) in &wanted {
            if !have.contains(&(item, ench)) {
                let mods = crate::aid::Mods { worn: Some(item), ..crate::aid::Mods::default() };
                self.apply_magic_item_with(r, ench, Some(r), true, &mods);
            }
        }
    }

    /// An actor's abilities and worn enchantments brought up to date: before a script
    /// asks about its effects or values, and every frame for the loaded actors. Inside
    /// the effects' own start (a value read while a modifier is put in place) it does
    /// nothing.
    pub fn sync_actor_effects(&mut self, r: FormId) {
        if self.syncing_effects {
            return;
        }
        self.syncing_effects = true;
        self.give_abilities(r);
        if self.wants_perk_sync(r) {
            self.sync_perk_abilities_of(r);
        }
        if r == FormId::PLAYER_REF {
            self.sync_perk_weights();
        }
        self.sync_abilities(r);
        self.sync_worn(r);
        self.syncing_effects = false;
    }

    /// Every frame: the player, the actors in the loaded cells and those that still have
    /// abilities' or worn enchantments' effects (to end them when they leave).
    pub(crate) fn sync_loaded_actor_effects(&mut self) {
        if self.syncing_effects {
            return;
        }
        // Single-pass index of active permanent ability sources and worn enchantments per
        // actor so steady-state frames avoid O(actors * spells * effects) scans and
        // per-actor Vec allocations [design].
        let mut active_abilities: ActiveAbilitiesMap = FormMap::default();
        let mut active_worn: ActiveWornMap = FormMap::default();
        for e in &self.effects {
            if let Some(item) = e.worn {
                let list = active_worn.entry(e.target).or_default();
                let pair = (item, e.source);
                if !list.contains(&pair) {
                    list.push(pair);
                }
            } else if e.permanent && self.spell_type(e.source) == Some(SPELL_ABILITY) {
                let list = active_abilities.entry(e.target).or_default();
                if !list.contains(&e.source) {
                    list.push(e.source);
                }
            }
        }
        let actors = self.effects_actors_with_indexed(&active_abilities, &active_worn);
        self.syncing_effects = true;
        for a in actors {
            self.give_abilities(a);
            if self.wants_perk_sync(a) {
                self.sync_perk_abilities_of(a);
            }
            if a == FormId::PLAYER_REF {
                self.sync_perk_weights();
            }
            let loaded = self.effects_loaded(a);
            // Fast path for abilities: check against pre-indexed active ability sources.
            let abilities_need_work = if !loaded {
                active_abilities.contains_key(&a) || self.extra.get(&a).is_some_and(|x| !x.dispelled.is_empty())
            } else if let Some(x) = self.extra.get(&a) {
                let have = active_abilities.get(&a).map(Vec::as_slice).unwrap_or(&[]);
                x.spells.iter().any(|&s| {
                    self.spell_type(s) == Some(SPELL_ABILITY)
                        && !x.dispelled.contains(&s)
                        && !have.contains(&s)
                })
            } else {
                false
            };
            if abilities_need_work {
                self.sync_abilities(a);
            }
            // Fast path for worn enchantments: skip allocation when nothing is worn and no
            // worn effect is active, or when the equipped enchanted armor matches active_worn.
            let have_worn = active_worn.get(&a).map(Vec::as_slice).unwrap_or(&[]);
            let worn_dispelled_nonempty = self.extra.get(&a).is_some_and(|x| !x.worn_dispelled.is_empty());
            let worn_need_work = if !loaded {
                !have_worn.is_empty() || worn_dispelled_nonempty
            } else if worn_dispelled_nonempty {
                true
            } else {
                let mut wanted_count = 0usize;
                let mut mismatch = false;
                if let Some(inv) = self.world.peek(a).and_then(|s| s.inventory.as_ref()) {
                    for item in inv.equipped() {
                        let orig = self.unclone(item);
                        if self.data.sig(orig) != Some(*b"ARMO") {
                            continue;
                        }
                        let ench = match self.object_effect_override(item) {
                            Some(override_effect) => override_effect,
                            None => self.data.armor_enchantments.get(&orig).copied(),
                        };
                        if let Some(ench) = ench.filter(|e| self.data.enchantment_types.get(e) == Some(&ENCHANTMENT_APPAREL) && self.data.effect_items.contains_key(e)) {
                            wanted_count += 1;
                            if !have_worn.contains(&(item, ench)) {
                                mismatch = true;
                                break;
                            }
                        }
                    }
                }
                mismatch || wanted_count != have_worn.len()
            };
            if worn_need_work {
                self.sync_worn(a);
            }
        }
        self.syncing_effects = false;
    }

    #[cfg(test)]
    pub(crate) fn effects_actors(&mut self) -> BTreeSet<FormId> {
        self.effects_actors_inner(None)
    }

    fn effects_actors_with_indexed(
        &mut self,
        active_abilities: &ActiveAbilitiesMap,
        active_worn: &ActiveWornMap,
    ) -> BTreeSet<FormId> {
        self.effects_actors_inner(Some((active_abilities, active_worn)))
    }

    /// Relocated and created actors in loaded cells. The frame's effects sync has
    /// already initialized the buckets. Pick up any moves made by effects since then.
    pub(crate) fn relocated_and_created_actors_in_loaded_cells(&mut self) -> impl Iterator<Item = FormId> + '_ {
        if let Some(cache) = self.placed_effect_actors.as_mut() {
            cache.update_actor_cells(&mut self.world);
        }
        self.placed_effect_actors.iter().flat_map(|cache| cache.bucket_actors_in(&self.loaded_cells))
    }

    fn effects_actors_inner(
        &mut self,
        indexed: Option<IndexedEffects<'_>>,
    ) -> BTreeSet<FormId> {
        // The loaded part of `package_actors`, built without scanning every `RefExtra` or
        // created reference each frame: authored actors in loaded cells, placed actors
        // whose `RefState.cell` differs from their placement, moved/created actors, active
        // effect targets, and actors with dispelled abilities.
        let placed = self.world.placed;
        let world_id = self.world.instance_id();
        let is_actor = |r: &FormId| placed.get(*r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
        let mut cache = match self.placed_effect_actors.take() {
            Some(mut saved) if std::ptr::eq(saved.placed, placed) && saved.world_id == world_id => {
                if saved.cells != self.loaded_cells {
                    saved.cells = self.loaded_cells.clone();
                    saved.actors = self.loaded_cells.iter().filter_map(|c| placed.by_cell.get(c)).flatten().copied().filter(is_actor).collect();
                }
                saved.update_actor_cells(&mut self.world);
                saved
            }
            _ => {
                let _ = self.world.take_touched_refs();
                let actors = self.loaded_cells.iter().filter_map(|c| placed.by_cell.get(c)).flatten().copied().filter(is_actor).collect();
                let mut actor_cells = ActorCellBuckets::default();
                for (r, s) in self.world.changed() {
                    actor_cells.set(r, actor_bucket_cell(&self.world, r, s));
                }
                let dispelled_actors = self.extra.iter().filter(|(_, x)| !x.dispelled.is_empty()).map(|(&r, _)| r).collect();
                PlacedEffectActors { placed, world_id, cells: self.loaded_cells.clone(), actors, actor_cells, dispelled_actors }
            }
        };
        let mut actors = cache.actors.clone();
        // Moved actors outside the loaded cells would go at `effects_loaded` below.
        actors.extend(self.moved_in(&self.loaded_cells).into_iter().filter(is_actor));
        actors.extend(cache.bucket_actors_in(&self.loaded_cells).filter(|&r| {
            r >= FormId::FIRST_DYNAMIC || self.extra.get(&r).is_some_and(|e| e.current_package.is_some())
        }));
        actors.retain(|r| self.effects_loaded(*r));
        actors.insert(FormId::PLAYER_REF);
        if let Some((active_abilities, active_worn)) = indexed {
            actors.extend(active_abilities.keys().copied());
            actors.extend(active_worn.keys().copied());
        } else {
            actors.extend(self.effects.iter().filter(|e| e.worn.is_some() || self.is_ability_effect(e)).map(|e| e.target));
        }
        cache.dispelled_actors.retain(|r| self.extra.get(r).is_some_and(|x| !x.dispelled.is_empty()));
        actors.extend(cache.dispelled_actors.iter().copied());
        self.placed_effect_actors = Some(cache);
        actors
    }

    /// An inactive effect whose conditions now pass takes hold (value change, archetype,
    /// ScriptEffectStart); an active one whose conditions fail lets go (its modifier
    /// leaves its pool, ScriptEffectFinish runs) and stays listed [hypothesis: the
    /// effect is suspended, not removed; aid-items.md §13].
    pub(crate) fn recheck_conditions(&mut self) {
        if self.time + 1e-9 < self.condition_check_due {
            return;
        }
        self.condition_check_due = self.time + CONDITION_INTERVAL;
        let data = self.data;
        let ids: Vec<(u32, FormId, FormId, usize, Option<FormId>, bool)> = self
            .effects
            .iter()
            .filter(|e| {
                data.effect_items.get(&e.source).and_then(|l| l.get(e.index)).is_some_and(|i| !i.conditions.is_empty())
                    || (!self.one111.lists.is_empty() && self.one111.lists.contains_key(&crate::ext_state::nvse_one111::ListKey::Two(e.source, e.index as i32)))
            })
            .map(|e| (e.id, e.target, e.source, e.index, e.caster, e.inactive))
            .collect();
        for (id, target, source, index, caster, inactive) in ids {
            let Some(item) = data.effect_items.get(&source).and_then(|l| l.get(index)) else { continue };
            let label = format!("{} effect {index}", data.name(source));
            // A list a script changed (One111's SetConditionFormTwo…, `crate::nvse_one111`).
            let conds = self.condition_list(crate::ext_state::nvse_one111::ListKey::Two(source, index as i32), &item.conditions);
            let pass = self.conditions_pass(&conds, Some(target), caster, &label);
            if pass && inactive {
                self.activate_effect(id);
            } else if !pass && !inactive {
                self.deactivate_effect(id);
            }
        }
    }

    pub(crate) fn activate_effect(&mut self, id: u32) {
        let Some(e) = self.effects.iter_mut().find(|e| e.id == id) else { return };
        e.inactive = false;
        let (target, source, index, caster) = (e.target, e.source, e.index, e.caster);
        let start = |g: &mut Self| {
            g.start_change(id);
            g.effect_archetype_start(id);
            g.effect_started(id);
        };
        if self.data.sig(self.unclone(source)) == Some(*b"ALCH") {
            start(self);
        } else {
            self.with_itr_effect_application(target, source, index, caster, start);
        }
    }

    pub(crate) fn deactivate_effect(&mut self, id: u32) {
        self.effect_finished(id);
        self.end_change(id);
        if let Some(e) = self.effects.iter_mut().find(|e| e.id == id) {
            e.inactive = true;
            let (target, source, index, caster) = (e.target, e.source, e.index, e.caster);
            if (e.permanent || e.duration > 0.0) && self.data.sig(self.unclone(source)) != Some(*b"ALCH") {
                self.itr_effect_event(false, target, source, index, caster);
            }
        }
    }
}

/// #1992: the frame's effects sync on a long playthrough's state, measured on the
/// owner's FalloutNV.esm: every placed actor has chosen a package (as after many hours
/// played) while one cell is loaded. Times one frame's sync over the actors it covered
/// before (every package actor, the player, the effects' targets) and over
/// [`Game::effects_actors`]. Needs `NVF_DATA` (the game's Data folder); run with
/// `cargo test --release -p fnv-game effects_sync_cost -- --ignored --nocapture`.
#[cfg(test)]
mod effects_sync_cost {
    use crate::game::{Game, GameConfig};
    use crate::GameData;
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
    use std::collections::BTreeSet;
    use std::time::Instant;

    fn frames(g: &mut Game<'_>, actors: &BTreeSet<FormId>, n: usize) -> f64 {
        let t = Instant::now();
        for _ in 0..n {
            for &a in actors {
                g.sync_actor_effects(a);
            }
        }
        t.elapsed().as_secs_f64() * 1000.0 / n as f64
    }

    #[test]
    #[ignore = "micro-benchmark; needs the game's Data folder in NVF_DATA"]
    fn effects_sync_cost() {
        let Some(data_dir) = nvf_test_data::data_dir() else { return };
        let plugins = vec![Plugin::open(data_dir.join("FalloutNV.esm")).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
        let p = root.join("schemas/script/functions.json");
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let actors: Vec<FormId> = refs.by_cell.values().flatten().copied().filter(|r| refs.get(*r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"))).collect();
        // The cell with the most actors is the loaded one.
        let cell = refs.by_cell.iter().max_by_key(|(_, v)| v.iter().filter(|r| actors.contains(r)).count()).map(|(c, _)| *c).unwrap();
        g.loaded_cells.insert(cell);
        let package = FormId(0x0001_0001);
        for &a in &actors {
            g.extra.entry(a).or_default().current_package = Some(package);
        }
        // Settle once (abilities given, those out of the loaded cell ended).
        let mut before = g.package_actors();
        before.insert(FormId::PLAYER_REF);
        for &a in &before {
            g.sync_actor_effects(a);
        }
        let after = g.effects_actors();
        // The same loaded actors as `package_actors` gives, with the player and the
        // effects' targets.
        let mut expected: BTreeSet<FormId> = g.package_actors().into_iter().filter(|r| g.effects_loaded(*r)).collect();
        expected.insert(FormId::PLAYER_REF);
        assert!(expected.is_subset(&after), "{:?}", expected.difference(&after).collect::<Vec<_>>());
        let (old_ms, new_ms) = (frames(&mut g, &before, 5), frames(&mut g, &after, 5));
        let t = Instant::now();
        for _ in 0..5 {
            std::hint::black_box(g.effects_actors());
        }
        let set_ms = t.elapsed().as_secs_f64() * 1000.0 / 5.0;
        println!("effects sync: the set itself takes {set_ms:.2} ms to build");
        println!(
            "effects sync, one frame: {} actors {old_ms:.2} ms -> {} actors {new_ms:.2} ms ({} placed actors with a package, {} effects)",
            before.len(),
            after.len(),
            actors.len(),
            g.effects.len()
        );
        assert!(after.len() < before.len());
        assert!(after.contains(&FormId::PLAYER_REF));
    }
}

#[cfg(test)]
#[path = "abilities_fast_path_tests.rs"]
mod fast_path_tests;

#[cfg(test)]
#[path = "actor_effects_index_tests.rs"]
mod actor_effects_index_tests;

#[cfg(test)]
mod actor_cell_bucket_tests {
    use super::*;

    #[test]
    fn moving_or_untracking_an_actor_removes_its_old_membership() {
        let (actor, neighbor, old_cell, new_cell) = (FormId(1), FormId(2), FormId(3), FormId(4));
        let mut buckets = ActorCellBuckets::default();
        buckets.set(actor, Some(old_cell));
        buckets.set(neighbor, Some(old_cell));
        buckets.set(actor, Some(old_cell));
        assert_eq!(buckets.by_cell[&old_cell], BTreeSet::from([actor, neighbor]));
        buckets.set(actor, Some(new_cell));
        assert_eq!(buckets.by_cell[&old_cell], BTreeSet::from([neighbor]));
        assert_eq!(buckets.by_cell[&new_cell], BTreeSet::from([actor]));
        assert_eq!(buckets.cell_of[&actor], new_cell);
        buckets.set(actor, None);
        assert!(!buckets.by_cell.contains_key(&new_cell));
        assert!(!buckets.cell_of.contains_key(&actor));
    }
}
