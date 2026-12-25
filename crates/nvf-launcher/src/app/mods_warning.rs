//! [design] First entry to Mods. See docs/spec-notes/mod-manager.md.
use super::*;

pub(super) fn mo2_start(
    usvfs_loaded: bool,
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> bool {
    usvfs_loaded || args.any(|arg| arg == "--mo2" || arg.as_encoded_bytes().starts_with(b"--mo2="))
}

fn update_visible(open: bool, picked: bool, latest: bool) -> bool {
    open && (picked || latest)
}

fn suggestion(os: &str) -> Option<&'static str> {
    match os {
        "windows" => Some("On Windows, Mod Organizer 2 is suggested instead."),
        "linux" => Some("On Linux, Fallout Linux Manager (FOLM) is suggested instead."),
        _ => None,
    }
}

fn key(channel: Channel) -> &'static str {
    match channel {
        Channel::Stable => "ModsWarningSkippedStable",
        Channel::Nightly => "ModsWarningSkippedNightly",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Step {
    Main,
    Ask,
    Confirm,
}

#[derive(Default)]
pub(super) struct Warning {
    dismissed: bool,
    step: Option<Step>,
    focus: bool,
    waiting: Vec<Dialog>,
    error: Option<String>,
}

impl Warning {
    pub(super) fn new(text: &str, channel: Channel, build: &str, mo2: bool, shot: bool) -> Self {
        let stable = ini_get(text, LAUNCHER, key(Channel::Stable));
        let nightly = ini_get(text, LAUNCHER, key(Channel::Nightly));
        let stored = match channel {
            Channel::Stable => stable,
            Channel::Nightly => nightly,
        };
        let skipped = stored.as_deref() == Some(build) && !build.is_empty() && build != "0";
        Self {
            dismissed: cfg!(feature = "mobile") || mo2 || shot || skipped,
            ..Default::default()
        }
    }

    pub(super) fn enter(&mut self, open: Vec<Dialog>) {
        if !self.dismissed {
            self.waiting = open;
            self.change(Step::Main);
        }
    }

    fn change(&mut self, step: Step) {
        self.step = Some(step);
        self.focus = true;
        self.error = None;
    }

    pub(super) fn pending(&self) -> bool {
        self.step.is_some()
    }

    pub(super) fn waiting_for(&self, dialog: Dialog) -> bool {
        self.waiting.contains(&dialog)
    }

    // Only dialogs already present on entry can precede the warning.
    pub(super) fn ready(&mut self, open: Vec<Dialog>) -> bool {
        self.waiting.retain(|d| open.contains(d));
        // Global gates can arrive after entry. Yield the foreground without
        // changing the question or losing a failed save on the final step.
        if open
            .iter()
            .any(|d| matches!(d, Dialog::Master | Dialog::Quit | Dialog::Reports))
        {
            self.focus = true;
            return false;
        }
        self.pending() && self.waiting.is_empty()
    }

    fn escape(&mut self) {
        if matches!(self.step, Some(Step::Ask | Step::Confirm)) {
            self.change(Step::Main);
        }
    }

    fn answer(&mut self, advance: bool, save: impl FnOnce() -> Result<(), String>) {
        match (self.step, advance) {
            (None, _) => return,
            (Some(Step::Main), true) => return self.change(Step::Ask),
            (Some(Step::Ask), true) => return self.change(Step::Confirm),
            (Some(Step::Ask | Step::Confirm), false) => return self.change(Step::Main),
            (Some(Step::Main), false) => {}
            (Some(Step::Confirm), true) => {
                if let Err(e) = save() {
                    self.error = Some(e);
                    self.focus = true;
                    return;
                }
            }
        }
        self.dismissed = true;
        self.step = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialog {
    Update,
    Switch,
    RemoveNightly,
    Pick,
    Reports,
    Dlss,
    #[cfg(windows)]
    Ffx,
    Installer,
    Quit,
    Editor,
    Popup,
    Separator,
    Quick,
    Manual,
    Backup,
    Master,
    Tool,
    Path,
    Intro,
}

impl App {
    pub(super) fn open_dialogs(&self) -> Vec<Dialog> {
        [
            (
                Dialog::Update,
                update_visible(
                    self.upd_open,
                    self.upd_pick.is_some(),
                    self.latest.is_some(),
                ),
            ),
            (Dialog::Switch, self.switch_open),
            (Dialog::RemoveNightly, self.remove_nightly_ask),
            (Dialog::Pick, self.pick_open),
            (Dialog::Reports, self.reports_confirm),
            (Dialog::Dlss, self.dlss_licence),
            #[cfg(windows)]
            (
                Dialog::Ffx,
                self.ffx_licence && self.default_network && self.ffx_rx.is_none(),
            ),
            (
                Dialog::Installer,
                self.wizard.is_some() && !self.install_running(),
            ),
            (
                Dialog::Quit,
                self.keep_quit_ask || self.own_close.is_some() || self.install_quitting.is_some(),
            ),
            (Dialog::Editor, self.themes.editor.is_some()),
            (Dialog::Popup, self.theme_popup_open()),
            (
                Dialog::Separator,
                self.separator_at.is_some() || self.separator_edit.is_some(),
            ),
            (Dialog::Quick, self.quick.is_some()),
            (Dialog::Manual, self.manual.is_some()),
            (Dialog::Backup, self.backup_cut.is_some()),
            (Dialog::Master, self.master_ask.is_some()),
            (Dialog::Tool, self.tool_edit.is_some()),
            (
                Dialog::Path,
                self.path_box.is_some() || self.path_dialog.is_some(),
            ),
            (Dialog::Intro, self.intro.is_some()),
        ]
        .into_iter()
        .filter_map(|(dialog, open)| open.then_some(dialog))
        .collect()
    }

    // A global egui Modal would also block the sidebar.
    pub(super) fn show_warning(&mut self, ctx: &egui::Context, rect: egui::Rect) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.warning.escape();
            ctx.request_repaint();
        }
        let Some(step) = self.warning.step else {
            return;
        };
        let main = step == Step::Main;
        let mut action = None;
        egui::Area::new(egui::Id::unique(("mods-warning", step))).order(egui::Order::Foreground)
            .movable(false).pivot(egui::Align2::CENTER_CENTER).fixed_pos(rect.center()).constrain_to(rect)
            .show(ctx, |ui| {
                Frame::window(&ctx.global_style()).inner_margin(16).show(ui, |ui| {
                    ui.set_width((rect.width()-36.0).clamp(1.0, 440.0));
                    egui::ScrollArea::vertical().max_height((rect.height()-110.0).max(24.0)).show(ui, |ui| {
                        match step {
                            Step::Main => {
                                ui.label(RichText::new("The mod manager is not finished yet").size(20.0).strong().color(theme::p().accent_text));
                                ui.add_space(8.0);
                                ui.label("This mod manager is not finished and has issues.");
                                if let Some(line) = suggestion(std::env::consts::OS) { ui.label(line); }
                            }
                            Step::Ask => { ui.label("Skip this warning for good?"); }
                            Step::Confirm => {
                                ui.label("You will not see this warning again. Are you sure? This means you accept that the unfinished mod manager may have issues.");
                                if let Some(e) = &self.warning.error { ui.colored_label(theme::p().bad, e); }
                            }
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        let (a,b) = match step {
                            Step::Main => ("Continue for now", "Skip…"),
                            Step::Ask => ("Skip for good", "Cancel"),
                            Step::Confirm => ("Yes, skip it", "Cancel"),
                        };
                        let first = ui.button(a);
                        let second = ui.button(b);
                        if std::mem::take(&mut self.warning.focus) {
                            if main { first.request_focus(); } else { second.request_focus(); }
                        }
                        if first.clicked() { action = Some(!main); }
                        else if second.clicked() { action = Some(main); }
                    });
                });
            });
        if let Some(advance) = action {
            let mut warning = std::mem::take(&mut self.warning);
            warning.answer(advance, || {
                self.try_set_launcher_key(key(Channel::this()), version())
            });
            self.warning = warning;
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Channel::{Nightly, Stable};

    #[test]
    fn mo2_launch_sources() {
        let start =
            |loaded, args: &[&str]| mo2_start(loaded, args.iter().map(std::ffi::OsString::from));
        assert!(start(false, &["--mo2"]));
        assert!(start(false, &["--other", "--mo2=profile"]));
        assert!(start(true, &[]));
        assert!(!start(false, &["--mo2-other", "mo2", "--other=--mo2"]));
    }

    #[test]
    fn global_gates_suspend_and_resume_the_current_question() {
        for gate in [Dialog::Master, Dialog::Quit, Dialog::Reports] {
            let mut w = Warning::default();
            w.enter(vec![]);
            w.answer(true, || panic!());
            w.answer(true, || panic!());
            w.answer(true, || Err("retry".into()));
            w.focus = false;
            assert!(!w.ready(vec![gate]));
            assert!(w.ready(vec![]));
            assert_eq!(w.step, Some(Step::Confirm));
            assert_eq!(w.error.as_deref(), Some("retry"));
            assert!(w.focus && !w.dismissed);
        }
    }

    #[test]
    fn update_requires_a_payload() {
        assert!(!update_visible(true, false, false));
        assert!(!update_visible(false, true, true));
        assert!(update_visible(true, true, false));
        assert!(update_visible(true, false, true));
    }

    #[test]
    fn first_entry_is_ready_in_the_drop_frame() {
        let mut w = Warning::default();
        assert!(!w.pending());
        w.enter(vec![]);
        assert!(w.pending() && w.ready(vec![]));
        assert_eq!(w.step, Some(Step::Main));
    }

    #[test]
    fn suggestions_are_platform_specific() {
        assert_eq!(
            suggestion("windows"),
            Some("On Windows, Mod Organizer 2 is suggested instead.")
        );
        assert_eq!(
            suggestion("linux"),
            Some("On Linux, Fallout Linux Manager (FOLM) is suggested instead.")
        );
        assert_eq!(suggestion("macos"), None);
    }

    #[test]
    fn exemptions() {
        for (mo2, shot) in [(true, false), (false, true), (false, false)] {
            let mut w = Warning::new("", Stable, "1", mo2, shot);
            w.enter(vec![]);
            assert_eq!(w.pending(), !(mo2 || shot || cfg!(feature = "mobile")));
        }
    }

    #[cfg(not(feature = "mobile"))]
    #[test]
    fn channel_and_build_must_both_match() {
        for (channel, other) in [(Stable, Nightly), (Nightly, Stable)] {
            let text = ini_set("", LAUNCHER, key(channel), "1");
            assert!(Warning::new(&text, channel, "1", false, false).dismissed);
            assert!(!Warning::new(&text, other, "1", false, false).dismissed);
            assert!(!Warning::new(&text, channel, "2", false, false).dismissed);
            let both = ini_set(&text, LAUNCHER, key(other), "2");
            assert!(Warning::new(&both, channel, "1", false, false).dismissed);
            assert!(Warning::new(&both, other, "2", false, false).dismissed);
            for value in ["0", "broken", ""] {
                let reset = ini_set(&both, LAUNCHER, key(channel), value);
                assert!(!Warning::new(&reset, channel, "1", false, false).dismissed);
            }
        }
    }

    #[test]
    fn queue_cancel_escape_and_session() {
        let mut w = Warning::default();
        w.enter(vec![Dialog::Intro]);
        assert!(!w.ready(vec![Dialog::Intro, Dialog::Update]));
        assert!(w.waiting_for(Dialog::Intro));
        assert!(!w.waiting_for(Dialog::Update));
        assert!(w.pending());
        assert!(w.ready(vec![]));
        assert!(w.ready(vec![Dialog::Update]), "new requests wait");
        w.escape();
        for depth in 1..=2 {
            for escape in [false, true] {
                assert_eq!(w.step, Some(Step::Main));
                for i in 0..depth {
                    assert!(std::mem::take(&mut w.focus));
                    w.answer(true, || panic!());
                    assert_eq!(w.step, Some(if i == 0 { Step::Ask } else { Step::Confirm }));
                }
                assert!(std::mem::take(&mut w.focus));
                if escape {
                    w.escape();
                } else {
                    w.answer(false, || panic!());
                }
                assert_eq!(w.step, Some(Step::Main));
                assert!(w.focus);
            }
        }
        w.answer(false, || panic!("session dismissal must not write"));
        w.enter(vec![]);
        assert!(!w.pending());
        let mut restarted = Warning::default();
        restarted.enter(vec![]);
        assert!(restarted.pending());
    }

    #[test]
    fn only_successful_final_confirmation_skips() {
        let mut w = Warning::default();
        w.enter(vec![]);
        w.answer(true, || panic!());
        w.answer(true, || panic!());
        let home = EngineHome::new(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
        std::fs::create_dir(&home.root).unwrap();
        let path = home.config_file();
        let original = "[Launcher]\nNews=0\n";
        std::fs::write(&path, original).unwrap();
        // A directory in place of the backup makes even an elevated write fail.
        let backup = path.with_file_name("NVForever.ini.bak");
        std::fs::create_dir(&backup).unwrap();
        let save = || launch::write_ini(&home, true, |t| ini_set(&t, LAUNCHER, key(Stable), "1"));
        w.answer(true, save);
        assert!(w.error.is_some());
        assert_eq!(w.step, Some(Step::Confirm));
        assert!(!w.dismissed && w.focus);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::remove_dir(backup).unwrap();
        w.answer(true, save);
        let ini = std::fs::read_to_string(path).unwrap();
        std::fs::remove_dir_all(&home.root).unwrap();
        assert_eq!(ini_get(&ini, LAUNCHER, key(Stable)).as_deref(), Some("1"));
        assert!(w.dismissed && !w.pending());
    }
}
