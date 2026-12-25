//! Mods' own files: the INI files under `Data\Config` that LU, ShowOff and MCM read and
//! write, and the file queries of JIP and LU (FileExists, GetFilesInFolder)
//! [documented: their pages; observed: the peer's ini-files and plugin-odds sets in the
//! original game].
//!
//! NVForever never writes into the game folder (install-layout.md): a file a mod writes
//! goes under NVForever's own layer over Data (`fnv_install::EngineHome::mods`), at the
//! same path, and readers look there first, then in the game's Data (owner-review.md,
//! J9: "writers write only under NVForever's own engine-home folder, mirroring the
//! relative path; readers prefer that copy"). Without a write root (a headless run, a test
//! run in the player's home) the writes stay in memory for the session.

use crate::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// The host's answer for a path in the archives too: 0 none, 1 a loose file, 2 inside an
/// archive.
pub type Lookup = Arc<dyn Fn(&str) -> u8 + Send + Sync>;

/// The host's reader of a Data path, archives included.
pub type Reader = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// The host's loose files under a Data folder (lower case, `\`-separated whole paths): the
/// files a Mod Organizer 2 merge holds there, which no read root has on disk.
pub type Lister = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// Where the files are: `read` in order (NVForever's layer first, then the game's Data),
/// `write` the layer, and `lookup` the host's answer for a path in the archives too
/// (0 none, 1 a loose file, 2 inside an archive).
#[derive(Clone, Default)]
pub struct Roots {
    pub read: Vec<PathBuf>,
    /// A folder standing for `Data\Config` before the read roots (`fnvtool --config`).
    pub config: Option<PathBuf>,
    pub write: Option<PathBuf>,
    pub lookup: Option<Lookup>,
    pub reader: Option<Reader>,
    /// The host's loose files under a folder ([`Lister`]), for the listings.
    pub list: Option<Lister>,
    /// The archives the host loaded, by file name (IsBSALoaded, `nvse_jg8`).
    pub archives: Vec<String>,
    /// The read roots from this index on, the game's Data excepted, are folders the host's
    /// own index already holds (`lookup`, `reader`, `list`): a Mod Organizer 2 merge's mod
    /// folders. The file questions ask the index for them instead of walking each on disk
    /// [observed: 1,665 mod folders, FileExists 133 ms a call and the start's Script Runner
    /// files 80 s, log nvforever-20261125-145542-7604.log]. `None`: walk every root.
    pub hosted_from: Option<usize>,
}

impl Roots {
    /// The read roots to look in on disk, in order: every one, or with a host index
    /// ([`Roots::hosted_from`]) those before it and the game's Data (the last).
    pub fn disk_roots(&self) -> Vec<&PathBuf> {
        match self.hosted_from {
            Some(i) if self.lookup.is_some() && i < self.read.len() => {
                let mut v: Vec<&PathBuf> = self.read[..i].iter().collect();
                v.extend(self.read.last());
                v
            }
            _ => self.read.iter().collect(),
        }
    }

    /// The roots to look in for one file on disk: [`Roots::disk_roots`], except for a file
    /// at Data's top level (no folder in its path). The host's index leaves those out
    /// (fnv-vfs `index_loose` keeps only keys with a folder), so every read root is looked
    /// in for it: a plugin or INI that sits only in a mod folder.
    pub fn disk_roots_for(&self, path: &str) -> Vec<&PathBuf> {
        if path.contains(['\\', '/']) { self.disk_roots() } else { self.read.iter().collect() }
    }

    /// Whether some read roots are left to the host's index ([`Roots::disk_roots`]).
    fn hosted(&self) -> bool {
        self.disk_roots().len() < self.read.len()
    }
}

/// The roots behind an `Arc`, so a question takes a cheap shared handle instead of a copy:
/// with a Mod Organizer 2 merge the read roots are every mod folder, and copying them
/// (one path each) on every call was a large part of each file question's cost
/// [observed: 2026-12-12, the script profiler, a 244-plugin load order from an MO2-style
/// mods folder: FileExists 650 µs a call, GetINISection 250 µs, GetINIFloat 80–220 µs,
/// each of them copying the roots first].
static ROOTS: Mutex<Option<Arc<Roots>>> = Mutex::new(None);
static ROOTS_GEN: AtomicU64 = AtomicU64::new(0);

/// Bumped whenever NVForever itself writes, deletes or makes a file or folder on disk
/// (`write_raw`, `delete`, `make_folder_root`), so the memos built from disk reads (the
/// INI readers' texts, [`ModFiles::read_ini`]) forget what they saw. The folder memo
/// ([`DiskIndex`]) forgets only the write root's folders instead ([`forget_write_root`]).
static DISK_WRITES: AtomicU64 = AtomicU64::new(0);

/// Monotonic revision bumped whenever process-wide file roots change (`set_roots` /
/// `update_roots`).
pub fn roots_generation() -> u64 {
    ROOTS_GEN.load(Ordering::Acquire)
}

/// What a memo of files looked up on disk stands on: it moves when the roots change, when
/// NVForever writes, deletes or makes a file ([`DISK_WRITES`]) and on [`files_changed`].
pub fn files_revision() -> (u64, u64) {
    (roots_generation(), DISK_WRITES.load(Ordering::Acquire))
}

/// Set the roots for the games made after this (the engine, `fnvtool --config`).
pub fn set_roots(r: Roots) {
    if let Ok(mut g) = ROOTS.lock() {
        *g = Some(Arc::new(r));
        ROOTS_GEN.fetch_add(1, Ordering::Release);
    }
}

/// Change the roots in place (the engine sets the write root, then the read roots once
/// the game's Data is open).
pub fn update_roots(f: impl FnOnce(&mut Roots)) {
    if let Ok(mut g) = ROOTS.lock() {
        // A question still holding the old roots keeps its copy (`make_mut` copies then).
        f(Arc::make_mut(g.get_or_insert_with(|| Arc::new(Roots::default()))));
        ROOTS_GEN.fetch_add(1, Ordering::Release);
    }
}

/// Tell the file questions that something outside `mod_files` changed files under the
/// read roots or the write root (the in-game editor saving a plugin, say): their memos are
/// dropped, as when the roots change. NVForever's own writes through [`ModFiles`] do this
/// already.
pub fn files_changed() {
    DISK_WRITES.fetch_add(1, Ordering::Release);
    *INDEX.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// After NVForever wrote, deleted or made something under its write root: the INI texts
/// read from disk are read again, and the folder memo forgets the write root's folders
/// (and only those: every write goes under it, and the mod folders' memo stays, which a
/// mod writing its INI every few frames would otherwise rebuild each time).
fn forget_write_root() {
    DISK_WRITES.fetch_add(1, Ordering::Release);
    let Some(w) = roots().write.clone() else { return };
    let mut ix = INDEX.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(ix) = ix.as_mut() {
        ix.dirs.retain(|dir, _| !path_under(dir, &w));
    }
}

/// A Data file's bytes through the host (archives included).
pub fn read_data(path: &str) -> Option<Vec<u8>> {
    roots().reader.as_ref().and_then(|f| f(path))
}

/// Whether a NIF names a block exactly so: its header's string table holds every name
/// as a length and the characters [documented: nif.xml, the header's Strings list from
/// version 20.1].
pub fn nif_has_name(bytes: &[u8], name: &str) -> bool {
    let n = name.as_bytes();
    if n.is_empty() {
        return false;
    }
    let mut pat = (n.len() as u32).to_le_bytes().to_vec();
    pat.extend_from_slice(n);
    bytes.windows(pat.len()).any(|w| w == pat.as_slice())
}

/// The loose files directly in a Data folder: each name (as on disk) with its path, from
/// the read roots in order (NVForever's layer first), a name once, the first root's.
/// Archives are not looked in.
pub fn data_files(folder: &str) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let r = roots();
    for root in r.disk_roots() {
        let Some(dir) = on_disk_any_case(root, folder) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if e.path().is_file() && !out.iter().any(|(x, _)| x.eq_ignore_ascii_case(&n)) {
                out.push((n, e.path()));
            }
        }
    }
    // The mod folders the host's index holds: its loose files directly in the folder (the
    // path is the Data path; [`read_data_file`] reads it through the host).
    if r.hosted() {
        for name in host_listing(&r, folder) {
            if !name.contains('\\') && !out.iter().any(|(x, _)| x.eq_ignore_ascii_case(&name)) {
                out.push((name.clone(), PathBuf::from(format!("{folder}\\{name}"))));
            }
        }
    }
    out
}

/// CompileScript paths are UDF-relative; normalize only this API lexically within Data.
/// Physical symlink/junction containment remains the existing reader policy
/// (compilescript-relative-paths.md).
pub(crate) fn udf_data_path(path: &str) -> Option<String> {
    if path.is_empty() || path.contains([':', '\0']) || path.starts_with(['/', '\\']) {
        return None;
    }
    let mut parts = vec!["nvse", "user_defined_functions"];
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("\\").to_ascii_lowercase())
}

/// A loose Data file's bytes from the read roots on disk (NVForever's layer before the
/// game's Data), never falling back to BSA archives.
pub fn read_loose_data_file(path: &str) -> Option<Vec<u8>> {
    roots().disk_roots_for(path).into_iter().filter_map(|root| on_disk_any_case(root, path)).find_map(|p| std::fs::read(p).ok())
}

/// A Data file's bytes: the first read root's loose copy (NVForever's layer before the
/// game's Data), else through the host (archives included).
pub fn read_data_file(path: &str) -> Option<Vec<u8>> {
    read_loose_data_file(path).or_else(|| read_data(path))
}

/// [`on_disk`], each part of the path matched to what is on disk in any case, as Windows
/// does: mods spell `NVSE\Plugins\Scripts` every way [observed: the owner's MO2 mods], and
/// a case-sensitive file system (Linux) would miss them. `None` when a part is missing.
fn on_disk_any_case(base: &Path, rel: &str) -> Option<PathBuf> {
    let exact = on_disk(base, rel)?;
    if exact.exists() {
        return Some(exact);
    }
    let mut p = base.to_path_buf();
    for part in rel.split(['\\', '/']).filter(|c| !c.is_empty()) {
        let direct = p.join(part);
        p = if direct.exists() {
            direct
        } else {
            std::fs::read_dir(&p).ok()?.flatten().map(|e| e.path()).find(|e| e.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(part)))?
        };
    }
    Some(p)
}

/// The archives the host loaded, by file name.
pub fn archives() -> Vec<String> {
    roots().archives.clone()
}

/// The game's Data folder, when the host gave one (the last read root).
pub fn data_dir() -> Option<PathBuf> {
    roots().read.last().cloned()
}

/// Whether a Data path is a file of the game: in a read root (its parts in any case, as
/// on Windows; mods spell `Meshes` and `meshes` both) or in an archive.
pub fn exists(path: &str) -> bool {
    // (`lookup` is the host's index, a Mod Organizer 2 merge's files included.)
    let r = roots();
    r.lookup.as_ref().is_some_and(|f| f(path) > 0) || r.disk_roots_for(path).into_iter().any(|root| on_disk(root, path).is_some_and(|p| p.is_file()) || find_file(root, path).is_some())
}

/// Whether the host answers for the archives (the engine, once the game's Data is open):
/// without, [`exists`] can say no for a file that is in an archive.
pub fn knows_archives() -> bool {
    roots().lookup.is_some()
}

/// The current roots, a shared handle ([`ROOTS`]).
fn roots() -> Arc<Roots> {
    ROOTS.lock().ok().and_then(|g| g.clone()).unwrap_or_default()
}

/// The session's view of mods' files.
#[derive(Default)]
pub struct ModFiles {
    /// Files written this session, by lower-case Data path (the disk copy, if any, is
    /// written too).
    written: HashMap<String, String>,
    /// Exact bytes written this session, by the same keys as [`Self::written`], so UTF-8
    /// text and binary readers both observe lossless bytes without Latin-1 corruption
    /// [design].
    written_bytes: HashMap<String, Vec<u8>>,
    /// ShowOff's cached INI files, by lower-case Data path: key -> value, read once.
    cache: HashMap<String, HashMap<String, String>>,
    /// ShowOff's cached JSON files (ReadFromJSON, WriteToJSON with useCache), by the
    /// lower-case path under the game's folder. Stored as parsed documents independent of
    /// `parserMode`, so `useCache = 1` reuses an already-cached document across modes
    /// while `useCache = 0` re-parses from the file under the requested mode [design].
    showoff_json: HashMap<String, serde_json::Value>,
    /// Folders CreateFolder made this session (under the game's folder, lower case).
    folders: std::collections::HashSet<String>,
    /// Monotonic counter bumped whenever this session's written files change.
    generation: u64,
    /// Cached `Data\NVSE\Plugins\TTW.ini` `[Karma Titles]` overrides (`OnceLock` so
    /// `&Game` readers stay allocation-free and `Send + Sync`; cleared on session writes)
    /// [design].
    ttw_karma_titles: OnceLock<crate::karma_titles::TtwKarmaTitles>,
    /// `StewieGetValue`'s merged `nvse_stewie_tweaks.ini` + `Tweaks\INIs\*.ini` map
    /// (`crate::stewie_inis::query_value`) with the session write [`Self::generation`] and
    /// the [`roots_generation`] it was read at; read again when either moves [observed:
    /// 2026-12-12, the script profiler, 244-plugin load order: `StewieGetValue` 2.9 ms a
    /// call, every call reading and parsing every file again].
    stewie_merged: Mutex<Option<StewieMerged>>,
    /// The INI readers' file texts as read from disk or the host ([`ModFiles::read_ini`]).
    /// A `Mutex` so `&self` readers can fill it and `Game` stays `Send + Sync`.
    ini_texts: Mutex<IniTexts>,
}

/// The texts [`ModFiles::read_ini`] read, by the path as asked (`/` turned to `\`), a
/// missing file as `None`; valid while the roots and NVForever's disk writes are as they
/// were when it was filled (`stamp`: [`roots_generation`], [`DISK_WRITES`]).
#[derive(Default)]
struct IniTexts {
    stamp: (u64, u64),
    texts: HashMap<String, Option<String>>,
}

/// `ModFiles::stewie_merged`: (session write generation, roots generation, the map).
type StewieMerged = (u64, u64, Arc<crate::stewie_inis::StewieIniMap>);

/// The folder of NVForever's layer standing for the game's own folder.
const GAME_ROOT: &str = "GameRoot";

/// A value as an array file writes it: numbers as `%g` does, forms as their hex ID.
fn cell_text(v: &XVal) -> String {
    match v {
        XVal::Num(x) if x.fract() == 0.0 && x.abs() < 1e15 => format!("{}", *x as i64),
        XVal::Num(x) => format!("{x}"),
        XVal::Ref(r) => format!("{r:08X}"),
        XVal::Str(s) => s.clone(),
        XVal::Array(_) => String::new(),
    }
}

