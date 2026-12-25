//! Plugins left out at the start, told to the player in the game (#9500): the list from the
//! load order's refusals and when the notice is wanted. The notice itself, its words and the
//! set it remembers are `nvf_play::pause::left_out_notice`'s.

use fnv_esm::loadorder::{DroppedPlugin, LoadOrderError};
use nvf_play::pause::left_out_notice::{due, LeftOut, LeftOutNotice, Why};
use std::path::PathBuf;

/// The file in NVForever's cache folder that keeps the set the player was told of.
const RECORD: &str = "left-out-plugins.txt";

/// The load order's refusals after the plugins in `out` (those that could not be read). A
/// master that is in one of the two lists was left out itself, which the player can act on
/// better than "not in the load order".
pub fn add_refused(out: &mut Vec<LeftOut>, refused: &[DroppedPlugin]) {
    let gone: Vec<String> = out.iter().map(|l| &l.plugin).chain(refused.iter().map(|d| &d.plugin)).map(|n| n.to_lowercase()).collect();
    out.extend(refused.iter().map(|d| {
        let why = match &d.reason {
            LoadOrderError::MissingMaster { master, .. } if gone.contains(&master.to_lowercase()) => Why::MasterLeftOut { master: master.clone() },
            LoadOrderError::MissingMaster { master, .. } => Why::Missing { master: master.clone() },
            LoadOrderError::MasterAfterDependent { master, .. } => Why::Later { master: master.clone() },
            LoadOrderError::Duplicate(_) => Why::Twice,
            LoadOrderError::TooManyPlugins(_) => Why::TooMany,
        };
        LeftOut { plugin: d.plugin.clone(), why }
    }));
}

/// What a run is, for whether a player is there to be told.
#[derive(Debug, Clone, Copy, Default)]
pub struct Run {
    /// A test aid drives it (`nvf_play::drives_run`).
    pub unattended: bool,
    /// A benchmark, a pilot run, or one that only saves pictures.
    pub automatic: bool,
    /// Player 2's game of split screen: player 1's game tells it.
    pub player_two: bool,
}

/// The notice for this start, if there is one to show. A run without a player neither shows
/// it nor touches what the player was told of.
pub fn notice(run: Run, left_out: Vec<LeftOut>, record: Option<PathBuf>, log: Option<String>) -> Option<LeftOutNotice> {
    if run.unattended || run.automatic || run.player_two || !due(&left_out, record.as_deref()) {
        return None;
    }
    Some(LeftOutNotice { left_out, log, record })
}

/// Where the set the player was told of is kept.
pub fn record() -> Option<PathBuf> {
    Some(fnv_install::EngineHome::user()?.cache().join(RECORD))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::pause::left_out_notice::words;

    /// A plugin file of a header alone.
    fn plugin(masters: &[&str]) -> Vec<u8> {
        let mut data = [&b"HEDR"[..], &12u16.to_le_bytes(), &1.34f32.to_le_bytes(), &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
        for m in masters {
            data.extend([&b"MAST"[..], &(m.len() as u16 + 1).to_le_bytes(), m.as_bytes(), &[0], b"DATA", &8u16.to_le_bytes(), &[0; 8]].concat());
        }
        [&b"TES4"[..], &(data.len() as u32).to_le_bytes(), &[0; 16], &data].concat()
    }

    /// The plugins `files` (name, masters) opened in that order, from a folder of their own.
    fn open(files: &[(&str, &[&str])]) -> crate::world::OpenedPlugins {
        let dir = tempfile::tempdir().unwrap();
        for (name, masters) in files {
            std::fs::write(dir.path().join(name), plugin(masters)).unwrap();
        }
        std::fs::write(dir.path().join("Broken.esp"), b"not a plugin").unwrap();
        let mut names: Vec<String> = files.iter().map(|(n, _)| n.to_string()).collect();
        names.insert(1, "Broken.esp".into());
        crate::world::open_plugins(&names, |n| dir.path().join(n))
    }

    #[test]
    fn a_load_order_with_a_missing_master_gives_the_notice() {
        let opened = open(&[
            ("Base.esm", &[]),
            ("Alone.esp", &["Base.esm", "Gone.esm"]),
            ("Early.esp", &["Late.esm"]),
            ("Child.esp", &["alone.ESP"]),
            ("NeedsBroken.esp", &["Broken.esp"]),
            ("Late.esm", &["Base.esm"]),
        ]);
        let kept: Vec<&str> = opened.plugins.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(kept, ["Base.esm", "Late.esm"]);
        assert_eq!(opened.dropped.len(), opened.left_out.len(), "the log and the notice name the same plugins");
        let n = notice(Run::default(), opened.left_out, None, None).expect("told");
        assert_eq!(
            words(&n.left_out, None).unwrap().plugins,
            [
                "Broken.esp: its file is missing or cannot be read.",
                "Alone.esp: needs Gone.esm, which is not installed or not turned on.",
                "Early.esp: needs Late.esm, which loads after it.",
                "Child.esp: needs alone.ESP, which was left out too.",
                "NeedsBroken.esp: needs Broken.esp, which was left out too.",
            ]
        );
    }

    #[test]
    fn no_notice_without_a_left_out_plugin_or_a_player() {
        assert!(notice(Run::default(), Vec::new(), None, None).is_none());
        let left_out = vec![LeftOut { plugin: "A.esp".into(), why: Why::Twice }];
        assert!(notice(Run::default(), left_out.clone(), None, None).is_some());
        for run in [Run { unattended: true, ..Run::default() }, Run { automatic: true, ..Run::default() }, Run { player_two: true, ..Run::default() }] {
            assert!(notice(run, left_out.clone(), None, None).is_none(), "{run:?}");
        }
        // Such a run leaves the player's record alone, with nothing left out too.
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join(RECORD);
        std::fs::write(&record, "a set").unwrap();
        assert!(notice(Run { unattended: true, ..Run::default() }, Vec::new(), Some(record.clone()), None).is_none());
        assert!(record.exists());
        assert!(notice(Run::default(), Vec::new(), Some(record.clone()), None).is_none());
        assert!(!record.exists(), "a player's start with nothing left out forgets the set");
    }
}
