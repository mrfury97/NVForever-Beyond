//! The Stable / Nightly switch (#7279, docs/design/nightly-channel.md §5-§7).
//!
//! The nightly is a second install in `<stable install>/nightly/`, with its own launcher. Each
//! launcher drives the game it was built with; `[Launcher] Channel` in the shared INI says
//! which one the player wants, and a launcher that is not that one hands over to the other at
//! start ([`handoff`]). Switching writes the key and restarts into the other launcher.
//!
//! The decisions are pure functions with tests; the app does the writes and the restarts.

use crate::update;
use std::fs;
use std::path::{Path, PathBuf};

/// The INI key under `[Launcher]`: `Stable` (or absent) or `Nightly`.
pub const KEY: &str = "Channel";
/// The nightly install's folder inside the stable install.
pub const NIGHTLY_DIR: &str = "nightly";
/// The argument a launcher started by the other channel's gets, so it never hands back.
pub const HANDOFF_ARG: &str = "--channel";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Nightly,
}

impl Channel {
    /// The channel this launcher was built as (nvf-build).
    pub fn this() -> Channel {
        match nvf_build::channel() {
            nvf_build::Channel::Nightly => Channel::Nightly,
            // The launcher has no profiler channel yet (a later phase of #8602).
            nvf_build::Channel::Stable | nvf_build::Channel::Profiler => Channel::Stable,
        }
    }

    pub fn ini_value(self) -> &'static str {
        match self {
            Channel::Stable => "Stable",
            Channel::Nightly => "Nightly",
        }
    }

    /// The INI's value: `Nightly` in any case is the nightly; anything else is stable.
    pub fn from_ini(v: Option<&str>) -> Channel {
        if v.is_some_and(|v| v.trim().eq_ignore_ascii_case("nightly")) {
            Channel::Nightly
        } else {
            Channel::Stable
        }
    }
}

/// The channel the INI asks for.
pub fn wanted(ini_text: &str) -> Channel {
    Channel::from_ini(fnv_install::ini_get(ini_text, "Launcher", KEY).as_deref())
}

/// The stable install, for a launcher of channel `this` running from `here`: `here` itself
/// for the stable launcher, the folder above for the nightly one (when it sits in a folder
/// named [`NIGHTLY_DIR`], as the switch installs it; a nightly unpacked by hand elsewhere has
/// no stable install to hand over to).
pub fn stable_dir(this: Channel, here: &Path) -> Option<PathBuf> {
    match this {
        Channel::Stable => Some(here.to_path_buf()),
        Channel::Nightly => here.file_name().is_some_and(|n| n.eq_ignore_ascii_case(NIGHTLY_DIR)).then(|| here.parent().map(Path::to_path_buf)).flatten(),
    }
}

pub fn nightly_dir(stable: &Path) -> PathBuf {
    stable.join(NIGHTLY_DIR)
}

/// The install folder of `channel`, seen from a launcher of channel `this` in `here`.
pub fn dir_of(channel: Channel, this: Channel, here: &Path) -> Option<PathBuf> {
    let stable = stable_dir(this, here)?;
    Some(match channel {
        Channel::Stable => stable,
        Channel::Nightly => nightly_dir(&stable),
    })
}

/// Whether `dir` holds an install a launcher can be started from: the launcher and the game.
pub fn installed(dir: &Path) -> bool {
    dir.join(update::launcher_exe()).is_file() && dir.join(&update::programs()[0]).is_file()
}

/// At start: the folder of the other channel's launcher to hand over to, when the INI wants
/// the other channel and it is installed. `None` keeps this launcher.
pub fn handoff(this: Channel, wanted: Channel, here: &Path, installed: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    if this == wanted {
        return None;
    }
    let target = dir_of(wanted, this, here)?;
    installed(&target).then_some(target)
}

/// Copy the stable saves (`from`) into the nightly's folder (`to`): every save not there yet,
/// one way; the originals stay where they are (§6). Returns how many were copied.
pub fn copy_saves(from: &Path, to: &Path) -> Result<usize, String> {
    let Ok(rd) = fs::read_dir(from) else { return Ok(0) };
    fnv_install::guard_write(to, None).map_err(|e| e.to_string())?;
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() || p.extension().is_none_or(|x| x != fnv_save::EXTENSION) {
            continue;
        }
        let dest = to.join(e.file_name());
        if dest.exists() {
            continue;
        }
        fs::copy(&p, &dest).map_err(|err| format!("{}: {err}", p.display()))?;
        n += 1;
    }
    Ok(n)
}

