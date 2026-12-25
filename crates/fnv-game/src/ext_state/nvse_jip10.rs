//! What `nvse_jip10` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use crate::game::InstKey;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// The first variable index AddScriptVariable gives: past any script's own (the indices
/// are a u16 and scripts declare far fewer) [hypothesis: the original's numbering is its
/// own; scripts reach the variables only by name].
pub const ADDED_VAR_BASE: u16 = 0x8000;

/// The part of `nvse_jip10::Jip10State` a save keeps (`GameSnapshot::jip10`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Jip10Saved {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub added_vars: BTreeMap<FormId, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<FormId, BTreeMap<u8, BTreeMap<u8, XVal>>>,
}

impl Jip10Saved {
    pub fn is_empty(&self) -> bool {
        self.added_vars.is_empty() && self.extra.is_empty()
    }
}

/// What this batch keeps. `added_vars` and `extra` are saved with the game
/// [documented: AddScriptVariable, "saved with the game"; Extra Data Functions (JIP), "saved
/// in the game and persists with the reference"]; the rest lasts the session
/// [documented: AddRefMapMarker's markers are removed on load; hypothesis for the others].
#[derive(Debug, Default)]
pub struct Jip10State {
    /// SetObjectiveText's texts, by (quest, objective).
    pub objective_texts: BTreeMap<(FormId, i32), String>,
    /// The objectives' target lists Add/Remove/SetObjectiveNthTarget changed.
    pub objective_targets: BTreeMap<(FormId, i32), Vec<FormId>>,
    /// AddScriptVariable's names, by script, in the order added (index
    /// `ADDED_VAR_BASE + place`); a removed one leaves an empty name so the others keep
    /// their indices.
    pub added_vars: BTreeMap<FormId, Vec<String>>,
    /// SetScriptDisabled's scripts.
    pub disabled_scripts: BTreeSet<FormId>,
    /// SetScriptEventDisabled's blocks, by reference or base form: the block codes.
    pub disabled_events: BTreeMap<FormId, BTreeSet<u16>>,
    /// FakeScriptEvent is running a block: the disabled blocks run [documented: "not
    /// affected by SetScriptEventDisabled"].
    pub faking: bool,
    /// SetRefExtraData's values: reference -> owning mod index -> slot 0-19 -> value.
    pub extra: BTreeMap<FormId, BTreeMap<u8, BTreeMap<u8, XVal>>>,
    /// AddRefMapMarker's references, for the map.
    pub map_markers: BTreeSet<FormId>,
}

impl Game<'_> {
    /// An objective's target references: the scripts' list, else the record's (QSTA)
    /// in record order.
    pub fn objective_targets(&self, quest: FormId, objective: i32) -> Vec<FormId> {
        if let Some(t) = self.other.jip10.objective_targets.get(&(quest, objective)) {
            return t.clone();
        }
        self.data.quests.get(&quest).and_then(|q| q.objectives.get(&objective)).map(|o| o.targets.iter().filter_map(|t| t.target).collect()).unwrap_or_default()
    }

    /// Whether the scripts changed an objective's target list.
    pub fn objective_targets_changed(&self, quest: FormId, objective: i32) -> bool {
        self.other.jip10.objective_targets.contains_key(&(quest, objective))
    }

    /// The index AddScriptVariable gave `name` in `script`, if it did.
    pub fn added_var_index(&self, script: FormId, name: &str) -> Option<u16> {
        let names = self.other.jip10.added_vars.get(&script)?;
        names.iter().position(|n| !n.is_empty() && n.eq_ignore_ascii_case(name)).map(|i| ADDED_VAR_BASE + i as u16)
    }

    /// Whether a script's blocks are not to run: SetScriptDisabled's script, or the
    /// event's block switched off for the instance's reference or its base
    /// (SetScriptEventDisabled), unless FakeScriptEvent runs it.
    ///
    /// Asked before every block run of every script, so the forms to check are a pair in
    /// place, not a vector: once a mod had switched off any one event, each run of any
    /// script allocated one [observed: 2026-12-12, the script profiler, 244-plugin load
    /// order: scripts average 2.1 ms a frame, some run 186 times a frame; that this was a
    /// visible part is a hypothesis].
    pub fn script_blocked(&self, key: InstKey, script: FormId, event: u16) -> bool {
        let j = &self.other.jip10;
        if j.disabled_scripts.contains(&script) {
            return true;
        }
        if j.faking || j.disabled_events.is_empty() {
            return false;
        }
        let pair: [FormId; 2];
        let forms: &[FormId] = match key {
            InstKey::Ref { reference } => {
                pair = [reference, crate::functions::base_of(self, reference).unwrap_or(reference)];
                &pair
            }
            InstKey::Item { item, .. } => {
                pair = [item, item];
                &pair[..1]
            }
            _ => &[],
        };
        forms.iter().any(|f| j.disabled_events.get(f).is_some_and(|e| e.contains(&event)))
    }
}

impl Game<'_> {
    /// An objective's display text: SetObjectiveText's, else the record's (NNAM).
    pub fn objective_text(&self, quest: FormId, objective: i32) -> Option<String> {
        if let Some(t) = self.other.jip10.objective_texts.get(&(quest, objective)) {
            return Some(t.clone());
        }
        self.data.quests.get(&quest)?.objectives.get(&objective)?.text.clone()
    }

    /// The name AddScriptVariable gave `index` in `script`, if that slot is active.
    pub fn added_var_name(&self, script: FormId, index: u16) -> Option<&str> {
        let slot = usize::from(index.checked_sub(ADDED_VAR_BASE)?);
        self.other.jip10.added_vars.get(&script)?.get(slot).filter(|n| !n.is_empty()).map(String::as_str)
    }

    /// The save's part of this batch.
    pub fn jip10_saved(&self) -> Jip10Saved {
        let j = &self.other.jip10;
        Jip10Saved { added_vars: j.added_vars.clone(), extra: j.extra.clone() }
    }

    /// A save's part of this batch back.
    pub fn restore_jip10(&mut self, s: &Jip10Saved) {
        let j = &mut self.other.jip10;
        j.added_vars = s.added_vars.clone();
        j.extra = s.extra.clone();
        j.map_markers.clear();
    }
}
