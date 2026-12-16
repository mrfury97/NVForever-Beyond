//! What a mod manager left in the game's `Data` folder that changes what NVForever mounts
//! (#7951): read only, nothing here writes anywhere.
//!
//! Vortex deploys each mod from its own staging folder into `Data` as hard links, or as
//! symbolic links when the staging folder is on another drive (docs/design/vortex.md). Its
//! files are then the game's files as far as any reader of `Data` can tell, so the mount
//! needs nothing special for them ([`crate::Vfs`] follows links). What it cannot tell on
//! its own, and a run says in plain words:
//!
//! - a base archive Vortex replaced with a mod's copy: Vortex keeps the game's file beside
//!   it as `<name>.vortex_backup` [documented: Vortex `LinkingDeployment.ts`, `BACKUP_TAG =
//!   ".vortex_backup"`, appended to the game file a deployment moves aside]. A rewritten
//!   base archive that lacks files the game's own lists is the first hypothesis of #7951;
//! - a base archive that is a symbolic link, and where it points;
//! - the plugins Vortex put into `Data` that NVForever's own load order has off. NVForever
//!   reads its own `plugins.txt`, never the original game's (docs/design/install-layout.md),
//!   which is where Vortex writes its load order [hypothesis: Vortex's gamebryo plugin
//!   management, not read], so a mod turned on in Vortex (TTW) is off here until the
//!   player turns it on. Its archives are then not mounted (the #6085 log's `archives:`
//!   line has none of TTW's).
//!
//! Signs that Vortex set the folder up: a `.vortex_backup` file, Vortex's BSA redirection
//! archive `Vortex - BSA Redirection.bsa` [documented: Vortex
//! `extensions/gamebryo-archive-invalidation/src/constants.ts`, `REDIRECTION_FILE`], or a
//! `vortex.deployment*.json` file [hypothesis: the name of Vortex's deployment manifest,
//! not checked against its source].

use std::path::{Path, PathBuf};

/// The suffix Vortex gives the game file it moves aside for a mod's copy [documented:
/// Vortex `LinkingDeployment.ts`, `BACKUP_TAG`].
pub const VORTEX_BACKUP_SUFFIX: &str = ".vortex_backup";

/// Vortex's archive-invalidation archive for Fallout 3 and New Vegas [documented: Vortex
/// `extensions/gamebryo-archive-invalidation/src/constants.ts`, `REDIRECTION_FILE`]. It
/// holds one placeholder file and is put first in `SArchiveList` by Vortex's INI tweak.
pub const VORTEX_REDIRECTION_ARCHIVE: &str = "Vortex - BSA Redirection.bsa";

/// What [`DataSetup::inspect`] found at the top of `Data`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataSetup {
    /// The files that show Vortex set the folder up, as named in `Data`.
    pub vortex_signs: Vec<String>,
    /// Base archives (of the list given) with a Vortex backup beside them: the archive in
    /// `Data` is a mod's copy, the backup the game's own.
    pub replaced_base: Vec<String>,
    /// Base archives that are symbolic links, and the file each points to.
    pub linked_base: Vec<(String, PathBuf)>,
    /// Plugins in `Data` that are not in the active load order, in name order.
    pub plugins_off: Vec<String>,
}

