//! NVForever change: a process may ask for X11 on Linux (split screen's games, nvforever
//! `split.rs`, which put each window on its half of the screen: under Wayland no program
//! places its own windows). While [`set_x11`] is on when [`WinitPlugin`](crate::WinitPlugin)
//! is built, its event loop is X11's (XWayland under a Wayland desktop) though
//! `WAYLAND_DISPLAY` is set; otherwise winit picks as it always does. Ask for it only where
//! X11 is there (`DISPLAY` set): without it the event loop cannot be built. Other systems
//! ignore it.

use core::sync::atomic::{AtomicBool, Ordering};

static X11: AtomicBool = AtomicBool::new(false);

/// Asks for X11 on Linux, or not; read once, when the plugin is built.
pub fn set_x11(on: bool) {
    X11.store(on, Ordering::Relaxed);
}

/// Whether X11 is asked for.
pub fn x11() -> bool {
    X11.load(Ordering::Relaxed)
}
