//! Where NVForever's home is, when the player moved it (#6080).
//!
//! The home holds `NVForever.ini`, so the INI cannot be what says where the home is. The
//! choice is one line in [`LOCATION_FILE`] in the per-user local data folder (Windows
//! `%LOCALAPPDATA%\NVForever`), a place both the launcher and the game find without the
//! home [design, docs/design/install-layout.md "Moving the home"].
//!
//! The home is, in order ([`resolve`]):
//! 1. `NVFOREVER_HOME` when set and not empty (developers, the smoke tests);
//! 2. the folder the location file names, when that folder exists;
//! 3. the default (`Documents\My Games\NVForever` on Windows, the local data folder
//!    elsewhere).
//!
//! A location file naming a folder that is gone (an unplugged drive) is not followed, so no
//! new empty home is made there: the default is used and [`HomeChoice::missing`] says so,
//! for the launcher to offer a new pick or a reset and the game to log it.
//!
//! Moving copies ([`copy_home`]): files already in the new folder are kept, the old home is
//! left as it was, and the location file is written only after the copy succeeded.

use crate::{guard_write, is_within, original_overlaps, write_whole, GameInstall, InstallError, Violation, GAME_IN_USE};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The location file's name in the local data folder: one line, the home's absolute path.
pub const LOCATION_FILE: &str = "home-location.txt";

/// Where the home in use comes from, as the launcher's Home folder row says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeSource {
    /// No choice made: `Documents\My Games\NVForever` (Windows) or the local data folder.
    Default,
    /// The launcher's Home folder setting ([`LOCATION_FILE`]).
    Chosen,
    /// The `NVFOREVER_HOME` environment variable, which the launcher cannot change.
    Env,
}

/// The home in use and where that choice comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeChoice {
    pub root: PathBuf,
    pub source: HomeSource,
    /// The folder the location file names when it could not be used (it does not exist, or
    /// the line is not an absolute path): the default is in use instead.
    pub missing: Option<PathBuf>,
}

/// The location file: `<local data folder>\home-location.txt`.
pub fn location_file() -> Option<PathBuf> {
    crate::local_data_dir().map(|d| d.join(LOCATION_FILE))
}

/// The default home, as when no choice is made: on Windows `Documents\My Games\NVForever`
/// (the Documents known folder, so a redirected Documents is followed; beside the original
/// game's `My Games\FalloutNV`, never inside it), elsewhere the local data folder.
pub fn default_home() -> Option<PathBuf> {
    if cfg!(windows) {
        directories::UserDirs::new().and_then(|u| u.document_dir().map(|d| d.join("My Games").join("NVForever")))
    } else {
        crate::local_data_dir()
    }
}

/// The path a location file's text names: its first line that is not empty and not a `#`
/// comment, trimmed (a byte-order mark too). `None` when there is no such line.
pub fn parse_location(text: &str) -> Option<PathBuf> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .map(PathBuf::from)
}

/// The text a location file is written with.
pub fn location_text(home: &Path) -> String {
    format!(
        "# NVForever's home folder, chosen on the launcher's Game folder page.\n\
         # Delete this file to go back to the default.\n{}\n",
        home.display()
    )
}

/// The lookup order on its inputs: the environment variable's value, the path the location
/// file names (if any) and the default.
pub fn resolve(env: Option<&OsStr>, chosen: Option<PathBuf>, default: Option<PathBuf>) -> Option<HomeChoice> {
    if let Some(h) = env.filter(|s| !s.is_empty()) {
        return Some(HomeChoice { root: PathBuf::from(h), source: HomeSource::Env, missing: None });
    }
    let mut missing = None;
    if let Some(c) = chosen {
        if c.is_absolute() && c.is_dir() {
            return Some(HomeChoice { root: c, source: HomeSource::Chosen, missing: None });
        }
        missing = Some(c);
    }
    default.map(|root| HomeChoice { root, source: HomeSource::Default, missing })
}

/// The home this process uses now ([`resolve`] on the environment, the location file and
/// the default).
pub fn current() -> Option<HomeChoice> {
    let env = std::env::var_os(crate::HOME_ENV);
    let chosen = location_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| parse_location(&t));
    resolve(env.as_deref(), chosen, default_home())
}

/// Why `new` cannot be NVForever's home, moved from `current`: empty when it can. Refused
/// are a path that is not absolute; a folder inside the game install (`game`, else the
/// one this process remembered) or holding it; a folder overlapping the original game's
/// `My Games\FalloutNV` or its load-order folder ([`crate::check_separation`]'s rules);
/// and a folder inside the current home or holding it (a copy into itself).
pub fn check_new_home(new: &Path, current: &Path, game: Option<&GameInstall>) -> Vec<Violation> {
    let mut v = Vec::new();
    if !new.is_absolute() {
        v.push(Violation(format!("{} is not a full path (it must start with a drive or a root folder)", new.display())));
        return v;
    }
    for g in [game, GAME_IN_USE.get()].into_iter().flatten() {
        if is_within(new, &g.root) || is_within(&g.root, new) {
            v.push(Violation(format!("{} overlaps the game install {}", new.display(), g.root.display())));
            break;
        }
    }
    v.extend(original_overlaps(new));
    let (inside, holds) = (is_within(new, current), is_within(current, new));
    if inside && !holds {
        v.push(Violation(format!("{} is inside the current home {}", new.display(), current.display())));
    } else if holds && !inside {
        v.push(Violation(format!("{} holds the current home {}", new.display(), current.display())));
    }
    v
}

