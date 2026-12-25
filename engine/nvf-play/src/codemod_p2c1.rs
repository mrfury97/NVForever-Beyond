//! Live engine bridge for Code Mods 0.2 Phase 2C.1 (`quests-world`, `rpg-economy`,
//! and `status-effects`).
//!
//! Connects `fnv_codemod::Host` to Pip-Boy `DATA -> Quests`, `DATA -> World Map`,
//! `DATA -> Misc (Notes)`, `STAT -> EFF`, HUD compass pips, crafting (`crafting.rs`),
//! barter (`menu.rs`), interactive multi-page terminal UI, and bounded `.nvfsave`
//! persistence (`codemod_world_v1`).

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b::{EffectEndReason, EventV02};
use fnv_codemod::phase2c1::{
    CraftingStation, EffectCategory, MapMarkerSpec, NoteSpec, ObjectiveState, ObjectiveTarget,
    Phase2c1Action, Phase2c1Command, Phase2c1Host, RecipeSpec, StatusEffectSpec,
    TerminalEntry, VendorSpec, CODEMOD_MARKER_FORM_BASE, CODEMOD_MARKER_FORM_END,
    CODEMOD_NOTE_FORM_BASE, CODEMOD_NOTE_FORM_END, CODEMOD_QUEST_FORM_BASE, CODEMOD_QUEST_FORM_END,
    CODEMOD_RECIPE_FORM_BASE, CODEMOD_RECIPE_FORM_END,
};
use fnv_codemod::ScopeEvent;
use fnv_save::{
    CodemodWorldSection, SavedCodemodEffect, SavedCodemodMarker, SavedCodemodObjective,
    SavedCodemodQuest,
};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

/// Maximum pending barter requests queued per frame [design].
pub const MAX_PENDING_BARTER: usize = 4;
/// Maximum simultaneous active status effects owned by a single mod [design].
pub const MAX_ACTIVE_EFFECTS_PER_MOD: usize = 64;

#[derive(Clone, Debug)]
pub struct CodemodObjectiveRecord {
    pub obj_id: u32,
    pub text: String,
    pub target: ObjectiveTarget,
    pub state: ObjectiveState,
}

#[derive(Clone, Debug)]
pub struct CodemodQuestRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub form_id: u32,
    pub quest_key: String,
    pub title: String,
    pub description: String,
    pub priority: u8,
    pub active: bool,
    pub stage: u16,
    pub log_entry: Option<String>,
    pub objectives: BTreeMap<u32, CodemodObjectiveRecord>,
}

impl CodemodQuestRecord {
    pub fn is_done(&self) -> bool {
        !self.objectives.is_empty()
            && self
                .objectives
                .values()
                .all(|o| matches!(o.state, ObjectiveState::Completed | ObjectiveState::Failed))
    }
}

#[derive(Clone, Debug)]
pub struct CodemodMarkerRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub form_id: u32,
    pub spec: MapMarkerSpec,
    pub discovered: bool,
}

#[derive(Clone, Debug)]
struct CodemodRecipeRecord {
    owner: OwnerScope,
    token: HandleToken,
    form_id: u32,
    spec: RecipeSpec,
    synced: bool,
}

#[derive(Clone, Debug)]
struct CodemodVendorRecord {
    owner: OwnerScope,
    raw_npc: u32,
    world_npc: Option<u32>,
    spec: VendorSpec,
    seeded: bool,
    last_restock_hours: f64,
    prev_services: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct CodemodNoteRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub form_id: u32,
    pub spec: NoteSpec,
}

#[derive(Clone, Debug)]
pub struct ActiveCodemodTerminal {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub page_id: String,
    pub title: String,
    pub header: String,
    pub body: String,
    pub entries: Vec<TerminalEntry>,
    pub selected: usize,
    pub opened_in_menu: bool,
}

#[derive(Clone, Debug)]
struct CodemodEffectDefRecord {
    owner: OwnerScope,
    token: HandleToken,
    spec: StatusEffectSpec,
}

#[derive(Clone, Debug)]
struct ActiveStatusEffect {
    owner_mod_id: String,
    effect_key: String,
    raw_actor: u32,
    magnitude: f32,
    remaining_secs: f32,
    tick_accum: f32,
}

/// Snapshot of one active status effect for Pip-Boy `STAT -> EFF`.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveEffectSummary {
    pub name: String,
    pub category: EffectCategory,
    pub remaining_secs: f32,
    pub modifiers: Vec<(u16, f64)>,
}

#[derive(Default)]
struct Phase2c1State {
    next_quest_form: u32,
    next_marker_form: u32,
    next_note_form: u32,
    next_recipe_form: u32,

    quests: BTreeMap<(String, String), CodemodQuestRecord>,
    quest_by_form: BTreeMap<u32, (String, String)>,
    force_active_quest: Option<u32>,

    markers: BTreeMap<(String, String), CodemodMarkerRecord>,
    marker_by_form: BTreeMap<u32, (String, String)>,
    markers_dirty: bool,

    recipes: BTreeMap<(String, String), CodemodRecipeRecord>,
    removed_recipe_forms: Vec<u32>,

    vendors: BTreeMap<HandleToken, CodemodVendorRecord>,
    retired_vendors: Vec<(u32, Option<u32>)>,
    pending_barter: Vec<(OwnerScope, u32)>,

    notes: BTreeMap<(String, String), CodemodNoteRecord>,
    note_by_form: BTreeMap<u32, (String, String)>,

    active_terminal: Option<ActiveCodemodTerminal>,
    terminal_dirty: bool,
    terminal_just_closed: bool,

    effect_defs: BTreeMap<(String, String), CodemodEffectDefRecord>,
    active_effects: BTreeMap<(u32, String, String), ActiveStatusEffect>,
    applied_av_deltas: BTreeMap<(u32, u16), f64>,

    pending_events: Vec<EventV02>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,

    // Persisted state hydrated from `.nvfsave` `codemod_world_v1`.
    // Entries whose mod is not loaded remain inert tombstones.
    saved_quests: BTreeMap<(String, String), SavedCodemodQuest>,
    saved_markers: BTreeMap<(String, String), bool>,
    saved_effects: Vec<SavedCodemodEffect>,
}

impl Phase2c1State {
    fn alloc_quest_form(&mut self) -> Option<u32> {
        let base = CODEMOD_QUEST_FORM_BASE;
        let span = CODEMOD_QUEST_FORM_END - base;
        for _ in 0..span {
            let id = base + (self.next_quest_form % span);
            self.next_quest_form = self.next_quest_form.wrapping_add(1);
            if !self.quest_by_form.contains_key(&id) {
                return Some(id);
            }
        }
        None
    }

    fn alloc_marker_form(&mut self) -> Option<u32> {
        let base = CODEMOD_MARKER_FORM_BASE;
        let span = CODEMOD_MARKER_FORM_END - base;
        for _ in 0..span {
            let id = base + (self.next_marker_form % span);
            self.next_marker_form = self.next_marker_form.wrapping_add(1);
            if !self.marker_by_form.contains_key(&id) {
                return Some(id);
            }
        }
        None
    }

    fn alloc_note_form(&mut self) -> Option<u32> {
        let base = CODEMOD_NOTE_FORM_BASE;
        let span = CODEMOD_NOTE_FORM_END - base;
        for _ in 0..span {
            let id = base + (self.next_note_form % span);
            self.next_note_form = self.next_note_form.wrapping_add(1);
            if !self.note_by_form.contains_key(&id) {
                return Some(id);
            }
        }
        None
    }

    fn alloc_recipe_form(&mut self) -> Option<u32> {
        let base = CODEMOD_RECIPE_FORM_BASE;
        let span = CODEMOD_RECIPE_FORM_END - base;
        for _ in 0..span {
            let id = base + (self.next_recipe_form % span);
            self.next_recipe_form = self.next_recipe_form.wrapping_add(1);
            if !self.recipes.values().any(|r| r.form_id == id) {
                return Some(id);
            }
        }
        None
    }

