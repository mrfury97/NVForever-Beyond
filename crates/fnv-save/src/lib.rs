//! NVForever's own save files (docs/design/save-load.md §4). Not the original's `.fos`:
//! the game neither reads nor writes those; [`fos`] reads them for the extender lab only.
//!
//! A file is
//!
//! ```text
//! magic   "NVFSAVE\0"            8 bytes
//! version u32 LE                 container version (CONTAINER_VERSION)
//! header  u32 LE length + JSON   SaveHeader: readable without the body (the load list)
//! shot    u32 LE length + bytes  thumbnail (PNG), may be empty
//! body    u32 LE length + JSON   the game and engine snapshots (the caller's type)
//! ```
//!
//! Writes are atomic: the file is written beside its place as `.tmp`, flushed, and
//! renamed over the old one; a rolling slot (quick, auto) first keeps the previous file
//! as `.bak` (a second name for it, so the save itself never leaves its name). One save
//! is written at a time. Every path goes through `fnv_install::guard_write`, so a save never lands in
//! the game install or the original's `My Games` folder.
//!
//! The body is JSON for now (inspectable, what the snapshots' tests already use); the
//! container version is bumped if it changes encoding.

pub mod fos;
pub mod nvse;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 8] = b"NVFSAVE\0";
pub const CONTAINER_VERSION: u32 = 1;
pub const HEADER_FORMAT: &str = "nvf.save.header/1";
pub const BODY_FORMAT: &str = "nvf.save.body/1";
pub const ENGINE_FORMAT: &str = "nvf.engine.state/1";
pub const EXTENSION: &str = "nvfsave";
// [design] Allow a full set of code-mod byte arrays encoded as JSON, plus game state.
const MAX_SAVE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_HEADER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;
/// The rolling slots' names.
pub const QUICK_NAME: &str = "quicksave";
pub const AUTO_NAME: &str = "autosave";
/// SystemSave's one slot (the original labels it SYS [documented: GECK wiki SystemSave]).
pub const SYSTEM_NAME: &str = "systemsave";

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: not an NVForever save")]
    NotASave(PathBuf),
    #[error("{0}: container version {1}, this NVForever reads {CONTAINER_VERSION}")]
    Version(PathBuf, u32),
    #[error("{0}: {1}")]
    Json(PathBuf, serde_json::Error),
    #[error("{0}: {1} exceeds the {2}-byte limit")]
    TooLarge(PathBuf, &'static str, u64),
    #[error("{0}: truncated")]
    Truncated(PathBuf),
    #[error(transparent)]
    Denied(#[from] fnv_install::InstallError),
    #[error("bad save name {0:?}: letters, digits, spaces, '-' and '_' only, and not a device name (con, nul, com1 ...)")]
    BadName(String),
    #[error("bad save name {0:?}: that is a rolling slot's name")]
    SlotName(String),
    #[error("a save named {0:?} is already there")]
    Taken(String),
}

/// How a save was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SaveKind {
    #[default]
    Manual,
    Quick,
    Auto,
    /// A script's SystemSave: one rolling slot, offered for loading only.
    System,
}

/// One plugin of the load order a save was made with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEntry {
    pub name: String,
    pub size: u64,
}

/// Where the player stood, for starting the world there before the body is applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Place {
    /// The worldspace (FormID) outdoors; the worldspace last outside when indoors.
    pub world: Option<u32>,
    /// The interior cell, when inside.
    pub interior: Option<u32>,
    /// The player's feet, game space.
    pub feet: [f32; 3],
    /// Compass heading and view pitch, degrees.
    pub heading_deg: f32,
    pub pitch_deg: f32,
}

/// One of players 2–4 of a co-op save, as the load list shows it (the game's own player is
/// [`SaveHeader::player_name`] and [`SaveHeader::level`]); their state is in the body
/// (docs/design/coop-save.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoopEntry {
    /// The player's number, 2–4.
    pub slot: u8,
    pub name: String,
    pub level: u32,
}

/// What the load list shows, and the checks before loading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveHeader {
    pub format: String,
    pub kind: SaveKind,
    pub nvforever_version: String,
    /// The nightly build that made the save (`0.9.2+nightly.20261210.1`,
    /// docs/design/nightly-channel.md §3); none, and not written, from a stable build, so a
    /// stable build's saves are as they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Real time saved, seconds since the Unix epoch.
    pub saved_unix: u64,
    /// Game time played, seconds (the script clock).
    pub play_seconds: f64,
    /// Game date and hour (the GameYear/Month/Day/Hour globals).
    pub game_year: u32,
    pub game_month: u32,
    pub game_day: u32,
    pub game_hour: f32,
    /// The GameDaysPassed global, to start the sky on the save's day, as `game_hour` starts
    /// it at the save's hour: its weather rolls count the hours from there. None in a save
    /// made before the field existed: the sky starts on `--day` or the plugins' day and
    /// jumps to the game's once the clock moves, which can roll the weather.
    #[serde(default)]
    pub game_days_passed: Option<f32>,
    pub player_name: String,
    pub level: u32,
    pub location: String,
    pub place: Place,
    /// The sky's weather (Editor ID), to start the sky with it.
    #[serde(default)]
    pub weather: Option<String>,
    pub plugins: Vec<PluginEntry>,
    /// Code mods whose state is recorded in the save body, in ID order.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "codemod_limits::header_records")]
    pub codemods: Vec<(String, String)>,
    /// Players 2–4 of a co-op save; empty (and not written) for one player.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coop: Vec<CoopEntry>,
}

impl SaveHeader {
    pub fn new(kind: SaveKind) -> SaveHeader {
        SaveHeader {
            format: HEADER_FORMAT.into(),
            kind,
            nvforever_version: env!("CARGO_PKG_VERSION").into(),
            build: nvf_build::channel_describe().map(str::to_string),
            saved_unix: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            play_seconds: 0.0,
            game_year: 0,
            game_month: 0,
            game_day: 0,
            game_hour: 0.0,
            game_days_passed: None,
            player_name: String::new(),
            level: 1,
            location: String::new(),
            place: Place::default(),
            weather: None,
            plugins: Vec::new(),
            codemods: Vec::new(),
            coop: Vec::new(),
        }
    }

    /// The build that made the save: its `build` field read back, or, from a stable build
    /// (and every save made before the field), its `nvforever_version`.
    pub fn made_by(&self) -> nvf_build::Build {
        match self.build.as_deref() {
            Some(b) => nvf_build::Build::parse(b),
            None => nvf_build::Build::stable(self.nvforever_version.trim()),
        }
    }

    /// What the Load menu says before build `this` loads the save, when a nightly or
    /// profiler build newer than `this` made it (docs/design/nightly-channel.md §6): a stable
    /// build loading such a save of its own release or later, which may hold data it cannot
    /// read yet. None for a nightly or profiler build (it loads anything) [design: #8602], a
    /// stable build's save, or a save made before `this` release.
    pub fn nightly_warning(&self, this: &nvf_build::Build) -> Option<String> {
        let made = self.made_by();
        if matches!(this.channel(), nvf_build::Channel::Nightly | nvf_build::Channel::Profiler) || made.channel() == nvf_build::Channel::Stable {
            return None;
        }
        (version_order(&made.version, &this.version) != std::cmp::Ordering::Less).then(|| format!("Made by {}; it may not load in {}.", made.display(), this.display()))
    }

    /// What the Load menu says before build `this` loads the save, when a newer build or
    /// save format made it (#7912): [`SaveHeader::nightly_warning`]'s nightly case, a
    /// release newer than `this` (on either channel), or a header format of a later
    /// number than [`HEADER_FORMAT`]. A newer build may have saved state this one does not
    /// know, which it drops, and its next save loses. None for a save of `this` release
    /// or an older one (a nightly loading an older nightly's save, as §6 has it).
    pub fn load_warning(&self, this: &nvf_build::Build) -> Option<String> {
        if let Some(n) = format_number(&self.format, HEADER_FORMAT).filter(|&n| Some(n) > format_number(HEADER_FORMAT, HEADER_FORMAT)) {
            return Some(format!("Made with save format {n}, newer than {} reads; it may not load.", this.display()));
        }
        if let Some(w) = self.nightly_warning(this) {
            return Some(w);
        }
        let made = self.made_by();
        (version_order(&made.version, &this.version) == std::cmp::Ordering::Greater).then(|| format!("Made by {}, newer than {}; it may not load.", made.display(), this.display()))
    }
}

/// The number after the `/` of a format name of the same kind as `ours`
/// (`nvf.save.header/2` against `nvf.save.header/1`); None for another kind or no number.
fn format_number(format: &str, ours: &str) -> Option<u32> {
    let (kind, n) = format.trim().rsplit_once('/')?;
    (Some(kind) == ours.rsplit_once('/').map(|o| o.0)).then(|| n.parse().ok()).flatten()
}

/// `0.9.2` against `0.10.0`, part by part as numbers (a missing or non-numeric part counts
/// as 0).
fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<u64> { s.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect() };
    let (a, b) = (parts(a), parts(b));
    (0..a.len().max(b.len())).map(|i| a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0))).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}

/// A whole save, as read.
#[derive(Debug, Clone)]
pub struct SaveFile {
    pub header: SaveHeader,
    pub shot: Vec<u8>,
    pub body: Vec<u8>,
}

/// The engine's part of one of players 2–4 (docs/design/coop-save.md): the fields of
/// [`EngineSnapshot`] that belong to one player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CoopEngine {
    pub slot: u8,
    #[serde(default)]
    pub third_person: bool,
    #[serde(default)]
    pub distance: f32,
    #[serde(default)]
    pub sneak: bool,
    #[serde(default)]
    pub always_run: bool,
    #[serde(default)]
    pub flashlight: bool,
    #[serde(default)]
    pub magazine: Option<(u32, u32)>,
}

/// The engine's own part of a save (`nvf.engine.state/1`, docs/design/save-load.md §3.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineSnapshot {
    pub format: String,
    #[serde(default)]
    pub third_person: bool,
    #[serde(default)]
    pub distance: f32,
    #[serde(default)]
    pub sneak: bool,
    #[serde(default)]
    pub always_run: bool,
    #[serde(default)]
    pub flashlight: bool,
    #[serde(default)]
    pub magazine: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magazine_ammo: Option<u32>,
    /// Player's remembered ammo type per weapon base form for the Keep Chosen Ammo tweak
    /// (mirrors `nvf_play::save::EngineSnapshot::chosen_ammo`). Absent in older saves: empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chosen_ammo: BTreeMap<u32, u32>,
    #[serde(default)]
    pub active_quest: Option<u32>,
    #[serde(default)]
    pub extra: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coop: Vec<CoopEngine>,
}

impl EngineSnapshot {
    pub fn new() -> Self {
        Self { format: ENGINE_FORMAT.into(), ..Self::default() }
    }
}

mod codemod_limits;
pub use codemod_limits::{
    validate_code_mods, MAX_CODE_MODS, MAX_CODE_MOD_KEY_BYTES, MAX_CODE_MOD_STORAGE_BYTES,
    MAX_CODE_MOD_STORAGE_KEYS, MAX_CODE_MOD_VERSION_BYTES,
};

/// The portable ChaCha stream position, independent of the generator's internal buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeModRngState {
    pub seed: [u8; 32],
    pub stream: u64,
    pub word_pos: u128,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeModSaveState {
    #[serde(deserialize_with = "codemod_limits::version")]
    pub version: String,
    #[serde(deserialize_with = "codemod_limits::storage")]
    pub storage: BTreeMap<String, Vec<u8>>,
    pub rng: CodeModRngState,
}

/// A typed save body (`nvf.save.body/1`): the game snapshot paired with [`EngineSnapshot`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveBody<G> {
    pub format: String,
    pub game: G,
    pub engine: EngineSnapshot,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "codemod_limits::records")]
    pub codemods: BTreeMap<String, CodeModSaveState>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_runtime_forms_v1")]
    pub runtime_forms_v1: Option<RuntimeFormsSection>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_codemod_world_v1")]
    pub codemod_world_v1: Option<CodemodWorldSection>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_codemod_vehicles_v1")]
    pub codemod_vehicles_v1: Option<CodemodVehiclesSection>,
}

impl<G> SaveBody<G> {
    pub fn new(game: G, engine: EngineSnapshot) -> Self {
        Self {
            format: BODY_FORMAT.into(),
            game,
            engine,
            codemods: BTreeMap::new(),
            runtime_forms_v1: None,
            codemod_world_v1: None,
            codemod_vehicles_v1: None,
        }
    }
}

/// Save body parsed with `game` and `engine` as `serde_json::Value` for FormID
/// remapping while decoding `codemods` directly from raw bytes (preserving `u128`
/// RNG positions) and isolating optional Code Mods sections as raw JSON spans
/// before whole-body `Value` materialization.
#[derive(Debug, Deserialize)]
pub struct RemappableSaveBody<G = serde_json::Value> {
    pub format: String,
    pub game: G,
    pub engine: serde_json::Value,
    #[serde(default, deserialize_with = "codemod_limits::records")]
    pub codemods: BTreeMap<String, CodeModSaveState>,
    #[serde(default)]
    runtime_forms_v1: Option<Box<serde_json::value::RawValue>>,
    #[serde(default)]
    codemod_world_v1: Option<Box<serde_json::value::RawValue>>,
    #[serde(default)]
    codemod_vehicles_v1: Option<Box<serde_json::value::RawValue>>,
}

impl<G> RemappableSaveBody<G> {
    /// Decode the isolated optional Code Mods sections with the same deferred
    /// typed recovery and warning behavior as [`SaveBody`].
    pub fn decode_optional_sections(
        &mut self,
    ) -> (
        Option<RuntimeFormsSection>,
        Option<CodemodWorldSection>,
        Option<CodemodVehiclesSection>,
    ) {
        (
            decode_optional_raw(
                self.runtime_forms_v1.take(),
                "runtime_forms_v1",
                validate_runtime_forms_section,
            ),
            decode_optional_raw(
                self.codemod_world_v1.take(),
                "codemod_world_v1",
                validate_codemod_world_section,
            ),
            decode_optional_raw(
                self.codemod_vehicles_v1.take(),
                "codemod_vehicles_v1",
                validate_codemod_vehicles_section,
            ),
        )
    }
}

/// Base of the dedicated engine-local FormID range for Code Mods 0.2 runtime forms
/// (`[CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END)` = 32,768 IDs).
pub const CODEMOD_RUNTIME_FORM_BASE: u32 = 0xFE7F_8000;
/// Exclusive upper bound of the Code Mods 0.2 runtime FormID range (`LAMBDA_BASE`).
pub const CODEMOD_RUNTIME_FORM_END: u32 = 0xFE80_0000;

/// Returns `true` if `id` is a Code Mods 0.2 runtime-defined FormID.
pub const fn is_codemod_runtime_form(id: u32) -> bool {
    id >= CODEMOD_RUNTIME_FORM_BASE && id < CODEMOD_RUNTIME_FORM_END
}

