//! Code-mod API 0.2 Phase 2C.1 domain types, validation, and host-bridge traits:
//! `quests-world`, `rpg-economy`, and `status-effects`.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_finite, validate_vec3};
use crate::ScopeEvent;

/// Dedicated engine-local FormID sub-ranges for Phase 2C.1 synthetic records
/// (strictly below `CODEMOD_RUNTIME_FORM_BASE = 0xFE7F_8000` and above `CLONE_BASE`).
pub const CODEMOD_QUEST_FORM_BASE: u32 = 0xFE7F_0000;
pub const CODEMOD_QUEST_FORM_END: u32 = 0xFE7F_2000;
pub const CODEMOD_MARKER_FORM_BASE: u32 = 0xFE7F_2000;
pub const CODEMOD_MARKER_FORM_END: u32 = 0xFE7F_4000;
pub const CODEMOD_NOTE_FORM_BASE: u32 = 0xFE7F_4000;
pub const CODEMOD_NOTE_FORM_END: u32 = 0xFE7F_5000;
pub const CODEMOD_RECIPE_FORM_BASE: u32 = 0xFE7F_5000;
pub const CODEMOD_RECIPE_FORM_END: u32 = 0xFE7F_6000;

pub const MAX_KEY_BYTES: usize = 128;
pub const MAX_TITLE_BYTES: usize = 256;
pub const MAX_BODY_BYTES: usize = 4096;
pub const MAX_RECIPE_INGREDIENTS: usize = 16;
pub const MAX_VENDOR_STOCK: usize = 128;
pub const MAX_TERMINAL_ENTRIES: usize = 32;
pub const MAX_EFFECT_MODIFIERS: usize = 16;
pub const MAX_EFFECT_AV_DELTA: f32 = 10_000.0;
pub const MAX_EFFECT_DURATION_SECS: f32 = 86_400.0 * 7.0;
pub const MAX_EFFECT_MAGNITUDE: f32 = 1000.0;
pub const MAX_RESTOCK_HOURS: f32 = 8760.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectiveState {
    Active,
    Completed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObjectiveTarget {
    None,
    WorldPos { worldspace: u32, position: [f32; 3] },
    RefTarget(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestSpec {
    pub quest_key: String,
    pub title: String,
    pub description: String,
    pub priority: u8,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapMarkerSpec {
    pub marker_key: String,
    pub worldspace: u32,
    pub position: [f32; 3],
    pub name: String,
    pub icon_kind: u8,
    pub discovered: bool,
    pub fast_travel_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CraftingStation {
    Workbench,
    Campfire,
    ReloadingBench,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecipeItem {
    pub item: u32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipeSpec {
    pub recipe_key: String,
    pub name: String,
    pub station: CraftingStation,
    pub ingredients: Vec<RecipeItem>,
    pub output: RecipeItem,
    pub required_skill: Option<(u16, u32)>,
    pub required_perk: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VendorItem {
    pub item: u32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VendorSpec {
    pub npc: u32,
    pub stock: Vec<VendorItem>,
    pub caps: u32,
    pub restock_hours: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteSpec {
    pub note_key: String,
    pub title: String,
    pub text: String,
    pub audio_asset: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalEntry {
    pub id: String,
    pub label: String,
    pub locked_label: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSpec {
    pub page_id: String,
    pub title: String,
    pub header: String,
    pub body: String,
    pub entries: Vec<TerminalEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectCategory {
    Buff,
    Debuff,
    Chem,
    Disease,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectAvMod {
    pub av: u16,
    pub delta: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusEffectSpec {
    pub effect_key: String,
    pub name: String,
    pub category: EffectCategory,
    pub icon: Option<String>,
    pub tint: Option<u32>,
    pub modifiers: Vec<EffectAvMod>,
    pub tick_interval_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2c1Command {
    RegisterQuest {
        owner: OwnerScope,
        token: HandleToken,
        spec: QuestSpec,
    },
    SetQuestStage {
        owner: OwnerScope,
        quest_key: String,
        stage: u16,
        log_entry: Option<String>,
    },
    SetQuestObjective {
        owner: OwnerScope,
        quest_key: String,
        obj_id: u32,
        text: String,
        target: ObjectiveTarget,
        state: ObjectiveState,
    },
    RegisterMapMarker {
        owner: OwnerScope,
        token: HandleToken,
        spec: MapMarkerSpec,
    },
    DefineRecipe {
        owner: OwnerScope,
        token: HandleToken,
        spec: RecipeSpec,
    },
    RegisterVendor {
        owner: OwnerScope,
        token: HandleToken,
        spec: VendorSpec,
    },
    OpenBarter {
        owner: OwnerScope,
        npc: u32,
    },
    DefineNote {
        owner: OwnerScope,
        token: HandleToken,
        spec: NoteSpec,
    },
    OpenTerminal {
        owner: OwnerScope,
        token: HandleToken,
        spec: TerminalSpec,
    },
    CloseTerminal {
        owner: OwnerScope,
        token: HandleToken,
    },
    DefineEffect {
        owner: OwnerScope,
        token: HandleToken,
        spec: StatusEffectSpec,
    },
    ApplyEffect {
        owner: OwnerScope,
        actor: u32,
        effect_key: String,
        duration_secs: f32,
        magnitude: f32,
    },
    ClearEffect {
        owner: OwnerScope,
        actor: u32,
        effect_key: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2c1Action {
    Command(Phase2c1Command),
    Scope(ScopeEvent),
}

pub trait Phase2c1Host: Send + Sync {
    fn apply_actions(&self, actions: &[Phase2c1Action]);

    fn has_active_effect(&self, _owner: &OwnerScope, _actor: u32, _effect_key: &str) -> bool {
        false
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct NoopPhase2c1Host;

impl Phase2c1Host for NoopPhase2c1Host {
    fn apply_actions(&self, _actions: &[Phase2c1Action]) {}
}

pub fn validate_key(key: &str, field: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(format!("{field} must be 1..={MAX_KEY_BYTES} bytes"));
    }
    if key.chars().any(|c| c.is_control()) {
        return Err(format!("{field} must not contain control characters"));
    }
    Ok(())
}

fn validate_text(text: &str, max: usize, allow_empty: bool, allow_newlines: bool, field: &str) -> Result<(), String> {
    if !allow_empty && text.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if text.len() > max {
        return Err(format!("{field} must be at most {max} bytes"));
    }
    if text.chars().any(|c| {
        if allow_newlines && (c == '\n' || c == '\r' || c == '\t') {
            false
        } else {
            c.is_control()
        }
    }) {
        return Err(format!("{field} contains disallowed control characters"));
    }
    Ok(())
}

pub fn validate_quest_spec(spec: &QuestSpec) -> Result<(), String> {
    validate_key(&spec.quest_key, "quest-key")?;
    validate_text(&spec.title, MAX_TITLE_BYTES, false, false, "title")?;
    validate_text(&spec.description, MAX_BODY_BYTES, true, true, "description")?;
    Ok(())
}

pub fn validate_quest_stage(quest_key: &str, log_entry: Option<&str>) -> Result<(), String> {
    validate_key(quest_key, "quest-key")?;
    if let Some(entry) = log_entry {
        validate_text(entry, MAX_BODY_BYTES, true, true, "log-entry")?;
    }
    Ok(())
}

pub fn validate_quest_objective(
    quest_key: &str,
    text: &str,
    target: ObjectiveTarget,
) -> Result<(), String> {
    validate_key(quest_key, "quest-key")?;
    validate_text(text, MAX_TITLE_BYTES, false, false, "text")?;
    match target {
        ObjectiveTarget::None => {}
        ObjectiveTarget::WorldPos {
            worldspace,
            position,
        } => {
            if worldspace == 0 {
                return Err("objective worldspace must be non-zero".into());
            }
            validate_vec3(position, "target.position")?;
        }
        ObjectiveTarget::RefTarget(r) => {
            if r == 0 {
                return Err("objective ref-target must be non-zero".into());
            }
        }
    }
    Ok(())
}

pub fn validate_map_marker_spec(spec: &MapMarkerSpec) -> Result<(), String> {
    validate_key(&spec.marker_key, "marker-key")?;
    if spec.worldspace == 0 {
        return Err("worldspace must be non-zero".into());
    }
    validate_vec3(spec.position, "position")?;
    validate_text(&spec.name, MAX_TITLE_BYTES, false, false, "name")?;
    if spec.icon_kind > 14 {
        return Err("icon-kind must be in 0..=14".into());
    }
    Ok(())
}

pub fn validate_recipe_spec(spec: &RecipeSpec) -> Result<(), String> {
    validate_key(&spec.recipe_key, "recipe-key")?;
    validate_text(&spec.name, MAX_TITLE_BYTES, false, false, "name")?;
    if spec.ingredients.is_empty() || spec.ingredients.len() > MAX_RECIPE_INGREDIENTS {
        return Err(format!(
            "ingredients must have 1..={MAX_RECIPE_INGREDIENTS} entries"
        ));
    }
    for ing in &spec.ingredients {
        if ing.item == 0 || ing.count == 0 {
            return Err("ingredient item and count must be non-zero".into());
        }
    }
    if spec.output.item == 0 || spec.output.count == 0 {
        return Err("output item and count must be non-zero".into());
    }
    if let Some((av, level)) = spec.required_skill {
        if av > 76 || level > 100 {
            return Err("required-skill out of range".into());
        }
    }
    if let Some(perk) = spec.required_perk {
        if perk == 0 {
            return Err("required-perk must be non-zero".into());
        }
    }
    Ok(())
}

pub fn validate_vendor_spec(spec: &VendorSpec) -> Result<(), String> {
    if spec.npc == 0 {
        return Err("npc must be non-zero".into());
    }
    if spec.stock.len() > MAX_VENDOR_STOCK {
        return Err(format!("stock cannot exceed {MAX_VENDOR_STOCK} entries"));
    }
    for item in &spec.stock {
        if item.item == 0 || item.count == 0 {
            return Err("vendor stock item and count must be non-zero".into());
        }
    }
    validate_finite(spec.restock_hours, "restock-hours")?;
    if spec.restock_hours < 0.0 || spec.restock_hours > MAX_RESTOCK_HOURS {
        return Err(format!("restock-hours must be in 0..={MAX_RESTOCK_HOURS}"));
    }
    Ok(())
}

pub fn validate_note_spec(spec: &NoteSpec) -> Result<(), String> {
    validate_key(&spec.note_key, "note-key")?;
    validate_text(&spec.title, MAX_TITLE_BYTES, false, false, "title")?;
    validate_text(&spec.text, MAX_BODY_BYTES, true, true, "text")?;
    if let Some(audio) = spec.audio_asset.as_deref() {
        validate_asset_path(audio, &[".wav", ".ogg"], false, "audio-asset")?;
    }
    Ok(())
}

pub fn validate_terminal_spec(spec: &TerminalSpec) -> Result<(), String> {
    validate_key(&spec.page_id, "page-id")?;
    validate_text(&spec.title, MAX_TITLE_BYTES, false, false, "title")?;
    validate_text(&spec.header, MAX_TITLE_BYTES, true, false, "header")?;
    validate_text(&spec.body, MAX_BODY_BYTES, true, true, "body")?;
    if spec.entries.len() > MAX_TERMINAL_ENTRIES {
        return Err(format!(
            "terminal entries cannot exceed {MAX_TERMINAL_ENTRIES}"
        ));
    }
    for e in &spec.entries {
        validate_key(&e.id, "entry.id")?;
        validate_text(&e.label, MAX_TITLE_BYTES, false, false, "entry.label")?;
        if let Some(locked) = e.locked_label.as_deref() {
            validate_text(locked, MAX_TITLE_BYTES, true, false, "entry.locked-label")?;
        }
    }
    Ok(())
}

pub fn validate_status_effect_spec(spec: &StatusEffectSpec) -> Result<(), String> {
    validate_key(&spec.effect_key, "effect-key")?;
    validate_text(&spec.name, MAX_TITLE_BYTES, false, false, "name")?;
    if let Some(icon) = spec.icon.as_deref() {
        validate_asset_path(icon, &[".png", ".dds"], false, "icon")?;
    }
    if spec.modifiers.len() > MAX_EFFECT_MODIFIERS {
        return Err(format!(
            "modifiers cannot exceed {MAX_EFFECT_MODIFIERS} entries"
        ));
    }
    for m in &spec.modifiers {
        if m.av > 76 {
            return Err(format!("invalid actor value code {}", m.av));
        }
        validate_finite(m.delta, "modifier.delta")?;
        if m.delta.abs() > MAX_EFFECT_AV_DELTA {
            return Err(format!(
                "modifier.delta must be in -{MAX_EFFECT_AV_DELTA}..={MAX_EFFECT_AV_DELTA}"
            ));
        }
    }
    if let Some(tick) = spec.tick_interval_secs {
        validate_finite(tick, "tick-interval-secs")?;
        if !(0.05..=3600.0).contains(&tick) {
            return Err("tick-interval-secs must be in 0.05..=3600".into());
        }
    }
    Ok(())
}

pub fn validate_apply_effect(
    actor: u32,
    effect_key: &str,
    duration_secs: f32,
    magnitude: f32,
) -> Result<(), String> {
    if actor == 0 {
        return Err("actor must be non-zero".into());
    }
    validate_key(effect_key, "effect-key")?;
    validate_finite(duration_secs, "duration-secs")?;
    if duration_secs <= 0.0 || duration_secs > MAX_EFFECT_DURATION_SECS {
        return Err(format!(
            "duration-secs must be in (0, {MAX_EFFECT_DURATION_SECS}]"
        ));
    }
    validate_finite(magnitude, "magnitude")?;
    if magnitude <= 0.0 || magnitude > MAX_EFFECT_MAGNITUDE {
        return Err(format!(
            "magnitude must be in (0, {MAX_EFFECT_MAGNITUDE}]"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase2c1_validation_enforces_bounds_and_leading_dot_assets() {
        assert!(validate_note_spec(&NoteSpec {
            note_key: "holo1".into(),
            title: "Bounty Briefing".into(),
            text: "Eliminate the target.".into(),
            audio_asset: Some("assets/audio/briefing.wav".into()),
        })
        .is_ok());
        assert!(validate_note_spec(&NoteSpec {
            note_key: "holo2".into(),
            title: "Bad".into(),
            text: "".into(),
            audio_asset: Some("assets/audio/bad.mp3".into()),
        })
        .is_err());
        assert!(validate_status_effect_spec(&StatusEffectSpec {
            effect_key: "overdrive".into(),
            name: "Mojave Overdrive".into(),
            category: EffectCategory::Buff,
            icon: Some("assets/icons/overdrive.png".into()),
            tint: Some(0xFFAA44FF),
            modifiers: vec![EffectAvMod { av: 17, delta: 15.0 }],
            tick_interval_secs: Some(1.0),
        })
        .is_ok());
        assert!(validate_status_effect_spec(&StatusEffectSpec {
            effect_key: "bad_nan".into(),
            name: "Bad".into(),
            category: EffectCategory::Debuff,
            icon: None,
            tint: None,
            modifiers: vec![EffectAvMod { av: 17, delta: f32::NAN }],
            tick_interval_secs: None,
        })
        .is_err());
        assert!(validate_apply_effect(0x14, "overdrive", 60.0, 1.0).is_ok());
        assert!(validate_apply_effect(0, "overdrive", 60.0, 1.0).is_err());
        assert!(validate_apply_effect(0x14, "overdrive", 0.0, 1.0).is_err());
    }
}
