//! Photo Mode's photo folder (#6639; docs/design/photo-mode.md "The photo folder")
//! [design]: where photos are written, the player's choice of another folder, and the
//! Save tab that shows and changes it.
//!
//! By default photos go to `<NVForever home>\Photos` ([`crate::photo_mode::photos_dir`]).
//! The Save tab shows the folder in use and offers Choose Folder (the system's folder
//! picker where NVForever builds one, Windows and macOS; elsewhere the path is typed in
//! the panel), Default Folder and Open Folder. The choice is kept in NVForever's own
//! settings, `NVForever.ini` `[Photo] Folder` ([`SECTION`], [`KEY`]); an empty value or
//! none is the default.
//!
//! **Refused folders.** NVForever never writes into the game install or the original
//! game's user folders (`Documents\My Games\FalloutNV`, its load-order folder; CLAUDE.md,
//! docs/design/install-layout.md). A folder inside one of them ([`check_choice`],
//! [`fnv_install::protected_folders`]) is refused with a message and the choice stays as
//! it was; a path that is not a full path is refused too. A refused value found in the
//! INI (written by hand) is ignored: photos go to the default.
//!
//! **Fallback.** A chosen folder that is missing, not a folder or not writable when a photo
//! is taken ([`writable`]) is not made or forced: that photo goes to the default folder and
//! the notice says so ([`save_folder`], [`SaveTo::Fallback`]). The choice is kept, so a
//! drive plugged in again is used at the next photo [our choice].

use fnv_install::{ini_get, ini_set, is_within};
use fnv_util::words::{tr, trf};
use std::path::{Path, PathBuf};

/// The INI section and key the choice is kept under.
pub const SECTION: &str = "Photo";
pub const KEY: &str = "Folder";

/// Why a folder cannot be the photo folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not a full path (no drive or root).
    NotFull(PathBuf),
    /// Inside a folder NVForever never writes into (the game install, the original game's
    /// user or load-order folder).
    Protected { folder: PathBuf, protected: PathBuf },
}

impl Refusal {
    /// The message the panel shows: what was refused and why.
    pub fn message(&self) -> String {
        match self {
            Refusal::NotFull(p) => trf("Not a full path: {path}", &[("path", &p.display())]),
            Refusal::Protected { protected, .. } => trf("NVForever never writes inside {folder}; choose another folder", &[("folder", &protected.display())]),
        }
    }
}

/// `dir` may be the photo folder: a full path, not inside any of `protected` (the game
/// install, the original game's user folders: [`fnv_install::protected_folders`]). A folder
/// that only holds one of them (a drive's root, `Documents`) is allowed: photos are written
/// into the folder itself, never below it.
pub fn check_choice(dir: &Path, protected: &[PathBuf]) -> Result<(), Refusal> {
    if !dir.is_absolute() {
        return Err(Refusal::NotFull(dir.to_path_buf()));
    }
    match protected.iter().find(|p| is_within(dir, p)) {
        Some(p) => Err(Refusal::Protected { folder: dir.to_path_buf(), protected: p.clone() }),
        None => Ok(()),
    }
}

/// The chosen folder in the INI's `text`: `None` when unset, empty, or refused by
/// [`check_choice`] (a value written by hand; photos go to the default then).
pub fn read_choice(text: &str, protected: &[PathBuf]) -> Option<PathBuf> {
    let value = ini_get(text, SECTION, KEY)?;
    let value = value.trim().trim_matches('"').trim();
    if value.is_empty() {
        return None;
    }
    let dir = PathBuf::from(value);
    check_choice(&dir, protected).ok().map(|_| dir)
}

/// The INI's `text` with the choice set (`None`: the default, an empty value). Other lines
/// are kept.
pub fn write_choice(text: &str, chosen: Option<&Path>) -> String {
    let value = chosen.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    ini_set(text, SECTION, KEY, &value)
}

