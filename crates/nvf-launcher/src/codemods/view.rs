use super::{
    developer,
    install::{self, Local, Receipt},
    needs,
    UNREADABLE, *,
};
use crate::theme;
use eframe::egui::{self, RichText};
use fnv_install::EngineHome;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

mod sources;
mod store;
mod toggle;
use sources::saved_catalog;
use store::badge;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Browse,
    Installed,
}

#[derive(Default)]
pub(crate) struct Browser {
    sources: Vec<Repo>,
    catalogs: Vec<(Repo, Result<Catalog, String>)>,
    local: Option<Local>,
    refresh: Option<Receiver<Fetched>>,
    /// The sources switched off: not fetched, and their mods are not in Browse.
    off: Vec<Repo>,
    /// Sources shown from their last saved catalog, because the fetch failed.
    offline: Vec<(Repo, Offline)>,
    /// The Manage sources panel.
    panel: Option<Panel>,
    /// Screenshot aid: the source whose removal prompt opens once the installed mods are read.
    remove_aid: Option<Repo>,
    removal: Option<Removal>,
    operation: Option<Receiver<Result<Done, String>>>,
    /// A game or benchmark the launcher started runs; shared with the worker thread.
    running: Arc<AtomicBool>,
    /// That game was started with Developer mode, so it can refresh code mods.
    started_developer: Arc<AtomicBool>,
    /// Screenshot aid: as if the game ran.
    aid_running: bool,
    /// The on/off button pressed this frame: the mod and whether to turn it on.
    asked: Option<(String, bool)>,
    prompt: Option<toggle::Prompt>,
    /// The mod an update turned off for new permissions, offered for review.
    review: Option<String>,
    ini_changed: bool,
    ready: bool,
    note: Option<(String, bool)>,
    confirmation: Option<Confirm>,
    search: String,
    source_filter: Option<Repo>,
    tier_filter: Option<Tier>,
    permission_filter: Option<&'static str>,
    state_filter: StatusFilter,
    sort: SortBy,
    /// List a third party's mods whose ID an official mod also uses.
    show_copies: bool,
    /// The tier and permission filters are open.
    more_filters: bool,
    tab: Tab,
    /// The mod whose details replace the grid.
    selected: Option<(Repo, String)>,
    /// The card Back returns the focus to, and whether it has asked for it.
    back_to: Option<((Repo, String), bool)>,
    /// Screenshot aid: the mod whose details open once a source lists it.
    open_id: Option<String>,
    rollback: Option<String>,
    developer: developer::Options,
    developer_popup: Option<DeveloperPopup>,
}

/// The developer options being edited; nothing is stored until OK.
struct DeveloperPopup {
    draft: developer::Options,
    /// Opened by ticking "Developer mode": OK turns it on.
    first: bool,
    /// Waiting for the key to set.
    listening: bool,
    /// F8, the panel's own key, was just pressed for it.
    refused_f8: bool,
}

/// The filter row's fixed widths, so it stays one row in the smallest window.
const SOURCE_WIDTH: f32 = 130.0;
const STATUS_WIDTH: f32 = 140.0;
const SORT_WIDTH: f32 = 116.0;

/// A combo box exactly `width` wide, its selected text cut with an ellipsis.
fn filter_combo(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    selected: String,
    menu: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    // As tall as the buttons beside it, or the theme's padding makes the row step down.
    let text = ui.text_style_height(&egui::TextStyle::Button);
    let height = (text + 2.0 * ui.spacing().button_padding.y).max(ui.spacing().interact_size.y);
    let size = egui::vec2(width, height);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .truncate()
            .selected_text(selected)
            .show_ui(ui, menu)
            .response
    })
    .inner
}

/// The order of the cards; official mods come first in both.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum SortBy {
    #[default]
    Name,
    Source,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum StatusFilter {
    #[default]
    All,
    Compatible,
    Incompatible,
    Installed,
    UpdateAvailable,
}

