use super::{game_files, guard_write, relative_names, AnchoredDir, Manifest, Path, PathBuf};
use anyhow::{bail, ensure, Context, Result};
use fnv_codemod::{
    read_bounded_handle, read_script_files, Runtime, MAX_COMPONENT_BYTES, MAX_MANIFEST_BYTES,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io::{self, Write};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 32;

pub(super) fn read(root: &AnchoredDir, relative: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let (file, metadata) = root.open_relative_file(relative)?;
    read_bounded_handle(file, metadata, limit)
}

fn entry_name(path: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for part in relative_names(path)? {
        let part = part.to_str().context("package names must be UTF-8")?;
        let stem = part.split('.').next().unwrap().to_ascii_lowercase();
        let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
            || ["com", "lpt"].iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|suffix| {
                    matches!(
                        suffix,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            });
        ensure!(
            !device
                && !part.ends_with([' ', '.'])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:<>\"|?*".contains(c)),
            "unsafe ZIP member name {part:?}"
        );
        parts.push(part);
    }
    Ok(parts.join("/"))
}

pub(super) fn skipped(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case("target") || name.eq_ignore_ascii_case(".git")
}

fn asset_excluded(name: &OsStr, is_dir: bool) -> bool {
    #[cfg(unix)]
    let hidden = {
        use std::os::unix::ffi::OsStrExt;
        name.as_bytes().first() == Some(&b'.')
    };
    #[cfg(not(unix))]
    let hidden = name.to_str().is_some_and(|s| s.starts_with('.'));
    if hidden {
        return true;
    }
    let Some(name) = name.to_str() else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "thumbs.db" | "ehthumbs.db" | "desktop.ini") {
        return true;
    }
    if is_dir {
        return false;
    }
    lower
        .rsplit_once('.')
        .is_some_and(|(_, ext)| matches!(ext, "blend" | "blend1" | "psd" | "bak"))
}

