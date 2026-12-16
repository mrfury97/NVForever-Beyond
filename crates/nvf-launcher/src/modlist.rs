//! Mod-list rules that do not draw the window: names, priority,
//! a profile comparison, archive names, and a pack of the three list files.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A folder at the top of the mods folder that is not a mod: an asset or installer folder, a
/// folder the game writes, a separator's (`fnv_install::plugins::not_a_mod_folder`).
pub fn is_tool_dir(name: &str) -> bool {
    fnv_install::plugins::not_a_mod_folder(name)
}

/// Each mod's plugins, `mod<TAB>plugin` a line, in the launcher home: what a mod held when its
/// folder was last there, so a missing mod's plugins can keep their places.
pub const MOD_PLUGINS: &str = "mod-plugins.txt";

/// [`MOD_PLUGINS`] by mod name in lower case. A line without a tab is skipped.
pub fn read_mod_plugins(text: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in text.lines() {
        if let Some((name, plugin)) = line.trim_start_matches('\u{feff}').split_once('\t') {
            out.entry(name.to_ascii_lowercase()).or_default().insert(plugin.trim_end().to_string());
        }
    }
    out
}

pub fn mod_plugins_text(map: &BTreeMap<String, BTreeSet<String>>) -> String {
    map.iter().flat_map(|(name, plugins)| plugins.iter().map(move |plugin| format!("{name}\t{plugin}\r\n"))).collect()
}

/// The mod folders under `mods`, in name order. `None` when the folder could not be read.
pub fn mod_folders(mods: &Path) -> Option<Vec<String>> {
    let mut found: Vec<String> = std::fs::read_dir(mods)
        .ok()?
        .flatten()
        // A directory link is a mod folder. A file is not.
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| !is_tool_dir(name))
        .collect();
    found.sort_by_key(|name| name.to_ascii_lowercase());
    Some(found)
}

/// `mod-order.txt` of `home_root` with every folder of `mods` it does not name added at the
/// bottom, off, and the names added. `None` when nothing is new, or when there is no list yet
/// (then everything is on). The game loads a folder the list does not name, so this runs before
/// a start.
pub fn list_with_new_folders(home_root: &Path, mods: &Path) -> Option<(Vec<fnv_install::mod_order::ModLine>, Vec<String>)> {
    let text = std::fs::read_to_string(home_root.join("mod-order.txt")).ok()?;
    let mut rows = fnv_install::mod_order::read_mod_order(&text);
    let mut added = Vec::new();
    for name in mod_folders(mods)? {
        if !rows.iter().any(|row| !row.separator && row.name.eq_ignore_ascii_case(&name)) {
            added.push(name.clone());
            rows.push(fnv_install::mod_order::ModLine::module(name, false));
        }
    }
    (!added.is_empty()).then_some((rows, added))
}

/// A mod's priority as the Priority column shows it: 0 at the top, one more per mod down the
/// list. A higher number sits lower and wins a loose-file overwrite (the page's rows are lowest
/// priority first). [design] To read the same as MO2's column, where the top mod is 0 and the
/// number grows downward [hypothesis: as MO2's public guides show it; to confirm on a running
/// MO2].
pub fn priority(index: usize) -> usize {
    index
}

/// Where a new mod goes in a list of `rows` rows: under the row `below`, or at the bottom (the
/// highest priority) when `below` is `None` or past the end.
pub fn new_mod_position(rows: usize, below: Option<usize>) -> usize {
    below.map_or(rows, |i| i.saturating_add(1).min(rows))
}

/// The folders a mod puts below `Data` whose files the game (or a script extender) reads loose
/// [design: the installer's list, used for "does this hold game files" and "where is the mod's
/// root"]. It is wider than the engine's file-system list: `config`, `uio` and `plugins` are
/// taken to hold files the extenders read [hypothesis].
pub const DATA_FOLDERS: &[&str] = &[
    "meshes", "textures", "sound", "music", "video", "menus", "interface", "scripts", "facegen", "shaders", "lodsettings", "trees", "materials", "distantlod", "lsdata", "nvse", "config", "uio", "plugins",
];

/// `name` is one of [`DATA_FOLDERS`], without regard to case.
pub fn is_data_folder(name: &str) -> bool {
    DATA_FOLDERS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// A plugin or an archive: a file the game loads from the top of `Data`.
pub fn is_plugin_or_archive(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".esm") || l.ends_with(".esp") || l.ends_with(".bsa") || l.ends_with(".ba2")
}

