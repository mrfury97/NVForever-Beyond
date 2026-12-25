//! Per-package loading decisions and config values in the anchored engine home.

use fnv_codemod::{ConfigKey, ConfigValue};
use fnv_vfs::anchored::{AnchoredDir, PackageIdentity};
use nvf_settings_layout::codemod_dev;
use std::{
    ffi::OsStr,
    io::{self, Write},
    path::{Path, PathBuf},
};

// Match fnv_codemod's config reader.
const INI: &str = "codemods.ini";
const MAX_INI_BYTES: usize = 256 * 1024;
const MAX_TEXT_BYTES: usize = 4096;
const ENABLED: &str = "CodeMods";
const APPROVED: &str = "CodeModPermissions";
const NET_APPROVED: &str = "CodeModNetworkApproved";

pub(super) struct Home {
    pub(super) path: PathBuf,
    identity: PackageIdentity,
}

impl Home {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            path: path.to_owned(),
            identity: AnchoredDir::open(path)?.identity()?,
        })
    }

    fn anchor(&self) -> io::Result<AnchoredDir> {
        let dir = AnchoredDir::open(&self.path)?;
        if dir.identity()? != self.identity {
            return Err(io::Error::other("code-mod settings directory changed"));
        }
        Ok(dir)
    }

    pub(super) fn read(&self) -> io::Result<Ini> {
        Ini::read(&self.anchor()?)
    }

    pub(super) fn edit(&self, edits: &[(&str, &str, &str)]) -> io::Result<Ini> {
        let anchor = self.anchor()?;
        let mut ini = Ini::read(&anchor)?;
        for &(section, key, value) in edits {
            ini.set(section, key, value);
        }
        if ini.0.len() > MAX_INI_BYTES {
            return Err(io::Error::other("code-mod settings are too large"));
        }
        fnv_install::guard_write(&self.path.join(INI), None).map_err(io::Error::other)?;
        anchor.publish(OsStr::new(INI), |file| file.write_all(ini.0.as_bytes()))?;
        Ok(ini)
    }
}

#[derive(Default)]
pub(super) struct Ini(String);

impl Ini {
    fn read(dir: &AnchoredDir) -> io::Result<Self> {
        match dir.open_file(OsStr::new(INI), true) {
            Ok((file, meta)) => {
                let bytes = fnv_codemod::read_bounded_handle(file, meta, MAX_INI_BYTES)?;
                String::from_utf8(bytes)
                    .map(|text| Self(text.trim_start_matches('\u{feff}').to_owned()))
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        let mut inside = false;
        self.0
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.starts_with('[') {
                    inside = header(line) == Some(section);
                }
                if !inside {
                    return None;
                }
                let (k, value) = line.split_once('=')?;
                (k.trim() == key).then(|| value.trim())
            })
            .last()
    }

    fn set(&mut self, section: &str, key: &str, value: &str) {
        let mut lines: Vec<_> = self.0.lines().collect();
        let at = lines
            .iter()
            .rposition(|line| header(line.trim()) == Some(section));
        let assignment = format!("{key}={value}");
        if let Some(at) = at {
            let end = lines[at + 1..]
                .iter()
                .position(|line| line.trim().starts_with('['))
                .map_or(lines.len(), |n| at + 1 + n);
            let last_key = lines[at + 1..end]
                .iter()
                .rposition(|line| line.split_once('=').is_some_and(|(k, _)| k.trim() == key));
            if let Some(index) = last_key {
                lines[at + 1 + index] = &assignment;
            } else {
                lines.insert(end, &assignment);
            }
            self.0 = lines.join("\n") + "\n";
        } else {
            if !self.0.is_empty() && !self.0.ends_with('\n') {
                self.0.push('\n');
            }
            self.0.push_str(&format!("[{section}]\n{assignment}\n"));
        }
    }

    pub(super) fn enabled(&self, id: &str, permissions: &str) -> bool {
        self.get(ENABLED, id) == Some("1") && self.get(APPROVED, id) == Some(permissions)
    }

    /// Switched on, with an approval of some permissions on record: what developer mode's
    /// refresh takes without asking again (#8186).
    pub(super) fn approved_before(&self, id: &str) -> bool {
        self.switched_on(id) && self.get(APPROVED, id).is_some()
    }

    /// The mod's own on/off row says on, approved or not.
    pub(super) fn switched_on(&self, id: &str) -> bool {
        self.get(ENABLED, id) == Some("1")
    }

    /// The developer's refresh key, as the file names it.
    pub(super) fn refresh_key(&self) -> Option<&str> {
        self.get(ENABLED, codemod_dev::REFRESH_KEY).filter(|key| !key.is_empty())
    }

