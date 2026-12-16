//! Engine-independent API 0.2 Phase 2C types, validation, and host bridge:
//! `content` (`content.define`), `ai-patrols` (`ai.control`), and
//! `dialogue-audio` (`dialogue.write`).
//!
//! All guest inputs are validated before any registry mutation or engine
//! command is staged. Committed commands and scope events are delivered in
//! exact chronological order to [`Phase2cHost`] on transaction commit, and
//! rolled back on trap or error.

use crate::modifiers::{BlendMode, LayerName, OwnerScope};
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_positive_max, validate_range, validate_vec3};
use crate::runtime::ScopeEvent;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

// ---------------------------------------------------------------------------
// Reserved Runtime FormID Range
// ---------------------------------------------------------------------------

/// Base of the dedicated engine-local FormID range for Code Mods 0.2 runtime
/// forms (`[CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END)` = 32,768 IDs).
///
/// Disjoint from normal plugin slots (`0x00..=0xFD`), `CLONE_BASE`
/// (`0xFE00_0000..0xFE20_0000`), `COMPILED_BASE` (`0xFE20_0000..0xFE40_0000`),
/// `TEMP_REF_BASE` (`0xFE40_0000..0xFE7E_0000`), `BULLET_SNAP_SOUND_BASE`
/// (`0xFE7E_0000..0xFE7F_0000`), `CAMERA_OVERLAY_BASE` low slots (`0xFE7F_0001..=2`),
/// `LAMBDA_BASE` (`0xFE80_0000..0xFF00_0000`), and `FormId::FIRST_DYNAMIC`
/// (`0xFF00_0000..`).
/// Runtime-defined forms (`[CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END)` = 12,288 IDs),
/// strictly below the Code Mods 0.3 `world-builder` windows (`0xFE7F_B000..0xFE7F_F000`).
pub const CODEMOD_RUNTIME_FORM_BASE: u32 = 0xFE7F_8000;
/// Exclusive upper bound of the Code Mods 0.2 runtime FormID range.
pub const CODEMOD_RUNTIME_FORM_END: u32 = 0xFE7F_B000;

/// Returns `true` if `form_id` falls inside the Code Mods 0.2 runtime form range.
pub const fn is_runtime_form_id(form_id: u32) -> bool {
    form_id >= CODEMOD_RUNTIME_FORM_BASE && form_id < CODEMOD_RUNTIME_FORM_END
}

// ---------------------------------------------------------------------------
// Bounds & Quotas
// ---------------------------------------------------------------------------

pub const MAX_CONTENT_KEY_BYTES: usize = 128;
pub const MAX_DISPLAY_NAME_BYTES: usize = 256;
pub const MAX_DESCRIPTION_BYTES: usize = 1024;
pub const MAX_DIALOGUE_NODE_BYTES: usize = 128;
pub const MAX_DIALOGUE_TEXT_BYTES: usize = 1024;
pub const MAX_DIALOGUE_CHOICES: usize = 16;
pub const MAX_PROMPT_TEXT_BYTES: usize = 128;
pub const MAX_PROMPT_VERB_BYTES: usize = 64;
pub const MAX_PATROL_WAYPOINTS: usize = 64;
pub const MAX_NPC_FACTIONS: usize = 16;
pub const MAX_NPC_ITEMS: usize = 64;
pub const MAX_FACTION_RELATIONS: usize = 32;
pub const MAX_ENCOUNTER_BASES: usize = 16;
pub const MAX_ENCOUNTER_ALIVE: u16 = 32;
pub const MAX_ENCOUNTER_RADIUS: f32 = 20_000.0;
pub const MAX_RESPAWN_SECS: f32 = 86_400.0;
pub const MAX_FOLLOW_DISTANCE: f32 = 10_000.0;
pub const MAX_GUARD_RADIUS: f32 = 10_000.0;
pub const MAX_WAIT_SECS: f32 = 600.0;
pub const MAX_VOICE_DURATION_SECS: f32 = 60.0;
pub const MAX_SCALE: f32 = 50.0;
pub const MIN_SCALE: f32 = 0.05;
pub const MAX_DAMAGE: f32 = 100_000.0;
pub const MAX_FIRE_RATE: f32 = 120.0;
pub const MAX_SPREAD: f32 = 90.0;
pub const MAX_ARMOR_RATING: f32 = 1000.0;
pub const MAX_WEIGHT: f32 = 10_000.0;
pub const MAX_LIGHT_RADIUS: f32 = 20_000.0;