/// `base` joined with a Data-relative path whose parts are split at `\` or `/`: the
/// same path on Windows, and a real subfolder (not a name with a backslash in it) on
/// other systems. `None` for a path that could leave `base`: one that starts at a root
/// (`\x`), names a drive or stream (`C:\x`, any `:`), or has a `.` or `..` part. Every
/// part must be a plain name (`Component::Normal`), so a script's path stays under the
/// folder it is meant for (CLAUDE.md charter; PR #1291 review). A part that Windows
/// would not take as a file of that name is refused too ([`windows_safe_part`], #7911).
pub(crate) fn on_disk(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.starts_with(['\\', '/']) || rel.contains(':') {
        return None;
    }
    let mut p = base.to_path_buf();
    for part in rel.split(['\\', '/']).filter(|c| !c.is_empty()) {
        if !windows_safe_part(part) {
            return None;
        }
        let mut c = Path::new(part).components();
        match (c.next(), c.next()) {
            (Some(Component::Normal(_)), None) => p.push(part),
            _ => return None,
        }
    }
    Some(p)
}

/// Whether Windows takes `part` as a plain file or folder name: not a device name
/// (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `LPT1`-`LPT9`, any case, alone or before
/// an extension, as `NUL.txt`) and not ending in a dot or a space, which Windows strips
/// so that the name means another file [documented: Microsoft Learn, "Naming Files,
/// Paths, and Namespaces"]. Checked on every system, so a script's path means the same
/// file everywhere.
fn windows_safe_part(part: &str) -> bool {
    if part.ends_with(['.', ' ']) {
        return false;
    }
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ').to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    !device
}

/// A folder under `base` by a Data-relative path, each part matched without regard to
/// case (mods spell `_1stPerson`, `_1stperson` and `Meshes` as they like, and other
/// systems than Windows tell them apart); `None` when a part is missing or could leave
/// `base` (as [`on_disk`]).
fn find_dir(base: &Path, rel: &str) -> Option<PathBuf> {
    on_disk(base, rel)?;
    let mut p = base.to_path_buf();
    for part in rel.split(['\\', '/']).filter(|c| !c.is_empty()) {
        let direct = p.join(part);
        p = if direct.is_dir() {
            direct
        } else {
            // The name first (read with the listing), then whether it is a folder (a
            // system call): only the entries of that name are asked, the same first match.
            std::fs::read_dir(&p).ok()?.flatten().map(|e| e.path()).find(|e| e.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(part)) && e.is_dir())?
        };
    }
    Some(p)
}

/// The loose files under a Data folder, as paths relative to it (`\` between parts),
/// walked through every read root: a path in an earlier root (NVForever's layer) hides
/// the same path, compared without regard to case, in a later one. Sorted without
/// regard to case. kNVSE's AnimGroupOverride folders (`crate::nvse_anim_folders`).
pub fn files_under(rel: &str) -> Vec<String> {
    list_files(rel, true)
}

/// The files and folders directly in a Data folder, through every read root (an earlier
/// root hides the same name, compared without regard to case); kNVSE's GetDirectoryFiles
/// (`crate::nvse_unlisted2`).
pub fn entries_in(rel: &str) -> Vec<String> {
    let (mut seen, mut out) = (std::collections::HashSet::new(), Vec::new());
    let r = roots();
    for root in r.disk_roots() {
        let Some(dir) = find_dir(root, rel) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if seen.insert(name.to_ascii_lowercase()) {
                out.push(name);
            }
        }
    }
    // The host's (a Mod Organizer 2 merge's) files and folders directly in it.
    for p in host_listing(&r, rel) {
        let first = p.split('\\').next().unwrap_or(&p).to_string();
        if seen.insert(first.clone()) {
            out.push(first);
        }
    }
    out
}

/// The loose files directly in a Data folder (no subfolders), as [`files_under`].
pub fn files_in(rel: &str) -> Vec<String> {
    list_files(rel, false)
}

/// The files under `dir` added to `out` as paths relative to it (`\` between parts), a
/// path once (`seen`, lower case); subfolders too when `deep`. A folder that is a link
/// (a symlink, an NTFS junction) to a folder the walk is already inside is not entered:
/// a junction to its own parent would otherwise be walked until the system's path limit
/// (#3154). `open` holds the real paths of the folders the walk is inside.
fn walk_files(dir: &Path, prefix: &str, deep: bool, open: &mut Vec<PathBuf>, seen: &mut std::collections::HashSet<String>, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}\\{name}") };
        let path = e.path();
        // The listing already says what a plain file or folder is; only a link's target
        // has to be asked (a system call each).
        let kind = e.file_type().ok();
        let linked = kind.is_none_or(|t| !t.is_dir());
        if kind.filter(|t| t.is_dir() || t.is_file()).map_or_else(|| path.is_dir(), |t| t.is_dir()) {
            if !deep {
                continue;
            }
            // A plain folder's real path is its parent's with its name; only a link is
            // resolved (a system call each).
            let real = match open.last() {
                Some(parent) if !linked => parent.join(e.file_name()),
                _ => match path.canonicalize() {
                    Ok(r) => r,
                    Err(_) => continue,
                },
            };
            if open.contains(&real) {
                continue;
            }
            open.push(real);
            walk_files(&path, &rel, deep, open, seen, out);
            open.pop();
        } else if seen.insert(rel.to_ascii_lowercase()) {
            out.push(rel);
        }
    }
}

fn list_files(rel: &str, deep: bool) -> Vec<String> {
    let (mut seen, mut out) = (std::collections::HashSet::new(), Vec::new());
    let r = roots();
    for root in r.disk_roots() {
        if let Some(dir) = find_dir(root, rel) {
            let mut open: Vec<PathBuf> = dir.canonicalize().into_iter().collect();
            walk_files(&dir, "", deep, &mut open, &mut seen, &mut out);
        }
    }
    // Then the host's own loose files there (a Mod Organizer 2 merge's), after the roots.
    for name in host_listing(&r, rel) {
        if (deep || !name.contains('\\')) && seen.insert(name.clone()) {
            out.push(name);
        }
    }
    out.sort_by_key(|n| n.to_ascii_lowercase());
    out
}

/// The host's loose files under `rel` ([`Roots::list`]), relative to it, lower case.
fn host_listing(r: &Roots, rel: &str) -> Vec<String> {
    let Some(list) = &r.list else { return Vec::new() };
    // [design] A trailing separator names the same folder: the cut stops right after the
    // folder, so each name keeps its first character (scripts list "meshes\...\").
    let pre = norm(rel);
    let pre = pre.trim_end_matches('\\');
    let cut = if pre.is_empty() { 0 } else { pre.len() + 1 };
    list(pre).into_iter().filter_map(|p| p.get(cut..).map(str::to_string)).filter(|s| !s.is_empty()).collect()
}

/// A file under `base` by a Data-relative path, each part matched without regard to
/// case (as [`find_dir`]).
fn find_file(base: &Path, rel: &str) -> Option<PathBuf> {
    // The whole path stays under `base`, the file's name too (`C:x` names a drive).
    on_disk(base, rel)?;
    let (dir, name) = rel.rsplit_once(['\\', '/']).unwrap_or(("", rel));
    let d = find_dir(base, dir)?;
    let direct = d.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    // The name first, then whether it is a file (as in `find_dir`).
    std::fs::read_dir(&d).ok()?.flatten().map(|e| e.path()).find(|e| e.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) && e.is_file())
}

/// A loose Data file's bytes through the read roots (the first that has it), the path's
/// parts matched without regard to case; else, when the host answers that the path is a
/// loose file (a Mod Organizer 2 merge's, which no root holds on disk), through its reader.
pub fn read_loose(rel: &str) -> Option<Vec<u8>> {
    let r = roots();
    let host = rel.replace('/', "\\");
    r.disk_roots_for(rel)
        .into_iter()
        .find_map(|root| std::fs::read(find_file(root, rel)?).ok())
        .or_else(|| (r.lookup.as_ref().is_some_and(|f| f(&host) == 1)).then(|| r.reader.as_ref().and_then(|f| f(&host))).flatten())
}

/// Strip a leading UTF-8 BOM (either decoded as `\u{feff}` or as three latin-1 chars
/// `\u{ef}\u{bb}\u{bf}`) from INI text.
fn strip_bom(text: String) -> String {
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        rest.to_string()
    } else if let Some(rest) = text.strip_prefix("\u{ef}\u{bb}\u{bf}") {
        rest.to_string()
    } else {
        text
    }
}

/// Read all loose `.ini` files directly inside `folder` across `roots` (earlier root wins
/// on case-insensitive filename collision; path components matched without regard to
/// case), sorted case-insensitively (`A..Z`) by filename.
pub fn read_folder_inis_from_roots(roots: &[PathBuf], folder: &str) -> Vec<(String, String)> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for root in roots {
        let Some(dir) = find_dir(root, folder) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            if !path.is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".ini") && seen.insert(lower) {
                entries.push((name, path));
            }
        }
    }
    entries.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    entries
        .into_iter()
        .filter_map(|(name, path)| {
            let bytes = std::fs::read(path).ok()?;
            Some((name, strip_bom(latin1(&bytes))))
        })
        .collect()
}

/// Read all loose `.ini` files directly inside `folder` across the current read roots,
/// sorted case-insensitively (`A..Z`) by filename.
pub fn read_data_folder_inis(folder: &str) -> Vec<(String, String)> {
    let r = roots();
    let disk: Vec<PathBuf> = r.disk_roots().into_iter().cloned().collect();
    let mut out = read_folder_inis_from_roots(&disk, folder);
    if r.hosted() {
        // The mod folders the host's index holds, after the disk roots (a name once).
        let mut seen: std::collections::HashSet<String> = out.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
        for name in host_listing(&r, folder) {
            if name.contains('\\') || !name.ends_with(".ini") || !seen.insert(name.clone()) {
                continue;
            }
            if let Some(bytes) = r.reader.as_ref().and_then(|f| f(&format!("{}\\{name}", norm(folder)))) {
                out.push((name, strip_bom(latin1(&bytes))));
            }
        }
        out.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    }
    out
}

/// Whether NVForever may write `path`: never inside the game's install or the original
/// game's user folder (`fnv_install::guard_write`), nor under the game folder the Data
/// read root stands in (a headless run that did not register the install).
fn may_write(path: &Path) -> bool {
    if fnv_install::guard_write(path, None).is_err() {
        return false;
    }
    let game = roots().read.last().and_then(|d| d.parent().map(Path::to_path_buf));
    !game.is_some_and(|g| path.starts_with(g))
}

/// Write `text` at `path` (its folders made), when [`may_write`] allows; whether it did.
fn write_disk_bytes(path: &Path, bytes: &[u8]) -> bool {
    if !may_write(path) {
        return false;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(path, bytes).is_ok()
}

/// Bytes as the one-byte-a-character text the readers give a disk file as.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&c| c as char).collect()
}

/// A Data-relative path with `/` turned to `\` and lower case, for the maps.
fn norm(p: &str) -> String {
    p.replace('/', "\\").trim_start_matches('\\').to_ascii_lowercase()
}

impl ModFiles {
    /// Monotonic counter bumped on session file writes and deletes.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// [`ModFiles::read`] for the other files of the crate: a Data file's text, this
    /// session's write first.
    pub fn read_text(&self, rel: &str) -> Option<String> {
        self.read(rel)
    }

    /// A Data file's text with case-insensitive path matching on disk, this session's
    /// write first, with any leading UTF-8 BOM stripped.
    pub(crate) fn read_text_any_case(&self, rel: &str) -> Option<String> {
        if let Some(t) = self.written.get(&norm(rel)) {
            return Some(strip_bom(t.clone()));
        }
        let rel = rel.replace('/', "\\");
        on_disk(Path::new(""), &rel)?;
        read_loose(&rel).map(|b| strip_bom(latin1(&b)))
    }

    /// Loose `.ini` files directly inside `folder` across the current read roots and this
    /// session's in-memory writes, sorted case-insensitively (`A..Z`) by filename.
    /// Session writes override disk files with the same case-insensitive filename.
    pub fn read_folder_inis(&self, folder: &str) -> Vec<(String, String)> {
        let mut by_lower: std::collections::BTreeMap<String, (String, String)> = std::collections::BTreeMap::new();
        for (name, text) in read_data_folder_inis(folder) {
            by_lower.insert(name.to_ascii_lowercase(), (name, text));
        }
        let prefix = format!("{}\\", norm(folder).trim_end_matches('\\'));
        for (path_lower, text) in &self.written {
            if let Some(file_lower) = path_lower.strip_prefix(&prefix) {
                if !file_lower.is_empty() && !file_lower.contains('\\') && file_lower.ends_with(".ini") {
                    by_lower.insert(file_lower.to_string(), (file_lower.to_string(), strip_bom(text.clone())));
                }
            }
        }
        by_lower.into_values().collect()
    }

    /// A file's text: this session's write, else NVForever's layer, else the game's Data,
    /// else the host's reader: with a Mod Organizer 2 profile merged over Data (`--mo2`)
    /// a mod's loose `Config` files are in that merge, not in any folder on disk
    /// [observed: Nuclear Sunset's Immersive Fast Travel Encounters, `Lime/Encounters.ini`
    /// in its mod's `config\Lime`, read as missing and its start error box shown].
    fn read(&self, rel: &str) -> Option<String> {
        if let Some(t) = self.written.get(&norm(rel)) {
            return Some(t.clone());
        }
        let rel = rel.replace('/', "\\");
        let r = roots();
        let config = r.config.as_ref().and_then(|c| {
            let lower = rel.to_ascii_lowercase();
            lower.strip_prefix("config\\").and_then(|_| on_disk(c, &rel["config\\".len()..]))
        });
        on_disk(Path::new(""), &rel)?;
        config
            .into_iter()
            .chain(r.disk_roots().into_iter().filter_map(|root| on_disk(root, &rel)))
            .find_map(|p| std::fs::read(p).ok())
            .or_else(|| r.reader.as_ref().and_then(|f| f(&rel)))
            .map(|b| latin1(&b))
    }

    /// [`ModFiles::read`] for the INI readers (GetINIFloat, GetINIString, GetINISection,
    /// GetINISectionNames, GetModINISetting): this session's write first, as `read`; a file
    /// read from disk or the host is kept ([`IniTexts`]) and given again until NVForever
    /// writes, deletes or makes a file on disk ([`DISK_WRITES`]) or the roots change.
    /// [observed: 2026-12-12, the script profiler, a 244-plugin load order from an MO2-style
    /// mods folder: GetINISection 250 µs a call and 9 calls a frame at the start,
    /// GetINIString 340 µs, GetModINISetting 190 µs, each reading the file again: failed
    /// opens in NVForever's layer and Data, then the host's read of the mod folder's copy.]
    /// [design] A file another program changes while the game runs is read again only
    /// after one of those; NVForever's own writers (SetINI*, SetModINISetting, the ShowOff
    /// writers) never go stale, since their text is this session's write. The writers and
    /// ReloadIniCache keep reading through `read`.
    fn read_ini(&self, rel: &str) -> Option<String> {
        if let Some(t) = self.written.get(&norm(rel)) {
            return Some(t.clone());
        }
        // The stamp before the read: a change during it leaves an entry that the next
        // call's newer stamp drops.
        let stamp = files_revision();
        let key = rel.replace('/', "\\");
        {
            let mut c = self.ini_texts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if c.stamp != stamp {
                c.texts.clear();
                c.stamp = stamp;
            }
            if let Some(t) = c.texts.get(&key) {
                return t.clone();
            }
        }
        let text = self.read(rel);
        let mut c = self.ini_texts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if c.stamp == stamp {
            c.texts.insert(key, text.clone());
        }
        text
    }