/// Record `new` as the home in `file` (the location file), or remove the file with
/// `None` (back to the default). A `new` that is the default home also removes it, so the
/// default keeps its cache in the local data folder.
pub fn store_choice(file: &Path, new: Option<&Path>, default: Option<&Path>) -> Result<(), InstallError> {
    let new = new.filter(|n| !default.is_some_and(|d| is_within(n, d) && is_within(d, n)));
    match new {
        Some(home) => {
            guard_write(file, None)?;
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| InstallError::Io(dir.to_path_buf(), e))?;
            }
            write_whole(file, location_text(home).as_bytes())
        }
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(InstallError::Io(file.to_path_buf(), e)),
            _ => Ok(()),
        },
    }
}

/// What [`copy_home`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CopyReport {
    /// Files copied.
    pub copied: usize,
    /// Files left as they were because the new folder already had one of that name.
    pub kept: usize,
}

/// Copy the home `from` into `to`: settings, load order, saves, mods, logs, screenshots and
/// everything else, except the cache (it is made again and can be gigabytes) and the
/// location file. A file already in `to` is not replaced; `from` is not changed; links to
/// folders are not followed. Every write passes [`guard_write`].
pub fn copy_home(from: &Path, to: &Path, game: Option<&GameInstall>) -> Result<CopyReport, InstallError> {
    let mut report = CopyReport::default();
    guard_write(to, game)?;
    std::fs::create_dir_all(to).map_err(|e| InstallError::Io(to.to_path_buf(), e))?;
    copy_dir(from, to, game, true, &mut report)?;
    Ok(report)
}

