//! Shared archive/folder import helpers (path-traversal checks, safe zip/tar unpacking,
//! mod-root hoisting, and folder-name sanitation) used by both the desktop FOMOD installer
//! and the Android launcher.

use std::io::Read;
use std::path::{Path, PathBuf};

/// How many times its own size an archive may unpack to, in the built-in readers. Mods
/// compress far less than this; an archive bomb compresses far more.
pub const UNPACK_MAX_RATIO: u64 = 100;

/// What one file or folder counts as, at least, against the size limits: about a disk block. An
/// empty file still takes a block and an inode, so a flood of empty entries is not free.
pub const ENTRY_COST: u64 = 4096;

/// The size a file of `len` bytes counts as against the size limits.
pub fn entry_cost(len: u64) -> u64 {
    len.max(ENTRY_COST)
}

/// The most bytes the built-in readers unpack from the archive `src` installs.
pub fn unpack_limit(src: &Path) -> u64 {
    std::fs::metadata(src).map(|m| m.len()).unwrap_or(0).saturating_mul(UNPACK_MAX_RATIO)
}

pub fn too_big() -> String {
    format!("it unpacks to more than {UNPACK_MAX_RATIO} times the archive's size, so it is not unpacked")
}

/// Why a built-in archive reader stopped.
#[derive(Debug, PartialEq)]
pub enum ReadFail {
    /// The file could not be read as that format at all, before any entry: an outside tool
    /// may still read it.
    Unreadable(String),
    /// The archive was read and an entry was refused (it would land outside the folder, is a
    /// link, or is not a file or folder), an entry was broken, or a write failed. Final: no
    /// outside tool gets the archive after this.
    Refused(String),
}

/// A reader that gives at most `left` bytes. Past that it fails and sets `hit`.
pub struct Capped<R> {
    pub inner: R,
    pub left: u64,
    pub hit: std::rc::Rc<std::cell::Cell<bool>>,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            let mut one = [0u8; 1];
            if self.inner.read(&mut one)? == 0 {
                return Ok(0);
            }
            self.hit.set(true);
            return Err(std::io::Error::other("the archive is longer than its limit"));
        }
        let most = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..most])?;
        self.left = self.left.saturating_sub(n as u64);
        Ok(n)
    }
}

pub const DATA_FOLDERS: &[&str] = &[
    "meshes", "textures", "sound", "music", "video", "menus", "interface", "scripts", "facegen", "shaders", "lodsettings", "trees", "materials", "distantlod", "lsdata", "nvse", "config", "uio", "plugins",
];

pub fn is_data_folder(name: &str) -> bool {
    DATA_FOLDERS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub fn is_plugin_or_archive(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".esm") || l.ends_with(".esp") || l.ends_with(".bsa") || l.ends_with(".ba2")
}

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

pub fn loose_name(name: &str) -> bool {
    is_data_folder(name)
}

pub fn is_game_file(name: &str) -> bool {
    is_plugin_or_archive(name)
}

pub fn is_mo2_meta(name: &str) -> bool {
    name.eq_ignore_ascii_case("meta.ini")
}

pub fn has_game_files(root: &Path) -> bool {
    fn walk(dir: &Path, depth: u8) -> bool {
        if depth == 0 || dir.is_symlink() {
            return false;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            if name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__macosx") {
                continue;
            }
            if path.is_dir() {
                if loose_name(name) || walk(&path, depth - 1) {
                    return true;
                }
            } else if path.is_file() && is_game_file(name) {
                return true;
            }
        }
        false
    }
    walk(root, 6)
}

pub fn hoist(dir: &Path) -> PathBuf {
    let mut cur = dir.to_path_buf();
    for _ in 0..6 {
        if has_top_files(&cur) {
            break;
        }
        let kids = subdirs(&cur);
        if kids.len() == 1 {
            cur = kids[0].clone();
            continue;
        }
        let with_plugins: Vec<PathBuf> = kids.iter().filter(|k| dir_has_plugin(k)).cloned().collect();
        if with_plugins.len() == 1 {
            cur = with_plugins[0].clone();
            continue;
        }
        break;
    }
    let data = ci_child(&cur, "Data");
    if let Some(data) = data {
        if data.is_dir() && has_game_files(&data) && !has_top_files(&cur) {
            return data;
        }
    }
    cur
}