    /// The text of a file under the game's own folder (JIP's array and string files, SUP's
    /// INI readers, ppNVSE's lines), in [`ModFiles::root_source`]'s order: a `Data\...`
    /// file that only a Mod Organizer 2 mod folder holds is found too (#9642). A file on
    /// disk is one character a byte ([`latin1`]).
    fn read_root(&self, rel: &str) -> Option<String> {
        self.root_source(rel, |key| self.written.get(key).cloned(), |b| latin1(&b))
    }

    /// Where a file under the game's own folder is read from, for the text and the byte
    /// readers alike [design]: this session's write (`session`, by its key), else
    /// NVForever's copy (its layer's `GameRoot` folder), else for a `Data\...` path the
    /// Data the game sees (this session's write there, then [`read_data_file`]: the read
    /// roots, the host's index with a Mod Organizer 2 merge's mod folders, the archives),
    /// else the game folder's. Each part of the path in any case; `None` for a path
    /// [`on_disk`] refuses. `disk` makes the answer of a file's bytes.
    fn root_source<T>(&self, rel: &str, session: impl Fn(&str) -> Option<T>, disk: impl FnOnce(Vec<u8>) -> T) -> Option<T> {
        on_disk(Path::new(""), rel)?;
        if let Some(t) = session(&format!("<root>\\{}", norm(rel))) {
            return Some(t);
        }
        let rel = rel.replace('/', "\\");
        let r = roots();
        if let Some(b) = r.write.as_ref().and_then(|w| find_file(&w.join(GAME_ROOT), &rel)).and_then(|p| std::fs::read(p).ok()) {
            return Some(disk(b));
        }
        let in_data = rel.get(..5).filter(|d| d.eq_ignore_ascii_case("data\\")).map(|_| &rel[5..]);
        if let Some(rest) = in_data.filter(|s| !s.is_empty()) {
            if let Some(t) = session(&norm(rest)) {
                return Some(t);
            }
            if let Some(b) = read_data_file(rest) {
                return Some(disk(b));
            }
        }
        let game = r.read.last().and_then(|d| d.parent()).and_then(|d| find_file(d, &rel))?;
        std::fs::read(game).ok().map(disk)
    }

    /// Write a file of the game's own folder: into NVForever's layer, never the game's
    /// folder (CLAUDE.md charter; docs/design/install-layout.md). False, and nothing
    /// kept, for a path [`on_disk`] refuses or a disk path [`may_write`] refuses.
    fn write_root(&mut self, rel: &str, text: String) -> bool {
        on_disk(Path::new(""), rel).is_some() && self.write_under(format!("<root>\\{}", norm(rel)), rel, Some(GAME_ROOT), text)
    }

    /// CreateFolder: a folder under the game's folder, made in NVForever's layer (its
    /// `GameRoot` folder), never the game's; false for a path [`on_disk`] or
    /// [`may_write`] refuses. Without a write root it is only kept for the session.
    fn make_folder_root(&mut self, rel: &str) -> bool {
        if rel.trim().is_empty() || on_disk(Path::new(""), rel).is_none() {
            return false;
        }
        if let Some(w) = roots().write.clone() {
            let Some(p) = on_disk(&w.join(GAME_ROOT), rel) else { return false };
            if !may_write(&p) {
                return false;
            }
            let made = std::fs::create_dir_all(&p).is_ok();
            forget_write_root();
            if !made {
                return false;
            }
        }
        self.folders.insert(norm(rel));
        true
    }

    /// Write a Data file into NVForever's layer; false when refused, as `write_root`.
    pub(crate) fn write(&mut self, rel: &str, text: String) -> bool {
        on_disk(Path::new(""), rel).is_some() && self.write_under(norm(rel), rel, None, text)
    }

    fn write_under(&mut self, key: String, rel: &str, sub: Option<&str>, text: String) -> bool {
        let bytes = text.as_bytes().to_vec();
        self.write_raw(key, rel, sub, text, &bytes)
    }

    /// `text` kept for this session's readers, `bytes` written to the disk copy.
    fn write_raw(&mut self, key: String, rel: &str, sub: Option<&str>, text: String, bytes: &[u8]) -> bool {
        if let Some(w) = roots().write.clone() {
            let base = sub.map_or_else(|| w.clone(), |s| w.join(s));
            let Some(p) = on_disk(&base, rel) else { return false };
            let wrote = write_disk_bytes(&p, bytes);
            // Folders may have been made even when the write failed.
            forget_write_root();
            if !wrote {
                return false;
            }
        }
        self.invalidate_plugin_ini_cache(&key);
        self.written_bytes.insert(key.clone(), bytes.to_vec());
        self.written.insert(key, text);
        self.generation = self.generation.wrapping_add(1);
        true
    }

    fn invalidate_plugin_ini_cache(&mut self, norm_key: &str) {
        if norm_key == "nvse\\plugins\\ttw.ini" {
            let _ = self.ttw_karma_titles.take();
        }
    }

    /// Read a plugin INI under `Data` (case-insensitive across read roots and VFS
    /// archives), preferring session writes first.
    fn read_plugin_ini(&self, rel: &str) -> Option<String> {
        let key = norm(rel);
        if let Some(b) = self.written_bytes.get(&key) {
            return Some(String::from_utf8(b.clone()).unwrap_or_else(|e| latin1(e.as_bytes())));
        }
        if let Some(t) = self.written.get(&key) {
            return Some(t.clone());
        }
        let bytes = read_data_file(rel)?;
        Some(String::from_utf8(bytes).unwrap_or_else(|e| latin1(e.as_bytes())))
    }

    /// Loaded `Data\NVSE\Plugins\TTW.ini` `[Karma Titles]` overrides (empty when absent).
    pub fn ttw_karma_titles(&self) -> &crate::karma_titles::TtwKarmaTitles {
        self.ttw_karma_titles.get_or_init(|| {
            self.read_plugin_ini("NVSE\\Plugins\\TTW.ini")
                .map(|text| crate::karma_titles::TtwKarmaTitles::parse(&text))
                .unwrap_or_default()
        })
    }

    /// The merged Stewie INI map `build` makes from these files, kept until a session
    /// write or delete ([`Self::generation`]) or a change of the read roots
    /// ([`roots_generation`]); `crate::stewie_inis::query_value` reads through it. A file
    /// changed on disk by another program while the session runs is seen after the next
    /// such change [design: the same rule as the other file caches here].
    pub(crate) fn stewie_merged(&self, build: impl FnOnce(&Self) -> crate::stewie_inis::StewieIniMap) -> Arc<crate::stewie_inis::StewieIniMap> {
        let key = (self.generation, roots_generation());
        if let Ok(cached) = self.stewie_merged.lock() {
            if let Some((generation, roots, map)) = cached.as_ref() {
                if (*generation, *roots) == key {
                    return Arc::clone(map);
                }
            }
        }
        // Read with the lock released (the build reads files); the key taken before it,
        // so roots changed meanwhile make the next call read again.
        let map = Arc::new(build(self));
        if let Ok(mut cached) = self.stewie_merged.lock() {
            *cached = Some((key.0, key.1, Arc::clone(&map)));
        }
        map
    }

    /// [`ModFiles::read_root`] for the other files of the crate.
    pub fn read_root_text(&self, rel: &str) -> Option<String> {
        self.read_root(rel)
    }

    /// [`ModFiles::write_root`] for the other files of the crate.
    pub fn write_root_text(&mut self, rel: &str, text: String) -> bool {
        self.write_root(rel, text)
    }

    /// A file under the game's own folder as raw bytes, in [`ModFiles::root_source`]'s
    /// order [design].
    pub fn read_root_bytes(&self, rel: &str) -> Option<Vec<u8>> {
        self.root_source(rel, |key| self.written_bytes.get(key).cloned().or_else(|| self.written.get(key).map(|t| t.as_bytes().to_vec())), |b| b)
    }

    /// A file under the game's own folder decoded as UTF-8 with any leading UTF-8 BOM
    /// removed, for JSON readers (`ReadFromJSON`, `WriteToJSON`, `nvse_json`) [design].
    pub fn read_root_utf8(&self, rel: &str) -> Option<String> {
        let bytes = self.read_root_bytes(rel)?;
        let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        Some(match std::str::from_utf8(slice) {
            Ok(s) => s.to_owned(),
            Err(_) => String::from_utf8_lossy(slice).into_owned(),
        })
    }

    /// Write a binary file of the game's own folder into NVForever's layer
    /// ([`ModFiles::write_root`]).
    pub fn write_root_bytes(&mut self, rel: &str, bytes: &[u8]) -> bool {
        on_disk(Path::new(""), rel).is_some() && self.write_raw(format!("<root>\\{}", norm(rel)), rel, Some(GAME_ROOT), latin1(bytes), bytes)
    }

    /// Write a binary Data file into NVForever's layer ([`ModFiles::write`]; screenshots).
    pub fn write_bytes(&mut self, rel: &str, bytes: &[u8]) -> bool {
        on_disk(Path::new(""), rel).is_some() && self.write_raw(norm(rel), rel, None, latin1(bytes), bytes)
    }

    /// Remove a Data file NVForever's layer holds (this session's write and its disk
    /// copy); never a file of the game's own Data. Whether there was one.
    pub fn delete(&mut self, rel: &str) -> bool {
        if on_disk(Path::new(""), rel).is_none() {
            return false;
        }
        let key = norm(rel);
        self.invalidate_plugin_ini_cache(&key);
        let mut gone = self.written.remove(&key).is_some();
        gone |= self.written_bytes.remove(&key).is_some();
        if let Some(p) = roots().write.as_ref().and_then(|w| find_file(w, rel)) {
            if may_write(&p) && std::fs::remove_file(&p).is_ok() {
                gone = true;
                forget_write_root();
            }
        }
        if gone {
            self.generation = self.generation.wrapping_add(1);
        }
        gone
    }

    /// Size in bytes and the disk file (for its times) of a file under the game's own
    /// folder: this session's write, else NVForever's copy, else the game folder's. A
    /// session-only write has no disk file. Unlike [`ModFiles::root_source`] it does not
    /// ask the Data roots: a file only a Mod Organizer 2 mod folder holds has none here.
    pub fn root_file(&self, rel: &str) -> Option<(u64, Option<PathBuf>)> {
        on_disk(Path::new(""), rel)?;
        let key = format!("<root>\\{}", norm(rel));
        if let Some(b) = self.written_bytes.get(&key) {
            let r = roots();
            let disk = r.write.as_ref().and_then(|w| find_file(&w.join(GAME_ROOT), rel));
            return Some((b.len() as u64, disk));
        }
        if let Some(t) = self.written.get(&key) {
            let r = roots();
            let disk = r.write.as_ref().and_then(|w| find_file(&w.join(GAME_ROOT), rel));
            return Some((t.chars().count() as u64, disk));
        }
        let r = roots();
        let mine = r.write.as_ref().and_then(|w| find_file(&w.join(GAME_ROOT), rel));
        let game = r.read.last().and_then(|d| d.parent()).and_then(|d| find_file(d, rel));
        let p = mine.or(game)?;
        Some((std::fs::metadata(&p).ok()?.len(), Some(p)))
    }
}

/// Normalize only Config-relative INI names, bounded lexically by Data.
/// Ordinary file APIs keep their strict plain-name policy (local-ini-sibling-paths.md).
fn ini_data_path(file: &str) -> Option<String> {
    if file.is_empty() || file.starts_with(['\\', '/']) || file.contains([':', '\0']) {
        return None;
    }
    let mut parts = vec!["Config"];
    for part in file.split(['\\', '/']).filter(|p| !p.is_empty()) {
        match part {
            "." => {}
            ".." => { parts.pop()?; }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() { return None; }
    let path = parts.join("\\");
    on_disk(Path::new(""), &path)?;
    Some(path)
}

// Keep a parent marker for invalid input so the existing disk reader and writer
// reject it. Prepending Config to a rooted name would hide the leading root.
fn ini_access_path(file: &str) -> String {
    ini_data_path(file).unwrap_or_else(|| format!("..\\{file}"))
}

/// The INI file a function names, under `Data\Config`, ".ini" added when it has no
/// extension [observed: "NVFExtProbe\probe" and "…\probe.ini" both read]; none given:
/// the calling mod's own, `<plugin name>.ini` [documented: GetINISection, "the name of
/// the mod the function is called from is used"].
fn ini_path(g: &Game, file: Option<&str>) -> String {
    let f = match file.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => f.replace('/', "\\"),
        None => {
            let p = &g.other.plugin;
            p.rsplit_once('.').map_or(p.as_str(), |(n, _)| n).to_string()
        }
    };
    let f = if f.to_ascii_lowercase().ends_with(".ini") { f } else { format!("{f}.ini") };
    ini_access_path(&f)
}

/// `Section:Key` with ":", "/" or "\" between [observed: all three work], lower case.
fn section_key(s: &str) -> Option<(String, String)> {
    let i = s.find([':', '/', '\\'])?;
    Some((s[..i].trim().to_ascii_lowercase(), s[i + 1..].trim().to_ascii_lowercase()))
}

/// The value of a key in INI text (section and key without regard to case).
pub(crate) fn ini_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut cur = String::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(s) = l.strip_prefix('[') {
            cur = s.trim_end_matches(']').trim().to_ascii_lowercase();
        } else if cur == section {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    let v = v.split(';').next().unwrap_or("").trim();
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Every key=value of a section, in order.
fn ini_section(text: &str, section: &str) -> Vec<(String, String)> {
    let mut cur = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(s) = l.strip_prefix('[') {
            cur = s.trim_end_matches(']').trim().to_ascii_lowercase();
        } else if cur == section && !l.starts_with(';') {
            if let Some((k, v)) = l.split_once('=') {
                out.push((k.trim().to_string(), v.split(';').next().unwrap_or("").trim().to_string()));
            }
        }
    }
    out
}

/// A cached file value loses one surrounding quote pair [observed: cached-ini-quotes.md].
fn cached_ini_value(value: String) -> String {
    value.strip_prefix('"').and_then(|s| s.strip_suffix('"')).map(str::to_owned).unwrap_or(value)
}

fn ini_sections(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.trim().strip_prefix('[').map(|s| s.trim_end_matches(']').trim().to_string())).collect()
}

/// Set a key in INI text: rewritten in place, else added at the end of its section,
/// else a new section at the end; lines end in CRLF [observed: "fSet=2.25" appended at
/// the end of [General], "fNum=6" rewritten in place, a new file "[New]\r\nfVal=1.5\r\n"].
fn ini_set(text: &str, section: &str, key: &str, value: &str, section_name: &str, key_name: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut cur = String::new();
    let mut last_in_section: Option<usize> = None;
    for (i, line) in lines.iter_mut().enumerate() {
        let l = line.trim().to_string();
        if let Some(s) = l.strip_prefix('[') {
            cur = s.trim_end_matches(']').trim().to_ascii_lowercase();
            if cur == section {
                last_in_section = Some(i);
            }
            continue;
        }
        if cur == section {
            if let Some((k, _)) = l.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    *line = format!("{}={value}", k.trim());
                    return lines.join("\r\n") + "\r\n";
                }
            }
            if !l.is_empty() {
                last_in_section = Some(i);
            }
        }
    }
    match last_in_section {
        Some(i) => lines.insert(i + 1, format!("{key_name}={value}")),
        None => {
            lines.push(format!("[{section_name}]"));
            lines.push(format!("{key_name}={value}"));
        }
    }
    lines.join("\r\n") + "\r\n"
}

