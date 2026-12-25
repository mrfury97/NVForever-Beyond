//! The text an item card shows of what an item does (docs/spec-notes/pipboy-items.md):
//! the actor values' short names and the changes' line, for the Pip-Boy (`nvf-play`
//! pipboy) and GetItemEffectString (`crate::nvse_jg9`).

use crate::data::{MagicEffectDef, ARCHETYPE_VALUE_MODIFIER};
use crate::game::Game;
use fnv_sim::FormId;

/// The AVIF record of an actor value code in `FalloutNV.esm` [observed: the masters'
/// AVIF FormIDs follow the codes in five runs: 0–4 from 0x514, 5–11 from 0x3E8, 12–31
/// from 0x44C, 32–45 from 0x4B0, 46–76 from 0x5DC (`AVStrength` 0x3E8, `AVBarter`
/// 0x4B0, `AVDamageThreshold` 0x5FA)].
pub fn avif_form(code: u16) -> Option<u32> {
    let c = code as u32;
    Some(match code {
        0..=4 => 0x514 + c,
        5..=11 => 0x3E8 + c - 5,
        12..=31 => 0x44C + c - 12,
        32..=45 => 0x4B0 + c - 32,
        46..=76 => 0x5DC + c - 46,
        _ => return None,
    })
}

/// The code [`Game::aid_preview`] gives a Limb Condition effect (Doctor's Bag, Hydra),
/// which restores every limb and names no actor value: not an actor value, so that the
/// card does not write it as the first limb's ("Head +54", #9272).
pub const ALL_LIMBS: u16 = u16::MAX;

/// The card's name for [`ALL_LIMBS`]: our own words (LEGAL.md); a setting or shown text
/// of the masters naming every limb would come first, none was looked for without the
/// game data [hypothesis: what the original's card writes is not captured; observer check
/// 9272-doctors-bag-effect-text].
pub const ALL_LIMBS_LABEL: &str = "Limbs";

/// A whole number as the page writes it.
pub fn whole(v: f64) -> String {
    format!("{}", v.round() as i64)
}

/// One change an effect makes: the value's short name, the amount, and whether it is
/// written with a minus: the base effect is detrimental (MGEF flag "Detrimental"), or,
/// for a value that grows, is not ([`crate::aid::written_minus`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub value: String,
    pub amount: f64,
    pub detrimental: bool,
}

/// The changes of one source, as the EFF list writes them: "Speech +2, Melee Weap. +2"
/// [observed: the owner's EFF screenshot of the Vault Jumpsuit, whose enchantment adds 2
/// to Speech and 2 to Melee Weapons; the short names are the AVIF records' ANAM;
/// hypothesis: a detrimental effect is written with a minus].
pub fn changes_text(changes: &[Change]) -> String {
    changes
        .iter()
        .map(|c| {
            let sign = if c.detrimental { '-' } else { '+' };
            format!("{} {sign}{}", c.value, whole(c.amount.abs()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl Game<'_> {
    /// An actor value's short name (its AVIF's ANAM), else its name (FULL), else the
    /// rules' name for it.
    pub fn av_short_name(&self, code: u16) -> String {
        if code == ALL_LIMBS {
            return ALL_LIMBS_LABEL.to_string();
        }
        let info = avif_form(code).and_then(|id| self.data.actor_value_infos.get(&FormId(id)));
        let pick = |t: &str| Some(t.to_string()).filter(|t| !t.trim().is_empty());
        info.and_then(|i| pick(&i.short_name).or_else(|| pick(&i.name)))
            .unwrap_or_else(|| crate::functions::AV_NAMES.get(code as usize).map_or_else(String::new, |n| n.to_string()))
    }

    /// The changes of an enchantment or other magic item: each effect whose base effect
    /// is a Value Modifier, its magnitude and actor value, and whether it is detrimental
    /// [hypothesis, as the Pip-Boy's EFF list reads them].
    pub fn magic_changes(&self, item: FormId) -> Vec<Change> {
        self.changes_of(item, &[])
    }

    /// Whether each effect of a magic item (in its EFID order) holds for `actor` now: its
    /// conditions pass with `actor` as subject and target, by the game's own check
    /// ([`Game::conditions_pass`], the one that holds a worn enchantment's effect inactive
    /// and keeps it off the STATS page's EFF list, #2495). Empty for a form with no effects.
    pub fn effects_holding(&mut self, actor: FormId, item: FormId) -> Vec<bool> {
        let data = self.data;
        let base = self.unclone(item);
        let Some(list) = data.effect_items.get(&base) else { return Vec::new() };
        list.iter()
            .enumerate()
            .map(|(index, e)| e.conditions.is_empty() || self.conditions_pass(&e.conditions, Some(actor), Some(actor), &format!("{} effect {index} (card)", data.name(base))))
            .collect()
    }

    /// [`Game::magic_changes`] less the effects whose conditions fail for `actor` now
    /// ([`Game::effects_holding`]): the glasses' Perception +2 only with Four Eyes
    /// [hypothesis: the original's card hides them, #8387; docs/spec-notes/pipboy.md §5].
    pub fn magic_changes_for(&mut self, actor: FormId, item: FormId) -> Vec<Change> {
        let holding = self.effects_holding(actor, item);
        self.changes_of(item, &holding)
    }

    /// The changes of the effects that hold (`holding[i]`; an effect past its end holds).
    fn changes_of(&self, item: FormId, holding: &[bool]) -> Vec<Change> {
        let Some(list) = self.data.effect_items.get(&self.unclone(item)) else { return Vec::new() };
        list.iter()
            .enumerate()
            .filter(|(i, _)| holding.get(*i).copied().unwrap_or(true))
            .filter_map(|(_, e)| {
                let m = self.magic_effect_def(e.effect)?;
                let code = (m.archetype == ARCHETYPE_VALUE_MODIFIER).then(|| e.actor_value.or(m.actor_value)).flatten()?;
                Some(Change { value: self.av_short_name(code), amount: f64::from(e.magnitude), detrimental: crate::aid::written_minus(code, m.has(MagicEffectDef::DETRIMENTAL)) })
            })
            .collect()
    }

    /// The effect line of an item's card for `actor`: an aid item's changes as taking it
    /// would make them ([`Game::aid_preview`]), else its enchantment's (apparel's EITM)
    /// whose conditions pass for `actor` now ([`Game::magic_changes_for`], #8387)
    /// [hypothesis: the Pip-Boy's EFFECTS line]; "" for an item that changes nothing.
    pub fn item_effect_text(&mut self, actor: FormId, item: FormId) -> String {
        if self.data.effect_items.contains_key(&self.unclone(item)) {
            let lines = self.aid_preview(actor, item);
            let changes: Vec<Change> = lines.into_iter().filter(|(_, a)| a.abs() >= 0.5).map(|(code, a)| Change { value: self.av_short_name(code), amount: a.abs(), detrimental: a < 0.0 }).collect();
            if !changes.is_empty() {
                return changes_text(&changes);
            }
        }
        let ench = (self.data.sig(self.unclone(item)) == Some(*b"ARMO"))
            .then(|| self.object_effect(item))
            .flatten()
            .filter(|e| self.data.enchantment_types.get(e) == Some(&crate::abilities::ENCHANTMENT_APPAREL));
        ench.map(|e| changes_text(&self.magic_changes_for(actor, e))).unwrap_or_default()
    }
}