/// A plugin the scanner skips (`optional`, and the same names) is copied to the
/// mod folder itself. Otherwise the folder shows in Mod Order and the plugin list stays empty.
pub fn surface_hidden_plugins(dest: &Path) -> Result<(), String> {
    if !fnv_install::plugins::plugins_in_tree(dest).is_empty() {
        return Ok(());
    }
    let mut found = Vec::new();
    walk_every_plugin(dest, 8, &mut found);
    for path in found {
        let Some(name) = path.file_name() else { continue };
        let to = dest.join(name);
        if to == path || to.exists() {
            continue;
        }
        std::fs::copy(&path, &to).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

pub fn dir_has_plugin(dir: &Path) -> bool {
    let mut found = Vec::new();
    walk_every_plugin(dir, 6, &mut found);
    !found.is_empty()
}

pub fn walk_every_plugin(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 || dir.is_symlink() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if name.starts_with('.') || name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__macosx") {
            continue;
        }
        if path.is_dir() {
            walk_every_plugin(&path, depth - 1, out);
        } else if path.is_file() && is_game_file(name) && (name.to_ascii_lowercase().ends_with(".esp") || name.to_ascii_lowercase().ends_with(".esm")) {
            out.push(path);
        }
    }
}

pub fn has_top_files(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if name.starts_with('.') || name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__macosx") {
            continue;
        }
        if path.is_file() && is_game_file(name) {
            return true;
        }
        if path.is_dir() && loose_name(name) {
            return true;
        }
    }
    false
}

pub fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !p.is_symlink())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && !n.eq_ignore_ascii_case("fomod") && !n.eq_ignore_ascii_case("__macosx")))
        .collect()
}

pub fn ci_child(dir: &Path, name: &str) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        if entry.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Some(entry.path());
        }
    }
    None
}

/// A path from an archive or an installer, as plain names under the folder it is joined to.
/// Refused: `..`, a leading `/` or `\` (a root), and any `:` (a drive such as `C:`, or a
/// Windows stream name), so joining it can never leave that folder on any system.
pub fn rel_path(raw: &str) -> Result<PathBuf, String> {
    const LEAVES: &str = "The installer path would leave the archive.";
    if raw.starts_with(['/', '\\']) || raw.contains(':') {
        return Err(LEAVES.into());
    }
    let mut path = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(LEAVES.into());
        }
        path.push(part);
    }
    if !path.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(LEAVES.into());
    }
    Ok(path)
}

/// `dest` joined with `rel` (from [`rel_path`]), its folders made, and checked to be inside
/// `dest` once the folders exist (a link already in `dest` cannot lead it out).
pub fn place_in(dest: &Path, rel: &Path) -> Result<PathBuf, String> {
    const LEAVES: &str = "The installer path would leave the mod folder.";
    if !rel.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(LEAVES.into());
    }
    let to = dest.join(rel);
    let parent = to.parent().unwrap_or(dest);
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let dest_c = dest.canonicalize().map_err(|e| format!("{}: {e}", dest.display()))?;
    let parent_c = parent.canonicalize().map_err(|e| format!("{}: {e}", parent.display()))?;
    if !parent_c.starts_with(&dest_c) {
        return Err(LEAVES.into());
    }
    Ok(to)
}

pub fn clean_name(name: &str) -> Result<String, String> {
    let last = name.split(['/', '\\']).rev().find(|s| !s.is_empty()).unwrap_or("");
    // Control characters go too: a line break in a folder name would split its line in the
    // mod list (`mod-order.txt`, a profile's `modlist.txt`).
    let cleaned: String = last.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')).collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() || cleaned.starts_with('.') || cleaned == ".." {
        return Err("That name cannot be used.".into());
    }
    Ok(cleaned)
}

