use super::*;

#[test]
fn deep_link_opens_the_panel_with_the_repository_filled_in_and_fetches_nothing() {
    let uri = std::ffi::OsString::from("nvforever://add-source?github=Community/CodeMods");
    let handoff = cli_source(["--add-source".into(), uri]).unwrap();
    assert_link_confirmation(Browser::from_cli(handoff.clone()));
    let mut running = Browser::default();
    running.receive_cli(handoff.unwrap());
    assert!(!running.can_receive_cli());
    assert_link_confirmation(running);
}

#[test]
fn incoming_link_waits_for_manual_source_entry() {
    let mut browser = Browser {
        panel: Some(Panel {
            input: "draft".into(),
            ..Panel::default()
        }),
        ..Browser::default()
    };
    assert!(!browser.can_receive_cli());
    browser.panel = None;
    assert!(browser.can_receive_cli());
    browser.removal = Some(Removal {
        repo: Repo::try_from("Community/CodeMods".to_owned()).unwrap(),
        mods: Vec::new(),
    });
    assert!(!browser.can_receive_cli());
    browser.removal = None;
    assert!(browser.can_receive_cli());
}

fn assert_link_confirmation(mut browser: Browser) {
    let ctx = egui::Context::default();
    let home = EngineHome::new(
        std::env::temp_dir().join(format!("nvf-codemod-ui-{}", uuid::Uuid::new_v4())),
    );
    let mut painted = Vec::new();
    for n in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 560.0),
            )),
            time: Some(f64::from(n) * 0.1),
            focused: true,
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| browser.page(ui, Some(&home), ""));
        painted.clear();
        for shape in &out.shapes {
            collect_words(&shape.shape, &mut painted);
        }
        out.drop_without_applying_deltas();
    }
    assert!(painted.iter().any(|text| text == "Manage sources"));
    assert!(painted.iter().any(|text| text == "Community/CodeMods"));
    assert!(painted.iter().any(|text| text == "Check"));
    assert!(!painted.iter().any(|text| text == "Add"), "Add waits for Check");
    assert!(browser.refresh.is_none() && browser.panel.as_ref().unwrap().checking.is_none());
    assert!(!home.root.exists());
}

fn collect_words(shape: &egui::Shape, words: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => words.push(text.galley.text().to_owned()),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_words(shape, words)),
        _ => {}
    }
}

/// The page's words after a few frames with `events` in the last one.
fn frames(browser: &mut Browser, home: &EngineHome, ini: &str, events: Vec<egui::Event>) -> Vec<String> {
    let ctx = egui::Context::default();
    let mut painted = Vec::new();
    for n in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0))),
            time: Some(f64::from(n) * 0.1),
            focused: true,
            events: if n == 3 { events.clone() } else { Vec::new() },
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| browser.page(ui, Some(home), ini));
        painted.clear();
        for shape in &out.shapes {
            collect_words(&shape.shape, &mut painted);
        }
        out.drop_without_applying_deltas();
    }
    painted
}

/// A browser on its own temporary home, with the catalog request never made.
fn developer_browser() -> (developer::TempHome, EngineHome, Browser) {
    let (temp, home) = developer::temp_home();
    let browser = Browser {
        ready: true,
        ..Browser::default()
    };
    (temp, home, browser)
}

fn says(words: &[String], text: &str) -> bool {
    words.iter().any(|word| word.replace('\n', " ").contains(text))
}

#[test]
fn ticking_developer_mode_asks_once_and_the_button_opens_it_again() {
    let (_temp, home, mut browser) = developer_browser();
    let words = frames(&mut browser, &home, "", Vec::new());
    assert!(says(&words, "Developer mode") && says(&words, "Developer options…"));
    assert!(!says(&words, "Refresh key"), "no pop-up unasked");

    browser.set_developer_mode(&home, true);
    let words = frames(&mut browser, &home, "", Vec::new());
    for text in [
        "Refresh key",
        "No key set",
        "Clear",
        "Reload when files change",
        "ask for permissions again",
        "apply in a running game",
    ] {
        assert!(says(&words, text), "{text} in {words:?}");
    }
    // Cancel leaves developer mode off, and nothing stored.
    browser.close_developer_options(&home, false);
    assert_eq!(developer::read(&home).unwrap(), developer::Options::default());

    browser.set_developer_mode(&home, true);
    browser.close_developer_options(&home, true);
    let stored = developer::read(&home).unwrap();
    assert!(stored.mode && stored.seen && stored.file_reload);

    // Off and on again: no second pop-up.
    browser.set_developer_mode(&home, false);
    browser.set_developer_mode(&home, true);
    assert!(browser.developer_popup.is_none() && developer::read(&home).unwrap().mode);

    // The button opens it any time; it does not change developer mode.
    browser.set_developer_mode(&home, false);
    browser.open_developer_options(false);
    assert!(says(&frames(&mut browser, &home, "", Vec::new()), "Refresh key"));
    browser.close_developer_options(&home, true);
    assert!(!developer::read(&home).unwrap().mode);
}

#[test]
fn the_popup_takes_a_pressed_key_and_warns_when_a_control_has_it() {
    let (_temp, home, mut browser) = developer_browser();
    browser.open_developer_options(false);
    browser.developer_popup.as_mut().unwrap().listening = true;
    let press = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let words = frames(&mut browser, &home, "", vec![press(egui::Key::F5)]);
    let popup = browser.developer_popup.as_ref().unwrap();
    assert!(!popup.listening);
    assert_eq!(popup.draft.key, "F5");
    assert!(says(&words, "QuickSave") || says(&frames(&mut browser, &home, "", Vec::new()), "QuickSave"));

    browser.developer_popup.as_mut().unwrap().listening = true;
    frames(&mut browser, &home, "", vec![press(egui::Key::Escape)]);
    let popup = browser.developer_popup.as_ref().expect("Escape only stops the waiting");
    assert!(!popup.listening);
    assert_eq!(popup.draft.key, "F5");
}

#[test]
fn the_popup_refuses_f8_and_says_what_it_does() {
    let (_temp, home, mut browser) = developer_browser();
    browser.open_developer_options(false);
    browser.developer_popup.as_mut().unwrap().listening = true;
    let press = egui::Event::Key {
        key: egui::Key::F8,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut words = frames(&mut browser, &home, "", vec![press]);
    words.extend(frames(&mut browser, &home, "", Vec::new()));
    assert_eq!(browser.developer_popup.as_ref().unwrap().draft.key, "");
    assert!(says(&words, "F8 opens the panel"), "{words:?}");
    assert!(says(&words, "restarts all code mods"), "{words:?}");
}

// ---- The storefront (#8187) ----

/// A catalog of made-up mods `mod-000`…, named "Made-up mod 000"…, from `repo`.
fn made_up(repo: &str, count: usize, edit: impl FnOnce(&mut serde_json::Value)) -> (Repo, Result<Catalog, String>) {
    let (repo, bytes) = made_up_bytes(repo, count, edit);
    let catalog = Catalog::parse(&bytes, &repo);
    (repo, Ok(catalog.unwrap()))
}

/// The index `made_up` reads.
fn made_up_bytes(repo: &str, count: usize, edit: impl FnOnce(&mut serde_json::Value)) -> (Repo, Vec<u8>) {
    let repo = Repo::try_from(repo.to_owned()).unwrap();
    let mods: Vec<_> = (0..count)
        .map(|i| {
            serde_json::json!({
                "id": format!("mod-{i:03}"), "name": format!("Made-up mod {i:03}"),
                "version": "2.0.0", "api": "0.1", "component": "mod.wasm",
                "function-prefix": "Test_", "description": "A fixture", "authors": ["Somebody"],
                "license": "MIT", "permissions": ["config"], "tier": "visual",
                "requires": [], "after": [], "plugins": [], "tag": "v2",
                "download_url": repo.asset("v2", &format!("mod-{i:03}.zip")),
                "sha256": "0".repeat(64), "size_bytes": 15, "changelog": "Second release"
            })
        })
        .collect();
    let mut index = serde_json::json!({
        "schema_version": 1, "source_id": "made-up", "name": "Made up", "repo": repo.0,
        "homepage": repo.url(), "generated_at": "2026-02-28T10:29:00Z", "mods": mods
    });
    edit(&mut index);
    (repo, serde_json::to_vec(&index).unwrap())
}

fn installed(home: &EngineHome, id: &str, repo: &str, version: &str) {
    let folder = home.root.join("codemods").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join(".nvforever-source.json"),
        format!(r#"{{"repo":"{repo}","version":"{version}","pinned":false}}"#),
    )
    .unwrap();
    manifest(home, id, version, &[]);
}

/// A window that stays open over frames, as scroll positions and focus need.
struct Window {
    ctx: egui::Context,
    time: f64,
    size: egui::Vec2,
    /// Draw only the selected mod's details, and keep what they ask to do.
    details_only: bool,
    action: Option<Action>,
}

impl Window {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            size: egui::vec2(900.0, 560.0),
            details_only: false,
            action: None,
        }
    }

    /// One frame with `events`: the words drawn inside the window, with their places.
    fn frame(&mut self, browser: &mut Browser, home: &EngineHome, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        self.time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let out = self.ctx.run_ui(input, |ui| {
            if self.details_only {
                // Outside `page`, which would start the install.
                if let Some(action) = browser.details(ui) {
                    self.action = Some(action);
                }
            } else {
                browser.page(ui, Some(home), "");
            }
        });
        let mut words = Vec::new();
        for clipped in &out.shapes {
            placed_words(&clipped.shape, clipped.clip_rect, &mut words);
        }
        out.drop_without_applying_deltas();
        words
    }

    fn settle(&mut self, browser: &mut Browser, home: &EngineHome) -> Vec<(String, egui::Pos2)> {
        for _ in 0..30 {
            self.frame(browser, home, Vec::new());
        }
        self.frame(browser, home, Vec::new())
    }

    fn click(&mut self, browser: &mut Browser, home: &EngineHome, text: &str) {
        let words = self.settle(browser, home);
        let pos = words
            .iter()
            .find(|(word, _)| word == text)
            .unwrap_or_else(|| panic!("no {text:?} in {words:?}"))
            .1;
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(browser, home, vec![egui::Event::PointerMoved(pos)]);
        self.frame(browser, home, vec![button(true)]);
        self.frame(browser, home, vec![button(false)]);
        self.frame(browser, home, vec![egui::Event::PointerGone]);
    }

    fn key(&mut self, browser: &mut Browser, home: &EngineHome, key: egui::Key) {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(browser, home, vec![event(true)]);
        self.frame(browser, home, vec![event(false)]);
        for _ in 0..30 {
            self.frame(browser, home, Vec::new());
        }
    }
}

fn placed_words(shape: &egui::Shape, clip: egui::Rect, words: &mut Vec<(String, egui::Pos2)>) {
    match shape {
        egui::Shape::Text(text) => {
            let center = text.visual_bounding_rect().center();
            if clip.contains(center) {
                words.push((text.galley.text().to_owned(), center));
            }
        }
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| placed_words(s, clip, words)),
        _ => {}
    }
}

