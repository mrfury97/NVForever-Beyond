//! Virtual 19-child `StartMenu/MCM` tile tree for opt-in Native MCM [design].
//!
//! Legacy FNV/TTW mods address MCM both through `GetMCMFloat`/`SetMCMFloat`/`SetMCMString`
//! shorthands and directly through `GetUIFloat`/`SetUIFloat`/`SetUIString` paths including
//! 1-based positional indices (`*:1` `MCM_Options`, `*:2` `MCM_Scale`, `*:3` `MCM_List`,
//! `*:4` `MCM_Trigger`, `*:5` `MCM_ModList`, `*:8` title panel, `*:9` `MCM_Info`)
//! [documented: `docs/spec-notes/mcm.md` §1, §2.1–§2.4].
//!
//! Exact internal tile spelling `MCM_ModTitle` for slot `*:8`, remaining child positions
//! (`*:6`, `*:7`, `*:10`..`*:19`), `_MCM` default `1.5`, and `Option1..36` / `Item1..20`
//! slot capacities are `[hypothesis]` pending a committed probe of MCM 1.5's XML hierarchy
//! (`observer check 8809-mcm-tile-tree-slots-and-capacities`,
//! `observer check 8809-mcm-version-global-and-trait`; `Mod1..23` and `SubMenu1..10` are
//! cited in `docs/spec-notes/mcm.md` §2.2, §2.5). Building this virtual tree in Rust when
//! opt-in Native MCM is enabled is an NVForever engineering choice
//! [design: `docs/spec-notes/mcm.md` §7].

use crate::{MemSource, TileId, Ui};
use std::fmt::Write;
use std::sync::OnceLock;

/// Exact 1-based child names of `StartMenu/MCM` in MCM 1.5 file order.
pub const MCM_CHILDREN: [&str; 19] = [
    "MCM_Options",      // *:1
    "MCM_Scale",        // *:2
    "MCM_List",         // *:3
    "MCM_Trigger",      // *:4
    "MCM_ModList",      // *:5
    "MCM_BG",           // *:6
    "MCM_Bracket",      // *:7
    "MCM_ModTitle",     // *:8
    "MCM_Info",         // *:9
    "MCM_Back",         // *:10
    "MCM_Defaults",     // *:11
    "MCM_PressControl", // *:12
    "MCM_Highlight",    // *:13
    "MCM_Font",         // *:14
    "MCM_Input",        // *:15
    "MCM_Return",       // *:16
    "MCM_Images",       // *:17
    "MCM_RGB",          // *:18
    "MCM_Version",      // *:19
];

/// Number of `Option1`..`Option36` rows under `MCM_Options`.
pub const OPTION_SLOTS: usize = 36;
/// Number of `Item1`..`Item20` rows under `MCM_List`.
pub const LIST_SLOTS: usize = 20;
/// Number of `Mod1`..`Mod23` rows under `MCM_ModList`.
pub const MOD_SLOTS: usize = 23;
/// Number of `SubMenu1`..`SubMenu10` rows under `MCM_ModList`.
pub const SUBMENU_SLOTS: usize = 10;

/// Minimal synthetic `StartMenu` root used when no `start_menu.xml` is loaded (e.g., headless tests
/// or installs without menu XMLs).
const SYNTHETIC_START_MENU_XML: &str = r#"<menu name="StartMenu"><class>&StartMenu;</class><_isPauseMenu>0</_isPauseMenu><_item_height>48</_item_height></menu>"#;

fn virtual_mcm_xml() -> &'static str {
    static XML: OnceLock<String> = OnceLock::new();
    XML.get_or_init(build_virtual_mcm_xml).as_str()
}

