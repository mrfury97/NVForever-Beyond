//! Opt-in Native MCM protocol driver (`McmDriver` / `McmSnapshot`) [design].
//!
//! Drives the legacy MCM `StartMenu/MCM` trait handshake (`_Menu`, `_ActiveMod`,
//! `_ActiveSubMenu`, `_ActiveOption`, `_Reset`, `_NewValue`, `_Value`, `_Value1..3`,
//! `_ShowScale`, `_ShowMultiScale`, `_ShowList`, `_Default`, `_DefaultScale`, `MCM_Info`,
//! `MCM_Options/Option1..36`, `MCM_Scale`, `MCM_List/Item1..20`, `MCM_ModList`)
//! [documented: `docs/spec-notes/mcm.md` §1, §2.1–§2.4; slot counts & `_ShowMultiScale`
//! `[hypothesis]` per `docs/spec-notes/mcm.md` §7.1 and
//! `observer check 8809-mcm-tile-tree-slots-and-capacities`] against the opt-in virtual
//! `StartMenu/MCM` tree so `Begin MenuMode 1013` mod scripts work with a native UI.

use crate::mcm_shim::{self, LegacyMcmMod};
use crate::Game;
use fnv_ui::mcm_virtual::{LIST_SLOTS, MOD_SLOTS, OPTION_SLOTS, SUBMENU_SLOTS};
use fnv_ui::Value;

/// Option widget type as encoded by MCM 1.5's `_type` trait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McmOptionType {
    /// Section heading or static label (`_type == 0`).
    Header,
    /// Choice list / dropdown popup (`_type == 1`).
    ChoiceList,
    /// Integer scale slider (`_type == 2`).
    ScaleInt,
    /// Floating-point scale slider (`_type == 2.5`).
    ScaleFloat,
    /// Keybind capture (`_type == 3`).
    Keybind,
    /// Checkbox toggle (`_type == 4`).
    Checkbox,
    /// On/Off switch toggle (`_type == 5`).
    Toggle,
    /// Action / trigger button (`_type == 6`).
    Action,
    /// Text / multi-value display (`_type == 7`).
    Text,
    /// Multi-slider scale (`_type == 8`).
    MultiScale,
    /// RGB/HSV color picker (`_type == 9`).
    Color,
    /// Spacer / hidden (`_type < 0`).
    Spacer,
}

impl McmOptionType {
    pub fn from_mcm_float(v: f64) -> Self {
        if v < 0.0 {
            return Self::Spacer;
        }
        if (v - 2.5).abs() < 0.05 {
            return Self::ScaleFloat;
        }
        match v.round() as i32 {
            0 => Self::Header,
            1 => Self::ChoiceList,
            2 => Self::ScaleInt,
            3 => Self::Keybind,
            4 => Self::Checkbox,
            5 => Self::Toggle,
            6 => Self::Action,
            7 => Self::Text,
            8 => Self::MultiScale,
            9 => Self::Color,
            _ => Self::Header,
        }
    }
}

/// One populated option row read from `StartMenu/MCM/MCM_Options/Option{id}`.
#[derive(Clone, Debug, PartialEq)]
pub struct McmOptionRow {
    pub id: u8,
    pub title: String,
    pub kind: McmOptionType,
    pub enabled: bool,
    pub value_text: String,
    pub value_num: f64,
    pub indent: u8,
    pub highlight: bool,
    pub text_on: String,
    pub text_off: String,
    pub suffix: String,
    pub rgb: Option<(u8, u8, u8)>,
}

/// One sub-menu row read from `StartMenu/MCM/MCM_ModList/SubMenu{id}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McmSubMenu {
    pub id: u8,
    pub title: String,
    pub enabled: bool,
}

/// Active slider or multi-slider modal read from `MCM` + `MCM_Scale`.
#[derive(Clone, Debug, PartialEq)]
pub struct McmScaleModal {
    pub option_id: u8,
    pub title: String,
    pub multi: bool,
    pub scales: u8,
    pub labels: [String; 3],
    pub values: [f64; 3],
    pub mins: [f64; 3],
    pub maxs: [f64; 3],
    pub increments: [f64; 3],
    pub decimals: [u8; 3],
    pub suffix: String,
}

/// Active choice-list modal read from `MCM_List`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McmListModal {
    pub option_id: u8,
    pub title: String,
    pub items: Vec<(u8, String, bool)>,
    pub selected: u8,
}

