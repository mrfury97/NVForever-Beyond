//! Where the original game is, and whether it has the files NVForever needs
//! (docs/design/install-layout.md, "First start").
//!
//! The game folder comes from, in order: `--data` / `NVFOREVER_DATA` (developers and the
//! smoke tests; never stored, and never a dialog, so a scripted run fails instead of
//! waiting), the game Mod Organizer 2's instance manages when MO2 started NVForever
//! (`fnv_install::mo2::game_dir`; never stored), the home's `NVForever.ini`, else the player chooses the folder in a dialog:
//! the game's own folder, the one holding `Data` (e.g.
//! `F:\SteamLibrary\steamapps\common\Fallout New Vegas`; its `Data` folder is accepted
//! too). A chosen folder is stored in the INI for later starts. Whatever the source, the
//! folder must hold every file of `fnv_install::REQUIRED_DATA_FILES` and be apart from
//! NVForever's home and executable (`fnv_install::check_separation`); otherwise the game
//! does not start and says what is wrong.
//!
//! The home (`Documents\My Games\NVForever` on Windows) is made here and checked for
//! writes (a refused one is told to the player: which folder, what to allow; #9225), and on its first
//! start the settings and saves of an earlier build's home (`%LOCALAPPDATA%\NVForever`)
//! are copied into it (`fnv_install::EngineHome::adopt_legacy`).
//!
//! A player's start loads the plugins turned on in the home's own `plugins.txt`
//! (`fnv_install::plugins`), made at the first start with the game's masters on and every
//! other plugin in `Data` off. A start from Mod Organizer 2 loads the plugins of MO2's
//! profile instead (`fnv_install::mo2`; docs/mod-organizer-2.md).

use fnv_install::{check_separation, Config, EngineHome, GameInstall, InstallError};
use std::path::{Path, PathBuf};

/// The game at `dir`, or why it cannot be used, in words for the player.
fn validate(dir: &Path, home: &EngineHome) -> Result<GameInstall, String> {
    let game = GameInstall::open(dir).map_err(|e| match e {
        InstallError::NotAGameInstall(p) => format!(
            "{} is not a Fallout: New Vegas folder: there is no Data\\FalloutNV.esm in it.\n\
             Choose the folder that holds FalloutNV.exe and the Data folder.",
            p.display()
        ),
        InstallError::Io(p, e) => format!("{}: {e}", p.display()),
        e => e.to_string(),
    })?;
    game.check_files().map_err(|e| format!("{e}\n\nVerify the game's files (Steam: Properties, Installed Files) or reinstall the game."))?;
    let exe = std::env::current_exe().ok();
    let overlap = check_separation(home, &game, exe.as_deref());
    if !overlap.is_empty() {
        return Err(InstallError::Overlap(overlap).to_string());
    }
    Ok(game)
}

/// The player's message for a file error in the home folder `folder`: a refused write
/// (`PermissionDenied`, and `ReadOnlyFilesystem`) says which folder and what to allow; None
/// for any other error, whose reason is only in the log. When the start `stops` (the folder
/// could not even be made) the message says so; otherwise the game goes on and the message
/// says what is not kept (#9225: a player's writes into `Documents\My Games\NVForever` were
/// refused, "Access is denied. (os error 5)", while the same home was read). `{folder}` is
/// that folder, with the player's own folder as `%USERPROFILE%` ([`crate::crash::redact`]).
/// What may refuse it is a [hypothesis] from that report: the folder's permissions, and on
/// Windows its Security's Controlled folder access or a OneDrive-kept Documents folder. The
/// words name no system as the refuser, since `make_home` runs on every platform. The texts
/// are literals in `tr` so `crates/fnv-util/tests/lang_files.rs` holds every language file to them.
fn home_refused_text(kind: std::io::ErrorKind, folder: &str, stops: bool) -> Option<String> {
    use fnv_util::words::tr;
    use std::io::ErrorKind;
    matches!(kind, ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem).then(|| {
        if stops {
            tr("NVForever could not start: it was not allowed to make its folder {folder}. Check the folder's permissions (on Windows also Controlled folder access in Windows Security, and OneDrive), then start NVForever again.")
        } else {
            tr("NVForever is not allowed to write to {folder}. Until it can, saves, settings and logs are not kept and split screen cannot start. Check the folder's permissions (on Windows also Controlled folder access in Windows Security, and OneDrive), then start NVForever again.")
        }
        .replace("{folder}", folder)
    })
}

