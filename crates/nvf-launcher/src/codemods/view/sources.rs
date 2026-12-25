//! The Manage sources panel (#8188): switch a source off, add one after checking it, remove one
//! with or without its installed mods, and the last saved catalog shown when a fetch fails.

use super::toggle::unless_running;
use super::*;

/// Shown for a source this launcher won't let go.
const STOCK: &str = "The stock source is part of NVForever. It can be switched off, not removed.";
/// The line under a source that is not NVForever's own.
const THIRD_PARTY: &str = "This source is not run by NVForever. Its mods can change your game and saves: read each mod's permissions before turning one on.";

/// A source's last saved catalog and the day it was fetched; `None` when there is none or it
/// can't be read (it is then no copy, and the fetch's error stands).
pub(super) fn saved_catalog(home: &EngineHome, repo: &Repo) -> Option<(Catalog, String)> {
    let saved = install::read_saved(home, repo).ok()??;
    let catalog = Catalog::parse(&saved.index, repo).ok()?;
    Some((catalog, saved.date.chars().take(10).collect()))
}

/// What the panel shows of one source.
struct Row {
    repo: Repo,
    name: String,
    id: Option<String>,
    mods: Option<usize>,
    updated: Option<String>,
    error: Option<String>,
    on: bool,
    checking: bool,
}

/// What was pressed in the panel.
#[derive(Default)]
struct Pressed {
    switch: Option<(Repo, bool)>,
    remove: Option<Repo>,
    check: bool,
    add: bool,
    close: bool,
}

impl Browser {
    fn rows(&self) -> Vec<Row> {
        self.sources
            .iter()
            .map(|repo| {
                let on = !self.is_off(repo);
                let catalog = self.catalogs.iter().find(|(r, _)| r.matches(repo));
                let offline = self.offline.iter().find(|(r, _)| r.matches(repo));
                let ok = catalog.and_then(|(_, c)| c.as_ref().ok());
                Row {
                    repo: repo.clone(),
                    name: ok.map_or_else(|| repo.0.clone(), |c| c.name.clone()),
                    id: ok.map(|c| c.source_id.clone()),
                    mods: ok.map(|c| c.mods.len() + c.unreadable.len()),
                    updated: match (offline, ok) {
                        (Some((_, off)), _) => Some(format!("Last updated {}", off.date)),
                        (None, Some(c)) => {
                            Some(format!("Updated {}", c.generated_at.chars().take(10).collect::<String>()))
                        }
                        _ => None,
                    },
                    error: match (offline, catalog) {
                        (Some((_, off)), _) => Some(off.error.clone()),
                        (None, Some((_, Err(error)))) => Some(error.clone()),
                        _ => None,
                    },
                    on,
                    checking: on && catalog.is_none() && self.refresh.is_some(),
                }
            })
            .collect()
    }

    pub(super) fn sources_panel(&mut self, ctx: &egui::Context, home: &EngineHome) {
        let Some(panel) = &mut self.panel else { return };
        if let Some((typed, receiver)) = &panel.checking {
            match receiver.try_recv() {
                Ok(result) => {
                    panel.checked = Some((typed.clone(), result));
                    panel.checking = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    panel.checked = Some((typed.clone(), Err("The check stopped unexpectedly.".into())));
                    panel.checking = None;
                }
            }
        }
        let rows = self.rows();
        // Room the Check result takes below the list, so the panel stays inside the window.
        let below = if self.panel.as_ref().is_some_and(|p| p.checked.is_some()) { 130.0 } else { 0.0 };
        let can_change = self.can_change();
        let can_switch = can_change && self.refresh.is_none();
        let locked = self.game_running().then(|| {
            if self.developer_game() {
                None
            } else {
                Some(toggle::why_locked(self.developer.mode))
            }
        });
        let Some(panel) = &mut self.panel else { return };
        let mut pressed = Pressed {
            check: std::mem::take(&mut panel.check_now),
            ..Pressed::default()
        };
        let response = egui::Modal::new(egui::Id::unique("manage-codemod-sources")).show(ctx, |ui| {
            ui.set_width(520.0f32.min(ui.ctx().content_rect().width() - 48.0));
            ui.heading("Manage sources");
            if let Some(Some(words)) = locked {
                ui.colored_label(theme::p().gold, words);
            }
            egui::ScrollArea::vertical()
                .id_salt("codemod-sources")
                .max_height((ui.ctx().content_rect().height() - 290.0 - below).max(80.0))
                .show(ui, |ui| {
                    for row in &rows {
                        source_row(ui, row, can_change, can_switch, &mut pressed);
                        ui.separator();
                    }
                });
            ui.strong("Add a source");
            ui.label("Paste a GitHub owner/repo or an add-source link, then check it.");
            ui.add(
                egui::TextEdit::singleline(&mut panel.input)
                    .desired_width(ui.available_width())
                    .char_limit(512),
            );
            let current = panel.input.trim().to_owned();
            ui.horizontal(|ui| {
                let idle = panel.checking.is_none() && !current.is_empty();
                pressed.check |= ui.add_enabled(idle, egui::Button::new("Check")).clicked();
                if panel.checking.is_some() {
                    ui.spinner();
                    ui.label("Checking…");
                }
                pressed.close = ui.button("Close").clicked();
            });
            match &panel.checked {
                Some((typed, Ok(found))) if *typed == current => {
                    ui.label(format!(
                        "{} · {} · {}",
                        found.catalog.name,
                        found.repo.0,
                        mod_count(found.catalog.mods.len() + found.catalog.unreadable.len())
                    ));
                    if !found.repo.verified() {
                        ui.colored_label(theme::p().gold, THIRD_PARTY);
                    }
                    pressed.add = ui.add_enabled(can_change, egui::Button::new("Add")).clicked();
                }
                Some((typed, Err(error))) if *typed == current => {
                    ui.colored_label(theme::p().bad, error);
                }
                Some(_) => {
                    ui.colored_label(theme::p().weak, "The text changed. Check it again before adding.");
                }
                None => {}
            }
        });
        if pressed.close || response.should_close() {
            self.panel = None;
        }
        if pressed.check {
            self.check_source(ctx);
        }
        if let Some((repo, on)) = pressed.switch {
            self.switch_source(home, ctx, &repo, on);
        }
        if let Some(repo) = pressed.remove {
            self.ask_remove(&repo);
        }
        if pressed.add {
            self.add_checked(home);
        }
    }

