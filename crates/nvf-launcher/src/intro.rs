//! The first-launch introduction (#6624): a few short pages on what NVForever adds and where
//! each part is reached, shown once over the launcher's first window and again from the
//! INTRODUCTION entry of the left column.
//!
//! Whether it was seen is the launcher's own key, `[Launcher] IntroSeen` in the home's
//! `NVForever.ini` (written through `launch::write_ini`, so never into the game folder or
//! `Documents\My Games\FalloutNV`). Closing it (Done, Skip, a page's "go there" button,
//! Escape) writes `IntroSeen=1`; "Show this again at the next start" writes `IntroSeen=0`.
//!
//! The words are NVForever's own. The facts come from the docs and the launcher's code:
//! - the two looks: docs/status.md "Enhanced graphics" (`--graphics enhanced` or the
//!   settings page; Vanilla is the default) and docs/design/graphics-enhanced.md;
//! - the settings: the launcher's four tabs (`catalog::LAUNCHER_TABS`, docs/design/launcher.md
//!   "Settings"; a test holds the words to it), the pause menu's Settings (docs/settings-reference.md, the game's Escape in
//!   `engine/nvf-play/src/pause.rs`), the launcher's own keys on the Game folder page (#3483);
//! - mods: the home's `mods` folder, never the game's Data (`fnv_install::EngineHome::mods`);
//!   code mods: the home's `codemods` folder (docs/design/code-mods.md §"where code mods
//!   live") and the game's Code Mods tab (`nvf_settings_layout::TAB_ORDER`);
//! - logs, screenshots and photos: `EngineHome::logs`, `EngineHome::screenshots` (F12) and the
//!   home's `Photos` (docs/design/photo-mode.md "The photo").

use fnv_install::{ini_get, ini_set};

/// The section of the launcher's own keys.
const SECTION: &str = "Launcher";
/// `[Launcher] IntroSeen`: `1` once the introduction was closed; absent or `0` shows it at the
/// next start.
pub const SEEN_KEY: &str = "IntroSeen";

/// Whether the launcher opens with the introduction: until `IntroSeen` is set to anything but
/// `0`.
pub fn show_at_start(ini: &str) -> bool {
    ini_get(ini, SECTION, SEEN_KEY).is_none_or(|v| v.trim() == "0")
}

/// `ini` with the introduction remembered as seen (`again` false) or set to show at the next
/// start again (`again` true). Every other line is kept.
pub fn remember(ini: &str, again: bool) -> String {
    ini_set(ini, SECTION, SEEN_KEY, if again { "0" } else { "1" })
}

/// Where a page's button takes the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goto {
    Settings,
    Mods,
    GameFolder,
    Benchmark,
}

/// A folder of the home a page offers to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Logs,
    Screenshots,
    Photos,
}

/// One page of the introduction.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub title: &'static str,
    /// Paragraphs.
    pub body: Vec<&'static str>,
    /// Buttons to the launcher's pages, with their labels.
    pub goto: Vec<(Goto, &'static str)>,
    /// Buttons that open folders of the home.
    pub folders: Vec<(Folder, &'static str)>,
}

/// The pages, in order. `code_mods_page`: whether the launcher shows its CODE MODS page
/// (`NVF_LAUNCHER_CODEMODS_UI`), which the mods page then names.
pub fn pages(code_mods_page: bool) -> Vec<Page> {
    let code_mods = if code_mods_page {
        "Code mods are small programs that run inside the engine itself. They live in the home's codemods folder; the CODE MODS page lists them, and their options are on the Code Mods tab of Settings."
    } else {
        "Code mods are small programs that run inside the engine itself. They live in the home's codemods folder, and their options are on the Code Mods tab of Settings."
    };
    vec![
        Page {
            title: "Welcome to NVForever",
            body: vec![
                "NVForever plays Fallout: New Vegas from your own copy of the game on a new engine. It only reads the game folder: its settings, load order, saves, mods, logs and photos are kept in a home folder of its own.",
                "These few pages show what NVForever adds and where to find it. Skip whenever you like; INTRODUCTION in the left column opens them again.",
            ],
            goto: vec![],
            folders: vec![],
        },
        Page {
            title: "Two looks: Vanilla and Enhanced",
            body: vec![
                "Vanilla, the default, keeps the original game's picture. Enhanced adds NVForever's own effects on top, such as ambient occlusion, bloom, sharpening and sun shafts.",
                "Turn effects on one at a time on the Graphics tab of Settings, or start the game with --graphics enhanced to take the whole set. The Benchmark page runs either look, so you can compare them on your PC.",
            ],
            goto: vec![(Goto::Settings, "Open Settings"), (Goto::Benchmark, "Open Benchmark")],
            folders: vec![],
        },
        Page {
            title: "Settings, in two places",
            body: vec![
                "SETTINGS here shows the game's own Gameplay, Display, Graphics, Tweaks and Code Mods tabs, so you can change them before you play.",
                "In the game, press Esc and choose Settings for every tab, Audio, Controls and NVF Features among them. Both write the same NVForever.ini.",
                "The launcher's own options (news, closing when the game starts, the program to start) are on the GAME FOLDER page.",
            ],
            goto: vec![(Goto::Settings, "Open Settings"), (Goto::GameFolder, "Open Game folder")],
            folders: vec![],
        },
        Page {
            title: "Mods and code mods",
            body: vec![
                "MODS installs mods into NVForever's own mods folder and sets their order; the game's Data folder is never changed. Plugins, conflicts, profiles and saves each have a tab there.",
                code_mods,
            ],
            goto: vec![(Goto::Mods, "Open Mods")],
            folders: vec![],
        },
        Page {
            title: "Logs, screenshots and photos",
            body: vec![
                "Everything NVForever writes stays in its home folder: run logs and crash reports in logs, F12 screenshots in screenshots, and Photo Mode's pictures (Photo Mode is on the pause menu) in Photos.",
                "The GAME FOLDER page opens these folders too, and its Home folder card can move the home elsewhere.",
            ],
            goto: vec![(Goto::GameFolder, "Open Game folder")],
            folders: vec![(Folder::Logs, "Logs"), (Folder::Screenshots, "Screenshots"), (Folder::Photos, "Photos")],
        },
    ]
}

/// The introduction while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tour {
    /// The page shown, from 0.
    pub page: usize,
    /// The number of pages.
    pub count: usize,
    /// "Show this again at the next start".
    pub again: bool,
}

