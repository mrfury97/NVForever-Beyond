//! Live engine bridge for Code Mods 0.2 Phase 2C (`content`, `ai-patrols`,
//! and `dialogue-audio`).
//!
//! Connects `fnv_codemod::Host` to `SimState` (`FormStore`), `Game` (`GameData`,
//! `Companions`), `CombatForms`, `fnv_ai::Ai`, `DialogueMenu`, `activate`,
//! `voice`, `AudioOut`, and `engine/nvforever` (`codemod_content`, `lips`).

use bevy::prelude::*;
use fnv_codemod::modifiers::{BlendMode, LayerName, OwnerScope};
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2c::{
    ActivatorTarget, AiOrderSpec, DialogueCheck, DialogueChoice, DialogueResponse, DialogueTarget,
    EncounterSpawnerSpec, FormLayerPatch, Phase2cAction, Phase2cCommand, Phase2cHost,
    RuntimeFormKind, RuntimeFormSpec, SpawnRefSpec, CODEMOD_RUNTIME_FORM_BASE,
    CODEMOD_RUNTIME_FORM_END,
};
use fnv_codemod::ScopeEvent;
use fnv_save::{RuntimeFormBinding, RuntimeFormsSection};
use fnv_sim::forms::{BaseData, BaseForm, Entry, Item, ItemKind, LeveledEntry};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

/// One active `.glb`/`.gltf`/`procedural:*` model swap or runtime world object visual
/// consumed by `engine/nvforever/src/codemod_content.rs`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelVisualEntry {
    pub mod_id: String,
    pub model_asset: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}

/// Active layered model swap for a base form (`form_id -> (mod_id, model_asset)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormModelSwap {
    pub mod_id: String,
    pub model_asset: String,
}

/// Active custom `[E]` activator prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivatorPromptEntry {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub target: ActivatorTarget,
    pub prompt_text: String,
    pub verb: String,
}

/// Active programmatic dialogue root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogueRootEntry {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub target: DialogueTarget,
    pub node_id: String,
    pub greeting: String,
    pub choices: Vec<DialogueChoice>,
}

/// One choice in an open programmatic dialogue menu, with pre-evaluated check state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvaluatedDialogueChoice {
    pub id: String,
    pub label: String,
    pub check_passed: bool,
    pub has_check: bool,
    pub goodbye: bool,
}

/// Live programmatic dialogue conversation currently displayed in `DialogueMenu`.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveCodemodDialogue {
    pub owner_mod_id: String,
    pub root_token: Option<u64>,
    pub npc: u32,
    pub speaker_name: String,
    pub node_id: String,
    pub line_text: Option<String>,
    pub line_remaining: f32,
    pub choices: Vec<EvaluatedDialogueChoice>,
    pub selected: usize,
    pub close_after_line: bool,
}

/// Pending voice line + subtitle + PCM jaw-motion envelope request.
#[derive(Clone, Debug, PartialEq)]
pub struct CodemodVoiceRequest {
    pub owner_mod_id: String,
    pub actor: u32,
    pub text: String,
    pub audio_asset: Option<String>,
    pub duration_secs: f32,
}

/// Active subtitle + PCM jaw-motion state for a spoken `say-line` or dialogue response.
#[derive(Clone, Debug)]
pub struct ActiveCodemodVoice {
    pub owner_mod_id: String,
    pub actor: u32,
    pub text: String,
    pub elapsed: f32,
    pub duration: f32,
    /// Normalized 0.0..=1.0 amplitude envelope sampled at ~30 Hz for jaw lip-sync fallback.
    pub envelope: Vec<f32>,
}

impl ActiveCodemodVoice {
    pub fn jaw_open(&self) -> f32 {
        if self.duration <= 0.0 || self.elapsed >= self.duration {
            return 0.0;
        }
        if self.envelope.is_empty() {
            // Smooth synthetic speech cadence fallback when no PCM audio asset was provided.
            let t = self.elapsed;
            return ((t * 14.0).sin().abs() * 0.55 + (t * 7.3).cos().abs() * 0.25).clamp(0.0, 0.85);
        }
        let frac = (self.elapsed / self.duration).clamp(0.0, 0.999);
        let idx = ((frac * self.envelope.len() as f32) as usize).min(self.envelope.len() - 1);
        self.envelope[idx].clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
struct FormLayerEntry {
    owner: OwnerScope,
    load_ordinal: usize,
    name: LayerName,
    priority: i32,
    weight: f32,
    mode: BlendMode,
    patch: FormLayerPatch,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct RuntimeFormRecord {
    owner: OwnerScope,
    token: HandleToken,
    form_id: u32,
    spec: RuntimeFormSpec,
}

#[derive(Clone, Debug)]
struct SpawnedRefRecord {
    owner: OwnerScope,
    token: HandleToken,
    ref_id: u32,
    world_ref_id: Option<u32>,
    spec: SpawnRefSpec,
}

#[derive(Clone, Debug)]
struct LeveledInjectionRecord {
    owner: OwnerScope,
    token: HandleToken,
    is_actor: bool,
    list_id: u32,
    target_id: u32,
    level: u16,
    count: u16,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct AiOrderRecord {
    owner: OwnerScope,
    token: HandleToken,
    actor: u32,
    order: AiOrderSpec,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct EncounterSpawnerRecord {
    owner: OwnerScope,
    token: HandleToken,
    spec: EncounterSpawnerSpec,
    spawned_refs: Vec<u32>,
    cooldown: f32,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct StatLayerEntry {
    write_order: u64,
    owner: OwnerScope,
    load_ordinal: usize,
    name: LayerName,
    priority: i32,
    weight: f32,
    mode: BlendMode,
    value: u8,
}

/// Maximum queued `say-line` voice requests retained before oldest eviction [design].
pub const MAX_PENDING_VOICES: usize = 32;
/// Maximum simultaneous active codemod voice overlays [design].
pub const MAX_ACTIVE_VOICES: usize = 64;

fn push_pending_voice_bounded(queue: &mut Vec<CodemodVoiceRequest>, req: CodemodVoiceRequest) {
    if queue.len() >= MAX_PENDING_VOICES {
        queue.remove(0);
    }
    queue.push(req);
}

#[derive(Default)]
struct Phase2cState {
    next_form_id: u32,
    next_ref_id: u32,
    world_instance: Option<u64>,
    next_av_write: u64,
    /// Durable `(mod_id, content_key) -> form_id` bindings (persisted in `runtime_forms_v1`).
    bindings: BTreeMap<(String, String), u32>,
    binding_meta: BTreeMap<u32, (String, String, RuntimeFormKind, String, Option<u32>)>,
    /// Active runtime form definitions.
    runtime_forms: BTreeMap<u32, RuntimeFormRecord>,
    /// Active spawned world refs.
    spawned_refs: BTreeMap<u32, SpawnedRefRecord>,
    /// Mapping from bridge-allocated ref IDs (`0xFF80_0000..`) to actual `World::place` ref IDs (`0xFF00_0001..`).
    bridge_to_world: BTreeMap<u32, u32>,
    /// Reverse mapping from actual `World::place` ref IDs back to bridge-allocated ref IDs.
    world_to_bridge: BTreeMap<u32, u32>,
    /// Retired world refs pending removal from `SimState::world`.
    pending_despawn_refs: Vec<u32>,
    /// Active leveled-list injections.
    leveled_injections: BTreeMap<u64, LeveledInjectionRecord>,
    /// Active layered form patches per target FormID.
    form_layers: BTreeMap<u32, Vec<FormLayerEntry>>,
    /// Active model swaps derived from folded `form_layers` (`base_form_id -> FormModelSwap`).
    model_swaps: BTreeMap<u32, FormModelSwap>,
    /// Active runtime world-object visuals (`ref_id -> ModelVisualEntry`).
    runtime_visuals: BTreeMap<u32, ModelVisualEntry>,
    /// Dirty forms whose `FormStore` / `GameData` / `CombatForms` overlays need syncing.
    dirty_forms: BTreeSet<u32>,
    removed_forms: BTreeSet<u32>,
    dirty_leveled_add: Vec<LeveledInjectionRecord>,
    dirty_leveled_remove: Vec<(u64, bool)>,
    /// Active AI orders & pending updates to push into `fnv_ai::Ai`.
    ai_orders: BTreeMap<u32, AiOrderRecord>,
    pending_ai_set: Vec<(u32, u64, AiOrderSpec)>,
    pending_ai_clear: Vec<u32>,
    /// Companion registrations owned by mods (`actor -> active owners`).
    companion_owners: BTreeMap<u32, BTreeSet<OwnerScope>>,
    dirty_companions: BTreeSet<u32>,
    /// Layered aggression / confidence overrides + dirty actor sets (applied nonpersistently on `Game`).
    aggression_layers: BTreeMap<u32, Vec<StatLayerEntry>>,
    confidence_layers: BTreeMap<u32, Vec<StatLayerEntry>>,
    dirty_aggression: BTreeSet<u32>,
    dirty_confidence: BTreeSet<u32>,
    /// Encounter spawners.
    spawners: BTreeMap<u64, EncounterSpawnerRecord>,
    /// Dialogue roots & active programmatic conversation.
    dialogue_roots: BTreeMap<u64, DialogueRootEntry>,
    pending_open_dialogue: Option<(String, u32, String)>,
    active_dialogue: Option<ActiveCodemodDialogue>,
    /// Custom `[E]` activator prompts & custom-activate event queue.
    activator_prompts: BTreeMap<u64, ActivatorPromptEntry>,
    custom_activate_events: Vec<(String, u32, u32)>,
    /// Pending & active `say-line` voice playback + jaw lip-sync state.
    pending_voice: Vec<CodemodVoiceRequest>,
    active_voices: BTreeMap<u32, ActiveCodemodVoice>,
    /// Visual generation counter so `codemod_content.rs` knows when visuals/swaps changed.
    visual_epoch: u64,
}

const WORLD_REF_ALIAS_BASE: u32 = 0xFF80_0000;

impl Phase2cState {
    fn ensure_allocators(&mut self) {
        if self.next_form_id < CODEMOD_RUNTIME_FORM_BASE {
            self.next_form_id = CODEMOD_RUNTIME_FORM_BASE;
        }
        if self.next_ref_id < WORLD_REF_ALIAS_BASE {
            self.next_ref_id = WORLD_REF_ALIAS_BASE;
        }
    }

    fn actor_key(&self, id: u32) -> Option<u32> {
        self.bridge_to_world.get(&id).copied().or_else(|| {
            (id < WORLD_REF_ALIAS_BASE || self.spawned_refs.contains_key(&id)).then_some(id)
        })
    }

    fn clear_actor_target(&mut self, id: u32) {
        self.companion_owners.remove(&id);
        self.aggression_layers.remove(&id);
        self.confidence_layers.remove(&id);
        self.dirty_companions.remove(&id);
        self.dirty_aggression.remove(&id);
        self.dirty_confidence.remove(&id);
    }

    fn retire_spawned_ref(&mut self, alias: u32) {
        if let Some(rec) = self.spawned_refs.remove(&alias) {
            self.clear_actor_target(alias);
            self.runtime_visuals.remove(&alias);
            self.bridge_to_world.remove(&alias);
            if let Some(actual) = rec.world_ref_id {
                self.runtime_visuals.remove(&actual);
                self.world_to_bridge.remove(&actual);
                self.retire_world_target(actual);
            }
            self.visual_epoch = self.visual_epoch.wrapping_add(1);
        }
    }

    fn retire_world_target(&mut self, id: u32) {
        self.clear_actor_target(id);
        if self.ai_orders.remove(&id).is_some() {
            self.pending_ai_clear.push(id);
        }
        self.pending_ai_set.retain(|(actor, _, _)| *actor != id);
        self.pending_despawn_refs.push(id);
    }

    fn recompute_model_swap(&mut self, form_id: u32) {
        let Some(layers) = self.form_layers.get(&form_id) else {
            if self.model_swaps.remove(&form_id).is_some() {
                self.visual_epoch = self.visual_epoch.wrapping_add(1);
            }
            return;
        };
        let mut sorted: Vec<&FormLayerEntry> = layers.iter().collect();
        sorted.sort_by(|a, b| {
            (a.priority, a.load_ordinal, &*a.owner.mod_id, a.name.as_str()).cmp(&(
                b.priority,
                b.load_ordinal,
                &*b.owner.mod_id,
                b.name.as_str(),
            ))
        });
        let mut winning: Option<FormModelSwap> = None;
        for entry in sorted {
            if let Some(ref model) = entry.patch.model {
                winning = Some(FormModelSwap {
                    mod_id: entry.owner.mod_id.to_string(),
                    model_asset: model.clone(),
                });
            }
        }
        if self.model_swaps.get(&form_id) != winning.as_ref() {
            match winning {
                Some(swap) => {
                    self.model_swaps.insert(form_id, swap);
                }
                None => {
                    self.model_swaps.remove(&form_id);
                }
            }
            self.visual_epoch = self.visual_epoch.wrapping_add(1);
        }
    }

    fn retire_owner(&mut self, owner: &OwnerScope) {
        // Retire runtime forms.
        let retired_forms: Vec<u32> = self
            .runtime_forms
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&id, _)| id)
            .collect();
        for id in retired_forms {
            self.runtime_forms.remove(&id);
            self.removed_forms.insert(id);
            self.dirty_forms.remove(&id);
        }
        // Retire AI orders BEFORE clearing `bridge_to_world` so live world IDs resolve accurately.
        let retired_ai: Vec<u32> = self
            .ai_orders
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&actor, _)| actor)
            .collect();
        for actor in retired_ai {
            self.ai_orders.remove(&actor);
            let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
            self.pending_ai_clear.push(live);
        }
        // Retire companions BEFORE clearing `bridge_to_world`.
        let mut dirty_comp = Vec::new();
        for (&actor, owners) in self.companion_owners.iter_mut() {
            if owners.remove(owner) {
                let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                dirty_comp.push(live);
            }
        }
        self.dirty_companions.extend(dirty_comp);
        self.companion_owners.retain(|_, owners| !owners.is_empty());
        // Retire aggression/confidence layers BEFORE clearing `bridge_to_world`.
        let mut dirty_agg = Vec::new();
        for (&actor, layers) in self.aggression_layers.iter_mut() {
            let before = layers.len();
            layers.retain(|e| &e.owner != owner);
            if layers.len() != before {
                let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                dirty_agg.push(live);
            }
        }
        self.dirty_aggression.extend(dirty_agg);
        self.aggression_layers.retain(|_, v| !v.is_empty());
        let mut dirty_conf = Vec::new();
        for (&actor, layers) in self.confidence_layers.iter_mut() {
            let before = layers.len();
            layers.retain(|e| &e.owner != owner);
            if layers.len() != before {
                let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                dirty_conf.push(live);
            }
        }
        self.dirty_confidence.extend(dirty_conf);
        self.confidence_layers.retain(|_, v| !v.is_empty());
        // Retire spawned world refs (clearing both forward and reverse ref maps).
        let retired_refs: Vec<u32> = self
            .spawned_refs
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&id, _)| id)
            .collect();
        for ref_id in retired_refs {
            self.retire_spawned_ref(ref_id);
        }
        // Retire leveled injections.
        let retired_lv: Vec<(u64, bool)> = self
            .leveled_injections
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&t, r)| (t, r.is_actor))
            .collect();
        for (tok, is_actor) in retired_lv {
            self.leveled_injections.remove(&tok);
            self.dirty_leveled_remove.push((tok, is_actor));
        }
        // Retire layered form patches.
        let affected_forms: Vec<u32> = self.form_layers.keys().copied().collect();
        for form_id in affected_forms {
            let mut changed = false;
            if let Some(entries) = self.form_layers.get_mut(&form_id) {
                let before = entries.len();
                entries.retain(|e| &e.owner != owner);
                changed = entries.len() != before;
                if entries.is_empty() {
                    self.form_layers.remove(&form_id);
                }
            }
            if changed {
                self.recompute_model_swap(form_id);
                if self.form_layers.contains_key(&form_id) || self.runtime_forms.contains_key(&form_id) {
                    self.dirty_forms.insert(form_id);
                } else {
                    self.removed_forms.insert(form_id);
                }
            }
        }
        // Retire encounter spawners & their spawned refs.
        let retired_spawners: Vec<u64> = self
            .spawners
            .iter()
            .filter(|(_, s)| &s.owner == owner)
            .map(|(&t, _)| t)
            .collect();
        for tok in retired_spawners {
            if let Some(sp) = self.spawners.remove(&tok) {
                for id in sp.spawned_refs {
                    self.retire_world_target(id);
                }
            }
        }
        // Retire dialogue roots & close active dialogue if owned by this mod.
        self.dialogue_roots.retain(|_, r| &r.owner != owner);
        if self
            .active_dialogue
            .as_ref()
            .is_some_and(|d| d.owner_mod_id == *owner.mod_id)
        {
            self.active_dialogue = None;
        }
        // Retire activator prompts & purge pending/active voices for this mod.
        self.activator_prompts.retain(|_, p| &p.owner != owner);
        self.pending_voice.retain(|v| v.owner_mod_id != *owner.mod_id);
        self.active_voices.retain(|_, v| v.owner_mod_id != *owner.mod_id);
    }

    fn release_handle(&mut self, owner: &OwnerScope, token: HandleToken) {
        let raw = token.get();
        // Runtime form handle.
        if let Some(&form_id) = self
            .runtime_forms
            .iter()
            .find(|(_, r)| &r.owner == owner && r.token == token)
            .map(|(id, _)| id)
        {
            self.runtime_forms.remove(&form_id);
            self.removed_forms.insert(form_id);
            self.dirty_forms.remove(&form_id);
        }
        // World ref handle.
        if let Some(&ref_id) = self
            .spawned_refs
            .iter()
            .find(|(_, r)| &r.owner == owner && r.token == token)
            .map(|(id, _)| id)
        {
            self.retire_spawned_ref(ref_id);
        }
        // Leveled injection handle.
        if let Some(rec) = self.leveled_injections.remove(&raw) {
            self.dirty_leveled_remove.push((raw, rec.is_actor));
        }
        // AI order handle.
        if let Some(&actor) = self
            .ai_orders
            .iter()
            .find(|(_, r)| &r.owner == owner && r.token == token)
            .map(|(a, _)| a)
        {
            self.ai_orders.remove(&actor);
            self.pending_ai_clear.push(actor);
        }
        // Encounter spawner handle.
        if self.spawners.get(&raw).is_some_and(|sp| &sp.owner == owner) {
            let sp = self.spawners.remove(&raw).unwrap();
            for id in sp.spawned_refs {
                self.retire_world_target(id);
            }
        }
        // Dialogue root & activator prompt handles (verify owner before removing).
        if self.dialogue_roots.get(&raw).is_some_and(|r| &r.owner == owner) {
            self.dialogue_roots.remove(&raw);
            if self
                .active_dialogue
                .as_ref()
                .is_some_and(|d| d.root_token == Some(raw))
            {
                self.active_dialogue = None;
            }
        }
        if self.activator_prompts.get(&raw).is_some_and(|p| &p.owner == owner) {
            self.activator_prompts.remove(&raw);
        }
    }
}