    fn apply_command(&mut self, cmd: Phase2c1Command) {
        match cmd {
            Phase2c1Command::RegisterQuest { owner, token, spec } => {
                let key = (owner.mod_id.to_string(), spec.quest_key.clone());
                let form_id = self
                    .quests
                    .get(&key)
                    .map(|q| q.form_id)
                    .or_else(|| self.alloc_quest_form());
                let Some(form_id) = form_id else { return };
                let mut rec = CodemodQuestRecord {
                    owner,
                    token,
                    form_id,
                    quest_key: spec.quest_key.clone(),
                    title: spec.title,
                    description: spec.description,
                    priority: spec.priority,
                    active: spec.active,
                    stage: 0,
                    log_entry: None,
                    objectives: BTreeMap::new(),
                };
                if let Some(saved) = self.saved_quests.remove(&key) {
                    rec.stage = saved.stage;
                    rec.log_entry = saved.log_entry;
                    for o in saved.objectives {
                        let target = if let (Some(w), Some(p)) = (o.target_worldspace, o.target_pos)
                        {
                            ObjectiveTarget::WorldPos {
                                worldspace: w,
                                position: p,
                            }
                        } else if let Some(r) = o.target_ref {
                            ObjectiveTarget::RefTarget(r)
                        } else {
                            ObjectiveTarget::None
                        };
                        let state = match o.state {
                            1 => ObjectiveState::Completed,
                            2 => ObjectiveState::Failed,
                            _ => ObjectiveState::Active,
                        };
                        rec.objectives.insert(
                            o.obj_id,
                            CodemodObjectiveRecord {
                                obj_id: o.obj_id,
                                text: o.text,
                                target,
                                state,
                            },
                        );
                    }
                }
                if rec.active {
                    self.force_active_quest = Some(form_id);
                }
                self.quest_by_form.insert(form_id, key.clone());
                if let Some(prev) = self.quests.insert(key, rec) {
                    if prev.token != token {
                        self.finished_handles.push((prev.owner, prev.token));
                    }
                }
            }
            Phase2c1Command::SetQuestStage {
                owner,
                quest_key,
                stage,
                log_entry,
            } => {
                let key = (owner.mod_id.to_string(), quest_key);
                if let Some(q) = self.quests.get_mut(&key) {
                    q.stage = stage;
                    if let Some(entry) = log_entry {
                        q.log_entry = Some(entry);
                    }
                }
            }
            Phase2c1Command::SetQuestObjective {
                owner,
                quest_key,
                obj_id,
                text,
                target,
                state,
            } => {
                let key = (owner.mod_id.to_string(), quest_key);
                if let Some(q) = self.quests.get_mut(&key) {
                    if q.objectives.contains_key(&obj_id)
                        || q.objectives.len() < fnv_save::MAX_CODEMOD_QUEST_OBJECTIVES
                    {
                        q.objectives.insert(
                            obj_id,
                            CodemodObjectiveRecord {
                                obj_id,
                                text,
                                target,
                                state,
                            },
                        );
                    }
                }
            }
            Phase2c1Command::RegisterMapMarker { owner, token, spec } => {
                let key = (owner.mod_id.to_string(), spec.marker_key.clone());
                let form_id = self
                    .markers
                    .get(&key)
                    .map(|m| m.form_id)
                    .or_else(|| self.alloc_marker_form());
                let Some(form_id) = form_id else { return };
                let discovered = self
                    .saved_markers
                    .remove(&key)
                    .unwrap_or(spec.discovered)
                    || spec.discovered;
                self.marker_by_form.insert(form_id, key.clone());
                if let Some(prev) = self.markers.insert(
                    key,
                    CodemodMarkerRecord {
                        owner,
                        token,
                        form_id,
                        spec,
                        discovered,
                    },
                ) {
                    if prev.token != token {
                        self.finished_handles.push((prev.owner, prev.token));
                    }
                }
                self.markers_dirty = true;
            }
            Phase2c1Command::DefineRecipe { owner, token, spec } => {
                let key = (owner.mod_id.to_string(), spec.recipe_key.clone());
                let form_id = self
                    .recipes
                    .get(&key)
                    .map(|r| r.form_id)
                    .or_else(|| self.alloc_recipe_form());
                let Some(form_id) = form_id else { return };
                if let Some(prev) = self.recipes.insert(
                    key,
                    CodemodRecipeRecord {
                        owner,
                        token,
                        form_id,
                        spec,
                        synced: false,
                    },
                ) {
                    if prev.token != token {
                        self.finished_handles.push((prev.owner, prev.token));
                    }
                }
            }
            Phase2c1Command::RegisterVendor { owner, token, spec } => {
                let raw_npc = spec.npc;
                self.vendors.insert(
                    token,
                    CodemodVendorRecord {
                        owner,
                        raw_npc,
                        world_npc: None,
                        spec,
                        seeded: false,
                        last_restock_hours: 0.0,
                        prev_services: None,
                    },
                );
            }
            Phase2c1Command::OpenBarter { owner, npc } => {
                if self.pending_barter.len() >= MAX_PENDING_BARTER {
                    self.pending_barter.remove(0);
                }
                self.pending_barter.push((owner, npc));
            }
            Phase2c1Command::DefineNote { owner, token, spec } => {
                let key = (owner.mod_id.to_string(), spec.note_key.clone());
                let form_id = self
                    .notes
                    .get(&key)
                    .map(|n| n.form_id)
                    .or_else(|| self.alloc_note_form());
                let Some(form_id) = form_id else { return };
                self.note_by_form.insert(form_id, key.clone());
                if let Some(prev) = self.notes.insert(
                    key,
                    CodemodNoteRecord {
                        owner,
                        token,
                        form_id,
                        spec,
                    },
                ) {
                    if prev.token != token {
                        self.finished_handles.push((prev.owner, prev.token));
                    }
                }
            }
            Phase2c1Command::OpenTerminal { owner, token, spec } => {
                // Reject cross-mod hijacking while another mod owns the open terminal.
                if self.active_terminal.as_ref().is_some_and(|prev| prev.owner != owner) {
                    self.finished_handles.push((owner, token));
                    return;
                }
                // If this mod already had an active terminal open, finish its old handle
                // and preserve its open-menu state across page navigation.
                let mut already_open = false;
                if let Some(prev) = self.active_terminal.take() {
                    already_open = prev.opened_in_menu;
                    if prev.token != token {
                        self.finished_handles.push((prev.owner, prev.token));
                    }
                }
                let selected = spec
                    .entries
                    .iter()
                    .position(|e| e.enabled)
                    .unwrap_or(0);
                self.active_terminal = Some(ActiveCodemodTerminal {
                    owner,
                    token,
                    page_id: spec.page_id,
                    title: spec.title,
                    header: spec.header,
                    body: spec.body,
                    entries: spec.entries,
                    selected,
                    opened_in_menu: already_open,
                });
                self.terminal_dirty = true;
                self.terminal_just_closed = false;
            }
            Phase2c1Command::CloseTerminal { owner, token } => {
                if self
                    .active_terminal
                    .as_ref()
                    .is_some_and(|t| t.owner == owner && t.token == token)
                {
                    self.active_terminal = None;
                    self.terminal_dirty = true;
                    self.terminal_just_closed = true;
                }
            }
            Phase2c1Command::DefineEffect { owner, token, spec } => {
                let key = (owner.mod_id.to_string(), spec.effect_key.clone());
                if let Some(prev) = self.effect_defs.insert(
                    key.clone(),
                    CodemodEffectDefRecord {
                        owner: owner.clone(),
                        token,
                        spec,
                    },
                ) {
                    if prev.token != token {
                        self.finished_handles.push((prev.owner, prev.token));
                    }
                }
                // Hydrate any saved active effects for this newly defined effect.
                let mut remaining_saved = Vec::new();
                for se in std::mem::take(&mut self.saved_effects) {
                    if se.mod_id == key.0 && se.effect_key == key.1 && se.remaining_secs > 0.0 {
                        let eff_key = (se.actor_ref, se.mod_id.clone(), se.effect_key.clone());
                        let existing = self.active_effects.contains_key(&eff_key);
                        let mod_count = self
                            .active_effects
                            .values()
                            .filter(|e| e.owner_mod_id == se.mod_id)
                            .count();
                        if existing
                            || (self.active_effects.len() < fnv_save::MAX_CODEMOD_ACTIVE_EFFECTS
                                && mod_count < MAX_ACTIVE_EFFECTS_PER_MOD)
                        {
                            self.active_effects.insert(
                                eff_key,
                                ActiveStatusEffect {
                                    owner_mod_id: se.mod_id,
                                    effect_key: se.effect_key,
                                    raw_actor: se.actor_ref,
                                    magnitude: se.magnitude,
                                    remaining_secs: se.remaining_secs,
                                    tick_accum: se.tick_accum,
                                },
                            );
                        }
                    } else {
                        remaining_saved.push(se);
                    }
                }
                self.saved_effects = remaining_saved;
            }
            Phase2c1Command::ApplyEffect {
                owner,
                actor,
                effect_key,
                duration_secs,
                magnitude,
            } => {
                let def_key = (owner.mod_id.to_string(), effect_key.clone());
                if !self.effect_defs.contains_key(&def_key) {
                    return;
                }
                let eff_key = (actor, owner.mod_id.to_string(), effect_key.clone());
                let existing = self.active_effects.contains_key(&eff_key);
                if !existing {
                    if self.active_effects.len() >= fnv_save::MAX_CODEMOD_ACTIVE_EFFECTS {
                        return;
                    }
                    let mod_count = self
                        .active_effects
                        .values()
                        .filter(|e| e.owner_mod_id == *owner.mod_id)
                        .count();
                    if mod_count >= MAX_ACTIVE_EFFECTS_PER_MOD {
                        return;
                    }
                }
                self.active_effects.insert(
                    eff_key,
                    ActiveStatusEffect {
                        owner_mod_id: owner.mod_id.to_string(),
                        effect_key,
                        raw_actor: actor,
                        magnitude,
                        remaining_secs: duration_secs,
                        tick_accum: 0.0,
                    },
                );
            }
            Phase2c1Command::ClearEffect {
                owner,
                actor,
                effect_key,
            } => {
                if self
                    .active_effects
                    .remove(&(actor, owner.mod_id.to_string(), effect_key.clone()))
                    .is_some()
                {
                    self.pending_events.push(EventV02::EffectEnd {
                        owner_mod_id: Some(owner.mod_id.to_string()),
                        actor,
                        effect_key,
                        reason: EffectEndReason::Cleared,
                    });
                }
            }
        }
    }