impl DataSetup {
    /// Look at the top of `data_dir`: `base` are the base archive names (the run's list),
    /// `active` the plugins the run loads. Names match without case. A folder that cannot
    /// be read gives an empty result.
    pub fn inspect<S: AsRef<str>>(data_dir: &Path, base: &[S], active: &[S]) -> DataSetup {
        let mut names: Vec<String> = std::fs::read_dir(data_dir)
            .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort_by_key(|n| n.to_ascii_lowercase());
        let has = |n: &str| names.iter().any(|o| o.eq_ignore_ascii_case(n));
        let mut out = DataSetup::default();
        for n in &names {
            let l = n.to_ascii_lowercase();
            if l.ends_with(VORTEX_BACKUP_SUFFIX) || l.eq_ignore_ascii_case(VORTEX_REDIRECTION_ARCHIVE) || (l.starts_with("vortex.deployment") && l.ends_with(".json")) {
                out.vortex_signs.push(n.clone());
            }
            if (l.ends_with(".esm") || l.ends_with(".esp")) && !active.iter().any(|a| a.as_ref().eq_ignore_ascii_case(n)) && std::fs::metadata(data_dir.join(n)).is_ok_and(|m| m.is_file()) {
                out.plugins_off.push(n.clone());
            }
        }
        for b in base {
            let b = b.as_ref();
            let Some(name) = names.iter().find(|n| n.eq_ignore_ascii_case(b)) else { continue };
            if has(&format!("{name}{VORTEX_BACKUP_SUFFIX}")) {
                out.replaced_base.push(name.clone());
            }
            let path = data_dir.join(name);
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                if let Ok(target) = std::fs::read_link(&path) {
                    out.linked_base.push((name.clone(), target));
                }
            }
        }
        out
    }

    /// Whether Vortex set the folder up (one of its files is there).
    pub fn by_vortex(&self) -> bool {
        !self.vortex_signs.is_empty()
    }

    /// The lines a run logs, each with whether it is a warning: nothing for a folder no
    /// mod manager touched.
    pub fn report(&self) -> Vec<(bool, String)> {
        let mut out = Vec::new();
        if self.by_vortex() {
            out.push((false, format!("Data was set up by Vortex ({}); NVForever reads the files Vortex put there, linked or not", self.vortex_signs.join(", "))));
        }
        for name in &self.replaced_base {
            out.push((
                true,
                format!(
                    "{name} in Data is a mod's copy, not the game's own (Vortex kept the game's as {name}{VORTEX_BACKUP_SUFFIX}). Base-game models and textures missing from that copy show as error markers. If they do: in Vortex, disable the mod that provides {name} and deploy again, or verify the game files in Steam (#7951)"
                ),
            ));
        }
        for (name, target) in &self.linked_base {
            out.push((false, format!("{name} in Data is a link to {}", target.display())));
        }
        if self.by_vortex() && !self.plugins_off.is_empty() {
            out.push((
                true,
                format!(
                    "{} plugin(s) in Data are off in NVForever's own load order, so they and their archives are not loaded: {}. NVForever does not read Vortex's load order: turn them on in the launcher's Mods page (or in NVForever's plugins.txt)",
                    self.plugins_off.len(),
                    self.plugins_off.join(", ")
                ),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-vfs-setup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const BASE: [&str; 2] = ["Fallout - Meshes.bsa", "Fallout - Misc.bsa"];

    #[test]
    fn a_stock_folder_reports_nothing() {
        let d = dir("stock");
        for n in ["FalloutNV.esm", "Fallout - Meshes.bsa", "Fallout - Misc.bsa", "Update.bsa"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let s = DataSetup::inspect(&d, &BASE, &["FalloutNV.esm"]);
        assert!(!s.by_vortex());
        assert!(s.report().is_empty(), "{:?}", s.report());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A base archive Vortex replaced (its backup beside it), its redirection archive and
    /// a deployed plugin that NVForever's load order has off are each said once.
    #[test]
    fn a_vortex_folder_names_the_replaced_archive_and_the_plugins_left_off() {
        let d = dir("vortex");
        for n in [
            "FalloutNV.esm",
            "TaleOfTwoWastelands.esm",
            "YUPTTW.esm",
            "fallout - meshes.bsa",
            "Fallout - Meshes.bsa.vortex_backup",
            "Fallout - Misc.bsa",
            VORTEX_REDIRECTION_ARCHIVE,
        ] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        // A folder named like a plugin is not a plugin.
        std::fs::create_dir_all(d.join("Odd.esp")).unwrap();
        let s = DataSetup::inspect(&d, &BASE, &["FalloutNV.esm", "YUPTTW.esm"]);
        assert!(s.by_vortex());
        assert_eq!(s.vortex_signs, ["Fallout - Meshes.bsa.vortex_backup", VORTEX_REDIRECTION_ARCHIVE]);
        assert_eq!(s.replaced_base, ["fallout - meshes.bsa"]);
        assert_eq!(s.plugins_off, ["TaleOfTwoWastelands.esm"]);
        let report = s.report();
        assert_eq!(report.len(), 3, "{report:?}");
        assert!(!report[0].0 && report[0].1.starts_with("Data was set up by Vortex"));
        assert!(report[1].0 && report[1].1.contains("fallout - meshes.bsa in Data is a mod's copy") && report[1].1.contains("verify the game files"));
        assert!(report[2].0 && report[2].1.contains("TaleOfTwoWastelands.esm") && report[2].1.contains("launcher's Mods page"));
        // Nothing was written: the folder holds what the test put there.
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 8);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_base_archive_names_its_target() {
        let d = dir("linked");
        let staged = d.join("staging");
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join("Fallout - Misc.bsa"), b"x").unwrap();
        let data = d.join("Data");
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(staged.join("Fallout - Misc.bsa"), data.join("Fallout - Misc.bsa")).unwrap();
        let s = DataSetup::inspect(&data, &BASE, &["FalloutNV.esm"]);
        assert_eq!(s.linked_base, [("Fallout - Misc.bsa".to_string(), staged.join("Fallout - Misc.bsa"))]);
        // Without Vortex's signs the off plugins are not listed (a player's own choice).
        assert_eq!(s.report().len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
