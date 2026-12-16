//! Desktop entry point; Android starts the same engine through NativeActivity.
//!
//! The process ends through [`nvforever::exit_now`], not the value [`nvforever::run`]
//! returns: on Linux the C runtime's exit path runs the driver's teardown, which faults on
//! NVIDIA after the summaries and, in a handoff, leaves the old run's window up with its
//! audio stream (#3065, #1825).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    nvforever::exit_now(nvforever::run())
}
