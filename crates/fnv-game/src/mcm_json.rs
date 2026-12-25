//! Opt-in Native MCM Extender (`Data/MCM/*.json` + `Data/MCM/Translations/*.ini`) host [design].
//!
//! No extender DLL or implementation source was consulted (`docs/spec-notes/mcm.md` §7.2):
//! - `$token` translation files under `MCM/Translations/<mod>.ini` are cited in
//!   `docs/spec-notes/mcm.md` §2.5.
//! - External JSON schema fields (`modName`, `displayName`, `description`, `saveFile`,
//!   `requirements`, `submenus`, `options`, `scale`, `strings`, `vars`, `call`) and
//!   `Data/MCM/*.json` discovery are `[hypothesis]` pending a cited public schema spec
//!   (observer check 8809-mcm-extender-json-schema).
//! - Scale validation, fail-closed relative-path confinement for `saveFile`, `iniPath`,
//!   and `requirements[].file` (via `mod_files::on_disk`), conservative `dll`/`nvse`
//!   capability checking, `IniCache`, and live `configINI`/`auxVar`/`global`/`uiTrait`
//!   binding are NVForever engineering choices [design: `docs/spec-notes/mcm.md` §7.2].

use crate::mcm_driver::McmOptionType;
use crate::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use fnv_ui::Value as UiValue;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One requirement entry from `requirements[]` in a `Data/MCM/*.json` file [hypothesis].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McmJsonRequirement {
    Dll {
        file: String,
        min_version: Option<String>,
    },
    File(String),
    Plugin(String),
    Nvse(String),
}

/// Scale configuration for slider options (`type` 2 / 2.5 / 8) [hypothesis].
#[derive(Clone, Debug, PartialEq)]
pub struct McmJsonScale {
    pub min: f64,
    pub max: f64,
    pub increment: f64,
    pub decimals: u8,
}

impl McmJsonScale {
    /// Construct a validated scale requiring finite ordered bounds (`min <= max`) and a
    /// finite positive increment (`increment > 0.0`) [design].
    pub fn validated(min: f64, max: f64, increment: f64, decimals: u8) -> Option<Self> {
        if !min.is_finite() || !max.is_finite() || min > max {
            return None;
        }
        if !increment.is_finite() || increment <= 0.0 {
            return None;
        }
        Some(Self {
            min,
            max,
            increment,
            decimals: decimals.min(4),
        })
    }

    /// Whether this scale has finite ordered bounds and a finite positive increment [design].
    pub fn is_valid(&self) -> bool {
        self.min.is_finite()
            && self.max.is_finite()
            && self.min <= self.max
            && self.increment.is_finite()
            && self.increment > 0.0
    }
}

impl Default for McmJsonScale {
    fn default() -> Self {
        Self { min: 0.0, max: 100.0, increment: 1.0, decimals: 0 }
    }
}

/// Maximum allowed `vars[].key` AuxVar array index accepted from untrusted JSON [design].
/// Rejecting larger or non-integer values prevents unbounded `Vec::resize` allocations and
/// `usize::MAX + 1` overflow panics when writing AuxVar arrays.
pub const MAX_VAR_KEY_INDEX: usize = 256;

/// A variable binding inside `options.<id>.vars[]` [hypothesis].
#[derive(Clone, Debug, PartialEq)]
pub struct McmJsonVar {
    /// Target form EditorID or hex FormID (used with `auxVar` / `numVar`).
    pub form: Option<String>,
    /// JIP Auxiliary Variable name (e.g. `*_DemoMenu_Val1`).
    pub aux_var: Option<String>,
    /// Optional numeric index inside the AuxVar array (default 0).
    pub key: usize,
    /// `Section:Key` pair inside `saveFile` (or `ini_path`).
    pub config_ini: Option<String>,
    /// Optional explicit INI path override (`iniPath`).
    pub ini_path: Option<String>,
    /// Global variable EditorID or hex FormID (`global`).
    pub global: Option<String>,
    /// UI tile trait path (`uiTrait`, e.g. `HUDMainMenu/.../alpha`).
    pub ui_trait: Option<String>,
    /// Quest/script variable name (`numVar`).
    pub num_var: Option<String>,
    /// Default numeric value.
    pub default: f64,
    /// True when the JSON entry explicitly provided a finite `"default"` value.
    pub has_default: bool,
}

/// Optional change callback (`call`) invoked after a setting is modified [hypothesis].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McmJsonCall {
    Udf(String),
    File(String),
}

/// One option inside a submenu of a `Data/MCM/*.json` file [hypothesis].
#[derive(Clone, Debug, PartialEq)]
pub struct McmJsonOption {
    pub id: u32,
    pub title: String,
    pub mouse: String,
    pub kind: McmOptionType,
    pub enabled: bool,
    pub indent: u8,
    pub suffix: String,
    pub scale: Option<McmJsonScale>,
    pub strings: Vec<String>,
    pub vars: Vec<McmJsonVar>,
    pub call: Option<McmJsonCall>,
}

impl McmJsonOption {
    /// Explicit finite numeric default declared on the option's primary variable binding, if any.
    pub fn explicit_default(&self) -> Option<f64> {
        self.vars
            .first()
            .filter(|v| v.has_default && v.default.is_finite())
            .map(|v| v.default)
    }
}

/// One submenu (`submenus.<id>`) in a `Data/MCM/*.json` file [hypothesis].
#[derive(Clone, Debug, PartialEq)]
pub struct McmJsonSubmenu {
    pub id: u32,
    pub list_title: String,
    pub page_title: String,
    pub columns: u8,
    pub enabled: bool,
    pub options: Vec<McmJsonOption>,
}

/// Parsed `Data/MCM/<mod>.json` mod configuration [hypothesis].
#[derive(Clone, Debug, PartialEq)]
pub struct McmJsonMod {
    pub mod_name: String,
    pub display_name: String,
    pub description: String,
    pub save_file: Option<String>,
    pub requirements: Vec<McmJsonRequirement>,
    pub submenus: Vec<McmJsonSubmenu>,
}

/// Parse a `Data/MCM/Translations/<mod>.ini` file into `$token -> translated text`.
pub fn parse_translation_ini(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with([';', '#', '[']) {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            if !key.is_empty() {
                map.insert(key.to_owned(), v.trim().to_owned());
            }
        }
    }
    map
}

fn translate(text: &str, tr: &BTreeMap<String, String>) -> String {
    if text.starts_with('$') {
        if let Some(found) = tr.get(text) {
            return found.clone();
        }
    }
    text.to_owned()
}

