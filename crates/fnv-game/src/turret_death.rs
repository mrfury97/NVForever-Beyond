//! A creature's destruction stage on death (docs/spec-notes/turret-death.md, issues #8149
//! and #9129): a turret shot dead explodes, throws robot debris and is gone [observed:
//! owner, 2026-12-14, #8149]. The turrets' CREA records carry destruction data (DEST/DSTD)
//! with one stage at 0 % health, flagged Disable, naming the explosion and the debris with
//! its count [observed: FalloutNV.esm, batch o46, turret-death.md §2]: that stage is the
//! whole rule, so any creature whose record carries a stage takes it the same way (the
//! eyebots, Festus, the penthouse computer, the ravens, CRVoid, the Vault 22 spore plant)
//! [hypothesis: only the turrets were seen in the original; turret-death.md §3].
//!
//! When: a death by a hit (weapon damage, a blast) sets the stage off [hypothesis: observer
//! check 8149 steps 1-4, a turret shot dead at the keyboard, are still to be run]. A death
//! of no hit (KillActor, `killall`, DamageActorValue Health) does not: in the original the
//! turret stays standing, dead and enabled, with no explosion or debris [observed: batch
//! o46, capture o46d_turret_death_8149].
//!
//! The game decides at the death and asks the engine ([`CombatRequest::BlowUp`]); the
//! engine calls [`Game::blow_up`], which reaches every stage of the creature's destruction
//! data as object damage does (its Disable flag removes it), and sets off the stages'
//! explosions and throws their debris.

use crate::combat::{CombatRequest, DestructionChange};
use crate::data::DestructionDef;
use crate::game::Game;
use fnv_sim::FormId;

