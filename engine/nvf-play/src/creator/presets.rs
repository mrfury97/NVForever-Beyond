//! Custom character face presets (`[design]`, issue #7867): save, list, load,
//! overwrite, and delete player-created appearances under `<NVFOREVER_HOME>/face-presets/`.
//!
//! Each preset is stored as versioned JSON (`schema = 1`) capturing every field of
//! [`fnv_game::chargen::Look`] with load-order-portable `(plugin, local_id)` form
//! references so presets remain valid when plugins move in the load order.

use fnv_actor::creator::{self, Catalogue};
use fnv_actor::records::FaceGen;
use fnv_game::chargen as rules;
use fnv_game::game::RaceMenu;
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Current on-disk preset schema version (`[design]`).
pub const PRESET_SCHEMA: u32 = 1;
/// Maximum display name length (`[design]`).
pub const MAX_PRESET_NAME_CHARS: usize = 48;
/// Upper bound on preset file size read from disk (`[design]`: 1 MiB).
pub const MAX_PRESET_BYTES: u64 = 1024 * 1024;
/// Subdirectory under `NVFOREVER_HOME` storing custom face presets (`[design]`).
pub const PRESETS_SUBDIR: &str = "face-presets";

/// Windows reserved device stems that must never be used as filenames (`[documented:
/// Microsoft, "Naming Files, Paths, and Namespaces"]`).
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6",
    "lpt7", "lpt8", "lpt9",
];

/// Folder holding custom face presets inside an NVForever home directory.
pub fn presets_dir(home: &Path) -> PathBuf {
    home.join(PRESETS_SUBDIR)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetError {
    EmptyName,
    InvalidName,
    TooLarge,
    Io(String),
    Json(String),
    UnsupportedSchema(u32),
    InvalidFaceGenLength,
    NonFiniteFloat,
    InvalidFormRef,
    MissingPlugins,
    UnknownPluginForm(FormId),
    MissingRace { plugin: String },
    WriteDenied(String),
    OutsideHome,
    SymlinkRejected,
    PresetMismatch,
}

impl PresetError {
    /// Concise, localized error reason suitable for inline creator status feedback.
    pub fn display_reason(&self) -> String {
        match self {
            PresetError::EmptyName => tr("Enter a preset name first.").to_string(),
            PresetError::InvalidName => tr("invalid preset name").to_string(),
            PresetError::TooLarge => tr("file is too large").to_string(),
            PresetError::Io(e) | PresetError::Json(e) | PresetError::WriteDenied(e) => e.clone(),
            PresetError::UnsupportedSchema(v) => trf("unsupported preset schema {version}", &[("version", v)]),
            PresetError::InvalidFaceGenLength => tr("invalid FaceGen array length").to_string(),
            PresetError::NonFiniteFloat => tr("non-finite FaceGen value").to_string(),
            PresetError::InvalidFormRef => tr("invalid form reference").to_string(),
            PresetError::MissingPlugins => tr("active plugin list unavailable").to_string(),
            PresetError::UnknownPluginForm(_) => tr("active plugin list unavailable").to_string(),
            PresetError::MissingRace { plugin } => trf("race from \"{plugin}\" is missing or unplayable", &[("plugin", plugin)]),
            PresetError::OutsideHome | PresetError::SymlinkRejected => tr("Preset folder unavailable.").to_string(),
            PresetError::PresetMismatch => tr("preset file changed on disk").to_string(),
        }
    }
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PresetError::EmptyName => write!(f, "empty preset name"),
            PresetError::InvalidName => write!(f, "invalid preset name"),
            PresetError::TooLarge => write!(f, "preset file exceeds {MAX_PRESET_BYTES} bytes"),
            PresetError::Io(e) => write!(f, "{e}"),
            PresetError::Json(e) => write!(f, "corrupt preset JSON: {e}"),
            PresetError::UnsupportedSchema(v) => write!(f, "unsupported preset schema {v}"),
            PresetError::InvalidFaceGenLength => write!(f, "invalid FaceGen array length"),
            PresetError::NonFiniteFloat => write!(f, "non-finite FaceGen value"),
            PresetError::InvalidFormRef => write!(f, "invalid form reference"),
            PresetError::MissingPlugins => write!(f, "active plugin list unavailable"),
            PresetError::UnknownPluginForm(id) => write!(f, "form {id} does not belong to a loaded plugin"),
            PresetError::MissingRace { plugin } => write!(f, "race from \"{plugin}\" is missing or unplayable"),
            PresetError::WriteDenied(e) => write!(f, "{e}"),
            PresetError::OutsideHome => write!(f, "preset path escapes NVForever home"),
            PresetError::SymlinkRejected => write!(f, "symlinks are not permitted in preset storage"),
            PresetError::PresetMismatch => write!(f, "preset file changed on disk"),
        }
    }
}

impl std::error::Error for PresetError {}

/// Load-order-portable reference to a form: plugin file name + 24-bit file-local FormID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableFormRef {
    pub plugin: String,
    pub local_id: u32,
}

impl Serialize for PortableFormRef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Repr<'a> {
            plugin: &'a str,
            local_id: String,
        }
        Repr { plugin: &self.plugin, local_id: format!("0x{:06X}", self.local_id & 0x00FF_FFFF) }.serialize(s)
    }
}

impl<'de> Deserialize<'de> for PortableFormRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum LocalIdRepr {
            Str(String),
            Num(u64),
        }
        #[derive(Deserialize)]
        struct Repr {
            plugin: String,
            local_id: LocalIdRepr,
        }
        let r = Repr::deserialize(d)?;
        let local_id = match r.local_id {
            LocalIdRepr::Str(s) => {
                let hex = s.trim();
                let hex = hex.strip_prefix("0x").or_else(|| hex.strip_prefix("0X")).unwrap_or(hex);
                if hex.is_empty() || hex.len() > 8 {
                    return Err(serde::de::Error::custom("invalid local_id hex"));
                }
                u32::from_str_radix(hex, 16).map_err(|_| serde::de::Error::custom("invalid local_id hex"))?
            }
            LocalIdRepr::Num(n) => u32::try_from(n).map_err(|_| serde::de::Error::custom("local_id out of range"))?,
        };
        if local_id > 0x00FF_FFFF {
            return Err(serde::de::Error::custom("local_id exceeds 24 bits"));
        }
        Ok(PortableFormRef { plugin: r.plugin, local_id })
    }
}