fn json_f64_raw(v: Option<&Json>, default: f64) -> f64 {
    match v {
        Some(Json::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Json::Bool(b)) => if *b { 1.0 } else { 0.0 },
        Some(Json::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
        Some(_) => f64::NAN,
        None => default,
    }
}

fn json_f64(v: Option<&Json>, default: f64) -> f64 {
    let raw = json_f64_raw(v, default);
    if raw.is_finite() { raw } else { default }
}

fn json_version_str(v: Option<&Json>) -> Option<String> {
    match v {
        Some(Json::String(s)) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_owned())
        }
        Some(Json::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn json_str(v: Option<&Json>) -> Option<String> {
    v.and_then(Json::as_str).map(str::to_owned)
}

/// Parse one `Data/MCM/<mod>.json` payload with optional translation table.
pub fn parse_mcm_json(json_text: &str, translations: &BTreeMap<String, String>) -> Result<McmJsonMod, String> {
    let root: Json = serde_json::from_str(json_text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("invalid MCM JSON: {e}"))?;
    let obj = root.as_object().ok_or("MCM JSON root is not an object")?;

    let mod_name = json_str(obj.get("modName")).unwrap_or_default();
    let display_name = json_str(obj.get("displayName"))
        .map(|s| translate(&s, translations))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| mod_name.clone());
    let description = json_str(obj.get("description"))
        .map(|s| translate(&s, translations))
        .unwrap_or_default();
    let save_file = json_str(obj.get("saveFile")).filter(|s| !s.trim().is_empty());

    let mut requirements = Vec::new();
    if let Some(arr) = obj.get("requirements").and_then(Json::as_array) {
        for r in arr {
            let kind = r.get("type").and_then(Json::as_str).unwrap_or("");
            match kind.to_ascii_lowercase().as_str() {
                "dll" => {
                    if let Some(f) = json_str(r.get("file")).or_else(|| json_str(r.get("name"))) {
                        let min_version = json_version_str(r.get("version"));
                        requirements.push(McmJsonRequirement::Dll { file: f, min_version });
                    }
                }
                "file" => {
                    if let Some(f) = json_str(r.get("file")) {
                        requirements.push(McmJsonRequirement::File(f));
                    }
                }
                "plugin" => {
                    if let Some(f) = json_str(r.get("file")).or_else(|| json_str(r.get("name"))) {
                        requirements.push(McmJsonRequirement::Plugin(f));
                    }
                }
                "nvse" => {
                    let v = json_version_str(r.get("version")).unwrap_or_default();
                    requirements.push(McmJsonRequirement::Nvse(v));
                }
                _ => {}
            }
        }
    }

    let mut submenus = Vec::new();
    if let Some(sm_map) = obj.get("submenus").and_then(Json::as_object) {
        let mut sm_entries: Vec<(u32, &Json)> = sm_map
            .iter()
            .filter_map(|(k, v)| k.parse::<u32>().ok().map(|id| (id, v)))
            .collect();
        sm_entries.sort_by_key(|(id, _)| *id);

        for (sm_id, sm_val) in sm_entries {
            let Some(sm_obj) = sm_val.as_object() else { continue };
            let list_title = json_str(sm_obj.get("listTitle"))
                .map(|s| translate(&s, translations))
                .unwrap_or_default();
            let page_title = json_str(sm_obj.get("pageTitle"))
                .map(|s| translate(&s, translations))
                .unwrap_or_else(|| display_name.clone());
            let columns = if json_f64(sm_obj.get("columns"), 1.0) >= 2.0 { 2 } else { 1 };
            let enabled = json_f64(sm_obj.get("enable"), 1.0) != 0.0;

            let mut options = Vec::new();
            if let Some(opt_map) = sm_obj.get("options").and_then(Json::as_object) {
                let mut opt_entries: Vec<(u32, &Json)> = opt_map
                    .iter()
                    .filter_map(|(k, v)| k.parse::<u32>().ok().map(|id| (id, v)))
                    .collect();
                opt_entries.sort_by_key(|(id, _)| *id);

                for (opt_id, opt_val) in opt_entries {
                    let Some(opt_obj) = opt_val.as_object() else { continue };
                    let title = json_str(opt_obj.get("title"))
                        .map(|s| translate(&s, translations))
                        .unwrap_or_default();
                    let mouse = json_str(opt_obj.get("mouse"))
                        .map(|s| translate(&s, translations))
                        .unwrap_or_default();
                    let kind = McmOptionType::from_mcm_float(json_f64(opt_obj.get("type"), 0.0));
                    let opt_enabled = json_f64(opt_obj.get("enable"), 1.0) != 0.0;
                    let indent = json_f64(opt_obj.get("indent"), 0.0).clamp(0.0, 10.0) as u8;
                    let suffix = json_str(opt_obj.get("suffix"))
                        .map(|s| translate(&s, translations))
                        .unwrap_or_default();

                    let scale = if let Some(sc_val) = opt_obj.get("scale") {
                        let Some(sc) = sc_val.as_object() else {
                            tracing::warn!(
                                "native MCM JSON skipping option {opt_id} ({title}) in {mod_name}: non-object scale"
                            );
                            continue;
                        };
                        let raw_min = json_f64_raw(sc.get("valueMin"), 0.0);
                        let raw_max = json_f64_raw(sc.get("valueMax"), 100.0);
                        let raw_inc = json_f64_raw(sc.get("valueIncrement"), 1.0);
                        let raw_dec = json_f64_raw(sc.get("valueDecimal"), 0.0);
                        let dec = if raw_dec.is_finite() {
                            raw_dec.clamp(0.0, 4.0) as u8
                        } else {
                            tracing::warn!(
                                "native MCM JSON skipping option {opt_id} ({title}) in {mod_name}: non-finite valueDecimal"
                            );
                            continue;
                        };
                        let Some(valid_scale) = McmJsonScale::validated(raw_min, raw_max, raw_inc, dec) else {
                            tracing::warn!(
                                "native MCM JSON skipping option {opt_id} ({title}) in {mod_name}: invalid scale bounds ({raw_min}..={raw_max}, step {raw_inc})"
                            );
                            continue;
                        };
                        Some(valid_scale)
                    } else {
                        None
                    };

                    let mut strings = Vec::new();
                    if let Some(arr) = opt_obj.get("strings").and_then(Json::as_array) {
                        for s in arr {
                            if let Some(txt) = s.as_str() {
                                strings.push(translate(txt, translations));
                            }
                        }
                    }

                    let mut vars = Vec::new();
                    let mut invalid_var_key = false;
                    if let Some(arr) = opt_obj.get("vars").and_then(Json::as_array) {
                        for v in arr {
                            let Some(vo) = v.as_object() else { continue };
                            let raw_key = json_f64_raw(vo.get("key"), 0.0);
                            if !raw_key.is_finite()
                                || raw_key < 0.0
                                || raw_key.fract() != 0.0
                                || raw_key > MAX_VAR_KEY_INDEX as f64
                            {
                                tracing::warn!(
                                    "native MCM JSON skipping option {opt_id} ({title}) in {mod_name}: invalid vars[].key ({raw_key})"
                                );
                                invalid_var_key = true;
                                break;
                            }
                            vars.push(McmJsonVar {
                                form: json_str(vo.get("form")),
                                aux_var: json_str(vo.get("auxVar")),
                                key: raw_key as usize,
                                config_ini: json_str(vo.get("configINI")),
                                ini_path: json_str(vo.get("iniPath")),
                                global: json_str(vo.get("global")),
                                ui_trait: json_str(vo.get("uiTrait")),
                                num_var: json_str(vo.get("numVar")),
                                default: json_f64(vo.get("default"), 0.0),
                                has_default: vo
                                    .get("default")
                                    .is_some_and(|v| json_f64_raw(Some(v), f64::NAN).is_finite()),
                            });
                        }
                    }
                    if invalid_var_key {
                        continue;
                    }

                    let call = opt_obj.get("call").and_then(Json::as_object).and_then(|c| {
                        let ctype = c.get("type").and_then(Json::as_str)?;
                        let cval = c.get("value").and_then(Json::as_str)?;
                        match ctype.to_ascii_lowercase().as_str() {
                            "udf" => Some(McmJsonCall::Udf(cval.to_owned())),
                            "file" => Some(McmJsonCall::File(cval.to_owned())),
                            _ => None,
                        }
                    });

                    options.push(McmJsonOption {
                        id: opt_id,
                        title,
                        mouse,
                        kind,
                        enabled: opt_enabled,
                        indent,
                        suffix,
                        scale,
                        strings,
                        vars,
                        call,
                    });
                }
            }

            submenus.push(McmJsonSubmenu {
                id: sm_id,
                list_title,
                page_title,
                columns,
                enabled,
                options,
            });
        }
    }

    Ok(McmJsonMod {
        mod_name,
        display_name,
        description,
        save_file,
        requirements,
        submenus,
    })
}

/// Decode INI/translation bytes as UTF-8 when valid, falling back to Windows-1252 for
/// invalid UTF-8 runs so legacy accented text is preserved instead of failing or inserting
/// replacement characters [design].
fn decode_ini_bytes(bytes: &[u8]) -> String {
    fnv_util::text::CodePage::Utf8.decode(bytes)
}

/// Discover and parse all `Data/MCM/*.json` configs under `data_dir`.
pub fn discover_mcm_json_mods(data_dir: &Path) -> Vec<McmJsonMod> {
    let mcm_dir = data_dir.join("MCM");
    let entries = match std::fs::read_dir(&mcm_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            tracing::warn!("native MCM JSON failed listing {}: {e}", mcm_dir.display());
            return Vec::new();
        }
    };
    let trans_dir = mcm_dir.join("Translations");
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        let json_text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("native MCM JSON skipped {}: {e}", path.display());
                continue;
            }
        };
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let trans_path = trans_dir.join(format!("{stem}.ini"));
        let translations = match std::fs::read(&trans_path) {
            Ok(bytes) => parse_translation_ini(&decode_ini_bytes(&bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => {
                tracing::warn!(
                    "native MCM JSON failed reading translations {}: {e}",
                    trans_path.display()
                );
                BTreeMap::new()
            }
        };
        match parse_mcm_json(&json_text, &translations) {
            Ok(m) => out.push(m),
            Err(e) => tracing::warn!("native MCM JSON skipped {}: {e}", path.display()),
        }
    }
    out
}