/// Keep the choice in the INI at `ini` (NVForever's own `NVForever.ini`), changing only
/// `[Photo] Folder`. The write passes [`fnv_install::guard_write`] and is whole or not at
/// all ([`fnv_install::write_whole`]).
pub fn store_choice(ini: &Path, chosen: Option<&Path>) -> Result<(), String> {
    fnv_install::guard_write(ini, None).map_err(|e| e.to_string())?;
    let old = match std::fs::read_to_string(ini) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", ini.display())),
    };
    if let Some(dir) = ini.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    fnv_install::write_whole(ini, write_choice(&old, chosen).as_bytes()).map_err(|e| e.to_string())
}

/// The chosen folder kept in the INI at `ini`, as [`read_choice`] reads it; `None` when the
/// file is missing or unreadable.
pub fn load_choice(ini: &Path, protected: &[PathBuf]) -> Option<PathBuf> {
    std::fs::read_to_string(ini).ok().and_then(|t| read_choice(&t, protected))
}

/// `dir` is there, is a folder and takes a new file: a small file made there (never one
/// that exists) and removed again. The error says what is wrong.
pub fn writable(dir: &Path) -> Result<(), String> {
    match std::fs::metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(trf("{folder} is missing", &[("folder", &dir.display())])),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
        Ok(m) if !m.is_dir() => return Err(trf("{folder} is not a folder", &[("folder", &dir.display())])),
        Ok(_) => {}
    }
    let probe = (0..100u32).map(|n| dir.join(format!(".nvforever-write-check-{}-{n}", std::process::id()))).find(|p| !p.exists());
    let Some(probe) = probe else { return Err(trf("{folder} is not writable", &[("folder", &dir.display())])) };
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(f) => {
            drop(f);
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(trf("{folder} is not writable ({why})", &[("folder", &dir.display()), ("why", &e)])),
    }
}

/// Where a photo is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveTo {
    /// The default folder (no choice made).
    Default(PathBuf),
    /// The chosen folder.
    Chosen(PathBuf),
    /// The chosen folder cannot be used now (`why`): the default folder instead.
    Fallback { default: PathBuf, chosen: PathBuf, why: String },
}

impl SaveTo {
    /// The folder the photo goes to.
    pub fn dir(&self) -> &Path {
        match self {
            SaveTo::Default(d) | SaveTo::Chosen(d) => d,
            SaveTo::Fallback { default, .. } => default,
        }
    }
}

/// Where a photo goes: the `chosen` folder when it passes [`check_choice`] against
/// `protected` and `usable` (at play, [`writable`]); else, and with no choice, the
/// `default` folder (made when a photo is written, as before #6639).
pub fn save_folder(default: &Path, chosen: Option<&Path>, protected: &[PathBuf], usable: impl Fn(&Path) -> Result<(), String>) -> SaveTo {
    let Some(chosen) = chosen else { return SaveTo::Default(default.to_path_buf()) };
    let checked = check_choice(chosen, protected).map_err(|r| r.message()).and_then(|_| usable(chosen));
    match checked {
        Ok(()) => SaveTo::Chosen(chosen.to_path_buf()),
        Err(why) => SaveTo::Fallback { default: default.to_path_buf(), chosen: chosen.to_path_buf(), why },
    }
}

/// What a choice did, for the notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chose {
    /// The folder is now the photo folder.
    Set(PathBuf),
    /// Back to the default folder.
    Default,
    /// Refused; the choice stays as it was.
    Refused(Refusal),
    /// Nothing changed (the same folder, or the default again).
    Same,
}

/// Choose `picked` (`None`: the default) over `current`: a refused folder leaves the choice
/// as it was; a picked folder that is the `default` is the default (stored as none, so a
/// moved home keeps its photos with it).
pub fn choose(current: Option<&Path>, picked: Option<&Path>, default: &Path, protected: &[PathBuf]) -> Chose {
    let picked = picked.filter(|p| !(is_within(p, default) && is_within(default, p)));
    match picked {
        None if current.is_none() => Chose::Same,
        None => Chose::Default,
        Some(p) => match check_choice(p, protected) {
            Err(r) => Chose::Refused(r),
            Ok(()) if current.is_some_and(|c| is_within(c, p) && is_within(p, c)) => Chose::Same,
            Ok(()) => Chose::Set(p.to_path_buf()),
        },
    }
}

