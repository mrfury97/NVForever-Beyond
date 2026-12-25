//! Player-made themes in the launcher (docs/design/launcher-custom-themes.md): the theme
//! dropdown with its way back, the theme editor, the launcher-update popup, and the files.

use super::*;
use super::pictures::{PicAct, PicView, Want};
use crate::custom_theme::{self as custom, Custom, Fit};
use crate::readable;
use crate::theme::{builtin, Field, Palette, THEMES};

/// `[Launcher] ThemeUpdateSeen`: the update popups already shown ([`custom::seen_with`]).
const SEEN_KEY: &str = "ThemeUpdateSeen";
/// The most the dropdown's list of themes takes before it scrolls (points).
const THEME_LIST_HEIGHT: f32 = 200.0;
/// The editor's standing line.
const UPDATES_LINE: &str = "Launcher updates can change how custom themes look.";

/// What the launcher knows of the themes.
#[derive(Default)]
pub(super) struct Themes {
    /// The player's themes, by folder ignoring case.
    customs: Vec<Custom>,
    /// The id in use: a built-in's or `custom:<folder>`.
    in_use: String,
    /// The theme whose update popup was last weighed (it is weighed once per switch).
    weighed: String,
    /// A note for the dropdown's tooltip: a theme that was not found, folders skipped.
    note: Option<String>,
    scanned: bool,
    /// The dropdown was open last frame (it rescans the folder when it opens).
    was_open: bool,
    pub(super) editor: Option<Editor>,
    /// The custom theme (its folder) whose update popup shows.
    popup: Option<String>,
}

/// The theme editor's state: the theme as edited, unsaved until Save & Apply.
pub(super) struct Editor {
    pub(super) draft: Custom,
    /// Its folder on disk; `None` for a theme not saved yet.
    pub(super) saved: Option<String>,
    name: String,
    /// Show: the edits drawn across the launcher.
    pub(super) show: bool,
    hex: HashMap<Field, String>,
    said: Option<(String, bool)>,
    ask: Option<Ask>,
    /// A background picture picked in this edit and not saved yet: a file elsewhere (copied
    /// into the theme on Save) or one in the theme's folder.
    pub(super) pick: Option<Want>,
    /// The picture path box.
    pub(super) path_text: String,
    /// The pictures in the saved theme's folder.
    pub(super) files: Vec<String>,
    /// Test aid: the editor opens scrolled to the Background picture section.
    scroll_to_picture: bool,
}

#[derive(Clone, PartialEq)]
enum Ask {
    SaveAnyway,
    Delete,
    DeleteForever(String),
    SaveForFolder,
}

impl Editor {
    /// The editor on `draft` (`saved`: its folder, for a saved theme). The one way an editor is
    /// made, so the picture state is always set up.
    fn new(draft: Custom, saved: Option<String>) -> Editor {
        let name = draft.name.clone();
        Editor { draft, saved, name, show: false, hex: HashMap::new(), said: None, ask: None, pick: None, path_text: String::new(), files: Vec::new(), scroll_to_picture: false }
    }

    /// The colours the edits give.
    fn palette(&self) -> (Palette, Color32) {
        if self.draft.simple { self.draft.simple_palette() } else { (self.draft.palette, self.draft.palette.bg) }
    }
}

impl App {
    pub(super) fn theme_popup_open(&self) -> bool {
        self.themes.popup.is_some()
    }

