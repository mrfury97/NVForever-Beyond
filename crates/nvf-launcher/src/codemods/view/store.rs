//! The page's storefront (#8187): a grid of cards, and one mod's details in its place.

use super::*;
use crate::codemods::install::Package;
use crate::codemods::needs::origin_words;
use eframe::egui::{text::LayoutJob, Color32, FontId, Rect, Sense, Stroke, StrokeKind};

const CARD_HEIGHT: f32 = 206.0;
const GAP: f32 = 8.0;
const PICTURE_HEIGHT: f32 = 48.0;
const SWITCH_WIDTH: f32 = 110.0;
const CHANGED: &str = "Changed without a new version";
const NO_MATCH: &str = "No code mods match these filters.";

/// Cards across a grid `width` points wide: 3, or 2 in the smallest window.
pub(super) fn columns(width: f32) -> usize {
    if width >= 800.0 {
        3
    } else {
        2
    }
}

/// The one status a card shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CardStatus {
    UpdateAvailable,
    HotfixAvailable,
    /// The source lists other files under the installed version.
    Changed,
    Installed(String),
    NeedsNewer,
    Nothing,
}

pub(super) fn card_status(repo: &Repo, entry: &Entry, installed: Option<&Receipt>) -> CardStatus {
    let owned = installed.filter(|r| r.repo.matches(repo));
    if let Some(receipt) = owned.filter(|_| updateable(repo, entry, installed)) {
        if version::is_hotfix(&receipt.version, &entry.current.info.version) {
            CardStatus::HotfixAvailable
        } else {
            CardStatus::UpdateAvailable
        }
    } else if owned.is_some_and(|r| changed_listed(r, entry)) {
        CardStatus::Changed
    } else if let Some(receipt) = owned {
        CardStatus::Installed(receipt.version.clone())
    } else if !entry.current.compatible() {
        CardStatus::NeedsNewer
    } else {
        CardStatus::Nothing
    }
}

/// Whether the source lists other files under the installed version, current or earlier.
fn changed_listed(receipt: &Receipt, entry: &Entry) -> bool {
    std::iter::once(&entry.current)
        .chain(&entry.previous_versions)
        .any(|release| receipt.changed(release))
}

/// The source of a card for a mod no source installed.
static LOCAL: Repo = Repo(String::new());

/// What one card stands for.
pub(super) enum Item<'a> {
    Listed(&'a Repo, &'a Entry),
    /// An entry this build can't read: shown greyed, never opened.
    Unreadable(&'a Repo, &'a str),
    /// An installed mod that no source's catalog lists now.
    Orphan(&'a str, &'a Receipt),
    /// An installed mod the launcher did not install: copied in by hand, in `Data` or in a mod.
    Local(&'a str, &'a Package),
}

impl<'a> Item<'a> {
    /// The source and ID, which also name the card's widget.
    pub(super) fn key(&self) -> (&'a Repo, &'a str) {
        match *self {
            Item::Listed(repo, entry) => (repo, &entry.id),
            Item::Unreadable(repo, id) => (repo, id),
            Item::Orphan(id, receipt) => (&receipt.repo, id),
            Item::Local(id, _) => (&LOCAL, id),
        }
    }
}

struct Card<'a> {
    /// The source and ID, which also name the card's widget.
    key: (&'a Repo, &'a str),
    opens: bool,
    name: &'a str,
    authors: String,
    description: &'a str,
    status: Option<(String, Color32)>,
    /// The on/off button's mod and whether it is on.
    switch: Option<(&'a str, bool)>,
}

