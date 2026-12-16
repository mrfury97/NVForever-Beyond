//! The character revision offered when the player first leaves Goodsprings (quest VCG04
//! "Player Character Revision", its activators' script VCG04ActivatorScript): it keeps
//! the player's progress (docs/spec-notes/chargen.md §9).
//!
//! The original's script [observed: FalloutNV.esm SCPT 001164A4, `fnvtool script
//! decompile`]: on "revise" it calls `player.SetLevel 1`, `ResetXP` and `RemovePerk` on
//! the ten traits and eighteen perks of the early levels, shows the race menu, then sets
//! each S.P.E.C.I.A.L. to 5 with `SetSPECIALPoints 40`, each skill to 0 with
//! `SetActorValue`, opens the tag-skill menu (`SetTagSkills 3`) and the trait menu; on
//! "done" it gives the experience back (`RewardXP` of the XP the player had), so the
//! player levels up again and spends the points and perks anew.
//!
//! Here the revision keeps what the player has [design: the owner's wish, playtest list
//! 7 item 1: "rebuild character should retain our currently selected perks and our
//! skill levels ... minus our 3 tag skills that are reapplied"]. From that script only:
//!
//! - `SetLevel`, `ResetXP` and the closing `RewardXP` on the player do nothing (level and
//!   experience stay, so no level-up comes again);
//! - `RemovePerk` on the player does nothing, traits included: the trait menu that follows
//!   opens with the player's traits taken, as the attributes page and the tag-skill menu
//!   open on the player's S.P.E.C.I.A.L. and tags, and its Done gives and takes traits
//!   through the perk path (`crate::chargen::TraitSheet::apply`) (#6551: the script names
//!   only FalloutNV.esm's ten traits, so taking those alone dropped the base game's
//!   traits and kept the add-ons' and mods');
//! - `SetActorValue` of a skill on the player does nothing: a player's skill is its
//!   formula over the (new) S.P.E.C.I.A.L., the tag bonus of the (new) tag skills and
//!   the points spent at level-ups (`crate::actor_values`), so the points stay and the
//!   rest follows the new choices.
//!
//! - `SetActorValue` of an attribute on the player does nothing either, and its
//!   `SetSPECIALPoints 40` gives the Vigor Tester the points the player's attributes add
//!   up to now (40 or more): it opens on the player's S.P.E.C.I.A.L. to move points
//!   around, not on 5 in each.
//!
//! - A trait given back in that trait menu also takes back what the script effects of
//!   its abilities added with `ModActorValue` (#6142): Old World Blues' Skilled
//!   (NVDLC03TraitSkilled, its ability NVDLC03TraitSkilledAE) runs `player.ModActorValue
//!   <skill> 5` on all 13 skills in ScriptEffectStart and has no ScriptEffectFinish
//!   [observed: `fnvtool script decompile`, OldWorldBlues.esm SCPT 0x01012EBB]. In the
//!   original the script's `SetActorValue <skill> 0` clears it [hypothesis]; here those
//!   calls keep the skills, so without this a trait dropped in the menu left its +5
//!   behind. A trait kept keeps its ability, whose Start does not run again, so it adds
//!   its bonus once. The amounts are recorded as the effect's script adds them
//!   (`ActorExtra::ability_mods`, kept in saves). Value Modifier abilities (Good Natured)
//!   need nothing: their effects end with the ability.
//!
//! The race, tag-skill and trait menus run as the script says. Each kept call is logged
//! `revision: keeps ...`.
//!
//! The script is known by its record, whichever plugin edited it last: Old World Blues
//! carries the same script [observed: OldWorldBlues.esm overrides SCPT 001164A4 with the
//! same calls, `fnvtool script decompile`; the owner's game ran it as
//! `OldWorldBlues.esm|SCPT 0x001164A4`, 2026-10-26].

use crate::functions::Ctx;
use crate::game::Game;
use fnv_sim::FormId;

/// The unit of VCG04ActivatorScript [observed: FalloutNV.esm 001164A4, the script of
/// the activators VCG04 places at Goodsprings' edges].
pub const REVISION_UNIT: &str = "FalloutNV.esm|SCPT 0x001164A4";

/// The call is the revision script's, from any plugin that carries it.
pub fn by_revision(ctx: &Ctx) -> bool {
    let label = REVISION_UNIT.split_once('|').map_or(REVISION_UNIT, |(_, l)| l);
    ctx.unit.split_once('|').is_some_and(|(_, l)| l.eq_ignore_ascii_case(label))
}

/// The revision script's call on the player that is kept from resetting (`what` names
/// it in the log): true when the caller is to do nothing.
pub fn keeps(ctx: &Ctx, subject: FormId, what: impl FnOnce() -> String) -> bool {
    let kept = subject == FormId::PLAYER_REF && by_revision(ctx);
    if kept {
        tracing::info!("revision: keeps {}", what());
    }
    kept
}

/// Whether the revision keeps `perk`: any perk or trait of the player's (#6551); logged
/// when the player has it.
pub fn keeps_perk(g: &Game, ctx: &Ctx, subject: FormId, perk: FormId) -> bool {
    let kept = subject == FormId::PLAYER_REF && by_revision(ctx);
    if kept && g.player.perks.get(&perk).is_some_and(|&r| r > 0) {
        let what = if g.perk_def(perk).is_some_and(|p| p.is_trait) { "trait" } else { "perk" };
        tracing::info!("revision: keeps the {what} {}", g.data.name(perk));
    }
    kept
}

/// A `ModActorValue` run by the script effect of a perk ability (an ability effect whose
/// source is a perk's ability spell) is recorded on its subject by that spell, for
/// [`take_back_trait_mods`].
pub(crate) fn note_ability_mod(g: &mut Game, ctx: &Ctx, subject: FormId, code: u16, d: f64) {
    let Some(crate::game::InstKey::Effect { id }) = ctx.inst else { return };
    let Some(spell) = g.effects.iter().find(|e| e.id == id && e.permanent).map(|e| e.source) else { return };
    if !g.data.perk_ability_spells.contains(&spell) {
        return;
    }
    let m = g.extra.entry(subject).or_default().ability_mods.entry(spell).or_default();
    let v = m.get(&code).copied().unwrap_or(0.0) + d;
    if v != 0.0 {
        m.insert(code, v);
    } else {
        m.remove(&code);
    }
}

/// A trait the player has is given back in the trait menu (`crate::chargen::TraitSheet::apply`):
/// what its abilities' script effects added with `ModActorValue` is taken back (see the
/// module notes).
pub(crate) fn take_back_trait_mods(g: &mut Game, perk: FormId) {
    if !g.player.perks.get(&perk).is_some_and(|&r| r > 0) || !g.perk_def(perk).is_some_and(|p| p.is_trait) {
        return;
    }
    let spells: Vec<FormId> = g.perk_abilities().into_iter().filter(|&(p, _)| p == perk).map(|(_, s)| s).collect();
    for spell in spells {
        let Some(mods) = g.extra.get_mut(&FormId::PLAYER_REF).and_then(|x| x.ability_mods.remove(&spell)) else { continue };
        for (code, d) in mods {
            if crate::functions::actor::add_modifier(g, FormId::PLAYER_REF, code, -d).is_ok() {
                tracing::info!("chargen: takes back {}'s {:+} to actor value {code} (its trait {} given back)", g.data.name(spell), d, g.data.name(perk));
            }
        }
    }
}

#[cfg(test)]
#[path = "revision_tests.rs"]
mod revision_tests;