/// A version as the launcher shows it: `v0.9.2`, or a nightly's build id as
/// `Nightly 12 Dec 2026` (`Nightly 12 Dec 2026 (2)` for the day's second).
pub fn shown_version(v: &str) -> String {
    if !crate::news::is_build_id(v) {
        return format!("v{v}");
    }
    let (day, n) = v.split_once('.').unwrap_or((v, "1"));
    let (y, m, d) = (&day[0..4], &day[4..6], &day[6..8]);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = m.parse::<usize>().ok().and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or(m);
    let d = d.trim_start_matches('0');
    if n == "1" {
        format!("Nightly {d} {month} {y}")
    } else {
        format!("Nightly {d} {month} {y} ({n})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ini_says_which_channel() {
        assert_eq!(wanted(""), Channel::Stable);
        assert_eq!(wanted("[Launcher]\nChannel=Nightly\n"), Channel::Nightly);
        assert_eq!(wanted("[Launcher]\nChannel=nightly\n"), Channel::Nightly);
        assert_eq!(wanted("[Launcher]\nChannel=Stable\n"), Channel::Stable);
        assert_eq!(wanted("[Launcher]\nChannel=beta\n"), Channel::Stable, "an unknown value is stable");
        assert_eq!(wanted("[Game]\nChannel=Nightly\n"), Channel::Stable, "only [Launcher]'s");
        assert_eq!(Channel::from_ini(Some(Channel::Nightly.ini_value())), Channel::Nightly);
        assert_eq!(Channel::this(), Channel::Stable, "tests build as stable");
    }

    #[test]
    fn each_launcher_hands_over_to_the_wanted_one() {
        let stable = Path::new("/g/NVForever");
        let nightly = stable.join("nightly");
        let all = |_: &Path| true;
        let none = |_: &Path| false;
        // The stable launcher, the nightly wanted and installed: over to it.
        assert_eq!(handoff(Channel::Stable, Channel::Nightly, stable, all), Some(nightly.clone()));
        // Not installed (removed by hand): the stable launcher stays.
        assert_eq!(handoff(Channel::Stable, Channel::Nightly, stable, none), None);
        // The nightly launcher, stable wanted: back to the folder above.
        assert_eq!(handoff(Channel::Nightly, Channel::Stable, &nightly, all), Some(stable.to_path_buf()));
        // Each wanted where it runs: no hand-over.
        assert_eq!(handoff(Channel::Stable, Channel::Stable, stable, all), None);
        assert_eq!(handoff(Channel::Nightly, Channel::Nightly, &nightly, all), None);
        // A nightly unpacked by hand elsewhere has no stable install above it.
        assert_eq!(handoff(Channel::Nightly, Channel::Stable, Path::new("/g/my-nightly"), all), None);
        assert_eq!(dir_of(Channel::Nightly, Channel::Nightly, &nightly), Some(nightly.clone()));
    }

    #[test]
    fn saves_are_copied_one_way_and_never_over_a_nightly_save() {
        let d = std::env::temp_dir().join(format!("nvf-launcher-channel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (from, to) = (d.join("saves"), d.join("saves").join("Nightly"));
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join("a.nvfsave"), "a stable").unwrap();
        fs::write(from.join("b.nvfsave"), "b stable").unwrap();
        fs::write(from.join("notes.txt"), "not a save").unwrap();
        fs::write(to.join("b.nvfsave"), "b nightly").unwrap();
        assert_eq!(copy_saves(&from, &to), Ok(1));
        assert_eq!(fs::read_to_string(to.join("a.nvfsave")).unwrap(), "a stable");
        assert_eq!(fs::read_to_string(to.join("b.nvfsave")).unwrap(), "b nightly", "a nightly save is never overwritten");
        assert!(!to.join("notes.txt").exists());
        assert!(from.join("a.nvfsave").is_file(), "the originals stay");
        assert_eq!(copy_saves(&d.join("none"), &to), Ok(0));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn versions_as_shown() {
        assert_eq!(shown_version("0.9.2"), "v0.9.2");
        assert_eq!(shown_version("20261212.1"), "Nightly 12 Dec 2026");
        assert_eq!(shown_version("20260105.3"), "Nightly 5 Jan 2026 (3)");
    }
}
