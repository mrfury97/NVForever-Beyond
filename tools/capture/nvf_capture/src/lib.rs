//! `nvf_capture`: an xNVSE plugin for the ORIGINAL Fallout: New Vegas that runs parity-lab
//! capture jobs and writes what the game reports (docs/spec-notes/xnvse-capture.md).
//! It is a capture tool, not part of the NVForever engine.
//!
//! Everything goes through xNVSE's plugin interface and the game's script language;
//! the plugin reads no game memory. It writes only into the capture directory.
//!
//! Two parts. The job format and its frame-driven runner (`runner`, `short`) know nothing
//! of the game: they ask a `runner::Host` for everything. NVForever links them, without
//! the feature `plugin`, to run the same jobs in itself (`fnv_game::observe_job`, #8759),
//! so a job means the same on both sides by construction. The plugin (`plugin`, with
//! `auto`, `ffi` and `shot`) is the `Host` over xNVSE, built with the default features.

#[cfg(feature = "plugin")]
pub mod auto;
#[cfg(feature = "plugin")]
pub mod ffi;
#[cfg(feature = "plugin")]
pub mod plugin;
pub mod runner;
pub mod short;
#[cfg(feature = "plugin")]
pub mod shot;

#[cfg(feature = "plugin")]
pub use plugin::*;