/// Maximum bindings permitted in a `runtime_forms_v1` save section (matches the 32,768 FormID range).
pub const MAX_RUNTIME_FORM_BINDINGS: usize = (CODEMOD_RUNTIME_FORM_END - CODEMOD_RUNTIME_FORM_BASE) as usize;
const MAX_RUNTIME_MOD_ID_LEN: usize = 128;
const MAX_RUNTIME_KEY_LEN: usize = 128;
const MAX_RUNTIME_KIND_LEN: usize = 32;
const MAX_RUNTIME_NAME_LEN: usize = 256;

#[cfg(test)]
thread_local! {
    static OPTIONAL_SECTION_TEST_WARNINGS: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn capture_optional_section_warnings<R>(f: impl FnOnce() -> R) -> (R, Vec<String>) {
    OPTIONAL_SECTION_TEST_WARNINGS.with(|slot| {
        *slot.borrow_mut() = Some(Vec::new());
    });
    let out = f();
    let warnings = OPTIONAL_SECTION_TEST_WARNINGS
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or_default();
    (out, warnings)
}

fn warn_dropped_optional_section(section_name: &'static str, reason: &str) {
    let msg = format!("save: warning: dropping optional section {section_name}: {reason}");
    // Not `eprintln!`: it panics when stderr is a pipe whose reader has gone (#8657).
    let _ = writeln!(std::io::stderr(), "{msg}");
    #[cfg(test)]
    OPTIONAL_SECTION_TEST_WARNINGS.with(|slot| {
        if let Some(buf) = slot.borrow_mut().as_mut() {
            buf.push(msg);
        }
    });
}

/// Decode a captured optional mod save section span: absent or JSON `null`
/// returns `None` silently; syntactically valid JSON that fails typed
/// deserialization (including out-of-range numbers, duplicate known fields,
/// unknown version, or schema bounds) emits a warning and drops only that
/// optional section so valid base saves and sibling sections continue loading.
fn decode_optional_raw<T, F>(
    raw: Option<Box<serde_json::value::RawValue>>,
    section_name: &'static str,
    validate: F,
) -> Option<T>
where
    T: serde::de::DeserializeOwned,
    F: FnOnce(&T) -> Result<(), String>,
{
    let raw = raw?;
    match serde_json::from_str::<T>(raw.get()).and_then(|section| {
        validate(&section)
            .map(|()| section)
            .map_err(serde::de::Error::custom)
    }) {
        Ok(section) => Some(section),
        Err(err) => {
            warn_dropped_optional_section(section_name, &err.to_string());
            None
        }
    }
}

/// Deserialize an optional mod save section via deferred `RawValue` decoding so
/// syntactically valid JSON (including out-of-range numbers such as `1e400` or
/// duplicate known fields) is isolated to that section while invalid JSON
/// syntax still fails the save.
fn deserialize_optional_section<'de, D, T, F>(
    deserializer: D,
    section_name: &'static str,
    validate: F,
) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
    F: FnOnce(&T) -> Result<(), String>,
{
    let raw = Option::<Box<serde_json::value::RawValue>>::deserialize(deserializer)?;
    Ok(decode_optional_raw(raw, section_name, validate))
}

fn validate_runtime_forms_section(section: &RuntimeFormsSection) -> Result<(), String> {
    if section.version != RuntimeFormsSection::CURRENT_VERSION {
        return Err(format!(
            "unsupported runtime_forms_v1 version {}",
            section.version
        ));
    }
    if section.bindings.len() > MAX_RUNTIME_FORM_BINDINGS {
        return Err(format!(
            "runtime_forms_v1 bindings count {} exceeds cap {}",
            section.bindings.len(),
            MAX_RUNTIME_FORM_BINDINGS
        ));
    }
    for (idx, b) in section.bindings.iter().enumerate() {
        if b.mod_id.is_empty() || b.mod_id.len() > MAX_RUNTIME_MOD_ID_LEN {
            return Err(format!("runtime_forms_v1 binding[{idx}] invalid mod_id length"));
        }
        if b.content_key.is_empty() || b.content_key.len() > MAX_RUNTIME_KEY_LEN {
            return Err(format!(
                "runtime_forms_v1 binding[{idx}] invalid content_key length"
            ));
        }
        if b.kind.is_empty() || b.kind.len() > MAX_RUNTIME_KIND_LEN {
            return Err(format!("runtime_forms_v1 binding[{idx}] invalid kind length"));
        }
        if b.fallback_name.as_ref().is_some_and(|n| n.len() > MAX_RUNTIME_NAME_LEN) {
            return Err(format!(
                "runtime_forms_v1 binding[{idx}] fallback_name exceeds {MAX_RUNTIME_NAME_LEN} bytes"
            ));
        }
        if !is_codemod_runtime_form(b.form_id) {
            return Err(format!(
                "runtime_forms_v1 binding[{idx}] form_id {:#010X} is outside codemod runtime range [{:#010X}, {:#010X})",
                b.form_id, CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END
            ));
        }
    }
    Ok(())
}

fn deserialize_runtime_forms_v1<'de, D>(deserializer: D) -> Result<Option<RuntimeFormsSection>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_optional_section(deserializer, "runtime_forms_v1", validate_runtime_forms_section)
}

/// One durable `(mod_id, content_key) <-> form_id` binding persisted in `runtime_forms_v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeFormBinding {
    pub mod_id: String,
    pub content_key: String,
    pub kind: String,
    pub form_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_base: Option<u32>,
}

/// Versioned `runtime_forms_v1` section in `.nvfsave` (`docs/design/code-mods-0.2.md` §6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RuntimeFormsSection {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<RuntimeFormBinding>,
}

impl RuntimeFormsSection {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn new(bindings: Vec<RuntimeFormBinding>) -> Self {
        Self { version: Self::CURRENT_VERSION, bindings }
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }
}

pub const MAX_CODEMOD_WORLD_QUESTS: usize = 256;
pub const MAX_CODEMOD_QUEST_OBJECTIVES: usize = 64;
pub const MAX_CODEMOD_WORLD_MARKERS: usize = 512;
pub const MAX_CODEMOD_ACTIVE_EFFECTS: usize = 256;
const MAX_CODEMOD_LOG_LEN: usize = 4096;
const MAX_CODEMOD_EFFECT_MAGNITUDE: f32 = 1000.0;
const MAX_CODEMOD_EFFECT_DURATION_SECS: f32 = 86_400.0 * 7.0;

fn check_no_ctrl(s: &str, allow_newlines: bool) -> bool {
    !s.chars().any(|c| {
        if allow_newlines && (c == '\n' || c == '\r' || c == '\t') {
            false
        } else {
            c.is_control()
        }
    })
}

fn de_bounded_str<'de, D>(d: D, min: usize, max: usize, allow_newlines: bool) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct V {
        min: usize,
        max: usize,
        allow_newlines: bool,
    }
    impl serde::de::Visitor<'_> for V {
        type Value = String;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "a string of {}..={} bytes", self.min, self.max)
        }
        fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<String, E> {
            if s.len() < self.min || s.len() > self.max {
                return Err(E::invalid_length(s.len(), &self));
            }
            if !check_no_ctrl(s, self.allow_newlines) {
                return Err(E::custom("string contains disallowed control characters"));
            }
            Ok(s.to_owned())
        }
    }
    d.deserialize_str(V { min, max, allow_newlines })
}

fn de_key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_bounded_str(d, 1, MAX_RUNTIME_KEY_LEN, false)
}

fn de_mod_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_bounded_str(d, 1, MAX_RUNTIME_MOD_ID_LEN, false)
}

fn de_obj_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_bounded_str(d, 0, MAX_RUNTIME_NAME_LEN, false)
}

fn de_opt_log<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    struct OptLog;
    impl<'de> serde::de::Visitor<'de> for OptLog {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "null or string up to {MAX_CODEMOD_LOG_LEN} bytes")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: serde::Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            de_bounded_str(d, 0, MAX_CODEMOD_LOG_LEN, true).map(Some)
        }
    }
    d.deserialize_option(OptLog)
}

fn de_bounded_vec<'de, T, D>(d: D, max: usize, label: &'static str) -> Result<Vec<T>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    struct BoundedSeq<T> {
        max: usize,
        label: &'static str,
        _marker: std::marker::PhantomData<T>,
    }
    impl<'de, T: serde::Deserialize<'de>> serde::de::Visitor<'de> for BoundedSeq<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "at most {} {} entries", self.max, self.label)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut out = Vec::new();
            while out.len() < self.max {
                let Some(elem) = seq.next_element()? else {
                    return Ok(out);
                };
                out.push(elem);
            }
            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                return Err(serde::de::Error::custom(format!(
                    "codemod_world_v1 {} exceeds cap {}",
                    self.label, self.max
                )));
            }
            Ok(out)
        }
    }
    d.deserialize_seq(BoundedSeq {
        max,
        label,
        _marker: std::marker::PhantomData,
    })
}

fn de_objectives<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SavedCodemodObjective>, D::Error> {
    de_bounded_vec(d, MAX_CODEMOD_QUEST_OBJECTIVES, "objectives")
}

fn de_quests<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SavedCodemodQuest>, D::Error> {
    de_bounded_vec(d, MAX_CODEMOD_WORLD_QUESTS, "quests")
}

fn de_markers<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SavedCodemodMarker>, D::Error> {
    de_bounded_vec(d, MAX_CODEMOD_WORLD_MARKERS, "markers")
}

fn de_active_effects<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SavedCodemodEffect>, D::Error> {
    de_bounded_vec(d, MAX_CODEMOD_ACTIVE_EFFECTS, "active_effects")
}

fn de_obj_state<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    let v = u8::deserialize(d)?;
    if v > 2 {
        return Err(serde::de::Error::custom(format!("invalid saved objective state {v}")));
    }
    Ok(v)
}

fn de_nonzero_u32<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let v = u32::deserialize(d)?;
    if v == 0 {
        return Err(serde::de::Error::custom("saved FormID must be non-zero"));
    }
    Ok(v)
}

fn de_opt_nonzero_u32<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let v = Option::<u32>::deserialize(d)?;
    if v == Some(0) {
        return Err(serde::de::Error::custom("saved optional FormID must be non-zero"));
    }
    Ok(v)
}

fn de_magnitude<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let v = f32::deserialize(d)?;
    if !v.is_finite() || v <= 0.0 || v > 1000.0 {
        return Err(serde::de::Error::custom(format!("invalid saved effect magnitude {v}")));
    }
    Ok(v)
}

fn de_remaining_secs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let v = f32::deserialize(d)?;
    if !v.is_finite() || !(0.0..=86_400.0 * 7.0).contains(&v) {
        return Err(serde::de::Error::custom(format!("invalid saved effect remaining_secs {v}")));
    }
    Ok(v)
}

fn de_tick_accum<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let v = f32::deserialize(d)?;
    if !v.is_finite() || !(0.0..=86_400.0).contains(&v) {
        return Err(serde::de::Error::custom(format!("invalid saved effect tick_accum {v}")));
    }
    Ok(v)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCodemodObjective {
    pub obj_id: u32,
    #[serde(deserialize_with = "de_obj_text")]
    pub text: String,
    /// 0 = active, 1 = completed, 2 = failed.
    #[serde(deserialize_with = "de_obj_state")]
    pub state: u8,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_opt_nonzero_u32")]
    pub target_worldspace: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_pos: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_opt_nonzero_u32")]
    pub target_ref: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCodemodQuest {
    #[serde(deserialize_with = "de_mod_id")]
    pub mod_id: String,
    #[serde(deserialize_with = "de_key")]
    pub quest_key: String,
    pub stage: u16,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_opt_log")]
    pub log_entry: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "de_objectives")]
    pub objectives: Vec<SavedCodemodObjective>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedCodemodMarker {
    #[serde(deserialize_with = "de_mod_id")]
    pub mod_id: String,
    #[serde(deserialize_with = "de_key")]
    pub marker_key: String,
    pub discovered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCodemodEffect {
    #[serde(deserialize_with = "de_mod_id")]
    pub mod_id: String,
    #[serde(deserialize_with = "de_key")]
    pub effect_key: String,
    #[serde(deserialize_with = "de_nonzero_u32")]
    pub actor_ref: u32,
    #[serde(deserialize_with = "de_magnitude")]
    pub magnitude: f32,
    #[serde(deserialize_with = "de_remaining_secs")]
    pub remaining_secs: f32,
    #[serde(default, deserialize_with = "de_tick_accum")]
    pub tick_accum: f32,
}

/// Versioned `codemod_world_v1` section in `.nvfsave` for Phase 2C.1 quests,
/// map markers, and active timed status effects. Entries for uninstalled mods
/// are retained as inert tombstones without affecting gameplay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CodemodWorldSection {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "de_quests")]
    pub quests: Vec<SavedCodemodQuest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "de_markers")]
    pub markers: Vec<SavedCodemodMarker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "de_active_effects")]
    pub active_effects: Vec<SavedCodemodEffect>,
}

impl CodemodWorldSection {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn is_empty(&self) -> bool {
        self.quests.is_empty() && self.markers.is_empty() && self.active_effects.is_empty()
    }
}

fn validate_codemod_world_section(section: &CodemodWorldSection) -> Result<(), String> {
    if section.version != CodemodWorldSection::CURRENT_VERSION {
        return Err(format!(
            "unsupported codemod_world_v1 version {}",
            section.version
        ));
    }
    for q in &section.quests {
        for o in &q.objectives {
            if o.state > 2 {
                return Err("codemod_world_v1 invalid objective state".into());
            }
            if o.target_worldspace == Some(0) || o.target_ref == Some(0) {
                return Err("codemod_world_v1 zero objective target id".into());
            }
            if o.target_pos.is_some_and(|p| !p.iter().all(|v| v.is_finite())) {
                return Err("codemod_world_v1 non-finite objective pos".into());
            }
        }
    }
    for e in &section.active_effects {
        if e.actor_ref == 0
            || !e.magnitude.is_finite()
            || !e.remaining_secs.is_finite()
            || !e.tick_accum.is_finite()
            || e.remaining_secs < 0.0
            || e.remaining_secs > MAX_CODEMOD_EFFECT_DURATION_SECS
            || e.magnitude <= 0.0
            || e.magnitude > MAX_CODEMOD_EFFECT_MAGNITUDE
            || e.tick_accum < 0.0
        {
            return Err("codemod_world_v1 invalid active effect".into());
        }
    }
    Ok(())
}

fn deserialize_codemod_world_v1<'de, D>(deserializer: D) -> Result<Option<CodemodWorldSection>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_optional_section(deserializer, "codemod_world_v1", validate_codemod_world_section)
}

pub const MAX_CODEMOD_SAVED_VEHICLES: usize = 128;
pub const MAX_CODEMOD_TRUNK_ITEMS: usize = 256;

fn de_saved_vehicles<'de, D>(d: D) -> Result<Vec<SavedCodemodVehicle>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    de_bounded_vec(d, MAX_CODEMOD_SAVED_VEHICLES, "vehicles")
}

fn de_trunk_items<'de, D>(d: D) -> Result<Vec<SavedVehicleTrunkItem>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    de_bounded_vec(d, MAX_CODEMOD_TRUNK_ITEMS, "trunk_items")
}