/// Shared engine bridge for Code Mods 0.2 Phase 2C.
#[derive(Resource, Clone, Default)]
pub struct Phase2cBridge {
    state: Arc<Mutex<Phase2cState>>,
}

impl Phase2cBridge {
    /// Reset per-world runtime overlays and pending queues on save load or new game while
    /// preserving durable `(mod_id, content_key) -> form_id` bindings.
    pub(crate) fn reset_for_new_session(&self, world_instance: u64) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Self::reset_world_state(&mut st, world_instance);
    }

    fn reset_world_state(st: &mut Phase2cState, world_instance: u64) {
        st.world_instance = Some(world_instance);
        st.spawned_refs.clear();
        st.bridge_to_world.clear();
        st.world_to_bridge.clear();
        st.pending_despawn_refs.clear();
        st.runtime_visuals.clear();
        st.ai_orders.clear();
        st.pending_ai_set.clear();
        st.pending_ai_clear.clear();
        st.companion_owners.clear();
        st.dirty_companions.clear();
        st.aggression_layers.clear();
        st.confidence_layers.clear();
        st.dirty_aggression.clear();
        st.dirty_confidence.clear();
        st.spawners.clear();
        st.dialogue_roots.clear();
        st.pending_open_dialogue = None;
        st.active_dialogue = None;
        st.activator_prompts.clear();
        st.custom_activate_events.clear();
        st.pending_voice.clear();
        st.active_voices.clear();
        st.visual_epoch = st.visual_epoch.wrapping_add(1);
    }

    /// Export all active `(mod_id, content_key) <-> form_id` bindings for `.nvfsave`'s
    /// `runtime_forms_v1` section. Returns `None` when no runtime forms exist.
    pub fn export_runtime_forms_section(&self) -> Option<RuntimeFormsSection> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.binding_meta.is_empty() {
            return None;
        }
        let bindings = st
            .binding_meta
            .iter()
            .map(|(&form_id, (mod_id, key, kind, name, clone_from))| RuntimeFormBinding {
                mod_id: mod_id.clone(),
                content_key: key.clone(),
                kind: kind.as_str().to_string(),
                form_id,
                fallback_name: Some(name.clone()),
                fallback_base: *clone_from,
            })
            .collect();
        Some(RuntimeFormsSection::new(bindings))
    }

    /// Pre-seed durable runtime FormID bindings from a loaded save's `runtime_forms_v1`
    /// section BEFORE `World::restore`, returning `(rebind_map, tombstones)` for any
    /// mods that are currently loaded vs uninstalled.
    pub fn plan_runtime_forms_restore(
        &self,
        section: &RuntimeFormsSection,
        loaded_mod_ids: &BTreeSet<String>,
    ) -> (BTreeMap<u32, u32>, BTreeSet<u32>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
        let mut rebind = BTreeMap::new();
        let mut tombstones = BTreeSet::new();
        let mut occupied: BTreeSet<u32> = st.bindings.values().copied().collect();
        for b in &section.bindings {
            if !fnv_save::is_codemod_runtime_form(b.form_id) {
                continue;
            }
            if !loaded_mod_ids.contains(&b.mod_id) {
                tombstones.insert(b.form_id);
                continue;
            }
            let key = (b.mod_id.clone(), b.content_key.clone());
            if let Some(&live_id) = st.bindings.get(&key) {
                if live_id != b.form_id {
                    rebind.insert(b.form_id, live_id);
                }
            } else if b.form_id >= CODEMOD_RUNTIME_FORM_BASE && b.form_id < CODEMOD_RUNTIME_FORM_END {
                if occupied.contains(&b.form_id) {
                    // Saved FormID is already claimed by another `(mod_id, content_key)`:
                    // allocate a fresh non-colliding FormID and record a rebind.
                    while occupied.contains(&st.next_form_id) && st.next_form_id < CODEMOD_RUNTIME_FORM_END {
                        st.next_form_id += 1;
                    }
                    if st.next_form_id < CODEMOD_RUNTIME_FORM_END {
                        let fresh = st.next_form_id;
                        st.next_form_id += 1;
                        st.bindings.insert(key, fresh);
                        occupied.insert(fresh);
                        rebind.insert(b.form_id, fresh);
                    }
                } else {
                    st.bindings.insert(key, b.form_id);
                    occupied.insert(b.form_id);
                    st.next_form_id = st.next_form_id.max(b.form_id.saturating_add(1));
                }
            }
        }
        (rebind, tombstones)
    }

    /// Current visual epoch (increments whenever runtime visuals or `.glb` model swaps change).
    pub fn visual_epoch(&self) -> u64 {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).visual_epoch
    }

    /// Snapshot of active layered `.glb`/`.gltf`/`.nif` model swaps (`base_form_id -> FormModelSwap`).
    pub fn model_swaps_snapshot(&self) -> BTreeMap<u32, FormModelSwap> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .model_swaps
            .clone()
    }

    /// Snapshot of active runtime world-object `.glb`/`procedural:*` visuals (`ref_id -> ModelVisualEntry`).
    pub fn runtime_visuals_snapshot(&self) -> BTreeMap<u32, ModelVisualEntry> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .runtime_visuals
            .clone()
    }

    /// Look up a custom `[E]` activator prompt for `(world_ref, base_form)`.
    /// Prefers an exact `WorldRef` match (checking both live world ref and bridge ref alias)
    /// over a `BaseForm` match.
    pub fn activator_prompt(&self, world_ref: u32, base_form: Option<u32>) -> Option<ActivatorPromptEntry> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let bridge_alias = st.world_to_bridge.get(&world_ref).copied();
        if let Some(p) = st.activator_prompts.values().find(|p| {
            p.target == ActivatorTarget::WorldRef(world_ref)
                || bridge_alias.is_some_and(|b| p.target == ActivatorTarget::WorldRef(b))
        }) {
            return Some(p.clone());
        }
        if let Some(base) = base_form {
            if let Some(p) = st
                .activator_prompts
                .values()
                .find(|p| p.target == ActivatorTarget::BaseForm(base))
            {
                return Some(p.clone());
            }
        }
        None
    }

    /// Enqueue a `custom-activate` event for `events-v02` delivery.
    pub fn push_custom_activate(&self, owner_mod_id: String, target: u32, actor: u32) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .custom_activate_events
            .push((owner_mod_id, target, actor));
    }

    /// Drain queued `custom-activate` events.
    pub fn drain_custom_activate_events(&self) -> Vec<(String, u32, u32)> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .custom_activate_events,
        )
    }

    /// Look up a programmatic dialogue root for `(actor_ref, actor_base, optional node_id)`.
    /// Matches both live world ref and bridge ref alias.
    pub fn find_dialogue_root(
        &self,
        actor_ref: u32,
        actor_base: Option<u32>,
        node_id: Option<&str>,
    ) -> Option<DialogueRootEntry> {
        self.find_dialogue_root_inner(None, actor_ref, actor_base, node_id)
    }

    /// Look up a programmatic dialogue root owned strictly by `owner_mod_id`.
    pub fn find_dialogue_root_for_mod(
        &self,
        owner_mod_id: &str,
        actor_ref: u32,
        actor_base: Option<u32>,
        node_id: Option<&str>,
    ) -> Option<DialogueRootEntry> {
        self.find_dialogue_root_inner(Some(owner_mod_id), actor_ref, actor_base, node_id)
    }

    fn find_dialogue_root_inner(
        &self,
        owner_mod_id: Option<&str>,
        actor_ref: u32,
        actor_base: Option<u32>,
        node_id: Option<&str>,
    ) -> Option<DialogueRootEntry> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let bridge_alias = st.world_to_bridge.get(&actor_ref).copied();
        let world_alias = st.bridge_to_world.get(&actor_ref).copied();
        let matches_meta = |r: &DialogueRootEntry| {
            owner_mod_id.is_none_or(|m| &*r.owner.mod_id == m)
                && node_id.is_none_or(|n| r.node_id == n)
        };
        if let Some(r) = st.dialogue_roots.values().find(|r| {
            matches_meta(r)
                && (r.target == DialogueTarget::ActorRef(actor_ref)
                    || bridge_alias.is_some_and(|b| r.target == DialogueTarget::ActorRef(b))
                    || world_alias.is_some_and(|w| r.target == DialogueTarget::ActorRef(w)))
        }) {
            return Some(r.clone());
        }
        if let Some(base) = actor_base {
            if let Some(r) = st
                .dialogue_roots
                .values()
                .find(|r| matches_meta(r) && r.target == DialogueTarget::ActorBase(base))
            {
                return Some(r.clone());
            }
        }
        None
    }

    /// Return a clone of the active programmatic dialogue conversation, if any.
    pub fn active_dialogue(&self) -> Option<ActiveCodemodDialogue> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_dialogue
            .clone()
    }

    /// Set or clear the active programmatic dialogue conversation.
    pub fn set_active_dialogue(&self, dlg: Option<ActiveCodemodDialogue>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_dialogue = dlg;
    }

    /// Take any pending `open-dialogue(npc, node_id)` request.
    pub fn take_pending_open_dialogue(&self) -> Option<(String, u32, String)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_open_dialogue
            .take()
    }

    /// Return active PCM amplitude jaw-open amount (`0.0..=1.0`) for `actor`, if speaking a
    /// Code Mod `say-line` / dialogue response (resolving bridge/world ref aliases).
    pub fn jaw_open(&self, actor: u32) -> Option<f32> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.active_voices
            .get(&actor)
            .or_else(|| {
                st.world_to_bridge
                    .get(&actor)
                    .and_then(|b| st.active_voices.get(b))
            })
            .or_else(|| {
                st.bridge_to_world
                    .get(&actor)
                    .and_then(|w| st.active_voices.get(w))
            })
            .map(ActiveCodemodVoice::jaw_open)
    }

    /// Return the most recent active subtitle from `say-line`, if any.
    pub fn active_subtitle(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_voices
            .values()
            .next_back()
            .map(|v| v.text.clone())
    }

    /// Record an active voice line (called when `say-line` or a voiced dialogue response begins),
    /// keyed by the live `World::place` ref ID when spawned.
    pub fn push_active_voice(
        &self,
        owner_mod_id: String,
        actor: u32,
        text: String,
        duration: f32,
        envelope: Vec<f32>,
    ) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let live_actor = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
        if !st.active_voices.contains_key(&live_actor) && st.active_voices.len() >= MAX_ACTIVE_VOICES {
            if let Some(evict) = st
                .active_voices
                .iter()
                .max_by(|a, b| a.1.elapsed.total_cmp(&b.1.elapsed))
                .map(|(&k, _)| k)
            {
                st.active_voices.remove(&evict);
            }
        }
        st.active_voices.insert(
            live_actor,
            ActiveCodemodVoice {
                owner_mod_id,
                actor: live_actor,
                text,
                elapsed: 0.0,
                duration: duration.max(0.25),
                envelope,
            },
        );
    }

    /// Advance active voice timers and retire finished lines.
    pub fn tick_voices(&self, dt: f32) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for v in st.active_voices.values_mut() {
            v.elapsed += dt;
        }
        st.active_voices.retain(|_, v| v.elapsed < v.duration);
    }

    /// Drain pending `say-line` voice requests.
    pub fn drain_pending_voice(&self) -> Vec<CodemodVoiceRequest> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending_voice,
        )
    }

    /// Ingest optional `dialogue-v04` voice lip-sync cues into the live voice/jaw queue.
    pub fn ingest_dialogue_v04_voice_cues(
        &self,
        cues: Vec<crate::codemod_p4c_world::DialogueVoiceCue>,
    ) {
        if cues.is_empty() {
            return;
        }
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for cue in cues {
            push_pending_voice_bounded(
                &mut st.pending_voice,
                CodemodVoiceRequest {
                    owner_mod_id: cue.owner_mod_id,
                    actor: cue.actor,
                    text: cue.text,
                    audio_asset: Some(cue.voice_asset),
                    duration_secs: cue.duration_secs,
                },
            );
        }
    }

    /// Drain pending AI directive sets and clears for `fnv_ai::Ai`, translating BOTH `actor`
    /// and any `Follow`/`Attack` target ref IDs to live `World::place` ref IDs where spawned.
    pub fn drain_ai_updates(&self) -> (Vec<(u32, u64, AiOrderSpec)>, Vec<u32>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let map_ref = |id: u32, tbl: &BTreeMap<u32, u32>| tbl.get(&id).copied().unwrap_or(id);
        let pending_set = std::mem::take(&mut st.pending_ai_set);
        let pending_clear = std::mem::take(&mut st.pending_ai_clear);
        let sets = pending_set
            .into_iter()
            .map(|(actor, tok, ord)| {
                let live_actor = map_ref(actor, &st.bridge_to_world);
                let translated_ord = match ord {
                    AiOrderSpec::Follow { target, distance } => AiOrderSpec::Follow {
                        target: map_ref(target, &st.bridge_to_world),
                        distance,
                    },
                    AiOrderSpec::Attack { target } => AiOrderSpec::Attack {
                        target: map_ref(target, &st.bridge_to_world),
                    },
                    other => other,
                };
                (live_actor, tok, translated_ord)
            })
            .collect();
        let clears = pending_clear
            .into_iter()
            .map(|actor| map_ref(actor, &st.bridge_to_world))
            .collect();
        (sets, clears)
    }

    /// Translate a bridge-allocated ref ID (`0xFF80_0000..`) to its live `World::place` ref ID.
    pub fn resolve_world_ref(&self, ref_id: u32) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bridge_to_world
            .get(&ref_id)
            .copied()
            .unwrap_or(ref_id)
    }

    /// Translate a live `World::place` ref ID back to its bridge-allocated guest ref ID.
    pub fn resolve_bridge_ref(&self, world_ref: u32) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .world_to_bridge
            .get(&world_ref)
            .copied()
            .unwrap_or(world_ref)
    }
}