impl PortableFormRef {
    /// Encode a runtime global [`FormId`] using the active load order `plugins`.
    pub fn encode(id: FormId, plugins: &[String]) -> Result<Self, PresetError> {
        if plugins.is_empty() {
            return Err(PresetError::MissingPlugins);
        }
        if id.is_dynamic() {
            return Err(PresetError::UnknownPluginForm(id));
        }
        let idx = usize::from(id.plugin_index());
        let Some(plugin) = plugins.get(idx) else {
            return Err(PresetError::UnknownPluginForm(id));
        };
        Ok(PortableFormRef { plugin: plugin.clone(), local_id: id.0 & 0x00FF_FFFF })
    }

    /// Resolve back to a runtime global [`FormId`] in `plugins` (case-insensitive plugin match).
    pub fn decode(&self, plugins: &[String]) -> Option<FormId> {
        if !self.is_valid() {
            return None;
        }
        let idx = plugins.iter().position(|p| p.eq_ignore_ascii_case(&self.plugin))?;
        let idx = u8::try_from(idx).ok().filter(|&i| i < 0xFF)?;
        Some(FormId((u32::from(idx) << 24) | (self.local_id & 0x00FF_FFFF)))
    }

    fn is_valid(&self) -> bool {
        let p = self.plugin.trim();
        !p.is_empty()
            && self.local_id <= 0x00FF_FFFF
            && !p.contains('/')
            && !p.contains('\\')
            && !p.contains("..")
            && !p.chars().any(char::is_control)
    }
}

/// Serialized [`fnv_game::chargen::Look`] with load-order-portable form references.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortableLook {
    pub race: PortableFormRef,
    pub female: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hair: Option<PortableFormRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hair_color: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eyes: Option<PortableFormRef>,
    #[serde(default)]
    pub head_parts: Vec<PortableFormRef>,
    pub fggs: Vec<f32>,
    pub fgga: Vec<f32>,
    pub fgts: Vec<f32>,
}

/// Versioned JSON file format for a saved custom face preset (`schema = 1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacePresetFile {
    pub schema: u32,
    pub name: String,
    pub look: PortableLook,
}

/// A validated saved preset discovered on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetEntry {
    pub name: String,
    pub path: PathBuf,
    pub file: FacePresetFile,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaveOutcome {
    pub entry: PresetEntry,
    pub overwrote: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPreset {
    pub name: String,
    pub look: fnv_actor::Look,
    pub warnings: Vec<String>,
}

/// Validate a player-supplied preset display name.
pub fn validate_display_name(raw: &str) -> Result<String, PresetError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PresetError::EmptyName);
    }
    if trimmed.chars().count() > MAX_PRESET_NAME_CHARS
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err(PresetError::InvalidName);
    }
    Ok(trimmed.to_string())
}

fn is_windows_device_name(stem: &str) -> bool {
    let before_dot = stem.split('.').next().unwrap_or(stem);
    DEVICE_NAMES.iter().any(|d| d.eq_ignore_ascii_case(before_dot))
}

/// Convert a validated display name into a safe lowercase ASCII filename stem (without `.json`),
/// rejecting path traversal / control characters / empty names and neutralizing Windows device
/// names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`9`, `LPT1`–`9`).
pub fn sanitize_filename_stem(name: &str) -> Result<String, PresetError> {
    let clean = validate_display_name(name)?;
    let mut slug = String::with_capacity(clean.len());
    let mut last_dash = true;
    for ch in clean.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with(['-', '.', ' ']) {
        slug.pop();
    }
    while slug.starts_with(['-', '.', ' ']) {
        slug.remove(0);
    }
    if slug.is_empty() {
        slug = "preset".to_string();
    }
    if is_windows_device_name(&slug) {
        slug = format!("preset-{slug}");
    }
    if slug.len() > MAX_PRESET_NAME_CHARS {
        slug.truncate(MAX_PRESET_NAME_CHARS);
        while slug.ends_with(['-', '.', ' ']) {
            slug.pop();
        }
        if slug.is_empty() || is_windows_device_name(&slug) {
            slug = "preset".to_string();
        }
    }
    Ok(slug)
}

/// Validate a parsed preset file before using any of its contents.
pub fn validate_preset_file(file: &FacePresetFile) -> Result<(), PresetError> {
    if file.schema != PRESET_SCHEMA {
        return Err(PresetError::UnsupportedSchema(file.schema));
    }
    validate_display_name(&file.name)?;
    if !file.look.race.is_valid()
        || file.look.hair.as_ref().is_some_and(|h| !h.is_valid())
        || file.look.eyes.as_ref().is_some_and(|e| !e.is_valid())
        || file.look.head_parts.iter().any(|p| !p.is_valid())
    {
        return Err(PresetError::InvalidFormRef);
    }
    if file.look.fggs.len() != 50 || file.look.fgga.len() != 30 || file.look.fgts.len() != 50 {
        return Err(PresetError::InvalidFaceGenLength);
    }
    if !file.look.fggs.iter().chain(&file.look.fgga).chain(&file.look.fgts).all(|x| x.is_finite()) {
        return Err(PresetError::NonFiniteFloat);
    }
    Ok(())
}

/// Encode a [`rules::Look`] into portable form references using `plugins`.
pub fn encode_look(look: &rules::Look, plugins: &[String]) -> Result<PortableLook, PresetError> {
    let pad_finite = |src: &[f32], len: usize| -> Result<Vec<f32>, PresetError> {
        if src.len() > len {
            return Err(PresetError::InvalidFaceGenLength);
        }
        if !src.iter().all(|x| x.is_finite()) {
            return Err(PresetError::NonFiniteFloat);
        }
        Ok((0..len).map(|i| src.get(i).copied().unwrap_or(0.0)).collect())
    };
    let race = PortableFormRef::encode(look.race, plugins)?;
    let hair = look.hair.map(|h| PortableFormRef::encode(h, plugins)).transpose()?;
    let eyes = look.eyes.map(|e| PortableFormRef::encode(e, plugins)).transpose()?;
    let head_parts = look.head_parts.iter().map(|&p| PortableFormRef::encode(p, plugins)).collect::<Result<Vec<_>, _>>()?;
    Ok(PortableLook {
        race,
        female: look.female,
        hair,
        hair_color: look.hair_color,
        eyes,
        head_parts,
        fggs: pad_finite(&look.fggs, 50)?,
        fgga: pad_finite(&look.fgga, 30)?,
        fgts: pad_finite(&look.fgts, 50)?,
    })
}

