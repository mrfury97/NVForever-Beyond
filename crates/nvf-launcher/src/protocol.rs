//! Desktop Add Source links (#8454). Only the browser can commit a source.
use crate::codemods;
use std::{
    ffi::OsString,
    fs::{self, File},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) fn channel_args(mut args: impl Iterator<Item = OsString>) -> Vec<OsString> {
    let mut out = vec![crate::channel::HANDOFF_ARG.into()];
    while let Some(arg) = args.next() {
        if arg == "--add-source" {
            out.push(arg);
            out.extend(args.next());
        }
    }
    out
}

pub struct Inbox {
    _lock: File,
    dir: PathBuf,
    next: Instant,
}

pub enum Startup {
    Forwarded,
    Open(Option<Inbox>),
}
use Startup::{Forwarded, Open};
pub fn start() -> Startup {
    if !cfg!(test) {
        let _ = std::thread::Builder::new().spawn(|| {
            if let Ok(exe) = std::env::current_exe() {
                if !exe.starts_with(std::env::temp_dir())
                    && !exe.components().any(|c| c.as_os_str() == "deps")
                    && exe.file_name() == Some(crate::update::launcher_exe().as_ref())
                {
                    if let Some(path) = exe.to_str() {
                        register(path);
                    }
                }
            }
        });
    }
    let source = codemods::cli_source(std::env::args_os().skip(1)).and_then(Result::ok);
    if let Some(home) = fnv_install::EngineHome::user().filter(codemods::writable_home) {
        return route(&home.root, source.as_deref()).unwrap_or(Open(None));
    }
    Open(None)
}

impl Drop for Inbox {
    fn drop(&mut self) {
        let _ = self._lock.unlock();
    }
}

pub(crate) fn reacquire(home: &fnv_install::EngineHome) -> Option<Inbox> {
    if codemods::writable_home(home) {
        if let Ok(Open(inbox)) = route(&home.root, None) {
            return inbox;
        }
    }
    None
}