fn build_virtual_mcm_xml() -> String {
    let mut s = String::with_capacity(32 * 1024);
    s.push_str(
        r#"<rect name="MCM">
<visible>0</visible>
<x>0</x><y>0</y><width>850</width><height>675</height>
<_ActiveMenu>0</_ActiveMenu>
<_ActiveMod>0</_ActiveMod>
<_ActiveOption>0</_ActiveOption>
<_ActiveSubMenu>0</_ActiveSubMenu>
<_AltInput>0</_AltInput>
<_Default>0</_Default>
<_DefaultScale>0</_DefaultScale>
<_dUI>0</_dUI>
<_HighlightGlow>1</_HighlightGlow>
<_KeyInput>0</_KeyInput>
<_MCM>1.5</_MCM>
<_Menu>0</_Menu>
<_NewValue>0</_NewValue>
<_Reset>0</_Reset>
<_ShowList>0</_ShowList>
<_ShowMultiScale>0</_ShowMultiScale>
<_ShowScale>0</_ShowScale>
<_ShowVer>0</_ShowVer>
<_TargetList>0</_TargetList>
<_TargetMain>1</_TargetMain>
<_TargetMenu>0</_TargetMenu>
<_TargetOption>0</_TargetOption>
<_TargetSubMenu>0</_TargetSubMenu>
<_UnClick>0</_UnClick>
<_Value>0</_Value>
<_ValueDecimal>0</_ValueDecimal>
<_ValueIncrement>1</_ValueIncrement>
<_ValueMax>100</_ValueMax>
<_ValueMin>0</_ValueMin>
<_Value1>0</_Value1>
<_Value2>0</_Value2>
<_Value3>0</_Value3>
<_Value1Decimal>0</_Value1Decimal>
<_Value2Decimal>0</_Value2Decimal>
<_Value3Decimal>0</_Value3Decimal>
<_Value1Increment>1</_Value1Increment>
<_Value2Increment>1</_Value2Increment>
<_Value3Increment>1</_Value3Increment>
<_Value1Min>0</_Value1Min>
<_Value2Min>0</_Value2Min>
<_Value3Min>0</_Value3Min>
<_Value1Max>100</_Value1Max>
<_Value2Max>100</_Value2Max>
<_Value3Max>100</_Value3Max>
"#,
    );

    // 1. MCM_Options (*:1)
    s.push_str(
        r#"<rect name="MCM_Options">
<visible>1</visible>
<_columns>1</_columns>
<_optionID>0</_optionID>
<_selected>0</_selected>
<_offset>0</_offset>
<_padding>5</_padding>
<_spacing>2</_spacing>
<_width>360</_width>
<_x1>20</_x1>
<_x2>400</_x2>
"#,
    );
    for i in 1..=OPTION_SLOTS {
        let _ = write!(
            s,
            r#"<hotrect name="Option{i}">
<visible>0</visible><alpha>255</alpha><depth>13</depth>
<_optionID>{i}</_optionID><_enable>0</_enable><_type>0</_type>
<_title></_title><_value></_value><_value1>0</_value1><_value2>0</_value2><_value3>0</_value3>
<_indent>0</_indent><_altFont>0</_altFont><_brightness>255</_brightness><_highlight>1</_highlight>
<_prefix></_prefix><_suffix>0</_suffix><_suffixText></_suffixText>
<_textOff>OFF</_textOff><_textOn>ON</_textOn>
<_RGB>255182066</_RGB><_RGBAlt>255255255</_RGBAlt>
<text name="title"><string></string></text>
<image name="image"><filename></filename><visible>0</visible><width>0</width><height>0</height><depth>12</depth><x>0</x><y>0</y></image>
<rect name="value"><text name="text"><string></string></text><text name="suffix"><string></string></text></rect>
</hotrect>
"#
        );
    }
    s.push_str(
        r#"<hotrect name="ArrowUp"><y>0</y><visible>0</visible></hotrect>
<hotrect name="ArrowDown"><y>600</y><visible>0</visible></hotrect>
</rect>
"#,
    );

    // 2. MCM_Scale (*:2)
    s.push_str(
        r#"<rect name="MCM_Scale">
<visible>0</visible>
<_Title></_Title><_Type>1</_Type><_Scales>1</_Scales><_Selected>1</_Selected>
<_Setting1></_Setting1><_Setting2></_Setting2><_Setting3></_Setting3>
<_suffixText></_suffixText>
<_Value1>0</_Value1><_Value2>0</_Value2><_Value3>0</_Value3>
<_Accept>0</_Accept><_Cancel>0</_Cancel><_Default>0</_Default>
</rect>
"#,
    );

    // 3. MCM_List (*:3)
    s.push_str(
        r#"<rect name="MCM_List">
<visible>0</visible>
<_title></_title><_count>0</_count><_selected>0</_selected><_offset>0</_offset>
<_active>0</_active><_visible>0</_visible>
"#,
    );
    for i in 1..=LIST_SLOTS {
        let _ = write!(
            s,
            r#"<hotrect name="Item{i}">
<visible>0</visible><alpha>255</alpha>
<_listID>{i}</_listID><_enable>0</_enable>
<text name="text"><string></string></text>
</hotrect>
"#
        );
    }
    s.push_str("</rect>\n");

    // 4. MCM_Trigger (*:4)
    s.push_str(
        r#"<hotrect name="MCM_Trigger"><visible>0</visible><_clicked>0</_clicked><_enabled>1</_enabled></hotrect>
"#,
    );

    // 5. MCM_ModList (*:5)
    s.push_str(
        r#"<rect name="MCM_ModList">
<visible>1</visible><width>200</width>
<_count>0</_count><_selected>-1</_selected><_offset>0</_offset><_visible>1</_visible>
"#,
    );
    for i in 1..=MOD_SLOTS {
        let _ = write!(
            s,
            r#"<hotrect name="Mod{i}">
<visible>0</visible><_enable>0</_enable><_modID>{i}</_modID><_modIndex>0</_modIndex><_modIndex2>0</_modIndex2>
<text name="text"><string></string><width>14</width></text>
</hotrect>
"#
        );
    }
    for i in 1..=SUBMENU_SLOTS {
        let _ = write!(
            s,
            r#"<hotrect name="SubMenu{i}">
<visible>0</visible><_enable>0</_enable><_subID>{i}</_subID><_title></_title>
<text name="text"><string></string><width>14</width></text>
</hotrect>
"#
        );
    }
    s.push_str("</rect>\n");

    // 6. MCM_BG (*:6), 7. MCM_Bracket (*:7), 8. MCM_ModTitle (*:8)
    s.push_str(
        r#"<rect name="MCM_BG"><visible>0</visible></rect>
<rect name="MCM_Bracket"><visible>0</visible></rect>
<rect name="MCM_ModTitle"><visible>1</visible>
<rect name="ModTitle1"><text name="text"><string></string></text><image name="image"><filename></filename><visible>0</visible></image></rect>
<rect name="ModTitle2"><text name="text"><string></string></text><image name="image"><filename></filename><visible>0</visible></image></rect>
</rect>
"#,
    );

    // 9. MCM_Info (*:9)
    s.push_str(
        r#"<text name="MCM_Info"><string></string><visible>0</visible></text>
"#,
    );

    // 10..19
    s.push_str(
        r#"<hotrect name="MCM_Back"><visible>0</visible><_clicked>0</_clicked></hotrect>
<hotrect name="MCM_Defaults"><visible>0</visible><_clicked>0</_clicked><_enable>0</_enable></hotrect>
<text name="MCM_PressControl"><string>Press a control...</string><visible>0</visible></text>
<image name="MCM_Highlight"><visible>0</visible></image>
<rect name="MCM_Font"><_Options>3</_Options></rect>
<hotrect name="MCM_Input"><visible>0</visible></hotrect>
<hotrect name="MCM_Return"><visible>0</visible><_clicked>0</_clicked></hotrect>
<rect name="MCM_Images"><visible>0</visible></rect>
<rect name="MCM_RGB"><visible>0</visible></rect>
<text name="MCM_Version"><string>v1.50</string><visible>0</visible></text>
</rect>
"#,
    );

    s
}

