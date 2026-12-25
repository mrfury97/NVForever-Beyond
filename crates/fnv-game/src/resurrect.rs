//! ResurrectActor: a dead actor alive again (docs/spec-notes/resurrect.md).
//!
//! - **The rules** [observed: function probes fp5, 2026-10-17: after `KillActor player 0
//!   1` then `ResurrectActor 0` on Ringo, GetDead 0, GetCauseofDeath −1,
//!   GetHealthPercentage 1.0]: not dead or unconscious, its killer and cause of death
//!   forgotten, unharmed (every actor value's damage gone, the limbs' too [hypothesis:
//!   the owner's "generated again from its record", below]). With Anim 0 its severed and
//!   exploded limbs come back ([`RefExtra::limbs_gone`](crate::game::RefExtra::limbs_gone)
//!   cleared, so the engine draws it whole); with 1 they stay gone [documented: "body data
//!   will not be updated"].
//! - **Generated again** [observed: owner, 2026-10-17: "resurrect rerolls any level list
//!   or random gen on the actor record so if it comes from a template with an item list
//!   or its a generic that can be male female all this will be re rolled on the
//!   resurrected actor"]: with `ResurrectActor 0` (and the engine's revivals, below) a
//!   dead actor's random choices are rolled again
//!   ([`RefExtra::rolls`](crate::game::RefExtra::rolls), the seed
//!   `fnv_sim::leveled::roll_seed`): the entry a leveled actor list stands for (which can
//!   be a man or a woman), and, when its carried items come through such a pick, the
//!   template they come from and the items themselves (`fnv_sim::World::reset_inventory`).
//!   Otherwise (the engine's revivals, below) an actor with its own item list keeps what
//!   it carries, looted or given [observed: capture rs1, 2026-10-17: Ringo given three
//!   Stimpaks, two taken from his corpse, one left after ResurrectActor 0; o43 shows
//!   ResurrectActor 0 taking given items back, so rs1's kept one is unexplained and this
//!   rule is kept for the engine's revivals, design], and the items of that list are made up again: the
//!   list is rolled anew and what the actor has fewer of is added
//!   (`fnv_sim::World::restock_inventory`, issue #2683) [hypothesis: the owner's "rerolls
//!   any level list" read for an actor's own list; rs1 gave Ringo none of his own items
//!   to lose, so it does not say. Design: made up, not replaced, so the given Stimpak of
//!   rs1 stays]. The faction hit squads are four placed references the shipped script
//!   resurrects for every visit (VFactionSquadListSCRIPT: `rActor01.Resurrect`), each
//!   with its weapons in leveled lists of its own item list: without this the second
//!   squad came with fists, its guns left beside the first one's bodies [observed: owner
//!   playtest 2026-11-15].
//! - **The two modes** (#7395) [observed: w6d7_38, 2026-11-25, for ModAV, the added
//!   items and faction ranks; o43, 2026-12-13, #7739, console reads through nvf_capture,
//!   for SetAV and items on placed Easy Pete and a PlaceAtMe settler; hypothesis:
//!   reported in #7395 from capture t4b_07, 2026-12-11, not committed, for spells: two
//!   spawned GSSettlerAAM given
//!   SetAV Variable05, ModAV Strength 3, AddItem Caps 123 and AddSpell
//!   JasonBrightGlowSpell, killed and raised]:
//!   - `ResurrectActor 0` (`Game::resurrect_actor` with 0) is a full reset: everything
//!     above, and what scripts gave it goes: actor values set or modified, S.P.E.C.I.A.L.
//!     included (Variable05 1 to 0, Strength 8 to 5), the spells added (IsSpellTarget 1 to
//!     0) and the items added (Caps 123 to 0). Faction ranks stay (w6d7_38). The items:
//!     placed or created at run time alike, it carries its record's items again, rolled
//!     anew (`fnv_sim::World::reset_inventory`) [observed: o43, placed Easy Pete lost 123
//!     given caps and came back with 4 of his own].
//!   - `ResurrectActor 1` stands it up as it was: nothing rolled again, no items made up
//!     or taken, actor values, items and spells as scripts left them (Variable05 2, Strength
//!     8, Caps 131, IsSpellTarget 1, all kept). That a leveled actor's picks are not
//!     rolled again is [hypothesis: both captures raised actors with no TPLT; the owner's
//!     2026-10-17 "rerolls any level list" names no flag; observer check 7395-resurrect-actor-items-and-picks].
//!   - Not settled by the captures and kept as they were [hypothesis]: packages,
//!     essential, AI off, dispositions stay with both; the temporary modifiers of effects
//!     still on it; the player (`ResurrectActor` on the player resets nothing).
//!   - The engine's own revivals ([`Game::resurrect`]: SetUnconscious on a corpse,
//!     ResurrectActorEx, ResurrectAll, a co-op revive, the player's death recovery) keep
//!     the rules before #7395: rolled again, what scripts gave kept [hypothesis: the
//!     captures tried ResurrectActor only].
//! - **Where**: where its body lies [observed: rs1: Ringo's reference followed his
//!   ragdoll from (685, -5602) to (730, -5609) and he stood up there, at once and still
//!   after 180 frames], which is where it died or where a script moved the corpse
//!   [observed: the shipped scripts move the corpse first, e.g. Yes Man's `MoveTo` to a
//!   marker and `ResurrectActor` after it, VMQYesManSupport, and the robot squads'
//!   `bot01.MoveTo` then `bot01.ResurrectActor` a frame later, decompiled 2026-10-17].
//!   The engine tells where the body came to rest ([`Game::stand_where_the_body_lies`]).
//!   It stands there in its default standing pose [observed: owner, 2026-10-17: "they
//!   respawn in their default standing position"; rs1: standing in the first frame after
//!   ResurrectActor 0, GetKnockedState 0 throughout].
//! - **The animate flag** (0 just standing, 1 standing up [documented: GECK wiki
//!   ResurrectActor]) is kept with the resurrection for the engine; both stand at once
//!   [design: the owner, 2026-10-17, "we shouldnt need a getup animation for
//!   resurrect"]. (With 1 the original showed a torn body in the air for a second or two,
//!   GetKnockedState 0, then the actor walking on [observed: rs1 screenshots]; not
//!   copied.)
//! - **A living actor** (scripts call it from OnHit when Health is below 0, decompiled)
//!   is only healed: nothing is rolled again [hypothesis: generating a living actor again
//!   would strip a companion of its gear].
//! - **Not loaded**: the rules are the same; it stays where it was and is drawn alive
//!   when its cell is [observed: rs1: Chet killed and raised in the unloaded general
//!   store, GetDead 0, position unchanged, standing when the player arrived].
//! - A dead actor leaves combat (`Game::stop_combat`), with either flag [hypothesis: a
//!   new actor starts calm].
//! - A roll that gives a pick with another record or race swaps the abilities the old
//!   pick's record and race gave it (SPLO) for the new pick's, their effects with them
//!   (`Game::regive_pick_abilities`, #7044) [hypothesis: as the roll itself, observed: owner 2026-10-17, "generated
//!   again"]; with `ResurrectActor 0` the abilities a script added go after it
//!   (`Game::drop_added_spells`, #7395).
//! - A dead actor's effect shaders played by script stop (`ScriptLooks::stop_all`): a
//!   plasma or laser death plays its goo or ash until stopped, ending with the body
//!   dissolved (GooificationEffect's script 0x000C7691: two `PlayMagicShaderVisuals`
//!   without a duration [observed: decompiled 2026-12-06]), and a spore carrier its own
//!   script got up again was drawn dissolved, fighting unseen [observed: player report
//!   R-ZXBXX3C5, #6104]. [design: a body generated again starts with no death looks.]

