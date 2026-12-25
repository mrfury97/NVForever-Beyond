//! Developer mode's stored options (#8186): `[CodeMods]` of the home's `codemods.ini`.

use super::install;
use fnv_install::{ini_get, ini_pairs, ini_set, EngineHome};
use nvf_settings_layout::codemod_dev as rows;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub mode: bool,
    /// The developer options pop-up has been accepted once.
    pub seen: bool,
    /// The refresh key's name; empty: none.
    pub key: String,
    pub file_reload: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: false,
            seen: false,
            key: String::new(),
            file_reload: true,
        }
    }
}

impl Options {
    fn parse(ini: &str) -> Self {
        // The last line counts, as in the game's reader.
        let pairs = ini_pairs(ini, rows::SECTION);
        let last = |key: &str| {
            pairs
                .iter()
                .rfind(|(k, _)| k == key)
                .map(|(_, value)| value.as_str())
        };
        Self {
            mode: last(rows::DEVELOPER_MODE) == Some("1"),
            seen: last(rows::NOTICE_SEEN) == Some("1"),
            key: last(rows::REFRESH_KEY).unwrap_or_default().to_owned(),
            file_reload: last(rows::FILE_RELOAD) != Some("0"),
        }
    }

    fn edit(&self, ini: &str) -> String {
        let bit = |on| if on { "1" } else { "0" };
        [
            (rows::DEVELOPER_MODE, bit(self.mode)),
            (rows::NOTICE_SEEN, bit(self.seen)),
            (rows::REFRESH_KEY, self.key.as_str()),
            (rows::FILE_RELOAD, bit(self.file_reload)),
        ]
        .iter()
        .fold(ini.to_owned(), |text, (key, value)| {
            ini_set(&text, rows::SECTION, key, value)
        })
    }
}

pub(crate) fn read(home: &EngineHome) -> Result<Options, String> {
    install::switches_text(home).map(|ini| Options::parse(&ini))
}

pub(crate) fn write(home: &EngineHome, options: &Options) -> Result<(), String> {
    install::edit_switches(home, |ini| options.edit(ini))
}

/// What the launcher's Play adds to the game's arguments: developer mode, which the Code Mods
/// page (shown for everyone since #8194) turns on and off.
pub(crate) fn launch_args(home: &EngineHome) -> Vec<String> {
    if read(home).is_ok_and(|options| options.mode) {
        vec!["--codemod-dev".into()]
    } else {
        Vec::new()
    }
}

/// The game control that has `key` in NVForever.ini (`ini`), else by default: that control
/// wins over the refresh key.
pub(crate) fn control_using(ini: &str, key: &str) -> Option<&'static str> {
    if key.is_empty() {
        return None;
    }
    rows::DEFAULT_CONTROL_KEYS
        .iter()
        .find(|(control, default)| {
            let value = ini_get(ini, "Controls", control);
            // A key and a mouse button, comma apart.
            value
                .as_deref()
                .unwrap_or(default)
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(key))
        })
        .map(|(control, _)| *control)
}

/// The game's name for a key pressed in the launcher; `None` for a key the game does not
/// bind, and for Escape.
pub(crate) fn key_name(key: eframe::egui::Key) -> Option<&'static str> {
    use eframe::egui::Key;
    let name = match key {
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::PageUp => "Page Up",
        Key::PageDown => "Page Down",
        Key::Minus => "Minus",
        Key::Equals => "Equals",
        Key::OpenBracket => "Left Bracket",
        Key::CloseBracket => "Right Bracket",
        Key::Semicolon => "Semicolon",
        Key::Quote => "Apostrophe",
        Key::Backslash => "Backslash",
        Key::Comma => "Comma",
        Key::Period => "Period",
        Key::Slash => "Slash",
        Key::Backtick => "`",
        other => other.name(),
    };
    rows::KEY_NAMES.iter().find(|known| **known == name).copied()
}

/// A home in a temporary folder of its own, removed with the guard.
#[cfg(test)]
pub(super) struct TempHome(std::path::PathBuf);