impl Game<'_> {
    /// The destruction data of `r`'s creature when it has at least one stage: its own
    /// record's (its base, or the creature its leveled list gave it), else, for a creature
    /// that takes its data from a template (HELIOS One's `LvlTurretCeiling2048Robot`, whose
    /// traits come from a leveled list of `CrTurretCeiling01`-`03`), the first record along
    /// its template chain that carries one [hypothesis: which template flag supplies
    /// destruction data is not documented; the turrets' templates carry it]. Never the
    /// player's, and never a non-actor's (object damage is [`Game::damage_object`]'s).
    pub fn death_stages(&self, r: FormId) -> Option<&DestructionDef> {
        if r == FormId::PLAYER_REF || self.creature_type(r).is_none() {
            return None;
        }
        let own = self.source_following(r, |_| false).map(|(id, _)| id);
        let traits = self.source_following(r, |d| d.template_traits).map(|(id, _)| id);
        let chain = self.source_following(r, |_| true).map(|(id, _)| id);
        [own, traits, chain].into_iter().flatten().find_map(|id| self.destruction(id)).filter(|d| !d.stages.is_empty())
    }

    /// The destruction data a reference's object damage reads: its base's, else, for a
    /// creature whose base has none (a leveled or templated one), its creature's
    /// ([`Game::death_stages`]).
    pub(crate) fn ref_destruction(&self, r: FormId) -> Option<&DestructionDef> {
        crate::functions::base_of(self, r).and_then(|b| self.destruction(b)).or_else(|| self.death_stages(r))
    }

    /// Whether `r` is a creature whose destruction stage goes off when a hit kills it (a
    /// turret, an eyebot; module docs). The three Mark IV turrets whose `DEST` has no stage
    /// (`CrTurret02Steel`/`Outcast`/`Enclave`) die as bodies [observed: turret-death.md §2].
    pub fn blows_up_on_death(&self, r: FormId) -> bool {
        self.death_stages(r).is_some()
    }

    /// Whether `r` died of a hit and its destruction stage went off (or is about to): dead,
    /// killed by a hit, and a creature with a stage. A script's kill leaves it standing.
    pub fn blew_up(&self, r: FormId) -> bool {
        self.is_dead(r) && self.extra.get(&r).is_some_and(|e| e.killing_hit.is_some()) && self.blows_up_on_death(r)
    }

    /// Whether `r`'s death blast takes the place of its dismemberment roll: it blew up and
    /// a stage names an explosion (the turrets', the eyebots'), so no torso explosion is
    /// thrown as well [design]. A stage with debris and no explosion (the ravens') leaves
    /// the roll to the dismemberment rules (the crow's, dismemberment.md §4.2, #3435).
    pub fn blast_replaces_dismemberment(&self, r: FormId) -> bool {
        self.blew_up(r) && self.death_stages(r).is_some_and(|d| d.stages.iter().any(|s| s.explosion.is_some()))
    }

    /// At a death (`record_death`): a creature with a destruction stage killed by a hit
    /// asks the engine to set it off; killed by no hit, it stays as it is.
    pub(crate) fn blow_up_if_destructible(&mut self, r: FormId, killer: Option<FormId>, by_hit: bool) {
        if !self.blows_up_on_death(r) {
            return;
        }
        let name = self.data.name(crate::functions::base_of(self, r).unwrap_or(r));
        if by_hit {
            tracing::info!("turret death: {name} {r} blows up on death (killed by a hit; its destruction stage goes off)");
            self.combat_requests.push(CombatRequest::BlowUp { actor: r, by: killer });
        } else {
            tracing::info!("turret death: {name} {r} dies of no hit: its destruction stage does not go off");
        }
    }

    /// The engine sets off a dead creature's destruction stage: every stage of its
    /// destruction data is reached as by object damage ([`Game::damage_object`]: the
    /// stages' explosions and debris come back to be thrown, Disable removes it with what
    /// it carried, OnDestructionStageChange runs). It stays dead (GetDead 1) and keeps its
    /// time of death, which a script's Disable clears [design: the original's removal is
    /// not a script's, so GetTimeDead is left as the death set it]. `None` for a living
    /// actor or one without a stage, or once its stages have all gone off.
    pub fn blow_up(&mut self, r: FormId) -> Option<DestructionChange> {
        if !self.is_dead(r) {
            return None;
        }
        let def = self.death_stages(r)?.clone();
        let day = self.extra.get(&r).and_then(|e| e.died_day);
        let last = def.stages.iter().map(|s| i32::from(s.index)).max().unwrap_or(0);
        let mut out: Option<DestructionChange> = None;
        // A Cap Damage stage stops one hit at its threshold: hit again until the last stage.
        for _ in 0..=def.stages.len() {
            let Some(c) = self.damage_object(r, f64::from(def.health.max(1))) else { break };
            let advanced = c.after != c.before;
            match out.as_mut() {
                None => out = Some(c),
                Some(o) => {
                    o.after = c.after;
                    o.explosions.extend(c.explosions);
                    o.debris.extend(c.debris);
                    o.destroyed |= c.destroyed;
                    o.disabled |= c.disabled;
                    o.model = c.model.or(o.model.take());
                    o.damage_stage = c.damage_stage.or(o.damage_stage);
                }
            }
            if !advanced || out.as_ref().is_some_and(|o| o.after >= last) {
                break;
            }
        }
        if let Some(e) = self.extra.get_mut(&r) {
            e.died_day = day;
        }
        out.filter(|o| o.after != o.before)
    }

    /// Whether `r` is armed: a weapon in its inventory, or, before it has one (not loaded
    /// yet), a weapon or leveled item list among its base's items (CNTO, from the
    /// definition supplying its inventory): the turrets carry their guns so.
    pub(crate) fn carries_weapon(&self, r: FormId) -> bool {
        match self.world.peek(r).and_then(|s| s.inventory.as_ref()) {
            Some(inv) => inv.iter().any(|(item, n)| n > 0 && self.data.sig(item).as_ref() == Some(b"WEAP")),
            None => crate::functions::base_of(self, r)
                .and_then(|b| self.template_source(b, r, |d| d.template_inventory))
                .and_then(|(id, _)| self.world.forms.entries(id))
                .is_some_and(|items| items.iter().any(|e| matches!(self.data.sig(e.item).as_ref(), Some(b"WEAP") | Some(b"LVLI")))),
        }
    }
}