/// What a folder holds, for the line under its name. `files` are Data-relative keys
/// (`mod_file_keys`). A folder holds game files when it has a plugin or an archive, or a file
/// below one of [`DATA_FOLDERS`]; a sound-only, interface-only or NVSE-only mod is not "no game
/// files".
pub fn folder_kind(files: &[String]) -> &'static str {
    if files.is_empty() {
        return "empty";
    }
    let game = files.iter().any(|f| {
        let mut parts = f.split(['/', '\\']);
        let first = parts.next().unwrap_or(f);
        let last = f.rsplit(['/', '\\']).next().unwrap_or(f);
        is_plugin_or_archive(last) || (parts.next().is_some() && is_data_folder(first))
    });
    if game { "" } else { "no game files" }
}

/// What a mod's folder holds for the game: `data` for files the game reads below `Data`,
/// `game-root` for files it reads beside the game's program (a `.dll`, an `.ini`, an `.exe`),
/// both, or `""` when it holds neither. `files` are the Data-relative keys (`mod_file_keys`),
/// `roots` the folder's own top-level names. Mod Organizer 2's own `meta.ini` (`is_mo2_meta`:
/// MO2's record of the mod, not a file for the game) is not a game-root file.
pub fn folder_type(files: &[String], roots: &[String]) -> &'static str {
    let root_file = |name: &str| {
        let lower = name.to_ascii_lowercase();
        !lower.contains(['/', '\\']) && !is_mo2_meta(&lower) && [".exe", ".dll", ".ini", ".bat", ".lnk"].iter().any(|e| lower.ends_with(e))
    };
    let data_file = |file: &str| {
        let lower = file.to_ascii_lowercase();
        lower.contains(['/', '\\']) || [".esm", ".esp", ".bsa", ".ba2"].iter().any(|e| lower.ends_with(e))
    };
    let has_data = roots.iter().any(|r| r.eq_ignore_ascii_case("data")) || files.iter().any(|f| data_file(f));
    let has_root = roots.iter().any(|r| root_file(r));
    match (has_data, has_root) {
        (true, true) => "data+game-root",
        (true, false) => "data",
        (false, true) => "game-root",
        (false, false) => "",
    }
}

/// Mod Organizer 2's per-mod `meta.ini` at the top of a mod folder [observed: a Mod Organizer 2
/// instance's `mods` folder read on 2026-12-02, where 1798 of its 1803 mod folders hold one;
/// the one opened starts with a `[General]` section holding `modid`, `version`,
/// `installationFile` and `notes`] [design: the game never reads it].
pub fn is_mo2_meta(name: &str) -> bool {
    name.eq_ignore_ascii_case("meta.ini")
}

