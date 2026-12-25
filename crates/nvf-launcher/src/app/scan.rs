//! The Mods page's scan of the mods folder, and the refresh that runs it by itself when the
//! launcher window gets focus back (#8196). The scan reads files and changes nothing; the page
//! takes its result on the UI thread, so the list on screen stays until the new one is ready.

use super::{data_plugin_files, loose_plugins, mod_file_keys, top_level_names, App, ModRow, Page};
use crate::mod_select::ModSelection;
use fnv_install::{guard_write, plugins, write_whole, EngineHome, GameInstall};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long a failed auto-refresh scan waits before it is tried again.
const AUTO_RETRY_PAUSE: Duration = Duration::from_secs(1);

/// What one mod folder holds.
pub(crate) struct Folder {
    pub files: Vec<String>,
    pub kind: &'static str,
    pub note: String,
    pub source: Option<String>,
    /// The plugins in the folder, as the game's lookup lists them.
    pub plugins: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Scan {
    /// Folders in the mods folder that the rows scanned did not name. Only a full scan looks.
    pub new_folders: Vec<String>,
    /// Every folder found, for taking a folder's own letter case. Only a full scan looks.
    pub found: Vec<String>,
    /// The mods folder could not be read: nothing is to be changed from this scan.
    pub unread: bool,
    /// Present folders, by the row's name.
    pub folders: HashMap<String, Folder>,
    /// Rows whose folder is not there (name in lower case), with the plugins last recorded.
    pub gone: HashMap<String, Vec<String>>,
    pub loose: HashSet<String>,
    pub data_plugins: HashMap<String, PathBuf>,
    /// Every plugin in the mods folder or `Data`. Only a full scan reads it.
    pub present: Option<Vec<String>>,
    /// A fingerprint of what the files say, to tell a scan that found nothing new.
    pub print: u64,
}

impl Scan {
    fn covers(&self, name: &str) -> bool {
        self.folders.keys().any(|k| k.eq_ignore_ascii_case(name)) || self.gone.contains_key(&name.to_ascii_lowercase())
    }
}

/// Reads the folders `names` (rows' names), and with `full` also looks for folders the rows do
/// not name and for the plugins everywhere.
pub(crate) fn scan(home: &EngineHome, game: Option<&GameInstall>, names: &[String], full: bool) -> Scan {
    let mods = home.mods();
    let mut out = Scan::default();
    let mut all: Vec<String> = names.to_vec();
    if full {
        match crate::modlist::mod_folders(&mods) {
            None => {
                out.unread = true;
                return out;
            }
            Some(found) => {
                out.found = found.clone();
                // A row may name its folder in another letter case than the disk does; the
                // scan goes by the disk's name, so the folder is found and keyed by it.
                for name in &mut all {
                    if let Some(disk) = found.iter().find(|f| f.eq_ignore_ascii_case(name)) {
                        *name = disk.clone();
                    }
                }
                out.new_folders = found.iter().filter(|f| !names.iter().any(|n| n.eq_ignore_ascii_case(f))).cloned().collect();
                all.extend(out.new_folders.iter().cloned());
            }
        }
    }
    out.loose = loose_plugins(&mods);
    let recorded = crate::modlist::read_mod_plugins(&std::fs::read_to_string(home.root.join(crate::modlist::MOD_PLUGINS)).unwrap_or_default());
    // Per folder, then added up: the order of the rows is not what the print is about.
    let mut print = 0u64;
    let mut add = |part: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        part(&mut h);
        print = print.wrapping_add(h.finish());
    };
    for name in all {
        let folder = mods.join(&name);
        let key = name.to_ascii_lowercase();
        if std::fs::read_dir(&folder).is_err() {
            let kept: Vec<String> = recorded.get(&key).into_iter().flatten().cloned().collect();
            add(&|h| (&key, &kept).hash(h));
            out.gone.insert(key, kept);
            continue;
        }
        let files = mod_file_keys(&folder);
        let kind = if folder.is_symlink() { "linked" } else { crate::modlist::folder_type(&files, &top_level_names(&folder)) };
        let note = std::fs::read_to_string(home.root.join("mod-meta").join(&name).join("note.txt")).unwrap_or_default();
        let source = source_line(home, &name);
        let found = plugins::plugins_in_tree(&folder);
        // Name and stamp together, sorted by name: the order the folder was read in must
        // not change the print. A plugin replaced in place keeps its name: its size and
        // time say so.
        let mut stamped: Vec<(String, (u64, Option<std::time::SystemTime>))> = found.iter().map(|(n, p)| (n.clone(), std::fs::metadata(p).map_or((0, None), |m| (m.len(), m.modified().ok())))).collect();
        stamped.sort();
        let (listed, stamps): (Vec<String>, Vec<(u64, Option<std::time::SystemTime>)>) = stamped.into_iter().unzip();
        add(&|h| (&name, &files, kind, &note, &source, &listed, &stamps).hash(h));
        out.folders.insert(name, Folder { files, kind, note, source, plugins: listed });
    }
    let mut loose: Vec<&String> = out.loose.iter().collect();
    loose.sort();
    add(&|h| loose.hash(h));
    out.data_plugins = game.map(|g| data_plugin_files(&g.data)).unwrap_or_default();
    let mut data: Vec<(&String, u64)> = out.data_plugins.iter().map(|(k, p)| (k, std::fs::metadata(p).map_or(0, |m| m.len()))).collect();
    data.sort();
    add(&|h| data.hash(h));
    out.print = print;
    if full {
        out.present = game.and_then(|g| plugins::present_plugins(g, &mods).ok());
    }
    out
}

