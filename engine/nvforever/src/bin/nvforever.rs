//! Desktop entry point; Android starts the same engine through NativeActivity.
//!
//! The process ends through [`nvforever::exit_now`], not the value [`nvforever::run`]
//! returns: on Linux the C runtime's exit path runs the driver's teardown, which faults on
//! NVIDIA after the summaries and, in a handoff, leaves the old run's window up with its
//! audio stream (#3065, #1825).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// The commit this game is built from, after `NVF-BUILD-COMMIT=` (build.rs `commit_file`):
/// the smoke runner reads it out of the file, the first log line says it (#7894).
static COMMIT_STAMP: [u8; nvf_build::STAMP_LEN] = nvf_build::stamp_of(include_bytes!(env!("NVF_COMMIT_FILE")));

/// #9135: on a laptop with an integrated GPU beside an NVIDIA one (Optimus), a program that
/// exports this as 1 runs on the NVIDIA GPU, from driver release 302 [documented: NVIDIA
/// GameWorks, "NVIDIA Optimus",
/// archive.docs.nvidia.com/gameworks/content/technologies/desktop/optimus.htm]; the launcher
/// has exported it since #7986. Without it the driver may keep the game on the integrated GPU
/// and hide the NVIDIA one from the game's Vulkan instance, so the GPU row's choice cannot be
/// found and the run starts on the integrated GPU [observed: player report R-82Q3PKF3, an RTX
/// 3050 Laptop GPU absent from the game's Vulkan adapter list; that the export brings it back
/// is a hypothesis]. build.rs exports it (an executable exports nothing on its own).
#[cfg(windows)]
// Sound: a constant only the driver reads; nothing writes it.
#[allow(unsafe_code, non_upper_case_globals)]
#[no_mangle]
#[used]
pub static NvOptimusEnablement: u32 = 1;

/// AMD's counterpart of [`NvOptimusEnablement`] for switchable graphics (PowerXpress /
/// Dynamic Switchable Graphics): exported as 1, the program asks for the high-performance GPU
/// [hypothesis: AMD's switchable-graphics guidance, not checked on an AMD+AMD laptop].
/// build.rs exports it.
#[cfg(windows)]
// Sound: as above, a constant only the driver reads.
#[allow(unsafe_code, non_upper_case_globals)]
#[no_mangle]
#[used]
pub static AmdPowerXpressRequestHighPerformance: u32 = 1;

fn main() {
    nvforever::built_from(nvf_build::stamp_commit(std::hint::black_box(&COMMIT_STAMP)));
    nvforever::exit_now(nvforever::run())
}