/// INI text without one key of a section (section and key without regard to case);
/// `None` when it has no such key.
fn ini_remove_key(text: &str, section: &str, key: &str) -> Option<String> {
    let mut cur = String::new();
    let mut out: Vec<&str> = Vec::new();
    let mut found = false;
    for line in text.lines() {
        let l = line.trim();
        if let Some(s) = l.strip_prefix('[') {
            cur = s.trim_end_matches(']').trim().to_ascii_lowercase();
        } else if cur == section && l.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key)) {
            found = true;
            continue;
        }
        out.push(line);
    }
    found.then(|| out.join("\r\n") + "\r\n")
}

/// INI text without a section, its heading and its keys; `None` when it has none.
fn ini_remove_section(text: &str, section: &str) -> Option<String> {
    let mut cur = String::new();
    let mut out: Vec<&str> = Vec::new();
    let mut found = false;
    for line in text.lines() {
        let l = line.trim();
        if let Some(s) = l.strip_prefix('[') {
            cur = s.trim_end_matches(']').trim().to_ascii_lowercase();
            found |= cur == section;
        }
        if cur != section {
            out.push(line);
        }
    }
    found.then(|| out.join("\r\n") + "\r\n")
}

/// A number as LU writes it: no decimals for a whole number [observed: "fNum=6",
/// "fSet=2.25"].
fn lu_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn num_of(s: &str) -> f64 {
    s.trim().parse().unwrap_or(0.0)
}

fn text(args: &[XVal], k: usize) -> Option<String> {
    match args.get(k)? {
        XVal::Str(s) => Some(s.clone()),
        XVal::Num(n) => Some(format!("{n}")),
        _ => None,
    }
}

fn num(args: &[XVal], k: usize, dflt: f64) -> f64 {
    match args.get(k) {
        Some(XVal::Num(x)) => *x,
        _ => dflt,
    }
}

/// The text of the INI file SUP's readers name (argument 0, from the game's folder,
/// [`ModFiles::read_root`]), its UTF-8 byte order mark taken off (read as three
/// characters, `read_root` keeping each byte).
fn sup_ini(g: &Game, args: &[XVal]) -> Option<String> {
    let t = g.mod_files.read_root(text(args, 0)?.trim())?;
    Some(t.strip_prefix("\u{ef}\u{bb}\u{bf}").map(str::to_string).unwrap_or(t))
}

/// Read an INI file into ShowOff's cache when it is not there yet (or again, with
/// `reload`); its cache key.
fn cache_ini(g: &mut Game, path: &str, reload: bool) -> String {
    let key = norm(path);
    if reload || !g.mod_files.cache.contains_key(&key) {
        let text = g.mod_files.read(path).unwrap_or_default();
        let mut m = HashMap::new();
        for sec in ini_sections(&text) {
            let ls = sec.to_ascii_lowercase();
            for (kk, vv) in ini_section(&text, &ls) {
                m.insert(format!("{ls}:{}", kk.to_ascii_lowercase()), cached_ini_value(vv));
            }
        }
        g.mod_files.cache.insert(key.clone(), m);
    }
    key
}

/// A JSON string standing for a form: `@`, the plugin's file name, `:`, the FormID without
/// its load-order index in hex, leading zeros optional [documented: ReadFromJSON,
/// "@FalloutNV.esm:096BCE"]. `None` for any other string; `Some(0)` for a plugin not
/// loaded [hypothesis: the form is none].
fn json_form(g: &Game, s: &str) -> Option<u32> {
    let rest = s.strip_prefix('@')?;
    let (file, id) = rest.rsplit_once(':')?;
    let id = u32::from_str_radix(id.trim(), 16).ok()?;
    let index = g.data.load_order.iter().position(|p| p.eq_ignore_ascii_case(file.trim()));
    Some(index.map_or(0, |i| ((i as u32) << 24) | (id & 0x00FF_FFFF)))
}

/// A JSON value as a script value: an object a string map, an array an array, numbers
/// and booleans numbers, `null` Ar_Null's 0, a form string the form [documented:
/// ReadFromJSON's examples].
fn json_to_xval(g: &mut Game, v: &serde_json::Value) -> XVal {
    use serde_json::Value as J;
    match v {
        J::Null => XVal::Num(0.0),
        J::Bool(b) => XVal::Num(f64::from(u8::from(*b))),
        J::Number(n) => XVal::Num(n.as_f64().unwrap_or(0.0)),
        J::String(s) => match json_form(g, s) {
            Some(r) => XVal::Ref(r),
            None => XVal::Str(s.clone()),
        },
        J::Array(items) => {
            let entries = items.iter().enumerate().map(|(i, x)| (XKey::Num(i as f64), json_to_xval(g, x))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        J::Object(m) => {
            let entries = m.iter().map(|(k, x)| (XKey::Str(k.clone()), json_to_xval(g, x))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::StringMap, entries))
        }
    }
}

/// A script value as JSON, the other way round [documented: WriteToJSON, "takes inputs
/// in the same format as what is outputted by ReadFromJSON"]: a form is `@`, its plugin,
/// `:` and its FormID in eight hex digits without the index [documented: WriteToJSON's
/// example, "@LonesomeRoad.esm:00003E43"]; no form, or one of no loaded plugin (made in
/// play), is `null`; a numeric map an object keyed by its numbers' text [hypothesis].
fn xval_to_json(g: &Game, v: &XVal, depth: usize) -> serde_json::Value {
    use serde_json::Value as J;
    match v {
        XVal::Num(x) => serde_json::Number::from_f64(*x).map_or(J::Null, J::Number),
        XVal::Str(s) => J::String(s.clone()),
        XVal::Ref(0) => J::Null,
        XVal::Ref(r) => match g.data.load_order.get((r >> 24) as usize) {
            Some(p) => J::String(format!("@{p}:{:08X}", r & 0x00FF_FFFF)),
            None => J::Null,
        },
        XVal::Array(id) => {
            let Some(a) = g.ext.array(*id).filter(|_| depth < 64) else { return J::Null };
            match a.kind {
                ArrayKind::List => J::Array(a.entries.iter().map(|(_, x)| xval_to_json(g, x, depth + 1)).collect()),
                _ => J::Object(
                    a.entries
                        .iter()
                        .map(|(k, x)| {
                            let key = match k {
                                XKey::Str(s) => s.clone(),
                                XKey::Num(n) => cell_text(&XVal::Num(*n)),
                            };
                            (key, xval_to_json(g, x, depth + 1))
                        })
                        .collect(),
                ),
            }
        }
    }
}

/// Put `value` at a JSON Pointer (RFC 6901) in `root`. Promotes a `null` root (including
/// a missing file) into `{}` so single-level pointers such as `"/k"` succeed, while
/// failing when any intermediate segment is missing rather than auto-creating intermediate
/// objects [hypothesis: the page does not specify missing-path creation; root-object
/// creation is retained for missing files / null roots while missing intermediate segments
/// return false]. An array index at the final segment equal to `len` (or `-`) appends.
/// False when any intermediate segment is missing or traverses a non-container value.
fn json_set(root: &mut serde_json::Value, pointer: &str, value: serde_json::Value) -> bool {
    use serde_json::Value as J;
    if pointer.is_empty() {
        *root = value;
        return true;
    }
    let Some(rest) = pointer.strip_prefix('/') else { return false };
    let parts: Vec<String> = rest.split('/').map(|p| p.replace("~1", "/").replace("~0", "~")).collect();
    if root.is_null() {
        *root = if parts.first().is_some_and(|p| p == "-") {
            J::Array(Vec::new())
        } else {
            J::Object(serde_json::Map::new())
        };
    }
    let mut cur = root;
    let mut value = Some(value);
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        cur = match cur {
            J::Object(m) => {
                if last {
                    m.insert(part.clone(), value.take().unwrap_or(J::Null));
                    return true;
                }
                let Some(next) = m.get_mut(part) else { return false };
                next
            }
            J::Array(items) => {
                let at = match part.parse::<usize>() {
                    Ok(n) if last => n.min(items.len()),
                    Ok(n) if n < items.len() => n,
                    Err(_) if last && part == "-" => items.len(),
                    _ => return false,
                };
                if last {
                    if at == items.len() {
                        items.push(value.take().unwrap_or(J::Null));
                    } else {
                        items[at] = value.take().unwrap_or(J::Null);
                    }
                    return true;
                }
                &mut items[at]
            }
            _ => return false,
        };
    }
    false
}

/// Strip JAXN `//` line comments, `/* ... */` block comments, and trailing commas
/// before `}` or `]` outside JSON string literals, failing on unterminated block
/// comments [observed: comments and trailing commas accepted in mode `1` and rejected
/// in mode `0`, `w4d_38_showoff_perk_stagger_fade`; design: unterminated `/*`
/// rejection and preserving leading/double commas so `serde_json` rejects `[,]` and
/// `[1,,]`].
fn preprocess_jaxn(input: &str) -> Option<String> {
    let bytes = input.trim_start_matches('\u{feff}').as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escape = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            no_comments.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            no_comments.push(b);
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            i += 2;
            while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                i += 1;
            }
            no_comments.push(b' ');
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i..].starts_with(b"*/") {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return None;
            }
            no_comments.push(b' ');
        } else {
            no_comments.push(b);
            i += 1;
        }
    }

    let mut out = Vec::with_capacity(no_comments.len());
    let mut in_string = false;
    let mut escape = false;
    let mut prev_sig: Option<u8> = None;
    for (idx, &b) in no_comments.iter().enumerate() {
        if in_string {
            out.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
                prev_sig = Some(b'"');
            }
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push(b);
        } else if b.is_ascii_whitespace() {
            out.push(b);
        } else if b == b',' {
            let next_sig = no_comments[idx + 1..]
                .iter()
                .copied()
                .find(|c| !c.is_ascii_whitespace());
            let is_trailing = matches!(next_sig, Some(b'}' | b']'))
                && !matches!(prev_sig, None | Some(b'[' | b'{' | b',' | b':'));
            if !is_trailing {
                out.push(b);
                prev_sig = Some(b);
            }
        } else {
            out.push(b);
            prev_sig = Some(b);
        }
    }
    String::from_utf8(out).ok()
}

fn parser_mode(args: &[XVal], index: usize) -> i32 {
    let raw = num(args, index, 0.0);
    if raw.is_finite() {
        raw.trunc() as i32
    } else {
        0
    }
}

/// Deepest { / [ nesting TaoConfig mode accepts, matching `serde_json`'s default recursion limit
/// [design]; deeper input fails to parse instead of overflowing the stack.
const MAX_TAO_DEPTH: usize = 128;

fn is_tao_bare_key_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

struct TaoParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> TaoParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, bytes: src.as_bytes(), pos: 0, depth: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws_and_comments(&mut self) -> Option<()> {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.bytes[self.pos..].starts_with(b"//") {
                self.pos += 2;
                while self.pos < self.bytes.len() && !matches!(self.bytes[self.pos], b'\r' | b'\n') {
                    self.pos += 1;
                }
            } else if self.bytes[self.pos..].starts_with(b"#") {
                self.pos += 1;
                while self.pos < self.bytes.len() && !matches!(self.bytes[self.pos], b'\r' | b'\n') {
                    self.pos += 1;
                }
            } else if self.bytes[self.pos..].starts_with(b"/*") {
                self.pos += 2;
                let mut closed = false;
                while self.pos < self.bytes.len() {
                    if self.bytes[self.pos..].starts_with(b"*/") {
                        self.pos += 2;
                        closed = true;
                        break;
                    }
                    self.pos += 1;
                }
                if !closed {
                    return None;
                }
            } else {
                return Some(());
            }
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'\\' {
                self.pos += 2;
                if self.pos > self.bytes.len() {
                    return None;
                }
            } else if b == b'"' {
                self.pos += 1;
                return serde_json::from_str(&self.src[start..self.pos]).ok();
            } else {
                self.pos += 1;
            }
        }
        None
    }

    fn parse_bare_token(&mut self) -> Option<String> {
        let start = self.pos;
        while self.pos < self.bytes.len() && is_tao_bare_key_byte(self.bytes[self.pos]) {
            self.pos += 1;
        }
        (self.pos > start).then(|| self.src[start..self.pos].to_string())
    }

    fn parse_key(&mut self) -> Option<String> {
        if self.peek() == Some(b'"') {
            self.parse_string()
        } else {
            self.parse_bare_token()
        }
    }

    fn parse_number_or_keyword(&mut self) -> Option<serde_json::Value> {
        let start = self.pos;
        // One scan for every token (negative or not), so glued input such as `-1foo` is one
        // malformed token that `serde_json` rejects, never two entries.
        while self.pos < self.bytes.len() && is_tao_bare_key_byte(self.bytes[self.pos]) {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if matches!(b, b'e' | b'E') && matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
        }
        (self.pos > start).then(|| serde_json::from_str(&self.src[start..self.pos]).ok()).flatten()
    }

    fn parse_value(&mut self) -> Option<serde_json::Value> {
        self.skip_ws_and_comments()?;
        match self.peek()? {
            b'{' => self.parse_braced_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(serde_json::Value::String),
            _ => self.parse_number_or_keyword(),
        }
    }

    fn parse_entry_into(&mut self, map: &mut serde_json::Map<String, serde_json::Value>, key: String) -> Option<()> {
        self.skip_ws_and_comments()?;
        if !matches!(self.peek(), Some(b':' | b'=')) {
            return None;
        }
        self.pos += 1;
        let value = self.parse_value()?;
        map.insert(key, value);
        Some(())
    }

    fn parse_braced_object(&mut self) -> Option<serde_json::Value> {
        if self.depth >= MAX_TAO_DEPTH {
            return None;
        }
        self.depth += 1;
        let out = self.parse_braced_object_inner();
        self.depth -= 1;
        out
    }

    fn parse_braced_object_inner(&mut self) -> Option<serde_json::Value> {
        if self.peek() != Some(b'{') {
            return None;
        }
        self.pos += 1;
        let mut map = serde_json::Map::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Some(serde_json::Value::Object(map));
            }
            let key = self.parse_key()?;
            self.parse_entry_into(&mut map, key)?;
            self.skip_ws_and_comments()?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {}
                Some(_) => {}
                None => return None,
            }
        }
    }

    fn parse_array(&mut self) -> Option<serde_json::Value> {
        if self.depth >= MAX_TAO_DEPTH {
            return None;
        }
        self.depth += 1;
        let out = self.parse_array_inner();
        self.depth -= 1;
        out
    }

    fn parse_array_inner(&mut self) -> Option<serde_json::Value> {
        if self.peek() != Some(b'[') {
            return None;
        }
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Some(serde_json::Value::Array(items));
            }
            items.push(self.parse_value()?);
            self.skip_ws_and_comments()?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Some(serde_json::Value::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn finish_implicit_object(&mut self, mut map: serde_json::Map<String, serde_json::Value>) -> Option<serde_json::Value> {
        loop {
            self.skip_ws_and_comments()?;
            if self.pos == self.bytes.len() {
                return Some(serde_json::Value::Object(map));
            }
            let key = self.parse_key()?;
            self.parse_entry_into(&mut map, key)?;
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b',') {
                self.pos += 1;
            }
        }
    }

    fn parse_document(&mut self) -> Option<serde_json::Value> {
        self.skip_ws_and_comments()?;
        let first = self.peek()?;
        let val = match first {
            b'{' => self.parse_braced_object()?,
            b'[' => self.parse_array()?,
            b'"' => {
                let s = self.parse_string()?;
                self.skip_ws_and_comments()?;
                if matches!(self.peek(), Some(b':' | b'=')) {
                    let mut map = serde_json::Map::new();
                    self.parse_entry_into(&mut map, s)?;
                    self.skip_ws_and_comments()?;
                    if self.peek() == Some(b',') {
                        self.pos += 1;
                    }
                    return self.finish_implicit_object(map);
                }
                serde_json::Value::String(s)
            }
            _ => {
                let saved = self.pos;
                if let Some(key) = self.parse_bare_token() {
                    self.skip_ws_and_comments()?;
                    if matches!(self.peek(), Some(b':' | b'=')) {
                        let mut map = serde_json::Map::new();
                        self.parse_entry_into(&mut map, key)?;
                        self.skip_ws_and_comments()?;
                        if self.peek() == Some(b',') {
                            self.pos += 1;
                        }
                        return self.finish_implicit_object(map);
                    }
                }
                self.pos = saved;
                self.parse_number_or_keyword()?
            }
        };
        self.skip_ws_and_comments()?;
        (self.pos == self.bytes.len()).then_some(val)
    }
}