/// Complete read-only view model for the native UI layer (`nvf-play`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct McmSnapshot {
    pub open: bool,
    pub mods: Vec<LegacyMcmMod>,
    pub active_mod: Option<u32>,
    pub active_sub_menu: u8,
    pub sub_menus: Vec<McmSubMenu>,
    pub columns: u8,
    pub page_title: String,
    pub info_text: String,
    pub options: Vec<McmOptionRow>,
    pub scale_modal: Option<McmScaleModal>,
    pub default_scale_pending: bool,
    pub list_modal: Option<McmListModal>,
    pub awaiting_keybind: Option<u8>,
}

/// Stateless protocol driver acting on `Game`'s virtual `StartMenu/MCM` tree.
pub struct McmDriver;

fn set_num(g: &mut Game<'_>, path: &str, v: f64) {
    g.ui_tree.set(path, Value::Num(v));
}

fn set_str(g: &mut Game<'_>, path: &str, s: impl Into<String>) {
    g.ui_tree.set(path, Value::Str(s.into()));
}

fn get_num(g: &Game<'_>, path: &str) -> f64 {
    g.ui_tree.get_float(path).unwrap_or(0.0)
}

fn get_str(g: &Game<'_>, path: &str) -> String {
    g.ui_tree.get_string(path).unwrap_or_default()
}

fn decode_mcm_rgb(v: f64) -> Option<(u8, u8, u8)> {
    if !v.is_finite() || v <= 0.0 {
        return None;
    }
    let n = v.round() as u32;
    let r = ((n / 1_000_000) % 1000).min(255) as u8;
    let g = ((n / 1_000) % 1000).min(255) as u8;
    let b = (n % 1000).min(255) as u8;
    Some((r, g, b))
}

fn sanitize_scale_slot(val: f64, min: f64, max: f64, inc: f64) -> Option<(f64, f64, f64, f64)> {
    if !min.is_finite() || !max.is_finite() || min > max {
        return None;
    }
    let inc = if inc.is_finite() && inc > 0.0 { inc } else { return None };
    let val = if val.is_finite() { val.clamp(min, max) } else { min };
    Some((val, min, max, inc))
}

