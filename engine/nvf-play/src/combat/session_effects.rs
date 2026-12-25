//! Ammunition effects and weapon mod effects with the session's script changes over the
//! records (#9205; docs/spec-notes/ext-one111.md §4): One111's
//! `SetAmmoEffectTraitNumericAlt`, `SetWeaponItemModEffectAlt`, `SetWeaponItemModValue2`
//! and JIP LN's setters of the same fields. Like [`super::projectile_launch`], this reads
//! the `Game` and never writes into `CombatForms`.
use fnv_combat::data::{AmmoEffect, WeaponMod, WeaponStats};
use fnv_combat::CombatForms;
use fnv_sim::FormId;

/// The effects `ids` names: an effect a script changed with its session traits (its
/// record's name kept), every other one as its record [design]. One111's extra effect
/// types (6–9) have no combat kind and do nothing here (ext-one111.md §4).
pub(crate) fn ammo_effects(forms: &CombatForms, ids: &[FormId], game: Option<&fnv_game::Game<'_>>) -> Vec<AmmoEffect> {
    ids.iter()
        .filter_map(|&id| {
            let record = forms.ammo_effects.get(&id);
            match game.and_then(|g| g.ammo_effect_change(id)) {
                Some(t) => {
                    let mut e = AmmoEffect::from_numeric(t.effect_type, t.operation, t.value);
                    if let Some(r) = record {
                        (e.edid, e.name) = (r.edid.clone(), r.name.clone());
                    }
                    Some(e)
                }
                None => record.cloned(),
            }
        })
        .collect()
}

/// `w` (the record's unmodded figures) with the mod slots a script changed: each changed
/// field replaces the record's, a slot the record lacks is added [design].
pub(crate) fn apply_mod_changes(game: Option<&fnv_game::Game<'_>>, weapon: FormId, w: &mut WeaponStats) {
    let Some(game) = game else { return };
    for ch in game.weapon_mod_changes(weapon) {
        let i = match w.mods.iter().position(|m| m.slot == ch.slot) {
            Some(i) => i,
            None => {
                w.mods.push(WeaponMod { slot: ch.slot, item: None, effect: None, value_a: 0.0, value_b: 0.0 });
                w.mods.len() - 1
            }
        };
        let m = &mut w.mods[i];
        if let Some(e) = ch.effect {
            m.effect = Some(e);
        }
        if let Some(a) = ch.value_a {
            m.value_a = a;
        }
        if let Some(b) = ch.value_b {
            m.value_b = b;
        }
    }
}

/// The weapon `id` with the mods `mods` names on, its mod slots as the session has them.
pub(crate) fn modded(forms: &CombatForms, id: FormId, mods: u8, game: Option<&fnv_game::Game<'_>>) -> Option<WeaponStats> {
    let base = forms.weapons.get(&id)?;
    if mods == 0 {
        return Some(base.clone());
    }
    let mut w = base.clone();
    apply_mod_changes(game, id, &mut w);
    Some(w.modded(mods))
}