/// The Save tab's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderRow {
    /// The folder photos go to (shown, not changed).
    Folder,
    /// Choose another folder: the system's picker, or the path typed in the panel.
    Choose,
    /// Back to `<NVForever home>\Photos`.
    Default,
    /// Open the folder in the system's file manager.
    Open,
}

impl FolderRow {
    pub const ALL: [FolderRow; 4] = [FolderRow::Folder, FolderRow::Choose, FolderRow::Default, FolderRow::Open];

    pub fn label(self) -> &'static str {
        match self {
            FolderRow::Folder => tr("Folder"),
            FolderRow::Choose => tr("Choose Folder"),
            FolderRow::Default => tr("Default Folder"),
            FolderRow::Open => tr("Open Folder"),
        }
    }

    /// The test aid's name for it (`folder=<name>` presses it).
    pub fn key(self) -> &'static str {
        match self {
            FolderRow::Folder => "folder",
            FolderRow::Choose => "choose",
            FolderRow::Default => "default",
            FolderRow::Open => "open",
        }
    }

    pub fn by_name(name: &str) -> Option<FolderRow> {
        FolderRow::ALL.into_iter().find(|r| r.key().eq_ignore_ascii_case(name.trim()))
    }
}

/// The system's folder picker is built on this platform (Windows and macOS, rfd); elsewhere
/// Choose Folder types the path in the panel (rfd's Linux backends bring D-Bus crates
/// NVForever does not build: docs/design/dependencies.md).
pub const HAS_PICKER: bool = cfg!(any(windows, target_os = "macos"));

/// A path being typed in the panel (Choose Folder where no picker is built).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Typing {
    pub text: String,
}

/// What a typed key did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// Still typing.
    More,
    /// Enter: use this path.
    Done(PathBuf),
    /// Esc: nothing changes.
    Cancel,
}

/// The longest typed path, characters.
pub const TYPED_MAX: usize = 1024;

impl Typing {
    /// Start from the folder in use, so it can be changed rather than typed again.
    pub fn from(dir: &Path) -> Typing {
        Typing { text: dir.to_string_lossy().into_owned() }
    }

    /// A key typed: `text` is what it types (none for Backspace, Enter, Esc).
    pub fn key(&mut self, key: &bevy::input::keyboard::Key) -> Typed {
        use bevy::input::keyboard::Key;
        match key {
            Key::Enter => {
                let t = self.text.trim();
                if t.is_empty() {
                    Typed::Cancel
                } else {
                    Typed::Done(PathBuf::from(t))
                }
            }
            Key::Escape => Typed::Cancel,
            Key::Backspace => {
                self.text.pop();
                Typed::More
            }
            Key::Space => {
                self.push(" ");
                Typed::More
            }
            Key::Character(s) => {
                self.push(s);
                Typed::More
            }
            _ => Typed::More,
        }
    }

    /// Text pasted or typed, control characters dropped, up to [`TYPED_MAX`].
    pub fn push(&mut self, s: &str) {
        for c in s.chars().filter(|c| !c.is_control()) {
            if self.text.chars().count() >= TYPED_MAX {
                break;
            }
            self.text.push(c);
        }
    }
}

/// The help lines on the Save tab, and while a path is typed.
pub fn folder_help_lines(controller: bool, typing: bool) -> [&'static str; 5] {
    match (controller, typing) {
        (_, true) => [tr("Type the folder's full path"), tr("Enter) Use folder"), tr("Esc) Cancel"), tr("Backspace) Delete"), ""],
        (true, false) => ["A) Take Photo   Y) Hide", "B) Exit   LB/RB) Tabs", "D-Pad Up/Down) Options", tr("D-Pad Left/Right) Press"), ""],
        (false, false) => ["Enter) Take Photo   H) Hide", "Esc) Exit   Tab) Tabs", "Up/Down) Options", tr("Left/Right) Press"), ""],
    }
}

