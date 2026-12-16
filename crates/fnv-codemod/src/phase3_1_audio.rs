//! Code Mods 0.3.1 domain types, clamping/validation, and host-bridge traits
//! for live sound control, declarative category rules, and batched sound hooks
//! (`audio-live` / `audio.control`).

use crate::modifiers::OwnerScope;
use crate::phase3h::ReverbPresetParams;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

/// Maximum active sounds returned by `audio-live.active-sounds()`.
pub const MAX_ACTIVE_SOUNDS: usize = 1024;
/// Maximum category name length in bytes.
pub const MAX_CATEGORY_BYTES: usize = 32;
/// Maximum categories passed to `register-sound-hook`.
pub const MAX_HOOK_CATEGORIES: usize = 32;
/// Live audio control clamp bounds.
pub const MIN_MUFFLE: f32 = 0.0;
pub const MAX_MUFFLE: f32 = 1.0;
pub const MIN_SEND: f32 = 0.0;
pub const MAX_SEND: f32 = 1.0;
pub const MIN_GAIN_DB: f32 = -60.0;
pub const MAX_GAIN_DB: f32 = 20.0;
pub const MIN_LOWPASS_HZ: f32 = 100.0;
pub const MAX_LOWPASS_HZ: f32 = 20_000.0;
pub const MAX_EASE_MS: u32 = 2_000;
pub const MIN_RULE_SCALE: f32 = 0.0;
pub const MAX_RULE_SCALE: f32 = 2.0;

/// Snapshot of an active sound exposed to `audio-live`.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundInfo {
    pub id: u64,
    pub form: Option<u32>,
    pub path: String,
    pub category: String,
    pub source: Option<u32>,
    pub position: Option<[f32; 3]>,
    pub looping: bool,
    pub reverb_control: u8,
    pub min_distance: f32,
    pub max_distance: f32,
    pub distance_gain: f32,
}

/// Snapshot of the listener exposed to `audio-live.listener()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenerInfo {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub cell: Option<u32>,
    pub interior: bool,
}

impl Default for ListenerInfo {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            forward: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            cell: None,
            interior: false,
        }
    }
}

/// Decision returned by batched `on-sounds-start` or passed as built-in input.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioDecision {
    pub send: Option<f32>,
    pub preset: Option<ReverbPresetParams>,
    pub no_reverb: bool,
    pub level_db: Option<f32>,
    pub lift: Option<f32>,
    pub muffle: Option<f32>,
    pub lowpass_hz: Option<f32>,
}

impl AudioDecision {
    /// Sanitize a decision authored without a start baseline.
    pub fn clamped(self) -> Self {
        self.validated_against(&Self::default())
    }

    /// Clamp authored fields while retaining the exact effective values echoed by the guest.
    pub(crate) fn validated_against(self, input: &Self) -> Self {
        fn scalar(value: Option<f32>, input: Option<f32>, min: f32, max: f32) -> Option<f32> {
            if value == input {
                input
            } else {
                value.filter(|v| v.is_finite()).map(|v| v.clamp(min, max))
            }
        }
        Self {
            send: scalar(self.send, input.send, MIN_SEND, MAX_SEND),
            preset: if self.preset == input.preset { input.preset } else { self.preset.map(|p| p.clamped()) },
            no_reverb: self.no_reverb,
            level_db: scalar(self.level_db, input.level_db, MIN_GAIN_DB, MAX_GAIN_DB),
            lift: scalar(self.lift, input.lift, MIN_GAIN_DB, MAX_GAIN_DB),
            muffle: scalar(self.muffle, input.muffle, MIN_MUFFLE, MAX_MUFFLE),
            lowpass_hz: scalar(self.lowpass_hz, input.lowpass_hz, MIN_LOWPASS_HZ, MAX_LOWPASS_HZ),
        }
    }
}

/// One element of the batched `on-sounds-start` call.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundStartItem {
    pub info: SoundInfo,
    pub built_in: AudioDecision,
}