impl Browser {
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
            && self.tier_filter.is_none_or(|t| t == released.tier_shown())
            && self
                .permission_filter
                .is_none_or(|p| released.info.permissions.contains(p))
            && (search.is_empty()
                || [&entry.id, &released.info.name, &released.info.description]
                    .into_iter()
                    .chain(&released.info.authors)
                    .any(|s| s.to_lowercase().contains(search)))
    }

    /// The IDs official sources use.
    fn official_ids(&self) -> BTreeSet<&str> {
        self.catalogs
            .iter()
            .filter(|(repo, _)| repo.verified())
            .filter_map(|(_, catalog)| catalog.as_ref().ok())
            .flat_map(|c| c.mods.iter().map(|e| &e.id).chain(&c.unreadable))
            .map(String::as_str)
            .collect()
    }

    /// A third party's mod under an official mod's ID, unless it is the installed one.
    fn is_copy(&self, official: &BTreeSet<&str>, repo: &Repo, id: &str) -> bool {
        !repo.verified()
            && official.contains(id)
            && !self.local.as_ref().is_some_and(|l| {
                l.installed
                    .get(id)
                    .and_then(Option::as_ref)
                    .is_some_and(|r| r.repo.matches(repo))
            })
    }

    pub(super) fn any_copies(&self) -> bool {
        let official = self.official_ids();
        self.catalogs.iter().any(|(repo, catalog)| {
            catalog.as_ref().is_ok_and(|c| {
                c.mods
                    .iter()
                    .map(|e| &e.id)
                    .chain(&c.unreadable)
                    .any(|id| self.is_copy(&official, repo, id))
            })
        })
    }

    /// Whether `id` runs: switched on, with all code mods on.
    fn is_on(&self, id: &str) -> bool {
        self.local
            .as_ref()
            .is_some_and(|l| l.all_on && l.is_on(id))
    }

    /// The on/off button of an installed, readable mod on the Installed tab.
    fn switch_of<'a>(&self, id: &'a str) -> Option<(&'a str, bool)> {
        let local = self.local.as_ref()?;
        (self.tab == Tab::Installed && local.package(id).is_some()).then(|| (id, self.is_on(id)))
    }

    /// Whether the tab shown holds `source`'s mod `id`.
    fn on_tab(&self, repo: &Repo, id: &str) -> bool {
        self.tab == Tab::Browse
            || self
                .local
                .as_ref()
                .and_then(|l| l.installed.get(id))
                .is_some_and(|r| r.as_ref().is_some_and(|r| r.repo.matches(repo)))
    }

    /// The installed mods no source installed.
    fn by_others(&self) -> impl Iterator<Item = (&str, &Package)> {
        self.local.iter().flat_map(|l| {
            l.packages
                .iter()
                .filter(|(id, _)| l.installed.get(*id).is_none_or(Option::is_none))
                .map(|(id, p)| (id.as_str(), p))
        })
    }

    /// How many of the tab's mods have each permission, in `PERMISSIONS`' order.
    pub(super) fn permission_counts(&self) -> Vec<usize> {
        let official = self.official_ids();
        let listed: Vec<_> = self
            .catalogs
            .iter()
            .filter_map(|(repo, c)| Some((repo, c.as_ref().ok()?)))
            .flat_map(|(repo, c)| c.mods.iter().map(move |e| (repo, e)))
            .filter(|(repo, e)| self.on_tab(repo, &e.id))
            .filter(|(repo, e)| self.show_copies || !self.is_copy(&official, repo, &e.id))
            .collect();
        PERMISSIONS
            .iter()
            .map(|(permission, _)| {
                let installed = self
                    .by_others()
                    .filter(|_| self.tab == Tab::Installed)
                    .filter(|(_, p)| p.permissions.contains(*permission))
                    .count();
                installed
                    + listed
                        .iter()
                        .filter(|(_, e)| e.current.info.permissions.contains(*permission))
                        .count()
            })
            .collect()
    }

    /// The cards to show, in order, and how many third-party copies are left out of them.
    pub(super) fn shown(&self) -> (Vec<Item<'_>>, usize) {
        let mut items = self.items();
        let mut hidden = 0;
        if !self.show_copies {
            let official = self.official_ids();
            items.retain(|item| {
                let (repo, id) = item.key();
                let copy = !matches!(item, Item::Orphan(..) | Item::Local(..))
                    && self.is_copy(&official, repo, id);
                hidden += usize::from(copy);
                !copy
            });
        }
        items.sort_by_cached_key(|item| {
            let (repo, id) = item.key();
            let name = match item {
                Item::Listed(_, entry) => entry.current.info.name.to_lowercase(),
                Item::Local(_, package) => package.name.to_lowercase(),
                _ => id.to_owned(),
            };
            let source = repo.0.to_lowercase();
            let (first, then) = match self.sort {
                SortBy::Name => (name, source),
                SortBy::Source => (source, name),
            };
            (!repo.verified(), first, then, id.to_owned())
        });
        (items, hidden)
    }

    fn items(&self) -> Vec<Item<'_>> {
        let search = self.search.trim().to_lowercase();
        let mut items = Vec::new();
        for (repo, catalog) in &self.catalogs {
            let Ok(catalog) = catalog else { continue };
            for entry in &catalog.mods {
                if self.on_tab(repo, &entry.id) && self.visible(repo, entry, &search) {
                    items.push(Item::Listed(repo, entry));
                }
            }
            if self.tab == Tab::Browse && self.state_filter == StatusFilter::All {
                for id in catalog.unreadable.iter().filter(|id| id.contains(&search)) {
                    items.push(Item::Unreadable(repo, id));
                }
            }
        }
        if self.tab == Tab::Installed {
            self.orphans(&search, &mut items);
            self.locals(&search, &mut items);
        }
        items
    }

    fn orphans<'a>(&'a self, search: &str, items: &mut Vec<Item<'a>>) {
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
            {
                items.push(Item::Orphan(id, receipt));
            }
        }
    }

    fn locals<'a>(&'a self, search: &str, items: &mut Vec<Item<'a>>) {
        if !matches!(
            self.state_filter,
            StatusFilter::All | StatusFilter::Installed
        ) || self.source_filter.is_some()
            || self.tier_filter.is_some()
        {
            return;
        }
        for (id, package) in self.by_others() {
            let wanted = self
                .permission_filter
                .is_none_or(|p| package.permissions.contains(p));
            let found = search.is_empty()
                || [id, &package.name, &package.description]
                    .into_iter()
                    .chain(package.authors.iter().map(String::as_str))
                    .any(|s| s.to_lowercase().contains(search));
            if wanted && found {
                items.push(Item::Local(id, package));
            }
        }
    }

    fn card<'a>(&'a self, item: &Item<'a>) -> Card<'a> {
        let weak = theme::p().weak;
        match *item {
            Item::Listed(repo, entry) => {
                let installed = self
                    .local
                    .as_ref()
                    .and_then(|l| l.installed.get(&entry.id))
                    .and_then(Option::as_ref);
                Card {
                    key: item.key(),
                    opens: true,
                    name: &entry.current.info.name,
                    authors: entry.current.info.authors.join(", "),
                    description: &entry.current.info.description,
                    switch: self.switch_of(&entry.id).filter(|_| installed.is_some()),
                    status: match card_status(repo, entry, installed) {
                        CardStatus::UpdateAvailable => {
                            Some(("Update available".into(), theme::p().good))
                        }
                        CardStatus::HotfixAvailable => {
                            Some(("Hotfix available".into(), theme::p().good))
                        }
                        CardStatus::Changed => Some((CHANGED.into(), theme::p().bad)),
                        CardStatus::Installed(version) => {
                            Some((format!("Installed {version}"), weak))
                        }
                        CardStatus::NeedsNewer => {
                            Some(("Needs a newer NVForever".into(), theme::p().bad))
                        }
                        CardStatus::Nothing => None,
                    },
                }
            }
            Item::Unreadable(_, id) => Card {
                key: item.key(),
                opens: false,
                name: id,
                authors: String::new(),
                description: UNREADABLE,
                status: None,
                switch: None,
            },
            Item::Orphan(id, receipt) => {
                let package = self.local.as_ref().and_then(|l| l.packages.get(id));
                Card {
                    key: item.key(),
                    opens: true,
                    name: package.map_or(id, |p| p.name.as_str()),
                    authors: package.map(|p| p.authors.join(", ")).unwrap_or_default(),
                    description: package
                        .and_then(|p| p.broken.as_deref())
                        .unwrap_or_else(|| self.why_unlisted(id, &receipt.repo)),
                    status: Some((format!("Installed {}", receipt.version), weak)),
                    switch: self.switch_of(id),
                }
            }
            Item::Local(id, package) => Card {
                key: item.key(),
                opens: package.broken.is_none(),
                name: &package.name,
                authors: package.authors.join(", "),
                description: package.broken.as_deref().unwrap_or(&package.description),
                status: Some((origin_words(&package.origin), weak)),
                switch: self.switch_of(id),
            },
        }
    }

    /// Why a mod has no entry to take its name and description from.
    pub(super) fn why_unlisted(&self, id: &str, source: &Repo) -> &'static str {
        match self.catalogs.iter().find(|(repo, _)| source.matches(repo)) {
            Some((_, Ok(catalog))) if catalog.unreadable.iter().any(|other| other == id) => {
                UNREADABLE
            }
            Some((_, Err(_))) => "Its source could not be read.",
            None if self.is_off(source) => "Its source is switched off.",
            None if self.refresh.is_some() => "Its source is still being read.",
            _ => "Its source no longer lists this mod.",
        }
    }

    /// Why the grid is empty.
    pub(super) fn empty_message(&self) -> &'static str {
        if self.tab == Tab::Installed {
            return if self.local.as_ref().is_some_and(|l| !l.installed.is_empty()) {
                NO_MATCH
            } else {
                "No code mods are installed."
            };
        }
        if self.refresh.is_some() {
            return "Checking sources…";
        }
        if !self.catalogs.is_empty() && self.catalogs.iter().all(|(_, c)| c.is_err()) {
            return "No source could be read. Open Manage sources for the reason, then press Refresh.";
        }
        if !self.sources.is_empty() && self.sources.iter().all(|r| self.is_off(r)) {
            return "Every source is switched off. Open Manage sources to switch one on.";
        }
        let none_listed = self
            .catalogs
            .iter()
            .filter_map(|(_, c)| c.as_ref().ok())
            .all(|c| c.mods.is_empty() && c.unreadable.is_empty());
        if none_listed {
            "No code mods are listed yet."
        } else {
            NO_MATCH
        }
    }

    /// The cards, only the rows in view drawn. The scroll position is kept per tab.
    pub(super) fn grid(&mut self, ui: &mut egui::Ui) {
        let mut back_to = self.back_to.take();
        let (items, _) = self.shown();
        if items.is_empty() {
            ui.label(self.empty_message());
            return;
        }
        let mut open = None;
        let mut asked = None;
        let can_change = self.can_change();
        let back = back_to.as_ref().and_then(|((repo, id), _)| {
            items
                .iter()
                .position(|item| item.key() == (repo, id.as_str()))
        });
        if back.is_none() {
            back_to = None;
        }
        egui::ScrollArea::vertical()
            .id_salt(("codemod-grid", self.tab == Tab::Installed))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, view| {
                let across = columns(ui.available_width());
                let width = (ui.available_width() - GAP * (across - 1) as f32) / across as f32;
                let rows = items.len().div_ceil(across);
                let step = CARD_HEIGHT + GAP;
                let origin = ui.max_rect().min;
                ui.set_height(rows as f32 * step - GAP);
                // One row more on each side, so Tab has a card to move on to.
                let first = ((view.min.y / step).floor() as usize).saturating_sub(1);
                let last = ((view.max.y / step).ceil() as usize + 1).min(rows);
                // The card Back returns to is drawn wherever it is, to keep its focus.
                let back_row = back.map(|i| i / across);
                let above = back_row.filter(|row| *row < first);
                let below = back_row.filter(|row| *row >= last);
                for row in above.into_iter().chain(first..last).chain(below) {
                    for (column, item) in items.iter().skip(row * across).take(across).enumerate() {
                        let rect = Rect::from_min_size(
                            origin + egui::vec2(column as f32 * (width + GAP), row as f32 * step),
                            egui::vec2(width, CARD_HEIGHT),
                        );
                        let card = self.card(item);
                        let response = draw_card(ui, rect, &card, can_change, &mut asked);
                        if card.opens && response.clicked() {
                            open = Some((card.key.0.clone(), card.key.1.to_owned()));
                        }
                        if back == Some(row * across + column) {
                            if let Some((_, asked)) = &mut back_to {
                                if !*asked {
                                    // After `draw_card`, so this focus does not scroll.
                                    response.request_focus();
                                    ui.ctx().request_repaint();
                                    *asked = true;
                                } else if !response.has_focus() {
                                    back_to = None;
                                }
                            }
                        }
                    }
                }
            });
        self.back_to = back_to;
        if asked.is_some() {
            self.asked = asked;
        }
        if open.is_some() {
            self.back_to = None;
            self.selected = open;
            self.rollback = None;
        }
    }

    /// The selected mod in the grid's place, with the way back.
    pub(super) fn details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let (repo, id) = self.selected.clone()?;
        if ui.button("Back").clicked() {
            self.back_to = self.selected.take().map(|key| (key, false));
            self.rollback = None;
            ui.ctx().request_repaint();
            return None;
        }
        egui::ScrollArea::vertical()
            .id_salt(("codemod-details", &repo.0, &id))
            .auto_shrink([false, false])
            .show(ui, |ui| self.inspect(ui, repo.clone(), id.clone()))
            .inner
    }

    /// `NVF_LAUNCHER_PAGE=codemods:<spec>`, for screenshots: `installed`, `filters`,
    /// `filtered:<owner/repo>` (every filter set, with that source), `details:<id>`,
    /// `on:<id>` or `off:<id>` (the Installed tab with that button pressed), or `running:`
    /// before any of these (as if the game ran). `sources` opens the Manage sources panel,
    /// `sources:<owner/repo>` with that repository checked, `remove:<owner/repo>` the prompt
    /// for removing that source.
    pub(crate) fn aid(&mut self, spec: &str) {
        if let Some(rest) = spec.strip_prefix("running:") {
            self.aid_running = true;
            self.aid(rest);
        } else if let Some((on, id)) = spec
            .strip_prefix("on:")
            .map(|id| (true, id))
            .or_else(|| spec.strip_prefix("off:").map(|id| (false, id)))
        {
            self.tab = Tab::Installed;
            self.asked = Some((id.to_owned(), on));
        } else if spec == "installed" {
            self.tab = Tab::Installed;
        } else if spec == "filters" {
            self.more_filters = true;
        } else if let Some(source) = spec.strip_prefix("filtered:") {
            self.source_filter = Repo::try_from(source.to_owned()).ok();
            self.state_filter = StatusFilter::UpdateAvailable;
            self.sort = SortBy::Source;
            self.tier_filter = Some(Tier::Gameplay);
            self.permission_filter = Some("config");
        } else if spec == "sources" {
            self.panel = Some(Panel::default());
        } else if let Some(source) = spec.strip_prefix("sources:") {
            self.panel = Some(Panel {
                input: source.to_owned(),
                check_now: true,
                ..Panel::default()
            });
        } else if let Some(source) = spec.strip_prefix("remove:") {
            self.remove_aid = Repo::try_from(source.to_owned()).ok();
        } else if let Some(id) = spec.strip_prefix("details:") {
            self.open_id = Some(id.to_owned());
        }
    }

    pub(super) fn open_from_aid(&mut self) {
        let Some(id) = &self.open_id else { return };
        let found = self
            .catalogs
            .iter()
            .find(|(_, c)| c.as_ref().is_ok_and(|c| c.mods.iter().any(|e| e.id == *id)));
        if let Some((repo, _)) = found {
            self.selected = Some((repo.clone(), id.clone()));
            self.open_id = None;
        } else if self.refresh.is_none() && self.by_others().any(|(other, _)| other == id) {
            self.selected = Some((LOCAL.clone(), id.clone()));
            self.open_id = None;
        }
    }

    /// Whether sources are still being read (a screenshot waits for them).
    pub(crate) fn loading(&self) -> bool {
        self.refresh.is_some() || self.panel.as_ref().is_some_and(|p| p.checking.is_some())
    }

    /// Everything about the selected mod, under its name and main button.
    fn inspect(&mut self, ui: &mut egui::Ui, repo: Repo, id: String) -> Option<Action> {
        if repo == LOCAL {
            self.inspect_local(ui, &id);
            return None;
        }
        let can_change = self.can_change();
        let on = self.is_on(&id);
        let mut asked = None;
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
        let offline = self.offline_line(&repo);
        let switchable = owned.is_some() && local.package(&id).is_some();
        // What a rollback may go to: the offered release too when the installed one is above it
        // (it has become too new for this build), then the older readable ones; only ones that
        // run here.
        let releases = || {
            entry
                .into_iter()
                .flat_map(|e| std::iter::once(&e.current).chain(&e.previous_versions))
                .filter(|r| r.compatible())
        };
        let history = |old: &&Release| {
            owned.is_some_and(|receipt| {
                version::compare(&old.info.version, &receipt.version).is_some_and(|o| o.is_lt())
            })
        };
        self.rollback = self
            .rollback
            .take()
            .filter(|v| releases().filter(history).any(|r| r.info.version == *v));
        let old = self
            .rollback
            .as_ref()
            .and_then(|v| releases().filter(history).find(|r| r.info.version == *v));
        let reviewed = entry.map(|entry| old.unwrap_or(&entry.current));
        // Nothing is installed over the installed version when its current files changed. An
        // earlier version's changed files are only reported: a higher number is still offered.
        let changed = entry
            .zip(owned)
            .is_some_and(|(entry, receipt)| receipt.changed(&entry.current));
        let reported = entry
            .zip(owned)
            .is_some_and(|(entry, receipt)| changed_listed(receipt, entry));
        ui.horizontal_wrapped(|ui| {
            ui.heading(entry.map_or_else(|| local.name(&id), |e| &e.current.info.name));
            if switchable {
                switch_button(ui, &id, on, can_change, &mut asked);
            }
            let (Some(entry), Some(reviewed)) = (entry, reviewed) else {
                return;
            };
            let label = if changed {
                return;
            } else if old.is_some() {
                "Rollback and pin"
            } else if installed.is_none() {
                "Install"
            } else if updateable(&repo, entry, owned) {
                match owned {
                    Some(r) if version::is_hotfix(&r.version, &entry.current.info.version) => {
                        "Hotfix"
                    }
                    _ => "Update",
                }
            } else {
                return;
            };
            let button = egui::Button::new(RichText::new(label).color(theme::p().on_gold))
                .fill(theme::p().gold);
            if ui
                .add_enabled(can_change && reviewed.compatible() && offline.is_none(), button)
                .clicked()
            {
                action = Some(Action::Install {
                    repo: repo.clone(),
                    id: id.clone(),
                    release: Box::new(reviewed.clone()),
                    installed: owned.cloned(),
                    pin: old.is_some(),
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            badge(ui, &repo);
            ui.hyperlink_to(&repo.0, repo.url());
        });
        if entry.is_none() {
            ui.label(self.why_unlisted(&id, &repo));
        }
        if let Some(line) = &offline {
            ui.colored_label(theme::p().weak, line);
        }
        if let Some(why) = owned.and_then(|_| local.packages.get(&id)?.broken.as_deref()) {
            ui.colored_label(theme::p().bad, why);
        }
        if let Some(receipt) = owned {
            ui.label(format!(
                "Installed version {}{}",
                receipt.version,
                if receipt.pinned { " · Pinned" } else { "" }
            ));
        } else if installed.is_some() {
            ui.colored_label(
                theme::p().weak,
                "This ID is already installed from another source or outside the browser.",
            );
        }
        if reported {
            ui.colored_label(theme::p().bad, CHANGED);
        }
        if let (Some(entry), Some(reviewed)) = (entry, reviewed) {
            // What an update asks for that the installed package doesn't.
            let added = owned
                .filter(|r| {
                    version::compare(&reviewed.info.version, &r.version).is_some_and(|o| o.is_gt())
                })
                .and_then(|_| local.package(&id))
                .map(|had| &reviewed.info.permissions - &had.permissions)
                .unwrap_or_default();
            for newer in &entry.newer {
                ui.colored_label(theme::p().bad, newer.line());
            }
            inspect_release(ui, reviewed, local, &added);
            if !changed && releases().any(|old| history(&old)) {
                ui.strong("Older versions");
                egui::ComboBox::from_id_salt("codemod-rollback")
                    .selected_text(
                        self.rollback
                            .as_deref()
                            .unwrap_or("Choose an earlier version…"),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.rollback, None, "Current release");
                        for old in releases().filter(history) {
                            ui.selectable_value(
                                &mut self.rollback,
                                Some(old.info.version.clone()),
                                &old.info.version,
                            );
                        }
                    });
            }
        }
        if let Some(receipt) = owned {
            ui.separator();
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
        }
        if asked.is_some() {
            self.asked = asked;
        }
        action
    }

    /// The details of a mod no source installed: its own manifest.
    fn inspect_local(&mut self, ui: &mut egui::Ui, id: &str) {
        let can_change = self.can_change();
        let on = self.is_on(id);
        let mut asked = None;
        let Some(package) = self.local.as_ref().and_then(|l| l.packages.get(id)) else {
            ui.label("It is no longer installed.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.heading(&package.name);
            if package.broken.is_none() {
                switch_button(ui, id, on, can_change, &mut asked);
            }
        });
        ui.label(origin_words(&package.origin));
        if let Some(why) = &package.broken {
            ui.colored_label(theme::p().bad, why);
        } else {
            ui.label(format!("Version {}", package.version));
            if !package.authors.is_empty() {
                ui.label(format!("By {}", package.authors.join(", ")));
            }
            ui.separator();
            ui.label(&package.description);
            ui.strong("Permissions");
            permission_list(ui, &package.permissions, &BTreeSet::new());
            if !package.required.is_empty() {
                ui.strong("Required code mods");
                for requirement in &package.required {
                    required_mod(ui, &requirement.id, &requirement.version);
                }
            }
        }
        if asked.is_some() {
            self.asked = asked;
        }
    }
}

