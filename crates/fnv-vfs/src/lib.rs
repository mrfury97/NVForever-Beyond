//! Virtual file system over the game's `Data` folder: BSA archives in precedence order
//! plus loose files, with case-insensitive, slash-agnostic paths (docs/design/layer2.md
//! §2.5). Read-only: nothing here writes to the game install.
//!
//! Precedence, lowest first (docs/spec-notes/bsa.md, "Precedence"): the INI
//! `SArchiveList` archives in list order, then `Update.bsa`, then each active plugin's
//! archives (`<plugin stem> - *.bsa`, `<plugin stem>.bsa`) in load order, then loose files.
//! A later source replaces an earlier one's file with the same path. Checked against
//! in-game screenshots [observed]: `Update.bsa` overrides `Fallout - Meshes.bsa`, and a DLC
//! archive overrides the base archives. Still [hypothesis]: `Update.bsa` below the DLC
//! archives, DLC against DLC by load order, and loose files above every archive.

#[cfg(feature = "contained-fs")]
pub mod anchored;
pub mod data_setup;

use fnv_bsa::{Archive, ArchiveFile, BsaError, FileRecord, FolderRecord, Header, StoredBlock};
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

/// What every [`Vfs`] of the process has read so far (issue #2407): files, stored bytes,
/// time spent in the reads themselves and time spent waiting for another reader's
/// turn on the same archive. Streaming prefix reads include the interleaved inflate time.
/// A loading screen takes the difference over its time: many seconds of reading for few
/// bytes is a slow or cold disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadStats {
    pub files: u64,
    pub bytes: u64,
    pub read_ns: u64,
    pub queued_ns: u64,
}

impl ReadStats {
    /// What was read after `before`.
    pub fn since(&self, before: &ReadStats) -> ReadStats {
        ReadStats {
            files: self.files.saturating_sub(before.files),
            bytes: self.bytes.saturating_sub(before.bytes),
            read_ns: self.read_ns.saturating_sub(before.read_ns),
            queued_ns: self.queued_ns.saturating_sub(before.queued_ns),
        }
    }
}

static FILES: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static READ_NS: AtomicU64 = AtomicU64::new(0);
static QUEUED_NS: AtomicU64 = AtomicU64::new(0);

/// The process's [`ReadStats`] so far.
pub fn read_stats() -> ReadStats {
    ReadStats { files: FILES.load(Ordering::Relaxed), bytes: BYTES.load(Ordering::Relaxed), read_ns: READ_NS.load(Ordering::Relaxed), queued_ns: QUEUED_NS.load(Ordering::Relaxed) }
}

static READING: AtomicU32 = AtomicU32::new(0);

/// Files being read from disk now, by any thread (the stall watch, #9254).
pub fn reads_under_way() -> u32 {
    READING.load(Ordering::Relaxed)
}

/// One of [`reads_under_way`] until it is dropped.
struct Reading;

impl Reading {
    fn start() -> Reading {
        READING.fetch_add(1, Ordering::Relaxed);
        Reading
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READING.fetch_sub(1, Ordering::Relaxed);
    }
}

fn count_read(bytes: usize, queued: std::time::Duration, read: std::time::Duration) {
    FILES.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    QUEUED_NS.fetch_add(queued.as_nanos() as u64, Ordering::Relaxed);
    READ_NS.fetch_add(read.as_nanos() as u64, Ordering::Relaxed);
}

/// `SArchiveList` of the shipped `Fallout_default.ini` and of the owner's `Fallout.ini`
/// [observed: both identical on FNV 1.4.0.525].
pub const DEFAULT_ARCHIVE_LIST: [&str; 6] = [
    "Fallout - Textures.bsa",
    "Fallout - Textures2.bsa",
    "Fallout - Meshes.bsa",
    "Fallout - Voices1.bsa",
    "Fallout - Sound.bsa",
    "Fallout - Misc.bsa",
];

/// The base game and DLC masters in their usual load order.
pub const DEFAULT_PLUGINS: [&str; 10] = [
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

#[derive(Debug, thiserror::Error)]
pub enum VfsError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Bsa(String, fnv_bsa::BsaError),
}

/// Environment variable that replaces the archive order of [`Vfs::open_default`]
/// (diagnostics only; see there).
pub const ARCHIVE_ORDER_ENV: &str = "NVF_ARCHIVE_ORDER";

static ARCHIVE_LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Set the run's base archive list (an `SArchiveList` from NVForever's own INI, or
/// `fnvtool vfs order --archive-list`) in place of [`DEFAULT_ARCHIVE_LIST`], before any
/// archive is mounted (issue #1142: a mod setup that adds base archives). Once per run: a
/// second call is refused (`Err` with the list kept). An empty list is refused too.
pub fn set_archive_list(list: Vec<String>) -> Result<(), Vec<String>> {
    if list.is_empty() {
        return Err(list);
    }
    ARCHIVE_LIST.set(list)
}

/// The run's base archive list, lowest precedence first: the one set with
/// [`set_archive_list`], else [`DEFAULT_ARCHIVE_LIST`]. `Update.bsa` and the plugins'
/// own archives come after it ([`Vfs::archive_order`]).
pub fn archive_list() -> Vec<String> {
    match ARCHIVE_LIST.get() {
        Some(l) => l.clone(),
        None => DEFAULT_ARCHIVE_LIST.iter().map(|s| s.to_string()).collect(),
    }
}

/// Whether the run's base archive list was set ([`set_archive_list`]).
pub fn archive_list_overridden() -> bool {
    ARCHIVE_LIST.get().is_some()
}

/// Whether the archive `name` (a file name, or a path whose last part is one) is one the game
/// itself ships: an archive of [`DEFAULT_ARCHIVE_LIST`], `Update.bsa`, or one a master of
/// [`DEFAULT_PLUGINS`] owns by the plugin-archive naming rule (`DeadMoney - Main.bsa`). Any other
/// archive is a mod's. The base list set by [`set_archive_list`] is not consulted: a mod setup
/// can add its own archives there (#1142). An archive a mod names after a base master
/// (`FalloutNV - MyHud.bsa`) counts as the game's [design, #7903: the masters' own stems are
/// all that is known without the run's load order].
pub fn is_game_archive(name: &str) -> bool {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if file.eq_ignore_ascii_case("Update.bsa") || DEFAULT_ARCHIVE_LIST.iter().any(|a| a.eq_ignore_ascii_case(file)) {
        return true;
    }
    plugin_stems(&DEFAULT_PLUGINS).iter().any(|stem| plugin_archive_piece(stem, file).is_some())
}

/// Archive names of a comma-separated list (`SArchiveList` style), trimmed, empty items
/// dropped.
pub fn parse_archive_list(list: &str) -> Vec<String> {
    list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// Normalised form of a game path: lower case, backslashes, no leading separator, and a
/// run of separators taken as one. [observed: the Classic Fallout Weapons mod's
/// `Colt6520.nif` names `textures\\weapons\1handpistol\colt6520_anim.dds`, the file lies at
/// `textures\weapons\1handpistol\`, and the owner sees the gun textured in the original
/// game; hypothesis: the game reads the path through Windows' file calls, which take a
/// doubled separator as one (#1705)]
pub fn normalize(path: &str) -> String {
    let mut s = String::with_capacity(path.len());
    push_normalized(&mut s, path);
    s
}

/// Append `path` to `out` in [`normalize`]'s form, going on from what `out` already holds:
/// a separator at the start of `out` or right after another is dropped, as there. So
/// pushing the parts of a path one after another, separators included, gives the same
/// text as normalising the whole path at once; the indexers build each key this way from
/// a folder's prefix.
fn push_normalized(out: &mut String, path: &str) {
    for c in path.chars() {
        let c = if c == '/' { '\\' } else { c.to_ascii_lowercase() };
        if c == '\\' && (out.is_empty() || out.ends_with('\\')) {
            continue;
        }
        out.push(c);
    }
}

/// [`normalize`], borrowing `path` when it is already in normal form.
///
/// [design] An index lookup takes this, so a path written in normal form (the usual
/// case: the game's own data files and a plugin's records spell them so) is looked up
/// without building a `String`. Only ASCII letters are folded, as in [`normalize`];
/// a non-ASCII character is never a reason to own the path.
fn normalize_cow(path: &str) -> std::borrow::Cow<'_, str> {
    // `after_sep` starts set: the output is empty, and a leading separator is dropped.
    let mut after_sep = true;
    for c in path.chars() {
        if c.is_ascii_uppercase() || c == '/' || (c == '\\' && after_sep) {
            return std::borrow::Cow::Owned(normalize(path));
        }
        after_sep = c == '\\';
    }
    std::borrow::Cow::Borrowed(path)
}

/// Map a texture path as written in a NIF to a VFS path: NIFs mostly store
/// `textures\...`, but some carry a leading `data\` or an absolute path that contains
/// `\textures\` [hypothesis: the engine strips everything before `textures\`].
pub fn texture_path(raw: &str) -> String {
    let p = normalize(raw);
    if p.starts_with("textures\\") {
        return p;
    }
    if let Some(i) = p.find("\\textures\\") {
        return p[i + 1..].to_string();
    }
    format!("textures\\{p}")
}

/// The path of the normal map that lies beside a texture by name: the same path with
/// `_n` before the extension (`…\ghoul\upperbodymale.dds` → `…\ghoul\upperbodymale_n.dds`);
/// the rest of the path is kept as written. `None` for a path without a file name and
/// extension. Whether that file exists is the caller's question ([`Vfs::exists`]).
/// [observed: every skin shape of the actor models names in texture slot 1 the file
/// named this way after its slot 0; hypothesis: the game finds the normal map of a skin
/// texture it puts in by this name, docs/spec-notes/actors.md §3.1]
pub fn normal_map_beside(texture: &str) -> Option<String> {
    let file_start = texture.rfind(['\\', '/']).map_or(0, |i| i + 1);
    let dot = file_start + texture[file_start..].rfind('.')?;
    if dot == file_start || dot + 1 == texture.len() {
        return None;
    }
    Some(format!("{}_n{}", &texture[..dot], &texture[dot..]))
}

/// What kind of source a file is read from ([`Vfs::source_kind`], [`Vfs::read_range`]): a
/// loose file, an archive entry stored as it is, or one stored compressed (a zlib stream,
/// which a part of the file cannot be read from without inflating the whole:
/// docs/spec-notes/bsa.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Loose,
    Stored,
    Compressed,
}

#[derive(Debug, Clone, Copy)]
enum Location {
    Archive { archive: usize, folder: usize, file: usize },
    Loose,
}

struct MountedArchive {
    name: String,
    path: PathBuf,
    file: ArchiveFile,
    header: Header,
    file_len: u64,
    // Both readers use the immutable directory from mount time without taking the cursor lock.
    folders: Vec<FolderRecord>,
    // [design] Only where the platform has no positional reads: there readers take turns on
    // the one cursor. Elsewhere `file`, `header` and `file_len` are all a read needs, and no
    // `Archive` keeps the mounted handle, so nothing seeks it (see `ArchiveFile::read_stored_at`).
    #[cfg(not(any(windows, unix)))]
    reader: Mutex<Archive>,
}

impl MountedArchive {
    /// The stored block of `record`, counted in [`read_stats`]. With positional reads every
    /// reader reads at its own offset with no lock, so readers of one archive (the pool's
    /// workers on the big texture and mesh archives) do not queue and the time queued is zero.
    /// Elsewhere the lock covers only the seek and read of the stored bytes; inflating happens
    /// after it is let go, so readers do not queue behind each other's decompression (#997).
    fn read_stored(&self, record: &FileRecord) -> Result<StoredBlock, BsaError> {
        let _reading = Reading::start();
        let asked = std::time::Instant::now();
        #[cfg(any(windows, unix))]
        let (got, stored) = (asked, self.file.read_stored_at(&self.header, self.file_len, record));
        #[cfg(not(any(windows, unix)))]
        let (got, stored) = {
            let mut reader = self.reader.lock().unwrap_or_else(|p| p.into_inner());
            let got = std::time::Instant::now();
            (got, reader.read_stored(record))
        };
        count_read(record.stored_size() as usize, got - asked, got.elapsed());
        stored
    }

    /// Up to `limit` decoded bytes of `record`, read as [`Self::read_stored`] reads; counted
    /// in [`read_stats`] by the bytes read from the archive when it succeeds.
    fn read_prefix(&self, record: &FileRecord, limit: usize) -> Result<Vec<u8>, BsaError> {
        let _reading = Reading::start();
        let asked = std::time::Instant::now();
        #[cfg(any(windows, unix))]
        let (got, read) = (asked, self.file.read_prefix_at(&self.header, self.file_len, record, limit));
        #[cfg(not(any(windows, unix)))]
        let (got, read) = {
            let mut reader = self.reader.lock().unwrap_or_else(|p| p.into_inner());
            let got = std::time::Instant::now();
            (got, reader.read_prefix(record, limit))
        };
        let (prefix, bytes) = read?;
        count_read(bytes as usize, got - asked, got.elapsed());
        Ok(prefix)
    }

    /// The decoded bytes `[offset, offset + len)` of `record` ([`Archive::read_range`]), read
    /// as [`Self::read_stored`] reads; counted in [`read_stats`] by the bytes read from the
    /// archive when it succeeds.
    fn read_range(&self, record: &FileRecord, offset: u64, len: usize) -> Result<fnv_bsa::RangeRead, BsaError> {
        let _reading = Reading::start();
        let asked = std::time::Instant::now();
        #[cfg(any(windows, unix))]
        let (got, read) = (asked, self.file.read_range_at(&self.header, self.file_len, record, offset, len));
        #[cfg(not(any(windows, unix)))]
        let (got, read) = {
            let mut reader = self.reader.lock().unwrap_or_else(|p| p.into_inner());
            let got = std::time::Instant::now();
            (got, reader.read_range(record, offset, len))
        };
        let read = read?;
        count_read(read.read as usize, got - asked, got.elapsed());
        Ok(read)
    }