pub fn is_archive(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    const SUFFIXES: &[&str] = &[
        ".zip", ".7z", ".rar", ".fomod", ".tar", ".gz", ".tgz", ".bz2", ".tbz2", ".xz", ".txz", ".cab", ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".taz",
    ];
    if SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return true;
    }
    archive_kind(path).is_some()
}

pub fn archive_stem(src: &Path) -> String {
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("mod");
    let lower = name.to_ascii_lowercase();
    for ext in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if let Some(stripped) = lower.strip_suffix(ext) {
            let stem = &name[..stripped.len()];
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    src.file_stem().and_then(|n| n.to_str()).filter(|s| !s.is_empty()).unwrap_or("mod").to_string()
}

pub fn archive_kind(path: &Path) -> Option<&'static str> {
    let mut buf = [0u8; 8];
    let mut f = std::fs::File::open(path).ok()?;
    let n = f.read(&mut buf).ok()?;
    let b = &buf[..n];
    if b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06") || b.starts_with(b"PK\x07\x08") {
        Some("zip")
    } else if b.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        Some("7z")
    } else if b.starts_with(b"Rar!") {
        Some("rar")
    } else if b.starts_with(&[0x1F, 0x8B]) {
        Some("gz")
    } else if b.starts_with(b"BZh") {
        Some("bz2")
    } else if b.starts_with(&[0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00]) {
        Some("xz")
    } else {
        None
    }
}

pub fn reject_links(root: &Path) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                return Err(format!("{} is a link", path.display()));
            }
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

/// Hooks for built-in archive extraction (desktop passes progress/cancel; mobile uses defaults).
pub trait UnpackHooks {
    fn on_total(&mut self, _total: u64) {}
    fn on_chunk(&mut self, _bytes: u64) {}
    fn check_stop(&self) -> Result<(), String> {
        Ok(())
    }
    fn stopped(&self) -> bool {
        false
    }
    fn stop_message(&self) -> String {
        "Install stopped.".into()
    }
}

#[cfg(any(feature = "mobile", test))]
pub struct NoHooks;
#[cfg(any(feature = "mobile", test))]
impl UnpackHooks for NoHooks {}

fn copy_stream(from: &mut impl Read, out: &mut impl std::io::Write, count: bool, hooks: &mut impl UnpackHooks, remaining: &mut u64) -> Result<u64, ReadFail> {
    let mut buf = vec![0u8; 64 << 10];
    let mut copied: u64 = 0;
    loop {
        if hooks.stopped() {
            return Err(ReadFail::Refused(hooks.stop_message()));
        }
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(copied),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ReadFail::Refused(e.to_string())),
        };
        if (n as u64) > *remaining {
            return Err(ReadFail::Refused(too_big()));
        }
        *remaining -= n as u64;
        out.write_all(&buf[..n]).map_err(|e| ReadFail::Refused(e.to_string()))?;
        copied += n as u64;
        if count {
            hooks.on_chunk(n as u64);
        }
    }
}

