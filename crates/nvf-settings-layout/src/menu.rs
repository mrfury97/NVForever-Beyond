//! The settings page as the game lays it out in a run, written beside `NVForever.ini`
//! ([`MENU_FILE`]) once every row is registered, for the launcher [design: owner
//! 2026-11-16: the launcher's settings must always be the game's, so it never names a menu
//! the game does not have]. The game writes it from its own registry and the table in this
//! crate (`engine/nvf-play/src/settings_menu.rs`); the launcher shows it while its
//! [`Menu::version`] and [`Menu::layout`] are the launcher's own (an update brings a new game
//! that has not run yet, a dev build another table: the launcher then shows its built-in copy
//! of the table, `crates/nvf-launcher/src/catalog.rs`).
//!
//! The words are as the page shows them in the game's language (Title Case in English). The
//! Controls tab's own rows (bindings, sensitivities, kept in `[Controls]`) are not in it: the
//! launcher changes `[Settings]` only.

use serde::{Deserialize, Serialize};

/// The file's name, beside `NVForever.ini`.
pub const MENU_FILE: &str = "settings-menu.json";

/// The page: its tabs in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Menu {
    /// The game's version (the workspace's), which the launcher compares with its own.
    pub version: String,
    /// The table's stamp ([`crate::layout_stamp`]), which the launcher compares with its own:
    /// dev builds between releases share a version. Empty in a file written before it.
    #[serde(default)]
    pub layout: String,
    pub tabs: Vec<Tab>,
}

/// A tab with rows (a tab with none is left out, as the launcher shows none).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    /// Its name in the table (`crate::TAB_ORDER`, English), what both menus go by.
    pub name: String,
    /// Its name as the page shows it.
    pub label: String,
    pub categories: Vec<Category>,
}

/// A category of a tab: the Tweaks tab's group, its heading (none on a tab of one
/// category), its rows in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Category {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    pub rows: Vec<Row>,
}

/// A row: its `[Settings]` key, its label and note as the page shows them, how it changes,
/// and what of other rows it needs (`crate::shown_with`, `crate::needs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub key: String,
    pub label: String,
    pub note: String,
    pub kind: Kind,
    /// The value the game takes while the INI has none, as the INI would keep it (`1`,
    /// `0.50`, a list's choice by name); empty when the run did not say. The launcher reads
    /// a rule's parent missing from the INI as this.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default: String,
    /// Shown only while this holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_with: Option<Rule>,
    /// Greyed while one of these does not hold (the first one's `why` said).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<Rule>,
}

/// What a row needs of another row ([`crate::Rule`]): `parent` (a `[Settings]` key, or
/// [`crate::DEVICE_ROW`]) on when `choices` is empty, else on one of `choices` (by name);
/// `why` in the page's words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub parent: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

impl Rule {
    /// The shared table's rule, its `why` through `words` (the game's translation).
    pub fn of(r: crate::Rule, words: impl Fn(&'static str) -> String) -> Rule {
        Rule { parent: r.parent.to_string(), choices: r.choices.iter().map(|c| c.to_string()).collect(), why: if r.why.is_empty() { String::new() } else { words(r.why) } }
    }
}

/// How a row changes, as the INI keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Kind {
    /// On or off: `key=1` / `key=0`.
    Switch,
    /// A part of a full amount from `min` to 1 in `step`s (`key=0.50`); `steps`: the words the
    /// page shows for each value it reaches, when it shows words and not a percentage.
    Slider {
        min: f32,
        step: f32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        steps: Vec<Step>,
    },
    /// A list: its choices as the run had them (a machine's displays, the language files).
    List { choices: Vec<Choice> },
}

/// A value a slider reaches and the words the page shows for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub value: f32,
    pub label: String,
}

/// A list's choice: its name (what the INI keeps for most lists) and its words on the page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub name: String,
    pub label: String,
}

impl Menu {
    /// The menu from the file's text; `None`: not one (an older or a broken file).
    pub fn parse(text: &str) -> Option<Menu> {
        serde_json::from_str(text).ok()
    }

    /// The file's text.
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Every row, tab by tab, in the page's order.
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.tabs.iter().flat_map(|t| t.categories.iter().flat_map(|c| c.rows.iter()))
    }
}

impl Step {
    /// The words of the step nearest `v` among `steps`.
    pub fn nearest(steps: &[Step], v: f32) -> Option<&str> {
        steps.iter().min_by(|a, b| (a.value - v).abs().total_cmp(&(b.value - v).abs())).map(|s| s.label.as_str())
    }