    fn reopen(&self) -> Result<Archive, BsaError> {
        let mut reader = self.file.reopen(&self.path)?;
        if reader.header != self.header || reader.file_len() != self.file_len {
            return Err(std::io::Error::other("archive header or length changed after mounting").into());
        }
        // Release the reopened directory. Payload selection uses the mounted records.
        reader.folders = Vec::new();
        Ok(reader)
    }
}

pub struct Vfs {
    data_dir: PathBuf,
    archives: Vec<MountedArchive>,
    index: HashMap<String, Location>,
    /// Lower-cased loose path → winning physical path (preserving filesystem casing).
    loose: HashMap<String, PathBuf>,
    /// [`Vfs::loose`]'s keys sorted, made at the first folder listing and dropped when a
    /// root is indexed: a listing is then a range of it, not a pass over every key
    /// [observed: Nuclear Sunset's GetFilesInFolder ~200 ms a call, 2026-11-25].
    loose_sorted: Mutex<Option<Vec<String>>>,
    /// The folders loose files were indexed from, lowest precedence first: `Data`, then
    /// the mods folders (#1526).
    loose_roots: Vec<PathBuf>,
    /// The highest archive copy of each loose path that also sits in an archive, which
    /// the loose file hides from [`Vfs::read`] ([`Vfs::read_archived`], #975).
    under_loose: HashMap<String, Location>,
    /// The archived files whose stored names cannot give their path, by the folder and
    /// file hashes of their path ([`fnv_bsa::Archive::hash_only`]): an archive written
    /// without its name tables, or with names that disagree with their hashes. A path
    /// [`Vfs::index`] does not have is looked for here; one it has from a lower source is
    /// replaced by a higher archive's copy here (#6139). Empty with the shipped archives.
    by_hash: HashMap<(u64, u64), Location>,
    /// Archives and folders that could not be read, with why: skipped, not fatal (a
    /// broken mod must not stop the game). Kept so a caller whose log is not up yet can
    /// report them later.
    skipped: Vec<(String, String)>,
    /// What each of `skipped` was, in the same order ([`Vfs::skipped_lines`], #9486).
    skipped_from: Vec<SkippedFrom>,
    /// Archives that cannot be opened or whose tables are damaged ([`fnv_bsa::check`]),
    /// with why. The game will not start with one (engine `main.rs`); tools go on with
    /// what reads.
    broken: Vec<(String, String)>,
}

impl Vfs {
    /// Archive file names in precedence order for `plugins` (lowest first).
    pub fn archive_order(data_dir: &Path, archive_list: &[&str], plugins: &[&str]) -> Vec<String> {
        Vfs::archive_order_in(data_dir, None, archive_list, plugins)
    }

    /// [`Vfs::archive_order`], with the plugins' archives also looked for in NVForever's
    /// mods folder `mods`, beside the plugins it holds (docs/design/editor.md §2.2 item 9).
    /// One found there is named by its full path ([`Vfs::open`] joins a relative name to
    /// `data_dir`); a name in both folders is the mods folder's, as a plugin is
    /// (`fnv_install::plugins::plugin_path`). The base list and `Update.bsa` come from
    /// `data_dir` only.
    pub fn archive_order_in(data_dir: &Path, mods: Option<&Path>, archive_list: &[&str], plugins: &[&str]) -> Vec<String> {
        let present = top_archives(data_dir);
        let in_mods: Vec<String> = mods.map(top_archives).unwrap_or_default();
        // Each plugin archive's name, and what `Vfs::open` is given for it.
        let mut owned: Vec<(String, String)> = present.iter().filter(|n| !in_mods.iter().any(|m| m.eq_ignore_ascii_case(n))).map(|n| (n.clone(), n.clone())).collect();
        if let Some(m) = mods {
            owned.extend(in_mods.iter().map(|n| (n.clone(), m.join(n).to_string_lossy().into_owned())));
        }
        Vfs::order_from_owned(&owned, &present, archive_list, plugins)
    }