fn de_trunk_count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let v = u32::deserialize(d)?;
    if v == 0 || v > i32::MAX as u32 {
        return Err(serde::de::Error::custom(format!(
            "codemod_vehicles_v1 trunk item count must be in 1..={}, got {v}",
            i32::MAX
        )));
    }
    Ok(v)
}

fn de_vehicle_pos<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f32; 3], D::Error> {
    let p = <[f32; 3]>::deserialize(d)?;
    if !p.iter().all(|x| x.is_finite()) {
        return Err(serde::de::Error::custom(
            "codemod_vehicles_v1 non-finite vehicle position",
        ));
    }
    Ok(p)
}

fn de_vehicle_rot<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f32; 4], D::Error> {
    let q = <[f32; 4]>::deserialize(d)?;
    let len_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if !q.iter().all(|x| x.is_finite()) || !len_sq.is_finite() {
        return Err(serde::de::Error::custom(
            "codemod_vehicles_v1 non-finite or overflowing vehicle rotation",
        ));
    }
    Ok(q)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedVehicleTrunkItem {
    #[serde(deserialize_with = "de_nonzero_u32")]
    pub item: u32,
    #[serde(deserialize_with = "de_trunk_count")]
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCodemodVehicle {
    #[serde(deserialize_with = "de_mod_id")]
    pub mod_id: String,
    #[serde(deserialize_with = "de_key")]
    pub vehicle_key: String,
    #[serde(deserialize_with = "de_vehicle_pos")]
    pub pos: [f32; 3],
    #[serde(deserialize_with = "de_vehicle_rot")]
    pub rot: [f32; 4],
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "de_trunk_items")]
    pub trunk_items: Vec<SavedVehicleTrunkItem>,
}

/// Versioned `codemod_vehicles_v1` section in `.nvfsave` for Phase 2D vehicle
/// poses and persistent vehicle trunk contents. Entries for uninstalled mods
/// remain as inert tombstones without affecting gameplay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CodemodVehiclesSection {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "de_saved_vehicles")]
    pub vehicles: Vec<SavedCodemodVehicle>,
}

impl CodemodVehiclesSection {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn is_empty(&self) -> bool {
        self.vehicles.is_empty()
    }
}

fn validate_codemod_vehicles_section(section: &CodemodVehiclesSection) -> Result<(), String> {
    if section.version != CodemodVehiclesSection::CURRENT_VERSION {
        return Err(format!(
            "unsupported codemod_vehicles_v1 version {}",
            section.version
        ));
    }
    for v in &section.vehicles {
        let rot_len_sq = v.rot[0] * v.rot[0] + v.rot[1] * v.rot[1] + v.rot[2] * v.rot[2] + v.rot[3] * v.rot[3];
        if !v.pos.iter().all(|x| x.is_finite())
            || !v.rot.iter().all(|x| x.is_finite())
            || !rot_len_sq.is_finite()
        {
            return Err("codemod_vehicles_v1 non-finite vehicle pose".into());
        }
        for item in &v.trunk_items {
            if item.item == 0 || item.count == 0 || item.count > i32::MAX as u32 {
                return Err("codemod_vehicles_v1 invalid trunk item or count".into());
            }
        }
    }
    Ok(())
}

fn deserialize_codemod_vehicles_v1<'de, D>(deserializer: D) -> Result<Option<CodemodVehiclesSection>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_optional_section(deserializer, "codemod_vehicles_v1", validate_codemod_vehicles_section)
}

/// Summary of applying `runtime_forms_v1` bindings and tombstones to a loaded save body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeFormRestoreReport {
    pub rebound_ids: usize,
    pub tombstoned_forms: usize,
    pub dropped_refs: usize,
    pub dropped_items: usize,
}

/// Rebind saved runtime FormIDs to their current live FormIDs and strip references/items
/// belonging to uninstalled mods (`tombstones`) inside a save JSON value BEFORE
/// `GameSnapshot` / `World::restore` deserializes it.
pub fn rebind_runtime_forms_json(
    v: &mut serde_json::Value,
    rebind: &BTreeMap<u32, u32>,
    tombstones: &std::collections::BTreeSet<u32>,
) -> RuntimeFormRestoreReport {
    let mut report = RuntimeFormRestoreReport {
        tombstoned_forms: tombstones.len(),
        ..Default::default()
    };
    if rebind.is_empty() && tombstones.is_empty() {
        return report;
    }
    fn rewrite_id(id: u32, rebind: &BTreeMap<u32, u32>, report: &mut RuntimeFormRestoreReport) -> u32 {
        if let Some(&new_id) = rebind.get(&id) {
            if new_id != id {
                report.rebound_ids += 1;
            }
            new_id
        } else {
            id
        }
    }
    fn walk(
        v: &mut serde_json::Value,
        rebind: &BTreeMap<u32, u32>,
        tombstones: &std::collections::BTreeSet<u32>,
        report: &mut RuntimeFormRestoreReport,
    ) {
        match v {
            serde_json::Value::String(s) => {
                if let Some(id) = form_text(s) {
                    let next = rewrite_id(id, rebind, report);
                    if next != id {
                        *s = format!("0x{next:08X}");
                    }
                }
            }
            serde_json::Value::Array(arr) => {
                // Drop inventory / list entries that reference a tombstoned runtime FormID
                // directly (e.g. `{"item": "0xFE7F8000", ...}` or `["0xFE7F8000", ...]`).
                let before = arr.len();
                arr.retain(|elem| {
                    if let Some(id) = elem.as_str().and_then(form_text) {
                        return !tombstones.contains(&id);
                    }
                    if let Some(obj) = elem.as_object() {
                        for key in ["item", "base", "form", "weapon", "ammo", "perk", "faction"] {
                            if let Some(id) = obj.get(key).and_then(|v| v.as_str()).and_then(form_text) {
                                if tombstones.contains(&id) {
                                    return false;
                                }
                            }
                        }
                    }
                    true
                });
                report.dropped_items += before.saturating_sub(arr.len());
                for elem in arr.iter_mut() {
                    walk(elem, rebind, tombstones, report);
                }
            }
            serde_json::Value::Object(map) => {
                // First prune map entries whose key is a tombstoned FormID, or whose value is a
                // placed/dynamic ref object with a tombstoned `base`.
                let mut remove_keys = Vec::new();
                let mut rename_keys = Vec::new();
                for (k, val) in map.iter() {
                    if let Some(id) = form_text(k) {
                        if tombstones.contains(&id) {
                            remove_keys.push(k.clone());
                            report.dropped_refs += 1;
                            continue;
                        }
                        if let Some(&new_id) = rebind.get(&id) {
                            if new_id != id {
                                rename_keys.push((k.clone(), format!("0x{new_id:08X}")));
                            }
                        }
                    }
                    if let Some(obj) = val.as_object() {
                        if let Some(base_id) = obj.get("base").and_then(|b| b.as_str()).and_then(form_text) {
                            if tombstones.contains(&base_id) {
                                remove_keys.push(k.clone());
                                report.dropped_refs += 1;
                            }
                        }
                    }
                }
                for k in remove_keys {
                    map.remove(&k);
                }
                // Two-phase extraction prevents parallel swaps (A->B, B->A) or chains (A->B, B->C)
                // from clobbering each other during map key rebinding.
                let mut extracted = Vec::with_capacity(rename_keys.len());
                for (old_k, new_k) in rename_keys {
                    if let Some(val) = map.remove(&old_k) {
                        report.rebound_ids += 1;
                        extracted.push((new_k, val));
                    }
                }
                for (new_k, val) in extracted {
                    map.insert(new_k, val);
                }
                for val in map.values_mut() {
                    walk(val, rebind, tombstones, report);
                }
            }
            _ => {}
        }
    }
    walk(v, rebind, tombstones, &mut report);
    report
}

/// Names Windows keeps for devices, whatever extension follows: a file `nul.nvfsave` is
/// the NUL device, so a save "written" there is lost [documented: Microsoft, "Naming
/// Files, Paths, and Namespaces"].
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6",
    "lpt7", "lpt8", "lpt9",
];

/// A save name as the player types it: kept to characters every file system takes, and
/// not a Windows device name (refused on every system, so a save folder moves between
/// them).
pub fn check_name(name: &str) -> Result<&str, SaveError> {
    let n = name;
    let ok = !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')) && n.trim() == n;
    if ok && !DEVICE_NAMES.contains(&n.to_ascii_lowercase().as_str()) {
        Ok(n)
    } else {
        Err(SaveError::BadName(name.to_string()))
    }
}

/// [`check_name`] for a save the player names: the rolling slots' names are not theirs
/// to take (a manual save would land on the slot's file and be rolled over).
pub fn check_manual_name(name: &str) -> Result<&str, SaveError> {
    let n = check_name(name)?;
    if [QUICK_NAME, AUTO_NAME, SYSTEM_NAME].iter().any(|slot| slot.eq_ignore_ascii_case(n)) {
        return Err(SaveError::SlotName(name.to_string()));
    }
    Ok(n)
}

/// The file of save `name` in `dir`.
pub fn path_of(dir: &Path, name: &str) -> Result<PathBuf, SaveError> {
    Ok(dir.join(format!("{}.{EXTENSION}", check_name(name)?)))
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// The file's bytes.
pub fn encode(header: &SaveHeader, shot: &[u8], body: &[u8]) -> Vec<u8> {
    let head = serde_json::to_vec(header).expect("a header always serialises");
    let mut out = Vec::with_capacity(8 + 4 + 12 + head.len() + shot.len() + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
    put(&mut out, &head);
    put(&mut out, shot);
    put(&mut out, body);
    out
}

/// One save is written at a time in this process: two writers on one slot would share
/// its `.tmp` and rename each other's half-written file into place (#1982).
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Write a save atomically; `keep_backup` keeps the file it replaces as `.bak`. The save
/// never leaves its name: the backup is a second name for the old file (a hard link, or
/// a copy where the file system has none), and the new file is renamed over the old, so
/// a crash at any step leaves a whole save under the save's name.
pub fn write(path: &Path, header: &SaveHeader, shot: &[u8], body: &[u8], keep_backup: bool) -> Result<(), SaveError> {
    fnv_install::guard_write(path, None)?;
    let head = serde_json::to_vec(header).map_err(|e| SaveError::Json(path.to_path_buf(), e))?;
    check_size(path, "save header", head.len() as u64, MAX_HEADER_BYTES)?;
    check_size(path, "save thumbnail", shot.len() as u64, MAX_THUMBNAIL_BYTES)?;
    check_size(path, "save file", 24 + head.len() as u64 + shot.len() as u64 + body.len() as u64, MAX_SAVE_BYTES)?;
    let io = |e| SaveError::Io(path.to_path_buf(), e);
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    let tmp = path.with_extension(format!("{EXTENSION}.tmp"));
    {
        let mut f = fs::File::create(&tmp).map_err(io)?;
        f.write_all(MAGIC).map_err(io)?;
        f.write_all(&CONTAINER_VERSION.to_le_bytes()).map_err(io)?;
        for block in [head.as_slice(), shot, body] {
            f.write_all(&(block.len() as u32).to_le_bytes()).map_err(io)?;
            f.write_all(block).map_err(io)?;
        }
        f.sync_all().map_err(io)?;
    }
    if keep_backup && path.exists() {
        let bak = path.with_extension(format!("{EXTENSION}.bak"));
        let _ = fs::remove_file(&bak);
        if fs::hard_link(path, &bak).is_err() {
            fs::copy(path, &bak).map_err(io)?;
        }
    }
    fs::rename(&tmp, path).map_err(io)
}

/// The stem of a save's file: its name on the load list.
fn stem_of(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Rename save `path` to `new_name` in its folder (docs/design/save-load.md §6.1.2) and
/// return its new path. The name is the file's (the header holds none): the file moves,
/// with the `.bak` its slot kept beside it. A rolling slot's save leaves its slot, so its
/// header's kind becomes [`SaveKind::Manual`] and a later quick or auto save does not
/// roll it over; the thumbnail and the body are kept byte for byte. A name another save
/// in the folder has, in any case, is refused ([`SaveError::Taken`]); so are the slots'
/// names ([`check_manual_name`]).
///
/// As safe as [`write`]: the renamed file is written whole beside its place as `.tmp`,
/// flushed, and put under the new name only where none is (a hard link, which fails on a
/// name already there; where the file system has none, a check and a rename). The old
/// file goes last, so a crash at any step leaves the save whole under one of its names.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, SaveError> {
    let new_name = check_manual_name(new_name)?;
    let old_name = stem_of(path);
    if old_name == new_name {
        return Ok(path.to_path_buf());
    }
    let dir = path.parent().unwrap_or(Path::new(""));
    let new_path = path_of(dir, new_name)?;
    fnv_install::guard_write(&new_path, None)?;
    fnv_install::guard_write(path, None)?;
    let io = |p: &Path| { let p = p.to_path_buf(); move |e| SaveError::Io(p, e) };
    let only_case = old_name.eq_ignore_ascii_case(new_name);
    let taken = |dir: &Path| -> Result<bool, SaveError> {
        Ok(fs::read_dir(dir).map_err(io(dir))?.flatten().map(|e| e.path()).any(|p| {
            p.extension().is_some_and(|x| x == EXTENSION) && stem_of(&p).eq_ignore_ascii_case(new_name) && !stem_of(&p).eq_ignore_ascii_case(&old_name)
        }))
    };
    let mut file = read(path)?;
    file.header.kind = SaveKind::Manual;
    let head = serde_json::to_vec(&file.header).map_err(|e| SaveError::Json(path.to_path_buf(), e))?;
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    if taken(dir)? {
        return Err(SaveError::Taken(new_name.to_string()));
    }
    let tmp = new_path.with_extension(format!("{EXTENSION}.tmp"));
    {
        let mut f = fs::File::create(&tmp).map_err(io(&tmp))?;
        f.write_all(MAGIC).map_err(io(&tmp))?;
        f.write_all(&CONTAINER_VERSION.to_le_bytes()).map_err(io(&tmp))?;
        for block in [head.as_slice(), &file.shot, &file.body] {
            f.write_all(&(block.len() as u32).to_le_bytes()).map_err(io(&tmp))?;
            f.write_all(block).map_err(io(&tmp))?;
        }
        f.sync_all().map_err(io(&tmp))?;
    }
    // On a file system that ignores case (NTFS, APFS) a case-only rename's new name is the
    // old file itself: the rename replaces it, and nothing is removed afterwards (whatever
    // case the directory keeps, that entry is the only copy). Where case counts, the two
    // names are two files, placed and removed as for any other name (#9077).
    let same = only_case && same_file(path, &new_path);
    let placed = if same {
        fs::rename(&tmp, &new_path)
    } else {
        match fs::hard_link(&tmp, &new_path) {
            Ok(()) => fs::remove_file(&tmp),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
            Err(_) if new_path.exists() => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(_) => fs::rename(&tmp, &new_path),
        }
    };
    if let Err(e) = placed {
        let _ = fs::remove_file(&tmp);
        return Err(if e.kind() == std::io::ErrorKind::AlreadyExists { SaveError::Taken(new_name.to_string()) } else { SaveError::Io(new_path, e) });
    }
    let (old_bak, new_bak) = (path.with_extension(format!("{EXTENSION}.bak")), new_path.with_extension(format!("{EXTENSION}.bak")));
    if old_bak.exists() {
        if let Err(e) = fs::rename(&old_bak, &new_bak) {
            // The save stays where it was, whole: the new name goes again.
            if !same {
                let _ = fs::remove_file(&new_path);
            }
            return Err(SaveError::Io(old_bak, e));
        }
    }
    // The old name goes last, and only when it is another file than the new one.
    if !same {
        fs::remove_file(path).map_err(io(path))?;
    }
    Ok(new_path)
}

/// Whether `a` and `b` name one file (a hard link, or one name in another case on a file
/// system that ignores case): the same device and inode on Unix, elsewhere the same
/// canonical path (on Windows the name the file system holds). `false` when either is
/// missing.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((fs::metadata(a), fs::metadata(b)), (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino())
    }
    #[cfg(not(unix))]
    {
        matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
    }
}