fn shows(words: &[(String, egui::Pos2)], text: &str) -> bool {
    words.iter().any(|(word, _)| word == text)
}

fn mod_names(words: &[(String, egui::Pos2)]) -> Vec<String> {
    words
        .iter()
        .filter(|(word, _)| word.starts_with("Made-up mod "))
        .map(|(word, _)| word.clone())
        .collect()
}

#[test]
fn back_keeps_the_scroll_position_the_search_and_the_filters() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 120, |_| {})];
    browser.search = "made-up".into();
    browser.tier_filter = Some(Tier::Gameplay);
    let mut window = Window::new();
    window.settle(&mut browser, &home);
    let over = egui::pos2(450.0, 450.0);
    window.frame(&mut browser, &home, vec![egui::Event::PointerMoved(over)]);
    window.frame(
        &mut browser,
        &home,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -3000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let before = mod_names(&window.settle(&mut browser, &home));
    assert!(!before.is_empty() && !before.contains(&"Made-up mod 000".to_owned()), "{before:?}");

    let open = before.last().unwrap().clone();
    window.click(&mut browser, &home, &open);
    assert!(browser.selected.is_some(), "the card opens the details");
    let details = window.settle(&mut browser, &home);
    assert!(shows(&details, &open) && shows(&details, "Permissions") && shows(&details, "Install"));
    assert_eq!(mod_names(&details).len(), 1, "the details replace the grid");

    window.click(&mut browser, &home, "Back");
    assert!(browser.selected.is_none());
    assert_eq!(mod_names(&window.settle(&mut browser, &home)), before);
    assert_eq!(browser.search, "made-up");
    assert!(browser.tier_filter == Some(Tier::Gameplay));
}

#[test]
fn only_the_rows_in_view_are_drawn_and_tab_and_enter_open_a_card() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 120, |_| {})];
    let mut window = Window::new();
    let names = mod_names(&window.settle(&mut browser, &home));
    assert!((2..=8).contains(&names.len()), "{names:?}");
    // Tab walks on past the rows in view, and Enter opens what it reached.
    for _ in 0..40 {
        window.key(&mut browser, &home, egui::Key::Tab);
    }
    window.key(&mut browser, &home, egui::Key::Enter);
    let id = browser.selected.expect("Enter opens the card in focus").1;
    assert!(id.as_str() > "mod-010", "{id}");
}

#[test]
fn a_card_has_one_status() {
    let (repo, catalog) = made_up("Community/CodeMods", 2, |index| {
        index["mods"][1]["api"] = serde_json::json!("0.99");
    });
    let catalog = catalog.unwrap();
    let (entry, newer) = (&catalog.mods[0], &catalog.mods[1]);
    let receipt = |version: &str, pinned| Receipt {
        repo: repo.clone(),
        version: version.into(),
        pinned,
        sha256: None,
    };
    let status = |entry, receipt: Option<&Receipt>| store::card_status(&repo, entry, receipt);
    assert!(status(entry, None) == store::CardStatus::Nothing);
    assert!(status(entry, Some(&receipt("1.0.0", false))) == store::CardStatus::UpdateAvailable);
    assert!(status(entry, Some(&receipt("2.0.0", false))) == store::CardStatus::Installed("2.0.0".into()));
    assert!(status(entry, Some(&receipt("1.0.0", true))) == store::CardStatus::Installed("1.0.0".into()));
    assert!(status(newer, None) == store::CardStatus::NeedsNewer);
    assert!(status(newer, Some(&receipt("1.0.0", false))) == store::CardStatus::Installed("1.0.0".into()));
    let elsewhere = Receipt {
        repo: Repo::try_from("Other/Source".to_owned()).unwrap(),
        ..receipt("1.0.0", false)
    };
    assert!(status(entry, Some(&elsewhere)) == store::CardStatus::Nothing);
}

#[test]
fn three_cards_across_and_two_in_the_smallest_window() {
    // The page's width in the 900- and 1180-point windows: beside the side bar and margins.
    assert_eq!(store::columns(658.0), 2);
    assert_eq!(store::columns(938.0), 3);
}

#[test]
fn an_entry_this_build_cannot_read_neither_opens_nor_installs() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |index| {
        index["mods"][0]["something-new"] = serde_json::json!(true);
    })];
    let mut window = Window::new();
    window.click(&mut browser, &home, "mod-000");
    window.click(&mut browser, &home, UNREADABLE);
    window.key(&mut browser, &home, egui::Key::Tab);
    assert!(browser.selected.is_none());
    let words = window.settle(&mut browser, &home);
    assert!(!shows(&words, "Install"), "{words:?}");
}

#[test]
fn installed_lists_installed_mods_and_those_no_source_lists() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 3, |_| {})];
    installed(&home, "mod-001", "Community/CodeMods", "1.0.0");
    installed(&home, "gone-mod", "Other/Source", "0.1.0");
    let mut window = Window::new();
    window.size = egui::vec2(1180.0, 760.0);
    let words = window.settle(&mut browser, &home);
    assert_eq!(mod_names(&words).len(), 3);
    assert!(!shows(&words, "gone-mod"), "Browse lists what sources offer");
    assert!(shows(&words, "Update available"));

    window.click(&mut browser, &home, "Installed");
    let words = window.settle(&mut browser, &home);
    assert_eq!(mod_names(&words), ["Made-up mod 001"]);
    assert!(shows(&words, "gone-mod") && shows(&words, "Installed 0.1.0"), "{words:?}");
    assert!(shows(&words, "Third-Party Source (Other/Source)"));

    window.click(&mut browser, &home, "gone-mod");
    let words = window.settle(&mut browser, &home);
    for text in ["Back", "Pin installed version", "Uninstall…", "Installed version 0.1.0"] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
}

#[test]
fn an_empty_grid_says_why() {
    let (_temp, _home, mut browser) = developer_browser();
    let (send, receive) = mpsc::channel();
    browser.refresh = Some(receive);
    assert_eq!(browser.empty_message(), "Checking sources…");
    drop(send);
    browser.refresh = None;
    let repo = Repo::try_from("Community/CodeMods".to_owned()).unwrap();
    browser.catalogs = vec![(repo, Err("GitHub returned HTTP 404".into()))];
    assert_eq!(browser.empty_message(), "No source could be read. Open Manage sources for the reason, then press Refresh.");
    browser.catalogs = vec![made_up("Community/CodeMods", 0, |_| {})];
    assert_eq!(browser.empty_message(), "No code mods are listed yet.");
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |_| {})];
    browser.search = "nothing".into();
    assert_eq!(browser.empty_message(), "No code mods match these filters.");
    browser.tab = Tab::Installed;
    browser.search.clear();
    assert_eq!(browser.empty_message(), "No code mods are installed.");
}

#[test]
fn the_screenshot_aid_opens_a_tab_or_a_mods_details() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 2, |_| {})];
    browser.aid("installed");
    assert!(browser.tab == Tab::Installed);
    browser.aid("details:mod-001");
    Window::new().settle(&mut browser, &home);
    assert_eq!(browser.selected.map(|(_, id)| id).as_deref(), Some("mod-001"));
}

/// An installed mod with no readable entry says why, not always that no source lists it.
#[test]
fn an_installed_mod_without_an_entry_says_why() {
    let (_temp, home, mut browser) = developer_browser();
    installed(&home, "mod-000", "Community/CodeMods", "1.0.0");
    browser.tab = Tab::Installed;
    let mut window = Window::new();

    let (send, receive) = mpsc::channel();
    browser.refresh = Some(receive);
    assert!(shows(&window.settle(&mut browser, &home), "Its source is still being read."));
    drop(send);

    let repo = Repo::try_from("Community/CodeMods".to_owned()).unwrap();
    browser.catalogs = vec![(repo, Err("GitHub returned HTTP 404".into()))];
    assert!(shows(&window.settle(&mut browser, &home), "Its source could not be read."));

    browser.catalogs = vec![made_up("Community/CodeMods", 1, |index| {
        index["mods"][0]["something-new"] = serde_json::json!(true);
    })];
    assert!(shows(&window.settle(&mut browser, &home), UNREADABLE));

    browser.catalogs = vec![made_up("Community/CodeMods", 0, |_| {})];
    assert!(shows(&window.settle(&mut browser, &home), "Its source no longer lists this mod."));
}

#[test]
fn tab_gets_past_rows_of_cards_that_cannot_be_read() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![
        made_up("Community/CodeMods", 20, |index| {
            for entry in index["mods"].as_array_mut().unwrap() {
                entry["something-new"] = serde_json::json!(true);
            }
        }),
        made_up("Other/Source", 1, |_| {}),
    ];
    // The unreadable ones first.
    browser.sort = SortBy::Source;
    let mut window = Window::new();
    window.settle(&mut browser, &home);
    let after = egui::Id::unique(("codemod-card", "Other/Source", "mod-000"));
    let reached = (0..60).any(|_| {
        window.key(&mut browser, &home, egui::Key::Tab);
        window.ctx.memory(|m| m.focused()) == Some(after)
    });
    assert!(reached, "Tab reaches the card after the unreadable rows");
    window.key(&mut browser, &home, egui::Key::Enter);
    let (repo, id) = browser.selected.expect("Enter opens it");
    assert_eq!((repo.0.as_str(), id.as_str()), ("Other/Source", "mod-000"));
}

#[test]
fn back_focuses_the_card_that_was_opened() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 120, |_| {})];
    let mut window = Window::new();
    let first = mod_names(&window.settle(&mut browser, &home));
    // In view: opened by a click, left by Back.
    let open = first[1].clone();
    window.click(&mut browser, &home, &open);
    window.click(&mut browser, &home, "Back");
    assert_eq!(mod_names(&window.settle(&mut browser, &home)), first);
    window.key(&mut browser, &home, egui::Key::Enter);
    assert_eq!(browser.selected.as_ref().map(|(_, id)| id.as_str()), Some("mod-001"));

    // Far below the rows in view: it has to be drawn to take the focus, without scrolling to it.
    let repo = browser.selected.take().unwrap().0;
    browser.selected = Some((repo, "mod-100".into()));
    window.click(&mut browser, &home, "Back");
    assert_eq!(mod_names(&window.settle(&mut browser, &home)), first);
    window.key(&mut browser, &home, egui::Key::Enter);
    assert_eq!(browser.selected.map(|(_, id)| id).as_deref(), Some("mod-100"));
}

#[test]
fn installed_lists_a_hand_copied_mod_with_where_it_came_from() {
    let (_temp, home, mut browser) = developer_browser();
    std::fs::create_dir_all(home.root.join("codemods").join("by-hand")).unwrap();
    manifest(&home, "by-hand", "1.0.0", &[]);
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |_| {})];
    browser.tab = Tab::Installed;
    let words = Window::new().settle(&mut browser, &home);
    for text in ["by-hand", "Copied in by hand", "Off", "Turn on"] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }

    browser.search = "nothing".into();
    assert_eq!(browser.empty_message(), "No code mods match these filters.");
    browser.search.clear();
    browser.tier_filter = Some(Tier::Visual);
    assert_eq!(browser.empty_message(), "No code mods match these filters.");
}