/// Parse and validate one non-symlink regular preset JSON file from disk.
pub fn load_preset_file(path: &Path) -> Result<FacePresetFile, PresetError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| PresetError::Io(e.to_string()))?;
    if meta.file_type().is_symlink() {
        return Err(PresetError::SymlinkRejected);
    }
    if !meta.file_type().is_file() {
        return Err(PresetError::Io("preset path is not a regular file".into()));
    }
    if meta.len() > MAX_PRESET_BYTES {
        return Err(PresetError::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(|e| PresetError::Io(e.to_string()))?;
    let file: FacePresetFile = serde_json::from_slice(&bytes).map_err(|e| PresetError::Json(e.to_string()))?;
    validate_preset_file(&file)?;
    Ok(file)
}

fn has_parent_component(path: &Path) -> bool {
    path.components().any(|c| matches!(c, std::path::Component::ParentDir))
}

fn path_eq(a: &Path, b: &Path) -> bool {
    a.components().eq(b.components())
}

/// Collect path prefixes strictly below `home_root` (or `canon_home`), from shallowest to
/// deepest, returning `Err(PresetError::OutsideHome)` if `target` is not lexically under
/// either anchor.
fn components_below_home<'a>(home_root: &Path, canon_home: &Path, target: &'a Path) -> Result<Vec<&'a Path>, PresetError> {
    let mut below: Vec<&'a Path> = Vec::new();
    let mut cur = target;
    while !path_eq(cur, home_root) && !path_eq(cur, canon_home) {
        below.push(cur);
        let Some(parent) = cur.parent() else {
            return Err(PresetError::OutsideHome);
        };
        if parent.as_os_str().is_empty() {
            return Err(PresetError::OutsideHome);
        }
        cur = parent;
    }
    below.reverse();
    Ok(below)
}

/// Verify that `dir` resolves strictly inside `home_root` without traversing symlinks
/// or `..` segments inside `home_root`. Ancestors of `home_root` (e.g. `/home -> /var/home`
/// or a junctioned parent) are allowed; symlinks strictly inside `home_root` are rejected.
/// When `create` is `true`, creates `home_root` and `dir` only after validating each
/// existing component below `home_root` stays inside canonical `home_root`.
pub fn verified_presets_dir(home_root: &Path, dir: &Path, create: bool) -> Result<(PathBuf, PathBuf), PresetError> {
    if has_parent_component(home_root) || has_parent_component(dir) {
        return Err(PresetError::OutsideHome);
    }

    let canon_home = match std::fs::symlink_metadata(home_root) {
        Ok(link_meta) => {
            let meta = if link_meta.file_type().is_symlink() {
                match std::fs::metadata(home_root) {
                    Ok(target_meta) => target_meta,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(PresetError::SymlinkRejected);
                    }
                    Err(e) => return Err(PresetError::Io(e.to_string())),
                }
            } else {
                link_meta
            };
            if !meta.file_type().is_dir() {
                return Err(PresetError::OutsideHome);
            }
            std::fs::canonicalize(home_root).map_err(|e| PresetError::Io(e.to_string()))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && create => {
            fnv_install::guard_write(home_root, None).map_err(|e| PresetError::WriteDenied(e.to_string()))?;
            std::fs::create_dir_all(home_root).map_err(|e| PresetError::Io(e.to_string()))?;
            let meta = std::fs::metadata(home_root).map_err(|e| PresetError::Io(e.to_string()))?;
            if !meta.file_type().is_dir() {
                return Err(PresetError::OutsideHome);
            }
            std::fs::canonicalize(home_root).map_err(|e| PresetError::Io(e.to_string()))?
        }
        Err(e) => return Err(PresetError::Io(e.to_string())),
    };

    // Walk up from `dir` only to `home_root` (or `canon_home`), checking every
    // component strictly inside `home_root` so symlinks above `home_root` are not
    // rejected while symlinks inside `home_root` always are.
    for component in components_below_home(home_root, &canon_home, dir)? {
        match std::fs::symlink_metadata(component) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(PresetError::SymlinkRejected);
                }
                if !meta.file_type().is_dir() {
                    return Err(PresetError::OutsideHome);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Err(PresetError::Io("preset folder does not exist".into()));
                }
                fnv_install::guard_write(component, None).map_err(|e| PresetError::WriteDenied(e.to_string()))?;
                match std::fs::create_dir(component) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(PresetError::Io(e.to_string())),
                }
                let created_meta = std::fs::symlink_metadata(component).map_err(|e| PresetError::Io(e.to_string()))?;
                if created_meta.file_type().is_symlink() {
                    return Err(PresetError::SymlinkRejected);
                }
                if !created_meta.file_type().is_dir() {
                    return Err(PresetError::OutsideHome);
                }
            }
            Err(e) => return Err(PresetError::Io(e.to_string())),
        }
    }

    let canon_dir = std::fs::canonicalize(dir).map_err(|e| PresetError::Io(e.to_string()))?;
    if !canon_dir.starts_with(&canon_home) {
        return Err(PresetError::OutsideHome);
    }

    Ok((canon_home, canon_dir))
}

/// List all valid custom face presets in `dir` (verified inside `home_root`), sorted
/// case-insensitively by display name. Symlinks, escapes, and corrupt files are skipped.
pub fn list_presets_in(home_root: &Path, dir: &Path) -> Vec<PresetEntry> {
    let (_, canon_dir) = match verified_presets_dir(home_root, dir, false) {
        Ok(pair) => pair,
        Err(PresetError::Io(_)) => return Vec::new(),
        Err(e) => {
            bevy::prelude::warn!("face presets: refusing {}: {e}", dir.display());
            return Vec::new();
        }
    };
    let Ok(rd) = std::fs::read_dir(&canon_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))
                && std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
                && std::fs::canonicalize(p).is_ok_and(|c| c.parent() == Some(canon_dir.as_path()) && c.starts_with(&canon_dir))
        })
        .collect();
    paths.sort();
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for path in paths {
        match load_preset_file(&path) {
            Ok(file) => {
                let key = file.name.to_ascii_lowercase();
                if !seen.insert(key) {
                    bevy::prelude::warn!("face presets: skipping duplicate preset name {:?} at {}", file.name, path.display());
                    continue;
                }
                let name = file.name.clone();
                out.push(PresetEntry { name, path, file });
            }
            Err(e) => {
                bevy::prelude::warn!("face presets: skipping {}: {e}", path.display());
            }
        }
    }
    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()).then_with(|| a.path.cmp(&b.path)));
    out
}

