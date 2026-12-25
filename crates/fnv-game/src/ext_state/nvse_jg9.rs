//! What `nvse_jg9` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use fnv_sim::FormId;
use std::collections::HashMap;

/// A sound made for a file.
#[derive(Debug, Clone, PartialEq)]
pub struct PathSound {
    pub id: FormId,
    /// The Data path as the archives spell it, lower case, `\`.
    pub path: String,
    /// The reference it plays at (PlaySound3DFromPath); `None` not placed.
    pub at: Option<FormId>,
    pub looping: bool,
    /// Played by PlaySoundFile (StopSoundFile stops those).
    pub file: bool,
}

/// What a script asks of the holotape player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolotapeRequest {
    Play(FormId),
    Stop,
}

/// An audio marker's values (REFR MMRK, XRDS, CNAM, MNAM, NNAM; `fnv_world::audio`):
/// its media location controller, radius and layer 2 and 3 trigger fractions.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MarkerValues {
    pub controller: Option<FormId>,
    pub radius: f32,
    pub layer2: f32,
    pub layer3: f32,
}

/// This batch's state.
#[derive(Debug, Clone, Default)]
pub struct Jg9State {
    /// Every sound made for a file this session, by its id less [`PATH_SOUND_BASE`].
    pub path_sounds: Vec<PathSound>,
    /// Made since the engine last looked: id, Data path, looping.
    pub new_paths: Vec<(FormId, String, bool)>,
    /// Script sounds (request ids) to fade in, and over how many seconds.
    pub fades_in: Vec<(u32, f32)>,
    /// Sounds stopped with a fade: over how many seconds they fade out.
    pub fades_out: Vec<(FormId, f32)>,
    /// For the holotape player, oldest first.
    pub holotape: Vec<HolotapeRequest>,
    /// Terminals whose menu items a script added or removed: what stands at each
    /// position (`crate::terminal::slots`).
    pub terminal_slots: HashMap<FormId, Vec<Option<usize>>>,
    /// RefreshTerminalMenu: the engine reads the open menu's list again.
    pub refresh_terminal: bool,
    /// The audio markers' values as the engine read them from the plugins (`nvf-play`
    /// music.rs tells them once), and the marker whose music plays now.
    pub markers: HashMap<FormId, MarkerValues>,
    pub current_marker: Option<FormId>,
    /// The markers a script changed this session (AudioMarkerSet…), their values now;
    /// `markers_changed` until the engine's music takes them up.
    pub marker_edits: HashMap<FormId, MarkerValues>,
    pub markers_changed: bool,
    /// Actors a script made jump (Jump), for the engine.
    pub jumps: Vec<FormId>,
    /// SetAutoMove's word, for the engine's controls.
    pub auto_move: Option<bool>,
    /// SetPlayerMovementFlags' flags, for the engine's next frame of the player's moves.
    pub move_flags: Option<u32>,
    /// SetVelEx's velocities (game units per second), for the engine.
    pub velocities: Vec<(FormId, [f32; 3])>,
    /// What the engine tells: actors' run speeds as their pace gave them (units per
    /// second; the player's too), actors' spreads as their last shot or the crosshair
    /// had them, how long the player held a thrown weapon's trigger, the nearest hostile
    /// compass mark's direction (0-7; of all, and of those not invisible), the sky's
    /// colours now (0-255, in the weather colour types' order) and whether the player
    /// looks through the third-person camera (false, first person, until the engine
    /// tells: the original answered the first person's FOV in the probe's save
    /// [observed 2026-11-10]).
    pub run_speeds: HashMap<FormId, f32>,
    pub spreads: HashMap<FormId, f32>,
    pub grenade_hold: f32,
    pub compass_hostile: [Option<u8>; 2],
    pub sky_colors: Option<[[f32; 3]; 10]>,
    pub third_person: bool,
}