#[test]
fn details_without_an_entry_say_why() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |_| {})];
    let repo = Repo::try_from("Community/CodeMods".to_owned()).unwrap();
    browser.selected = Some((repo.clone(), "removed-mod".into()));
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Its source no longer lists this mod."), "{words:?}");

    let (_send, receive) = mpsc::channel();
    browser.refresh = Some(receive);
    browser.catalogs.clear();
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Its source is still being read."), "{words:?}");
}

#[test]
fn rollback_offers_only_older_versions_and_installs_the_chosen_one_pinned() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |index| {
        let old: Vec<_> = ["1.8.0", "1.0.0"]
            .iter()
            .map(|version| {
                let mut old = index["mods"][0].clone();
                old.as_object_mut().unwrap().remove("id");
                old["version"] = serde_json::json!(version);
                old["tag"] = serde_json::json!(format!("v{version}"));
                old["download_url"] = serde_json::json!(format!(
                    "https://github.com/Community/CodeMods/releases/download/v{version}/mod-000.zip"
                ));
                old
            })
            .collect();
        index["mods"][0]["previous_versions"] = serde_json::json!(old);
    })];
    installed(&home, "mod-000", "Community/CodeMods", "1.5.0");
    let mut window = Window::new();
    window.size = egui::vec2(900.0, 1400.0);
    window.settle(&mut browser, &home);
    let repo = browser.catalogs[0].0.clone();
    browser.selected = Some((repo, "mod-000".into()));
    window.details_only = true;

    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Update") && !shows(&words, "Rollback and pin"), "{words:?}");
    window.click(&mut browser, &home, "Choose an earlier version…");
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "1.0.0") && !shows(&words, "1.8.0"), "{words:?}");

    window.click(&mut browser, &home, "1.0.0");
    window.click(&mut browser, &home, "Rollback and pin");
    match window.action.take() {
        Some(Action::Install { release, pin, .. }) => {
            assert_eq!((release.info.version.as_str(), pin), ("1.0.0", true));
        }
        _ => panic!("no install asked for"),
    }
}

#[test]
fn details_say_when_the_mod_is_installed_from_another_source() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |_| {})];
    installed(&home, "mod-000", "Other/Source", "1.0.0");
    browser.selected = Some((browser.catalogs[0].0.clone(), "mod-000".into()));
    let words = Window::new().settle(&mut browser, &home);
    assert!(
        shows(&words, "This ID is already installed from another source or outside the browser."),
        "{words:?}"
    );
}

#[test]
fn hovering_a_card_with_a_cut_badge_shows_the_whole_repo() {
    let (_temp, home, mut browser) = developer_browser();
    let long = format!("{}/{}", "a-very-long-owner".repeat(2), "and-its-repository".repeat(5));
    browser.catalogs = vec![made_up(&long, 1, |_| {})];
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(!shows(&words, &long));
    let card = words.iter().find(|(w, _)| w == "Made-up mod 000").unwrap().1;
    window.frame(&mut browser, &home, vec![egui::Event::PointerMoved(card)]);
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, &long), "{words:?}");
}

// ---- Finding and judging mods (#8187, part 2) ----

/// The listed items' `source id`, in the order shown.
fn listed(browser: &Browser) -> Vec<String> {
    browser
        .shown()
        .0
        .iter()
        .map(|item| {
            let (repo, id) = item.key();
            format!("{} {id}", repo.0)
        })
        .collect()
}

fn three_sources() -> Vec<(Repo, Result<Catalog, String>)> {
    ["Zed/Mods", OFFICIAL, "Abe/Mods"]
        .iter()
        .map(|repo| made_up(repo, 2, |_| {}))
        .collect()
}

#[test]
fn official_mods_come_first_in_every_order() {
    let (_temp, _home, mut browser) = developer_browser();
    browser.catalogs = vec![
        made_up("Zed/Mods", 1, |i| {
            i["mods"][0]["name"] = serde_json::json!("alpha")
        }),
        made_up(OFFICIAL, 1, |i| {
            i["mods"][0]["id"] = serde_json::json!("zulu")
        }),
        made_up("Abe/Mods", 1, |i| {
            i["mods"][0]["id"] = serde_json::json!("other");
            i["mods"][0]["name"] = serde_json::json!("Beta");
        }),
    ];
    let official = format!("{OFFICIAL} zulu");
    // By name, without regard to case.
    assert_eq!(
        listed(&browser),
        [official.as_str(), "Zed/Mods mod-000", "Abe/Mods other"]
    );
    browser.sort = SortBy::Source;
    assert_eq!(
        listed(&browser),
        [official.as_str(), "Abe/Mods other", "Zed/Mods mod-000"]
    );
}

#[test]
fn third_party_copies_of_an_official_id_are_hidden_unless_installed() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = three_sources();
    let (items, hidden) = browser.shown();
    assert_eq!((items.len(), hidden), (2, 4));
    drop(items);
    browser.show_copies = true;
    assert_eq!(browser.shown().0.len(), 6);
    assert_eq!(browser.shown().1, 0);
    browser.show_copies = false;

    // The very one that is installed stays; the other source's copy does not.
    installed(&home, "mod-001", "Zed/Mods", "2.0.0");
    browser.local = Some(Local::read(&home, Default::default(), None).unwrap());
    let (items, hidden) = browser.shown();
    assert_eq!((items.len(), hidden), (3, 3));
    drop(items);
    assert!(listed(&browser).contains(&"Zed/Mods mod-001".to_owned()));

    // Hidden ones are counted after the other filters.
    browser.search = "mod 000".into();
    assert_eq!(browser.shown().1, 2);
}

#[test]
fn the_page_says_how_many_copies_are_hidden() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = three_sources();
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(
        shows(&words, "4 third-party copies are hidden."),
        "{words:?}"
    );
    window.click(&mut browser, &home, "Show third-party copies");
    assert!(browser.show_copies);
    let words = window.settle(&mut browser, &home);
    assert!(
        shows(&words, "Show third-party copies"),
        "the box stays, to hide them again"
    );
    assert!(
        !words.iter().any(|(w, _)| w.contains("hidden")),
        "{words:?}"
    );

    browser.catalogs = vec![made_up(OFFICIAL, 2, |_| {})];
    let words = window.settle(&mut browser, &home);
    assert!(
        !shows(&words, "Show third-party copies"),
        "nothing to show: {words:?}"
    );
}

#[test]
fn search_matches_authors_and_clear_filters_empties_every_filter() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 2, |i| {
        i["mods"][1]["authors"] = serde_json::json!(["Vera Keene"]);
    })];
    browser.search = "vera".into();
    assert_eq!(listed(&browser), ["Community/CodeMods mod-001"]);

    let mut window = Window::new();
    browser.source_filter = Some(browser.catalogs[0].0.clone());
    browser.tier_filter = Some(Tier::Gameplay);
    browser.permission_filter = Some("save");
    browser.state_filter = StatusFilter::Installed;
    let words = window.settle(&mut browser, &home);
    assert!(
        shows(&words, "No code mods match these filters."),
        "{words:?}"
    );
    window.click(&mut browser, &home, "Clear filters");
    assert!(browser.search.is_empty() && browser.source_filter.is_none());
    assert!(browser.tier_filter.is_none() && browser.permission_filter.is_none());
    assert!(browser.state_filter == StatusFilter::All);
    let words = window.settle(&mut browser, &home);
    assert!(!shows(&words, "Clear filters"), "{words:?}");
    assert_eq!(mod_names(&words).len(), 2);
}

#[test]
fn more_filters_counts_each_permission_and_finds_the_mods_that_have_it() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 3, |i| {
        i["mods"][1]["permissions"] = serde_json::json!(["config", "save"]);
    })];
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(
        shows(&words, "More filters") && !shows(&words, "All permissions"),
        "{words:?}"
    );
    window.click(&mut browser, &home, "More filters");
    let words = window.settle(&mut browser, &home);
    for text in [
        "All tiers",
        "All permissions",
        "Has settings (3)",
        "Keeps data in your saves (1)",
    ] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
    // The first card row stays in the window behind it.
    assert!(!mod_names(&words).is_empty(), "{words:?}");
    window.click(&mut browser, &home, "Keeps data in your saves (1)");
    assert_eq!(browser.permission_filter, Some("save"));
    assert_eq!(listed(&browser), ["Community/CodeMods mod-001"]);
}

#[test]
fn the_toolbar_does_not_wrap_inside_a_phrase() {
    let (_temp, home, mut browser) = developer_browser();
    let (_send, receive) = mpsc::channel();
    browser.refresh = Some(receive);
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    let toolbar = words.iter().find(|(w, _)| w == "Manage sources…").unwrap().1.y;
    let checking = words
        .iter()
        .find(|(w, _)| w == "Checking…")
        .expect("status")
        .1
        .y;
    assert!((checking - toolbar).abs() < 4.0, "{words:?}");
    // The card row is where it was.
    assert!(
        words.iter().any(|(w, _)| w == "Checking sources…"),
        "{words:?}"
    );
}

#[test]
fn the_tier_comes_from_the_permissions_not_the_index() {
    let tier = |permissions: &[&str], index: &str| {
        let (_, catalog) = made_up("Community/CodeMods", 1, |i| {
            i["mods"][0]["permissions"] = serde_json::json!(permissions);
            i["mods"][0]["tier"] = serde_json::json!(index);
        });
        catalog.unwrap().mods[0].current.tier_shown()
    };
    assert!(tier(&[], "visual") == Tier::Gameplay);
    assert!(tier(&["config"], "visual") == Tier::Gameplay);
    assert!(tier(&["ui"], "visual") == Tier::Gameplay);
    assert!(
        tier(
            &["visual.bones", "visual.nif-data", "visual.world"],
            "gameplay"
        ) == Tier::Visual
    );
    assert!(tier(&["visual.bones", "ui", "config"], "gameplay") == Tier::Visual);
    assert!(tier(&["visual.bones", "events"], "visual") == Tier::Gameplay);
    assert!(tier(&["visual.bones", "something.new"], "visual") == Tier::Gameplay);

    let (_temp, _home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 2, |i| {
        i["mods"][0]["permissions"] = serde_json::json!(["visual.bones"]);
        i["mods"][1]["permissions"] = serde_json::json!(["game.write"]);
    })];
    browser.tier_filter = Some(Tier::Gameplay);
    assert_eq!(listed(&browser), ["Community/CodeMods mod-001"]);
}

#[test]
fn every_permission_has_a_kind() {
    let kinds: Vec<_> = PERMISSION_KINDS.iter().map(|k| k.0).collect();
    for (token, _) in PERMISSIONS {
        assert_eq!(kinds.iter().filter(|k| *k == token).count(), 1, "{token}");
    }
    assert_eq!(kinds.len(), PERMISSIONS.len());
}