fn check_size(path: &Path, section: &'static str, len: u64, limit: u64) -> Result<(), SaveError> {
    if len > limit {
        return Err(SaveError::TooLarge(path.to_path_buf(), section, limit));
    }
    Ok(())
}

fn read_container(path: &Path, mut input: impl Read, len: u64, with_body: bool) -> Result<SaveFile, SaveError> {
    check_size(path, "save file", len, MAX_SAVE_BYTES)?;
    let io = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => SaveError::Truncated(path.to_path_buf()),
        _ => SaveError::Io(path.to_path_buf(), e),
    };
    let mut prefix = [0; 12];
    if len < 12 {
        return Err(SaveError::NotASave(path.to_path_buf()));
    }
    input.read_exact(&mut prefix).map_err(io)?;
    if &prefix[..8] != MAGIC {
        return Err(SaveError::NotASave(path.to_path_buf()));
    }
    let version = u32::from_le_bytes(prefix[8..].try_into().expect("4 bytes"));
    if version != CONTAINER_VERSION {
        return Err(SaveError::Version(path.to_path_buf(), version));
    }

    let mut remaining = len - 12;
    let mut block = |section, limit| {
        let truncated = || SaveError::Truncated(path.to_path_buf());
        remaining = remaining.checked_sub(4).ok_or_else(truncated)?;
        let mut size = [0; 4];
        input.read_exact(&mut size).map_err(io)?;
        let size = u64::from(u32::from_le_bytes(size));
        remaining = remaining.checked_sub(size).ok_or_else(truncated)?;
        check_size(path, section, size, limit)?;
        let mut bytes = Vec::new();
        let read = input.by_ref().take(size).read_to_end(&mut bytes).map_err(io)?;
        if read as u64 != size {
            return Err(truncated());
        }
        Ok(bytes)
    };
    let header = block("save header", MAX_HEADER_BYTES)?;
    let shot = block("save thumbnail", MAX_THUMBNAIL_BYTES)?;
    let header = serde_json::from_slice(&header)
        .map_err(|e| SaveError::Json(path.to_path_buf(), e))?;
    let body = if with_body { block("save body", MAX_SAVE_BYTES)? } else { Vec::new() };
    Ok(SaveFile { header, shot, body })
}

/// Read a save from its bytes; `with_body: false` stops after the thumbnail.
pub fn decode(path: &Path, b: &[u8], with_body: bool) -> Result<SaveFile, SaveError> {
    read_container(path, b, b.len() as u64, with_body)
}

fn read_file(path: &Path, with_body: bool) -> Result<SaveFile, SaveError> {
    let io = |e| SaveError::Io(path.to_path_buf(), e);
    let file = fs::File::open(path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    read_container(path, file, len, with_body)
}

/// Read a whole save.
pub fn read(path: &Path) -> Result<SaveFile, SaveError> {
    read_file(path, true)
}

/// Read a save and deserialize its JSON body into `T`.
pub fn read_body<T: serde::de::DeserializeOwned>(path: &Path) -> Result<(SaveHeader, Vec<u8>, T), SaveError> {
    let f = read(path)?;
    let body = serde_json::from_slice(&f.body).map_err(|e| SaveError::Json(path.to_path_buf(), e))?;
    Ok((f.header, f.shot, body))
}

/// Read only the header and thumbnail (the body is not read from disk).
pub fn read_header(path: &Path) -> Result<SaveFile, SaveError> {
    read_file(path, false)
}

/// The saves in `dir`, newest first (files that are not saves are left out).
pub fn list(dir: &Path) -> Vec<(PathBuf, SaveHeader)> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(PathBuf, SaveHeader)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == EXTENSION))
        .filter_map(|p| read_header(&p).ok().map(|s| (p, s.header)))
        .collect();
    v.sort_by(|a, b| b.1.saved_unix.cmp(&a.1.saved_unix).then_with(|| a.0.cmp(&b.0)));
    v
}

/// How the load order a save was made with compares with the current one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginCheck {
    Same,
    /// Plugins were added after all of the save's, which keep their places: every form ID
    /// in the save means what it meant, so it loads as it is. The added plugins' objects
    /// appear, as a save holds only the differences from the plugins (save-load.md §1).
    Appended { added: Vec<String> },
    /// The plugins differ: those missing now, those added, and whether the common ones
    /// changed order. Form IDs are load-order IDs: the save loads through a
    /// [`PluginRemap`] (docs/design/save-load.md §4.1).
    Differs { missing: Vec<String>, added: Vec<String>, reordered: bool },
}

pub fn check_plugins(saved: &[PluginEntry], current: &[PluginEntry]) -> PluginCheck {
    let names = |v: &[PluginEntry]| v.iter().map(|p| p.name.to_ascii_lowercase()).collect::<Vec<_>>();
    let (s, c) = (names(saved), names(current));
    if s == c {
        return PluginCheck::Same;
    }
    if c.starts_with(&s) {
        return PluginCheck::Appended { added: current[s.len()..].iter().map(|p| p.name.clone()).collect() };
    }
    let missing = saved.iter().filter(|p| !c.contains(&p.name.to_ascii_lowercase())).map(|p| p.name.clone()).collect();
    let added = current.iter().filter(|p| !s.contains(&p.name.to_ascii_lowercase())).map(|p| p.name.clone()).collect();
    let common_s: Vec<&String> = s.iter().filter(|n| c.contains(n)).collect();
    let common_c: Vec<&String> = c.iter().filter(|n| s.contains(n)).collect();
    PluginCheck::Differs { missing, added, reordered: common_s != common_c }
}

/// The load-order slot that form IDs of plugins no longer loaded are moved to
/// (docs/design/save-load.md §4.1). A load order of 255 plugins uses it (indices 0x00-0xFE,
/// [documented: GECK wiki FormID: "up to 255 data files"]); a save with missing plugins is
/// then refused rather than let its gone forms alias a real one [hypothesis: our choice].
pub const GONE_INDEX: u8 = 0xFE;
/// Created forms' slot, never remapped (`fnv_sim::FormId::FIRST_DYNAMIC`).
const DYNAMIC_INDEX: u8 = 0xFF;

/// What a saved form ID becomes in the current load order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remapped {
    /// Its plugin is loaded (perhaps at another place): the ID there.
    Kept(u32),
    /// Its plugin is not loaded: the ID moved to the [`GONE_INDEX`] slot, low bytes kept.
    Gone(u32),
}

/// Where each plugin of a save's load order is in the current one, by file name (case
/// does not matter, as Windows file names): the mod-index byte of every saved form ID is
/// rewritten from the save's list to the current one [documented: GECK wiki FormID, "the
/// first two digits ... correspond with the position of the data file ... in your load
/// order"; GECK wiki GetFormIDString: "FormIDs may change on game load, dependent on load
/// order"; observed: the original's saves hold their plugin list and resolve form IDs by
/// position in it, docs/spec-notes/save-files.md §4, §6.3].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRemap {
    /// Per saved index: the current index, or `None` for a plugin no longer loaded.
    map: Vec<Option<u8>>,
    /// The save's plugin names, by saved index.
    saved: Vec<String>,
}

impl PluginRemap {
    pub fn new(saved: &[PluginEntry], current: &[PluginEntry]) -> PluginRemap {
        let names: Vec<String> = current.iter().map(|p| p.name.clone()).collect();
        PluginRemap::from_names(saved, &names)
    }

    /// The same from the current plugins' file names.
    pub fn from_names(saved: &[PluginEntry], current: &[String]) -> PluginRemap {
        let map = saved
            .iter()
            .map(|p| current.iter().position(|c| c.eq_ignore_ascii_case(&p.name)).and_then(|i| u8::try_from(i).ok()).filter(|&i| i < DYNAMIC_INDEX))
            .collect();
        PluginRemap { map, saved: saved.iter().map(|p| p.name.clone()).collect() }
    }

    /// Every saved form ID means what it meant (same list, or plugins only appended).
    pub fn is_identity(&self) -> bool {
        self.map.iter().enumerate().all(|(i, m)| *m == Some(i as u8))
    }

    /// The save's plugins no longer loaded.
    pub fn missing(&self) -> Vec<String> {
        self.map.iter().zip(&self.saved).filter(|(m, _)| m.is_none()).map(|(_, n)| n.clone()).collect()
    }

    /// The saved plugins that moved: (name, saved index, current index).
    pub fn moved(&self) -> Vec<(String, u8, u8)> {
        self.map.iter().enumerate().zip(&self.saved).filter_map(|((i, m), n)| m.filter(|&c| c != i as u8).map(|c| (n.clone(), i as u8, c))).collect()
    }

    /// The saved plugin of an ID's index, if the save had one there.
    pub fn plugin_of(&self, id: u32) -> Option<&str> {
        self.saved.get((id >> 24) as usize).map(String::as_str)
    }

    /// One saved form ID in the current load order. Created forms (0xFF) and 0 ("none")
    /// stay; an ID whose index the save's list does not have (one already gone) is gone.
    pub fn form(&self, id: u32) -> Remapped {
        let index = (id >> 24) as u8;
        if id == 0 || index == DYNAMIC_INDEX || is_codemod_runtime_form(id) {
            return Remapped::Kept(id);
        }
        match self.map.get(index as usize).copied().flatten() {
            Some(c) => Remapped::Kept(((c as u32) << 24) | (id & 0x00FF_FFFF)),
            None => Remapped::Gone(((GONE_INDEX as u32) << 24) | (id & 0x00FF_FFFF)),
        }
    }

    /// The current ID of a saved one, `None` when its plugin is gone.
    pub fn map(&self, id: u32) -> Option<u32> {
        match self.form(id) {
            Remapped::Kept(v) => Some(v),
            Remapped::Gone(_) => None,
        }
    }
}

/// An ID in the [`GONE_INDEX`] slot: one of a plugin that was not loaded with the save.
/// Excludes Code Mods 0.2 runtime-defined forms (`0xFE7F_8000..0xFE80_0000`), which are
/// resolved separately through `runtime_forms_v1`.
pub fn is_gone(id: u32) -> bool {
    (id >> 24) as u8 == GONE_INDEX && !is_codemod_runtime_form(id)
}

/// What [`remap_json`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemapReport {
    /// Form IDs rewritten to another index.
    pub moved: usize,
    /// Entries removed because a plugin is gone, by that plugin: map entries keyed by one
    /// of its forms, list entries that are one, pairs and tuples holding one.
    pub dropped: BTreeMap<String, usize>,
    /// Fields left holding a gone ID (moved to the [`GONE_INDEX`] slot), by plugin; the
    /// game layer drops what holds them where it can (`GameSnapshot::drop_gone`).
    pub gone: BTreeMap<String, usize>,
}

impl RemapReport {
    pub fn dropped_total(&self) -> usize {
        self.dropped.values().sum()
    }
    pub fn gone_total(&self) -> usize {
        self.gone.values().sum()
    }
}

/// A form ID as `fnv_sim::FormId` writes it: `0x` and eight upper-case hex digits.
fn form_text(s: &str) -> Option<u32> {
    let hex = s.strip_prefix("0x")?;
    let ok = hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b));
    if ok {
        u32::from_str_radix(hex, 16).ok()
    } else {
        None
    }
}