/// The first of `dirs` a file cannot be written in, with the error: a small file is made
/// there and removed. A folder that exists is not enough (#9225: Controlled Folder Access
/// lets the game read and list the folder, and refuses only the write).
fn unwritable(dirs: &[PathBuf]) -> Option<(PathBuf, std::io::Error)> {
    dirs.iter().find_map(|d| {
        let probe = d.join(format!(".nvforever-write-check-{}", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&probe) {
            Ok(f) => {
                drop(f);
                let _ = std::fs::remove_file(&probe);
                None
            }
            Err(e) => Some((d.clone(), e)),
        }
    })
}

/// The home's folders made (`benchmark`: only those it writes into, module notes) and
/// checked for writes. A refused write is told to the player with `tell` (a message box
/// at start, crash::tell_player_at_start): the folder and what to allow. A folder that
/// could not be made stops the start; one that exists but refuses writes does not (the
/// game runs without keeping what it writes there [design: a player can still play; the
/// message says what is not kept]).
fn make_home(home: &EngineHome, benchmark: bool, tell: &dyn Fn(&str)) -> Result<(), String> {
    let dirs: Vec<PathBuf> = if benchmark {
        // A benchmark process makes only what it writes into: the home, its run log's and
        // cache's folders. No saves or mods folder, and nothing brought over from an earlier
        // home (that copies saves); the next start of the game does both (#5421).
        vec![home.root.clone(), home.logs(), home.cache()]
    } else {
        std::iter::once(home.root.clone()).chain(home.subdirs()).collect()
    };
    let redact = |d: &Path| crate::crash::redact(&d.display().to_string()).into_owned();
    for d in &dirs {
        fnv_install::guard_write(d, None).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::create_dir_all(d) {
            if let Some(text) = home_refused_text(e.kind(), &redact(d), true) {
                tell(&text);
            }
            return Err(format!("{}: {e}", d.display()));
        }
    }
    if let Some((d, e)) = unwritable(&dirs) {
        eprintln!("warning: setup: NVForever's home cannot be written: {}: {e}", d.display());
        if let Some(text) = home_refused_text(e.kind(), &redact(&d), false) {
            tell(&text);
        }
    }
    Ok(())
}

/// The game install to run with (module notes). `cli` is `--data` / `NVFOREVER_DATA`.
/// `tell` shows the player a reason at start (the home cannot be written, [`make_home`]).
pub fn game_install(cli: Option<&Path>, benchmark: bool, tell: &dyn Fn(&str)) -> Result<GameInstall, String> {
    // The launcher's Home folder setting names a folder that is gone (an unplugged drive):
    // no new empty home is made there; the default is used and the log says so (#6080).
    if let Some(gone) = fnv_install::home_location::current().and_then(|c| c.missing) {
        eprintln!(
            "warning: the chosen home folder {} cannot be used (not found); using the default home. Pick it again or reset it on the launcher's Game folder page.",
            gone.display()
        );
    }
    let home = EngineHome::user().ok_or("no folder for NVForever's settings and saves could be found (set NVFOREVER_HOME)")?;
    make_home(&home, benchmark, tell)?;
    if let Some(old) = EngineHome::legacy().filter(|_| !benchmark) {
        match home.adopt_legacy(&old) {
            Ok(saves) if !saves.is_empty() => {
                eprintln!("setup: copied {} save(s) from {} to {}", saves.len(), old.saves().display(), home.saves().display())
            }
            Ok(_) => {}
            Err(e) => eprintln!("setup: the earlier settings and saves were not brought over: {e}"),
        }
    }
    if let Some(dir) = cli {
        return validate(dir, &home);
    }
    // Started from Mod Organizer 2: the game its instance manages, where it shows the mods
    // (never stored; the INI's folder is for other starts).
    if let Some(dir) = fnv_install::mo2::game_dir() {
        eprintln!("setup: Mod Organizer 2 start: game folder from its instance ({})", dir.display());
        return validate(&dir, &home).map_err(|e| {
            format!("The game folder Mod Organizer 2 manages ({}) cannot be used:\n\n{e}", dir.display())
        });
    }
    let cfg = Config::load(&home).map_err(|e| e.to_string())?;
    let mut problem = None;
    if let Some(dir) = &cfg.game_dir {
        match validate(dir, &home) {
            Ok(g) => return Ok(g),
            Err(e) => {
                problem = Some(format!(
                    "The Fallout: New Vegas folder set in {}\n({}) cannot be used:\n\n{e}",
                    home.config_file().display(),
                    dir.display()
                ))
            }
        }
    }
    let game = ask(&home, problem)?;
    Config { game_dir: Some(game.root.clone()), ..cfg }.save(&home, Some(&game)).map_err(|e| e.to_string())?;
    eprintln!("setup: game folder {} stored in {}", game.root.display(), home.config_file().display());
    Ok(game)
}

/// The code page of the game's text for this run (`fnv_util::text::chosen`, #1439):
/// `NVF_CODE_PAGE`, else `[Text] CodePage` of the home's NVForever.ini, else
/// Windows-1252. Set before any of the game's text is read. The flag says whether one of
/// the two named it; when neither did, [`guess_code_page`] may change it once the
/// plugins are open. Read the optional CJK font path from the same INI.
pub fn text_code_page() -> Result<(fnv_util::text::CodePage, bool, Option<PathBuf>), String> {
    let (ini, cjk_font_path) = EngineHome::user().and_then(|home| {
        let cfg = Config::load(&home).ok()?;
        let cjk_font_path = cfg.cjk_font_path.map(|path| home.root.join(path));
        Some((cfg.code_page, cjk_font_path))
    }).unwrap_or_default();
    fnv_util::text::configured(ini.as_deref())
        .map(|page| (page.unwrap_or_default(), page.is_some(), cjk_font_path))
}

/// The code page read from the plugins' own text when no setting names one (#1443,
/// `fnv_esm::text_guess`): set and said in the log when it is not the default. Runs after
/// the plugins are opened and before their record text is decoded. False: the text tells
/// none.
pub fn guess_code_page(plugins: &[fnv_esm::Plugin]) -> bool {
    let g = fnv_esm::text_guess::guess(plugins);
    let Some(c) = g.code_page else { return false };
    eprintln!(
        "setup: game text read as {c}, found in the plugins' text ({}); set [Text] CodePage in NVForever.ini to choose another",
        g.supporting_plugins().join(", ")
    );
    fnv_util::text::set_code_page(c);
    true
}

/// The language Steam installed the game in (`fnv_install::steam`, #1443): its code page
/// and the language of NVForever's own words, said in the log when it is not English.
/// `data` is the game's `Data` folder; `None` outside a Steam library or for a language
/// this build does not know.
pub fn steam_language(data: &std::path::Path) -> Option<(fnv_util::text::CodePage, Option<&'static str>)> {
    let name = fnv_install::steam::manifest_language(data.parent()?)?;
    let found = fnv_util::words::for_steam_language(&name);
    match found {
        Some((page, _)) if name != "english" => eprintln!("setup: Steam installed the game in {name} ({page}), used when no setting and no plugin text names a code page"),
        None => eprintln!("setup: Steam installed the game in {name}, a language this build does not know; the code page comes from the plugins' text"),
        _ => {}
    }
    found
}

/// The code page Steam's language names (`steam_language`), set when no setting names one.
pub fn use_code_page(page: fnv_util::text::CodePage) {
    fnv_util::text::set_code_page(page);
}

/// NVForever's own words in the language Steam installed the game in, when its file was
/// read and the run reads the game's text in that language's code page; else in the
/// language of the game's text (#1948,
/// `fnv_util::words::follow_code_page`): chosen and said in the log when the run's code
/// page names a language and its file was read. Runs after the code page is settled and
/// before NVForever.ini's rows are applied, so a `language=` there wins.
pub fn follow_text_language(steam: Option<(fnv_util::text::CodePage, Option<&'static str>)>) {
    let page = fnv_util::text::code_page();
    if let Some((steam_page, Some(id))) = steam.filter(|s| s.0 == page) {
        if let Some(id) = fnv_util::words::follow_language(id) {
            eprintln!("setup: NVForever's own words in {id}, the language Steam installed the game in ({steam_page}); set language in NVForever.ini or on the settings page to choose another");
            return;
        }
    }
    if let Some(id) = fnv_util::words::follow_code_page(page) {
        eprintln!("setup: NVForever's own words in {id}, the language of the game's text ({page}); set language in NVForever.ini or on the settings page to choose another");
    }
}

/// Draw the fonts the install's `Fallout_default.ini` names in `[Fonts]` (`sFontFile_N`),
/// not always the English install's files (#1439). The file is in the game's own folder,
/// read-only input; the per-user `My Games\FalloutNV` copy is never read
/// (docs/design/install-layout.md). A localized install pointing these at its own files is
/// [hypothesis: no localized install looked at, observer check 77].
pub fn install_fonts(game: &GameInstall, cjk_font_path: Option<PathBuf>) {
    nvf_play::interface::set_cjk_font_path(cjk_font_path);
    let Some(text) = fnv_install::child_ci(&game.root, "Fallout_default.ini").and_then(|p| std::fs::read(p).ok()) else {
        return;
    };
    let fonts = nvf_play::interface::fonts_in_ini(&fnv_util::text::code_page().decode(&text));
    for (n, (own, default)) in fonts.iter().zip(nvf_play::interface::FONT_FILES).enumerate() {
        if let Some(own) = own.as_deref().filter(|own| !own.eq_ignore_ascii_case(default)) {
            eprintln!("setup: font {} read from {own} (the install's Fallout_default.ini)", n + 1);
        }
    }
    nvf_play::interface::set_font_files(fonts);
}

#[cfg(windows)]
const INTRO: &str = "Welcome to NVForever.\n\n\
    NVForever runs on your own copy of Fallout: New Vegas and only reads its files; it never \
    changes the game's folder.\n\n\
    Choose the game's folder next: the one that holds FalloutNV.exe and the Data folder, \
    for example\nF:\\SteamLibrary\\steamapps\\common\\Fallout New Vegas\n\n\
    It is remembered for later starts.";

/// Usual places of the game, to open the folder dialog at [our choice: Steam's default
/// library and GOG's default folder].
#[cfg(windows)]
fn likely_start() -> Option<std::path::PathBuf> {
    [
        r"C:\Program Files (x86)\Steam\steamapps\common\Fallout New Vegas",
        r"C:\GOG Games\Fallout New Vegas",
        r"C:\Program Files (x86)\Steam\steamapps\common",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .find(|p| p.is_dir())
}

/// Ask for the game's folder in the system's dialogs until it can be used or the player
/// gives up. `problem` says why the stored folder was refused.
#[cfg(windows)]
fn ask(home: &EngineHome, problem: Option<String>) -> Result<GameInstall, String> {
    use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let confirm = |level: MessageLevel, text: &str| {
        let r = MessageDialog::new().set_title("NVForever").set_level(level).set_description(text).set_buttons(MessageButtons::OkCancel).show();
        matches!(r, MessageDialogResult::Ok)
    };
    let cancelled = || format!("no Fallout: New Vegas folder was chosen; NVForever needs one (it is stored in {})", home.config_file().display());
    let (level, text) = match &problem {
        Some(p) => (MessageLevel::Warning, format!("{p}\n\nChoose the game's folder again.")),
        None => (MessageLevel::Info, INTRO.to_string()),
    };
    if !confirm(level, &text) {
        return Err(problem.unwrap_or_else(cancelled));
    }
    loop {
        let mut dialog = FileDialog::new().set_title("Choose your Fallout: New Vegas folder");
        if let Some(start) = likely_start() {
            dialog = dialog.set_directory(start);
        }
        let Some(dir) = dialog.pick_folder() else { return Err(cancelled()) };
        match validate(&dir, home) {
            Ok(g) => return Ok(g),
            Err(e) => {
                if !confirm(MessageLevel::Error, &format!("{e}\n\nChoose another folder?")) {
                    return Err(e);
                }
            }
        }
    }
}

/// No dialogs here yet: say where the folder goes.
#[cfg(not(windows))]
fn ask(home: &EngineHome, problem: Option<String>) -> Result<GameInstall, String> {
    let how = format!(
        "pass --data <Fallout New Vegas folder>, or set Path= under [Game] in {}",
        home.config_file().display()
    );
    Err(match problem {
        Some(p) => format!("{p}\n{how}"),
        None => format!("no Fallout: New Vegas folder is set: {how}"),
    })
}

/// The plugins to load, in order, from the home's `plugins.txt` (made or given new lines
/// here); says what the player may want to know about it.
pub fn plugin_list(game: &GameInstall) -> Result<Vec<String>, String> {
    // Started from Mod Organizer 2: its profile's plugins, and the home's list is left alone.
    if let Some((file, s)) = fnv_install::mo2::sync(game).map_err(|e| e.to_string())? {
        eprintln!("setup: Mod Organizer 2 start: plugins from its profile ({})", file.display());
        if !s.missing.is_empty() {
            eprintln!("setup: plugins on in Mod Organizer 2 but not in Data, skipped: {}", s.missing.join(", "));
        }
        if s.base_forced {
            eprintln!("setup: FalloutNV.esm loads first whatever Mod Organizer 2's order says");
        }
        eprintln!("setup: plugins: {}", s.load.join(", "));
        return Ok(s.load);
    }
    let home = EngineHome::user().ok_or("no folder for NVForever's settings and saves could be found (set NVFOREVER_HOME)")?;
    let file = home.plugins_file();
    let s = fnv_install::plugins::sync(&home, game).map_err(|e| e.to_string())?;
    if s.written {
        eprintln!("setup: plugin list written: {}", file.display());
    }
    let off: Vec<&String> = s.added.iter().filter(|a| !s.load.contains(a)).collect();
    if !off.is_empty() {
        eprintln!(
            "setup: plugins found in Data and left off (turn them on with a * in {}): {}",
            file.display(),
            off.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        );
    }
    if !s.missing.is_empty() {
        eprintln!("setup: plugins turned on in {} but in neither Data nor {}, skipped: {}", file.display(), home.mods().display(), s.missing.join(", "));
    }
    if s.base_forced {
        eprintln!("setup: FalloutNV.esm loads first whatever {} says", file.display());
    }
    if !s.from_mods.is_empty() {
        eprintln!("setup: plugins from {}: {}", home.mods().display(), s.from_mods.join(", "));
    }
    eprintln!("setup: plugins: {}", s.load.join(", "));
    Ok(s.load)
}

/// Optional user SDL controller mapping file in NVForever's home directory
/// (`gamecontrollerdb.txt`), loaded by vendored `gilrs` before `SDL_GAMECONTROLLERCONFIG_FILE`
/// and `SDL_GAMECONTROLLERCONFIG` (#4858, [design]).
pub fn user_controller_db() -> Option<PathBuf> {
    let home = EngineHome::user()?;
    user_controller_db_in(&home.root)
}

fn user_controller_db_in(root: &Path) -> Option<PathBuf> {
    let path = root.join("gamecontrollerdb.txt");
    path.is_file().then_some(path)
}

/// Whether a start uses the launcher's mods folder: not when Mod Organizer 2 started it
/// (`mo2_start`: its virtual file system shows MO2's mods in Data), unless the start names
/// launcher mod folders itself (`--mod-layer`) (#6738, docs/mod-organizer-2.md).
pub fn launcher_mods_used(mo2_start: bool, mod_layers_given: bool) -> bool {
    !mo2_start || mod_layers_given
}

/// Which folders under `mods_dir` are layered for a start without `--mo2`:
/// - `--mod-layer` given: those exact folders, lowest priority first;
/// - `--no-mod-layers` given: none (all mod folders disabled — do not fall back to
///   loading every folder in `mods_dir`);
/// - neither given: every folder under `mods_dir` in name order (`mod_folder_layers`).
pub fn resolve_launcher_layers(
    mo2: bool,
    mod_layers: &[PathBuf],
    no_mod_layers: bool,
    mods_dir: &Path,
) -> Vec<PathBuf> {
    if mo2 {
        Vec::new()
    } else if !mod_layers.is_empty() {
        mod_layers.to_vec()
    } else if no_mod_layers {
        Vec::new()
    } else if mods_dir.is_dir() {
        fnv_install::plugins::mod_folder_layers(mods_dir)
    } else {
        Vec::new()
    }
}

/// The start's line about the launcher's mods folder (#6738).
pub fn launcher_mods_line(used: bool, mo2_start: bool, mod_layers_given: bool, layers: usize) -> String {
    if !used {
        return "setup: launcher mods folder: not used (Mod Organizer 2 start: its mods are in Data)".into();
    }
    let how = if mod_layers_given { "the launcher's enabled folders" } else { "every folder, in name order" };
    let mo2 = if mo2_start { ", over Mod Organizer 2's" } else { "" };
    format!("setup: launcher mods folder: {layers} folder(s) layered ({how}{mo2})")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #9225: a refused write in the home gives the player a message naming the folder and
    /// what to allow (the start going on, or stopped when the folder could not be made);
    /// any other file error gives none, its reason only in the log.
    #[test]
    fn a_refused_home_write_names_the_folder_and_what_to_allow() {
        use std::io::ErrorKind;
        let folder = r"%USERPROFILE%\Documents\My Games\NVForever";
        for kind in [ErrorKind::PermissionDenied, ErrorKind::ReadOnlyFilesystem] {
            for stops in [false, true] {
                let text = home_refused_text(kind, folder, stops).unwrap_or_else(|| panic!("{kind:?}: no message"));
                assert!(text.contains(folder) && text.contains("Controlled folder access") && !text.contains("{folder}"), "{kind:?}: {text}");
                assert_eq!(text.contains("could not start"), stops, "{text}");
            }
        }
        for kind in [ErrorKind::NotFound, ErrorKind::Other, ErrorKind::StorageFull, ErrorKind::AlreadyExists] {
            assert_eq!(home_refused_text(kind, folder, false), None, "{kind:?}");
        }
    }

    /// The write check: a folder a file can be made in passes and is left as it was; one that
    /// cannot (here: not there) is named with its error.
    #[test]
    fn the_write_check_names_the_first_folder_that_refuses() {
        let t = std::env::temp_dir().join(format!("nvf-write-check-{}", std::process::id()));
        let ok = t.join("ok");
        std::fs::create_dir_all(&ok).unwrap();
        assert!(unwritable(std::slice::from_ref(&ok)).is_none());
        assert_eq!(std::fs::read_dir(&ok).unwrap().count(), 0, "the check's file is removed");
        let gone = t.join("gone");
        let (d, e) = unwritable(&[ok.clone(), gone.clone(), t.join("also-gone")]).expect("a folder that is not there cannot be written");
        assert_eq!((d, e.kind()), (gone, std::io::ErrorKind::NotFound));
        let _ = std::fs::remove_dir_all(&t);
    }

    /// #6738: a start from Mod Organizer 2 layers none of the launcher's mod folders unless
    /// it names them; every other start uses them; the log line says which.
    #[test]
    fn mo2_start_uses_no_launcher_mods() {
        assert!(!launcher_mods_used(true, false));
        assert!(launcher_mods_used(true, true));
        assert!(launcher_mods_used(false, false));
        assert!(launcher_mods_used(false, true));
        assert_eq!(launcher_mods_line(false, true, false, 0), "setup: launcher mods folder: not used (Mod Organizer 2 start: its mods are in Data)");
        assert_eq!(launcher_mods_line(true, false, false, 3), "setup: launcher mods folder: 3 folder(s) layered (every folder, in name order)");
        assert_eq!(launcher_mods_line(true, false, true, 2), "setup: launcher mods folder: 2 folder(s) layered (the launcher's enabled folders)");
        assert_eq!(launcher_mods_line(true, true, true, 1), "setup: launcher mods folder: 1 folder(s) layered (the launcher's enabled folders, over Mod Organizer 2's)");
    }

    #[test]
    fn no_mod_layers_suppresses_folder_fallback() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mods_dir = std::env::temp_dir().join(format!("nvf-no-mod-layers-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(mods_dir.join("Alpha")).unwrap();
        std::fs::create_dir_all(mods_dir.join("Beta")).unwrap();

        // Direct CLI launch (neither flag): falls back to every folder in name order.
        let fallback = resolve_launcher_layers(false, &[], false, &mods_dir);
        assert_eq!(fallback, vec![mods_dir.join("Alpha"), mods_dir.join("Beta")]);

        // Launcher start with all folders disabled (--no-mod-layers): loads zero mod folders.
        let disabled = resolve_launcher_layers(false, &[], true, &mods_dir);
        assert!(disabled.is_empty());

        // Explicit --mod-layer list: keeps the exact order given.
        let explicit = vec![mods_dir.join("Beta")];
        assert_eq!(resolve_launcher_layers(false, &explicit, false, &mods_dir), explicit);
        assert_eq!(resolve_launcher_layers(false, &explicit, true, &mods_dir), explicit);

        // --mo2 ignores launcher mod folders regardless of flags.
        assert!(resolve_launcher_layers(true, &explicit, false, &mods_dir).is_empty());

        let _ = std::fs::remove_dir_all(&mods_dir);
    }

    #[test]
    fn user_controller_db_in_returns_file_when_present() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nvf-setup-pad-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(user_controller_db_in(&dir), None);

        let db = dir.join("gamecontrollerdb.txt");
        std::fs::write(&db, "# custom\n").unwrap();
        assert_eq!(user_controller_db_in(&dir), Some(db));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