/// Open `dir` in the system's file manager (Explorer, Finder, the desktop's through
/// `xdg-open`); the program runs on its own, not waited for.
pub fn open_in_file_manager(dir: &Path) -> Result<(), String> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(dir).spawn().map(|_| ()).map_err(|e| format!("{program}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-photo-folder-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn root() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from("C:\\")
        } else {
            PathBuf::from("/")
        }
    }

    /// The game install and the original's user folder, as `protected_folders` gives them.
    fn protected() -> Vec<PathBuf> {
        let r = root();
        vec![r.join("Games").join("Fallout New Vegas"), r.join("Users").join("p").join("Documents").join("My Games").join("FalloutNV")]
    }

    #[test]
    fn a_folder_inside_the_game_or_its_user_folder_is_refused() {
        let r = root();
        let p = protected();
        for bad in [
            r.join("Games").join("Fallout New Vegas"),
            r.join("Games").join("Fallout New Vegas").join("Data").join("Photos"),
            r.join("Users").join("p").join("Documents").join("My Games").join("FalloutNV"),
            r.join("Users").join("p").join("Documents").join("My Games").join("FalloutNV").join("Saves"),
        ] {
            let refused = check_choice(&bad, &p).unwrap_err();
            assert!(matches!(&refused, Refusal::Protected { .. }), "{bad:?}");
            assert!(refused.message().contains("never writes inside"), "{}", refused.message());
        }
        // Beside or above them is fine: photos are written into the folder itself.
        for ok in [r.join("Games"), r.join("Games").join("Fallout New Vegas Photos"), r.join("Users").join("p").join("Documents"), r.join("Users").join("p").join("Pictures")] {
            assert_eq!(check_choice(&ok, &p), Ok(()), "{ok:?}");
        }
        assert!(matches!(check_choice(Path::new("Photos"), &p), Err(Refusal::NotFull(_))));
    }

    #[test]
    fn choosing_keeps_the_old_choice_when_refused_and_the_default_as_none() {
        let r = root();
        let p = protected();
        let default = r.join("home").join("Photos");
        let pics = r.join("Users").join("p").join("Pictures");
        assert_eq!(choose(None, Some(&pics), &default, &p), Chose::Set(pics.clone()));
        assert_eq!(choose(Some(&pics), Some(&pics), &default, &p), Chose::Same);
        let game = protected()[0].join("Shots");
        assert!(matches!(choose(Some(&pics), Some(&game), &default, &p), Chose::Refused(Refusal::Protected { .. })));
        // The default folder picked is the default: kept as no choice.
        assert_eq!(choose(Some(&pics), Some(&default), &default, &p), Chose::Default);
        assert_eq!(choose(None, Some(&default), &default, &p), Chose::Same);
        assert_eq!(choose(Some(&pics), None, &default, &p), Chose::Default);
        assert_eq!(choose(None, None, &default, &p), Chose::Same);
    }

    #[test]
    fn the_choice_round_trips_through_the_ini_and_a_refused_one_is_ignored() {
        let p = protected();
        let pics = root().join("Users").join("p").join("Pictures");
        let ini = "[Game]\nPath=X\n";
        let set = write_choice(ini, Some(&pics));
        assert!(set.contains("[Game]\nPath=X"), "other lines kept: {set}");
        assert_eq!(read_choice(&set, &p), Some(pics));
        assert_eq!(read_choice(&write_choice(&set, None), &p), None);
        assert_eq!(read_choice(ini, &p), None);
        // Written by hand into the game folder, or not a full path: ignored.
        assert_eq!(read_choice(&write_choice(ini, Some(&p[0].join("Data"))), &p), None);
        assert_eq!(read_choice("[Photo]\nFolder=Photos\n", &p), None);
    }

    #[test]
    fn the_choice_is_stored_in_the_ini_file_keeping_its_other_settings() {
        let d = tmp("store");
        let ini = d.join("NVForever.ini");
        std::fs::write(&ini, "[Game]\nPath=G\n").unwrap();
        let pics = d.join("Pictures");
        store_choice(&ini, Some(&pics)).unwrap();
        assert_eq!(load_choice(&ini, &[]), Some(pics));
        assert!(std::fs::read_to_string(&ini).unwrap().contains("Path=G"));
        store_choice(&ini, None).unwrap();
        assert_eq!(load_choice(&ini, &[]), None);
        assert_eq!(load_choice(&d.join("none.ini"), &[]), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn photos_go_to_the_chosen_folder_or_fall_back_to_the_default() {
        let d = tmp("save");
        let default = d.join("home").join("Photos");
        let chosen = d.join("Pictures");
        // No choice: the default.
        assert_eq!(save_folder(&default, None, &[], writable), SaveTo::Default(default.clone()));
        // Missing: not made; the default, saying why.
        let to = save_folder(&default, Some(&chosen), &[], writable);
        assert!(matches!(&to, SaveTo::Fallback { why, .. } if why.contains("missing")), "{to:?}");
        assert_eq!(to.dir(), default);
        assert!(!chosen.exists());
        // There and writable: used, and the check leaves nothing behind.
        std::fs::create_dir_all(&chosen).unwrap();
        assert_eq!(save_folder(&default, Some(&chosen), &[], writable), SaveTo::Chosen(chosen.clone()));
        assert_eq!(std::fs::read_dir(&chosen).unwrap().count(), 0);
        // A file, not a folder.
        let file = d.join("file.png");
        std::fs::write(&file, b"x").unwrap();
        assert!(matches!(save_folder(&default, Some(&file), &[], writable), SaveTo::Fallback { why, .. } if why.contains("not a folder")));
        // Not writable (as the check reports it), or protected.
        let denied = save_folder(&default, Some(&chosen), &[], |_| Err("read-only".to_string()));
        assert_eq!(denied, SaveTo::Fallback { default: default.clone(), chosen: chosen.clone(), why: "read-only".into() });
        assert!(matches!(save_folder(&default, Some(&chosen), std::slice::from_ref(&d), writable), SaveTo::Fallback { .. }));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_is_not_writable() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("ro");
        let ro = d.join("ro");
        std::fs::create_dir_all(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes anywhere: the check is only meaningful as another user.
        let as_root = std::fs::File::create(ro.join("probe")).is_ok();
        if !as_root {
            assert!(writable(&ro).unwrap_err().contains("not writable"));
        }
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_typed_path_is_used_on_enter_and_dropped_on_esc() {
        use bevy::input::keyboard::Key;
        let mut t = Typing::from(Path::new("/home/p"));
        assert_eq!(t.key(&Key::Character("/x".into())), Typed::More);
        assert_eq!(t.key(&Key::Space), Typed::More);
        assert_eq!(t.key(&Key::Character("y".into())), Typed::More);
        assert_eq!(t.key(&Key::Backspace), Typed::More);
        assert_eq!(t.key(&Key::Enter), Typed::Done(PathBuf::from("/home/p/x")));
        assert_eq!(t.key(&Key::Escape), Typed::Cancel);
        let mut empty = Typing::default();
        assert_eq!(empty.key(&Key::Enter), Typed::Cancel);
        empty.push("a\u{7}b");
        assert_eq!(empty.text, "ab");
        empty.push(&"z".repeat(TYPED_MAX * 2));
        assert_eq!(empty.text.chars().count(), TYPED_MAX);
    }

    #[test]
    fn rows_round_trip_their_names() {
        for r in FolderRow::ALL {
            assert_eq!(FolderRow::by_name(r.key()), Some(r));
        }
        assert_eq!(FolderRow::by_name("nope"), None);
    }
}
