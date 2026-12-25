//! Opt-in Native Bevy Mods page (`Page::Mods`) unifying [design: `docs/spec-notes/mcm.md` §7]:
//! - Legacy MCM ESP/ESM mods (`fnv_game::mcm_driver::McmDriver`)
//! - MCM Extender JSON configs (`Data/MCM/*.json` via `fnv_game::mcm_json`)
//! - Native NVForever Wasm/Luau Code Mods (`fnv_codemod::ConfigSchema`)
//!
//! **Off by default** (`NativeMcmConfig::default().enabled == false`): unmodded vanilla and
//! default modded installs stay on the baseline `StartMenu` / `MCM.xml` path (`tiles::mods`).
//! Opt in via `[UI] NativeMCM=1` in `NVForever.ini` or `NVF_PLAY_NATIVE_MCM=1`; the single
//! resolved [`NativeMcmConfig`] gates both `GameConfig::native_mcm` (before `Game::new`) and
//! the Bevy UI systems here.

use super::*;
use crate::codemods::Launch;
use crate::settings::SettingsFile;
use fnv_codemod::{ConfigKey, ConfigValue, ConfigWidget};
use fnv_game::mcm_driver::{McmDriver, McmOptionType, McmSnapshot};
use fnv_game::mcm_json::{self, IniCache, McmJsonMod, McmJsonOption, McmJsonScale};
use fnv_install::ini_get;
use fnv_util::words::{tr, trf};
use std::path::{Path, PathBuf};

/// INI section/key and environment variable for opting into Native MCM [design].
pub const INI_SECTION: &str = "UI";
pub const INI_KEY: &str = "NativeMCM";
pub const ENV_OVERRIDE: &str = "NVF_PLAY_NATIVE_MCM";

/// Maximum rows displayed at once in the mod rail and right-hand option pane [design].
pub const MAX_VISIBLE_ROWS: usize = 14;
/// Maximum rows displayed at once inside the choice-list modal [design].
pub const MAX_LIST_ROWS: usize = 10;

/// Single authoritative runtime configuration for opt-in Native MCM, propagated into both
/// `GameConfig::native_mcm` (before `Game::new`) and the Bevy UI [design].
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeMcmConfig {
    /// Default `false`: NVForever runs external `MCM.xml` / scripts unless explicitly opted in.
    pub enabled: bool,
    /// Optional Fallout New Vegas `Data` directory for discovering `Data/MCM/*.json`
    /// and read-only fallback reads from `Data/Config`.
    pub data_dir: Option<PathBuf>,
    /// Optional override for NVForever's writable mod config directory (defaults to
    /// `<home>/mods/Config` when [`Self::allow_home_writes`] is true, never `<game>/Data/Config`) [design].
    pub config_dir: Option<PathBuf>,
    /// Whether this run may write mod configs into NVForever's resolved home directory.
    /// Matches `script.rs` write-root gating: `false` during benchmarks (#5421) and unattended
    /// runs without an explicit `NVFOREVER_HOME` (and `false` by default) [design].
    pub allow_home_writes: bool,
}

fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl NativeMcmConfig {
    /// Resolve Native MCM opt-in once from environment override (`NVF_PLAY_NATIVE_MCM`)
    /// or `NVForever.ini` `[UI] NativeMCM`, defaulting to `false` [design].
    pub fn from_run(env: Option<&str>, ini: &SettingsFile) -> Self {
        let allow_home_writes = !crate::benchmark_run() && ini.0.is_some();
        Self::from_run_with_home_writes(env, ini, allow_home_writes)
    }

    /// Resolve Native MCM opt-in with explicit control over whether home writes are permitted
    /// (`!benchmark_run() && (!unattended || own_home)`, matching `script.rs`) [design].
    pub fn from_run_with_home_writes(
        env: Option<&str>,
        ini: &SettingsFile,
        allow_home_writes: bool,
    ) -> Self {
        let enabled = env
            .and_then(parse_bool_flag)
            .or_else(|| {
                let path = ini.0.as_ref()?;
                let text = std::fs::read_to_string(path).ok()?;
                let val = ini_get(&text, INI_SECTION, INI_KEY)?;
                parse_bool_flag(&val)
            })
            .unwrap_or(false);
        Self {
            enabled,
            data_dir: None,
            config_dir: None,
            allow_home_writes,
        }
    }

    /// Resolve Native MCM opt-in for the running application (`SettingsFile::for_run`).
    pub fn for_run(unattended: bool) -> Self {
        let env = std::env::var(ENV_OVERRIDE).ok();
        let own_home = std::env::var_os(fnv_install::HOME_ENV).is_some_and(|h| !h.is_empty());
        let allow_home_writes = !crate::benchmark_run() && (!unattended || own_home);
        Self::from_run_with_home_writes(
            env.as_deref(),
            &SettingsFile::for_run(unattended),
            allow_home_writes,
        )
    }

    pub fn resolved_data_dir(&self) -> Option<PathBuf> {
        self.data_dir.clone().or_else(fnv_game::mod_files::data_dir)
    }

    /// Pure helper resolving NVForever's writable mod config directory for a given `home`
    /// (`<home>/mods/Config` when allowed, matching `EngineHome::mods` and never the game's
    /// `Data/Config`) [design].
    pub fn config_dir_for_home(&self, home: Option<&Path>) -> Option<PathBuf> {
        if let Some(dir) = &self.config_dir {
            return Some(dir.clone());
        }
        if !self.allow_home_writes {
            return None;
        }
        home.map(|r| fnv_install::EngineHome::new(r).mods().join("Config"))
    }

    /// Writable mod config directory inside NVForever's own home (`<home>/mods/Config`),
    /// matching `mod_files` write root (`EngineHome::mods`) and never the game's `Data/Config`
    /// (`docs/design/install-layout.md`) [design]. Returns `None` during benchmarks (#5421)
    /// or unattended runs without an explicit `NVFOREVER_HOME`.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir_for_home(fnv_install::EngineHome::default_root().as_deref())
    }

    /// Read-only fallback directory under the game's `Data/Config` for initial mod defaults
    /// when no override exists in [`Self::config_dir`] yet (`docs/design/install-layout.md`) [design].
    pub fn fallback_config_dir(&self) -> Option<PathBuf> {
        self.resolved_data_dir().map(|d| d.join("Config"))
    }
}

/// Legacy `StartMenu` tile availability reported by `crate::tiles::write` so a single owner
/// reconciles `ModsEntry` cleanly without scheduling races [design].
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyModsAvailable(pub bool);

/// Which backend owns an entry in the unified Mods left rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModSource {
    LegacyMcm {
        mod_index: u32,
        name: String,
    },
    McmJson {
        json_index: usize,
        name: String,
    },
    CodeMod {
        id: String,
        name: String,
    },
}

impl ModSource {
    pub fn display_name(&self) -> &str {
        match self {
            Self::LegacyMcm { name, .. } | Self::McmJson { name, .. } | Self::CodeMod { name, .. } => name,
        }
    }

    pub fn tag(&self) -> &'static str {
        match self {
            Self::LegacyMcm { .. } => "MCM",
            Self::McmJson { .. } => "JSON",
            Self::CodeMod { .. } => "WASM",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeMcmFocus {
    #[default]
    ModRail,
    Options,
    ScaleModal,
    ListModal,
    KeybindModal,
    TextModal,
}

/// Target metadata when [`ScaleDraft`] edits a bounded numeric WASM Code Mod setting [design].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeModScaleTarget {
    pub id: String,
    pub key: String,
    pub is_int: bool,
}

/// Safe finite clamp that never panics even if bounds are malformed [design].
pub fn safe_clamp(value: f64, min: f64, max: f64) -> Option<f64> {
    if !min.is_finite() || !max.is_finite() || min > max {
        return None;
    }
    let v = if value.is_finite() { value } else { min };
    Some(v.clamp(min, max))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleDraft {
    pub title: String,
    pub multi: bool,
    pub scales: u8,
    pub active_slider: usize,
    pub labels: [String; 3],
    pub values: [f64; 3],
    pub mins: [f64; 3],
    pub maxs: [f64; 3],
    pub increments: [f64; 3],
    pub decimals: [u8; 3],
    pub suffix: String,
    /// If editing a JSON mod option directly, stores `(json_index, submenu_index, option_index)`.
    pub json_target: Option<(usize, usize, usize)>,
    /// If editing a bounded numeric WASM Code Mod setting directly.
    pub codemod_target: Option<CodeModScaleTarget>,
    /// Default value to reset the active slider to when pressing `R` (JSON / Code Mod sliders).
    /// Always `None` for Legacy MCM sliders, which query the mod script via `_DefaultScale`.
    pub default_value: Option<f64>,
    /// True after `McmDriver::default_scale` has been sent and before the MCM script replies.
    pub awaiting_default: bool,
}

impl ScaleDraft {
    /// Whether pressing `R` in the slider modal can reset to a default.
    pub fn has_default(&self) -> bool {
        self.default_value.is_some() || (self.json_target.is_none() && self.codemod_target.is_none())
    }

    /// Clamp and snap `raw` to `[min, max]` and the active slider's step and decimals.
    fn snap_value(&self, idx: usize, raw: f64) -> Option<f64> {
        let idx = idx.min(2);
        let lo = self.mins[idx];
        let hi = self.maxs[idx];
        let clamped = safe_clamp(raw, lo, hi)?;
        let inc = self.increments[idx];
        let snapped = if inc.is_finite() && inc > 0.0 {
            lo + ((clamped - lo) / inc).round() * inc
        } else {
            clamped
        };
        let dec = self.decimals[idx].min(4);
        let factor = 10_f64.powi(i32::from(dec));
        let rounded = (snapped * factor).round() / factor;
        safe_clamp(rounded, lo, hi)
    }

    /// Reset the active slider to `default_value`, clamped and snapped to bounds/step.
    /// Returns `true` if a default was applied.
    pub fn reset_to_default(&mut self) -> bool {
        let Some(raw) = self.default_value else {
            return false;
        };
        if let Some(val) = self.snap_value(self.active_slider, raw) {
            self.values[self.active_slider.min(2)] = val;
            true
        } else {
            false
        }
    }

    /// Step the active slider safely; returns without panicking if bounds or increment are invalid.
    pub fn step(&mut self, dir: f64) {
        if !dir.is_finite() {
            return;
        }
        let idx = self.active_slider.min(2);
        let inc = self.increments[idx];
        if !inc.is_finite() || inc <= 0.0 {
            return;
        }
        let Some(clamped) = safe_clamp(self.values[idx] + dir * inc, self.mins[idx], self.maxs[idx]) else {
            return;
        };
        let dec = self.decimals[idx].min(4);
        let factor = 10_f64.powi(i32::from(dec));
        let rounded = (clamped * factor).round() / factor;
        if let Some(final_val) = safe_clamp(rounded, self.mins[idx], self.maxs[idx]) {
            self.values[idx] = final_val;
        }
    }

    /// Build a validated [`ScaleDraft`] from a JSON option's [`McmJsonScale`], returning `None`
    /// if bounds are non-finite, reversed (`min > max`), or increment is non-positive [design].
    pub fn try_from_json(
        title: &str,
        suffix: &str,
        scale: &McmJsonScale,
        current: f64,
        target: (usize, usize, usize),
    ) -> Option<Self> {
        Self::try_from_json_with_default(title, suffix, scale, current, target, None)
    }

    /// Like [`Self::try_from_json`], carrying an optional explicit default for `R: Default`.
    pub fn try_from_json_with_default(
        title: &str,
        suffix: &str,
        scale: &McmJsonScale,
        current: f64,
        target: (usize, usize, usize),
        default_value: Option<f64>,
    ) -> Option<Self> {
        if !scale.is_valid() {
            return None;
        }
        let val = safe_clamp(current, scale.min, scale.max)?;
        Some(Self {
            title: title.to_owned(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: [title.to_owned(), String::new(), String::new()],
            values: [val, 0.0, 0.0],
            mins: [scale.min, 0.0, 0.0],
            maxs: [scale.max, 0.0, 0.0],
            increments: [scale.increment, 1.0, 1.0],
            decimals: [scale.decimals.min(4), 0, 0],
            suffix: suffix.to_owned(),
            json_target: Some(target),
            codemod_target: None,
            default_value: default_value.filter(|v| v.is_finite()),
            awaiting_default: false,
        })
    }

    /// Build a validated [`ScaleDraft`] from a bounded numeric WASM Code Mod setting [design].
    pub fn try_from_codemod(
        id: &str,
        key: &str,
        title: &str,
        setting: &ConfigKey,
        current_raw: &str,
    ) -> Option<Self> {
        let (is_int, default_val, min, max, cur, default_step, default_dec) = match (&setting.default, &setting.min, &setting.max) {
            (ConfigValue::Int(d), Some(ConfigValue::Int(lo)), Some(ConfigValue::Int(hi))) => {
                let c = current_raw.trim().parse::<i64>().unwrap_or(*d) as f64;
                (true, *d as f64, *lo as f64, *hi as f64, c, 1.0, 0u8)
            }
            (ConfigValue::Float(d), Some(ConfigValue::Float(lo)), Some(ConfigValue::Float(hi))) => {
                let c = current_raw.trim().parse::<f64>().unwrap_or(*d);
                (false, *d, *lo, *hi, c, 0.1, 2u8)
            }
            _ => return None,
        };
        let (step, decimals, suffix) = match &setting.widget {
            Some(ConfigWidget::Slider { step, decimals, suffix }) => (
                *step,
                if is_int { 0 } else { (*decimals).min(4) },
                suffix.clone().unwrap_or_default(),
            ),
            _ => (default_step, default_dec, String::new()),
        };
        if !min.is_finite() || !max.is_finite() || min > max || !step.is_finite() || step <= 0.0 {
            return None;
        }
        let val = safe_clamp(cur, min, max)?;
        Some(Self {
            title: title.to_owned(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: [title.to_owned(), String::new(), String::new()],
            values: [val, 0.0, 0.0],
            mins: [min, 0.0, 0.0],
            maxs: [max, 0.0, 0.0],
            increments: [step, 1.0, 1.0],
            decimals: [decimals, 0, 0],
            suffix,
            json_target: None,
            codemod_target: Some(CodeModScaleTarget {
                id: id.to_owned(),
                key: key.to_owned(),
                is_int,
            }),
            default_value: default_val.is_finite().then_some(default_val),
            awaiting_default: false,
        })
    }
}

/// Backward-compatible alias returning a validated [`ScaleDraft`] (returns `None` on invalid bounds).
pub fn scale_draft_from_json(
    title: &str,
    suffix: &str,
    scale: &McmJsonScale,
    current: f64,
    target: (usize, usize, usize),
) -> Option<ScaleDraft> {
    ScaleDraft::try_from_json(title, suffix, scale, current, target)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListDraft {
    pub title: String,
    pub items: Vec<(u8, String, bool)>,
    pub cursor: usize,
    pub scroll: usize,
    pub json_target: Option<(usize, usize, usize)>,
    pub codemod_target: Option<(String, String)>,
}

/// Modal text editor draft for WASM Code Mod string / unbounded numeric settings [design].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDraft {
    pub id: String,
    pub key: String,
    pub title: String,
    pub value: String,
}

/// Interactive button markers for the native Mods page.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeMcmButton {
    ModRow(usize),
    SubMenuTab(usize),
    OptionRow(usize),
    ListPick(usize),
}

/// Keep `scroll` in range so `selected` is always visible inside a viewport of `visible_rows` [design].
pub fn adjust_scroll(scroll: &mut usize, selected: usize, total: usize, visible_rows: usize) {
    if visible_rows == 0 || total <= visible_rows {
        *scroll = 0;
        return;
    }
    let max_scroll = total - visible_rows;
    if selected < *scroll {
        *scroll = selected;
    } else if selected >= *scroll + visible_rows {
        *scroll = selected + 1 - visible_rows;
    }
    *scroll = (*scroll).min(max_scroll);
}

/// Editable submenus for a JSON mod (skips banner-only splash submenus when editable ones exist).
pub fn editable_json_submenus(jm: &McmJsonMod) -> Vec<(usize, &fnv_game::mcm_json::McmJsonSubmenu)> {
    let editable: Vec<_> = jm
        .submenus
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.enabled
                && s.options
                    .iter()
                    .any(|o| o.kind != McmOptionType::Header && o.kind != McmOptionType::Spacer)
        })
        .collect();
    if editable.is_empty() {
        jm.submenus.iter().enumerate().collect()
    } else {
        editable
    }
}

/// Resolve the active JSON submenu `(real_index, &McmJsonSubmenu)` for `selected_submenu`.
pub fn active_json_submenu(
    jm: &McmJsonMod,
    selected_submenu: usize,
) -> Option<(usize, &fnv_game::mcm_json::McmJsonSubmenu)> {
    let list = editable_json_submenus(jm);
    if list.is_empty() {
        return None;
    }
    Some(list[selected_submenu.min(list.len() - 1)])
}

/// Live UI state for Native MCM while `Page::Mods` is open.
#[derive(Resource, Default, Clone, Debug)]
pub struct NativeMcmState {
    pub mods: Vec<ModSource>,
    pub json_mods: Vec<McmJsonMod>,
    pub json_loaded: bool,
    pub selected_mod: usize,
    pub mod_scroll: usize,
    pub selected_submenu: usize,
    pub selected_option: usize,
    pub option_scroll: usize,
    pub focus: NativeMcmFocus,
    pub legacy_snapshot: McmSnapshot,
    pub active_json_values: Vec<(usize, f64)>,
    pub ini_cache: IniCache,
    pub scale_draft: Option<ScaleDraft>,
    pub list_draft: Option<ListDraft>,
    pub text_draft: Option<TextDraft>,
    pub awaiting_keybind_json: Option<(usize, usize, usize)>,
    /// Pending WASM Code Mod keybind capture: `(mod_id, key, store_numeric_scancode)`.
    pub awaiting_keybind_codemod: Option<(String, String, bool)>,
    pub search: String,
    pub was_open: bool,
    /// Last observed `(runtime_id, session_epoch)` so runtime replacement / new-game /
    /// save-load transitions invalidate discovery and transient state [design].
    pub last_session: Option<(u64, u64)>,
}

/// Filter installed code mods down to those that are currently enabled, grant `"config"`,
/// and declare at least one config key [design].
fn configurable_codemods(launch: &Launch) -> impl Iterator<Item = (&str, &fnv_codemod::Package)> {
    launch.packages().filter(|(id, _)| {
        launch.can_configure(id) && launch.schema(id).is_some_and(|s| !s.keys.is_empty())
    })
}

impl NativeMcmState {
    /// Reset all discovery, selection, scroll, cached INI, and transient modal state on
    /// runtime replacement or new-game / save-load transitions [design].
    pub fn reset_for_session_change(&mut self) {
        self.mods.clear();
        self.json_mods.clear();
        self.json_loaded = false;
        self.selected_mod = 0;
        self.mod_scroll = 0;
        self.selected_submenu = 0;
        self.selected_option = 0;
        self.option_scroll = 0;
        self.focus = NativeMcmFocus::ModRail;
        self.legacy_snapshot = McmSnapshot::default();
        self.active_json_values.clear();
        self.ini_cache.clear();
        self.scale_draft = None;
        self.list_draft = None;
        self.text_draft = None;
        self.awaiting_keybind_json = None;
        self.awaiting_keybind_codemod = None;
        self.was_open = false;
        self.last_session = None;
    }