/// The details alone, in a window tall enough for all of them.
fn details_of(
    browser: &mut Browser,
    home: &EngineHome,
    window: &mut Window,
) -> Vec<(String, egui::Pos2)> {
    window.size = egui::vec2(900.0, 1600.0);
    window.settle(browser, home);
    browser.selected = Some((browser.catalogs[0].0.clone(), "mod-000".into()));
    window.details_only = true;
    window.settle(browser, home)
}

fn at(words: &[(String, egui::Pos2)], text: &str) -> f32 {
    words
        .iter()
        .find(|(w, _)| w == text)
        .unwrap_or_else(|| panic!("no {text:?} in {words:?}"))
        .1
        .y
}

#[test]
fn details_group_the_mods_own_permissions_and_mark_the_strong_ones() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |i| {
        i["mods"][0]["permissions"] = serde_json::json!([
            "net.sync",
            "save",
            "ui",
            "vfx.draw",
            "game.read",
            "game.write"
        ]);
    })];
    let words = details_of(&mut browser, &home, &mut Window::new());
    let order = [
        "The game",
        "Reads the game world",
        "Changes the game world (changes your game or saves)",
        "Looks and sound",
        "Draws lights and effects",
        "Menus and controls",
        "Changes menus and the HUD",
        "Saves and settings",
        "Keeps data in your saves (changes your game or saves)",
        "Other mods and co-op",
        "Syncs code-mod messages and state in co-op",
    ];
    let places: Vec<_> = order.iter().map(|text| at(&words, text)).collect();
    assert!(places.windows(2).all(|p| p[0] < p[1]), "{places:?}");
    assert!(
        !shows(&words, "Has settings") && !shows(&words, "New in this version"),
        "{words:?}"
    );
}

#[test]
fn an_update_shows_the_permissions_it_adds_first() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |i| {
        i["mods"][0]["permissions"] = serde_json::json!(["config", "save"]);
    })];
    installed(&home, "mod-000", "Community/CodeMods", "1.0.0");
    manifest(&home, "mod-000", "1.0.0", &["config"]);
    let words = details_of(&mut browser, &home, &mut Window::new());
    let save = "Keeps data in your saves (changes your game or saves)";
    assert!(at(&words, "New in this version") < at(&words, save));
    assert!(at(&words, save) < at(&words, "Has settings"), "{words:?}");
    assert_eq!(words.iter().filter(|(w, _)| w == save).count(), 1);
}

/// The installed package's manifest, as far as the page reads it.
fn manifest(home: &EngineHome, id: &str, version: &str, permissions: &[&str]) {
    std::fs::write(
        home.root.join("codemods").join(id).join("codemod.toml"),
        format!("id = \"{id}\"\nversion = \"{version}\"\napi = \"0.1\"\npermissions = {permissions:?}\n"),
    )
    .unwrap();
}

#[test]
fn a_hotfix_is_newer_by_the_last_number_only() {
    for (installed_version, listed_version, hotfix) in [
        ("0.1.9", "0.1.10", true),
        ("0.1.0", "0.2.0", false),
        ("1.9.9", "2.0.0", false),
        ("1.0.0-rc.1", "1.0.0", false),
        ("1.0.0", "1.0.1-rc.1", true),
    ] {
        let (_temp, home, mut browser) = developer_browser();
        browser.catalogs = vec![made_up("Community/CodeMods", 1, |i| {
            i["mods"][0]["version"] = serde_json::json!(listed_version);
        })];
        installed(&home, "mod-000", "Community/CodeMods", installed_version);
        let mut window = Window::new();
        let words = window.settle(&mut browser, &home);
        let (status, button) = if hotfix {
            ("Hotfix available", "Hotfix")
        } else {
            ("Update available", "Update")
        };
        assert!(
            shows(&words, status),
            "{installed_version} to {listed_version}: {words:?}"
        );
        browser.state_filter = StatusFilter::UpdateAvailable;
        assert_eq!(listed(&browser).len(), 1);
        let words = details_of(&mut browser, &home, &mut window);
        assert!(shows(&words, button), "{words:?}");
    }
}

#[test]
fn changed_files_under_the_installed_version_offer_neither_install_nor_update() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |i| {
        let mut old = i["mods"][0].clone();
        old.as_object_mut().unwrap().remove("id");
        old["version"] = serde_json::json!("1.0.0");
        old["tag"] = serde_json::json!("v1");
        old["download_url"] = serde_json::json!(
            "https://github.com/Community/CodeMods/releases/download/v1/mod-000.zip"
        );
        i["mods"][0]["previous_versions"] = serde_json::json!([old]);
    })];
    installed(&home, "mod-000", "Community/CodeMods", "2.0.0");
    let mut window = Window::new();
    // No hash recorded, as before this check: nothing to compare.
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Installed 2.0.0"), "{words:?}");

    let hash = home.root.join("codemods/mod-000/.nvforever-source.sha256");
    std::fs::write(&hash, "0".repeat(64)).unwrap();
    browser.local = None;
    assert!(
        shows(&window.settle(&mut browser, &home), "Installed 2.0.0"),
        "the same files"
    );

    std::fs::write(&hash, "1".repeat(64)).unwrap();
    browser.local = None;
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Changed without a new version"), "{words:?}");
    let words = details_of(&mut browser, &home, &mut window);
    assert!(
        shows(&words, "Changed without a new version") && shows(&words, "Uninstall…"),
        "{words:?}"
    );
    for text in ["Install", "Update", "Hotfix", "Choose an earlier version…"] {
        assert!(!shows(&words, text), "{text} in {words:?}");
    }

    // A higher number is offered as usual.
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |i| {
        i["mods"][0]["version"] = serde_json::json!("2.0.1");
    })];
    let words = window.settle(&mut browser, &home);
    assert!(
        shows(&words, "Hotfix") && !shows(&words, "Changed without a new version"),
        "{words:?}"
    );
}

#[test]
fn the_filter_row_stays_one_row_with_everything_set() {
    let long = format!("{}/{}", "a-very-long-owner".repeat(2), "and-its-repository".repeat(5));
    for source in [OFFICIAL, long.as_str()] {
        let (_temp, home, mut browser) = developer_browser();
        browser.catalogs = vec![made_up(OFFICIAL, 3, |_| {}), made_up(&long, 4, |_| {})];
        browser.sources = browser.catalogs.iter().map(|(r, _)| r.clone()).collect();
        // The third party's fourth mod is no copy; its others add the hidden-copies line.
        installed(&home, "mod-000", OFFICIAL, "1.0.0");
        installed(&home, "mod-003", &long, "1.0.0");
        browser.source_filter = Some(Repo::try_from(source.to_owned()).unwrap());
        browser.state_filter = StatusFilter::UpdateAvailable;
        browser.sort = SortBy::Source;
        browser.tier_filter = Some(Tier::Gameplay);
        browser.permission_filter = Some("config");

        // The page's part of the 900x560 window: beside the sidebar, between the bars.
        let mut window = Window::new();
        window.size = egui::vec2(658.0, 416.0);
        let words = window.settle(&mut browser, &home);
        let row = at(&words, "More filters (2)");
        for text in [source, "By source", "Clear filters"] {
            assert!((at(&words, text) - row).abs() < 2.0, "{text}: {words:?}");
        }
        assert_eq!(mod_names(&words).len(), 1, "{words:?}");
        // The card's status, its lowest line, is inside the window.
        assert_eq!(
            words.iter().filter(|(w, _)| w == "Update available").count(),
            2,
            "{words:?}"
        );
    }
}

#[test]
fn permission_counts_are_of_the_tab_shown_and_empty_ones_are_left_out() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 3, |i| {
        i["mods"][1]["permissions"] = serde_json::json!(["config", "save"]);
    })];
    installed(&home, "mod-000", "Community/CodeMods", "2.0.0");
    browser.tab = Tab::Installed;
    let mut window = Window::new();
    window.click(&mut browser, &home, "More filters");
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Has settings (1)"), "{words:?}");
    assert!(
        !words.iter().any(|(w, _)| w.starts_with("Keeps data in your saves")),
        "{words:?}"
    );

    // The selected one is listed even when no mod on the tab has it.
    browser.permission_filter = Some("save");
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Keeps data in your saves (0)"), "{words:?}");
}

#[test]
fn more_filters_is_as_tall_as_the_window_allows() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 3, |i| {
        i["mods"][0]["permissions"] =
            serde_json::json!(["config", "game.read", "game.write", "events", "save", "ui"]);
    })];
    let mut window = Window::new();
    window.click(&mut browser, &home, "More filters");
    let words = window.settle(&mut browser, &home);
    let listed = words.iter().filter(|(w, _)| w.ends_with(')')).count();
    assert!(listed >= 4, "{words:?}");
}

#[test]
fn changed_files_under_an_earlier_version_are_said_and_a_higher_one_is_still_offered() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |i| {
        let mut old = i["mods"][0].clone();
        old.as_object_mut().unwrap().remove("id");
        old["version"] = serde_json::json!("1.0.0");
        old["tag"] = serde_json::json!("v1");
        old["download_url"] = serde_json::json!(
            "https://github.com/Community/CodeMods/releases/download/v1/mod-000.zip"
        );
        i["mods"][0]["previous_versions"] = serde_json::json!([old]);
    })];
    installed(&home, "mod-000", "Community/CodeMods", "1.0.0");
    let folder = home.root.join("codemods/mod-000");
    std::fs::write(folder.join(".nvforever-source.sha256"), "1".repeat(64)).unwrap();

    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Update available"), "{words:?}");
    let words = details_of(&mut browser, &home, &mut window);
    assert!(
        shows(&words, "Changed without a new version") && shows(&words, "Update"),
        "{words:?}"
    );

    // Pinned, nothing is offered: the card says the files changed.
    std::fs::write(
        folder.join(".nvforever-source.json"),
        r#"{"repo":"Community/CodeMods","version":"1.0.0","pinned":true}"#,
    )
    .unwrap();
    browser.local = None;
    browser.selected = None;
    window.details_only = false;
    window.size = egui::vec2(900.0, 560.0);
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Changed without a new version"), "{words:?}");
}

// ---- Turning installed mods on and off (#8187) ----

fn hand_mod(home: &EngineHome, id: &str, permissions: &[&str], extra: &str) {
    let folder = home.root.join("codemods").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("codemod.toml"),
        format!("id = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.1\"\npermissions = {permissions:?}\n{extra}\n"),
    )
    .unwrap();
}

/// `top-mod`, which needs `dep-mod`, on the Installed tab.
fn switch_browser() -> (developer::TempHome, EngineHome, Browser, Window) {
    let (temp, home, mut browser) = developer_browser();
    hand_mod(&home, "dep-mod", &[], "");
    hand_mod(&home, "top-mod", &["save"], "[load]\nrequires = [{id = \"dep-mod\", version = \"^1\"}]");
    browser.tab = Tab::Installed;
    let mut window = Window::new();
    window.size = egui::vec2(1180.0, 760.0);
    (temp, home, browser, window)
}