    fn release_token(&mut self, owner: &OwnerScope, token: HandleToken) {
        self.quests.retain(|_, q| {
            if q.owner == *owner && q.token == token {
                self.quest_by_form.remove(&q.form_id);
                if self.force_active_quest == Some(q.form_id) {
                    self.force_active_quest = None;
                }
                false
            } else {
                true
            }
        });
        let before_m = self.markers.len();
        self.markers.retain(|_, m| {
            if m.owner == *owner && m.token == token {
                self.marker_by_form.remove(&m.form_id);
                false
            } else {
                true
            }
        });
        if self.markers.len() != before_m {
            self.markers_dirty = true;
        }
        self.recipes.retain(|_, r| {
            if r.owner == *owner && r.token == token {
                self.removed_recipe_forms.push(r.form_id);
                false
            } else {
                true
            }
        });
        if let Some(v) = self.vendors.get(&token) {
            if v.owner == *owner {
                let v = self.vendors.remove(&token).unwrap();
                if let Some(world_npc) = v.world_npc {
                    self.retired_vendors.push((world_npc, v.prev_services));
                }
            }
        }
        self.notes.retain(|_, n| {
            if n.owner == *owner && n.token == token {
                self.note_by_form.remove(&n.form_id);
                false
            } else {
                true
            }
        });
        if self
            .active_terminal
            .as_ref()
            .is_some_and(|t| t.owner == *owner && t.token == token)
        {
            self.active_terminal = None;
            self.terminal_dirty = true;
            self.terminal_just_closed = true;
        }
        let mut retired_keys = Vec::new();
        self.effect_defs.retain(|k, d| {
            if d.owner == *owner && d.token == token {
                retired_keys.push(k.clone());
                false
            } else {
                true
            }
        });
        for (mod_id, effect_key) in retired_keys {
            let mut removed = Vec::new();
            self.active_effects.retain(|_, e| {
                if e.owner_mod_id == mod_id && e.effect_key == effect_key {
                    removed.push(e.raw_actor);
                    false
                } else {
                    true
                }
            });
            for actor in removed {
                self.pending_events.push(EventV02::EffectEnd {
                    owner_mod_id: Some(mod_id.clone()),
                    actor,
                    effect_key: effect_key.clone(),
                    reason: EffectEndReason::Retired,
                });
            }
        }
    }

    fn retire_owner(&mut self, owner: &OwnerScope) {
        self.quests.retain(|_, q| {
            if q.owner == *owner {
                self.quest_by_form.remove(&q.form_id);
                if self.force_active_quest == Some(q.form_id) {
                    self.force_active_quest = None;
                }
                false
            } else {
                true
            }
        });
        let before_m = self.markers.len();
        self.markers.retain(|_, m| {
            if m.owner == *owner {
                self.marker_by_form.remove(&m.form_id);
                false
            } else {
                true
            }
        });
        if self.markers.len() != before_m {
            self.markers_dirty = true;
        }
        self.recipes.retain(|_, r| {
            if r.owner == *owner {
                self.removed_recipe_forms.push(r.form_id);
                false
            } else {
                true
            }
        });
        let vendor_tokens: Vec<HandleToken> = self
            .vendors
            .iter()
            .filter(|(_, v)| v.owner == *owner)
            .map(|(t, _)| *t)
            .collect();
        for tok in vendor_tokens {
            if let Some(v) = self.vendors.remove(&tok) {
                if let Some(world_npc) = v.world_npc {
                    self.retired_vendors.push((world_npc, v.prev_services));
                }
            }
        }
        self.pending_barter.retain(|(o, _)| o != owner);
        self.notes.retain(|_, n| {
            if n.owner == *owner {
                self.note_by_form.remove(&n.form_id);
                false
            } else {
                true
            }
        });
        if self.active_terminal.as_ref().is_some_and(|t| t.owner == *owner) {
            self.active_terminal = None;
            self.terminal_dirty = true;
            self.terminal_just_closed = true;
        }
        self.effect_defs.retain(|_, d| d.owner != *owner);
        let mut ended = Vec::new();
        self.active_effects.retain(|_, e| {
            if e.owner_mod_id.as_str() == owner.mod_id.as_ref() {
                ended.push((e.raw_actor, e.effect_key.clone()));
                false
            } else {
                true
            }
        });
        for (actor, effect_key) in ended {
            self.pending_events.push(EventV02::EffectEnd {
                owner_mod_id: Some(owner.mod_id.to_string()),
                actor,
                effect_key,
                reason: EffectEndReason::Retired,
            });
        }
    }
}

/// Shared Bevy resource & `fnv_codemod::phase2c1::Phase2c1Host` implementation.
#[derive(Resource, Clone, Default)]
pub struct Phase2c1Bridge {
    state: Arc<Mutex<Phase2c1State>>,
}