pub fn extract_zip_with(archive: &Path, dest: &Path, limit: u64, hooks: &mut impl UnpackHooks) -> Result<(), ReadFail> {
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", archive.display());
    let refused = |e: &dyn std::fmt::Display| ReadFail::Refused(bad(e));
    let f = std::fs::File::open(archive).map_err(|e| ReadFail::Unreadable(bad(&e)))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| ReadFail::Unreadable(bad(&e)))?;
    let mut decodable = true;
    let mut declared: u64 = 0;
    let mut declared_raw: u64 = 0;
    for i in 0..z.len() {
        let entry = z.by_index_raw(i).map_err(|e| refused(&e))?;
        let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        if entry.enclosed_name().is_none() {
            return Err(refused(&format!("entry {name} would land outside the folder")));
        }
        if entry.is_symlink() {
            return Err(refused(&format!("entry {name} is a link")));
        }
        if let Err(e) = rel_path(&name) {
            return Err(refused(&format!("entry {name}: {e}")));
        }
        if entry.encrypted() || !matches!(entry.compression(), zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated) {
            decodable = false;
        }
        declared = declared.saturating_add(entry_cost(entry.size()));
        declared_raw = declared_raw.saturating_add(entry.size());
    }
    if declared > limit {
        return Err(refused(&too_big()));
    }
    if !decodable {
        return Err(ReadFail::Unreadable(bad(&"an entry is encrypted or packed in a way this reader does not decode")));
    }
    std::fs::create_dir_all(dest).map_err(|e| ReadFail::Refused(format!("{}: {e}", dest.display())))?;
    hooks.on_total(declared_raw);
    let mut remaining = limit;
    for i in 0..z.len() {
        hooks.check_stop().map_err(ReadFail::Refused)?;
        let mut entry = z.by_index(i).map_err(|e| refused(&e))?;
        let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        let Some(rel) = entry.enclosed_name() else {
            return Err(refused(&format!("entry {name} would land outside the folder")));
        };
        if entry.is_symlink() {
            return Err(refused(&format!("entry {name} is a link")));
        }
        let to = place_in(dest, &rel).map_err(|e| refused(&format!("entry {name}: {e}")))?;
        if entry.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| ReadFail::Refused(format!("{}: {e}", to.display())))?;
            continue;
        }
        let mut out = std::fs::File::create(&to).map_err(|e| ReadFail::Refused(format!("{}: {e}", to.display())))?;
        copy_stream(&mut entry, &mut out, true, hooks, &mut remaining).map_err(|err| match err {
            ReadFail::Refused(msg) if hooks.stopped() => ReadFail::Refused(msg),
            ReadFail::Refused(msg) => refused(&msg),
            other => other,
        })?;
    }
    Ok(())
}

pub fn unpack_tar_with<R: Read>(
    reader: R,
    dest: &Path,
    limit: u64,
    bad: &impl Fn(&dyn std::fmt::Display) -> String,
    hooks: &mut impl UnpackHooks,
) -> Result<(), ReadFail> {
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let capped = Capped { inner: reader, left: limit.saturating_mul(2).saturating_add(1 << 20), hit: hit.clone() };
    let mut archive = tar::Archive::new(capped);
    let mut read_one = false;
    let mut total: u64 = 0;
    let fail = |read_one: bool, e: String| {
        if hit.get() {
            ReadFail::Refused(bad(&too_big()))
        } else if read_one {
            ReadFail::Refused(e)
        } else {
            ReadFail::Unreadable(e)
        }
    };
    let mut remaining = limit;
    for entry in archive.entries().map_err(|e| fail(false, bad(&e)))? {
        hooks.check_stop().map_err(ReadFail::Refused)?;
        let mut entry = entry.map_err(|e| fail(read_one, bad(&e)))?;
        read_one = true;
        let path = entry.path().map_err(|e| ReadFail::Refused(bad(&e)))?.into_owned();
        let rel = rel_path(&path.to_string_lossy()).map_err(|e| ReadFail::Refused(bad(&e)))?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(ReadFail::Refused(bad(&format!("entry {} is not a file or folder", path.display()))));
        }
        if rel.as_os_str().is_empty() {
            if kind.is_dir() {
                continue;
            }
            return Err(ReadFail::Refused(bad(&format!("entry {} has no name", path.display()))));
        }
        total = total.saturating_add(entry_cost(entry.size()));
        if total > limit {
            return Err(ReadFail::Refused(bad(&too_big())));
        }
        let to = place_in(dest, &rel).map_err(|e| ReadFail::Refused(bad(&e)))?;
        let wrote = |e: String| fail(true, format!("{}: {e}", to.display()));
        if kind.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| wrote(e.to_string()))?;
        } else {
            let mut out = std::fs::File::create(&to).map_err(|e| wrote(e.to_string()))?;
            copy_stream(&mut entry, &mut out, false, hooks, &mut remaining).map_err(|err| match err {
                ReadFail::Refused(msg) if hooks.stopped() => ReadFail::Refused(msg),
                ReadFail::Refused(msg) => wrote(msg),
                other => other,
            })?;
        }
    }
    Ok(())
}
