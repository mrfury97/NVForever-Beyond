//! NVForever's launcher (#2708, docs/design/launcher.md): the project's news, Play/Continue
//! and the settings of the home's `NVForever.ini` in one window, beside `nvforever.exe`.
//! It writes only NVForever's own files (the INI, `plugins.txt`), never the game folder or
//! the original game's (`fnv_install::guard_write`).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use nvf_launcher::App;

const ICON: &[u8] = include_bytes!("../assets/icon-64.png");

/// #7986: on a laptop with an integrated GPU and an NVIDIA one (Optimus), a program that
/// exports this as 1 runs on the NVIDIA GPU, from driver release 302 [documented: NVIDIA
/// GameWorks, "NVIDIA Optimus",
/// archive.docs.nvidia.com/gameworks/content/technologies/desktop/optimus.htm]. The launcher's
/// OpenGL window then draws there, like the game, instead of on the integrated GPU's OpenGL
/// driver, which on one laptop drew nothing at all [observed: 2026-12-13, Windows 11, Radeon
/// 780M with AMD Software 26.11.2 beside an RTX 4050: the window stayed white, and so did a
/// bare WGL window cleared to red; with the export the launcher loaded NVIDIA's OpenGL driver
/// and drew]. build.rs exports it (an executable exports nothing on its own).
#[cfg(windows)]
// Sound: a constant only the driver reads; nothing writes it.
#[allow(unsafe_code, non_upper_case_globals)]
#[no_mangle]
#[used]
pub static NvOptimusEnablement: u32 = 1;

fn main() -> eframe::Result {
    // The INI may want the other build (Stable / Nightly): its launcher opens instead.
    if nvf_launcher::hand_over_to_wanted_channel() {
        return Ok(());
    }
    let inbox = match nvf_launcher::protocol::start() {
        nvf_launcher::protocol::Startup::Open(inbox) => inbox,
        nvf_launcher::protocol::Startup::Forwarded => return Ok(()),
    };
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("NVForever Launcher")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([900.0, 560.0]);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("NVForever Launcher", options, Box::new(move |cc| Ok(Box::new(App::new(cc).with_inbox(inbox)))))
}