impl Phase2c1Bridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Phase2c1State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Snapshot all currently registered codemod quests for Pip-Boy `DATA -> Quests`.
    pub fn quests_snapshot(&self) -> Vec<CodemodQuestRecord> {
        self.lock().quests.values().cloned().collect()
    }

    /// Look up a codemod quest by its synthetic FormID.
    pub fn quest_by_form(&self, form_id: u32) -> Option<CodemodQuestRecord> {
        let st = self.lock();
        let key = st.quest_by_form.get(&form_id)?;
        st.quests.get(key).cloned()
    }

    /// Take any newly registered `active: true` quest to make active in Pip-Boy.
    pub fn take_force_active_quest(&self) -> Option<u32> {
        self.lock().force_active_quest.take()
    }

    /// Snapshot all registered codemod map markers.
    pub fn markers_snapshot(&self) -> Vec<CodemodMarkerRecord> {
        self.lock().markers.values().cloned().collect()
    }

    /// Record discovery of a codemod map marker (e.g. when player walks into range).
    pub fn mark_marker_discovered(&self, form_id: u32) {
        let mut st = self.lock();
        if let Some(key) = st.marker_by_form.get(&form_id).cloned() {
            if let Some(m) = st.markers.get_mut(&key) {
                m.discovered = true;
            }
        }
    }

    /// Snapshot all currently registered codemod notes for Pip-Boy `DATA -> Notes`.
    pub fn notes_snapshot(&self) -> Vec<CodemodNoteRecord> {
        self.lock().notes.values().cloned().collect()
    }

    /// Look up a codemod note by its synthetic FormID.
    pub fn note_by_form(&self, form_id: u32) -> Option<CodemodNoteRecord> {
        let st = self.lock();
        let key = st.note_by_form.get(&form_id)?;
        st.notes.get(key).cloned()
    }

    /// Snapshot active status effects on `FormId::PLAYER_REF` for Pip-Boy `STAT -> EFF`.
    pub fn player_effect_lines(&self) -> Vec<ActiveEffectSummary> {
        let st = self.lock();
        let mut out = Vec::new();
        for e in st.active_effects.values() {
            if e.raw_actor != FormId::PLAYER_REF.0 || e.remaining_secs <= 0.0 {
                continue;
            }
            let Some(def) = st
                .effect_defs
                .get(&(e.owner_mod_id.clone(), e.effect_key.clone()))
            else {
                continue;
            };
            let mods = def
                .spec
                .modifiers
                .iter()
                .map(|m| (m.av, (m.delta as f64) * (e.magnitude as f64)))
                .collect();
            out.push(ActiveEffectSummary {
                name: def.spec.name.clone(),
                category: def.spec.category,
                remaining_secs: e.remaining_secs,
                modifiers: mods,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Whether a programmatic codemod terminal is currently open.
    pub fn has_active_terminal(&self) -> bool {
        self.lock().active_terminal.is_some()
    }

    /// Export live + tombstone Phase 2C.1 state for `.nvfsave` `codemod_world_v1`.
    /// Live entries are prioritized ahead of tombstones and strictly bounded to
    /// `fnv_save::MAX_CODEMOD_*` caps so saved files always reload cleanly.
    pub fn export_world_section(&self) -> Option<CodemodWorldSection> {
        let st = self.lock();
        let mut quests: Vec<SavedCodemodQuest> = Vec::new();
        for q in st.quests.values() {
            if quests.len() >= fnv_save::MAX_CODEMOD_WORLD_QUESTS {
                break;
            }
            let objectives = q
                .objectives
                .values()
                .take(fnv_save::MAX_CODEMOD_QUEST_OBJECTIVES)
                .map(|o| {
                    let (target_worldspace, target_pos, target_ref) = match o.target {
                        ObjectiveTarget::None => (None, None, None),
                        ObjectiveTarget::WorldPos {
                            worldspace,
                            position,
                        } => (Some(worldspace), Some(position), None),
                        ObjectiveTarget::RefTarget(r) => (None, None, Some(r)),
                    };
                    SavedCodemodObjective {
                        obj_id: o.obj_id,
                        text: o.text.clone(),
                        state: match o.state {
                            ObjectiveState::Active => 0,
                            ObjectiveState::Completed => 1,
                            ObjectiveState::Failed => 2,
                        },
                        target_worldspace,
                        target_pos,
                        target_ref,
                    }
                })
                .collect();
            quests.push(SavedCodemodQuest {
                mod_id: q.owner.mod_id.to_string(),
                quest_key: q.quest_key.clone(),
                stage: q.stage,
                log_entry: q.log_entry.clone(),
                objectives,
            });
        }
        for sq in st.saved_quests.values() {
            if quests.len() >= fnv_save::MAX_CODEMOD_WORLD_QUESTS {
                break;
            }
            let mut bounded = sq.clone();
            bounded.objectives.truncate(fnv_save::MAX_CODEMOD_QUEST_OBJECTIVES);
            quests.push(bounded);
        }

        let mut markers: Vec<SavedCodemodMarker> = Vec::new();
        for m in st.markers.values() {
            if markers.len() >= fnv_save::MAX_CODEMOD_WORLD_MARKERS {
                break;
            }
            markers.push(SavedCodemodMarker {
                mod_id: m.owner.mod_id.to_string(),
                marker_key: m.spec.marker_key.clone(),
                discovered: m.discovered,
            });
        }
        for ((mod_id, marker_key), &discovered) in &st.saved_markers {
            if markers.len() >= fnv_save::MAX_CODEMOD_WORLD_MARKERS {
                break;
            }
            markers.push(SavedCodemodMarker {
                mod_id: mod_id.clone(),
                marker_key: marker_key.clone(),
                discovered,
            });
        }

        let mut active_effects: Vec<SavedCodemodEffect> = Vec::new();
        for e in st.active_effects.values() {
            if active_effects.len() >= fnv_save::MAX_CODEMOD_ACTIVE_EFFECTS {
                break;
            }
            if e.remaining_secs > 0.0 {
                active_effects.push(SavedCodemodEffect {
                    mod_id: e.owner_mod_id.clone(),
                    effect_key: e.effect_key.clone(),
                    actor_ref: e.raw_actor,
                    magnitude: e.magnitude,
                    remaining_secs: e.remaining_secs,
                    tick_accum: e.tick_accum,
                });
            }
        }
        for se in &st.saved_effects {
            if active_effects.len() >= fnv_save::MAX_CODEMOD_ACTIVE_EFFECTS {
                break;
            }
            active_effects.push(se.clone());
        }

        let section = CodemodWorldSection {
            version: CodemodWorldSection::CURRENT_VERSION,
            quests,
            markers,
            active_effects,
        };
        if section.is_empty() {
            None
        } else {
            Some(section)
        }
    }

    /// Import `codemod_world_v1` from a loaded save. Only entries whose `mod_id` is in
    /// `loaded_mods` hydrate live state; uninstalled mods remain inert tombstones.
    pub fn import_world_section(
        &self,
        section: Option<CodemodWorldSection>,
        loaded_mods: &BTreeSet<String>,
    ) {
        let mut st = self.lock();
        st.saved_quests.clear();
        st.saved_markers.clear();
        st.saved_effects.clear();
        st.active_effects.clear();
        st.applied_av_deltas.clear();
        let Some(sec) = section else { return };

        for sq in sec.quests {
            let key = (sq.mod_id.clone(), sq.quest_key.clone());
            if loaded_mods.contains(&sq.mod_id) {
                if let Some(live) = st.quests.get_mut(&key) {
                    live.stage = sq.stage;
                    live.log_entry = sq.log_entry;
                    live.objectives.clear();
                    for o in sq.objectives {
                        let target =
                            if let (Some(w), Some(p)) = (o.target_worldspace, o.target_pos) {
                                ObjectiveTarget::WorldPos {
                                    worldspace: w,
                                    position: p,
                                }
                            } else if let Some(r) = o.target_ref {
                                ObjectiveTarget::RefTarget(r)
                            } else {
                                ObjectiveTarget::None
                            };
                        let state = match o.state {
                            1 => ObjectiveState::Completed,
                            2 => ObjectiveState::Failed,
                            _ => ObjectiveState::Active,
                        };
                        live.objectives.insert(
                            o.obj_id,
                            CodemodObjectiveRecord {
                                obj_id: o.obj_id,
                                text: o.text,
                                target,
                                state,
                            },
                        );
                    }
                } else {
                    st.saved_quests.insert(key, sq);
                }
            } else {
                st.saved_quests.insert(key, sq);
            }
        }

        for sm in sec.markers {
            let key = (sm.mod_id.clone(), sm.marker_key.clone());
            if loaded_mods.contains(&sm.mod_id) {
                if let Some(live) = st.markers.get_mut(&key) {
                    live.discovered |= sm.discovered;
                    st.markers_dirty = true;
                } else {
                    st.saved_markers.insert(key, sm.discovered);
                }
            } else {
                st.saved_markers.insert(key, sm.discovered);
            }
        }

        for se in sec.active_effects {
            if loaded_mods.contains(&se.mod_id)
                && st
                    .effect_defs
                    .contains_key(&(se.mod_id.clone(), se.effect_key.clone()))
                && se.remaining_secs > 0.0
            {
                st.active_effects.insert(
                    (se.actor_ref, se.mod_id.clone(), se.effect_key.clone()),
                    ActiveStatusEffect {
                        owner_mod_id: se.mod_id,
                        effect_key: se.effect_key,
                        raw_actor: se.actor_ref,
                        magnitude: se.magnitude,
                        remaining_secs: se.remaining_secs,
                        tick_accum: se.tick_accum,
                    },
                );
            } else {
                // Keep as inert tombstone (or pending hydration until define_effect runs).
                st.saved_effects.push(se);
            }
        }
    }
}

impl Phase2c1Host for Phase2c1Bridge {
    fn apply_actions(&self, actions: &[Phase2c1Action]) {
        let mut st = self.lock();
        for action in actions {
            match action {
                Phase2c1Action::Command(cmd) => st.apply_command(cmd.clone()),
                Phase2c1Action::Scope(ScopeEvent::HandlesReleased { owner, released }) => {
                    for (token, _) in released {
                        st.release_token(owner, *token);
                    }
                }
                Phase2c1Action::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    st.retire_owner(owner);
                }
                Phase2c1Action::Scope(_) => {}
            }
        }
    }

    fn has_active_effect(&self, owner: &OwnerScope, actor: u32, effect_key: &str) -> bool {
        let st = self.lock();
        st.active_effects
            .contains_key(&(actor, owner.mod_id.to_string(), effect_key.to_string()))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}

#[derive(Component)]
struct CodemodTerminalRoot;

#[derive(Component)]
struct CodemodTerminalRow;

pub struct CodemodPhase2c1Plugin;

impl Plugin for CodemodPhase2c1Plugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModWorld.configure(app);
        app.init_resource::<Phase2c1Bridge>()
            .add_systems(
                Update,
                sync_phase2c1_world
                    .in_set(crate::ScriptStep::CodeModWorld)
                    .after(crate::codemod_p2c::sync_phase2c_world)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                (
                    codemod_terminal_input,
                    codemod_terminal_draw.after(crate::terminal::TerminalDrawSet),
                )
                    .chain()
                    .in_set(crate::PlaySet::Ui)
                    .run_if(crate::codemods::host_active_or_standalone),
            );
    }
}

fn station_category_form(data: &fnv_game::GameData, station: CraftingStation) -> Option<FormId> {
    let candidates: &[&str] = match station {
        CraftingStation::Workbench => &["workbenchrecipes", "workbench"],
        CraftingStation::Campfire => &["campfirerecipes", "campfire"],
        CraftingStation::ReloadingBench => &["reloadingbenchrecipes", "reloadingbench"],
    };
    for edid in candidates {
        if let Some(&id) = data.edids.get(*edid) {
            if data.sig(id) == Some(*b"RCCT") {
                return Some(id);
            }
        }
    }
    None
}

/// Sync Phase 2C.1 state (recipes, vendors, notes, map markers, timed status effects,
/// and queued events) with the live game world every frame.
#[allow(clippy::too_many_arguments)]
pub fn sync_phase2c1_world(
    bridge: Res<Phase2c1Bridge>,
    p2c: Option<Res<crate::codemod_p2c::Phase2cBridge>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    mut data_state: Option<ResMut<crate::pipboy::data::DataState>>,
    mut active_menu: Option<ResMut<crate::menu::ActiveMenu>>,
    vanilla_terminal: Option<Res<crate::terminal::TerminalScreen>>,
    mut barter_writer: MessageWriter<crate::menu::OpenBarter>,
    state: Res<State<crate::PlayState>>,
    mut next_state: ResMut<NextState<crate::PlayState>>,
    time: Res<Time>,
) {
    let resolve_ref = |raw: u32| -> u32 {
        p2c.as_deref()
            .map(|b| b.resolve_world_ref(raw))
            .unwrap_or(raw)
    };

    let playing = *state.get() == crate::PlayState::Playing;
    let dt = if playing {
        time.delta_secs().clamp(0.0, 0.25)
    } else {
        0.0
    };

    let mut st = bridge.lock();

    // 1. Tick active status effects during Playing state.
    if dt > 0.0 && !st.active_effects.is_empty() {
        let mut expired = Vec::new();
        let mut ticks = Vec::new();
        let defs = st.effect_defs.clone();
        for (key, eff) in &mut st.active_effects {
            eff.remaining_secs -= dt;
            if let Some(def) = defs.get(&(eff.owner_mod_id.clone(), eff.effect_key.clone())) {
                if let Some(interval) = def.spec.tick_interval_secs {
                    eff.tick_accum += dt;
                    while eff.tick_accum >= interval && eff.remaining_secs > 0.0 {
                        eff.tick_accum -= interval;
                        ticks.push(EventV02::EffectTick {
                            owner_mod_id: Some(eff.owner_mod_id.clone()),
                            actor: eff.raw_actor,
                            effect_key: eff.effect_key.clone(),
                            magnitude: eff.magnitude,
                            remaining_secs: eff.remaining_secs.max(0.0),
                        });
                    }
                }
            }
            if eff.remaining_secs <= 0.0 {
                expired.push(key.clone());
            }
        }
        st.pending_events.extend(ticks);
        for key in expired {
            if let Some(eff) = st.active_effects.remove(&key) {
                st.pending_events.push(EventV02::EffectEnd {
                    owner_mod_id: Some(eff.owner_mod_id),
                    actor: eff.raw_actor,
                    effect_key: eff.effect_key,
                    reason: EffectEndReason::Expired,
                });
            }
        }
    }

    // 2. Sync map markers & active quest into Pip-Boy DataState (and read back player discovery).
    if let Some(ds) = data_state.as_deref_mut() {
        if let Some(forced_q) = st.force_active_quest.take() {
            ds.set_codemod_active_quest(forced_q);
        } else if ds.active_quest_form().is_some_and(|f| {
            (CODEMOD_QUEST_FORM_BASE..CODEMOD_QUEST_FORM_END).contains(&f)
                && !st.quest_by_form.contains_key(&f)
        }) {
            ds.clear_codemod_active_quest();
        }
        if st.markers_dirty {
            let markers: Vec<crate::pipboy::data::read::Marker> = st
                .markers
                .values()
                .map(|m| {
                    let mut flags = 0u8;
                    if m.discovered {
                        flags |= 1; // visible
                    }
                    if m.spec.fast_travel_enabled {
                        flags |= 2; // can travel to
                    }
                    crate::pipboy::data::read::Marker {
                        form: m.form_id,
                        world: m.spec.worldspace,
                        pos: m.spec.position,
                        name: m.spec.name.clone(),
                        kind: m.spec.icon_kind,
                        flags,
                        radius: 512.0,
                        reputation: None,
                    }
                })
                .collect();
            let discovered_ids: Vec<u32> = st
                .markers
                .values()
                .filter(|m| m.discovered)
                .map(|m| m.form_id)
                .collect();
            ds.sync_codemod_markers(markers, &discovered_ids);
            st.markers_dirty = false;
        } else {
            // Pull back any codemod markers the player discovered by walking near them.
            for m in st.markers.values_mut() {
                if !m.discovered && ds.is_discovered(m.form_id) {
                    m.discovered = true;
                }
            }
        }
    }

    // 3. Sync recipes, notes, vendors, barter, and non-compounding status-effect AV deltas into Game.
    if let (Some(sc), Some(sim_st)) = (script.as_deref_mut(), sim.as_deref_mut()) {
        if let Some(rt) = sc.rt.as_mut() {
            // 3a. Removed recipes.
            for fid in st.removed_recipe_forms.drain(..) {
                rt.game.data.remove_runtime_recipe(FormId(fid));
            }
            // 3b. Active recipes.
            for rec in st.recipes.values_mut() {
                if !rec.synced {
                    let category = station_category_form(rt.game.data, rec.spec.station);
                    let mut conditions = Vec::new();
                    if let Some(perk) = rec.spec.required_perk {
                        conditions.push(fnv_game::cond::Condition {
                            cmp: fnv_game::cond::Cmp::Ge,
                            or: false,
                            run_on: fnv_game::cond::RunOn::Subject,
                            function: 449, // HasPerk
                            params: vec![fnv_script::vm::ArgValue::Value(fnv_script::vm::Value::Ref(perk))],
                            rhs: fnv_game::cond::Operand::Value(1.0),
                        });
                    }
                    let def = fnv_game::crafting::RecipeDef {
                        form: FormId(rec.form_id),
                        edid: Some(format!("CMRecipe_{}_{}", rec.owner.mod_id, rec.spec.recipe_key)),
                        name: rec.spec.name.clone(),
                        conditions,
                        skill: rec.spec.required_skill,
                        category,
                        subcategory: None,
                        ingredients: rec
                            .spec
                            .ingredients
                            .iter()
                            .map(|i| (FormId(i.item), i.count as i32))
                            .collect(),
                        outputs: vec![(FormId(rec.spec.output.item), rec.spec.output.count as i32)],
                    };
                    rt.game.data.upsert_runtime_recipe(FormId(rec.form_id), def);
                    rec.synced = true;
                }
            }

            // 3c/3d. Notes are kept exclusively in `Phase2c1Bridge` and merged into
            // `pipboy/data.rs::lists()` without writing synthetic FormIDs to `player.notes`.

            // 3e. Retired vendors: restore services (only if no other active vendor shares
            // the same base form) & close open barter if this merchant is open.
            let retired_vendors = std::mem::take(&mut st.retired_vendors);
            for (world_npc, prev_services) in retired_vendors {
                let base_opt = sim_st
                    .world
                    .peek(FormId(world_npc))
                    .map(|r| r.base)
                    .or_else(|| sim_st.refs.get(FormId(world_npc)).map(|p| p.base));
                if let Some(base) = base_opt {
                    let shared_by_active = st.vendors.values().any(|v| {
                        let w = v.world_npc.unwrap_or_else(|| resolve_ref(v.raw_npc));
                        let b = sim_st
                            .world
                            .peek(FormId(w))
                            .map(|r| r.base)
                            .or_else(|| sim_st.refs.get(FormId(w)).map(|p| p.base));
                        b == Some(base)
                    });
                    if !shared_by_active {
                        match prev_services {
                            Some(prev) => {
                                rt.game.other.lutana.services.insert(base, prev);
                            }
                            None => {
                                rt.game.other.lutana.services.remove(&base);
                            }
                        }
                    }
                }
                if let Some(am) = active_menu.as_deref_mut() {
                    if matches!(
                        am.0.as_ref().map(|o| &o.mode),
                        Some(crate::menu::model::Mode::Barter(id)) if id.0 == world_npc
                    ) {
                        am.0 = None;
                        next_state.set(crate::PlayState::Playing);
                    }
                }
            }

            // 3f. Active vendors: seed stock/caps once the NPC exists in world & top up on restock.
            let game_hours = sim_st
                .world
                .forms
                .global_by_edid("GameDaysPassed")
                .and_then(|(id, _)| sim_st.world.global(id).ok())
                .unwrap_or(0.0) as f64
                * 24.0;
            let caps_form = FormId(0x0000_000F); // Caps001
            for vendor in st.vendors.values_mut() {
                let world_npc = resolve_ref(vendor.raw_npc);
                vendor.world_npc = Some(world_npc);
                let needs_restock = vendor.seeded
                    && vendor.spec.restock_hours > 0.0
                    && (game_hours - vendor.last_restock_hours) >= vendor.spec.restock_hours as f64;
                if !vendor.seeded || needs_restock {
                    let Some(npc_rec) = sim_st.world.peek(FormId(world_npc)) else {
                        // NPC not spawned in world yet; retry on a subsequent frame.
                        continue;
                    };
                    let base = npc_rec.base;
                    if !vendor.seeded {
                        vendor.prev_services = rt.game.other.lutana.services.get(&base).copied();
                    }
                    // Enable all standard merchant buy/sell categories (Weapons/Armor/Aid/Misc/Ammo).
                    rt.game.other.lutana.services.insert(base, 0x0000_FFFF);
                    for item in &vendor.spec.stock {
                        let have = sim_st
                            .world
                            .item_count(FormId(world_npc), FormId(item.item))
                            .unwrap_or(0)
                            .max(0) as u32;
                        let add = item.count.saturating_sub(have);
                        if add > 0 {
                            let _ = sim_st.world.add_item(
                                FormId(world_npc),
                                FormId(item.item),
                                add.min(i32::MAX as u32) as i32,
                            );
                        }
                    }
                    if vendor.spec.caps > 0 {
                        let have_caps = sim_st
                            .world
                            .item_count(FormId(world_npc), caps_form)
                            .unwrap_or(0)
                            .max(0) as u32;
                        let add_caps = vendor.spec.caps.saturating_sub(have_caps);
                        if add_caps > 0 {
                            let _ = sim_st.world.add_item(
                                FormId(world_npc),
                                caps_form,
                                add_caps.min(i32::MAX as u32) as i32,
                            );
                        }
                    }
                    vendor.seeded = true;
                    vendor.last_restock_hours = game_hours;
                }
            }

            // 3g. Pending open-barter requests: hold until any codemod terminal finishes
            // closing and PlayState is back in Playing or Dialogue.
            if st.active_terminal.is_none()
                && !st.terminal_just_closed
                && matches!(
                    *state.get(),
                    crate::PlayState::Playing | crate::PlayState::Dialogue
                )
            {
                for (_owner, raw_npc) in st.pending_barter.drain(..) {
                    let merchant = resolve_ref(raw_npc);
                    barter_writer.write(crate::menu::OpenBarter {
                        merchant,
                        discount: 0,
                        opened_in_game: false,
                    });
                }
            }

            // 3h. Non-destructive status-effect AV delta folding into non-serialized
            // `Game::codemod_av_temporary` (ZERO compounding on save/load, ZERO save leak!).
            let mut desired_deltas: BTreeMap<(u32, u16), f64> = BTreeMap::new();
            for eff in st.active_effects.values() {
                if eff.remaining_secs <= 0.0 {
                    continue;
                }
                let Some(def) = st
                    .effect_defs
                    .get(&(eff.owner_mod_id.clone(), eff.effect_key.clone()))
                else {
                    continue;
                };
                let actor = resolve_ref(eff.raw_actor);
                for m in &def.spec.modifiers {
                    let entry = desired_deltas.entry((actor, m.av)).or_insert(0.0);
                    *entry += (m.delta as f64) * (eff.magnitude as f64);
                }
            }
            rt.game.codemod_av_temporary.clear();
            for (&(actor, av), &val) in &desired_deltas {
                if val.abs() > 1e-6 {
                    rt.game.codemod_av_temporary.insert((FormId(actor), av), val);
                }
            }
            st.applied_av_deltas = desired_deltas;
        }
    }

    // 4. Handle terminal state transitions (Playing <-> Menu) without clobbering vanilla menus.
    if let Some(term) = st.active_terminal.as_mut() {
        if !term.opened_in_menu {
            let can_open = *state.get() == crate::PlayState::Playing
                && vanilla_terminal.as_deref().is_none_or(|t| t.0.is_none())
                && active_menu.as_deref().is_none_or(|m| m.0.is_none());
            if can_open {
                term.opened_in_menu = true;
                next_state.set(crate::PlayState::Menu);
            } else {
                let rejected = st.active_terminal.take().unwrap();
                st.finished_handles.push((rejected.owner, rejected.token));
                st.terminal_dirty = true;
            }
        }
    } else if st.terminal_just_closed {
        st.terminal_just_closed = false;
        if *state.get() == crate::PlayState::Menu
            && active_menu.as_deref().is_none_or(|m| m.0.is_none())
        {
            next_state.set(crate::PlayState::Playing);
        }
    }

    // 5. Dispatch queued Phase 2C.1 events (`TerminalChoice`, `EffectTick`, `EffectEnd`).
    let events: Vec<EventV02> = std::mem::take(&mut st.pending_events);
    drop(st);
    if !events.is_empty() {
        if let (Some(sc), Some(sim_st)) = (script.as_deref_mut(), sim.as_deref_mut()) {
            if let Some(rt) = sc.rt.as_mut() {
                for ev in events {
                    crate::codemods::dispatch_event_v02(rt, sim_st, ev);
                }
            }
        }
    }
}

/// Handle keyboard & mouse input for an open programmatic codemod terminal.
fn codemod_terminal_input(
    bridge: Res<Phase2c1Bridge>,
    vanilla_terminal: Option<Res<crate::terminal::TerminalScreen>>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    if vanilla_terminal.as_deref().is_some_and(|t| t.0.is_some()) {
        return;
    }
    let mut st = bridge.lock();
    if st.active_terminal.is_none() {
        return;
    }

    if keys.just_pressed(KeyCode::Escape) || keys.just_pressed(KeyCode::Tab) {
        let closed = st.active_terminal.take().unwrap();
        st.finished_handles.push((closed.owner, closed.token));
        st.terminal_dirty = true;
        st.terminal_just_closed = true;
        return;
    }

    let mut dirty = false;
    let mut pending_ev = None;
    if let Some(term) = st.active_terminal.as_mut() {
        let len = term.entries.len();
        if len > 0 {
            if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
                term.selected = (term.selected + len - 1) % len;
                dirty = true;
            } else if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
                term.selected = (term.selected + 1) % len;
                dirty = true;
            }
        }
        if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::KeyE) {
            if let Some(entry) = term.entries.get(term.selected) {
                if entry.enabled {
                    pending_ev = Some(EventV02::TerminalChoice {
                        owner_mod_id: Some(term.owner.mod_id.to_string()),
                        terminal: term.token.get(),
                        page_id: term.page_id.clone(),
                        choice_id: entry.id.clone(),
                    });
                }
            }
        }
    }
    if dirty {
        st.terminal_dirty = true;
    }
    if let Some(ev) = pending_ev {
        st.pending_events.push(ev);
    }
}