/// A mod's install source as the table's tooltip shows it.
pub(super) fn source_line(home: &EngineHome, name: &str) -> Option<String> {
    if App::one_name(name).is_err() {
        return None;
    }
    let text = std::fs::read_to_string(home.root.join("mod-meta").join(name).join("source.txt")).ok()?;
    let mut lines = text.lines();
    let file = lines.next()?;
    let when = lines.next().unwrap_or("");
    let file = std::path::Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or(file);
    Some(format!("from {file} · {when}"))
}

/// Adds the folders `found` that no row names, at the bottom (`on` or off), and takes the
/// folder's own letter case for a row that matches one. Returns how many rows it added.
pub(super) fn add_found_rows(rows: &mut Vec<ModRow>, found: &[String], on: bool) -> usize {
    let mut added = 0;
    for name in found {
        match rows.iter_mut().find(|r| !r.separator && r.name.eq_ignore_ascii_case(name)) {
            // It may have come back in another letter case.
            Some(row) => row.name = name.clone(),
            None => {
                rows.push(ModRow::module(name.clone(), on));
                added += 1;
            }
        }
    }
    added
}

/// Keeps a selected row selected when [`add_found_rows`] is about to give it its folder's new
/// letter case: the selection goes by the row's exact name.
fn select_new_case(selected: &mut ModSelection, rows: &[ModRow], found: &[String]) {
    for row in rows.iter().filter(|r| !r.separator) {
        if let Some(name) = found.iter().find(|f| f.eq_ignore_ascii_case(&row.name) && **f != row.name) {
            selected.rename(&row.name, name);
        }
    }
}

impl App {
    /// The rows' folder names, for [`scan`].
    pub(super) fn scan_names(&self) -> Vec<String> {
        self.mod_rows.iter().filter(|r| !r.separator).map(|r| r.name.clone()).collect()
    }