/// "On" or "Off", and the button that changes it.
fn switch_button(
    ui: &mut egui::Ui,
    id: &str,
    on: bool,
    enabled: bool,
    asked: &mut Option<(String, bool)>,
) {
    ui.label(if on { "On" } else { "Off" });
    let label = if on { "Turn off" } else { "Turn on" };
    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
        *asked = Some((id.to_owned(), !on));
    }
}

/// Text from `top` down, at most `rows` rows with an ellipsis where it is cut.
fn text(
    painter: &egui::Painter,
    area: Rect,
    top: f32,
    words: &str,
    size: f32,
    color: Color32,
    rows: usize,
) -> bool {
    let mut job = LayoutJob::simple(
        words.replace('\n', " "),
        FontId::proportional(size),
        color,
        area.width(),
    );
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    let galley = painter.layout_job(job);
    let cut = galley.elided;
    painter.galley(egui::pos2(area.left(), top), galley, color);
    cut
}

/// One card. Its response is clicked by a click, or by Enter or Space in focus.
fn draw_card(
    ui: &mut egui::Ui,
    rect: Rect,
    card: &Card<'_>,
    can_change: bool,
    asked: &mut Option<(String, bool)>,
) -> egui::Response {
    let (repo, id) = card.key;
    let sense = if card.opens {
        Sense::click()
    } else {
        // Takes the focus, so Tab moves on past it to the cards not drawn yet.
        Sense::focusable_noninteractive()
    };
    let response = ui.interact(rect, egui::Id::unique(("codemod-card", &repo.0, id)), sense);
    if response.gained_focus() {
        ui.scroll_to_rect(rect, None);
    }
    let p = theme::p();
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let lit = response.has_focus() || (card.opens && response.hovered());
    painter.rect(
        rect,
        p.radius(6),
        p.card,
        Stroke::new(
            if lit { 2.0 } else { 1.0 },
            if lit { p.gold } else { p.line },
        ),
        StrokeKind::Inside,
    );
    let area = rect.shrink(10.0);
    let picture = Rect::from_min_size(area.min, egui::vec2(area.width(), PICTURE_HEIGHT));
    painter.rect_filled(picture, p.radius(4), p.button);
    let initial: String = card
        .name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    painter.text(
        picture.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        crate::fonts::title(30.0),
        if card.opens { p.accent_text } else { p.weak },
    );
    let strong = if card.opens { p.text } else { p.weak };
    let mut top = picture.bottom() + 6.0;
    text(&painter, area, top, card.name, 16.0, strong, 1);
    top += 21.0;
    text(&painter, area, top, &card.authors, 13.0, p.weak, 1);
    top += 18.0;
    text(&painter, area, top, card.description, 14.0, strong, 2);
    top += 38.0;
    let (badge, color) = if repo == &LOCAL {
        (String::new(), p.weak)
    } else {
        badge_text(repo)
    };
    let badge_cut = text(&painter, area, top, &badge, 13.0, color, 2);
    top += 34.0;
    let mut line = area;
    if let Some((id, on)) = card.switch {
        line.max.x -= SWITCH_WIDTH;
        let corner = egui::pos2(area.right() - SWITCH_WIDTH, area.bottom() - 22.0);
        let at = Rect::from_min_size(corner, egui::vec2(SWITCH_WIDTH, 22.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().button_padding.y = 1.0;
                let label = if on { "Turn off" } else { "Turn on" };
                if ui.add_enabled(can_change, egui::Button::new(label)).clicked() {
                    *asked = Some((id.to_owned(), !on));
                }
                ui.label(RichText::new(if on { "On" } else { "Off" }).color(if on {
                    p.good
                } else {
                    p.weak
                }));
            });
        });
    }
    if let Some((status, color)) = &card.status {
        text(&painter, line, top, status, 13.0, *color, 1);
    }
    if badge_cut {
        response.on_hover_text(&repo.0)
    } else {
        response
    }
}

