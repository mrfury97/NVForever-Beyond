//! What `nvse_jip11` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use fnv_sim::FormId;

/// What this batch keeps, for the session [hypothesis: JIP's base-form changes are not
/// saved; the pages say nothing].
#[derive(Debug, Default)]
pub struct Jip11State {
    /// ForceActorDetectionValue: the actor's value, and whether it is a modifier.
    pub forced_detection: BTreeMap<FormId, (f64, bool)>,
    /// The light level at each actor the last detection round measured (0-100).
    pub light: BTreeMap<FormId, f64>,
    /// The player's breath left, seconds, and whether under water (the engine writes it).
    pub player_breath: Option<(f32, bool)>,
    /// SetActorDiveBreath's seconds, for the engine to take.
    pub set_breath: Option<f32>,
    /// ResetFallTime's actors, for the engine to take.
    pub fall_resets: BTreeSet<FormId>,
    /// Engine-reported remaining fall time in seconds, by actor (GetFallTimeRemaining).
    pub fall_time_remaining: BTreeMap<FormId, f32>,
    /// SetActorUnarmedEffect's effects, by the actor base that supplies its effects.
    pub unarmed: BTreeMap<FormId, FormId>,
    /// RemoveNthEffect's removed entries, by magic item: record indices.
    pub removed_effects: BTreeMap<FormId, BTreeSet<usize>>,
    /// Whether the last hit on each actor got through its DT (GetArmourPenetrated).
    pub penetrated: BTreeMap<FormId, bool>,
    /// SetBaseFactionRank's ranks, by (the base that supplies the factions, faction).
    pub base_ranks: BTreeMap<(FormId, FormId), i8>,
    /// SetHardcoreStageEffect's effects, by stage record (`None`: no effect).
    pub stage_effects: BTreeMap<FormId, Option<FormId>>,
    /// SetConditionDamagePenalty's multiplier.
    pub condition_penalty: Option<f32>,
    /// [design] Active Project Nevada gameplay override, independent of JIP readback.
    pub pn_condition_penalty: Option<f32>,
}

impl Game<'_> {
    /// The light level at the player (0-100) at this detection round, for
    /// player.GetActorLightAmount. The engine measures it every round, NPCs about or not:
    /// [`Game::detect`] records it only where an NPC measures the player, which left it 0
    /// alone, or what the last cell's watchers saw (#7045).
    pub fn set_player_light(&mut self, light: f64) {
        self.other.jip11.light.insert(FormId::PLAYER_REF, light);
    }

    /// The detection value of `target` as ForceActorDetectionValue leaves it: the forced
    /// value, or the value plus the modifier [documented].
    pub fn forced_detection(&self, target: FormId, value: f64) -> f64 {
        match self.other.jip11.forced_detection.get(&target) {
            Some(&(v, true)) => value + v,
            Some(&(v, false)) => v,
            None => value,
        }
    }

    /// The record indices of a magic item's effects RemoveNthEffect left, in order.
    pub fn effect_indices(&self, item: FormId) -> Vec<usize> {
        let n = self.data.effect_items.get(&self.unclone(item)).map_or(0, Vec::len);
        let gone = self.other.jip11.removed_effects.get(&item);
        (0..n).filter(|i| !gone.is_some_and(|g| g.contains(i))).collect()
    }

    /// Whether RemoveNthEffect took a magic item's record entry `index` away.
    pub fn effect_removed(&self, item: FormId, index: usize) -> bool {
        self.other.jip11.removed_effects.get(&item).is_some_and(|g| g.contains(&index))
    }

    /// Base faction rank override for the actor base `source` (the one supplying the
    /// factions) in `faction`: JIP's session-only `SetBaseFactionRank` first, then
    /// saved `SetFactionRank` (`FormChanges::base_faction_ranks`).
    pub fn base_rank_override(&self, source: FormId, faction: FormId) -> Option<i8> {
        self.other.jip11.base_ranks
            .get(&(source, faction))
            .or_else(|| self.forms.base_faction_ranks.get(&source).and_then(|m| m.get(&faction)))
            .copied()
    }

    /// Base faction rank overrides for the actor base `source`: saved `SetFactionRank`
    /// entries merged with session-only `SetBaseFactionRank` (session wins on duplicates).
    pub fn base_rank_overrides(&self, source: FormId) -> Vec<(FormId, i8)> {
        let mut merged: BTreeMap<FormId, i8> = self.forms.base_faction_ranks.get(&source).cloned().unwrap_or_default();
        for (&(_, f), &r) in self.other.jip11.base_ranks.range((source, FormId(0))..=(source, FormId(u32::MAX))) {
            merged.insert(f, r);
        }
        merged.into_iter().collect()
    }

    /// A hardcore stage's effect: SetHardcoreStageEffect's, else the record's.
    pub fn stage_spell(&self, stage: FormId, record: FormId) -> Option<FormId> {
        self.other.jip11.stage_effects.get(&stage).copied().unwrap_or(Some(record))
    }
}

impl Game<'_> {
    /// The unarmed effect SetActorUnarmedEffect gave the actor base `source`, if any.
    pub fn unarmed_override(&self, source: FormId) -> Option<FormId> {
        self.other.jip11.unarmed.get(&source).copied()
    }
}