impl McmDriver {
    /// Ensure the virtual `StartMenu/MCM` tree is mounted, mark MCM open (`_Menu = 1`),
    /// and mirror up to 23 registered mods into `MCM_ModList/Mod1..Mod23` for scripts that
    /// inspect the list tiles.
    pub fn open(g: &mut Game<'_>) {
        if fnv_ui::mcm_virtual::ensure_virtual_mcm(&mut g.ui_tree).is_none() {
            return;
        }
        set_num(g, "StartMenu/MCM/visible", 1.0);
        set_num(g, "StartMenu/MCM/_Menu", 1.0);
        set_num(g, "StartMenu/MCM/_MCM", mcm_shim::MCM_VERSION_VALUE);
        set_num(g, "StartMenu/MCM/_ShowScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowMultiScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowList", 0.0);
        set_num(g, "StartMenu/MCM/_NewValue", 0.0);
        set_num(g, "StartMenu/MCM/_Default", 0.0);
        set_num(g, "StartMenu/MCM/_DefaultScale", 0.0);

        let mods = mcm_shim::registered_legacy_mods(g);
        set_num(g, "StartMenu/MCM/MCM_ModList/_count", mods.len() as f64);
        for i in 1..=MOD_SLOTS {
            if let Some(m) = mods.get(i - 1) {
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/_enable"), 1.0);
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/_modIndex"), f64::from(m.mod_index));
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/_modIndex2"), f64::from(m.mod_index2));
                set_str(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/text/string"), m.name.clone());
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/text/width"), (m.name.len() as f64 * 11.0).max(14.0));
            } else {
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/_enable"), 0.0);
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/_modIndex"), 0.0);
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/_modIndex2"), 0.0);
                set_str(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/text/string"), "");
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/Mod{i}/text/width"), 14.0);
            }
        }
        g.ui_tree.update_values();
    }

    /// Close Native MCM cleanly (`_Menu = 0`, `_ActiveMod = 0`).
    pub fn close(g: &mut Game<'_>) {
        if g.ui_tree.find_tile("StartMenu/MCM").is_none() {
            return;
        }
        set_num(g, "StartMenu/MCM/_Menu", 0.0);
        set_num(g, "StartMenu/MCM/_ActiveMod", 0.0);
        set_num(g, "StartMenu/MCM/_ActiveSubMenu", 0.0);
        set_num(g, "StartMenu/MCM/_ActiveOption", 0.0);
        set_num(g, "StartMenu/MCM/_ShowScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowMultiScale", 0.0);
        set_num(g, "StartMenu/MCM/_DefaultScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowList", 0.0);
        set_num(g, "StartMenu/MCM/visible", 0.0);
        g.ui_tree.update_values();
    }

    /// Clear all 36 option rows and 10 submenu rows before selecting a new mod or submenu.
    pub fn clear_page(g: &mut Game<'_>) {
        set_num(g, "StartMenu/MCM/MCM_Options/_columns", 1.0);
        set_num(g, "StartMenu/MCM/MCM_Options/_optionID", 0.0);
        set_num(g, "StartMenu/MCM/MCM_Options/_selected", 0.0);
        set_str(g, "StartMenu/MCM/MCM_Info/string", "");
        set_num(g, "StartMenu/MCM/MCM_Info/visible", 0.0);
        for i in 1..=OPTION_SLOTS {
            set_num(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_enable"), 0.0);
            set_num(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_type"), 0.0);
            set_str(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_title"), "");
            set_str(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_value"), "");
            set_num(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_indent"), 0.0);
            set_num(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_suffix"), 0.0);
            set_str(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_suffixText"), "");
            set_str(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_textOn"), fnv_util::words::tr("ON"));
            set_str(g, &format!("StartMenu/MCM/MCM_Options/Option{i}/_textOff"), fnv_util::words::tr("OFF"));
        }
    }

    /// Select a legacy mod (and optional sub-menu index `0..=10`) and trigger `_Reset = 1`
    /// so the mod's `MenuMode 1013` script populates `Option1..36`.
    pub fn select_mod(g: &mut Game<'_>, mod_index: u32, sub_menu: u8) {
        if fnv_ui::mcm_virtual::ensure_virtual_mcm(&mut g.ui_tree).is_none() {
            return;
        }
        let prev_mod = get_num(g, "StartMenu/MCM/_ActiveMod") as u32;
        Self::clear_page(g);
        if prev_mod != mod_index {
            for i in 1..=SUBMENU_SLOTS {
                set_num(g, &format!("StartMenu/MCM/MCM_ModList/SubMenu{i}/_enable"), 0.0);
                set_str(g, &format!("StartMenu/MCM/MCM_ModList/SubMenu{i}/text/string"), "");
                set_str(g, &format!("StartMenu/MCM/MCM_ModList/SubMenu{i}/_title"), "");
            }
        }
        set_num(g, "StartMenu/MCM/_ActiveMod", f64::from(mod_index));
        set_num(g, "StartMenu/MCM/_ActiveSubMenu", f64::from(sub_menu));
        set_num(g, "StartMenu/MCM/_ActiveMenu", f64::from(sub_menu));
        set_num(g, "StartMenu/MCM/_ActiveOption", 0.0);
        set_num(g, "StartMenu/MCM/_ShowScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowMultiScale", 0.0);
        set_num(g, "StartMenu/MCM/_DefaultScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowList", 0.0);
        set_num(g, "StartMenu/MCM/_NewValue", 0.0);
        set_num(g, "StartMenu/MCM/_Reset", 1.0);
        g.ui_tree.update_values();
    }

    /// Update the hovered option ID (`MCM_Options/_optionID`) so the mod's `MenuMode 1013`
    /// script populates `MCM_Info/string`.
    pub fn hover_option(g: &mut Game<'_>, option_id: u8) {
        set_num(g, "StartMenu/MCM/MCM_Options/_optionID", f64::from(option_id));
        g.ui_tree.update_values();
    }

    /// Activate (click / Enter) an option row according to its MCM `_type`:
    /// - Toggle (`4` / `5`): flips `0 <-> 1` and sets `_NewValue = 1`.
    /// - Action (`6`): sets `_Value = 1` and `_NewValue = 1`.
    /// - Scale (`2` / `2.5`): sets `_ShowScale = 1` so the mod populates min/max/step and sets `2`.
    /// - MultiScale (`8`): sets `_ShowMultiScale = 1`.
    /// - ChoiceList (`1`): clears `MCM_List/Item1..20` and sets `_ShowList = 1`.
    /// - Keybind (`3`): marks `MCM_PressControl/visible = 1` (caller supplies scancode via [`Self::commit_keybind`]).
    pub fn activate_option(g: &mut Game<'_>, option_id: u8) {
        let base = format!("StartMenu/MCM/MCM_Options/Option{option_id}");
        if get_num(g, &format!("{base}/_enable")) == 0.0 {
            return;
        }
        let kind = McmOptionType::from_mcm_float(get_num(g, &format!("{base}/_type")));
        set_num(g, "StartMenu/MCM/_ActiveOption", f64::from(option_id));
        set_num(g, "StartMenu/MCM/MCM_Options/_optionID", f64::from(option_id));
        match kind {
            McmOptionType::Checkbox | McmOptionType::Toggle => {
                let cur = get_num(g, &format!("{base}/_value"));
                let next = if cur != 0.0 { 0.0 } else { 1.0 };
                set_num(g, "StartMenu/MCM/_Value", next);
                set_num(g, "StartMenu/MCM/_NewValue", 1.0);
            }
            McmOptionType::Action => {
                set_num(g, "StartMenu/MCM/_Value", 1.0);
                set_num(g, "StartMenu/MCM/_NewValue", 1.0);
            }
            McmOptionType::ScaleInt | McmOptionType::ScaleFloat => {
                set_num(g, "StartMenu/MCM/_ShowScale", 1.0);
            }
            McmOptionType::MultiScale => {
                set_num(g, "StartMenu/MCM/_ShowMultiScale", 1.0);
            }
            McmOptionType::ChoiceList => {
                for i in 1..=LIST_SLOTS {
                    set_num(g, &format!("StartMenu/MCM/MCM_List/Item{i}/_enable"), 0.0);
                    set_str(g, &format!("StartMenu/MCM/MCM_List/Item{i}/text/string"), "");
                }
                set_num(g, "StartMenu/MCM/_ShowList", 1.0);
            }
            McmOptionType::Keybind => {
                set_num(g, "StartMenu/MCM/MCM_PressControl/visible", 1.0);
            }
            McmOptionType::Header | McmOptionType::Text | McmOptionType::Color | McmOptionType::Spacer => {}
        }
        g.ui_tree.update_values();
    }

    /// Commit a scale (or multi-scale) modal's values back to the mod script.
    pub fn commit_scale(g: &mut Game<'_>, values: [f64; 3], multi: bool) {
        if multi {
            set_num(g, "StartMenu/MCM/_Value1", values[0]);
            set_num(g, "StartMenu/MCM/_Value2", values[1]);
            set_num(g, "StartMenu/MCM/_Value3", values[2]);
            set_num(g, "StartMenu/MCM/_ShowMultiScale", 0.0);
        } else {
            set_num(g, "StartMenu/MCM/_Value", values[0]);
            set_num(g, "StartMenu/MCM/_ShowScale", 0.0);
        }
        set_num(g, "StartMenu/MCM/_DefaultScale", 0.0);
        set_num(g, "StartMenu/MCM/_NewValue", 1.0);
        g.ui_tree.update_values();
    }

    /// Cancel an open scale modal without firing `_NewValue`.
    pub fn cancel_scale(g: &mut Game<'_>) {
        set_num(g, "StartMenu/MCM/_ShowScale", 0.0);
        set_num(g, "StartMenu/MCM/_ShowMultiScale", 0.0);
        set_num(g, "StartMenu/MCM/_DefaultScale", 0.0);
        g.ui_tree.update_values();
    }

    /// Ask the mod script to fill the current scale modal with its default value (`_DefaultScale = 1`).
    pub fn default_scale(g: &mut Game<'_>) {
        set_num(g, "StartMenu/MCM/_DefaultScale", 1.0);
        g.ui_tree.update_values();
    }

    /// Commit a choice-list modal selection (`1..=LIST_SLOTS`) back to the mod script.
    pub fn commit_list(g: &mut Game<'_>, item_id: u8) {
        set_num(g, "StartMenu/MCM/_Value", f64::from(item_id));
        set_num(g, "StartMenu/MCM/_ShowList", 0.0);
        set_num(g, "StartMenu/MCM/_NewValue", 1.0);
        g.ui_tree.update_values();
    }

    /// Cancel an open choice-list modal.
    pub fn cancel_list(g: &mut Game<'_>) {
        set_num(g, "StartMenu/MCM/_ShowList", 0.0);
        g.ui_tree.update_values();
    }

    /// Commit a captured DirectInput key scancode for an active keybind (`_type == 3`).
    pub fn commit_keybind(g: &mut Game<'_>, dx_scancode: u32) {
        set_num(g, "StartMenu/MCM/MCM_PressControl/visible", 0.0);
        set_num(g, "StartMenu/MCM/_Value", f64::from(dx_scancode));
        set_num(g, "StartMenu/MCM/_NewValue", 1.0);
        g.ui_tree.update_values();
    }

    /// Cancel an active keybind capture.
    pub fn cancel_keybind(g: &mut Game<'_>) {
        set_num(g, "StartMenu/MCM/MCM_PressControl/visible", 0.0);
        g.ui_tree.update_values();
    }

    /// Trigger the mod's Defaults button (`_Default = 1`).
    pub fn request_defaults(g: &mut Game<'_>) {
        set_num(g, "StartMenu/MCM/_Default", 1.0);
        g.ui_tree.update_values();
    }

    /// Read a complete [`McmSnapshot`] from `Game`'s virtual `StartMenu/MCM` tree.
    pub fn snapshot(g: &Game<'_>) -> McmSnapshot {
        let open = get_num(g, "StartMenu/MCM/_Menu") != 0.0;
        let mods = mcm_shim::registered_legacy_mods(g);
        let active_mod_raw = get_num(g, "StartMenu/MCM/_ActiveMod") as u32;
        let active_mod = (active_mod_raw > 0).then_some(active_mod_raw);
        let active_sub_menu = get_num(g, "StartMenu/MCM/_ActiveSubMenu").clamp(0.0, 255.0) as u8;
        let columns = if get_num(g, "StartMenu/MCM/MCM_Options/_columns") >= 2.0 { 2 } else { 1 };
        let page_title = get_str(g, "StartMenu/MCM/MCM_ModTitle/ModTitle1/text/string");
        let info_text = get_str(g, "StartMenu/MCM/MCM_Info/string");

        let mut sub_menus = Vec::new();
        for i in 1..=SUBMENU_SLOTS {
            let base = format!("StartMenu/MCM/MCM_ModList/SubMenu{i}");
            let enabled = get_num(g, &format!("{base}/_enable")) != 0.0;
            let mut title = get_str(g, &format!("{base}/text/string"));
            if title.is_empty() {
                title = get_str(g, &format!("{base}/_title"));
            }
            if enabled || !title.is_empty() {
                sub_menus.push(McmSubMenu { id: i as u8, title, enabled });
            }
        }

        let mut options = Vec::new();
        for i in 1..=OPTION_SLOTS {
            let base = format!("StartMenu/MCM/MCM_Options/Option{i}");
            let enabled = get_num(g, &format!("{base}/_enable")) != 0.0;
            let title = get_str(g, &format!("{base}/_title"));
            if !enabled && title.is_empty() {
                continue;
            }
            let kind = McmOptionType::from_mcm_float(get_num(g, &format!("{base}/_type")));
            let value_text = get_str(g, &format!("{base}/_value"));
            let value_num = get_num(g, &format!("{base}/_value"));
            let indent = get_num(g, &format!("{base}/_indent")).clamp(0.0, 10.0) as u8;
            let highlight = get_num(g, &format!("{base}/_highlight")) != 0.0;
            let text_on = get_str(g, &format!("{base}/_textOn"));
            let text_off = get_str(g, &format!("{base}/_textOff"));
            let suffix = if get_num(g, &format!("{base}/_suffix")) != 0.0 {
                get_str(g, &format!("{base}/_suffixText"))
            } else {
                String::new()
            };
            let rgb = decode_mcm_rgb(get_num(g, &format!("{base}/_RGB")));
            options.push(McmOptionRow {
                id: i as u8,
                title,
                kind,
                enabled,
                value_text,
                value_num,
                indent,
                highlight,
                text_on: if text_on.is_empty() { fnv_util::words::tr("ON").into() } else { text_on },
                text_off: if text_off.is_empty() { fnv_util::words::tr("OFF").into() } else { text_off },
                suffix,
                rgb,
            });
        }

        let active_option = get_num(g, "StartMenu/MCM/_ActiveOption").clamp(0.0, 255.0) as u8;
        let show_scale = get_num(g, "StartMenu/MCM/_ShowScale") as i32;
        let show_multi = get_num(g, "StartMenu/MCM/_ShowMultiScale") as i32;
        let default_scale_pending = get_num(g, "StartMenu/MCM/_DefaultScale") != 0.0;
        let scale_modal = if show_scale == 2 || show_multi == 2 {
            let multi = show_multi == 2;
            let scales = if multi {
                get_num(g, "StartMenu/MCM/MCM_Scale/_Scales").clamp(1.0, 3.0) as u8
            } else {
                1
            };
            let title = get_str(g, "StartMenu/MCM/MCM_Scale/_Title");
            let suffix = get_str(g, "StartMenu/MCM/MCM_Scale/_suffixText");
            let (raw_values, raw_mins, raw_maxs, raw_increments, decimals) = if multi {
                (
                    [get_num(g, "StartMenu/MCM/_Value1"), get_num(g, "StartMenu/MCM/_Value2"), get_num(g, "StartMenu/MCM/_Value3")],
                    [get_num(g, "StartMenu/MCM/_Value1Min"), get_num(g, "StartMenu/MCM/_Value2Min"), get_num(g, "StartMenu/MCM/_Value3Min")],
                    [get_num(g, "StartMenu/MCM/_Value1Max"), get_num(g, "StartMenu/MCM/_Value2Max"), get_num(g, "StartMenu/MCM/_Value3Max")],
                    [
                        get_num(g, "StartMenu/MCM/_Value1Increment"),
                        get_num(g, "StartMenu/MCM/_Value2Increment"),
                        get_num(g, "StartMenu/MCM/_Value3Increment"),
                    ],
                    [
                        get_num(g, "StartMenu/MCM/_Value1Decimal").clamp(0.0, 4.0) as u8,
                        get_num(g, "StartMenu/MCM/_Value2Decimal").clamp(0.0, 4.0) as u8,
                        get_num(g, "StartMenu/MCM/_Value3Decimal").clamp(0.0, 4.0) as u8,
                    ],
                )
            } else {
                (
                    [get_num(g, "StartMenu/MCM/_Value"), 0.0, 0.0],
                    [get_num(g, "StartMenu/MCM/_ValueMin"), 0.0, 0.0],
                    [get_num(g, "StartMenu/MCM/_ValueMax"), 0.0, 0.0],
                    [get_num(g, "StartMenu/MCM/_ValueIncrement"), 1.0, 1.0],
                    [get_num(g, "StartMenu/MCM/_ValueDecimal").clamp(0.0, 4.0) as u8, 0, 0],
                )
            };
            let mut values = [0.0; 3];
            let mut mins = [0.0; 3];
            let mut maxs = [100.0; 3];
            let mut increments = [1.0; 3];
            let mut valid = true;
            for idx in 0..usize::from(scales) {
                if let Some((v, lo, hi, inc)) = sanitize_scale_slot(
                    raw_values[idx],
                    raw_mins[idx],
                    raw_maxs[idx],
                    raw_increments[idx],
                ) {
                    values[idx] = v;
                    mins[idx] = lo;
                    maxs[idx] = hi;
                    increments[idx] = inc;
                } else {
                    valid = false;
                    break;
                }
            }
            valid.then_some(McmScaleModal {
                option_id: active_option,
                title,
                multi,
                scales,
                labels: [
                    get_str(g, "StartMenu/MCM/MCM_Scale/_Setting1"),
                    get_str(g, "StartMenu/MCM/MCM_Scale/_Setting2"),
                    get_str(g, "StartMenu/MCM/MCM_Scale/_Setting3"),
                ],
                values,
                mins,
                maxs,
                increments,
                decimals,
                suffix,
            })
        } else {
            None
        };

        let list_modal = if get_num(g, "StartMenu/MCM/_ShowList") as i32 == 2 {
            let mut items = Vec::new();
            for i in 1..=LIST_SLOTS {
                let text = get_str(g, &format!("StartMenu/MCM/MCM_List/Item{i}/text/string"));
                let enabled = get_num(g, &format!("StartMenu/MCM/MCM_List/Item{i}/_enable")) != 0.0;
                if enabled || !text.is_empty() {
                    items.push((i as u8, text, enabled));
                }
            }
            Some(McmListModal {
                option_id: active_option,
                title: get_str(g, "StartMenu/MCM/MCM_List/_title"),
                items,
                selected: get_num(g, "StartMenu/MCM/MCM_List/_selected").clamp(0.0, 255.0) as u8,
            })
        } else {
            None
        };

        let awaiting_keybind = (get_num(g, "StartMenu/MCM/MCM_PressControl/visible") != 0.0 && active_option > 0)
            .then_some(active_option);

        McmSnapshot {
            open,
            mods,
            active_mod,
            active_sub_menu,
            sub_menus,
            columns,
            page_title,
            info_text,
            options,
            scale_modal,
            default_scale_pending,
            list_modal,
            awaiting_keybind,
        }
    }
}