/// Parse ShowOff `parserMode = 2` (TaoConfig) documents: standard JSON as well as
/// implicit top-level objects (`a = 42\nb = "tao"`), `=` or `:` separators, unquoted
/// `[A-Za-z0-9_.-]+` keys, optional commas/trailing commas, and `//` / `#` / `/* ... */`
/// comments [observed: standard JSON and `a = 42\nb = "tao"\n` accepted in mode `2` and
/// rejected in mode `0`, `w4d_38_showoff_perk_stagger_fade`; hypothesis: `#` comments,
/// nested `{}`/`[]`, optional commas; design: rejecting unterminated `/*` and keeping
/// advanced features like `@include` / `+` append / raw strings `[not built]`].
fn parse_taoconfig(input: &str) -> Option<serde_json::Value> {
    // The caller (parse_showoff_json) has already stripped any BOM.
    TaoParser::new(input).parse_document()
}

fn parse_showoff_json(text: &str, mode: i32) -> Option<serde_json::Value> {
    let stripped = text.trim_start_matches('\u{feff}');
    match mode {
        1 => {
            let cleaned = preprocess_jaxn(stripped)?;
            serde_json::from_str(&cleaned).ok()
        }
        2 => parse_taoconfig(stripped),
        // Mode 0 is strict JSON; unsupported non-0/1/2 modes fall back to strict
        // standard JSON [design].
        _ => serde_json::from_str(stripped).ok(),
    }
}

/// A JSON file under the game's folder: with `use_cache`, the cache's copy when present;
/// otherwise the UTF-8 file parsed fresh (UTF-8 BOM stripped). All three parser modes
/// (`0` JSON, `1` JAXN, `2` TaoConfig) read standard JSON, while JAXN comments and
/// trailing commas succeed in mode `1` and fail in mode `0`, and TaoConfig `key = value`
/// succeeds in mode `2` and fails in mode `0` [observed: Fallout: New Vegas 1.4.0.525 +
/// xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10
/// official base masters, `w4d_38_showoff_perk_stagger_fade`
/// (`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679):
/// `json(42,42,42,0/1,0/1)` (standard JSON across modes 0/1/2, JAXN in modes 0/1,
/// TaoConfig in modes 0/2); no DLL or source consulted]. Mode `1` supports `//` line
/// comments, `/* ... */` block comments (rejecting unterminated `/*` [design]), and
/// trailing commas before `}` or `]` (rejecting leading/double commas [design]); other
/// unprobed JAXN extensions (e.g., unquoted keys, single-quoted strings, hex integers)
/// remain [not built]. Mode `2` parses standard JSON and TaoConfig key/value entries
/// (`=`/`:`, unquoted keys, nested `{}`/`[]`, optional/trailing commas, `//`/`#`/`/* */`
/// comments [hypothesis]; unterminated `/*` rejected [design]; `@include`/`+`/raw strings
/// `[not built]`). Unsupported non-0/1/2 modes fall back to strict standard JSON [design].
fn json_file(g: &Game, path: &str, mode: i32, use_cache: bool) -> Option<serde_json::Value> {
    if use_cache {
        if let Some(v) = g.mod_files.showoff_json.get(&norm(path)) {
            return Some(v.clone());
        }
    }
    let text = g.mod_files.read_root_utf8(path)?;
    parse_showoff_json(&text, mode)
}