/// Discover and parse all `Data/MCM/*.json` configs across all active VFS/mod layers
/// (`mod_files::files_in("MCM")` + `mod_files::read_data`), supporting loose `Data/`,
/// Vortex, MO2 profiles, and `--mod-layer` automatically.
pub fn discover_mcm_json_mods_from_vfs() -> Vec<McmJsonMod> {
    let mut files: Vec<String> = crate::mod_files::files_in("MCM")
        .into_iter()
        .filter(|name| {
            Path::new(name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort_by_key(|f| f.to_ascii_lowercase());
    files.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    let mut out = Vec::new();
    for name in files {
        let rel = format!("MCM/{name}");
        let Some(bytes) = crate::mod_files::read_data(&rel) else {
            tracing::warn!("native MCM JSON skipped {rel}: unreadable from VFS");
            continue;
        };
        let json_text = match String::from_utf8(bytes) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("native MCM JSON skipped {rel}: invalid UTF-8 ({e})");
                continue;
            }
        };
        let stem = Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let trans_rel = format!("MCM/Translations/{stem}.ini");
        let translations = crate::mod_files::read_data(&trans_rel)
            .map(|b| parse_translation_ini(&decode_ini_bytes(&b)))
            .unwrap_or_default();
        match parse_mcm_json(&json_text, &translations) {
            Ok(m) => out.push(m),
            Err(e) => tracing::warn!("native MCM JSON skipped {rel}: {e}"),
        }
    }
    out
}

/// NVForever's reported xNVSE version `(6, 4, 9)` matching `GetNVSEVersion`/`Revision`/`Beta`
/// (`crates/fnv-script/src/vm.rs:4014-4018`).
const SUPPORTED_NVSE_VERSION: (u32, u32, u32) = (6, 4, 9);

/// Parse an NVSE version string (`"6"`, `"6.3"`, `"6.49"`, `"6.4.9"`) and verify that
/// NVForever's reported xNVSE `6.4.9` satisfies it [design].
pub fn nvse_version_satisfied(raw: &str) -> bool {
    let trimmed = raw.trim().trim_matches('"').trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return true;
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return false;
    }
    let mut nums = [0u32; 3];
    for (i, part) in parts.iter().enumerate() {
        let Ok(n) = part.parse::<u32>() else {
            return false;
        };
        nums[i] = n;
    }
    let req = if parts.len() == 2 && nums[1] >= 10 {
        // Two-part decimal notation such as `6.49` or `6.35` encodes `6.4.9` / `6.3.5`.
        (nums[0], nums[1] / 10, nums[1] % 10)
    } else {
        (nums[0], nums[1], nums[2])
    };
    SUPPORTED_NVSE_VERSION >= req
}

/// Support status of an extender DLL in NVForever [design].
///
/// Separates plugins with an observed/known numeric version from plugins whose presence
/// NVForever implements (`fnv_script::vm::jip::PLUGINS`, `UNOBSERVED_VERSION`) without an
/// observed version number. Versioned requirements (`version: Some(_)`) are rejected for
/// `PresentUnversioned` plugins rather than spoofing an unbounded version.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PluginSupport {
    Versioned(f64),
    PresentUnversioned,
}

/// Resolve a DLL requirement filename (with or without path or `.dll` suffix) against
/// NVForever's actual implemented extender plugins (`nvse_plugins::DLLS` and
/// `fnv_script::vm::jip::PLUGINS`). Unknown or unsupported DLLs return `None` [design].
pub fn supported_dll(g: &Game<'_>, raw_name: &str) -> Option<PluginSupport> {
    let norm = raw_name.trim().replace('\\', "/");
    let file = norm.rsplit('/').next().unwrap_or(&norm);
    let stem = file
        .strip_suffix(".dll")
        .or_else(|| file.strip_suffix(".DLL"))
        .unwrap_or(file)
        .to_ascii_lowercase();
    match stem.as_str() {
        "jip_nvse" => Some(PluginSupport::Versioned(57.30)),
        "johnnyguitar" | "johnnyguitarnvse" => Some(PluginSupport::Versioned(528.0)),
        "showoffnvse" | "showoff_nvse" => Some(PluginSupport::Versioned(184.0)),
        "knvse" => Some(PluginSupport::Versioned(37.0)),
        "mcm" => crate::mcm_shim::effective_mcm_mod_index(g)
            .map(|_| PluginSupport::Versioned(crate::mcm_shim::MCM_VERSION_VALUE)),
        "nvse_1_4" | "nvse_steam_loader" => Some(PluginSupport::Versioned(6.49)),
        "nvse_stewie_tweaks" | "stewie_tweaks" => Some(PluginSupport::Versioned(975.0)),
        "ui_organizer" | "uio" => Some(PluginSupport::PresentUnversioned),
        "supnvse" | "sup_nvse" => Some(PluginSupport::PresentUnversioned),
        "climatecontrol" => Some(PluginSupport::PresentUnversioned),
        "anhnvse" => Some(PluginSupport::PresentUnversioned),
        "improvedconsole" => Some(PluginSupport::Versioned(3.0)),
        "nvse_engine_optimizations" => Some(PluginSupport::Versioned(100.0)),
        "highreslocalmaps" => Some(PluginSupport::Versioned(12.0)),
        "ttw_nvse" => Some(PluginSupport::Versioned(1.0)),
        _ => None,
    }
}