    /// Start Check: read the repository's catalog and save nothing.
    pub(super) fn check_source(&mut self, ctx: &egui::Context) {
        let Some(panel) = &mut self.panel else { return };
        panel.from_link = false;
        let typed = panel.input.trim().to_owned();
        let repo = match add_source(&typed) {
            Err(error) => {
                panel.checked = Some((typed, Err(error)));
                return;
            }
            Ok(repo) => repo,
        };
        if self.sources.iter().any(|s| s.matches(&repo)) {
            panel.checked = Some((typed, Err("This repository is already a source.".into())));
            return;
        }
        if self.sources.len() >= 32 {
            panel.checked = Some((typed, Err("The browser supports up to 32 sources.".into())));
            return;
        }
        let (send, receive) = mpsc::channel();
        panel.checking = Some((typed, receive));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = fetch_index(&repo).map(|(catalog, index)| Checked { repo, catalog, index });
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    /// Add what Check found, if the text still is what was checked.
    pub(super) fn add_checked(&mut self, home: &EngineHome) {
        if let Err(error) = unless_running(&self.running, self.developer_game(), self.developer.mode) {
            self.note = Some((error, true));
            return;
        }
        let Some(panel) = &mut self.panel else { return };
        let current = panel.input.trim().to_owned();
        let Some((typed, Ok(found))) = panel.checked.take() else { return };
        if typed != current {
            panel.checked = Some((typed, Ok(found)));
            return;
        }
        match install::add_repo(home, found.repo.clone()) {
            Ok(()) => {
                let kept = install::save_catalog(home, &found.repo, &found.index, &install::today());
                panel.input.clear();
                self.sources.push(found.repo.clone());
                self.catalogs.push((found.repo, Ok(found.catalog)));
                self.note = Some(match kept {
                    Ok(()) => ("Source added.".into(), false),
                    Err(error) => (format!("Source added, but its catalog could not be kept: {error}"), true),
                });
            }
            Err(error) => {
                panel.checked = Some((typed, Ok(found)));
                self.note = Some((error, true));
            }
        }
    }

    /// Switch a source on or off. Off: its catalog leaves the page at once; installed mods stay.
    pub(super) fn switch_source(&mut self, home: &EngineHome, ctx: &egui::Context, repo: &Repo, on: bool) {
        if let Err(error) = unless_running(&self.running, self.developer_game(), self.developer.mode) {
            self.note = Some((error, true));
            return;
        }
        if self.refresh.is_some() {
            self.note = Some(("Sources are being read. Switch one when that is done.".into(), true));
            return;
        }
        if let Err(error) = install::set_source_on(home, &self.off, repo, on) {
            self.note = Some((error, true));
            return;
        }
        self.off.retain(|r| !r.matches(repo));
        if on {
            self.fetch_sources(home, ctx, vec![repo.clone()]);
        } else {
            self.off.push(repo.clone());
            self.catalogs.retain(|(r, _)| !r.matches(repo));
            self.offline.retain(|(r, _)| !r.matches(repo));
            self.source_filter = self.source_filter.take().filter(|r| !r.matches(repo));
            self.selected = self.selected.take().filter(|(r, _)| !r.matches(repo));
        }
        self.note = None;
    }

    pub(super) fn ask_remove(&mut self, repo: &Repo) {
        if let Err(error) = unless_running(&self.running, self.developer_game(), self.developer.mode) {
            self.note = Some((error, true));
            return;
        }
        let Some(local) = &self.local else {
            self.note = Some(("The installed code mods are still being read. Try again.".into(), true));
            return;
        };
        let mods = local
            .installed
            .iter()
            .filter_map(|(id, receipt)| Some((id.clone(), receipt.clone().filter(|r| r.repo.matches(repo))?)))
            .collect();
        self.removal = Some(Removal {
            repo: repo.clone(),
            mods,
        });
    }

    pub(super) fn removal_dialog(&mut self, ctx: &egui::Context, home: &EngineHome, ini: &str) {
        if self.local.is_some() {
            if let Some(repo) = self.remove_aid.take() {
                self.ask_remove(&repo);
            }
        }
        let Some(removal) = &self.removal else { return };
        let ids: Vec<String> = removal.mods.iter().map(|(id, _)| id.clone()).collect();
        let dependents = self.local.as_ref().map_or_else(Vec::new, |l| l.dependents_of(&ids));
        let local = self.local.as_ref();
        let can_change = self.can_change();
        let (mut keep, mut both, mut cancel) = (false, false, false);
        egui::Modal::new(egui::Id::unique("remove-codemod-source")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Remove source");
            ui.label(&removal.repo.0);
            if ids.is_empty() {
                ui.label("No code mods are installed from it.");
                keep = ui.add_enabled(can_change, egui::Button::new("Remove source")).clicked();
            } else {
                ui.label("These code mods are installed from it:");
                for id in &ids {
                    ui.label(format!("• {}", local.map_or(id.as_str(), |l| l.name(id))));
                }
                ui.label("Saved games are not touched either way.");
                if !dependents.is_empty() {
                    ui.label("If the mods go too, these need them, are on, and are turned off:");
                    for other in &dependents {
                        ui.label(format!("• {}", local.map_or(other.as_str(), |l| l.name(other))));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    keep = ui.add_enabled(can_change, egui::Button::new("Keep mods")).clicked();
                    both = ui.add_enabled(can_change, egui::Button::new("Remove mods too")).clicked();
                });
            }
            cancel = ui.button("Cancel").clicked();
        });
        if keep || both {
            let removal = self.removal.take().expect("removal is open");
            let action = Action::RemoveSource {
                repo: removal.repo,
                mods: removal.mods,
                remove_mods: both,
                dependents: if both { dependents } else { Vec::new() },
            };
            self.run(home.clone(), ctx.clone(), ini, action);
        } else if cancel {
            self.removal = None;
        }
    }
}