impl Phase2cHost for Phase2cBridge {
    fn allocate_runtime_form(
        &self,
        mod_id: &str,
        key: &str,
        _kind: RuntimeFormKind,
    ) -> Result<u32, String> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
        let map_key = (mod_id.to_string(), key.to_string());
        if let Some(&existing) = st.bindings.get(&map_key) {
            return Ok(existing);
        }
        if st.next_form_id >= CODEMOD_RUNTIME_FORM_END {
            return Err("Code Mods 0.2 runtime FormID range exhausted".to_string());
        }
        let id = st.next_form_id;
        st.next_form_id += 1;
        st.bindings.insert(map_key, id);
        Ok(id)
    }

    fn resolve_runtime_form(&self, mod_id: &str, key: &str) -> Option<u32> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bindings
            .get(&(mod_id.to_string(), key.to_string()))
            .copied()
    }

    fn allocate_world_ref(&self, _base: u32) -> Result<u32, String> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
        let id = st.next_ref_id;
        st.next_ref_id = st
            .next_ref_id
            .checked_add(1)
            .ok_or("Code Mods 0.2 world reference range exhausted")?;
        Ok(id)
    }

    fn apply_actions(&self, actions: &[Phase2cAction]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let st = &mut *state;
        for action in actions {
            match action {
                Phase2cAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    st.retire_owner(owner);
                }
                Phase2cAction::Scope(ScopeEvent::HandlesReleased { owner, released }) => {
                    for &(token, _) in released {
                        st.release_handle(owner, token);
                    }
                }
                Phase2cAction::Scope(ScopeEvent::LayersCleared { owner, name, .. }) => {
                    let affected: Vec<u32> = st.form_layers.keys().copied().collect();
                    for form_id in affected {
                        let mut changed = false;
                        if let Some(entries) = st.form_layers.get_mut(&form_id) {
                            let before = entries.len();
                            entries.retain(|e| !(&e.owner == owner && &e.name == name));
                            changed = entries.len() != before;
                            if entries.is_empty() {
                                st.form_layers.remove(&form_id);
                            }
                        }
                        if changed {
                            st.recompute_model_swap(form_id);
                            if st.form_layers.contains_key(&form_id) || st.runtime_forms.contains_key(&form_id) {
                                st.dirty_forms.insert(form_id);
                            } else {
                                st.removed_forms.insert(form_id);
                            }
                        }
                    }
                    let mut dirty_agg = Vec::new();
                    for (&actor, layers) in st.aggression_layers.iter_mut() {
                        let before = layers.len();
                        layers.retain(|e| !(&e.owner == owner && &e.name == name));
                        if layers.len() != before {
                            let live = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            dirty_agg.push(live);
                        }
                    }
                    st.dirty_aggression.extend(dirty_agg);
                    st.aggression_layers.retain(|_, v| !v.is_empty());
                    let mut dirty_conf = Vec::new();
                    for (&actor, layers) in st.confidence_layers.iter_mut() {
                        let before = layers.len();
                        layers.retain(|e| !(&e.owner == owner && &e.name == name));
                        if layers.len() != before {
                            let live = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            dirty_conf.push(live);
                        }
                    }
                    st.dirty_confidence.extend(dirty_conf);
                    st.confidence_layers.retain(|_, v| !v.is_empty());
                }
                Phase2cAction::Command(cmd) => match cmd {
                    Phase2cCommand::DefineRuntimeForm {
                        owner,
                        token,
                        form_id,
                        spec,
                    } => {
                        st.binding_meta.insert(
                            *form_id,
                            (
                                owner.mod_id.to_string(),
                                spec.key().to_string(),
                                spec.kind(),
                                spec.name().to_string(),
                                spec.clone_from(),
                            ),
                        );
                        st.runtime_forms.insert(
                            *form_id,
                            RuntimeFormRecord {
                                owner: owner.clone(),
                                token: *token,
                                form_id: *form_id,
                                spec: spec.clone(),
                            },
                        );
                        st.removed_forms.remove(form_id);
                        st.dirty_forms.insert(*form_id);
                    }
                    Phase2cCommand::SpawnWorldRef {
                        owner,
                        token,
                        ref_id,
                        spec,
                    } => {
                        // If the base is a runtime world object with a `.glb`/`procedural:*` model,
                        // register its visual immediately for `codemod_content.rs`.
                        let visual_model = st.runtime_forms.get(&spec.base).and_then(|rf| {
                            if let RuntimeFormSpec::WorldObject(wo) = &rf.spec {
                                wo.model.clone()
                            } else {
                                None
                            }
                        });
                        if let Some(model_asset) = visual_model {
                            st.runtime_visuals.insert(
                                *ref_id,
                                ModelVisualEntry {
                                    mod_id: owner.mod_id.to_string(),
                                    model_asset,
                                    position: spec.position,
                                    rotation: spec.rotation,
                                    scale: spec.scale,
                                },
                            );
                            st.visual_epoch = st.visual_epoch.wrapping_add(1);
                        }
                        st.spawned_refs.insert(
                            *ref_id,
                            SpawnedRefRecord {
                                owner: owner.clone(),
                                token: *token,
                                ref_id: *ref_id,
                                world_ref_id: None,
                                spec: *spec,
                            },
                        );
                    }
                    Phase2cCommand::InjectLeveledItem {
                        owner,
                        token,
                        list_id,
                        item,
                        level,
                        count,
                    } => {
                        let rec = LeveledInjectionRecord {
                            owner: owner.clone(),
                            token: *token,
                            is_actor: false,
                            list_id: *list_id,
                            target_id: *item,
                            level: *level,
                            count: *count,
                        };
                        st.leveled_injections.insert(token.get(), rec.clone());
                        st.dirty_leveled_add.push(rec);
                    }
                    Phase2cCommand::InjectLeveledActor {
                        owner,
                        token,
                        list_id,
                        actor_base,
                        level,
                        count,
                    } => {
                        let rec = LeveledInjectionRecord {
                            owner: owner.clone(),
                            token: *token,
                            is_actor: true,
                            list_id: *list_id,
                            target_id: *actor_base,
                            level: *level,
                            count: *count,
                        };
                        st.leveled_injections.insert(token.get(), rec.clone());
                        st.dirty_leveled_add.push(rec);
                    }
                    Phase2cCommand::PatchFormLayer {
                        owner,
                        load_ordinal,
                        form_id,
                        name,
                        priority,
                        weight,
                        mode,
                        patch,
                    } => {
                        let entries = st.form_layers.entry(*form_id).or_default();
                        entries.retain(|e| !(&e.owner == owner && &e.name == name));
                        entries.push(FormLayerEntry {
                            owner: owner.clone(),
                            load_ordinal: *load_ordinal,
                            name: name.clone(),
                            priority: *priority,
                            weight: *weight,
                            mode: *mode,
                            patch: patch.clone(),
                        });
                        st.recompute_model_swap(*form_id);
                        st.removed_forms.remove(form_id);
                        st.dirty_forms.insert(*form_id);
                    }
                    Phase2cCommand::ClearFormLayer { owner, name } => {
                        let affected: Vec<u32> = st.form_layers.keys().copied().collect();
                        for form_id in affected {
                            let mut changed = false;
                            if let Some(entries) = st.form_layers.get_mut(&form_id) {
                                let before = entries.len();
                                entries.retain(|e| !(&e.owner == owner && &e.name == name));
                                changed = entries.len() != before;
                                if entries.is_empty() {
                                    st.form_layers.remove(&form_id);
                                }
                            }
                            if changed {
                                st.recompute_model_swap(form_id);
                                if st.form_layers.contains_key(&form_id)
                                    || st.runtime_forms.contains_key(&form_id)
                                {
                                    st.dirty_forms.insert(form_id);
                                } else {
                                    st.removed_forms.insert(form_id);
                                }
                            }
                        }
                    }
                    Phase2cCommand::SetAiOrder {
                        owner,
                        token,
                        actor,
                        order,
                    } => {
                        st.ai_orders.insert(
                            *actor,
                            AiOrderRecord {
                                owner: owner.clone(),
                                token: *token,
                                actor: *actor,
                                order: order.clone(),
                            },
                        );
                        st.pending_ai_set.push((*actor, token.get(), order.clone()));
                    }
                    Phase2cCommand::ClearAiOrders { actor, .. } => {
                        st.ai_orders.remove(actor);
                        st.pending_ai_clear.push(*actor);
                    }
                    Phase2cCommand::SetCompanion {
                        owner,
                        actor,
                        enabled,
                    } => {
                        let Some(key) = st.actor_key(*actor) else { continue };
                        if *enabled {
                            st.companion_owners
                                .entry(key)
                                .or_default()
                                .insert(owner.clone());
                        } else if let Some(owners) = st.companion_owners.get_mut(&key) {
                            owners.remove(owner);
                            if owners.is_empty() {
                                st.companion_owners.remove(&key);
                            }
                        }
                        st.dirty_companions.insert(key);
                    }
                    Phase2cCommand::SetAggressionLayer {
                        owner,
                        load_ordinal,
                        actor,
                        name,
                        priority,
                        weight,
                        mode,
                        value,
                    } => {
                        let Some(key) = st.actor_key(*actor) else { continue };
                        st.next_av_write += 1;
                        let write_order = st.next_av_write;
                        let entries = st.aggression_layers.entry(key).or_default();
                        entries.retain(|e| !(&e.owner == owner && &e.name == name));
                        entries.push(StatLayerEntry {
                            write_order,
                            owner: owner.clone(),
                            load_ordinal: *load_ordinal,
                            name: name.clone(),
                            priority: *priority,
                            weight: *weight,
                            mode: *mode,
                            value: *value,
                        });
                        st.dirty_aggression.insert(key);
                    }
                    Phase2cCommand::SetConfidenceLayer {
                        owner,
                        load_ordinal,
                        actor,
                        name,
                        priority,
                        weight,
                        mode,
                        value,
                    } => {
                        let Some(key) = st.actor_key(*actor) else { continue };
                        st.next_av_write += 1;
                        let write_order = st.next_av_write;
                        let entries = st.confidence_layers.entry(key).or_default();
                        entries.retain(|e| !(&e.owner == owner && &e.name == name));
                        entries.push(StatLayerEntry {
                            write_order,
                            owner: owner.clone(),
                            load_ordinal: *load_ordinal,
                            name: name.clone(),
                            priority: *priority,
                            weight: *weight,
                            mode: *mode,
                            value: *value,
                        });
                        st.dirty_confidence.insert(key);
                    }
                    Phase2cCommand::RegisterEncounterSpawner { owner, token, spec } => {
                        st.spawners.insert(
                            token.get(),
                            EncounterSpawnerRecord {
                                owner: owner.clone(),
                                token: *token,
                                spec: spec.clone(),
                                spawned_refs: Vec::new(),
                                cooldown: 0.0,
                            },
                        );
                    }
                    Phase2cCommand::RegisterDialogueRoot {
                        owner,
                        token,
                        target,
                        node_id,
                        greeting,
                        choices,
                    } => {
                        st.dialogue_roots.insert(
                            token.get(),
                            DialogueRootEntry {
                                owner: owner.clone(),
                                token: *token,
                                target: *target,
                                node_id: node_id.clone(),
                                greeting: greeting.clone(),
                                choices: choices.clone(),
                            },
                        );
                    }
                    Phase2cCommand::OpenDialogue {
                        owner,
                        npc,
                        node_id,
                    } => {
                        st.pending_open_dialogue =
                            Some((owner.mod_id.to_string(), *npc, node_id.clone()));
                    }
                    Phase2cCommand::RegisterActivatorPrompt {
                        owner,
                        token,
                        target,
                        prompt_text,
                        verb,
                    } => {
                        st.activator_prompts.insert(
                            token.get(),
                            ActivatorPromptEntry {
                                owner: owner.clone(),
                                token: *token,
                                target: *target,
                                prompt_text: prompt_text.clone(),
                                verb: verb.clone(),
                            },
                        );
                    }
                    Phase2cCommand::SayLine {
                        owner,
                        actor,
                        text,
                        audio_asset,
                        duration_secs,
                    } => {
                        push_pending_voice_bounded(
                            &mut st.pending_voice,
                            CodemodVoiceRequest {
                                owner_mod_id: owner.mod_id.to_string(),
                                actor: *actor,
                                text: text.clone(),
                                audio_asset: audio_asset.clone(),
                                duration_secs: *duration_secs,
                            },
                        );
                    }
                },
            }
        }
    }
}