pub const MODEL_ASSET_EXTS: &[&str] = &[".glb", ".gltf", ".nif"];
pub const AUDIO_ASSET_EXTS: &[&str] = &[".wav", ".ogg"];

// ---------------------------------------------------------------------------
// Domain Types — `content`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuntimeFormKind {
    Weapon,
    Ammo,
    Armor,
    Consumable,
    Misc,
    Perk,
    Faction,
    Npc,
    WorldStatic,
    WorldActivator,
    WorldContainer,
    WorldLight,
}

impl RuntimeFormKind {
    pub const fn sig(self) -> [u8; 4] {
        match self {
            Self::Weapon => *b"WEAP",
            Self::Ammo => *b"AMMO",
            Self::Armor => *b"ARMO",
            Self::Consumable => *b"ALCH",
            Self::Misc => *b"MISC",
            Self::Perk => *b"PERK",
            Self::Faction => *b"FACT",
            Self::Npc => *b"NPC_",
            Self::WorldStatic => *b"STAT",
            Self::WorldActivator => *b"ACTI",
            Self::WorldContainer => *b"CONT",
            Self::WorldLight => *b"LIGH",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Weapon => "weapon",
            Self::Ammo => "ammo",
            Self::Armor => "armor",
            Self::Consumable => "consumable",
            Self::Misc => "misc",
            Self::Perk => "perk",
            Self::Faction => "faction",
            Self::Npc => "npc",
            Self::WorldStatic => "static",
            Self::WorldActivator => "activator",
            Self::WorldContainer => "container",
            Self::WorldLight => "light",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorldObjectKind {
    Static,
    Activator,
    Container,
    Light,
}

impl WorldObjectKind {
    pub const fn runtime_kind(self) -> RuntimeFormKind {
        match self {
            Self::Static => RuntimeFormKind::WorldStatic,
            Self::Activator => RuntimeFormKind::WorldActivator,
            Self::Container => RuntimeFormKind::WorldContainer,
            Self::Light => RuntimeFormKind::WorldLight,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeaponDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub model: Option<String>,
    pub damage: Option<f32>,
    pub fire_rate: Option<f32>,
    pub spread: Option<f32>,
    pub clip_size: Option<u16>,
    pub ammo: Option<u32>,
    pub value: Option<u32>,
    pub weight: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AmmoDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub short_name: Option<String>,
    pub value: Option<u32>,
    pub weight: Option<f32>,
    pub speed: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArmorDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub model: Option<String>,
    pub dt: Option<f32>,
    pub dr: Option<f32>,
    pub value: Option<u32>,
    pub weight: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConsumableDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub model: Option<String>,
    pub heal_hp: Option<f32>,
    pub value: Option<u32>,
    pub weight: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MiscDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub model: Option<String>,
    pub value: Option<u32>,
    pub weight: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PerkDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub description: String,
    pub min_level: u8,
    pub ranks: u8,
    pub playable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FactionDisposition {
    Neutral,
    Ally,
    Friend,
    Enemy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FactionRelation {
    pub other: u32,
    pub disposition: FactionDisposition,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FactionDef {
    pub key: String,
    pub name: String,
    pub hidden: bool,
    pub relations: Vec<FactionRelation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NpcItem {
    pub item: u32,
    pub count: u32,
    pub equip: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NpcFactionRank {
    pub faction: u32,
    pub rank: i8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NpcDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub name: String,
    pub race: Option<u32>,
    pub female: bool,
    pub level: u16,
    pub health: Option<f32>,
    pub factions: Vec<NpcFactionRank>,
    pub inventory: Vec<NpcItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldObjectDef {
    pub key: String,
    pub clone_from: Option<u32>,
    pub kind: WorldObjectKind,
    pub name: String,
    pub model: Option<String>,
    pub light_radius: Option<f32>,
    pub light_color: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeFormSpec {
    Weapon(WeaponDef),
    Ammo(AmmoDef),
    Armor(ArmorDef),
    Consumable(ConsumableDef),
    Misc(MiscDef),
    Perk(PerkDef),
    Faction(FactionDef),
    Npc(NpcDef),
    WorldObject(WorldObjectDef),
}

impl RuntimeFormSpec {
    pub fn key(&self) -> &str {
        match self {
            Self::Weapon(d) => &d.key,
            Self::Ammo(d) => &d.key,
            Self::Armor(d) => &d.key,
            Self::Consumable(d) => &d.key,
            Self::Misc(d) => &d.key,
            Self::Perk(d) => &d.key,
            Self::Faction(d) => &d.key,
            Self::Npc(d) => &d.key,
            Self::WorldObject(d) => &d.key,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Weapon(d) => &d.name,
            Self::Ammo(d) => &d.name,
            Self::Armor(d) => &d.name,
            Self::Consumable(d) => &d.name,
            Self::Misc(d) => &d.name,
            Self::Perk(d) => &d.name,
            Self::Faction(d) => &d.name,
            Self::Npc(d) => &d.name,
            Self::WorldObject(d) => &d.name,
        }
    }

    pub fn kind(&self) -> RuntimeFormKind {
        match self {
            Self::Weapon(_) => RuntimeFormKind::Weapon,
            Self::Ammo(_) => RuntimeFormKind::Ammo,
            Self::Armor(_) => RuntimeFormKind::Armor,
            Self::Consumable(_) => RuntimeFormKind::Consumable,
            Self::Misc(_) => RuntimeFormKind::Misc,
            Self::Perk(_) => RuntimeFormKind::Perk,
            Self::Faction(_) => RuntimeFormKind::Faction,
            Self::Npc(_) => RuntimeFormKind::Npc,
            Self::WorldObject(d) => d.kind.runtime_kind(),
        }
    }

    pub fn clone_from(&self) -> Option<u32> {
        match self {
            Self::Weapon(d) => d.clone_from,
            Self::Ammo(d) => d.clone_from,
            Self::Armor(d) => d.clone_from,
            Self::Consumable(d) => d.clone_from,
            Self::Misc(d) => d.clone_from,
            Self::Perk(d) => d.clone_from,
            Self::Faction(_) => None,
            Self::Npc(d) => d.clone_from,
            Self::WorldObject(d) => d.clone_from,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnRefSpec {
    pub base: u32,
    pub cell: Option<u32>,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormLayerPatch {
    pub name: Option<String>,
    pub damage: Option<f32>,
    pub fire_rate: Option<f32>,
    pub spread: Option<f32>,
    pub dt: Option<f32>,
    pub dr: Option<f32>,
    pub value: Option<u32>,
    pub weight: Option<f32>,
    pub npc_health: Option<f32>,
    pub npc_level: Option<u16>,
    pub npc_outfit: Option<u32>,
    pub model: Option<String>,
}

// ---------------------------------------------------------------------------
// Domain Types — `ai-patrols`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MoveSpeed {
    Walk,
    Jog,
    Run,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AiOrderSpec {
    Follow {
        target: u32,
        distance: f32,
    },
    Patrol {
        waypoints: Vec<[f32; 3]>,
        loop_route: bool,
        speed: MoveSpeed,
        wait_secs: f32,
    },
    Guard {
        pos: [f32; 3],
        radius: f32,
    },
    MoveTo {
        pos: [f32; 3],
        speed: MoveSpeed,
    },
    Sandbox {
        pos: [f32; 3],
        radius: f32,
    },
    Attack {
        target: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct EncounterSpawnerSpec {
    pub name: String,
    pub center: [f32; 3],
    pub radius: f32,
    pub actor_bases: Vec<u32>,
    pub max_alive: u16,
    pub respawn_secs: f32,
}

// ---------------------------------------------------------------------------
// Domain Types — `dialogue-audio`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogueTarget {
    ActorRef(u32),
    ActorBase(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogueCheck {
    Skill { av: u16, threshold: u32 },
    Special { av: u16, threshold: u32 },
    Caps(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogueChoice {
    pub id: String,
    pub text: String,
    pub check: Option<DialogueCheck>,
    pub goodbye: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogueChoiceEvent {
    pub npc: u32,
    pub node_id: String,
    pub choice_id: String,
    pub check_passed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogueResponse {
    pub next_node_id: String,
    pub text: String,
    pub choices: Vec<DialogueChoice>,
    pub close: bool,
    pub audio_asset: Option<String>,
    pub duration_secs: f32,
}

impl Default for DialogueResponse {
    fn default() -> Self {
        Self {
            next_node_id: String::new(),
            text: String::new(),
            choices: Vec::new(),
            close: true,
            audio_asset: None,
            duration_secs: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivatorTarget {
    WorldRef(u32),
    BaseForm(u32),
}

// ---------------------------------------------------------------------------
// Validation Helpers
// ---------------------------------------------------------------------------

pub fn validate_content_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_CONTENT_KEY_BYTES {
        return Err(format!(
            "content key must be 1..={MAX_CONTENT_KEY_BYTES} bytes"
        ));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(
            "content key must contain only ASCII [A-Za-z0-9_.:-] characters".to_string(),
        );
    }
    Ok(())
}

pub fn validate_display_name(name: &str, field: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(format!(
            "{field} must be 1..={MAX_DISPLAY_NAME_BYTES} bytes"
        ));
    }
    if name.bytes().any(|b| b < 0x20 && b != b'\t') {
        return Err(format!("{field} contains disallowed control characters"));
    }
    Ok(())
}

pub fn validate_optional_model_path(model: Option<&str>) -> Result<(), String> {
    if let Some(path) = model {
        if let Some(rest) = path.strip_prefix("procedural:") {
            match rest {
                "box" | "sphere" | "cylinder" | "plane" => return Ok(()),
                _ => {
                    return Err(format!(
                        "unsupported procedural model `{path}` (expected box|sphere|cylinder|plane)"
                    ));
                }
            }
        }
        // Allow vanilla data-relative NIF paths (`meshes\...`) or sandboxed package-local
        // `.glb`/`.gltf`/`.nif` assets under `assets/...`.
        let lower = path.to_ascii_lowercase();
        if lower.starts_with("meshes\\") || lower.starts_with("meshes/") {
            if path.len() > 260
                || !lower.ends_with(".nif")
                || path.contains("..")
                || path.contains(':')
                || path
                    .bytes()
                    .any(|b| b < 0x20 || b == 0x7F || matches!(b, b'<' | b'>' | b'"' | b'|' | b'?' | b'*'))
            {
                return Err(format!("invalid vanilla NIF path `{path}`"));
            }
            return Ok(());
        }
        validate_asset_path(path, MODEL_ASSET_EXTS, true, "model")?;
    }
    Ok(())
}

pub fn validate_optional_audio_path(audio: Option<&str>) -> Result<(), String> {
    if let Some(path) = audio {
        validate_asset_path(path, AUDIO_ASSET_EXTS, false, "audio_asset")?;
    }
    Ok(())
}

pub fn validate_runtime_form_spec(spec: &RuntimeFormSpec) -> Result<(), String> {
    validate_content_key(spec.key())?;
    validate_display_name(spec.name(), "name")?;
    if spec.clone_from() == Some(0) {
        return Err("clone_from must be non-zero when provided".to_string());
    }
    match spec {
        RuntimeFormSpec::Weapon(d) => {
            validate_optional_model_path(d.model.as_deref())?;
            if d.ammo == Some(0) {
                return Err("weapon ammo must be non-zero when provided".to_string());
            }
            if let Some(v) = d.damage {
                validate_range(v, 0.0, MAX_DAMAGE, "damage")?;
            }
            if let Some(v) = d.fire_rate {
                validate_positive_max(v, MAX_FIRE_RATE, "fire_rate")?;
            }
            if let Some(v) = d.spread {
                validate_range(v, 0.0, MAX_SPREAD, "spread")?;
            }
            if let Some(v) = d.weight {
                validate_range(v, 0.0, MAX_WEIGHT, "weight")?;
            }
        }
        RuntimeFormSpec::Ammo(d) => {
            if let Some(ref s) = d.short_name {
                validate_display_name(s, "short_name")?;
            }
            if let Some(v) = d.weight {
                validate_range(v, 0.0, MAX_WEIGHT, "weight")?;
            }
            if let Some(v) = d.speed {
                validate_positive_max(v, 50_000.0, "speed")?;
            }
        }
        RuntimeFormSpec::Armor(d) => {
            validate_optional_model_path(d.model.as_deref())?;
            if let Some(v) = d.dt {
                validate_range(v, 0.0, MAX_ARMOR_RATING, "dt")?;
            }
            if let Some(v) = d.dr {
                validate_range(v, 0.0, 100.0, "dr")?;
            }
            if let Some(v) = d.weight {
                validate_range(v, 0.0, MAX_WEIGHT, "weight")?;
            }
        }
        RuntimeFormSpec::Consumable(d) => {
            validate_optional_model_path(d.model.as_deref())?;
            if let Some(v) = d.heal_hp {
                validate_range(v, -10_000.0, 10_000.0, "heal_hp")?;
            }
            if let Some(v) = d.weight {
                validate_range(v, 0.0, MAX_WEIGHT, "weight")?;
            }
        }
        RuntimeFormSpec::Misc(d) => {
            validate_optional_model_path(d.model.as_deref())?;
            if let Some(v) = d.weight {
                validate_range(v, 0.0, MAX_WEIGHT, "weight")?;
            }
        }
        RuntimeFormSpec::Perk(d) => {
            if d.description.len() > MAX_DESCRIPTION_BYTES {
                return Err(format!(
                    "perk description exceeds {MAX_DESCRIPTION_BYTES} bytes"
                ));
            }
            if d.ranks == 0 {
                return Err("perk ranks must be >= 1".to_string());
            }
        }
        RuntimeFormSpec::Faction(d) => {
            if d.relations.len() > MAX_FACTION_RELATIONS {
                return Err(format!(
                    "faction relations exceed {MAX_FACTION_RELATIONS}"
                ));
            }
            for rel in &d.relations {
                if rel.other == 0 {
                    return Err("faction relation target must be non-zero".to_string());
                }
            }
        }
        RuntimeFormSpec::Npc(d) => {
            if d.race == Some(0) {
                return Err("npc race must be non-zero when provided".to_string());
            }
            if d.level == 0 {
                return Err("npc level must be >= 1".to_string());
            }
            if let Some(hp) = d.health {
                validate_positive_max(hp, 1_000_000.0, "health")?;
            }
            if d.factions.len() > MAX_NPC_FACTIONS {
                return Err(format!("npc factions exceed {MAX_NPC_FACTIONS}"));
            }
            for fac in &d.factions {
                if fac.faction == 0 {
                    return Err("npc faction FormID must be non-zero".to_string());
                }
            }
            if d.inventory.len() > MAX_NPC_ITEMS {
                return Err(format!("npc inventory exceeds {MAX_NPC_ITEMS}"));
            }
            for item in &d.inventory {
                if item.item == 0 || item.count == 0 {
                    return Err("npc inventory item and count must be non-zero".to_string());
                }
            }
        }
        RuntimeFormSpec::WorldObject(d) => {
            validate_optional_model_path(d.model.as_deref())?;
            if let Some(r) = d.light_radius {
                validate_positive_max(r, MAX_LIGHT_RADIUS, "light_radius")?;
            }
        }
    }
    Ok(())
}

pub fn validate_spawn_ref_spec(spec: &SpawnRefSpec) -> Result<(), String> {
    if spec.base == 0 {
        return Err("spawn-world-ref base FormID must be non-zero".to_string());
    }
    validate_vec3(spec.position, "position")?;
    validate_vec3(spec.rotation, "rotation")?;
    validate_range(spec.scale, MIN_SCALE, MAX_SCALE, "scale")?;
    Ok(())
}

pub fn validate_form_layer_patch(patch: &FormLayerPatch) -> Result<(), String> {
    if let Some(ref name) = patch.name {
        validate_display_name(name, "name")?;
    }
    if let Some(v) = patch.damage {
        validate_range(v, 0.0, MAX_DAMAGE, "damage")?;
    }
    if let Some(v) = patch.fire_rate {
        validate_positive_max(v, MAX_FIRE_RATE, "fire_rate")?;
    }
    if let Some(v) = patch.spread {
        validate_range(v, 0.0, MAX_SPREAD, "spread")?;
    }
    if let Some(v) = patch.dt {
        validate_range(v, 0.0, MAX_ARMOR_RATING, "dt")?;
    }
    if let Some(v) = patch.dr {
        validate_range(v, 0.0, 100.0, "dr")?;
    }
    if let Some(v) = patch.weight {
        validate_range(v, 0.0, MAX_WEIGHT, "weight")?;
    }
    if let Some(v) = patch.npc_health {
        validate_positive_max(v, 1_000_000.0, "npc_health")?;
    }
    if let Some(l) = patch.npc_level {
        if l == 0 {
            return Err("npc_level must be >= 1".to_string());
        }
    }
    validate_optional_model_path(patch.model.as_deref())?;
    Ok(())
}

pub fn validate_ai_order(actor: u32, order: &AiOrderSpec) -> Result<(), String> {
    if actor == 0 {
        return Err("actor ref-id must be non-zero".to_string());
    }
    match order {
        AiOrderSpec::Follow { target, distance } => {
            if *target == 0 {
                return Err("follow target must be non-zero".to_string());
            }
            validate_range(*distance, 32.0, MAX_FOLLOW_DISTANCE, "distance")?;
        }
        AiOrderSpec::Patrol {
            waypoints,
            wait_secs,
            ..
        } => {
            if waypoints.is_empty() || waypoints.len() > MAX_PATROL_WAYPOINTS {
                return Err(format!(
                    "patrol waypoints must have 1..={MAX_PATROL_WAYPOINTS} entries"
                ));
            }
            for (i, wp) in waypoints.iter().enumerate() {
                validate_vec3(*wp, &format!("waypoints[{i}]"))?;
            }
            validate_range(*wait_secs, 0.0, MAX_WAIT_SECS, "wait_secs")?;
        }
        AiOrderSpec::Guard { pos, radius } | AiOrderSpec::Sandbox { pos, radius } => {
            validate_vec3(*pos, "pos")?;
            validate_range(*radius, 32.0, MAX_GUARD_RADIUS, "radius")?;
        }
        AiOrderSpec::MoveTo { pos, .. } => {
            validate_vec3(*pos, "pos")?;
        }
        AiOrderSpec::Attack { target } => {
            if *target == 0 {
                return Err("attack target must be non-zero".to_string());
            }
        }
    }
    Ok(())
}

pub fn validate_encounter_spawner(spec: &EncounterSpawnerSpec) -> Result<(), String> {
    validate_content_key(&spec.name)?;
    validate_vec3(spec.center, "center")?;
    validate_range(spec.radius, 64.0, MAX_ENCOUNTER_RADIUS, "radius")?;
    if spec.actor_bases.is_empty() || spec.actor_bases.len() > MAX_ENCOUNTER_BASES {
        return Err(format!(
            "encounter actor_bases must have 1..={MAX_ENCOUNTER_BASES} entries"
        ));
    }
    if spec.actor_bases.contains(&0) {
        return Err("encounter actor_bases must not contain 0".to_string());
    }
    if spec.max_alive == 0 || spec.max_alive > MAX_ENCOUNTER_ALIVE {
        return Err(format!(
            "encounter max_alive must be 1..={MAX_ENCOUNTER_ALIVE}"
        ));
    }
    validate_range(spec.respawn_secs, 1.0, MAX_RESPAWN_SECS, "respawn_secs")?;
    Ok(())
}

pub fn validate_dialogue_choices(choices: &[DialogueChoice]) -> Result<(), String> {
    if choices.len() > MAX_DIALOGUE_CHOICES {
        return Err(format!(
            "dialogue choices exceed {MAX_DIALOGUE_CHOICES}"
        ));
    }
    for choice in choices {
        if choice.id.is_empty() || choice.id.len() > MAX_DIALOGUE_NODE_BYTES {
            return Err(format!(
                "choice id must be 1..={MAX_DIALOGUE_NODE_BYTES} bytes"
            ));
        }
        if choice.text.is_empty() || choice.text.len() > MAX_DIALOGUE_TEXT_BYTES {
            return Err(format!(
                "choice text must be 1..={MAX_DIALOGUE_TEXT_BYTES} bytes"
            ));
        }
    }
    Ok(())
}

pub fn validate_dialogue_root(
    node_id: &str,
    greeting: &str,
    choices: &[DialogueChoice],
) -> Result<(), String> {
    if node_id.is_empty() || node_id.len() > MAX_DIALOGUE_NODE_BYTES {
        return Err(format!(
            "dialogue node_id must be 1..={MAX_DIALOGUE_NODE_BYTES} bytes"
        ));
    }
    if greeting.is_empty() || greeting.len() > MAX_DIALOGUE_TEXT_BYTES {
        return Err(format!(
            "dialogue greeting must be 1..={MAX_DIALOGUE_TEXT_BYTES} bytes"
        ));
    }
    validate_dialogue_choices(choices)
}

pub fn validate_dialogue_response(resp: &DialogueResponse) -> Result<(), String> {
    if resp.next_node_id.len() > MAX_DIALOGUE_NODE_BYTES {
        return Err(format!(
            "dialogue next_node_id exceeds {MAX_DIALOGUE_NODE_BYTES} bytes"
        ));
    }
    if resp.text.len() > MAX_DIALOGUE_TEXT_BYTES {
        return Err(format!(
            "dialogue response text exceeds {MAX_DIALOGUE_TEXT_BYTES} bytes"
        ));
    }
    validate_dialogue_choices(&resp.choices)?;
    validate_optional_audio_path(resp.audio_asset.as_deref())?;
    validate_range(resp.duration_secs, 0.0, MAX_VOICE_DURATION_SECS, "duration_secs")?;
    Ok(())
}

pub fn validate_activator_prompt(prompt_text: &str, verb: &str) -> Result<(), String> {
    if prompt_text.is_empty() || prompt_text.len() > MAX_PROMPT_TEXT_BYTES {
        return Err(format!(
            "activator prompt_text must be 1..={MAX_PROMPT_TEXT_BYTES} bytes"
        ));
    }
    if verb.is_empty() || verb.len() > MAX_PROMPT_VERB_BYTES {
        return Err(format!(
            "activator verb must be 1..={MAX_PROMPT_VERB_BYTES} bytes"
        ));
    }
    Ok(())
}

pub fn validate_say_line(
    actor: u32,
    text: &str,
    audio_asset: Option<&str>,
    duration_secs: f32,
) -> Result<(), String> {
    if actor == 0 {
        return Err("say-line actor must be non-zero".to_string());
    }
    if text.is_empty() || text.len() > MAX_DIALOGUE_TEXT_BYTES {
        return Err(format!(
            "say-line text must be 1..={MAX_DIALOGUE_TEXT_BYTES} bytes"
        ));
    }
    validate_optional_audio_path(audio_asset)?;
    validate_range(duration_secs, 0.1, MAX_VOICE_DURATION_SECS, "duration_secs")?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Host Commands, Action Stream & Bridge Trait
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2cCommand {
    DefineRuntimeForm {
        owner: OwnerScope,
        token: HandleToken,
        form_id: u32,
        spec: RuntimeFormSpec,
    },
    SpawnWorldRef {
        owner: OwnerScope,
        token: HandleToken,
        ref_id: u32,
        spec: SpawnRefSpec,
    },
    InjectLeveledItem {
        owner: OwnerScope,
        token: HandleToken,
        list_id: u32,
        item: u32,
        level: u16,
        count: u16,
    },
    InjectLeveledActor {
        owner: OwnerScope,
        token: HandleToken,
        list_id: u32,
        actor_base: u32,
        level: u16,
        count: u16,
    },
    PatchFormLayer {
        owner: OwnerScope,
        load_ordinal: usize,
        form_id: u32,
        name: LayerName,
        priority: i32,
        weight: f32,
        mode: BlendMode,
        patch: FormLayerPatch,
    },
    ClearFormLayer {
        owner: OwnerScope,
        name: LayerName,
    },
    SetAiOrder {
        owner: OwnerScope,
        token: HandleToken,
        actor: u32,
        order: AiOrderSpec,
    },
    ClearAiOrders {
        owner: OwnerScope,
        actor: u32,
    },
    SetCompanion {
        owner: OwnerScope,
        actor: u32,
        enabled: bool,
    },
    SetAggressionLayer {
        owner: OwnerScope,
        load_ordinal: usize,
        actor: u32,
        name: LayerName,
        priority: i32,
        weight: f32,
        mode: BlendMode,
        value: u8,
    },
    SetConfidenceLayer {
        owner: OwnerScope,
        load_ordinal: usize,
        actor: u32,
        name: LayerName,
        priority: i32,
        weight: f32,
        mode: BlendMode,
        value: u8,
    },
    RegisterEncounterSpawner {
        owner: OwnerScope,
        token: HandleToken,
        spec: EncounterSpawnerSpec,
    },
    RegisterDialogueRoot {
        owner: OwnerScope,
        token: HandleToken,
        target: DialogueTarget,
        node_id: String,
        greeting: String,
        choices: Vec<DialogueChoice>,
    },
    OpenDialogue {
        owner: OwnerScope,
        npc: u32,
        node_id: String,
    },
    RegisterActivatorPrompt {
        owner: OwnerScope,
        token: HandleToken,
        target: ActivatorTarget,
        prompt_text: String,
        verb: String,
    },
    SayLine {
        owner: OwnerScope,
        actor: u32,
        text: String,
        audio_asset: Option<String>,
        duration_secs: f32,
    },
}

/// Chronologically ordered Phase 2C action delivered to the engine bridge.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase2cAction {
    Command(Phase2cCommand),
    Scope(ScopeEvent),
}

/// Engine bridge for Code Mods 0.2 Phase 2C.
pub trait Phase2cHost: Send + Sync {
    /// Allocate or return the existing durable runtime FormID for `(mod_id, key)`.
    /// Called during `define-*` before committing the transaction; if the transaction
    /// rolls back, the FormID binding remains reserved cleanly without publishing the form.
    fn allocate_runtime_form(
        &self,
        mod_id: &str,
        key: &str,
        kind: RuntimeFormKind,
    ) -> Result<u32, String>;

    /// Look up the runtime FormID previously bound to `(mod_id, key)`.
    fn resolve_runtime_form(&self, mod_id: &str, key: &str) -> Option<u32>;

    /// Allocate a dynamic world reference FormID for `spawn-world-ref`.
    fn allocate_world_ref(&self, base: u32) -> Result<u32, String>;

    /// Deliver committed commands and scope events in exact chronological order.
    fn apply_actions(&self, actions: &[Phase2cAction]);

    /// Drain transient handles that expired or failed asynchronously on the engine side.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

/// In-memory recording host for unit and 2-way (Rust == Luau) parity tests.
#[derive(Default)]
pub struct RecordingPhase2cHost {
    state: Mutex<RecordingPhase2cState>,
}

#[derive(Default)]
struct RecordingPhase2cState {
    actions: Vec<Phase2cAction>,
    bindings: BTreeMap<(String, String), u32>,
    next_form: u32,
    next_ref: u32,
}

impl RecordingPhase2cHost {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RecordingPhase2cState {
                actions: Vec::new(),
                bindings: BTreeMap::new(),
                next_form: CODEMOD_RUNTIME_FORM_BASE,
                next_ref: 0xFF00_1000,
            }),
        })
    }

    pub fn actions(&self) -> Vec<Phase2cAction> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
    }

    pub fn clear(&self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clear();
    }
}

impl Phase2cHost for RecordingPhase2cHost {
    fn allocate_runtime_form(
        &self,
        mod_id: &str,
        key: &str,
        _kind: RuntimeFormKind,
    ) -> Result<u32, String> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let k = (mod_id.to_string(), key.to_string());
        if let Some(&existing) = st.bindings.get(&k) {
            return Ok(existing);
        }
        if st.next_form == 0 {
            st.next_form = CODEMOD_RUNTIME_FORM_BASE;
        }
        if st.next_form >= CODEMOD_RUNTIME_FORM_END {
            return Err("runtime form ID range exhausted".to_string());
        }
        let id = st.next_form;
        st.next_form += 1;
        st.bindings.insert(k, id);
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
        if st.next_ref == 0 {
            st.next_ref = 0xFF00_1000;
        }
        let id = st.next_ref;
        st.next_ref = st.next_ref.checked_add(1).ok_or("world ref IDs exhausted")?;
        Ok(id)
    }

    fn apply_actions(&self, actions: &[Phase2cAction]) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .extend(actions.iter().cloned());
    }
}