/// What the worker thread did.
struct Done {
    note: String,
    review: Option<String>,
    /// The list of sources changed: read it and the catalogs again.
    sources_changed: bool,
}

/// One source's fetch: its catalog or the error, and the saved copy shown in its place.
/// The last is why the catalog just read could not be kept, if it could not.
type Fetched = (Repo, Result<Catalog, String>, Option<Offline>, Option<String>);

/// A fetch's outcome as the page keeps it: a catalog just read is saved for later; a failed
/// fetch is shown from the saved copy when there is a readable one, with why and its date.
fn fetched(home: &EngineHome, repo: Repo, result: Result<(Catalog, Vec<u8>), String>) -> Fetched {
    match result {
        Ok((catalog, index)) => {
            // Kept for when a fetch fails; the page says when it could not be.
            let kept = install::save_catalog(home, &repo, &index, &install::today()).err();
            let kept = kept.map(|e| format!("Could not keep a copy of {}'s catalog: {e}", repo.0));
            (repo, Ok(catalog), None, kept)
        }
        Err(error) => match saved_catalog(home, &repo) {
            Some((catalog, date)) => (repo, Ok(catalog), Some(Offline { date, error }), None),
            None => (repo, Err(error), None, None),
        },
    }
}

/// Why a source shows its last saved catalog.
struct Offline {
    /// The day the copy was fetched.
    date: String,
    error: String,
}

/// What Check read of a repository.
struct Checked {
    repo: Repo,
    catalog: Catalog,
    index: Vec<u8>,
}

/// The Manage sources panel and its Add part.
#[derive(Default)]
struct Panel {
    input: String,
    /// The repository being checked, with what was typed for it.
    checking: Option<(String, Receiver<Result<Checked, String>>)>,
    /// The last Check, with what was typed for it: Add waits for the same text.
    checked: Option<(String, Result<Checked, String>)>,
    /// Opened by a link: nothing is fetched until Check.
    from_link: bool,
    /// Screenshot aid: press Check on the first frame.
    check_now: bool,
}

/// Removing a source: its installed mods, and what to do with them.
struct Removal {
    repo: Repo,
    mods: Vec<(String, Receipt)>,
}

enum Confirm {
    Uninstall(String, Receipt),
}

enum Action {
    Install {
        repo: Repo,
        id: String,
        release: Box<Release>,
        installed: Option<Receipt>,
        pin: bool,
    },
    Pin(String, Receipt, bool),
    /// With the mods that need it, which are turned off first.
    Uninstall(String, Receipt, Vec<String>),
    /// Remove a source; with `remove_mods` its installed mods go first, and the mods that
    /// need them are turned off.
    RemoveSource {
        repo: Repo,
        mods: Vec<(String, Receipt)>,
        remove_mods: bool,
        dependents: Vec<String>,
    },
}

fn updateable(repo: &Repo, entry: &Entry, installed: Option<&Receipt>) -> bool {
    installed.is_some_and(|r| {
        r.repo.matches(repo)
            && !r.pinned
            && entry.current.compatible()
            && version::compare(&entry.current.info.version, &r.version).is_some_and(|o| o.is_gt())
    })
}

impl Browser {
    pub(crate) fn from_cli(value: Result<String, String>) -> Self {
        match value.and_then(Repo::try_from) {
            Ok(repo) => Self {
                panel: Some(Panel {
                    input: repo.0,
                    from_link: true,
                    ..Panel::default()
                }),
                ..Self::default()
            },
            Err(error) => Self {
                note: Some((error, true)),
                ..Self::default()
            },
        }
    }

    pub(crate) fn can_receive_cli(&self) -> bool {
        self.confirmation.is_none()
            && self.operation.is_none()
            && self.panel.is_none()
            && self.removal.is_none()
    }

    pub(crate) fn receive_cli(&mut self, repo: String) {
        let next = Self::from_cli(Ok(repo));
        if next.panel.is_some() {
            self.panel = next.panel;
        } else {
            self.note = next.note;
        }
    }

    pub(crate) fn open(&mut self) {
        // Re-read the plugin list and installed mods when returning to the page.
        self.local = None;
    }