/// Format a native New Vegas skill / SPECIAL / Caps check badge (`[Speech 50/50]`,
/// `[Science 65]`, `[Caps 200]`) and evaluate whether the player currently passes it.
pub fn evaluate_dialogue_choice(
    choice: &DialogueChoice,
    game: &mut fnv_game::game::Game<'_>,
) -> EvaluatedDialogueChoice {
    let Some(check) = choice.check else {
        return EvaluatedDialogueChoice {
            id: choice.id.clone(),
            label: choice.text.clone(),
            check_passed: true,
            has_check: false,
            goodbye: choice.goodbye,
        };
    };
    let (badge, passed) = match check {
        DialogueCheck::Skill { av, threshold } => {
            let have = fnv_game::functions::actor_value(game, FormId::PLAYER_REF, av)
                .unwrap_or(0.0)
                .floor()
                .max(0.0) as u32;
            let name = av_display_name(av);
            let ok = have >= threshold;
            let tag = if ok {
                format!("[{name} {threshold}]")
            } else {
                format!("[{name} {have}/{threshold}]")
            };
            (tag, ok)
        }
        DialogueCheck::Special { av, threshold } => {
            let have = fnv_game::functions::actor_value(game, FormId::PLAYER_REF, av)
                .unwrap_or(0.0)
                .floor()
                .max(0.0) as u32;
            let name = av_display_name(av);
            let ok = have >= threshold;
            let tag = if ok {
                format!("[{name} {threshold}]")
            } else {
                format!("[{name} {have}/{threshold}]")
            };
            (tag, ok)
        }
        DialogueCheck::Caps(amount) => {
            let caps_form = FormId(0x0000_000F);
            let have = game
                .world
                .peek(FormId::PLAYER_REF)
                .and_then(|s| s.inventory.as_ref())
                .map_or(0u32, |inv| {
                    inv.iter()
                        .filter(|(id, _)| *id == caps_form)
                        .map(|(_, n)| n.max(0) as u32)
                        .sum()
                });
            let ok = have >= amount;
            let tag = if ok {
                format!("[Caps {amount}]")
            } else {
                format!("[Caps {have}/{amount}]")
            };
            (tag, ok)
        }
    };
    EvaluatedDialogueChoice {
        id: choice.id.clone(),
        label: format!("{badge}  {}", choice.text),
        check_passed: passed,
        has_check: true,
        goodbye: choice.goodbye,
    }
}

fn av_display_name(av: u16) -> &'static str {
    match av {
        5 => "Strength",
        6 => "Perception",
        7 => "Endurance",
        8 => "Charisma",
        9 => "Intelligence",
        10 => "Agility",
        11 => "Luck",
        32 => "Barter",
        34 => "Energy Weapons",
        35 => "Explosives",
        36 => "Lockpick",
        37 => "Medicine",
        38 => "Melee Weapons",
        39 => "Repair",
        40 => "Science",
        41 => "Guns",
        42 => "Sneak",
        43 => "Speech",
        44 => "Survival",
        45 => "Unarmed",
        _ => "Skill",
    }
}

fn merge_actor_layers(layers: &mut BTreeMap<u32, Vec<StatLayerEntry>>, alias: u32, live: u32) {
    let Some(staged) = layers.remove(&alias) else { return };
    let active = layers.entry(live).or_default();
    for layer in staged {
        if let Some(prior) = active.iter_mut().find(|e| e.owner == layer.owner && e.name == layer.name) {
            if prior.write_order < layer.write_order {
                *prior = layer;
            }
        } else {
            active.push(layer);
        }
    }
}

fn to_av_layers(entries: Vec<StatLayerEntry>) -> Vec<fnv_game::code_mod::AvLayer> {
    entries
        .into_iter()
        .map(|e| fnv_game::code_mod::AvLayer {
            priority: e.priority,
            load_ordinal: e.load_ordinal,
            mod_id: e.owner.mod_id.to_string(),
            name: e.name.as_str().to_owned(),
            weight: e.weight,
            mode: match e.mode {
                BlendMode::Add => fnv_game::code_mod::AvLayerMode::Add,
                BlendMode::Multiply => fnv_game::code_mod::AvLayerMode::Multiply,
                BlendMode::Override => fnv_game::code_mod::AvLayerMode::Override,
            },
            value: f32::from(e.value),
        })
        .collect()
}

fn fold_f32(base: f32, value: f32, weight: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Add => base + weight * value,
        BlendMode::Multiply => base * (1.0 + weight * (value - 1.0)),
        BlendMode::Override => base + weight * (value - base),
    }
}

#[cfg(test)]
fn fold_stat_layers(base: f32, entries: &[StatLayerEntry], max_val: f32) -> f32 {
    fnv_game::code_mod::fold_av_layers(
        f64::from(base),
        &to_av_layers(entries.to_vec()),
        max_val,
    ) as f32
}

/// Compute a 30 Hz normalized amplitude envelope from decoded mono/stereo f32 PCM samples.
pub fn compute_pcm_envelope(samples: &[f32], sample_rate: u32, channels: u16) -> Vec<f32> {
    if samples.is_empty() || sample_rate == 0 || channels == 0 {
        return Vec::new();
    }
    let ch = usize::from(channels);
    let frames_per_bin = ((sample_rate as usize) / 30).max(1);
    let total_frames = samples.len() / ch;
    let mut out = Vec::with_capacity((total_frames / frames_per_bin).max(1));
    let mut i = 0;
    while i < total_frames {
        let end = (i + frames_per_bin).min(total_frames);
        let mut sum_sq = 0.0f32;
        let mut count = 0usize;
        for f in i..end {
            let s = samples[f * ch];
            sum_sq += s * s;
            count += 1;
        }
        let rms = if count > 0 {
            (sum_sq / count as f32).sqrt()
        } else {
            0.0
        };
        out.push((rms * 3.5).clamp(0.0, 1.0));
        i = end;
    }
    out
}