fn switches(home: &EngineHome) -> String {
    std::fs::read_to_string(home.root.join("codemods.ini")).unwrap_or_default()
}

/// Press `top-mod`'s button (the second card's).
fn press_on(window: &mut Window, browser: &mut Browser, home: &EngineHome) {
    browser.asked = Some(("top-mod".into(), true));
    window.settle(browser, home);
}

#[test]
fn turning_on_asks_once_and_turns_on_what_is_needed() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    let words = window.settle(&mut browser, &home);
    assert_eq!(words.iter().filter(|(w, _)| w == "Turn on").count(), 2, "{words:?}");
    press_on(&mut window, &mut browser, &home);
    let words = window.settle(&mut browser, &home);
    for text in [
        "Turn on top-mod",
        "It needs these code mods, which are off:",
        "• dep-mod",
        "top-mod may:",
        "Keeps data in your saves (changes your game or saves)",
        "Turn on all",
        "Cancel",
    ] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
    assert_eq!(switches(&home), "");
    window.click(&mut browser, &home, "Cancel");
    assert!(browser.prompt.is_none() && switches(&home).is_empty());

    press_on(&mut window, &mut browser, &home);
    window.click(&mut browser, &home, "Turn on all");
    let written = switches(&home);
    assert!(written.contains("top-mod=1") && written.contains("dep-mod=1"), "{written}");
    let words = window.settle(&mut browser, &home);
    assert_eq!(words.iter().filter(|(w, _)| w == "Turn off").count(), 2, "{words:?}");

    // Turning off the needed one names who needs it.
    browser.asked = Some(("dep-mod".into(), false));
    let words = window.settle(&mut browser, &home);
    for text in ["Turn off dep-mod", "• top-mod", "Turn off all", "Cancel"] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
    window.click(&mut browser, &home, "Turn off all");
    let written = switches(&home);
    assert!(written.contains("top-mod=0") && written.contains("dep-mod=0"), "{written}");
}

#[test]
fn a_missing_need_blocks_and_opens_the_card_a_source_lists() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |_| {})];
    hand_mod(&home, "top-mod", &[], "[load]\nrequires = [{id = \"mod-000\", version = \"^1\"}]");
    press_on(&mut window, &mut browser, &home);
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Can't turn on top-mod"), "{words:?}");
    assert!(shows(&words, "top-mod needs mod-000 (any 1.x release), which is not installed."));
    window.click(&mut browser, &home, "Open its card");
    assert!(browser.tab == Tab::Browse);
    assert_eq!(browser.selected.as_ref().map(|(_, id)| id.as_str()), Some("mod-000"));
}

/// The refusal puts the needed mod's version rule in words, and shows it as written only when it
/// has no plain form (#8692).
#[test]
fn a_refusal_says_which_version_is_needed_in_words() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    for (rule, installed, text) in [
        ("^0.2", None, "top-mod needs dep-mod (any 0.2 release), which is not installed."),
        ("*", None, "top-mod needs dep-mod, which is not installed."),
        ("<0.3", None, "top-mod needs dep-mod (<0.3), which is not installed."),
        ("^0.2", Some("0.3.0"), "top-mod needs dep-mod (any 0.2 release); version 0.3.0 is installed."),
        (">=1.0", Some("0.9.0"), "top-mod needs dep-mod (1.0 or later); version 0.9.0 is installed."),
        ("<0.3", Some("0.3.0"), "top-mod needs dep-mod (<0.3); version 0.3.0 is installed."),
        ("*", Some("1.0.0-beta.1"), "top-mod needs dep-mod (any full release); version 1.0.0-beta.1 is installed."),
    ] {
        let dep = home.root.join("codemods/dep-mod");
        let _ = std::fs::remove_dir_all(&dep);
        if let Some(version) = installed {
            hand_mod(&home, "dep-mod", &[], "");
            let manifest = dep.join("codemod.toml");
            let written = std::fs::read_to_string(&manifest).unwrap();
            std::fs::write(&manifest, written.replace("\"1.0.0\"", &format!("{version:?}"))).unwrap();
        }
        hand_mod(&home, "top-mod", &[], &format!("[load]\nrequires = [{{id = \"dep-mod\", version = \"{rule}\"}}]"));
        browser.local = None;
        browser.prompt = None;
        window.settle(&mut browser, &home);
        press_on(&mut window, &mut browser, &home);
        let words = window.settle(&mut browser, &home);
        assert!(shows(&words, text), "{text} in {words:?}");
    }
}

#[test]
fn a_game_started_before_turn_on_all_changes_nothing() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    press_on(&mut window, &mut browser, &home);
    browser.set_running(true);
    window.click(&mut browser, &home, "Turn on all");
    assert_eq!(switches(&home), "");
    // The write itself checks again.
    let plan = browser.local.as_ref().unwrap().plan_on("top-mod").unwrap();
    browser.turn_on(&home, "", &plan);
    assert_eq!(switches(&home), "");
    assert!(browser.note.as_ref().is_some_and(|(n, error)| *error && n == toggle::RUNNING));
}

#[test]
fn a_running_game_greys_every_change_unless_developer_mode_is_on() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    browser.set_running(true);
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, toggle::RUNNING), "{words:?}");
    assert!(!browser.can_change());
    window.click(&mut browser, &home, "Turn on");
    assert!(browser.prompt.is_none() && switches(&home).is_empty());

    // Ticking the box now changes nothing for the game that runs.
    developer::write(&home, &developer::Options { mode: true, seen: true, ..Default::default() }).unwrap();
    browser.open();
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, toggle::RUNNING_WITHOUT), "{words:?}");
    assert!(!browser.can_change());

    // A game started with Developer mode, whatever the box says later.
    browser.set_started_developer(true);
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, toggle::RUNNING_DEVELOPER), "{words:?}");
    assert!(browser.can_change());

    // The next game starts without it unless said.
    browser.set_running(false);
    browser.set_running(true);
    assert!(!browser.can_change());
}

#[test]
fn uninstalling_a_needed_mod_turns_off_those_that_need_it() {
    let (_temp, home, mut browser, _window) = switch_browser();
    installed(&home, "dep-mod", "Community/CodeMods", "1.0.0");
    std::fs::write(
        home.root.join("codemods.ini"),
        "[CodeMods]\ndep-mod=1\ntop-mod=1\n[CodeModPermissions]\ndep-mod=\ntop-mod=save\n",
    )
    .unwrap();
    let receipt = Local::read(&home, BTreeSet::new(), None).unwrap().installed["dep-mod"].clone().unwrap();
    let uninstall = || Action::Uninstall("dep-mod".into(), receipt.clone(), vec!["top-mod".into()]);

    // Refused while the game runs, both when asked for and on the worker.
    browser.set_running(true);
    browser.run(home.clone(), egui::Context::default(), "", uninstall());
    assert!(browser.operation.is_none() && switches(&home).contains("top-mod=1"));
    let refused = apply(&home, "", uninstall(), &|| Err("running".into()));
    assert!(refused.is_err() && home.root.join("codemods/dep-mod").exists());

    apply(&home, "", uninstall(), &|| Ok(())).unwrap();
    assert!(!home.root.join("codemods/dep-mod").exists());
    assert!(switches(&home).contains("top-mod=0"), "{}", switches(&home));
}

#[test]
fn a_refused_install_leaves_the_copy_that_is_on_alone() {
    let (_temp, home, browser, _window) = switch_browser();
    let written = "[CodeMods]\ndep-mod=1\ntop-mod=1\n[CodeModPermissions]\ndep-mod=\ntop-mod=save\n";
    std::fs::write(home.root.join("codemods.ini"), written).unwrap();
    // An API this build lacks, so the install is refused before anything is downloaded.
    let catalog = made_up("Community/CodeMods", 1, |i| {
        i["mods"][0]["id"] = "dep-mod".into();
        i["mods"][0]["api"] = "9.9".into();
    });
    let (repo, catalog) = (catalog.0, catalog.1.unwrap());
    let action = Action::Install {
        repo,
        id: "dep-mod".into(),
        release: Box::new(catalog.mods[0].current.clone()),
        installed: None,
        pin: false,
    };
    drop(browser);
    let result = apply(&home, "", action, &|| Ok(()));
    assert!(result.is_err());
    assert_eq!(switches(&home), written);
}

#[test]
fn the_details_of_a_hand_copied_mod_have_its_permissions_and_button() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    browser.aid("details:top-mod");
    window.settle(&mut browser, &home);
    let words = window.settle(&mut browser, &home);
    for text in [
        "Copied in by hand",
        "Keeps data in your saves (changes your game or saves)",
        "Required code mods",
        "dep-mod (any 1.x release)",
        "Turn on",
    ] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
}

#[test]
fn an_enabled_on_off_button_switches_without_opening_the_card() {
    let (_temp, home, mut browser, mut window) = switch_browser();
    // On a card: the first is `dep-mod`'s, which needs no prompt.
    window.click(&mut browser, &home, "Turn on");
    assert!(browser.selected.is_none(), "the card must not open");
    assert!(switches(&home).contains("dep-mod=1"), "{}", switches(&home));

    browser.aid("details:top-mod");
    window.settle(&mut browser, &home);
    window.click(&mut browser, &home, "Turn on");
    assert!(browser.prompt.is_some());
    assert_eq!(browser.selected.as_ref().map(|(_, id)| id.as_str()), Some("top-mod"));
}

/// `top-mod` on, needing `dep-mod`, which needs `gone`: both read On and cannot run.
fn on_without_its_need(home: &EngineHome) -> Local {
    hand_mod(home, "dep-mod", &[], "[load]\nrequires = [{id = \"gone\", version = \"^1\"}]");
    std::fs::write(
        home.root.join("codemods.ini"),
        "[CodeMods]\ndep-mod=1\ntop-mod=1\n[CodeModPermissions]\ndep-mod=\ntop-mod=save\n",
    )
    .unwrap();
    let before = Local::read(home, BTreeSet::new(), None).unwrap();
    // As the install's first write leaves them.
    install::disable_all(home, &["top-mod", "dep-mod"]).unwrap();
    before
}

fn info() -> ManifestInfo {
    made_up("Community/CodeMods", 1, |_| {}).1.unwrap().mods[0].current.info.clone()
}

#[test]
fn an_install_that_replaced_nothing_puts_the_switches_back() {
    let (_temp, home, _browser, _window) = switch_browser();
    let before = on_without_its_need(&home);
    let failed = after_install(&home, None, &before, "dep-mod", &info(), true, Err("rename".into()));
    assert_eq!(failed.err().as_deref(), Some("rename"));
    let written = switches(&home);
    assert!(written.contains("dep-mod=1") && written.contains("top-mod=1"), "{written}");
}