/// Declarative host-side rule evaluated natively in Rust inside `decide()`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CategoryAudioRule {
    pub send_scale: Option<f32>,
    pub muffle_scale: Option<f32>,
    pub level_db: Option<f32>,
    pub lowpass_hz: Option<f32>,
    pub no_reverb: Option<bool>,
}

/// Committed live audio control command emitted by a guest call.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioLiveCommand {
    SetCategoryRule {
        load_ordinal: u32,
        category: String,
        rule: CategoryAudioRule,
    },
    ClearCategoryRule {
        category: String,
    },
    SetMuffle {
        load_ordinal: u32,
        id: u64,
        k: f32,
        ease_ms: u32,
    },
    SetSend {
        load_ordinal: u32,
        id: u64,
        send: f32,
        ease_ms: u32,
    },
    SetGain {
        load_ordinal: u32,
        id: u64,
        db: f32,
        ease_ms: u32,
    },
    SetLowpass {
        load_ordinal: u32,
        id: u64,
        hz: f32,
        ease_ms: u32,
    },
    ClearSound {
        id: u64,
    },
}

/// Ordered action delivered to [`AudioLiveHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum AudioLiveAction {
    Command {
        owner: OwnerScope,
        command: AudioLiveCommand,
    },
    RetireOwner { owner: OwnerScope },
    RetireMod {
        mod_id: String,
    },
}

/// Engine-side host trait for Code Mods 0.3.1 (`audio-live`).
pub trait AudioLiveHost: Send + Sync {
    fn apply_actions(&self, actions: &[AudioLiveAction]);

    fn active_sounds(&self) -> Vec<SoundInfo> {
        Vec::new()
    }

    fn listener(&self) -> ListenerInfo {
        ListenerInfo::default()
    }

    /// Immediately retire all audio-live rules & live controls owned by `mod_id`
    /// (called on mod unload, reload, trap, or epoch overrun).
    fn retire_mod(&self, mod_id: &str) {
        self.apply_actions(&[AudioLiveAction::RetireMod {
            mod_id: mod_id.to_string(),
        }]);
    }
}

#[derive(Default)]
pub struct NullAudioLiveHost;

impl AudioLiveHost for NullAudioLiveHost {
    fn apply_actions(&self, _actions: &[AudioLiveAction]) {}
}

/// Recording adapter for unit, 3-way parity, and burst-budget tests.
#[derive(Clone, Default)]
pub struct RecordingAudioLiveHost {
    inner: Arc<Mutex<RecordingAudioLiveInner>>,
}

#[derive(Default)]
struct RecordingAudioLiveInner {
    actions: Vec<AudioLiveAction>,
    active_sounds: Vec<SoundInfo>,
    listener: ListenerInfo,
    retired_mods: Vec<String>,
}

impl RecordingAudioLiveHost {
    pub fn set_active_sounds(&self, sounds: Vec<SoundInfo>) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_sounds = sounds;
    }

    pub fn set_listener(&self, listener: ListenerInfo) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .listener = listener;
    }

    pub fn actions(&self) -> Vec<AudioLiveAction> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
    }

    pub fn take_actions(&self) -> Vec<AudioLiveAction> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .actions,
        )
    }

    pub fn retired_mods(&self) -> Vec<String> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retired_mods
            .clone()
    }
}

impl AudioLiveHost for RecordingAudioLiveHost {
    fn apply_actions(&self, actions: &[AudioLiveAction]) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        for action in actions {
            if let AudioLiveAction::RetireMod { mod_id } = action {
                inner.retired_mods.push(mod_id.clone());
            }
            inner.actions.push(action.clone());
        }
    }

    fn active_sounds(&self) -> Vec<SoundInfo> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_sounds
            .iter()
            .take(MAX_ACTIVE_SOUNDS)
            .cloned()
            .collect()
    }

    fn listener(&self) -> ListenerInfo {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .listener
    }
}