    fn set_developer_mode(&mut self, home: &EngineHome, on: bool) {
        if on && !self.developer.seen {
            self.open_developer_options(true);
            return;
        }
        let mut next = self.developer.clone();
        next.mode = on;
        self.store_developer(home, next);
    }

    fn open_developer_options(&mut self, first: bool) {
        self.developer_popup = Some(DeveloperPopup {
            draft: self.developer.clone(),
            first,
            listening: false,
            refused_f8: false,
        });
    }

    fn close_developer_options(&mut self, home: &EngineHome, accept: bool) {
        let Some(popup) = self.developer_popup.take() else {
            return;
        };
        if !accept {
            return;
        }
        let mut next = popup.draft;
        next.seen = true;
        next.mode |= popup.first;
        self.store_developer(home, next);
    }

    fn store_developer(&mut self, home: &EngineHome, next: developer::Options) {
        match developer::write(home, &next) {
            Ok(()) => self.developer = next,
            Err(error) => self.note = Some((error, true)),
        }
    }

    /// The developer controls, in the row the caller has open.
    fn developer_row(&mut self, ui: &mut egui::Ui, home: &EngineHome) {
        let mut on = self.developer.mode;
        let idle = self.operation.is_none();
        if ui
            .add_enabled(idle, egui::Checkbox::new(&mut on, "Developer mode"))
            .changed()
        {
            self.set_developer_mode(home, on);
        }
        if ui
            .add_enabled(idle, egui::Button::new("Developer options…"))
            .clicked()
        {
            self.open_developer_options(false);
        }
    }

    /// `ini` is NVForever.ini, for the game's controls.
    fn developer_dialog(&mut self, ctx: &egui::Context, home: &EngineHome, ini: &str) {
        let Some(popup) = &mut self.developer_popup else {
            return;
        };
        if popup.listening {
            // Taken before the dialog sees them: Escape only stops the waiting.
            let pressed = ctx.input_mut(|input| {
                let pressed = input.events.iter().find_map(|event| match event {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                });
                if let Some(key) = pressed {
                    input.consume_key(input.modifiers, key);
                }
                pressed
            });
            match pressed.map(|key| (key, developer::key_name(key))) {
                Some((egui::Key::Escape, _)) => popup.listening = false,
                Some((egui::Key::F8, _)) => {
                    popup.listening = false;
                    popup.refused_f8 = true;
                }
                Some((_, Some(name))) => {
                    popup.draft.key = name.to_owned();
                    popup.listening = false;
                }
                _ => {}
            }
        }
        let response = egui::Modal::new(egui::Id::unique("codemod-developer-options")).show(ctx, |ui| {
            ui.set_max_width(400.0);
            ui.heading("Developer options");
            ui.horizontal(|ui| {
                ui.label("Refresh key");
                let shown = if popup.listening {
                    "Press a key…"
                } else if popup.draft.key.is_empty() {
                    "No key set"
                } else {
                    &popup.draft.key
                };
                if ui.button(shown).clicked() {
                    popup.listening = true;
                    popup.refused_f8 = false;
                }
                if ui
                    .add_enabled(!popup.draft.key.is_empty(), egui::Button::new("Clear"))
                    .clicked()
                {
                    popup.draft.key.clear();
                }
            });
            if popup.refused_f8 {
                ui.colored_label(theme::p().gold, "F8 opens the panel, so it cannot be the refresh key.");
            }
            if let Some(control) = developer::control_using(ini, &popup.draft.key) {
                ui.colored_label(
                    theme::p().gold,
                    format!("The game control \"{control}\" uses this key, and wins over refresh."),
                );
            }
            ui.checkbox(&mut popup.draft.file_reload, "Reload when files change");
            ui.colored_label(
                theme::p().gold,
                "A refresh restarts all code mods: saved storage is kept, what they made while running (quests, markers, orders) goes. Refreshed mods don't ask for permissions again. Use developer mode only with mods you trust.",
            );
            ui.label(
                "Changes made in the launcher apply in a running game with \"Refresh code mods\" (F8) or your refresh key.",
            );
            ui.horizontal(|ui| {
                let accept = ui.button("OK").clicked();
                let cancel = ui.button("Cancel").clicked();
                (accept, cancel)
            })
            .inner
        });
        let (accept, cancel) = response.inner;
        if accept || cancel || response.should_close() {
            self.close_developer_options(home, accept);
        }
    }

