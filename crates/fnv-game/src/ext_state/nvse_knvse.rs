//! The state `nvse_knvse` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::HashMap;

/// What scripts asked of the actors' animations this session (second slice).
#[derive(Debug, Default)]
pub struct KnvseState {
    /// When the game first knew each actor's animations (game seconds).
    pub clock_start: HashMap<FormId, f64>,
    /// Menu seconds owned by the player's first-person device animations (pipboy.md §2).
    pub first_person_menu_seconds: f64,
    pub first_person_menu_start: Option<f64>,
    /// SetGlobalAnimTime: (actor, first person) -> (the value, that view's clock at the set).
    pub global: HashMap<(FormId, bool), (f64, f64)>,
    /// SetAnimCurrentTime's offsets and SetAnimWeight's weights, by (actor, path).
    pub offsets: HashMap<(FormId, String), f64>,
    pub weights: HashMap<(FormId, String), f64>,
    /// SetAnimAdditive: (actor, path) -> (first person, reference pose, its time).
    pub additive: HashMap<(FormId, String), (bool, String, f64)>,
    /// Per-view additive pose config so first- and third-person sequences of the same
    /// path do not overwrite each other [design].
    pub additive_views: HashMap<(FormId, bool, String), (String, f64)>,
    /// Text keys scripts gave a sequence: for every actor (`None`: AddAnimTextKey, or
    /// SetAnimTextKeys before a game is loaded) or one actor's.
    pub text_keys: HashMap<(Option<FormId>, String), TextKeys>,
    /// The engine's reading of the sequence files ([`Game::set_sequence_info`]).
    pub sequences: HashMap<String, SequenceInfo>,
    /// AllowAttack calls, for the engine to take.
    pub allow_attack: Vec<FormId>,
    /// SetAnimCurrentTime calls waiting for the next frame: (actor, path, time).
    pub pending_times: Vec<(FormId, String, f64)>,
    pub pending_sequence_times: Vec<(FormId, bool, String, f64)>,
    pub pipboy_sequence: Option<PipBoySequence>,
}

/// What a sequence file's controller sequence says, as the engine read it
/// ([`Game::set_sequence_info`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SequenceInfo {
    pub name: String,
    pub accum_root: String,
    pub frequency: f64,
    pub begin: f64,
    pub end: f64,
    /// nif.xml CycleType: 0 loop, 1 reverse, 2 clamp.
    pub cycle: i64,
    pub text_keys: Vec<(f64, String)>,
}

/// [design] The first-person arm's device clip is posed by the engine's Pip-Boy
/// state machine. Keep its visible pose and a script seek on that same clip.
#[derive(Debug)]
pub struct PipBoySequence {
    pub path: String,
    pub time: f64,
    pub seek: Option<f32>,
}

/// A sequence's text keys: time and text, in time order.
pub type TextKeys = Vec<(f64, String)>;

impl Game<'_> {
    /// The device animates while its menu holds the world. Other actors/views keep
    /// game time; neither loading nor unrelated menus adds time here (pipboy.md §2).
    pub fn advance_first_person_menu_clock(&mut self) {
        let dt = self.cfg.frame_seconds;
        if !self.loading && self.in_menu() && self.menu_open(crate::game::menus::PIPBOY) && dt.is_finite() && dt > 0.0 {
            self.knvse.first_person_menu_seconds += dt;
        }
    }
}