/// Draw the programmatic Vault-Tec / RobCo CRT terminal overlay, explicitly ordered
/// `.after(crate::terminal::draw)` and skipped whenever a vanilla `TerminalMenu` is open.
fn codemod_terminal_draw(
    mut commands: Commands,
    bridge: Res<Phase2c1Bridge>,
    vanilla_terminal: Option<Res<crate::terminal::TerminalScreen>>,
    existing: Query<Entity, With<CodemodTerminalRoot>>,
) {
    let vanilla_open = vanilla_terminal.as_deref().is_some_and(|t| t.0.is_some());
    let mut st = bridge.lock();
    if vanilla_open || st.active_terminal.is_none() {
        for e in &existing {
            commands.entity(e).despawn();
        }
        st.terminal_dirty = false;
        return;
    }
    if !st.terminal_dirty && !existing.is_empty() {
        return;
    }
    st.terminal_dirty = false;
    let term = st.active_terminal.clone().unwrap();
    drop(st);

    for e in &existing {
        commands.entity(e).despawn();
    }

    let phosphor = Color::srgba(0.28, 1.0, 0.48, 1.0);
    let phosphor_dim = Color::srgba(0.18, 0.58, 0.30, 0.85);
    let bg_screen = Color::srgba(0.02, 0.08, 0.04, 0.94);
    let bg_dim = Color::srgba(0.0, 0.0, 0.0, 0.62);
    let highlight_bg = Color::srgba(0.22, 0.85, 0.38, 0.95);
    let highlight_fg = Color::srgba(0.02, 0.08, 0.04, 1.0);

    commands
        .spawn((
            CodemodTerminalRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(bg_dim),
            GlobalZIndex(220),
        ))
        .with_children(|backdrop| {
            backdrop
                .spawn((
                    Node {
                        width: Val::Px(820.0),
                        max_width: Val::Percent(88.0),
                        min_height: Val::Px(460.0),
                        padding: UiRect::all(Val::Px(28.0)),
                        border: UiRect::all(Val::Px(3.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(12.0),
                        ..default()
                    },
                    BackgroundColor(bg_screen),
                    BorderColor::all(phosphor),
                ))
                .with_children(|panel| {
                    panel.spawn((
                        Text::new(term.title.to_uppercase()),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(24.0),
                            ..default()
                        },
                        TextColor(phosphor),
                    ));
                    if !term.header.is_empty() {
                        panel.spawn((
                            Text::new(term.header.clone()),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(phosphor_dim),
                        ));
                    }
                    panel.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(2.0),
                            ..default()
                        },
                        BackgroundColor(phosphor),
                    ));
                    if !term.body.is_empty() {
                        panel.spawn((
                            Text::new(term.body.clone()),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(17.0),
                                ..default()
                            },
                            TextColor(phosphor),
                        ));
                    }
                    panel
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(6.0),
                            margin: UiRect::top(Val::Px(8.0)),
                            ..default()
                        })
                        .with_children(|list| {
                            for (idx, entry) in term.entries.iter().enumerate() {
                                let selected = idx == term.selected;
                                let label = if entry.enabled {
                                    format!("> {}", entry.label)
                                } else {
                                    let lock = entry
                                        .locked_label
                                        .as_deref()
                                        .unwrap_or("LOCKED");
                                    format!("  {} [{}]", entry.label, lock)
                                };
                                let (bg, fg) = if selected && entry.enabled {
                                    (highlight_bg, highlight_fg)
                                } else if entry.enabled {
                                    (Color::NONE, phosphor)
                                } else {
                                    (Color::NONE, phosphor_dim)
                                };
                                list.spawn((
                                    CodemodTerminalRow,
                                    Node {
                                        width: Val::Percent(100.0),
                                        padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                        ..default()
                                    },
                                    BackgroundColor(bg),
                                ))
                                .with_children(|row| {
                                    row.spawn((
                                        Text::new(label),
                                        TextFont {
                                            font_size: bevy::text::FontSize::Px(18.0),
                                            ..default()
                                        },
                                        TextColor(fg),
                                    ));
                                });
                            }
                        });
                    panel.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(1.0),
                            margin: UiRect::top(Val::Auto),
                            ..default()
                        },
                        BackgroundColor(phosphor_dim),
                    ));
                    panel.spawn((
                        Text::new("[UP/DOWN] Select    [ENTER] Execute    [TAB / ESC] Exit Terminal"),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(phosphor_dim),
                    ));
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::phase2c1::QuestSpec;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase2c1::{EffectAvMod, StatusEffectSpec};

    fn test_owner(id: &str) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch(1),
            id.to_string(),
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn save_roundtrip_and_uninstall_tombstone_clean() {
        let bridge = Phase2c1Bridge::new();
        let owner = test_owner("bounty-camp");
        let q_tok = HandleToken::new(10).unwrap();
        let m_tok = HandleToken::new(11).unwrap();
        let e_tok = HandleToken::new(12).unwrap();

        bridge.apply_actions(&[
            Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
                owner: owner.clone(),
                token: q_tok,
                spec: QuestSpec {
                    quest_key: "bounty_01".into(),
                    title: "Goodsprings Bounty".into(),
                    description: "Track down the rogue.".into(),
                    priority: 50,
                    active: true,
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::SetQuestStage {
                owner: owner.clone(),
                quest_key: "bounty_01".into(),
                stage: 10,
                log_entry: Some("Inspect the bounty terminal.".into()),
            }),
            Phase2c1Action::Command(Phase2c1Command::SetQuestObjective {
                owner: owner.clone(),
                quest_key: "bounty_01".into(),
                obj_id: 1,
                text: "Check the Bounty Board".into(),
                target: ObjectiveTarget::WorldPos {
                    worldspace: 0xDA726,
                    position: [-94500.0, 22400.0, 7400.0],
                },
                state: ObjectiveState::Active,
            }),
            Phase2c1Action::Command(Phase2c1Command::RegisterMapMarker {
                owner: owner.clone(),
                token: m_tok,
                spec: MapMarkerSpec {
                    marker_key: "camp_marker".into(),
                    worldspace: 0xDA726,
                    position: [-94500.0, 22400.0, 7400.0],
                    name: "Mojave Bounty Camp".into(),
                    icon_kind: 4,
                    discovered: true,
                    fast_travel_enabled: true,
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::DefineEffect {
                owner: owner.clone(),
                token: e_tok,
                spec: StatusEffectSpec {
                    effect_key: "overdrive".into(),
                    name: "Mojave Overdrive".into(),
                    category: EffectCategory::Buff,
                    icon: None,
                    tint: None,
                    modifiers: vec![EffectAvMod { av: 17, delta: 15.0 }],
                    tick_interval_secs: Some(2.0),
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::ApplyEffect {
                owner: owner.clone(),
                actor: FormId::PLAYER_REF.0,
                effect_key: "overdrive".into(),
                duration_secs: 45.0,
                magnitude: 1.0,
            }),
        ]);

        let exported = bridge.export_world_section().expect("non-empty section");
        let json = serde_json::to_string(&exported).unwrap();
        let reloaded: CodemodWorldSection = serde_json::from_str(&json).unwrap();
        assert_eq!(reloaded.quests.len(), 1);
        assert_eq!(reloaded.markers.len(), 1);
        assert_eq!(reloaded.active_effects.len(), 1);

        // Uninstall scenario: load save with `bounty-camp` NOT in loaded_mods -> 0 live entries!
        let uninstalled_bridge = Phase2c1Bridge::new();
        uninstalled_bridge.import_world_section(Some(reloaded.clone()), &BTreeSet::new());
        assert!(uninstalled_bridge.quests_snapshot().is_empty());
        assert!(uninstalled_bridge.markers_snapshot().is_empty());
        assert!(uninstalled_bridge.player_effect_lines().is_empty());
        // Tombstone still preserved on re-save.
        let re_exported = uninstalled_bridge.export_world_section().unwrap();
        assert_eq!(re_exported.quests.len(), 1);

        // Reinstall scenario: load save with `bounty-camp` loaded -> hydrates cleanly!
        let loaded_bridge = Phase2c1Bridge::new();
        let loaded_mods = BTreeSet::from(["bounty-camp".to_string()]);
        loaded_bridge.import_world_section(Some(reloaded), &loaded_mods);
        loaded_bridge.apply_actions(&[
            Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
                owner: owner.clone(),
                token: q_tok,
                spec: QuestSpec {
                    quest_key: "bounty_01".into(),
                    title: "Goodsprings Bounty".into(),
                    description: "Track down the rogue.".into(),
                    priority: 50,
                    active: true,
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::DefineEffect {
                owner: owner.clone(),
                token: e_tok,
                spec: StatusEffectSpec {
                    effect_key: "overdrive".into(),
                    name: "Mojave Overdrive".into(),
                    category: EffectCategory::Buff,
                    icon: None,
                    tint: None,
                    modifiers: vec![EffectAvMod { av: 17, delta: 15.0 }],
                    tick_interval_secs: Some(2.0),
                },
            }),
        ]);
        let qs = loaded_bridge.quests_snapshot();
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0].stage, 10);
        assert_eq!(qs[0].objectives.len(), 1);
        let effs = loaded_bridge.player_effect_lines();
        assert_eq!(effs.len(), 1);
        assert_eq!(effs[0].name, "Mojave Overdrive");
        assert!((effs[0].remaining_secs - 45.0).abs() < 0.01);
    }

    #[test]
    fn import_world_section_clears_prior_session_effects() {
        let bridge = Phase2c1Bridge::new();
        let owner = test_owner("bounty-camp");
        let e_tok = HandleToken::new(20).unwrap();
        bridge.apply_actions(&[
            Phase2c1Action::Command(Phase2c1Command::DefineEffect {
                owner: owner.clone(),
                token: e_tok,
                spec: StatusEffectSpec {
                    effect_key: "overdrive".into(),
                    name: "Mojave Overdrive".into(),
                    category: EffectCategory::Buff,
                    icon: None,
                    tint: None,
                    modifiers: vec![EffectAvMod { av: 12, delta: 15.0 }],
                    tick_interval_secs: None,
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::ApplyEffect {
                owner: owner.clone(),
                actor: FormId::PLAYER_REF.0,
                effect_key: "overdrive".into(),
                duration_secs: 60.0,
                magnitude: 1.0,
            }),
        ]);
        assert_eq!(bridge.player_effect_lines().len(), 1);

        // Loading a fresh save with no codemod_world_v1 must clear prior-session active effects.
        bridge.import_world_section(None, &BTreeSet::from(["bounty-camp".to_string()]));
        assert!(
            bridge.player_effect_lines().is_empty(),
            "prior-session active effects must not bleed across save loads"
        );
    }

    #[test]
    fn open_terminal_rejects_cross_mod_hijack_and_reclaims_duplicate_key_handles() {
        let bridge = Phase2c1Bridge::new();
        let owner_a = test_owner("mod-a");
        let owner_b = test_owner("mod-b");
        let t_a = HandleToken::new(30).unwrap();
        let t_b = HandleToken::new(31).unwrap();
        let q_1 = HandleToken::new(32).unwrap();
        let q_2 = HandleToken::new(33).unwrap();

        bridge.apply_actions(&[
            Phase2c1Action::Command(Phase2c1Command::OpenTerminal {
                owner: owner_a.clone(),
                token: t_a,
                spec: fnv_codemod::phase2c1::TerminalSpec {
                    page_id: "root".into(),
                    title: "Mod A".into(),
                    header: "H".into(),
                    body: "B".into(),
                    entries: vec![],
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::OpenTerminal {
                owner: owner_b.clone(),
                token: t_b,
                spec: fnv_codemod::phase2c1::TerminalSpec {
                    page_id: "hijack".into(),
                    title: "Mod B".into(),
                    header: "H".into(),
                    body: "B".into(),
                    entries: vec![],
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
                owner: owner_a.clone(),
                token: q_1,
                spec: fnv_codemod::phase2c1::QuestSpec {
                    quest_key: "dup_q".into(),
                    title: "First".into(),
                    description: "".into(),
                    priority: 50,
                    active: false,
                },
            }),
            Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
                owner: owner_a.clone(),
                token: q_2,
                spec: fnv_codemod::phase2c1::QuestSpec {
                    quest_key: "dup_q".into(),
                    title: "Second".into(),
                    description: "".into(),
                    priority: 50,
                    active: false,
                },
            }),
        ]);

        let finished = bridge.drain_finished_handles();
        assert!(
            finished.contains(&(owner_b.clone(), t_b)),
            "rejected cross-mod terminal handle must be reclaimed"
        );
        assert!(
            finished.contains(&(owner_a.clone(), q_1)),
            "superseded duplicate-key quest handle must be reclaimed"
        );
        assert!(bridge.has_active_terminal());
    }

    #[test]
    fn codemod_markers_preserve_vanilla_lazy_load_and_notes_snapshot_exposes_audio() {
        let mut ds = crate::pipboy::data::DataState::default();
        let cm_form = fnv_codemod::phase2c1::CODEMOD_MARKER_FORM_BASE;
        ds.sync_codemod_markers(
            vec![crate::pipboy::data::read::Marker {
                form: cm_form,
                world: 0x000DA726,
                pos: [-94500.0, 22400.0, 7400.0],
                name: "Bounty Camp".into(),
                kind: 4,
                flags: 1, // visible, fast_travel_enabled = false
                radius: 512.0,
                reputation: None,
            }],
            &[cm_form],
        );
        // Codemod marker is discoverable and visible via find_marker, while vanilla lazy-load stays unpoisoned.
        assert!(ds.find_marker(cm_form).is_some());
        assert!(ds.is_discovered(cm_form));

        let bridge = Phase2c1Bridge::new();
        let owner = test_owner("bounty-camp");
        let n_tok = HandleToken::new(40).unwrap();
        bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::DefineNote {
            owner,
            token: n_tok,
            spec: NoteSpec {
                note_key: "briefing".into(),
                title: "Briefing".into(),
                text: "Audio briefing".into(),
                audio_asset: Some("assets/audio/bounty_briefing.wav".into()),
            },
        })]);
        let notes = bridge.notes_snapshot();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].spec.audio_asset.as_deref(),
            Some("assets/audio/bounty_briefing.wav")
        );
    }

    #[test]
    fn world_state_caps_and_export_section_always_fit_fnv_save_limits() {
        let bridge = Phase2c1Bridge::new();
        let owner = test_owner("cap-mod");

        // 1. Quest objectives cap (64) while updating an existing obj_id still succeeds.
        let q_tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
            owner: owner.clone(),
            token: q_tok,
            spec: QuestSpec {
                quest_key: "main_q".into(),
                title: "Main Quest".into(),
                description: "Cap test quest.".into(),
                priority: 50,
                active: true,
            },
        })]);
        for i in 0..100u32 {
            bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::SetQuestObjective {
                owner: owner.clone(),
                quest_key: "main_q".into(),
                obj_id: i,
                text: format!("Obj {i}"),
                target: ObjectiveTarget::None,
                state: ObjectiveState::Active,
            })]);
        }
        // Update existing obj_id 0 in place.
        bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::SetQuestObjective {
            owner: owner.clone(),
            quest_key: "main_q".into(),
            obj_id: 0,
            text: "Obj 0 Done".into(),
            target: ObjectiveTarget::None,
            state: ObjectiveState::Completed,
        })]);
        let qs = bridge.quests_snapshot();
        assert_eq!(qs[0].objectives.len(), fnv_save::MAX_CODEMOD_QUEST_OBJECTIVES);
        assert_eq!(qs[0].objectives[&0].state, ObjectiveState::Completed);

        // 2. Pending barter cap (4).
        for i in 0..20u32 {
            bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::OpenBarter {
                owner: owner.clone(),
                npc: 0x0010_0000 + i,
            })]);
        }
        assert_eq!(bridge.lock().pending_barter.len(), MAX_PENDING_BARTER);

        // 3. Active effects per-mod cap (64) and global cap (256).
        for m_idx in 0..6u32 {
            let m_owner = test_owner(&format!("eff-mod-{m_idx}"));
            let e_tok = HandleToken::new(100 + u64::from(m_idx)).unwrap();
            bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::DefineEffect {
                owner: m_owner.clone(),
                token: e_tok,
                spec: StatusEffectSpec {
                    effect_key: "buff".into(),
                    name: "Buff".into(),
                    category: EffectCategory::Buff,
                    icon: None,
                    tint: None,
                    modifiers: Vec::new(),
                    tick_interval_secs: None,
                },
            })]);
            for a in 0..80u32 {
                bridge.apply_actions(&[Phase2c1Action::Command(Phase2c1Command::ApplyEffect {
                    owner: m_owner.clone(),
                    actor: 0x0020_0000 + a,
                    effect_key: "buff".into(),
                    duration_secs: 60.0,
                    magnitude: 1.0,
                })]);
            }
        }
        assert_eq!(
            bridge.lock().active_effects.len(),
            fnv_save::MAX_CODEMOD_ACTIVE_EFFECTS
        );

        // 4. Add tombstones that would overflow save caps if uncapped; export must stay within
        //    fnv-save limits and deserialize cleanly through SaveBody!
        {
            let mut st = bridge.lock();
            for i in 0..300u32 {
                st.saved_quests.insert(
                    ("old-mod".into(), format!("q_{i}")),
                    SavedCodemodQuest {
                        mod_id: "old-mod".into(),
                        quest_key: format!("q_{i}"),
                        stage: 10,
                        log_entry: None,
                        objectives: Vec::new(),
                    },
                );
            }
            for i in 0..600u32 {
                st.saved_markers
                    .insert(("old-mod".into(), format!("m_{i}")), true);
            }
            for i in 0..100u32 {
                st.saved_effects.push(SavedCodemodEffect {
                    mod_id: "old-mod".into(),
                    effect_key: format!("e_{i}"),
                    actor_ref: 0x14,
                    magnitude: 1.0,
                    remaining_secs: 30.0,
                    tick_accum: 0.0,
                });
            }
        }
        let exported = bridge.export_world_section().expect("exported section");
        assert_eq!(exported.quests.len(), fnv_save::MAX_CODEMOD_WORLD_QUESTS);
        assert_eq!(exported.markers.len(), fnv_save::MAX_CODEMOD_WORLD_MARKERS);
        assert_eq!(exported.active_effects.len(), fnv_save::MAX_CODEMOD_ACTIVE_EFFECTS);
        // Live quest must be prioritized ahead of tombstones.
        assert_eq!(exported.quests[0].mod_id, "cap-mod");
        assert_eq!(exported.quests[0].quest_key, "main_q");

        let body_json = serde_json::json!({
            "format": fnv_save::BODY_FORMAT,
            "game": {},
            "engine": fnv_save::EngineSnapshot::new(),
            "codemod_world_v1": exported
        });
        let parsed: fnv_save::SaveBody<serde_json::Value> =
            serde_json::from_value(body_json).expect("exported section must always pass fnv-save caps");
        assert!(parsed.codemod_world_v1.is_some());
    }
}