    /// Clear transient modal / keybind / INI cache state when leaving `Page::Mods` [design].
    pub fn clear_transient_page_state(&mut self) {
        self.scale_draft = None;
        self.list_draft = None;
        self.text_draft = None;
        self.awaiting_keybind_json = None;
        self.awaiting_keybind_codemod = None;
        self.active_json_values.clear();
        self.ini_cache.clear();
        self.focus = NativeMcmFocus::ModRail;
    }

    /// Return indices into `self.mods` matching the current `search` filter.
    pub fn filtered_mod_indices(&self) -> Vec<usize> {
        let q = self.search.trim().to_ascii_lowercase();
        self.mods
            .iter()
            .enumerate()
            .filter(|(_, m)| q.is_empty() || m.display_name().to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn modal_open(&self) -> bool {
        matches!(
            self.focus,
            NativeMcmFocus::ScaleModal
                | NativeMcmFocus::ListModal
                | NativeMcmFocus::KeybindModal
                | NativeMcmFocus::TextModal
        )
    }

    /// Visible option row count for the currently active mod (1 row fewer when submenu tabs show).
    pub fn visible_option_rows(&self) -> usize {
        let has_tabs = match self.mods.get(self.selected_mod) {
            Some(ModSource::LegacyMcm { .. }) => self.legacy_snapshot.sub_menus.len() > 1,
            Some(ModSource::McmJson { json_index, .. }) => self
                .json_mods
                .get(*json_index)
                .is_some_and(|jm| editable_json_submenus(jm).len() > 1),
            _ => false,
        };
        if has_tabs {
            MAX_VISIBLE_ROWS.saturating_sub(1)
        } else {
            MAX_VISIBLE_ROWS
        }
    }

    /// Total option count for the currently selected mod / submenu.
    pub fn active_option_count(&self, launch: Option<&Launch>) -> usize {
        match self.mods.get(self.selected_mod) {
            Some(ModSource::LegacyMcm { .. }) => self.legacy_snapshot.options.len(),
            Some(ModSource::McmJson { json_index, .. }) => self
                .json_mods
                .get(*json_index)
                .and_then(|jm| active_json_submenu(jm, self.selected_submenu))
                .map_or(0, |(_, sm)| sm.options.len()),
            Some(ModSource::CodeMod { id, .. }) => launch
                .and_then(|l| l.schema(id))
                .map_or(0, |s| s.keys.len()),
            None => 0,
        }
    }

    /// Clamp `selected_option` and adjust `option_scroll` to keep it visible [design].
    pub fn clamp_option_cursor(&mut self, launch: Option<&Launch>) {
        let total = self.active_option_count(launch);
        if total == 0 {
            self.selected_option = 0;
            self.option_scroll = 0;
            return;
        }
        self.selected_option = self.selected_option.min(total - 1);
        let vis = self.visible_option_rows();
        adjust_scroll(&mut self.option_scroll, self.selected_option, total, vis);
    }

    /// Rebuild the unified mod rail from Legacy MCM, MCM Extender JSON, and Code Mods.
    pub fn rebuild_mod_list(&mut self, launch: Option<&Launch>) {
        let prev = self.mods.get(self.selected_mod).cloned();
        let mut list = Vec::new();
        for m in &self.legacy_snapshot.mods {
            list.push(ModSource::LegacyMcm {
                mod_index: m.mod_index,
                name: m.name.clone(),
            });
        }
        for (idx, jm) in self.json_mods.iter().enumerate() {
            list.push(ModSource::McmJson {
                json_index: idx,
                name: jm.display_name.clone(),
            });
        }
        if let Some(launch) = launch {
            for (id, pkg) in configurable_codemods(launch) {
                list.push(ModSource::CodeMod {
                    id: id.to_owned(),
                    name: pkg.manifest.name.clone(),
                });
            }
        }
        list.sort_by_key(|a| a.display_name().to_ascii_lowercase());
        self.selected_mod = prev
            .as_ref()
            .and_then(|p| list.iter().position(|m| m == p))
            .unwrap_or(0)
            .min(list.len().saturating_sub(1));
        self.mods = list;
        let visible_mods = self.filtered_mod_indices();
        let sel_pos = visible_mods
            .iter()
            .position(|&i| i == self.selected_mod)
            .unwrap_or(0);
        adjust_scroll(&mut self.mod_scroll, sel_pos, visible_mods.len(), MAX_VISIBLE_ROWS);
    }
}

/// Map a Bevy `KeyCode` to its Fallout: New Vegas DirectInput (DX) scancode for MCM keybinds.
pub fn keycode_to_dx_scancode(code: KeyCode) -> Option<u32> {
    Some(match code {
        KeyCode::Digit1 => 0x02,
        KeyCode::Digit2 => 0x03,
        KeyCode::Digit3 => 0x04,
        KeyCode::Digit4 => 0x05,
        KeyCode::Digit5 => 0x06,
        KeyCode::Digit6 => 0x07,
        KeyCode::Digit7 => 0x08,
        KeyCode::Digit8 => 0x09,
        KeyCode::Digit9 => 0x0A,
        KeyCode::Digit0 => 0x0B,
        KeyCode::Minus => 0x0C,
        KeyCode::Equal => 0x0D,
        KeyCode::Tab => 0x0F,
        KeyCode::KeyQ => 0x10,
        KeyCode::KeyW => 0x11,
        KeyCode::KeyE => 0x12,
        KeyCode::KeyR => 0x13,
        KeyCode::KeyT => 0x14,
        KeyCode::KeyY => 0x15,
        KeyCode::KeyU => 0x16,
        KeyCode::KeyI => 0x17,
        KeyCode::KeyO => 0x18,
        KeyCode::KeyP => 0x19,
        KeyCode::BracketLeft => 0x1A,
        KeyCode::BracketRight => 0x1B,
        KeyCode::ControlLeft => 0x1D,
        KeyCode::KeyA => 0x1E,
        KeyCode::KeyS => 0x1F,
        KeyCode::KeyD => 0x20,
        KeyCode::KeyF => 0x21,
        KeyCode::KeyG => 0x22,
        KeyCode::KeyH => 0x23,
        KeyCode::KeyJ => 0x24,
        KeyCode::KeyK => 0x25,
        KeyCode::KeyL => 0x26,
        KeyCode::Semicolon => 0x27,
        KeyCode::Quote => 0x28,
        KeyCode::Backquote => 0x29,
        KeyCode::ShiftLeft => 0x2A,
        KeyCode::Backslash => 0x2B,
        KeyCode::KeyZ => 0x2C,
        KeyCode::KeyX => 0x2D,
        KeyCode::KeyC => 0x2E,
        KeyCode::KeyV => 0x2F,
        KeyCode::KeyB => 0x30,
        KeyCode::KeyN => 0x31,
        KeyCode::KeyM => 0x32,
        KeyCode::Comma => 0x33,
        KeyCode::Period => 0x34,
        KeyCode::Slash => 0x35,
        KeyCode::ShiftRight => 0x36,
        KeyCode::AltLeft => 0x38,
        KeyCode::Space => 0x39,
        KeyCode::CapsLock => 0x3A,
        KeyCode::F1 => 0x3B,
        KeyCode::F2 => 0x3C,
        KeyCode::F3 => 0x3D,
        KeyCode::F4 => 0x3E,
        KeyCode::F5 => 0x3F,
        KeyCode::F6 => 0x40,
        KeyCode::F7 => 0x41,
        KeyCode::F8 => 0x42,
        KeyCode::F9 => 0x43,
        KeyCode::F10 => 0x44,
        KeyCode::F11 => 0x57,
        KeyCode::F12 => 0x58,
        KeyCode::ControlRight => 0x9D,
        KeyCode::AltRight => 0xB8,
        KeyCode::Home => 0xC7,
        KeyCode::ArrowUp => 0xC8,
        KeyCode::PageUp => 0xC9,
        KeyCode::ArrowLeft => 0xCB,
        KeyCode::ArrowRight => 0xCD,
        KeyCode::End => 0xCF,
        KeyCode::ArrowDown => 0xD0,
        KeyCode::PageDown => 0xD1,
        KeyCode::Insert => 0xD2,
        KeyCode::Delete => 0xD3,
        _ => return None,
    })
}

fn format_json_value(opt: &McmJsonOption, val: f64) -> String {
    match opt.kind {
        McmOptionType::Toggle => tr(if val != 0.0 { "On" } else { "Off" }).to_owned(),
        McmOptionType::Checkbox => if val != 0.0 { "[X]".into() } else { "[ ]".into() },
        McmOptionType::ChoiceList => {
            let idx = val.round() as usize;
            opt.strings.get(idx).cloned().unwrap_or_else(|| format!("{idx}"))
        }
        McmOptionType::ScaleInt | McmOptionType::ScaleFloat => {
            let dec = opt.scale.as_ref().map_or(0, |s| s.decimals);
            let s = if dec == 0 {
                format!("{}", val.round() as i64)
            } else {
                format!("{:.*}", dec as usize, val)
            };
            if opt.suffix.is_empty() { s } else { format!("{s}{}", opt.suffix) }
        }
        McmOptionType::Keybind => format!("DX 0x{:02X}", val.round() as u32),
        McmOptionType::Action => format!("[{}]", tr("Activate")),
        McmOptionType::Header | McmOptionType::Spacer => String::new(),
        _ => format!("{val}"),
    }
}

/// Shared selection helper used by both keyboard and pointer handlers [design].
fn select_mod_at(state: &mut NativeMcmState, idx: usize, game: Option<&mut fnv_game::Game<'_>>) {
    if idx >= state.mods.len() {
        return;
    }
    state.selected_mod = idx;
    state.selected_option = 0;
    state.option_scroll = 0;
    state.selected_submenu = 0;
    let visible_mods = state.filtered_mod_indices();
    let sel_pos = visible_mods.iter().position(|&i| i == idx).unwrap_or(0);
    adjust_scroll(&mut state.mod_scroll, sel_pos, visible_mods.len(), MAX_VISIBLE_ROWS);
    if let Some(ModSource::LegacyMcm { mod_index, .. }) = state.mods.get(idx) {
        if let Some(g) = game {
            McmDriver::select_mod(g, *mod_index, 0);
        }
    }
}

/// Shared submenu selection helper used by both keyboard and pointer handlers [design].
fn select_submenu_at(state: &mut NativeMcmState, tab_idx: usize, game: Option<&mut fnv_game::Game<'_>>) {
    state.selected_submenu = tab_idx;
    state.selected_option = 0;
    state.option_scroll = 0;
    if let Some(ModSource::LegacyMcm { mod_index, .. }) = state.mods.get(state.selected_mod) {
        if let Some(sm) = state.legacy_snapshot.sub_menus.get(tab_idx) {
            if let Some(g) = game {
                McmDriver::select_mod(g, *mod_index, sm.id);
            }
        }
    }
}

/// Single shared activation routine used by BOTH keyboard (`Enter`/`Space`) and pointer
/// (`NativeMcmButton::OptionRow`) across all three backends (Legacy MCM, JSON Extender,
/// and WASM Code Mods) [design].
pub(super) fn activate_selected_option(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    launch: Option<&Launch>,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    let config_dir = cfg.config_dir();
    let fallback_config_dir = cfg.fallback_config_dir();
    let active = state.mods.get(state.selected_mod).cloned();
    match active {
        Some(ModSource::LegacyMcm { .. }) => {
            if let Some(opt) = state.legacy_snapshot.options.get(state.selected_option) {
                if let Some(g) = game {
                    McmDriver::hover_option(g, opt.id);
                    McmDriver::activate_option(g, opt.id);
                }
            }
        }
        Some(ModSource::McmJson { json_index, .. }) => {
            if let Some(jm) = state.json_mods.get(json_index).cloned() {
                if let Some((sm_idx, sm)) = active_json_submenu(&jm, state.selected_submenu) {
                    if let Some(opt) = sm.options.get(state.selected_option) {
                        if !opt.enabled {
                            return;
                        }
                        let cur = game
                            .as_deref()
                            .map(|g| {
                                mcm_json::read_option_value_cached_with_fallback(
                                    g,
                                    jm.save_file.as_deref(),
                                    opt,
                                    config_dir.as_deref(),
                                    fallback_config_dir.as_deref(),
                                    &mut state.ini_cache,
                                )
                            })
                            .unwrap_or(0.0);
                        match opt.kind {
                            McmOptionType::Toggle | McmOptionType::Checkbox => {
                                let next = if cur != 0.0 { 0.0 } else { 1.0 };
                                if let Some(g) = game {
                                    mcm_json::write_option_value_cached(
                                        g,
                                        jm.save_file.as_deref(),
                                        opt,
                                        next,
                                        config_dir.as_deref(),
                                        &mut state.ini_cache,
                                    );
                                }
                            }
                            McmOptionType::ScaleInt | McmOptionType::ScaleFloat => {
                                let sc = opt.scale.clone().unwrap_or_default();
                                if let Some(draft) = ScaleDraft::try_from_json_with_default(
                                    &opt.title,
                                    &opt.suffix,
                                    &sc,
                                    cur,
                                    (json_index, sm_idx, state.selected_option),
                                    opt.explicit_default(),
                                ) {
                                    state.scale_draft = Some(draft);
                                    state.focus = NativeMcmFocus::ScaleModal;
                                }
                            }
                            McmOptionType::ChoiceList => {
                                if opt.strings.is_empty() {
                                    return;
                                }
                                let items: Vec<_> = opt
                                    .strings
                                    .iter()
                                    .enumerate()
                                    .map(|(i, s)| ((i + 1) as u8, s.clone(), true))
                                    .collect();
                                let cursor = (cur.round() as usize).min(items.len().saturating_sub(1));
                                let mut scroll = 0;
                                adjust_scroll(&mut scroll, cursor, items.len(), MAX_LIST_ROWS);
                                state.list_draft = Some(ListDraft {
                                    title: opt.title.clone(),
                                    items,
                                    cursor,
                                    scroll,
                                    json_target: Some((json_index, sm_idx, state.selected_option)),
                                    codemod_target: None,
                                });
                                state.focus = NativeMcmFocus::ListModal;
                            }
                            McmOptionType::Keybind => {
                                state.awaiting_keybind_json =
                                    Some((json_index, sm_idx, state.selected_option));
                                state.focus = NativeMcmFocus::KeybindModal;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        Some(ModSource::CodeMod { id, .. }) => {
            let Some(launch) = launch else { return };
            if !launch.can_configure(&id) {
                return;
            }
            let Some(schema) = launch.schema(&id) else { return };
            let Some((key, setting)) = schema.keys.iter().nth(state.selected_option) else {
                return;
            };
            let title = setting.label.as_deref().unwrap_or(key.as_str());
            let cur = launch.configurable_value(&id, key, setting);
            if matches!(setting.default, ConfigValue::Bool(_))
                || matches!(setting.widget, Some(ConfigWidget::Toggle))
            {
                let next = if cur == "true" { "false" } else { "true" }.to_owned();
                codemod_settings::queue_config(commands, id, key.clone(), next);
            } else if let Some(ConfigWidget::Choice(choices)) = &setting.widget {
                if choices.is_empty() {
                    return;
                }
                let items: Vec<_> = choices
                    .iter()
                    .enumerate()
                    .map(|(i, s)| ((i + 1) as u8, s.clone(), true))
                    .collect();
                let cursor = choices.iter().position(|c| c == &cur).unwrap_or(0);
                let mut scroll = 0;
                adjust_scroll(&mut scroll, cursor, items.len(), MAX_LIST_ROWS);
                state.list_draft = Some(ListDraft {
                    title: title.to_owned(),
                    items,
                    cursor,
                    scroll,
                    json_target: None,
                    codemod_target: Some((id, key.clone())),
                });
                state.focus = NativeMcmFocus::ListModal;
            } else if matches!(setting.widget, Some(ConfigWidget::Keybind)) {
                let numeric = matches!(setting.default, ConfigValue::Int(_) | ConfigValue::Float(_));
                state.awaiting_keybind_codemod = Some((id, key.clone(), numeric));
                state.focus = NativeMcmFocus::KeybindModal;
            } else if let Some(draft) = ScaleDraft::try_from_codemod(&id, key, title, setting, &cur) {
                state.scale_draft = Some(draft);
                state.focus = NativeMcmFocus::ScaleModal;
            } else {
                // Text or unbounded Int/Float: open native text editor modal.
                state.text_draft = Some(TextDraft {
                    id,
                    key: key.clone(),
                    title: title.to_owned(),
                    value: cur,
                });
                state.focus = NativeMcmFocus::TextModal;
            }
        }
        None => {}
    }
}

/// Commit the currently open [`ListDraft`] at `draft.cursor` across all three backends [design].
fn commit_list_draft(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    draft: ListDraft,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    if let Some((item_id, text, _)) = draft.items.get(draft.cursor) {
        if let Some((ji, smi, oi)) = draft.json_target {
            let config_dir = cfg.config_dir();
            if let (Some(g), Some(jm)) = (game, state.json_mods.get(ji)) {
                if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                    mcm_json::write_option_value_cached(
                        g,
                        jm.save_file.as_deref(),
                        opt,
                        f64::from(draft.cursor as u32),
                        config_dir.as_deref(),
                        &mut state.ini_cache,
                    );
                }
            }
        } else if let Some((id, key)) = draft.codemod_target {
            codemod_settings::queue_config(commands, id, key, text.clone());
        } else if let Some(g) = game {
            McmDriver::commit_list(g, *item_id);
        }
    }
    state.focus = NativeMcmFocus::Options;
}

/// Render the native two-pane Mods page (`Page::Mods`) when `NativeMcmConfig::enabled == true`.
pub(super) fn draw(
    root: &mut ChildSpawnerCommands,
    f: &Faces,
    lb: ListBox,
    state: &NativeMcmState,
    launch: Option<&Launch>,
    json_values: &[(usize, f64)],
) {
    let rail_w = 290.0_f32.min(lb.width * 0.34);
    let gap = 18.0;
    let pane_left = lb.left + rail_w + gap;
    let pane_w = (lb.width - rail_w - gap).max(200.0);
    let top = 72.0;

    // Header
    root.spawn(from_middle(lb.left, 24.0, lb.width, 40.0)).with_children(|r| {
        let count_str = state.mods.len().to_string();
        let heading = trf("Mod Configuration ({count})", &[("count", &count_str)]);
        sm_text(r, &f.title, &heading, 8.0, crate::start_menu::entry_base(&f.title), color(Shade::Bright));
    });

    // Left rail: unified list of Legacy MCM + MCM Extender JSON + Code Mods
    let visible_mods = state.filtered_mod_indices();
    let mod_scroll = state
        .mod_scroll
        .min(visible_mods.len().saturating_sub(MAX_VISIBLE_ROWS));
    for (row_idx, &mod_i) in visible_mods
        .iter()
        .skip(mod_scroll)
        .take(MAX_VISIBLE_ROWS)
        .enumerate()
    {
        let m = &state.mods[mod_i];
        let y = top + row_idx as f32 * OPTION_ROW;
        let selected = mod_i == state.selected_mod;
        let lit = selected && state.focus == NativeMcmFocus::ModRail;
        let label = fit_text(|t| f.entry.font.width(t), m.display_name(), rail_w - 86.0);
        let tag = format!("[{}]", m.tag());
        root.spawn((Button, NativeMcmButton::ModRow(mod_i), boxed(from_middle(lb.left, y, rail_w, OPTION_ROW), lit)))
            .with_children(|r| {
                let shade = if selected { Shade::Bright } else { Shade::Dim };
                sm_text(r, &f.entry, &label, 8.0, BASE, color(shade));
                let tw = f.small.font.width(&tag);
                sm_text(r, &f.small, &tag, rail_w - tw - 8.0, BASE, color(Shade::Dim));
            });
    }

    // Right pane: options for the currently selected mod (with viewport scrolling)
    let mut info_line = String::new();
    let vis_opt_rows = state.visible_option_rows();
    if let Some(active) = state.mods.get(state.selected_mod) {
        match active {
            ModSource::LegacyMcm { .. } => {
                info_line = state.legacy_snapshot.info_text.clone();
                let mut opts_top = top;
                if state.legacy_snapshot.sub_menus.len() > 1 {
                    let mut x = pane_left;
                    for (tab_i, sm) in state.legacy_snapshot.sub_menus.iter().take(6).enumerate() {
                        let title = if sm.title.is_empty() { format!("#{}", sm.id) } else { sm.title.clone() };
                        let tw = (f.small.font.width(&title) + 20.0).clamp(72.0, 180.0);
                        let active = state.legacy_snapshot.active_sub_menu == sm.id;
                        root.spawn((
                            Button,
                            NativeMcmButton::SubMenuTab(tab_i),
                            boxed(from_middle(x, top, tw, OPTION_ROW - 4.0), active),
                        ))
                        .with_children(|r| {
                            sm_text(r, &f.small, &title, 8.0, BASE - 4.0, color(if active { Shade::Bright } else { Shade::Dim }));
                        });
                        x += tw + 8.0;
                    }
                    opts_top = top + OPTION_ROW + 6.0;
                }
                let scroll = state
                    .option_scroll
                    .min(state.legacy_snapshot.options.len().saturating_sub(vis_opt_rows));
                for (vis_idx, (i, opt)) in state
                    .legacy_snapshot
                    .options
                    .iter()
                    .enumerate()
                    .skip(scroll)
                    .take(vis_opt_rows)
                    .enumerate()
                {
                    let y = opts_top + vis_idx as f32 * OPTION_ROW;
                    let selected = state.focus == NativeMcmFocus::Options && i == state.selected_option;
                    let value = match opt.kind {
                        McmOptionType::Header | McmOptionType::Spacer => String::new(),
                        McmOptionType::Toggle => {
                            if opt.value_num != 0.0 { opt.text_on.clone() } else { opt.text_off.clone() }
                        }
                        McmOptionType::Checkbox => {
                            if opt.value_num != 0.0 { "[X]".into() } else { "[ ]".into() }
                        }
                        _ => {
                            if !opt.value_text.is_empty() {
                                format!("{}{}", opt.value_text, opt.suffix)
                            } else {
                                format!("{}{}", opt.value_num, opt.suffix)
                            }
                        }
                    };
                    let shade = if opt.enabled { Shade::Bright } else { Shade::Dim };
                    let indent = f32::from(opt.indent) * 16.0;
                    let label = fit_text(|t| f.entry.font.width(t), &opt.title, pane_w * 0.78 - indent);
                    root.spawn((Button, NativeMcmButton::OptionRow(i), boxed(from_middle(pane_left, y, pane_w, OPTION_ROW), selected)))
                        .with_children(|r| {
                            sm_text(r, &f.entry, &label, 10.0 + indent, BASE, color(shade));
                            if !value.is_empty() {
                                let vw = f.entry.font.width(&value);
                                sm_text(r, &f.entry, &value, pane_w - vw - 10.0, BASE, color(shade));
                            }
                        });
                }
            }
            ModSource::McmJson { json_index, .. } => {
                if let Some(jm) = state.json_mods.get(*json_index) {
                    let tabs = editable_json_submenus(jm);
                    let active_tab = state.selected_submenu.min(tabs.len().saturating_sub(1));
                    let mut opts_top = top;
                    if tabs.len() > 1 {
                        let mut x = pane_left;
                        for (tab_i, (_, sm)) in tabs.iter().enumerate() {
                            let title = if sm.list_title.is_empty() { format!("#{}", tab_i + 1) } else { sm.list_title.clone() };
                            let tw = (f.small.font.width(&title) + 20.0).clamp(64.0, 175.0);
                            if x + tw > pane_left + pane_w {
                                break;
                            }
                            let active = tab_i == active_tab;
                            root.spawn((
                                Button,
                                NativeMcmButton::SubMenuTab(tab_i),
                                boxed(from_middle(x, top, tw, OPTION_ROW - 4.0), active),
                            ))
                            .with_children(|r| {
                                sm_text(r, &f.small, &title, 8.0, BASE - 4.0, color(if active { Shade::Bright } else { Shade::Dim }));
                            });
                            x += tw + 8.0;
                        }
                        opts_top = top + OPTION_ROW + 6.0;
                    }
                    if let Some((_, sm)) = tabs.get(active_tab) {
                        if let Some(opt) = sm.options.get(state.selected_option) {
                            info_line = opt.mouse.clone();
                        }
                        let scroll = state
                            .option_scroll
                            .min(sm.options.len().saturating_sub(vis_opt_rows));
                        for (vis_idx, (i, opt)) in sm
                            .options
                            .iter()
                            .enumerate()
                            .skip(scroll)
                            .take(vis_opt_rows)
                            .enumerate()
                        {
                            let y = opts_top + vis_idx as f32 * OPTION_ROW;
                            let selected = state.focus == NativeMcmFocus::Options && i == state.selected_option;
                            let val = json_values.iter().find(|(k, _)| *k == i).map_or(0.0, |(_, v)| *v);
                            let value = format_json_value(opt, val);
                            let shade = if opt.enabled { Shade::Bright } else { Shade::Dim };
                            let indent = f32::from(opt.indent) * 16.0;
                            let label = fit_text(|t| f.entry.font.width(t), &opt.title, pane_w * 0.78 - indent);
                            root.spawn((Button, NativeMcmButton::OptionRow(i), boxed(from_middle(pane_left, y, pane_w, OPTION_ROW), selected)))
                                .with_children(|r| {
                                    sm_text(r, &f.entry, &label, 10.0 + indent, BASE, color(shade));
                                    if !value.is_empty() {
                                        let vw = f.entry.font.width(&value);
                                        sm_text(r, &f.entry, &value, pane_w - vw - 10.0, BASE, color(shade));
                                    }
                                });
                        }
                    }
                }
            }
            ModSource::CodeMod { id, .. } => {
                if let Some(launch) = launch {
                    if let Some(schema) = launch.schema(id) {
                        let scroll = state
                            .option_scroll
                            .min(schema.keys.len().saturating_sub(vis_opt_rows));
                        for (vis_idx, (i, (key, setting))) in schema
                            .keys
                            .iter()
                            .enumerate()
                            .skip(scroll)
                            .take(vis_opt_rows)
                            .enumerate()
                        {
                            let y = top + vis_idx as f32 * OPTION_ROW;
                            let selected = state.focus == NativeMcmFocus::Options && i == state.selected_option;
                            if selected {
                                info_line = setting.description.clone().unwrap_or_default();
                                if setting.restart_required {
                                    if !info_line.is_empty() {
                                        info_line.push_str("  ");
                                    }
                                    info_line.push('[');
                                    info_line.push_str(tr("Restart required"));
                                    info_line.push(']');
                                }
                            }
                            let label_text = setting.label.as_deref().unwrap_or(key.as_str());
                            let raw_val = launch.configurable_value(id, key, setting);
                            let display_val = match (&setting.default, &setting.widget) {
                                (ConfigValue::Bool(_), _) => {
                                    tr(if raw_val == "true" { "On" } else { "Off" }).to_owned()
                                }
                                (_, Some(ConfigWidget::Slider { suffix: Some(sfx), .. })) => {
                                    format!("{raw_val}{sfx}")
                                }
                                _ => raw_val,
                            };
                            let label = fit_text(|t| f.entry.font.width(t), label_text, pane_w * 0.78);
                            root.spawn((Button, NativeMcmButton::OptionRow(i), boxed(from_middle(pane_left, y, pane_w, OPTION_ROW), selected)))
                                .with_children(|r| {
                                    sm_text(r, &f.entry, &label, 10.0, BASE, color(Shade::Bright));
                                    let vw = f.entry.font.width(&display_val);
                                    sm_text(r, &f.entry, &display_val, pane_w - vw - 10.0, BASE, color(Shade::Bright));
                                });
                        }
                    }
                }
            }
        }
    }

    // Bottom info / description bar
    if !info_line.is_empty() {
        let info_y = top + (MAX_VISIBLE_ROWS as f32 + 0.5) * OPTION_ROW;
        let clipped = fit_text(|t| f.small.font.width(t), &info_line, lb.width - 16.0);
        root.spawn(from_middle(lb.left, info_y, lb.width, 36.0)).with_children(|r| {
            sm_text(r, &f.small, &clipped, 8.0, 24.0, color(Shade::Bright));
        });
    }

    // Active modals (Scale, List, Keybind, Text)
    if let Some(scale) = &state.scale_draft {
        draw_scale_modal(root, f, lb, scale);
    } else if let Some(list) = &state.list_draft {
        draw_list_modal(root, f, lb, list);
    } else if let Some(text) = &state.text_draft {
        draw_text_modal(root, f, lb, text);
    } else if state.focus == NativeMcmFocus::KeybindModal {
        draw_keybind_modal(root, f, lb);
    }
}

fn draw_scale_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, scale: &ScaleDraft) {
    let hint = if scale.has_default() {
        tr("Left/Right: Adjust   Enter: Accept   R: Default   Esc: Cancel")
    } else {
        tr("Left/Right: Adjust   Enter: Accept   Esc: Cancel")
    };
    let count = usize::from(scale.scales.clamp(1, 3));
    let val_lines: Vec<String> = (0..count)
        .map(|i| {
            let dec = usize::from(scale.decimals[i]);
            let label = if scale.labels[i].is_empty() {
                tr("Value")
            } else {
                scale.labels[i].as_str()
            };
            format!(
                "{}: {:.*} {}  [{:.*} .. {:.*}]",
                label,
                dec,
                scale.values[i],
                scale.suffix,
                dec,
                scale.mins[i],
                dec,
                scale.maxs[i],
            )
        })
        .collect();
    let max_val_w = val_lines
        .iter()
        .map(|s| f.entry.font.width(s))
        .fold(0.0_f32, f32::max);
    let needed_w = (f.small.font.width(hint) + 36.0)
        .max(f.title.font.width(&scale.title) + 36.0)
        .max(max_val_w + 36.0);
    let width = 540.0_f32.max(needed_w).min(lb.width);
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 210.0 + f32::from(scale.scales.saturating_sub(1)) * 46.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &scale.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 42.0, color(Shade::Bright));
        for (i, val_str) in val_lines.iter().enumerate() {
            let y = 66.0 + i as f32 * 44.0;
            let shade = if i == scale.active_slider { Shade::Bright } else { Shade::Dim };
            let val_clipped = fit_text(|t| f.entry.font.width(t), val_str, width - 36.0);
            sm_text(box_root, &f.entry, &val_clipped, 18.0, y + 26.0, color(shade));
        }
        let hint_clipped = fit_text(|t| f.small.font.width(t), hint, width - 36.0);
        sm_text(box_root, &f.small, &hint_clipped, 18.0, height - 20.0, color(Shade::Dim));
    });
}

fn draw_list_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, list: &ListDraft) {
    let width = lb.width.min(480.0);
    let left = lb.left + (lb.width - width) / 2.0;
    let shown = list.items.len().clamp(1, MAX_LIST_ROWS);
    let height = 96.0 + shown as f32 * OPTION_ROW;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    let scroll = list.scroll.min(list.items.len().saturating_sub(MAX_LIST_ROWS));
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &list.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 40.0, color(Shade::Bright));
        for (vis_idx, (i, (_, text, enabled))) in list
            .items
            .iter()
            .enumerate()
            .skip(scroll)
            .take(MAX_LIST_ROWS)
            .enumerate()
        {
            let y = 56.0 + vis_idx as f32 * OPTION_ROW;
            let shade = if *enabled { Shade::Bright } else { Shade::Dim };
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ListPick(i),
                    boxed(
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(14.0),
                            top: u(y),
                            width: u(width - 28.0),
                            height: u(OPTION_ROW),
                            ..default()
                        },
                        i == list.cursor,
                    ),
                ))
                .with_children(|r| {
                    let fitted = fit_text(|t| f.entry.font.width(t), text, (width - 48.0).max(1.0));
                    sm_text(r, &f.entry, &fitted, 10.0, BASE, color(shade));
                });
        }
    });
}