    pub(super) fn themes_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|h| custom::dir(&h.root))
    }

    pub(super) fn custom_in_use(&self) -> Option<&Custom> {
        let folder = self.themes.in_use.strip_prefix(custom::PREFIX)?;
        self.themes.customs.iter().find(|c| c.folder == folder)
    }

    /// The built-in the theme in use was made from (itself for a built-in).
    fn base_in_use(&self) -> &'static theme::Theme {
        match self.custom_in_use() {
            Some(c) => builtin(c.based_on),
            None => builtin(&self.themes.in_use),
        }
    }

    pub(super) fn rescan_themes(&mut self, at_start: bool) {
        let (customs, notes) = match self.themes_dir() {
            Some(dir) => custom::scan(&dir, at_start),
            None => (Vec::new(), Vec::new()),
        };
        for n in &notes {
            eprintln!("launcher: {n}");
        }
        if at_start && !notes.is_empty() {
            self.message = Some((notes.join(" "), true));
        }
        self.themes.customs = customs;
        self.themes.scanned = true;
    }

    /// Uses the theme `NVForever.ini` names: a built-in, a custom theme, or Classic with a
    /// lasting note when the named custom theme is not there (the INI is left as it is).
    pub(super) fn resolve_theme(&mut self) {
        if !self.themes.scanned {
            self.rescan_themes(true);
        }
        let id = ini_get(&self.ini_text, LAUNCHER, "Theme").unwrap_or_default();
        self.themes.note = None;
        let (in_use, palette) = match custom::lookup(&self.themes.customs, &id) {
            custom::Lookup::Custom(c) => (c.id(), c.palette),
            custom::Lookup::Builtin(t) => (t.id.to_string(), t.palette),
            custom::Lookup::Missing(folder) => {
                self.themes.note = Some(format!("The theme \"{folder}\" named in NVForever.ini was not found, so Classic is shown."));
                ("classic".to_string(), THEMES[0].palette)
            }
        };
        theme::set_palette(palette);
        self.themes.in_use = in_use;
        if self.themes.weighed != self.themes.in_use {
            self.themes.weighed = self.themes.in_use.clone();
            self.weigh_popup();
        }
    }

    /// The update popup, once per theme per format: the theme in use had colours filled from
    /// its built-in, or fails the readability table where it passed when saved.
    fn weigh_popup(&mut self) {
        let Some(c) = self.custom_in_use() else { return };
        let changed = c.filled || (c.passed && readable::fails(&c.palette));
        let seen = ini_get(&self.ini_text, LAUNCHER, SEEN_KEY).unwrap_or_default();
        if changed && !custom::seen_has(&seen, &c.folder) {
            self.themes.popup = Some(c.folder.clone());
        }
    }

    fn mark_popup_seen(&mut self, folder: &str) {
        let seen = ini_get(&self.ini_text, LAUNCHER, SEEN_KEY).unwrap_or_default();
        self.save_theme_key(SEEN_KEY, &custom::seen_with(&seen, folder));
    }

    /// Switches to the theme `id` and writes it to the INI, as a pick in the dropdown does.
    fn use_theme(&mut self, id: &str) {
        self.save_theme_key("Theme", id);
        self.resolve_theme();
    }

    /// The theme dropdown under the title: the built-ins, the player's themes, Customise… and
    /// Edit…, then the scanlines switch; beside it the way back while a custom theme is in
    /// use. Drawn in the built-in's colours whenever the colours on screen fail the table: a
    /// saved theme or the editor's Show preview.
    pub(super) fn theme_picker(&mut self, ui: &mut egui::Ui) {
        let fallback = readable::fails(&theme::shown()).then(|| match &self.themes.editor {
            Some(ed) => *ed.draft.base(),
            None => self.base_in_use().palette,
        });
        match fallback {
            Some(base) => {
                let ctx = ui.ctx().clone();
                theme::scoped(&ctx, base, || {
                    ui.scope(|ui| {
                        *ui.style_mut() = (*ctx.global_style()).clone();
                        self.theme_picker_inner(ui);
                    });
                });
            }
            None => self.theme_picker_inner(ui),
        }
    }

    fn theme_picker_inner(&mut self, ui: &mut egui::Ui) {
        let editing = self.themes.editor.is_some();
        let current = self.custom_in_use().map(|c| (c.name.clone(), c.based_on));
        let shown = match &current {
            Some((name, _)) => name.clone(),
            None => builtin(&self.themes.in_use).name.to_string(),
        };
        let mut pick: Option<String> = None;
        let mut customise = false;
        let mut edit = false;
        let mut lines = self.scanlines;
        let in_use = self.themes.in_use.clone();
        let customs: Vec<(String, String, String)> = self
            .themes
            .customs
            .iter()
            .map(|c| (c.id(), c.name.clone(), custom_tooltip(c)))
            .collect();
        let mut hover = match &current {
            Some(_) => self.custom_in_use().map(custom_tooltip).unwrap_or_default(),
            None => theme::tooltip(builtin(&in_use)),
        };
        if let Some(n) = &self.themes.note {
            hover = format!("{hover}\n{n}");
        }
        if let Some(n) = self.picture_note() {
            hover = format!("{hover}\n{n}");
        }
        let combo = egui::ComboBox::from_id_salt("theme")
            .selected_text(RichText::new(shown).small())
            .width(130.0)
            // Tall enough for the fixed parts: the theme list scrolls on its own, so Scanlines
            // and Customise… always show however many themes there are.
            .height(600.0)
            .show_ui(ui, |ui| {
                ui.add_enabled_ui(!editing, |ui| {
                    egui::ScrollArea::vertical().id_salt("theme-list").max_height(THEME_LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
                        for t in THEMES {
                            if ui.selectable_label(t.id == in_use, t.name).on_hover_text(theme::tooltip(t)).on_disabled_hover_text("Close the theme editor first.").clicked() {
                                pick = Some(t.id.to_string());
                            }
                        }
                        if !customs.is_empty() {
                            ui.separator();
                        }
                        for (id, name, tip) in &customs {
                            if ui.selectable_label(*id == in_use, name).on_hover_text(tip).on_disabled_hover_text("Close the theme editor first.").clicked() {
                                pick = Some(id.clone());
                            }
                        }
                    });
                });
                ui.separator();
                // The theme's own switch, not the fallback colours'.
                let offered = theme::shown().scanlines;
                ui.add_enabled_ui(offered, |ui| {
                    ui.label(RichText::new("Scanlines").small().color(theme::p().weak)).on_disabled_hover_text("This theme has no scanlines.");
                    ui.horizontal(|ui| {
                        for l in theme::Scanlines::ALL {
                            ui.radio_value(&mut lines, l, l.label()).on_hover_text("Lines across the window, like an old monitor. Text stays as readable.");
                        }
                    });
                });
                ui.separator();
                ui.add_enabled_ui(!editing, |ui| {
                    if ui.selectable_label(false, "Customise…").on_hover_text("Make your own theme from this one: your colours, kept across updates.").on_disabled_hover_text("The theme editor is open.").clicked() {
                        customise = true;
                    }
                    if let Some((name, _)) = &current {
                        if ui.selectable_label(false, format!("Edit {name}…")).on_disabled_hover_text("The theme editor is open.").clicked() {
                            edit = true;
                        }
                    }
                });
            });
        let open = combo.inner.is_some();
        combo.response.on_hover_text(hover);
        if let Some((_, based_on)) = &current {
            let back = builtin(based_on);
            if ui
                .add_enabled(!editing, egui::Button::new(RichText::new("Reset").small()).small())
                .on_hover_text(format!("Back to {}", back.name))
                .on_disabled_hover_text("Close the theme editor first.")
                .clicked()
            {
                pick = Some(back.id.to_string());
            }
        }
        // Opening the dropdown reads the themes folder again, and the theme in use from it, so a
        // theme.json edited by hand shows without a restart.
        if open && !self.themes.was_open {
            self.rescan_themes(false);
            self.resolve_theme();
            self.pictures.recheck();
        }
        self.themes.was_open = open;
        if let Some(id) = pick.filter(|id| *id != in_use) {
            self.use_theme(&id);
        }
        if customise {
            self.open_editor(false);
        } else if edit {
            self.open_editor(true);
        }
        if lines != self.scanlines {
            self.scanlines = lines;
            self.save_theme_key("Scanlines", lines.ini());
        }
    }

    /// Opens the editor on the custom theme in use (`edit`) or on a new theme made from the
    /// theme in use.
    pub(super) fn open_editor(&mut self, edit: bool) {
        let in_use = self.custom_in_use().cloned();
        let (draft, saved) = match (edit, in_use) {
            (true, Some(c)) => {
                let folder = c.folder.clone();
                (c, Some(folder))
            }
            (_, from) => {
                let base = self.base_in_use();
                let taken: Vec<&str> = self.themes.customs.iter().map(|c| c.folder.as_str()).collect();
                let name = custom::suggest_name(base.name, &taken);
                let mut d = match from {
                    Some(c) => Custom { folder: String::new(), name: name.clone(), filled: false, ..c },
                    None => Custom::new(&name, base.id, base.palette),
                };
                d.name = name;
                (d, None)
            }
        };
        // Customise from a theme with a picture copies the picture too: read again from that
        // theme's folder and written into the new one on Save.
        let source = match (&saved, self.themes_dir(), self.custom_in_use()) {
            (None, Some(dir), Some(c)) => match super::pictures::in_folder(&dir, c) {
                Some(Ok(w)) => Some(w),
                _ => None,
            },
            _ => None,
        };
        let mut ed = Editor::new(draft, saved);
        if let Some(Want::InFolder(p)) = source {
            if let Some(pic) = ed.draft.picture.as_mut() {
                pic.0.insert("file".into(), "".into());
                pic.0.insert("copied".into(), false.into());
            }
            ed.pick = Some(Want::Picked(p));
        }
        self.themes.editor = Some(ed);
        self.refresh_picture_list();
    }

    fn close_editor(&mut self) {
        theme::set_preview(None);
        self.themes.editor = None;
    }

    /// Files dropped while the editor is open go to it, never to the mod installer: the first
    /// picture becomes the draft's background picture (Simple mode switches to Advanced to show
    /// it), anything else gets a line.
    pub(super) fn drop_on_editor(&mut self, ctx: &egui::Context) -> bool {
        if self.themes.editor.is_none() {
            return false;
        }
        // A file dropped without a path (an empty one) happens only on the web build.
        let dropped: Vec<Option<PathBuf>> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
        if dropped.iter().any(Option::is_none) && dropped.iter().all(Option::is_none) {
            self.editor_said(crate::theme_picture::Reason::NoPath.text(), true);
            return true;
        }
        let paths: Vec<PathBuf> = dropped.into_iter().flatten().collect();
        let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let (first, line) = custom::drop_route(&refs, Path::is_file);
        let mut said: Vec<&str> = Vec::new();
        if let Some(i) = first {
            if let Some(ed) = self.themes.editor.as_mut().filter(|e| e.draft.simple) {
                ed.draft.simple = false;
                said.push("Switched to Advanced to use the picture.");
            }
            self.use_picture(paths[i].clone());
        }
        said.extend(line);
        if let Some(ed) = self.themes.editor.as_mut() {
            ed.said = (!said.is_empty()).then(|| (said.join(" "), false));
        }
        true
    }

    /// The editor window, drawn in its base built-in's colours whatever the edits make of the
    /// rest of the launcher.
    pub(super) fn theme_editor_window(&mut self, ctx: &egui::Context) {
        let Some(ed) = self.themes.editor.as_mut() else { return };
        if ed.draft.simple {
            ed.draft.palette = ed.draft.simple_palette().0;
        }
        let (palette, used_bg) = ed.palette();
        theme::set_preview(ed.show.then_some(palette));
        let base = *ed.draft.base();
        let fit = ed.draft.picture.as_ref().map_or(Fit::Cover, |p| p.fit().0);
        let pv = self.pictures.view(&palette, fit);
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let mut act = None;
        theme::scoped(ctx, base, || {
            let mut open = true;
            egui::Window::new("Theme editor")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(580.0)
                .default_height(560.0)
                .show(ctx, |ui| act = editor_ui(ui, ed, &palette, used_bg, &pv));
            if !open {
                act = Some(Act::Close);
            }
        });
        if let Some(a) = act {
            self.editor_act(a);
        }
    }

    fn editor_act(&mut self, act: Act) {
        match act {
            Act::Close => self.close_editor(),
            Act::Save { anyway } => {
                let _ = self.save_draft(anyway);
            }
            Act::Delete { forever } => self.delete_draft(forever),
            Act::Picture(p) => self.picture_act(p),
            Act::OpenFolder => {
                let saved = self.themes.editor.as_ref().and_then(|e| e.saved.clone());
                match (saved, self.themes_dir()) {
                    (Some(folder), Some(dir)) => launch::open_folder(&dir.join(folder)),
                    (None, Some(dir)) if self.save_draft(false) => {
                        if let Some(folder) = self.themes.editor.as_ref().and_then(|e| e.saved.clone()) {
                            launch::open_folder(&dir.join(folder));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Save & Apply: the folder renamed if the name changed, the theme written, then the INI.
    /// A failed INI write gives the folder its old name back.
    fn save_draft(&mut self, anyway: bool) -> bool {
        let Some(dir) = self.themes_dir() else {
            self.editor_said("There is no NVForever folder to save the theme in.", true);
            return false;
        };
        let game = self.game();
        let Some(ed) = self.themes.editor.as_mut() else { return false };
        let taken: Vec<&str> = self.themes.customs.iter().map(|c| c.folder.as_str()).filter(|f| Some(*f) != ed.saved.as_deref()).collect();
        let folder = match custom::check_name(&ed.name, &taken) {
            Ok(f) => f,
            Err(e) => {
                ed.said = Some((e, true));
                return false;
            }
        };
        // A picture picked in this edit must have loaded: a damaged file is never saved. An
        // untouched saved picture is written back as it is, whatever its state.
        let mut new_picture: Option<(Arc<Vec<u8>>, &'static str)> = None;
        if let Some(pick) = &ed.pick {
            use super::pictures::Load;
            let refused = match (self.pictures.draft.load, &self.pictures.draft.bytes) {
                (Load::Failed(r), _) => Some(format!("Background picture not usable. {} Remove it or pick another.", r.text())),
                (Load::Ready, Some(b)) if matches!(pick, Want::Picked(_)) => match super::pictures::ext_of(b) {
                    Some(ext) => {
                        new_picture = Some((b.clone(), ext));
                        None
                    }
                    None => Some(format!("Background picture not usable. {} Remove it or pick another.", crate::theme_picture::Reason::NotPicture.text())),
                },
                (Load::Ready, _) if matches!(pick, Want::InFolder(_)) => None,
                _ => Some("Loading the picture…".to_string()),
            };
            if let Some(line) = refused {
                // Simple mode has no Remove: switch so it is on screen.
                let line = if ed.draft.simple && line != "Loading the picture…" {
                    ed.draft.simple = false;
                    format!("{line} Switched to Advanced.")
                } else {
                    line
                };
                ed.said = Some((line, true));
                return false;
            }
        }
        let (palette, _) = ed.palette();
        let fails = readable::fails(&palette);
        if fails && !anyway {
            ed.ask = Some(Ask::SaveAnyway);
            return false;
        }
        if let Err(e) = guard_both(&dir.join(&folder), game.as_ref()) {
            ed.said = Some((e, true));
            return false;
        }
        #[cfg(windows)]
        if let Some(o) = ed.saved.as_ref().filter(|o| **o != folder) {
            if self.pictures.reading_under(&dir.join(o)) {
                ed.said = Some((crate::theme_picture::Reason::StillReading.text().into(), true));
                return false;
            }
        }
        let before = ed.saved.as_ref().and_then(|o| self.themes.customs.iter().find(|c| c.folder == *o)).cloned();
        let mut t = ed.draft.clone();
        t.name = ed.name.trim().to_string();
        t.palette = palette;
        t.passed = !fails;
        t.filled = false;
        t.version = custom::FORMAT;
        t.folder = folder.clone();
        let old = ed.saved.clone();
        let renamed = match &old {
            Some(o) if *o != folder => match custom::rename(&dir, o, &folder) {
                Ok(()) => Some(o.clone()),
                Err(e) => {
                    ed.said = Some((format!("The theme's folder could not be renamed: {e}"), true));
                    return false;
                }
            },
            _ => None,
        };
        let undo = |dir: &Path| {
            if let Some(o) = &renamed {
                let _ = custom::rename(dir, &folder, o);
            }
        };
        let picture = new_picture.as_ref().map(|(b, ext)| custom::NewPicture { bytes: b, ext });
        if let Err(e) = custom::save_with(&dir, &mut t, picture) {
            undo(&dir);
            ed.said = Some((format!("The theme was not saved: {e}"), true));
            return false;
        }
        let id = t.id();
        if let Err(e) = self.write_ini(|s| ini_set(&s, LAUNCHER, "Theme", &id)) {
            undo(&dir);
            self.editor_said(&format!("The theme was saved, but NVForever.ini could not be written: {e}"), true);
            return false;
        }
        self.ini_text = ini_set(&self.ini_text, LAUNCHER, "Theme", &id);
        // The picture the theme had, if the launcher copied it and it is no longer named, goes
        // to the bin (a file the player placed is never touched).
        let now = t.picture.as_ref().and_then(|p| p.file()).map(str::to_string);
        if let Some(old) = before.as_ref().and_then(custom::deletable_picture).filter(|o| Some(o) != now.as_ref()) {
            let file = dir.join(&folder).join(&old);
            if let Err(e) = trash::delete(&file) {
                eprintln!("launcher: the old picture {} stays: {e}", file.display());
            }
        }
        let drawn = super::pictures::in_folder(&dir, &t).and_then(Result::ok).map(|w| match w {
            Want::InFolder(p) | Want::Picked(p) => p,
        });
        self.pictures.promote(drawn);
        if let Some(ed) = self.themes.editor.as_mut() {
            ed.pick = None;
            ed.draft = t;
            ed.saved = Some(folder);
            ed.show = false;
            ed.said = Some(("Saved and in use.".into(), false));
        }
        self.refresh_picture_list();
        theme::set_preview(None);
        self.rescan_themes(false);
        // A save is the player's word on how it looks: no update popup for it.
        self.themes.weighed = id;
        self.resolve_theme();
        true
    }

    pub(super) fn editor_said(&mut self, line: &str, bad: bool) {
        match self.themes.editor.as_mut() {
            Some(ed) => ed.said = Some((line.to_string(), bad)),
            None => self.message = Some((line.to_string(), bad)),
        }
    }

    /// Deletes the edited theme: the theme in use switches to its built-in first, then the
    /// folder goes to the system's bin (or, after a second ask, away for good).
    fn delete_draft(&mut self, forever: bool) {
        let Some(dir) = self.themes_dir() else { return };
        let Some((folder, based_on)) = self.themes.editor.as_ref().and_then(|e| e.saved.clone().map(|s| (s, e.draft.based_on))) else {
            self.close_editor();
            return;
        };
        let path = dir.join(&folder);
        if let Err(e) = guard_both(&path, self.game().as_ref()) {
            self.editor_said(&e, true);
            return;
        }
        // Windows cannot bin a folder with a file open in it.
        #[cfg(windows)]
        if self.pictures.reading_under(&path) {
            self.editor_said(crate::theme_picture::Reason::StillReading.text(), true);
            return;
        }
        if self.themes.in_use == format!("{}{folder}", custom::PREFIX) {
            self.use_theme(based_on);
        }
        let gone = if forever { std::fs::remove_dir_all(&path).map_err(|e| e.to_string()) } else { trash::delete(&path).map_err(|e| e.to_string()) };
        match gone {
            Ok(()) => {
                self.close_editor();
                self.rescan_themes(false);
                self.message = Some(("The theme was deleted.".into(), false));
            }
            Err(e) if !forever => {
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.ask = Some(Ask::DeleteForever(e));
                }
            }
            Err(e) => self.editor_said(&format!("The theme was not deleted: {e}"), true),
        }
    }

    /// The launcher-update popup for the custom theme in use.
    pub(super) fn theme_popup_window(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.themes.popup.clone() else { return };
        let Some(c) = self.themes.customs.iter().find(|c| c.folder == folder).cloned() else {
            self.themes.popup = None;
            return;
        };
        let back = builtin(c.based_on);
        let mut choice = None;
        theme::scoped(ctx, back.palette, || {
            egui::Window::new("Your theme")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(format!("This launcher update changed how custom themes are drawn. {} may not look right.", c.name));
                    ui.horizontal(|ui| {
                        if ui.button(format!("Switch to {}", back.name)).on_hover_text("Your theme is kept; pick it again from the dropdown.").clicked() {
                            choice = Some(0);
                        }
                        if ui.button("Open the editor").clicked() {
                            choice = Some(1);
                        }
                        if ui.button("Keep it").clicked() {
                            choice = Some(2);
                        }
                    });
                });
        });
        let Some(choice) = choice else { return };
        self.themes.popup = None;
        self.mark_popup_seen(&folder);
        if choice < 2 {
            self.use_theme(back.id);
        }
        if choice == 1 {
            let mut draft = c.clone();
            draft.filled = false;
            self.themes.editor = Some(Editor::new(draft, Some(folder)));
            self.refresh_picture_list();
        }
    }

    /// Test aid: `NVF_LAUNCHER_OPEN=theme-editor` opens the editor (on the custom theme in use,
    /// else a new one), `theme-editor-picture` the same scrolled to the Background picture
    /// section, and `theme-popup` the update popup for the custom theme in use, for screenshots
    /// (`NVF_LAUNCHER_SHOT`).
    pub(super) fn theme_test_open(&mut self) {
        match std::env::var("NVF_LAUNCHER_OPEN").as_deref() {
            Ok(which @ ("theme-editor" | "theme-editor-picture")) => {
                let edit = self.custom_in_use().is_some();
                self.open_editor(edit);
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.show = true;
                    ed.scroll_to_picture = which == "theme-editor-picture";
                }
            }
            Ok("theme-popup") => self.themes.popup = self.custom_in_use().map(|c| c.folder.clone()),
            _ => {}
        }
    }
}

/// `guard_write` on the path as given and on its real path (a theme folder that is a link or a
/// junction into the game folder is refused): `guard_write` compares paths as text, and Windows'
/// real paths start `\\?\`, which is taken off. A path not made yet is checked through its
/// nearest existing folder.
fn guard_both(path: &Path, game: Option<&GameInstall>) -> Result<(), String> {
    guard_write(path, game).map_err(|e| e.to_string())?;
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(|n| n.to_os_string()) else { return Ok(()) };
        rest.push(name);
        if !existing.pop() {
            return Ok(());
        }
    }
    let Ok(real) = std::fs::canonicalize(&existing) else { return Ok(()) };
    let text = real.to_string_lossy();
    let mut real = match text.strip_prefix(r"\\?\") {
        Some(t) => PathBuf::from(t),
        None => real.clone(),
    };
    for n in rest.into_iter().rev() {
        real.push(n);
    }
    guard_write(&real, game).map_err(|e| e.to_string())
}

fn custom_tooltip(c: &Custom) -> String {
    let made = format!("Your theme, made from {}.", builtin(c.based_on).name);
    if c.author.is_empty() { made } else { format!("{made} Theme by {}", c.author) }
}

/// What a press in the editor asks of the App.
enum Act {
    Close,
    Save { anyway: bool },
    Delete { forever: bool },
    OpenFolder,
    Picture(PicAct),
}

/// The editor's contents. `palette` is what the edits give, `used_bg` the Background Simple
/// mode used.
fn editor_ui(ui: &mut egui::Ui, ed: &mut Editor, palette: &Palette, used_bg: Color32, pv: &PicView) -> Option<Act> {
    let mut act = None;
    let base = builtin(ed.draft.based_on);
    let misses = readable::misses(palette);
    if let Some(ask) = ed.ask.clone() {
        let (line, yes) = match &ask {
            Ask::SaveAnyway => ("Text is hard to read. Save anyway?".to_string(), "Save anyway"),
            Ask::Delete => (format!("Delete {}? It goes to the system's bin.", ed.name.trim()), "Delete"),
            Ask::DeleteForever(e) => (format!("The bin did not take it ({e}). Delete it for good?"), "Delete for good"),
            Ask::SaveForFolder => ("Save the theme to make its folder?".to_string(), "Save"),
        };
        ui.label(RichText::new(line).strong());
        ui.horizontal(|ui| {
            if ui.button(yes).clicked() {
                act = Some(match ask {
                    Ask::SaveAnyway => Act::Save { anyway: true },
                    Ask::Delete => Act::Delete { forever: false },
                    Ask::DeleteForever(_) => Act::Delete { forever: true },
                    Ask::SaveForFolder => Act::OpenFolder,
                });
                ed.ask = None;
            }
            if ui.button("Cancel").clicked() {
                ed.ask = None;
            }
        });
        ui.separator();
    }
    egui::Grid::new("theme-names").num_columns(2).show(ui, |ui| {
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut ed.name).char_limit(custom::MAX_NAME).desired_width(240.0));
        ui.end_row();
        ui.label("Author");
        ui.add(egui::TextEdit::singleline(&mut ed.draft.author).char_limit(custom::MAX_AUTHOR).desired_width(240.0).hint_text("optional"));
        ui.end_row();
    });
    ui.label(RichText::new(format!("Made from {}. {UPDATES_LINE}", base.name)).small().color(theme::p().weak));
    ui.horizontal(|ui| {
        ui.radio_value(&mut ed.draft.simple, true, "Simple").on_hover_text("Pick a background and an accent; the rest is worked out to stay readable.");
        ui.radio_value(&mut ed.draft.simple, false, "Advanced").on_hover_text("Every colour and the look switches.");
    });
    ui.separator();
    let hard: Vec<&readable::Miss> = misses.iter().filter(|m| m.hard).collect();
    egui::ScrollArea::vertical().max_height(ui.available_height() - 120.0).auto_shrink([false, true]).show(ui, |ui| {
        if ed.draft.simple {
            egui::Grid::new("theme-simple").num_columns(2).show(ui, |ui| {
                ui.label("Background");
                ui.horizontal(|ui| {
                    colour_button(ui, &mut ed.draft.background);
                    if used_bg != ed.draft.background {
                        ui.label(RichText::new(format!("{} used, adjusted for readability", custom::hex(used_bg))).small().color(theme::p().weak));
                    }
                });
                ui.end_row();
                ui.label("Accent");
                colour_button(ui, &mut ed.draft.accent);
                ui.end_row();
            });
            let gone: Vec<&str> = ed.draft.hand_picked.iter().filter(|f| hard.iter().any(|m| m.fg == **f || m.bg == **f)).map(|f| f.label()).collect();
            if !gone.is_empty() {
                ui.label(RichText::new(format!("Colours you picked by hand are now hard to read: {}. Reset beside each in Advanced works it out again.", gone.join(", "))).small().color(theme::p().bad));
            }
            if ed.pick.is_some() || ed.draft.picture.is_some() || ed.draft.extra.contains_key("picture") {
                ui.label(RichText::new("This theme has a background picture (Advanced).").small().color(theme::p().weak));
            }
        } else {
            egui::Grid::new("theme-advanced").num_columns(4).striped(true).show(ui, |ui| {
                for f in Field::ALL {
                    ui.label(f.label());
                    let mut c = ed.draft.palette.get(f);
                    let before = c;
                    colour_button(ui, &mut c);
                    let text = ed.hex.entry(f).or_insert_with(|| custom::hex(before));
                    // A fixed size: a grid cell would squeeze the box below "#RRGGBB".
                    let r = ui.add_sized([84.0, 22.0], egui::TextEdit::singleline(text).char_limit(7).font(egui::TextStyle::Monospace));
                    if r.changed() {
                        if let Some(parsed) = custom::parse_hex(text) {
                            c = parsed;
                        }
                    }
                    if !r.has_focus() && custom::parse_hex(text) != Some(c) {
                        *text = custom::hex(c);
                    }
                    if c != before {
                        ed.draft.palette.set(f, c);
                        ed.draft.hand_picked.insert(f);
                    }
                    ui.horizontal(|ui| {
                        let picked = ed.draft.hand_picked.contains(&f);
                        if ui.add_enabled(picked, egui::Button::new("Reset").small()).on_hover_text("Work this colour out again from the background and accent").clicked() {
                            ed.draft.hand_picked.remove(&f);
                            let derived = ed.draft.simple_palette().0.get(f);
                            ed.draft.palette.set(f, derived);
                            ed.hex.insert(f, custom::hex(derived));
                        }
                        let mine: Vec<String> = misses.iter().filter(|m| m.fg == f || m.bg == f).map(|m| m.line()).collect();
                        if !mine.is_empty() {
                            let hard = misses.iter().any(|m| m.hard && (m.fg == f || m.bg == f));
                            let (word, colour) = if hard { ("Hard to read", theme::p().bad) } else { ("Dim", theme::p().weak) };
                            ui.label(RichText::new(word).small().color(colour)).on_hover_text(mine.join("\n"));
                        }
                    });
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Corners");
                ui.add(egui::Slider::new(&mut ed.draft.palette.corner, 0..=custom::MAX_CORNER));
            });
            ui.checkbox(&mut ed.draft.palette.upper_headings, "Headings in capitals");
            ui.checkbox(&mut ed.draft.palette.glow, "Glow around the open page");
            ui.checkbox(&mut ed.draft.palette.scanlines, "Offer scanlines");
            ui.add_space(6.0);
            ui.separator();
            let title = ui.label(RichText::new("Background picture").strong());
            if std::mem::take(&mut ed.scroll_to_picture) {
                title.scroll_to_me(Some(egui::Align::TOP));
            }
            if let Some(p) = picture_section(ui, ed, pv) {
                act = Some(Act::Picture(p));
            }
        }
    });
    ui.separator();
    if hard.is_empty() {
        let warn = misses.len();
        if warn > 0 {
            ui.label(RichText::new(format!("Readable. {warn} dim colour{} could stand out more.", if warn == 1 { "" } else { "s" })).small().color(theme::p().weak))
                .on_hover_text(misses.iter().map(|m| m.line()).collect::<Vec<_>>().join("\n"));
        }
    } else {
        ui.label(RichText::new(format!("{} pair{} of colours hard to read.", hard.len(), if hard.len() == 1 { " is" } else { "s are" })).small().color(theme::p().bad))
            .on_hover_text(hard.iter().map(|m| m.line()).collect::<Vec<_>>().join("\n"));
    }
    if let Some((line, bad)) = &ed.said {
        ui.label(RichText::new(line).small().color(if *bad { theme::p().bad } else { theme::p().good }));
    }
    ui.horizontal_wrapped(|ui| {
        ui.toggle_value(&mut ed.show, "Show").on_hover_text("Draw these colours across the launcher while you edit");
        if ui.button(RichText::new("Save & Apply").strong()).clicked() {
            act = Some(Act::Save { anyway: false });
        }
        if ui.button(format!("Revert to {}", base.name)).on_hover_text("Put back the built-in's colours and look; nothing is saved until Save & Apply").clicked() {
            ed.draft.palette = base.palette;
            ed.draft.background = base.palette.bg;
            ed.draft.accent = base.palette.gold;
            ed.draft.hand_picked.clear();
            ed.hex.clear();
        }
        if ui.button("Open this theme's folder").clicked() {
            if ed.saved.is_some() {
                act = Some(Act::OpenFolder);
            } else {
                ed.ask = Some(Ask::SaveForFolder);
            }
        }
        if ed.saved.is_some() && ui.button("Delete").clicked() {
            ed.ask = Some(Ask::Delete);
        }
    });
    act
}