/// Archive file names in a mod folder. The mod list does not print them.
#[allow(dead_code)]
pub fn bsa_names(files: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    for file in files {
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".bsa") || lower.ends_with(".ba2") {
            names.push(name.to_string());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Loose files in `incoming` that an enabled mod already has.
pub fn clashes_with(incoming: &[String], enabled: &[(&str, &[String])]) -> Vec<String> {
    let mut out = Vec::new();
    for file in incoming {
        let key = file.replace('\\', "/").to_ascii_lowercase();
        for (mod_name, files) in enabled {
            if files.iter().any(|f| f.replace('\\', "/").eq_ignore_ascii_case(&key)) {
                out.push(format!("{file}  (also in {mod_name})"));
                break;
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What differs between two profiles' mod lists and load orders. The page does not draw this.
#[allow(dead_code)]
pub fn compare_lists(left_name: &str, left_mods: &[(String, bool)], right_name: &str, right_mods: &[(String, bool)], left_plugins: &[String], right_plugins: &[String]) -> String {
    let mut lines = Vec::new();
    let left_set: BTreeSet<_> = left_mods.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    let right_set: BTreeSet<_> = right_mods.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    for (name, _) in left_mods {
        if !right_set.contains(&name.to_ascii_lowercase()) {
            lines.push(format!("{name} is only in {left_name}"));
        }
    }
    for (name, _) in right_mods {
        if !left_set.contains(&name.to_ascii_lowercase()) {
            lines.push(format!("{name} is only in {right_name}"));
        }
    }
    let left_order: Vec<_> = left_mods.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    let right_order: Vec<_> = right_mods.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    if left_order != right_order {
        lines.push("The mod list order differs.".into());
    }
    let lp: BTreeSet<_> = left_plugins.iter().map(|n| n.to_ascii_lowercase()).collect();
    let rp: BTreeSet<_> = right_plugins.iter().map(|n| n.to_ascii_lowercase()).collect();
    for name in left_plugins {
        if !rp.contains(&name.to_ascii_lowercase()) {
            lines.push(format!("{name} is only in {left_name}'s load order"));
        }
    }
    for name in right_plugins {
        if !lp.contains(&name.to_ascii_lowercase()) {
            lines.push(format!("{name} is only in {right_name}'s load order"));
        }
    }
    if left_plugins.iter().map(|n| n.to_ascii_lowercase()).collect::<Vec<_>>() != right_plugins.iter().map(|n| n.to_ascii_lowercase()).collect::<Vec<_>>() {
        lines.push("The load order differs.".into());
    }
    if lines.is_empty() {
        "The two profiles match.".into()
    } else {
        lines.join("\n")
    }
}

/// What is wrong with one master of an enabled plugin. Any of these makes the game leave
/// the plugin out, and with it every plugin that needs it [documented:
/// `fnv_esm::loadorder::drop_unloadable`, used by the game's `world::open_plugins`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MasterProblem {
    /// No file of that name the game opens: not in a mod folder that is on, not loose at
    /// the top of the mods folder, not in Data.
    Missing(String),
    /// The file is there, but the plugin is off (so not in the load order).
    Off(String),
    /// On, but it loads after the plugin that needs it.
    Later(String),
    /// On and before it, but the game leaves that master out for its own masters.
    Dropped(String),
}

impl MasterProblem {
    pub fn master(&self) -> &str {
        match self {
            Self::Missing(m) | Self::Off(m) | Self::Later(m) | Self::Dropped(m) => m,
        }
    }

    /// One line for a tooltip.
    pub fn line(&self) -> String {
        match self {
            Self::Missing(m) => format!("{m} is missing: not in a mod folder that is on, the top of the mods folder, or Data."),
            Self::Off(m) => format!("{m} is off."),
            Self::Later(m) => format!("{m} loads after this plugin."),
            Self::Dropped(m) => format!("{m} is left out itself (its own masters)."),
        }
    }
}

/// The master check of one enabled plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MasterCheck {
    /// The game leaves this plugin out, for these reasons.
    Problems(Vec<MasterProblem>),
    /// The header could not be read for masters, so nothing is known.
    CantCheck(&'static str),
}

/// The master checks of the enabled plugins, by lowercase name. A plugin whose masters are
/// all fine has no entry, nor has a plugin with no file (the list marks it missing on its
/// own; the game leaves it out too, so its dependents are flagged).
///
/// `order` is the load order, first loaded first, with each plugin's on/off. `files` holds
/// the lowercase names that have a file the game opens: a mod folder that is on, the top of
/// the mods folder, or Data (`fnv_install::plugins::layered_plugin_files`, the game's own
/// lookup on a start through the launcher).
/// `masters` holds what each file's header gave (`fnv_install::plugins::read_masters`).
/// One pass in load order is enough, because a master loads first [documented:
/// `drop_unloadable`].
pub fn check_masters(order: &[(String, bool)], files: &HashSet<String>, masters: &HashMap<String, fnv_install::plugins::Masters>) -> HashMap<String, MasterCheck> {
    use fnv_install::plugins::Masters;
    let mut at: HashMap<String, usize> = HashMap::new();
    for (i, (name, on)) in order.iter().enumerate() {
        if *on {
            at.entry(name.to_ascii_lowercase()).or_insert(i);
        }
    }
    let mut out = HashMap::new();
    let mut left_out: HashSet<String> = HashSet::new();
    for (i, (name, on)) in order.iter().enumerate() {
        if !on {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if !files.contains(&key) {
            left_out.insert(key);
            continue;
        }
        let listed = match masters.get(&key) {
            Some(Masters::Listed(listed)) => listed,
            Some(Masters::Compressed) => {
                out.insert(key, MasterCheck::CantCheck("Its header is compressed, so its masters are not read here."));
                continue;
            }
            Some(Masters::Unreadable) | None => {
                out.insert(key, MasterCheck::CantCheck("Its header could not be read."));
                continue;
            }
        };
        let mut problems = Vec::new();
        for master in listed {
            let mk = master.to_ascii_lowercase();
            let problem = if !files.contains(&mk) {
                MasterProblem::Missing(master.clone())
            } else {
                match at.get(&mk) {
                    None => MasterProblem::Off(master.clone()),
                    Some(&m) if m > i => MasterProblem::Later(master.clone()),
                    Some(_) if left_out.contains(&mk) => MasterProblem::Dropped(master.clone()),
                    Some(_) => continue,
                }
            };
            problems.push(problem);
        }
        if !problems.is_empty() {
            left_out.insert(key.clone());
            out.insert(key, MasterCheck::Problems(problems));
        }
    }
    out
}

/// How many enabled plugins the game would leave out for their masters.
pub fn plugins_left_out(checks: &HashMap<String, MasterCheck>) -> usize {
    checks.values().filter(|c| matches!(c, MasterCheck::Problems(_))).count()
}

/// Move masters up among the plugins that are not locked. `readable` is false when a header could not be read.
pub fn masters_first(names: &[String], locked: &[bool], esm: &[bool], readable: bool) -> Result<Vec<String>, String> {
    if !readable {
        return Err("A plugin header could not be read. The load order was not moved.".into());
    }
    if names.len() != locked.len() || names.len() != esm.len() {
        return Err("The load order was not moved.".into());
    }
    let mut unlocked_masters = Vec::new();
    let mut unlocked_rest = Vec::new();
    for (i, name) in names.iter().enumerate() {
        if locked[i] {
            continue;
        }
        if esm[i] || name.to_ascii_lowercase().ends_with(".esm") {
            unlocked_masters.push(name.clone());
        } else {
            unlocked_rest.push(name.clone());
        }
    }
    let mut masters = unlocked_masters.into_iter();
    let mut rest = unlocked_rest.into_iter();
    let mut out = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        if locked[i] {
            out.push(name.clone());
        } else if let Some(master) = masters.next() {
            out.push(master);
        } else if let Some(plugin) = rest.next() {
            out.push(plugin);
        }
    }
    Ok(out)
}

const PACK_FILES: [&str; 3] = ["modlist.txt", "plugins.txt", "loadorder.txt"];

/// A zip of the three list files and nothing else. The page no longer has Export. The test still checks it.
#[allow(dead_code)]
pub fn write_pack(dir: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let file = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    for name in PACK_FILES {
        let path = dir.join(name);
        if !path.is_file() {
            return Err(format!("{name} is missing. The pack was not written."));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut zip, &bytes).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Reads a pack. Any file other than the three lists is refused. Nothing is deployed.
/// The page no longer has Import. The test still checks it.
#[allow(dead_code)]
pub fn read_pack(pack: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(pack).map_err(|e| format!("{}: {e}", pack.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map(|n| n.replace('\\', "/")).unwrap_or_default();
        if name.ends_with('/') {
            return Err("That pack has a folder in it. It was not read.".into());
        }
        let base = name.rsplit('/').next().unwrap_or(&name);
        if !PACK_FILES.contains(&base) || name.contains("..") {
            return Err(format!("{name} is not a list file. The pack was not read."));
        }
        names.push((i, base.to_string()));
    }
    if names.len() != 3 {
        return Err("That pack does not hold the three list files.".into());
    }
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    for (i, base) in names {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).map_err(|e| e.to_string())?;
        std::fs::write(dest.join(&base), bytes).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(())
}

/// Keeps the newest `cap` copies of the three lists under `history/`.
pub fn keep_history(profile: &Path, cap: usize) -> Result<(), String> {
    let history = profile.join("history");
    std::fs::create_dir_all(&history).map_err(|e| format!("{}: {e}", history.display()))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let dir = history.join(stamp.to_string());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for name in PACK_FILES {
        let src = profile.join(name);
        if src.is_file() {
            std::fs::copy(&src, dir.join(name)).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&history).map_err(|e| format!("{}: {e}", history.display()))?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    while dirs.len() > cap {
        if let Some(old) = dirs.first() {
            let _ = std::fs::remove_dir_all(old);
            dirs.remove(0);
        }
    }
    Ok(())
}

/// The newest dated copy of a profile's lists. The page no longer has a separate Put back. The test still checks it.
#[allow(dead_code)]
pub fn newest_history(profile: &Path) -> Option<PathBuf> {
    let history = profile.join("history");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&history).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs.pop()
}

pub fn append_log(path: &Path, line: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(file, "{line}").map_err(|e| format!("{}: {e}", path.display()))
}

/// A list and its lock side file with the mod `from` renamed `to`, written back in MO2's form
/// (`modlist_text`) and the side file's (`locks_text`); `None` when the list does not hold
/// `from`. `rows` is the list as read (lowest priority first). Order, on/off, locks and the
/// separators' colours and folds are kept. [design]
pub fn rename_in_list(mut rows: Vec<fnv_install::mod_order::ModLine>, locks: &str, from: &str, to: &str) -> Option<(String, String)> {
    fnv_install::mod_order::apply_side_file(&mut rows, locks);
    if !rows.iter().any(|r| !r.separator && r.name.eq_ignore_ascii_case(from)) {
        return None;
    }
    // A line already naming `to` is stale (a mod of that name removed while this list was
    // closed): it goes, so the list does not name the renamed mod twice.
    rows.retain(|r| r.separator || !r.name.eq_ignore_ascii_case(to));
    let mut hit = false;
    for row in rows.iter_mut().filter(|r| !r.separator && r.name.eq_ignore_ascii_case(from)) {
        row.name = to.to_string();
        hit = true;
    }
    hit.then(|| (fnv_install::mod_order::modlist_text(&rows), fnv_install::mod_order::locks_text(&rows)))
}

/// Moves a mod's launcher-side folder (`mod-meta/<from>`: its note, install source and
/// installer choices) to `mod-meta/<to>`. One already at `<to>`, left by a mod removed earlier,
/// goes into `recycle` first. Nothing to move is not an error. [design]
pub fn move_mod_meta(meta: &Path, recycle: &Path, from: &str, to: &str) -> Result<(), String> {
    let src = meta.join(from);
    if !src.is_dir() {
        return Ok(());
    }
    let dest = meta.join(to);
    if dest.exists() {
        std::fs::create_dir_all(recycle).map_err(|e| format!("{}: {e}", recycle.display()))?;
        let mut aside = recycle.join(format!("mod-meta {to}"));
        if aside.exists() {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            aside = recycle.join(format!("mod-meta {to} {stamp}"));
        }
        std::fs::rename(&dest, &aside).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    std::fs::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))
}

#[cfg(test)]
mod rename_tests {
    use super::{move_mod_meta, rename_in_list};
    use fnv_install::mod_order::{read_mod_order, read_modlist};

    #[test]
    fn a_rename_keeps_the_order_the_locks_and_the_separators() {
        let list = "+Top\r\n-Armour_separator\r\n+Old Name\r\n-Off Mod\r\n";
        let locks = "Old Name\r\nsep:Armour\t#FF0000\t1\r\n";
        let (list2, locks2) = rename_in_list(read_modlist(list), locks, "old name", "New Name").unwrap();
        assert_eq!(list2, "+Top\r\n-Armour_separator\r\n+New Name\r\n-Off Mod\r\n");
        assert_eq!(locks2, "New Name\r\nsep:Armour\t#FF0000\t1\r\n");
        // The home's mod-order.txt is read the same way and written in the same form.
        assert!(rename_in_list(read_mod_order(list), "", "Old Name", "New Name").is_some());
        // A stale line under the new name goes; the renamed mod keeps its own place and state.
        let stale = "+New Name\r\n+Old Name\r\n";
        let (list3, _) = rename_in_list(read_modlist(stale), "", "Old Name", "New Name").unwrap();
        assert_eq!(list3, "+New Name\r\n");
        // A list without the mod is left alone.
        assert!(rename_in_list(read_modlist(list), locks, "Elsewhere", "New Name").is_none());
    }

    #[test]
    fn the_mod_meta_folder_follows_and_a_stale_one_goes_to_recycle() {
        let t = std::env::temp_dir().join(format!("nvf-rename-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (meta, recycle) = (t.join("mod-meta"), t.join("recycle"));
        std::fs::create_dir_all(meta.join("Old")).unwrap();
        std::fs::write(meta.join("Old").join("source.txt"), "C:/downloads/old.7z\n\n2026").unwrap();
        std::fs::create_dir_all(meta.join("New")).unwrap();
        std::fs::write(meta.join("New").join("note.txt"), "left by a removed mod").unwrap();
        move_mod_meta(&meta, &recycle, "Old", "New").unwrap();
        assert!(!meta.join("Old").exists());
        assert_eq!(std::fs::read_to_string(meta.join("New").join("source.txt")).unwrap(), "C:/downloads/old.7z\n\n2026");
        assert_eq!(std::fs::read_to_string(recycle.join("mod-meta New").join("note.txt")).unwrap(), "left by a removed mod");
        // A mod with no launcher-side folder: nothing to do.
        move_mod_meta(&meta, &recycle, "Never", "Other").unwrap();
        std::fs::remove_dir_all(&t).ok();
    }
}

/// Each plugin's mod index, in list order: its place among the plugins that load (on, and not
/// `left_out`: missing, unreadable or left out for its masters), counted from 0, which is the first byte of the form IDs it adds.
/// `None` for a plugin that does not load, and for one past the 255th: 0xFE is the last index a
/// plugin can get, since IDs starting FF are the forms made at run time (the mod index is a
/// loaded form ID's top byte: docs/spec-notes/esm.md "FormIDs and load order",
/// ext-forms.md §3; loading more than 255 plugins is #1758). `active` and `left_out` are the
/// same length as the list.
pub fn load_indices(active: &[bool], left_out: &[bool]) -> Vec<Option<u8>> {
    let mut next: usize = 0;
    active
        .iter()
        .enumerate()
        .map(|(i, &on)| {
            if !on || left_out.get(i).copied().unwrap_or(false) {
                return None;
            }
            let here = next;
            next += 1;
            u8::try_from(here).ok().filter(|&b| b <= 0xFE)
        })
        .collect()
}

#[cfg(test)]
mod load_index_tests {
    use super::load_indices;

    #[test]
    fn only_plugins_that_load_take_an_index() {
        let active = [true, false, true, true];
        let left_out = [false, false, true, false];
        // The off plugin and the one left out for its masters have none; the others count on.
        assert_eq!(load_indices(&active, &left_out), [Some(0), None, None, Some(1)]);
    }

    #[test]
    fn past_the_last_index_there_is_none() {
        let active = vec![true; 257];
        let left_out = vec![false; 257];
        let got = load_indices(&active, &left_out);
        assert_eq!(got[254], Some(0xFE));
        assert_eq!(got[255], None);
        assert_eq!(got[256], None);
    }
}

#[cfg(test)]
mod master_check_tests {
    use super::{check_masters, plugins_left_out, MasterCheck, MasterProblem};
    use fnv_install::plugins::Masters;
    use std::collections::{HashMap, HashSet};

    fn order(rows: &[(&str, bool)]) -> Vec<(String, bool)> {
        rows.iter().map(|(n, on)| (n.to_string(), *on)).collect()
    }

    fn files(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_ascii_lowercase()).collect()
    }

    fn masters(rows: &[(&str, Masters)]) -> HashMap<String, Masters> {
        rows.iter().map(|(n, m)| (n.to_ascii_lowercase(), m.clone())).collect()
    }

    fn needs(names: &[&str]) -> Masters {
        Masters::Listed(names.iter().map(|n| n.to_string()).collect())
    }

    #[test]
    fn a_plugin_with_its_masters_on_and_first_is_fine() {
        let o = order(&[("FalloutNV.esm", true), ("Mod.esp", true)]);
        let checks = check_masters(&o, &files(&["FalloutNV.esm", "Mod.esp"]), &masters(&[("FalloutNV.esm", needs(&[])), ("mod.esp", needs(&["falloutnv.esm"]))]));
        assert!(checks.is_empty());
    }

    #[test]
    fn missing_off_and_later_masters() {
        let o = order(&[("FalloutNV.esm", true), ("Mod.esp", true), ("Off.esm", false), ("Late.esm", true)]);
        let f = files(&["FalloutNV.esm", "Mod.esp", "Off.esm", "Late.esm"]);
        let m = masters(&[("FalloutNV.esm", needs(&[])), ("Mod.esp", needs(&["FalloutNV.esm", "Gone.esm", "Off.esm", "Late.esm"])), ("Late.esm", needs(&["FalloutNV.esm"]))]);
        let checks = check_masters(&o, &f, &m);
        assert_eq!(
            checks.get("mod.esp"),
            Some(&MasterCheck::Problems(vec![MasterProblem::Missing("Gone.esm".into()), MasterProblem::Off("Off.esm".into()), MasterProblem::Later("Late.esm".into())]))
        );
        assert_eq!(checks.len(), 1);
        assert_eq!(plugins_left_out(&checks), 1);
    }

    #[test]
    fn a_plugin_whose_master_is_left_out_goes_too() {
        let o = order(&[("FalloutNV.esm", true), ("Base.esm", true), ("Patch.esp", true)]);
        let f = files(&["FalloutNV.esm", "Base.esm", "Patch.esp"]);
        let m = masters(&[("FalloutNV.esm", needs(&[])), ("Base.esm", needs(&["Gone.esm"])), ("Patch.esp", needs(&["Base.esm"]))]);
        let checks = check_masters(&o, &f, &m);
        assert_eq!(checks.get("patch.esp"), Some(&MasterCheck::Problems(vec![MasterProblem::Dropped("Base.esm".into())])));
        assert_eq!(plugins_left_out(&checks), 2);
        // A plugin with no file is left out by the game; one that needs it is flagged.
        let o = order(&[("Base.esm", true), ("Patch.esp", true)]);
        let checks = check_masters(&o, &files(&["Patch.esp"]), &masters(&[("Patch.esp", needs(&["Base.esm"]))]));
        assert_eq!(checks.get("patch.esp"), Some(&MasterCheck::Problems(vec![MasterProblem::Missing("Base.esm".into())])));
    }

    #[test]
    fn a_compressed_or_unreadable_header_is_not_checked_and_not_counted() {
        let o = order(&[("Packed.esp", true), ("Broken.esp", true), ("Off.esp", false)]);
        let checks = check_masters(&o, &files(&["Packed.esp", "Broken.esp", "Off.esp"]), &masters(&[("Packed.esp", Masters::Compressed), ("Broken.esp", Masters::Unreadable), ("Off.esp", needs(&["Gone.esm"]))]));
        assert!(matches!(checks.get("packed.esp"), Some(MasterCheck::CantCheck(_))));
        assert!(matches!(checks.get("broken.esp"), Some(MasterCheck::CantCheck(_))));
        // A plugin that is off is not checked.
        assert!(!checks.contains_key("off.esp"));
        assert_eq!(plugins_left_out(&checks), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_plugins_file_round_trips_by_name_without_case() {
        let map = read_mod_plugins("\u{feff}Pack\tOne.esp\r\npack\tTwo.esp\r\nno tab\r\n");
        assert_eq!(map["pack"].iter().collect::<Vec<_>>(), ["One.esp", "Two.esp"]);
        assert_eq!(read_mod_plugins(&mod_plugins_text(&map)), map);
    }

    #[test]
    fn new_folders_are_listed_off_only_once_there_is_a_list() {
        let home = std::env::temp_dir().join(format!("nvf-new-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let mods = home.join("mods");
        for name in ["Listed", "Copied In", "meshes"] {
            std::fs::create_dir_all(mods.join(name)).unwrap();
        }
        assert!(list_with_new_folders(&home, &mods).is_none(), "no list yet: every folder stays on");
        std::fs::write(home.join("mod-order.txt"), "+Gone\r\n+Listed\r\n").unwrap();
        let (rows, added) = list_with_new_folders(&home, &mods).unwrap();
        assert_eq!(added, ["Copied In"], "the hand-copied folder is the one added");
        let seen: Vec<(&str, bool)> = rows.iter().map(|r| (r.name.as_str(), r.on)).collect();
        assert_eq!(seen, [("Listed", true), ("Gone", true), ("Copied In", false)]);
        std::fs::write(home.join("mod-order.txt"), fnv_install::mod_order::modlist_text(&rows)).unwrap();
        assert!(list_with_new_folders(&home, &mods).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn tool_folders_are_not_mods() {
        assert!(is_tool_dir("Meshes"));
        assert!(is_tool_dir("fomod"));
        assert!(is_tool_dir("meta"));
        assert!(!is_tool_dir("A World of Pain"));
        // Folders the game writes at the top of the mods folder, and a separator's folder.
        assert!(is_tool_dir("Config"));
        assert!(is_tool_dir("GameRoot"));
        assert!(is_tool_dir("NVSE"));
        assert!(is_tool_dir("Weapons_separator"));
    }

    #[test]
    fn the_bottom_mod_has_the_higher_priority() {
        // The rows are lowest priority first, so the top one (index 0) shows 0 and the bottom
        // one, which wins, shows the highest number. This test asserted the reverse before
        // (priority(0, 3) == 3), which put the highest number on the row that loses.
        assert_eq!(priority(0), 0);
        assert_eq!(priority(2), 2);
        assert!(priority(2) > priority(0));
    }

    #[test]
    fn a_new_mod_goes_under_its_row_or_to_the_bottom() {
        assert_eq!(new_mod_position(3, None), 3);
        assert_eq!(new_mod_position(3, Some(0)), 1);
        assert_eq!(new_mod_position(3, Some(2)), 3);
        assert_eq!(new_mod_position(3, Some(9)), 3);
        assert_eq!(new_mod_position(0, None), 0);
    }

    #[test]
    fn an_empty_folder_is_named() {
        assert_eq!(folder_kind(&[]), "empty");
        assert_eq!(folder_kind(&["readme.txt".into()]), "no game files");
        assert_eq!(folder_kind(&["meshes/a.nif".into()]), "");
        // Mods with no plugin, mesh or texture still hold game files.
        assert_eq!(folder_kind(&["sound/fx/gun.wav".into()]), "");
        assert_eq!(folder_kind(&["menus/prefabs/a.xml".into()]), "");
        assert_eq!(folder_kind(&["nvse/plugins/thing.dll".into()]), "");
        assert_eq!(folder_kind(&["Archive - Main.bsa".into()]), "");
        // A readme in a folder named like one, or a loose file with such a name, does not.
        assert_eq!(folder_kind(&["docs/readme.txt".into(), "sound".into()]), "no game files");
        assert_eq!(folder_kind(&["fomod/moduleconfig.xml".into()]), "no game files");
    }

    #[test]
    fn a_folder_says_where_its_files_go() {
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(folder_type(&[], &[]), "");
        // A readme is neither: the list shows the "no game files" warning instead.
        assert_eq!(folder_type(&names(&["readme.txt"]), &names(&["readme.txt"])), "");
        assert_eq!(folder_type(&names(&["meshes/a.nif", "Textures/a.dds"]), &names(&["meshes", "Textures"])), "data");
        assert_eq!(folder_type(&names(&["FalloutNV.esm"]), &names(&["FalloutNV.esm"])), "data");
        // A Data folder keeps its contents' keys Data-relative; the .dll beside it is not in them.
        assert_eq!(folder_type(&names(&["textures/a.dds"]), &names(&["Data", "d3d9.dll"])), "data+game-root");
        assert_eq!(folder_type(&names(&["d3d9.dll", "nvse.ini"]), &names(&["d3d9.dll", "nvse.ini"])), "game-root");
        // MO2's meta.ini beside a mod's Data files is not a game-root file.
        assert_eq!(folder_type(&names(&["meshes/a.nif", "Mod.esp"]), &names(&["meshes", "Mod.esp", "meta.ini"])), "data");
        assert_eq!(folder_type(&names(&["Meta.INI"]), &names(&["Meta.INI"])), "");
    }

    #[test]
    fn archive_names_skip_loose_files() {
        let names = bsa_names(&["meshes/a.nif".into(), "Foo.bsa".into(), "bar.BA2".into(), "Foo.bsa".into()]);
        assert_eq!(names, vec!["Foo.bsa".to_string(), "bar.BA2".to_string()]);
    }

    #[test]
    fn two_profiles_name_what_differs() {
        let left = vec![("A".into(), true), ("B".into(), false)];
        let right = vec![("B".into(), true), ("C".into(), true)];
        let text = compare_lists("One", &left, "Two", &right, &["A.esp".into()], &["A.esp".into(), "B.esp".into()]);
        assert!(text.contains("A is only in One"));
        assert!(text.contains("C is only in Two"));
        assert!(text.contains("B.esp is only in Two"));
    }

    #[test]
    fn masters_first_leaves_a_locked_row() {
        let names = vec!["Mod.esp".into(), "FalloutNV.esm".into(), "Patch.esp".into(), "DeadMoney.esm".into()];
        let locked = vec![false, true, false, false];
        let esm = vec![false, true, false, true];
        let out = masters_first(&names, &locked, &esm, true).unwrap();
        assert_eq!(out[1], "FalloutNV.esm");
        assert!(out[0].ends_with(".esm") || out[2].ends_with(".esm") || out[3].ends_with(".esm"));
        assert!(masters_first(&names, &locked, &esm, false).is_err());
    }

    #[test]
    fn a_pack_is_only_the_three_lists() {
        let root = std::env::temp_dir().join(format!("nvf-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("Road");
        std::fs::create_dir_all(&dir).unwrap();
        for name in PACK_FILES {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let pack = root.join("Road.zip");
        write_pack(&dir, &pack).unwrap();
        let extra = root.join("bad.zip");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&extra).unwrap());
            zip.start_file("modlist.txt", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, b"+A\n").unwrap();
            zip.start_file("notes.txt", zip::write::SimpleFileOptions::default()).unwrap();
            zip.finish().unwrap();
        }
        let dest = root.join("out");
        assert!(read_pack(&extra, &dest).is_err());
        read_pack(&pack, &dest).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("plugins.txt")).unwrap(), "plugins.txt");
        keep_history(&dir, 2).unwrap();
        keep_history(&dir, 2).unwrap();
        keep_history(&dir, 2).unwrap();
        let n = std::fs::read_dir(dir.join("history")).unwrap().count();
        assert!(n <= 2);
        assert!(newest_history(&dir).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