    /// Puts a scan's result on the page: what each folder holds, the missing mods and the
    /// plugins they keep, the record of each mod's plugins, and the clashes.
    pub(super) fn apply_scan(&mut self, s: Scan) {
        self.plugin_folders.clear();
        self.plugin_masters.clear();
        self.plugin_home.clear();
        self.folder_counts.clear();
        self.folder_files.clear();
        self.folder_types.clear();
        self.mod_notes.clear();
        self.mod_sources.clear();
        self.row_plugins.clear();
        self.loose_plugins.clear();
        self.mod_missing.clear();
        self.kept_plugins.clear();
        let Some(home) = self.home.clone() else { return };
        self.loose_plugins = s.loose;
        let mut folders = s.folders;
        let record_path = home.root.join(crate::modlist::MOD_PLUGINS);
        let recorded = std::fs::read_to_string(&record_path).unwrap_or_default();
        // Only removing a mod forgets it: the rows of another profile may still list it.
        let mut record = crate::modlist::read_mod_plugins(&recorded);
        for row in &self.mod_rows {
            if row.separator {
                continue;
            }
            let key = row.name.to_ascii_lowercase();
            if let Some(kept) = s.gone.get(&key) {
                for plugin in kept {
                    let plugin = plugin.to_ascii_lowercase();
                    // A mod that is there wins the name; this only fills a gap, for the tick box.
                    self.plugin_home.entry(plugin.clone()).or_insert_with(|| row.name.clone());
                    self.kept_plugins.insert(plugin);
                }
                self.mod_missing.insert(key);
                continue;
            }
            // The folder may be keyed by the disk's letter case, the row by another.
            let disk_key = folders.keys().find(|k| k.eq_ignore_ascii_case(&row.name)).cloned();
            let Some(f) = disk_key.and_then(|k| folders.remove(&k)) else { continue };
            if f.plugins.is_empty() {
                record.remove(&key);
            } else {
                record.insert(key, f.plugins.iter().cloned().collect::<BTreeSet<_>>());
            }
            self.folder_counts.insert(row.name.clone(), f.plugins.len());
            self.folder_types.insert(row.name.clone(), f.kind);
            self.mod_notes.insert(row.name.clone(), f.note);
            if let Some(source) = f.source {
                self.mod_sources.insert(row.name.clone(), source);
            }
            self.row_plugins.insert(row.name.clone(), f.plugins.iter().map(|n| n.to_ascii_lowercase()).collect());
            self.folder_files.insert(row.name.clone(), f.files);
            for name in &f.plugins {
                let key = name.to_ascii_lowercase();
                self.plugin_home.insert(key.clone(), row.name.clone());
                if row.on {
                    self.plugin_folders.entry(key).or_default().push(row.name.clone());
                }
            }
        }
        let text = crate::modlist::mod_plugins_text(&record);
        if text != recorded && guard_write(&record_path, self.game().as_ref()).is_ok() {
            if let Err(e) = write_whole(&record_path, text.as_bytes()) {
                self.message = Some((e.to_string(), true));
            }
        }
        self.data_plugins = s.data_plugins;
        self.master_cache.clear();
        self.notes_gen = self.notes_gen.wrapping_add(1);
        self.scan_print = s.print;
        self.recompute_clashes();
    }

    /// Gives every plugin in `present` a line, and drops the lines of plugins whose files are
    /// gone (not those of a missing mod). Returns how many lines it added.
    pub(super) fn adopt_present(&mut self, present: Option<Vec<String>>) -> usize {
        let Some(present) = present else { return 0 };
        let added = self.mods.as_mut().map_or(0, |list| list.add_new(&present).len());
        self.mods_present = present.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        self.drop_gone_plugins();
        added
    }

    /// Why a refresh by itself waits: the game or an install runs, or the player is in the
    /// middle of something that points at a row by its place (a drag, a rename, a removal, a
    /// separator, a profile deletion), or the home folder is being copied.
    fn auto_refresh_blocked(&self) -> bool {
        self.child.is_some()
            || self.bench.is_some()
            || self.install_job.is_some()
            || self.mod_drag.is_some()
            || self.mods_drag.is_some()
            || self.mod_rename.is_some()
            || self.mod_recycle.is_some()
            || self.separator_at.is_some()
            || self.separator_edit.is_some()
            || self.profile_delete_ask
            || self.apply_ask
            || self.home_job.is_some()
    }

