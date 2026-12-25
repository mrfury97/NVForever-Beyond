//! The state `nvse_anim` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use fnv_script::vm::XVal;
use fnv_sim::FormId;
use std::collections::HashMap;

/// What scripts asked of actors' and weapons' animations this session.
#[derive(Debug, Default)]
pub struct AnimPaths {
    /// SetActorAnimationPath's replacements: (actor, first person) -> paths.
    pub actor: HashMap<(FormId, bool), Vec<String>>,
    /// SetWeaponAnimationPath's: (weapon, first person) -> paths.
    pub weapon: HashMap<(FormId, bool), Vec<String>>,
    /// SetActorAnimationPath's conditions: (actor, first person, path in lower case) ->
    /// the condition function; the path applies only while it returns true
    /// [documented: SetActorAnimationPath, `pollConditionFunction conditionFunction`].
    pub conditions: HashMap<(FormId, bool, String), XVal>,
    /// Sequences a script played on an actor (PlayAnimationPath, ActivateAnim), in the
    /// script's spelling [observed: "sequences loaded by a script keep the script's
    /// spelling"].
    pub played: HashMap<FormId, Vec<String>>,
    /// Explicit script sequences for the renderer, independently of locomotion.
    /// The boolean selects the player's first-person rig (NPCs always use false).
    pub sequences: HashMap<(FormId, bool, String), ScriptSequence>,
    /// Per-sequence integrated clock state tracking pre-first-tick `-f32::MAX`
    /// (`PlayAnimationPath`) and frequency-scaled `GetAnimCurrentTime` deltas while
    /// `ScriptSequence::clock_offset` stays fixed for unscaled `lastTime`
    /// [observed: `w4e_08_knvse_legacy_anim_time`, #3803].
    pub sequence_clocks: HashMap<(FormId, bool, String), SequenceClock>,
    /// Paused time and weight, retained with the session's existing sequence clocks.
    pub sequence_resume: HashMap<(FormId, bool, String), (f64, f32)>,
    pub next_sequence: u32,
}

#[derive(Debug, Clone)]
pub struct ScriptSequence {
    pub path: String,
    pub first: bool,
    pub serial: u32,
    pub priority: i32,
    pub weight: f32,
    pub ease_in: Option<f32>,
    pub ease_out: f32,
    pub stopped: Option<f64>,
    pub auto_finish: bool,
    pub clock_offset: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct SequenceClock {
    pub initialized: bool,
    pub current_time: f64,
    pub last_clock: f64,
}