    pub(crate) fn page(&mut self, ui: &mut egui::Ui, home: Option<&EngineHome>, ini: &str) {
        ui.horizontal(|ui| {
            ui.heading("Code Mods");
            ui.add_space(12.0);
            for (tab, label) in [(Tab::Browse, "Browse"), (Tab::Installed, "Installed")] {
                if ui.selectable_label(self.tab == tab, label).clicked() {
                    self.tab = tab;
                    self.selected = None;
                    self.back_to = None;
                    self.rollback = None;
                }
            }
            // Beside the tabs, so the filters fit one row in the smallest window.
            if self.selected.is_none() {
                ui.add_space(12.0);
                let width = ui.available_width().min(280.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search code mods")
                        .desired_width(width),
                );
            }
        });
        let Some(home) = home else {
            ui.label("NVForever needs a home folder before it can manage code mods.");
            return;
        };
        self.poll(ui);
        if self.local.is_none() {
            match developer::read(home) {
                Ok(options) => self.developer = options,
                Err(error) => self.note = Some((error, true)),
            }
            let game = install::game_install(ini);
            if let Err(error) = fnv_install::guard_write(&home.root, game.as_ref()) {
                ui.colored_label(theme::p().bad, error.to_string());
                return;
            }
            let recovered = if self.operation.is_none() {
                install::recover_pending(home)
            } else {
                Ok(())
            };
            if let Err(error) = recovered {
                ui.colored_label(theme::p().bad, format!("Code-mod recovery: {error}"));
            }
            match install::active_plugins(home, game.as_ref()).and_then(|active| {
                Local::read(home, active, game.as_ref().map(|g| g.data.as_path()))
            }) {
                Ok(local) => self.local = Some(local),
                Err(error) => {
                    ui.colored_label(theme::p().bad, format!("Could not read installed code mods: {error}"));
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs(2));
                }
            }
        }
        // A protocol invocation asks for consent before starting any catalog request.
        if !self.ready {
            if self.panel.as_ref().is_some_and(|p| p.from_link) {
                if self.sources.is_empty() {
                    // Opened from a link: read the registry and off list (no fetch) so the panel
                    // and Check see what is already a source and which ones are switched off.
                    self.read_sources(home);
                }
            } else {
                self.reload(home, ui.ctx());
            }
        }

        if self.game_running() {
            let words = if self.developer_game() {
                toggle::RUNNING_DEVELOPER
            } else {
                toggle::why_locked(self.developer.mode)
            };
            ui.colored_label(theme::p().gold, words);
        }