/// Ensure a virtual 19-child `StartMenu/MCM` subtree is mounted under `StartMenu`.
///
/// If `StartMenu` is not yet loaded, mounts a minimal synthetic `StartMenu` root first.
/// If one or more external `StartMenu/MCM` subtrees already exist (for example, injected by
/// `MCM.xml`), unloads every external or duplicate `MCM` sibling and replaces them with a
/// single hidden virtual tree.
pub fn ensure_virtual_mcm(ui: &mut Ui) -> Option<TileId> {
    if ui.menu("StartMenu").is_none() {
        let src = MemSource::default().with("menus\\options\\start_menu.xml", SYNTHETIC_START_MENU_XML);
        ui.load_menu(&src, "menus\\options\\start_menu.xml").ok()?;
    }
    let start = ui.menu("StartMenu")?;
    let mcm_siblings: Vec<TileId> = ui
        .tile(start)
        .children
        .iter()
        .copied()
        .filter(|&c| ui.is_live(c) && ui.tile(c).name.eq_ignore_ascii_case("MCM"))
        .collect();
    let mut keep_virtual = None;
    for existing in mcm_siblings {
        // Already our virtual tree? Keep the first live instance's traits intact and drop any duplicates.
        if keep_virtual.is_none() && ui.tile(existing).get("_nvf_virtual_mcm").is_some() {
            keep_virtual = Some(existing);
        } else {
            ui.unload_tile(existing);
        }
    }
    if let Some(existing) = keep_virtual {
        return Some(existing);
    }
    let empty = MemSource::default();
    if !ui.inject_text(&empty, "StartMenu", virtual_mcm_xml()) {
        return None;
    }
    let id = ui.find_tile("StartMenu/MCM")?;
    ui.seed_code_trait(id, "_nvf_virtual_mcm", crate::Value::Num(1.0));
    ui.update_values();
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Count;

    #[test]
    fn virtual_mcm_preserves_exact_19_child_indices_and_traits() {
        let mut ui = Ui::new();
        let mcm = ensure_virtual_mcm(&mut ui).expect("virtual MCM mounted");
        let children: Vec<String> = ui
            .tile(mcm)
            .children
            .iter()
            .copied()
            .filter(|&c| ui.is_live(c))
            .map(|c| ui.tile(c).name.clone())
            .collect();
        assert_eq!(children, MCM_CHILDREN);
        assert_eq!(ui.get_float("StartMenu/MCM/_MCM"), Some(1.5));

        // Direct positional paths used heavily by real mods (e.g. StartMenu/MCM/*:9/string)
        assert!(ui.set_counted("StartMenu/MCM/*:9/string", Count::FromFirst, crate::Value::Str("Help text".into())));
        assert_eq!(ui.get_string("StartMenu/MCM/MCM_Info/string").as_deref(), Some("Help text"));

        assert!(ui.set_counted("StartMenu/MCM/*:1/_columns", Count::FromFirst, crate::Value::Num(2.0)));
        assert_eq!(ui.get_float("StartMenu/MCM/MCM_Options/_columns"), Some(2.0));

        assert!(ui.set_counted("StartMenu/MCM/*:2/_Title", Count::FromFirst, crate::Value::Str("FOV".into())));
        assert_eq!(ui.get_string("StartMenu/MCM/MCM_Scale/_Title").as_deref(), Some("FOV"));

        assert!(ui.set_counted("StartMenu/MCM/*:3/_title", Count::FromFirst, crate::Value::Str("Mode".into())));
        assert_eq!(ui.get_string("StartMenu/MCM/MCM_List/_title").as_deref(), Some("Mode"));

        // Calling ensure_virtual_mcm again preserves live state
        assert_eq!(ensure_virtual_mcm(&mut ui), Some(mcm));
        assert_eq!(ui.get_string("StartMenu/MCM/MCM_Info/string").as_deref(), Some("Help text"));
    }

    #[test]
    fn ensure_virtual_mcm_unloads_duplicate_external_mcm_siblings() {
        let mut ui = Ui::new();
        let src = MemSource::default().with(
            "menus\\options\\start_menu.xml",
            concat!(
                r#"<menu name="StartMenu"><class>&StartMenu;</class>"#,
                r#"<rect name="MCM"><visible>1</visible><rect name="ExtOne"></rect></rect>"#,
                r#"<rect name="MCM"><visible>1</visible><rect name="ExtTwo"></rect></rect>"#,
                r#"</menu>"#,
            ),
        );
        let start = ui.load_menu(&src, "menus\\options\\start_menu.xml").expect("start menu loaded");
        let mcm = ensure_virtual_mcm(&mut ui).expect("virtual MCM mounted");
        let live_mcm: Vec<TileId> = ui
            .tile(start)
            .children
            .iter()
            .copied()
            .filter(|&c| ui.is_live(c) && ui.tile(c).name.eq_ignore_ascii_case("MCM"))
            .collect();
        assert_eq!(live_mcm, vec![mcm]);
        assert_eq!(ui.get_float("StartMenu/MCM/_nvf_virtual_mcm"), Some(1.0));
        assert_eq!(ui.get_float("StartMenu/MCM/visible"), Some(0.0));
        assert!(ui.find_tile("StartMenu/MCM/ExtOne").is_none());
        assert!(ui.find_tile("StartMenu/MCM/ExtTwo").is_none());
        let children: Vec<String> = ui
            .tile(mcm)
            .children
            .iter()
            .copied()
            .filter(|&c| ui.is_live(c))
            .map(|c| ui.tile(c).name.clone())
            .collect();
        assert_eq!(children, MCM_CHILDREN);
    }
}