/// A script variable holding a reference (`fnv_script::Value::Ref`, written `{"ref": n}`).
fn script_ref(o: &serde_json::Map<String, serde_json::Value>) -> Option<u32> {
    if o.len() != 1 {
        return None;
    }
    o.get("ref")?.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// A string that is a form ID of a gone plugin.
fn gone_text(v: &serde_json::Value, r: &PluginRemap) -> Option<u32> {
    let id = form_text(v.as_str()?)?;
    matches!(r.form(id), Remapped::Gone(_)).then_some(id)
}

/// A list (a tuple, as serde writes one) holding a gone form ID, directly or in lists
/// within it.
fn tuple_with_gone(v: &serde_json::Value, r: &PluginRemap) -> Option<u32> {
    v.as_array()?.iter().find_map(|e| gone_text(e, r).or_else(|| tuple_with_gone(e, r)))
}

/// An array that is a tuple held by a field or a map value (`Option<(FormId, f64)>`,
/// `Option<(FormId, FormId)>`), not a list: it must keep its length, or the type it is
/// read back into refuses the whole save (#1981). JSON does not say which an array is.
/// Form IDs beside something that is not one (a number, a null, a flag) are a tuple by
/// their shape; a tuple of form IDs alone looks like a list, so its field has to be
/// named by the caller (`named`: the array is the value of one of the `pair_fields`).
fn is_tuple(items: &[serde_json::Value], named: bool) -> bool {
    let forms = items.iter().filter(|e| e.as_str().and_then(form_text).is_some()).count();
    forms > 0 && (forms < items.len() || named)
}

/// Rewrite every form ID of a save body (its JSON) from the save's load order to the
/// current one (docs/design/save-load.md §4.1). Form IDs are recognised by how the
/// snapshots write them: strings `0x%08X` (values and map keys) and script variables'
/// `{"ref": n}`. Where a gone plugin's form is a map key, a list entry, or in a pair or
/// tuple that is a list entry, that entry is removed; anywhere else (a field, or a
/// tuple that is a field's or a map entry's value, [`is_tuple`]) the ID is moved to the
/// [`GONE_INDEX`] slot, where nothing loads. Raw numbers elsewhere are not form IDs to
/// this walk: their owners remap them ([`PluginRemap::map`]).
///
/// `pair_fields` names the fields whose value is a tuple of form IDs alone, which the
/// walk cannot tell from a list (`fnv_game::game::SAVE_PAIR_FIELDS` for the game's
/// snapshot).
pub fn remap_json_with(v: &mut serde_json::Value, r: &PluginRemap, pair_fields: &[&str]) -> RemapReport {
    let mut report = RemapReport::default();
    walk(v, r, &mut report, pair_fields, false);
    report
}

/// [`remap_json_with`] for a body with no field that is a tuple of form IDs alone.
pub fn remap_json(v: &mut serde_json::Value, r: &PluginRemap) -> RemapReport {
    remap_json_with(v, r, &[])
}

fn count(map: &mut BTreeMap<String, usize>, r: &PluginRemap, id: u32) {
    *map.entry(r.plugin_of(id).unwrap_or("?").to_string()).or_default() += 1;
}

/// One form ID's new value, counted.
fn remap_one(id: u32, r: &PluginRemap, report: &mut RemapReport) -> u32 {
    match r.form(id) {
        Remapped::Kept(n) => {
            if n != id {
                report.moved += 1;
            }
            n
        }
        Remapped::Gone(n) => {
            count(&mut report.gone, r, id);
            n
        }
    }
}

/// `named`: `v` is the value of one of `pairs`' fields.
fn walk(v: &mut serde_json::Value, r: &PluginRemap, report: &mut RemapReport, pairs: &[&str], named: bool) {
    use serde_json::Value;
    match v {
        Value::String(s) => {
            if let Some(id) = form_text(s) {
                let new = remap_one(id, r, report);
                if new != id {
                    *s = format!("0x{new:08X}");
                }
            }
        }
        Value::Array(items) if is_tuple(items, named) => {
            for e in items {
                walk(e, r, report, pairs, false);
            }
        }
        Value::Array(items) => {
            items.retain(|e| match gone_text(e, r).or_else(|| tuple_with_gone(e, r)) {
                Some(id) => {
                    count(&mut report.dropped, r, id);
                    false
                }
                None => true,
            });
            for e in items {
                walk(e, r, report, pairs, false);
            }
        }
        Value::Object(o) => {
            if let Some(id) = script_ref(o) {
                let new = remap_one(id, r, report);
                if new != id {
                    o.insert("ref".into(), Value::from(new));
                }
                return;
            }
            let entries = std::mem::take(o);
            for (k, mut e) in entries {
                let key = match form_text(&k) {
                    Some(id) => match r.form(id) {
                        Remapped::Kept(n) if n == id => k,
                        Remapped::Kept(n) => {
                            report.moved += 1;
                            format!("0x{n:08X}")
                        }
                        Remapped::Gone(_) => {
                            count(&mut report.dropped, r, id);
                            continue;
                        }
                    },
                    None => k,
                };
                walk(&mut e, r, report, pairs, pairs.contains(&key.as_str()));
                o.insert(key, e);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> SaveHeader {
        let mut h = SaveHeader::new(SaveKind::Quick);
        // Fixed, so two calls a clock second apart still compare equal.
        h.saved_unix = 1_700_000_000;
        h.player_name = "Courier".into();
        h.place = Place { world: Some(0xDA726), interior: None, feet: [1.0, 2.0, 3.0], heading_deg: 90.0, pitch_deg: -5.0 };
        h.plugins = vec![PluginEntry { name: "FalloutNV.esm".into(), size: 10 }];
        h
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fnv-save-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_save_reads_back_as_written() {
        let d = dir("roundtrip");
        let p = path_of(&d, "My save 1").unwrap();
        write(&p, &header(), b"png", b"{\"body\":1}", false).unwrap();
        let s = read(&p).unwrap();
        assert_eq!(s.header, header());
        assert_eq!(s.shot, b"png");
        assert_eq!(s.body, b"{\"body\":1}");
        let h = read_header(&p).unwrap();
        assert_eq!(h.header, header());
        assert!(h.body.is_empty());
        assert_eq!(list(&d).len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    /// Players 2–4 of a co-op save read back; a one-player header writes no `coop` and
    /// one written before the field existed reads as one player.
    #[test]
    fn coop_players_in_the_header() {
        let mut h = header();
        assert!(!serde_json::to_string(&h).unwrap().contains("coop"));
        h.coop = vec![CoopEntry { slot: 2, name: "Boone".into(), level: 3 }, CoopEntry { slot: 4, name: "Cass".into(), level: 7 }];
        let d = dir("coop");
        let p = path_of(&d, "coop").unwrap();
        write(&p, &h, b"", b"{}", false).unwrap();
        assert_eq!(read_header(&p).unwrap().header, h);
        let mut old = serde_json::to_value(&h).unwrap();
        old.as_object_mut().unwrap().remove("coop");
        assert!(serde_json::from_value::<SaveHeader>(old).unwrap().coop.is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    /// The save's day reads back; a header written before the field existed has none.
    #[test]
    fn days_passed_in_the_header() {
        let mut h = header();
        h.game_days_passed = Some(25.375);
        let d = dir("days");
        let p = path_of(&d, "days").unwrap();
        write(&p, &h, b"", b"{}", false).unwrap();
        assert_eq!(read_header(&p).unwrap().header.game_days_passed, Some(25.375));
        let mut old = serde_json::to_value(&h).unwrap();
        old.as_object_mut().unwrap().remove("game_days_passed");
        assert_eq!(serde_json::from_value::<SaveHeader>(old).unwrap().game_days_passed, None);
        let _ = fs::remove_dir_all(&d);
    }

    /// A header whose sizes run past the end of the file, or a file that is not a save,
    /// is refused before anything is allocated from those sizes.
    #[test]
    fn read_header_trusts_no_size_past_the_file() {
        let d = dir("sizes");
        fs::create_dir_all(&d).unwrap();
        let p = d.join("bad.nvfsave");
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
        b.extend_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&p, &b).unwrap();
        assert!(matches!(read_header(&p), Err(SaveError::Truncated(_))));
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(b"{}");
        b.extend_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&p, &b).unwrap();
        assert!(matches!(read_header(&p), Err(SaveError::Truncated(_))));
        fs::write(&p, b"not a save at all, but long enough").unwrap();
        assert!(matches!(read_header(&p), Err(SaveError::NotASave(_))));
        fs::write(&p, b"short").unwrap();
        assert!(matches!(read_header(&p), Err(SaveError::NotASave(_))));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn header_code_mod_entries_are_bounded_on_both_read_paths() {
        let d = dir("codemod-header-limits");
        fs::create_dir_all(&d).unwrap();
        let p = d.join("mods.nvfsave");
        let mut h = header();
        let id = "x".repeat(1024);
        let version = "v".repeat(1024);
        h.codemods = vec![(id.clone(), version.clone()); MAX_CODE_MODS];
        fs::write(&p, encode(&h, b"thumbnail", b"null")).unwrap();
        assert_eq!(read_header(&p).unwrap().header.codemods, h.codemods);
        assert_eq!(read_body::<()>(&p).unwrap().0.codemods, h.codemods);

        let too_many = vec![("example".into(), "1.0.0".into()); MAX_CODE_MODS + 1];
        for entries in [too_many, vec![(id + "x", "1.0.0".into())], vec![("example".into(), version + "v")]] {
            h.codemods = entries;
            let bytes = encode(&h, b"", b"null");
            fs::write(&p, &bytes).unwrap();
            assert!(matches!(decode(&p, &bytes, false), Err(SaveError::Json(..))));
            assert!(matches!(read_header(&p), Err(SaveError::Json(..))));
            assert!(matches!(read_body::<()>(&p), Err(SaveError::Json(..))));
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn oversized_save_frames_are_rejected_before_reading_their_contents() {
        let d = dir("save-file-limits");
        fs::create_dir_all(&d).unwrap();
        let p = d.join("oversized.nvfsave");
        let bytes = encode(&header(), b"", b"null");

        // Even a valid header at the start of an oversized file cannot bypass the cap.
        fs::write(&p, &bytes).unwrap();
        fs::OpenOptions::new().write(true).open(&p).unwrap().set_len(MAX_SAVE_BYTES + 1).unwrap();
        assert!(matches!(read_header(&p), Err(SaveError::TooLarge(_, "save file", _))));
        assert!(matches!(read_body::<()>(&p), Err(SaveError::TooLarge(_, "save file", _))));
        assert!(matches!(
            read_container(&p, &bytes[..], MAX_SAVE_BYTES + 1, true),
            Err(SaveError::TooLarge(_, "save file", _))
        ));

        // A block can also fit the file length and still be too large for its section.
        let mut too_large_header = bytes[..12].to_vec();
        put(&mut too_large_header, &vec![b' '; MAX_HEADER_BYTES as usize + 1]);
        put(&mut too_large_header, b"");
        put(&mut too_large_header, b"null");
        fs::write(&p, &too_large_header).unwrap();
        assert!(matches!(decode(&p, &too_large_header, true), Err(SaveError::TooLarge(_, "save header", _))));
        assert!(matches!(read_header(&p), Err(SaveError::TooLarge(_, "save header", _))));
        assert!(matches!(read_body::<()>(&p), Err(SaveError::TooLarge(_, "save header", _))));

        let mut too_large_shot = bytes[..bytes.len() - 12].to_vec();
        too_large_shot.extend_from_slice(&((MAX_THUMBNAIL_BYTES + 1) as u32).to_le_bytes());
        fs::write(&p, &too_large_shot).unwrap();
        fs::OpenOptions::new().write(true).open(&p).unwrap().set_len(too_large_shot.len() as u64 + MAX_THUMBNAIL_BYTES + 1).unwrap();
        assert!(matches!(read_header(&p), Err(SaveError::TooLarge(_, "save thumbnail", _))));
        assert!(matches!(read_body::<()>(&p), Err(SaveError::TooLarge(_, "save thumbnail", _))));
        let _ = fs::remove_dir_all(&d);
    }

    /// The save files in `d`, by file name, sorted.
    fn files(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn a_renamed_save_lists_under_its_new_name_with_its_body_and_thumbnail() {
        let d = dir("rename");
        let p = path_of(&d, "Save 1").unwrap();
        let mut h = header();
        h.kind = SaveKind::Manual;
        write(&p, &h, b"png", b"{\"body\":1}", false).unwrap();
        let before = fs::read(&p).unwrap();
        let new = rename(&p, "Before the Strip").unwrap();
        assert_eq!(new, path_of(&d, "Before the Strip").unwrap());
        assert_eq!(files(&d), ["Before the Strip.nvfsave"], "the old name and no .tmp are left");
        let listed = list(&d);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, new);
        assert_eq!(listed[0].1, h, "a manual save's header is as it was");
        let f = read(&new).unwrap();
        assert_eq!((f.shot.as_slice(), f.body.as_slice()), (&b"png"[..], &b"{\"body\":1}"[..]));
        assert_eq!(fs::read(&new).unwrap(), before, "a manual save's bytes are unchanged");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rolling_slot_renamed_leaves_its_slot_and_takes_its_bak() {
        let d = dir("rename-bak");
        let p = path_of(&d, QUICK_NAME).unwrap();
        write(&p, &header(), b"shot", b"1", true).unwrap();
        write(&p, &header(), b"shot", b"2", true).unwrap();
        let new = rename(&p, "Kept").unwrap();
        assert_eq!(files(&d), ["Kept.nvfsave", "Kept.nvfsave.bak"]);
        let f = read(&new).unwrap();
        assert_eq!((f.header.kind, f.shot.as_slice(), f.body.as_slice()), (SaveKind::Manual, &b"shot"[..], &b"2"[..]));
        assert_eq!(f.header.player_name, "Courier", "the rest of the header is kept");
        assert_eq!(read(&new.with_extension("nvfsave.bak")).unwrap().body, b"1", "the .bak follows");
        // The slot's next save starts afresh, and does not roll the renamed one over.
        write(&p, &header(), b"", b"3", true).unwrap();
        assert_eq!(read(&new).unwrap().body, b"2");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rename_onto_another_save_or_a_slot_is_refused() {
        let d = dir("rename-clash");
        let a = path_of(&d, "Alpha").unwrap();
        let b = path_of(&d, "Beta").unwrap();
        write(&a, &header(), b"", b"a", false).unwrap();
        write(&b, &header(), b"", b"b", false).unwrap();
        assert!(matches!(rename(&a, "Beta"), Err(SaveError::Taken(n)) if n == "Beta"));
        assert!(matches!(rename(&a, "beta"), Err(SaveError::Taken(_))), "in any case");
        assert!(matches!(rename(&a, "QuickSave"), Err(SaveError::SlotName(_))));
        assert!(matches!(rename(&a, "bad/name"), Err(SaveError::BadName(_))));
        assert!(matches!(rename(&a, ""), Err(SaveError::BadName(_))));
        assert_eq!(files(&d), ["Alpha.nvfsave", "Beta.nvfsave"], "nothing moved and no .tmp is left");
        assert_eq!((read(&a).unwrap().body, read(&b).unwrap().body), (b"a".to_vec(), b"b".to_vec()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rename_to_the_same_name_in_another_case_keeps_one_file() {
        let d = dir("rename-case");
        let p = path_of(&d, "alpha").unwrap();
        write(&p, &header(), b"", b"a", false).unwrap();
        assert_eq!(rename(&p, "alpha").unwrap(), p, "the same name: nothing to do");
        let new = rename(&p, "Alpha").unwrap();
        assert_eq!(files(&d), ["Alpha.nvfsave"]);
        assert_eq!(read(&new).unwrap().body, b"a");
        let _ = fs::remove_dir_all(&d);
    }

    /// #9077: on a file system that ignores case the old and new names of a case-only
    /// rename are one file, and that file is never removed, whatever case the folder keeps.
    /// Here a hard link stands for it: both names are one file (a file system where case
    /// counts, so the two names can be made).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_case_only_rename_never_removes_the_one_file_both_names_are() {
        let d = dir("rename-case-one-file");
        let p = path_of(&d, "beta").unwrap();
        write(&p, &header(), b"", b"b", false).unwrap();
        let upper = path_of(&d, "Beta").unwrap();
        fs::hard_link(&p, &upper).unwrap();
        assert!(same_file(&p, &upper) && !same_file(&p, &d.join("missing.nvfsave")));
        let new = rename(&p, "Beta").unwrap();
        assert_eq!(new, upper);
        assert_eq!(read(&new).unwrap().body, b"b");
        assert_eq!(read(&new).unwrap().header.kind, SaveKind::Manual);
        assert!(p.exists(), "the old name, the same file, is not removed");
        let _ = fs::remove_dir_all(&d);
    }

    /// Where case counts, a save already under the new name in another case is another
    /// save: a case-only rename onto it is refused and both stay whole.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_case_only_rename_onto_another_file_is_refused() {
        let d = dir("rename-case-two-files");
        let p = path_of(&d, "gamma").unwrap();
        write(&p, &header(), b"", b"g", false).unwrap();
        let other = path_of(&d, "Gamma").unwrap();
        write(&other, &header(), b"", b"G", false).unwrap();
        assert!(matches!(rename(&p, "Gamma"), Err(SaveError::Taken(_))));
        assert_eq!(read(&p).unwrap().body, b"g");
        assert_eq!(read(&other).unwrap().body, b"G");
        assert!(!p.with_extension("nvfsave.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rolling_slot_keeps_the_previous_file_and_no_tmp_is_left() {
        let d = dir("bak");
        let p = path_of(&d, QUICK_NAME).unwrap();
        write(&p, &header(), b"", b"1", true).unwrap();
        write(&p, &header(), b"", b"2", true).unwrap();
        assert_eq!(read(&p).unwrap().body, b"2");
        assert_eq!(read(&p.with_extension("nvfsave.bak")).unwrap().body, b"1");
        assert!(!p.with_extension("nvfsave.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn other_files_and_versions_are_refused() {
        let p = Path::new("x.nvfsave");
        assert!(matches!(decode(p, b"FOSAVEGAME..", true), Err(SaveError::NotASave(_))));
        let mut b = encode(&header(), b"", b"{}");
        b[8] = 9;
        assert!(matches!(decode(p, &b, true), Err(SaveError::Version(_, 9))));
        let b = encode(&header(), b"", b"{}");
        assert!(matches!(decode(p, &b[..b.len() - 1], true), Err(SaveError::Truncated(_))));
    }

    #[test]
    fn names_are_kept_to_safe_characters() {
        assert!(check_name("Before Primm_2-b").is_ok());
        for bad in ["", "../x", "a/b", "c:", " lead", "x".repeat(65).as_str()] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    /// A save is stamped with this crate's version, which is the root workspace's: it
    /// must be the release's, which the engine workspace carries (#1984: every save of
    /// 0.2.0 to 0.6.0 said 0.1.0).
    #[test]
    fn the_stamp_is_the_engine_workspace_version() {
        let engine = include_str!("../../../engine/Cargo.toml");
        let version = engine.lines().skip_while(|l| l.trim() != "[workspace.package]").find_map(|l| l.trim().strip_prefix("version = ")).map(|v| v.trim_matches('"'));
        assert_eq!(version, Some(env!("CARGO_PKG_VERSION")), "bump the root Cargo.toml's [workspace.package] version with engine/Cargo.toml's");
        assert_eq!(SaveHeader::new(SaveKind::Manual).nvforever_version, env!("CARGO_PKG_VERSION"));
    }

    /// A nightly's save says which nightly made it; a stable build's header has no `build`
    /// key at all, so its saves are byte for byte as before (docs/design/nightly-channel.md §3).
    #[test]
    fn a_nightly_save_names_its_build_and_a_stable_one_does_not() {
        let stable = header();
        if option_env!("NVF_CHANNEL").is_none() {
            assert_eq!(stable.build, None);
        }
        let text = serde_json::to_string(&SaveHeader { build: None, ..stable.clone() }).unwrap();
        assert!(!text.contains("\"build\""), "{text}");
        let back: SaveHeader = serde_json::from_str(&text).unwrap();
        assert_eq!(back.build, None, "a save from before the field reads as stable");
        let nightly = SaveHeader { build: Some("0.9.2+nightly.20261210.1".into()), ..stable };
        let d = dir("nightly-build");
        let p = path_of(&d, "Nightly 1").unwrap();
        write(&p, &nightly, b"png", b"{}", false).unwrap();
        assert_eq!(read_header(&p).unwrap().header.build.as_deref(), Some("0.9.2+nightly.20261210.1"));
        let _ = fs::remove_dir_all(&d);
    }

    /// Only a stable build loading a save of a nightly as new as itself or newer is warned
    /// (docs/design/nightly-channel.md §6).
    #[test]
    fn a_stable_build_warns_before_loading_a_newer_nightly_save() {
        use nvf_build::Build;
        let stable = |v: &str| Build::stable(v);
        let nightly = |v: &str, id: &str| Build { version: v.into(), channel: nvf_build::Channel::Nightly, id: Some(id.into()).filter(|i: &String| !i.is_empty()) };
        let saved_by = |b: &Build| SaveHeader { nvforever_version: b.version.clone(), build: (b.channel != nvf_build::Channel::Stable).then(|| b.describe()), ..header() };

        let n = saved_by(&nightly("0.9.2", "20261210.1"));
        assert_eq!(n.nightly_warning(&stable("0.9.2")).as_deref(), Some("Made by Nightly 10 Dec 2026 (after 0.9.2); it may not load in 0.9.2."));
        assert!(n.nightly_warning(&stable("0.9.1")).is_some(), "an older stable build");
        assert_eq!(n.nightly_warning(&stable("0.9.3")), None, "the release after the nightly");
        assert_eq!(n.nightly_warning(&stable("0.10.0")), None);
        assert_eq!(n.nightly_warning(&nightly("0.9.2", "20261209.1")), None, "a nightly loads anything");
        assert_eq!(saved_by(&stable("0.9.2")).nightly_warning(&nightly("0.9.2", "20261210.1")), None);
        assert_eq!(saved_by(&stable("0.9.3")).nightly_warning(&stable("0.9.2")), None, "a stable save is not a nightly's");
        assert!(saved_by(&nightly("0.9.2", "")).nightly_warning(&stable("0.9.2")).is_some(), "a nightly without an id");

        // A save from before the field: stable, whatever its version.
        let mut old = header();
        old.build = None;
        old.nvforever_version = "0.5.0".into();
        assert_eq!(old.made_by(), stable("0.5.0"));
        assert_eq!(old.nightly_warning(&stable("0.9.2")), None);
    }

    /// A profiler build stamps its saves, and warns exactly as a nightly does [design: #8602].
    #[test]
    fn profiler_saves_are_stamped_and_warned_about_by_stable_only() {
        use nvf_build::{Build, Channel};
        let profiler = Build { version: "0.9.2".into(), channel: Channel::Profiler, id: Some("20261210.1".into()) };
        let nightly = Build { version: "0.9.2".into(), channel: Channel::Nightly, id: Some("20261210.1".into()) };
        let stable = Build::stable("0.9.2");
        let p = SaveHeader { nvforever_version: "0.9.2".into(), build: Some(profiler.describe()), ..header() };
        assert_eq!(p.build.as_deref(), Some("0.9.2+profiler.20261210.1"));
        assert_eq!(p.made_by(), profiler);
        assert_eq!(p.nightly_warning(&stable).as_deref(), Some("Made by Profiler 10 Dec 2026 (after 0.9.2); it may not load in 0.9.2."));
        assert_eq!(p.nightly_warning(&nightly).as_deref(), None, "a nightly loads anything");
        assert_eq!(p.nightly_warning(&profiler), None);
        let n = SaveHeader { build: Some(nightly.describe()), ..header() };
        assert_eq!(n.nightly_warning(&profiler), None, "a profiler build loads a nightly's save");
        assert_eq!(SaveHeader { build: None, ..header() }.nightly_warning(&profiler), None, "and a stable one");
        // This build stamps by its channel: none on stable.
        assert_eq!(SaveHeader::new(SaveKind::Manual).build.as_deref(), nvf_build::channel_describe());
    }

    /// A save a newer build or a newer header format made asks before loading in any
    /// channel; one of this release or an older one does not (#7912).
    #[test]
    fn a_newer_build_or_format_asks_before_loading() {
        use nvf_build::Build;
        let stable = |v: &str| Build::stable(v);
        let nightly = |v: &str, id: &str| Build { version: v.into(), channel: nvf_build::Channel::Nightly, id: Some(id.into()).filter(|i: &String| !i.is_empty()) };
        let saved_by = |b: &Build| SaveHeader { nvforever_version: b.version.clone(), build: (b.channel != nvf_build::Channel::Stable).then(|| b.describe()), ..header() };

        // A newer stable release, in a stable build and in a nightly of an older release.
        let newer = saved_by(&stable("0.9.3"));
        assert_eq!(newer.load_warning(&stable("0.9.2")).as_deref(), Some("Made by 0.9.3, newer than 0.9.2; it may not load."));
        assert!(newer.load_warning(&stable("0.9.10")).is_none(), "0.9.10 is after 0.9.3");
        assert_eq!(newer.load_warning(&nightly("0.9.2", "20261210.1")).as_deref(), Some("Made by 0.9.3, newer than Nightly 10 Dec 2026 (after 0.9.2); it may not load."));
        assert!(saved_by(&stable("0.10.0")).load_warning(&stable("0.9.9")).is_some());
        // Same or older: no question.
        assert_eq!(saved_by(&stable("0.9.2")).load_warning(&stable("0.9.2")), None);
        assert_eq!(saved_by(&stable("0.9.1")).load_warning(&stable("0.9.2")), None);
        assert_eq!(saved_by(&stable("0.9.2")).load_warning(&nightly("0.9.2", "20261210.1")), None);
        // A nightly's save keeps §6's rule.
        let n = saved_by(&nightly("0.9.2", "20261210.1"));
        assert_eq!(n.load_warning(&stable("0.9.2")), n.nightly_warning(&stable("0.9.2")));
        assert_eq!(n.load_warning(&nightly("0.9.2", "20261209.1")), None, "a nightly loads an older nightly's save");
        assert!(saved_by(&nightly("0.9.3", "20261220.1")).load_warning(&nightly("0.9.2", "20261210.1")).is_some(), "a nightly of a later release");

        // A newer header format, whatever the version says; ours and an older one load.
        let later_format = SaveHeader { format: "nvf.save.header/2".into(), ..saved_by(&stable("0.9.2")) };
        assert_eq!(later_format.load_warning(&stable("0.9.2")).as_deref(), Some("Made with save format 2, newer than 0.9.2 reads; it may not load."));
        assert_eq!(SaveHeader { format: "nvf.save.header/0".into(), ..saved_by(&stable("0.9.2")) }.load_warning(&stable("0.9.2")), None);
        assert_eq!(format_number("nvf.engine.state/9", HEADER_FORMAT), None, "another kind of format");
        assert_eq!(format_number(HEADER_FORMAT, HEADER_FORMAT), Some(1));
    }

    #[test]
    fn device_names_and_slot_names_are_refused() {
        for bad in ["con", "NUL", "Aux", "prn", "com1", "COM9", "lpt1", "LPT9"] {
            assert!(matches!(check_name(bad), Err(SaveError::BadName(_))), "{bad:?}");
            assert!(check_manual_name(bad).is_err(), "{bad:?}");
        }
        // Only the whole name is a device: these are ordinary files.
        for fine in ["con 2", "nullify", "com10", "com0", "lpt"] {
            assert!(check_manual_name(fine).is_ok(), "{fine:?}");
        }
        // The slots keep their names for themselves, but their own paths still resolve.
        for slot in [QUICK_NAME, AUTO_NAME, SYSTEM_NAME, "QuickSave"] {
            assert!(matches!(check_manual_name(slot), Err(SaveError::SlotName(_))), "{slot:?}");
            assert!(check_name(slot).is_ok(), "{slot:?}");
        }
    }

    #[test]
    fn writers_on_one_slot_leave_a_whole_save_and_a_whole_backup() {
        let d = dir("race");
        let p = path_of(&d, QUICK_NAME).unwrap();
        write(&p, &header(), b"", b"0", true).unwrap();
        // Bodies big enough that unserialised writers would overlap in the shared .tmp.
        let bodies: Vec<Vec<u8>> = (1..=8u8).map(|i| vec![b'0' + i; 1 << 20]).collect();
        std::thread::scope(|s| {
            for b in &bodies {
                let p = &p;
                s.spawn(move || write(p, &header(), b"", b, true).unwrap());
            }
        });
        let whole = |b: &[u8]| b == b"0" || bodies.iter().any(|x| x == b);
        assert!(whole(&read(&p).unwrap().body), "the save is one writer's whole body");
        assert!(whole(&read(&p.with_extension("nvfsave.bak")).unwrap().body), "so is the backup");
        assert!(!p.with_extension("nvfsave.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_tuple_field_keeps_its_length_when_its_plugin_is_gone() {
        let saved = plugins(&["FalloutNV.esm", "A.esm", "B.esp"]);
        let r = PluginRemap::new(&saved, &plugins(&["FalloutNV.esm", "B.esp"]));
        // Fields as `Option<(FormId, f64)>`, `Option<(FormId, FormId)>`,
        // `Option<(FormId, Option<FormId>)>` and `Option<(FormId, bool)>` are written, a
        // and beside them lists, which still lose their entries: a pair of form IDs is
        // told from a list of two by its field's name.
        let mut body = serde_json::json!({
            "extra": {"0x00001234": {"package_ends": ["0x01000ABC", 12.5]}, "0x00001235": {"package_ends": ["0x02000ABC", 3.0]}},
            "trespassing": ["0x01000001", "0x00000002"],
            "then": ["0x01000003", null],
            "barter_filter": ["0x01000004", true],
            "said": {"farewell_said": ["0x00000011", "0x01000005"]},
            "list": ["0x01000006", "0x00000007", "0x02000008"],
            "form_lists": {"0x00000100": ["0x01000009", "0x00000300"]}
        });
        let report = remap_json_with(&mut body, &r, &["trespassing", "farewell_said"]);
        assert_eq!(body["extra"]["0x00001234"]["package_ends"], serde_json::json!(["0xFE000ABC", 12.5]));
        assert_eq!(body["extra"]["0x00001235"]["package_ends"], serde_json::json!(["0x01000ABC", 3.0]));
        assert_eq!(body["trespassing"], serde_json::json!(["0xFE000001", "0x00000002"]));
        assert_eq!(body["then"], serde_json::json!(["0xFE000003", null]));
        assert_eq!(body["barter_filter"], serde_json::json!(["0xFE000004", true]));
        assert_eq!(body["said"]["farewell_said"], serde_json::json!(["0x00000011", "0xFE000005"]));
        assert_eq!(body["list"], serde_json::json!(["0x00000007", "0x01000008"]));
        assert_eq!(body["form_lists"]["0x00000100"], serde_json::json!(["0x00000300"]), "a list of two is still a list");
        assert_eq!(report.gone, [("A.esm".to_string(), 5)].into());
        assert_eq!(report.dropped, [("A.esm".to_string(), 2)].into());
        // What the game reads them back into takes them.
        let ends: Option<(String, f64)> = serde_json::from_value(body["extra"]["0x00001234"]["package_ends"].clone()).unwrap();
        assert_eq!(ends, Some(("0xFE000ABC".to_string(), 12.5)));
    }

    #[test]
    fn plugin_lists_are_compared_by_name() {
        let e = |n: &str| PluginEntry { name: n.into(), size: 0 };
        let a = vec![e("FalloutNV.esm"), e("DeadMoney.esm")];
        assert_eq!(check_plugins(&a, &[e("falloutnv.esm"), e("DeadMoney.esm")]), PluginCheck::Same);
        assert_eq!(
            check_plugins(&a, &[e("DeadMoney.esm"), e("FalloutNV.esm"), e("New.esp")]),
            PluginCheck::Differs { missing: vec![], added: vec!["New.esp".into()], reordered: true }
        );
        assert_eq!(check_plugins(&a, &[e("FalloutNV.esm")]), PluginCheck::Differs { missing: vec!["DeadMoney.esm".into()], added: vec![], reordered: false });
        // Added after the saved ones: loads; added before one of them: does not.
        assert_eq!(
            check_plugins(&a, &[e("FalloutNV.esm"), e("deadmoney.esm"), e("CM4A1.esp")]),
            PluginCheck::Appended { added: vec!["CM4A1.esp".into()] }
        );
        assert_eq!(
            check_plugins(&a, &[e("FalloutNV.esm"), e("New.esm"), e("DeadMoney.esm")]),
            PluginCheck::Differs { missing: vec![], added: vec!["New.esm".into()], reordered: false }
        );
    }
    fn plugins(names: &[&str]) -> Vec<PluginEntry> {
        names.iter().map(|n| PluginEntry { name: n.to_string(), size: 0 }).collect()
    }

    #[test]
    fn form_ids_follow_their_plugin_by_name() {
        let saved = plugins(&["FalloutNV.esm", "A.esm", "B.esp", "C.esp"]);
        // B moved before A, C gone, D new.
        let r = PluginRemap::new(&saved, &plugins(&["falloutnv.esm", "B.esp", "D.esp", "A.esm"]));
        assert!(!r.is_identity());
        assert_eq!(r.form(0x0001_2345), Remapped::Kept(0x0001_2345));
        assert_eq!(r.form(0x0100_0ABC), Remapped::Kept(0x0300_0ABC));
        assert_eq!(r.form(0x0200_0ABC), Remapped::Kept(0x0100_0ABC));
        assert_eq!(r.form(0x0300_0ABC), Remapped::Gone(0xFE00_0ABC));
        assert_eq!(r.map(0x0300_0ABC), None);
        // Created forms and "none" stay; an index the save never had is gone.
        assert_eq!(r.form(0xFF00_0007), Remapped::Kept(0xFF00_0007));
        assert_eq!(r.form(0), Remapped::Kept(0));
        assert_eq!(r.form(0x0900_0001), Remapped::Gone(0xFE00_0001));
        assert_eq!(r.missing(), vec!["C.esp".to_string()]);
        assert_eq!(r.moved(), vec![("A.esm".to_string(), 1, 3), ("B.esp".to_string(), 2, 1)]);
        // Appended plugins leave every saved ID as it is.
        assert!(PluginRemap::new(&saved, &plugins(&["FalloutNV.esm", "A.esm", "B.esp", "C.esp", "D.esp"])).is_identity());
    }

    #[test]
    fn a_save_body_made_with_one_list_loads_into_another() {
        let saved = plugins(&["FalloutNV.esm", "A.esm", "B.esp"]);
        let r = PluginRemap::new(&saved, &plugins(&["FalloutNV.esm", "B.esp"]));
        // A synthetic body shaped as the snapshots write theirs: refs by ID, an inventory,
        // a set of pairs, a list of IDs, fields, script variables, created forms.
        let mut body = serde_json::json!({
            "game": {
                "sim": {
                    "refs": {
                        "0x00001234": {"base": "0x00000AAA", "cell": "0x0100CCCC", "inventory": {"items": {"0x01000001": 2, "0x02000002": 1, "0x0000000F": 50}}},
                        "0x01005555": {"base": "0x01000AAA", "cell": null},
                        "0x02006666": {"base": "0x02000BBB", "cell": "0x00003333"},
                        "0xFF000001": {"base": "0x02000BBB", "cell": "0x0100CCCC"}
                    },
                    "next_dynamic": 4278190082u32
                },
                "said": [["0x00000014", "0x01000002"], ["0x02000003", "0x00000014"]],
                "form_lists": {"0x00000100": ["0x01000001", "0x02000001", "0x00000002"]},
                "instances": [[{"quest": {"quest": "0x01000777"}}, {"script": "0x01000778", "vars": {"0": {"ref": 0x0200_0009u32}, "1": {"num": 3.0}, "2": {"ref": 0x0100_0009u32}, "3": {"ref": 0}}}]],
                "weather_shown": "0x02000044",
                "note": "0xnot a form",
                "frame": 16777217
            }
        });
        let report = remap_json(&mut body, &r);
        let g = &body["game"];
        let refs = g["sim"]["refs"].as_object().unwrap();
        // A's reference is gone; B's moved from 0x02 to 0x01; the base game's stays.
        assert_eq!(refs.keys().cloned().collect::<Vec<_>>(), vec!["0x00001234", "0x01006666", "0xFF000001"]);
        assert_eq!(refs["0x00001234"]["cell"], "0xFE00CCCC", "a field naming a gone form is moved to the gone slot");
        assert_eq!(refs["0x00001234"]["inventory"]["items"], serde_json::json!({"0x01000002": 1, "0x0000000F": 50}));
        assert_eq!(refs["0x01006666"]["base"], "0x01000BBB");
        assert_eq!(refs["0xFF000001"]["base"], "0x01000BBB");
        assert_eq!(g["sim"]["next_dynamic"], 4278190082u32, "plain numbers are not form IDs");
        assert_eq!(g["frame"], 16777217);
        assert_eq!(g["said"], serde_json::json!([["0x01000003", "0x00000014"]]), "a pair holding a gone form goes whole");
        assert_eq!(g["form_lists"]["0x00000100"], serde_json::json!(["0x01000001", "0x00000002"]));
        assert_eq!(g["weather_shown"], "0x01000044");
        assert_eq!(g["note"], "0xnot a form");
        let vars = &g["instances"][0][1]["vars"];
        assert_eq!(vars["0"], serde_json::json!({"ref": 0x0100_0009u32}));
        assert_eq!(vars["2"], serde_json::json!({"ref": 0xFE00_0009u32}));
        assert_eq!(vars["3"], serde_json::json!({"ref": 0}));
        assert_eq!(g["instances"][0][0]["quest"]["quest"], "0xFE000777");
        // Dropped: the reference 0x01005555, the item 0x01000001, the pair, the list entry.
        assert_eq!(report.dropped, [("A.esm".to_string(), 4)].into());
        // Left as gone IDs: two cells, the quest, the quest script, the script variable.
        assert_eq!(report.gone, [("A.esm".to_string(), 5)].into());
        assert!(report.moved >= 7, "{report:?}");
        assert!(g.to_string().find("0x02").is_none(), "no ID keeps B's old index");
    }

    #[test]
    fn the_same_list_changes_nothing() {
        let saved = plugins(&["FalloutNV.esm", "A.esm"]);
        let r = PluginRemap::new(&saved, &saved);
        assert!(r.is_identity());
        let mut body = serde_json::json!({"x": {"0x01000001": ["0x01000002", {"ref": 0x0100_0003u32}]}});
        let before = body.clone();
        assert_eq!(remap_json(&mut body, &r), RemapReport::default());
        assert_eq!(body, before);
    }

    #[test]
    fn typed_save_body_and_read_body_round_trip() {
        let d = dir("typed-body");
        let p = path_of(&d, "TypedBody").unwrap();
        let mut engine = EngineSnapshot::new();
        engine.active_quest = Some(0x0010_4C1C);
        engine.extra.insert("sky".into(), serde_json::json!({"weather": "Clear"}));
        let mut header = header();
        header.player_name = "한글 Player".into();
        header.location = "황무지".into();
        let body = SaveBody::new(serde_json::json!({"format": "fnv.game.state/1", "text": "한글 漢字 かな"}), engine);
        let bytes = serde_json::to_vec(&body).unwrap();
        write(&p, &header, b"png", &bytes, false).unwrap();
        let (h, shot, back): (SaveHeader, Vec<u8>, SaveBody<serde_json::Value>) = read_body(&p).unwrap();
        assert_eq!(h, header);
        assert_eq!(shot, b"png");
        assert_eq!(back, body);
        assert_eq!(back.format, BODY_FORMAT);
        assert_eq!(back.engine.format, ENGINE_FORMAT);
        let _ = fs::remove_dir_all(&d);
    }

    /// A perk a code mod registered and the player took (#6540): loaded with the mod
    /// off, the rank and its place in the order go and the plugins' perks stay; loaded
    /// with the form under another id, both follow it.
    #[test]
    fn a_taken_registered_perk_goes_with_its_mod_and_follows_its_form() {
        let body = || serde_json::json!({"player": {"perks": {"0x00031DB4": 2, "0xFE7F8000": 1}, "perk_order": ["0xFE7F8000", "0x00031DB4"]}});
        let mut off = body();
        let report = rebind_runtime_forms_json(&mut off, &BTreeMap::new(), &std::collections::BTreeSet::from([0xFE7F_8000]));
        assert_eq!(off, serde_json::json!({"player": {"perks": {"0x00031DB4": 2}, "perk_order": ["0x00031DB4"]}}));
        assert_eq!((report.dropped_refs, report.dropped_items), (1, 1));
        let mut moved = body();
        rebind_runtime_forms_json(&mut moved, &BTreeMap::from([(0xFE7F_8000, 0xFE7F_8005)]), &std::collections::BTreeSet::new());
        assert_eq!(moved, serde_json::json!({"player": {"perks": {"0x00031DB4": 2, "0xFE7F8005": 1}, "perk_order": ["0xFE7F8005", "0x00031DB4"]}}));
    }

    #[test]
    fn rebind_runtime_forms_json_swap_and_chain_no_clobber() {
        let a = CODEMOD_RUNTIME_FORM_BASE;
        let b = CODEMOD_RUNTIME_FORM_BASE + 1;
        let c = CODEMOD_RUNTIME_FORM_BASE + 2;
        let d = CODEMOD_RUNTIME_FORM_BASE + 3;
        let mut val = serde_json::json!({
            "forms": {
                format!("0x{a:08X}"): { "tag": "from_a" },
                format!("0x{b:08X}"): { "tag": "from_b" },
                format!("0x{c:08X}"): { "tag": "from_c" }
            }
        });
        // Swap A<->B and chain C->D (and verify B->A doesn't clobber A->B).
        let rebind = BTreeMap::from([(a, b), (b, a), (c, d)]);
        let report = rebind_runtime_forms_json(&mut val, &rebind, &std::collections::BTreeSet::new());
        assert_eq!(report.rebound_ids, 3);
        let forms = val["forms"].as_object().unwrap();
        assert_eq!(forms.len(), 3);
        assert_eq!(forms[&format!("0x{b:08X}")]["tag"], "from_a");
        assert_eq!(forms[&format!("0x{a:08X}")]["tag"], "from_b");
        assert_eq!(forms[&format!("0x{d:08X}")]["tag"], "from_c");
    }

    #[test]
    fn runtime_forms_v1_rejects_bad_version_and_oversized_fields() {
        let bad_ver_sec = serde_json::from_value::<RuntimeFormsSection>(serde_json::json!({
            "version": 99,
            "bindings": []
        }))
        .unwrap();
        assert!(validate_runtime_forms_section(&bad_ver_sec).is_err());

        let bad_ver = serde_json::json!({
            "format": BODY_FORMAT,
            "game": {},
            "engine": EngineSnapshot::new(),
            "runtime_forms_v1": { "version": 99, "bindings": [] }
        });
        let (parsed, warnings) = capture_optional_section_warnings(|| {
            serde_json::from_value::<SaveBody<serde_json::Value>>(bad_ver).unwrap()
        });
        assert!(parsed.runtime_forms_v1.is_none());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("runtime_forms_v1") && warnings[0].contains("version 99"));

        let long_mod = "m".repeat(MAX_RUNTIME_MOD_ID_LEN + 1);
        let bad_mod_sec = serde_json::from_value::<RuntimeFormsSection>(serde_json::json!({
            "version": 1,
            "bindings": [{
                "mod_id": long_mod,
                "content_key": "k",
                "kind": "weapon",
                "form_id": CODEMOD_RUNTIME_FORM_BASE
            }]
        }))
        .unwrap();
        assert!(validate_runtime_forms_section(&bad_mod_sec).is_err());

        let bad_mod = serde_json::json!({
            "format": BODY_FORMAT,
            "game": {},
            "engine": EngineSnapshot::new(),
            "runtime_forms_v1": {
                "version": 1,
                "bindings": [{
                    "mod_id": long_mod,
                    "content_key": "k",
                    "kind": "weapon",
                    "form_id": CODEMOD_RUNTIME_FORM_BASE
                }]
            }
        });
        let (parsed_mod, warnings_mod) = capture_optional_section_warnings(|| {
            serde_json::from_value::<SaveBody<serde_json::Value>>(bad_mod).unwrap()
        });
        assert!(parsed_mod.runtime_forms_v1.is_none());
        assert_eq!(warnings_mod.len(), 1);
        assert!(warnings_mod[0].contains("runtime_forms_v1") && warnings_mod[0].contains("mod_id"));

        for bad_id in [0x0000_0014u32, 0x0000_000Fu32, CODEMOD_RUNTIME_FORM_BASE - 1, CODEMOD_RUNTIME_FORM_END] {
            let crafted = serde_json::json!({
                "format": BODY_FORMAT,
                "game": {},
                "engine": EngineSnapshot::new(),
                "runtime_forms_v1": {
                    "version": 1,
                    "bindings": [{
                        "mod_id": "crafted-mod",
                        "content_key": "player",
                        "kind": "npc",
                        "form_id": bad_id
                    }]
                }
            });
            let (parsed_id, warnings_id) = capture_optional_section_warnings(|| {
                serde_json::from_value::<SaveBody<serde_json::Value>>(crafted).unwrap()
            });
            assert!(
                parsed_id.runtime_forms_v1.is_none(),
                "runtime_forms_v1 must drop non-codemod FormID {bad_id:#010X}"
            );
            assert_eq!(warnings_id.len(), 1);
            assert!(warnings_id[0].contains("runtime_forms_v1"));
        }
    }

    #[test]
    fn codemod_world_v1_streaming_deserializer_enforces_all_bounds() {
        // Oversized quest list (> MAX_CODEMOD_WORLD_QUESTS) rejected during deserialization.
        let mut quests = Vec::new();
        for i in 0..=MAX_CODEMOD_WORLD_QUESTS {
            quests.push(serde_json::json!({
                "mod_id": "m",
                "quest_key": format!("q{i}"),
                "stage": 1
            }));
        }
        let too_many_quests = serde_json::json!({
            "version": 1,
            "quests": quests
        });
        assert!(serde_json::from_value::<CodemodWorldSection>(too_many_quests).is_err());

        // Negative tick_accum, excessive magnitude, excessive remaining_secs, and zero target_ref rejected.
        let bad_tick = serde_json::json!({
            "version": 1,
            "active_effects": [{
                "mod_id": "m",
                "effect_key": "e",
                "actor_ref": 20,
                "magnitude": 1.0,
                "remaining_secs": 10.0,
                "tick_accum": -0.5
            }]
        });
        assert!(serde_json::from_value::<CodemodWorldSection>(bad_tick).is_err());

        let bad_mag = serde_json::json!({
            "version": 1,
            "active_effects": [{
                "mod_id": "m",
                "effect_key": "e",
                "actor_ref": 20,
                "magnitude": 1001.0,
                "remaining_secs": 10.0
            }]
        });
        assert!(serde_json::from_value::<CodemodWorldSection>(bad_mag).is_err());

        let bad_rem = serde_json::json!({
            "version": 1,
            "active_effects": [{
                "mod_id": "m",
                "effect_key": "e",
                "actor_ref": 20,
                "magnitude": 1.0,
                "remaining_secs": 86_400.0 * 8.0
            }]
        });
        assert!(serde_json::from_value::<CodemodWorldSection>(bad_rem).is_err());

        let bad_target_ref = serde_json::json!({
            "version": 1,
            "quests": [{
                "mod_id": "m",
                "quest_key": "q",
                "stage": 10,
                "objectives": [{
                    "obj_id": 1,
                    "text": "Go",
                    "state": 0,
                    "target_ref": 0
                }]
            }]
        });
        assert!(serde_json::from_value::<CodemodWorldSection>(bad_target_ref).is_err());

        let bad_ctrl = serde_json::json!({
            "version": 1,
            "markers": [{
                "mod_id": "m\u{0001}",
                "marker_key": "k",
                "discovered": true
            }]
        });
        assert!(serde_json::from_value::<CodemodWorldSection>(bad_ctrl).is_err());
    }

    #[test]
    fn codemod_vehicles_v1_streaming_deserializer_enforces_all_bounds() {
        let mut too_many = Vec::new();
        for i in 0..=MAX_CODEMOD_SAVED_VEHICLES {
            too_many.push(serde_json::json!({
                "mod_id": "m",
                "vehicle_key": format!("v{i}"),
                "pos": [0.0, 0.0, 0.0],
                "rot": [0.0, 0.0, 0.0, 1.0],
            }));
        }
        let over_cap = serde_json::json!({ "version": 1, "vehicles": too_many });
        assert!(serde_json::from_value::<CodemodVehiclesSection>(over_cap).is_err());

        let ok = serde_json::json!({
            "version": 1,
            "vehicles": [{
                "mod_id": "wasteland-buggy",
                "vehicle_key": "buggy",
                "pos": [1.0, 2.0, 3.0],
                "rot": [0.0, 0.0, 0.0, 1.0],
                "trunk_items": [{ "item": 15, "count": 42 }]
            }]
        });
        let parsed: CodemodVehiclesSection = serde_json::from_value(ok).expect("valid vehicles section");
        assert_eq!(parsed.vehicles.len(), 1);
        assert_eq!(parsed.vehicles[0].trunk_items[0].count, 42);

        let zero_item = serde_json::json!({
            "version": 1,
            "vehicles": [{
                "mod_id": "wasteland-buggy",
                "vehicle_key": "buggy",
                "pos": [0.0, 0.0, 0.0],
                "rot": [0.0, 0.0, 0.0, 1.0],
                "trunk_items": [{ "item": 0, "count": 1 }]
            }]
        });
        assert!(serde_json::from_value::<CodemodVehiclesSection>(zero_item).is_err());

        let zero_count = serde_json::json!({
            "version": 1,
            "vehicles": [{
                "mod_id": "wasteland-buggy",
                "vehicle_key": "buggy",
                "pos": [0.0, 0.0, 0.0],
                "rot": [0.0, 0.0, 0.0, 1.0],
                "trunk_items": [{ "item": 15, "count": 0 }]
            }]
        });
        assert!(serde_json::from_value::<CodemodVehiclesSection>(zero_count).is_err());

        let huge_count = serde_json::json!({
            "version": 1,
            "vehicles": [{
                "mod_id": "wasteland-buggy",
                "vehicle_key": "buggy",
                "pos": [0.0, 0.0, 0.0],
                "rot": [0.0, 0.0, 0.0, 1.0],
                "trunk_items": [{ "item": 15, "count": (i32::MAX as u32) + 1 }]
            }]
        });
        assert!(serde_json::from_value::<CodemodVehiclesSection>(huge_count.clone()).is_err());

        let huge_rot = serde_json::json!({
            "version": 1,
            "vehicles": [{
                "mod_id": "wasteland-buggy",
                "vehicle_key": "buggy",
                "pos": [0.0, 0.0, 0.0],
                "rot": [1e20_f32, 0.0, 0.0, 0.0]
            }]
        });
        assert!(serde_json::from_value::<CodemodVehiclesSection>(huge_rot.clone()).is_err());

        // SaveBody drops malformed/bad-version codemod_vehicles_v1 with a warning while loading the base save.
        for bad_section in [huge_count, huge_rot] {
            let body_json = serde_json::json!({
                "format": BODY_FORMAT,
                "game": null,
                "engine": EngineSnapshot::default(),
                "codemod_vehicles_v1": bad_section
            });
            let (parsed, warnings) = capture_optional_section_warnings(|| {
                serde_json::from_value::<SaveBody<()>>(body_json).unwrap()
            });
            assert!(parsed.codemod_vehicles_v1.is_none());
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains("codemod_vehicles_v1"));
        }
    }

    #[test]
    fn optional_sections_recover_with_warning_while_preserving_base_siblings_and_mandatory_errors() {
        let d = dir("optional-recovery");
        let valid_rf = RuntimeFormsSection::new(vec![RuntimeFormBinding {
            mod_id: "good-mod".into(),
            content_key: "rifle".into(),
            kind: "weapon".into(),
            form_id: CODEMOD_RUNTIME_FORM_BASE,
            fallback_name: Some("Rifle".into()),
            fallback_base: Some(0x0000_4344),
        }]);
        let valid_cw = CodemodWorldSection {
            version: CodemodWorldSection::CURRENT_VERSION,
            quests: vec![],
            markers: vec![SavedCodemodMarker {
                mod_id: "good-mod".into(),
                marker_key: "outpost".into(),
                discovered: true,
            }],
            active_effects: vec![],
        };
        let valid_cv = CodemodVehiclesSection {
            version: CodemodVehiclesSection::CURRENT_VERSION,
            vehicles: vec![SavedCodemodVehicle {
                mod_id: "good-mod".into(),
                vehicle_key: "buggy".into(),
                pos: [1.0, 2.0, 3.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: vec![SavedVehicleTrunkItem { item: 15, count: 3 }],
            }],
        };
        let mut valid_codemods = BTreeMap::new();
        valid_codemods.insert(
            "good-mod".to_string(),
            CodeModSaveState {
                version: "1.0.0".into(),
                storage: BTreeMap::from([("k".into(), vec![1, 2, 3])]),
                rng: CodeModRngState {
                    seed: [9; 32],
                    stream: 1,
                    word_pos: 7,
                },
            },
        );
        let mut engine = EngineSnapshot::new();
        engine.active_quest = Some(0x0010_4C1C);

        // 1. Valid round-trip through actual save writer + read_body.
        let p_valid = path_of(&d, "valid-roundtrip").unwrap();
        let mut full_body = SaveBody::new(serde_json::json!({"format": "fnv.game.state/1", "marker": 42}), engine.clone());
        full_body.codemods = valid_codemods.clone();
        full_body.runtime_forms_v1 = Some(valid_rf.clone());
        full_body.codemod_world_v1 = Some(valid_cw.clone());
        full_body.codemod_vehicles_v1 = Some(valid_cv.clone());
        write(&p_valid, &header(), &[], &serde_json::to_vec(&full_body).unwrap(), false).unwrap();
        let ((_, _, rt), rt_warnings) = capture_optional_section_warnings(|| {
            read_body::<SaveBody<serde_json::Value>>(&p_valid).unwrap()
        });
        assert!(rt_warnings.is_empty());
        assert_eq!(rt, full_body);

        // 2. Bad codemod_vehicles_v1 (null pose element from NaN serialization) placed BEFORE base/siblings.
        let p_bad_veh = path_of(&d, "bad-veh-null-pose").unwrap();
        let bad_veh_json = serde_json::json!({
            "codemod_vehicles_v1": {
                "version": 1,
                "vehicles": [{
                    "mod_id": "good-mod",
                    "vehicle_key": "buggy",
                    "pos": [null, 2.0, 3.0],
                    "rot": [0.0, 0.0, 0.0, 1.0]
                }]
            },
            "runtime_forms_v1": valid_rf,
            "codemod_world_v1": valid_cw,
            "codemods": valid_codemods,
            "format": BODY_FORMAT,
            "game": {"format": "fnv.game.state/1", "marker": 42},
            "engine": engine
        });
        write(&p_bad_veh, &header(), &[], &serde_json::to_vec(&bad_veh_json).unwrap(), false).unwrap();
        let ((_, _, loaded_veh), veh_warnings) = capture_optional_section_warnings(|| {
            read_body::<SaveBody<serde_json::Value>>(&p_bad_veh).unwrap()
        });
        assert!(loaded_veh.codemod_vehicles_v1.is_none());
        assert_eq!(loaded_veh.runtime_forms_v1, Some(valid_rf.clone()));
        assert_eq!(loaded_veh.codemod_world_v1, Some(valid_cw.clone()));
        assert_eq!(loaded_veh.codemods, valid_codemods);
        assert_eq!(loaded_veh.game["marker"], 42);
        assert_eq!(loaded_veh.engine, engine);
        assert_eq!(veh_warnings.len(), 1);
        assert!(veh_warnings[0].contains("codemod_vehicles_v1"));

        // 3. Unknown-version codemod_world_v1 and malformed runtime_forms_v1 placed before valid vehicles/base.
        let p_bad_rf_cw = path_of(&d, "bad-rf-cw").unwrap();
        let bad_rf_cw_json = serde_json::json!({
            "runtime_forms_v1": "not-an-object",
            "codemod_world_v1": { "version": 77, "markers": [] },
            "codemod_vehicles_v1": valid_cv,
            "codemods": valid_codemods,
            "format": BODY_FORMAT,
            "game": {"format": "fnv.game.state/1", "marker": 99},
            "engine": engine
        });
        write(&p_bad_rf_cw, &header(), &[], &serde_json::to_vec(&bad_rf_cw_json).unwrap(), false).unwrap();
        let ((_, _, loaded_rf_cw), rf_cw_warnings) = capture_optional_section_warnings(|| {
            read_body::<SaveBody<serde_json::Value>>(&p_bad_rf_cw).unwrap()
        });
        assert!(loaded_rf_cw.runtime_forms_v1.is_none());
        assert!(loaded_rf_cw.codemod_world_v1.is_none());
        assert_eq!(loaded_rf_cw.codemod_vehicles_v1, Some(valid_cv.clone()));
        assert_eq!(loaded_rf_cw.game["marker"], 99);
        assert_eq!(rf_cw_warnings.len(), 2);
        assert!(rf_cw_warnings.iter().any(|w| w.contains("runtime_forms_v1")));
        assert!(rf_cw_warnings.iter().any(|w| w.contains("codemod_world_v1") && w.contains("version 77")));

        // 4. Explicit JSON null stays silent (no warning) and loads as None.
        let null_json = serde_json::json!({
            "format": BODY_FORMAT,
            "game": {"format": "fnv.game.state/1"},
            "engine": engine,
            "runtime_forms_v1": null,
            "codemod_world_v1": null,
            "codemod_vehicles_v1": null
        });
        let (loaded_null, null_warnings) = capture_optional_section_warnings(|| {
            serde_json::from_value::<SaveBody<serde_json::Value>>(null_json).unwrap()
        });
        assert!(loaded_null.runtime_forms_v1.is_none());
        assert!(loaded_null.codemod_world_v1.is_none());
        assert!(loaded_null.codemod_vehicles_v1.is_none());
        assert!(null_warnings.is_empty());

        // 4b. Raw optional JSON preservation: a syntactically valid number outside
        // f64 range (`1e400`) in a vehicle pose drops only that section on both the
        // ordinary `SaveBody` path and the reordered `RemappableSaveBody` path,
        // while base/sibling data and the Code Mods `u128` RNG word position
        // survive; an unknown extension member still loads.
        let big_word_pos: u128 = (1u128 << 67) + 907;
        let mut big_codemods = valid_codemods.clone();
        big_codemods.get_mut("good-mod").unwrap().rng.word_pos = big_word_pos;
        let cm_raw = serde_json::to_string(&big_codemods).unwrap();
        let rf_raw = serde_json::to_string(&valid_rf).unwrap();
        let eng_raw = serde_json::to_string(&engine).unwrap();
        let game_raw = r#"{"format":"fnv.game.state/1","marker":42}"#;
        let bad_veh_raw = r#"{"version":1,"vehicles":[{"mod_id":"good-mod","vehicle_key":"buggy","pos":[1e400,0.0,0.0],"rot":[0.0,0.0,0.0,1.0]}]}"#;
        for raw in [
            format!(
                r#"{{"codemod_vehicles_v1":{bad_veh_raw},"format":"{BODY_FORMAT}","game":{game_raw},"engine":{eng_raw},"codemods":{cm_raw},"runtime_forms_v1":{rf_raw}}}"#
            ),
            format!(
                r#"{{"format":"{BODY_FORMAT}","game":{game_raw},"engine":{eng_raw},"codemods":{cm_raw},"runtime_forms_v1":{rf_raw},"codemod_vehicles_v1":{bad_veh_raw}}}"#
            ),
        ] {
            let (loaded_raw, raw_warnings) = capture_optional_section_warnings(|| {
                serde_json::from_slice::<SaveBody<serde_json::Value>>(raw.as_bytes()).unwrap()
            });
            assert!(loaded_raw.codemod_vehicles_v1.is_none(), "1e400 pose must drop only the vehicle section");
            assert_eq!(loaded_raw.runtime_forms_v1, Some(valid_rf.clone()));
            assert_eq!(loaded_raw.codemods, big_codemods);
            assert_eq!(loaded_raw.game["marker"], 42);
            assert_eq!(raw_warnings.len(), 1);
            assert!(raw_warnings[0].contains("codemod_vehicles_v1"), "{raw_warnings:?}");

            let ((split_raw, (rf_split, _, cv_split)), split_warnings) =
                capture_optional_section_warnings(|| {
                    let mut s: RemappableSaveBody = serde_json::from_slice(raw.as_bytes()).unwrap();
                    let opts = s.decode_optional_sections();
                    (s, opts)
                });
            assert!(cv_split.is_none(), "reordered path must also drop the 1e400 vehicle section");
            assert_eq!(rf_split, Some(valid_rf.clone()));
            assert_eq!(split_raw.codemods, big_codemods);
            assert_eq!(split_warnings.len(), 1);
            assert!(split_warnings[0].contains("codemod_vehicles_v1"), "{split_warnings:?}");
        }
        let ext_veh_raw = r#"{"version":1,"future_extension":{"x":[1,2]},"vehicles":[{"mod_id":"good-mod","vehicle_key":"buggy","pos":[1.0,2.0,3.0],"rot":[0.0,0.0,0.0,1.0],"trunk_items":[{"item":15,"count":3}]}]}"#;
        let ext_raw = format!(
            r#"{{"format":"{BODY_FORMAT}","game":{game_raw},"engine":{eng_raw},"codemod_vehicles_v1":{ext_veh_raw}}}"#
        );
        let (loaded_ext, ext_warnings) = capture_optional_section_warnings(|| {
            serde_json::from_slice::<SaveBody<serde_json::Value>>(ext_raw.as_bytes()).unwrap()
        });
        assert_eq!(loaded_ext.codemod_vehicles_v1, Some(valid_cv.clone()));
        assert!(ext_warnings.is_empty(), "{ext_warnings:?}");

        // 5. Existing mandatory/base corruption remains an error.
        let p_bad_engine = path_of(&d, "bad-engine").unwrap();
        let bad_engine_json = serde_json::json!({
            "format": BODY_FORMAT,
            "game": {"format": "fnv.game.state/1"},
            "engine": "corrupt",
            "codemod_vehicles_v1": valid_cv
        });
        write(&p_bad_engine, &header(), &[], &serde_json::to_vec(&bad_engine_json).unwrap(), false).unwrap();
        assert!(read_body::<SaveBody<serde_json::Value>>(&p_bad_engine).is_err());

        let bad_syntax = br#"{"format":"nvf.save.body/1","game":{},"engine":{"format":"nvf.engine.state/1"},"codemod_world_v1":{"version":1"#;
        assert!(serde_json::from_slice::<SaveBody<serde_json::Value>>(bad_syntax).is_err());

        let _ = fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod codemod_tests;