#[cfg(test)]
impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
pub(super) fn temp_home() -> (TempHome, EngineHome) {
    let path = std::env::temp_dir().join(format!("nvf-codemod-dev-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).unwrap();
    (TempHome(path.clone()), EngineHome::new(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Key;

    #[test]
    fn developer_mode_is_off_with_no_key_and_file_reload_by_default() {
        let (_temp, home) = temp_home();
        assert_eq!(read(&home).unwrap(), Options::default());
        assert!(!Options::default().mode && Options::default().file_reload);
        assert!(launch_args(&home).is_empty());
    }

    #[test]
    fn options_are_stored_beside_the_mods_switches_and_play_passes_the_flag() {
        let (_temp, home) = temp_home();
        let ini = home.root.join("codemods.ini");
        let mods = "[CodeMods]\ntest-mod=1\n[CodeModPermissions]\ntest-mod=events\n";
        std::fs::write(&ini, mods).unwrap();
        let options = Options {
            mode: true,
            seen: true,
            key: "F6".into(),
            file_reload: false,
        };
        write(&home, &options).unwrap();
        assert_eq!(read(&home).unwrap(), options);
        assert_eq!(launch_args(&home), ["--codemod-dev"]);
        let text = std::fs::read_to_string(&ini).unwrap();
        assert!(text.contains("test-mod=1\n") && text.contains("test-mod=events\n"), "{text}");
        // None of the rows can be taken for a mod ID.
        for (key, _) in ini_pairs(&text, "CodeMods") {
            assert_eq!(super::super::valid_id(&key), key == "test-mod", "{key}");
        }
    }

    #[test]
    fn a_mods_own_row_and_the_developer_rows_stay_apart() {
        for key in [rows::DEVELOPER_MODE, rows::NOTICE_SEEN, rows::REFRESH_KEY, rows::FILE_RELOAD] {
            assert!(!super::super::valid_id(key), "{key}");
            assert!(!super::super::valid_id(&key.to_ascii_lowercase()), "{key}");
        }
        let (_temp, home) = temp_home();
        let ini = home.root.join("codemods.ini");
        let ids = ["developermode", "developernoticeseen", "refreshkey", "filereload"];
        let mods: String = ids.iter().map(|id| format!("{id}=1\n")).collect();
        std::fs::write(&ini, format!("[CodeMods]\n{mods}")).unwrap();
        let options = Options {
            mode: true,
            seen: true,
            key: "F6".into(),
            file_reload: false,
        };
        write(&home, &options).unwrap();
        let on = |id: &str| ini_get(&std::fs::read_to_string(&ini).unwrap(), rows::SECTION, id);
        for id in ids {
            assert_eq!(on(id).as_deref(), Some("1"), "{id}");
        }
        for id in ids {
            install::disable(&home, id).unwrap();
            assert_eq!(on(id).as_deref(), Some("0"), "{id}");
        }
        assert_eq!(read(&home).unwrap(), options);
    }

    #[test]
    fn a_game_control_on_the_key_is_named() {
        assert_eq!(control_using("", "F5"), Some("QuickSave"));
        assert_eq!(control_using("", "F6"), None);
        let ini = "[Controls]\nQuickSave=F6\nUse=Left Alt, Left Mouse\nAlways Run By Default=1\n";
        assert_eq!(control_using(ini, "F5"), None);
        assert_eq!(control_using(ini, "f6"), Some("QuickSave"));
        assert_eq!(control_using(ini, "Left Alt"), Some("Use"));
        assert_eq!(control_using(ini, ""), None);
    }

    #[test]
    fn pressed_keys_take_the_games_names() {
        for (key, name) in [
            (Key::F6, Some("F6")),
            (Key::A, Some("A")),
            (Key::Num1, Some("1")),
            (Key::ArrowUp, Some("Up")),
            (Key::Backtick, Some("`")),
            (Key::Escape, None),
            // The panel's own key.
            (Key::F8, None),
        ] {
            assert_eq!(key_name(key), name, "{key:?}");
        }
    }
}
