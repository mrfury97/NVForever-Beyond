//! [design] UIO data-list reader and condition evaluation, from menu-xml.md §7 item 3.
//! [observed: UIO - User Interface Organizer/uio/supported.txt,
//! MCM Extender/uio/Public/MCMExtender.txt]
//! Lists pair an include/target line with a condition; no plugin code is consulted.

use crate::{xml, Source};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Condition {
    True,
    /// [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + UI Organizer 230,
    /// 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated
    /// clean-room staging copy (synthetic `Data\uio\public\W4ETest.txt` and prefab XMLs
    /// staged strictly inside the isolated copy and removed after exit; read-only
    /// `PrintToConsole` probe; zero writes to game install or Saves),
    /// `w4e_c10_uio_230_conditions_and_3line` (`tools/capture/nvse/catalogs/wave4e_mods.json`,
    /// PR #3803 / #3802):
    /// `PROBE|w4e_c10_uio_230_conditions_and_3line|ok=1|3line=1|false=-999|vuip=-999|darn=-999|darnui=-999`;
    /// zero DLL, PDB, or third-party source consulted] Literal `false` condition (skips
    /// injection without warning).
    False,
    /// [observed: `w4e_c10_uio_230_conditions_and_3line` (`wave4e_mods.json`, PR #3803 / #3802),
    /// same isolated staging run] Built-in UIO condition for Vanilla UI Plus (`vui+`; evaluates
    /// false on vanilla install, `!vui+ && !darn` injects).
    VuiPlus,
    /// [observed: `w4e_c10_uio_230_conditions_and_3line` (`wave4e_mods.json`, PR #3803 / #3802),
    /// same isolated staging run] Built-in UIO condition for DarNified UI (`darn` / `darnui`;
    /// both evaluate false on vanilla install, `!vui+ && !darn` and `!darnui` inject).
    DarnUi,
    Plugin(String),
    File(String),
    Unknown(String),
    Not(Box<Condition>),
    And(Vec<Condition>),
    Or(Vec<Condition>),
}

impl Condition {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.contains("||") {
            return text.split("||").map(Self::parse).collect::<Result<_, _>>().map(Self::Or);
        }
        if text.contains("&&") {
            return text.split("&&").map(Self::parse).collect::<Result<_, _>>().map(Self::And);
        }
        if let Some(rest) = text.strip_prefix('!') {
            return Self::parse(rest).map(Box::new).map(Self::Not);
        }
        if text.is_empty() || text.contains(['|', ':', '!']) {
            return Err(format!("malformed condition {text:?}"));
        }
        if text.eq_ignore_ascii_case("true") {
            Ok(Self::True)
        } else if text.eq_ignore_ascii_case("false") {
            Ok(Self::False)
        } else if text.eq_ignore_ascii_case("vui+") {
            Ok(Self::VuiPlus)
        } else if text.eq_ignore_ascii_case("darn") || text.eq_ignore_ascii_case("darnui") {
            Ok(Self::DarnUi)
        } else if let Some(name) = text.strip_prefix('?').filter(|s| !s.trim().is_empty()) {
            Ok(Self::Plugin(name.trim().to_ascii_lowercase()))
        } else if let Some(path) = text.strip_prefix('#').filter(|s| !s.trim().is_empty()) {
            Ok(Self::File(normalize(path.trim())))
        } else if text.contains(['?', '#', '&']) || text.split_whitespace().count() != 1 {
            Err(format!("malformed condition {text:?}"))
        } else {
            Ok(Self::Unknown(text.to_ascii_lowercase()))
        }
    }

    pub fn evaluate(&self, src: &dyn Source, plugin: &dyn Fn(&str) -> bool, unknown: &mut Vec<String>) -> bool {
        match self {
            Self::True => true,
            Self::False => false,
            Self::VuiPlus => has_vui_plus(src, plugin),
            Self::DarnUi => has_darn_ui(src, plugin),
            Self::Plugin(name) => plugin(name),
            // [hypothesis] # uses the include base, consistent with #UII\PerkBrowser.xml
            // in Pip-Boy UI Tweaks/UIO/Public/PipBoyUITweaks.txt and the file under
            // UI Improvements/menus/prefabs/UII (menu-xml.md §7 item 3).
            Self::File(path) => src.read(&prefab_path(path)).is_some(),
            Self::Unknown(name) => {
                unknown.push(name.clone());
                false
            }
            Self::Not(c) => !c.evaluate(src, plugin, unknown),
            // [design] Evaluate every atom so unknown words are reported even in a false branch.
            Self::And(cs) => {
                let mut value = true;
                for c in cs {
                    value &= c.evaluate(src, plugin, unknown);
                }
                value
            }
            Self::Or(cs) => {
                let mut value = false;
                for c in cs {
                    value |= c.evaluate(src, plugin, unknown);
                }
                value
            }
        }
    }
}

/// [hypothesis] Positive-presence detection for Vanilla UI Plus from its active plugin or
/// core VUI+ prefabs observed in public UIO lists (`@Prefabs\VUI+\settings.xml`,
/// `#VUI+\hudcenteredtext.xml`); vanilla-absent false evaluation is `[observed]` via
/// `w4e_c10_uio_230_conditions_and_3line`. UIO's DLL and source code were not consulted.
fn has_vui_plus(src: &dyn Source, plugin: &dyn Fn(&str) -> bool) -> bool {
    plugin("vanilla ui plus.esp")
        || src.read(&prefab_path("vui+\\settings.xml")).is_some()
        || src.read(&prefab_path("vui+\\hudcenteredtext.xml")).is_some()
}

/// [hypothesis] Positive-presence detection for DarNified UI from its active plugin
/// (`DarNifiedUINV.esp`), main settings prefab (`DUINVSettings.xml`), or core
/// `darn\text_box.xml` prefab observed in public UIO lists (`@Prefabs\darn\text_box.xml`);
/// vanilla-absent false evaluation is `[observed]` via `w4e_c10_uio_230_conditions_and_3line`.
/// Standalone font packs such as `menus\prefabs\DarN_Fonts\*` do not match. UIO's DLL and
/// source code were not consulted.
fn has_darn_ui(src: &dyn Source, plugin: &dyn Fn(&str) -> bool) -> bool {
    plugin("darnifieduinv.esp")
        || src.read(&prefab_path("duinvsettings.xml")).is_some()
        || src.read(&prefab_path("darn\\text_box.xml")).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Menu(String),
    Prefab(String),
}