/// Apply pending Phase 2C form overlays, world ref spawns/despawns, leveled-list
/// injections, companion registrations, and `say-line` voice playback into live engine state.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_phase2c_world(
    mut commands: Commands,
    time: Res<Time>,
    bridge: Res<Phase2cBridge>,
    mut sim: ResMut<crate::sim::SimState>,
    mut script: ResMut<crate::script::ScriptState>,
    mut combat: Option<ResMut<crate::combat::Combat>>,
    mut pcm_assets: Option<ResMut<Assets<crate::sfx::PcmSound>>>,
    bridge2a: Option<Res<crate::codemod_p2a::Phase2aBridge>>,
) {
    {
        let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
        let world_instance = sim.world.instance_id();
        match st.world_instance {
            Some(previous) if previous != world_instance => Phase2cBridge::reset_world_state(&mut st, world_instance),
            None => st.world_instance = Some(world_instance),
            _ => {}
        }
    }
    let dt = time.delta_secs().clamp(0.0, 0.25);
    bridge.tick_voices(dt);

    // 1. Apply dirty / removed forms and leveled injections into FormStore, GameData, CombatForms.
    let (dirty_forms, removed_forms, leveled_add, leveled_remove, spawns, despawns, voices) = {
        let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
        let dirty: Vec<(u32, Option<RuntimeFormSpec>, Vec<FormLayerEntry>)> = std::mem::take(&mut st.dirty_forms)
            .into_iter()
            .map(|id| {
                let spec = st.runtime_forms.get(&id).map(|r| r.spec.clone());
                let mut layers = st.form_layers.get(&id).cloned().unwrap_or_default();
                layers.sort_by(|a, b| {
                    (a.priority, a.load_ordinal, &*a.owner.mod_id, a.name.as_str()).cmp(&(
                        b.priority,
                        b.load_ordinal,
                        &*b.owner.mod_id,
                        b.name.as_str(),
                    ))
                });
                (id, spec, layers)
            })
            .collect();
        let removed: Vec<u32> = std::mem::take(&mut st.removed_forms).into_iter().collect();
        let lv_add = std::mem::take(&mut st.dirty_leveled_add);
        let lv_rem = std::mem::take(&mut st.dirty_leveled_remove);
        let (spawns, despawns) = if script.rt.is_some() {
            let spawns: Vec<_> = st.spawned_refs.values()
                .filter(|rec| rec.world_ref_id.is_none())
                .map(|rec| (rec.ref_id, rec.spec))
                .collect();
            (spawns, std::mem::take(&mut st.pending_despawn_refs))
        } else {
            (Vec::new(), Vec::new())
        };
        let voices = std::mem::take(&mut st.pending_voice);
        (dirty, removed, lv_add, lv_rem, spawns, despawns, voices)
    };

    for id in removed_forms {
        let fid = FormId(id);
        sim.forms.remove_runtime_base(fid);
        if let Some(ref rt) = script.rt {
            rt.game.data.remove_runtime_form_meta(fid);
        }
        if let Some(ref mut c) = combat {
            c.forms.remove_runtime_form(fid);
        }
    }

    for (id, spec_opt, layers) in dirty_forms {
        let fid = FormId(id);
        // Build or clone BaseForm for `FormStore`.
        let mut base = if let Some(ref spec) = spec_opt {
            build_base_form(sim.forms, fid, spec)
        } else if let Some(existing) = sim.forms.bases.get(&fid) {
            existing.clone()
        } else {
            continue;
        };
        // Fold layered patches onto BaseForm (name, value, weight).
        for layer in &layers {
            if let Some(ref name) = layer.patch.name {
                base.name = Some(name.clone());
            }
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = layer.patch.value {
                    let cur = item.value.unwrap_or(0) as f32;
                    item.value = Some(fold_f32(cur, v as f32, layer.weight, layer.mode).max(0.0) as i32);
                }
                if let Some(w) = layer.patch.weight {
                    let cur = item.weight.unwrap_or(0.0);
                    item.weight = Some(fold_f32(cur, w, layer.weight, layer.mode).max(0.0));
                }
            }
        }
        let sig = base.sig;
        let edid = base.edid.clone();
        let full_name = base.name.clone();
        sim.forms.upsert_runtime_base(base);

        // Mirror metadata (and ActorDef for NPCs) into `GameData`.
        if let Some(ref rt) = script.rt {
            let actor_def = spec_opt.as_ref().and_then(|s| match s {
                RuntimeFormSpec::Npc(npc) => {
                    let mut def = npc
                        .clone_from
                        .and_then(|src| rt.game.data.actors.get(&FormId(src)).cloned())
                        .unwrap_or_default();
                    def.sig = *b"NPC_";
                    def.female = npc.female;
                    if let Some(race) = npc.race {
                        def.race = Some(FormId(race));
                    }
                    def.factions = npc
                        .factions
                        .iter()
                        .map(|f| (FormId(f.faction), f.rank))
                        .collect();
                    Some(def)
                }
                _ => None,
            });
            // A registered perk is a PERK to the game: the level-up list, the Pip-Boy and
            // the perk functions read it from the game's data (#6540).
            if let Some(RuntimeFormSpec::Perk(perk)) = &spec_opt {
                rt.game
                    .data
                    .upsert_runtime_perk(fid, runtime_perk_def(rt.game.data, perk, full_name.as_deref()));
            }
            rt.game
                .data
                .upsert_runtime_form_meta(fid, sig, edid, full_name, actor_def);
            if let Some(RuntimeFormSpec::Npc(npc)) = &spec_opt {
                if let Some(src) = npc.clone_from {
                    rt.game.data.set_runtime_template_base(fid, src);
                }
            }
        }

        // Mirror WEAP / AMMO / ARMO stats + layered patches into `CombatForms` (in-place, zero leaks,
        // always folding from unpatched `original_*` baselines so Add/Multiply layers never compound).
        if let Some(ref mut c) = combat {
            apply_combat_form_overlay(&mut c.forms, fid, sig, spec_opt.as_ref(), &layers);
        }
    }

    // 2. Apply leveled-list injections & removals.
    for (tok, is_actor) in leveled_remove {
        if is_actor {
            if let Some(ref rt) = script.rt {
                rt.game.data.remove_runtime_leveled_actor(tok);
            }
        } else {
            sim.forms.remove_runtime_leveled_item(tok);
        }
    }
    for rec in leveled_add {
        if rec.is_actor {
            if let Some(ref rt) = script.rt {
                rt.game.data.add_runtime_leveled_actor(
                    FormId(rec.list_id),
                    rec.token.get(),
                    FormId(rec.target_id),
                    rec.level,
                    rec.count,
                );
            }
        } else {
            sim.forms.add_runtime_leveled_item(
                FormId(rec.list_id),
                rec.token.get(),
                LeveledEntry {
                    item: FormId(rec.target_id),
                    level: rec.level,
                    count: rec.count,
                    condition: None,
                },
            );
        }
    }

    // 3. Apply world spawns (with scale & bidirectional ref maps), despawns, companions,
    //    nonpersistent aggression/confidence layered overrides, and encounter spawner ticking.
    if let Some(rt) = script.rt.as_mut() {
        crate::script::with_world(rt, &mut sim, |rt| {
            let player_cell = rt.game.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell);
            for (ref_id, spec) in spawns {
                let cell = spec.cell.map(FormId).or(player_cell);
                if let Ok(actual) = rt.game.create_at(FormId(spec.base), cell, spec.position, spec.rotation) {
                    rt.game.world.mark_transient_reference(actual).expect("newly created Phase 2C reference");
                    if (spec.scale - 1.0).abs() > 1e-4 {
                        if let Ok(r) = rt.game.world.get(actual) {
                            r.scale = Some(spec.scale);
                        }
                    }
                    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                    let Some(rec) = st.spawned_refs.get_mut(&ref_id) else {
                        let _ = rt.game.world.set_enabled(actual, false);
                        continue;
                    };
                    rec.world_ref_id = Some(actual.0);
                    st.bridge_to_world.insert(ref_id, actual.0);
                    st.world_to_bridge.insert(actual.0, ref_id);
                    if let Some(vis) = st.runtime_visuals.remove(&ref_id) {
                        st.runtime_visuals.insert(actual.0, vis);
                        st.visual_epoch = st.visual_epoch.wrapping_add(1);
                    }
                    if let Some(owners) = st.companion_owners.remove(&ref_id) {
                        st.companion_owners.entry(actual.0).or_default().extend(owners);
                    }
                    if st.dirty_companions.remove(&ref_id) {
                        st.dirty_companions.insert(actual.0);
                    }
                    merge_actor_layers(&mut st.aggression_layers, ref_id, actual.0);
                    if st.dirty_aggression.remove(&ref_id) {
                        st.dirty_aggression.insert(actual.0);
                    }
                    merge_actor_layers(&mut st.confidence_layers, ref_id, actual.0);
                    if st.dirty_confidence.remove(&ref_id) {
                        st.dirty_confidence.insert(actual.0);
                    }
                } else {
                    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                    st.retire_spawned_ref(ref_id);
                }
            }
            for ref_id in despawns {
                let actor = FormId(ref_id);
                let _ = rt.game.world.set_enabled(actor, false);
                rt.game.set_mod_companion(actor, false);
                rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::AGGRESSION, Vec::new());
                rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::CONFIDENCE, Vec::new());
            }

            let (companions, dirty_agg, dirty_conf) = {
                let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                // Death ends companion ownership even if resurrection happened before sync.
                // AV layers belong to the reference and survive death until target or owner retirement.
                for actor in rt.game.take_codemod_companion_deaths() {
                    st.companion_owners.remove(&actor.0);
                    st.dirty_companions.remove(&actor.0);
                }
                let targets: BTreeSet<_> = st.dirty_companions.iter()
                    .chain(&st.dirty_aggression).chain(&st.dirty_confidence).copied().collect();
                for id in targets {
                    let actor = FormId(id);
                    let base = rt.game.world.get(actor).ok()
                        .filter(|state| state.enabled()).map(|state| state.base);
                    if actor != FormId::PLAYER_REF
                        && !base.is_some_and(|base| fnv_game::ai::is_actor_base(rt.game.world.forms, base))
                    {
                        st.clear_actor_target(id);
                        rt.game.set_mod_companion(actor, false);
                        rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::AGGRESSION, Vec::new());
                        rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::CONFIDENCE, Vec::new());
                    } else if rt.game.is_dead(actor) {
                        st.companion_owners.remove(&id);
                    }
                }
                let comp: Vec<(u32, bool)> = std::mem::take(&mut st.dirty_companions)
                    .into_iter()
                    .map(|actor| {
                        let key = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                        let enabled = st
                            .companion_owners
                            .get(&key)
                            .is_some_and(|owners| !owners.is_empty());
                        (key, enabled)
                    })
                    .collect();
                let agg: Vec<(u32, Vec<fnv_game::code_mod::AvLayer>)> =
                    std::mem::take(&mut st.dirty_aggression)
                        .into_iter()
                        .map(|actor| {
                            let key = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            let layers = st
                                .aggression_layers
                                .get(&key)
                                .cloned()
                                .map(to_av_layers)
                                .unwrap_or_default();
                            (key, layers)
                        })
                        .collect();
                let conf: Vec<(u32, Vec<fnv_game::code_mod::AvLayer>)> =
                    std::mem::take(&mut st.dirty_confidence)
                        .into_iter()
                        .map(|actor| {
                            let key = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            let layers = st
                                .confidence_layers
                                .get(&key)
                                .cloned()
                                .map(to_av_layers)
                                .unwrap_or_default();
                            (key, layers)
                        })
                        .collect();
                (comp, agg, conf)
            };
            for (actor, enabled) in companions {
                rt.game.set_mod_companion(FormId(actor), enabled);
            }
            for (actor, layers) in dirty_agg {
                rt.game.set_codemod_av_layers(
                    FormId(actor),
                    fnv_game::actor_values::AGGRESSION,
                    layers,
                );
            }
            for (actor, layers) in dirty_conf {
                rt.game.set_codemod_av_layers(
                    FormId(actor),
                    fnv_game::actor_values::CONFIDENCE,
                    layers,
                );
            }

            // Tick active encounter spawners: prune dead/disabled refs & spawn up to `max_alive`.
            let spawner_work: Vec<(u64, u32, [f32; 3], f32)> = {
                let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                let mut to_spawn = Vec::new();
                let mut retired = Vec::new();
                for (&tok, sp) in st.spawners.iter_mut() {
                    sp.spawned_refs.retain(|&r| {
                        let fid = FormId(r);
                        let alive = rt.game.world.peek(fid).is_some_and(|s| s.enabled()) && !rt.game.is_dead(fid);
                        if !alive {
                            retired.push(r);
                        }
                        alive
                    });
                    let alive = sp.spawned_refs.len();
                    sp.cooldown = (sp.cooldown - dt).max(0.0);
                    if sp.cooldown <= 0.0
                        && alive < usize::from(sp.spec.max_alive)
                        && !sp.spec.actor_bases.is_empty()
                    {
                        let idx = alive % sp.spec.actor_bases.len();
                        let base = sp.spec.actor_bases[idx];
                        let angle = (alive as f32) * 2.094_395_2;
                        let r_off = (sp.spec.radius * 0.25).min(128.0);
                        let pos = [
                            sp.spec.center[0] + angle.cos() * r_off,
                            sp.spec.center[1] + angle.sin() * r_off,
                            sp.spec.center[2],
                        ];
                        sp.cooldown = sp.spec.respawn_secs.max(0.25);
                        to_spawn.push((tok, base, pos, sp.spec.respawn_secs));
                    }
                }
                for id in retired {
                    st.retire_world_target(id);
                }
                to_spawn
            };
            for (tok, base, pos, _) in spawner_work {
                if let Ok(actual) = rt.game.create_at(FormId(base), player_cell, pos, [0.0; 3]) {
                    rt.game.world.mark_transient_reference(actual).expect("newly created encounter reference");
                    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(sp) = st.spawners.get_mut(&tok) {
                        sp.spawned_refs.push(actual.0);
                    } else {
                        let _ = rt.game.world.set_enabled(actual, false);
                    }
                }
            }
        });
    }

    // 4. Play any queued `say-line` voice clips + compute PCM amplitude envelope for `lips.rs`.
    for req in voices {
        let mut envelope = Vec::new();
        if let (Some(ref asset_path), Some(ref b2a)) = (&req.audio_asset, &bridge2a) {
            if let Ok(bytes) = b2a.read_mod_asset(
                &req.owner_mod_id,
                asset_path,
                &[".wav", ".ogg"],
                crate::codemod_p2a::MAX_MOD_ASSET_BYTES,
            ) {
                let decoded = if asset_path.to_ascii_lowercase().ends_with(".wav") {
                    crate::sfx::PcmSound::from_wav(&bytes)
                } else {
                    crate::sfx::PcmSound::from_encoded(bytes)
                };
                if let Ok(pcm) = decoded {
                    envelope = pcm.pcm_envelope_30hz();
                    if let Some(ref mut assets) = pcm_assets {
                        let handle = assets.add(pcm);
                        commands.spawn((
                            bevy::audio::AudioPlayer(handle),
                            bevy::audio::PlaybackSettings {
                                mode: bevy::audio::PlaybackMode::Despawn,
                                ..default()
                            },
                            crate::audio_out::SoundCategory::Voice,
                        ));
                    }
                }
            }
        }
        bridge.push_active_voice(req.owner_mod_id, req.actor, req.text, req.duration_secs, envelope);
    }
}

fn apply_combat_form_overlay(
    forms: &mut fnv_combat::CombatForms,
    fid: FormId,
    sig: [u8; 4],
    spec_opt: Option<&RuntimeFormSpec>,
    layers: &[FormLayerEntry],
) {
    if sig == *b"WEAP" {
        let mut ws = spec_opt
            .and_then(|s| match s {
                RuntimeFormSpec::Weapon(w) => {
                    w.clone_from.and_then(|src| forms.original_weapon(FormId(src)).cloned())
                }
                _ => None,
            })
            .or_else(|| forms.original_weapon(fid).cloned())
            .unwrap_or_default();
        if let Some(RuntimeFormSpec::Weapon(w)) = spec_opt {
            if let Some(d) = w.damage {
                ws.base_damage = d.round().max(0.0) as i32;
            }
            if let Some(fr) = w.fire_rate {
                ws.fire_rate = fr;
            }
            if let Some(sp) = w.spread {
                ws.min_spread = sp;
            }
            if let Some(clip) = w.clip_size {
                ws.clip_size = u32::from(clip);
            }
            if let Some(ammo) = w.ammo {
                ws.ammo = Some(FormId(ammo));
            }
        }
        for layer in layers {
            if let Some(d) = layer.patch.damage {
                ws.base_damage = fold_f32(ws.base_damage as f32, d, layer.weight, layer.mode)
                    .round()
                    .max(0.0) as i32;
            }
            if let Some(fr) = layer.patch.fire_rate {
                ws.fire_rate = fold_f32(ws.fire_rate, fr, layer.weight, layer.mode).max(0.05);
            }
            if let Some(sp) = layer.patch.spread {
                ws.min_spread = fold_f32(ws.min_spread, sp, layer.weight, layer.mode).max(0.0);
            }
        }
        forms.upsert_runtime_weapon(fid, ws);
    } else if sig == *b"ARMO" {
        let mut ar = spec_opt
            .and_then(|s| match s {
                RuntimeFormSpec::Armor(a) => {
                    a.clone_from.and_then(|src| forms.original_armor(FormId(src)).cloned())
                }
                _ => None,
            })
            .or_else(|| forms.original_armor(fid).cloned())
            .unwrap_or_default();
        if let Some(RuntimeFormSpec::Armor(a)) = spec_opt {
            if let Some(dt) = a.dt {
                ar.dt = dt;
            }
            if let Some(dr) = a.dr {
                ar.dr_raw = (dr * 100.0).round() as i32;
            }
        }
        for layer in layers {
            if let Some(dt) = layer.patch.dt {
                ar.dt = fold_f32(ar.dt, dt, layer.weight, layer.mode).max(0.0);
            }
            if let Some(dr) = layer.patch.dr {
                let cur_dr = ar.dr_raw as f32 / 100.0;
                ar.dr_raw = (fold_f32(cur_dr, dr, layer.weight, layer.mode).clamp(0.0, 100.0) * 100.0).round() as i32;
            }
        }
        forms.upsert_runtime_armor(fid, ar);
    } else if sig == *b"AMMO" {
        let mut am = spec_opt
            .and_then(|s| match s {
                RuntimeFormSpec::Ammo(a) => {
                    a.clone_from.and_then(|src| forms.original_ammo(FormId(src)).cloned())
                }
                _ => None,
            })
            .or_else(|| forms.original_ammo(fid).cloned())
            .unwrap_or_default();
        if let Some(RuntimeFormSpec::Ammo(a)) = spec_opt {
            am.name = Some(a.name.clone());
            if let Some(ref sn) = a.short_name {
                am.short_name = Some(sn.clone());
            }
            if let Some(v) = a.value {
                am.value = v as i32;
            }
            if let Some(w) = a.weight {
                am.weight = w;
            }
        }
        for layer in layers {
            if let Some(ref name) = layer.patch.name {
                am.name = Some(name.clone());
            }
            if let Some(v) = layer.patch.value {
                am.value = fold_f32(am.value as f32, v as f32, layer.weight, layer.mode)
                    .round()
                    .max(0.0) as i32;
            }
            if let Some(w) = layer.patch.weight {
                am.weight = fold_f32(am.weight, w, layer.weight, layer.mode).max(0.0);
            }
        }
        forms.upsert_runtime_ammo(fid, am);
    }
}

