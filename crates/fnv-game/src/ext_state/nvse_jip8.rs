//! What `nvse_jip8` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use serde_json::Value as Json;
use fnv_sim::FormId;
use std::collections::HashMap;

/// What this batch keeps for the session (nothing is saved [hypothesis]; the
/// SetExcludedCombatActions page says its effect "is reset upon loading a game"
/// [documented]).
#[derive(Debug, Default)]
pub struct Jip8State {
    /// SetExcludedCombatActions' masks, by actor reference.
    pub excluded_combat: HashMap<FormId, u32>,
    /// SetBaseEffectFlag's flags, by base effect (`Game::base_effect_flags`).
    pub base_effect_flags: HashMap<FormId, u32>,
    /// SetBaseEffectScript's scripts, by base effect.
    pub base_effect_scripts: HashMap<FormId, FormId>,
    /// AddBaseEffectListEffect's and RemoveBaseEffectListEffect's lists, by base actor
    /// (`Game::actor_effects`).
    pub actor_effects: HashMap<FormId, Vec<FormId>>,
    /// SetWaterFormEffect's effects, by water (`None`: none) (`Game::water_effect`).
    pub water_effects: HashMap<FormId, Option<FormId>>,
}

pub fn json_form(v: Option<&Json>) -> Option<FormId> {
    v.and_then(Json::as_str).and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()).filter(|&f| f != 0).map(FormId)
}

pub fn as_ref(v: Option<XVal>) -> Option<FormId> {
    match v? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(r)),
        _ => None,
    }
}

impl Game<'_> {
    /// A base actor's actor effects (SPLO), the record's last first [observed: jip8,
    /// the Super Mutant's two in reverse record order], AddBaseEffectListEffect's and
    /// RemoveBaseEffectListEffect's changes first.
    pub fn actor_effects(&self, base: FormId) -> Vec<FormId> {
        if let Some(v) = self.other.jip8.actor_effects.get(&base) {
            return v.clone();
        }
        let mut v: Vec<FormId> = self.data.record_all(base, "SPLO").into_iter().filter_map(|v| json_form(Some(v))).collect();
        v.reverse();
        let src = self.data.base_template_source(base, |d| d.template_spells);
        for s in self.added_base_spells(Some(base), Some(src)) {
            if !v.contains(&s) {
                v.push(s);
            }
        }
        v
    }

    /// A base effect's flags (MGEF DATA), SetBaseEffectFlag's change first; follows
    /// `TempCloneForm` clones while keeping post-clone edits on the original isolated.
    pub fn base_effect_flags(&self, mgef: FormId) -> u32 {
        if let Some(&f) = self.other.jip8.base_effect_flags.get(&mgef) {
            return f;
        }
        let base = self.unclone(mgef);
        self.data.magic_effects.get(&base).map_or(0, |m| m.flags)
    }

    /// A script-type base effect's associated script (MGEF DATA), SetBaseEffectScript's
    /// change first; `None` for non-script base effects or non-MGEF forms.
    pub fn base_effect_script(&self, mgef: FormId) -> Option<FormId> {
        let base = self.unclone(mgef);
        let def = self.data.magic_effects.get(&base)?;
        if def.archetype != crate::data::ARCHETYPE_SCRIPT {
            return None;
        }
        if let Some(&s) = self.other.jip8.base_effect_scripts.get(&mgef) {
            return Some(s);
        }
        def.script
    }

    /// Canonical session view of a base effect (MGEF), overlaying live
    /// `SetBaseEffectFlag` and `SetBaseEffectScript` changes and `TempCloneForm` clones.
    pub fn magic_effect_def(&self, mgef: FormId) -> Option<crate::data::MagicEffectDef> {
        let base = self.unclone(mgef);
        let mut def = self.data.magic_effects.get(&base)?.clone();
        def.flags = self.base_effect_flags(mgef);
        def.script = self.base_effect_script(mgef);
        Some(def)
    }

    /// Canonical session view of an ingestible (ALCH), overlaying live `ENIT` flags
    /// (`SetIngestibleFlag`, `SetEffectFlag`), `addiction_chance` (`SetAddictionChance`),
    /// `withdrawal_effect` (`SetAddictionEffect`), `sound_consume`
    /// (`SetIngestibleConsumeSound`), `value`, and `ETYP` (`SetEquipType`) changes.
    pub fn ingestible_def(&self, item: FormId) -> Option<crate::data::IngestibleDef> {
        let base = self.unclone(item);
        if self.data.sig(base) != Some(*b"ALCH") {
            return None;
        }
        let mut def = self.data.ingestibles.get(&base).cloned().unwrap_or_else(|| crate::data::IngestibleDef {
            equip_type: self.data.record_field(base, "ETYP", "").and_then(Json::as_i64).unwrap_or(-1),
            ..crate::data::IngestibleDef::default()
        });
        if let Some(XVal::Num(f)) = self.field_overrides.get(&(item, "ENIT/flags".into())) {
            def.flags = *f as u8;
        }
        if let Some(XVal::Num(c)) = self.field_overrides.get(&(item, "ENIT/addiction_chance".into())) {
            def.addiction_chance = *c as f32;
        }
        if let Some(v) = self.field_overrides.get(&(item, "ENIT/withdrawal_effect".into())) {
            def.withdrawal = as_ref(Some(v.clone()));
        }
        if let Some(v) = self.field_overrides.get(&(item, "ENIT/sound_consume".into())) {
            def.consume_sound = as_ref(Some(v.clone()));
        }
        if let Some(XVal::Num(e)) = self.field_overrides.get(&(item, "ETYP/".into())) {
            def.equip_type = *e as i64;
        }
        if let Some(XVal::Num(v)) = self.field_overrides.get(&(item, "ENIT/value".into())) {
            def.value = *v as i32;
        }
        Some(def)
    }

    /// An actor effect's SPIT type (0 Actor Effect .. 10 Addiction), following
    /// `TempCloneForm` clones.
    pub fn spell_type(&self, spell: FormId) -> Option<i64> {
        let base = self.unclone(spell);
        self.data.spell_types.get(&base).copied()
    }

    /// An actor effect's SPIT flags byte, `SetEffectFlag`'s change first; follows
    /// `TempCloneForm` clones while keeping post-clone edits on the original isolated.
    pub fn spell_flags(&self, spell: FormId) -> u8 {
        let base = self.unclone(spell);
        if self.data.sig(base) != Some(*b"SPEL") {
            return 0;
        }
        if let Some(XVal::Num(f)) = self.field_overrides.get(&(spell, "SPIT/flags".into())) {
            return *f as u8;
        }
        self.data.spell_flags.get(&base).copied().unwrap_or(0)
    }

    /// Whether a magic item's area effects ignore line of sight: true for non-spells or
    /// spells with live SPIT bit 4 ("Area Effect Ignores LOS").
    pub fn spell_ignores_los(&self, item: FormId) -> bool {
        self.spell_type(item).is_none() || self.spell_flags(item) & crate::area_effects::SPELL_AREA_IGNORES_LOS != 0
    }
}