/// Check whether a JSON mod's `requirements[]` are satisfied against the active `Game`
/// load order, VFS/disk files, and NVForever's actual supported DLL/xNVSE capabilities [design].
pub fn requirements_met(
    g: &Game<'_>,
    data_dir: Option<&Path>,
    reqs: &[McmJsonRequirement],
) -> bool {
    for req in reqs {
        match req {
            McmJsonRequirement::Plugin(p) => {
                if !g.data.load_order.iter().any(|l| l.eq_ignore_ascii_case(p)) {
                    return false;
                }
            }
            McmJsonRequirement::File(rel) => {
                let Some(safe_rel) = safe_join(Path::new(""), rel) else {
                    return false;
                };
                let on_disk = data_dir.is_some_and(|dir| dir.join(&safe_rel).exists());
                let vfs_rel = safe_rel.to_string_lossy().replace('\\', "/");
                if !on_disk && !crate::mod_files::exists(&vfs_rel) {
                    return false;
                }
            }
            McmJsonRequirement::Dll { file, min_version } => {
                let Some(support) = supported_dll(g, file) else {
                    return false;
                };
                if let Some(req_ver) = min_version {
                    let PluginSupport::Versioned(have) = support else {
                        return false;
                    };
                    let Ok(need) = req_ver.trim().trim_start_matches(['v', 'V']).parse::<f64>() else {
                        return false;
                    };
                    if !need.is_finite() || have < need {
                        return false;
                    }
                }
            }
            McmJsonRequirement::Nvse(ver) => {
                if !nvse_version_satisfied(ver) {
                    return false;
                }
            }
        }
    }
    true
}

fn resolve_form(g: &Game<'_>, spec: &str) -> Option<FormId> {
    let s = spec.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(id) = g.world.forms.by_edid(s) {
        return Some(id);
    }
    if let Some((plugin, hex)) = s.split_once(':') {
        let idx = g.data.load_order.iter().position(|p| p.eq_ignore_ascii_case(plugin.trim()))? as u32;
        let local = u32::from_str_radix(hex.trim().trim_start_matches("0x"), 16).ok()?;
        return Some(FormId((idx << 24) | (local & 0x00FF_FFFF)));
    }
    u32::from_str_radix(s.trim_start_matches("0x"), 16).ok().map(FormId)
}

/// Resolve a mod-supplied relative path strictly underneath `base`, refusing empty
/// strings, NUL bytes, `.`, `..`, absolute/UNC paths, drive prefixes, alternate data
/// streams (`:`), Windows device names, and trailing dots/spaces
/// ([`crate::mod_files::on_disk`]) [design].
fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.trim().is_empty() || rel.contains('\0') {
        return None;
    }
    let joined = crate::mod_files::on_disk(base, rel)?;
    (joined != base).then_some(joined)
}

fn ini_target_path(config_dir: &Path, save_file: Option<&str>, var: &McmJsonVar) -> Option<PathBuf> {
    if let Some(p) = &var.ini_path {
        if !p.trim().is_empty() {
            let safe = safe_join(config_dir, p);
            if safe.is_none() {
                tracing::warn!("native MCM JSON rejected unsafe iniPath {p:?}");
            }
            return safe;
        }
    }
    let sf = save_file?;
    if sf.trim().is_empty() {
        return None;
    }
    let safe = safe_join(config_dir, sf);
    if safe.is_none() {
        tracing::warn!("native MCM JSON rejected unsafe saveFile {sf:?}");
    }
    safe
}

/// Parse all numeric `[Section]\nKey=Value` entries from an INI string into a
/// lowercased `(section, key) -> f64` map [design].
pub fn parse_ini_f64_map(text: &str) -> BTreeMap<(String, String), f64> {
    let mut map = BTreeMap::new();
    let mut section = String::new();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
        } else if !section.is_empty() && !line.starts_with([';', '#']) {
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.split([';', '#']).next().unwrap_or("").trim();
                if !key.is_empty() {
                    if let Ok(n) = val.parse::<f64>() {
                        if n.is_finite() {
                            map.insert((section.clone(), key), n);
                        }
                    }
                }
            }
        }
    }
    map
}

/// In-memory cache of parsed INI files so active UI frames never reopen INI files from disk
/// on every draw pass; invalidated on session/runtime reset and updated on writes [design].
#[derive(Clone, Debug, Default)]
pub struct IniCache {
    files: BTreeMap<PathBuf, BTreeMap<(String, String), f64>>,
    loads: usize,
}

impl IniCache {
    /// Drop all cached INI contents (e.g. on closing the Mods page or replacing `Runtime`).
    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// Number of times this cache has read an INI file from disk (useful for regression tests).
    pub fn load_count(&self) -> usize {
        self.loads
    }

    /// Read a cached numeric `[Section]\nKey=Value` entry, loading the file from disk at most once.
    pub fn read_f64(&mut self, path: &Path, section_key: &str) -> Option<f64> {
        let (section, key) = section_key.split_once(':')?;
        let lookup = (section.trim().to_ascii_lowercase(), key.trim().to_ascii_lowercase());
        if !self.files.contains_key(path) {
            self.loads += 1;
            let parsed = match std::fs::read(path) {
                Ok(bytes) => parse_ini_f64_map(&decode_ini_bytes(&bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
                Err(e) => {
                    tracing::warn!("native MCM JSON failed reading {}: {e}", path.display());
                    BTreeMap::new()
                }
            };
            self.files.insert(path.to_path_buf(), parsed);
        }
        self.files.get(path).and_then(|m| m.get(&lookup).copied())
    }

    /// Update the cached value in memory after a write to `path`, ONLY when `path` is already
    /// cached. Leaving an uncached file absent ensures its first [`Self::read_f64`] loads the
    /// complete INI file from disk rather than masking untouched sibling keys [design].
    pub fn record_write(&mut self, path: &Path, section_key: &str, value: f64) {
        let Some((section, key)) = section_key.split_once(':') else {
            return;
        };
        if !value.is_finite() {
            return;
        }
        let lookup = (section.trim().to_ascii_lowercase(), key.trim().to_ascii_lowercase());
        if let Some(entries) = self.files.get_mut(path) {
            entries.insert(lookup, value);
        }
    }
}

/// Read a numeric setting from a standard `[Section]\nKey=Value` INI file.
pub fn read_ini_f64(path: &Path, section_key: &str) -> Option<f64> {
    let (section, key) = section_key.split_once(':')?;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!("native MCM JSON failed reading {}: {e}", path.display());
            return None;
        }
    };
    let map = parse_ini_f64_map(&decode_ini_bytes(&bytes));
    map.get(&(section.trim().to_ascii_lowercase(), key.trim().to_ascii_lowercase()))
        .copied()
}