/// Splits a UIO include line on a run of one or more `:` separators, so a line may mix
/// `::` and `:` (#8614: Companion Map Icons'
/// `...xml::MapMenu:LocalMapQuestMarker`). Empty fields at the ends or between
/// non-adjacent separators are kept for the caller's validation to reject.
fn split_fields(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_run = false;
    for (i, c) in text.char_indices() {
        if c == ':' {
            if !in_run {
                out.push(text[start..i].trim());
                in_run = true;
            }
            start = i + c.len_utf8();
        } else {
            in_run = false;
        }
    }
    out.push(text[start..].trim());
    out
}

fn is_entry_line(text: &str) -> bool {
    let parts = split_fields(text);
    (2..=3).contains(&parts.len()) && !parts.iter().any(|s| s.is_empty()) && parts[0].to_ascii_lowercase().ends_with(".xml")
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub list: String,
    pub line: usize,
    pub include: String,
    pub target: Target,
    pub tile: Option<String>,
    pub condition: Condition,
}

#[derive(Default, Debug)]
pub struct Lists {
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
    pub duplicates: usize,
}

impl Lists {
    /// [design] supported.txt first, public lists alphabetically; normalized duplicate
    /// include/target/tile/condition tuples apply once, keeping the first location.
    pub fn read(src: &dyn Source) -> Self {
        let mut paths: Vec<_> = src
            .list("uio/public")
            .into_iter()
            .map(|p| normalize(&p))
            .filter(|p| p.strip_prefix("uio\\public\\").is_some_and(|p| !p.contains('\\') && p.ends_with(".txt")))
            .collect();
        paths.sort();
        paths.dedup();
        if src.read("uio/supported.txt").is_some() {
            paths.insert(0, "uio\\supported.txt".into());
        }
        let mut out = Self::default();
        let mut seen = HashSet::new();
        for path in paths {
            let Some(bytes) = src.read(&path) else {
                out.warnings.push(format!("{path}: list unreadable"));
                continue;
            };
            let parsed = Self::parse(&path, &xml::decode(&bytes));
            out.warnings.extend(parsed.warnings);
            for e in parsed.entries {
                if seen.insert((e.include.clone(), e.target.clone(), e.tile.clone(), e.condition.clone())) {
                    out.entries.push(e);
                } else {
                    out.duplicates += 1;
                }
            }
        }
        out
    }

