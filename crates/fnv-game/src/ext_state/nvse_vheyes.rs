//! The state `nvse_vheyes` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use fnv_sim::FormId;
use std::collections::HashMap;

/// vheyes-nvse's session state.
#[derive(Debug, Default)]
pub struct VheyesState {
    pub moon: MoonLook,
    /// The moon's angle as the engine's sky last told ([`Game::set_moon_angle`]).
    pub moon_angle: f64,
    /// QueueRefClone's stamps: reference -> its base's model path (lower case) when last
    /// acknowledged.
    pub stamps: HashMap<FormId, String>,
    /// DeferRefUpdate3D's waiting references, with their stamp flags.
    pub deferred: Vec<(FormId, bool)>,
    /// References whose 3D the engine should build again from their base's model.
    pub rebuild: Vec<FormId>,
    /// ArmQueuedConsoleCommand: the frame the queued lines run at.
    pub armed: Option<u64>,
}

/// The moon as scripts set it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MoonLook {
    /// SetMoonFull: full every night.
    pub full: bool,
    /// SetMoonDoom: the doom texture while full.
    pub doom: bool,
    /// SetMoonDoomSet: the per-phase doom textures.
    pub doom_set: bool,
    /// SetMoonScale's multiplier; `None`: the engine's size.
    pub scale: Option<f64>,
    /// SetMoonGrowth: base, per day, maximum, anchor day.
    pub growth: Option<(f64, f64, f64, f64)>,
    /// SetMoonShadowMult: the backing's multiplier and whether it applies with no scale.
    pub shadow: (f64, bool),
    pub fade: Option<MoonFade>,
}

/// A moon cross-fade (SetMoonFade).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonFade {
    pub start: f64,
    pub duration: f64,
    /// The looks applied at the invisible midpoint: doom set, doom texture, full.
    pub to: (bool, bool, bool),
    pub applied: bool,
}