    /// [`Vfs::archive_order_in`] for any number of mod roots layered over `Data`, lowest
    /// precedence first (#1526 phase 2): an archive name is opened from the highest layer
    /// that has it, the overwrite folder first, so a mod's copy of a base archive replaces
    /// the game's, as usvfs' merged `Data` would show it. The order is the base list's,
    /// then `Update.bsa`, then each plugin's archives as [`Vfs::archive_order_in`].
    pub fn archive_files_layered(data_dir: &Path, roots: &[PathBuf], archive_list: &[&str], plugins: &[&str]) -> Vec<(String, PathBuf)> {
        // Top of each root only. `--mo2` uses this. A nested archive is the launcher's
        // own path (`archive_files_nested`), not this one.
        let mut layers: Vec<&Path> = vec![data_dir];
        layers.extend(roots.iter().filter(|r| r.is_dir()).map(PathBuf::as_path));
        let mut found: Vec<(String, PathBuf)> = Vec::new();
        for dir in layers {
            let mut names = top_archives(dir);
            names.sort();
            for n in names {
                let entry = (n.clone(), dir.join(&n));
                match found.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(&n)) {
                    Some(slot) => *slot = entry,
                    None => found.push(entry),
                }
            }
        }
        Self::order_found(&found, archive_list, plugins)
    }

    /// [`Vfs::archive_files_layered`] for the launcher's mod folders. Data is still only
    /// the archives sitting in it. A mod folder is read recursively, so an archive in a
    /// nested folder is not missed. `--mo2` does not call this.
    ///
    /// `top_only` (the launcher's mods folder) is read at its top only, as the layer just
    /// above Data: an archive left there loose, outside any mod folder.
    fn archive_files_nested(data_dir: &Path, top_only: Option<&Path>, roots: &[PathBuf], archive_list: &[&str], plugins: &[&str]) -> Vec<(String, PathBuf)> {
        let mut layers: Vec<(&Path, bool)> = vec![(data_dir, true)];
        layers.extend(top_only.filter(|d| d.is_dir()).map(|d| (d, true)));
        layers.extend(roots.iter().filter(|r| r.is_dir()).map(|r| (r.as_path(), false)));
        let mut found: Vec<(String, PathBuf)> = Vec::new();
        for (dir, top) in layers {
            let files = if top {
                top_archives(dir).into_iter().map(|n| (n.clone(), dir.join(&n))).collect::<Vec<_>>()
            } else {
                archives_recursive(dir)
            };
            for (n, path) in files {
                let entry = (n.clone(), path);
                match found.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(&n)) {
                    Some(slot) => *slot = entry,
                    None => found.push(entry),
                }
            }
        }
        Self::order_found(&found, archive_list, plugins)
    }

    fn order_found(found: &[(String, PathBuf)], archive_list: &[&str], plugins: &[&str]) -> Vec<(String, PathBuf)> {
        let owned: Vec<(String, String)> = found.iter().map(|(n, p)| (n.clone(), p.to_string_lossy().into_owned())).collect();
        let base: Vec<String> = found.iter().map(|(n, _)| n.clone()).collect();
        let names = Vfs::order_from_owned(&owned, &base, archive_list, plugins);
        names
            .into_iter()
            .filter_map(|n| {
                let (o, p) = owned.iter().find(|(o, p)| o.eq_ignore_ascii_case(&n) || p.eq_ignore_ascii_case(&n))?;
                Some((o.clone(), PathBuf::from(p)))
            })
            .collect()
    }

    /// The precedence order of the archive files `owned` (display name, what to open),
    /// lowest precedence first: the base list, `Update.bsa`, then each active plugin's own
    /// archives. Shared by [`Vfs::archive_order_in`] and [`Vfs::archive_files_layered`].
    fn order_from_owned(owned: &[(String, String)], base: &[String], archive_list: &[&str], plugins: &[&str]) -> Vec<String> {
        let find = |name: &str| base.iter().find(|n| n.eq_ignore_ascii_case(name)).cloned();
        let mut order: Vec<String> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut push = |display: String, open_as: String| {
            if !seen.iter().any(|o| o.eq_ignore_ascii_case(&display)) {
                seen.push(display);
                order.push(open_as);
            }
        };
        for a in archive_list {
            if let Some(n) = find(a) {
                push(n.clone(), n);
            }
        }
        if let Some(n) = find("Update.bsa") {
            push(n.clone(), n);
        }
        let stems = plugin_stems(plugins);
        for stem in &stems {
            let mut own: Vec<(u64, &(String, String))> = owned
                .iter()
                .filter(|(n, _)| archive_owner(&stems, n) == Some(stem.as_str()))
                .filter_map(|e| plugin_archive_piece(stem, &e.0).map(|k| (k, e)))
                .collect();
            // Unnumbered archives by name, then the numbered pieces in number order.
            own.sort_by_key(|(k, (n, _))| (*k, n.to_ascii_lowercase()));
            let own = own.into_iter().map(|(_, e)| e);
            for (display, open_as) in own {
                push(display.clone(), open_as.clone());
            }
        }
        order
    }

    /// Open the archives (lowest precedence first) and index loose files under `data_dir`.
    pub fn open(data_dir: &Path, archives: &[String]) -> Result<Vfs, VfsError> {
        let files: Vec<(String, PathBuf)> = archives.iter().map(|n| (n.clone(), data_dir.join(n))).collect();
        Vfs::open_files(data_dir, &files)
    }

    /// [`Vfs::open`] with each archive's file given (a mod's archive does not sit in
    /// `Data`, #1526 phase 2); `archives` keeps the display names.
    pub fn open_files(data_dir: &Path, archives: &[(String, PathBuf)]) -> Result<Vfs, VfsError> {
        Ok(Self::open_with_layers(data_dir, archives, &[]))
    }

    /// The archives, then the loose files of `data_dir` and of `layers` over it, lowest
    /// precedence first, each layer with the folders at its top that are not entered. The
    /// layers are walked together ([`Vfs::index_loose_layers`]).
    fn open_with_layers(data_dir: &Path, archives: &[(String, PathBuf)], layers: &[(&Path, &[String])]) -> Vfs {
        let mut vfs = Self::open_archives(data_dir, archives);
        let enter_all: &[String] = &[];
        let mut all: Vec<(&Path, &[String])> = Vec::with_capacity(layers.len() + 1);
        all.push((data_dir, enter_all));
        all.extend_from_slice(layers);
        vfs.index_loose_layers(&all);
        vfs
    }

    /// Base-game archives for repeatable stock-data runs. No loose files, mod archives
    /// or archive-order overrides are mounted.
    pub fn open_base_archives(data_dir: &Path) -> Vfs {
        let archives = Self::archive_order(data_dir, &DEFAULT_ARCHIVE_LIST, &[])
            .into_iter()
            .map(|name| (name.clone(), data_dir.join(name)))
            .collect::<Vec<_>>();
        Self::open_archives(data_dir, &archives)
    }

    fn open_archives(data_dir: &Path, archives: &[(String, PathBuf)]) -> Vfs {
        let mut vfs = Vfs {
            data_dir: data_dir.to_path_buf(),
            archives: Vec::new(),
            index: HashMap::new(),
            loose: HashMap::new(),
            loose_sorted: Mutex::new(None),
            loose_roots: Vec::new(),
            under_loose: HashMap::new(),
            by_hash: HashMap::new(),
            skipped: Vec::new(),
            skipped_from: Vec::new(),
            broken: Vec::new(),
        };
        for (name, file) in archives {
            // An empty name is no archive: it is never tried (#9486).
            if name.trim().is_empty() {
                continue;
            }
            // A bad or wrong-version archive is skipped; the others still load.
            let mut a = match Archive::open(file) {
                Ok(a) => a,
                Err(e) => {
                    tracing::warn!(archive = %name, path = %file.display(), error = %e, "archive skipped: cannot be read");
                    vfs.skipped.push((name.clone(), e.to_string()));
                    vfs.skipped_from.push(SkippedFrom::Archive(file.display().to_string()));
                    vfs.broken.push((name.clone(), e.to_string()));
                    continue;
                }
            };
            if let Err(e) = a.check_tables() {
                tracing::warn!(archive = %name, error = %e, "archive damaged: its tables point past the end");
                vfs.broken.push((name.clone(), e.to_string()));
            }
            let ai = vfs.archives.len();
            // [design] The key of each file is built once, in its own `String`, from the
            // folder's normalised path (made once per folder in `prefix`) and the file's name:
            // the same text as normalising `Entry::path`, which builds the decoded folder,
            // the decoded name and the joined path before the normalised copy (#3127).
            // Folders and files go in the order `Archive::entries` gives them.
            // An archive without folder or file names has no path to index by name: every
            // file of it is found by its hashes alone, as a file whose names disagree with
            // its hashes is found by them too (#6139).
            let named = a.names_present();
            for &(folder, file) in &a.hash_only {
                let f = &a.folders[folder];
                vfs.by_hash.insert((f.hash, f.files[file].hash), Location::Archive { archive: ai, folder, file });
            }
            if !a.hash_only.is_empty() {
                let why = if named { "their names do not match the hashes stored with them" } else { "the archive stores no file or folder names" };
                tracing::warn!(
                    archive = %name,
                    files = a.hash_only.len(),
                    "archive: {} of its {} files are found by hash only: {why}. A tool that rewrote it (a BSA decompressor) may have left it so; if files it should hold are missing in game, reinstall it or redo that step",
                    a.hash_only.len(),
                    a.header.file_count,
                );
            }
            let mut prefix = String::new();
            for (folder_index, folder) in a.folders.iter().enumerate() {
                if !named {
                    break;
                }
                prefix.clear();
                push_normalized(&mut prefix, &folder.decoded_name());
                for (file_index, record) in folder.files.iter().enumerate() {
                    let name = record.decoded_name();
                    let mut key = String::with_capacity(prefix.len() + 1 + name.len());
                    key.push_str(&prefix);
                    // `Entry::path` puts no separator after a folder with no name.
                    if !folder.name.is_empty() {
                        push_normalized(&mut key, "\\");
                    }
                    push_normalized(&mut key, &name);
                    vfs.index.insert(key, Location::Archive { archive: ai, folder: folder_index, file: file_index });
                }
            }
            vfs.archives.push(MountedArchive {
                name: name.clone(),
                path: file.clone(),
                file: a.file(),
                header: a.header.clone(),
                file_len: a.file_len(),
                folders: std::mem::take(&mut a.folders),
                #[cfg(not(any(windows, unix)))]
                reader: Mutex::new(a),
            });
        }
        vfs
    }

    fn index_loose(&mut self, root: &Path) {
        let enter_all: &[String] = &[];
        self.index_loose_layers(&[(root, enter_all)]);
    }

    /// Index the loose files of `layers`, lowest precedence first, over everything indexed
    /// already; each layer comes with the folders at its top that are not entered.
    ///
    /// [design] The layers are walked at the same time ([`walk_layers`], #3127), but what
    /// they found is taken into the index here, on this thread, one layer after another in
    /// the order given and each layer's files in the order its walk met them: the order the
    /// layers were indexed in before, one walk at a time. So a later layer still replaces
    /// an earlier one's file, a loose file still hides an archive's, and within a layer
    /// the last of two names that differ only in case still wins, whichever thread finished
    /// first. What could not be read is reported (log line and [`Vfs::skipped`]) here too,
    /// in the order the one-at-a-time walk reported it.
    fn index_loose_layers(&mut self, layers: &[(&Path, &[String])]) {
        // An empty root is no folder: it is never walked, so it is neither a layer nor a
        // skipped entry without a name (#9486; `read_dir("")` fails on Windows).
        let layers: Vec<(&Path, &[String])> = layers.iter().copied().filter(|(root, _)| !root.as_os_str().is_empty()).collect();
        let walked = walk_layers(&layers);
        for (&(root, _), walked) in layers.iter().zip(walked) {
            if !self.loose_roots.iter().any(|r| r == root) {
                self.loose_roots.push(root.to_path_buf());
            }
            for (path, why) in walked.skipped {
                tracing::warn!(path = %path, error = %why, "loose files skipped: cannot be read");
                self.skipped.push((path, why));
                self.skipped_from.push(SkippedFrom::Loose(root.display().to_string()));
            }
            for (key, file) in walked.files {
                // Plugins and archives at the top level are not part of the asset namespace.
                if !key.contains('\\') {
                    continue;
                }
                if let Some(under @ Location::Archive { .. }) = self.index.insert(key.clone(), Location::Loose) {
                    self.under_loose.insert(key.clone(), under);
                }
                self.loose.insert(key, file);
            }
        }
        *self.loose_sorted.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Default setup: the INI archive list, `Update.bsa`, and the base + DLC plugins.
    ///
    /// Diagnostic override: when the environment variable [`ARCHIVE_ORDER_ENV`] is set, its
    /// comma-separated archive names (lowest precedence first, like `SArchiveList`) replace
    /// that order. It exists to render the same scene under competing precedence rules and
    /// compare them with the original game (docs/spec-notes/bsa.md, "Precedence").
    pub fn open_default(data_dir: &Path) -> Result<Vfs, VfsError> {
        Vfs::open_for_plugins(data_dir, &DEFAULT_PLUGINS)
    }

    /// [`Vfs::open_default`] for the plugins actually loaded, in load order: a mod's
    /// archives (`<mod> - *.bsa`, `<mod>.bsa`) come above the base game's and DLC's when
    /// its plugin loads after them, and loose files stay above every archive. The
    /// [`ARCHIVE_ORDER_ENV`] override applies as there.
    pub fn open_for_plugins<S: AsRef<str>>(data_dir: &Path, plugins: &[S]) -> Result<Vfs, VfsError> {
        Vfs::open_for_plugins_in(data_dir, None, plugins)
    }

    /// [`Vfs::open_for_plugins`] with the archives beside the plugins in NVForever's mods
    /// folder `mods` too ([`Vfs::archive_order_in`]), and its loose files above Data's.
    pub fn open_for_plugins_in<S: AsRef<str>>(data_dir: &Path, mods: Option<&Path>, plugins: &[S]) -> Result<Vfs, VfsError> {
        // Named as `Vfs::open` names them: a relative name lies in `data_dir`.
        let files: Vec<(String, PathBuf)> = Vfs::order_for_plugins_in(data_dir, mods, plugins)
            .0
            .into_iter()
            .map(|n| {
                let file = data_dir.join(&n);
                (n, file)
            })
            .collect();
        let enter_all: &[String] = &[];
        // An absent optional layer is ordinary; other errors retain walk's diagnostics.
        let layers: Vec<(&Path, &[String])> = mods.filter(|root| !matches!(root.try_exists(), Ok(false))).map(|root| (root, enter_all)).into_iter().collect();
        Ok(Vfs::open_with_layers(data_dir, &files, &layers))
    }

    /// [`Vfs::open_for_plugins`] with loose files from the mods folders `roots` layered
    /// over `Data`, lowest precedence first (issue #1526: Mod Organizer 2's enabled mods
    /// from the lowest priority up, then its overwrite folder). The archives mounted are
    /// the base list's (the profile's, under `--mo2`), `Update.bsa` and the plugins'
    /// archives, each taken from the highest layer that holds it.
    pub fn open_for_plugins_layered<S: AsRef<str>>(data_dir: &Path, roots: &[PathBuf], plugins: &[S]) -> Result<Vfs, VfsError> {
        let files = Vfs::order_for_plugins_layered(data_dir, roots, plugins).0;
        let enter_all: &[String] = &[];
        // An absent optional layer is ordinary; other errors retain walk's diagnostics.
        let layers: Vec<(&Path, &[String])> = roots
            .iter()
            .filter(|root| root.as_path() != data_dir && !matches!(root.try_exists(), Ok(false)))
            .map(|root| (root.as_path(), enter_all))
            .collect();
        Ok(Vfs::open_with_layers(data_dir, &files, &layers))
    }

    /// The launcher's own mods folder. `layers` are the enabled mod folders, lowest
    /// priority first (a `Data` directory inside a mod when it has one). The last layer
    /// wins a loose file. Loose files and archives are read from those folders.
    /// Files in `data_dir` are still read: a plugin, archive, or loose file installed
    /// in Data stays visible. The same relative path in a layer replaces it.
    ///
    /// Archives and loose files that sit directly in `mods_dir`, rather than inside a mod
    /// folder, are included: such an archive is mounted only as Data's would be (the base
    /// list, `Update.bsa`, or an active plugin's own archive), in the same order. Subfolders that are themselves mods are not walked from
    /// `mods_dir`; an enabled one is a layer, a disabled one is left out.
    /// The game does not read `mod-order.txt`. Without layers, folder on/off and the
    /// launcher's order are not applied.
    pub fn open_launcher_mods<S: AsRef<str>>(data_dir: &Path, mods_dir: &Path, layers: &[PathBuf], plugins: &[S]) -> Result<Vfs, VfsError> {
        // An archive loose at the top of the mods folder is one more layer, just above Data,
        // under the same rule as every other archive: the base list, `Update.bsa`, and the
        // archives an active plugin owns, in load order (`order_from_owned`).
        let archive_layers = bsa_scan_roots(layers);
        let files = Vfs::order_for_launcher_layers(data_dir, Some(mods_dir), &archive_layers, plugins).0;
        let skip = mod_folder_names(mods_dir);
        let enter_all: &[String] = &[];
        let mut loose: Vec<(&Path, &[String])> = vec![(mods_dir, skip.as_slice())];
        loose.extend(
            layers
                .iter()
                .filter(|root| root.as_path() != data_dir && !matches!(root.try_exists(), Ok(false)))
                .map(|root| (root.as_path(), enter_all)),
        );
        Ok(Vfs::open_with_layers(data_dir, &files, &loose))
    }

    /// Index `root`'s loose files over every layer already indexed (the highest precedence),
    /// for this mount only: nothing is written anywhere. For a test aid that mounts a fixture
    /// folder it created for the run (nvf-assets `pbr_field/reflect.rs` `seed_mount_pack`)
    /// instead of writing into a mods folder.
    pub fn add_loose_root(&mut self, root: &Path) {
        self.index_loose(root);
    }

    /// The folders loose files were read from, lowest precedence first (`Data` first).
    pub fn loose_roots(&self) -> &[PathBuf] {
        &self.loose_roots
    }

    /// The archives [`Vfs::open_for_plugins`] mounts, lowest precedence first, and
    /// whether they came from the [`ARCHIVE_ORDER_ENV`] override (`fnvtool vfs order`).
    /// The base list is [`archive_list`]'s: an `SArchiveList` set for the run, else the
    /// shipped default.
    pub fn order_for_plugins<S: AsRef<str>>(data_dir: &Path, plugins: &[S]) -> (Vec<String>, bool) {
        Vfs::order_for_plugins_in(data_dir, None, plugins)
    }

    /// [`Vfs::order_for_plugins`] with the mods folder's archives ([`Vfs::archive_order_in`]).
    pub fn order_for_plugins_in<S: AsRef<str>>(data_dir: &Path, mods: Option<&Path>, plugins: &[S]) -> (Vec<String>, bool) {
        match std::env::var(ARCHIVE_ORDER_ENV) {
            Ok(list) if !list.trim().is_empty() => (parse_archive_list(&list), true),
            _ => {
                let plugins: Vec<&str> = plugins.iter().map(AsRef::as_ref).collect();
                let list = archive_list();
                let list: Vec<&str> = list.iter().map(String::as_str).collect();
                (Vfs::archive_order_in(data_dir, mods, &list, &plugins), false)
            }
        }
    }

    /// [`Vfs::order_for_plugins`] for layered roots: each archive is opened from the highest
    /// layer that holds it (#1526 phase 2). The [`ARCHIVE_ORDER_ENV`] override applies as
    /// there, its names resolved through the layers too.
    pub fn order_for_plugins_layered<S: AsRef<str>>(data_dir: &Path, roots: &[PathBuf], plugins: &[S]) -> (Vec<(String, PathBuf)>, bool) {
        match std::env::var(ARCHIVE_ORDER_ENV) {
            Ok(list) if !list.trim().is_empty() => {
                let files = parse_archive_list(&list)
                    .into_iter()
                    .map(|n| {
                        let p = Vfs::archive_file_in_layers(data_dir, roots, &n).unwrap_or_else(|| data_dir.join(&n));
                        (n, p)
                    })
                    .collect();
                (files, true)
            }
            _ => {
                let plugins: Vec<&str> = plugins.iter().map(AsRef::as_ref).collect();
                let list = archive_list();
                let list: Vec<&str> = list.iter().map(String::as_str).collect();
                (Vfs::archive_files_layered(data_dir, roots, &list, &plugins), false)
            }
        }
    }

    /// [`Vfs::order_for_plugins_layered`] for the launcher. Nested archives in a mod
    /// folder are included. `--mo2` keeps [`Vfs::order_for_plugins_layered`], which
    /// reads only the top of each root.
    fn order_for_launcher_layers<S: AsRef<str>>(data_dir: &Path, top_only: Option<&Path>, roots: &[PathBuf], plugins: &[S]) -> (Vec<(String, PathBuf)>, bool) {
        match std::env::var(ARCHIVE_ORDER_ENV) {
            Ok(list) if !list.trim().is_empty() => {
                let lookup: Vec<PathBuf> = top_only.map(Path::to_path_buf).into_iter().chain(roots.iter().cloned()).collect();
                let files = parse_archive_list(&list)
                    .into_iter()
                    .map(|n| {
                        let p = Vfs::archive_file_in_layers(data_dir, &lookup, &n).unwrap_or_else(|| data_dir.join(&n));
                        (n, p)
                    })
                    .collect();
                (files, true)
            }
            _ => {
                let plugins: Vec<&str> = plugins.iter().map(AsRef::as_ref).collect();
                let list = archive_list();
                let list: Vec<&str> = list.iter().map(String::as_str).collect();
                (Vfs::archive_files_nested(data_dir, top_only, roots, &list, &plugins), false)
            }
        }
    }

    /// The highest layer's file `name`, matched without case: `roots` highest priority
    /// first, then `data_dir`.
    pub fn archive_file_in_layers(data_dir: &Path, roots: &[PathBuf], name: &str) -> Option<PathBuf> {
        for dir in roots.iter().rev().map(PathBuf::as_path).chain(std::iter::once(data_dir)) {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            if let Some(p) = rd.flatten().map(|e| e.path()).find(|p| p.is_file() && p.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))) {
                return Some(p);
            }
        }
        None
    }

    pub fn archives(&self) -> impl Iterator<Item = &str> {
        self.archives.iter().map(|archive| archive.name.as_str())
    }

    /// The file the archive `name` was opened from: `Data`'s folder, or a mod's (#1526).
    pub fn archive_path(&self, name: &str) -> Option<&Path> {
        self.archives.iter().find(|archive| archive.name.eq_ignore_ascii_case(name)).map(|archive| archive.path.as_path())
    }

    /// How many files the mounted archive `name` lists (matched without case); `None` when
    /// it is not mounted. A run logs it for the base archives, so a log shows an archive
    /// that a tool rewrote with fewer files than the game's own (#7951).
    pub fn archive_file_count(&self, name: &str) -> Option<usize> {
        self.archives.iter().find(|a| a.name.eq_ignore_ascii_case(name)).map(|a| a.folders.iter().map(|f| f.files.len()).sum())
    }

    /// The game's `Data` folder (its top-level files, `Credits.txt`, are not in the asset
    /// namespace).
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Archives and loose folders skipped because they could not be read: (name, why).
    pub fn skipped(&self) -> &[(String, String)] {
        &self.skipped
    }

    /// [`Vfs::skipped`] as lines a log can show: what each was (an archive, with its file,
    /// or a folder of loose files, with the layer it is in) and why (#9486).
    pub fn skipped_lines(&self) -> Vec<String> {
        self.skipped
            .iter()
            .zip(&self.skipped_from)
            .map(|((name, why), from)| match from {
                SkippedFrom::Archive(file) => format!("archive {name} ({file}) skipped: cannot be read: {why}"),
                SkippedFrom::Loose(root) => format!("loose files at {name} (in the folder {root}) skipped: cannot be read: {why}"),
            })
            .collect()
    }

    /// Archives that cannot be opened or whose header or tables are damaged: (name, why).
    pub fn broken_archives(&self) -> &[(String, String)] {
        &self.broken
    }

    /// Where the file at `key` (normalised) is read from: by its path ([`Vfs::index`]), or
    /// by its hashes from an archive whose names cannot give it ([`Vfs::by_hash`]), the
    /// higher source of the two. A loose file is above every archive.
    fn locate(&self, key: &str) -> Option<Location> {
        let named = self.index.get(key).copied();
        if self.by_hash.is_empty() || matches!(named, Some(Location::Loose)) {
            return named;
        }
        let hashed = fnv_bsa::path_hashes(key).and_then(|h| self.by_hash.get(&h).copied());
        match (named, hashed) {
            (Some(Location::Archive { archive: a, .. }), Some(h @ Location::Archive { archive: b, .. })) if b > a => Some(h),
            (None, h) => h,
            (n, _) => n,
        }
    }

    /// The highest archive copy of `key`, also when a loose file hides it.
    fn locate_archived(&self, key: &str) -> Option<Location> {
        match self.locate(key)? {
            Location::Loose => {
                let under = self.under_loose.get(key).copied();
                let hashed = fnv_bsa::path_hashes(key).and_then(|h| self.by_hash.get(&h).copied());
                match (under, hashed) {
                    (Some(Location::Archive { archive: a, .. }), Some(h @ Location::Archive { archive: b, .. })) if b > a => Some(h),
                    (None, h) => h,
                    (u, _) => u,
                }
            }
            at => Some(at),
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        self.locate(&normalize_cow(path)).is_some()
    }

    /// The archive that should hold `path` and does not: the highest mounted archive with a
    /// folder of the path's folder hash, when no source has the file. A base archive that
    /// holds a folder the game reads from but lacks a file in it was damaged or cut down
    /// (#6139); `None` when the file is found or no archive has its folder.
    pub fn archive_lacking(&self, path: &str) -> Option<&str> {
        let key = normalize_cow(path);
        if self.locate(&key).is_some() {
            return None;
        }
        let (folder, _) = fnv_bsa::path_hashes(&key)?;
        self.archives.iter().rev().find(|a| a.folders.iter().any(|f| f.hash == folder)).map(|a| a.name.as_str())
    }

    /// Which source provides `path`: an archive name, or `"loose"`.
    pub fn source_of(&self, path: &str) -> Option<&str> {
        match self.locate(&normalize_cow(path))? {
            Location::Archive { archive, .. } => Some(&self.archives[archive].name),
            Location::Loose => Some("loose"),
        }
    }

    /// The file on disk of a loose `path` (for reading a large file as a stream); `None`
    /// when no source has it or an archive does.
    pub fn loose_path(&self, path: &str) -> Option<PathBuf> {
        let key = normalize_cow(path);
        match self.index.get(&*key)? {
            Location::Loose => Some(self.loose[&*key].clone()),
            Location::Archive { .. } => None,
        }
    }

    /// Decoded contents of `path`, or `None` when no source has it.
    pub fn read(&self, path: &str) -> Option<std::io::Result<Vec<u8>>> {
        let key = normalize_cow(path);
        Some(self.read_at(&key, self.locate(&key)?))
    }

    /// Read up to `limit` decoded bytes from the winning source for `path`.
    pub fn read_prefix(&self, path: &str, limit: usize) -> Result<Vec<u8>, VfsError> {
        let key = normalize_cow(path);
        let at = self.locate(&key).ok_or_else(|| {
            VfsError::Io(PathBuf::from(path), io::ErrorKind::NotFound.into())
        })?;
        let asked = std::time::Instant::now();
        match at {
            Location::Loose => {
                let path = &self.loose[&*key];
                let mut bytes = Vec::new();
                std::fs::File::open(path).and_then(|file| file.take(limit as u64).read_to_end(&mut bytes))
                    .map_err(|e| VfsError::Io(path.clone(), e))?;
                count_read(bytes.len(), std::time::Duration::ZERO, asked.elapsed());
                Ok(bytes)
            }
            Location::Archive { archive, folder, file } => {
                let mounted = &self.archives[archive];
                let record = &mounted.folders[folder].files[file];
                mounted.read_prefix(record, limit).map_err(|e| VfsError::Bsa(mounted.name.clone(), e))
            }
        }
    }

    /// What kind of source the winning copy of `path` is ([`SourceKind`]), from the index
    /// and the archive's records: nothing is read. `None` when no source has it.
    pub fn source_kind(&self, path: &str) -> Option<SourceKind> {
        Some(match *self.index.get(&*normalize_cow(path))? {
            Location::Loose => SourceKind::Loose,
            Location::Archive { archive, folder, file } => {
                let mounted = &self.archives[archive];
                if fnv_bsa::entry_compressed(&mounted.header, &mounted.folders[folder].files[file]) {
                    SourceKind::Compressed
                } else {
                    SourceKind::Stored
                }
            }
        })
    }

    /// The decoded bytes `[offset, offset + len)` of the winning copy of `path`, and the kind
    /// of source they came from; `None` when no source has it. A loose file is opened and
    /// read at exactly those bytes; an archive entry as [`fnv_bsa::Archive::read_range`]
    /// reads it (a stored one at those bytes, a compressed one read and inflated whole). A
    /// range past the end of the file is an error of kind `InvalidInput`, never a short
    /// read. Counted in [`read_stats`] as [`Self::read`] counts, by the bytes read: one more
    /// file for each call.
    pub fn read_range(&self, path: &str, offset: u64, len: usize) -> Option<io::Result<(Vec<u8>, SourceKind)>> {
        let key = normalize_cow(path);
        Some(match *self.index.get(&*key)? {
            Location::Loose => self.read_loose_range(&key, offset, len).map(|b| (b, SourceKind::Loose)),
            Location::Archive { archive, folder, file } => {
                let mounted = &self.archives[archive];
                let record = &mounted.folders[folder].files[file];
                mounted
                    .read_range(record, offset, len)
                    .map(|r| (r.bytes, if r.compressed { SourceKind::Compressed } else { SourceKind::Stored }))
                    .map_err(|e| match e {
                        // The out-of-range refusal keeps its kind.
                        BsaError::Io(e) => io::Error::new(e.kind(), format!("{key}: {e}")),
                        e => io::Error::other(format!("{key}: {e}")),
                    })
            }
        })
    }

    fn read_loose_range(&self, key: &str, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let _reading = Reading::start();
        let t = std::time::Instant::now();
        let bytes = read_physical_range(&self.loose[key], offset, len).map_err(|e| io::Error::new(e.kind(), format!("{key}: {e}")))?;
        count_read(bytes.len(), std::time::Duration::ZERO, t.elapsed());
        Ok(bytes)
    }

    /// [design] A worker-local reader with the same mounted source precedence as
    /// this VFS. Archive handles are opened on first use, with their own seek cursors.
    pub fn independent_reader(&self) -> IndependentReader<'_> {
        IndependentReader { vfs: self, archives: HashMap::new() }
    }

    /// Decoded contents of the highest archive copy of `path`, also when a loose file
    /// replaces it; `None` when no archive has it. Menu files are compared with the
    /// copy a loose replacement hides (docs/design/ui-tile-tree.md, #975).
    pub fn read_archived(&self, path: &str) -> Option<std::io::Result<Vec<u8>>> {
        let key = normalize_cow(path);
        let at = self.locate_archived(&key)?;
        Some(self.read_at(&key, at))
    }

    fn read_at(&self, key: &str, at: Location) -> std::io::Result<Vec<u8>> {
        match at {
            Location::Loose => self.read_loose(key),
            Location::Archive { archive, folder, file } => {
                let mounted = &self.archives[archive];
                let record = &mounted.folders[folder].files[file];
                // Inflating happens after the stored bytes are read, outside any lock (#997).
                mounted.read_stored(record).and_then(|b| b.decode()).map_err(std::io::Error::other)
            }
        }
    }

    /// [`Self::read`] of a file of at most `stored` bytes where it lies and `contents` bytes
    /// decoded. For an archived file the stored size is looked at before its buffer is made and
    /// the size its contents declare before they are inflated (what inflates to more is an error
    /// already). A loose file, which is both, is refused by the opened file's length before anything
    /// is read, and when it gives more than that. A larger file is an error of kind
    /// `FileTooLarge` that names the path and the size. In [`read_stats`] an archived file
    /// counts once its stored bytes are read, a loose one when it is read whole.
    pub fn read_at_most(&self, path: &str, stored: usize, contents: usize) -> Option<std::io::Result<Vec<u8>>> {
        let key = normalize_cow(path);
        Some(match self.locate(&key)? {
            Location::Loose => self.read_loose_at_most(&key, stored.min(contents)),
            Location::Archive { archive, folder, file } => self.read_archived_at_most(&key, (archive, folder, file), stored, contents),
        })
    }

    /// Read a bounded loose member from the layer that supplied the opened package.
    /// Verify the opened file before reading it. Other VFS layers and archives
    /// cannot supply members of this package.
    #[cfg(feature = "contained-fs")]
    pub fn read_loose_within_at_most(
        &self,
        path: &str,
        backing_root: &Path,
        package: &anchored::AnchoredDir,
        most: usize,
    ) -> io::Result<Vec<u8>> {
        let physical = std::path::absolute(self.loose_path(path).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("missing loose package member {path}"))
        })?)?;
        let relative = physical.strip_prefix(backing_root).map_err(|_| {
            io::Error::new(io::ErrorKind::PermissionDenied, "component resolves outside its code-mod folder")
        })?;
        let start = std::time::Instant::now();
        let (file, metadata) = package.open_relative_file(relative).map_err(|error| {
            io::Error::new(error.kind(), format!("{path}: could not open member inside its code-mod folder: {error}"))
        })?;
        let bytes = take_at_most(file, metadata.len(), most)?;
        count_read(bytes.len(), std::time::Duration::ZERO, start.elapsed());
        Ok(bytes)
    }

    fn read_loose(&self, key: &str) -> std::io::Result<Vec<u8>> {
        let _reading = Reading::start();
        let t = std::time::Instant::now();
        let bytes = std::fs::read(&self.loose[key]);
        count_read(bytes.as_ref().map_or(0, |b| b.len()), std::time::Duration::ZERO, t.elapsed());
        bytes
    }

    fn read_loose_at_most(&self, key: &str, most: usize) -> std::io::Result<Vec<u8>> {
        Self::read_physical_at_most(&self.loose[key], key, most)
    }

    fn read_physical_at_most(physical: &Path, key: &str, most: usize) -> io::Result<Vec<u8>> {
        let _reading = Reading::start();
        let t = std::time::Instant::now();
        let file = std::fs::File::open(physical).and_then(|f| {
            let meta = f.metadata()?;
            if !meta.is_file() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected regular file"));
            }
            Ok((meta.len(), f))
        });
        let bytes = file.and_then(|(len, f)| take_at_most(f, len, most)).map_err(|e| std::io::Error::new(e.kind(), format!("{key}: {e}")))?;
        count_read(bytes.len(), std::time::Duration::ZERO, t.elapsed());
        Ok(bytes)
    }

    fn read_archived_at_most(&self, key: &str, (archive, folder, file): (usize, usize, usize), stored: usize, contents: usize) -> std::io::Result<Vec<u8>> {
        let broken = |e| std::io::Error::other(format!("{key}: {e}"));
        let mounted = &self.archives[archive];
        let record = &mounted.folders[folder].files[file];
        let size = record.stored_size() as usize;
        if size > stored {
            return Err(too_large(key, format_args!("{size} bytes stored, more than the {stored} allowed")));
        }
        let block = mounted.read_stored(record).map_err(broken)?;
        if let Some(size) = block.contents_len().filter(|n| *n > contents) {
            return Err(too_large(key, format_args!("{size} bytes decoded, more than the {contents} allowed")));
        }
        block.decode().map_err(broken)
    }

    /// The loose files under a folder (lower case, `\` between parts, no leading `\`), as
    /// their whole normalized paths, sorted: every layer's (`Data` and the mods folders), from
    /// the index, so a folder made of several mods' files lists them all without walking the
    /// folders on disk.
    pub fn loose_paths_under(&self, folder: &str) -> Vec<String> {
        let mut pre = normalize_cow(folder).into_owned();
        if !pre.is_empty() && !pre.ends_with('\\') {
            pre.push('\\');
        }
        let mut sorted = self.loose_sorted.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys = sorted.get_or_insert_with(|| {
            let mut k: Vec<String> = self.loose.keys().cloned().collect();
            k.sort();
            k
        });
        let start = keys.partition_point(|k| k.as_str() < pre.as_str());
        keys[start..].iter().take_while(|k| k.starts_with(&pre)).cloned().collect()
    }

    /// Every path (normalised) for which `pred` holds, sorted. A file found by its hashes
    /// only ([`Vfs::by_hash`]) has no path to list and is not among them.
    pub fn paths(&self, pred: impl Fn(&str) -> bool) -> Vec<String> {
        let mut v: Vec<String> = self.index.keys().filter(|k| pred(k)).cloned().collect();
        v.sort();
        v
    }
}

