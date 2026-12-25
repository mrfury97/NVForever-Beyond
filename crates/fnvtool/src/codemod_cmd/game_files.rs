//! A code mod that is shared must not carry the game's own files (#8191). Files are
//! compared by content, the size first and then SHA-256, with the files inside the official
//! archives, with those archives as whole files, and with the game's own loose files (#8661).

use super::{package, relative_names, AnchoredDir, Config, GameInstall, Path, PathBuf};
use anyhow::{bail, ensure, Context, Result};
use fnv_bsa::{Archive, FileRecord};
use fnv_install::{child_ci, EngineHome};
use fnv_util::sha256;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

/// The add-ons' archives. With `DEFAULT_ARCHIVE_LIST` and `Update.bsa` these are the game's
/// own; no other archive is compared, so a modder's installed `.bsa` never refuses a file.
/// [observed: the .bsa names in the Data folder of a full Steam install, 2026-12-15, without
/// Fallout - Invalidation.bsa]
const ADDON_ARCHIVES: [&str; 14] = [
    "DeadMoney - Main.bsa",
    "DeadMoney - Sounds.bsa",
    "HonestHearts - Main.bsa",
    "HonestHearts - Sounds.bsa",
    "OldWorldBlues - Main.bsa",
    "OldWorldBlues - Sounds.bsa",
    "LonesomeRoad - Main.bsa",
    "LonesomeRoad - Sounds.bsa",
    "GunRunnersArsenal - Main.bsa",
    "GunRunnersArsenal - Sounds.bsa",
    "ClassicPack - Main.bsa",
    "MercenaryPack - Main.bsa",
    "TribalPack - Main.bsa",
    "CaravanPack - Main.bsa",
];

/// The game's own loose files, as (folder under `Data`, extension, whether deeper folders are
/// walked too). Only these places are looked at, so a modder's loose files elsewhere in `Data`
/// never refuse a file. [observed: docs/spec-notes/layer0-install.md, "247 loose MP3 files: 199
/// under `Data\Music\`, 48 radio songs under `Data\Sound\songs\`" and "`Data\Shaders\*.sdp`
/// (16 files)"]
const LOOSE_FOLDERS: [(&[&str], &str, bool); 3] = [
    (&["Music"], "mp3", true),
    (&["Sound", "songs"], "mp3", true),
    (&["Shaders"], "sdp", false),
];

/// The intro film, the one film of the game's `Data\Video`. [observed:
/// docs/spec-notes/bink-films.md, "The owner's `Data\Video` holds only `FNVIntro.bik`"]
const INTRO_FILM: [&str; 2] = ["Video", "FNVIntro.bik"];

/// Files smaller than this are never compared: a short file of the mod's own (a line of text,
/// a tiny table) could hold the same bytes as one of the game's by chance. [design, #8661]
pub(super) const MIN_COMPARED_SIZE: u64 = 128;

/// The game to compare with: its `Data` folder, the official archives in it and the game's own
/// loose files there (with the official masters), each with its path under `Data`.
pub(super) struct Game {
    data: PathBuf,
    archives: Vec<PathBuf>,
    loose: Vec<(String, PathBuf)>,
}