#[test]
fn a_second_write_that_fails_leaves_all_off_and_names_them() {
    let (_temp, home, _browser, _window) = switch_browser();
    let before = on_without_its_need(&home);
    hand_mod(&home, "dep-mod", &[], "");
    let busy = install::lock(&home).unwrap();
    let error = after_install(&home, None, &before, "dep-mod", &info(), true, Ok(())).err().unwrap();
    drop(busy);
    assert!(error.contains("these are left off: top-mod, dep-mod:"), "{error}");
    let written = switches(&home);
    assert!(written.contains("dep-mod=0") && written.contains("top-mod=0"), "{written}");
}

/// Updates through a local source, with no network.
#[cfg(feature = "dev-source")]
mod local_update {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Write;

    const REPO: &str = "Community/CodeMods";

    struct Source {
        root: std::path::PathBuf,
        _env: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for Source {
        fn drop(&mut self) {
            std::env::remove_var("NVF_LAUNCHER_CODEMODS_DIR");
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// `mod-000` 2.0.0 with `permissions`, as a source offers it.
    fn source(permissions: &[&str]) -> (Source, Catalog) {
        let env = DEV_SOURCE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let toml = format!(
            "id = \"mod-000\"\nname = \"Made-up mod 000\"\nversion = \"2.0.0\"\napi = \"0.1\"\n\
             component = \"mod.wasm\"\nfunction-prefix = \"Test_\"\ndescription = \"A fixture\"\n\
             authors = [\"Somebody\"]\nlicense = \"MIT\"\npermissions = {permissions:?}\n"
        );
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in [("codemod.toml", toml.as_bytes()), ("mod.wasm", &b"\0asm\x0d\0\x01\0"[..])] {
            archive.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            archive.write_all(bytes).unwrap();
        }
        let bytes = archive.finish().unwrap().into_inner();
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        let catalog = made_up(REPO, 1, |index| {
            index["mods"][0]["permissions"] = serde_json::json!(permissions);
            index["mods"][0]["sha256"] = serde_json::json!(sha256);
            index["mods"][0]["size_bytes"] = serde_json::json!(bytes.len());
        })
        .1
        .unwrap();
        let root = std::env::temp_dir().join(format!("nvf-codemod-update-{}", uuid::Uuid::new_v4()));
        let folder = root.join("Community").join("CodeMods");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mod-000.zip"), &bytes).unwrap();
        std::fs::write(folder.join("SHA256SUMS.txt"), format!("{sha256}  mod-000.zip\n")).unwrap();
        std::env::set_var("NVF_LAUNCHER_CODEMODS_DIR", &root);
        (Source { root, _env: env }, catalog)
    }

    /// `mod-000` 1.0.0 from that source and `top-mod`, which needs it, both on.
    fn both_on() -> (developer::TempHome, EngineHome, Browser, Window, Receipt) {
        let (temp, home, mut browser) = developer_browser();
        installed(&home, "mod-000", REPO, "1.0.0");
        manifest(&home, "mod-000", "1.0.0", &["config"]);
        hand_mod(&home, "top-mod", &[], "[load]\nrequires = [{id = \"mod-000\", version = \">=1\"}]");
        std::fs::write(
            home.root.join("codemods.ini"),
            "[CodeMods]\nmod-000=1\ntop-mod=1\n[CodeModPermissions]\nmod-000=config\ntop-mod=\n",
        )
        .unwrap();
        browser.tab = Tab::Installed;
        let receipt = Local::read(&home, BTreeSet::new(), None).unwrap().installed["mod-000"].clone().unwrap();
        let mut window = Window::new();
        window.size = egui::vec2(1180.0, 760.0);
        (temp, home, browser, window, receipt)
    }

    fn update(catalog: &Catalog, receipt: Receipt) -> Action {
        Action::Install {
            repo: Repo::try_from(REPO.to_owned()).unwrap(),
            id: "mod-000".into(),
            release: Box::new(catalog.mods[0].current.clone()),
            installed: Some(receipt),
            pin: false,
        }
    }

    fn version(home: &EngineHome) -> String {
        Local::read(home, BTreeSet::new(), None).unwrap().package("mod-000").unwrap().version.clone()
    }

    #[test]
    fn a_game_started_during_the_download_changes_nothing() {
        let (_source, catalog) = source(&["config"]);
        let (_temp, home, _browser, _window, receipt) = both_on();
        let written = switches(&home);
        let result = apply(&home, "", update(&catalog, receipt), &|| Err(toggle::RUNNING.into()));
        assert_eq!(result.err().as_deref(), Some(toggle::RUNNING));
        assert_eq!(version(&home), "1.0.0");
        assert_eq!(switches(&home), written);
    }

    #[test]
    fn an_update_keeps_a_mod_and_what_needs_it_on() {
        let (_source, catalog) = source(&["config"]);
        let (_temp, home, _browser, _window, receipt) = both_on();
        let done = apply(&home, "", update(&catalog, receipt), &|| Ok(())).unwrap();
        assert_eq!(done.note, "Installed Made-up mod 000 2.0.0.");
        assert_eq!(done.review, None);
        assert_eq!(version(&home), "2.0.0");
        let local = Local::read(&home, BTreeSet::new(), None).unwrap();
        assert!(local.is_on("mod-000") && local.is_on("top-mod"), "{}", switches(&home));
    }

    #[test]
    fn an_update_asking_more_offers_to_review_and_turn_on() {
        let (_source, catalog) = source(&["config", "save"]);
        let (_temp, home, mut browser, mut window, receipt) = both_on();
        browser.run(home.clone(), egui::Context::default(), "", update(&catalog, receipt));
        while browser.operation.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(10));
            window.frame(&mut browser, &home, Vec::new());
        }
        let words = window.settle(&mut browser, &home);
        assert!(shows(&words, "Review and turn on"), "{words:?}");
        let written = switches(&home);
        assert!(written.contains("mod-000=0") && written.contains("top-mod=0"), "{written}");

        window.click(&mut browser, &home, "Review and turn on");
        let words = window.settle(&mut browser, &home);
        assert!(shows(&words, "Turn on Made-up mod 000"), "{words:?}");
        assert!(shows(&words, "Keeps data in your saves (changes your game or saves)"), "{words:?}");
        window.click(&mut browser, &home, "Turn on all");
        assert!(switches(&home).contains("mod-000=1"), "{}", switches(&home));
        assert!(!shows(&window.settle(&mut browser, &home), "Review and turn on"));
    }
}

// ---- The newest release this build can use is offered (#8185) ----

const TOO_NEW_LINE: &str = "Version 2.0.0 uses something this NVForever doesn't understand.";

/// `mod-000` whose newest release (2.0.0) has something this build doesn't know, above a
/// readable 1.5.0.
fn newest_too_new() -> (Repo, Result<Catalog, String>) {
    made_up("Community/CodeMods", 1, |index| {
        let mut old = index["mods"][0].clone();
        old.as_object_mut().unwrap().remove("id");
        old["version"] = serde_json::json!("1.5.0");
        old["tag"] = serde_json::json!("v1.5.0");
        old["download_url"] = serde_json::json!(
            "https://github.com/Community/CodeMods/releases/download/v1.5.0/mod-000.zip"
        );
        index["mods"][0]["previous_versions"] = serde_json::json!([old]);
        index["mods"][0]["novel"] = serde_json::json!(true);
    })
}

fn details_of_newest_too_new(installed_version: Option<&str>, pinned: bool) -> (Window, Vec<(String, egui::Pos2)>) {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![newest_too_new()];
    if let Some(version) = installed_version {
        installed(&home, "mod-000", "Community/CodeMods", version);
        if pinned {
            let file = home.root.join("codemods/mod-000/.nvforever-source.json");
            let text = std::fs::read_to_string(&file).unwrap().replace("false", "true");
            std::fs::write(file, text).unwrap();
        }
    }
    let mut window = Window::new();
    window.size = egui::vec2(1200.0, 1400.0);
    window.settle(&mut browser, &home);
    let repo = browser.catalogs[0].0.clone();
    browser.selected = Some((repo, "mod-000".into()));
    window.details_only = true;
    let words = window.settle(&mut browser, &home);
    if shows(&words, "Install") {
        window.click(&mut browser, &home, "Install");
    } else if shows(&words, "Update") {
        window.click(&mut browser, &home, "Update");
    }
    (window, words)
}

#[test]
fn a_fresh_install_gets_the_newest_readable_release_and_the_details_say_why_not_newer() {
    let (mut window, words) = details_of_newest_too_new(None, false);
    assert!(shows(&words, TOO_NEW_LINE), "{words:?}");
    match window.action.take() {
        Some(Action::Install { release, pin, .. }) => {
            assert_eq!((release.info.version.as_str(), pin), ("1.5.0", false));
        }
        _ => panic!("no install asked for"),
    }
}

#[test]
fn an_installed_mod_is_updated_to_the_newest_readable_release_only_when_it_is_newer() {
    let (mut window, words) = details_of_newest_too_new(Some("1.0.0"), false);
    assert!(shows(&words, "Update") && shows(&words, TOO_NEW_LINE), "{words:?}");
    match window.action.take() {
        Some(Action::Install { release, .. }) => assert_eq!(release.info.version, "1.5.0"),
        _ => panic!("no update asked for"),
    }
    // Equal to the newest readable: nothing to offer, the line still says a newer one exists.
    let (window, words) = details_of_newest_too_new(Some("1.5.0"), false);
    assert!(!shows(&words, "Update") && !shows(&words, "Install"), "{words:?}");
    assert!(shows(&words, TOO_NEW_LINE) && window.action.is_none());
    // Pinned: never.
    let (window, words) = details_of_newest_too_new(Some("1.0.0"), true);
    assert!(!shows(&words, "Update") && window.action.is_none(), "{words:?}");
}

#[test]
fn an_installed_release_that_is_now_too_new_can_be_rolled_back_to_the_offered_one() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![newest_too_new()];
    installed(&home, "mod-000", "Community/CodeMods", "2.0.0");
    let mut window = Window::new();
    window.size = egui::vec2(1200.0, 1400.0);
    window.settle(&mut browser, &home);
    let repo = browser.catalogs[0].0.clone();
    browser.selected = Some((repo, "mod-000".into()));
    window.details_only = true;
    window.click(&mut browser, &home, "Choose an earlier version…");
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "1.5.0"), "{words:?}");
    window.click(&mut browser, &home, "1.5.0");
    window.click(&mut browser, &home, "Rollback and pin");
    match window.action.take() {
        Some(Action::Install { release, pin, .. }) => {
            assert_eq!((release.info.version.as_str(), pin), ("1.5.0", true));
        }
        _ => panic!("no rollback asked for"),
    }
}

// ---- Managing sources (#8188) ----

/// A phrase inside any drawn line (`shows` takes a whole line).
fn has(words: &[(String, egui::Pos2)], text: &str) -> bool {
    words.iter().any(|(word, _)| word.contains(text))
}

fn repo_of(name: &str) -> Repo {
    Repo::try_from(name.to_owned()).unwrap()
}