/// A read-only view for one worker. Lookups use the mounted index, including loose
/// layers. If a winning archive can't be reopened, its documents remain cache misses.
pub struct IndependentReader<'a> {
    vfs: &'a Vfs,
    archives: HashMap<usize, Result<Archive, BsaError>>,
}

impl IndependentReader<'_> {
    pub fn read(&mut self, path: &str) -> Option<std::io::Result<Vec<u8>>> {
        let key = normalize_cow(path);
        Some(match self.vfs.locate(&key)? {
            Location::Loose => self.vfs.read_loose(&key),
            Location::Archive { archive, folder, file } => self.read_archive(archive, folder, file),
        })
    }

    fn read_archive(&mut self, archive: usize, folder: usize, file: usize) -> std::io::Result<Vec<u8>> {
        let _reading = Reading::start();
        let mounted = &self.vfs.archives[archive];
        let reader = self.archives.entry(archive).or_insert_with(|| mounted.reopen());
        let reader = reader.as_mut().map_err(|e| std::io::Error::other(e.to_string()))?;
        let record = &mounted.folders[folder].files[file];
        let start = std::time::Instant::now();
        let stored = reader.read_stored(record);
        count_read(record.stored_size() as usize, std::time::Duration::ZERO, start.elapsed());
        stored.and_then(|b| b.decode()).map_err(std::io::Error::other)
    }
}

