use super::{UNREADABLE, 
    install::{self, Local, Receipt},
    *,
};
use crate::theme;
use eframe::egui::{self, RichText};
use fnv_install::EngineHome;
use std::sync::mpsc::{self, Receiver};

#[derive(Default)]
pub(crate) struct Browser {
    sources: Vec<Repo>,
    catalogs: Vec<(Repo, Result<Catalog, String>)>,
    local: Option<Local>,
    refresh: Option<Receiver<(Repo, Result<Catalog, String>)>>,
    operation: Option<Receiver<Result<String, String>>>,
    ready: bool,
    note: Option<(String, bool)>,
    enter_source: Option<String>,
    confirmation: Option<Confirm>,
    search: String,
    source_filter: Option<Repo>,
    tier_filter: Option<Tier>,
    permission_filter: Option<&'static str>,
    state_filter: StatusFilter,
    selected: Option<(Repo, String)>,
    rollback: Option<String>,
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

enum Confirm {
    Add(Repo),
    RemoveSource(Repo),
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
    Uninstall(String, Receipt),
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
                confirmation: Some(Confirm::Add(repo)),
                ..Self::default()
            },
            Err(error) => Self {
                note: Some((error, true)),
                ..Self::default()
            },
        }
    }

    pub(crate) fn open(&mut self) {
        // Re-read the plugin list and installed mods when returning to the page.
        self.local = None;
    }

    pub(crate) fn page(&mut self, ui: &mut egui::Ui, home: Option<&EngineHome>, ini: &str) {
        ui.heading("Code Mods");
        let Some(home) = home else {
            ui.label("NVForever needs a home folder before it can manage code mods.");
            return;
        };
        self.poll(ui);
        if self.local.is_none() {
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
        if !self.ready && self.confirmation.is_none() {
            self.reload(home, ui.ctx());
        }

        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.operation.is_none(), egui::Button::new("Add Source…"))
                .clicked()
            {
                self.enter_source = Some(String::new());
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
            if self.refresh.is_some() || self.operation.is_some() {
                ui.spinner();
                ui.label(if self.operation.is_some() {
                    "Applying change…"
                } else {
                    "Checking sources…"
                });
            }
        });
        if let Some((note, error)) = &self.note {
            ui.colored_label(if *error { theme::p().bad } else { theme::p().good }, note);
        }
        self.source_list(ui);
        self.filters(ui);
        ui.separator();
        if let Some(action) = self.columns(ui) {
            self.run(home.clone(), ui.ctx().clone(), action);
        }
        self.source_dialog(ui.ctx(), home);
    }

    fn poll(&mut self, ui: &mut egui::Ui) {
        if let Some(receiver) = &self.refresh {
            loop {
                match receiver.try_recv() {
                    Ok(result) => self.catalogs.push(result),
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
                Ok(note) => (note, false),
                Err(error) => (error, true),
            });
            ui.ctx().request_repaint();
        }
    }

    fn reload(&mut self, home: &EngineHome, ctx: &egui::Context) {
        self.ready = true;
        let sources = match install::sources(home) {
            Ok(sources) => sources,
            Err(error) => {
                self.note = Some((error, true));
                vec![Repo(OFFICIAL.to_owned())]
            }
        };
        self.sources = sources.clone();
        self.catalogs.clear();
        self.source_filter = self
            .source_filter
            .take()
            .filter(|r| sources.iter().any(|s| s.matches(r)));
        let (send, receive) = mpsc::channel();
        self.refresh = Some(receive);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for repo in sources {
                let catalog = fetch_catalog(&repo);
                if send.send((repo, catalog)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            drop(send);
            ctx.request_repaint();
        });
    }

    fn source_list(&mut self, ui: &mut egui::Ui) {
        let any_errors = self.catalogs.iter().any(|(_, result)| result.is_err());
        let title = if any_errors {
            "Sources · Check connection or release"
        } else {
            "Sources"
        };
        egui::CollapsingHeader::new(title).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("codemod-sources")
                .max_height(140.0)
                .show(ui, |ui| {
                    for source in &self.sources {
                        let catalog = self.catalogs.iter().find(|(repo, _)| repo.matches(source));
                        ui.horizontal_wrapped(|ui| {
                            badge(ui, source);
                            if let Some((_, Ok(catalog))) = catalog {
                                ui.label(format!(
                                    "{} · {} · {}",
                                    catalog.name, catalog.source_id, catalog.generated_at
                                ));
                            }
                            ui.hyperlink_to(&source.0, source.url());
                            if !source.verified()
                                && ui
                                    .add_enabled(
                                        self.operation.is_none(),
                                        egui::Button::new("Remove source"),
                                    )
                                    .clicked()
                            {
                                self.confirmation = Some(Confirm::RemoveSource(source.clone()));
                            }
                        });
                        if let Some((_, Err(error))) = catalog {
                            ui.colored_label(theme::p().weak, error);
                        }
                    }
                });
        });
    }

    fn filters(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search code mods"));
            egui::ComboBox::from_id_salt("codemod-source")
                .selected_text(self.source_filter.as_ref().map_or("All sources", |r| &r.0))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.source_filter, None, "All sources");
                    for repo in &self.sources {
                        ui.selectable_value(&mut self.source_filter, Some(repo.clone()), &repo.0);
                    }
                });
            egui::ComboBox::from_id_salt("codemod-tier")
                .selected_text(self.tier_filter.map_or("All tiers", tier_name))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.tier_filter, None, "All tiers");
                    for tier in [Tier::Visual, Tier::Gameplay] {
                        ui.selectable_value(&mut self.tier_filter, Some(tier), tier_name(tier));
                    }
                });
            egui::ComboBox::from_id_salt("codemod-permission")
                .selected_text(self.permission_filter.unwrap_or("All permissions"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.permission_filter, None, "All permissions");
                    for &(permission, words) in PERMISSIONS {
                        ui.selectable_value(&mut self.permission_filter, Some(permission), words);
                    }
                });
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
            egui::ComboBox::from_id_salt("codemod-status")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (status, name) in choices {
                        ui.selectable_value(&mut self.state_filter, status, name);
                    }
                });
        });
    }

    fn visible(&self, repo: &Repo, entry: &Entry, search: &str) -> bool {
        let released = &entry.current;
        let local = self.local.as_ref().and_then(|l| l.installed.get(&entry.id));
        let installed = local.is_some_and(|r| r.as_ref().is_none_or(|r| r.repo.matches(repo)));
        let status = match self.state_filter {
            StatusFilter::All => true,
            StatusFilter::Compatible => released.compatible(),
            StatusFilter::Incompatible => !released.compatible(),
            StatusFilter::Installed => installed,
            StatusFilter::UpdateAvailable => {
                updateable(repo, entry, local.and_then(Option::as_ref))
            }
        };
        status
            && self.source_filter.as_ref().is_none_or(|r| r.matches(repo))
            && self.tier_filter.is_none_or(|t| t == released.tier)
            && self
                .permission_filter
                .is_none_or(|p| released.info.permissions.contains(p))
            && (search.is_empty()
                || [&entry.id, &released.info.name, &released.info.description]
                    .iter()
                    .any(|s| s.to_lowercase().contains(search)))
    }

    fn columns(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let search = self.search.trim().to_lowercase();
        let mut select = None;
        let mut action = None;
        ui.columns(2, |columns| {
            egui::ScrollArea::vertical()
                .id_salt("codemod-results")
                .show(&mut columns[0], |ui| {
                    let mut shown = false;
                    for (repo, catalog) in &self.catalogs {
                        let Ok(catalog) = catalog else { continue };
                        for entry in catalog
                            .mods
                            .iter()
                            .filter(|e| self.visible(repo, e, &search))
                        {
                            shown = true;
                            let selected = self
                                .selected
                                .as_ref()
                                .is_some_and(|(r, id)| repo.matches(r) && *id == entry.id);
                            let installed = self
                                .local
                                .as_ref()
                                .and_then(|l| l.installed.get(&entry.id))
                                .and_then(Option::as_ref);
                            let name = &entry.current.info.name;
                            let version = &entry.current.info.version;
                            ui.push_id((&repo.0, &entry.id), |ui| {
                                if ui
                                    .selectable_label(selected, format!("{name}  {version}"))
                                    .clicked()
                                {
                                    select = Some((repo.clone(), entry.id.clone()));
                                }
                                ui.horizontal_wrapped(|ui| {
                                    badge(ui, repo);
                                    if updateable(repo, entry, installed) {
                                        ui.colored_label(theme::p().good, "Update available");
                                    } else if let Some(receipt) =
                                        installed.filter(|r| r.repo.matches(repo))
                                    {
                                        ui.colored_label(
                                            theme::p().weak,
                                            format!("Installed {}", receipt.version),
                                        );
                                    }
                                });
                                ui.separator();
                            });
                        }
                        for id in catalog
                            .unreadable
                            .iter()
                            .filter(|id| id.contains(&search) && self.state_filter == StatusFilter::All)
                        {
                            shown = true;
                            ui.push_id((&repo.0, id, "unreadable"), |ui| {
                                ui.add_enabled(false, egui::Label::new(id.as_str()));
                                ui.colored_label(theme::p().weak, UNREADABLE);
                                ui.separator();
                            });
                        }
                    }
                    if !shown && self.refresh.is_none() {
                        ui.label("No code mods match these filters.");
                    }
                    self.orphans(ui, &search, &mut select);
                });
            if let Some(selection) = select.take() {
                self.selected = Some(selection);
                self.rollback = None;
            }
            egui::ScrollArea::vertical()
                .id_salt("codemod-inspector")
                .show(&mut columns[1], |ui| {
                    action = self.inspect(ui);
                });
        });
        action
    }

    fn orphans(&self, ui: &mut egui::Ui, search: &str, select: &mut Option<(Repo, String)>) {
        if !matches!(
            self.state_filter,
            StatusFilter::All | StatusFilter::Installed
        ) || self.permission_filter.is_some()
            || self.tier_filter.is_some()
        {
            return;
        }
        let Some(local) = &self.local else { return };
        for (id, receipt) in &local.installed {
            let Some(receipt) = receipt else { continue };
            let listed = self.catalogs.iter().any(|(repo, result)| {
                receipt.repo.matches(repo)
                    && result
                        .as_ref()
                        .is_ok_and(|c| c.mods.iter().any(|entry| entry.id == *id))
            });
            if !listed
                && id.contains(search)
                && self
                    .source_filter
                    .as_ref()
                    .is_none_or(|r| r.matches(&receipt.repo))
                && ui
                    .selectable_label(
                        self.selected
                            .as_ref()
                            .is_some_and(|(r, s)| receipt.repo.matches(r) && s == id),
                        format!("{id} · Installed {}", receipt.version),
                    )
                    .clicked()
            {
                *select = Some((receipt.repo.clone(), id.clone()));
            }
        }
    }

    fn inspect(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let Some((repo, id)) = self.selected.clone() else {
            ui.label("Select a code mod to see its release and permissions.");
            return None;
        };
        let local = self.local.as_ref()?;
        let installed = local.installed.get(&id);
        let owned = installed
            .and_then(Option::as_ref)
            .filter(|r| r.repo.matches(&repo));
        let entry = self
            .catalogs
            .iter()
            .find(|(source, _)| source.matches(&repo))
            .and_then(|(_, r)| r.as_ref().ok())
            .and_then(|c| c.mods.iter().find(|e| e.id == id));
        let mut action = None;
        ui.heading(entry.map_or(id.as_str(), |e| &e.current.info.name));
        badge(ui, &repo);
        ui.hyperlink_to(&repo.0, repo.url());
        let can_change = self.operation.is_none();
        if let Some(receipt) = owned {
            ui.label(format!(
                "Installed version {}{}",
                receipt.version,
                if receipt.pinned { " · Pinned" } else { "" }
            ));
            ui.horizontal_wrapped(|ui| {
                let pin_label = if receipt.pinned {
                    "Unpin"
                } else {
                    "Pin installed version"
                };
                if ui
                    .add_enabled(can_change, egui::Button::new(pin_label))
                    .clicked()
                {
                    action = Some(Action::Pin(id.clone(), receipt.clone(), !receipt.pinned));
                }
                if ui
                    .add_enabled(can_change, egui::Button::new("Uninstall…"))
                    .clicked()
                {
                    self.confirmation = Some(Confirm::Uninstall(id.clone(), receipt.clone()));
                }
            });
        } else if installed.is_some() {
            ui.colored_label(
                theme::p().weak,
                "This ID is already installed from another source or outside the browser.",
            );
        }
        let Some(entry) = entry else { return action };
        let release = &entry.current;
        let history = |old: &&Release| {
            owned.is_some_and(|receipt| {
                version::compare(&old.info.version, &receipt.version).is_some_and(|o| o.is_lt())
            })
        };
        self.rollback = self.rollback.take().filter(|v| {
            entry
                .previous_versions
                .iter()
                .filter(history)
                .any(|r| r.info.version == *v)
        });
        if entry.previous_versions.iter().any(|old| history(&old)) {
            egui::ComboBox::from_id_salt("codemod-rollback")
                .selected_text(
                    self.rollback
                        .as_deref()
                        .unwrap_or("Choose an earlier version…"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.rollback, None, "Current release");
                    for old in entry.previous_versions.iter().filter(history) {
                        ui.selectable_value(
                            &mut self.rollback,
                            Some(old.info.version.clone()),
                            &old.info.version,
                        );
                    }
                });
        }
        let old = self.rollback.as_ref().and_then(|v| {
            entry
                .previous_versions
                .iter()
                .find(|r| r.info.version == *v)
        });
        let reviewed = old.unwrap_or(release);
        inspect_release(ui, reviewed, local);
        let label = if old.is_some() {
            Some("Rollback and pin")
        } else if installed.is_none() {
            Some("Install")
        } else if updateable(&repo, entry, owned) {
            Some("Update")
        } else {
            None
        };
        if let Some(label) = label {
            if ui
                .add_enabled(
                    can_change && reviewed.compatible(),
                    egui::Button::new(label),
                )
                .clicked()
            {
                action = Some(Action::Install {
                    repo,
                    id,
                    release: Box::new(reviewed.clone()),
                    installed: owned.cloned(),
                    pin: old.is_some(),
                });
            }
        }
        action
    }

    fn source_dialog(&mut self, ctx: &egui::Context, home: &EngineHome) {
        if let Some(input) = &mut self.enter_source {
            let mut next = None;
            let mut cancel = false;
            egui::Modal::new(egui::Id::unique("enter-codemod-source")).show(ctx, |ui| {
                ui.heading("Add Source");
                ui.label("Paste a GitHub owner/repo or an Add Source link.");
                ui.add(
                    egui::TextEdit::singleline(input)
                        .desired_width(320.0)
                        .char_limit(512),
                );
                ui.horizontal(|ui| {
                    if ui.button("Continue").clicked() {
                        match add_source(input) {
                            Ok(repo) => next = Some(Confirm::Add(repo)),
                            Err(error) => self.note = Some((error, true)),
                        }
                    }
                    cancel = ui.button("Cancel").clicked();
                });
                if let Some((error, true)) = &self.note {
                    ui.colored_label(theme::p().bad, error);
                }
            });
            if next.is_some() || cancel {
                self.enter_source = None;
                self.confirmation = next;
            }
        }
        let Some(confirm) = &self.confirmation else {
            return;
        };
        let mut apply = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-codemod-action")).show(ctx, |ui| {
            ui.set_max_width(400.0);
            let label = match confirm {
                Confirm::Add(repo) => {
                    ui.heading("Add Source");
                    badge(ui, repo);
                    ui.hyperlink_to(&repo.0, repo.url());
                    ui.label("The launcher will fetch this public repository's release catalog. Review each mod's permissions before enabling it.");
                    "Add this source"
                }
                Confirm::RemoveSource(repo) => {
                    ui.heading("Remove Source");
                    ui.label(&repo.0);
                    ui.label("You can manage its installed versions under Installed.");
                    "Remove this source"
                }
                Confirm::Uninstall(id, _) => {
                    ui.heading("Uninstall code mod");
                    ui.label(id);
                    ui.label("The mod's local package will be removed. Its storage stays in your saves.");
                    "Uninstall"
                }
            };
            ui.horizontal(|ui| {
                apply = ui.button(label).clicked();
                ui.button("Cancel").clicked()
            }).inner
        });
        if apply {
            match self.confirmation.take().expect("confirmation is open") {
                Confirm::Uninstall(id, receipt) => {
                    self.run(home.clone(), ctx.clone(), Action::Uninstall(id, receipt))
                }
                choice => {
                    let result = match choice {
                        Confirm::Add(repo) => {
                            install::add_repo(home, repo).map(|()| "Source added.")
                        }
                        Confirm::RemoveSource(repo) => {
                            install::remove_repo(home, &repo).map(|()| "Source removed.")
                        }
                        Confirm::Uninstall(..) => unreachable!(),
                    };
                    match result {
                        Ok(note) => {
                            self.note = Some((note.into(), false));
                            self.reload(home, ctx);
                        }
                        Err(error) => self.note = Some((error, true)),
                    }
                }
            }
        } else if response.inner || response.should_close() {
            self.confirmation = None;
        }
    }

    fn run(&mut self, home: EngineHome, ctx: egui::Context, action: Action) {
        let (send, receive) = mpsc::channel();
        self.operation = Some(receive);
        self.note = None;
        std::thread::spawn(move || {
            let result = match action {
                Action::Install {
                    repo,
                    id,
                    release,
                    installed,
                    pin,
                } => install::install(&home, &repo, &id, &release, installed.as_ref(), pin).map(
                    |()| {
                        format!(
                            "Installed {} {}. Review its permissions before enabling.",
                            release.info.name, release.info.version
                        )
                    },
                ),
                Action::Pin(id, expected, pinned) => {
                    install::set_pin(&home, &id, &expected, pinned)
                        .map(|()| format!("{id} {}.", if pinned { "pinned" } else { "unpinned" }))
                }
                Action::Uninstall(id, receipt) => {
                    install::uninstall(&home, &id, &receipt).map(|()| format!("Uninstalled {id}."))
                }
            };
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }
}

fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Visual => "Visual",
        Tier::Gameplay => "Gameplay",
    }
}