fn draw_text_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, draft: &TextDraft) {
    let width = lb.width.min(540.0);
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 180.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &draft.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 42.0, color(Shade::Bright));
        let shown = format!("{}|", draft.value);
        let clipped = fit_text(|t| f.entry.font.width(t), &shown, width - 36.0);
        sm_text(box_root, &f.entry, &clipped, 18.0, 104.0, color(Shade::Bright));
        let hint = fit_text(|t| f.small.font.width(t), tr("Enter: Save   Esc: Cancel"), width - 36.0);
        sm_text(
            box_root,
            &f.small,
            &hint,
            18.0,
            height - 20.0,
            color(Shade::Dim),
        );
    });
}

fn draw_keybind_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox) {
    let width = 420.0;
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 140.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), tr("Press a control..."), width - 36.0);
        let hint_clipped = fit_text(|t| f.small.font.width(t), tr("Esc: Cancel"), width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 24.0, 62.0, color(Shade::Bright));
        sm_text(box_root, &f.small, &hint_clipped, 24.0, 108.0, color(Shade::Dim));
    });
}

/// Synchronize `NativeMcmState` and `ModsEntry` when opt-in Native MCM is enabled.
///
/// Design guarantees:
/// - **Single driver lifecycle owner:** `tiles::mods::tick` / `tiles::mods::close` own
///   `McmDriver::open` / `McmDriver::close` and `page_menu_event`; this system never opens
///   or closes `McmDriver`.
/// - **Single `ModsEntry` owner:** when `cfg.enabled` is true, this system (ordered after
///   `crate::tiles::write`) is the sole writer of `ModsEntry`, setting it `true` or `false`
///   from lightweight availability (Legacy MCM + JSON + Code Mods + `LegacyModsAvailable`).
/// - **Deferred discovery & session reset:** `json_loaded` is never latched while `script.rt`
///   is `None`; runtime replacement or save-load resets discovery, scroll, selection, caches,
///   and modal drafts.
/// - **Zero off-page snapshot / per-frame INI disk churn:** full `McmDriver::snapshot` and
///   cached JSON reads run only while `Page::Mods` is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync_native_mcm(
    cfg: Res<NativeMcmConfig>,
    paused: Res<Paused>,
    page: Res<Page>,
    mut state: ResMut<NativeMcmState>,
    mut mods_entry: ResMut<ModsEntry>,
    legacy_avail: Option<Res<LegacyModsAvailable>>,
    launch: Option<Res<Launch>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
) {
    if !cfg.enabled {
        return;
    }

    // 1. Detect runtime replacement, save-load, or teardown -> full state reset.
    let current_session = script
        .as_deref()
        .and_then(|s| s.rt.as_ref())
        .map(|rt| (rt.runtime_id, rt.session_epoch));
    if current_session != state.last_session {
        state.reset_for_session_change();
        state.last_session = current_session;
    }

    // 2. Discover Data/MCM/*.json ONLY once a live ScriptState runtime exists so
    //    requirements_met(...) always evaluates against the real Game & load order.
    if !state.json_loaded {
        if let Some(g) = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) {
            state.json_loaded = true;
            let dir = cfg.resolved_data_dir();
            let mut discovered = mcm_json::discover_mcm_json_mods_from_vfs();
            if discovered.is_empty() {
                if let Some(d) = dir.as_deref() {
                    discovered = mcm_json::discover_mcm_json_mods(d);
                }
            }
            state.json_mods = discovered
                .into_iter()
                .filter(|m| mcm_json::requirements_met(g, dir.as_deref(), &m.requirements))
                .collect();
            if !state.json_mods.is_empty() {
                info!("native mcm: discovered {} Data/MCM/*.json mod(s)", state.json_mods.len());
            }
        }
    }

    let on_mods = paused.0 && *page == Page::Mods;
    let just_opened = on_mods && !state.was_open;
    let just_closed = !on_mods && state.was_open;
    state.was_open = on_mods;

    if just_closed {
        state.clear_transient_page_state();
    }

    // 3. Off-page fast path: lightweight availability only (no driver snapshot, no INI reads).
    if !on_mods {
        let has_legacy = script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| fnv_game::mcm_shim::has_registered_legacy_mods(&rt.game));
        let has_codemods = launch
            .as_deref()
            .is_some_and(|l| configurable_codemods(l).next().is_some());
        let has_legacy_tiles = legacy_avail.as_deref().is_some_and(|a| a.0);
        mods_entry.0 = has_legacy || !state.json_mods.is_empty() || has_codemods || has_legacy_tiles;
        return;
    }

    // 4. Active Page::Mods path: read driver snapshot, rebuild unified rail, refresh cached JSON values.
    if let Some(g) = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) {
        state.legacy_snapshot = McmDriver::snapshot(g);
    }
    state.rebuild_mod_list(launch.as_deref());
    state.clamp_option_cursor(launch.as_deref());

    if just_opened {
        if let Some(ModSource::LegacyMcm { mod_index, .. }) = state.mods.get(state.selected_mod) {
            if let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) {
                McmDriver::select_mod(g, *mod_index, 0);
            }
        }
        info!(
            "native mcm: opened ({} total mods: {} legacy, {} json, {} codemods)",
            state.mods.len(),
            state.legacy_snapshot.mods.len(),
            state.json_mods.len(),
            launch.as_deref().map_or(0, |l| configurable_codemods(l).count()),
        );
    }

    // Refresh cached JSON option values for the currently selected submenu (zero per-frame INI reopens).
    state.active_json_values.clear();
    if let Some(ModSource::McmJson { json_index, .. }) = state.mods.get(state.selected_mod).cloned() {
        if let (Some(jm), Some(g)) = (
            state.json_mods.get(json_index).cloned(),
            script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game),
        ) {
            let config_dir = cfg.config_dir();
            let fallback_config_dir = cfg.fallback_config_dir();
            if let Some((_, sm)) = active_json_submenu(&jm, state.selected_submenu) {
                for (i, opt) in sm.options.iter().enumerate() {
                    let v = mcm_json::read_option_value_cached_with_fallback(
                        g,
                        jm.save_file.as_deref(),
                        opt,
                        config_dir.as_deref(),
                        fallback_config_dir.as_deref(),
                        &mut state.ini_cache,
                    );
                    state.active_json_values.push((i, v));
                }
            }
        }
    }

    // Sync legacy modals opened by a mod script (_ShowScale == 2 / _ShowList == 2)
    let st = &mut *state;
    if let Some(sm) = &st.legacy_snapshot.scale_modal {
        if let Some(draft) = st.scale_draft.as_mut() {
            if draft.awaiting_default
                && draft.json_target.is_none()
                && draft.codemod_target.is_none()
                && !st.legacy_snapshot.default_scale_pending
            {
                draft.values = sm.values;
                draft.awaiting_default = false;
            }
        } else {
            st.scale_draft = Some(ScaleDraft {
                title: sm.title.clone(),
                multi: sm.multi,
                scales: sm.scales,
                active_slider: 0,
                labels: sm.labels.clone(),
                values: sm.values,
                mins: sm.mins,
                maxs: sm.maxs,
                increments: sm.increments,
                decimals: sm.decimals,
                suffix: sm.suffix.clone(),
                json_target: None,
                codemod_target: None,
                default_value: None,
                awaiting_default: false,
            });
            st.focus = NativeMcmFocus::ScaleModal;
        }
    }
    if let Some(lm) = &state.legacy_snapshot.list_modal {
        if state.list_draft.is_none() {
            let cursor = usize::from(lm.selected.saturating_sub(1)).min(lm.items.len().saturating_sub(1));
            let mut scroll = 0;
            adjust_scroll(&mut scroll, cursor, lm.items.len(), MAX_LIST_ROWS);
            state.list_draft = Some(ListDraft {
                title: lm.title.clone(),
                items: lm.items.clone(),
                cursor,
                scroll,
                json_target: None,
                codemod_target: None,
            });
            state.focus = NativeMcmFocus::ListModal;
        }
    }
    if state.legacy_snapshot.awaiting_keybind.is_some() {
        state.focus = NativeMcmFocus::KeybindModal;
    }

    let has_legacy_tiles = legacy_avail.as_deref().is_some_and(|a| a.0);
    mods_entry.0 = !state.mods.is_empty() || has_legacy_tiles;
}