/// Write or update a numeric setting in a standard `[Section]\nKey=Value` INI file.
///
/// Edits raw bytes line-by-line so comments and untouched keys (whether valid UTF-8 or
/// legacy Windows-1252 bytes) and existing line endings are preserved verbatim. Only
/// [`std::io::ErrorKind::NotFound`] is treated as a new empty file; all other read errors
/// are returned without modifying `path` [design].
pub fn write_ini_f64(path: &Path, section_key: &str, value: f64, decimals: u8) -> std::io::Result<()> {
    let game_root = crate::mod_files::data_dir().and_then(|d| d.parent().map(Path::to_path_buf));
    write_ini_f64_checked(path, section_key, value, decimals, game_root.as_deref())
}

/// Write or update a numeric INI setting, refusing writes inside `game_root` (in addition to
/// any remembered game install or original user folder) via [`fnv_install::guard_write`] so
/// `..` segments and Windows case differences are checked consistently [design].
pub(crate) fn write_ini_f64_checked(
    path: &Path,
    section_key: &str,
    value: f64,
    decimals: u8,
    game_root: Option<&Path>,
) -> std::io::Result<()> {
    let Some((section, key)) = section_key.split_once(':') else {
        return Ok(());
    };
    let synthetic_game = game_root.map(|r| fnv_install::GameInstall {
        root: r.to_path_buf(),
        data: r.join("Data"),
    });
    fnv_install::guard_write(path, synthetic_game.as_ref()).map_err(std::io::Error::other)?;
    let section = section.trim();
    let key = key.trim();
    let formatted = if decimals == 0 && (value - value.round()).abs() < 1e-6 {
        format!("{}", value.round() as i64)
    } else {
        format!("{:.*}", decimals as usize, value)
    };
    let existing = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let newline: &[u8] = if existing.windows(2).any(|w| w == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    };
    let mut lines: Vec<Vec<u8>> = existing
        .split_inclusive(|&b| b == b'\n')
        .map(<[u8]>::to_vec)
        .collect();
    let mut in_section = false;
    let mut found_section = false;
    let mut section_end = lines.len();
    let mut replaced = false;

    let section_bytes = section.as_bytes();
    let key_bytes = key.as_bytes();

    for (i, raw) in lines.iter_mut().enumerate() {
        let ending_len = if raw.ends_with(b"\r\n") {
            2
        } else if raw.ends_with(b"\n") {
            1
        } else {
            0
        };
        let content = &raw[..raw.len() - ending_len];
        let match_content = if i == 0 {
            content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content)
        } else {
            content
        };
        let trimmed = match_content.trim_ascii();
        if let Some(name) = trimmed.strip_prefix(b"[").and_then(|s| s.strip_suffix(b"]")) {
            if in_section {
                section_end = i;
                in_section = false;
            }
            if name.trim_ascii().eq_ignore_ascii_case(section_bytes) {
                in_section = true;
                found_section = true;
                section_end = i + 1;
            }
        } else if in_section && !trimmed.is_empty() && !matches!(trimmed.first(), Some(b';' | b'#')) {
            section_end = i + 1;
            if let Some(eq_pos) = trimmed.iter().position(|&b| b == b'=') {
                if trimmed[..eq_pos].trim_ascii().eq_ignore_ascii_case(key_bytes) {
                    let ending = &raw[raw.len() - ending_len..];
                    let mut updated =
                        Vec::with_capacity(key_bytes.len() + 1 + formatted.len() + ending.len().max(newline.len()));
                    updated.extend_from_slice(key_bytes);
                    updated.push(b'=');
                    updated.extend_from_slice(formatted.as_bytes());
                    if ending.is_empty() {
                        updated.extend_from_slice(newline);
                    } else {
                        updated.extend_from_slice(ending);
                    }
                    *raw = updated;
                    replaced = true;
                    break;
                }
            }
        }
    }

    if !replaced {
        let mut entry = Vec::with_capacity(key_bytes.len() + 1 + formatted.len() + newline.len());
        entry.extend_from_slice(key_bytes);
        entry.push(b'=');
        entry.extend_from_slice(formatted.as_bytes());
        entry.extend_from_slice(newline);

        if found_section {
            if section_end > 0 && !lines[section_end - 1].ends_with(b"\n") {
                lines[section_end - 1].extend_from_slice(newline);
            }
            lines.insert(section_end, entry);
        } else {
            if let Some(last) = lines.last_mut() {
                if !last.ends_with(b"\n") {
                    last.extend_from_slice(newline);
                }
                if !last.trim_ascii().is_empty() {
                    lines.push(newline.to_vec());
                }
            }
            let mut header = Vec::with_capacity(section_bytes.len() + 2 + newline.len());
            header.push(b'[');
            header.extend_from_slice(section_bytes);
            header.push(b']');
            header.extend_from_slice(newline);
            lines.push(header);
            lines.push(entry);
        }
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let total_len: usize = lines.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(total_len);
    for line in lines {
        out.extend_from_slice(&line);
    }
    std::fs::write(path, out)?;
    crate::mod_files::files_changed();
    Ok(())
}

/// Read the current value of an MCM Extender JSON option from its primary variable binding.
pub fn read_option_value(
    g: &Game<'_>,
    save_file: Option<&str>,
    opt: &McmJsonOption,
    config_dir: Option<&Path>,
) -> f64 {
    let mut one_shot = IniCache::default();
    read_option_value_cached(g, save_file, opt, config_dir, &mut one_shot)
}

/// Read the current value of an MCM Extender JSON option using a persistent [`IniCache`]
/// so repeated UI queries do not reopen INI files from disk [design].
pub fn read_option_value_cached(
    g: &Game<'_>,
    save_file: Option<&str>,
    opt: &McmJsonOption,
    config_dir: Option<&Path>,
    cache: &mut IniCache,
) -> f64 {
    read_option_value_cached_with_fallback(g, save_file, opt, config_dir, None, cache)
}