/// Validate a category string (`1..=32` ASCII lowercase/alphanumeric/hyphen/underscore, or `"*"`).
pub fn validate_category(category: &str) -> Result<String, String> {
    if category == "*" {
        return Ok("*".to_string());
    }
    if category.is_empty() || category.len() > MAX_CATEGORY_BYTES {
        return Err(format!(
            "audio category length must be 1..={MAX_CATEGORY_BYTES} bytes, got {}",
            category.len()
        ));
    }
    if !category
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "audio category {category:?} must contain only ASCII letters, digits, '-' or '_'"
        ));
    }
    Ok(category.to_ascii_lowercase())
}

/// Validate a `register-sound-hook` category filter list (empty = all categories).
pub fn validate_hook_categories(categories: &[String]) -> Result<BTreeSet<String>, String> {
    if categories.len() > MAX_HOOK_CATEGORIES {
        return Err(format!(
            "register-sound-hook supports at most {MAX_HOOK_CATEGORIES} categories, got {}",
            categories.len()
        ));
    }
    let mut out = BTreeSet::new();
    for cat in categories {
        let normalized = validate_category(cat)?;
        if normalized == "*" {
            // Wildcard equals matching all categories.
            return Ok(BTreeSet::new());
        }
        out.insert(normalized);
    }
    Ok(out)
}

/// Validate and clamp a [`CategoryAudioRule`].
pub fn validate_category_rule(rule: &CategoryAudioRule) -> Result<CategoryAudioRule, String> {
    let check_opt = |v: Option<f32>, min: f32, max: f32, name: &str| -> Result<Option<f32>, String> {
        match v {
            None => Ok(None),
            Some(x) if !x.is_finite() => Err(format!("{name} must be finite, got {x}")),
            Some(x) => Ok(Some(x.clamp(min, max))),
        }
    };
    Ok(CategoryAudioRule {
        send_scale: check_opt(rule.send_scale, MIN_RULE_SCALE, MAX_RULE_SCALE, "send-scale")?,
        muffle_scale: check_opt(
            rule.muffle_scale,
            MIN_RULE_SCALE,
            MAX_RULE_SCALE,
            "muffle-scale",
        )?,
        level_db: check_opt(rule.level_db, MIN_GAIN_DB, MAX_GAIN_DB, "level-db")?,
        lowpass_hz: check_opt(
            rule.lowpass_hz,
            MIN_LOWPASS_HZ,
            MAX_LOWPASS_HZ,
            "lowpass-hz",
        )?,
        no_reverb: rule.no_reverb,
    })
}

/// Validate and clamp a live scalar parameter (returns `(clamped_val, was_clamped)`).
pub fn clamp_live_param(value: f32, min: f32, max: f32, fallback: f32) -> (f32, bool) {
    if !value.is_finite() {
        return (fallback, true);
    }
    let clamped = value.clamp(min, max);
    (clamped, (clamped - value).abs() > 1e-6)
}

/// Track active category rules registered by each mod for transactional rollback/retirement.
#[derive(Default)]
pub struct AudioLiveRuleTracker {
    pub rules_by_owner: BTreeMap<OwnerScope, BTreeSet<String>>,
}

impl AudioLiveRuleTracker {
    /// Record an active category rule for `owner`. Returns `true` if newly added.
    pub fn set_rule(&mut self, owner: &OwnerScope, category: &str) -> bool {
        self.rules_by_owner
            .entry(owner.clone())
            .or_default()
            .insert(category.to_string())
    }

    /// Remove an active category rule for `owner`. Returns `true` if it was present.
    pub fn clear_rule(&mut self, owner: &OwnerScope, category: &str) -> bool {
        let Some(cats) = self.rules_by_owner.get_mut(owner) else {
            return false;
        };
        let removed = cats.remove(category);
        if cats.is_empty() {
            self.rules_by_owner.remove(owner);
        }
        removed
    }

    /// Remove all tracked rules for `owner`.
    pub fn retire_owner(&mut self, owner: &OwnerScope) {
        self.rules_by_owner.remove(owner);
    }

    /// Remove all tracked rules owned by any tier of `mod_id`.
    pub fn retire_mod(&mut self, mod_id: &str) {
        self.rules_by_owner
            .retain(|owner, _| owner.mod_id.as_ref() != mod_id);
    }
}