/// Handle keyboard and button input while `Page::Mods` is open in Native MCM mode.
/// Returns `true` if the user pressed Esc/Backspace at the top level to leave `Page::Mods`.
pub(super) fn handle_input(
    cfg: &NativeMcmConfig,
    keys: &ButtonInput<KeyCode>,
    typed: &[SearchKey],
    state: &mut NativeMcmState,
    launch: Option<&Launch>,
    script: Option<&mut crate::script::ScriptState>,
    commands: &mut Commands,
) -> bool {
    let mut game = script.and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    let config_dir = cfg.config_dir();

    // 1. Keybind capture modal (Legacy MCM, JSON Extender, or WASM Code Mod)
    if state.focus == NativeMcmFocus::KeybindModal {
        if keys.just_pressed(KeyCode::Escape) {
            if state.awaiting_keybind_json.is_none() && state.awaiting_keybind_codemod.is_none() {
                if let Some(g) = game.as_deref_mut() {
                    McmDriver::cancel_keybind(g);
                }
            }
            state.awaiting_keybind_json = None;
            state.awaiting_keybind_codemod = None;
            state.focus = NativeMcmFocus::Options;
            return false;
        }
        for &k in keys.get_just_pressed() {
            if let Some(dx) = keycode_to_dx_scancode(k) {
                if let Some((ji, smi, oi)) = state.awaiting_keybind_json.take() {
                    if let (Some(g), Some(jm)) = (game.as_deref_mut(), state.json_mods.get(ji)) {
                        if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                            mcm_json::write_option_value_cached(
                                g,
                                jm.save_file.as_deref(),
                                opt,
                                f64::from(dx),
                                config_dir.as_deref(),
                                &mut state.ini_cache,
                            );
                        }
                    }
                } else if let Some((id, key, numeric)) = state.awaiting_keybind_codemod.take() {
                    let val = if numeric {
                        dx.to_string()
                    } else {
                        format!("0x{dx:02X}")
                    };
                    codemod_settings::queue_config(commands, id, key, val);
                } else if let Some(g) = game.as_deref_mut() {
                    McmDriver::commit_keybind(g, dx);
                }
                state.focus = NativeMcmFocus::Options;
                return false;
            }
        }
        return false;
    }

    // 2. Text / unbounded numeric modal (WASM Code Mods)
    if state.focus == NativeMcmFocus::TextModal {
        if keys.just_pressed(KeyCode::Escape) || typed.contains(&SearchKey::Escape) {
            state.text_draft = None;
            state.focus = NativeMcmFocus::Options;
            return false;
        }
        if let Some(draft) = state.text_draft.as_mut() {
            for k in typed {
                match k {
                    SearchKey::Text(t) if draft.value.len() + t.len() <= 4096 => {
                        draft.value.push_str(t);
                    }
                    SearchKey::Backspace => {
                        draft.value.pop();
                    }
                    _ => {}
                }
            }
            if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter])
                || typed.contains(&SearchKey::Enter)
            {
                let committed = state.text_draft.take().unwrap();
                codemod_settings::queue_config(commands, committed.id, committed.key, committed.value);
                state.focus = NativeMcmFocus::Options;
            }
        }
        return false;
    }

    // 3. Scale / multi-scale modal (Legacy MCM, JSON Extender, or WASM Code Mod)
    if state.focus == NativeMcmFocus::ScaleModal {
        if keys.just_pressed(KeyCode::Escape) {
            if state
                .scale_draft
                .as_ref()
                .is_some_and(|d| d.json_target.is_none() && d.codemod_target.is_none())
            {
                if let Some(g) = game.as_deref_mut() {
                    McmDriver::cancel_scale(g);
                }
            }
            state.scale_draft = None;
            state.focus = NativeMcmFocus::Options;
            return false;
        }
        if let Some(draft) = state.scale_draft.as_mut() {
            if keys.any_just_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
                draft.awaiting_default = false;
                draft.step(-1.0);
            } else if keys.any_just_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) {
                draft.awaiting_default = false;
                draft.step(1.0);
            } else if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) && draft.scales > 1 {
                draft.active_slider = draft.active_slider.saturating_sub(1);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) && draft.scales > 1 {
                draft.active_slider = (draft.active_slider + 1).min(usize::from(draft.scales - 1));
            } else if keys.just_pressed(KeyCode::KeyR) {
                if draft.json_target.is_none() && draft.codemod_target.is_none() {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::default_scale(g);
                        draft.awaiting_default = true;
                    }
                } else {
                    draft.reset_to_default();
                }
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                // Wait for a pending legacy MCM _DefaultScale reply rather than committing a stale value.
                if draft.awaiting_default {
                    return false;
                }
                let committed = state.scale_draft.take().unwrap();
                if let Some((ji, smi, oi)) = committed.json_target {
                    if let (Some(g), Some(jm)) = (game.as_deref_mut(), state.json_mods.get(ji)) {
                        if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                            mcm_json::write_option_value_cached(
                                g,
                                jm.save_file.as_deref(),
                                opt,
                                committed.values[0],
                                config_dir.as_deref(),
                                &mut state.ini_cache,
                            );
                        }
                    }
                } else if let Some(target) = committed.codemod_target {
                    let formatted = if target.is_int {
                        format!("{}", committed.values[0].round() as i64)
                    } else {
                        format!("{:.*}", usize::from(committed.decimals[0]), committed.values[0])
                    };
                    codemod_settings::queue_config(commands, target.id, target.key, formatted);
                } else if let Some(g) = game.as_deref_mut() {
                    McmDriver::commit_scale(g, committed.values, committed.multi);
                }
                state.focus = NativeMcmFocus::Options;
            }
        }
        return false;
    }

    // 4. Choice list modal (Legacy MCM, JSON Extender, or WASM Code Mod)
    if state.focus == NativeMcmFocus::ListModal {
        if keys.just_pressed(KeyCode::Escape) {
            if state
                .list_draft
                .as_ref()
                .is_some_and(|d| d.json_target.is_none() && d.codemod_target.is_none())
            {
                if let Some(g) = game.as_deref_mut() {
                    McmDriver::cancel_list(g);
                }
            }
            state.list_draft = None;
            state.focus = NativeMcmFocus::Options;
            return false;
        }
        if let Some(draft) = state.list_draft.as_mut() {
            if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                draft.cursor = draft.cursor.saturating_sub(1);
                adjust_scroll(&mut draft.scroll, draft.cursor, draft.items.len(), MAX_LIST_ROWS);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) && !draft.items.is_empty() {
                draft.cursor = (draft.cursor + 1).min(draft.items.len() - 1);
                adjust_scroll(&mut draft.scroll, draft.cursor, draft.items.len(), MAX_LIST_ROWS);
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                let committed = state.list_draft.take().unwrap();
                commit_list_draft(cfg, state, committed, game.as_deref_mut(), commands);
            }
        }
        return false;
    }

    // 5. Top-level Esc/Backspace leaves Page::Mods (or backs out from Options -> ModRail)
    if keys.any_just_pressed([KeyCode::Escape, KeyCode::Backspace]) {
        if state.focus == NativeMcmFocus::Options {
            state.focus = NativeMcmFocus::ModRail;
            return false;
        }
        return true;
    }

    // 6. Switch between ModRail and Options
    if keys.just_pressed(KeyCode::Tab) {
        state.focus = match state.focus {
            NativeMcmFocus::ModRail => NativeMcmFocus::Options,
            _ => NativeMcmFocus::ModRail,
        };
        return false;
    }

    match state.focus {
        NativeMcmFocus::ModRail => {
            if !state.mods.is_empty() {
                let mut next_mod = state.selected_mod;
                if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                    next_mod = next_mod.saturating_sub(1);
                } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
                    next_mod = (next_mod + 1).min(state.mods.len() - 1);
                }
                if next_mod != state.selected_mod {
                    select_mod_at(state, next_mod, game.as_deref_mut());
                }
                if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::ArrowRight, KeyCode::KeyD]) {
                    if let Some(ModSource::LegacyMcm { mod_index, .. }) = state.mods.get(state.selected_mod) {
                        if let Some(g) = game.as_deref_mut() {
                            McmDriver::select_mod(g, *mod_index, 0);
                        }
                    }
                    state.focus = NativeMcmFocus::Options;
                }
            }
        }
        NativeMcmFocus::Options => {
            if keys.any_just_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
                state.focus = NativeMcmFocus::ModRail;
                return false;
            }
            if keys.just_pressed(KeyCode::KeyR) {
                if let Some(ModSource::LegacyMcm { .. }) = state.mods.get(state.selected_mod) {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::request_defaults(g);
                    }
                }
                return false;
            }
            // Submenu switching via PageUp/PageDown or [ / ]
            let active = state.mods.get(state.selected_mod).cloned();
            let tab_count = match &active {
                Some(ModSource::LegacyMcm { .. }) => state.legacy_snapshot.sub_menus.len(),
                Some(ModSource::McmJson { json_index, .. }) => state
                    .json_mods
                    .get(*json_index)
                    .map_or(0, |jm| editable_json_submenus(jm).len()),
                _ => 0,
            };
            if tab_count > 1 {
                if keys.any_just_pressed([KeyCode::PageUp, KeyCode::BracketLeft]) {
                    let prev_tab = state.selected_submenu.saturating_sub(1);
                    select_submenu_at(state, prev_tab, game.as_deref_mut());
                } else if keys.any_just_pressed([KeyCode::PageDown, KeyCode::BracketRight]) {
                    let next_tab = (state.selected_submenu + 1).min(tab_count - 1);
                    select_submenu_at(state, next_tab, game.as_deref_mut());
                }
            }

            let count = state.active_option_count(launch);
            if count > 0 {
                if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                    state.selected_option = state.selected_option.saturating_sub(1);
                } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
                    state.selected_option = (state.selected_option + 1).min(count - 1);
                }
                state.clamp_option_cursor(launch);
                if let Some(ModSource::LegacyMcm { .. }) = &active {
                    if let Some(opt) = state.legacy_snapshot.options.get(state.selected_option) {
                        if let Some(g) = game.as_deref_mut() {
                            McmDriver::hover_option(g, opt.id);
                        }
                    }
                }
                if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                    activate_selected_option(cfg, state, launch, game, commands);
                }
            }
        }
        _ => {}
    }
    false
}