/// The editor's Background picture section (Advanced mode).
fn picture_section(ui: &mut egui::Ui, ed: &mut Editor, pv: &PicView) -> Option<PicAct> {
    use super::pictures::Load;
    let mut out = None;
    let weak = theme::p().weak;
    let has = ed.pick.is_some() || ed.draft.picture.is_some() || ed.draft.extra.contains_key("picture");
    if has {
        ui.horizontal(|ui| {
            match (&pv.thumb, pv.load) {
                (Some(t), _) => {
                    let [w, h] = t.size();
                    let k = 160.0 / w.max(h).max(1) as f32;
                    ui.image((t.id(), Vec2::new(w as f32 * k, h as f32 * k)));
                }
                (None, Load::Loading) => {
                    ui.label(RichText::new("Loading…").small().color(weak));
                }
                _ => {}
            }
            if let Some(r) = pv.reason {
                ui.label(RichText::new(format!("Background picture not shown. {}", r.text())).small().color(theme::p().bad));
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        #[cfg(windows)]
        if ui.button("Choose…").clicked() {
            out = Some(PicAct::Choose);
        }
        ui.add(egui::TextEdit::singleline(&mut ed.path_text).hint_text("The picture's full path").desired_width(240.0));
        if ui.button("Use").on_hover_text("PNG, JPEG or WebP; iPhone HEIC photos need converting").clicked() {
            out = Some(PicAct::Typed);
        }
        if ui.add_enabled(has, egui::Button::new("Remove")).clicked() {
            out = Some(PicAct::Remove);
        }
    });
    if ed.saved.is_some() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("In this theme's folder:").small().color(weak));
            let current = ed.draft.picture.as_ref().and_then(|p| p.file()).map(str::to_string);
            for f in &ed.files {
                if ui.selectable_label(current.as_deref() == Some(f.as_str()) && matches!(ed.pick, None | Some(Want::InFolder(_))), RichText::new(f).small()).clicked() {
                    out = Some(PicAct::List(f.clone()));
                }
            }
            if ui.button(RichText::new("Refresh").small()).on_hover_text("Read the folder again and load the picture again").clicked() {
                out = Some(PicAct::Refresh);
            }
        });
    }
    if let Some(p) = ed.draft.picture.as_mut() {
        let (fit, known) = p.fit();
        ui.horizontal(|ui| {
            ui.label("Fit");
            for f in Fit::ALL {
                if ui.radio(known && fit == f, f.label()).clicked() {
                    p.set_fit(f);
                }
            }
            if !known {
                ui.label(RichText::new("Drawn as Cover.").small().color(weak));
            }
        });
        let least = readable::least_percent(pv.floor.alpha);
        let mut shown = readable::effective_percent(p.request(), pv.floor.alpha);
        ui.horizontal(|ui| {
            ui.label("Panel opacity");
            let open = least < 100 && !pv.floor.unreadable;
            if ui.add_enabled(open, egui::Slider::new(&mut shown, least.min(100)..=100).suffix(" %")).changed() {
                p.set_request(shown);
            }
        });
        let line = if pv.floor.unreadable {
            crate::theme_picture::Reason::Hidden.text().to_string()
        } else if least >= 100 {
            crate::theme_picture::Reason::Solid.text().to_string()
        } else {
            format!("Lower than {least} % makes text hard to read.")
        };
        ui.label(RichText::new(line).small().color(weak));
    }
    ui.label(RichText::new("Use your own pictures; don't use or share the game's art.").small().color(weak));
    out
}

/// An opaque colour picker.
fn colour_button(ui: &mut egui::Ui, c: &mut Color32) {
    let mut rgb = [c.r(), c.g(), c.b()];
    if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
        *c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    }
}