/// `path` when it names a regular file (a link to one too).
fn regular(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

/// The files with extension `ext` (any case) in `folder`, and in its subfolders when `deep`,
/// added to `out` under `label`/name. What is not a regular file or a folder is passed over.
/// A link to a folder is not followed, so a link that loops back cannot recurse for ever
/// (peer review on #8747); a link to a file is still read.
fn loose_in(
    folder: &Path,
    label: &str,
    ext: &str,
    deep: bool,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    let entries =
        std::fs::read_dir(folder).with_context(|| format!("cannot list {}", folder.display()))?;
    let mut entries: Vec<_> = entries
        .collect::<io::Result<_>>()
        .with_context(|| format!("cannot list {}", folder.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let below = format!("{label}/{name}");
        let kind = entry
            .file_type()
            .with_context(|| format!("cannot read {}", path.display()))?;
        if kind.is_dir() {
            if deep {
                loose_in(&path, &below, ext, deep, out)?;
            }
        } else if path.is_file()
            && path
                .extension()
                .is_some_and(|found| found.eq_ignore_ascii_case(ext))
        {
            out.push((below, path));
        }
    }
    Ok(())
}

/// The game's own loose files in `data`: the official masters, the intro film, and the files of
/// [`LOOSE_FOLDERS`], each with its path under `Data`.
fn loose_at(data: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut loose = Vec::new();
    for name in fnv_vfs::DEFAULT_PLUGINS {
        if let Some(path) = child_ci(data, name).and_then(regular) {
            loose.push((name.to_string(), path));
        }
    }
    if let Some(path) = child_ci(data, INTRO_FILM[0])
        .and_then(|video| child_ci(&video, INTRO_FILM[1]))
        .and_then(regular)
    {
        loose.push((INTRO_FILM.join("/"), path));
    }
    for (folders, ext, deep) in LOOSE_FOLDERS {
        let mut folder = data.to_path_buf();
        let mut label = Vec::new();
        for name in folders {
            match child_ci(&folder, name) {
                Some(found) => folder = found,
                None => break,
            }
            label.push(*name);
        }
        if label.len() == folders.len() && folder.is_dir() {
            loose_in(&folder, &label.join("/"), ext, deep, &mut loose)?;
        }
    }
    Ok(loose)
}

/// The official archives in `install`'s `Data` folder, or `None` when it holds none of them.
/// An official name that is absent is a DLC that is not owned; one that is present but is not
/// a regular file (a folder, or a link that does not resolve) is an error, never left out.
fn game_at(install: &GameInstall) -> Result<Option<Game>> {
    let mut archives = Vec::new();
    for name in fnv_vfs::DEFAULT_ARCHIVE_LIST
        .iter()
        .chain(&["Update.bsa"])
        .chain(&ADDON_ARCHIVES)
    {
        match child_ci(&install.data, name) {
            None => {}
            Some(path) if path.is_file() => archives.push(path),
            Some(path) => bail!("{} is not a readable archive file", path.display()),
        }
    }
    if archives.is_empty() {
        return Ok(None);
    }
    Ok(Some(Game {
        data: install.data.clone(),
        loose: loose_at(&install.data)?,
        archives,
    }))
}

/// The game from `--data`, else `NVFOREVER_DATA` (`env`), else the path in the home's
/// `NVForever.ini`. An unusable `--data` is an error, and so is an official archive that is not
/// a regular file. A candidate from the environment or the INI that is not a game folder, or
/// holds none of the archives, is passed over.
pub(super) fn find(
    data: Option<&Path>,
    env: Option<&OsStr>,
    home: Option<&EngineHome>,
) -> Result<Option<Game>> {
    if let Some(path) = data {
        let install =
            GameInstall::open(path).with_context(|| format!("--data {}", path.display()))?;
        let game = game_at(&install).with_context(|| format!("--data {}", path.display()))?;
        return game
            .with_context(|| {
                format!(
                    "--data {}: {} holds none of the game's archives",
                    path.display(),
                    install.data.display()
                )
            })
            .map(Some);
    }
    let env = env.filter(|value| !value.is_empty()).map(PathBuf::from);
    let ini = home.and_then(|home| Config::load(home).ok()?.game_dir);
    for path in env.into_iter().chain(ini) {
        let Ok(install) = GameInstall::open(&path) else {
            continue;
        };
        let game = game_at(&install).with_context(|| format!("the game at {}", path.display()))?;
        if game.is_some() {
            return Ok(game);
        }
    }
    Ok(None)
}

/// The entry's size when it is one of `wanted`'s. Only the few bytes that say the size are
/// read: none, the embedded name's length, or the size declared before a compressed stream
/// (docs/spec-notes/bsa.md).
fn wanted_size<T>(
    file: &mut File,
    archive: &Archive,
    record: &FileRecord,
    wanted: &BTreeMap<u64, T>,
) -> io::Result<Option<u64>> {
    let stored = u64::from(record.stored_size());
    let compressed = archive.is_compressed(record);
    let embedded = archive.embeds_names();
    // An embedded name takes 1 to 256 bytes of an uncompressed block.
    if !compressed {
        let least = stored.saturating_sub(if embedded { 256 } else { 0 });
        if wanted.range(least..=stored).next().is_none() {
            return Ok(None);
        }
    }
    let mut name = 0;
    if embedded {
        file.seek(SeekFrom::Start(record.offset.into()))?;
        let mut length = [0];
        file.read_exact(&mut length)?;
        name = 1 + u64::from(length[0]);
    }
    let short = || io::Error::new(io::ErrorKind::InvalidData, "a file's block is too short");
    let body = stored.checked_sub(name).ok_or_else(short)?;
    let size = if compressed {
        if body < 4 {
            return Err(short());
        }
        file.seek(SeekFrom::Start(u64::from(record.offset) + name))?;
        let mut size = [0; 4];
        file.read_exact(&mut size)?;
        u32::from_le_bytes(size).into()
    } else {
        body
    };
    Ok(wanted.contains_key(&size).then_some(size))
}

/// The SHA-256 of the file at `path`, read in pieces.
fn file_digest(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut stream = sha256::Stream::new();
    let mut piece = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut piece)?;
        if read == 0 {
            return Ok(stream.finish());
        }
        stream.update(&piece[..read]);
    }
}