/// Root marker for the Native MCM Bevy UI overlay spawned on `Page::Mods`.
#[derive(Component)]
pub struct NativeModsRoot;

/// Dedicated Bevy input system for Native MCM while `Page::Mods` is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn native_mods_input_system(
    cfg: Res<NativeMcmConfig>,
    paused: Res<Paused>,
    mut page: ResMut<Page>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    search_keys: Option<Res<SearchKeys>>,
    mut state: ResMut<NativeMcmState>,
    launch: Option<Res<Launch>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    clicks: Query<(&PointerState, &NativeMcmButton), Changed<PointerState>>,
    mut commands: Commands,
) {
    if !cfg.enabled || !paused.0 || *page != Page::Mods {
        return;
    }

    // Handle pointer clicks via the exact same shared helpers as keyboard input.
    for (pointer, btn) in &clicks {
        if *pointer != PointerState::Pressed {
            continue;
        }
        let mut game = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
        match *btn {
            NativeMcmButton::ModRow(idx) => {
                if state.modal_open() {
                    continue;
                }
                select_mod_at(&mut state, idx, game.as_deref_mut());
                state.focus = NativeMcmFocus::Options;
            }
            NativeMcmButton::SubMenuTab(tab_idx) => {
                if state.modal_open() {
                    continue;
                }
                select_submenu_at(&mut state, tab_idx, game.as_deref_mut());
                state.focus = NativeMcmFocus::Options;
            }
            NativeMcmButton::OptionRow(idx) => {
                if state.modal_open() {
                    continue;
                }
                state.selected_option = idx;
                state.focus = NativeMcmFocus::Options;
                state.clamp_option_cursor(launch.as_deref());
                activate_selected_option(
                    &cfg,
                    &mut state,
                    launch.as_deref(),
                    game.as_deref_mut(),
                    &mut commands,
                );
            }
            NativeMcmButton::ListPick(idx) => {
                let Some(draft) = state.list_draft.as_ref() else {
                    continue;
                };
                if !draft.items.get(idx).is_some_and(|(_, _, enabled)| *enabled) {
                    continue;
                }
                if let Some(mut draft) = state.list_draft.take() {
                    draft.cursor = idx;
                    commit_list_draft(&cfg, &mut state, draft, game, &mut commands);
                }
            }
        }
        break;
    }

    let typed: &[SearchKey] = search_keys.as_deref().map_or(&[], |k| k.0.as_slice());
    let was_modal_or_opts = state.modal_open() || state.focus == NativeMcmFocus::Options;
    if handle_input(
        &cfg,
        &keys,
        typed,
        &mut state,
        launch.as_deref(),
        script.as_deref_mut(),
        &mut commands,
    ) {
        info!("pause menu: native mods page closed");
        *page = Page::Main;
        keys.clear_just_pressed(KeyCode::Escape);
        keys.clear_just_pressed(KeyCode::Backspace);
    } else if was_modal_or_opts {
        keys.clear_just_pressed(KeyCode::Escape);
        keys.clear_just_pressed(KeyCode::Backspace);
    }
}