use crate::functions::base_of;
use crate::game::Game;
use fnv_sim::leveled::roll_seed;
use fnv_sim::FormId;
use serde::Serialize;

/// One ResurrectActor for the engine (`Game::take_resurrections`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Resurrection {
    pub actor: FormId,
    /// The animate flag (1: stand up; module notes).
    pub animate: bool,
    /// It was dead: the engine draws it anew, standing (its look may have changed when
    /// its picks were rolled again; not with `ResurrectActor 1`, #7395).
    pub regenerated: bool,
    /// Its rolls after this one (`RefExtra::rolls`).
    pub rolls: u32,
    /// How many items of its own list were made up again (module notes, #2683).
    pub restocked: u32,
}

/// How an actor is raised: the script command's two modes, or the engine's own
/// revivals (module notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Raise {
    /// `ResurrectActor 0`: generated again from its record, what scripts gave it gone.
    Reset,
    /// `ResurrectActor 1`: up again as it was, nothing rolled or taken away.
    AsItWas,
    /// SetUnconscious on a corpse, ResurrectActorEx, ResurrectAll, a co-op revive, the
    /// player's death recovery: generated again with what scripts gave it kept (the rules
    /// before #7395, left as they were: the captures do not cover them).
    Revive,
}

impl Game<'_> {
    /// The engine's own revival of `r` (SetUnconscious on a corpse, ResurrectActorEx,
    /// ResurrectAll, a co-op revive, the player's death recovery): healed, its picks
    /// rolled again when dead, what scripts gave it kept (module notes). The script
    /// command is [`Game::resurrect_actor`].
    pub fn resurrect(&mut self, r: FormId, animate: bool) {
        self.raise(r, animate, Raise::Revive);
    }

    /// `actor.ResurrectActor animate` (module notes): with 0 a dead actor is generated
    /// again and loses what scripts gave it (actor values set and modified, items added,
    /// spells added); with 1 it stands up as it was, nothing rolled again [observed:
    /// w6d7_38 for ModAV and items; o43, #7739, for SetAV and a placed reference's items;
    /// hypothesis: t4b_07, reported in #7395, for spells, and the picks not rolled with 1,
    /// observer check 7395-resurrect-actor-items-and-picks].
    pub fn resurrect_actor(&mut self, r: FormId, animate: bool) {
        self.raise(r, animate, if animate { Raise::AsItWas } else { Raise::Reset });
    }

    fn raise(&mut self, r: FormId, animate: bool, how: Raise) {
        let was_dead = self.is_dead(r);
        // Generated again: its picks rolled anew (not with ResurrectActor 1
        // [hypothesis], module notes).
        let regenerate = was_dead && how != Raise::AsItWas;
        // What scripts gave it goes: ResurrectActor 0 on a dead actor that is not the
        // player (ResurrectActor on the player is not settled, resurrect.md §4).
        let reset = regenerate && how == Raise::Reset && r != FormId::PLAYER_REF;
        // The abilities its pick gave it, read before the pick is rolled again (#7044).
        let old_abilities = if regenerate { self.given_pick_abilities(r) } else { Vec::new() };
        // Back up while dying: its OnDeath never comes [hypothesis] (#7372).
        self.dying.retain(|d| d.0 != r);
        let e = self.extra.entry(r).or_default();
        e.dead = false;
        (e.unconscious, e.unconscious_on_load) = (false, false);
        e.knocked_out = None;
        e.killer = None;
        e.death_cause = None;
        e.av_damage.clear();
        e.last_hit = None;
        e.killing_hit = None;
        e.player_damage = 0.0;
        e.total_damage = 0.0;
        let was_culled = crate::functions::critical_stage_culls(e.critical_stage);
        e.critical_stage = 0;
        e.furniture = None;
        e.weapon_out = false;
        // With 1 "body data will not be updated" [documented: GECK wiki ResurrectActor]: a
        // severed limb stays gone; with 0 the actor comes back whole [hypothesis: read
        // from that note].
        if !animate {
            e.limbs_gone.clear();
            e.dismembered_limb_velocity.clear();
        }
        let old_rolls = e.rolls;
        if regenerate {
            e.rolls += 1;
            // A new pick may bring other movement flags (#7419).
            self.actor_flags_gen += 1;
        }
        let rolls = e.rolls;
        if regenerate {
            self.unpin_seed(roll_seed(r, old_rolls));
            if let Some(base) = base_of(self, r) {
                self.pin_actor_picks_at(base, roll_seed(r, rolls), self.leveled_at(r));
            }
        }
        if was_culled {
            self.script_looks.critical_changed.push(r);
        }
        self.remove_ash_pile(r);
        // A dead actor's shaders played by script stop: the death's goo or ash plays
        // until stopped and ends with the body dissolved, and the body drawn alive again
        // took it back on and stood there invisible (#6104).
        if was_dead && self.script_looks.stop_all(r) {
            tracing::info!("resurrect: {r}: the effect shaders scripts played on its body stop");
        }
        let mut restocked = 0;
        if was_dead {
            if regenerate {
                restocked = self.roll_again(r, rolls, reset);
            }
            self.stop_combat(r);
            if regenerate {
                self.regive_pick_abilities(r, &old_abilities);
            }
            if reset {
                self.forget_what_scripts_gave(r);
            }
        }
        self.resurrections.push(Resurrection { actor: r, animate, regenerated: was_dead, rolls, restocked });
    }

    /// ResurrectActor 0: the actor values scripts set or modified go back to the
    /// record's, S.P.E.C.I.A.L. included, and the spells scripts added leave it with their
    /// effects [observed: w6d7_38, ModAV gone; o43, #7739, SetAV Variable05 1 to 0 on
    /// placed Easy Pete; hypothesis: reported in #7395 from t4b_07, JasonBrightGlowSpell
    /// gone]. Faction
    /// ranks stay [observed: w6d7_38]. Its carried items are reset in [`Game::roll_again`].
    fn forget_what_scripts_gave(&mut self, r: FormId) {
        if let Some(e) = self.extra.get_mut(&r) {
            e.actor_values.clear();
            e.av_permanent.clear();
            e.ability_mods.clear();
        }
        // The world holds an attribute's permanent value once one was set or modified.
        if self.world.peek(r).is_some_and(|s| !s.actor_values.is_empty()) {
            if let Ok(s) = self.world.get(r) {
                s.actor_values.clear();
            }
            crate::functions::actor::sync_carry(self, r, crate::actor_values::STRENGTH);
        }
        self.drop_added_spells(r);
    }

    /// Roll the carried items of `r` again when they come through a leveled pick (its
    /// base or a template in its Inventory chain is a leveled actor list); an actor with
    /// its own item list keeps what it carries and has the items of that list made up
    /// again (module notes): how many were added. With `reset` (ResurrectActor 0) it
    /// carries its record's items again, rolled anew, and what it was given is gone,
    /// placed or created at run time alike (module notes).
    fn roll_again(&mut self, r: FormId, rolls: u32, reset: bool) -> u32 {
        let Some(base) = base_of(self, r) else { return 0 };
        let through_pick = self.inventory_chain_has_list_edit(base) || self.data.template_sources_any_pick(base, |d| d.template_inventory).len() >= 2;
        if !through_pick && !reset {
            let added = self.world.restock_inventory(r).unwrap_or_default();
            if !added.is_empty() {
                let said = |items: &[(FormId, i32)]| items.iter().map(|(i, n)| format!("{n} {}", self.data.name(*i))).collect::<Vec<_>>().join(", ");
                let all: Vec<(FormId, i32)> = self.world.peek(r).and_then(|s| s.inventory.as_ref()).map(|inv| inv.iter().filter(|(_, n)| *n > 0).collect()).unwrap_or_default();
                tracing::info!("resurrect: {r} has its own items made up again: {}; it carries {}", said(&added), said(&all));
            }
            return added.iter().map(|(_, n)| *n as u32).sum();
        }
        if through_pick {
            let source = self.runtime_template_source_id(base, roll_seed(r, rolls), self.leveled_at(r), |d| d.template_inventory).filter(|&s| s != base);
            self.world.set_inventory_source(r, source);
        }
        // A source with no carried items: it carries nothing (but a planted explosive's
        // live unit, `Extra::live`, #1640).
        if !self.world.reset_inventory(r).unwrap_or(true) {
            let _ = self.world.clear_inventory_but_live(r);
        } else {
            self.clear_npc_weapon_mods_roll(r);
            self.maybe_apply_npc_weapon_mods(r);
        }
        if reset && !through_pick {
            let all: Vec<String> = self
                .world
                .peek(r)
                .and_then(|s| s.inventory.as_ref())
                .map(|inv| inv.iter().filter(|(_, n)| *n > 0).map(|(i, n)| format!("{n} {}", self.data.name(i))).collect())
                .unwrap_or_default();
            tracing::info!("resurrect: {r} carries its record's items again, what it was given gone; it carries {}", all.join(", "));
        }
        0
    }

    /// Only an edited actor list reachable through this actor's Inventory chain can
    /// change its regeneration policy. An unrelated list must not discard carried gear.
    fn inventory_chain_has_list_edit(&self, base: FormId) -> bool {
        if self.forms.actor_list_additions.is_empty() && self.other.lev_actors.is_empty() { return false; }
        fn visit(g: &Game, id: FormId, depth: usize, seen: &mut std::collections::HashSet<FormId>) -> bool {
            if depth > 32 || !seen.insert(id) { return false; }
            if let Some(actor) = g.data.actors.get(&id) {
                return actor.template.filter(|_| actor.template_inventory).is_some_and(|next| visit(g, next, depth + 1, seen));
            }
            let Some(list) = g.data.leveled_actors.get(&id) else { return false };
            g.forms.actor_list_additions.contains_key(&id) || g.other.lev_actors.contains_key(&id)
                || list.entries.iter().any(|(_, entry)| visit(g, *entry, depth + 1, seen))
        }
        visit(self, base, 0, &mut std::collections::HashSet::new())
    }

    /// The engine found the body of resurrected `r` lying at `pos` (game units): the
    /// reference is put there and the actor stands up from there (module notes), its
    /// walker started again (`Game::teleported`).
    pub fn stand_where_the_body_lies(&mut self, r: FormId, pos: [f32; 3]) {
        if let Ok(s) = self.world.get(r) {
            s.pos = pos;
        }
        self.teleported.insert(r);
    }

    /// How many times ResurrectActor rolled the actor's random choices again.
    pub fn rolls(&self, r: FormId) -> u32 {
        self.extra.get(&r).map_or(0, |e| e.rolls)
    }

    /// The resurrections since the last call (the engine stands the actors up).
    pub fn take_resurrections(&mut self) -> Vec<Resurrection> {
        std::mem::take(&mut self.resurrections)
    }
}