/// A perk a code mod registered (`define-perk`), as the game's data holds a PERK. With
/// `clone-from` naming a perk, that perk's picture, requirements and effects are the
/// start; else it has no picture, no requirement and no effect of its own. `name` is the
/// name after the form's layers.
///
/// As for a plugin's perks, the level-up list offers it when it is playable and its
/// least level is 1 or more (`fnv_game::levelup::PerkSheet::of_player`).
fn runtime_perk_def(
    data: &fnv_game::GameData,
    spec: &fnv_codemod::phase2c::PerkDef,
    name: Option<&str>,
) -> fnv_game::data::PerkDef {
    let mut def = match spec.clone_from.and_then(|src| data.perk(FormId(src))) {
        Some(src) => src.clone(),
        None => fnv_game::data::PerkDef { conditions: Some(Vec::new()), ..Default::default() },
    };
    def.name = name.unwrap_or(&spec.name).to_string();
    def.description = spec.description.clone();
    def.min_level = spec.min_level;
    def.ranks = spec.ranks.max(1);
    def.playable = spec.playable;
    def
}

fn build_base_form(forms: &fnv_sim::FormStore, id: FormId, spec: &RuntimeFormSpec) -> BaseForm {
    if let Some(clone_from) = spec.clone_from() {
        if let Some(src) = forms.bases.get(&FormId(clone_from)) {
            let mut b = src.clone();
            b.id = id;
            b.edid = Some(spec.key().to_string());
            b.name = Some(spec.name().to_string());
            apply_spec_to_base_form(&mut b, spec);
            return b;
        }
    }
    let data = match spec {
        RuntimeFormSpec::Weapon(w) => {
            BaseData::Item(Item::minimal(ItemKind::Weapon, w.value.map(|v| v as i32), Some(w.weight.unwrap_or(2.0))))
        }
        RuntimeFormSpec::Ammo(a) => {
            BaseData::Item(Item::minimal(ItemKind::Ammo, a.value.map(|v| v as i32), Some(a.weight.unwrap_or(0.0))))
        }
        RuntimeFormSpec::Armor(a) => {
            BaseData::Item(Item::minimal(ItemKind::Armor, a.value.map(|v| v as i32), Some(a.weight.unwrap_or(5.0))))
        }
        RuntimeFormSpec::Consumable(c) => {
            BaseData::Item(Item::minimal(ItemKind::Aid, c.value.map(|v| v as i32), Some(c.weight.unwrap_or(0.5))))
        }
        RuntimeFormSpec::Misc(m) => {
            BaseData::Item(Item::minimal(ItemKind::Misc, m.value.map(|v| v as i32), Some(m.weight.unwrap_or(1.0))))
        }
        RuntimeFormSpec::Npc(n) => BaseData::Actor(fnv_sim::forms::ActorBase {
            entries: n
                .inventory
                .iter()
                .map(|i| Entry::new(FormId(i.item), i.count as i32))
                .collect(),
            attributes: None,
        }),
        RuntimeFormSpec::WorldObject(wo) => match wo.kind {
            fnv_codemod::phase2c::WorldObjectKind::Activator
            | fnv_codemod::phase2c::WorldObjectKind::Static
            | fnv_codemod::phase2c::WorldObjectKind::Light => BaseData::Activator,
            fnv_codemod::phase2c::WorldObjectKind::Container => {
                BaseData::Container(fnv_sim::forms::Container {
                    respawns: false,
                    entries: Vec::new(),
                })
            }
        },
        RuntimeFormSpec::Perk(_) | RuntimeFormSpec::Faction(_) => BaseData::Activator,
    };
    BaseForm {
        id,
        sig: spec.kind().sig(),
        edid: Some(spec.key().to_string()),
        name: Some(spec.name().to_string()),
        script: None,
        prompt: None,
        voice_filter: false,
        data,
    }
}

fn apply_spec_to_base_form(base: &mut BaseForm, spec: &RuntimeFormSpec) {
    match spec {
        RuntimeFormSpec::Weapon(w) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = w.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = w.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Ammo(a) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = a.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = a.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Armor(a) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = a.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = a.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Consumable(c) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = c.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = c.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Misc(m) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = m.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = m.weight {
                    item.weight = Some(wt);
                }
            }
        }
        _ => {}
    }
}

/// Process pending `open-dialogue` calls, keyboard/click choice selection, and
/// `on-dialogue-choice` responses for Code Mods 0.2 programmatic dialogue.
#[allow(clippy::too_many_arguments)]
fn codemod_dialogue_input(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    bridge: Res<Phase2cBridge>,
    mut sim: ResMut<crate::sim::SimState>,
    mut script: ResMut<crate::script::ScriptState>,
    mut menu: ResMut<crate::dialogue_menu::DialogueMenu>,
    clicks: Query<(&crate::ui_pointer::PointerState, &crate::dialogue::ChoiceButton), Changed<crate::ui_pointer::PointerState>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    // 1. Open any pending `open-dialogue(npc, node_id)` request (strictly scoped to caller mod).
    if let Some((owner_mod_id, npc, node_id)) = bridge.take_pending_open_dialogue() {
        let world_npc = bridge.resolve_world_ref(npc);
        let base_id = sim.base_of(world_npc).or_else(|| sim.base_of(npc)).map(|f| f.0);
        if let Some(root) = bridge
            .find_dialogue_root_for_mod(&owner_mod_id, npc, base_id, Some(&node_id))
            .or_else(|| bridge.find_dialogue_root_for_mod(&owner_mod_id, npc, base_id, None))
        {
            if let Some(rt) = script.rt.as_mut() {
                let speaker_name = base_id
                    .and_then(|b| sim.name(FormId(b)).map(|s| s.to_string()))
                    .unwrap_or_else(|| format!("0x{npc:08X}"));
                let evaluated = crate::script::with_world(rt, &mut sim, |rt| {
                    root.choices
                        .iter()
                        .map(|c| evaluate_dialogue_choice(c, &mut rt.game))
                        .collect::<Vec<_>>()
                });
                bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
                    owner_mod_id,
                    root_token: Some(root.token.get()),
                    npc,
                    speaker_name,
                    node_id: root.node_id,
                    line_text: Some(root.greeting),
                    line_remaining: 0.0,
                    choices: evaluated,
                    selected: 0,
                    close_after_line: false,
                }));
            }
        }
    }

    let Some(mut active) = bridge.active_dialogue() else {
        return;
    };

    // 2. Advance spoken line timer if a voiced response line is playing.
    if active.line_remaining > 0.0 {
        active.line_remaining = (active.line_remaining - dt).max(0.0);
        if active.line_remaining <= 0.0 {
            if active.close_after_line {
                bridge.set_active_dialogue(None);
                menu.view = None;
                return;
            }
            active.line_text = None;
        }
        bridge.set_active_dialogue(Some(active));
        return;
    }

    // 3. Handle Escape / Tab to close, Up/Down to navigate, Enter/Space or click to pick.
    if keys.just_pressed(KeyCode::Escape) || keys.just_pressed(KeyCode::Tab) {
        bridge.set_active_dialogue(None);
        menu.view = None;
        return;
    }
    let count = active.choices.len();
    if count > 0 {
        if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
            active.selected = active.selected.saturating_sub(1);
        }
        if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
            active.selected = (active.selected + 1).min(count - 1);
        }
    }
    let mut picked: Option<usize> = None;
    for (ptr, btn) in &clicks {
        if *ptr == crate::ui_pointer::PointerState::Pressed && btn.0 < count {
            picked = Some(btn.0);
        }
    }
    if picked.is_none()
        && count > 0
        && (keys.just_pressed(KeyCode::Enter)
            || keys.just_pressed(KeyCode::NumpadEnter)
            || keys.just_pressed(KeyCode::Space))
    {
        picked = Some(active.selected);
    }

    if let Some(idx) = picked {
        let choice = active.choices[idx].clone();
        if choice.goodbye {
            bridge.set_active_dialogue(None);
            menu.view = None;
            return;
        }
        let event = fnv_codemod::phase2c::DialogueChoiceEvent {
            npc: active.npc,
            node_id: active.node_id.clone(),
            choice_id: choice.id.clone(),
            check_passed: choice.check_passed,
        };
        let resp: Option<DialogueResponse> = script.rt.as_mut().and_then(|rt| {
            crate::codemods::run_dialogue_choice(rt, &mut sim, &active.owner_mod_id, &event)
        });
        if let Some(resp) = resp {
            if !resp.text.is_empty() && resp.duration_secs > 0.0 {
                let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                push_pending_voice_bounded(
                    &mut st.pending_voice,
                    CodemodVoiceRequest {
                        owner_mod_id: active.owner_mod_id.clone(),
                        actor: active.npc,
                        text: resp.text.clone(),
                        audio_asset: resp.audio_asset.clone(),
                        duration_secs: resp.duration_secs,
                    },
                );
            }
            if resp.close && resp.duration_secs <= 0.0 {
                bridge.set_active_dialogue(None);
                menu.view = None;
                return;
            }
            let evaluated = script.rt.as_mut().map(|rt| {
                crate::script::with_world(rt, &mut sim, |rt| {
                    resp.choices
                        .iter()
                        .map(|c| evaluate_dialogue_choice(c, &mut rt.game))
                        .collect::<Vec<_>>()
                })
            }).unwrap_or_default();
            active.node_id = if resp.next_node_id.is_empty() {
                active.node_id
            } else {
                resp.next_node_id
            };
            active.line_text = (!resp.text.is_empty()).then_some(resp.text);
            active.line_remaining = resp.duration_secs.max(0.0);
            active.choices = evaluated;
            active.selected = 0;
            active.close_after_line = resp.close;
            bridge.set_active_dialogue(Some(active));
        } else {
            bridge.set_active_dialogue(None);
            menu.view = None;
        }
    } else {
        bridge.set_active_dialogue(Some(active));
    }
}

/// Publish the active programmatic dialogue into `DialogueMenu` right before `DrawMenu`
/// so it draws with native NVForever fonts, red check-failure frames, and `[Tab] Goodbye`.
fn codemod_dialogue_draw(
    bridge: Res<Phase2cBridge>,
    mut menu: ResMut<crate::dialogue_menu::DialogueMenu>,
) {
    // Never clobber an active vanilla conversation (`crate::dialogue::draw` runs immediately before us).
    if menu.view.is_some() {
        return;
    }
    let Some(active) = bridge.active_dialogue() else {
        return;
    };
    let speaking = active.line_remaining > 0.0;
    let choices = if speaking {
        Vec::new()
    } else {
        active
            .choices
            .iter()
            .map(|c| crate::dialogue_menu::ChoiceRow {
                label: c.label.clone(),
                darkened: false,
                short: c.has_check && !c.check_passed,
            })
            .collect()
    };
    let goodbye = active.choices.iter().any(|c| c.goodbye);
    menu.selected = active.selected.min(choices.len().saturating_sub(1));
    menu.view = Some(crate::dialogue_menu::MenuView {
        speaker: active.speaker_name,
        line: if speaking { active.line_text } else { None },
        choices,
        goodbye,
    });
}

pub struct Phase2cPlugin;