/// Dedicated Bevy UI draw system for Native MCM while `Page::Mods` is open.
/// Reads `state.active_json_values` populated by `sync_native_mcm` (zero per-frame INI disk I/O).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_native_mods_overlay(
    cfg: Res<NativeMcmConfig>,
    paused: Res<Paused>,
    page: Res<Page>,
    state: Res<NativeMcmState>,
    launch: Option<Res<Launch>>,
    look: Option<Res<PauseLook>>,
    existing: Query<Entity, With<NativeModsRoot>>,
    mut commands: Commands,
) {
    for e in &existing {
        commands.entity(e).despawn();
    }
    if !cfg.enabled || !paused.0 || *page != Page::Mods {
        return;
    }
    let Some(look) = look.as_deref() else {
        return;
    };
    let f = &look.faces;
    let lb = ListBox { left: -560.0, width: 920.0 };
    commands
        .spawn((
            NativeModsRoot,
            crate::interface::over_spread_view(full(), crate::interface::MIDDLE, true),
            BackgroundColor(Color::BLACK.with_alpha(0.72)),
            GlobalZIndex(113),
        ))
        .with_children(|root| {
            draw(root, f, lb, &state, launch.as_deref(), &state.active_json_values);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemods::m3b_tests::{discover, installed};
    use crate::script::ScriptState;
    use crate::sim::SimState;
    use crate::tiles::mods as tile_mods;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_esm::raw::{write_subrecords, Subrecord};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_game::game::RunCtx;
    use fnv_game::GameData as ScriptGameData;
    use fnv_game::mcm_shim::{
        effective_mcm_mod_index, should_suppress_quest, should_suppress_scriptrunner_file,
        synthetic_form_sig, synthetic_global_value, LegacyMcmMod, SYNTHETIC_MCM_MODS_LIST,
        SYNTHETIC_MCM_VERSION_GLOBAL,
    };
    use fnv_script::vm::XVal;
    use fnv_script::FunctionTable;
    use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World as SimWorld};
    use fnv_ui::MemSource;

    fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
        Subrecord { sig: *sig, data, extended: false }
    }

    fn z(s: &str) -> Vec<u8> {
        [s.as_bytes(), &[0]].concat()
    }

    fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
        let payload = write_subrecords(subs);
        [&sig[..], &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
    }

    fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
    }

    fn tes4() -> Vec<u8> {
        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let payload = write_subrecords(&[sub(b"HEDR", hedr)]);
        [&b"TES4"[..], &(payload.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
    }

    fn make_runtime_from_plugins(plugins: &[Plugin], native_mcm: bool) -> ScriptState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let lo = LoadOrder::new(plugins).unwrap();
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let forms: &'static FormStore = Box::leak(Box::new(FormStore::build(&lo, &schema)));
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::build(&lo, &schema)));
        let data: &'static ScriptGameData = Box::leak(Box::new(ScriptGameData::build(
            &lo,
            &schema,
            FunctionTable::load(&functions).unwrap(),
            &json,
            refs,
        )));
        let mut sim = SimState { forms, refs, world: SimWorld::new(forms, refs, SimConfig::default()) };
        let mut state = ScriptState::over_no_plugins();
        state.rt = None;
        let rt = state.init_runtime_with_native_mcm(data, &mut sim, false, None, false, native_mcm);
        state.rt = Some(rt);
        state
    }

    fn eval(g: &mut fnv_game::Game<'_>, expr: &str) -> XVal {
        g.run_query(
            &format!("scn NvfPlayEval\nBegin Function {{}}\nSetFunctionValue ({expr})\nEnd\n"),
            RunCtx::default(),
        )
        .unwrap()
    }

    #[test]
    fn production_default_config_leaves_zero_mod_runtime_vanilla_unchanged() {
        // High 1: default NativeMcmConfig is OFF; production init_runtime keeps GameConfig::native_mcm = false
        // and zero-mod scripts observe MCM absent (GetModIndex=255, IsModLoaded=0, BuildRef=0).
        let cfg = NativeMcmConfig::default();
        assert!(!cfg.enabled);
        assert!(!NativeMcmConfig::from_run(None, &SettingsFile(None)).enabled);

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], cfg.enabled);
        let g = &mut script.rt.as_mut().unwrap().game;
        assert!(!g.cfg.native_mcm);
        assert_eq!(effective_mcm_mod_index(g), None);
        assert_eq!(synthetic_form_sig(g, SYNTHETIC_MCM_MODS_LIST), None);
        assert_eq!(synthetic_global_value(g, SYNTHETIC_MCM_VERSION_GLOBAL), None);
        assert_eq!(eval(g, r#"GetModIndex "The Mod Configuration Menu.esp""#).num().unwrap(), 255.0);
        assert_eq!(eval(g, r#"IsModLoaded "The Mod Configuration Menu.esp""#).num().unwrap(), 0.0);
        assert_eq!(eval(g, "BuildRef 254 2790"), XVal::Ref(0));
        assert!(g.ui_tree.find_tile("StartMenu/MCM").is_none());

        let mut app = App::new();
        app.insert_resource(cfg)
            .insert_resource(Paused(true))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(script);
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(!app.world().resource::<ModsEntry>().0);
    }

    #[test]
    fn disabled_native_mcm_config_restores_real_legacy_mcm_path() {
        // High 2: INI/env config resolution + disabled mode preserves external MCM ESP, XML, and scripts.
        let tmp = tempfile::tempdir().unwrap();
        let ini_path = tmp.path().join("NVForever.ini");
        std::fs::write(&ini_path, "[UI]\nNativeMCM=1\n").unwrap();
        assert!(NativeMcmConfig::from_run(None, &SettingsFile(Some(ini_path.clone()))).enabled);
        assert!(!NativeMcmConfig::from_run(Some("0"), &SettingsFile(Some(ini_path))).enabled);

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mcm_quest = record(
            b"QUST",
            0x0800,
            &[sub(b"EDID", z("MCM")), sub(b"DATA", vec![1, 0, 0, 0, 0, 0, 0, 0])],
        );
        let mcm_esp = Plugin::parse(
            &[tes4(), top(b"QUST", &mcm_quest)].concat(),
            "The Mod Configuration Menu.esp".into(),
        )
        .unwrap();

        let cfg = NativeMcmConfig { enabled: false, data_dir: None, config_dir: None, allow_home_writes: false };
        let mut script = make_runtime_from_plugins(&[base, mcm_esp], cfg.enabled);
        let g = &mut script.rt.as_mut().unwrap().game;
        assert!(!g.cfg.native_mcm);
        assert!(!should_suppress_quest(g, FormId(0x0100_0800)));
        assert!(!should_suppress_scriptrunner_file(g.cfg.native_mcm, "nvse/plugins/scripts/gr_mcmextender.txt"));

        // Mount an external legacy StartMenu/MCM (WITHOUT _nvf_virtual_mcm marker).
        let xml = r#"<menu name="StartMenu"><class>&StartMenu;</class><rect name="NOGLOW_BRANCH"><rect name="main_container"></rect></rect><rect name="MCM"><_Menu>0</_Menu><hotrect name="MCM_Trigger"><_clicked>0</_clicked></hotrect></rect></menu>"#;
        let src = MemSource::default().with("menus\\options\\start_menu.xml", xml);
        g.ui_tree.load_menu(&src, "menus\\options\\start_menu.xml").unwrap();

        let mut page = tile_mods::ModsPage::default();
        tile_mods::tick(g, &mut page);
        // Legacy path does NOT mark mcm_open=true prematurely on frame 1 and does NOT install virtual MCM!
        assert!(!page.mcm_open);
        let mcm_tile = g.ui_tree.find_tile("StartMenu/MCM").unwrap();
        assert!(g.ui_tree.tile(mcm_tile).get("_nvf_virtual_mcm").is_none());

        // Legacy close unloads StartMenu (native close keeps virtual tree mounted).
        tile_mods::close(g, &mut page);
        assert!(g.ui_tree.menu("StartMenu").is_none());
    }

    #[test]
    fn unified_rail_combines_and_filters_legacy_and_json_mods() {
        let mut st = NativeMcmState::default();
        st.legacy_snapshot.mods.push(LegacyMcmMod {
            form: FormId(0x0100_0A00),
            name: "Just Assorted Mods".into(),
            mod_index: 1,
            mod_index2: 0,
        });
        st.json_mods.push(McmJsonMod {
            mod_name: "EFOV".into(),
            display_name: "Enhanced FOV".into(),
            description: String::new(),
            save_file: None,
            requirements: vec![],
            submenus: vec![],
        });
        st.rebuild_mod_list(None);
        assert_eq!(st.mods.len(), 2);
        assert_eq!(st.mods[0].display_name(), "Enhanced FOV");
        assert_eq!(st.mods[0].tag(), "JSON");
        assert_eq!(st.mods[1].display_name(), "Just Assorted Mods");
        assert_eq!(st.mods[1].tag(), "MCM");

        st.search = "fov".into();
        assert_eq!(st.filtered_mod_indices(), vec![0]);
    }

    #[test]
    fn scale_draft_rejects_invalid_bounds_and_never_panics_on_step() {
        // High 4: reversed, NaN, infinite bounds, and non-positive steps are rejected gracefully.
        assert!(scale_draft_from_json(
            "Reversed",
            "",
            &McmJsonScale { min: 100.0, max: 10.0, increment: 1.0, decimals: 0 },
            50.0,
            (0, 0, 0),
        )
        .is_none());
        assert!(scale_draft_from_json(
            "NaN",
            "",
            &McmJsonScale { min: f64::NAN, max: 10.0, increment: 1.0, decimals: 0 },
            5.0,
            (0, 0, 0),
        )
        .is_none());
        assert!(scale_draft_from_json(
            "Inf",
            "",
            &McmJsonScale { min: 0.0, max: f64::INFINITY, increment: 1.0, decimals: 0 },
            5.0,
            (0, 0, 0),
        )
        .is_none());
        assert!(scale_draft_from_json(
            "ZeroStep",
            "",
            &McmJsonScale { min: 0.0, max: 10.0, increment: 0.0, decimals: 0 },
            5.0,
            (0, 0, 0),
        )
        .is_none());

        // Stepping a manually malformed draft must be a safe no-op, never panicking f64::clamp.
        let mut malformed = ScaleDraft {
            title: "Bad".into(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: [String::new(), String::new(), String::new()],
            values: [50.0, 0.0, 0.0],
            mins: [100.0, 0.0, 0.0],
            maxs: [10.0, 0.0, 0.0],
            increments: [1.0, 1.0, 1.0],
            decimals: [0, 0, 0],
            suffix: String::new(),
            json_target: None,
            codemod_target: None,
            default_value: None,
            awaiting_default: false,
        };
        malformed.step(1.0);
        assert_eq!(malformed.values[0], 50.0);

        let mut valid = scale_draft_from_json(
            "FOV",
            " deg",
            &McmJsonScale { min: 60.0, max: 120.0, increment: 2.5, decimals: 1 },
            118.0,
            (0, 0, 0),
        )
        .expect("valid scale");
        valid.step(1.0);
        assert_eq!(valid.values[0], 120.0);
        valid.step(-1.0);
        assert_eq!(valid.values[0], 117.5);
    }

    #[test]
    fn json_discovery_defers_filtering_until_runtime_exists() {
        // M1: json_loaded must stay false when ScriptState has no runtime; once runtime arrives,
        // requirements_met filters out mods with unmet plugins/DLLs.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::write(
            mcm_dir.join("Valid.json"),
            r#"{"modName":"Valid","displayName":"Valid Mod","requirements":[{"type":"plugin","file":"FalloutNV.esm"}],"submenus":{}}"#,
        )
        .unwrap();
        std::fs::write(
            mcm_dir.join("Missing.json"),
            r#"{"modName":"Missing","displayName":"Missing Req","requirements":[{"type":"plugin","file":"DoesNotExist.esp"}],"submenus":{}}"#,
        )
        .unwrap();

        let mut app = App::new();
        let mut empty_script = ScriptState::over_no_plugins();
        empty_script.rt = None;
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: Some(tmp.path().to_path_buf()), config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(false))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(empty_script);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(!app.world().resource::<NativeMcmState>().json_loaded);
        assert!(app.world().resource::<NativeMcmState>().json_mods.is_empty());

        // Now provide the live runtime with FalloutNV.esm -> discovery runs & filters accurately.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let live_script = make_runtime_from_plugins(&[base], true);
        app.insert_resource(live_script);
        app.world_mut().run_system_once(sync_native_mcm).unwrap();

        let st = app.world().resource::<NativeMcmState>();
        assert!(st.json_loaded);
        assert_eq!(st.json_mods.len(), 1);
        assert_eq!(st.json_mods[0].mod_name, "Valid");
        assert!(app.world().resource::<ModsEntry>().0);
    }

    #[test]
    fn mods_entry_single_owner_handles_wasm_only_empty_disabled_and_removed_mods() {
        // M3: ModsEntry turns true for WASM-only, clears back to false when removed, and stays untouched when disabled.
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        let folder = installed(&home, "wasm-only", &["config"], &[]);
        std::fs::write(folder.join("config.toml"), "[val]\ntype = \"int\"\ndefault = 1\n").unwrap();
        let mut launch = discover(&home);
        launch.set_enabled("wasm-only", Some("config")).unwrap();

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: Some(tmp.path().to_path_buf()), config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(launch);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(app.world().resource::<ModsEntry>().0, "WASM-only install must expose ModsEntry");

        // Remove all WASM packages -> ModsEntry must clear back to false.
        app.world_mut().remove_resource::<Launch>();
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(!app.world().resource::<ModsEntry>().0, "empty install must clear ModsEntry to false");

        // When disabled, sync_native_mcm must not overwrite an existing ModsEntry.
        app.world_mut().resource_mut::<ModsEntry>().0 = true;
        app.world_mut().resource_mut::<NativeMcmConfig>().enabled = false;
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(app.world().resource::<ModsEntry>().0);
    }

    #[test]
    fn native_lifecycle_opens_and_closes_driver_exactly_once_per_visit() {
        // M4: tiles::mods::tick / close own McmDriver::open & close; sync_native_mcm does NOT duplicate them.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script = make_runtime_from_plugins(&[base], true);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .init_resource::<tile_mods::ModsPage>()
            .insert_resource(script);

        // Before tiles::mods::tick runs, sync_native_mcm alone must NOT open McmDriver (_Menu stays 0).
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_ne!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(1.0));
        }

        // Entering Page::Mods via tiles::mods::tick opens McmDriver exactly once.
        {
            let mut page = tile_mods::ModsPage::default();
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut st.rt.as_mut().unwrap().game;
            tile_mods::tick(g, &mut page);
            assert_eq!(page.frames, 1);
            assert!(page.mcm_open);
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(1.0));
            // Subsequent ticks do not re-open (marker trait written after open stays intact).
            g.ui_tree.set("StartMenu/MCM/_ActiveOption", fnv_ui::Value::Num(7.0));
            tile_mods::tick(g, &mut page);
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ActiveOption"), Some(7.0));
            *app.world_mut().resource_mut::<tile_mods::ModsPage>() = page;
        }
        app.world_mut().run_system_once(sync_native_mcm).unwrap();

        // Leaving Page::Mods: sync_native_mcm clears UI drafts only; does NOT close McmDriver itself.
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(1.0));
        }
        // Single authoritative close via tiles::mods::close closes McmDriver once.
        {
            let mut page = app.world().resource::<tile_mods::ModsPage>().clone();
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut st.rt.as_mut().unwrap().game;
            tile_mods::close(g, &mut page);
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(0.0));
            assert_eq!(page.frames, 0);
        }
    }

    #[test]
    fn runtime_replacement_and_save_load_reset_all_native_mcm_state() {
        // M5: save-load (session_epoch) and runtime replacement (runtime_id) reset discovery & drafts.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script1 = make_runtime_from_plugins(std::slice::from_ref(&base), true);
        let script2 = make_runtime_from_plugins(&[base], true);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(script1);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.selected_mod = 3;
            st.selected_option = 9;
            st.option_scroll = 4;
            st.awaiting_keybind_json = Some((0, 0, 1));
            st.awaiting_keybind_codemod = Some(("m".into(), "k".into(), true));
            st.text_draft = Some(TextDraft { id: "m".into(), key: "k".into(), title: "T".into(), value: "v".into() });
            st.focus = NativeMcmFocus::TextModal;
        }

        // Simulate committed save load (`session_epoch += 1`).
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().session_epoch += 1;
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let st = app.world().resource::<NativeMcmState>();
            assert_eq!(st.selected_option, 0);
            assert_eq!(st.option_scroll, 0);
            assert!(st.awaiting_keybind_json.is_none());
            assert!(st.awaiting_keybind_codemod.is_none());
            assert!(st.text_draft.is_none());
            assert_eq!(st.focus, NativeMcmFocus::ModRail);
        }

        // Simulate runtime replacement (new game).
        app.world_mut().resource_mut::<NativeMcmState>().option_scroll = 5;
        app.insert_resource(script2);
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(app.world().resource::<NativeMcmState>().option_scroll, 0);
    }

    #[test]
    fn wasm_only_install_edits_bool_choice_slider_text_and_keybind_and_pointer_matches_keyboard() {
        // M6 + M7: shared activation across pointer & keyboard for all WASM setting types + JSON.
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        let folder = installed(&home, "full-wasm", &["config"], &[]);
        std::fs::write(
            folder.join("config.toml"),
            r#"
[a_bool]
type = "bool"
default = false
label = "Enable Flag"

[b_choice]
type = "text"
default = "Low"
widget = "choice"
choices = ["Low", "Medium", "High"]

[c_slider]
type = "int"
default = 50
min = 10
max = 100
widget = "slider"
step = 5

[d_text]
type = "text"
default = "hello"
widget = "text"

[e_key]
type = "int"
default = 18
widget = "keybind"
"#,
        )
        .unwrap();
        let mut launch = discover(&home);
        launch.set_enabled("full-wasm", Some("config")).unwrap();

        let mut app = App::new();
        let mut state = NativeMcmState::default();
        state.rebuild_mod_list(Some(&launch));
        assert_eq!(state.mods.len(), 1);
        state.focus = NativeMcmFocus::Options;

        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: Some(tmp.path().to_path_buf()), config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .insert_resource(ButtonInput::<KeyCode>::default())
            .init_resource::<SearchKeys>()
            .init_resource::<PauseView>()
            .insert_resource(launch)
            .insert_resource(state);

        // 1. Pointer click on OptionRow(0) -> flips bool false -> true!
        let btn_bool = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_bool);
        assert_eq!(
            app.world().resource::<Launch>().configurable_value(
                "full-wasm",
                "a_bool",
                &app.world().resource::<Launch>().schema("full-wasm").unwrap().keys["a_bool"],
            ),
            "true"
        );

        // 2. Pointer click on OptionRow(1) -> opens Choice ListModal; pick index 2 ("High").
        let btn_choice = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(1), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_choice);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        let pick_high = app.world_mut().spawn((Button, NativeMcmButton::ListPick(2), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(pick_high);
        assert_eq!(
            app.world().resource::<Launch>().configurable_value(
                "full-wasm",
                "b_choice",
                &app.world().resource::<Launch>().schema("full-wasm").unwrap().keys["b_choice"],
            ),
            "High"
        );

        // 3. Pointer click on OptionRow(2) -> opens ScaleModal; step +5 and commit via Enter!
        let btn_slider = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(2), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_slider);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ScaleModal);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            app.world().resource::<Launch>().configurable_value(
                "full-wasm",
                "c_slider",
                &app.world().resource::<Launch>().schema("full-wasm").unwrap().keys["c_slider"],
            ),
            "55"
        );

        // 4. Pointer click on OptionRow(3) -> opens TextModal; type "!?" and press Enter!
        let btn_text = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(3), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_text);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::TextModal);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Text("!".into()), SearchKey::Enter];
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<SearchKeys>().0.clear();
        assert_eq!(
            app.world().resource::<Launch>().configurable_value(
                "full-wasm",
                "d_text",
                &app.world().resource::<Launch>().schema("full-wasm").unwrap().keys["d_text"],
            ),
            "hello!"
        );

        // 5. Pointer click on OptionRow(4) -> opens KeybindModal; press Space (DX 0x39 = 57)!
        let btn_key = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(4), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_key);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::KeybindModal);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            app.world().resource::<Launch>().configurable_value(
                "full-wasm",
                "e_key",
                &app.world().resource::<Launch>().schema("full-wasm").unwrap().keys["e_key"],
            ),
            "57"
        );
    }

    #[test]
    fn off_page_sync_skips_driver_snapshot_and_ini_cache_avoids_per_frame_reads() {
        // M8: off Page::Mods skips McmDriver::snapshot; on Page::Mods caches INI reads across frames.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        let cfg_dir = tmp.path().join("Config");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("CachedMod.ini"), "[General]\nRate=77\n").unwrap();
        std::fs::write(
            mcm_dir.join("CachedMod.json"),
            r#"{
                "modName": "CachedMod",
                "displayName": "Cached Mod",
                "saveFile": "CachedMod.ini",
                "submenus": {
                    "1": {
                        "listTitle": "Main",
                        "options": {
                            "1": {
                                "title": "Rate",
                                "type": 2,
                                "enable": 1,
                                "vars": [{ "configINI": "General:Rate", "default": 10 }],
                                "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 1 }
                            }
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script = make_runtime_from_plugins(&[base], true);

        let home_tmp = tempfile::tempdir().unwrap();
        let home_cfg_dir = fnv_install::EngineHome::new(home_tmp.path()).mods().join("Config");

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: Some(home_cfg_dir),
            allow_home_writes: false,
        })
            .insert_resource(Paused(false))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(script);

        // Off Page::Mods: ModsEntry is true via lightweight check, but snapshot and INI cache stay untouched.
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(app.world().resource::<ModsEntry>().0);
        assert_eq!(app.world().resource::<NativeMcmState>().ini_cache.load_count(), 0);
        assert!(app.world().resource::<NativeMcmState>().active_json_values.is_empty());

        // Enter Page::Mods and sync 5 consecutive frames -> home override (missing) and fallback
        // Data/Config INI are each checked from disk exactly ONCE across all 5 frames.
        app.world_mut().resource_mut::<Paused>().0 = true;
        *app.world_mut().resource_mut::<Page>() = Page::Mods;
        for _ in 0..5 {
            app.world_mut().run_system_once(sync_native_mcm).unwrap();
        }
        let st = app.world().resource::<NativeMcmState>();
        assert_eq!(st.active_json_values, vec![(0, 77.0)]);
        assert_eq!(st.ini_cache.load_count(), 2, "INI files must not be reopened every frame");
    }

    #[test]
    fn option_scrolling_keeps_selected_row_visible_across_long_lists() {
        // M9: scrolling down past MAX_VISIBLE_ROWS and back up keeps selected_option inside viewport.
        let mut st = NativeMcmState::default();
        st.legacy_snapshot.mods.push(LegacyMcmMod {
            form: FormId(0x0100_0A00),
            name: "Long Mod".into(),
            mod_index: 1,
            mod_index2: 0,
        });
        for i in 1..=25u8 {
            st.legacy_snapshot.options.push(fnv_game::mcm_driver::McmOptionRow {
                id: i,
                title: format!("Option {i}"),
                kind: McmOptionType::Toggle,
                enabled: true,
                value_text: String::new(),
                value_num: 0.0,
                indent: 0,
                highlight: true,
                text_on: "ON".into(),
                text_off: "OFF".into(),
                suffix: String::new(),
                rgb: None,
            });
        }
        st.rebuild_mod_list(None);
        st.focus = NativeMcmFocus::Options;

        let cfg = NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false };
        let mut world = World::new();
        for expected in 1..25usize {
            let mut keys = ButtonInput::<KeyCode>::default();
            keys.press(KeyCode::ArrowDown);
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut cmds = Commands::new(&mut queue, &world);
            handle_input(&cfg, &keys, &[], &mut st, None, None, &mut cmds);
            assert_eq!(st.selected_option, expected);
            let vis = st.visible_option_rows();
            assert!(
                st.selected_option >= st.option_scroll && st.selected_option < st.option_scroll + vis,
                "selected {} outside {}..{}",
                st.selected_option,
                st.option_scroll,
                st.option_scroll + vis,
            );
        }
        assert_eq!(st.option_scroll, 25 - MAX_VISIBLE_ROWS);

        for expected in (0..24usize).rev() {
            let mut keys = ButtonInput::<KeyCode>::default();
            keys.press(KeyCode::ArrowUp);
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut cmds = Commands::new(&mut queue, &world);
            handle_input(&cfg, &keys, &[], &mut st, None, None, &mut cmds);
            assert_eq!(st.selected_option, expected);
            let vis = st.visible_option_rows();
            assert!(
                st.selected_option >= st.option_scroll && st.selected_option < st.option_scroll + vis,
                "selected {} outside {}..{}",
                st.selected_option,
                st.option_scroll,
                st.option_scroll + vis,
            );
        }
        assert_eq!(st.option_scroll, 0);
        let _ = &mut world;
    }

    #[test]
    fn dx_scancode_mapping_matches_fnv_keys() {
        assert_eq!(keycode_to_dx_scancode(KeyCode::KeyE), Some(0x12));
        assert_eq!(keycode_to_dx_scancode(KeyCode::Space), Some(0x39));
        assert_eq!(keycode_to_dx_scancode(KeyCode::F5), Some(0x3F));
    }

    #[test]
    fn active_json_submenu_skips_banner_only_splash() {
        let jm = mcm_json::parse_mcm_json(
            r#"{
                "modName": "EFOV",
                "displayName": "Enhanced FOV",
                "submenus": {
                    "0": { "listTitle": "", "enable": 1, "options": { "1": { "title": "", "type": 0, "enable": 1 } } },
                    "1": { "listTitle": "FOV", "enable": 1, "options": { "1": { "title": "1st Person", "type": 2, "enable": 1 } } },
                    "2": { "listTitle": "Misc", "enable": 1, "options": { "1": { "title": "Enable", "type": 5, "enable": 1 } } }
                }
            }"#,
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let (idx0, sm0) = active_json_submenu(&jm, 0).unwrap();
        assert_eq!(idx0, 1);
        assert_eq!(sm0.list_title, "FOV");
        let (idx1, sm1) = active_json_submenu(&jm, 1).unwrap();
        assert_eq!(idx1, 2);
        assert_eq!(sm1.list_title, "Misc");
    }

    #[test]
    fn native_mcm_config_dir_uses_home_not_data_config() {
        let game_tmp = tempfile::tempdir().unwrap();
        let data_dir = game_tmp.path().join("Data");
        let home_tmp = tempfile::tempdir().unwrap();
        let expected_home_cfg = fnv_install::EngineHome::new(home_tmp.path()).mods().join("Config");

        // When home writes are allowed, resolves under <home>/mods/Config (never Data/Config).
        let cfg = NativeMcmConfig {
            enabled: true,
            data_dir: Some(data_dir.clone()),
            config_dir: None,
            allow_home_writes: true,
        };
        let resolved = cfg.config_dir_for_home(Some(home_tmp.path()));
        assert_eq!(resolved.as_deref(), Some(expected_home_cfg.as_path()));
        assert!(!resolved.unwrap().starts_with(&data_dir));
        assert_eq!(cfg.fallback_config_dir().as_deref(), Some(data_dir.join("Config").as_path()));
        assert_eq!(cfg.config_dir_for_home(None), None);

        // Unattended runs without NVFOREVER_HOME (or benchmarks) disable home writes while
        // preserving read-only fallback reads from Data/Config.
        let unattended_no_home = NativeMcmConfig::from_run_with_home_writes(Some("1"), &SettingsFile(None), false);
        assert!(unattended_no_home.enabled);
        assert_eq!(unattended_no_home.config_dir_for_home(Some(home_tmp.path())), None);
        assert_eq!(
            NativeMcmConfig { data_dir: Some(data_dir.clone()), ..unattended_no_home }.fallback_config_dir().as_deref(),
            Some(data_dir.join("Config").as_path()),
        );

        // Unattended with explicit NVFOREVER_HOME permits writes under that home.
        let ini_path = home_tmp.path().join("NVForever.ini");
        std::fs::write(&ini_path, "[UI]\nNativeMCM=1\n").unwrap();
        let unattended_own_home = NativeMcmConfig::from_run_with_home_writes(None, &SettingsFile(Some(ini_path)), true);
        assert!(unattended_own_home.enabled);
        assert_eq!(
            unattended_own_home.config_dir_for_home(Some(home_tmp.path())).as_deref(),
            Some(expected_home_cfg.as_path()),
        );

        // Explicit config_dir override takes precedence even when allow_home_writes is false.
        let override_dir = home_tmp.path().join("custom-config");
        let cfg_override = NativeMcmConfig {
            enabled: true,
            data_dir: Some(data_dir),
            config_dir: Some(override_dir.clone()),
            allow_home_writes: false,
        };
        assert_eq!(cfg_override.config_dir_for_home(Some(home_tmp.path())).as_deref(), Some(override_dir.as_path()));
    }

    #[test]
    fn saving_json_option_writes_to_home_config_and_leaves_data_config_untouched() {
        let game_tmp = tempfile::tempdir().unwrap();
        let data_dir = game_tmp.path().join("Data");
        let mcm_dir = data_dir.join("MCM");
        let data_cfg_dir = data_dir.join("Config");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::create_dir_all(&data_cfg_dir).unwrap();

        let original_ini = "[General]\nRate=77\nKeep=42\n";
        let data_ini = data_cfg_dir.join("DemoMenu.ini");
        std::fs::write(&data_ini, original_ini).unwrap();
        std::fs::write(
            mcm_dir.join("DemoMenu.json"),
            r#"{
                "modName": "DemoMenu",
                "displayName": "Demo Menu",
                "saveFile": "DemoMenu.ini",
                "submenus": {
                    "1": {
                        "listTitle": "Main",
                        "options": {
                            "1": {
                                "title": "Rate",
                                "type": 2,
                                "enable": 1,
                                "vars": [{ "configINI": "General:Rate", "default": 10 }],
                                "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 1 }
                            },
                            "2": {
                                "title": "Keep",
                                "type": 2,
                                "enable": 1,
                                "vars": [{ "configINI": "General:Keep", "default": 5 }],
                                "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 1 }
                            }
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        let home_tmp = tempfile::tempdir().unwrap();
        let home_cfg_dir = fnv_install::EngineHome::new(home_tmp.path()).mods().join("Config");
        let cfg = NativeMcmConfig {
            enabled: true,
            data_dir: Some(data_dir),
            config_dir: Some(home_cfg_dir.clone()),
            allow_home_writes: false,
        };

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], true);
        let mods = mcm_json::discover_mcm_json_mods(&cfg.resolved_data_dir().unwrap());
        let jm = &mods[0];
        let opt_rate = &jm.submenus[0].options[0];
        let opt_keep = &jm.submenus[0].options[1];
        let g = &mut script.rt.as_mut().unwrap().game;
        let mut cache = IniCache::default();

        // Read-only fallback reads initial values from Data/Config.
        assert_eq!(
            mcm_json::read_option_value_cached_with_fallback(
                g,
                jm.save_file.as_deref(),
                opt_rate,
                cfg.config_dir().as_deref(),
                cfg.fallback_config_dir().as_deref(),
                &mut cache,
            ),
            77.0
        );

        // Write goes ONLY into NVForever's home config directory.
        mcm_json::write_option_value_cached(
            g,
            jm.save_file.as_deref(),
            opt_rate,
            91.0,
            cfg.config_dir().as_deref(),
            &mut cache,
        );
        let home_ini = home_cfg_dir.join("DemoMenu.ini");
        assert!(home_ini.exists(), "expected override INI inside home config dir");
        assert_eq!(mcm_json::read_ini_f64(&home_ini, "General:Rate"), Some(91.0));
        assert_eq!(
            std::fs::read_to_string(&data_ini).unwrap(),
            original_ini,
            "game Data/Config INI must remain untouched"
        );

        // Home override wins for Rate; read-only fallback still supplies Keep.
        assert_eq!(
            mcm_json::read_option_value_cached_with_fallback(
                g,
                jm.save_file.as_deref(),
                opt_rate,
                cfg.config_dir().as_deref(),
                cfg.fallback_config_dir().as_deref(),
                &mut cache,
            ),
            91.0
        );
        assert_eq!(
            mcm_json::read_option_value_cached_with_fallback(
                g,
                jm.save_file.as_deref(),
                opt_keep,
                cfg.config_dir().as_deref(),
                cfg.fallback_config_dir().as_deref(),
                &mut cache,
            ),
            42.0
        );
    }

    fn pointer_mods_app(tmp: &std::path::Path) -> (App, Entity, Entity) {
        use bevy::{
            app::{HierarchyPropagatePlugin, PropagateSet},
            camera::{ComputedCameraValues, RenderTargetInfo, visibility::VisibilityPlugin},
            ui::{
                ComputedUiRenderTargetInfo, UiScale, ui_surface::UiSurface,
                update::propagate_ui_target_cameras,
            },
        };
        let home = fnv_install::EngineHome::new(tmp);
        let folder = installed(&home, "ptr-wasm", &["config"], &[]);
        std::fs::write(
            folder.join("config.toml"),
            r#"
[a_bool]
type = "bool"
default = false
label = "Enable Flag"

[b_choice]
type = "text"
default = "Low"
widget = "choice"
choices = ["Low", "Medium", "High"]
"#,
        )
        .unwrap();
        let mut launch = discover(&home);
        launch.set_enabled("ptr-wasm", Some("config")).unwrap();

        let mut state = NativeMcmState::default();
        state.rebuild_mod_list(Some(&launch));
        state.focus = NativeMcmFocus::Options;

        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::input::InputPlugin,
            bevy::asset::AssetPlugin::default(),
            bevy::transform::TransformPlugin,
            bevy::text::TextPlugin,
        ));
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins((
                VisibilityPlugin,
                HierarchyPropagatePlugin::<ComputedUiTargetCamera>::new(PostUpdate),
                HierarchyPropagatePlugin::<ComputedUiRenderTargetInfo>::new(PostUpdate),
                crate::ui_pointer::UiPointerPlugin,
            ))
            .init_resource::<UiScale>()
            .init_resource::<UiSurface>()
            .init_resource::<bevy::ui::UiStack>();
        app.add_systems(
            PostUpdate,
            (ApplyDeferred, propagate_ui_target_cameras, bevy::ui::ui_layout_system).chain(),
        );
        app.configure_sets(
            PostUpdate,
            PropagateSet::<ComputedUiTargetCamera>::default()
                .after(propagate_ui_target_cameras)
                .before(bevy::ui::ui_layout_system),
        );
        app.configure_sets(
            PostUpdate,
            PropagateSet::<ComputedUiRenderTargetInfo>::default()
                .after(propagate_ui_target_cameras)
                .before(bevy::ui::ui_layout_system),
        );
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<SearchKeys>()
        .init_resource::<PauseView>()
        .insert_resource(launch)
        .insert_resource(state)
        .add_systems(Update, native_mods_input_system);

        let camera = app
            .world_mut()
            .spawn((
                Camera2d,
                Camera {
                    computed: ComputedCameraValues {
                        target_info: Some(RenderTargetInfo {
                            physical_size: UVec2::splat(400),
                            scale_factor: 1.0,
                        }),
                        ..default()
                    },
                    ..default()
                },
            ))
            .id();
        let window = app
            .world_mut()
            .spawn((
                bevy::window::Window {
                    resolution: bevy::window::WindowResolution::new(400, 400),
                    ..default()
                },
                bevy::window::PrimaryWindow,
            ))
            .id();
        (app, window, camera)
    }

    fn layout_and_stack(app: &mut App, uinodes: Vec<Entity>) {
        for _ in 0..4 {
            app.update();
        }
        let len = uinodes.len();
        let mut stack = app.world_mut().resource_mut::<bevy::ui::UiStack>();
        stack.uinodes = uinodes;
        stack.partition.clear();
        stack.partition.push(0..len);
    }

    fn wasm_value(app: &App, key: &str) -> String {
        let launch = app.world().resource::<Launch>();
        launch.configurable_value("ptr-wasm", key, &launch.schema("ptr-wasm").unwrap().keys[key])
    }

    #[test]
    fn real_mouse_click_hovers_without_firing_activates_once_and_does_not_double_toggle() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut app, window, camera) = pointer_mods_app(tmp.path());
        let btn_bool = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::OptionRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(20.0),
                    top: px(20.0),
                    width: px(160.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        layout_and_stack(&mut app, vec![btn_bool]);
        assert_eq!(wasm_value(&app, "a_bool"), "false");

        // Moving cursor over button hovers it without toggling.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(60.0, 40.0)));
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Hovered);
        assert_eq!(wasm_value(&app, "a_bool"), "false", "hover must not activate an option");

        // Real left mouse press fires UiPointerPlugin -> PointerState::Pressed -> native_mods_input_system.
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Pressed);
        assert_eq!(wasm_value(&app, "a_bool"), "true", "mouse press must toggle the option");

        // Keeping the mouse held on the next frame must not double-toggle.
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Pressed);
        assert_eq!(wasm_value(&app, "a_bool"), "true", "held mouse must not double-toggle");

        // Release returns to Hovered without re-firing.
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Hovered);
        assert_eq!(wasm_value(&app, "a_bool"), "true");
    }

    #[test]
    fn real_touch_press_activates_native_mods_option() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut app, window, camera) = pointer_mods_app(tmp.path());
        let btn_bool = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::OptionRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(20.0),
                    top: px(80.0),
                    width: px(160.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        layout_and_stack(&mut app, vec![btn_bool]);
        assert_eq!(wasm_value(&app, "a_bool"), "false");

        app.world_mut().write_message(bevy::input::touch::TouchInput {
            window,
            id: 42,
            phase: bevy::input::touch::TouchPhase::Started,
            position: Vec2::new(60.0, 100.0),
            force: None,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Pressed);
        assert_eq!(wasm_value(&app, "a_bool"), "true", "touch press must toggle the option");

        // Held contact must not double-toggle.
        app.update();
        assert_eq!(wasm_value(&app, "a_bool"), "true");
    }

    #[test]
    fn modal_blocks_underlying_clicks_and_ignores_disabled_list_items_while_committing_enabled_pick() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut app, window, camera) = pointer_mods_app(tmp.path());

        // Underlying ModRow and OptionRow buttons laid out behind/beside the modal.
        let btn_mod = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ModRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(10.0),
                    top: px(10.0),
                    width: px(120.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        let btn_opt = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::OptionRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(150.0),
                    top: px(10.0),
                    width: px(120.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        // Blocking modal panel covering btn_opt, plus a disabled and enabled ListPick inside it.
        let modal_panel = app
            .world_mut()
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: px(140.0),
                    top: px(0.0),
                    width: px(220.0),
                    height: px(200.0),
                    ..default()
                },
                bevy::ui::FocusPolicy::Block,
                GlobalZIndex(114),
                UiTargetCamera(camera),
            ))
            .id();
        let pick_disabled = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ListPick(1),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(160.0),
                    top: px(60.0),
                    width: px(160.0),
                    height: px(36.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        let pick_enabled = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ListPick(2),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(160.0),
                    top: px(110.0),
                    width: px(160.0),
                    height: px(36.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        layout_and_stack(&mut app, vec![btn_mod, btn_opt, modal_panel, pick_disabled, pick_enabled]);

        // Open ListModal with item 1 disabled and item 2 enabled.
        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.list_draft = Some(ListDraft {
                title: "Choice".into(),
                items: vec![
                    (1, "Low".into(), true),
                    (2, "Medium".into(), false),
                    (3, "High".into(), true),
                ],
                cursor: 0,
                scroll: 0,
                json_target: None,
                codemod_target: Some(("ptr-wasm".into(), "b_choice".into())),
            });
            st.focus = NativeMcmFocus::ListModal;
        }

        // 1. Real click on uncovered underlying ModRow is ignored while modal_open().
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(50.0, 30.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();

        // 2. Real click on modal panel directly over btn_opt is blocked by FocusPolicy::Block.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(180.0, 30.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_opt).unwrap(), PointerState::None);
        assert_eq!(wasm_value(&app, "a_bool"), "false");
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();

        // 3. Real click on disabled ListPick(1) does not commit or close the modal.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(200.0, 78.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        assert_eq!(wasm_value(&app, "b_choice"), "Low");
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();

        // 4. Real click on enabled ListPick(2) commits "High" and closes the modal.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(200.0, 128.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Options);
        assert!(app.world().resource::<NativeMcmState>().list_draft.is_none());
        assert_eq!(wasm_value(&app, "b_choice"), "High");
    }

    #[test]
    fn all_modal_draw_panels_carry_focus_policy_block() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let cases: Vec<(&str, NativeMcmState)> = vec![
            (
                "scale",
                NativeMcmState {
                    focus: NativeMcmFocus::ScaleModal,
                    scale_draft: Some(ScaleDraft {
                        title: "Scale".into(),
                        multi: false,
                        scales: 1,
                        active_slider: 0,
                        labels: ["Val".into(), String::new(), String::new()],
                        values: [1.0, 0.0, 0.0],
                        mins: [0.0, 0.0, 0.0],
                        maxs: [10.0, 0.0, 0.0],
                        increments: [1.0, 1.0, 1.0],
                        decimals: [0, 0, 0],
                        suffix: String::new(),
                        json_target: None,
                        codemod_target: None,
                        default_value: None,
                        awaiting_default: false,
                    }),
                    ..default()
                },
            ),
            (
                "list",
                NativeMcmState {
                    focus: NativeMcmFocus::ListModal,
                    list_draft: Some(ListDraft {
                        title: "List".into(),
                        items: vec![(1, "One".into(), true)],
                        cursor: 0,
                        scroll: 0,
                        json_target: None,
                        codemod_target: None,
                    }),
                    ..default()
                },
            ),
            (
                "text",
                NativeMcmState {
                    focus: NativeMcmFocus::TextModal,
                    text_draft: Some(TextDraft {
                        id: "m".into(),
                        key: "k".into(),
                        title: "Text".into(),
                        value: "abc".into(),
                    }),
                    ..default()
                },
            ),
            (
                "keybind",
                NativeMcmState {
                    focus: NativeMcmFocus::KeybindModal,
                    ..default()
                },
            ),
        ];
        for (name, st) in cases {
            let mut world = World::new();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            {
                let mut cmds = Commands::new(&mut queue, &world);
                cmds.spawn(Node::default()).with_children(|root| {
                    draw(root, &look.faces, lb, &st, None, &[]);
                });
            }
            queue.apply(&mut world);
            let mut q = world.query::<(&GlobalZIndex, Option<&bevy::ui::FocusPolicy>)>();
            let panels: Vec<_> = q.iter(&world).filter(|(z, _)| z.0 == 114).collect();
            assert_eq!(panels.len(), 1, "{name} modal must spawn one panel at GlobalZIndex(114)");
            assert_eq!(
                panels[0].1,
                Some(&bevy::ui::FocusPolicy::Block),
                "{name} modal panel must carry FocusPolicy::Block"
            );
        }
    }

    fn rendered_texts(st: &NativeMcmState) -> Vec<String> {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut queue, &world);
            cmds.spawn(Node::default()).with_children(|root| {
                draw(root, &look.faces, lb, st, None, &[]);
            });
        }
        queue.apply(&mut world);
        let mut texts = Vec::new();
        let mut q = world.query::<&Text>();
        for t in q.iter(&world) {
            texts.push(t.0.clone());
        }
        texts
    }

    #[test]
    fn esc_and_backspace_at_mod_list_return_to_pause_main_without_resuming() {
        for key in [KeyCode::Escape, KeyCode::Backspace] {
            let mut app = App::new();
            app.insert_resource(NativeMcmConfig {
                enabled: true,
                data_dir: None,
                config_dir: None,
                allow_home_writes: false,
            })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .insert_resource(ModsEntry(true))
            .init_resource::<NativeMcmState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .init_resource::<PlayClock>()
            .init_resource::<PauseAid>()
            .init_resource::<PauseView>()
            .init_resource::<Settings>()
            .init_resource::<NextState<PlayState>>()
            .insert_resource(State::new(PlayState::Menu))
            .init_resource::<crate::graphics_resume::GraphicsResume>()
            .init_resource::<PageRequest>()
            .init_resource::<LoadList>()
            .init_resource::<PauseStatus>()
            .init_resource::<Listening>()
            .init_resource::<SettingsLayout>()
            .init_resource::<Assets<Image>>()
            .insert_resource(crate::save::SaveConfig::with_dir(None))
            .add_message::<crate::save::SaveRequest>()
            .add_message::<crate::save::LoadRequest>()
            .add_message::<MainMenuRequest>()
            .add_message::<AppExit>()
            .add_message::<crate::ui_sounds::UiSound>()
            .add_systems(Update, (native_mods_input_system, choose, finish_resume).chain());

            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.update();

            assert_eq!(
                *app.world().resource::<Page>(),
                Page::Main,
                "{key:?} at mod list must return to Page::Main"
            );
            assert!(
                app.world().resource::<Paused>().0,
                "{key:?} at mod list must keep pause menu open"
            );
            assert!(
                matches!(
                    app.world().resource::<NextState<PlayState>>(),
                    NextState::Unchanged
                ),
                "{key:?} at mod list must not resume PlayState"
            );
        }
    }

    #[test]
    fn scale_default_reset_works_for_legacy_mcm_json_and_codemod_and_hides_hint_without_default() {
        // 1. Legacy MCM: R requests _DefaultScale, sync updates draft after script replies, Enter commits default.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], true);
        {
            let g = &mut script.rt.as_mut().unwrap().game;
            McmDriver::open(g);
            g.ui_tree.set("StartMenu/MCM/_ShowScale", fnv_ui::Value::Num(2.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Scale/_Title", fnv_ui::Value::Str("Test Slider".into()));
            g.ui_tree.set("StartMenu/MCM/_Value", fnv_ui::Value::Num(75.0));
            g.ui_tree.set("StartMenu/MCM/_ValueMin", fnv_ui::Value::Num(0.0));
            g.ui_tree.set("StartMenu/MCM/_ValueMax", fnv_ui::Value::Num(100.0));
            g.ui_tree.set("StartMenu/MCM/_ValueIncrement", fnv_ui::Value::Num(5.0));
            g.ui_tree.set("StartMenu/MCM/_ValueDecimal", fnv_ui::Value::Num(0.0));
        }

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: None,
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SearchKeys>()
        .insert_resource(script);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ScaleModal);
        assert_eq!(
            app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            75.0
        );
        assert!(
            rendered_texts(app.world().resource::<NativeMcmState>())
                .iter()
                .any(|t| t.contains("R: Default")),
            "Legacy MCM slider must show R: Default hint"
        );

        // Press R -> requests default from script.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_DefaultScale"), Some(1.0));
        }
        assert!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().awaiting_default);

        // Sync before script responds keeps the draft waiting at 75.0.
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(
            app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            75.0
        );
        assert!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().awaiting_default);

        // Pressing Enter / NumpadEnter / Space while awaiting_default must NOT commit stale 75.0
        // or close the modal / clear _DefaultScale.
        for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.world_mut().run_system_once(native_mods_input_system).unwrap();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            let st = app.world().resource::<NativeMcmState>();
            assert_eq!(st.focus, NativeMcmFocus::ScaleModal, "{key:?} while awaiting default must keep ScaleModal open");
            let draft = st.scale_draft.as_ref().expect("scale_draft must remain open");
            assert_eq!(draft.values[0], 75.0);
            assert!(draft.awaiting_default);
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_DefaultScale"), Some(1.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ShowScale"), Some(2.0));
            assert_ne!(g.ui_tree.get_float("StartMenu/MCM/_NewValue"), Some(1.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Value"), Some(75.0));
        }

        // Script answers: puts default 30.0 in _Value, clears _DefaultScale, keeps _ShowScale = 2.
        {
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut st.rt.as_mut().unwrap().game;
            g.ui_tree.set("StartMenu/MCM/_Value", fnv_ui::Value::Num(30.0));
            g.ui_tree.set("StartMenu/MCM/_DefaultScale", fnv_ui::Value::Num(0.0));
            g.ui_tree.set("StartMenu/MCM/_ShowScale", fnv_ui::Value::Num(2.0));
        }
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let draft = app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap();
            assert_eq!(draft.values[0], 30.0);
            assert!(!draft.awaiting_default);
        }

        // Enter commits the default 30.0 back to MCM.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Value"), Some(30.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_NewValue"), Some(1.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ShowScale"), Some(0.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_DefaultScale"), Some(0.0));
        }

        // 2. JSON slider with explicit default (snapped to min/max/step) and without default.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::write(
            mcm_dir.join("JsonDefaults.json"),
            r#"{
  "modName": "JsonDefaults",
  "displayName": "JSON Defaults",
  "submenus": {
    "0": {
      "listTitle": "Main",
      "options": {
        "0": {
          "title": "With Default",
          "type": 2,
          "scale": { "valueMin": 10, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 },
          "vars": [ { "form": "00000014", "auxVar": "*_JD_With", "key": 0, "default": 52 } ]
        },
        "1": {
          "title": "No Default",
          "type": 2,
          "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 },
          "vars": [ { "form": "00000014", "auxVar": "*_JD_Without", "key": 0 } ]
        }
      }
    }
  }
}"#,
        )
        .unwrap();

        let base2 = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script2 = make_runtime_from_plugins(&[base2], true);
        {
            let g = &mut script2.rt.as_mut().unwrap().game;
            let e = g.ext.jip.aux.entry(0x14).or_default();
            e.insert("*_jd_with".into(), vec![XVal::Num(80.0)]);
            e.insert("*_jd_without".into(), vec![XVal::Num(40.0)]);
        }

        let mut japp = App::new();
        japp.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SearchKeys>()
        .insert_resource(script2);

        japp.world_mut().run_system_once(sync_native_mcm).unwrap();
        // Open option 0 ("With Default") via pointer click.
        let b0 = japp.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().despawn(b0);
        {
            let st = japp.world().resource::<NativeMcmState>();
            let draft = st.scale_draft.as_ref().unwrap();
            assert_eq!(draft.values[0], 80.0);
            assert!(draft.has_default());
            assert!(
                rendered_texts(st).iter().any(|t| t.contains("R: Default")),
                "JSON slider with explicit default must show R: Default hint"
            );
        }
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            japp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            50.0,
            "JSON default 52 must snap to min=10, step=5 -> 50"
        );
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let g = &japp.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_jd_with")).and_then(|v| v.first()),
                Some(&XVal::Num(50.0))
            );
        }

        // Open option 1 ("No Default") via pointer click.
        let b1 = japp.world_mut().spawn((Button, NativeMcmButton::OptionRow(1), PointerState::Pressed)).id();
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().despawn(b1);
        {
            let st = japp.world().resource::<NativeMcmState>();
            let draft = st.scale_draft.as_ref().unwrap();
            assert_eq!(draft.values[0], 40.0);
            assert!(!draft.has_default());
            assert!(
                rendered_texts(st).iter().all(|t| !t.contains("R: Default")),
                "JSON slider without explicit default must hide R: Default hint"
            );
        }
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            japp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            40.0,
            "pressing R on JSON slider without default must leave value unchanged"
        );

        // 3. Code Mod slider: adjusts away from default, R resets to default, Enter saves default.
        let ctmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(ctmp.path());
        let folder = installed(&home, "slider-wasm", &["config"], &[]);
        std::fs::write(
            folder.join("config.toml"),
            r#"
[gain]
type = "int"
default = 50
min = 10
max = 100
widget = "slider"
step = 5
"#,
        )
        .unwrap();
        let mut launch = discover(&home);
        launch.set_enabled("slider-wasm", Some("config")).unwrap();

        let mut st = NativeMcmState::default();
        st.rebuild_mod_list(Some(&launch));
        st.focus = NativeMcmFocus::Options;

        let mut capp = App::new();
        capp.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(ctmp.path().to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .insert_resource(ButtonInput::<KeyCode>::default())
        .init_resource::<SearchKeys>()
        .init_resource::<PauseView>()
        .insert_resource(launch)
        .insert_resource(st);

        let cb = capp.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().despawn(cb);
        assert!(
            rendered_texts(capp.world().resource::<NativeMcmState>())
                .iter()
                .any(|t| t.contains("R: Default")),
            "Code Mod slider must show R: Default hint"
        );
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            capp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            55.0
        );
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            capp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            50.0
        );
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            capp.world().resource::<Launch>().configurable_value(
                "slider-wasm",
                "gain",
                &capp.world().resource::<Launch>().schema("slider-wasm").unwrap().keys["gain"],
            ),
            "50"
        );
    }

    #[test]
    fn rebuild_mod_list_excludes_non_configurable_codemods() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());

        let disabled_dir = installed(&home, "disabled-mod", &["config"], &[]);
        std::fs::write(disabled_dir.join("config.toml"), "[val]\ntype = \"int\"\ndefault = 1\n").unwrap();

        let noconfig_dir = installed(&home, "no-config-perm", &[], &[]);
        std::fs::write(noconfig_dir.join("config.toml"), "[val]\ntype = \"int\"\ndefault = 1\n").unwrap();

        installed(&home, "empty-schema", &["config"], &[]);

        let ok_dir = installed(&home, "enabled-cfg", &["config"], &[]);
        std::fs::write(ok_dir.join("config.toml"), "[val]\ntype = \"int\"\ndefault = 1\n").unwrap();

        let mut launch = discover(&home);
        launch.set_enabled("no-config-perm", Some("")).unwrap();
        launch.set_enabled("empty-schema", Some("config")).unwrap();
        launch.set_enabled("enabled-cfg", Some("config")).unwrap();

        let mut st = NativeMcmState::default();
        st.rebuild_mod_list(Some(&launch));
        let ids: Vec<&str> = st
            .mods
            .iter()
            .filter_map(|m| match m {
                ModSource::CodeMod { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["enabled-cfg"]);
    }

    #[test]
    fn native_mcm_modals_are_opaque_and_scale_modal_fits_r_default_hint() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let scale = ScaleDraft {
            title: "Visibility Distance".into(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: ["Visibility Distance".into(), String::new(), String::new()],
            values: [25.0, 0.0, 0.0],
            mins: [5.0, 0.0, 0.0],
            maxs: [100.0, 0.0, 0.0],
            increments: [1.0, 1.0, 1.0],
            decimals: [0, 0, 0],
            suffix: "m".into(),
            json_target: None,
            codemod_target: Some(CodeModScaleTarget {
                id: "m".into(),
                key: "k".into(),
                is_int: true,
            }),
            default_value: Some(25.0),
            awaiting_default: false,
        };
        let list = ListDraft {
            title: "Style".into(),
            items: vec![(0, "Default".into(), true)],
            cursor: 0,
            scroll: 0,
            json_target: Some((0, 0, 0)),
            codemod_target: None,
        };
        let text = TextDraft {
            id: "m".into(),
            key: "k".into(),
            title: "Name".into(),
            value: "hello".into(),
        };

        let check_modal = |name: &str,
                           draw_fn: &dyn Fn(&mut ChildSpawnerCommands)|
         -> Node {
            let mut world = World::new();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            {
                let mut cmds = Commands::new(&mut queue, &world);
                cmds.spawn(Node::default()).with_children(|r| draw_fn(r));
            }
            queue.apply(&mut world);
            let mut q = world.query::<(
                &Node,
                &BackgroundColor,
                &GlobalZIndex,
                Option<&bevy::ui::FocusPolicy>,
            )>();
            let modals: Vec<_> = q
                .iter(&world)
                .filter(|(_, _, z, _)| z.0 == 114)
                .map(|(n, bg, _, fp)| (n.clone(), *bg, fp.copied()))
                .collect();
            assert_eq!(modals.len(), 1, "{name} must spawn exactly one GlobalZIndex(114) modal panel");
            let (node, bg, fp) = &modals[0];
            assert_eq!(bg.0.alpha(), 1.0, "{name} modal background must be 100% opaque");
            assert_eq!(bg.0, Color::BLACK, "{name} modal background must be Color::BLACK");
            assert_eq!(
                *fp,
                Some(bevy::ui::FocusPolicy::Block),
                "{name} modal panel must carry FocusPolicy::Block"
            );
            node.clone()
        };

        let scale_node = check_modal("scale", &|r| draw_scale_modal(r, &look.faces, lb, &scale));
        let _ = check_modal("list", &|r| draw_list_modal(r, &look.faces, lb, &list));
        let _ = check_modal("text", &|r| draw_text_modal(r, &look.faces, lb, &text));
        let _ = check_modal("keybind", &|r| draw_keybind_modal(r, &look.faces, lb));

        let scale_width = match scale_node.width {
            Val::Px(px) => px,
            Val::Vh(vh) => vh * page_h() / 100.0,
            other => panic!("expected Px or Vh width on scale modal, got {other:?}"),
        };
        let hint_w = look
            .faces
            .small
            .font
            .width("Left/Right: Adjust   Enter: Accept   R: Default   Esc: Cancel");
        assert!(
            scale_width >= hint_w + 36.0 - 0.01,
            "scale modal width {scale_width} must contain R: Default hint ({hint_w}) + 36px padding"
        );
    }

    #[test]
    fn draw_list_modal_fits_long_option_label() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let modal_width = lb.width.min(480.0);
        let max_label_w = (modal_width - 48.0).max(1.0);
        let long_label = "Extremely long option label ".repeat(6);
        assert!(long_label.len() > 100);
        assert!(look.faces.entry.font.width(&long_label) > max_label_w);

        let list = ListDraft {
            title: "Style".into(),
            items: vec![(0, long_label.clone(), true)],
            cursor: 0,
            scroll: 0,
            json_target: Some((0, 0, 0)),
            codemod_target: None,
        };

        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut queue, &world);
            cmds.spawn(Node::default()).with_children(|r| {
                draw_list_modal(r, &look.faces, lb, &list);
            });
        }
        queue.apply(&mut world);

        let mut q = world.query::<&Text>();
        let texts: Vec<String> = q.iter(&world).map(|t| t.0.clone()).collect();
        let rendered = texts
            .iter()
            .find(|t| *t != "Style")
            .expect("list modal must render the option label text");
        let rendered_w = look.faces.entry.font.width(rendered);
        assert!(
            rendered.len() < long_label.len(),
            "long list option label must be truncated, got {rendered:?}"
        );
        assert!(
            rendered.ends_with('…') || rendered.ends_with("..."),
            "truncated list option label must end with ellipsis, got {rendered:?}"
        );
        assert!(
            rendered_w <= max_label_w + 0.01,
            "rendered label width {rendered_w} must fit within {max_label_w}"
        );
    }
}