impl Game<'_> {
    /// A water's actor effect (XNAM), SetWaterFormEffect's change first.
    pub fn water_effect(&self, water: FormId) -> Option<FormId> {
        match self.other.jip8.water_effects.get(&water) {
            Some(&e) => e,
            None => self.data.water_effects.get(&water).copied(),
        }
    }

    /// A field of the part of body-part data `bptd` whose type (BPND part_type) is
    /// `part`: its name (BPTN) or limb replacement model (NAM1), the session's change
    /// first; `None` when the record has no such part. A part's subrecords start with
    /// BPTN or BPNN [documented: xEdit BPTD, schema combat.json].
    pub fn body_part_text(&self, bptd: FormId, part: i64, sub: &str) -> Option<String> {
        if let Some(XVal::Str(s)) = self.field_overrides.get(&(bptd, format!("BPTD#{part}/{sub}"))) {
            // Only for a part the record has.
            return self.body_part_group(bptd, part).map(|_| s.clone());
        }
        let group = self.body_part_group(bptd, part)?;
        Some(group.iter().find(|(s, _)| s == sub.as_bytes()).and_then(|(_, v)| v.as_str()).unwrap_or_default().to_string())
    }

    /// The subrecords of one part of body-part data, BPTN (or BPNN) to the next.
    pub fn body_part_group(&self, bptd: FormId, part: i64) -> Option<Vec<([u8; 4], &Json)>> {
        let subs = self.data.record_fields.get(&bptd)?;
        let mut group: Vec<([u8; 4], &Json)> = Vec::new();
        let mut named = false;
        let mut found = false;
        for (sig, v) in subs {
            match sig {
                b"BPTN" => {
                    if found {
                        break;
                    }
                    group.clear();
                    named = true;
                }
                b"BPNN" if !named => {
                    if found {
                        break;
                    }
                    group.clear();
                }
                b"BPNN" => named = false,
                b"BPND" => found = v.get("part_type").and_then(Json::as_i64) == Some(part),
                _ => {}
            }
            group.push((*sig, v));
        }
        found.then_some(group)
    }
}