fn ensure_safe_child(home_root: &Path, dir: &Path, path: &Path, must_exist: bool) -> Result<(PathBuf, PathBuf), PresetError> {
    if has_parent_component(path) {
        return Err(PresetError::OutsideHome);
    }
    let (canon_home, canon_dir) = verified_presets_dir(home_root, dir, !must_exist)?;
    let Some(parent) = path.parent() else {
        return Err(PresetError::InvalidName);
    };
    let same_lexical_parent = if path_eq(parent, dir) || path_eq(parent, &canon_dir) {
        true
    } else {
        for component in components_below_home(home_root, &canon_home, parent)? {
            let meta = std::fs::symlink_metadata(component).map_err(|e| PresetError::Io(e.to_string()))?;
            if meta.file_type().is_symlink() {
                return Err(PresetError::SymlinkRejected);
            }
            if !meta.file_type().is_dir() {
                return Err(PresetError::InvalidName);
            }
        }
        std::fs::canonicalize(parent).ok().as_ref() == Some(&canon_dir)
    };
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return Err(PresetError::InvalidName);
    };
    let ext_ok = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if !same_lexical_parent || !ext_ok || stem.is_empty() || is_windows_device_name(stem) {
        return Err(PresetError::InvalidName);
    }
    let target_name = path.file_name().ok_or(PresetError::InvalidName)?;
    let verified_target = match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(PresetError::SymlinkRejected);
            }
            if !meta.file_type().is_file() {
                return Err(PresetError::InvalidName);
            }
            let canon_file = std::fs::canonicalize(path).map_err(|e| PresetError::Io(e.to_string()))?;
            if canon_file.parent() != Some(canon_dir.as_path()) || !canon_file.starts_with(&canon_dir) {
                return Err(PresetError::OutsideHome);
            }
            canon_file
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !must_exist => canon_dir.join(target_name),
        Err(e) => return Err(PresetError::Io(e.to_string())),
    };
    fnv_install::guard_write(&verified_target, None).map_err(|e| PresetError::WriteDenied(e.to_string()))?;
    Ok((canon_dir, verified_target))
}