    /// "Reload when files change": on unless the file says `0`.
    pub(super) fn file_reload(&self) -> bool {
        self.get(ENABLED, codemod_dev::FILE_RELOAD) != Some("0")
    }

    pub(super) fn enable(home: &Home, id: &str, approved: Option<&str>) -> io::Result<Self> {
        if let Some(permissions) = approved {
            home.edit(&[(ENABLED, id, "1"), (APPROVED, id, permissions)])
        } else {
            home.edit(&[(ENABLED, id, "0")])
        }
    }

    pub(super) fn network_approved(&self, id: &str, expected_sig: &str) -> bool {
        !expected_sig.is_empty() && self.get(NET_APPROVED, id) == Some(expected_sig)
    }

    pub(super) fn set_network_approved(
        home: &Home,
        id: &str,
        approved_sig: Option<&str>,
    ) -> io::Result<Self> {
        home.edit(&[(NET_APPROVED, id, approved_sig.unwrap_or(""))])
    }

    pub(super) fn value(&self, id: &str, key: &str, row: &ConfigKey) -> String {
        self.get(id, key)
            .and_then(|text| validated_text(row, text))
            .unwrap_or_else(|| display(&row.default))
    }
}

fn header(line: &str) -> Option<&str> {
    line.strip_prefix('[')?.strip_suffix(']')
}

pub(crate) fn display(value: &ConfigValue) -> String {
    match value {
        ConfigValue::Float(v) => v.to_string(),
        ConfigValue::Int(v) => v.to_string(),
        ConfigValue::Bool(v) => v.to_string(),
        ConfigValue::Text(v) => v.clone(),
    }
}

pub(super) fn validated_text(row: &ConfigKey, text: &str) -> Option<String> {
    match &row.default {
        ConfigValue::Float(_) => {
            let v = text.trim().parse::<f64>().ok()?;
            let below = matches!(row.min, Some(ConfigValue::Float(min)) if v < min);
            let above = matches!(row.max, Some(ConfigValue::Float(max)) if v > max);
            (v.is_finite() && !below && !above).then(|| v.to_string())
        }
        ConfigValue::Int(_) => {
            let v = text.trim().parse::<i64>().ok()?;
            let below = matches!(row.min, Some(ConfigValue::Int(min)) if v < min);
            let above = matches!(row.max, Some(ConfigValue::Int(max)) if v > max);
            (!below && !above).then(|| v.to_string())
        }
        ConfigValue::Bool(_) => match text {
            "true" | "1" => Some("true".into()),
            "false" | "0" => Some("false".into()),
            _ => None,
        },
        ConfigValue::Text(_) => {
            (text.len() <= MAX_TEXT_BYTES && text.trim() == text && !text.contains(['\r', '\n']))
                .then(|| text.to_owned())
        }
    }
}

#[cfg(test)]
mod launcher_tests {
    use super::Ini;

    /// The text the launcher writes on turning mods on (nvf-launcher `codemods/needs/tests.rs`,
    /// `WRITTEN`) is read as on and approved.
    #[test]
    fn what_the_launcher_writes_turns_the_mods_on() {
        let ini = Ini("; kept\n[CodeMods]\nRefresh_Key=F9\nother-mod=1\ndep-mod=1\ntop-mod=1\n[dep-mod]\nspeed=2\n[CodeModPermissions]\ndep-mod=\ntop-mod=events, game.read\n".into());
        assert!(ini.enabled("dep-mod", ""));
        assert!(ini.enabled("top-mod", "events, game.read"));
        assert!(!ini.enabled("top-mod", "events"));
        assert!(!ini.enabled("other-mod", ""));
    }

    /// The approval text is the game's `permissions()`; the launcher's twin
    /// (nvf-launcher `codemods/needs/tests.rs`, `the_approval_is_written_in_the_games_order`)
    /// holds its own to the same text.
    #[test]
    fn the_approval_is_written_in_the_games_order() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("codemods/twin-mod");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mod.wasm"), b"\0asm\x0d\0\x01\0").unwrap();
        std::fs::write(
            folder.join("codemod.toml"),
            concat!(
                "id = \"twin-mod\"\nname = \"Twin\"\nversion = \"1.0.0\"\napi = \"0.1\"\n",
                "component = \"mod.wasm\"\nfunction-prefix = \"Twin_\"\nauthors = [\"A\"]\n",
                "license = \"MIT\"\ndescription = \"Twin\"\n",
                "permissions = [\"save\", \"game.read\", \"events\"]\n",
            ),
        )
        .unwrap();
        let found =
            fnv_codemod::discover_with_home(Some(home.path()), None, &Default::default()).unwrap();
        let package = found.packages.get("twin-mod").expect("discovered");
        assert_eq!(crate::codemods::permissions(package), "events, game.read, save");
    }
}