/// All of `from`, an opened file of `len` bytes, when that is at most `most`: nothing is read
/// otherwise, and room is made for `len` and no more. One byte is asked for past them, so one
/// that grew since is an error and is not read on.
fn take_at_most(mut from: impl std::io::Read, len: u64, most: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read as _};
    let over = |size: u64| Error::new(ErrorKind::FileTooLarge, format!("{size} bytes, more than the {most} allowed"));
    let room = usize::try_from(len).ok().filter(|n| *n <= most).ok_or_else(|| over(len))?;
    let mut bytes = Vec::with_capacity(room);
    from.by_ref().take(len).read_to_end(&mut bytes)?;
    match from.take(1).read_to_end(&mut Vec::new())? {
        0 => Ok(bytes),
        _ if room == most => Err(over(len + 1)),
        _ => Err(Error::other(format!("it grew past its {len} bytes while it was read"))),
    }
}

/// Bytes `[offset, offset + len)` of the file at `physical`: refused (`InvalidInput`) when the
/// opened file's length does not hold them, else read at exactly them.
fn read_physical_range(physical: &Path, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(physical)?;
    let size = file.metadata()?.len();
    if offset.checked_add(len as u64).is_none_or(|end| end > size) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("bytes {offset}..{} asked for, the file holds {size}", offset.saturating_add(len as u64))));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0u8; len];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn too_large(key: &str, how: std::fmt::Arguments) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::FileTooLarge, format!("{key}: {how}"))
}

/// The `*.bsa` files directly in `dir` (a mod's archive lies at its root, not nested).
fn top_archives(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.to_ascii_lowercase().ends_with(".bsa"))
                .collect()
        })
        .unwrap_or_default()
}

/// Where a skipped entry came from ([`Vfs::skipped_lines`]).
#[derive(Debug, Clone)]
enum SkippedFrom {
    /// An archive in the load's list, with the file tried.
    Archive(String),
    /// A folder or file under this loose layer's root.
    Loose(String),
}

/// What a walk of loose folders found, in the order it met them.
#[derive(Default)]
struct Walked {
    /// Each file's normalised key (still with the top-level files, which the index leaves
    /// out) and the file on disk.
    files: Vec<(String, PathBuf)>,
    /// Each folder or entry that could not be read, and why.
    skipped: Vec<(String, String)>,
}

impl Walked {
    fn skip(&mut self, p: &Path, e: std::io::Error) {
        self.skipped.push((p.display().to_string(), e.to_string()));
    }

    /// Note the file `path`, whose folder's key is `prefix`.
    ///
    /// [design] One `String` per file, the key itself: the folder's part comes from
    /// `prefix`, made once per folder while the walk is in it, and the file's name is
    /// borrowed from `path`, which is the entry's path the walk already has and which the
    /// index keeps as the file on disk. Before #3127 the walk kept a copy of the relative
    /// path, the index made the normalised key from it and joined the root to it again.
    /// The name is read with `to_string_lossy` as the relative path was, so a name that
    /// is not valid Unicode gives the same key as before.
    fn file(&mut self, prefix: &str, path: PathBuf) {
        let key = {
            let Some(name) = path.file_name() else { return };
            let name = name.to_string_lossy();
            let mut key = String::with_capacity(prefix.len() + 1 + name.len());
            key.push_str(prefix);
            push_normalized(&mut key, "\\");
            push_normalized(&mut key, &name);
            key
        };
        self.files.push((key, path));
    }

    fn append(&mut self, mut later: Walked) {
        self.files.append(&mut later.files);
        self.skipped.append(&mut later.skipped);
    }
}

/// [design] Threads that walk loose folders at once: as many as the machine runs, at most
/// 8. A walk mostly waits on the file system, and a few walks in flight keep one disk busy;
/// more add threads, not speed (#3127).
fn walk_threads() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(8)
}

/// `f` of every item, worked on by up to [`walk_threads`] threads, and returned in the
/// items' order whatever order the threads finish them in. With one item or one thread it
/// runs here, on this thread.
fn map_in_order<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = walk_threads().min(items.len());
    if threads <= 1 {
        return items.iter().map(f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<Option<R>> = items.iter().map(|_| None).collect();
    std::thread::scope(|s| {
        let (next, f) = (&next, &f);
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(move || {
                    let mut done = Vec::new();
                    // Each thread takes the next item no thread has taken yet.
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        done.push((i, f(item)));
                    }
                    done
                })
            })
            .collect();
        for worker in workers {
            let done = match worker.join() {
                Ok(done) => done,
                Err(panic) => std::panic::resume_unwind(panic),
            };
            for (i, r) in done {
                results[i] = Some(r);
            }
        }
    });
    results.into_iter().map(|r| r.expect("every item is taken by one thread")).collect()
}

/// Every loose file under each layer's root, one [`Walked`] per layer in the layers' order,
/// following directory symlinks and Windows NTFS directory junctions while skipping cycles
/// (links back into a folder the walk is inside) and broken links. A folder or entry that
/// cannot be read is skipped (and noted in [`Walked::skipped`]); the rest of the walk goes
/// on. A folder directly under a root named in its layer's list (a mod folder, seen from
/// the top of the mods folder) is not entered, linked or not.
///
/// [design] The walk runs in two rounds on [`walk_threads`] threads (#3127): first the top
/// of every root, then every folder found at the top of a root, each walked whole by one
/// thread. A single big root (`Data`) is so split among threads as well as a load order of
/// many mod folders. Each part keeps its files and errors in the order it met them, and the
/// parts are joined in the order a walk of one folder at a time goes: a root's own files,
/// then its folders one after another as its listing gave them. So a layer's [`Walked`] is
/// the same, file for file and error for error, as one thread walking it would make.
fn walk_layers(layers: &[(&Path, &[String])]) -> Vec<Walked> {
    let tops = map_in_order(layers, |&(root, _)| {
        // The real folders the walk is inside, for the cycle guard: the root alone here.
        let open: Vec<PathBuf> = std::fs::canonicalize(root).into_iter().collect();
        let mut out = Walked::default();
        let folders = list_dir(root, "", &mut out);
        (out, folders, open)
    });
    let mut walked = Vec::with_capacity(tops.len());
    let mut opens = Vec::with_capacity(tops.len());
    // Each folder at the top of a root: the layer it is in, its path, and whether it was
    // reached through a link. In the roots' order, then each root's listing order.
    let mut folders: Vec<(usize, PathBuf, bool)> = Vec::new();
    for (layer, (out, found, open)) in tops.into_iter().enumerate() {
        walked.push(out);
        opens.push(open);
        folders.extend(found.into_iter().map(|(p, linked)| (layer, p, linked)));
    }
    let parts = map_in_order(&folders, |(layer, p, linked)| {
        let mut out = Walked::default();
        let mut open: Vec<PathBuf> = opens[*layer].clone();
        let mut prefix = String::new();
        descend(p, *linked, layers[*layer].1, &mut prefix, &mut open, &mut out);
        out
    });
    for ((layer, _, _), part) in folders.iter().zip(parts) {
        walked[*layer].append(part);
    }
    walked
}

/// Note the files of `dir`, whose key is `prefix`, in `out`, and return its folders in the
/// order the listing gave them, each with whether it was reached through a link.
fn list_dir(dir: &Path, prefix: &str, out: &mut Walked) -> Vec<(PathBuf, bool)> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            out.skip(dir, e);
            return Vec::new();
        }
    };
    let mut folders: Vec<(PathBuf, bool)> = Vec::new();
    for e in rd {
        let e = match e {
            Ok(e) => e,
            Err(err) => {
                out.skip(dir, err);
                continue;
            }
        };
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push((p, false)),
            Ok(t) if t.is_file() => out.file(prefix, p),
            // Symlinks and Windows NTFS directory junctions report neither `is_dir` nor
            // `is_file` on `DirEntry::file_type()`: follow via `metadata` and guard cycles.
            Ok(_) => match std::fs::metadata(&p) {
                Ok(m) if m.is_dir() => folders.push((p, true)),
                Ok(m) if m.is_file() => out.file(prefix, p),
                Ok(_) => {}
                Err(err) => out.skip(&p, err),
            },
            Err(err) => out.skip(&p, err),
        }
    }
    folders
}

/// Walk the folder `p` found at the top of a root, unless it is named in `skip_top`.
fn descend(p: &Path, linked: bool, skip_top: &[String], prefix: &mut String, open: &mut Vec<PathBuf>, out: &mut Walked) {
    // A mod folder seen from the top of the mods folder is a layer of its own, or off.
    if p.file_name().is_some_and(|n| skip_top.iter().any(|s| n.eq_ignore_ascii_case(s))) {
        return;
    }
    enter(p, linked, prefix, open, out);
}

/// Walk the folder `p` inside the folder whose key is `prefix`, and every folder under it,
/// unless it leads back into a folder the walk is inside (`open`, real paths).
fn enter(p: &Path, linked: bool, prefix: &mut String, open: &mut Vec<PathBuf>, out: &mut Walked) {
    let real = match open.last() {
        Some(parent) if !linked => p.file_name().map(|name| parent.join(name)),
        _ => match std::fs::canonicalize(p) {
            Ok(r) => Some(r),
            Err(err) => return out.skip(p, err),
        },
    };
    let guarded = match real {
        Some(real) if open.contains(&real) => return,
        Some(real) => {
            open.push(real);
            true
        }
        None => false,
    };
    // The folder's key: the parent's, a separator and the folder's own name, normalised as
    // the whole relative path was before (#3127).
    let parent_len = prefix.len();
    if let Some(name) = p.file_name() {
        push_normalized(prefix, "\\");
        push_normalized(prefix, &name.to_string_lossy());
    }
    for (sub, sub_linked) in list_dir(p, prefix, out) {
        enter(&sub, sub_linked, prefix, open, out);
    }
    prefix.truncate(parent_len);
    if guarded {
        open.pop();
    }
}

/// `.bsa` files under `dir`, including nested folders. Installer folders are not entered.
fn archives_recursive(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0u8)];
    let mut seen = std::collections::HashSet::new();
    while let Some((d, depth)) = stack.pop() {
        if depth > 32 {
            continue;
        }
        let key = std::fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
        if !seen.insert(key) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if p.is_dir() {
                if lower.starts_with('.') || matches!(lower.as_str(), "fomod" | "meta" | "__macosx" | "docs" | "source") {
                    continue;
                }
                stack.push((p, depth + 1));
            } else if lower.ends_with(".bsa") && !out.iter().any(|(n, _): &(String, PathBuf)| n.eq_ignore_ascii_case(&name)) {
                out.push((name, p));
            }
        }
    }
    out.sort_by_key(|a| a.0.to_ascii_lowercase());
    out
}

/// Immediate subfolders of the mods folder that are mods, not asset folders.
fn mod_folder_names(mods: &Path) -> Vec<String> {
    std::fs::read_dir(mods)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if !e.path().is_dir() || lower.starts_with('.') || is_asset_dir(&lower) {
                None
            } else {
                Some(name)
            }
        })
        .collect()
}

fn is_asset_dir(lower: &str) -> bool {
    matches!(lower, "meshes" | "textures" | "sound" | "music" | "video" | "menus" | "interface" | "scripts" | "facegen" | "shaders" | "lodsettings" | "trees" | "materials" | "distantlod" | "lsdata" | "nvse" | "data")
}

/// A layer that points at a mod's inner `Data` folder is scanned from the mod folder,
/// so an archive beside that `Data` folder is still found.
/// The plugins' names without their extension, lowercase, in load order.
fn plugin_stems(plugins: &[&str]) -> Vec<String> {
    plugins.iter().map(|p| p.rsplit_once('.').map_or(*p, |(s, _)| s).to_ascii_lowercase()).collect()
}

/// A plugin owns `<stem>.bsa`, space-suffixed archives `<stem> *.bsa` (including
/// `<stem> - *.bsa` and modlist suites such as `NS A Content T 00.bsa`, #3756), and the
/// numbered pieces a packer splits a big archive into, `<stem>N.bsa` / `<stem>N *.bsa`
/// (#2521; docs/design/mod-folders.md). The piece's number (0 for an unnumbered archive)
/// when `name` is `stem`'s. `stem` is lowercase, as [`plugin_stems`] gives it.
fn plugin_archive_piece(stem: &str, name: &str) -> Option<u64> {
    if stem.is_empty() {
        return None;
    }
    let l = name.to_ascii_lowercase();
    let rest = l.strip_prefix(stem)?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (num, tail) = rest.split_at(digits);
    (tail == ".bsa" || (tail.starts_with(' ') && tail.ends_with(".bsa"))).then(|| num.parse().unwrap_or(0))
}