    /// Once a frame. Notes the window getting focus back, and on the Mods page, when nothing
    /// holds it, scans on a thread of its own and takes the result when it is ready. Says
    /// nothing when the scan found what the page already shows.
    pub(super) fn auto_refresh(&mut self, ctx: &eframe::egui::Context) {
        // A result for a page that is no longer open is not wanted.
        if self.page != Page::Mods {
            self.auto_scan = None;
        }
        // Coming back to the Mods page is a focus regain of its own: a refresh deferred
        // while another page was open (or a folder copied in meanwhile) is not lost.
        let on_mods = self.page == Page::Mods;
        if on_mods && !self.was_mods {
            self.auto_wanted = true;
            self.auto_retries = 0;
        }
        self.was_mods = on_mods;
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused && !self.was_focused {
            self.auto_wanted = true;
            self.auto_retries = 0;
        }
        self.was_focused = focused;
        if self.page != Page::Mods {
            self.auto_wanted = false;
        }
        if self.auto_refresh_blocked() {
            return;
        }
        if let Some(rx) = &self.auto_scan {
            match rx.try_recv() {
                Ok(done) => {
                    self.auto_scan = None;
                    // The page changed since it was read (an install, a rename, a refresh): the
                    // result is old. Scan again.
                    if self.notes_gen == self.auto_gen {
                        self.take_auto_scan(done);
                    } else {
                        self.auto_wanted = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // The thread went away without sending (a panic in the scan): try
                    // again after a pause, a few times, then wait for the next focus.
                    self.auto_scan = None;
                    self.auto_retries = self.auto_retries.saturating_add(1);
                    if self.auto_retries < 5 {
                        self.auto_wanted = true;
                        self.auto_retry_at = Some(Instant::now() + AUTO_RETRY_PAUSE);
                    } else {
                        self.auto_wanted = false;
                    }
                }
            }
        }
        if let Some(at) = self.auto_retry_at {
            let now = Instant::now();
            if now < at {
                // Re-issued every frame while the retry is pending: a repaint requested
                // once, when the retry was set, would fire once and go dark again on an
                // idle launcher.
                ctx.request_repaint_after(at - now);
                return;
            }
            self.auto_retry_at = None;
        }
        if !self.auto_wanted || self.auto_scan.is_some() {
            return;
        }
        let Some(home) = self.home.clone() else { return };
        self.auto_wanted = false;
        let names = self.scan_names();
        let game = self.game();
        self.auto_gen = self.notes_gen;
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(scan(&home, game.as_ref(), &names, true));
            repaint.request_repaint();
        });
        self.auto_scan = Some(rx);
    }

    fn take_auto_scan(&mut self, mut s: Scan) {
        let present = s.present.take();
        let mut said: Vec<String> = Vec::new();
        let profiles_before: Vec<String> = self.profile_choices.iter().map(|(n, _)| n.clone()).collect();
        if let Some(name) = self.refresh_profile_list() {
            said.push(format!("profile {name} is gone, so no profile is open (the lists stay on the page)"));
        } else if profiles_before != self.profile_choices.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>() {
            said.push("profiles changed".into());
        }
        if !s.unread {
            self.auto_retries = 0;
            // The rows moved on while it ran (a rename, an install): scan again.
            if self.mod_rows.iter().any(|r| !r.separator && !s.covers(&r.name) && !s.new_folders.iter().any(|n| n.eq_ignore_ascii_case(&r.name))) {
                self.auto_wanted = true;
            } else if let Some(home) = self.home.clone() {
                let first = !home.root.join("mod-order.txt").is_file();
                select_new_case(&mut self.mod_selected, &self.mod_rows, &s.found);
                let new = add_found_rows(&mut self.mod_rows, &s.found, first);
                let was_missing = self.mod_missing.clone();
                if new > 0 || s.print != self.scan_print {
                    self.apply_scan(s);
                    let newly = self.mod_missing.difference(&was_missing).count();
                    if new > 0 {
                        said.push(format!("{new} new"));
                    }
                    if newly > 0 {
                        said.push(format!("{newly} missing"));
                    }
                    if new == 0 && newly == 0 {
                        said.push("mod files changed".into());
                    }
                }
                let added = self.adopt_present(present);
                if added > 0 {
                    said.push(format!("{added} new plugin{}", if added == 1 { "" } else { "s" }));
                }
            }
        } else {
            // The mods folder could not be read (it is being replaced, perhaps): try
            // again after a pause, a few times, then wait for the next focus.
            self.auto_retries = self.auto_retries.saturating_add(1);
            if self.auto_retries < 5 {
                self.auto_wanted = true;
                self.auto_retry_at = Some(Instant::now() + AUTO_RETRY_PAUSE);
            }
        }
        if !said.is_empty() && !self.message.as_ref().is_some_and(|(_, bad)| *bad) {
            self.message = Some((format!("Mods refreshed: {}.", said.join(", ")), false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(tag: &str) -> (EngineHome, PathBuf) {
        let root = std::env::temp_dir().join(format!("nvf-scan-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("mods")).unwrap();
        (EngineHome::new(&root), root)
    }

    #[test]
    fn a_full_scan_finds_new_folders_and_missing_rows() {
        let (home, root) = home("full");
        for name in ["Here", "Copied In"] {
            std::fs::create_dir_all(home.mods().join(name)).unwrap();
        }
        std::fs::write(home.mods().join("Here").join("Here.esp"), b"TES4").unwrap();
        std::fs::write(root.join(crate::modlist::MOD_PLUGINS), "gone\tGone.esp\r\n").unwrap();
        let names = vec!["Here".to_string(), "Gone".to_string()];
        let s = scan(&home, None, &names, true);
        assert!(!s.unread);
        assert_eq!(s.new_folders, ["Copied In"]);
        assert_eq!(s.folders["Here"].plugins, ["Here.esp"]);
        assert_eq!(s.gone["gone"], ["Gone.esp"]);
        assert!(s.covers("Gone") && s.covers("Copied In") && !s.covers("Other"));
        // A scan by the rows alone looks for nothing else.
        assert!(scan(&home, None, &names, false).new_folders.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_selected_row_stays_selected_when_its_folder_changes_letter_case() {
        let mut rows = vec![ModRow::module("Pack", true), ModRow::module("Other", true)];
        let mut selected = ModSelection::default();
        selected.click(crate::mod_select::ClickKind::Plain, "Pack", &["Pack", "Other"]);
        let found = ["PACK".to_string(), "Other".to_string()];
        select_new_case(&mut selected, &rows, &found);
        assert_eq!(add_found_rows(&mut rows, &found, false), 0);
        assert_eq!(rows[0].name, "PACK");
        assert!(selected.contains("PACK") && !selected.contains("Other"));
        assert_eq!(selected.len(), 1);
    }

    #[test]
    fn the_fingerprint_changes_only_when_the_files_do() {
        let (home, root) = home("print");
        std::fs::create_dir_all(home.mods().join("Pack")).unwrap();
        let names = vec!["Pack".to_string()];
        let first = scan(&home, None, &names, true).print;
        assert_eq!(first, scan(&home, None, &names, false).print, "a full scan with nothing new reads the same");
        std::fs::write(home.mods().join("Pack").join("a.txt"), b"x").unwrap();
        let second = scan(&home, None, &names, true).print;
        assert_ne!(first, second);
        std::fs::remove_dir_all(home.mods().join("Pack")).unwrap();
        assert_ne!(second, scan(&home, None, &names, true).print);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_fingerprint_ignores_row_order_and_sees_a_plugin_replaced_in_place() {
        let (home, root) = home("order");
        for name in ["A", "B"] {
            std::fs::create_dir_all(home.mods().join(name)).unwrap();
        }
        let plugin = home.mods().join("A").join("A.esp");
        std::fs::write(&plugin, b"TES4").unwrap();
        let ab = vec!["A".to_string(), "B".to_string()];
        let ba = vec!["B".to_string(), "A".to_string()];
        let first = scan(&home, None, &ab, true).print;
        assert_eq!(first, scan(&home, None, &ba, true).print, "a drag changes no file");
        std::fs::write(&plugin, b"TES4 and more").unwrap();
        assert_ne!(first, scan(&home, None, &ab, true).print, "same name, new size");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unreadable_mods_folder_is_not_a_scan() {
        let (home, root) = home("unread");
        std::fs::remove_dir_all(home.mods()).unwrap();
        let s = scan(&home, None, &["Pack".to_string()], true);
        assert!(s.unread && s.folders.is_empty() && s.gone.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn found_folders_start_off_and_a_changed_case_is_taken() {
        let mut rows = vec![ModRow::module("Foo", true), ModRow::divider("Sep")];
        let added = add_found_rows(&mut rows, &["foo".to_string(), "New".to_string()], false);
        assert_eq!(added, 1);
        let seen: Vec<(&str, bool)> = rows.iter().map(|r| (r.name.as_str(), r.on)).collect();
        assert_eq!(seen, [("foo", true), ("Sep", false), ("New", false)]);
    }

    #[test]
    fn a_folder_named_in_another_case_than_its_row_is_found_not_gone() {
        let (home, root) = home("case");
        std::fs::create_dir_all(home.mods().join("Foo")).unwrap();
        std::fs::write(home.mods().join("Foo").join("Foo.esp"), b"TES4").unwrap();
        // The row says `foo`, the disk says `Foo`: a full scan goes by the disk.
        let s = scan(&home, None, &["foo".to_string()], true);
        assert!(!s.gone.contains_key("foo"), "the folder is there, in another case");
        assert_eq!(s.folders["Foo"].plugins, ["Foo.esp"]);
        assert!(s.covers("foo"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