impl Plugin for Phase2cPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModForms.configure(app);
        app.init_resource::<Phase2cBridge>()
            .add_systems(
                Update,
                (sync_phase2c_world, codemod_dialogue_input)
                    .chain()
                    .in_set(crate::ScriptStep::CodeModForms)
                    .run_if(in_state(crate::PlayState::Playing))
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                codemod_dialogue_draw
                    .in_set(crate::PlaySet::Ui)
                    .after(crate::dialogue::draw)
                    .before(crate::dialogue_menu::DrawMenu)
                    .run_if(crate::codemods::host_active_or_standalone),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{
        BlendMode, InstanceGeneration, LayerName, OwnerScope, SessionEpoch, TierKind,
    };
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase2c::{
        ActivatorTarget, AiOrderSpec, DialogueChoice, DialogueTarget, EncounterSpawnerSpec,
        Phase2cAction, Phase2cCommand, Phase2cHost, SpawnRefSpec,
    };
    use fnv_codemod::{RetireReason, ScopeEvent};

    fn test_owner(mod_id: &str, generation: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch(1),
            mod_id.to_owned(),
            InstanceGeneration(generation),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn bidirectional_ref_translation_for_activator_dialogue_voice_ai_and_retire() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("mod-a", 1);
        let tok_ref = HandleToken::new(1).unwrap();
        let tok_tgt = HandleToken::new(2).unwrap();
        let tok_act = HandleToken::new(3).unwrap();
        let tok_dlg = HandleToken::new(4).unwrap();
        let tok_ai = HandleToken::new(5).unwrap();

        let bridge_actor = bridge.allocate_world_ref(0xFE7F_8001).unwrap();
        let bridge_target = bridge.allocate_world_ref(0xFE7F_8002).unwrap();
        let live_actor = 0xFF00_0010;
        let live_target = 0xFF00_0011;

        // Spawn two refs and record bridge <-> world mapping as `sync_phase2c_world` does.
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: owner.clone(),
                token: tok_ref,
                ref_id: bridge_actor,
                spec: SpawnRefSpec {
                    base: 0xFE7F_8001,
                    cell: None,
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.5,
                },
            }),
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: owner.clone(),
                token: tok_tgt,
                ref_id: bridge_target,
                spec: SpawnRefSpec {
                    base: 0xFE7F_8002,
                    cell: None,
                    position: [10.0, 0.0, 0.0],
                    rotation: [0.0; 3],
                    scale: 1.0,
                },
            }),
        ]);
        {
            let mut st = bridge.state.lock().unwrap();
            st.spawned_refs.get_mut(&bridge_actor).unwrap().world_ref_id = Some(live_actor);
            st.spawned_refs.get_mut(&bridge_target).unwrap().world_ref_id = Some(live_target);
            st.bridge_to_world.insert(bridge_actor, live_actor);
            st.world_to_bridge.insert(live_actor, bridge_actor);
            st.bridge_to_world.insert(bridge_target, live_target);
            st.world_to_bridge.insert(live_target, bridge_target);
        }

        // Register activator prompt, dialogue root, companion, and Follow(bridge_actor -> bridge_target).
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::RegisterActivatorPrompt {
                owner: owner.clone(),
                token: tok_act,
                target: ActivatorTarget::WorldRef(bridge_actor),
                prompt_text: "Beacon".into(),
                verb: "Tune".into(),
            }),
            Phase2cAction::Command(Phase2cCommand::RegisterDialogueRoot {
                owner: owner.clone(),
                token: tok_dlg,
                target: DialogueTarget::ActorRef(bridge_actor),
                node_id: "root".into(),
                greeting: "Hi".into(),
                choices: vec![DialogueChoice {
                    id: "bye".into(),
                    text: "Bye".into(),
                    check: None,
                    goodbye: true,
                }],
            }),
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner.clone(),
                actor: bridge_actor,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetAiOrder {
                owner: owner.clone(),
                token: tok_ai,
                actor: bridge_actor,
                order: AiOrderSpec::Follow {
                    target: bridge_target,
                    distance: 120.0,
                },
            }),
        ]);

        // Live world ref resolves activator prompt, dialogue root, and reverse bridge ref.
        assert_eq!(bridge.resolve_bridge_ref(live_actor), bridge_actor);
        assert!(bridge.activator_prompt(live_actor, None).is_some());
        assert!(bridge.find_dialogue_root(live_actor, None, Some("root")).is_some());

        // Cross-mod isolation: mod-b cannot look up mod-a's root.
        assert!(bridge.find_dialogue_root_for_mod("mod-b", live_actor, None, Some("root")).is_none());
        assert!(bridge.find_dialogue_root_for_mod("mod-a", live_actor, None, Some("root")).is_some());

        // Voice lip-sync works when pushed with bridge_actor and queried with live_actor.
        bridge.push_active_voice("mod-a".into(), bridge_actor, "Hello".into(), 2.0, vec![0.75]);
        assert!((bridge.jaw_open(live_actor).unwrap() - 0.75).abs() < 1e-4);

        // AI Follow translates BOTH actor and target to live world ref IDs.
        let (sets, _) = bridge.drain_ai_updates();
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].0, live_actor);
        assert_eq!(
            sets[0].2,
            AiOrderSpec::Follow {
                target: live_target,
                distance: 120.0,
            }
        );

        // Retiring owner pushes LIVE world IDs for AI clear & companion removal BEFORE clearing maps,
        // and purges active voices for that mod.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner.clone(),
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        let (_, clears) = bridge.drain_ai_updates();
        assert_eq!(clears, vec![live_actor]);
        assert!(bridge.jaw_open(live_actor).is_none());
        let st = bridge.state.lock().unwrap();
        assert!(!st.dirty_companions.contains(&live_actor));
        assert!(st.pending_despawn_refs.contains(&live_actor));
        assert!(!st.companion_owners.contains_key(&live_actor));
    }

    #[test]
    fn plan_runtime_forms_restore_avoids_duplicate_form_id_collision() {
        let bridge = Phase2cBridge::default();
        // Mod A already owns CODEMOD_RUNTIME_FORM_BASE for ("mod-a", "sword").
        let first = bridge
            .allocate_runtime_form("mod-a", "sword", fnv_codemod::phase2c::RuntimeFormKind::Weapon)
            .unwrap();
        assert_eq!(first, CODEMOD_RUNTIME_FORM_BASE);

        // A save claims ("mod-b", "rifle") ALSO had CODEMOD_RUNTIME_FORM_BASE.
        let section = RuntimeFormsSection::new(vec![fnv_save::RuntimeFormBinding {
            mod_id: "mod-b".into(),
            content_key: "rifle".into(),
            kind: "weapon".into(),
            form_id: CODEMOD_RUNTIME_FORM_BASE,
            fallback_name: Some("Rifle".into()),
            fallback_base: None,
        }]);
        let loaded = BTreeSet::from(["mod-a".to_owned(), "mod-b".to_owned()]);
        let (rebind, tombstones) = bridge.plan_runtime_forms_restore(&section, &loaded);
        assert!(tombstones.is_empty());
        let new_id = *rebind.get(&CODEMOD_RUNTIME_FORM_BASE).expect("collision must rebind");
        assert_ne!(new_id, CODEMOD_RUNTIME_FORM_BASE);
        assert_eq!(bridge.resolve_runtime_form("mod-a", "sword"), Some(CODEMOD_RUNTIME_FORM_BASE));
        assert_eq!(bridge.resolve_runtime_form("mod-b", "rifle"), Some(new_id));
    }

    #[test]
    fn release_dialogue_handle_checks_owner_and_closes_active_dialogue() {
        let bridge = Phase2cBridge::default();
        let owner_a = test_owner("mod-a", 1);
        let owner_b = test_owner("mod-b", 1);
        let tok_dlg = HandleToken::new(77).unwrap();

        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::RegisterDialogueRoot {
            owner: owner_a.clone(),
            token: tok_dlg,
            target: DialogueTarget::ActorRef(0x14),
            node_id: "root".into(),
            greeting: "Hi".into(),
            choices: Vec::new(),
        })]);
        bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
            owner_mod_id: "mod-a".into(),
            root_token: Some(tok_dlg.get()),
            npc: 0x14,
            speaker_name: "Vera".into(),
            node_id: "root".into(),
            line_text: None,
            line_remaining: 0.0,
            choices: Vec::new(),
            selected: 0,
            close_after_line: false,
        }));

        let dlg_res = fnv_codemod::owned_handles::OwnedResource::new(
            fnv_codemod::owned_handles::HandleKind::DialogueTree,
            tok_dlg.get(),
        );
        // Mod B releasing token 77 must NOT remove Mod A's dialogue root or close active dialogue.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner_b,
            released: vec![(tok_dlg, dlg_res)],
        })]);
        assert!(bridge.active_dialogue().is_some());
        assert!(bridge.find_dialogue_root(0x14, None, Some("root")).is_some());

        // Mod A releasing token 77 removes the root AND closes active dialogue.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner_a,
            released: vec![(tok_dlg, dlg_res)],
        })]);
        assert!(bridge.active_dialogue().is_none());
        assert!(bridge.find_dialogue_root(0x14, None, Some("root")).is_none());
    }

    #[test]
    fn fold_stat_layers_and_spawner_registration_mark_dirty_and_clean_on_retire() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("mod-ai", 1);
        let tok_sp = HandleToken::new(91).unwrap();
        let layer = LayerName::new("aggro-boost").unwrap();

        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: owner.clone(),
                load_ordinal: 0,
                actor: 0x100,
                name: layer.clone(),
                priority: 10,
                weight: 1.0,
                mode: BlendMode::Override,
                value: 3,
            }),
            Phase2cAction::Command(Phase2cCommand::RegisterEncounterSpawner {
                owner: owner.clone(),
                token: tok_sp,
                spec: EncounterSpawnerSpec {
                    name: "raiders".into(),
                    center: [0.0, 0.0, 0.0],
                    radius: 256.0,
                    actor_bases: vec![0x0010_4E83],
                    max_alive: 2,
                    respawn_secs: 5.0,
                },
            }),
        ]);
        {
            let st = bridge.state.lock().unwrap();
            assert!(st.dirty_aggression.contains(&0x100));
            let folded = fold_stat_layers(0.0, &st.aggression_layers[&0x100], 3.0);
            assert_eq!(folded, 3.0);
            assert!(st.spawners.contains_key(&tok_sp.get()));
        }

        // Retiring owner clears layers, marks actor dirty for restoration, and retires spawner.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        let st = bridge.state.lock().unwrap();
        assert!(st.aggression_layers.is_empty());
        assert!(st.dirty_aggression.contains(&0x100));
        assert!(st.spawners.is_empty());
    }

    #[test]
    fn combat_form_layer_refold_does_not_compound_add_or_multiply() {
        let mut forms = fnv_combat::CombatForms::default();
        let fid = FormId(0x0000_4344);
        let base = fnv_combat::data::WeaponStats {
            base_damage: 30,
            ..Default::default()
        };
        forms.weapons.insert(fid, base);
        forms.sigs.insert(fid, *b"WEAP");

        let layer_mul = FormLayerEntry {
            owner: test_owner("mod-a", 1),
            load_ordinal: 0,
            name: LayerName::new("double-dmg").unwrap(),
            priority: 10,
            weight: 1.0,
            mode: BlendMode::Multiply,
            patch: FormLayerPatch {
                damage: Some(2.0),
                ..Default::default()
            },
        };
        let layer_add = FormLayerEntry {
            owner: test_owner("mod-b", 1),
            load_ordinal: 1,
            name: LayerName::new("bonus-dmg").unwrap(),
            priority: 20,
            weight: 1.0,
            mode: BlendMode::Add,
            patch: FormLayerPatch {
                damage: Some(15.0),
                ..Default::default()
            },
        };

        // First fold with Multiply(2.0) -> 30 * 2 = 60.
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, std::slice::from_ref(&layer_mul));
        assert_eq!(forms.weapons[&fid].base_damage, 60);

        // Repeated re-fold with the exact same Multiply(2.0) must stay 60 (NOT compound to 120!).
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, std::slice::from_ref(&layer_mul));
        assert_eq!(forms.weapons[&fid].base_damage, 60);

        // Adding a second layer Add(15.0) folds from vanilla 30 -> (30 * 2) + 15 = 75.
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, &[layer_mul.clone(), layer_add.clone()]);
        assert_eq!(forms.weapons[&fid].base_damage, 75);

        // Removing layer_mul while keeping layer_add drops Multiply cleanly: 30 + 15 = 45!
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, &[layer_add]);
        assert_eq!(forms.weapons[&fid].base_damage, 45);
    }

    #[test]
    fn plan_runtime_forms_restore_ignores_non_codemod_form_ids() {
        let bridge = Phase2cBridge::default();
        let section = RuntimeFormsSection {
            version: RuntimeFormsSection::CURRENT_VERSION,
            bindings: vec![
                RuntimeFormBinding {
                    mod_id: "uninstalled-mod".into(),
                    content_key: "player".into(),
                    kind: "npc".into(),
                    form_id: 0x0000_0014,
                    fallback_name: None,
                    fallback_base: None,
                },
                RuntimeFormBinding {
                    mod_id: "loaded-mod".into(),
                    content_key: "caps".into(),
                    kind: "misc".into(),
                    form_id: 0x0000_000F,
                    fallback_name: None,
                    fallback_base: None,
                },
            ],
        };
        let loaded = BTreeSet::from(["loaded-mod".to_string()]);
        let (rebind, tombstones) = bridge.plan_runtime_forms_restore(&section, &loaded);
        assert!(rebind.is_empty(), "vanilla FormIDs must never be rebound");
        assert!(tombstones.is_empty(), "vanilla FormIDs must never be tombstoned");
    }

    #[test]
    fn voice_queues_are_bounded_and_uncommitted_allocate_does_not_leak_export() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("voice-mod", 1);
        for i in 0..100u32 {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SayLine {
                owner: owner.clone(),
                actor: 0x0010_0000 + i,
                text: format!("line {i}"),
                audio_asset: None,
                duration_secs: 2.0,
            })]);
        }
        let drained = bridge.drain_pending_voice();
        assert_eq!(drained.len(), MAX_PENDING_VOICES);

        for i in 0..120u32 {
            bridge.push_active_voice("voice-mod".into(), 0x0020_0000 + i, format!("v{i}"), 5.0, vec![0.5]);
        }
        assert_eq!(
            bridge.state.lock().unwrap().active_voices.len(),
            MAX_ACTIVE_VOICES
        );

        // Calling allocate_runtime_form without committing DefineRuntimeForm (e.g. guest trap
        // rollback) must NOT leak entries into export_runtime_forms_section().
        let id = bridge
            .allocate_runtime_form("trap-mod", "uncommitted_sword", RuntimeFormKind::Weapon)
            .unwrap();
        assert!(fnv_save::is_codemod_runtime_form(id));
        assert!(
            bridge.export_runtime_forms_section().is_none(),
            "uncommitted allocate_runtime_form must not leak into runtime_forms_v1 export"
        );
    }

    const SYNC_NPC_BASE: u32 = 0x200;
    const SYNC_BOONE_BASE: u32 = 0x201;
    const SYNC_CELL: u32 = 0x300;
    const SYNC_NPC_REF: u32 = 0x400;
    const SYNC_BOONE_REF: u32 = 0x401;

    fn build_actor_play_world(dir: &std::path::Path, bridge: &Phase2cBridge) -> World {
        use crate::script::ScriptState;
        use crate::script_draw::tests::{play_over, record, sub, top};
        use crate::sim::SimState;

        fn cell_group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
            [
                &b"GRUP"[..],
                &((24 + body.len()) as u32).to_le_bytes(),
                &label,
                &kind.to_le_bytes(),
                &[0; 8],
                body,
            ]
            .concat()
        }

        let z = |s: &str| [s.as_bytes(), &[0]].concat();
        let aidt = |agg: u8, conf: u8| {
            let mut d = vec![agg, conf, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            d.extend(0i32.to_le_bytes());
            sub(b"AIDT", d)
        };
        let npcs = [
            record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), aidt(0, 2)]),
            record(
                b"NPC_",
                0,
                SYNC_NPC_BASE,
                &[sub(b"EDID", z("SyncNpcBase")), aidt(1, 2)],
            ),
            record(
                b"NPC_",
                0,
                SYNC_BOONE_BASE,
                &[sub(b"EDID", z("SyncBooneBase")), aidt(1, 3)],
            ),
        ]
        .concat();
        let cell = record(
            b"CELL",
            0,
            SYNC_CELL,
            &[sub(b"EDID", z("SyncActorCell"))],
        );
        let placed = |fid: u32, base: u32| {
            record(
                b"ACHR",
                0,
                fid,
                &[
                    sub(b"NAME", base.to_le_bytes().to_vec()),
                    sub(b"DATA", vec![0; 24]),
                ],
            )
        };
        let refs = [
            placed(SYNC_NPC_REF, SYNC_NPC_BASE),
            placed(SYNC_BOONE_REF, SYNC_BOONE_BASE),
        ]
        .concat();
        let children = cell_group(
            SYNC_CELL.to_le_bytes(),
            6,
            &cell_group(SYNC_CELL.to_le_bytes(), 9, &refs),
        );
        let groups = vec![
            top(b"NPC_", &npcs),
            top(
                b"CELL",
                &cell_group(
                    0i32.to_le_bytes(),
                    2,
                    &cell_group(0i32.to_le_bytes(), 3, &[cell, children].concat()),
                ),
            ),
        ];

        let play = play_over(&groups);
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(bridge.clone());
        let index = fnv_world::WorldIndex::build(play.lo, play.schema);
        world.insert_resource(ScriptState::over_plugins(play.lo.plugins));
        world.insert_resource(SimState::new(play.lo, play.schema, &index));
        world.insert_resource(play);
        world.insert_resource(crate::save::SaveConfig::with_dir(Some(dir.to_owned())));
        world.init_resource::<crate::save::SaveHooks>();
        world.init_resource::<crate::save::SaveWrites>();
        world.init_resource::<crate::save::SaveLog>();
        world.init_resource::<Messages<crate::save::SaveDone>>();
        world.init_resource::<Messages<AppExit>>();
        world
    }

    fn save_and_read_body(world: &mut World, name: &str) -> crate::save::SaveBody {
        crate::save::save_now_for_exit(
            world,
            &crate::save::SaveRequest {
                name: name.into(),
                kind: fnv_save::SaveKind::Manual,
            },
        )
        .unwrap();
        world.write_message(AppExit::Success);
        crate::save::flush_on_exit(world);
        let path = world
            .resource::<crate::save::SaveConfig>()
            .path_of(name)
            .unwrap();
        let plugins = crate::save::plugin_list(&world.resource::<crate::PlayWorld>().0);
        let (_header, body, _) = crate::save::read_for_load(&path, &plugins).unwrap();
        body
    }

    /// A perk a mod registers with `define-perk` is a PERK in the game's data: the
    /// level-up list offers it from its least level, and it is taken as any perk. A
    /// second perk cloned from it starts from its values. Both go when the mod is
    /// retired (#6540).
    #[test]
    fn a_defined_perk_is_a_perk_of_the_game_and_goes_with_its_mod() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::PerkDef;
        use fnv_game::levelup::PerkSheet;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("mod-a", 1);
        let define = |key: &str, name: &str, clone_from: Option<u32>, min_level: u8, token: u64| {
            let form_id = bridge.allocate_runtime_form("mod-a", key, RuntimeFormKind::Perk).unwrap();
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                owner: owner.clone(),
                token: HandleToken::new(token).unwrap(),
                form_id,
                spec: RuntimeFormSpec::Perk(PerkDef {
                    key: key.to_owned(),
                    clone_from,
                    name: name.to_owned(),
                    description: format!("{name} in our own words."),
                    min_level,
                    ranks: 2,
                    playable: true,
                }),
            })]);
            FormId(form_id)
        };
        let first = define("night-shift", "Night Shift", None, 4, 1);
        world.run_system_once(sync_phase2c_world).unwrap();
        let second = define("day-shift", "Day Shift", Some(first.0), 6, 2);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            let p = rt.game.data.perk(first).expect("the first perk is in the game's data");
            assert_eq!((p.name.as_str(), p.min_level, p.ranks, p.playable, p.is_trait, p.hidden), ("Night Shift", 4, 2, true, false, false));
            assert_eq!(p.description, "Night Shift in our own words.");
            assert_eq!(p.conditions, Some(Vec::new()), "no requirement of its own");
            let q = rt.game.data.perk(second).expect("the clone is in the game's data");
            assert_eq!((q.name.as_str(), q.min_level, q.ranks), ("Day Shift", 6, 2));
            assert_eq!(rt.game.data.sig(first), Some(*b"PERK"));
            assert!(!PerkSheet::of_player(&mut rt.game, 3).can_take(first));
            let sheet = PerkSheet::of_player(&mut rt.game, 4);
            assert!(sheet.can_take(first) && sheet.perks.contains(&second) && !sheet.can_take(second));
            assert_eq!(fnv_game::perks::gain_rank(&mut rt.game, first), 1);
        }
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let mut script = world.resource_mut::<crate::script::ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        assert!(!rt.game.data.is_perk(first) && !rt.game.data.is_perk(second));
        assert!(!PerkSheet::of_player(&mut rt.game, 10).perks.contains(&second));
    }

    #[test]
    fn sync_phase2c_world_nonpersistent_av_and_multi_owner_companions_across_save_restore() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::actor_values::{AGGRESSION, CONFIDENCE};
        use fnv_game::functions::{actor_value, inspect_actor_value_base};

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);

        let npc = FormId(SYNC_NPC_REF);
        let boone = FormId(SYNC_BOONE_REF);

        // Boone is a persistent vanilla companion.
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game.extra.entry(boone).or_default().teammate = true;
            assert!(rt.game.is_teammate(boone));
            assert!(!rt.game.is_teammate(npc));
        }

        let owner_a = test_owner("mod-a", 1);
        let owner_b = test_owner("mod-b", 1);
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner_a.clone(),
                actor: SYNC_NPC_REF,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner_b.clone(),
                actor: SYNC_NPC_REF,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner_a.clone(),
                actor: SYNC_BOONE_REF,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: owner_a.clone(),
                load_ordinal: 0,
                actor: SYNC_NPC_REF,
                name: LayerName::new("agg-base").unwrap(),
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Override,
                value: 0,
            }),
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: owner_b.clone(),
                load_ordinal: 1,
                actor: SYNC_NPC_REF,
                name: LayerName::new("agg-delta").unwrap(),
                priority: 1,
                weight: 1.0,
                mode: BlendMode::Add,
                value: 2,
            }),
            Phase2cAction::Command(Phase2cCommand::SetConfidenceLayer {
                owner: owner_a.clone(),
                load_ordinal: 0,
                actor: SYNC_NPC_REF,
                name: LayerName::new("conf-brave").unwrap(),
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Override,
                value: 4,
            }),
        ]);
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert!(!rt.game.extra.get(&npc).is_some_and(|e| e.teammate));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 4.0);
            assert_eq!(inspect_actor_value_base(&rt.game, npc, AGGRESSION).unwrap(), 1.0);
        }

        let all_active = save_and_read_body(&mut world, "both-mods-active");
        assert!(all_active.game.extra[&boone].teammate);
        assert!(!all_active.game.extra.get(&npc).is_some_and(|extra| {
            extra.teammate || extra.actor_values.contains_key(&AGGRESSION)
                || extra.actor_values.contains_key(&CONFIDENCE)
        }));

        // Retire mod-a while mod-b stays active: companion ownership on NPC survives via mod-b,
        // Boone stays vanilla teammate, Aggression recomposes to 3, Confidence restores to 2.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner_a,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert!(rt.game.extra[&boone].teammate);
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 3.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Save while mod-b is still active, then later vanilla SetActorValue sets Aggression = 2.
        let body_while_mod_active = save_and_read_body(&mut world, "while-mod-active");

        // Replace mod-b's layer with Add(+1) and run a persistent vanilla SetActorValue Aggression 2
        // -> live reads clamp(2 + 1) = 3, and save without mods preserves the vanilla 2.
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
            owner: owner_b.clone(),
            load_ordinal: 1,
            actor: SYNC_NPC_REF,
            name: LayerName::new("agg-delta").unwrap(),
            priority: 1,
            weight: 1.0,
            mode: BlendMode::Add,
            value: 1,
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game
                .run_query(
                    "Begin Function { }\nSetActorValue Aggression 2\nEnd\n",
                    fnv_game::game::RunCtx {
                        self_ref: Some(npc),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 3.0);
        }
        let body_after_vanilla_edit = save_and_read_body(&mut world, "after-vanilla-edit");

        // Retiring the last owner (mod-b) removes mod-only companion and clears mod AV layers.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner_b,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
        }

        // Read both saves in a detached Game fixture without starting a mod host.
        let clean_bridge = Phase2cBridge::default();
        let mut clean = build_actor_play_world(dir.path(), &clean_bridge);
        clean.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.restore_save(&mut sim, body_while_mod_active.game).unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);

            rt.restore_save(&mut sim, body_after_vanilla_edit.game).unwrap();
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
        });
    }

    #[test]
    fn sync_phase2c_retires_companion_owners_on_death_and_creator_retirement() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::actor_values::AGGRESSION;
        use fnv_game::functions::actor_value;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let a = test_owner("mod-a", 1);
        let b = test_owner("mod-b", 1);
        let token = HandleToken::new(1).unwrap();
        let alias = bridge.allocate_world_ref(SYNC_NPC_BASE).unwrap();
        let register = |owner: &OwnerScope, actor| {
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner.clone(),
                actor,
                enabled: true,
            })
        };
        let layer = |actor, value| {
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: b.clone(),
                load_ordinal: 1,
                actor,
                name: LayerName::new("rage").unwrap(),
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Override,
                value,
            })
        };
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: a.clone(),
                token,
                ref_id: alias,
                spec: SpawnRefSpec {
                    base: SYNC_NPC_BASE,
                    cell: Some(SYNC_CELL),
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                },
            }),
            register(&a, alias),
            register(&b, alias),
            register(&b, SYNC_NPC_REF),
            layer(alias, 3),
        ]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let live = FormId(bridge.resolve_world_ref(alias));
        assert_ne!(live.0, alias);
        let assert_actor = |world: &mut World, check: fn(&mut fnv_game::Game<'_>, FormId)| {
            world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
                let mut script = world.resource_mut::<crate::script::ScriptState>();
                crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                    check(&mut rt.game, live);
                });
            });
        };
        assert_actor(&mut world, |game, live| {
            assert!(game.world.is_transient_reference(live));
            assert!(game.has_teammate_flag(live));
            assert_eq!(actor_value(game, live, AGGRESSION).unwrap(), 3.0);
            assert!(game.kill(live, None));
            assert!(game.is_dead(live));
            assert!(!game.has_teammate_flag(live));
            assert!(!game.has_companion_wheel(live));
            game.resurrect(live, false);
            assert!(!game.is_dead(live));
        });
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_actor(&mut world, |game, live| {
            assert!(!game.has_teammate_flag(live));
            assert_eq!(actor_value(game, live, AGGRESSION).unwrap(), 3.0);
        });
        bridge.apply_actions(&[register(&b, alias)]);
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_actor(&mut world, |game, live| assert!(game.has_teammate_flag(live)));

        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: a,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        // The creator's retirement removes this target, including the peer's pending write.
        bridge.apply_actions(&[register(&b, alias), register(&b, live.0), layer(live.0, 2)]);
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_actor(&mut world, |game, live| {
            assert!(!game.world.peek(live).unwrap().enabled());
            assert!(!game.has_teammate_flag(live));
            assert!(!game.codemod_av_layers.contains_key(&(live, AGGRESSION)));
            assert!(game.is_teammate(FormId(SYNC_NPC_REF)));
            let save = game.checked_snapshot().unwrap();
            assert!(!save.sim.refs.contains_key(&live));
            assert!(!save.extra.contains_key(&live));
        });
    }

    #[test]
    fn luau_v02_codemod_live_disable_and_detached_restore_vanilla_state() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::actor_values::{AGGRESSION, CONFIDENCE};
        use fnv_game::functions::{actor_value, inspect_actor_value_base};

        let dir = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(dir.path());
        let mod_dir = home.root.join("codemods").join("ai-owner-luau");
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::write(
            mod_dir.join("main.luau"),
            format!(
                "assert(ai_patrols.set_companion({SYNC_NPC_REF}, true))\n\
                 assert(ai_patrols.set_companion({SYNC_BOONE_REF}, true))\n\
                 assert(ai_patrols.set_aggression({{ name = \"rage\", priority = 10, weight = 1.0, mode = \"override\" }}, {SYNC_NPC_REF}, 3))\n\
                 assert(ai_patrols.set_confidence({{ name = \"fearless\", priority = 10, weight = 1.0, mode = \"override\" }}, {SYNC_NPC_REF}, 4))\n"
            ),
        )
        .unwrap();
        std::fs::write(
            mod_dir.join("codemod.toml"),
            r#"id = "ai-owner-luau"
name = "AI Owner Luau"
version = "0.2.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verifies safe ownership for aggression, confidence, and companions."
permissions = ["ai.control"]
function-prefix = "AiOwn_"
"#,
        )
        .unwrap();

        let bridge = Phase2cBridge::default();
        let mut launch = crate::codemods::Launch::discover(
            Some(&home),
            Arc::new(fnv_vfs::Vfs::open(&home.root, &[]).unwrap()),
            &[],
            None,
        )
        .unwrap();
        launch.set_phase2c_bridge(bridge.clone());
        launch.set_enabled("ai-owner-luau", Some("ai.control")).unwrap();

        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.insert_resource(launch);

        let npc = FormId(SYNC_NPC_REF);
        let boone = FormId(SYNC_BOONE_REF);
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game.extra.entry(boone).or_default().teammate = true;
        }
        assert!(crate::codemods::sync_live_session(&mut world));
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 3.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 4.0);
            assert_eq!(inspect_actor_value_base(&rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(inspect_actor_value_base(&rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Save while the Luau mod owns the overrides.
        let saved_with_mod = save_and_read_body(&mut world, "luau-mod-active");

        // Live-disable the mod via settings + `sync_live_session`: everything reverts cleanly.
        world
            .resource_mut::<crate::codemods::Launch>()
            .set_enabled("ai-owner-luau", None)
            .unwrap();
        assert!(crate::codemods::sync_live_session(&mut world));
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Read the save in a detached Game fixture without starting a mod host.
        let mut clean = build_actor_play_world(dir.path(), &Phase2cBridge::default());
        clean.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.restore_save(&mut sim, saved_with_mod.game).unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        });
    }
}
