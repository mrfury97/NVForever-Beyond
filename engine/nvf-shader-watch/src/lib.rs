//! [documented] Source-only shader refresh. Poll registered paths on a worker so
//! render updates never wait for filesystem access. No dependency on the game.
use std::{
    collections::HashMap,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, SystemTime},
};

/// Only the project's own assets. Vendored shaders can have runtime patches
/// which must never be overwritten with the unpatched files on disk.
fn relative(asset: &str) -> Option<PathBuf> {
    let name = asset.replace('\\', "/");
    let name = name.strip_prefix("embedded://").unwrap_or(&name);
    let name = name.strip_prefix("engine/").unwrap_or(name);
    let (package, path) = name.split_once('/')?;
    let package = match package {
        "nvforever" => "nvforever",
        "nvf_assets" | "nvf-assets" => "nvf-assets",
        "nvf_play" | "nvf-play" => "nvf-play",
        _ => return None,
    };
    let path = Path::new(path.strip_prefix("src/").unwrap_or(path));
    if !matches!(path.extension()?.to_str()?, "wesl" | "wgsl")
        || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(Path::new(package).join("src").join(path))
}

#[derive(Default)]
struct FileState {
    seen: Option<(SystemTime, u64)>,
    pending: bool,
}

impl FileState {
    fn poll(&mut self, root: &Path, path: &Path) -> Option<String> {
        let meta = path.metadata().ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        if self.seen != Some(stamp) {
            self.seen = Some(stamp);
            self.pending = true;
            return None;
        }
        // Editors can truncate or atomically replace a file. Wait for two
        // identical observations, and retry transient read failures.
        if !self.pending || stamp.1 == 0 || !meta.is_file() {
            return None;
        }
        let file = path.canonicalize().ok()?;
        if !file.starts_with(root) {
            return None;
        }
        let text = fs::read_to_string(file).ok()?;
        if text.len() as u64 != stamp.1 || text.trim().is_empty() {
            return None;
        }
        self.pending = false;
        Some(text)
    }
}

pub struct Watch {
    requests: mpsc::Sender<String>,
    changes: Mutex<mpsc::Receiver<(String, String)>>,
}

impl Watch {
    pub fn new(root: &Path) -> io::Result<Self> {
        let root = root.canonicalize()?;
        let (requests, incoming) = mpsc::channel::<String>();
        let (send, changes) = mpsc::sync_channel(32);
        thread::Builder::new()
            .name("nvf-shader-watch".into())
            .spawn(move || {
                let mut files = HashMap::<String, (PathBuf, FileState)>::new();
                loop {
                    match incoming.recv_timeout(Duration::from_millis(250)) {
                        Ok(asset) => {
                            if let Some(path) = relative(&asset) {
                                files.insert(asset, (root.join(path), FileState::default()));
                            }
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    for (asset, (path, state)) in &mut files {
                        if let Some(text) = state.poll(&root, path) {
                            if send.send((asset.clone(), text)).is_err() {
                                return;
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            requests,
            changes: Mutex::new(changes),
        })
    }

    pub fn track(&self, asset: &str) {
        let _ = self.requests.send(asset.to_owned());
    }

    pub fn next_change(&self) -> Option<(String, String)> {
        self.changes.lock().ok()?.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_render_sources() {
        for path in [
            "embedded://nvf_assets/a.wesl",
            "nvf-assets/src/a.wesl",
            r"engine\nvf-assets\src\a.wesl",
        ] {
            assert_eq!(relative(path).unwrap(), Path::new("nvf-assets/src/a.wesl"));
        }
        for path in [
            "embedded://bevy_pbr/render/pbr_functions.wesl",
            "nvforever/../x.wgsl",
            "nvforever//x.wgsl",
            "nvforever/main.rs",
        ] {
            assert!(relative(path).is_none());
        }
    }

    #[test]
    fn initial_sync_and_stable_saves_only() {
        let dir = std::env::temp_dir().join(format!("nvf-shader-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let root = dir.canonicalize().unwrap();
        let path = root.join("sample.wgsl");
        let mut state = FileState::default();
        let mut poll = || state.poll(&root, &path);
        fs::write(&path, "old").unwrap();
        assert_eq!(poll(), None);
        assert_eq!(poll().as_deref(), Some("old"));
        assert_eq!(poll(), None);
        fs::write(&path, "").unwrap();
        assert_eq!(poll(), None);
        assert_eq!(poll(), None);
        fs::write(&path, "new version").unwrap();
        assert_eq!(poll(), None);
        assert_eq!(poll().as_deref(), Some("new version"));
        assert_eq!(poll(), None);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