/// A browser with the stock source, `Community/CodeMods`, a switched-off `Off/One` and a broken
/// `Bad/One`, and the panel open.
fn panel_browser() -> (developer::TempHome, EngineHome, Browser) {
    let (temp, home, mut browser) = developer_browser();
    browser.sources = ["LootJunkieAzza/NVForever-Codemods", "Community/CodeMods", "Off/One", "Bad/One"]
        .map(repo_of)
        .to_vec();
    browser.catalogs = vec![
        made_up("LootJunkieAzza/NVForever-Codemods", 2, |_| {}),
        made_up("Community/CodeMods", 3, |_| {}),
        (repo_of("Bad/One"), Err("GitHub returned HTTP 404 for Bad/One.".into())),
    ];
    browser.off = vec![repo_of("Off/One")];
    browser.panel = Some(Panel::default());
    (temp, home, browser)
}

#[test]
fn the_panel_lists_each_source_with_its_badge_count_date_error_and_buttons() {
    let (_temp, home, mut browser) = panel_browser();
    let mut window = Window::new();
    window.size = egui::vec2(1180.0, 900.0);
    let words = window.settle(&mut browser, &home);
    for text in [
        "Manage sources",
        "Community/CodeMods",
        "2 mods · Updated 2026-02-28",
        "3 mods · Updated 2026-02-28",
        "Off · its mods are not listed in Browse",
        "GitHub returned HTTP 404 for Bad/One.",
        "Switch on",
        "Add a source",
        "Check",
        "Close",
    ] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
    assert_eq!(words.iter().filter(|(w, _)| w == "Switch off").count(), 3);
    assert_eq!(words.iter().filter(|(w, _)| w == "Remove").count(), 4);
}

#[test]
fn the_official_source_switches_off_and_never_goes() {
    let (_temp, home, mut browser) = panel_browser();
    installed(&home, "mod-000", "LootJunkieAzza/NVForever-Codemods", "1.0.0");
    let official = repo_of("LootJunkieAzza/NVForever-Codemods");
    browser.switch_source(&home, &egui::Context::default(), &official, false);
    assert!(install::sources_off(&home).unwrap().iter().any(Repo::verified));
    assert!(browser.catalogs.iter().all(|(r, _)| !r.verified()), "its mods leave Browse");
    assert!(listed(&browser).iter().all(|l| !l.starts_with("LootJunkieAzza")));
    // What is installed from it stays installed, on or off as it was.
    assert!(home.root.join("codemods/mod-000").exists());
    assert!(browser.why_unlisted("mod-000", &official).contains("switched off"));
    // It cannot be removed: not by a press, not by the registry.
    browser.ask_remove(&official);
    assert!(install::remove_repo(&home, &official).is_err());
}

#[test]
fn check_refuses_a_known_source_in_any_case_a_bad_entry_and_the_33rd_source() {
    let (_temp, _home, mut browser) = panel_browser();
    let ctx = egui::Context::default();
    for (typed, said) in [
        ("lootjunkieazza/nvforever-codemods", "already a source"),
        ("community/codemods", "already a source"),
        ("not a repository", "owner/repo"),
    ] {
        browser.panel.as_mut().unwrap().input = typed.into();
        browser.check_source(&ctx);
        let panel = browser.panel.as_ref().unwrap();
        let (_, result) = panel.checked.as_ref().unwrap();
        assert!(result.as_ref().err().unwrap().contains(said), "{typed}");
        assert!(panel.checking.is_none(), "{typed} fetched nothing");
    }
    browser.sources = (0..32).map(|i| repo_of(&format!("Owner/Repo{i}"))).collect();
    browser.panel.as_mut().unwrap().input = "New/Source".into();
    browser.check_source(&ctx);
    let (_, result) = browser.panel.as_ref().unwrap().checked.as_ref().unwrap();
    assert!(result.as_ref().err().unwrap().contains("32 sources"));
}

#[test]
fn add_saves_only_what_was_checked_and_only_for_the_same_text() {
    let (_temp, home, mut browser) = developer_browser();
    browser.sources = vec![repo_of(OFFICIAL)];
    let (repo, bytes) = made_up_bytes("New/Source", 2, |_| {});
    let checked = || Checked {
        repo: repo.clone(),
        catalog: Catalog::parse(&bytes, &repo).unwrap(),
        index: bytes.clone(),
    };
    browser.panel = Some(Panel {
        input: "New/Source".into(),
        checked: Some(("New/Source".into(), Ok(checked()))),
        ..Panel::default()
    });
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "Made up · New/Source · 2 mods") && has(&words, "not run by NVForever"), "{words:?}");

    // The field is edited after Check: Add is not offered and does nothing.
    browser.panel.as_mut().unwrap().input = "Other/Source".into();
    let words = window.settle(&mut browser, &home);
    assert!(!shows(&words, "Add") && has(&words, "Check it again"), "{words:?}");
    browser.add_checked(&home);
    assert_eq!(install::sources(&home).unwrap().len(), 1);

    browser.panel.as_mut().unwrap().input = "New/Source".into();
    window.click(&mut browser, &home, "Add");
    assert_eq!(install::sources(&home).unwrap().len(), 2);
    assert!(install::read_saved(&home, &repo).unwrap().is_some());
    assert!(browser.catalogs.iter().any(|(r, c)| r.matches(&repo) && c.is_ok()));
    assert_eq!(browser.note.as_ref().unwrap().0, "Source added.");
    // The same source cannot be checked in again.
    browser.panel.as_mut().unwrap().input = "NEW/source".into();
    browser.check_source(&egui::Context::default());
    assert!(browser.panel.as_ref().unwrap().checked.as_ref().unwrap().1.is_err());
}

#[test]
fn a_failed_add_says_why_and_saves_nothing() {
    let (_temp, home, mut browser) = developer_browser();
    browser.sources = vec![repo_of(OFFICIAL)];
    let (repo, bytes) = made_up_bytes("New/Source", 1, |_| {});
    browser.panel = Some(Panel {
        input: "New/Source".into(),
        checked: Some((
            "New/Source".into(),
            Ok(Checked {
                catalog: Catalog::parse(&bytes, &repo).unwrap(),
                repo,
                index: bytes,
            }),
        )),
        ..Panel::default()
    });
    // A folder where the registry belongs makes the write fail.
    std::fs::create_dir(home.root.join("codemod_sources.toml")).unwrap();
    browser.add_checked(&home);
    assert!(browser.note.as_ref().unwrap().1, "{:?}", browser.note);
    assert_eq!(browser.sources.len(), 1);
    assert!(browser.panel.as_ref().unwrap().checked.is_some(), "still there to try again");
}

/// `dep-mod` from `Community/CodeMods`, on and needed by `top-mod` from `Other/Source`.
fn removal_home(browser: &mut Browser, home: &EngineHome) {
    install::add_repo(home, repo_of("Community/CodeMods")).unwrap();
    installed(home, "dep-mod", "Community/CodeMods", "1.0.0");
    installed(home, "top-mod", "Other/Source", "1.0.0");
    hand_mod(home, "top-mod", &[], "[load]\nrequires = [{id = \"dep-mod\", version = \"^1\"}]");
    std::fs::write(home.root.join("codemods.ini"), "[CodeMods]\ndep-mod=1\ntop-mod=1\n[CodeModPermissions]\ndep-mod=\ntop-mod=\n").unwrap();
    browser.sources = vec![repo_of(OFFICIAL), repo_of("Community/CodeMods")];
    browser.local = Some(Local::read(home, BTreeSet::new(), None).unwrap());
}

#[test]
fn removing_a_source_with_mods_lists_them_and_names_what_needs_them() {
    let (_temp, home, mut browser) = developer_browser();
    removal_home(&mut browser, &home);
    browser.ask_remove(&repo_of("Community/CodeMods"));
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    for text in [
        "Remove source",
        "• dep-mod",
        "• top-mod",
        "Saved games are not touched either way.",
        "Keep mods",
        "Remove mods too",
        "Cancel",
    ] {
        assert!(shows(&words, text), "{text} in {words:?}");
    }
    window.click(&mut browser, &home, "Cancel");
    assert!(browser.removal.is_none() && install::sources(&home).unwrap().len() == 2);
}

#[test]
fn keep_mods_removes_only_the_source() {
    let (_temp, home, mut browser) = developer_browser();
    removal_home(&mut browser, &home);
    let local = browser.local.take().unwrap();
    let mods: Vec<_> = vec![("dep-mod".to_owned(), local.installed["dep-mod"].clone().unwrap())];
    let action = Action::RemoveSource {
        repo: repo_of("Community/CodeMods"),
        mods,
        remove_mods: false,
        dependents: Vec::new(),
    };
    let done = apply(&home, "", action, &|| Ok(())).unwrap();
    assert!(done.sources_changed);
    assert_eq!(install::sources(&home).unwrap().len(), 1);
    assert!(home.root.join("codemods/dep-mod").exists());
    assert!(switches(&home).contains("dep-mod=1") && switches(&home).contains("top-mod=1"));
}

#[test]
fn remove_mods_too_removes_them_and_turns_off_what_needed_them() {
    let (_temp, home, mut browser) = developer_browser();
    removal_home(&mut browser, &home);
    let local = browser.local.take().unwrap();
    let mods: Vec<_> = vec![("dep-mod".to_owned(), local.installed["dep-mod"].clone().unwrap())];
    let dependents = local.dependents_of(&["dep-mod".to_owned()]);
    assert_eq!(dependents, ["top-mod"]);
    let action = |dependents: Vec<String>| Action::RemoveSource {
        repo: repo_of("Community/CodeMods"),
        mods: mods.clone(),
        remove_mods: true,
        dependents,
    };
    // The mods changed since the list was shown: nothing is removed.
    assert!(apply(&home, "", action(Vec::new()), &|| Ok(())).is_err());
    assert!(home.root.join("codemods/dep-mod").exists() && install::sources(&home).unwrap().len() == 2);
    // A game runs: nothing is removed.
    assert!(apply(&home, "", action(dependents.clone()), &|| Err("running".into())).is_err());
    assert!(home.root.join("codemods/dep-mod").exists());

    apply(&home, "", action(dependents), &|| Ok(())).unwrap();
    assert!(!home.root.join("codemods/dep-mod").exists());
    assert!(home.root.join("codemods/top-mod").exists(), "the other source's mod stays");
    assert!(switches(&home).contains("top-mod=0"), "{}", switches(&home));
    assert_eq!(install::sources(&home).unwrap().len(), 1);
}

#[test]
fn a_source_with_no_installed_mods_asks_a_plain_question_and_a_running_game_refuses() {
    let (_temp, home, mut browser) = developer_browser();
    removal_home(&mut browser, &home);
    browser.ask_remove(&repo_of(OFFICIAL.to_ascii_uppercase().as_str()));
    let mut window = Window::new();
    let words = window.settle(&mut browser, &home);
    assert!(shows(&words, "No code mods are installed from it.") && !shows(&words, "Keep mods"), "{words:?}");
    browser.removal = None;
    browser.set_running(true);
    browser.ask_remove(&repo_of("Community/CodeMods"));
    assert!(browser.removal.is_none() && browser.note.as_ref().unwrap().1);
}