/// What a click in the introduction asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Back,
    /// Skip, Done or Escape.
    Close,
}

impl Tour {
    pub fn new(count: usize) -> Tour {
        Tour { page: 0, count, again: false }
    }

    pub fn is_last(&self) -> bool {
        self.page + 1 >= self.count
    }

    /// Moves through the pages; `true` when the introduction closes (Close, or Next on the
    /// last page).
    pub fn step(&mut self, step: Step) -> bool {
        match step {
            Step::Next if self.is_last() => true,
            Step::Next => {
                self.page += 1;
                false
            }
            Step::Back => {
                self.page = self.page.saturating_sub(1);
                false
            }
            Step::Close => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_at_the_first_start_and_not_after_it_was_closed() {
        assert!(show_at_start(""), "a new home (no INI yet) shows it");
        assert!(show_at_start("[Game]\nPath=F:\\FNV\n\n[Launcher]\nNews=0\n"), "an INI without the key shows it");
        let seen = remember("[Game]\nPath=F:\\FNV\n", false);
        assert!(!show_at_start(&seen), "once closed it is not shown again");
        assert_eq!(seen, "[Game]\nPath=F:\\FNV\n\n[Launcher]\nIntroSeen=1\n", "only the launcher's key is added");
        assert!(!show_at_start("[Launcher]\nIntroSeen=yes\n"), "any value but 0 counts as seen");
        assert!(show_at_start("[Launcher]\nIntroSeen= 0\n"));
        assert!(show_at_start("[Game]\nIntroSeen=1\n"), "only [Launcher]'s key");
    }

    #[test]
    fn reset_shows_it_again_and_keeps_the_other_lines() {
        let text = "; mine\n[Launcher]\nNews=0\nIntroSeen=1\n\n[Settings]\nhud-colour=Amber\n";
        assert!(!show_at_start(text));
        let again = remember(text, true);
        assert!(show_at_start(&again));
        assert_eq!(again, "; mine\n[Launcher]\nNews=0\nIntroSeen=0\n\n[Settings]\nhud-colour=Amber\n");
        assert_eq!(remember(&again, false), text, "closing it again puts the seen mark back");
    }

    #[test]
    fn the_tour_steps_through_its_pages_and_closes_at_the_end() {
        let mut t = Tour::new(3);
        assert!(!t.step(Step::Back) && t.page == 0, "Back on the first page stays");
        assert!(!t.step(Step::Next) && t.page == 1);
        assert!(!t.step(Step::Next) && t.page == 2 && t.is_last());
        assert!(!t.step(Step::Back) && t.page == 1);
        assert!(!t.step(Step::Next));
        assert!(t.step(Step::Next), "Next on the last page is Done");
        let mut s = Tour::new(3);
        assert!(s.step(Step::Close), "Skip closes from any page");
    }

    #[test]
    fn the_pages_are_short_and_cover_the_issue() {
        for code_mods_page in [false, true] {
            let pages = pages(code_mods_page);
            let all: String = pages.iter().flat_map(|p| p.body.iter().copied().chain([p.title])).collect::<Vec<_>>().join(" ");
            for want in ["Vanilla", "Enhanced", "Settings", "Esc", "MODS", "Code mods", "logs", "Photos", "GAME FOLDER", "INTRODUCTION"] {
                assert!(all.contains(want), "the introduction names {want}");
            }
            assert_eq!(all.contains("CODE MODS page"), code_mods_page, "the CODE MODS page is named only when the launcher shows it");
            let settings = pages.iter().find(|p| p.title.starts_with("Settings")).expect("the settings page");
            for tab in crate::catalog::LAUNCHER_TABS {
                assert!(settings.body[0].contains(tab), "the launcher's Settings tabs are named as catalog::LAUNCHER_TABS has them: {tab}");
            }
            for p in &pages {
                let words: usize = p.body.iter().map(|b| b.split_whitespace().count()).sum();
                assert!(words <= 90, "{:?} is short ({words} words)", p.title);
            }
        }
    }
}