fn badge(ui: &mut egui::Ui, repo: &Repo) {
    let (label, color) = match repo.trust() {
        SourceTrust::OfficialVerified => ("Official / Verified".to_string(), theme::p().good),
        SourceTrust::ThirdParty => (format!("Third-Party Source ({})", repo.0), theme::p().weak),
    };
    ui.label(RichText::new(label).color(color).small().strong());
}

fn inspect_release(ui: &mut egui::Ui, release: &Release, local: &Local) {
    ui.label(format!(
        "{} · {} · API {}",
        release.info.version,
        tier_name(release.tier),
        release.info.api
    ));
    ui.label(&release.info.description);
    ui.label(format!(
        "By {} · {}",
        release.info.authors.join(", "),
        release.info.license
    ));
    if let Some(reason) = release.unsupported() {
        ui.colored_label(theme::p().bad, reason);
    }
    ui.separator();
    ui.strong("Permissions");
    if release.info.permissions.is_empty() {
        ui.label("No additional permissions");
    }
    for (permission, words) in PERMISSIONS {
        if release.info.permissions.contains(*permission) {
            ui.label(*words).on_hover_text(*permission);
        }
    }
    for permission in release.unknown_permissions() {
        ui.colored_label(theme::p().bad, format!("Unknown permission: {permission}"));
    }
    if !release.requires.is_empty() {
        ui.strong("Required code mods");
        for requirement in &release.requires {
            ui.label(format!("{} ({})", requirement.id, requirement.version));
        }
    }
    if !release.plugins.is_empty() {
        ui.strong("Expected plugins");
        ui.label(release.plugins.join(", "));
    }
    for warning in local.warnings(release) {
        ui.colored_label(crate::theme::p().gold, warning);
    }
    if !release.changelog.is_empty() {
        ui.strong("Changelog");
        ui.label(&release.changelog);
    }
}

#[cfg(test)]
mod tests;