/// Read the current value of an MCM Extender JSON option, checking NVForever's writable
/// `config_dir` first and falling back read-only to `fallback_config_dir` (e.g. the game's
/// `Data/Config`) when no override exists yet [design: `docs/design/install-layout.md`].
pub fn read_option_value_cached_with_fallback(
    g: &Game<'_>,
    save_file: Option<&str>,
    opt: &McmJsonOption,
    config_dir: Option<&Path>,
    fallback_config_dir: Option<&Path>,
    cache: &mut IniCache,
) -> f64 {
    let Some(var) = opt.vars.first() else {
        return 0.0;
    };
    if let (Some(form_s), Some(aux_name)) = (&var.form, &var.aux_var) {
        if let Some(fid) = resolve_form(g, form_s) {
            let key = aux_name.to_ascii_lowercase();
            if let Some(elems) = g.ext.jip.aux.get(&fid.0).and_then(|m| m.get(&key)) {
                if let Some(XVal::Num(n)) = elems.get(var.key) {
                    return *n;
                }
            }
        }
    }
    if let Some(glob_s) = &var.global {
        if let Some(fid) = resolve_form(g, glob_s) {
            if let Ok(v) = g.world.global(fid) {
                return f64::from(v);
            }
        }
    }
    if let Some(ini_key) = &var.config_ini {
        for dir in [config_dir, fallback_config_dir].into_iter().flatten() {
            if let Some(path) = ini_target_path(dir, save_file, var) {
                if let Some(v) = cache.read_f64(&path, ini_key) {
                    return v;
                }
            }
        }
    }
    if var.aux_var.is_none() && var.config_ini.is_none() {
        if let Some(trait_path) = &var.ui_trait {
            if let Some(v) = g.ui_tree.get_float(trait_path) {
                return v;
            }
        }
    }
    var.default
}

/// Invoke an MCM Extender JSON option's post-change `call` callback (`udf` or `file`)
/// so mods live-apply changes without reloading [design].
/// Returns `true` if the callback resolved and executed without error.
pub fn invoke_option_call(g: &mut Game<'_>, call: &McmJsonCall) -> bool {
    let target_id = match call {
        McmJsonCall::File(rel) => g.compile_file(rel, false),
        McmJsonCall::Udf(spec) => resolve_form(g, spec)
            .or_else(|| g.data.by_edid(spec.trim()))
            .map(|f| f.0),
    };
    let Some(id) = target_id else {
        tracing::warn!("native MCM JSON call unresolved: {call:?}");
        return false;
    };
    match g.run_function(
        &XVal::Ref(id),
        None,
        Vec::new(),
        None,
        crate::game::RunCtx::default(),
    ) {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("native MCM JSON call {call:?} failed: {e}");
            false
        }
    }
}

/// Write a new value to every binding in `opt.vars` (INI, AuxVar, Global, uiTrait),
/// then invoke `opt.call` if configured.
pub fn write_option_value(
    g: &mut Game<'_>,
    save_file: Option<&str>,
    opt: &McmJsonOption,
    value: f64,
    config_dir: Option<&Path>,
) {
    let mut scratch = IniCache::default();
    write_option_value_cached(g, save_file, opt, value, config_dir, &mut scratch);
}

