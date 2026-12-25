//! Script changes to ammunition effects and weapon mod effects as combat reads them
//! (#9205; docs/spec-notes/ext-one111.md §4).
//!
//! One111's `SetAmmoEffectTraitNumericAlt`, `SetWeaponItemModEffectAlt` and
//! `SetWeaponItemModValue2` (and JIP LN's `SetAmmoEffectTraitNumeric`,
//! `SetWeaponItemModEffect`, `SetWeaponItemModValue`, which write the same fields) store
//! their changes in the session's field overrides. Combat builds its figures from the
//! records (`fnv_combat::data`); these two queries tell it which effects a script changed,
//! so it can take the change where one is set and the record otherwise [design].

use crate::game::Game;
use crate::ext_state::nvse_jip7::AmmoEffectTraits;
use fnv_sim::FormId;
use fnv_script::vm::XVal;

/// One weapon mod slot's script changes: `None` where no script changed that field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponModChange {
    /// 1, 2 or 3.
    pub slot: u8,
    /// The effect by the name combat matches on (`fnv_combat::data::WeaponStats::modded`):
    /// the schema's WeaponModEffect name for 0–16 [documented: the Layer 1 schema,
    /// objects.json], the number as text for One111's further codes 17–26, which combat
    /// does not apply [hypothesis: their meaning is not written down here].
    pub effect: Option<String>,
    /// DNAM "Value A - Mod N" (SetWeaponItemModValue).
    pub value_a: Option<f32>,
    /// DNAM "Value B - Mod N" (SetWeaponItemModValue2).
    pub value_b: Option<f32>,
}

impl WeaponModChange {
    /// Whether a script changed any field of this slot.
    pub fn any(&self) -> bool {
        self.effect.is_some() || self.value_a.is_some() || self.value_b.is_some()
    }
}

/// The name of WEAP DNAM mod effect `code` [documented: the Layer 1 schema,
/// schemas/fnv/objects.json `WeaponModEffect`, 0–16]; One111's further codes 17–26 as
/// their number (no name known; combat leaves them unapplied).
pub fn weapon_mod_effect_name(code: u32) -> String {
    const NAMES: [&str; 17] = [
        "None",
        "Increase Weapon Damage",
        "Increase Clip Capacity",
        "Decrease Spread",
        "Decrease Weight",
        "Regenerate Ammo (shots)",
        "Regenerate Ammo (seconds)",
        "Decrease Equip Time",
        "Increase Rate of Fire",
        "Increase Projectile Speed",
        "Increase Max. Condition",
        "Silence",
        "Split Beam",
        "VATS Bonus",
        "Increase Zoom",
        "Unknown 15",
        "Suppressor",
    ];
    NAMES.get(code as usize).map_or_else(|| code.to_string(), |s| (*s).to_string())
}

fn num(v: &XVal) -> Option<f64> {
    match v {
        XVal::Num(n) if n.is_finite() => Some(*n),
        _ => None,
    }
}

impl Game<'_> {
    /// The override of `key` on `form`, else on the form it is a clone of.
    fn combat_override(&self, form: FormId, key: &str) -> Option<&XVal> {
        let key = key.to_string();
        self.field_overrides.get(&(form, key.clone())).or_else(|| self.field_overrides.get(&(self.unclone(form), key)))
    }

    /// An ammunition effect's traits when a script changed any of them (type, operation,
    /// value: `SetAmmoEffectTraitNumeric[Alt]`), the unchanged ones from the record;
    /// `None` when no script changed it, so combat keeps the record's effect [design].
    pub fn ammo_effect_change(&self, effect: FormId) -> Option<AmmoEffectTraits> {
        let changed = ["type", "operation", "value"].iter().any(|k| self.combat_override(effect, &format!("DATA/{k}")).is_some());
        if changed { self.ammo_effect_traits(effect) } else { None }
    }

    /// The weapon mod slots (1–3) of `weapon` a script changed, each with only the fields
    /// it changed (`SetWeaponItemModEffect[Alt]`, `SetWeaponItemModValue`,
    /// `SetWeaponItemModValue2`); empty when none was.
    pub fn weapon_mod_changes(&self, weapon: FormId) -> Vec<WeaponModChange> {
        if self.data.sig(self.unclone(weapon)) != Some(*b"WEAP") {
            return Vec::new();
        }
        (1u8..=3)
            .map(|slot| {
                let effect = self.combat_override(weapon, &format!("DNAM/effect_mod{slot}")).and_then(|v| match v {
                    XVal::Str(s) => Some(s.clone()),
                    v => num(v).filter(|n| *n >= 0.0).map(|n| weapon_mod_effect_name(n.trunc() as u32)),
                });
                let value = |field: &str| self.combat_override(weapon, &format!("DNAM/{field}{slot}")).and_then(num).map(|n| n as f32);
                WeaponModChange { slot, effect, value_a: value("value_a_mod"), value_b: value("value_b_mod") }
            })
            .filter(WeaponModChange::any)
            .collect()
    }
}