fn mod_count(n: usize) -> String {
    format!("{n} {}", if n == 1 { "mod" } else { "mods" })
}

fn source_row(ui: &mut egui::Ui, row: &Row, can_change: bool, can_switch: bool, pressed: &mut Pressed) {
    ui.horizontal_wrapped(|ui| {
        badge(ui, &row.repo);
        let name = ui.strong(&row.name);
        if let Some(id) = &row.id {
            name.on_hover_text(id);
        }
        ui.hyperlink_to(&row.repo.0, row.repo.url());
    });
    ui.horizontal_wrapped(|ui| {
        if !row.on {
            ui.colored_label(theme::p().weak, "Off · its mods are not listed in Browse");
        } else if row.checking {
            ui.colored_label(theme::p().weak, "Checking…");
        } else {
            let mods = row.mods.map_or_else(|| "No catalog".to_owned(), mod_count);
            ui.label(match &row.updated {
                Some(updated) => format!("{mods} · {updated}"),
                None => mods,
            });
        }
        let label = if row.on { "Switch off" } else { "Switch on" };
        let switch = ui.add_enabled(can_switch, egui::Button::new(label));
        if can_change && !can_switch {
            switch.clone().on_disabled_hover_text("Sources are being read.");
        }
        if switch.clicked() {
            pressed.switch = Some((row.repo.clone(), !row.on));
        }
        let removable = !row.repo.verified();
        let button = ui.add_enabled(can_change && removable, egui::Button::new("Remove"));
        if !removable {
            button.on_disabled_hover_text(STOCK);
        } else if button.clicked() {
            pressed.remove = Some(row.repo.clone());
        }
    });
    if let Some(error) = &row.error {
        ui.colored_label(theme::p().bad, error);
    }
}