    pub fn parse(path: &str, text: &str) -> Self {
        let mut out = Self::default();
        let lines: Vec<_> = text
            .trim_start_matches('\u{feff}')
            .lines()
            .enumerate()
            .map(|(i, s)| (i + 1, s.trim()))
            .filter(|(_, s)| !s.is_empty() && !s.starts_with(';'))
            .collect();
        let mut i = 0;
        while i < lines.len() {
            let (line, text) = lines[i];
            i += 1;
            let result: Result<Entry, String> = (|| {
                let parts = split_fields(text);
                if !(2..=3).contains(&parts.len()) || parts.iter().any(|s| s.is_empty()) || !parts[0].to_ascii_lowercase().ends_with(".xml") {
                    return Err("malformed include/target".into());
                }
                let condition = match lines.get(i) {
                    // [design] 1-line UIO public lists (e.g. `<prefab>::<target>` with no
                    // line-2 condition, or consecutive `<prefab>::<target>` entries omitting
                    // conditions) default the omitted condition to `Condition::True` (always
                    // inject) while retaining any following entry.
                    None => Condition::True,
                    Some(&(_, next)) if is_entry_line(next) => Condition::True,
                    Some(&(_, cond_text)) => {
                        i += 1;
                        Condition::parse(cond_text)?
                    }
                };
                // [observed: `w4e_c10_uio_230_conditions_and_3line` (`wave4e_mods.json`,
                // PR #3803 / #3802):
                // `PROBE|w4e_c10_uio_230_conditions_and_3line|ok=1|3line=1|false=-999|vuip=-999|darn=-999|darnui=-999`
                // — UIO 230 injected a 3-line `!darnui` + trailing `true` public list entry cleanly;
                // also seen in AimCollisionIndicator.txt, Colorful Icons Support - ySI.txt,
                // ySIAssortedFixes.txt; zero DLL, PDB, or third-party source consulted] Consume at
                // most one trailing `true` line while retaining line 2's condition (`[design]` for
                // malformed 3rd-line recovery).
                if lines.get(i).is_some_and(|&(_, extra)| extra.eq_ignore_ascii_case("true")) {
                    i += 1;
                }
                let target = normalize(parts[1]);
                let target = if let Some(p) = target.strip_prefix('@') {
                    let Some(resolved) = menus_path(p) else {
                        return Err("unknown prefab target".into());
                    };
                    Target::Prefab(resolved)
                } else {
                    Target::Menu(target)
                };
                Ok(Entry {
                    list: path.into(),
                    line,
                    include: normalize(parts[0]),
                    target,
                    tile: parts.get(2).map(|s| s.to_ascii_lowercase()),
                    condition,
                })
            })();
            match result {
                Ok(e) => out.entries.push(e),
                Err(e) => out.warnings.push(format!("{path}: line {line}: {e}")),
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct Decision {
    pub entry: Entry,
    pub enabled: bool,
    pub applied: usize,
    pub reason: String,
}

#[derive(Default, Debug)]
pub struct Report {
    pub decisions: Vec<Decision>,
    pub duplicates: usize,
    pub warnings: Vec<String>,
}

impl Report {
    pub fn read(src: &dyn Source, plugin: &dyn Fn(&str) -> bool) -> Self {
        let lists = Lists::read(src);
        let mut out = Self { duplicates: lists.duplicates, warnings: lists.warnings, ..Self::default() };
        for entry in lists.entries {
            if matches!(&entry.target, Target::Prefab(path) if !src.allows_uio_prefab_edits(path)) {
                out.decisions.push(Decision {
                    entry,
                    enabled: false,
                    applied: 0,
                    reason: "target does not accept prefab injections".into(),
                });
                continue;
            }
            let mut unknown = Vec::new();
            let holds = entry.condition.evaluate(src, plugin, &mut unknown);
            unknown.sort();
            unknown.dedup();
            for word in unknown {
                out.warnings.push(format!("{}: line {}: unknown condition {word:?}; false [hypothesis]", entry.list, entry.line));
            }
            let (enabled, reason) = if !holds {
                (false, "condition false")
            } else if src.read(&prefab_path(&entry.include)).is_none() {
                (false, "file missing")
            } else {
                (true, "target missing")
            };
            out.decisions.push(Decision { entry, enabled, applied: 0, reason: reason.into() });
        }
        out
    }

    pub fn applied(&self) -> usize {
        self.decisions.iter().filter(|d| d.applied > 0).count()
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.warnings.clone();
        lines.extend(self.decisions.iter().map(|d| {
            format!(
                "{}: line {}: {} -> {:?}{}: {} ({} applications)",
                d.entry.list,
                d.entry.line,
                d.entry.include,
                d.entry.target,
                d.entry.tile.as_ref().map_or(String::new(), |s| format!("::{s}")),
                d.reason,
                d.applied
            )
        }));
        lines
    }
}

pub(crate) fn normalize(path: &str) -> String {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    let mut parts = Vec::new();
    for part in path.split('\\') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("\\")
}

pub(crate) fn prefab_path(path: &str) -> String {
    normalize(&format!("menus\\prefabs\\{path}"))
}

/// Resolves a UIO `@<path>` target relative to `menus\`, rejecting empty or
/// parent-escaping paths (`@`, `@.`, `@..\...`) [design].
pub(crate) fn menus_path(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resolved = normalize(&format!("menus\\{trimmed}"));
    (resolved.starts_with("menus\\") && resolved.len() > "menus\\".len()).then_some(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MemSource, Origin, Ui};

    #[test]
    fn real_lines_and_both_delimiters() {
        // [observed: UIO - User Interface Organizer/uio/supported.txt]
        let old = Lists::parse("supported.txt", "wmm\\wmm.xml:inventorymenu:glow_branch\n?The Weapon Mod Menu.esp\nmcm\\mcm.xml:startmenu\n?The Mod Configuration Menu.esp\t||\t?Project Nevada - Core.esm");
        assert!(old.warnings.is_empty());
        assert_eq!(old.entries[0].tile.as_deref(), Some("glow_branch"));
        assert!(matches!(old.entries[1].condition, Condition::Or(_)));
        // [observed: UIO - User Interface Organizer/uio/supported.txt]
        assert_eq!(
            Condition::parse("?JIP Companions Command & Control.esp").unwrap(),
            Condition::Plugin("jip companions command & control.esp".into())
        );
        // [observed: Just Assorted Mods/uio/public/JHM.txt;
        // MCM Extender/UIO/Public/MCMExtender.txt; UI Improvements/uio/public/UII.txt]
        let new = Lists::parse("public.txt", "JHM\\JHM.xml::HUDMainMenu\ntrue\nMCMExtender\\ListRect\\text.xml::@Prefabs\\MCM\\ListRect.xml::text\ntrue\nUII\\CharGenBox.xml::CharGenMenu::TM_DescriptionBox\ntrue");
        assert!(new.warnings.is_empty());
        assert_eq!(new.entries.len(), 3);
        assert_eq!(new.entries[1].target, Target::Prefab("menus\\prefabs\\mcm\\listrect.xml".into()));
    }

    #[test]
    fn mixed_separators_split_include_target_and_tile() {
        // [observed: Companion Map Icons/UIO/Public/CompanionMapIcons.txt, 0.10.0 log
        // audit #8614] The target uses `::` after the include and `:` before the tile.
        let lists = Lists::parse(
            "uio\\public\\CompanionMapIcons.txt",
            "Stentorious\\CompanionMapIcons\\LocalMapQuestMarker.xml::MapMenu:LocalMapQuestMarker\ntrue\nStentorious\\CompanionMapIcons\\WorldMapQuestMarker.xml::MapMenu:WorldMapQuestMarker\ntrue\n",
        );
        assert!(lists.warnings.is_empty(), "{:?}", lists.warnings);
        assert_eq!(lists.entries.len(), 2);
        let local = &lists.entries[0];
        assert_eq!(local.include, "stentorious\\companionmapicons\\localmapquestmarker.xml");
        assert_eq!(local.target, Target::Menu("mapmenu".into()));
        assert_eq!(local.tile.as_deref(), Some("localmapquestmarker"));
        assert_eq!(local.condition, Condition::True);
        let world = &lists.entries[1];
        assert_eq!(world.include, "stentorious\\companionmapicons\\worldmapquestmarker.xml");
        assert_eq!(world.target, Target::Menu("mapmenu".into()));
        assert_eq!(world.tile.as_deref(), Some("worldmapquestmarker"));
        assert_eq!(world.condition, Condition::True);
    }

    #[test]
    fn forgiving_pairs_comments_bom_and_recovery() {
        // [design] Malformed synthetic inputs retain subsequent valid entries, while
        // valid include/target entries that omit line 2 default to Condition::True.
        let lists = Lists::parse(
            "test.txt",
            "\u{feff}; comment\r\nbad entry\r\ntrue\r\nx.xml::HUD\r\ny.xml::HUD\r\ntrue\r\nz.xml::HUD\r\n?\r\nw.xml::HUD\r\n",
        );
        assert_eq!(lists.entries.len(), 3);
        assert_eq!(lists.entries[0].include, "x.xml");
        assert_eq!(lists.entries[0].condition, Condition::True);
        assert_eq!(lists.entries[1].include, "y.xml");
        assert_eq!(lists.entries[1].condition, Condition::True);
        assert_eq!(lists.entries[2].include, "w.xml");
        assert_eq!(lists.entries[2].condition, Condition::True);
        assert_eq!(lists.warnings.len(), 3);
    }

    #[test]
    fn one_line_public_entries_default_condition_to_true() {
        // 1-line public file (no condition line, comments/blank lines allowed).
        let single = Lists::parse(
            "uio\\public\\SingleEntry.txt",
            "; comment\r\n\r\nCustomMod\\HudCard.xml::hudmainmenu\r\n",
        );
        assert!(single.warnings.is_empty(), "{:?}", single.warnings);
        assert_eq!(single.entries.len(), 1);
        assert_eq!(single.entries[0].include, "custommod\\hudcard.xml");
        assert_eq!(single.entries[0].target, Target::Menu("hudmainmenu".into()));
        assert_eq!(single.entries[0].condition, Condition::True);

        // Consecutive 1-line entries mixed with explicit true/false/plugin conditions and
        // a malformed condition containing ':' (rejected, not treated as next entry).
        let mixed = Lists::parse(
            "uio\\public\\Mixed.txt",
            "a.xml::hudmainmenu\nb.xml::hudmainmenu\nfalse\nc.xml::hudmainmenu\n?TestMod.esp\nd.xml::hudmainmenu\nfoo:bar\ne.xml::MessageMenu\n",
        );
        assert_eq!(mixed.warnings.len(), 1);
        assert!(mixed.warnings[0].contains("malformed condition"));
        assert_eq!(mixed.entries.len(), 4);
        assert_eq!((mixed.entries[0].include.as_str(), &mixed.entries[0].condition), ("a.xml", &Condition::True));
        assert_eq!((mixed.entries[1].include.as_str(), &mixed.entries[1].condition), ("b.xml", &Condition::False));
        assert_eq!((mixed.entries[2].include.as_str(), &mixed.entries[2].condition), ("c.xml", &Condition::Plugin("testmod.esp".into())));
        assert_eq!((mixed.entries[3].include.as_str(), &mixed.entries[3].target, &mixed.entries[3].condition), ("e.xml", &Target::Menu("messagemenu".into()), &Condition::True));

        // End-to-end injection on both HUDMainMenu (1-line public file) and MessageMenu.
        let src = MemSource::default()
            .with("uio/public/SingleEntry.txt", "CustomMod\\HudCard.xml::hudmainmenu\n")
            .with("uio/public/MessageCard.txt", "CustomMod\\MessageCard.xml::MessageMenu\ntrue\n")
            .with("menus/prefabs/CustomMod/HudCard.xml", r#"<rect name="HudCard"><visible>1</visible></rect>"#)
            .with("menus/prefabs/CustomMod/MessageCard.xml", r#"<rect name="MessageCard"><visible>1</visible></rect>"#)
            .with("menus/main/hud_main_menu.xml", r#"<menu name="HUDMainMenu"></menu>"#)
            .with("menus/message_menu.xml", r#"<menu name="MessageMenu"></menu>"#);
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        assert!(ui.uio.warnings.is_empty(), "{:?}", ui.uio.warnings);
        ui.load_menu(&src, "menus/main/hud_main_menu.xml").unwrap();
        ui.load_menu(&src, "menus/message_menu.xml").unwrap();
        ui.update();
        assert_eq!(ui.get_float("HUDMainMenu/HudCard/visible"), Some(1.0));
        assert_eq!(ui.get_float("MessageMenu/MessageCard/visible"), Some(1.0));
        assert_eq!(ui.uio.applied(), 2);
    }

    #[test]
    fn conditions_plugins_files_negation_and_unknowns() {
        // [observed: UIO - User Interface Organizer/uio/supported.txt]
        let real = Condition::parse("?Jetpack.esp\t&&\t!darnui").unwrap();
        let src = MemSource::default().with("menus/prefabs/probe.xml", "");
        let mut unknown = Vec::new();
        assert!(real.evaluate(&src, &|n| n == "jetpack.esp", &mut unknown));
        assert!(unknown.is_empty(), "darnui is now a recognized built-in condition: {unknown:?}");
        let mut unknown = Vec::new();
        assert!(!Condition::parse("?Absent.esp && unknownui").unwrap().evaluate(&src, &|_| false, &mut unknown));
        assert_eq!(unknown, ["unknownui"]);
        for (condition, expected) in [
            ("#probe.xml && !?Absent.esp", true),
            ("#missing.xml", false),
            ("?Absent.esp || #probe.xml && true", true),
            ("!#probe.xml", false),
            ("darnui", false),
            ("darn", false),
            ("vui+", false),
            ("false", false),
            ("!false", true),
            ("!?Jetpack.esp", false),
        ] {
            let mut u = Vec::new();
            assert_eq!(Condition::parse(condition).unwrap().evaluate(&src, &|n| n == "jetpack.esp", &mut u), expected);
            assert!(u.is_empty(), "condition {condition:?} reported unknown: {u:?}");
        }
        assert_eq!(prefab_path("../ySI/ySI.xml"), "menus\\ysi\\ysi.xml");
    }

    fn fixture() -> MemSource {
        // [design] Synthetic XML exercises menu, included prefab and deferred templates.
        MemSource::default()
            .with("menus/hud.xml", r#"<menu name="HUDMainMenu"><rect name="Existing"/><include src="base.xml"/></menu>"#)
            .with(
                "menus/prefabs/base.xml",
                r#"<rect name="Container"/><template name="Row"><rect name="row"><include src="row.xml"/></rect></template>"#,
            )
            .with("menus/prefabs/row.xml", r#"<text name="label"><string>old</string></text>"#)
            .with_loose("menus/prefabs/added.xml", r#"<rect name="Existing"><include src="child.xml"/></rect>"#)
            .with("menus/prefabs/child.xml", r#"<text name="Child"/>"#)
            .with_loose("menus/prefabs/change.xml", "<string>patched</string>")
    }

    #[test]
    fn stable_lists_deduplicate_and_report_reasons() {
        let src = fixture()
            .with("UIO/supported.txt", "added.xml:hudmainmenu\ntrue")
            .with("UIO/Public/z.txt", "added.xml::HUDMAINMENU\ntrue\nabsent.xml::HUDMainMenu\ntrue\nadded.xml::MissingMenu\ntrue")
            .with("uio/public/a.txt", "added.xml::HUDMainMenu::Container\n?JustAssortedMods.esp\nadded.xml::HUDMainMenu::NotHere\ntrue\nadded.xml::HUDMainMenu\n?Absent.esp && unknownui")
            .with("uio/public/deeper/ignored.txt", "added.xml::HUDMainMenu\ntrue");
        let mut ui = Ui::new();
        ui.configure_uio(&src, |n| n.eq_ignore_ascii_case("JustAssortedMods.esp"));
        assert_eq!(ui.uio.duplicates, 1);
        assert!(ui.uio.decisions[1].entry.list.ends_with("a.txt"));
        assert_eq!(ui.uio.warnings.len(), 1);
        let root = ui.load_menu(&src, "menus/hud.xml").unwrap();
        assert_eq!(ui.uio.applied(), 2);
        assert_eq!(
            ui.uio.decisions.iter().map(|d| d.reason.as_str()).collect::<Vec<_>>(),
            ["applied", "applied", "target missing", "condition false", "file missing", "target missing"]
        );
        assert_eq!(ui.tile(*ui.tile(root).children.last().unwrap()).name, "Existing");
        let patched = ui.find_tile("HUDMainMenu/Container/Existing").unwrap();
        assert_eq!(ui.tile(patched).origin, Origin::File { path: "menus\\prefabs\\added.xml".into(), loose: true });
        // [design] Both collision with a vanilla name and unavailable archived names
        // must allow a loose UIO addition and its ordinary include descendants to draw.
        let names = Ui::file_name_paths(&src, "menus/hud.xml").unwrap();
        let added = *ui.tile(root).children.last().unwrap();
        assert!(ui.mod_tile_drawn(added, Some(&names)));
        assert!(ui.mod_tile_drawn(added, None));
        assert!(ui.mod_tile_drawn(ui.tile(added).children[0], None));
        assert!(!ui.mod_tile_drawn(root, None));
        ui.load_menu(&src, "menus/hud.xml").unwrap();
        assert_eq!(ui.uio.decisions[0].applied, 2);
        assert!(!ui.tile(root).live);
    }

    #[test]
    fn prefab_named_targets_whole_fragments_and_templates() {
        let src = fixture().with(
            "uio/public/test.txt",
            "added.xml::@Prefabs\\base.xml::Container\ntrue\nchange.xml::@Prefabs\\row.xml::label\ntrue\nadded.xml::@Prefabs\\base.xml\ntrue",
        );
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        ui.load_menu(&src, "menus/hud.xml").unwrap();
        assert_eq!(ui.uio.applied(), 3);
        assert!(ui.find_tile("HUDMainMenu/Container/Existing/Child").is_some());
        ui.add_from_template(&src, "HUDMainMenu", "Row", Some("Made")).unwrap();
        assert_eq!(ui.get_string("HUDMainMenu/Made/label/string").as_deref(), Some("patched"));
    }

    #[test]
    fn menu_entry_for_a_file_the_menu_already_includes_is_not_included_again() {
        // #9269: MCM's start_menu.xml includes includes_StartMenu.xml, which includes
        // MCM\MCM.xml; UIO's supported.txt lists the same file for StartMenu.
        let src = MemSource::default()
            .with("menus/options/start_menu.xml", r#"<menu name="StartMenu"><rect name="Vanilla"/><include src="includes_StartMenu.xml"/></menu>"#)
            .with("menus/prefabs/includes_StartMenu.xml", r#"<include src="MCM\MCM.xml"/>"#)
            .with("menus/prefabs/MCM/MCM.xml", r#"<rect name="MCM"><rect name="ModList"/></rect>"#)
            .with("menus/prefabs/patch.xml", r#"<rect name="Patch"/>"#)
            // [observed: UIO - User Interface Organizer/uio/supported.txt]
            .with("uio/supported.txt", "mcm\\mcm.xml:startmenu\n?The Mod Configuration Menu.esp")
            .with("uio/public/test.txt", "patch.xml::@Prefabs\\MCM\\MCM.xml::MCM\ntrue");
        let mut ui = Ui::new();
        ui.configure_uio(&src, |p| p.eq_ignore_ascii_case("The Mod Configuration Menu.esp"));
        for _ in 0..2 {
            let root = ui.load_menu(&src, "menus/options/start_menu.xml").unwrap();
            let names: Vec<_> = ui.tile(root).children.iter().map(|&c| ui.tile(c).name.clone()).collect();
            assert_eq!(names, ["Vanilla", "MCM"]);
            let mcm = ui.find_tile("StartMenu/MCM").unwrap();
            let names: Vec<_> = ui.tile(mcm).children.iter().map(|&c| ui.tile(c).name.clone()).collect();
            assert_eq!(names, ["ModList", "Patch"]);
        }
        let menu = ui.uio.decisions.iter().find(|d| matches!(&d.entry.target, Target::Menu(_))).unwrap();
        assert!(menu.enabled);
        assert_eq!(menu.applied, 0);
        assert_eq!(menu.reason, "already included by the menu");
        // The prefab patch ran once per build (two builds), not twice per build.
        let prefab = ui.uio.decisions.iter().find(|d| matches!(&d.entry.target, Target::Prefab(_))).unwrap();
        assert_eq!(prefab.applied, 2);
    }

    #[test]
    fn menu_entry_for_a_file_the_menu_does_not_include_is_still_added() {
        let src = MemSource::default()
            .with("menus/options/start_menu.xml", r#"<menu name="StartMenu"><rect name="Vanilla"/></menu>"#)
            .with("menus/prefabs/MCM/MCM.xml", r#"<rect name="MCM"/>"#)
            .with("uio/supported.txt", "mcm\\mcm.xml:startmenu\ntrue");
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        let root = ui.load_menu(&src, "menus/options/start_menu.xml").unwrap();
        let names: Vec<_> = ui.tile(root).children.iter().map(|&c| ui.tile(c).name.clone()).collect();
        assert_eq!(names, ["Vanilla", "MCM"]);
        assert_eq!(ui.uio.applied(), 1);
    }

    #[test]
    fn recursive_uio_includes_are_bounded_and_archived_ones_stay_hidden() {
        let src = MemSource::default()
            .with("menus/hud.xml", "<menu name=\"HUD\"/>")
            .with("menus/prefabs/cycle.xml", "<rect name=\"Cycle\"/>")
            .with("uio/public/test.txt", "cycle.xml::HUD\ntrue\ncycle.xml::@Prefabs\\cycle.xml\ntrue");
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        let root = ui.load_menu(&src, "menus/hud.xml").unwrap();
        assert!(ui.warnings.iter().any(|w| w.contains("nested too deep")));
        assert!(ui.mod_added_tiles(root).is_empty());
        assert!(!ui.has_mod_added_tiles(root));
        assert!(!ui.mod_tile_drawn(ui.tile(root).children[0], None));
    }

    #[test]
    fn renderer_tracks_the_addition_not_every_use_of_its_filename() {
        // [design] One archived prefab may be included by the menu and, through a loose
        // file, by UIO in the same menu. (UIO naming the very file the menu includes adds
        // nothing, #9269.)
        let src = MemSource::default()
            .with("menus/hud.xml", "<menu name=\"HUD\"><include src=\"same.xml\"/></menu>")
            .with_loose("menus/prefabs/same.xml", "<include src=\"archived.xml\"/>")
            .with_loose("menus/prefabs/added.xml", "<include src=\"archived.xml\"/>")
            .with("menus/prefabs/archived.xml", "<rect name=\"Same\"/>")
            .with("uio/public/test.txt", "added.xml::HUD\ntrue");
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        let root = ui.load_menu(&src, "menus/hud.xml").unwrap();
        let children = &ui.tile(root).children;
        assert_eq!(children.len(), 2);
        assert!(!ui.mod_tile_drawn(children[0], None));
        assert!(ui.mod_tile_drawn(children[1], None));
        assert_eq!(ui.mod_added_tiles(root), [children[1]]);
        assert!(matches!(ui.tile(children[1]).origin, Origin::File { loose: false, .. }));
        // [design: #938] The UIO tile counts, and no longer once the UIO tiles are forgotten.
        assert!(ui.has_mod_added_tiles(root));
        ui.configure_uio(&src, |_| false);
        assert!(ui.mod_added_tiles(root).is_empty() && !ui.has_mod_added_tiles(root));
    }

    #[test]
    fn menus_relative_at_targets_patch_globals_and_menus_and_reject_escapes() {
        let parsed = Lists::parse(
            "at.txt",
            "preload.xml::@globals.xml\ntrue\n\
             patch.xml::@main\\hud.xml\ntrue\n\
             bad1.xml::@\ntrue\n\
             bad2.xml::@..\ntrue\n\
             bad3.xml::@..\\outside.xml\ntrue\n",
        );
        assert_eq!(parsed.entries.len(), 2);
        assert_eq!(parsed.entries[0].target, Target::Prefab("menus\\globals.xml".into()));
        assert_eq!(parsed.entries[1].target, Target::Prefab("menus\\main\\hud.xml".into()));
        assert_eq!(parsed.warnings.len(), 3, "{:?}", parsed.warnings);

        let src = MemSource::default()
            .with("menus/globals.xml", r#"<rect name="Strings"><_base>1</_base></rect>"#)
            .with("menus/main/hud.xml", r#"<menu name="HUDMainMenu"><rect name="Base"/></menu>"#)
            .with_loose("menus/prefabs/preload.xml", r#"<_preloaded>42</_preloaded>"#)
            .with_loose("menus/prefabs/patch.xml", r#"<rect name="Added"><x>7</x></rect>"#)
            .with_loose("menus/sibling/extra.xml", r#"<_from_sibling>9</_from_sibling>"#)
            .with(
                "uio/public/at_targets.txt",
                "preload.xml::@globals.xml\ntrue\n\
                 patch.xml::@main\\hud.xml\ntrue\n\
                 ..\\sibling\\extra.xml::HUDMainMenu\ntrue\n",
            );
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        assert!(ui.uio.warnings.is_empty(), "{:?}", ui.uio.warnings);
        assert!(ui.load_globals(&src));
        let hud = ui.load_menu(&src, "menus\\main\\hud.xml").unwrap();
        ui.update();
        assert_eq!(ui.uio.applied(), 3);
        assert_eq!(ui.get_float("globals()/_base"), Some(1.0));
        assert_eq!(ui.get_float("globals()/_preloaded"), Some(42.0));
        assert_eq!(ui.get_float("HUDMainMenu/Added/x"), Some(7.0));
        assert_eq!(ui.get_float("HUDMainMenu/_from_sibling"), Some(9.0));
        assert!(ui.warnings.is_empty(), "{:?}", ui.warnings);
        assert!(ui.has_mod_added_tiles(hud));
    }

    #[test]
    fn vanilla_unchanged_without_uio_lists() {
        // [design] Unmodded vanilla control: no `uio/` lists means zero decisions, zero
        // warnings, and identical loaded tile tree.
        let src = fixture();
        let mut plain = Ui::new();
        let plain_hud = plain.load_menu(&src, "menus/hud.xml").unwrap();
        let mut with_uio = Ui::new();
        with_uio.configure_uio(&src, |_| false);
        let uio_hud = with_uio.load_menu(&src, "menus/hud.xml").unwrap();
        assert!(with_uio.uio.decisions.is_empty());
        assert!(with_uio.uio.warnings.is_empty());
        assert_eq!(with_uio.uio.applied(), 0);
        assert_eq!(with_uio.tile(uio_hud).children.len(), plain.tile(plain_hud).children.len());
        assert!(!with_uio.has_mod_added_tiles(uio_hud));
    }

    #[test]
    fn builtin_vui_plus_and_darn_conditions() {
        // Parsing and deduplication of `vui+`, `darn`, `darnui`, and `false`.
        assert_eq!(Condition::parse("vui+").unwrap(), Condition::VuiPlus);
        assert_eq!(Condition::parse("VUI+").unwrap(), Condition::VuiPlus);
        assert_eq!(Condition::parse("darn").unwrap(), Condition::DarnUi);
        assert_eq!(Condition::parse("DarN").unwrap(), Condition::DarnUi);
        assert_eq!(Condition::parse("darnui").unwrap(), Condition::DarnUi);
        assert_eq!(Condition::parse("DarnUI").unwrap(), Condition::DarnUi);
        assert_eq!(Condition::parse("false").unwrap(), Condition::False);
        assert_eq!(Condition::parse("FALSE").unwrap(), Condition::False);

        // Vanilla (neither VUI+ nor DarN installed): all built-ins false, zero unknown warnings.
        let vanilla = MemSource::default().with("menus/ySI/ySI.xml", "<rect name=\"ySI\"/>");
        for (expr, expected) in [
            ("vui+", false),
            ("darn", false),
            ("darnui", false),
            ("vui+ || darn", false),
            ("!vui+ && !darn && #..\\ySI\\ySI.xml", true),
            ("vui+ && #..\\ySI\\ySI.xml", false),
            ("darn && #..\\ySI\\ySI.xml", false),
        ] {
            let mut u = Vec::new();
            assert_eq!(Condition::parse(expr).unwrap().evaluate(&vanilla, &|_| false, &mut u), expected, "vanilla expr {expr}");
            assert!(u.is_empty(), "{expr}: {u:?}");
        }

        // Standalone DarN_Fonts pack must NOT false-positive as DarNified UI or VUI+.
        let darn_fonts_only = MemSource::default().with("menus/prefabs/DarN_Fonts/DarN_Fonts.xml", "<rect/>");
        for expr in ["darn", "darnui", "vui+"] {
            let mut u = Vec::new();
            assert!(!Condition::parse(expr).unwrap().evaluate(&darn_fonts_only, &|_| false, &mut u), "DarN_Fonts must not match {expr}");
            assert!(u.is_empty());
        }

        // Positive triggers for `vui+`: plugin, settings.xml, hudcenteredtext.xml.
        let mut u = Vec::new();
        assert!(Condition::VuiPlus.evaluate(&MemSource::default(), &|p| p == "vanilla ui plus.esp", &mut u));
        assert!(Condition::VuiPlus.evaluate(&MemSource::default().with("menus/prefabs/VUI+/settings.xml", ""), &|_| false, &mut u));
        assert!(Condition::VuiPlus.evaluate(&MemSource::default().with("menus/prefabs/VUI+/hudcenteredtext.xml", ""), &|_| false, &mut u));
        assert!(!Condition::DarnUi.evaluate(&MemSource::default().with("menus/prefabs/VUI+/settings.xml", ""), &|p| p == "vanilla ui plus.esp", &mut u));
        assert!(u.is_empty());

        // Positive triggers for `darn` / `darnui`: plugin, DUINVSettings.xml, darn\text_box.xml.
        assert!(Condition::DarnUi.evaluate(&MemSource::default(), &|p| p == "darnifieduinv.esp", &mut u));
        assert!(Condition::DarnUi.evaluate(&MemSource::default().with("menus/prefabs/DUINVSettings.xml", ""), &|_| false, &mut u));
        assert!(Condition::DarnUi.evaluate(&MemSource::default().with("menus/prefabs/darn/text_box.xml", ""), &|_| false, &mut u));
        assert!(!Condition::VuiPlus.evaluate(&MemSource::default().with("menus/prefabs/DUINVSettings.xml", ""), &|p| p == "darnifieduinv.esp", &mut u));
        assert!(u.is_empty());

        // End-to-end UIO branching (PipBoyUITweaks / MCMExtender pattern) + `darn`/`darnui` dedup.
        let base = || {
            MemSource::default()
                .with("menus/hud.xml", r#"<menu name="HUDMainMenu"><rect name="Root"/></menu>"#)
                .with("menus/ySI/ySI.xml", "<rect name=\"ySI\"/>")
                .with_loose("menus/prefabs/vanilla_branch.xml", r#"<rect name="VanillaBranch"/>"#)
                .with_loose("menus/prefabs/vui_branch.xml", r#"<rect name="VuiBranch"/>"#)
                .with_loose("menus/prefabs/darn_branch.xml", r#"<rect name="DarnBranch"/>"#)
                .with(
                    "uio/public/branches.txt",
                    "vanilla_branch.xml::HUDMainMenu\n!vui+ && !darn && #..\\ySI\\ySI.xml\n\
                     vui_branch.xml::HUDMainMenu\nvui+ && #..\\ySI\\ySI.xml\n\
                     darn_branch.xml::HUDMainMenu\ndarn\n\
                     darn_branch.xml::HUDMainMenu\ndarnui\n",
                )
        };

        // With VUI+ prefab + DarN_Fonts: VUI+ branch applies, vanilla & DarN branches do not.
        let vui_src = base()
            .with("menus/prefabs/VUI+/settings.xml", "")
            .with("menus/prefabs/DarN_Fonts/DarN_Fonts.xml", "");
        let mut ui = Ui::new();
        ui.configure_uio(&vui_src, |_| false);
        assert_eq!(ui.uio.duplicates, 1, "darn and darnui normalize to the same condition for dedup");
        assert!(ui.uio.warnings.is_empty(), "{:?}", ui.uio.warnings);
        ui.load_menu(&vui_src, "menus/hud.xml").unwrap();
        assert!(ui.find_tile("HUDMainMenu/VuiBranch").is_some());
        assert!(ui.find_tile("HUDMainMenu/VanillaBranch").is_none());
        assert!(ui.find_tile("HUDMainMenu/DarnBranch").is_none());

        // With DarNifiedUINV.esp: DarN branch applies, vanilla & VUI+ branches do not.
        let darn_src = base();
        let mut ui = Ui::new();
        ui.configure_uio(&darn_src, |p| p.eq_ignore_ascii_case("DarNifiedUINV.esp"));
        assert!(ui.uio.warnings.is_empty(), "{:?}", ui.uio.warnings);
        ui.load_menu(&darn_src, "menus/hud.xml").unwrap();
        assert!(ui.find_tile("HUDMainMenu/DarnBranch").is_some());
        assert!(ui.find_tile("HUDMainMenu/VanillaBranch").is_none());
        assert!(ui.find_tile("HUDMainMenu/VuiBranch").is_none());
    }

    #[test]
    fn three_line_public_list_entries_and_malformed_edge_cases() {
        // [observed: AimCollisionIndicator.txt, Colorful Icons Support - ySI.txt,
        // ySIAssortedFixes.txt] 3-line entries keep line 2's condition and consume
        // the trailing `true` without warnings.
        let text = "\
            main.xml::HUDMainMenu\n\
            true\n\
            jdc_patch.xml::@Prefabs\\JDC\\JDC.xml::JDC\n\
            #JDC\\JDC.xml\n\
            true\n\
            jlm_patch.xml::@Prefabs\\JLM\\JLM.xml::JLMIconImage\n\
            #JLM\\JLM.xml\n\
            TRUE\n\
            hotkey.xml::InventoryMenu::IM_HotkeyButton\n\
            !#VUI+\\hudcenteredtext.xml\n\
            true\n\
            modbtn.xml::InventoryMenu::IM_ModButton\n\
            true\n";
        let parsed = Lists::parse("three_line.txt", text);
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert_eq!(parsed.entries.len(), 5);
        assert_eq!(parsed.entries[1].condition, Condition::File("jdc\\jdc.xml".into()));
        assert_eq!(parsed.entries[2].condition, Condition::File("jlm\\jlm.xml".into()));
        assert_eq!(parsed.entries[3].condition, Condition::Not(Box::new(Condition::File("vui+\\hudcenteredtext.xml".into()))));
        assert_eq!(parsed.entries[4].include, "modbtn.xml");
        assert_eq!(parsed.entries[4].condition, Condition::True);

        // End-to-end evaluation & application for 3-line entries (both true and false line 2).
        let src = MemSource::default()
            .with("menus/hud.xml", r#"<menu name="HUDMainMenu"><include src="JLM/JLM.xml"/></menu>"#)
            .with("menus/prefabs/JLM/JLM.xml", r#"<rect name="JLMIconImage"/>"#)
            .with("menus/prefabs/VUI+/hudcenteredtext.xml", "<rect/>")
            .with_loose("menus/prefabs/jlm_color.xml", r#"<systemcolor>0</systemcolor>"#)
            .with_loose("menus/prefabs/hotkey_fix.xml", r#"<rect name="HotkeyFix"/>"#)
            .with(
                "uio/public/three_line_live.txt",
                "jlm_color.xml::@Prefabs\\JLM\\JLM.xml::JLMIconImage\n#JLM\\JLM.xml\ntrue\n\
                 hotkey_fix.xml::HUDMainMenu\n!#VUI+\\hudcenteredtext.xml\ntrue\n",
            );
        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        assert!(ui.uio.warnings.is_empty(), "{:?}", ui.uio.warnings);
        ui.load_menu(&src, "menus/hud.xml").unwrap();
        ui.update();
        assert_eq!(ui.get_float("HUDMainMenu/JLMIconImage/systemcolor"), Some(0.0));
        assert!(ui.find_tile("HUDMainMenu/HotkeyFix").is_none(), "line 2 condition !#VUI+\\hudcenteredtext.xml must stay false despite trailing true");

        // Edge cases: 4th stray `true`, 3rd-line `false`, 3rd-line garbage, broken line 2 + `true`,
        // and standalone `true` all emit `malformed` warnings without corrupting valid neighbors.
        let malformed = "\
            a.xml::HUDMainMenu\n#x.xml\ntrue\ntrue\n\
            b.xml::HUDMainMenu\n#x.xml\nfalse\n\
            c.xml::HUDMainMenu\ntrue\ngarbage\n\
            d.xml::HUDMainMenu\n?\ntrue\n\
            e.xml::HUDMainMenu\ntrue\n";
        let edge = Lists::parse("edge.txt", malformed);
        assert_eq!(
            edge.entries.iter().map(|e| e.include.as_str()).collect::<Vec<_>>(),
            ["a.xml", "b.xml", "c.xml", "e.xml"]
        );
        assert_eq!(edge.entries[0].condition, Condition::File("x.xml".into()));
        assert_eq!(edge.entries[1].condition, Condition::File("x.xml".into()));
        assert_eq!(edge.entries[2].condition, Condition::True);
        // Warnings: line 4 (4th true), line 7 (3rd false), line 10 (garbage), line 11 (broken ?), line 13 (stray true after broken entry).
        assert_eq!(edge.warnings.len(), 5, "{:?}", edge.warnings);
    }

    #[test]
    fn menu_named_targets_patch_template_tiles_and_nested_includes() {
        // [design] Synthetic menu with root and descendant templates exercises Target::Menu
        // patching of template tiles, stacked overrides, chained injections, nested prefab
        // UIO rules, live-tile precedence, and both add_from_template and prepared code-tile
        // instantiation.
        let src = MemSource::default()
            .with(
                "menus/map_menu.xml",
                r#"<menu name="MapMenu">
                    <rect name="LiveTile"><_tag>0</_tag></rect>
                    <rect name="ListHost">
                        <template name="RowTemplate">
                            <hotrect name="RowRect">
                                <text name="RowExtra"><systemcolor>1</systemcolor></text>
                            </hotrect>
                        </template>
                    </rect>
                    <template name="MapMarkerTemplate">
                        <image name="MapMarker">
                            <systemcolor>1</systemcolor>
                            <depth>10</depth>
                            <rect name="LiveTile"><_tag>99</_tag></rect>
                        </image>
                    </template>
                </menu>"#,
            )
            .with_loose("menus/prefabs/patch_color.xml", r#"<systemcolor>0</systemcolor><red>255</red>"#)
            .with_loose("menus/prefabs/patch_marker.xml", r#"<depth>504</depth><image name="OverlayIcon"><include src="overlay_inner.xml"/></image>"#)
            .with_loose("menus/prefabs/overlay_inner.xml", r#"<alpha>128</alpha>"#)
            .with_loose("menus/prefabs/overlay_prefab_patch.xml", r#"<brightness>200</brightness>"#)
            .with_loose("menus/prefabs/overlay_child_patch.xml", r#"<zoom>50</zoom>"#)
            .with_loose("menus/prefabs/row_extra_patch.xml", r#"<systemcolor>4</systemcolor>"#)
            .with_loose("menus/prefabs/live_patch.xml", r#"<_tag>7</_tag>"#)
            .with(
                "uio/public/a_first.txt",
                "patch_color.xml::MapMenu::MapMarker\ntrue\n\
                 patch_marker.xml::MapMenu::MapMarker\ntrue\n\
                 overlay_child_patch.xml::MapMenu::OverlayIcon\ntrue\n\
                 overlay_prefab_patch.xml::@Prefabs\\overlay_inner.xml\ntrue\n\
                 row_extra_patch.xml::MapMenu::RowExtra\ntrue\n\
                 live_patch.xml::MapMenu::LiveTile\ntrue\n\
                 live_patch.xml::MapMenu::NonExistentTile\ntrue\n",
            );

        let mut ui = Ui::new();
        ui.configure_uio(&src, |_| false);
        assert!(ui.uio.warnings.is_empty(), "{:?}", ui.uio.warnings);
        ui.load_menu(&src, "menus/map_menu.xml").unwrap();
        ui.update();

        assert_eq!(ui.uio.applied(), 6);
        assert_eq!(
            ui.uio.decisions.iter().map(|d| d.reason.as_str()).collect::<Vec<_>>(),
            ["applied", "applied", "applied", "applied", "applied", "applied", "target missing"]
        );

        // Live tile takes precedence over an identically named tile inside a template.
        assert_eq!(ui.get_float("MapMenu/LiveTile/_tag"), Some(7.0));

        // Instantiate root template via add_from_template and verify stacked + chained + nested prefab UIO edits.
        ui.add_from_template(&src, "MapMenu", "MapMarkerTemplate", Some("Marker0")).unwrap();
        ui.update();
        assert_eq!(ui.get_float("MapMenu/Marker0/systemcolor"), Some(0.0));
        assert_eq!(ui.get_float("MapMenu/Marker0/red"), Some(255.0));
        assert_eq!(ui.get_float("MapMenu/Marker0/depth"), Some(504.0));
        assert_eq!(ui.get_float("MapMenu/Marker0/OverlayIcon/alpha"), Some(128.0));
        assert_eq!(ui.get_float("MapMenu/Marker0/OverlayIcon/brightness"), Some(200.0));
        assert_eq!(ui.get_float("MapMenu/Marker0/OverlayIcon/zoom"), Some(50.0));
        assert_eq!(ui.get_float("MapMenu/Marker0/LiveTile/_tag"), Some(99.0));

        // Instantiate descendant template via add_code_tile_from_template (the list-row path).
        ui.add_code_tile_from_template(&src, "MapMenu/ListHost", "RowTemplate", Some("Row0")).unwrap();
        ui.update();
        assert_eq!(ui.get_float("MapMenu/ListHost/Row0/RowExtra/systemcolor"), Some(4.0));
    }
}