/// The plugin that owns archive `name`: of the stems that claim it, the longest, so
/// `Foo - Bar.bsa` is `Foo - Bar.esp`'s, not `Foo.esp`'s (#996).
fn archive_owner<'a>(stems: &'a [String], name: &str) -> Option<&'a str> {
    stems.iter().filter(|s| plugin_archive_piece(s, name).is_some()).max_by_key(|s| s.len()).map(String::as_str)
}

fn bsa_scan_roots(layers: &[PathBuf]) -> Vec<PathBuf> {
    layers
        .iter()
        .map(|p| {
            if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Data")) {
                p.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| p.clone())
            } else {
                p.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_games_own_archives_are_told_from_a_mods() {
        for n in ["Fallout - Misc.bsa", "fallout - misc.bsa", "Update.bsa", "DeadMoney - Main.bsa", "GunRunnersArsenal - Sounds.bsa", "C:\\Games\\FNV\\Data\\Fallout - Meshes.bsa", "/mods/Update.bsa"] {
            assert!(is_game_archive(n), "{n}");
        }
        for n in ["DarnifiedUI.bsa", "MyHud - Main.bsa", "/home/me/mods/vui.bsa", "Fallout - Misc2.bsa.bak", "Other.bsa"] {
            assert!(!is_game_archive(n), "{n}");
        }
    }
    use super::*;

    /// The install check (fnv-install) asks for every archive of the default list and
    /// knows the same add-on masters.
    #[test]
    fn install_check_covers_default_archives() {
        for a in DEFAULT_ARCHIVE_LIST {
            assert!(fnv_install::REQUIRED_DATA_FILES.contains(&a), "{a}");
        }
        assert_eq!(fnv_install::REQUIRED_DATA_FILES[0], DEFAULT_PLUGINS[0]);
        assert_eq!(fnv_install::ADDON_MASTERS[..], DEFAULT_PLUGINS[1..]);
    }

    #[test]
    fn paths_normalise() {
        assert_eq!(normalize("/Meshes/Clutter/X.NIF"), "meshes\\clutter\\x.nif");
        assert_eq!(texture_path("Textures/Clutter/a.dds"), "textures\\clutter\\a.dds");
        assert_eq!(texture_path("data\\textures\\a.dds"), "textures\\a.dds");
        assert_eq!(texture_path("c:\\proj\\data\\textures\\b\\a.dds"), "textures\\b\\a.dds");
        assert_eq!(texture_path("clutter\\a.dds"), "textures\\clutter\\a.dds");
        // A doubled separator is one (#1705): mod meshes name such paths.
        assert_eq!(texture_path("textures\\\\weapons\\1HandPistol\\a.dds"), "textures\\weapons\\1handpistol\\a.dds");
        assert_eq!(normalize("\\\\Meshes//Clutter\\/X.NIF"), "meshes\\clutter\\x.nif");
        assert_eq!(texture_path("data\\\\textures\\\\b\\a.dds"), "textures\\b\\a.dds");
    }

    /// The rewrite `normalize` states, kept here as the reference `normalize_cow` must
    /// agree with.
    fn normalize_reference(path: &str) -> String {
        let mut s = String::with_capacity(path.len());
        for c in path.chars() {
            let c = if c == '/' { '\\' } else { c.to_ascii_lowercase() };
            if c == '\\' && (s.is_empty() || s.ends_with('\\')) {
                continue;
            }
            s.push(c);
        }
        s
    }

    #[test]
    fn a_lookup_normalises_a_path_without_building_a_string_when_it_can() {
        // Every input gives the same result as the plain rewrite; the borrowing form is
        // only an allocation choice.
        let inputs = [
            "",
            "textures\\a\\b.dds",
            "textures\\a\\b.dds\\",
            "Textures\\A\\B.DDS",
            "textures/a/b.dds",
            "/textures/a/b.dds",
            "\\\\textures\\\\a\\b.dds",
            "textures\\\\a\\b.dds",
            "a\\/\\b",
            "\\\\",
            // Only ASCII letters are folded: a non-ASCII character is kept as written.
            "textures\\Ünïcode\\Ä.dds",
            "textures\\ünïcode\\ä.dds",
        ];
        for input in inputs {
            let expected = normalize_reference(input);
            assert_eq!(normalize(input), expected, "{input:?}");
            assert_eq!(normalize_cow(input).as_ref(), expected.as_str(), "{input:?}");
        }
        // A path the rewrite would return unchanged is borrowed, so the lookup allocates
        // nothing: no ASCII upper case, forward slash, leading separator or doubled one.
        for canonical in ["", "textures\\a\\b.dds", "textures\\a\\b.dds\\", "textures\\Ünïcode\\Ä.dds"] {
            assert!(
                matches!(normalize_cow(canonical), std::borrow::Cow::Borrowed(_)),
                "{canonical:?} is already normal"
            );
        }
        // Anything the rewrite would change is owned.
        for changed in ["Textures\\a", "textures/a", "/textures", "\\\\textures", "textures\\\\a"] {
            assert!(
                matches!(normalize_cow(changed), std::borrow::Cow::Owned(_)),
                "{changed:?} needs rewriting"
            );
        }
    }

    #[test]
    fn the_normal_map_beside_a_texture_has_n_before_the_extension() {
        assert_eq!(
            normal_map_beside("textures\\characters\\ghoul\\upperbodymale.dds").as_deref(),
            Some("textures\\characters\\ghoul\\upperbodymale_n.dds")
        );
        // The path is kept as written (case, separators, no `textures\` in front).
        assert_eq!(normal_map_beside("Characters/RaiderFemale/HandFemale.DDS").as_deref(), Some("Characters/RaiderFemale/HandFemale_n.DDS"));
        assert_eq!(normal_map_beside("headhuman.dds").as_deref(), Some("headhuman_n.dds"));
        // Only the last dot of the file name counts, and dots in folder names do not.
        assert_eq!(normal_map_beside("a.b\\head.old.dds").as_deref(), Some("a.b\\head.old_n.dds"));
        assert_eq!(normal_map_beside("textures\\characters\\facemods\\falloutnv.esm\\x"), None);
        // No file name or no extension: no sibling.
        assert_eq!(normal_map_beside(""), None);
        assert_eq!(normal_map_beside("textures\\characters\\male\\"), None);
        assert_eq!(normal_map_beside("textures\\characters\\male\\.dds"), None);
        assert_eq!(normal_map_beside("textures\\characters\\male\\headhuman."), None);
        assert_eq!(normal_map_beside("textures\\characters\\male\\headhuman"), None);
    }

    /// A folder added after the mount opened lies over Data's loose files and is listed last.
    #[test]
    fn an_added_loose_root_lies_over_every_other() {
        let base = std::env::temp_dir().join(format!("nvf-vfs-added-root-{}", std::process::id()));
        let (data, extra) = (base.join("Data"), base.join("extra"));
        std::fs::create_dir_all(data.join("textures/a")).unwrap();
        std::fs::create_dir_all(extra.join("textures/a")).unwrap();
        std::fs::write(data.join("textures/a/both.dds"), b"data").unwrap();
        std::fs::write(data.join("textures/a/data_only.dds"), b"data").unwrap();
        std::fs::write(extra.join("textures/a/both.dds"), b"extra").unwrap();
        std::fs::write(extra.join("textures/a/extra_only.dds"), b"extra").unwrap();
        let mut vfs = Vfs::open(&data, &[]).unwrap();
        assert!(!vfs.exists("textures\\a\\extra_only.dds"));
        vfs.add_loose_root(&extra);
        assert_eq!(vfs.read("textures\\a\\both.dds").unwrap().unwrap(), b"extra");
        assert_eq!(vfs.read("textures\\a\\data_only.dds").unwrap().unwrap(), b"data");
        assert_eq!(vfs.read("textures\\a\\extra_only.dds").unwrap().unwrap(), b"extra");
        assert_eq!(vfs.loose_roots().last(), Some(&extra));
        // A folder listing takes every layer's files from the index, and an added root
        // drops the sorted keys made for an earlier listing (#4490).
        let listed = vfs.loose_paths_under("Textures/A");
        assert_eq!(listed, ["textures\\a\\both.dds", "textures\\a\\data_only.dds", "textures\\a\\extra_only.dds"]);
        let later = base.join("later");
        std::fs::create_dir_all(later.join("textures/a")).unwrap();
        std::fs::write(later.join("textures/a/later.dds"), b"later").unwrap();
        vfs.add_loose_root(&later);
        assert_eq!(vfs.loose_paths_under("textures\\a\\").len(), 4);
        assert!(vfs.loose_paths_under("textures\\b").is_empty());
        // Nothing was written into either folder.
        assert_eq!(std::fs::read(data.join("textures/a/both.dds")).unwrap(), b"data");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn loose_files_and_order() {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Meshes/Sub")).unwrap();
        std::fs::write(dir.join("Meshes/Sub/A.nif"), b"loose").unwrap();
        for n in ["Fallout - Meshes.bsa", "Update.bsa", "DeadMoney - Main.bsa", "DeadMoney - Sounds.bsa", "Other.bsa"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let order = Vfs::archive_order(&dir, &DEFAULT_ARCHIVE_LIST, &["FalloutNV.esm", "DeadMoney.esm"]);
        assert_eq!(order, ["Fallout - Meshes.bsa", "Update.bsa", "DeadMoney - Main.bsa", "DeadMoney - Sounds.bsa"]);
        let vfs = Vfs::open(&dir, &[]).unwrap();
        assert!(vfs.exists("meshes/sub/a.NIF"));
        assert_eq!(vfs.source_of("MESHES\\SUB\\A.nif"), Some("loose"));
        assert_eq!(vfs.read("meshes\\sub\\a.nif").unwrap().unwrap(), b"loose");
        assert!(!vfs.exists("fallout - meshes.bsa"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A broken archive (here an empty file) is skipped, not fatal here; loose files still load.
    #[test]
    fn a_bad_archive_is_skipped() {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-bad-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Meshes")).unwrap();
        std::fs::write(dir.join("Meshes/A.nif"), b"loose").unwrap();
        std::fs::write(dir.join("Broken.bsa"), b"").unwrap();
        let vfs = Vfs::open(&dir, &["Broken.bsa".to_string(), "Missing.bsa".to_string()]).unwrap();
        assert_eq!(vfs.archives().count(), 0);
        assert_eq!(vfs.skipped().len(), 2);
        // Both are named for the start-up check, with why.
        let broken: Vec<&str> = vfs.broken_archives().iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(broken, ["Broken.bsa", "Missing.bsa"]);
        assert!(vfs.broken_archives()[0].1.contains("0 bytes"), "{:?}", vfs.broken_archives());
        assert!(vfs.exists("meshes/a.nif"));
        // Each line says what was skipped and its file (#9486).
        let lines = vfs.skipped_lines();
        assert!(lines[0].starts_with("archive Broken.bsa (") && lines[0].contains("Broken.bsa) skipped: cannot be read: "), "{lines:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #9486: an empty archive name or an empty loose root is never tried, so no skipped
    /// entry without a name; a real unreadable folder is named with its layer.
    #[test]
    fn an_empty_archive_name_or_loose_root_is_not_tried() {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-empty-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Meshes")).unwrap();
        std::fs::write(dir.join("Meshes/A.nif"), b"loose").unwrap();
        let vfs = Vfs::open(&dir, &[String::new(), " ".to_string()]).unwrap();
        assert!(vfs.skipped().is_empty(), "{:?}", vfs.skipped());
        let vfs = Vfs::open_launcher_mods(&dir, Path::new(""), &[PathBuf::new()], &[] as &[&str]).unwrap();
        assert!(vfs.skipped().is_empty(), "{:?}", vfs.skipped());
        assert!(!vfs.loose_roots().iter().any(|r| r.as_os_str().is_empty()));
        assert!(vfs.exists("meshes/a.nif"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files read through the VFS from an archive (compressed or not, names embedded or
    /// not) decode to the bytes stored, also when many threads read one archive at once.
    #[test]
    fn archive_reads_decode_the_same_bytes_from_many_threads() {
        use fnv_bsa::{encode_block, flags, write_archive, WriteFile, WriteFolder, SIZE_COMPRESSION_TOGGLE};
        let dir = std::env::temp_dir().join(format!("nvf-vfs-bsa-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let contents: Vec<Vec<u8>> = (0..24u32).map(|i| (0..(i * 997 + 3)).map(|j| (j * 31 + i) as u8).collect()).collect();
        for (n, embed) in [("Plain.bsa", false), ("Named.bsa", true)] {
            let files = contents
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let name = format!("f{i}.nif").into_bytes();
                    let path = format!("meshes\\t\\f{i}.nif").into_bytes();
                    // Every other file compressed: the toggle against an uncompressed default.
                    let compress = i % 2 == 0;
                    WriteFile {
                        name,
                        size_flag_bits: if compress { SIZE_COMPRESSION_TOGGLE } else { 0 },
                        data: encode_block(c, compress, embed.then_some(&path[..])),
                    }
                })
                .collect();
            let mut bytes = Vec::new();
            let archive_flags = flags::DIR_NAMES | flags::FILE_NAMES | if embed { flags::EMBED_FILE_NAMES } else { 0 };
            write_archive(&mut bytes, archive_flags, 0x1, 0, &[WriteFolder { name: b"meshes\\t".to_vec(), files }]).unwrap();
            std::fs::write(dir.join(n), &bytes).unwrap();
        }
        for n in ["Plain.bsa", "Named.bsa"] {
            let vfs = Vfs::open(&dir, &[n.to_string()]).unwrap();
            assert_eq!(vfs.source_of("meshes\\t\\f0.nif"), Some(n));
            std::thread::scope(|s| {
                for t in 0..8 {
                    let (vfs, contents) = (&vfs, &contents);
                    s.spawn(move || {
                        for k in 0..contents.len() * 4 {
                            let i = (k * 7 + t) % contents.len();
                            assert_eq!(vfs.read(&format!("meshes/t/f{i}.nif")).unwrap().unwrap(), contents[i], "{n} f{i}");
                        }
                    });
                }
            });
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A loose file hides an archive's copy from `read` but not from `read_archived`,
    /// which reads the highest archive's (#975); a path no archive has reads nothing there.
    #[test]
    fn the_archived_copy_under_a_loose_file_still_reads() {
        use fnv_bsa::{encode_block, flags, write_archive, WriteFile, WriteFolder};
        let dir = std::env::temp_dir().join(format!("nvf-vfs-under-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Menus/Main")).unwrap();
        std::fs::write(dir.join("Menus/Main/HUD_Main_Menu.xml"), b"loose").unwrap();
        std::fs::write(dir.join("Menus/Main/new.xml"), b"new").unwrap();
        for (n, text) in [("Low.bsa", b"low"), ("High.bsa", b"top")] {
            let file = |name: &str, data: &[u8]| WriteFile { name: name.as_bytes().to_vec(), size_flag_bits: 0, data: encode_block(data, false, None) };
            let files = vec![file("hud_main_menu.xml", text), file("only.xml", text)];
            let mut bytes = Vec::new();
            write_archive(&mut bytes, flags::DIR_NAMES | flags::FILE_NAMES, 0x1, 0, &[WriteFolder { name: b"menus\\main".to_vec(), files }]).unwrap();
            std::fs::write(dir.join(n), &bytes).unwrap();
        }
        let vfs = Vfs::open(&dir, &["Low.bsa".to_string(), "High.bsa".to_string()]).unwrap();
        assert_eq!(vfs.source_of("menus\\main\\hud_main_menu.xml"), Some("loose"));
        assert_eq!(vfs.read("menus/main/hud_main_menu.xml").unwrap().unwrap(), b"loose");
        assert_eq!(vfs.read_archived("Menus/Main/HUD_Main_Menu.xml").unwrap().unwrap(), b"top");
        // Not loose: the archived copy is the one that wins.
        assert_eq!(vfs.read_archived("menus\\main\\only.xml").unwrap().unwrap(), b"top");
        assert!(vfs.read_archived("menus\\main\\new.xml").is_none());
        assert!(vfs.read_archived("menus\\main\\absent.xml").is_none());
        let mut worker = vfs.independent_reader();
        assert_eq!(
            worker
                .read("mEnUs/Main/HUD_Main_Menu.xml")
                .unwrap()
                .unwrap(),
            b"loose"
        );
        assert_eq!(
            worker.read(r"Menus\\MAIN\only.XML").unwrap().unwrap(),
            b"top"
        );
        assert!(worker.read("menus/main/absent.xml").is_none());
        drop(worker);

        // The original handles still read the mounted files after a replacement.
        std::fs::rename(dir.join("High.bsa"), dir.join("Old.bsa")).unwrap();
        std::fs::copy(dir.join("Low.bsa"), dir.join("High.bsa")).unwrap();
        assert!(vfs
            .independent_reader()
            .read("menus/main/only.xml")
            .unwrap()
            .is_err());
        assert_eq!(vfs.read("menus/main/only.xml").unwrap().unwrap(), b"top");
        drop(vfs);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mod_archives_follow_their_plugins() {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-mods-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["Fallout - Meshes.bsa", "Update.bsa", "DeadMoney - Main.bsa", "MyMod.bsa", "MyMod - Textures.bsa", "Unused.bsa"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        // Base archives, then each plugin's own archives in load order; an archive no
        // loaded plugin names stays out.
        let order = Vfs::archive_order(&dir, &DEFAULT_ARCHIVE_LIST, &["FalloutNV.esm", "DeadMoney.esm", "MyMod.esp"]);
        assert_eq!(order, ["Fallout - Meshes.bsa", "Update.bsa", "DeadMoney - Main.bsa", "MyMod - Textures.bsa", "MyMod.bsa"]);
        // Without the plugin its archives are not read.
        let order = Vfs::archive_order(&dir, &DEFAULT_ARCHIVE_LIST, &DEFAULT_PLUGINS);
        assert!(!order.iter().any(|n| n.starts_with("MyMod")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A plugin in NVForever's mods folder brings the archives beside it, named by their
    /// full path; one in both folders is the mods folder's copy.
    #[test]
    fn mods_folder_archives_follow_their_plugins() {
        let root = std::env::temp_dir().join(format!("nvf-vfs-modsdir-{}", std::process::id()));
        let (data, mods) = (root.join("Data"), root.join("mods"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&mods).unwrap();
        for n in ["Fallout - Meshes.bsa", "Update.bsa", "Both.bsa"] {
            std::fs::write(data.join(n), b"").unwrap();
        }
        for n in ["Edits.bsa", "Edits - Textures.bsa", "Both.bsa", "Update.bsa", "Stray.bsa"] {
            std::fs::write(mods.join(n), b"").unwrap();
        }
        let full = |n: &str| mods.join(n).to_string_lossy().into_owned();
        let order = Vfs::archive_order_in(&data, Some(&mods), &DEFAULT_ARCHIVE_LIST, &["FalloutNV.esm", "Both.esp", "Edits.esp"]);
        // The base list and Update.bsa only from Data; no plugin claims Stray.bsa.
        assert_eq!(order, ["Fallout - Meshes.bsa".to_string(), "Update.bsa".into(), full("Both.bsa"), full("Edits - Textures.bsa"), full("Edits.bsa")]);
        // Without a mods folder, as before.
        assert_eq!(Vfs::archive_order_in(&data, None, &DEFAULT_ARCHIVE_LIST, &["FalloutNV.esm", "Both.esp", "Edits.esp"]), ["Fallout - Meshes.bsa", "Update.bsa", "Both.bsa"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A mod's loose files are read from the mod folder, including a nested folder.
    /// The base game's loose file is still read from Data. A mod does not replace it
    /// unless the mod folder has that path.
    #[test]
    fn launcher_mod_loose_files_come_from_the_mod_folder() {
        let root = std::env::temp_dir().join(format!("nvf-vfs-launcher-mods-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (data, mods) = (root.join("Data"), root.join("mods"));
        std::fs::create_dir_all(data.join("meshes")).unwrap();
        std::fs::create_dir_all(mods.join("Cool").join("meshes")).unwrap();
        std::fs::create_dir_all(mods.join("Cool").join("deep").join("meshes")).unwrap();
        std::fs::write(data.join("meshes").join("a.nif"), b"base").unwrap();
        std::fs::write(data.join("meshes").join("only-data.nif"), b"base").unwrap();
        std::fs::write(mods.join("Cool").join("meshes").join("a.nif"), b"mod").unwrap();
        std::fs::write(mods.join("Cool").join("deep").join("meshes").join("b.nif"), b"deep").unwrap();
        let layers = vec![mods.join("Cool")];
        let vfs = Vfs::open_launcher_mods(&data, &mods, &layers, &[] as &[&str]).unwrap();
        assert_eq!(vfs.read("meshes/a.nif").unwrap().unwrap(), b"mod");
        assert_eq!(vfs.read("meshes/only-data.nif").unwrap().unwrap(), b"base");
        assert_eq!(vfs.read("deep/meshes/b.nif").unwrap().unwrap(), b"deep");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An archive loose at the top of the launcher's mods folder is claimed as the base game
    /// claims one in Data: `<stem>.bsa`, `<stem> - *.bsa`, the numbered pieces, the longest
    /// stem winning, in plugin load order. `A.esp` does not claim `Armor.bsa`.
    #[test]
    fn a_loose_archive_in_the_mods_folder_follows_the_base_game_claim() {
        let root = std::env::temp_dir().join(format!("nvf-vfs-loose-claim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (data, mods) = (root.join("Data"), root.join("mods"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(mods.join("ModB")).unwrap();
        for name in ["Armor.bsa", "A.bsa", "A - Textures.bsa", "A2.bsa", "A - Extra.bsa", "Stray.bsa"] {
            std::fs::write(mods.join(name), b"").unwrap();
        }
        std::fs::write(mods.join("ModB").join("B.bsa"), b"").unwrap();
        let layers = vec![mods.join("ModB")];
        let names = |plugins: &[&str]| -> Vec<String> {
            Vfs::order_for_launcher_layers(&data, Some(&mods), &layers, plugins).0.into_iter().map(|(n, _)| n).collect()
        };
        // B loads before A, so B's archive comes first. `A - Extra.bsa` is `A - Extra.esp`'s.
        // Armor.bsa and Stray.bsa belong to no active plugin, so they are not mounted.
        assert_eq!(names(&["FalloutNV.esm", "B.esp", "A.esp", "A - Extra.esp"]), ["B.bsa", "A - Textures.bsa", "A.bsa", "A2.bsa", "A - Extra.bsa"]);
        // A.esp alone: still not Armor.bsa.
        assert_eq!(names(&["A.esp"]), ["A - Extra.bsa", "A - Textures.bsa", "A.bsa", "A2.bsa"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// `Foo - Bar.bsa` matches both `Foo.esp` ("Foo - *") and `Foo - Bar.esp`: it takes
    /// the longer stem's place, after `Foo - Bar.esp`'s other archives load order puts
    /// later (#996).
    #[test]
    fn an_archive_belongs_to_the_longest_plugin_stem() {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-stems-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["Foo.bsa", "Foo - Main.bsa", "Foo - Bar.bsa", "Middle.bsa"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let order = Vfs::archive_order(&dir, &[], &["Foo.esp", "Middle.esp", "Foo - Bar.esp"]);
        assert_eq!(order, ["Foo - Main.bsa", "Foo.bsa", "Middle.bsa", "Foo - Bar.bsa"]);
        // Without the longer plugin, Foo.esp keeps claiming it.
        let order = Vfs::archive_order(&dir, &[], &["Foo.esp", "Middle.esp"]);
        assert_eq!(order, ["Foo - Bar.bsa", "Foo - Main.bsa", "Foo.bsa", "Middle.bsa"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A packer splits a big archive into `<stem>.bsa`, `<stem>1.bsa`, `<stem>2.bsa` …
    /// (the Begin Again list's `Begin Again Worldspace Merge1.bsa` … `6.bsa` hold its rock
    /// textures): every piece is the plugin's, in number order (#2521). A name that only
    /// starts with the stem (`MergeExtra.bsa`) is not, and a numbered piece another plugin
    /// is named for exactly goes with that plugin.
    #[test]
    fn numbered_archive_pieces_follow_their_plugin() {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-numbered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["Merge.bsa", "Merge10.bsa", "Merge2.bsa", "Merge1.bsa", "Merge1 - Textures.bsa", "MergeExtra.bsa", "Merge3.bsa", "Merge3.esp.bsa"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let order = Vfs::archive_order(&dir, &[], &["Merge.esp"]);
        assert_eq!(order, ["Merge.bsa", "Merge1 - Textures.bsa", "Merge1.bsa", "Merge2.bsa", "Merge3.bsa", "Merge10.bsa"]);
        let order = Vfs::archive_order(&dir, &[], &["Merge.esp", "Merge3.esp"]);
        assert_eq!(order, ["Merge.bsa", "Merge1 - Textures.bsa", "Merge1.bsa", "Merge2.bsa", "Merge10.bsa", "Merge3.bsa"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Space-suffixed plugin archives such as `NS A Content T 00.bsa` follow their plugin
    /// (#3756), while unrelated files sharing a short prefix without a space boundary stay
    /// out, a longer plugin stem wins ownership, and explicit archive-list entries are not
    /// duplicated in either flat or layered discovery.
    #[test]
    fn space_suffixed_archives_follow_their_plugin() {
        let base = std::env::temp_dir().join(format!("nvf-vfs-space-suffix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, mod_dir) = (base.join("Data"), base.join("mods").join("NS"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&mod_dir).unwrap();
        let names = [
            "NS.bsa",
            "NS - Textures.bsa",
            "NS A Content T 00.bsa",
            "NS A Content T 01.bsa",
            "NS A Content.bsa",
            "NSExtra.bsa",
            "NS_Other.bsa",
            "NS-Other.bsa",
            "NS.esp.bsa",
            "Middle.bsa",
        ];
        for n in names {
            std::fs::write(data.join(n), b"").unwrap();
        }
        let order = Vfs::archive_order(&data, &[], &["NS.esp", "Middle.esp"]);
        assert_eq!(
            order,
            ["NS - Textures.bsa", "NS A Content T 00.bsa", "NS A Content T 01.bsa", "NS A Content.bsa", "NS.bsa", "Middle.bsa"]
        );
        // Longer plugin stem takes its own archives and space-suffixed children.
        let order = Vfs::archive_order(&data, &[], &["NS.esp", "Middle.esp", "NS A Content.esp"]);
        assert_eq!(
            order,
            ["NS - Textures.bsa", "NS.bsa", "Middle.bsa", "NS A Content T 00.bsa", "NS A Content T 01.bsa", "NS A Content.bsa"]
        );
        // Explicit archive-list entry keeps its list position and is not mounted twice.
        let order = Vfs::archive_order(&data, &["NS A Content T 00.bsa"], &["NS.esp", "Middle.esp"]);
        assert_eq!(
            order,
            ["NS A Content T 00.bsa", "NS - Textures.bsa", "NS A Content T 01.bsa", "NS A Content.bsa", "NS.bsa", "Middle.bsa"]
        );
        // Same non-duplication holds in layered MO2 discovery when the archive lives in a mod root.
        for n in ["NS A Content T 00.bsa", "NS A Content T 01.bsa", "NSExtra.bsa"] {
            std::fs::write(mod_dir.join(n), b"").unwrap();
        }
        let layered_empty_data = base.join("DataEmpty");
        std::fs::create_dir_all(&layered_empty_data).unwrap();
        let layered = Vfs::archive_files_layered(&layered_empty_data, std::slice::from_ref(&mod_dir), &["NS A Content T 00.bsa"], &["NS.esp"]);
        let layered_names: Vec<&str> = layered.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(layered_names, ["NS A Content T 00.bsa", "NS A Content T 01.bsa"]);
        assert_eq!(layered[0].1, mod_dir.join("NS A Content T 00.bsa"));
        // Without NS.esp loaded, none of the NS* archives are auto-mounted.
        let order = Vfs::archive_order(&data, &[], &["Middle.esp"]);
        assert_eq!(order, ["Middle.bsa"]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn link_dir(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(windows)]
        return std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(not(any(unix, windows)))]
        return false;
    }

    /// Directory junctions (Windows) and directory symlinks (Unix) inside `Data` or a mods
    /// overlay are followed so loose files inside linked folders (e.g. `textures\pbr`) are
    /// indexed and readable, while cyclic links back to an ancestor terminate without looping.
    #[test]
    fn loose_walk_follows_directory_links_and_stops_on_cycles() {
        let base = std::env::temp_dir().join(format!("nvf-vfs-junctions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let data = base.join("Data");
        let mods = base.join("mods");
        let overlay = base.join("overlay_pbr");
        std::fs::create_dir_all(data.join("textures")).unwrap();
        std::fs::create_dir_all(mods.join("textures")).unwrap();
        std::fs::create_dir_all(overlay.join("landscape")).unwrap();
        std::fs::write(overlay.join("landscape").join("dirt_p.dds"), b"height-bytes").unwrap();

        let pbr_link = mods.join("textures").join("pbr");
        let cycle_link = overlay.join("loop_back");
        let made = link_dir(&overlay, &pbr_link) && link_dir(&mods, &cycle_link);
        #[cfg(any(unix, windows))]
        assert!(made, "directory link creation should succeed on unix and windows");
        if made {
            let vfs = Vfs::open_for_plugins_in(&data, Some(&mods), &[] as &[&str]).unwrap();
            let pbr_paths = vfs.paths(|k| k.starts_with("textures\\pbr\\"));
            assert_eq!(pbr_paths, ["textures\\pbr\\landscape\\dirt_p.dds"]);
            assert!(!vfs.exists("textures\\pbr"), "linked directory must not be indexed as a file");
            assert_eq!(vfs.read("textures\\pbr\\landscape\\dirt_p.dds").unwrap().unwrap(), b"height-bytes");
        }
        let _ = std::fs::remove_dir(&cycle_link);
        let _ = std::fs::remove_dir(&pbr_link);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A dangling directory link is skipped cleanly without registering a phantom file.
    #[test]
    fn loose_walk_skips_dangling_directory_link() {
        let base = std::env::temp_dir().join(format!("nvf-vfs-dangling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let data = base.join("Data");
        let target = base.join("vanished");
        std::fs::create_dir_all(data.join("textures")).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        let link = data.join("textures").join("broken_dir");
        let made = link_dir(&target, &link);
        #[cfg(any(unix, windows))]
        assert!(made, "directory link creation should succeed on unix and windows");
        if made {
            std::fs::remove_dir(&target).unwrap();
            let vfs = Vfs::open(&data, &[]).unwrap();
            assert!(!vfs.exists("textures\\broken_dir"));
            assert!(!vfs.skipped().is_empty(), "dangling link should be recorded in skipped");
        }
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The loose walk as it was before #3127: one folder at a time on one thread, each
    /// file kept as its path relative to the root. The reference the parallel walk must
    /// agree with, file for file and error for error.
    fn walk_reference(root: &Path, dir: &Path, open: &mut Vec<PathBuf>, out: &mut Vec<PathBuf>, skipped: &mut Vec<(String, String)>, skip_top: &[String]) {
        let skip = |skipped: &mut Vec<(String, String)>, p: &Path, e: std::io::Error| skipped.push((p.display().to_string(), e.to_string()));
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => return skip(skipped, dir, e),
        };
        let mut subdirs: Vec<(PathBuf, bool)> = Vec::new();
        for e in rd {
            let e = match e {
                Ok(e) => e,
                Err(err) => {
                    skip(skipped, dir, err);
                    continue;
                }
            };
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => subdirs.push((p, false)),
                Ok(t) if t.is_file() => {
                    if let Ok(rel) = p.strip_prefix(root) {
                        out.push(rel.to_path_buf());
                    }
                }
                Ok(_) => match std::fs::metadata(&p) {
                    Ok(m) if m.is_dir() => subdirs.push((p, true)),
                    Ok(m) if m.is_file() => {
                        if let Ok(rel) = p.strip_prefix(root) {
                            out.push(rel.to_path_buf());
                        }
                    }
                    Ok(_) => {}
                    Err(err) => skip(skipped, &p, err),
                },
                Err(err) => skip(skipped, &p, err),
            }
        }
        for (p, linked) in subdirs {
            if dir == root && p.file_name().is_some_and(|n| skip_top.iter().any(|s| n.eq_ignore_ascii_case(s))) {
                continue;
            }
            let real = match open.last() {
                Some(parent) if !linked => p.file_name().map(|name| parent.join(name)),
                _ => match std::fs::canonicalize(&p) {
                    Ok(r) => Some(r),
                    Err(err) => {
                        skip(skipped, &p, err);
                        continue;
                    }
                },
            };
            if let Some(real) = real {
                if open.contains(&real) {
                    continue;
                }
                open.push(real);
                walk_reference(root, &p, open, out, skipped, skip_top);
                open.pop();
            } else {
                walk_reference(root, &p, open, out, skipped, skip_top);
            }
        }
    }

    /// Per layer, what the one-at-a-time walk found: each file's key, made as the index
    /// made it before #3127, with the file on disk, and what it could not read.
    fn walked_reference(layers: &[(&Path, &[String])]) -> Vec<Walked> {
        layers
            .iter()
            .map(|&(root, skip_top)| {
                let (mut files, mut skipped) = (Vec::new(), Vec::new());
                let mut open: Vec<PathBuf> = std::fs::canonicalize(root).into_iter().collect();
                walk_reference(root, root, &mut open, &mut files, &mut skipped, skip_top);
                let files = files.into_iter().map(|rel| (normalize_cow(&rel.to_string_lossy()).into_owned(), root.join(rel))).collect();
                Walked { files, skipped }
            })
            .collect()
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// The layers walked at once give the same files in the same order, the same errors and
    /// so the same index as the one-at-a-time walk (#3127): several roots, a path in more
    /// than one (the last root wins), names in mixed case, nested folders, an empty root, a
    /// root with folders not entered, folder links and a link cycle. And the same on every
    /// run, whatever order the threads finish in.
    #[test]
    fn layers_walked_at_once_index_as_one_walk_at_a_time() {
        let base = std::env::temp_dir().join(format!("nvf-vfs-parallel-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, a, empty, c, mods) = (base.join("Data"), base.join("A"), base.join("Empty"), base.join("C"), base.join("mods"));
        put(&data, "Textures/Shared.dds", "data");
        put(&data, "Textures/Only_Data.DDS", "data");
        put(&data, "Meshes/Deep/Er/x.nif", "data");
        put(&data, "Sound/fx/a.wav", "data");
        put(&data, "Menus/main/hud.xml", "data");
        put(&data, "Interface/x.dds", "data");
        put(&data, "Credits.txt", "top level");
        put(&a, "textures/shared.DDS", "a");
        put(&a, "textures/only_a.dds", "a");
        put(&a, "Meshes/Deep/er/X.NIF", "a");
        std::fs::create_dir_all(&empty).unwrap();
        put(&c, "TEXTURES/SHARED.dds", "c");
        put(&c, "meshes/c.nif", "c");
        put(&c, "d1/d2/d3/d4/F.txt", "c");
        put(&mods, "ModA/textures/not_entered.dds", "mod folder");
        put(&mods, "textures/Mods_Top.dds", "mods");
        // Two names that differ only in case, where the file system keeps both: the later
        // in the walk wins, as before.
        #[cfg(unix)]
        {
            put(&a, "Textures/Only_A.dds", "a upper");
            put(&a, "Meshes/Deep/ER/X.nif", "a upper");
        }
        // A linked folder is walked, and a link back up is not followed round.
        let (linked, cycle) = (c.join("TEXTURES").join("linked"), c.join("d1").join("loop"));
        let _ = link_dir(&a.join("Meshes"), &linked) && link_dir(&c, &cycle);

        let skip_mods = ["ModA".to_string()];
        let none: &[String] = &[];
        let layers: [(&Path, &[String]); 5] =
            [(data.as_path(), none), (a.as_path(), none), (empty.as_path(), none), (c.as_path(), none), (mods.as_path(), skip_mods.as_slice())];
        let reference = walked_reference(&layers);
        let first = walk_layers(&layers);
        assert_eq!(first.len(), layers.len());
        for (walked, one_at_a_time) in first.iter().zip(&reference) {
            assert_eq!(walked.files, one_at_a_time.files);
            assert_eq!(walked.skipped, one_at_a_time.skipped);
        }
        assert!(first[2].files.is_empty() && first[2].skipped.is_empty(), "the empty root finds nothing");
        assert!(!first[4].files.iter().any(|(k, _)| k.contains("not_entered")), "a mod folder is not entered from the mods folder");
        for _ in 0..8 {
            let again = walk_layers(&layers);
            for (w, f) in again.iter().zip(&first) {
                assert_eq!(w.files, f.files);
                assert_eq!(w.skipped, f.skipped);
            }
        }

        // The mounted index is the one the walks taken one after another give.
        let mut expected: HashMap<String, PathBuf> = HashMap::new();
        let mut expected_skipped = Vec::new();
        for one_at_a_time in &reference[..4] {
            expected.extend(one_at_a_time.files.iter().filter(|(k, _)| k.contains('\\')).cloned());
            expected_skipped.extend(one_at_a_time.skipped.iter().cloned());
        }
        let roots = [a.clone(), empty.clone(), c.clone()];
        for _ in 0..4 {
            let vfs = Vfs::open_for_plugins_layered(&data, &roots, &[] as &[&str]).unwrap();
            assert_eq!(vfs.loose, expected);
            assert_eq!(vfs.skipped, expected_skipped);
            assert_eq!(vfs.loose_roots(), [data.clone(), a.clone(), empty.clone(), c.clone()].as_slice());
            assert!(vfs.index.len() == expected.len() && vfs.index.values().all(|l| matches!(l, Location::Loose)));
            assert_eq!(vfs.read("textures/shared.dds").unwrap().unwrap(), b"c");
            assert_eq!(vfs.read("meshes/deep/er/x.nif").unwrap().unwrap(), std::fs::read(&expected["meshes\\deep\\er\\x.nif"]).unwrap());
            assert_eq!(vfs.read("textures/only_data.dds").unwrap().unwrap(), b"data");
            assert_eq!(vfs.read("d1/d2/d3/d4/f.txt").unwrap().unwrap(), b"c");
            assert!(!vfs.exists("credits.txt"));
        }
        let _ = std::fs::remove_dir(&cycle);
        let _ = std::fs::remove_dir(&linked);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Each archive file's key is its stored path normalised, built once per file from
    /// the folder's prefix (#3127): mixed case, a doubled separator in a folder name and
    /// names outside ASCII (Windows-1252 bytes, the default code page) as before.
    #[test]
    fn archive_keys_are_the_stored_paths_normalised() {
        use fnv_bsa::{encode_block, flags, write_archive, WriteFile, WriteFolder};
        let dir = std::env::temp_dir().join(format!("nvf-vfs-archive-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &[u8]| WriteFile { name: name.to_vec(), size_flag_bits: 0, data: encode_block(b"x", false, None) };
        let folders = [
            WriteFolder { name: b"Meshes\\Mixed\\Case".to_vec(), files: vec![file(b"Upper.NIF"), file(b"lower.nif")] },
            WriteFolder { name: b"textures\\\\double".to_vec(), files: vec![file(b"A.dds")] },
            WriteFolder { name: b"sound\\fx\xC9t\xE9".to_vec(), files: vec![file(b"\xC9cho.WAV")] },
        ];
        let mut bytes = Vec::new();
        write_archive(&mut bytes, flags::DIR_NAMES | flags::FILE_NAMES, 0x1, 0, &folders).unwrap();
        std::fs::write(dir.join("Keys.bsa"), &bytes).unwrap();
        let vfs = Vfs::open(&dir, &["Keys.bsa".to_string()]).unwrap();
        let mut expected = vec![
            "meshes\\mixed\\case\\upper.nif".to_string(),
            "meshes\\mixed\\case\\lower.nif".into(),
            "textures\\double\\a.dds".into(),
            "sound\\fx\u{c9}t\u{e9}\\\u{c9}cho.wav".into(),
        ];
        expected.sort();
        assert_eq!(vfs.paths(|_| true), expected);
        // Each key points at its own record, as the entries' paths did.
        let archive = Archive::open(dir.join("Keys.bsa")).unwrap();
        for e in archive.entries() {
            let at = vfs.index[&normalize(&e.path())];
            assert!(matches!(at, Location::Archive { archive: 0, folder, file } if (folder, file) == (e.folder_index, e.file_index)));
        }
        drop(archive);
        drop(vfs);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod at_most_tests;
#[cfg(test)]
mod hash_only_tests;
#[cfg(test)]
mod own_loose_tests;