/// The functions of this file; `None` for any other name.
pub fn call(g: &mut Game, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
    let zero = XVal::Num(0.0);
    let v = match name {
        // ---- SUP's INI readers, any file under the game's folder ----
        // `path section key`, the path from the game's folder with `/` or `\`, the
        // section and key in any case, a UTF-8 byte order mark and spaces before a
        // section's bracket passed over [documented: ReadINIFloatFromFile, "relative to
        // the game folder"; observed: sup3 ini.float.*]. A missing key or file gives 0,
        // the Alt form NaN [documented; observed: ini.float.missing, ini.alt.*]. A path
        // that leaves the game folder is not read [decision: mod_files::on_disk, the
        // charter; the original read one, sup3 ini.float.outside].
        "readinifloatfromfile" | "readinifloatfromfilealt" | "readinistringfromfile" => {
            let found = sup_ini(g, args).and_then(|t| ini_get(&t, &text(args, 1).unwrap_or_default().trim().to_ascii_lowercase(), text(args, 2).unwrap_or_default().trim()));
            match (name, found) {
                ("readinistringfromfile", v) => XVal::Str(v.unwrap_or_default()),
                (_, Some(v)) => XVal::Num(num_of(&v)),
                ("readinifloatfromfilealt", None) => XVal::Num(f64::NAN),
                _ => zero,
            }
        }
        // `path section`: the section's keys; `path`: the file's sections; each sorted
        // [observed: sup3 ini.keys, JohnnyGuitar.ini's nine [MAIN] keys from
        // bFixDeathVoicelines to bReset3rdPersonCamera, not in the file's order;
        // hypothesis: without regard to case, and the sections the same]. A missing file
        // gives no array [observed: ini.sections.nofile].
        "readinisectionkeysfromfile" | "readinisectionsfromfile" => {
            let Some(t) = sup_ini(g, args) else { return Some(Ok(zero)) };
            let mut names: Vec<String> = if name == "readinisectionsfromfile" {
                ini_sections(&t)
            } else {
                ini_section(&t, &text(args, 1).unwrap_or_default().trim().to_ascii_lowercase()).into_iter().map(|(k, _)| k).collect()
            };
            names.sort_by_key(|n| n.to_ascii_lowercase());
            names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            let entries = names.into_iter().enumerate().map(|(i, n)| (XKey::Num(i as f64), XVal::Str(n))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // ---- JIP's array files, under the game's folder ----
        // `path append array [transpose]`: a list is one line of tab-separated values; a
        // list of lists is its columns side by side (transposed: its rows); appending
        // starts a new line; returns 1 [observed: gaps10, ar_List 4 5 6 writes `4\t5\t6`
        // with no newline after, appending 7 8 9 adds `\n7\t8\t9`].
        "writearraytofile" => {
            let path = text(args, 0).unwrap_or_default();
            let append = num(args, 1, 0.0) != 0.0;
            let transpose = num(args, 3, 0.0) != 0.0;
            let Some(XVal::Array(id)) = args.get(2) else { return Some(Ok(zero)) };
            let vals: Vec<XVal> = g.ext.array(*id).map(|a| a.entries.iter().map(|(_, v)| v.clone()).collect()).unwrap_or_default();
            let cols: Vec<Vec<XVal>> = vals
                .iter()
                .filter_map(|v| match v {
                    XVal::Array(i) => g.ext.array(*i).map(|a| a.entries.iter().map(|(_, v)| v.clone()).collect()),
                    _ => None,
                })
                .collect();
            let rows: Vec<Vec<XVal>> = if cols.is_empty() {
                vec![vals]
            } else if transpose {
                cols
            } else {
                let n = cols.iter().map(Vec::len).max().unwrap_or(0);
                (0..n).map(|i| cols.iter().map(|c| c.get(i).cloned().unwrap_or(XVal::Str(String::new()))).collect()).collect()
            };
            let body = rows.iter().map(|r| r.iter().map(cell_text).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n");
            let text = match g.mod_files.read_root(&path).filter(|_| append) {
                Some(old) if !old.is_empty() => format!("{old}\n{body}"),
                _ => body,
            };
            XVal::Num(if g.mod_files.write_root(&path, text) { 1.0 } else { 0.0 })
        }
        // `path [transpose]`: one line gives a list of its values; more give a list of
        // columns (transposed: of rows); numbers read as numbers; a missing file gives
        // no array [observed: gaps10, 4 5 6 reads back with element 1 = 5; two lines of
        // three give 3; missing -1].
        "readarrayfromfile" => {
            let path = text(args, 0).unwrap_or_default();
            let transpose = num(args, 1, 0.0) != 0.0;
            let Some(t) = g.mod_files.read_root(&path) else { return Some(Ok(zero)) };
            // One or more tabs between values; `$text` a string, `@File.esm:XXXXXX` a form
            // of that file, else a number [documented: ReadArrayFromFile]. Anything else
            // is no value, a `;` ends the line (a comment, or a row commented out), and a
            // line without values is no row [hypothesis: Food Scraps' config files comment
            // their columns and rows so].
            let order: Vec<String> = g.data.load_order.iter().map(|p| p.to_ascii_lowercase()).collect();
            let parse = |c: &str| -> Option<XVal> {
                let c = c.trim_matches(|ch: char| ch == '\r' || ch == ' ');
                if let Some(s) = c.strip_prefix('$') {
                    return Some(XVal::Str(s.to_string()));
                }
                // A form of a file not loaded is the empty form, in its column [hypothesis:
                // Food Scraps lists other mods' forms and skips a row whose form is not
                // valid (`if IsFormValid rRef == 0`)].
                if let Some(f) = c.strip_prefix('@') {
                    let form = f.rsplit_once(':').and_then(|(file, hex)| {
                        let i = order.iter().position(|p| *p == file.trim().to_ascii_lowercase())?;
                        let id = u32::from_str_radix(hex.trim(), 16).ok()?;
                        Some(((i as u32) << 24) | (id & 0x00FF_FFFF))
                    });
                    return Some(XVal::Ref(form.unwrap_or(0)));
                }
                c.parse::<f64>().ok().map(XVal::Num)
            };
            let rows: Vec<Vec<XVal>> = t
                .lines()
                .map(|l| l.split('\t').filter(|c| !c.trim().is_empty()).take_while(|c| !c.trim_start().starts_with(';')).filter_map(parse).collect::<Vec<_>>())
                .filter(|r| !r.is_empty())
                .collect();
            let list = |g: &mut Game, items: Vec<XVal>| {
                let entries = items.into_iter().enumerate().map(|(i, v)| (XKey::Num(i as f64), v)).collect();
                XVal::Array(g.ext.new_array(ArrayKind::List, entries))
            };
            if rows.len() == 1 {
                let r = rows.into_iter().next().unwrap_or_default();
                return Some(Ok(list(g, r)));
            }
            let groups: Vec<Vec<XVal>> = if transpose {
                rows
            } else {
                let n = rows.iter().map(Vec::len).max().unwrap_or(0);
                (0..n).map(|i| rows.iter().filter_map(|r| r.get(i).cloned()).collect()).collect()
            };
            let inner: Vec<XVal> = groups.into_iter().map(|c| list(g, c)).collect();
            list(g, inner)
        }
        // ---- ppNVSE's line files ----
        // `path [start] [end]`: the file's lines as strings, from `start` (0 the first) up
        // to before `end` [documented: pReadFile, "0 5" reads the first five lines;
        // hypothesis: the end left out], the path under the game's folder as
        // ReadArrayFromFile's [documented: pWriteFile, "relative to the game's
        // installation path"]. A missing file gives an empty array [hypothesis].
        "preadfile" => {
            let path = text(args, 0).unwrap_or_default();
            let lines: Vec<String> = g.mod_files.read_root(&path).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
            let start = num(args, 1, 0.0).max(0.0) as usize;
            let end = match args.get(2) {
                Some(XVal::Num(e)) => e.max(0.0) as usize,
                _ => lines.len(),
            }
            .min(lines.len());
            let entries = lines.into_iter().skip(start).take(end.saturating_sub(start)).enumerate().map(|(i, l)| (XKey::Num(i as f64), XVal::Str(l))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // `path array [append]`: one line per element [documented: pWriteFile], into
        // NVForever's own layer, never the game's folder (`write_root`); pWriteFileAlt's
        // path is under Data [documented: pWriteFileAlt, "relative to the game's DATA
        // path"; hypothesis: the calling mod's staging folder is its place in Data]. 1
        // when written, 0 without a path or an array [documented: pWriteFileAlt].
        "pwritefile" | "pwritefilealt" => {
            let path = text(args, 0).unwrap_or_default();
            let Some(XVal::Array(id)) = args.get(1) else { return Some(Ok(zero)) };
            if path.trim().is_empty() {
                return Some(Ok(zero));
            }
            let lines: Vec<String> = g.ext.array(*id).map(|a| a.entries.iter().map(|(_, v)| cell_text(v)).collect()).unwrap_or_default();
            let append = num(args, 2, 0.0) != 0.0;
            let body = lines.join("\n");
            let alt = name == "pwritefilealt";
            let old = if alt { g.mod_files.read(&path) } else { g.mod_files.read_root(&path) };
            let text = match old.filter(|_| append) {
                Some(o) if !o.is_empty() => format!("{o}\n{body}"),
                _ => body,
            };
            // A path that would leave NVForever's layer is refused: 0 [decision: PR #1291
            // review, the charter; the page gives no failure value].
            let ok = if alt { g.mod_files.write(&path, text) } else { g.mod_files.write_root(&path, text) };
            XVal::Num(if ok { 1.0 } else { 0.0 })
        }
        // ---- LU: read the file each time; write it at once ----
        "getinifloat" | "getinistring" => {
            let Some((s, k)) = text(args, 0).as_deref().and_then(section_key) else { return Some(Ok(zero)) };
            let path = ini_path(g, text(args, 1).as_deref());
            // "Each time" as LU does, through the kept text until a write (`read_ini`).
            let v = g.mod_files.read_ini(&path).and_then(|t| ini_get(&t, &s, &k));
            // A text value reads 0 as a number [observed].
            if name == "getinifloat" { XVal::Num(v.map_or(0.0, |v| num_of(&v))) } else { XVal::Str(v.unwrap_or_default()) }
        }
        "setinifloat" | "setinistring" => {
            let Some(raw) = text(args, 0) else { return Some(Ok(zero)) };
            let Some((s, k)) = section_key(&raw) else { return Some(Ok(zero)) };
            let i = raw.find([':', '/', '\\']).unwrap_or(0);
            let (sn, kn) = (raw[..i].trim().to_string(), raw[i + 1..].trim().to_string());
            let value = if name == "setinifloat" { lu_number(num(args, 1, 0.0)) } else { text(args, 1).unwrap_or_default() };
            let path = ini_path(g, text(args, 2).as_deref());
            let old = g.mod_files.read(&path).unwrap_or_default();
            let new = ini_set(&old, &s, &k, &value, &sn, &kn);
            g.mod_files.write(&path, new);
            zero
        }
        // ---- LU's INI writers (`Data\Config`, NVForever's layer) ----
        // `section keysValues [file]`: each key of the string map set in the section,
        // numbers as LU writes them [documented: SetINISection; a missing file or folder
        // is made].
        "setinisection" => {
            let Some(raw) = text(args, 0).filter(|s| !s.trim().is_empty()) else { return Some(Ok(zero)) };
            let Some(XVal::Array(id)) = args.get(1) else { return Some(Ok(zero)) };
            let pairs: Vec<(String, String)> = g
                .ext
                .array(*id)
                .map(|a| {
                    a.entries
                        .iter()
                        .map(|(k, v)| {
                            let key = match k {
                                XKey::Str(s) => s.clone(),
                                XKey::Num(n) => lu_number(*n),
                            };
                            let value = match v {
                                XVal::Num(n) => lu_number(*n),
                                other => cell_text(other),
                            };
                            (key, value)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let path = ini_path(g, text(args, 2).as_deref());
            let mut t = g.mod_files.read(&path).unwrap_or_default();
            let sec = raw.trim().to_ascii_lowercase();
            for (k, v) in pairs {
                t = ini_set(&t, &sec, &k.to_ascii_lowercase(), &v, raw.trim(), &k);
            }
            g.mod_files.write(&path, t);
            zero
        }
        // `Section:Key [file]`: the key removed [documented: RemoveINIKey]; nothing is
        // written when the file has no such key [hypothesis].
        "removeinikey" => {
            let Some((s, k)) = text(args, 0).as_deref().and_then(section_key) else { return Some(Ok(zero)) };
            let path = ini_path(g, text(args, 1).as_deref());
            if let Some(t) = g.mod_files.read(&path).and_then(|t| ini_remove_key(&t, &s, &k)) {
                g.mod_files.write(&path, t);
            }
            zero
        }
        // `section [file]`: the section and its keys removed [documented: RemoveINISection].
        "removeinisection" => {
            let sec = text(args, 0).unwrap_or_default().trim().to_ascii_lowercase();
            let path = ini_path(g, text(args, 1).as_deref());
            if let Some(t) = g.mod_files.read(&path).and_then(|t| ini_remove_section(&t, &sec)) {
                g.mod_files.write(&path, t);
            }
            zero
        }
        "getinisection" => {
            let sec = text(args, 0).unwrap_or_default().to_ascii_lowercase();
            let path = ini_path(g, text(args, 1).as_deref());
            let numeric = num(args, 2, 0.0) != 0.0;
            let pairs = g.mod_files.read_ini(&path).map(|t| ini_section(&t, &sec)).unwrap_or_default();
            let entries = pairs.into_iter().map(|(k, v)| (XKey::Str(k), if numeric { XVal::Num(num_of(&v)) } else { XVal::Str(v) })).collect();
            XVal::Array(g.ext.new_array(ArrayKind::StringMap, entries))
        }
        "getinisectionnames" => {
            let path = ini_path(g, text(args, 0).as_deref());
            let names = g.mod_files.read_ini(&path).map(|t| ini_sections(&t)).unwrap_or_default();
            let entries = names.into_iter().enumerate().map(|(i, n)| (XKey::Num(i as f64), XVal::Str(n))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // ---- ShowOff: a file is read once and kept; OrCreate changes only the cache
        // [observed: the created key was not in the file, and LU read 0] ----
        "getinifloatordefault_cached" | "getinistringordefault_cached" | "getinifloatorcreate_cached" | "getinistringorcreate_cached" | "setinivalue_cached" | "setiniinteger_cached" => {
            let Some(raw) = text(args, 0) else { return Some(Ok(zero)) };
            let Some((s, k)) = section_key(&raw) else { return Some(Ok(zero)) };
            let file_at = if name.starts_with("set") { 2 } else { 1 };
            let path = ini_path(g, text(args, file_at).as_deref());
            let key = norm(&path);
            if !g.mod_files.cache.contains_key(&key) {
                let text = g.mod_files.read(&path).unwrap_or_default();
                let mut m = HashMap::new();
                for sec in ini_sections(&text) {
                    let ls = sec.to_ascii_lowercase();
                    for (kk, vv) in ini_section(&text, &ls) {
                        m.insert(format!("{ls}:{}", kk.to_ascii_lowercase()), cached_ini_value(vv));
                    }
                }
                g.mod_files.cache.insert(key.clone(), m);
            }
            let ck = format!("{s}:{k}");
            let cached = g.mod_files.cache.get(&key).and_then(|m| m.get(&ck)).cloned();
            let float = name.contains("float") || name == "setiniinteger_cached";
            match name {
                // A missing key gives the default (0 without one); a text value gives 0
                // for the float form, not the default [observed].
                "getinifloatordefault_cached" => XVal::Num(cached.map_or(num(args, 2, 0.0), |v| num_of(&v))),
                "getinistringordefault_cached" => XVal::Str(cached.or_else(|| text(args, 2)).unwrap_or_default()),
                "getinifloatorcreate_cached" | "getinistringorcreate_cached" => {
                    let v = match cached {
                        Some(v) => v,
                        None => {
                            let v = text(args, 2).unwrap_or_default();
                            if let Some(m) = g.mod_files.cache.get_mut(&key) {
                                m.insert(ck, v.clone());
                            }
                            v
                        }
                    };
                    if float { XVal::Num(num_of(&v)) } else { XVal::Str(v) }
                }
                // The cache and the file [hypothesis: not probed].
                _ => {
                    let value = if float { lu_number(num(args, 1, 0.0).trunc()) } else { text(args, 1).unwrap_or_default() };
                    if let Some(m) = g.mod_files.cache.get_mut(&key) {
                        m.insert(ck, value.clone());
                    }
                    let i = raw.find([':', '/', '\\']).unwrap_or(0);
                    let old = g.mod_files.read(&path).unwrap_or_default();
                    let new = ini_set(&old, &s, &k, &value, raw[..i].trim(), raw[i + 1..].trim());
                    g.mod_files.write(&path, new);
                    XVal::Num(1.0)
                }
            }
        }
        "clearfilecacheshowoff" => {
            let path = norm(&text(args, 0).unwrap_or_default());
            let had = g.mod_files.cache.keys().chain(g.mod_files.showoff_json.keys()).any(|k| k.ends_with(&path) && !path.is_empty());
            g.mod_files.cache.retain(|k, _| path.is_empty() || !k.ends_with(&path));
            g.mod_files.showoff_json.retain(|k, _| path.is_empty() || !k.ends_with(&path));
            XVal::Num(f64::from(u8::from(had)))
        }
        // `sectionAndKey [iniPath]`: whether the cached file has the key; the file is
        // cached when it was not [documented: HasINISetting_Cached, alias HasINISettingC].
        "hasinisetting_cached" | "hasinisettingc" => {
            let Some((s, k)) = text(args, 0).as_deref().and_then(section_key) else { return Some(Ok(zero)) };
            let path = ini_path(g, text(args, 1).as_deref());
            let key = cache_ini(g, &path, false);
            XVal::Num(f64::from(u8::from(g.mod_files.cache.get(&key).is_some_and(|m| m.contains_key(&format!("{s}:{k}"))))))
        }
        // `[iniPath]`: the cache read again from the file, what it held lost; 1 when the
        // file exists [documented: ReloadIniCache; hypothesis: a missing file fails and
        // leaves the cache as it was].
        "reloadinicache" => {
            let path = ini_path(g, text(args, 0).as_deref());
            if g.mod_files.read(&path).is_none() {
                return Some(Ok(zero));
            }
            cache_ini(g, &path, true);
            XVal::Num(1.0)
        }
        // `[iniPath]`: the cached keys written to the file, each in place or added to its
        // section; 1 when written, 0 with no cache of the file [documented:
        // SaveCachedIniFile, alias SaveCachedIni; hypothesis: the file's comments and
        // order kept, keys the cache added written in lower case, as the cache keeps them].
        "savecachedinifile" | "savecachedini" => {
            let path = ini_path(g, text(args, 0).as_deref());
            let Some(m) = g.mod_files.cache.get(&norm(&path)) else { return Some(Ok(zero)) };
            let mut pairs: Vec<(String, String)> = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            pairs.sort();
            let mut t = g.mod_files.read(&path).unwrap_or_default();
            for (sk, v) in pairs {
                if let Some((s, k)) = sk.split_once(':') {
                    if ini_get(&t, s, k).as_deref() != Some(v.as_str()) {
                        t = ini_set(&t, s, k, &v, s, k);
                    }
                }
            }
            XVal::Num(f64::from(u8::from(g.mod_files.write(&path, t))))
        }
        // ---- ShowOff's JSON files, under the game's folder (`read_root`) ----
        // `filepath [jsonPointer] [parserMode] [useCache]`: the value at the pointer (the
        // root for ""), converted (`json_to_xval`); kept in the cache when asked
        // [documented: ReadFromJSON]. A missing file gives no value: the call fails
        // [observed 2026-11-08: showoff4.readjson.missing, TestExpr 0]; a file that is not
        // JSON likewise, a pointer to nothing 0 [hypothesis].
        "readfromjson" => {
            let path = text(args, 0).unwrap_or_default();
            let pointer = text(args, 1).unwrap_or_default();
            let mode = parser_mode(args, 2);
            let use_cache = num(args, 3, 0.0) != 0.0;
            let Some(root) = json_file(g, &path, mode, use_cache) else { return Some(Err(format!("ReadFromJSON: no JSON file {path}"))) };
            if use_cache {
                g.mod_files.showoff_json.entry(norm(&path)).or_insert_with(|| root.clone());
            }
            match root.pointer(&pointer) {
                Some(v) => {
                    let v = v.clone();
                    json_to_xval(g, &v)
                }
                None => zero,
            }
        }
        // `toWrite filepath [jsonPointer] [parserMode] [useCache] [saveFile]
        // [compactFormatting]`: the value converted and put at the pointer of the file's
        // JSON (parsed with `parserMode` so mode `1` updates existing JAXN files and
        // mode `2` updates existing TaoConfig files without resetting to `null`; saved
        // files emit standard JSON without preserving comments [design]; a missing file,
        // malformed non-JSON file, or `null` root starts from `null` and promotes the
        // root to `{}` for a single-level pointer, while missing intermediate segments
        // return `0` without creating intermediate objects [hypothesis]); cached when
        // asked, saved unless saveFile is 0, minified or indented [documented:
        // WriteToJSON]. Saved into NVForever's layer, never the game's folder
        // (`write_root`). 1 when done [documented: "success"].
        "writetojson" => {
            let Some(value) = args.first() else { return Some(Ok(zero)) };
            let path = text(args, 1).unwrap_or_default();
            if path.trim().is_empty() || on_disk(Path::new(""), &path).is_none() {
                return Some(Ok(zero));
            }
            let pointer = text(args, 2).unwrap_or_default();
            let mode = parser_mode(args, 3);
            let use_cache = num(args, 4, 0.0) != 0.0;
            let save_file = num(args, 5, 1.0) != 0.0;
            let new = xval_to_json(g, value, 0);
            let mut root = json_file(g, &path, mode, use_cache).unwrap_or(serde_json::Value::Null);
            if !json_set(&mut root, &pointer, new) {
                return Some(Ok(zero));
            }
            let key = norm(&path);
            if use_cache {
                g.mod_files.showoff_json.insert(key.clone(), root.clone());
            }
            let mut ok = true;
            if save_file {
                let body = if num(args, 6, 0.0) != 0.0 { serde_json::to_string(&root) } else { serde_json::to_string_pretty(&root) }.unwrap_or_default();
                ok = g.mod_files.write_root(&path, body);
                if ok && !use_cache {
                    // Drop any stale cached document so a later cached read observes the new file [design].
                    g.mod_files.showoff_json.remove(&key);
                }
            }
            XVal::Num(f64::from(u8::from(ok)))
        }
        // `folderPath`: a folder under the game's folder, made in NVForever's layer; 1
        // when made [documented: CreateFolder, alias CreateDirectory].
        "createfolder" | "createdirectory" => {
            let rel = text(args, 0).unwrap_or_default().replace('/', "\\");
            XVal::Num(f64::from(u8::from(g.mod_files.make_folder_root(&rel))))
        }
        // `list [fileName] [bAppend]`: the list's forms, to the console, or to a file under
        // the game's folder, added after its text unless bAppend is 0 [documented:
        // DumpFormList, alias FListDump]. The lines are NVForever's own words.
        "dumpformlist" | "flistdump" => {
            let l = match args.first() {
                Some(XVal::Ref(r)) if *r != 0 => fnv_sim::FormId(*r),
                _ => return Some(Ok(zero)),
            };
            let members = crate::functions::list_members(g, l);
            let mut lines = vec![format!("Form list {} ({:08X}): {} forms", g.data.name(l), l.0, members.len())];
            lines.extend(members.iter().enumerate().map(|(i, f)| format!("  {i}: {:08X} {}", f.0, g.data.name(*f))));
            match text(args, 1).filter(|f| !f.trim().is_empty()) {
                None => g.console_out.extend(lines),
                Some(file) => {
                    let body = lines.join("\n");
                    let t = match g.mod_files.read_root(&file).filter(|_| num(args, 2, 1.0) != 0.0) {
                        Some(old) if !old.is_empty() => format!("{old}\n{body}"),
                        _ => body,
                    };
                    g.mod_files.write_root(&file, t);
                }
            }
            zero
        }
        // ---- MCM: "File/Section/Key" of Data\Config\File.ini; a number is written with
        // four decimals [observed: "fMcm=5.0000"] ----
        "getmodinisetting" | "setmodinisetting" => {
            let raw = text(args, 0).unwrap_or_default();
            let mut parts = raw.splitn(3, ['/', '\\']);
            let (Some(file), Some(sec), Some(key)) = (parts.next(), parts.next(), parts.next()) else { return Some(Ok(zero)) };
            let path = ini_path(g, Some(file));
            if name == "getmodinisetting" {
                return Some(Ok(match g.mod_files.read_ini(&path).and_then(|t| ini_get(&t, &sec.to_ascii_lowercase(), key)) {
                    Some(v) => match v.trim().parse::<f64>() {
                        Ok(n) => XVal::Num(n),
                        Err(_) => XVal::Str(v),
                    },
                    None => zero,
                }));
            }
            let value = match args.get(1) {
                Some(XVal::Num(n)) => format!("{n:.4}"),
                Some(XVal::Str(s)) => s.clone(),
                _ => String::new(),
            };
            let old = g.mod_files.read(&path).unwrap_or_default();
            let new = ini_set(&old, &sec.to_ascii_lowercase(), &key.to_ascii_lowercase(), &value, sec, key);
            g.mod_files.write(&path, new);
            zero
        }
        // ---- JIP / LU files ----
        // 1 a loose file, 2 inside an archive, 0 none; with isFolder, a folder
        // [observed: a loose plugin 1, a mesh in a BSA 2, "NVSE" as a folder 1].
        "fileexists" => {
            let p = text(args, 0).unwrap_or_default().replace('/', "\\");
            let folder = num(args, 1, 0.0) != 0.0;
            // The disk walks through the folder memo ([`DiskIndex::fileexists`]), the same
            // answers as [`fileexists_loose`].
            let (loose, host) = with_index(|ix, r| {
                // The host's answer, asked once (an index lookup): 1 a loose file, 2 in an
                // archive, 0 none.
                let host = if folder { 0 } else { r.lookup.as_ref().map_or(0, |f| f(&p)) };
                (ix.fileexists(&g.mod_files, r, &p, folder, host), host)
            });
            if loose {
                XVal::Num(1.0)
            } else if !folder {
                XVal::Num(f64::from(host))
            } else {
                zero
            }
        }
        // [documented: file-enumeration-data-roots.md] Both APIs use Data-relative
        // directories and optional name filters; read roots include the mods layer.
        "getfilesinfolder" | "getfoldersinfolder" => {
            let folders = name == "getfoldersinfolder";
            let p = text(args, 0).unwrap_or_default().replace('/', "\\");
            let filter = text(args, 1).unwrap_or_else(|| "*".into()).to_ascii_lowercase();
            let names = with_index(|ix, r| ix.names_in_folder(r, &p, &filter, folders));
            let entries = names.into_iter().enumerate().map(|(i, n)| (XKey::Num(i as f64), XVal::Str(n))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        _ => return None,
    };
    Some(Ok(v))
}

/// FileExists's "a loose file (or, with `folder`, a folder) is there": the answers that
/// need no disk first ([`fileexists_known`]), then the walks of real folders
/// ([`fileexists_on_disk`]), which run only when nothing before answered. `host` is the
/// host's answer for the path (`Roots::lookup`, 0 for a folder).
///
/// [observed: a 300+ plugin Mod Organizer 2 list's start, FileExists 652 calls in 1.7 s;
/// design: the GameRoot\Data walk had been made on every call, even when the host's index
/// had answered.]
///
/// FileExists itself now asks [`DiskIndex::fileexists`], the same answers from listings
/// read once; this walk, every folder looked at again on each call, stays as the tests'
/// oracle.
#[cfg(test)]
fn fileexists_loose(files: &ModFiles, r: &Roots, p: &str, folder: bool, host: u8) -> bool {
    fileexists_known(files, r, p, folder, host) || fileexists_on_disk(r, p, folder)
}

/// The answers without a disk walk: the host's index (a Mod Organizer 2 merge's mod folders
/// are not walked on disk, `Roots::disk_roots`) and this session's written files (by Data
/// path, or under the game's folder as `<root>\data\...`).
fn fileexists_known(files: &ModFiles, r: &Roots, p: &str, folder: bool, host: u8) -> bool {
    if folder {
        return r.hosted() && !host_listing(r, p).is_empty();
    }
    let key = norm(p);
    host == 1 || files.written.contains_key(&key) || files.written.contains_key(&format!("<root>\\data\\{key}"))
}

/// The walks on disk, in any case and never outside the root (`find_dir`, `find_file`):
/// NVForever's copy of the game's folder (`GameRoot\Data`), then the read roots.
#[cfg(test)]
fn fileexists_on_disk(r: &Roots, p: &str, folder: bool) -> bool {
    let found = |base: &Path| if folder { find_dir(base, p).is_some() } else { find_file(base, p).is_some() };
    r.write.as_ref().and_then(|w| find_dir(&w.join(GAME_ROOT), "Data")).is_some_and(|data_dir| found(&data_dir))
        || (if folder { r.disk_roots() } else { r.disk_roots_for(p) }).into_iter().any(|root| found(root.as_path()))
}

/// A `*` / `?` file-name pattern.
fn glob(pat: &str, s: &str) -> bool {
    fn go(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&p[1..], s) || (!s.is_empty() && go(p, &s[1..])),
            (Some(b'?'), Some(_)) => go(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &s[1..]),
            _ => false,
        }
    }
    go(pat.as_bytes(), s.as_bytes())
}

/// The folder memo of FileExists, GetFilesInFolder and GetFoldersInFolder, for the current
/// roots ([`with_index`]).
static INDEX: Mutex<Option<DiskIndex>> = Mutex::new(None);

/// What the file questions saw on disk, so each folder is listed once instead of on every
/// call [observed: 2026-12-12, the script profiler, a 244-plugin load order from an
/// MO2-style mods folder: FileExists 650 µs a call on average, 161 ms the worst (the
/// first), 9.8 calls a frame at the start; GetFilesInFolder and GetFoldersInFolder 380 µs
/// a call. Each call looked at the same folders again: a system call per part of the path
/// in every root, a whole listing of the parent on each miss, and for a file at Data's top
/// level the listing of every mod folder (`Roots::disk_roots_for`)].
///
/// The answers are those of [`find_dir`] and [`find_file`] (parts matched without regard to
/// case, the exact spelling first, never outside the root): a listing keeps each name as
/// on disk and whether it is a folder or a file, links followed as `Path::is_dir` does.
/// A part that Windows could match without it being in the listing in another case (a
/// letter outside ASCII, a trailing dot or space, a short `~` name) is asked of the disk as
/// before. Valid for one revision of the roots (`stamp`, [`roots_generation`]); NVForever's
/// own writes drop the write root's folders ([`forget_write_root`]), other writers call
/// [`files_changed`]. The host's index (`Roots::list`) does not change while the roots
/// stay, so its listings are kept too.
#[derive(Default)]
struct DiskIndex {
    stamp: u64,
    /// Each folder looked at, by its path on disk.
    dirs: HashMap<PathBuf, Dir>,
    /// The host's loose files under a folder ([`host_listing`]), by [`norm`]ed folder.
    host: HashMap<String, Arc<Vec<String>>>,
    /// Whether the host has any loose file under a folder (FileExists's folder answer).
    host_any: HashMap<String, bool>,
    /// The files at Data's top level in every read root, for FileExists of a plugin or an
    /// INI there ([`DiskIndex::top_file`]).
    top: Option<TopFiles>,
}

/// One folder as [`Listing::read`] found it.
#[derive(Clone)]
enum Dir {
    Listed(Arc<Listing>),
    /// No such folder: nothing in it can be there either.
    Missing,
    /// There, maybe, but not listed (no right to): each name is asked of the disk.
    Unreadable,
}

/// A folder's entries in the system's order, and their places by lower-case name.
struct Listing {
    entries: Vec<Entry>,
    by_lower: HashMap<String, Vec<usize>>,
}

struct Entry {
    /// The name as the walks compare it (`to_string_lossy`).
    name: String,
    /// The name as on disk, to join.
    os: std::ffi::OsString,
    dir: bool,
    file: bool,
}

/// The lower-case names of the files at the top of the read roots, and the roots asked on
/// each call instead: those at or around the write root (NVForever writes there), and
/// those that could not be listed.
struct TopFiles {
    files: std::collections::HashSet<String>,
    live: Vec<PathBuf>,
}

impl Listing {
    fn read(dir: &Path) -> Dir {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Dir::Missing,
            Err(_) => return Dir::Unreadable,
        };
        let mut entries = Vec::new();
        let mut by_lower: HashMap<String, Vec<usize>> = HashMap::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            // The entry's own type (no system call on most systems); a link's target's.
            let (dir, file) = match e.file_type() {
                Ok(t) if !t.is_symlink() => (t.is_dir(), t.is_file()),
                _ => std::fs::metadata(e.path()).map_or((false, false), |m| (m.is_dir(), m.is_file())),
            };
            by_lower.entry(name.to_ascii_lowercase()).or_default().push(entries.len());
            entries.push(Entry { name, os: e.file_name(), dir, file });
        }
        Dir::Listed(Arc::new(Listing { entries, by_lower }))
    }

    /// The entry `find_dir` (`dir`) or `find_file` would take for `part`: the exact
    /// spelling when it is of the kind asked, else the first of that name in any case.
    fn pick(&self, part: &str, dir: bool) -> Option<&std::ffi::OsStr> {
        let at = self.by_lower.get(&part.to_ascii_lowercase())?;
        let mut first: Option<&std::ffi::OsString> = None;
        for &i in at {
            let e = &self.entries[i];
            if (dir && e.dir) || (!dir && e.file) {
                if e.name == part {
                    return Some(e.os.as_os_str());
                }
                if first.is_none() {
                    first = Some(&e.os);
                }
            }
        }
        first.map(std::ffi::OsString::as_os_str)
    }
}

/// Whether Windows could find `part` under a spelling the listing does not hold in any
/// ASCII case: a letter outside ASCII in another case, a trailing dot or space (dropped),
/// a short `~` name.
fn may_alias(part: &str) -> bool {
    !part.is_ascii() || part.ends_with(['.', ' ']) || part.contains('~')
}

/// Whether `path` is `dir` or under it, each part compared without regard to case.
fn path_under(path: &Path, dir: &Path) -> bool {
    let mut p = path.components();
    dir.components().all(|d| p.next().is_some_and(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(&d.as_os_str().to_string_lossy())))
}

/// Run `f` with the folder memo of the current roots (made anew when the roots changed).
fn with_index<T>(f: impl FnOnce(&mut DiskIndex, &Roots) -> T) -> T {
    // The revision before the roots: roots that change in between leave a memo the next
    // call's newer revision replaces.
    let stamp = roots_generation();
    let r = roots();
    let mut g = INDEX.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !matches!(&*g, Some(ix) if ix.stamp == stamp) {
        *g = Some(DiskIndex { stamp, ..DiskIndex::default() });
    }
    let ix = g.get_or_insert_with(DiskIndex::default);
    f(ix, r.as_ref())
}

impl DiskIndex {
    fn listing(&mut self, dir: &Path) -> Dir {
        if let Some(d) = self.dirs.get(dir) {
            return d.clone();
        }
        let d = Listing::read(dir);
        self.dirs.insert(dir.to_path_buf(), d.clone());
        d
    }

    /// One step of `find_dir` (`dir`) or `find_file`'s last: the entry of `p` named `part`.
    fn child(&mut self, p: &Path, part: &str, dir: bool) -> Option<PathBuf> {
        let fits = |d: &Path| if dir { d.is_dir() } else { d.is_file() };
        match self.listing(p) {
            Dir::Listed(l) => match l.pick(part, dir) {
                Some(os) => Some(p.join(os)),
                None => {
                    let d = p.join(part);
                    (may_alias(part) && fits(&d)).then_some(d)
                }
            },
            Dir::Missing => None,
            Dir::Unreadable => {
                let d = p.join(part);
                fits(&d).then_some(d)
            }
        }
    }

    /// [`find_dir`] from the listings.
    fn find_dir(&mut self, base: &Path, rel: &str) -> Option<PathBuf> {
        on_disk(base, rel)?;
        let mut p = base.to_path_buf();
        for part in rel.split(['\\', '/']).filter(|c| !c.is_empty()) {
            p = self.child(&p, part, true)?;
        }
        Some(p)
    }

    /// Whether [`find_file`] finds the file, from the listings.
    fn find_file(&mut self, base: &Path, rel: &str) -> bool {
        if on_disk(base, rel).is_none() {
            return false;
        }
        let (dir, name) = rel.rsplit_once(['\\', '/']).unwrap_or(("", rel));
        let Some(d) = self.find_dir(base, dir) else { return false };
        self.child(&d, name, false).is_some()
    }

    fn found(&mut self, base: &Path, p: &str, folder: bool) -> bool {
        if folder { self.find_dir(base, p).is_some() } else { self.find_file(base, p) }
    }

    /// [`host_listing`], kept.
    fn host_list(&mut self, r: &Roots, rel: &str) -> Arc<Vec<String>> {
        let key = norm(rel);
        if let Some(v) = self.host.get(&key) {
            return Arc::clone(v);
        }
        let v = Arc::new(host_listing(r, rel));
        self.host.insert(key, Arc::clone(&v));
        v
    }

    /// Whether [`host_listing`] lists anything, kept (without keeping the listing: a
    /// folder such as `meshes` holds most of the host's files).
    fn host_has(&mut self, r: &Roots, rel: &str) -> bool {
        let key = norm(rel);
        if let Some(&b) = self.host_any.get(&key) {
            return b;
        }
        let b = !host_listing(r, rel).is_empty();
        self.host_any.insert(key, b);
        b
    }

    /// FileExists's loose answer: [`fileexists_loose`]'s, the disk walks from the listings.
    fn fileexists(&mut self, files: &ModFiles, r: &Roots, p: &str, folder: bool, host: u8) -> bool {
        let known = if folder { r.hosted() && self.host_has(r, p) } else { fileexists_known(files, r, p, false, host) };
        known || self.fileexists_on_disk(r, p, folder)
    }

    /// `fileexists_on_disk` from the listings: NVForever's `GameRoot\Data`, then the read
    /// roots (every one for a file at Data's top level, [`DiskIndex::top_file`]).
    fn fileexists_on_disk(&mut self, r: &Roots, p: &str, folder: bool) -> bool {
        if let Some(w) = &r.write {
            if let Some(data) = self.find_dir(&w.join(GAME_ROOT), "Data") {
                if self.found(&data, p, folder) {
                    return true;
                }
            }
        }
        if !folder && !p.contains(['\\', '/']) {
            return self.top_file(r, p);
        }
        r.disk_roots().into_iter().any(|root| self.found(root, p, folder))
    }

    /// Whether a file at Data's top level is in any read root: one set of the names in all
    /// of them, listed once, instead of a walk of each mod folder on every call; the roots
    /// at the write root are asked each time (their listing is dropped on a write).
    fn top_file(&mut self, r: &Roots, name: &str) -> bool {
        if on_disk(Path::new(""), name).is_none() {
            return false;
        }
        if may_alias(name) {
            return r.read.iter().any(|root| self.find_file(root, name));
        }
        if self.top.is_none() {
            let mut files = std::collections::HashSet::new();
            let mut live = Vec::new();
            for root in &r.read {
                if r.write.as_ref().is_some_and(|w| path_under(root, w) || path_under(w, root)) {
                    live.push(root.clone());
                    continue;
                }
                match Listing::read(root) {
                    Dir::Listed(l) => files.extend(l.entries.iter().filter(|e| e.file).map(|e| e.name.to_ascii_lowercase())),
                    Dir::Missing => {}
                    Dir::Unreadable => live.push(root.clone()),
                }
            }
            self.top = Some(TopFiles { files, live });
        }
        let Some(top) = &self.top else { return false };
        if top.files.contains(&name.to_ascii_lowercase()) {
            return true;
        }
        let live = top.live.clone();
        live.iter().any(|root| self.find_file(root, name))
    }

    /// GetFilesInFolder (`folders` false) and GetFoldersInFolder: the host's names first,
    /// then each disk root's, a name once without regard to case, those matching `filter`
    /// (lower case), sorted without regard to case.
    fn names_in_folder(&mut self, r: &Roots, p: &str, filter: &str, folders: bool) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        // The folders the host's index holds: names directly in `p` (files) or the first
        // part of deeper paths (folders), before the disk roots add theirs.
        if r.hosted() {
            let host = self.host_list(r, p);
            for rel in host.iter() {
                let n = match rel.split_once('\\') {
                    Some((first, _)) if folders => first.to_string(),
                    None if !folders => rel.clone(),
                    _ => continue,
                };
                if glob(filter, &n) && seen.insert(n.to_ascii_lowercase()) {
                    names.push(n);
                }
            }
        }
        for root in r.disk_roots() {
            let Some(dir) = self.find_dir(root, p) else { continue };
            let Dir::Listed(l) = self.listing(&dir) else { continue };
            for e in &l.entries {
                let lower = e.name.to_ascii_lowercase();
                if e.dir == folders && glob(filter, &lower) && seen.insert(lower) {
                    names.push(e.name.clone());
                }
            }
        }
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names
    }
}

#[cfg(test)]
mod fileexists_tests {
    use super::{fileexists_known, fileexists_loose, find_dir, find_file, host_listing, norm, path_under, DiskIndex, ModFiles, Roots, GAME_ROOT};

    #[test]
    fn a_write_drops_the_write_roots_folders_in_any_case() {
        // `forget_write_root` drops the memo's folders `path_under` the write root.
        let w = Path::new("base").join("Layer");
        assert!(path_under(&Path::new("base").join("layer").join("Config"), &w));
        assert!(path_under(&w, &w));
        assert!(!path_under(&Path::new("base").join("Layered"), &w));
        assert!(!path_under(Path::new("base"), &w));
    }
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    /// FileExists's loose answer as it was before the cheap sources were asked first
    /// (every source evaluated, the disk walks eagerly): the oracle the new order must match.
    fn eager(files: &ModFiles, r: &Roots, p: &str, folder: bool) -> bool {
        let hosted = if folder { r.hosted() && !host_listing(r, p).is_empty() } else { r.lookup.as_ref().is_some_and(|f| f(p) == 1) };
        let written_root_data = !folder && files.written.contains_key(&format!("<root>\\data\\{}", norm(p)));
        let in_game_root_data = r.write.as_ref().and_then(|w| find_dir(&w.join(GAME_ROOT), "Data")).is_some_and(|d| if folder { find_dir(&d, p).is_some() } else { find_file(&d, p).is_some() });
        hosted
            || (!folder && files.written.contains_key(&norm(p)))
            || written_root_data
            || in_game_root_data
            || (if folder { r.disk_roots() } else { r.disk_roots_for(p) }).into_iter().any(|root| if folder { find_dir(root, p).is_some() } else { find_file(root, p).is_some() })
    }

    /// A file at a `\`-separated path under `base` (each part a real folder on any system).
    fn touch(base: &Path, rel: &str) {
        let p = rel.split('\\').fold(base.to_path_buf(), |p, part| p.join(part));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }

    #[test]
    fn fileexists_answers_as_before_for_each_kind_of_source() {
        let base = std::env::temp_dir().join(format!("nvf-fileexists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // A made-up layout: NVForever's layer (also the write root), one hosted mod folder,
        // the game's Data.
        let (layer, mod_a, data) = (base.join("layer"), base.join("modA"), base.join("Data"));
        touch(&layer, "Config\\Layer.ini");
        touch(&layer, &format!("{GAME_ROOT}\\Data\\NVSE\\RootData.txt"));
        touch(&mod_a, "Meshes\\Hosted\\a.nif");
        touch(&mod_a, "TopLevel.esp");
        touch(&data, "Textures\\Disk\\B.dds");
        std::fs::create_dir_all(data.join("NVSE").join("Plugins")).unwrap();
        let r = Roots {
            read: vec![layer.clone(), mod_a, data],
            write: Some(layer),
            hosted_from: Some(1),
            lookup: Some(Arc::new(|p: &str| match p.to_ascii_lowercase().as_str() {
                "meshes\\hosted\\a.nif" => 1,
                "meshes\\in_archive.nif" => 2,
                _ => 0,
            })),
            list: Some(Arc::new(|pre: &str| if pre == "meshes\\hosted" { vec!["meshes\\hosted\\a.nif".to_string()] } else { Vec::new() })),
            ..Roots::default()
        };
        let mut files = ModFiles::default();
        files.written.insert("config\\written.ini".into(), String::new());
        files.written.insert("<root>\\data\\config\\rootwritten.ini".into(), String::new());

        let host = |p: &str| r.lookup.as_ref().map_or(0, |f| f(p));
        let cases = [
            ("meshes\\hosted\\a.nif", false, true),  // the host's index
            ("Config\\Written.ini", false, true),     // written this session
            ("Config\\RootWritten.ini", false, true), // written under the game's folder
            ("NVSE\\rootdata.txt", false, true),      // NVForever's GameRoot\Data copy
            ("config\\layer.ini", false, true),       // the layer on disk, any case
            ("textures\\disk\\b.dds", false, true),   // the game's Data on disk, any case
            ("toplevel.esp", false, true),            // a top-level file: every read root
            ("meshes\\in_archive.nif", false, false), // in an archive only: not loose
            ("meshes\\missing.nif", false, false),    // nowhere
            ("NVSE", false, false),                   // a folder asked as a file
            ("nvse\\plugins", true, true),            // a folder on disk
            ("meshes\\hosted", true, true),           // a folder the host lists
            ("nvse\\missing", true, false),           // no such folder
            ("..\\Data", true, false),                // never outside a root
        ];
        // The folder memo FileExists asks (`DiskIndex`), fresh for each case and kept over
        // all of them, asked twice: the same answers as the walks.
        let mut kept = DiskIndex::default();
        for _ in 0..2 {
            for (p, folder, want) in cases {
                let h = if folder { 0 } else { host(p) };
                assert_eq!(fileexists_loose(&files, &r, p, folder, h), want, "{p} folder={folder}");
                assert_eq!(eager(&files, &r, p, folder), want, "oracle: {p} folder={folder}");
                assert_eq!(DiskIndex::default().fileexists(&files, &r, p, folder, h), want, "fresh memo: {p} folder={folder}");
                assert_eq!(kept.fileexists(&files, &r, p, folder, h), want, "kept memo: {p} folder={folder}");
            }
        }
        // The archive answer is kept for the caller (FileExists gives 2).
        assert_eq!(host("meshes\\in_archive.nif"), 2);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_hosted_or_written_hit_is_answered_before_any_disk_walk() {
        // Read and write roots that do not exist: the answers come from the host's index
        // and the session's writes alone (`fileexists_known`), which `fileexists_loose`
        // asks first and, with `||`, without walking on.
        let nowhere = PathBuf::from("nvf-no-such-root-for-fileexists");
        let r = Roots {
            read: vec![nowhere.join("layer"), nowhere.join("modA"), nowhere.join("Data")],
            write: Some(nowhere.join("layer")),
            hosted_from: Some(1),
            lookup: Some(Arc::new(|_: &str| 0)),
            list: Some(Arc::new(|pre: &str| if pre == "sound\\hosted" { vec!["sound\\hosted\\x.wav".to_string()] } else { Vec::new() })),
            ..Roots::default()
        };
        let mut files = ModFiles::default();
        files.written.insert("config\\w.ini".into(), String::new());
        assert!(fileexists_known(&files, &r, "meshes\\a.nif", false, 1));
        assert!(fileexists_known(&files, &r, "Config\\W.ini", false, 0));
        assert!(fileexists_known(&files, &r, "sound\\hosted", true, 0));
        assert!(!fileexists_known(&files, &r, "meshes\\b.nif", false, 0));
        assert!(!fileexists_known(&files, &r, "meshes\\b.nif", false, 2));
        assert!(!fileexists_loose(&files, &r, "meshes\\b.nif", false, 0));
    }
}

#[cfg(test)]
mod hosted_roots_tests {
    use super::{host_listing, Roots};
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn a_host_listing_gives_the_same_names_with_or_without_a_trailing_separator() {
        // [design] A folder written with a trailing separator lists the same, whole names.
        let r = Roots {
            list: Some(Arc::new(|pre: &str| {
                assert_eq!(pre, "meshes");
                vec!["meshes\\a.kf".to_string(), "meshes\\sub\\x.nif".to_string()]
            })),
            ..Roots::default()
        };
        let plain = vec!["a.kf".to_string(), "sub\\x.nif".to_string()];
        assert_eq!(host_listing(&r, "meshes"), plain);
        assert_eq!(host_listing(&r, "meshes\\"), plain);
        assert_eq!(host_listing(&r, "meshes/"), plain);
    }

    #[test]
    fn with_a_host_index_only_the_layer_and_data_are_walked_on_disk() {
        let read: Vec<PathBuf> = ["layer", "modA", "modB", "Data"].iter().map(PathBuf::from).collect();
        let mut r = Roots { read: read.clone(), hosted_from: Some(1), ..Roots::default() };
        // No host index: every root is still walked.
        assert_eq!(r.disk_roots().len(), 4);
        r.lookup = Some(Arc::new(|_: &str| 0));
        let disk: Vec<&PathBuf> = r.disk_roots();
        assert_eq!(disk, vec![&read[0], &read[3]]);
        assert!(r.hosted());
        // Without NVForever's layer (no mods folder): Data alone.
        // A Data top-level file (no folder) is not in the host's index: every root.
        assert_eq!(r.disk_roots_for("Patch.esp").len(), 4);
        assert_eq!(r.disk_roots_for("meshes\\a.nif"), vec![&read[0], &read[3]]);
        r.hosted_from = Some(0);
        assert_eq!(r.disk_roots(), vec![&read[3]]);
        r.hosted_from = None;
        assert!(!r.hosted());
    }
}

#[cfg(test)]
mod path_tests {
    use super::{on_disk, on_disk_any_case, walk_files};

    /// A folder link at `link` to `target`: a symlink on unix, an NTFS junction on Windows
    /// (no privilege needed, unlike a Windows symlink). Whether it was made.
    fn link_dir(target: &std::path::Path, link: &std::path::Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(windows)]
        return std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().is_ok_and(|o| o.status.success());
        #[cfg(not(any(unix, windows)))]
        return false;
    }

    fn listing(dir: &std::path::Path) -> Vec<String> {
        let (mut seen, mut out) = (std::collections::HashSet::new(), Vec::new());
        let mut open: Vec<std::path::PathBuf> = dir.canonicalize().into_iter().collect();
        walk_files(dir, "", true, &mut open, &mut seen, &mut out);
        out.sort();
        out
    }

    #[test]
    fn a_deep_listing_does_not_walk_round_a_folder_link() {
        let base = std::env::temp_dir().join(format!("nvf-link-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a/sub")).unwrap();
        std::fs::create_dir_all(base.join("b")).unwrap();
        std::fs::create_dir_all(base.join("elsewhere")).unwrap();
        std::fs::write(base.join("a/one.txt"), "1").unwrap();
        std::fs::write(base.join("a/sub/two.txt"), "2").unwrap();
        std::fs::write(base.join("b/three.txt"), "3").unwrap();
        std::fs::write(base.join("elsewhere/four.txt"), "4").unwrap();
        // a\sub\up -> a (its own grandparent), a\to_b -> b and b\to_a -> a (a ring of
        // two), a\out -> elsewhere (a link that leads nowhere back).
        // (Paths joined part by part: mklink takes no `/`.)
        let (a, b) = (base.join("a"), base.join("b"));
        let made = link_dir(&a, &a.join("sub").join("up")) && link_dir(&b, &a.join("to_b")) && link_dir(&a, &b.join("to_a")) && link_dir(&base.join("elsewhere"), &a.join("out"));
        if made {
            // Each link back into a folder the walk is inside is left out; the others
            // are followed once.
            assert_eq!(listing(&base.join("a")), ["one.txt", "out\\four.txt", "sub\\two.txt", "to_b\\three.txt"]);
        } else {
            eprintln!("folder links could not be made here; only the plain listing is checked");
            assert_eq!(listing(&base.join("a")), ["one.txt", "sub\\two.txt"]);
        }
        // Remove the links first: removing the tree must not go through them.
        for l in ["a/sub/up", "a/to_b", "b/to_a", "a/out"] {
            let _ = std::fs::remove_dir(base.join(l));
        }
        std::fs::remove_dir_all(&base).ok();
    }
    use std::path::Path;

    #[test]
    fn a_data_path_matches_folders_in_any_case() {
        let base = std::env::temp_dir().join(format!("nvf-any-case-{}", std::process::id()));
        std::fs::create_dir_all(base.join("NVSE").join("Plugins").join("Scripts")).unwrap();
        std::fs::write(base.join("NVSE").join("Plugins").join("Scripts").join("gr_A.txt"), "").unwrap();
        let found = on_disk_any_case(&base, "nvse\\plugins\\scripts\\GR_a.txt").expect("found in any case");
        assert!(found.is_file());
        assert_eq!(on_disk_any_case(&base, "nvse\\plugins\\missing.txt"), None);
        assert_eq!(on_disk_any_case(&base, "..\\x"), None, "the plain-name rule of on_disk still holds");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ini_relative_paths_are_bounded_by_data() {
        use super::ini_data_path;
        assert_eq!(ini_data_path("../NVSE/Plugins/Owned.ini").as_deref(), Some("NVSE\\Plugins\\Owned.ini"));
        assert_eq!(ini_data_path("Group/../Owned.ini").as_deref(), Some("Config\\Owned.ini"));
        assert_eq!(ini_data_path("./Owned.ini"), ini_data_path("Owned.ini"));
        for bad in ["../../escape.ini", "../", "C:/x.ini", "C:x.ini", "/x.ini", "\\x.ini", "\\\\server\\x.ini", "x:stream", "x\0.ini", ""] {
            assert_eq!(ini_data_path(bad), None, "{bad:?}");
        }
        assert!(on_disk(Path::new("layer"), "Config\\..\\NVSE\\Plugins\\Owned.ini").is_none(), "ordinary file APIs remain strict");
    }

    #[test]
    fn invalid_ini_names_are_rejected_by_disk_access_after_resolution() {
        use super::ini_access_path;
        let base = Path::new("owned-layer");
        assert_eq!(on_disk(base, &ini_access_path("Group/../Owned.ini")), Some(base.join("Config").join("Owned.ini")));
        for bad in ["/Owned.ini", "\\Owned.ini", "\\\\server\\Owned.ini", "C:/Owned.ini", "Owned.ini:stream", "../../Owned.ini", "Owned\0.ini"] {
            assert_eq!(on_disk(base, &ini_access_path(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn only_plain_names_stay_under_the_base() {
        let base = Path::new("layer");
        assert_eq!(on_disk(base, "Config\\x.ini"), Some(base.join("Config").join("x.ini")));
        assert_eq!(on_disk(base, "Config//x.ini"), Some(base.join("Config").join("x.ini")));
        for bad in ["..\\..\\x", "../x", "Config\\..\\..\\x", "C:\\x", "C:x", "\\x", "/x", ".\\x", "x:stream", "\\\\server\\share\\x"] {
            assert_eq!(on_disk(base, bad), None, "{bad}");
        }
    }
}

#[cfg(test)]
mod on_disk_tests {
    use super::on_disk;
    use std::path::Path;

    #[test]
    fn refuses_device_names_and_trailing_dots_and_spaces() {
        let base = Path::new("base");
        for bad in ["NUL", "con", "Sound\\aux.txt", "COM1", "lpt9.log", "x\\NUL .txt", "name.", "name ", "dir.\\x.txt", "..", "C:\\x", "\\x"] {
            assert_eq!(on_disk(base, bad), None, "{bad}");
        }
        for good in ["Sound\\x.wav", "COM10.txt", "console.txt", "NULL", "LPT0", "a.b.c", "Config/My Mod.ini"] {
            assert!(on_disk(base, good).is_some(), "{good}");
        }
    }
}