/// Save (or overwrite by display name) a custom face preset atomically in `dir`
/// (verified inside `home_root`).
pub fn save_preset_in(home_root: &Path, dir: &Path, name: &str, look: &rules::Look, plugins: &[String]) -> Result<SaveOutcome, PresetError> {
    let clean_name = validate_display_name(name)?;
    let portable = encode_look(look, plugins)?;
    let file = FacePresetFile { schema: PRESET_SCHEMA, name: clean_name.clone(), look: portable };
    validate_preset_file(&file)?;

    let (_, canon_dir) = verified_presets_dir(home_root, dir, true)?;
    let existing = list_presets_in(home_root, &canon_dir);
    let (target_path, overwrote) = if let Some(prev) = existing.iter().find(|e| e.name.eq_ignore_ascii_case(&clean_name)) {
        (prev.path.clone(), true)
    } else {
        let stem = sanitize_filename_stem(&clean_name)?;
        let mut candidate = canon_dir.join(format!("{stem}.json"));
        let mut n = 2usize;
        while std::fs::symlink_metadata(&candidate).is_ok() {
            candidate = canon_dir.join(format!("{stem}-{n}.json"));
            n += 1;
        }
        (candidate, false)
    };
    let (canon_dir, verified_target) = ensure_safe_child(home_root, &canon_dir, &target_path, false)?;

    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| PresetError::Json(e.to_string()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(&canon_dir).map_err(|e| PresetError::Io(e.to_string()))?;
    tmp.write_all(&bytes).map_err(|e| PresetError::Io(e.to_string()))?;
    tmp.write_all(b"\n").map_err(|e| PresetError::Io(e.to_string()))?;
    tmp.flush().map_err(|e| PresetError::Io(e.to_string()))?;
    tmp.as_file().sync_all().map_err(|e| PresetError::Io(e.to_string()))?;
    tmp.persist(&verified_target).map_err(|e| PresetError::Io(e.error.to_string()))?;

    Ok(SaveOutcome { entry: PresetEntry { name: clean_name, path: verified_target, file }, overwrote })
}

/// Parse and validate one preset JSON file inside `dir` (verified inside `home_root`)
/// after confirming canonical containment and non-symlink regular file status.
pub fn load_preset_in(home_root: &Path, dir: &Path, path: &Path) -> Result<FacePresetFile, PresetError> {
    let (_, verified_target) = ensure_safe_child(home_root, dir, path, true)?;
    load_preset_file(&verified_target)
}

/// Delete a preset file safely inside `dir` (verified inside `home_root`) only after
/// re-verifying containment, non-symlink regular file status, schema `1`, and exact
/// `expected_name` match on disk.
pub fn delete_preset_in(home_root: &Path, dir: &Path, path: &Path, expected_name: &str) -> Result<(), PresetError> {
    let (_, verified_target) = ensure_safe_child(home_root, dir, path, true)?;
    let on_disk = load_preset_file(&verified_target).map_err(|e| match e {
        PresetError::Io(_) | PresetError::SymlinkRejected | PresetError::OutsideHome | PresetError::WriteDenied(_) => e,
        _ => PresetError::PresetMismatch,
    })?;
    if on_disk.schema != PRESET_SCHEMA || on_disk.name != expected_name {
        return Err(PresetError::PresetMismatch);
    }
    std::fs::remove_file(&verified_target).map_err(|e| PresetError::Io(e.to_string()))
}

/// Resolve a validated preset file into a runtime [`fnv_actor::Look`] for the current
/// load order and creator catalogue, falling back gracefully for missing optional parts
/// while refusing missing/unplayable races without modifying `current`.
pub fn resolve_preset_look(
    file: &FacePresetFile,
    plugins: &[String],
    catalogue: &Catalogue,
    current: &fnv_actor::Look,
    kind: RaceMenu,
    female_beards: bool,
) -> Result<ResolvedPreset, PresetError> {
    validate_preset_file(file)?;
    let race_id = file.look.race.decode(plugins).and_then(|id| catalogue.race(id).map(|_| id));
    let Some(saved_race_id) = race_id else {
        return Err(PresetError::MissingRace { plugin: file.look.race.plugin.clone() });
    };

    let widen = |v: &[f32]| v.iter().map(|&x| f64::from(x)).collect::<Vec<f64>>();
    let facegen = FaceGen { fggs: widen(&file.look.fggs), fgga: widen(&file.look.fgga), fgts: widen(&file.look.fgts) };
    let mut warnings = Vec::new();

    if kind == RaceMenu::Surgeon {
        // Plastic surgeon edits face, eyes, and brows only; race, sex, hair, hair colour,
        // and beard remain as the player currently has them.
        let mut out = current.clone();
        out.facegen = facegen;
        let sex = usize::from(out.female);
        if let Some(race) = catalogue.race(out.race) {
            if let Some(eye_ref) = &file.look.eyes {
                match eye_ref.decode(plugins).filter(|id| race.eyes[sex].iter().any(|c| c.id == *id)) {
                    Some(id) => out.eyes = Some(id),
                    None => {
                        out.eyes = race.eyes[sex].first().map(|c| c.id);
                        warnings.push(tr("missing eyes replaced with default").to_string());
                    }
                }
            }
        }
        let mut missing_part = false;
        let mut resolved_brow = None;
        for part_ref in &file.look.head_parts {
            let Some(id) = part_ref.decode(plugins) else {
                missing_part = true;
                continue;
            };
            if catalogue.brows.iter().any(|c| c.id == id) {
                if resolved_brow.is_none() {
                    resolved_brow = Some(id);
                }
            } else if !catalogue.facial_hair.iter().any(|c| c.id == id) {
                missing_part = true;
            }
        }
        creator::set_part(&mut out, &catalogue.brows, resolved_brow);
        if missing_part {
            warnings.push(tr("missing head parts omitted").to_string());
        }
        return Ok(ResolvedPreset { name: file.name.clone(), look: out, warnings });
    }

    let female = file.look.female;
    let sex = usize::from(female);
    let race = catalogue.race(saved_race_id).expect("checked above");

    let hair = match &file.look.hair {
        None => None,
        Some(hair_ref) => match hair_ref.decode(plugins).filter(|id| race.hairs[sex].iter().any(|c| c.id == *id)) {
            Some(id) => Some(id),
            None => {
                warnings.push(tr("missing hair replaced with default").to_string());
                race.default_hair[sex].filter(|d| race.hairs[sex].iter().any(|c| c.id == *d)).or_else(|| race.hairs[sex].first().map(|c| c.id))
            }
        },
    };

    let eyes = match &file.look.eyes {
        None => None,
        Some(eye_ref) => match eye_ref.decode(plugins).filter(|id| race.eyes[sex].iter().any(|c| c.id == *id)) {
            Some(id) => Some(id),
            None => {
                warnings.push(tr("missing eyes replaced with default").to_string());
                race.eyes[sex].first().map(|c| c.id)
            }
        },
    };

    let mut head_parts = Vec::new();
    let mut missing_part = false;
    let mut beard_omitted = false;
    for part_ref in &file.look.head_parts {
        let Some(id) = part_ref.decode(plugins) else {
            missing_part = true;
            continue;
        };
        let is_brow = catalogue.brows.iter().any(|c| c.id == id);
        let is_beard = catalogue.facial_hair.iter().any(|c| c.id == id);
        if is_beard && female && !female_beards {
            beard_omitted = true;
            continue;
        }
        if is_brow || is_beard {
            if !head_parts.contains(&id) {
                head_parts.push(id);
            }
        } else {
            missing_part = true;
        }
    }
    if missing_part {
        warnings.push(tr("missing head parts omitted").to_string());
    }
    if beard_omitted {
        warnings.push(tr("facial hair omitted").to_string());
    }

    Ok(ResolvedPreset {
        name: file.name.clone(),
        look: fnv_actor::Look { race: saved_race_id, female, hair, hair_color: file.look.hair_color, eyes, head_parts, facegen },
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_actor::creator::{Choice, RaceChoice};

    fn test_plugins() -> Vec<String> {
        vec!["FalloutNV.esm".into(), "DeadMoney.esm".into(), "HairPack.esp".into()]
    }

    fn test_catalogue() -> Catalogue {
        let ch = |id: u32, name: &str| Choice { id: FormId(id), name: name.into() };
        Catalogue {
            races: vec![RaceChoice {
                id: FormId(0x0000_0019),
                name: "Caucasian".into(),
                edid: "Caucasian".into(),
                hairs: [vec![ch(0x0000_0100, "Short"), ch(0x0200_0200, "ModHair")], vec![ch(0x0000_0101, "Bun")]],
                eyes: [vec![ch(0x0000_0300, "Blue"), ch(0x0200_0301, "Amber")], vec![ch(0x0000_0300, "Blue")]],
                default_hair: [Some(FormId(0x0000_0100)), Some(FormId(0x0000_0101))],
                older: None,
                facegen: [None, None],
            }],
            facial_hair: vec![ch(0x0000_0400, "Goatee"), ch(0x0200_0401, "ModBeard")],
            brows: vec![ch(0x0000_0500, "EyebrowM"), ch(0x0200_0501, "ModBrow")],
            hair_colours: vec![([75, 50, 24], 1)],
            faces: Vec::new(),
        }
    }

    fn sample_look() -> rules::Look {
        rules::Look {
            race: FormId(0x0000_0019),
            female: false,
            hair: Some(FormId(0x0200_0200)),
            hair_color: Some([120, 80, 40]),
            eyes: Some(FormId(0x0200_0301)),
            head_parts: vec![FormId(0x0000_0500), FormId(0x0200_0401)],
            fggs: (0..50).map(|i| i as f32 * 0.02 - 0.5).collect(),
            fgga: (0..30).map(|i| i as f32 * 0.01 - 0.1).collect(),
            fgts: (0..50).map(|i| i as f32 * -0.02 + 0.4).collect(),
        }
    }

    #[test]
    fn round_trip_save_list_load_overwrite_and_delete() {
        let home = tempfile::tempdir().unwrap();
        let dir = presets_dir(home.path());
        let plugins = test_plugins();
        let cat = test_catalogue();
        let look = sample_look();

        let saved = save_preset_in(home.path(), &dir, "Desert Ranger", &look, &plugins).unwrap();
        assert!(!saved.overwrote);
        assert_eq!(saved.entry.name, "Desert Ranger");
        assert!(saved.entry.path.exists());
        assert!(saved.entry.path.starts_with(std::fs::canonicalize(&dir).unwrap()));

        let listed = list_presets_in(home.path(), &dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Desert Ranger");

        let current = fnv_actor::Look {
            race: FormId(0x0000_0019),
            female: true,
            hair: None,
            hair_color: None,
            eyes: None,
            head_parts: vec![],
            facegen: fnv_actor::creator::full(&FaceGen::default()),
        };
        let loaded_file = load_preset_file(&listed[0].path).unwrap();
        let resolved = resolve_preset_look(&loaded_file, &plugins, &cat, &current, RaceMenu::Creator, false).unwrap();
        assert!(resolved.warnings.is_empty(), "{:?}", resolved.warnings);
        assert_eq!(resolved.look.race, look.race);
        assert_eq!(resolved.look.female, look.female);
        assert_eq!(resolved.look.hair, look.hair);
        assert_eq!(resolved.look.hair_color, look.hair_color);
        assert_eq!(resolved.look.eyes, look.eyes);
        assert_eq!(resolved.look.head_parts, look.head_parts);
        for (a, b) in resolved.look.facegen.fggs.iter().zip(&look.fggs) {
            assert!((*a - f64::from(*b)).abs() < 1e-6);
        }

        // Overwrite by display name (case-insensitive) updates the same file.
        let mut modified = look.clone();
        modified.hair_color = Some([10, 20, 30]);
        let overwritten = save_preset_in(home.path(), &dir, "desert ranger", &modified, &plugins).unwrap();
        assert!(overwritten.overwrote);
        assert_eq!(overwritten.entry.path, saved.entry.path);
        assert_eq!(list_presets_in(home.path(), &dir).len(), 1);
        assert_eq!(load_preset_file(&overwritten.entry.path).unwrap().look.hair_color, Some([10, 20, 30]));

        // Delete removes cleanly when verified against expected name.
        delete_preset_in(home.path(), &dir, &overwritten.entry.path, "desert ranger").unwrap();
        assert!(list_presets_in(home.path(), &dir).is_empty());
    }

    #[test]
    fn load_order_remapping_resolves_moved_plugin_index() {
        let home = tempfile::tempdir().unwrap();
        let dir = presets_dir(home.path());
        let saved_plugins = vec!["FalloutNV.esm".into(), "DeadMoney.esm".into(), "HairPack.esp".into()];
        let look = sample_look(); // HairPack.esp at index 0x02
        let saved = save_preset_in(home.path(), &dir, "Moved Mod", &look, &saved_plugins).unwrap();

        // Now HairPack.esp moved from index 0x02 to index 0x05!
        let new_plugins = vec![
            "FalloutNV.esm".into(),
            "DeadMoney.esm".into(),
            "HonestHearts.esm".into(),
            "OldWorldBlues.esm".into(),
            "LonesomeRoad.esm".into(),
            "hairpack.esp".into(), // index 0x05, case-insensitive
        ];
        let mut cat = test_catalogue();
        cat.races[0].hairs[0][1].id = FormId(0x0500_0200);
        cat.races[0].eyes[0][1].id = FormId(0x0500_0301);
        cat.facial_hair[1].id = FormId(0x0500_0401);

        let current = fnv_actor::Look {
            race: FormId(0x0000_0019),
            female: false,
            hair: None,
            hair_color: None,
            eyes: None,
            head_parts: vec![],
            facegen: fnv_actor::creator::full(&FaceGen::default()),
        };
        let resolved = resolve_preset_look(&saved.entry.file, &new_plugins, &cat, &current, RaceMenu::Creator, false).unwrap();
        assert!(resolved.warnings.is_empty(), "{:?}", resolved.warnings);
        assert_eq!(resolved.look.hair, Some(FormId(0x0500_0200)));
        assert_eq!(resolved.look.eyes, Some(FormId(0x0500_0301)));
        assert_eq!(resolved.look.head_parts, vec![FormId(0x0000_0500), FormId(0x0500_0401)]);
    }

    #[test]
    fn missing_optional_parts_fall_back_and_missing_race_refuses_cleanly() {
        let home = tempfile::tempdir().unwrap();
        let dir = presets_dir(home.path());
        let plugins = test_plugins();
        let look = sample_look();
        let saved = save_preset_in(home.path(), &dir, "Modded Look", &look, &plugins).unwrap();

        // Unload HairPack.esp: hair, eyes, and mod beard from HairPack.esp are missing,
        // while FalloutNV.esm race and EyebrowM remain.
        let vanilla_only = vec!["FalloutNV.esm".into()];
        let cat = test_catalogue();
        let current = fnv_actor::Look {
            race: FormId(0x0000_0019),
            female: false,
            hair: Some(FormId(0x0000_0100)),
            hair_color: Some([1, 2, 3]),
            eyes: Some(FormId(0x0000_0300)),
            head_parts: vec![],
            facegen: fnv_actor::creator::full(&FaceGen::default()),
        };

        let resolved = resolve_preset_look(&saved.entry.file, &vanilla_only, &cat, &current, RaceMenu::Creator, false).unwrap();
        assert_eq!(resolved.look.hair, Some(FormId(0x0000_0100)), "falls back to race default hair");
        assert_eq!(resolved.look.eyes, Some(FormId(0x0000_0300)), "falls back to race first eyes");
        assert_eq!(resolved.look.head_parts, vec![FormId(0x0000_0500)], "missing mod beard omitted, valid brow kept");
        assert_eq!(resolved.warnings.len(), 3, "{:?}", resolved.warnings);

        // Missing or unplayable race refuses cleanly.
        let mut custom_race_file = saved.entry.file.clone();
        custom_race_file.look.race = PortableFormRef { plugin: "DeletedRaceMod.esp".into(), local_id: 0x0000_1234 };
        let err = resolve_preset_look(&custom_race_file, &vanilla_only, &cat, &current, RaceMenu::Creator, false).unwrap_err();
        assert!(matches!(err, PresetError::MissingRace { .. }));

        // Race present in plugin list but not playable in catalogue also refuses cleanly.
        let mut unplayable_race_file = saved.entry.file.clone();
        unplayable_race_file.look.race = PortableFormRef { plugin: "FalloutNV.esm".into(), local_id: 0x0009_9999 };
        let err = resolve_preset_look(&unplayable_race_file, &vanilla_only, &cat, &current, RaceMenu::Creator, false).unwrap_err();
        assert!(matches!(err, PresetError::MissingRace { .. }));
    }

    #[test]
    fn corrupt_json_wrong_schema_bad_lengths_and_non_finite_floats_are_rejected() {
        let home = tempfile::tempdir().unwrap();
        let dir = presets_dir(home.path());
        let plugins = test_plugins();
        let saved = save_preset_in(home.path(), &dir, "Valid", &sample_look(), &plugins).unwrap();

        // Corrupt JSON.
        let corrupt = dir.join("corrupt.json");
        std::fs::write(&corrupt, b"{not valid json").unwrap();
        assert!(matches!(load_preset_file(&corrupt), Err(PresetError::Json(_))));

        // Wrong schema.
        let mut bad_schema = saved.entry.file.clone();
        bad_schema.schema = 99;
        let schema_path = dir.join("schema.json");
        std::fs::write(&schema_path, serde_json::to_vec(&bad_schema).unwrap()).unwrap();
        assert!(matches!(load_preset_file(&schema_path), Err(PresetError::UnsupportedSchema(99))));

        // Bad FaceGen length.
        let mut bad_len = saved.entry.file.clone();
        bad_len.look.fggs.pop();
        let len_path = dir.join("badlen.json");
        std::fs::write(&len_path, serde_json::to_vec(&bad_len).unwrap()).unwrap();
        assert!(matches!(load_preset_file(&len_path), Err(PresetError::InvalidFaceGenLength)));

        // Non-finite float (1e50 parses as f32::INFINITY in JSON).
        let mut json_val: serde_json::Value = serde_json::from_slice(&std::fs::read(&saved.entry.path).unwrap()).unwrap();
        json_val["look"]["fgts"][0] = serde_json::json!(1e50_f64);
        let inf_path = dir.join("inf.json");
        std::fs::write(&inf_path, serde_json::to_vec(&json_val).unwrap()).unwrap();
        assert!(matches!(load_preset_file(&inf_path), Err(PresetError::NonFiniteFloat)));

        // NaN literal fails JSON parse.
        let nan_path = dir.join("nan.json");
        let text = std::fs::read_to_string(&saved.entry.path).unwrap().replacen("0.4", "NaN", 1);
        std::fs::write(&nan_path, text).unwrap();
        assert!(load_preset_file(&nan_path).is_err());

        // list_presets_in skips all broken files and still returns the valid one.
        let listed = list_presets_in(home.path(), &dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Valid");
    }

    #[test]
    fn name_sanitization_blocks_traversal_empty_control_and_windows_device_names() {
        for bad in ["", "   ", ".", "..", "../evil", "a/b", r"a\b", "bad\0name", "bad\nname"] {
            assert!(sanitize_filename_stem(bad).is_err(), "expected {bad:?} to be rejected");
        }
        for dev in ["CON", "prn", "Aux", "NUL", "com1", "COM9", "lpt1", "LPT9"] {
            let slug = sanitize_filename_stem(dev).unwrap();
            assert!(!is_windows_device_name(&slug), "device name {dev} produced unsafe slug {slug}");
            assert!(slug.starts_with("preset-"));
        }

        // Saving under reserved device names and distinct colliding names succeeds safely inside dir.
        let home = tempfile::tempdir().unwrap();
        let dir = presets_dir(home.path());
        let plugins = test_plugins();
        let look = sample_look();
        let con = save_preset_in(home.path(), &dir, "CON", &look, &plugins).unwrap();
        assert_eq!(con.entry.path.file_name().and_then(|n| n.to_str()), Some("preset-con.json"));

        // Distinct display names that sanitize to the same slug do not clobber each other.
        let a = save_preset_in(home.path(), &dir, "Face #1", &look, &plugins).unwrap();
        let b = save_preset_in(home.path(), &dir, "Face @1", &look, &plugins).unwrap();
        assert_ne!(a.entry.path, b.entry.path);
        assert_eq!(list_presets_in(home.path(), &dir).len(), 3);
    }

    #[test]
    fn containment_and_symlink_boundaries_reject_escapes() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let plugins = test_plugins();
        let look = sample_look();

        // Directory outside home_root is rejected on save, list, and delete.
        let outside_dir = presets_dir(outside.path());
        assert!(matches!(save_preset_in(home.path(), &outside_dir, "Escape", &look, &plugins), Err(PresetError::OutsideHome)));
        let traversal_dir = home.path().join("..").join("outside");
        assert!(matches!(save_preset_in(home.path(), &traversal_dir, "Escape", &look, &plugins), Err(PresetError::OutsideHome)));

        let saved_outside = save_preset_in(outside.path(), &outside_dir, "Outside", &look, &plugins).unwrap();
        assert!(list_presets_in(home.path(), &outside_dir).is_empty());
        assert!(matches!(
            load_preset_in(home.path(), &outside_dir, &saved_outside.entry.path),
            Err(PresetError::OutsideHome)
        ));
        assert!(matches!(
            delete_preset_in(home.path(), &outside_dir, &saved_outside.entry.path, "Outside"),
            Err(PresetError::OutsideHome)
        ));
        assert!(saved_outside.entry.path.exists(), "outside file must not be deleted");

        // Symlinked target file or symlinked presets directory is rejected when OS allows symlinks.
        let dir = presets_dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        let link_file = dir.join("linked.json");
        #[cfg(windows)]
        let link_res = std::os::windows::fs::symlink_file(&saved_outside.entry.path, &link_file);
        #[cfg(unix)]
        let link_res = std::os::unix::fs::symlink(&saved_outside.entry.path, &link_file);
        if link_res.is_ok() {
            assert!(matches!(load_preset_file(&link_file), Err(PresetError::SymlinkRejected)));
            assert!(matches!(load_preset_in(home.path(), &dir, &link_file), Err(PresetError::SymlinkRejected)));
            assert!(list_presets_in(home.path(), &dir).is_empty());
            assert!(matches!(
                delete_preset_in(home.path(), &dir, &link_file, "Outside"),
                Err(PresetError::SymlinkRejected)
            ));
            assert!(saved_outside.entry.path.exists(), "symlink target must remain intact");
        }

        let symlink_home = tempfile::tempdir().unwrap();
        let symlink_dir = presets_dir(symlink_home.path());
        #[cfg(windows)]
        let dir_link_res = std::os::windows::fs::symlink_dir(&outside_dir, &symlink_dir);
        #[cfg(unix)]
        let dir_link_res = std::os::unix::fs::symlink(&outside_dir, &symlink_dir);
        if dir_link_res.is_ok() {
            assert!(matches!(
                save_preset_in(symlink_home.path(), &symlink_dir, "Escape", &look, &plugins),
                Err(PresetError::SymlinkRejected)
            ));
            assert!(list_presets_in(symlink_home.path(), &symlink_dir).is_empty());
        }
    }

    fn link_directory_for_test(target: &Path, link: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            match std::os::windows::fs::symlink_dir(target, link) {
                Ok(()) => Ok(()),
                Err(_) => {
                    let status = std::process::Command::new("cmd")
                        .arg("/C")
                        .arg("mklink")
                        .arg("/J")
                        .arg(link)
                        .arg(target)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()?;
                    if status.success() {
                        Ok(())
                    } else {
                        Err(std::io::Error::other("mklink /J failed"))
                    }
                }
            }
        }
    }

    #[test]
    fn symlinked_parent_of_home_allows_presets_while_inner_symlinks_stay_rejected() {
        let root = tempfile::tempdir().unwrap();
        let real_parent = root.path().join("real-parent");
        let outside_dir = root.path().join("outside-presets");
        std::fs::create_dir_all(&real_parent).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        // Simulate a symlinked/junctioned parent above NVFOREVER_HOME (e.g. /home -> /var/home).
        let linked_parent = root.path().join("linked-parent");
        link_directory_for_test(&real_parent, &linked_parent).expect("create symlinked/junctioned parent");

        // Keep `home_root` itself absent before the first save so `create_dir_all` under
        // a symlinked parent is also exercised.
        let home_root = linked_parent.join("nvforever-home");
        let dir = presets_dir(&home_root);
        let plugins = test_plugins();
        let look = sample_look();

        assert!(list_presets_in(&home_root, &dir).is_empty());

        let saved = save_preset_in(&home_root, &dir, "Silverblue", &look, &plugins).unwrap();
        assert!(!saved.overwrote);
        assert!(saved.entry.path.exists());

        let listed = list_presets_in(&home_root, &dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Silverblue");

        let loaded_canon = load_preset_in(&home_root, &dir, &saved.entry.path).unwrap();
        assert_eq!(loaded_canon.name, "Silverblue");
        let lexical_path = dir.join(saved.entry.path.file_name().unwrap());
        let loaded_lexical = load_preset_in(&home_root, &dir, &lexical_path).unwrap();
        assert_eq!(loaded_lexical.name, "Silverblue");

        let mut modified = look.clone();
        modified.hair_color = Some([40, 50, 60]);
        let overwritten = save_preset_in(&home_root, &dir, "silverblue", &modified, &plugins).unwrap();
        assert!(overwritten.overwrote);
        assert_eq!(overwritten.entry.path, saved.entry.path);

        // A symlinked/junctioned `face-presets` directory inside `home_root` must still be rejected.
        let nested_home = linked_parent.join("nested-home");
        std::fs::create_dir_all(&nested_home).unwrap();
        let nested_dir = presets_dir(&nested_home);
        link_directory_for_test(&outside_dir, &nested_dir).expect("create symlinked/junctioned face-presets");
        assert!(matches!(
            save_preset_in(&nested_home, &nested_dir, "Escape", &look, &plugins),
            Err(PresetError::SymlinkRejected)
        ));
        assert!(list_presets_in(&nested_home, &nested_dir).is_empty());

        // A symlinked preset `.json` file inside `dir` must still be rejected when OS permits file symlinks.
        let outside_saved = save_preset_in(&outside_dir, &presets_dir(&outside_dir), "Outside", &look, &plugins).unwrap();
        let linked_file = dir.join("linked.json");
        #[cfg(windows)]
        let file_link_res = std::os::windows::fs::symlink_file(&outside_saved.entry.path, &linked_file);
        #[cfg(unix)]
        let file_link_res = std::os::unix::fs::symlink(&outside_saved.entry.path, &linked_file);
        if file_link_res.is_ok() {
            assert!(matches!(load_preset_in(&home_root, &dir, &linked_file), Err(PresetError::SymlinkRejected)));
            assert!(matches!(
                delete_preset_in(&home_root, &dir, &linked_file, "Outside"),
                Err(PresetError::SymlinkRejected)
            ));
            assert_eq!(list_presets_in(&home_root, &dir).len(), 1);
            let _ = std::fs::remove_file(&linked_file);
        }

        // An intermediate symlink/junction alias strictly below `home_root` resolving back
        // to `face-presets` (so the immediate parent component itself is not a symlink) must
        // also be rejected by `load_preset_in` and `delete_preset_in`.
        let alias_home = home_root.join("alias");
        link_directory_for_test(&home_root, &alias_home).expect("create inner symlink/junction alias");
        let alias_file = alias_home.join(PRESETS_SUBDIR).join(overwritten.entry.path.file_name().unwrap());
        assert!(matches!(load_preset_in(&home_root, &dir, &alias_file), Err(PresetError::SymlinkRejected)));
        assert!(matches!(
            delete_preset_in(&home_root, &dir, &alias_file, "silverblue"),
            Err(PresetError::SymlinkRejected)
        ));
        let _ = std::fs::remove_dir(&alias_home);

        delete_preset_in(&home_root, &dir, &overwritten.entry.path, "silverblue").unwrap();
        assert!(list_presets_in(&home_root, &dir).is_empty());

        let _ = std::fs::remove_dir(&nested_dir);
        let _ = std::fs::remove_dir(&linked_parent);
    }

    #[test]
    fn delete_refuses_when_disk_file_changed_name_or_became_invalid() {
        let home = tempfile::tempdir().unwrap();
        let dir = presets_dir(home.path());
        let plugins = test_plugins();
        let look = sample_look();

        let target = save_preset_in(home.path(), &dir, "Target", &look, &plugins).unwrap();

        // Replace target file contents with a different preset name at the cached path.
        let mut altered = target.entry.file.clone();
        altered.name = "Different Preset".into();
        std::fs::write(&target.entry.path, serde_json::to_vec(&altered).unwrap()).unwrap();
        assert!(matches!(
            delete_preset_in(home.path(), &dir, &target.entry.path, "Target"),
            Err(PresetError::PresetMismatch)
        ));
        assert!(target.entry.path.exists(), "mismatched preset file must not be deleted");

        // Replace with wrong schema.
        altered.name = "Target".into();
        altered.schema = 2;
        std::fs::write(&target.entry.path, serde_json::to_vec(&altered).unwrap()).unwrap();
        assert!(matches!(
            delete_preset_in(home.path(), &dir, &target.entry.path, "Target"),
            Err(PresetError::PresetMismatch)
        ));
        assert!(target.entry.path.exists(), "unsupported schema file must not be deleted");

        // Replace with corrupt JSON.
        std::fs::write(&target.entry.path, b"{corrupt").unwrap();
        assert!(matches!(
            delete_preset_in(home.path(), &dir, &target.entry.path, "Target"),
            Err(PresetError::PresetMismatch)
        ));
        assert!(target.entry.path.exists(), "corrupt file must not be deleted");
    }
}