pub(super) fn slash_path(path: &Path) -> String {
    match relative_names(path) {
        Ok(names) => names
            .iter()
            .map(|name| name.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string_lossy().replace('\\', "/"),
    }
}

fn format_largest(sized: &mut [(String, u64)]) -> String {
    sized.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    sized
        .iter()
        .take(10)
        .map(|(name, size)| format!("{name} ({size} bytes)"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn largest_known(root: &AnchoredDir, files: &[PathBuf]) -> String {
    let mut sized: Vec<(String, u64)> = files
        .iter()
        .filter_map(|path| {
            let (_, metadata) = root.open_relative_file(path).ok()?;
            Some((slash_path(path), metadata.len()))
        })
        .collect();
    format_largest(&mut sized)
}

fn list_tree(root: &AnchoredDir, top: &str, assets: bool) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut pending = vec![PathBuf::from(top)];
    let mut files = Vec::new();
    let mut skipped_files = Vec::new();
    let mut visited = 0;
    while let Some(path) = pending.pop() {
        let names = relative_names(&path)?;
        ensure!(
            names.len() <= MAX_DEPTH,
            "{top} directory nesting exceeds {MAX_DEPTH}"
        );
        let dir = match root.walk(&names, false) {
            Ok(dir) => dir,
            Err(e) if path == Path::new(top) && e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| path.display().to_string()),
        };
        dir.visit_entries(|name, is_dir| {
            let excluded = if assets {
                asset_excluded(&name, is_dir)
            } else {
                skipped(&name)
            };
            if excluded {
                if assets {
                    skipped_files.push(path.join(&name));
                }
                return Ok(());
            }
            visited += 1;
            if visited > MAX_ENTRIES {
                return Err(io::Error::other(format!(
                    "too many {top} entries; largest files: {}",
                    largest_known(root, &files)
                )));
            }
            if is_dir {
                pending.push(path.join(name));
            } else {
                files.push(path.join(name));
            }
            Ok(())
        })?;
    }
    Ok((files, skipped_files))
}

pub(super) fn package(
    folder: &Path,
    out: Option<&Path>,
    game: Option<&game_files::Game>,
) -> Result<Value> {
    let folder = folder.canonicalize()?;
    let root = AnchoredDir::open(&folder)?;
    let manifest_path = Path::new("codemod.toml");
    let manifest_bytes = read(&root, manifest_path, MAX_MANIFEST_BYTES)?;
    let manifest = Manifest::parse(std::str::from_utf8(&manifest_bytes)?)?;
    let out = match out {
        Some(out) => std::path::absolute(out)?,
        None => folder
            .parent()
            .context("package root has no parent for ZIP output")?
            .join(format!("{}.zip", manifest.id)),
    };
    let leaf = out
        .file_name()
        .context("ZIP output must name a file")?
        .to_owned();
    let parent = out
        .parent()
        .context("ZIP output has no parent")?
        .canonicalize()?;
    let out = parent.join(&leaf);
    ensure!(
        !out.starts_with(&folder),
        "ZIP output must be outside the package input tree"
    );
    match out.canonicalize() {
        Ok(existing) => ensure!(
            !existing.starts_with(&folder),
            "ZIP output must be outside the package input tree"
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("resolve ZIP output"),
    }
    guard_write(&out, None)?;

    let mut entries = BTreeMap::from([(entry_name(manifest_path)?, manifest_bytes)]);
    match manifest.runtime {
        Runtime::Wasm => {
            let component = Path::new(&manifest.component);
            ensure!(
                !relative_names(component)?.into_iter().any(skipped),
                "package component must be a .wasm outside target/ and .git/"
            );
            entries.insert(
                entry_name(component)?,
                read(&root, component, MAX_COMPONENT_BYTES)?,
            );
        }
        Runtime::ScriptHost | Runtime::Luau => {
            for (path, bytes) in read_script_files(&root, &manifest)? {
                entries.insert(entry_name(Path::new(&path))?, bytes);
            }
        }
    }
    let config = Path::new("config.toml");
    match read(&root, config, MAX_MANIFEST_BYTES) {
        Ok(bytes) => {
            entries.insert(entry_name(config)?, bytes);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("read config.toml"),
    }
    let (ui_files, _) = list_tree(&root, "ui", false)?;
    let (asset_files, skipped_assets) = list_tree(&root, "assets", true)?;
    let mut members: Vec<(String, PathBuf)> = Vec::new();
    for member in ui_files.into_iter().chain(asset_files) {
        let name = entry_name(&member)?;
        if entries.contains_key(&name) {
            continue;
        }
        members.push((name, member));
    }
    let mut sized: Vec<(String, u64)> = entries
        .iter()
        .map(|(name, bytes)| (name.clone(), bytes.len() as u64))
        .collect();
    for (name, member) in &members {
        let (_, metadata) = root
            .open_relative_file(member)
            .with_context(|| member.display().to_string())?;
        sized.push((name.clone(), metadata.len()));
    }
    let total: u64 = sized.iter().map(|(_, size)| *size).sum();
    if total > MAX_PACKAGE_BYTES as u64 {
        bail!(
            "package exceeds {MAX_PACKAGE_BYTES} bytes ({total} bytes); largest files: {}",
            format_largest(&mut sized)
        );
    }
    let mut running = entries.values().map(Vec::len).sum::<usize>();
    for (name, member) in members {
        let bytes = read(&root, &member, MAX_PACKAGE_BYTES - running)
            .with_context(|| member.display().to_string())?;
        running += bytes.len();
        ensure!(
            entries.insert(name, bytes).is_none(),
            "duplicate ZIP member"
        );
    }
    let mut names = BTreeSet::new();
    ensure!(
        entries
            .keys()
            .all(|name| names.insert(name.to_ascii_lowercase())),
        "package contains member names that differ only by case"
    );

    let (sizes, contents): (Vec<_>, Vec<_>) = entries
        .iter()
        .map(|(name, bytes)| ((name.clone(), bytes.len() as u64), bytes))
        .unzip();
    let game_files = game_files::compare(game, &sizes, |index| Ok(contents[index].clone()))?;

    let anchor = AnchoredDir::open(&parent)?;
    let prefix = format!("NVForever/CodeMods/{}/", manifest.id);
    anchor.publish(&leaf, |file| {
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o644);
        for (name, bytes) in &entries {
            zip.start_file(format!("{prefix}{name}"), options)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
        Ok(())
    })?;
    let mut skipped: Vec<String> = skipped_assets.iter().map(|path| slash_path(path)).collect();
    skipped.sort();
    skipped.dedup();
    Ok(
        json!({ "id": manifest.id, "runtime": manifest.runtime, "archive": out, "entries": entries.len(), "skipped": skipped, "game_files": game_files }),
    )
}

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
