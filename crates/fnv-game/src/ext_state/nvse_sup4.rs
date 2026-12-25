//! The state `nvse_sup4` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use fnv_sim::FormId;
use std::collections::BTreeSet;

/// Batch 4's state that a load clears: the scripts MarkScriptOnLoad marked since it.
#[derive(Debug, Clone, Default)]
pub struct Sup4State {
    pub marked: BTreeSet<FormId>,
}

/// The last save written and the last one loaded this session; the engine sets them
/// (`nvf_play::save`), and they outlast a load (`Game::take_session`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SaveFiles {
    pub saved: Option<SaveFile>,
    pub loaded: Option<SaveFile>,
}

/// A save file tracked by the engine: its file stem and size in bytes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SaveFile {
    pub name: String,
    pub bytes: u64,
}
