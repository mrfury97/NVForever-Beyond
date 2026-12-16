use super::{build, Manifest, Path, PathBuf};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    time::{Duration, SystemTime},
};

type Fingerprint = BTreeMap<PathBuf, (u64, SystemTime)>;

fn fingerprint(folder: &Path) -> Result<Fingerprint> {
    let component = Manifest::read(folder)
        .ok()
        .filter(|m| m.runtime == fnv_codemod::Runtime::Wasm)
        .map(|m| folder.join(m.component));
    let mut files = BTreeMap::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.eq_ignore_ascii_case("target") || name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = entry.path();
            if component.as_ref() == Some(&path)
                || path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let meta = entry.metadata()?;
                files.insert(path, (meta.len(), meta.modified()?));
            }
        }
    }
    Ok(files)
}

fn rebuild(folder: &Path, compile: impl FnOnce(&Path) -> Result<Value>) -> Result<Value> {
    let checked = compile(folder)?;
    // A future engine client can forward this notification to its reload command.
    Ok(json!({ "reload": { "id": checked["id"], "folder": folder }, "check": checked }))
}

pub(super) fn watch(folder: &Path, once: bool) -> Result<Value> {
    let folder = folder.canonicalize()?;
    if once {
        return rebuild(&folder, build);
    }
    let mut previous = None;
    loop {
        let current = fingerprint(&folder)?;
        if previous.as_ref() != Some(&current) {
            previous = Some(current);
            match rebuild(&folder, build) {
                Ok(notification) => eprintln!("{notification}"),
                Err(err) => eprintln!("codemod watch: {err:#}"),
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