#[test]
fn a_failing_source_shows_its_saved_catalog_and_one_failure_spares_the_others() {
    let (_temp, home, _browser) = developer_browser();
    let (a, a_bytes) = made_up_bytes("Good/One", 1, |_| {});
    let (b, b_bytes) = made_up_bytes("Saved/One", 2, |_| {});
    let c = repo_of("Never/Saved");
    install::save_catalog(&home, &b, &b_bytes, "2026-12-01").unwrap();
    let results = [
        fetched(&home, a.clone(), Ok((Catalog::parse(&a_bytes, &a).unwrap(), a_bytes))),
        fetched(&home, b.clone(), Err("Could not download codemods-index.json from Saved/One.".into())),
        fetched(&home, c.clone(), Err("GitHub returned HTTP 404 for Never/Saved (codemods-index.json).".into())),
    ];
    assert!(results[0].1.is_ok() && results[0].2.is_none());
    let offline = results[1].2.as_ref().unwrap();
    assert_eq!(offline.date, "2026-12-01");
    assert_eq!(results[1].1.as_ref().unwrap().mods.len(), 2);
    assert!(results[2].1.is_err() && results[2].2.is_none(), "no copy: the error stands");
    // The good one's catalog was kept for next time.
    assert!(install::read_saved(&home, &a).unwrap().is_some());

    // A corrupt copy and one over the size cap are no copy.
    std::fs::write(home.root.join(".codemod-browser/catalogs/saved~one.json"), "garbage").unwrap();
    assert!(saved_catalog(&home, &b).is_none());
    std::fs::write(home.root.join(".codemod-browser/catalogs/saved~one.json"), vec![b' '; 5 * 1024 * 1024]).unwrap();
    assert!(saved_catalog(&home, &b).is_none());
}

#[test]
fn offline_greys_install_and_update_with_one_line_and_the_date() {
    let (_temp, home, mut browser) = developer_browser();
    browser.catalogs = vec![made_up("Community/CodeMods", 1, |_| {})];
    let repo = browser.catalogs[0].0.clone();
    let mut window = Window::new();
    let words = details_of(&mut browser, &home, &mut window);
    window.click(&mut browser, &home, "Install");
    assert!(window.action.take().is_some(), "online: Install works {words:?}");

    browser.offline = vec![(
        repo,
        Offline {
            date: "2026-12-01".into(),
            error: "Could not download codemods-index.json from Community/CodeMods.".into(),
        },
    )];
    let words = window.settle(&mut browser, &home);
    assert!(has(&words, "this list is from 2026-12-01") && has(&words, "wait until a refresh works"), "{words:?}");
    window.click(&mut browser, &home, "Install");
    assert!(window.action.take().is_none(), "offline: Install waits");
}

#[test]
fn switching_a_source_on_and_off_is_one_atomic_write() {
    let (_temp, home, mut browser) = panel_browser();
    let ctx = egui::Context::default();
    let other = repo_of("Community/CodeMods");
    browser.switch_source(&home, &ctx, &other, false);
    assert!(browser.is_off(&other) && install::sources_off(&home).unwrap().len() == 1);
    // A write that fails changes nothing and says so.
    let file = home.root.join(".codemod-browser/sources-off.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    browser.switch_source(&home, &ctx, &repo_of("Bad/One"), false);
    assert!(!browser.is_off(&repo_of("Bad/One")) && browser.note.as_ref().unwrap().1);
    // A game that runs changes nothing either.
    std::fs::remove_dir(&file).unwrap();
    browser.set_running(true);
    browser.switch_source(&home, &ctx, &repo_of("Bad/One"), false);
    assert!(!browser.is_off(&repo_of("Bad/One")));
}

#[test]
fn the_screenshot_aid_opens_the_panel_a_check_or_the_removal_prompt() {
    let (_temp, home, mut browser) = developer_browser();
    browser.aid("sources");
    assert!(browser.panel.as_ref().is_some_and(|p| p.input.is_empty() && !p.check_now));
    browser.aid("sources:Already/Listed");
    browser.sources = vec![repo_of("Already/Listed")];
    Window::new().settle(&mut browser, &home);
    let panel = browser.panel.as_ref().unwrap();
    assert!(!panel.check_now && panel.checking.is_none(), "an existing source is not fetched");
    assert!(panel.checked.as_ref().is_some_and(|(_, r)| r.is_err()));
    browser.panel = None;
    removal_home(&mut browser, &home);
    browser.aid("remove:Community/CodeMods");
    assert!(browser.removal.is_none());
    Window::new().settle(&mut browser, &home);
    assert!(browser.removal.as_ref().is_some_and(|r| r.mods.len() == 1));
}

#[test]
fn a_switch_waits_for_a_load_and_a_result_for_a_source_switched_off_is_dropped() {
    let (_temp, home, mut browser) = panel_browser();
    let ctx = egui::Context::default();
    let other = repo_of("Community/CodeMods");
    // A load in flight: the switch is refused and nothing is written.
    let (send, receive) = mpsc::channel();
    browser.refresh = Some(receive);
    browser.switch_source(&home, &ctx, &other, false);
    assert!(!browser.is_off(&other) && browser.note.as_ref().unwrap().1);
    assert!(install::sources_off(&home).unwrap().is_empty());
    let mut window = Window::new();
    window.size = egui::vec2(1180.0, 900.0);
    window.settle(&mut browser, &home);
    assert!(browser.refresh.is_some(), "the load goes on");

    // A result that arrives for a source that is off is not shown.
    browser.off.push(other.clone());
    browser.catalogs.clear();
    let (repo, catalog) = made_up("Community/CodeMods", 3, |_| {});
    send.send((repo, catalog, None, None)).unwrap();
    let (repo, catalog) = made_up("Good/One", 1, |_| {});
    send.send((repo, catalog, None, None)).unwrap();
    let mut ui_window = Window::new();
    ui_window.settle(&mut browser, &home);
    assert!(!browser.catalogs.iter().any(|(r, _)| r.matches(&other)));
    assert!(browser.catalogs.iter().any(|(r, _)| r.matches(&repo_of("Good/One"))), "the rest of the load stays");
}

#[test]
fn a_panel_opened_from_a_link_knows_the_sources_and_check_refuses_one_already_added() {
    let (_temp, home, _browser) = developer_browser();
    install::add_repo(&home, repo_of("Community/CodeMods")).unwrap();
    install::set_source_on(&home, &[], &repo_of("Community/CodeMods"), false).unwrap();
    let uri = std::ffi::OsString::from("nvforever://add-source?github=community/codemods");
    let mut browser = Browser::from_cli(cli_source(["--add-source".into(), uri]).unwrap());
    let mut window = Window::new();
    window.size = egui::vec2(1180.0, 900.0);
    let words = window.settle(&mut browser, &home);
    assert!(browser.refresh.is_none() && browser.sources.len() == 2, "read, not fetched");
    assert!(browser.is_off(&repo_of("Community/CodeMods")));
    assert!(shows(&words, "Switch on"), "{words:?}");
    assert!(shows(&words, "Off · its mods are not listed in Browse"), "{words:?}");
    browser.check_source(&egui::Context::default());
    let panel = browser.panel.as_ref().unwrap();
    assert!(panel.checking.is_none());
    assert!(panel.checked.as_ref().is_some_and(|(_, r)| r.as_ref().is_err_and(|e| e.contains("already"))));
}

#[test]
fn a_link_opened_panel_reports_a_bad_registry_once() {
    let (_temp, home, _browser) = developer_browser();
    std::fs::create_dir_all(&home.root).unwrap();
    std::fs::write(home.root.join("codemod_sources.toml"), "not = [toml").unwrap();
    let uri = std::ffi::OsString::from("nvforever://add-source?github=New/Source");
    let mut browser = Browser::from_cli(cli_source(["--add-source".into(), uri]).unwrap());
    let mut window = Window::new();
    window.settle(&mut browser, &home);
    assert!(browser.refresh.is_none());
    assert_eq!(browser.sources, vec![repo_of(OFFICIAL)]);
    assert!(browser.note.as_ref().is_some_and(|(_, err)| *err), "{:?}", browser.note);

    browser.note = None;
    window.settle(&mut browser, &home);
    assert!(browser.note.is_none(), "registry is not re-read every frame");
}

#[test]
fn with_every_source_off_the_empty_page_says_so() {
    let (_temp, _home, mut browser) = panel_browser();
    browser.catalogs.clear();
    browser.off = browser.sources.clone();
    assert_eq!(browser.empty_message(), "Every source is switched off. Open Manage sources to switch one on.");
}

#[test]
fn a_catalog_that_could_not_be_kept_is_reported_not_dropped() {
    let (_temp, home, _browser) = developer_browser();
    let (a, bytes) = made_up_bytes("Good/One", 1, |_| {});
    // A folder where the saved file belongs makes the write fail.
    std::fs::create_dir_all(home.root.join(".codemod-browser/catalogs/good~one.json")).unwrap();
    let result = fetched(&home, a.clone(), Ok((Catalog::parse(&bytes, &a).unwrap(), bytes)));
    assert!(result.1.is_ok() && result.3.as_ref().is_some_and(|e| e.contains("Good/One")), "{:?}", result.3);
}

#[test]
fn add_checked_reports_when_the_catalog_could_not_be_kept() {
    let (_temp, home, mut browser) = developer_browser();
    browser.sources = vec![repo_of(OFFICIAL)];
    let (repo, bytes) = made_up_bytes("New/Source", 1, |_| {});
    browser.panel = Some(Panel {
        input: "New/Source".into(),
        checked: Some((
            "New/Source".into(),
            Ok(Checked {
                catalog: Catalog::parse(&bytes, &repo).unwrap(),
                repo: repo.clone(),
                index: bytes,
            }),
        )),
        ..Panel::default()
    });
    std::fs::create_dir_all(home.root.join(".codemod-browser/catalogs/new~source.json")).unwrap();
    browser.add_checked(&home);
    assert!(install::sources(&home).unwrap().iter().any(|r| r.matches(&repo)));
    assert!(browser.sources.iter().any(|r| r.matches(&repo)));
    assert!(browser.catalogs.iter().any(|(r, c)| r.matches(&repo) && c.is_ok()));
    assert!(browser.panel.as_ref().unwrap().input.is_empty());
    let (note, error) = browser.note.as_ref().expect("save error reported");
    assert!(*error && note.contains("Source added, but its catalog could not be kept"), "{note}");
}

#[test]
fn a_switch_press_rewrites_an_unreadable_off_list() {
    let (_temp, home, mut browser) = panel_browser();
    let ctx = egui::Context::default();
    std::fs::create_dir_all(home.root.join(".codemod-browser")).unwrap();
    std::fs::write(home.root.join(".codemod-browser/sources-off.json"), "not json").unwrap();
    browser.switch_source(&home, &ctx, &repo_of("Community/CodeMods"), false);
    assert!(browser.is_off(&repo_of("Community/CodeMods")) && browser.is_off(&repo_of("Off/One")));
    assert_eq!(install::sources_off(&home).unwrap().len(), 2);
}
