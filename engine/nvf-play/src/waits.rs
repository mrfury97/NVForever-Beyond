//! The calls of the game's own that can hold a frame up, or run beside one that is held, for the
//! stall watch (nvforever `stall_watch.rs`, #9254) and a long frame's parts (`frame_parts.rs`,
//! #3043). bevy_render's are in its `nvf_waits`.

pub use bevy::render::nvf_waits::{Inside, Spot};

/// A save's thumbnail and file (a thread of its own).
pub static SAVE_FILE: Spot = Spot::new("writing a save");
/// The settings file, read and written on the thread that changed a row.
pub static SETTINGS_FILE: Spot = Spot::new("writing the settings");
/// The driver asked for its pipeline cache's contents (a thread of its own; a driver call).
pub static PIPELINE_CACHE_DATA: Spot = Spot::new("reading the driver's pipeline cache");
/// The pipeline cache's files (the same thread).
pub static PIPELINE_CACHE_FILE: Spot = Spot::new("writing the pipeline cache");
/// The ray-traced window's scene: its room made and submitted under the device's gate.
pub static RT_WINDOW: Spot = Spot::new("building the ray-traced window");
/// The report form's parts: the picture packed, the run log read.
pub static REPORT_FORM: Spot = Spot::new("gathering the report form");

pub static SPOTS: [&Spot; 6] = [&SAVE_FILE, &SETTINGS_FILE, &PIPELINE_CACHE_DATA, &PIPELINE_CACHE_FILE, &RT_WINDOW, &REPORT_FORM];

/// Each frame's work, one system each, timed for a long frame's parts: the scripts
/// (`script::run_scripts`), physics (`player::step`, the wait for the world's step included)
/// and the actors (nvforever `residents::drive`, their path searches included).
pub static SCRIPTS: Spot = Spot::new("scripts");
pub static PHYSICS: Spot = Spot::new("physics");
pub static ACTORS: Spot = Spot::new("actors");