/// Write a new value to every binding in `opt.vars` and keep `cache` synchronized [design].
pub fn write_option_value_cached(
    g: &mut Game<'_>,
    save_file: Option<&str>,
    opt: &McmJsonOption,
    value: f64,
    config_dir: Option<&Path>,
    cache: &mut IniCache,
) {
    let decimals = opt.scale.as_ref().map_or(0, |s| s.decimals);
    for var in &opt.vars {
        if let (Some(form_s), Some(aux_name)) = (&var.form, &var.aux_var) {
            if let Some(fid) = resolve_form(g, form_s) {
                let Some(needed_len) = var
                    .key
                    .checked_add(1)
                    .filter(|_| var.key <= MAX_VAR_KEY_INDEX)
                else {
                    tracing::warn!(
                        "native MCM JSON skipped out-of-range AuxVar key {} (max {MAX_VAR_KEY_INDEX})",
                        var.key
                    );
                    continue;
                };
                let key = aux_name.to_ascii_lowercase();
                let elems = g.ext.jip.aux.entry(fid.0).or_default().entry(key).or_default();
                if elems.len() < needed_len {
                    elems.resize(needed_len, XVal::Num(0.0));
                }
                elems[var.key] = XVal::Num(value);
            }
        }
        if let Some(glob_s) = &var.global {
            if let Some(fid) = resolve_form(g, glob_s) {
                let _ = g.world.set_global(fid, value as f32);
            }
        }
        if let Some(trait_path) = &var.ui_trait {
            g.ui_tree.set(trait_path, UiValue::Num(value));
        }
        if let (Some(dir), Some(ini_key)) = (config_dir, &var.config_ini) {
            if let Some(path) = ini_target_path(dir, save_file, var) {
                if let Err(e) = write_ini_f64(&path, ini_key, value, decimals) {
                    tracing::warn!("native MCM JSON failed writing {}: {e}", path.display());
                } else {
                    cache.record_write(&path, ini_key, value);
                }
            }
        }
    }
    g.ui_tree.update_values();
    if let Some(call) = &opt.call {
        invoke_option_call(g, call);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
        "modName": "DemoMenu",
        "displayName": "$modDisplayName",
        "description": "$modDescription",
        "saveFile": "DemoMenu_Config.ini",
        "requirements": [
            { "type": "dll", "file": "jip_nvse" },
            { "type": "file", "file": "NVSE/plugins/scripts/ln_DemoMenu.txt" }
        ],
        "submenus": {
            "1": {
                "listTitle": "$Section",
                "pageTitle": "$modDisplayName",
                "columns": 1,
                "enable": 1,
                "options": {
                    "1": { "title": "$Section", "type": 0, "enable": 1 },
                    "2": {
                        "title": "$PrimaryAngle",
                        "type": 2,
                        "enable": 1,
                        "mouse": "$PrimaryAngleMouse",
                        "vars": [ { "form": "00000014", "auxVar": "*_DemoMenu_Val1", "key": 0, "configINI": "View:Primary", "default": 75 } ],
                        "scale": { "valueDecimal": 0, "valueIncrement": 1, "valueMin": 10, "valueMax": 160 },
                        "call": { "type": "file", "value": "DemoMenu/DemoMenu_Update.txt" }
                    }
                }
            }
        }
    }"#;

    const SAMPLE_INI: &str = "[Translations]\n$modDisplayName=Demo View Menu\n$modDescription=Synthetic test menu config.\n$Section=View\n$PrimaryAngle=Primary Angle\n$PrimaryAngleMouse=Synthetic primary view angle.\n";

    #[test]
    fn parses_mcm_extender_json_with_translations_and_ini_roundtrip() {
        let tr = parse_translation_ini(SAMPLE_INI);
        let parsed = parse_mcm_json(SAMPLE_JSON, &tr).expect("parse ok");
        assert_eq!(parsed.mod_name, "DemoMenu");
        assert_eq!(parsed.display_name, "Demo View Menu");
        assert_eq!(parsed.save_file.as_deref(), Some("DemoMenu_Config.ini"));
        assert_eq!(parsed.requirements.len(), 2);
        assert_eq!(parsed.submenus.len(), 1);
        let opt = &parsed.submenus[0].options[1];
        assert_eq!(opt.title, "Primary Angle");
        assert_eq!(opt.mouse, "Synthetic primary view angle.");
        assert_eq!(opt.kind, McmOptionType::ScaleInt);
        assert_eq!(opt.scale.as_ref().unwrap().max, 160.0);
        assert_eq!(opt.call, Some(McmJsonCall::File("DemoMenu/DemoMenu_Update.txt".into())));

        let tmp = std::env::temp_dir().join(format!("nvf-mcm-json-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ini_path = tmp.join("DemoMenu_Config.ini");
        write_ini_f64(&ini_path, "View:Primary", 90.0, 0).unwrap();
        assert_eq!(read_ini_f64(&ini_path, "View:Primary"), Some(90.0));
        write_ini_f64(&ini_path, "View:Primary", 105.0, 0).unwrap();
        assert_eq!(read_ini_f64(&ini_path, "View:Primary"), Some(105.0));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_out_of_range_or_invalid_var_keys() {
        let json = format!(
            r#"{{
                "modName": "BadKeys",
                "displayName": "Bad Keys",
                "submenus": {{
                    "1": {{
                        "listTitle": "Test",
                        "options": {{
                            "1": {{ "title": "Huge1e12", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": 1e12 }} ] }},
                            "2": {{ "title": "Saturating1e30", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": 1e30 }} ] }},
                            "3": {{ "title": "Negative", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": -1 }} ] }},
                            "4": {{ "title": "Fractional", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": 1.5 }} ] }},
                            "5": {{ "title": "NaN", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": "NaN" }} ] }},
                            "6": {{ "title": "Inf", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": "Infinity" }} ] }},
                            "7": {{ "title": "AboveMax", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": {} }} ] }},
                            "8": {{ "title": "AtMax", "type": 2, "vars": [ {{ "auxVar": "*_Sample_K", "key": {} }} ] }}
                        }}
                    }}
                }}
            }}"#,
            MAX_VAR_KEY_INDEX + 1,
            MAX_VAR_KEY_INDEX
        );
        let parsed = parse_mcm_json(&json, &BTreeMap::new()).expect("mod parses while skipping bad options");
        let opts = &parsed.submenus[0].options;
        assert_eq!(opts.len(), 1);
        assert_eq!(opts[0].title, "AtMax");
        assert_eq!(opts[0].vars[0].key, MAX_VAR_KEY_INDEX);
    }

    #[test]
    fn rejects_invalid_scale_bounds_and_non_positive_steps() {
        let bad_json = r#"{
            "modName": "BadScales",
            "displayName": "Bad Scales",
            "submenus": {
                "1": {
                    "listTitle": "Test",
                    "options": {
                        "1": { "title": "Reversed", "type": 2, "scale": { "valueMin": 100, "valueMax": 10, "valueIncrement": 1 } },
                        "2": { "title": "NaNMin", "type": 2, "scale": { "valueMin": "NaN", "valueMax": 10, "valueIncrement": 1 } },
                        "3": { "title": "InfMax", "type": 2, "scale": { "valueMin": 0, "valueMax": "Infinity", "valueIncrement": 1 } },
                        "4": { "title": "ZeroStep", "type": 2, "scale": { "valueMin": 0, "valueMax": 10, "valueIncrement": 0 } },
                        "5": { "title": "NegStep", "type": 2, "scale": { "valueMin": 0, "valueMax": 10, "valueIncrement": -2 } },
                        "6": { "title": "Valid", "type": 2, "scale": { "valueMin": 5, "valueMax": 50, "valueIncrement": 2.5, "valueDecimal": 1 } }
                    }
                }
            }
        }"#;
        let parsed = parse_mcm_json(bad_json, &BTreeMap::new()).expect("mod parses while skipping bad options");
        let opts = &parsed.submenus[0].options;
        assert_eq!(opts.len(), 1);
        assert_eq!(opts[0].title, "Valid");
        let sc = opts[0].scale.as_ref().unwrap();
        assert!(sc.is_valid());
        assert_eq!((sc.min, sc.max, sc.increment, sc.decimals), (5.0, 50.0, 2.5, 1));
        assert!(McmJsonScale::validated(10.0, 5.0, 1.0, 0).is_none());
        assert!(McmJsonScale::validated(f64::NAN, 10.0, 1.0, 0).is_none());
        assert!(McmJsonScale::validated(0.0, f64::INFINITY, 1.0, 0).is_none());
        assert!(McmJsonScale::validated(0.0, 10.0, 0.0, 0).is_none());
        assert!(McmJsonScale::validated(0.0, 10.0, -1.0, 0).is_none());
    }

    #[test]
    fn nvse_version_check_enforces_reported_6_4_9_ceiling() {
        assert!(nvse_version_satisfied(""));
        assert!(nvse_version_satisfied("6"));
        assert!(nvse_version_satisfied("6.3"));
        assert!(nvse_version_satisfied("6.3.5"));
        assert!(nvse_version_satisfied("6.49"));
        assert!(nvse_version_satisfied("6.4.9"));
        assert!(!nvse_version_satisfied("6.4.10"));
        assert!(!nvse_version_satisfied("6.5"));
        assert!(!nvse_version_satisfied("6.5.0"));
        assert!(!nvse_version_satisfied("7.0"));
        assert!(!nvse_version_satisfied("not-a-version"));
    }

    #[test]
    fn ini_cache_loads_once_and_updates_on_write() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-ini-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ini_path = tmp.join("Cached.ini");
        write_ini_f64(&ini_path, "Main:Rate", 12.5, 1).unwrap();

        let mut cache = IniCache::default();
        assert_eq!(cache.read_f64(&ini_path, "Main:Rate"), Some(12.5));
        assert_eq!(cache.read_f64(&ini_path, "Main:Rate"), Some(12.5));
        assert_eq!(cache.load_count(), 1);

        cache.record_write(&ini_path, "Main:Rate", 42.0);
        assert_eq!(cache.read_f64(&ini_path, "Main:Rate"), Some(42.0));
        assert_eq!(cache.load_count(), 1);

        cache.clear();
        assert_eq!(cache.read_f64(&ini_path, "Main:Rate"), Some(12.5));
        assert_eq!(cache.load_count(), 2);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ini_cache_write_before_read_preserves_untouched_sibling_keys() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-ini-sibling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ini_path = tmp.join("Sibling.ini");
        std::fs::write(&ini_path, "[Main]\nFirst=10\nSecond=25\n").unwrap();

        let mut cache = IniCache::default();
        // Write First before any cached read: cache must NOT fabricate a partial map for Sibling.ini.
        write_ini_f64(&ini_path, "Main:First", 99.0, 0).unwrap();
        cache.record_write(&ini_path, "Main:First", 99.0);
        assert_eq!(cache.load_count(), 0);

        // First read loads the complete file from disk: both untouched Second and updated First read cleanly.
        assert_eq!(cache.read_f64(&ini_path, "Main:Second"), Some(25.0));
        assert_eq!(cache.read_f64(&ini_path, "Main:First"), Some(99.0));
        assert_eq!(cache.load_count(), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_unsafe_save_file_and_ini_path_escapes() {
        let base = Path::new("mcm-config-root");
        let empty_var = McmJsonVar {
            form: None,
            aux_var: None,
            key: 0,
            config_ini: Some("Main:Val".into()),
            ini_path: None,
            global: None,
            ui_trait: None,
            num_var: None,
            default: 0.0,
            has_default: false,
        };

        // Safe relative names (including subfolders with `/` or `\`) are accepted.
        assert_eq!(
            ini_target_path(base, Some("DemoMenu_Config.ini"), &empty_var),
            Some(base.join("DemoMenu_Config.ini"))
        );
        assert_eq!(
            ini_target_path(base, Some(r"sub\DemoMenu_Config.ini"), &empty_var),
            Some(base.join("sub").join("DemoMenu_Config.ini"))
        );

        let unsafe_paths = [
            "../../../escape.ini",
            r"..\..\escape.ini",
            "sub/../../escape.ini",
            "..",
            ".",
            "./DemoMenu_Config.ini",
            "/etc/passwd",
            r"\Windows\win.ini",
            r"\\server\share\x.ini",
            r"\\?\C:\x.ini",
            "C:/Windows/win.ini",
            r"C:\Windows\win.ini",
            "C:relative.ini",
            "x.ini:stream",
            "x\0.ini",
            "NUL.ini",
            "COM1.ini",
            "trailing.",
            "trailing ",
            "",
            "///",
        ];

        for bad in unsafe_paths {
            assert_eq!(
                ini_target_path(base, Some(bad), &empty_var),
                None,
                "saveFile {bad:?} should be rejected"
            );
            let mut bad_override = empty_var.clone();
            bad_override.ini_path = Some(bad.into());
            // Non-empty unsafe iniPath must fail closed instead of falling back to saveFile.
            if !bad.trim().is_empty() {
                assert_eq!(
                    ini_target_path(base, Some("DemoMenu_Config.ini"), &bad_override),
                    None,
                    "iniPath {bad:?} should fail closed without falling back to saveFile"
                );
            }
        }
    }

    #[test]
    fn write_ini_f64_preserves_non_utf8_and_utf8_bytes_and_line_endings() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-ini-bytes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let ini_crlf = tmp.join("Mixed.ini");
        let original = b"; caf\xe9 comment\r\n; utf8 \xe2\x98\x85 note\r\n[Main]\r\nfKeep=1.5\r\nfTarget=2.0\r\n";
        std::fs::write(&ini_crlf, original).unwrap();

        write_ini_f64(&ini_crlf, "Main:fTarget", 3.25, 2).unwrap();
        let after_update = std::fs::read(&ini_crlf).unwrap();
        assert_eq!(
            after_update,
            b"; caf\xe9 comment\r\n; utf8 \xe2\x98\x85 note\r\n[Main]\r\nfKeep=1.5\r\nfTarget=3.25\r\n"
        );

        write_ini_f64(&ini_crlf, "Main:fAdded", 7.0, 0).unwrap();
        let after_insert = std::fs::read(&ini_crlf).unwrap();
        assert_eq!(
            after_insert,
            b"; caf\xe9 comment\r\n; utf8 \xe2\x98\x85 note\r\n[Main]\r\nfKeep=1.5\r\nfTarget=3.25\r\nfAdded=7\r\n"
        );

        // LF file with BOM and no trailing newline keeps raw bytes and adds a separator cleanly.
        let ini_lf = tmp.join("NoEofNewline.ini");
        std::fs::write(&ini_lf, b"\xef\xbb\xbf; caf\xe9 comment\n[Main]\nfKeep=1.5\nfTarget=2.0").unwrap();
        write_ini_f64(&ini_lf, "Main:fTarget", 4.5, 1).unwrap();
        assert_eq!(
            std::fs::read(&ini_lf).unwrap(),
            b"\xef\xbb\xbf; caf\xe9 comment\n[Main]\nfKeep=1.5\nfTarget=4.5\n"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn write_ini_f64_propagates_non_not_found_read_errors() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-ini-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let err = write_ini_f64(&tmp, "Main:fTarget", 3.0, 0).expect_err("directory path must fail");
        assert_ne!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(tmp.is_dir());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn read_ini_f64_and_cache_read_non_utf8_ini() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-ini-read-latin1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let ini_path = tmp.join("Win1252.ini");
        std::fs::write(&ini_path, b"; caf\xe9 header\n[Main]\nLabel=Ren\xe9\nfTarget=12.75\n").unwrap();

        assert_eq!(read_ini_f64(&ini_path, "Main:fTarget"), Some(12.75));
        assert_eq!(read_ini_f64(&ini_path, "Main:Missing"), None);

        let mut cache = IniCache::default();
        assert_eq!(cache.read_f64(&ini_path, "Main:fTarget"), Some(12.75));
        assert_eq!(cache.load_count(), 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn write_ini_f64_refuses_game_folder() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data = tmp.join("Data");
        let cfg = data.join("Config");
        std::fs::create_dir_all(&cfg).unwrap();
        let target = cfg.join("DemoMenu.ini");
        std::fs::write(&target, "[General]\nValue=1\n").unwrap();

        let res = write_ini_f64_checked(&target, "General:Value", 9.0, 0, Some(&tmp));
        assert!(res.is_err(), "write_ini_f64_checked must refuse paths inside the game folder");

        let traversal = cfg.join("..").join("Config").join("DemoMenu.ini");
        let res_dotdot = write_ini_f64_checked(&traversal, "General:Value", 9.0, 0, Some(&tmp));
        assert!(res_dotdot.is_err(), "write_ini_f64_checked must refuse unnormalized .. paths inside the game folder");

        #[cfg(windows)]
        {
            let diff_case = tmp.join("data").join("config").join("demomenu.ini");
            let res_case = write_ini_f64_checked(&diff_case, "General:Value", 9.0, 0, Some(&tmp));
            assert!(res_case.is_err(), "write_ini_f64_checked must refuse case-variant paths inside the game folder");
        }

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "[General]\nValue=1\n");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn discover_mcm_json_mods_loads_non_utf8_translation_ini() {
        let tmp = std::env::temp_dir().join(format!("nvf-mcm-discover-latin1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mcm_dir = tmp.join("MCM");
        let trans_dir = mcm_dir.join("Translations");
        std::fs::create_dir_all(&trans_dir).unwrap();

        std::fs::write(
            mcm_dir.join("DemoMenu.json"),
            r#"{"modName":"DemoMenu","displayName":"$modDisplayName","description":"$desc","submenus":{}}"#,
        )
        .unwrap();
        std::fs::write(
            trans_dir.join("DemoMenu.ini"),
            b"[Translations]\n$modDisplayName=Caf\xe9 Menu\n$desc=Pr\xe9f\xe9rence \x80\n",
        )
        .unwrap();
        // Invalid UTF-8 JSON file must be skipped cleanly instead of panicking or dropping DemoMenu.
        std::fs::write(mcm_dir.join("BadUtf8.json"), b"{\xff}").unwrap();

        let mods = discover_mcm_json_mods(&tmp);
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].mod_name, "DemoMenu");
        assert_eq!(mods[0].display_name, "Café Menu");
        assert_eq!(mods[0].description, "Préférence €");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