    /// The value of the step `text` names, typed into the slider (issue #6632) [design]: the
    /// step whose words are `text` (any case, spaces around: "Off"); else the step whose words
    /// show the number nearest the one typed ("141" on a slider showing "140 m" and "145 m"
    /// takes the 140 m step; past the ends, the end), so the player types what the page shows
    /// and is held to the slider's range and steps. Only when no step's words show a number
    /// is a number typed taken as the part itself, as before. `None`: neither.
    pub fn parse(steps: &[Step], text: &str) -> Option<f32> {
        let t = text.trim();
        if let Some(s) = steps.iter().find(|s| s.label.trim().eq_ignore_ascii_case(t)) {
            return Some(s.value);
        }
        let n = typed_number(t)?;
        let shown: Vec<(f32, f32)> = steps.iter().filter_map(|s| Some((s.value, typed_number_in(&s.label)?))).collect();
        if shown.is_empty() {
            return Some(n);
        }
        shown.iter().min_by(|a, b| (a.1 - n).abs().total_cmp(&(b.1 - n).abs())).map(|s| s.0)
    }
}

/// A number the player typed into a slider (issue #6632): spaces around, a `%` or a unit
/// after it ("75%", "90 deg"), a comma for the decimal point ("1,5") [design]. `None`:
/// no number, or one that is not finite.
pub fn typed_number(text: &str) -> Option<f32> {
    let t = text.trim();
    let n = typed_number_in(t)?;
    // The number must start the text (after a sign): "x2" is not 2. A leading decimal point
    // needs a digit right after it: ".5" is 0.5, ".foo5" is no number.
    let rest = t.trim_start_matches(['+', '-']);
    let mut chars = rest.chars();
    let starts = match chars.next() {
        Some(c) if c.is_ascii_digit() => true,
        Some('.' | ',') => chars.next().is_some_and(|c| c.is_ascii_digit()),
        _ => false,
    };
    starts.then_some(n)
}