fn route(root: &Path, source: Option<&str>) -> std::io::Result<Startup> {
    let dir = root.join("add-source-inbox");
    if codemods::checked_metadata(&dir)?.is_none() {
        fs::create_dir_all(&dir)?;
    }
    let active = dir.join("active.lock");
    if !codemods::checked_metadata(&dir)?.is_some_and(|m| m.is_dir())
        || codemods::checked_metadata(&active)?.is_some_and(|m| !m.is_file())
    {
        return Err(std::io::Error::other("Invalid inbox or lock"));
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(active)?;
    match lock.try_lock() {
        Ok(()) => Ok(Open(Some(Inbox {
            _lock: lock,
            dir,
            next: Instant::now(),
        }))),
        Err(std::fs::TryLockError::WouldBlock) => {
            if let Some(repo) = source {
                let path = dir.join(format!("{}.link", uuid::Uuid::new_v4()));
                if fnv_install::write_whole(&path, repo.as_bytes()).is_ok() {
                    return Ok(Forwarded);
                }
            }
            Ok(Open(None))
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
impl Inbox {
    pub(crate) fn poll(&mut self) -> Option<String> {
        if Instant::now() < self.next {
            return None;
        }
        self.next = Instant::now() + Duration::from_secs(1);
        self.take()
    }
    fn take(&self) -> Option<String> {
        use std::io::Read;
        const LIMIT: u64 = 512;
        if !codemods::checked_metadata(&self.dir).ok()??.is_dir() {
            return None;
        }
        let mut paths: Vec<_> = fs::read_dir(&self.dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|s| s == "link"))
            .collect();
        paths.sort_unstable();
        for path in paths {
            let Ok(Some(meta)) = codemods::checked_metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mut value = String::new();
            let valid = meta.len() <= LIMIT
                && File::open(&path)
                    .and_then(|f| f.take(LIMIT + 1).read_to_string(&mut value))
                    .is_ok_and(|n| n <= LIMIT as usize);
            if fs::remove_file(&path).is_err() || !valid {
                continue;
            }
            if let Some(Ok(repo)) = codemods::cli_source(["--add-source".into(), value.into()]) {
                return Some(repo);
            }
        }
        None
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn command(path: &str) -> Option<String> {
    let drive = matches!(
        path.as_bytes(),
        [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
    );
    let unc = path.strip_prefix(r"\\").is_some_and(|rest| {
        let mut parts = rest.splitn(3, '\\');
        parts.next().is_some_and(|s| !matches!(s, "" | "." | "?"))
            && parts.next().is_some_and(|s| !s.is_empty())
            && parts.next().is_some_and(|s| !s.is_empty())
    });
    ((drive || unc)
        && !path.ends_with('\\')
        && !path.contains(['"', '%'])
        && !path.chars().any(char::is_control))
    .then(|| format!(r#""{path}" --add-source "%1""#))
}
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop(path: &str) -> Option<String> {
    // Desktop Entry Specification, "The Exec key": quote the argument first,
    // then escape the backslashes again for the desktop string value.
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
    }
    let mut escaped = String::new();
    for c in path.chars() {
        match c {
            '\\' => escaped.push_str(r"\\\\"),
            '"' | '$' | '`' => {
                escaped.push_str(r"\\");
                escaped.push(c);
            }
            '%' => escaped.push_str("%%"),
            _ => escaped.push(c),
        }
    }
    Some(format!("[Desktop Entry]\nType=Application\nName=NVForever Launcher\nNoDisplay=true\nMimeType=x-scheme-handler/nvforever;\nExec=\"{escaped}\" --add-source %u\n"))
}

#[cfg(target_os = "linux")]
fn register(path: &str) {
    let Some(content) = desktop(path) else { return };
    let absolute = |key: &str| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let Some(root) =
        absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|p| p.join(".local/share")))
    else {
        return;
    };
    let dir = root.join("applications");
    let name = "nvforever-launcher.desktop";
    let file = dir.join(name);
    use std::process::{Command, Stdio};
    let changed = fs::read_to_string(&file).ok().as_ref() != Some(&content);
    if changed {
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let tmp = dir.join(format!(".{}", uuid::Uuid::new_v4()));
        if fs::write(&tmp, content)
            .and_then(|_| fs::rename(&tmp, file))
            .is_err()
        {
            let _ = fs::remove_file(tmp);
            return;
        }
    }
    let mime = "x-scheme-handler/nvforever";
    if !changed
        && Command::new("xdg-mime")
            .args(["query", "default", mime])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success() && out.stdout.trim_ascii() == name.as_bytes())
    {
        return;
    }
    let _ = Command::new("xdg-mime")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["default", name, mime])
        .status();
}
#[cfg(not(any(windows, target_os = "linux")))]
fn register(_: &str) {}

#[cfg(windows)]
fn register(path: &str) {
    if let Some(cmd) = command(path) {
        let root = r"Software\Classes\nvforever";
        set_value(root, "", "URL:NVForever Protocol");
        set_value(root, "URL Protocol", "");
        set_value(&format!(r"{root}\shell\open\command"), "", &cmd);
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn set_value(key: &str, name: &str, value: &str) {
    use windows_sys::Win32::System::Registry::*;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (key, name, value) = (wide(key), wide(name), wide(value));
    let mut handle = std::ptr::null_mut();
    let mut current = vec![0u16; value.len()];
    let Ok(bytes) = u32::try_from(value.len().saturating_mul(2)) else {
        return;
    };
    let mut size = bytes;
    // SAFETY:
    // Sound: all strings are terminated and live through the calls. The output
    // buffer has size bytes. Only a successfully opened key is used and closed once.
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        ) != 0
        {
            return;
        }
        if RegGetValueW(
            handle,
            std::ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            current.as_mut_ptr().cast(),
            &mut size,
        ) != 0
            || size != bytes
            || current != value
        {
            RegSetValueExW(
                handle,
                name.as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                bytes,
            );
        }
        RegCloseKey(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands() {
        assert_eq!(
            command(r"C:\Program Files\app.exe").unwrap(),
            r#""C:\Program Files\app.exe" --add-source "%1""#
        );
        assert!(command(r"\\server\share\app.exe").is_some());
        for bad in [
            "C:\\a\n",
            "C:\\a\0",
            "C:\\a\"",
            r"C:\app\",
            r"C:\%1.exe",
            r"C:\%L.exe",
            "relative.exe",
            r"C:relative",
            r"\\server\share",
        ] {
            assert!(command(bad).is_none())
        }
        assert!(desktop("/a b%$\"\\").unwrap().ends_with(
            r#"Exec="/a b%%\\$\\"\\\\" --add-source %u
"#
        ));
        assert!(desktop("/a\n").is_none());
    }
    #[test]
    fn channel() {
        let link = "nvforever://add-source?github=a/b";
        assert_eq!(
            channel_args(
                ["--other", "--add-source", link]
                    .into_iter()
                    .map(Into::into)
            ),
            ["--channel", "--add-source", link]
        );
    }
    #[test]
    fn malformed_entries_do_not_block_delivery() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let Open(Some(inbox)) = route(&root, None).unwrap() else {
            panic!()
        };
        let dir = &inbox.dir;
        fs::create_dir(dir.join("000.link")).unwrap();
        fs::write(dir.join("001.link"), [0xff]).unwrap();
        fs::write(dir.join("002.link"), " ".repeat(513) + "wrong/repo").unwrap();
        fs::write(dir.join("003.link"), "../bad").unwrap();
        fs::write(dir.join("zzz.link"), "owner/repo").unwrap();
        assert_eq!(inbox.take().as_deref(), Some("owner/repo"));
        assert!(dir.join("000.link").is_dir());
        for name in ["001.link", "002.link", "003.link", "zzz.link"] {
            assert!(!dir.join(name).exists());
        }
        drop(inbox);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn live_and_stale() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let Open(Some(inbox)) = route(&root, None).unwrap() else {
            panic!()
        };
        assert!(matches!(route(&root, Some("owner/repo")), Ok(Forwarded)));
        assert_eq!(inbox.take().as_deref(), Some("owner/repo"));
        fs::write(inbox.dir.join("bad.link"), "../bad").unwrap();
        assert!(inbox.take().is_none());
        drop(inbox);
        assert!(matches!(
            route(&root, Some("owner/repo")),
            Ok(Open(Some(_)))
        ));
        fs::remove_dir_all(root).unwrap();
    }
}
