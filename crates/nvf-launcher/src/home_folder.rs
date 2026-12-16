//! The Game folder page's Home folder row (#6080): where NVForever's home is, where that
//! choice comes from, and moving it (docs/design/install-layout.md "Moving the home",
//! docs/design/launcher.md).
//!
//! A move is checked ([`fnv_install::home_location::check_new_home`]), then, when the
//! player asked for it, the current home is copied into the new folder off the UI thread
//! (files already there are kept, the old home is left as it was), and only after that the
//! location file is written. The launcher then starts again on the new home.

use fnv_install::home_location::{self, CopyReport, HomeChoice, HomeSource};
use fnv_install::GameInstall;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

/// The argument the launcher is started again with after a move, to say it is done.
pub const MOVED_ARG: &str = "--home-moved";

/// The row's line saying where the home is and why.
pub fn source_line(c: &HomeChoice) -> String {
    let at = c.root.display();
    match c.source {
        HomeSource::Default => format!("{at} (the default)"),
        HomeSource::Chosen => format!("{at} (chosen here)"),
        HomeSource::Env => format!("{at} (set by the NVFOREVER_HOME environment variable, which this page cannot change)"),
    }
}

/// The warning for a chosen folder that is gone, if it is.
pub fn missing_line(c: &HomeChoice) -> Option<String> {
    c.missing.as_ref().map(|m| {
        format!(
            "The chosen home folder {} was not found (an unplugged drive?), so the default is in use. Pick it again, or reset to the default.",
            m.display()
        )
    })
}

/// A move the player is asked to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub to: PathBuf,
    /// Copy the current home's files there (else start empty there).
    pub copy: bool,
}

/// Why `to` cannot be the new home, in one line for the player, or `None` when it can.
/// `running` is whether the game, a benchmark or an install is running.
pub fn refusal(to: &Path, current: &HomeChoice, game: Option<&GameInstall>, running: bool) -> Option<String> {
    if current.source == HomeSource::Env {
        return Some("NVFOREVER_HOME is set, so the home cannot be changed here: change or remove the variable.".into());
    }
    if running {
        return Some("Close the game (and wait for any benchmark or install) before moving the home folder.".into());
    }
    let v = home_location::check_new_home(to, &current.root, game);
    if v.is_empty() {
        None
    } else {
        Some(format!("That folder cannot be the home: {}.", v.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")))
    }
}

/// Copy (when asked) and then record the move; the location file is written only when the
/// copy succeeded. Returns what was copied.
pub fn apply(from: &Path, p: &Pending, file: &Path, default: Option<&Path>, game: Option<&GameInstall>) -> Result<CopyReport, String> {
    let report = if p.copy {
        home_location::copy_home(from, &p.to, game).map_err(|e| e.to_string())?
    } else {
        fnv_install::guard_write(&p.to, game).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&p.to).map_err(|e| format!("{}: {e}", p.to.display()))?;
        CopyReport::default()
    };
    home_location::store_choice(file, Some(&p.to), default).map_err(|e| e.to_string())?;
    Ok(report)
}

/// [`apply`] on a thread of its own (a home with mods can be gigabytes).
pub fn start(from: PathBuf, p: Pending, game: Option<GameInstall>, done: impl FnOnce() + Send + 'static) -> Result<Receiver<Result<CopyReport, String>>, String> {
    let file = home_location::location_file().ok_or("no local data folder to keep the choice in")?;
    let default = home_location::default_home();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(apply(&from, &p, &file, default.as_deref(), game.as_ref()));
        done();
    });
    Ok(rx)
}

/// The message after a move.
pub fn done_line(to: &Path, r: &CopyReport) -> String {
    match (r.copied, r.kept) {
        (0, 0) => format!("The home folder is now {}.", to.display()),
        (c, 0) => format!("The home folder is now {}: {c} file(s) copied; the old folder is left as it was.", to.display()),
        (c, k) => format!(
            "The home folder is now {}: {c} file(s) copied, {k} already there kept; the old folder is left as it was.",
            to.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-launcher-home-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn choice(root: &Path, source: HomeSource) -> HomeChoice {
        HomeChoice { root: root.to_path_buf(), source, missing: None }
    }

    #[test]
    fn the_row_says_where_the_home_comes_from() {
        let r = Path::new("/h");
        assert!(source_line(&choice(r, HomeSource::Default)).contains("the default"));
        assert!(source_line(&choice(r, HomeSource::Chosen)).contains("chosen here"));
        assert!(source_line(&choice(r, HomeSource::Env)).contains("NVFOREVER_HOME"));
        let mut c = choice(r, HomeSource::Default);
        assert!(missing_line(&c).is_none());
        c.missing = Some(PathBuf::from("/gone"));
        assert!(missing_line(&c).unwrap().contains("/gone"));
    }

    #[test]
    fn moves_are_refused_under_the_variable_while_running_and_into_the_game() {
        let d = tmp("refuse");
        let home = d.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let game_root = d.join("game");
        std::fs::create_dir_all(game_root.join("Data")).unwrap();
        std::fs::write(game_root.join("Data").join("FalloutNV.esm"), b"x").unwrap();
        let game = GameInstall::open(&game_root).unwrap();
        let ok = d.join("elsewhere");
        let cur = choice(&home, HomeSource::Default);
        assert_eq!(refusal(&ok, &cur, Some(&game), false), None);
        assert!(refusal(&ok, &cur, Some(&game), true).unwrap().contains("Close the game"));
        assert!(refusal(&ok, &choice(&home, HomeSource::Env), Some(&game), false).unwrap().contains("NVFOREVER_HOME"));
        assert!(refusal(&game_root.join("NVF"), &cur, Some(&game), false).unwrap().contains("game install"));
    }

    /// The location file is written only after the copy; a failed copy leaves it unwritten.
    #[test]
    fn the_choice_is_kept_only_after_the_copy() {
        let d = tmp("apply");
        let from = d.join("old");
        std::fs::create_dir_all(from.join("saves")).unwrap();
        std::fs::write(from.join("saves").join("a.fos"), b"a").unwrap();
        std::fs::write(from.join("NVForever.ini"), b"[Game]\n").unwrap();
        let file = d.join("local").join(home_location::LOCATION_FILE);
        let to = d.join("new");
        let r = apply(&from, &Pending { to: to.clone(), copy: true }, &file, None, None).unwrap();
        assert_eq!(r.copied, 2);
        assert!(to.join("saves").join("a.fos").is_file() && from.join("saves").join("a.fos").is_file());
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(home_location::parse_location(&text), Some(to.clone()));

        // Start empty: the folder is made, nothing copied.
        let empty = d.join("empty");
        let r = apply(&from, &Pending { to: empty.clone(), copy: false }, &file, None, None).unwrap();
        assert_eq!(r, CopyReport::default());
        assert!(empty.is_dir() && !empty.join("NVForever.ini").exists());

        // A copy that fails (the target is a file) keeps the earlier choice.
        let blocked = d.join("blocked");
        std::fs::write(&blocked, b"not a folder").unwrap();
        assert!(apply(&from, &Pending { to: blocked, copy: true }, &file, None, None).is_err());
        assert_eq!(home_location::parse_location(&std::fs::read_to_string(&file).unwrap()), Some(empty));
    }
}