/// A source's badge: its words and their colour. A third party's always names `owner/repo`.
fn badge_text(repo: &Repo) -> (String, egui::Color32) {
    match repo.trust() {
        SourceTrust::OfficialVerified => ("Official / Verified".to_string(), theme::p().good),
        SourceTrust::ThirdParty => (format!("Third-Party Source ({})", repo.0), theme::p().weak),
    }
}

pub(super) fn badge(ui: &mut egui::Ui, repo: &Repo) {
    let (label, color) = badge_text(repo);
    ui.label(RichText::new(label).color(color).small().strong());
}

/// One permission in its plain words; a strong one says so.
fn permission_line(ui: &mut egui::Ui, permission: &str, words: &str) {
    let strong = permission_kind(permission).is_some_and(|(_, strong)| strong);
    if strong {
        ui.label(format!("{words} (changes your game or saves)"))
    } else {
        ui.label(words)
    }
    .on_hover_text(permission);
}

/// The permissions in their words and groups, the `added` ones first.
pub(super) fn permission_list(
    ui: &mut egui::Ui,
    permissions: &BTreeSet<String>,
    added: &BTreeSet<String>,
) {
    if permissions.is_empty() {
        ui.label("No additional permissions");
    }
    let own = || {
        PERMISSIONS
            .iter()
            .filter(|(permission, _)| permissions.contains(*permission))
    };
    if own().any(|(permission, _)| added.contains(*permission)) {
        ui.label(RichText::new("New in this version").color(theme::p().gold));
        for (permission, words) in own().filter(|(p, _)| added.contains(*p)) {
            permission_line(ui, permission, words);
        }
    }
    for (group, heading) in Group::ALL {
        let mut lines = own()
            .filter(|(p, _)| !added.contains(*p))
            .filter(|(p, _)| permission_kind(p).is_some_and(|(g, _)| g == group))
            .peekable();
        if lines.peek().is_some() {
            ui.label(RichText::new(heading).color(theme::p().weak));
        }
        for (permission, words) in lines {
            permission_line(ui, permission, words);
        }
    }
}

/// A required code mod and its version rule in words (#8692); the rule as written on hover,
/// none for a blank one (no empty tooltip).
fn required_mod(ui: &mut egui::Ui, id: &str, rule: &str) {
    let label = ui.label(version::needed_mod(id, rule));
    if !rule.trim().is_empty() {
        label.on_hover_text(rule);
    }
}

fn inspect_release(ui: &mut egui::Ui, release: &Release, local: &Local, added: &BTreeSet<String>) {
    ui.label(format!(
        "{} · {} · API {}",
        release.info.version,
        tier_name(release.tier_shown()),
        release.info.api
    ));
    ui.label(format!(
        "By {} · {}",
        release.info.authors.join(", "),
        release.info.license
    ));
    if let Some(reason) = release.unsupported() {
        ui.colored_label(theme::p().bad, reason);
    }
    ui.separator();
    ui.label(&release.info.description);
    ui.strong("Permissions");
    permission_list(ui, &release.info.permissions, added);
    for permission in release.unknown_permissions() {
        ui.colored_label(theme::p().bad, format!("Unknown permission: {permission}"));
    }
    if !release.requires.is_empty() {
        ui.strong("Required code mods");
        for requirement in &release.requires {
            required_mod(ui, &requirement.id, &requirement.version);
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