fn copy_dir(from: &Path, to: &Path, game: Option<&GameInstall>, top: bool, report: &mut CopyReport) -> Result<(), InstallError> {
    let entries = match std::fs::read_dir(from) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(InstallError::Io(from.to_path_buf(), e)),
    };
    for e in entries {
        let e = e.map_err(|err| InstallError::Io(from.to_path_buf(), err))?;
        let name = e.file_name();
        if top && (name.eq_ignore_ascii_case("cache") || name.eq_ignore_ascii_case(LOCATION_FILE)) {
            continue;
        }
        let src = e.path();
        let dst = to.join(&name);
        let meta = std::fs::symlink_metadata(&src).map_err(|err| InstallError::Io(src.clone(), err))?;
        guard_write(&dst, game)?;
        if meta.is_dir() {
            std::fs::create_dir_all(&dst).map_err(|err| InstallError::Io(dst.clone(), err))?;
            copy_dir(&src, &dst, game, false, report)?;
        } else if meta.is_file() || (meta.file_type().is_symlink() && src.is_file()) {
            if dst.exists() {
                report.kept += 1;
                continue;
            }
            std::fs::copy(&src, &dst).map_err(|err| InstallError::Io(dst.clone(), err))?;
            report.copied += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-home-location-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// #6080: `NVFOREVER_HOME` > the location file > the default.
    #[test]
    fn the_lookup_order_is_env_then_file_then_default() {
        let d = tmp("order");
        let env_home = d.join("env");
        let chosen = d.join("chosen");
        let default = d.join("default");
        std::fs::create_dir_all(&chosen).unwrap();
        let env = Some(env_home.as_os_str());

        let r = resolve(env, Some(chosen.clone()), Some(default.clone())).unwrap();
        assert_eq!((r.root, r.source, r.missing), (env_home.clone(), HomeSource::Env, None));

        let r = resolve(None, Some(chosen.clone()), Some(default.clone())).unwrap();
        assert_eq!((r.root, r.source, r.missing), (chosen.clone(), HomeSource::Chosen, None));

        // An empty variable counts as not set, as before.
        let r = resolve(Some(OsStr::new("")), Some(chosen.clone()), Some(default.clone())).unwrap();
        assert_eq!(r.source, HomeSource::Chosen);

        let r = resolve(None, None, Some(default.clone())).unwrap();
        assert_eq!((r.root, r.source, r.missing), (default.clone(), HomeSource::Default, None));
        assert!(resolve(None, None, None).is_none());
    }

    /// A chosen folder that is gone is not made again: the default is used and named.
    #[test]
    fn a_missing_chosen_folder_falls_back_to_the_default() {
        let d = tmp("missing");
        let gone = d.join("unplugged");
        let default = d.join("default");
        let r = resolve(None, Some(gone.clone()), Some(default.clone())).unwrap();
        assert_eq!((r.root, r.source, r.missing), (default.clone(), HomeSource::Default, Some(gone.clone())));
        assert!(!gone.exists());
        // A relative line is not followed either.
        let r = resolve(None, Some(PathBuf::from("saves-here")), Some(default.clone())).unwrap();
        assert_eq!((r.source, r.missing), (HomeSource::Default, Some(PathBuf::from("saves-here"))));
    }

    #[test]
    fn the_location_file_round_trips() {
        let d = tmp("file");
        let file = d.join("local").join(LOCATION_FILE);
        let home = d.join("D drive").join("NVForever");
        store_choice(&file, Some(&home), Some(&d.join("default"))).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(parse_location(&text), Some(home.clone()));
        assert_eq!(parse_location("\u{feff}\n# note\n  /x/y  \n/z\n"), Some(PathBuf::from("/x/y")));
        assert_eq!(parse_location("# only a comment\n\n"), None);
        // Reset removes it; a second reset is no error.
        store_choice(&file, None, None).unwrap();
        assert!(!file.exists());
        store_choice(&file, None, None).unwrap();
        // Choosing the default is a reset.
        store_choice(&file, Some(&home), None).unwrap();
        store_choice(&file, Some(&home), Some(&home)).unwrap();
        assert!(!file.exists());
    }

    fn fake_game(root: &Path) -> GameInstall {
        std::fs::create_dir_all(root.join("Data")).unwrap();
        std::fs::write(root.join("Data").join("FalloutNV.esm"), b"x").unwrap();
        GameInstall::open(root).unwrap()
    }

    /// #6080: a home inside the game install, holding it, inside the current home or holding
    /// it, or not a full path is refused; a separate folder is not.
    #[test]
    fn overlapping_homes_are_refused() {
        let d = tmp("refuse");
        let game = fake_game(&d.join("Fallout New Vegas"));
        let current = d.join("My Games").join("NVForever");
        std::fs::create_dir_all(&current).unwrap();
        let bad = [
            d.join("Fallout New Vegas").join("NVForever"),
            d.join("Fallout New Vegas"),
            d.clone(),
            current.join("saves"),
            d.join("My Games"),
            PathBuf::from("relative").join("home"),
        ];
        for b in &bad {
            assert!(!check_new_home(b, &current, Some(&game)).is_empty(), "{} was allowed", b.display());
        }
        assert!(check_new_home(&d.join("Games").join("NVForever Home"), &current, Some(&game)).is_empty());
        // Unchanged is no overlap of its own.
        assert!(check_new_home(&current, &current, Some(&game)).is_empty());
    }

    /// The original game's user folder is refused as a home (Windows, where it is known).
    #[test]
    fn the_originals_folders_are_refused() {
        let d = tmp("original");
        for u in crate::original_dirs() {
            assert!(!check_new_home(&u, &d, None).is_empty());
            assert!(!check_new_home(&u.join("NVForever"), &d, None).is_empty());
        }
    }

    #[test]
    fn copy_keeps_what_is_there_and_skips_the_cache() {
        let d = tmp("copy");
        let from = d.join("old");
        let to = d.join("new");
        for (p, t) in [
            ("NVForever.ini", "[Game]\nPath=/g\n"),
            ("plugins.txt", "*FalloutNV.esm\n"),
            ("saves/one.fos", "1"),
            ("saves/two.fos", "2"),
            ("mods/A/a.esp", "a"),
            ("cache/lod/big.bin", "c"),
            (LOCATION_FILE, "/elsewhere\n"),
        ] {
            let f = from.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        }
        std::fs::create_dir_all(to.join("saves")).unwrap();
        std::fs::write(to.join("saves/two.fos"), "mine").unwrap();
        let r = copy_home(&from, &to, None).unwrap();
        assert_eq!(r, CopyReport { copied: 4, kept: 1 });
        assert_eq!(std::fs::read_to_string(to.join("saves/two.fos")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(to.join("mods/A/a.esp")).unwrap(), "a");
        assert!(to.join("NVForever.ini").is_file() && to.join("plugins.txt").is_file());
        assert!(!to.join("cache").exists() && !to.join(LOCATION_FILE).exists());
        // The old home is left as it was.
        assert!(from.join("saves/two.fos").is_file() && from.join("cache/lod/big.bin").is_file());
        // A missing old home copies nothing.
        assert_eq!(copy_home(&d.join("none"), &d.join("new2"), None).unwrap(), CopyReport::default());
    }

    #[test]
    fn copy_never_writes_into_the_game() {
        let d = tmp("copy-game");
        let game = fake_game(&d.join("game"));
        std::fs::create_dir_all(d.join("old")).unwrap();
        assert!(copy_home(&d.join("old"), &game.root.join("home"), Some(&game)).is_err());
    }
}