/// The first number in `text` ("90°" 90, "-0.5 m" -0.5, "1,5x" 1.5, "Off" none): what a
/// slider's words show, or what was typed.
fn typed_number_in(text: &str) -> Option<f32> {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.iter().position(|c| c.is_ascii_digit())?;
    // A sign or a decimal point right before the first digit belongs to it.
    let mut from = start;
    if from > 0 && matches!(chars[from - 1], '.' | ',') {
        from -= 1;
    }
    if from > 0 && matches!(chars[from - 1], '-' | '+') {
        from -= 1;
    }
    let mut end = start;
    let mut point = matches!(chars[from..start].last(), Some('.' | ','));
    while end < chars.len() {
        let c = chars[end];
        if c.is_ascii_digit() {
            end += 1;
        } else if !point && matches!(c, '.' | ',') && chars.get(end + 1).is_some_and(char::is_ascii_digit) {
            point = true;
            end += 1;
        } else {
            break;
        }
    }
    let number: String = chars[from..end].iter().map(|&c| if c == ',' { '.' } else { c }).collect();
    number.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// The part of a percentage slider (no words, `min` to 1) that `text` types: "75", "75%"
/// or "75 %" is 0.75 (issue #6632) [design]; the caller fits it to the range and steps.
pub fn typed_percent(text: &str) -> Option<f32> {
    typed_number(text).map(|v| v / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_reads_back_as_written() {
        let m = Menu {
            version: "0.7.0".into(),
            layout: crate::layout_stamp(),
            tabs: vec![Tab {
                name: "Gameplay".into(),
                label: "Gameplay".into(),
                categories: vec![Category {
                    group: None,
                    heading: Some("Game".into()),
                    rows: vec![
                        Row { key: "hardcore".into(), label: "Hardcore Mode".into(), note: "On: …".into(), kind: Kind::Switch, default: "0".into(), shown_with: None, needs: vec![] },
                        Row { key: "difficulty".into(), label: "Difficulty".into(), note: "".into(), kind: Kind::Slider { min: 0.0, step: 0.25, steps: vec![Step { value: 0.0, label: "Very Easy".into() }, Step { value: 0.25, label: "Easy".into() }] }, default: String::new(), shown_with: None, needs: vec![] },
                        Row {
                            key: "vats-slowdown".into(),
                            label: "V.A.T.S. Time Slowdown".into(),
                            note: "".into(),
                            kind: Kind::List { choices: vec![Choice { name: "100% (full stop)".into(), label: "100% (Full Stop)".into() }] },
                            default: "100% (full stop)".into(),
                            shown_with: None,
                            needs: crate::needs("vats-slowdown").into_iter().map(|r| Rule::of(r, str::to_string)).collect(),
                        },
                    ],
                }],
            }],
        };
        let text = m.to_text();
        assert!(!text.contains("\"group\""), "no group outside the Tweaks tab: {text}");
        assert_eq!(Menu::parse(&text), Some(m.clone()));
        assert_eq!(m.rows().map(|r| r.key.as_str()).collect::<Vec<_>>(), ["hardcore", "difficulty", "vats-slowdown"]);
        assert!(text.contains("\"parent\": \"vats-style\"") && !text.contains("shown_with"), "only the rules a row has: {text}");
        assert_eq!(Menu::parse("{\"version\": 1}"), None);
        assert!(text.contains("\"default\": \"0\"") && text.matches("\"default\"").count() == 2, "a default only where the run said: {text}");
        // A file written before the stamp and the defaults: read, its stamp empty.
        let older = Menu::parse("{\"version\": \"0.7.0\", \"tabs\": [{\"name\": \"Gameplay\", \"label\": \"Gameplay\", \"categories\": [{\"rows\": [{\"key\": \"hardcore\", \"label\": \"H\", \"note\": \"\", \"kind\": {\"type\": \"switch\"}}]}]}]}").unwrap();
        assert_eq!((older.layout.as_str(), older.rows().next().map(|r| r.default.as_str())), ("", Some("")));
    }

    #[test]
    fn the_rules_of_a_row() {
        assert_eq!(crate::shown_with("dlss-model").map(|r| (r.parent, r.choices)), Some(("upscaler", &["DLSS"][..])));
        assert_eq!(crate::shown_with("aim-lock").map(|r| (r.parent, r.choices)), Some((crate::DEVICE_ROW, &[crate::CONTROLLER_DEVICE][..])));
        assert_eq!(crate::shown_with("difficulty"), None);
        let lows: Vec<&str> = crate::needs("fps-counter-low").iter().map(|r| r.parent).collect();
        assert_eq!(lows, ["fps-counter", "fps-counter-fps"], "every need, in the table's order");
        assert_eq!(crate::needs("vats-slowdown")[0].choices, ["Classic"]);
        let r = Rule::of(crate::needs("shadow-distance")[0], |w| format!("<{w}>"));
        assert_eq!((r.parent.as_str(), r.choices.len(), r.why.as_str()), ("sun-shadows", 0, "<Needs Sun Shadows.>"));
        assert_eq!(crate::needs("tweak-revive-on-cell-change")[0].parent, "tweak-revive-companions");
        assert_eq!(crate::needs("tweak-no-self-explosion-non-hostiles")[0].parent, "tweak-no-self-explosion-damage");
        assert_eq!(crate::needs("tweak-grabbing-is-theft-min-value")[0].parent, "tweak-grabbing-is-theft");
        // Every rule names placed rows (a Controls row by its table name).
        let placed = |k: &str| crate::SECTIONS.iter().chain(crate::ANDROID_SECTIONS).any(|s| s.keys.contains(&k));
        for (row, parent, _) in crate::SHOWN_WITH {
            assert!(placed(row) && placed(parent), "{row} / {parent}");
        }
        for (row, parent, _) in crate::NEEDS {
            assert!(placed(row) && placed(parent), "{row} / {parent}");
        }
        for (row, parent, _, _) in crate::NEEDS_CHOICE {
            assert!(placed(row) && placed(parent), "{row} / {parent}");
        }
        assert!(placed(crate::DEVICE_ROW));
    }

    #[test]
    fn the_android_reference_matches_the_shared_layout() {
        let reference = include_str!("../../../docs/settings-reference-android.md")
            .split_once("## Android placement by stored key").unwrap().1;
        let expected = crate::MOBILE_SECTIONS.iter().chain(crate::ANDROID_SECTIONS.iter().filter(|section| {
            matches!(section.placement.heading, Some("Controller"))
        }));
        let rows: Vec<_> = reference.lines().filter(|line| line.starts_with('|')).skip(2).collect();
        assert_eq!(rows.len(), expected.clone().count());
        for (row, section) in rows.into_iter().zip(expected) {
            let mut cells = row.split('|').skip(1);
            assert_eq!(cells.next().unwrap().trim(), section.placement.path());
            let keys: Vec<_> = cells.next().unwrap().split('`').skip(1).step_by(2).collect();
            assert_eq!(keys, section.keys, "{}", section.placement.path());
        }
    }

    #[test]
    fn the_nearest_steps_words() {
        let s = [Step { value: 0.0, label: "Off".into() }, Step { value: 0.5, label: "Half".into() }, Step { value: 1.0, label: "Full".into() }];
        assert_eq!(Step::nearest(&s, 0.4), Some("Half"));
        assert_eq!(Step::nearest(&s, 0.9), Some("Full"));
        assert_eq!(Step::nearest(&[], 0.9), None);
        // Typed into the slider: its words, else a number.
        assert_eq!(Step::parse(&s, " half "), Some(0.5));
        assert_eq!(Step::parse(&s, "FULL"), Some(1.0));
        assert_eq!(Step::parse(&s, "0.25"), Some(0.25), "no step shows a number: the part itself");
        assert_eq!((Step::parse(&s, "Most"), Step::parse(&s, "NaN"), Step::parse(&[], "Half")), (None, None, None));
    }

    /// Issue #6632: a number typed into a slider goes by the numbers its steps show, held to
    /// its range and steps.
    #[test]
    fn a_typed_number_takes_the_step_showing_the_nearest() {
        // A field of view in degrees, every 5 from 60 to 120.
        let fov: Vec<Step> = (0..=12).map(|i| Step { value: i as f32 / 12.0, label: format!("{}°", 60 + i * 5) }).collect();
        assert_eq!(Step::parse(&fov, "90"), Some(0.5));
        assert_eq!(Step::parse(&fov, " 91 "), Some(0.5), "onto the nearest step");
        assert_eq!(Step::parse(&fov, "93"), Some(7.0 / 12.0));
        assert_eq!(Step::parse(&fov, "90°"), Some(0.5), "as the page shows it");
        assert_eq!(Step::parse(&fov, "500"), Some(1.0), "past the top: the top");
        assert_eq!(Step::parse(&fov, "-20"), Some(0.0), "past the bottom: the bottom");
        assert_eq!(Step::parse(&fov, "abc"), None);
        assert_eq!(Step::parse(&fov, ""), None);
        // A word step and numbered steps: the word by its name, a number among the numbers.
        let lock = [Step { value: 0.0, label: "Off".into() }, Step { value: 0.5, label: "50%".into() }, Step { value: 1.0, label: "100%".into() }];
        assert_eq!(Step::parse(&lock, "off"), Some(0.0));
        assert_eq!(Step::parse(&lock, "80"), Some(1.0));
        assert_eq!(Step::parse(&lock, "60%"), Some(0.5));
        // Decimal numbers, a comma for the point.
        let scale = [Step { value: 0.0, label: "0.5x".into() }, Step { value: 0.5, label: "1.0x".into() }, Step { value: 1.0, label: "1.5x".into() }];
        assert_eq!(Step::parse(&scale, "1,4"), Some(1.0));
        assert_eq!(Step::parse(&scale, ".6"), Some(0.0));
    }

    #[test]
    fn typed_numbers() {
        assert_eq!(typed_number("75"), Some(75.0));
        assert_eq!(typed_number(" 75 % "), Some(75.0));
        assert_eq!(typed_number("-0.5 m"), Some(-0.5));
        assert_eq!(typed_number("1,5"), Some(1.5));
        assert_eq!(typed_number(".25"), Some(0.25));
        assert_eq!(typed_number("12.5.3"), Some(12.5), "the first number");
        assert_eq!((typed_number("x2"), typed_number("Off"), typed_number(""), typed_number("-")), (None, None, None, None));
        // A leading decimal point needs a digit right after it (peer review on #7793).
        assert_eq!((typed_number(".foo5"), typed_number(",x5"), typed_number("-.a1")), (None, None, None));
        assert_eq!((typed_number("-.5"), typed_number(",5")), (Some(-0.5), Some(0.5)));
        assert_eq!(typed_percent("35%"), Some(0.35));
        assert_eq!(typed_percent("hi"), None);
        assert_eq!(typed_number_in("Level 3"), Some(3.0));
    }

    #[test]
    fn the_tables_stamp() {
        let stamp = crate::layout_stamp();
        assert_eq!(stamp.len(), 16, "{stamp}");
        assert!(stamp.chars().all(|c| c.is_ascii_hexdigit()), "{stamp}");
        assert_eq!(stamp, crate::layout_stamp(), "the same table, the same stamp");
        // A row moved to another category, or renamed: another stamp.
        let (a, b) = (crate::section("Gameplay", Some("Game"), &["difficulty", "hardcore"]), crate::section("Gameplay", Some("V.A.T.S."), &["vats-style"]));
        let moved = (crate::section("Gameplay", Some("Game"), &["difficulty"]), crate::section("Gameplay", Some("V.A.T.S."), &["hardcore", "vats-style"]));
        let renamed = (crate::section("Gameplay", Some("Game"), &["difficulty", "hardcore-mode"]), crate::section("Gameplay", Some("V.A.T.S."), &["vats-style"]));
        let of = |(x, y): (crate::Section, crate::Section)| crate::stamp_of(&[x, y]);
        let base = of((a, b));
        assert_ne!(base, of(moved));
        assert_ne!(base, of(renamed));
        assert_ne!(base, stamp);
    }
}