/// Refuse `files` (name and size; `read` gives a file's bytes) when any of them is a file of
/// the game's archives, one of those archives whole, or one of the game's own loose files.
/// Files under [`MIN_COMPARED_SIZE`] are not compared. What was compared is returned.
pub(super) fn compare(
    game: Option<&Game>,
    files: &[(String, u64)],
    mut read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<Value> {
    let Some(game) = game else {
        return Ok(json!("game files not checked"));
    };
    let mut wanted: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, (_, size)) in files.iter().enumerate() {
        if *size >= MIN_COMPARED_SIZE {
            wanted.entry(*size).or_default().push(index);
        }
    }
    let mut digests = HashMap::new();
    let mut own_digest = |index: usize| -> Result<[u8; 32]> {
        if let Some(own) = digests.get(&index) {
            return Ok(*own);
        }
        let own = sha256::digest(&read(index)?);
        digests.insert(index, own);
        Ok(own)
    };
    let mut found = BTreeSet::new();
    let mut matches = Vec::new();
    for path in &game.archives {
        let archive_name = path.file_name().unwrap_or_default().to_string_lossy();
        let unreadable = || format!("cannot read the game archive {}", path.display());
        let mut archive = Archive::open(path).with_context(unreadable)?;
        archive.check_tables().with_context(unreadable)?;
        let mut file = File::open(path).with_context(unreadable)?;
        let entries: Vec<(String, FileRecord)> = archive
            .entries()
            .map(|entry| (entry.path(), entry.record.clone()))
            .collect();
        for (entry, record) in entries {
            let Some(size) =
                wanted_size(&mut file, &archive, &record, &wanted).with_context(unreadable)?
            else {
                continue;
            };
            let digest = sha256::digest(&archive.extract(&record).with_context(unreadable)?);
            for &index in &wanted[&size] {
                let own = own_digest(index)?;
                // One line for a file and an archive, however many copies the archive has.
                if own == digest && found.insert((index, path)) {
                    matches.push(format!("  {}: {entry} in {archive_name}", files[index].0));
                }
            }
        }
    }
    // The archives themselves and the loose files, as whole files.
    let archives = game.archives.iter().map(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        (name.into_owned(), path.clone())
    });
    for (label, path) in archives.chain(game.loose.iter().cloned()) {
        let unreadable = || format!("cannot read the game file {}", path.display());
        let size = std::fs::metadata(&path).with_context(unreadable)?.len();
        let Some(indices) = wanted.get(&size) else {
            continue;
        };
        let digest = file_digest(&path).with_context(unreadable)?;
        for &index in indices {
            let own = own_digest(index)?;
            if own == digest {
                matches.push(format!(
                    "  {}: {label} in the game's Data folder",
                    files[index].0
                ));
            }
        }
    }
    matches.sort();
    let (these, them) = if matches.len() == 1 {
        ("this file is", "it")
    } else {
        ("these files are", "them")
    };
    ensure!(
        matches.is_empty(),
        "{these} the game's own:\n{}\nreplace {them} with your own, or use a built-in shape",
        matches.join("\n")
    );
    Ok(json!({
        "data": game.data,
        "archives_compared": game.archives.len(),
        "loose_files_compared": game.loose.len(),
    }))
}

/// [`compare`] over every file of `folder`, apart from its own `target/` and `.git/`. Deeper
/// ones are walked too: `package` packs `assets/target/`.
pub(super) fn folder_files(folder: &Path, game: Option<&Game>) -> Result<Value> {
    if game.is_none() {
        return compare(None, &[], |_| Ok(Vec::new()));
    }
    let root = AnchoredDir::open(&folder.canonicalize()?)?;
    let mut paths = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(folder) = pending.pop() {
        let top = folder.as_os_str().is_empty();
        let mut visit = |name: std::ffi::OsString, is_dir| {
            if is_dir {
                if !(top && package::skipped(&name)) {
                    pending.push(folder.join(name));
                }
            } else {
                paths.push(folder.join(name));
            }
            Ok(())
        };
        if top {
            root.visit_entries(&mut visit)?;
        } else {
            root.walk(&relative_names(&folder)?, false)
                .and_then(|dir| dir.visit_entries(&mut visit))
                .with_context(|| folder.display().to_string())?;
        }
    }
    paths.sort();
    let mut files = Vec::new();
    for path in &paths {
        let (_, metadata) = root
            .open_relative_file(path)
            .with_context(|| path.display().to_string())?;
        files.push((package::slash_path(path), metadata.len()));
    }
    compare(game, &files, |index| {
        package::read(&root, &paths[index], files[index].1 as usize)
            .with_context(|| paths[index].display().to_string())
    })
}

#[cfg(test)]
#[path = "game_files_tests.rs"]
pub(super) mod tests;