        ui.horizontal_wrapped(|ui| {
            // Whole controls move to the next row, never the words inside one.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if ui
                .add_enabled(self.operation.is_none(), egui::Button::new("Manage sources…"))
                .clicked()
            {
                self.panel.get_or_insert_with(Panel::default);
            }
            if ui
                .add_enabled(
                    self.refresh.is_none() && self.operation.is_none(),
                    egui::Button::new("Refresh"),
                )
                .clicked()
            {
                self.open();
                self.reload(home, ui.ctx());
            }
            self.developer_row(ui, home);
            if self.refresh.is_some() || self.operation.is_some() {
                ui.spinner();
                ui.label(if self.operation.is_some() {
                    "Applying…"
                } else {
                    "Checking…"
                });
            }
        });
        if let Some((note, error)) = &self.note {
            ui.colored_label(if *error { theme::p().bad } else { theme::p().good }, note);
        }
        if let Some(id) = self.review.clone() {
            if ui
                .add_enabled(self.can_change(), egui::Button::new("Review and turn on"))
                .clicked()
            {
                self.asked = Some((id, true));
            }
        }
        self.open_from_aid();
        let action = if self.selected.is_some() {
            ui.separator();
            self.details(ui)
        } else {
            self.source_note(ui);
            self.filters(ui);
            // The third-party line takes the separator's place, to keep the first card row in.
            if !self.copies_row(ui) {
                ui.separator();
            }
            self.grid(ui);
            None
        };
        if let Some(action) = action {
            self.run(home.clone(), ui.ctx().clone(), ini, action);
        }
        self.switch_asked(home, ini);
        self.switch_dialog(ui.ctx(), home, ini);
        self.sources_panel(ui.ctx(), home);
        self.removal_dialog(ui.ctx(), home, ini);
        self.source_dialog(ui.ctx(), home, ini);
        self.developer_dialog(ui.ctx(), home, ini);
    }

    fn poll(&mut self, ui: &mut egui::Ui) {
        if let Some(receiver) = &self.refresh {
            loop {
                match receiver.try_recv() {
                    Ok((repo, result, offline, kept)) => {
                        if let Some(kept) = kept {
                            self.note = Some((kept, true));
                        }
                        // Switched off while its fetch ran: its mods stay out of Browse.
                        if self.is_off(&repo) {
                            continue;
                        }
                        if let Some(offline) = offline {
                            self.offline.push((repo.clone(), offline));
                        }
                        self.catalogs.push((repo, result));
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.refresh = None;
                        break;
                    }
                }
            }
        }
        if let Some(receiver) = &self.operation {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err("Code-mod operation stopped unexpectedly.".into())
                }
            };
            self.operation = None;
            self.local = None;
            self.note = Some(match result {
                Ok(done) => {
                    self.review = done.review;
                    if done.sources_changed {
                        self.ready = false;
                    }
                    (done.note, false)
                }
                Err(error) => (error, true),
            });
            ui.ctx().request_repaint();
        }
    }

    fn read_sources(&mut self, home: &EngineHome) {
        self.sources = match install::sources(home) {
            Ok(sources) => sources,
            Err(error) => {
                self.note = Some((error, true));
                vec![Repo(OFFICIAL.to_owned())]
            }
        };
        self.off = match install::sources_off(home) {
            Ok(off) => off,
            Err(error) => {
                self.note = Some((error, true));
                Vec::new()
            }
        };
    }

    fn reload(&mut self, home: &EngineHome, ctx: &egui::Context) {
        self.ready = true;
        self.read_sources(home);
        self.catalogs.clear();
        self.offline.clear();
        self.source_filter = self
            .source_filter
            .take()
            .filter(|r| self.sources.iter().any(|s| s.matches(r)));
        let on: Vec<Repo> = self.sources.iter().filter(|r| !self.is_off(r)).cloned().collect();
        self.fetch_sources(home, ctx, on);
    }

    /// Fetch these sources one after the other. One that fails is shown from its last saved
    /// catalog, when it has a readable one; the others go on.
    fn fetch_sources(&mut self, home: &EngineHome, ctx: &egui::Context, repos: Vec<Repo>) {
        let (send, receive) = mpsc::channel();
        self.refresh = Some(receive);
        let ctx = ctx.clone();
        let home = home.clone();
        std::thread::spawn(move || {
            for repo in repos {
                let fetched = fetched(&home, repo.clone(), fetch_index(&repo));
                if send.send(fetched).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            drop(send);
            ctx.request_repaint();
        });
    }

    fn is_off(&self, repo: &Repo) -> bool {
        self.off.iter().any(|r| r.matches(repo))
    }

    /// Why this source's mods can't be installed or updated now, when they can't.
    pub(super) fn offline_line(&self, repo: &Repo) -> Option<String> {
        let (_, offline) = self.offline.iter().find(|(r, _)| r.matches(repo))?;
        Some(format!(
            "This source could not be reached ({}), so this list is from {}. Installing and updating wait until a refresh works.",
            offline.error, offline.date
        ))
    }

    /// One line when a source could not be read; the panel says which and why.
    fn source_note(&self, ui: &mut egui::Ui) {
        let broken = self.catalogs.iter().any(|(_, result)| result.is_err());
        if broken || !self.offline.is_empty() {
            ui.colored_label(
                theme::p().weak,
                "Some sources could not be read. Manage sources says why.",
            );
        }
    }

    fn filtered(&self) -> bool {
        !self.search.trim().is_empty()
            || self.state_filter != StatusFilter::All
            || self.source_filter.is_some()
            || self.tier_filter.is_some()
            || self.permission_filter.is_some()
    }

    fn clear_filters(&mut self) {
        self.search.clear();
        self.state_filter = StatusFilter::All;
        self.source_filter = None;
        self.tier_filter = None;
        self.permission_filter = None;
    }

    fn filters(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let source = self.source_filter.as_ref().map(|r| r.0.clone());
            let shown = source.clone().unwrap_or_else(|| "All sources".to_owned());
            let response = filter_combo(ui, "codemod-source", SOURCE_WIDTH, shown, |ui| {
                ui.selectable_value(&mut self.source_filter, None, "All sources");
                for repo in &self.sources {
                    ui.selectable_value(&mut self.source_filter, Some(repo.clone()), &repo.0);
                }
            });
            if let Some(source) = source {
                response.on_hover_text(source);
            }
            let choices = [
                (StatusFilter::All, "All statuses"),
                (StatusFilter::Compatible, "Compatible"),
                (StatusFilter::Incompatible, "Incompatible"),
                (StatusFilter::Installed, "Installed"),
                (StatusFilter::UpdateAvailable, "Update available"),
            ];
            let name = choices
                .iter()
                .find(|(s, _)| *s == self.state_filter)
                .map_or("", |(_, name)| *name);
            filter_combo(ui, "codemod-status", STATUS_WIDTH, name.to_owned(), |ui| {
                for (status, name) in choices {
                    ui.selectable_value(&mut self.state_filter, status, name);
                }
            })
            .on_hover_text(name);
            let sorts = [
                (SortBy::Name, "By name"),
                (SortBy::Source, "By source"),
            ];
            let shown = sorts[usize::from(self.sort == SortBy::Source)].1;
            filter_combo(ui, "codemod-sort", SORT_WIDTH, shown.to_owned(), |ui| {
                for (sort, name) in sorts {
                    ui.selectable_value(&mut self.sort, sort, name);
                }
            })
            .on_hover_text(shown);
            self.more_filters_button(ui);
            if self.filtered() && ui.button("Clear filters").clicked() {
                self.clear_filters();
            }
        });
    }

    /// The tier and permission filters, in a pop-up so they take no room from the cards.
    fn more_filters_button(&mut self, ui: &mut egui::Ui) {
        let set =
            usize::from(self.tier_filter.is_some()) + usize::from(self.permission_filter.is_some());
        let label = if set == 0 {
            "More filters".to_owned()
        } else {
            format!("More filters ({set})")
        };
        let button = ui.add(egui::Button::new(label).selected(self.more_filters));
        if button.clicked() {
            self.more_filters = !self.more_filters;
        }
        if !self.more_filters {
            return;
        }
        let counts = self.permission_counts();
        // The list runs to the window's bottom before it scrolls: under the button are the
        // tier row, the line and the pop-up's margins.
        let below = ui.ctx().content_rect().bottom() - button.rect.bottom();
        let height = (below - 80.0).max(120.0);
        egui::Popup::from_response(&button)
            .open_bool(&mut self.more_filters)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tier_filter, None, "All tiers");
                    for tier in [Tier::Visual, Tier::Gameplay] {
                        ui.selectable_value(&mut self.tier_filter, Some(tier), tier_name(tier));
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("codemod-permissions")
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| {
                        ui.selectable_value(&mut self.permission_filter, None, "All permissions");
                        for (&(permission, words), count) in PERMISSIONS.iter().zip(counts) {
                            // Only what a mod on this tab has, and the one selected.
                            if count == 0 && self.permission_filter != Some(permission) {
                                continue;
                            }
                            ui.selectable_value(
                                &mut self.permission_filter,
                                Some(permission),
                                format!("{words} ({count})"),
                            );
                        }
                    });
            });
    }

    /// The tick box for third-party copies, when there are any. Whether it was drawn.
    fn copies_row(&mut self, ui: &mut egui::Ui) -> bool {
        let hidden = self.shown().1;
        if hidden == 0 && !(self.show_copies && self.any_copies()) {
            return false;
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.show_copies, "Show third-party copies");
            if hidden > 0 {
                let copies = if hidden == 1 { "copy is" } else { "copies are" };
                ui.colored_label(
                    theme::p().weak,
                    format!("{hidden} third-party {copies} hidden."),
                );
            }
        });
        true
    }

    fn source_dialog(&mut self, ctx: &egui::Context, home: &EngineHome, ini: &str) {
        let Some(confirm) = &self.confirmation else {
            return;
        };
        let mut apply = false;
        let dependents = match (confirm, &self.local) {
            (Confirm::Uninstall(id, _), Some(local)) => local.dependents(id),
            _ => Vec::new(),
        };
        let allowed = !matches!(confirm, Confirm::Uninstall(..)) || self.can_change();
        let local = self.local.as_ref();
        let response = egui::Modal::new(egui::Id::unique("confirm-codemod-action")).show(ctx, |ui| {
            ui.set_max_width(400.0);
            let label = match confirm {
                Confirm::Uninstall(id, _) => {
                    ui.heading("Uninstall code mod");
                    ui.label(id);
                    ui.label("The mod's local package will be removed. Its storage stays in your saves.");
                    if dependents.is_empty() {
                        "Uninstall"
                    } else {
                        ui.label("These code mods need it and are on:");
                        for other in &dependents {
                            ui.label(format!("• {}", local.map_or(other.as_str(), |l| l.name(other))));
                        }
                        "Turn off all"
                    }
                }
            };
            ui.horizontal(|ui| {
                apply = ui.add_enabled(allowed, egui::Button::new(label)).clicked();
                ui.button("Cancel").clicked()
            }).inner
        });
        if apply {
            match self.confirmation.take().expect("confirmation is open") {
                Confirm::Uninstall(id, receipt) => self.run(
                    home.clone(),
                    ctx.clone(),
                    ini,
                    Action::Uninstall(id, receipt, dependents),
                ),
            }
        } else if response.inner || response.should_close() {
            self.confirmation = None;
        }
    }

    fn run(&mut self, home: EngineHome, ctx: egui::Context, ini: &str, action: Action) {
        let ticked = self.developer.mode;
        // Checked when the change is made, not only when its button was drawn.
        if let Err(error) = toggle::unless_running(&self.running, self.developer_game(), ticked) {
            self.note = Some((error, true));
            return;
        }
        let (send, receive) = mpsc::channel();
        self.operation = Some(receive);
        self.note = None;
        self.review = None;
        let running = Arc::clone(&self.running);
        let started = Arc::clone(&self.started_developer);
        let aid = self.aid_running && ticked;
        let ini = ini.to_owned();
        std::thread::spawn(move || {
            // Read when asked: a game may have started during the download.
            let may_change = || {
                toggle::unless_running(&running, aid || started.load(Ordering::Relaxed), ticked)
            };
            let result = apply(&home, &ini, action, &may_change);
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }
}

/// Switch on again what an install or update of `id` switched off, and say how it went.
fn after_install(
    home: &EngineHome,
    data: Option<&std::path::Path>,
    before: &Local,
    id: &str,
    info: &ManifestInfo,
    updating: bool,
    result: Result<(), String>,
) -> Result<Done, String> {
    let down = needs::taken_down(before, id);
    let names = || {
        let names: Vec<_> = down.iter().map(|id| before.name(id)).collect();
        names.join(", ")
    };
    if let Err(error) = result {
        // With the package as it was, only the switches have to go back.
        if !down.is_empty()
            && install::switches_text(home)? != before.switches
            && Local::read(home, BTreeSet::new(), data)?.packages.get(id) == before.packages.get(id)
        {
            needs::put_back(home, &down)
                .map_err(|e| format!("{error} These are left off: {}: {e}", names()))?;
        }
        return Err(error);
    }
    let (name, version) = (&info.name, &info.version);
    let off = needs::keep_on(home, data, before, id, updating).map_err(|error| {
        format!("Installed {name} {version}, but these are left off: {}: {error}", names())
    })?;
    let mut note = format!("Installed {name} {version}.");
    if !updating {
        note.push_str(" It is off: turn it on when you are ready.");
    } else if off.asks_more {
        note.push_str(" It asks for new permissions, so it was turned off.");
    } else if off.mods.iter().any(|m| m == id) {
        note.push_str(" What it needs is not met, so it was turned off.");
    }
    let others: Vec<_> = off.mods.iter().filter(|m| *m != id).cloned().collect();
    if !others.is_empty() {
        note.push_str(&format!(" Turned off as they need it: {}.", others.join(", ")));
    }
    let review = updating && off.mods.iter().any(|m| m == id);
    Ok(Done {
        note,
        review: review.then(|| id.to_owned()),
        sources_changed: false,
    })
}

/// One change to the installed mods, on the worker thread.
fn apply(
    home: &EngineHome,
    ini: &str,
    action: Action,
    may_change: &dyn Fn() -> Result<(), String>,
) -> Result<Done, String> {
    let done = |note| Done {
        note,
        review: None,
        sources_changed: false,
    };
    let data = install::game_install(ini).map(|game| game.data);
    let data = data.as_deref();
    match action {
        Action::Install {
            repo,
            id,
            release,
            installed,
            pin,
        } => {
            let before = Local::read(home, BTreeSet::new(), data)?;
            let updating = installed.is_some();
            let result = install::install(
                home,
                &repo,
                &id,
                &release,
                installed.as_ref(),
                pin,
                &needs::taken_down(&before, &id),
                may_change,
            );
            after_install(home, data, &before, &id, &release.info, updating, result)
        }
        Action::Pin(id, expected, pinned) => {
            may_change()?;
            install::set_pin(home, &id, &expected, pinned)?;
            Ok(done(format!("{id} {}.", if pinned { "pinned" } else { "unpinned" })))
        }
        Action::Uninstall(id, receipt, dependents) => {
            may_change()?;
            let switches = install::switches_text(home)?;
            needs::turn_off(home, data, &id, &dependents)?;
            if let Err(error) = install::uninstall(home, &id, &receipt) {
                install::restore_switches(home, &switches)?;
                return Err(error);
            }
            Ok(done(format!("Uninstalled {id}.")))
        }
        Action::RemoveSource {
            repo,
            mods,
            remove_mods,
            dependents,
        } => {
            may_change()?;
            if remove_mods {
                let ids: Vec<String> = mods.iter().map(|(id, _)| id.clone()).collect();
                let switches = install::switches_text(home)?;
                needs::turn_off_all(home, data, &ids, &dependents)?;
                for (n, (id, receipt)) in mods.iter().enumerate() {
                    if let Err(error) = install::uninstall(home, id, receipt) {
                        if n == 0 {
                            install::restore_switches(home, &switches)?;
                        }
                        return Err(format!(
                            "{error} {n} of {} code mods were removed, and the source was kept.",
                            mods.len()
                        ));
                    }
                }
            }
            install::remove_repo(home, &repo)?;
            let note = if remove_mods && !mods.is_empty() {
                format!("Removed {} and its {} code mods.", repo.0, mods.len())
            } else {
                format!("Removed {}.", repo.0)
            };
            Ok(Done {
                note,
                review: None,
                sources_changed: true,
            })
        }
    }
}

fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Visual => "Visual",
        Tier::Gameplay => "Gameplay",
    }
}

#[cfg(test)]
mod tests;
