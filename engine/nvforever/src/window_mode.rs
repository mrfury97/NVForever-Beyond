//! The window's mode: an ordinary window (`--window windowed`, the default) or borderless
//! full screen on the display chosen in the Display group's "Monitor" row (the first
//! display until one is chosen; `--window borderless`). The settings page's Display group
//! switches it while the game runs (`settings.rs`), kept in `NVForever.ini` like every
//! switch. Alt+Enter flips the same row from anywhere in the game (#2209,
//! `nvf_play::full_screen_key`). Each mode the primary window settles on is logged with the size
//! its surface really has, and the size it was asked for when the two differ (#4381); the
//! surface's physical and logical size and its scale factor print on a line of their own (#3884).
//!
//! **The resolution** is the Display group's first row, a dropdown of the sizes the
//! window's monitor can show (its video modes, smallest first) [owner 2026-10-18: a
//! resolution dropdown at the top of Display, a 20 s countdown back to the one before].
//! In a window it is the window's size (`--size`); in full screen the monitor's own size
//! is borderless full screen as before, and a smaller one switches the monitor to it
//! (exclusive full screen at that video mode, its highest refresh rate) [design] on Windows
//! and X11. On macOS, in a Wayland window and on an AMD GPU's own Windows driver (#8608: the
//! switch freezes the game there), and wherever the monitor has no video mode of
//! that size, the window stays borderless at the display's size and the scene is drawn to
//! cost the chosen size instead (a render scale, [`FullScreenPlatform`], #5424, #5657, #8608). The two
//! are kept apart, so leaving full screen gives back the window's size: kept in the INI
//! as `resolution=<window>;<full screen>` (`desktop`: the monitor's own), e.g.
//! `resolution=1600x900;desktop`. A resolution chosen on the page goes back to the one
//! before unless it is kept within 20 seconds (`nvf_play::settings::PendingKeep`).
//!
//! [`apply_display`] makes the window what `Args` and [`FullScreenSize`] ask whenever they
//! change, so the settings only write those (a window resized by its frame is left as it
//! is until they change).

use crate::Args;
use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use std::time::{Duration, Instant};
use bevy::window::{Monitor, MonitorSelection, OnMonitor, PrimaryMonitor, PrimaryWindow, VideoMode, VideoModeSelection, WindowMode};

/// `--window`: how the game's window is shown.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowChoice {
    /// A window of --size with a frame.
    #[default]
    Windowed,
    /// Borderless full screen on the display chosen in the Display group's "Monitor" row
    /// (its own resolution; --size is not used then, screenshots too are the display's size).
    Borderless,
}

impl WindowChoice {
    pub fn mode(self) -> WindowMode {
        match self {
            WindowChoice::Windowed => WindowMode::Windowed,
            // `Current` cannot be resolved while the window is being created (it has no
            // monitor yet) [documented: bevy_window MonitorSelection]; on Wayland there is no
            // "primary" monitor either [documented: winit Wayland backend], so the compositor
            // places the window [observed: #1641]. This is only the window's initial mode:
            // `apply_display` moves it to the chosen display (the first one until a choice is
            // kept) once the monitors are known.
            WindowChoice::Borderless => WindowMode::BorderlessFullscreen(MonitorSelection::Primary),
        }
    }
}

/// While `true`, exclusive full screen is held back as for a handoff: the window goes to
/// borderless full screen on the same display and comes back when it is `false` again.
/// `frame_pace` sets it while the window's present mode changes (#7875): the swapchain is
/// reconfigured for the new present mode in borderless full screen, not in exclusive.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExclusiveStepDown(pub bool);

/// Full screen's resolution: `None` the monitor's own (borderless), else that size
/// (exclusive full screen).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullScreenSize(pub Option<UVec2>);

/// How full screen shows a resolution below the display's own on this window system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullScreenPlatform {
    /// Windows and X11: the monitor switches to that video mode (exclusive full screen).
    VideoModes,
    /// macOS: an exclusive video mode changes the whole desktop's resolution and shows a
    /// mode of another aspect as a box in the middle of the screen [observed 2026-12-02, M1
    /// Pro, macOS 27.2.1; #5424], so a render scale instead.
    MacOs,
    /// A Wayland window: Wayland has no exclusive full screen, winit ignores a request for one
    /// [documented: engine/vendor/winit/src/platform_impl/linux/wayland/window/mod.rs
    /// `set_fullscreen`, "`Fullscreen::Exclusive` is ignored on Wayland"], and the monitor
    /// lists only its current mode [observed: #5657, GNOME, "monitor HDMI-1 3840x2160, 1 video
    /// modes"], so a render scale instead.
    Wayland,
    /// An AMD GPU on AMD's own Windows driver, through Vulkan. After the monitor's switch to
    /// the video mode the driver returns no frame, or loses the device [observed: seven
    /// runs' logs, #8608; docs/spec-notes/display-sync.md §6], so a render scale instead,
    /// from the start and in play alike [design].
    AmdOnWindows,
}

impl Default for FullScreenPlatform {
    fn default() -> Self {
        Self::of(cfg!(target_os = "macos"), None)
    }
}

impl FullScreenPlatform {
    /// The platform for a build on macOS (`macos`) and a window of `system` (`None` while the
    /// window has no handle yet: video modes until it is known on Linux).
    pub(crate) fn of(macos: bool, system: Option<crate::hdr::WindowSystem>) -> Self {
        match (macos, system) {
            (true, _) => Self::MacOs,
            (false, Some(crate::hdr::WindowSystem::Wayland)) => Self::Wayland,
            _ => Self::VideoModes,
        }
    }

    /// This platform on the graphics adapter in use: [`Self::AmdOnWindows`] in place of the
    /// video modes where the adapter is one the rule names ([`amd_on_windows`]).
    fn on_adapter(self, amd_on_windows: bool) -> Self {
        if self == Self::VideoModes && amd_on_windows { Self::AmdOnWindows } else { self }
    }

    /// Full screen below the display's size is always a render scale here, never a video mode.
    pub fn scales(self) -> bool {
        self != Self::VideoModes
    }
}

/// The rule for [`FullScreenPlatform::AmdOnWindows`]: AMD's Vulkan driver on Windows. Not under
/// Wine or Proton (Linux's driver is beneath) nor on another graphics API: no report names
/// them. `aid`: the test aid's answer, when it is set.
fn amd_on_windows(vendor: u32, backend: wgpu::Backend, windows: bool, wine: bool, aid: Option<bool>) -> bool {
    aid.unwrap_or(windows && !wine && vendor == nvf_play::settings_layout::known_crash::AMD && backend == wgpu::Backend::Vulkan)
}

/// [`amd_on_windows`] for this run's adapter; before the renderer is there, no.
fn adapter_scales(info: Option<&wgpu::AdapterInfo>) -> bool {
    // The adapter, Wine and the aid stay the same for the run.
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let Some(info) = info else { return false };
    *ANSWER.get_or_init(|| {
        let wine = cfg!(windows) && crate::wine::version().is_some();
        amd_on_windows(info.vendor, info.backend, cfg!(windows), wine, test_amd_full_screen())
    })
}

/// Test aid `NVF_PLAY_TEST_AMD_FULL_SCREEN`: `1` takes any adapter for one of
/// [`FullScreenPlatform::AmdOnWindows`], so that full screen there can be tried on other
/// hardware; `0` takes none, so that the freeze can be studied on an AMD GPU (#8608).
fn test_amd_full_screen() -> Option<bool> {
    match std::env::var("NVF_PLAY_TEST_AMD_FULL_SCREEN").ok()?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// The Resolution row's note where full screen is [`FullScreenPlatform::AmdOnWindows`].
const AMD_RESOLUTION_NOTE: &str = "The window's size, or in full screen the size the game is drawn at: on AMD graphics the display keeps its own. A new one goes back after 20 seconds unless you keep it.";

/// The words the Resolution row's note gives in place of its own (`settings::set_note_now`).
pub fn resolution_note(world: &World) -> Option<String> {
    let amd = world.get_resource::<MonitorModes>().is_some_and(|m| m.platform == FullScreenPlatform::AmdOnWindows);
    amd.then(|| fnv_util::words::tr(AMD_RESOLUTION_NOTE).to_string())
}

/// Why full screen draws the scene at a smaller size than the display's ([`full_screen_render_scale`]),
/// for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScaleWhy {
    MacOs,
    Wayland,
    AmdOnWindows,
    /// Windows or X11, and the monitor lists no video mode of that size.
    NoVideoMode,
}

impl ScaleWhy {
    fn text(self) -> &'static str {
        match self {
            ScaleWhy::MacOs => "macOS: a render scale, not a video mode",
            ScaleWhy::Wayland => "Wayland has no video modes: a render scale",
            ScaleWhy::AmdOnWindows => "AMD's Windows driver can freeze on a video mode change: a render scale",
            ScaleWhy::NoVideoMode => "the monitor has no video mode of that size: a render scale",
        }
    }
}

/// What the window's monitor can show: its own size (as the desktop has it, noted while
/// not in exclusive full screen) and its video modes.
#[derive(Resource, Clone, Debug, Default)]
pub struct MonitorModes {
    /// How full screen below the display's size is shown on this window system.
    pub platform: FullScreenPlatform,
    pub desktop: Option<UVec2>,
    pub modes: Vec<VideoMode>,
    /// Every monitor, for the Display "Monitor" list and for selecting one (its entity)
    /// once it is known.
    pub monitors: Vec<MonitorInfo>,
    /// The monitor the window is on now (its entity), for comparing against a chosen one.
    pub current: Option<Entity>,
}

/// A monitor: its connector name (stable — kept in the INI), its entity, its native size
/// (for the list's label), its position in the desktop (for a stable left-to-right,
/// top-to-bottom order) and whether it is the system's primary display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub name: String,
    pub entity: Entity,
    pub size: UVec2,
    pub position: IVec2,
    pub primary: bool,
}

impl MonitorModes {
    /// The sizes of the video modes, smallest first, none under 640x480. In a Wayland window,
    /// where the monitor lists only its current mode (#5657), also a half, two thirds and three
    /// quarters of the display's size each way (even, at its aspect) [design: choices for the
    /// render scale; 1920x1080 on a 3840x2160 display]. On [`FullScreenPlatform::AmdOnWindows`]
    /// none above the display's own: only a video mode could show it.
    pub fn sizes(&self) -> Vec<UVec2> {
        let mut s: Vec<UVec2> = self.modes.iter().map(|m| m.physical_size).collect();
        s.extend(self.desktop);
        if self.platform == FullScreenPlatform::Wayland {
            if let Some(d) = self.desktop {
                s.extend([(1, 2), (2, 3), (3, 4)].map(|(n, k)| (d * n / k) & UVec2::splat(!1)));
            }
        }
        s.retain(|s| s.x >= 640 && s.y >= 480);
        if self.platform == FullScreenPlatform::AmdOnWindows {
            s.retain(|s| Some(*s) == self.desktop || below_display(*s, self.desktop));
        }
        s.sort_by_key(|s| (u64::from(s.x) * u64::from(s.y), s.x));
        s.dedup();
        s
    }

    /// The video mode of size `size` with the highest refresh rate.
    fn mode_of(&self, size: UVec2) -> Option<VideoMode> {
        self.modes.iter().filter(|m| m.physical_size == size).max_by_key(|m| (m.refresh_rate_millihertz, m.bit_depth)).copied()
    }
}

/// The display full screen opens on: the Display "Monitor" choice (kept in the INI by
/// connector name), or the system's primary display until one is chosen (or if the chosen
/// one is not attached now), else the first.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct MonitorChoice(pub Option<String>);

/// The "Monitor" list's label for a display: "Display N (WxH)".
fn monitor_label(i: usize, m: &MonitorInfo) -> String {
    format!("Display {} ({}x{})", i + 1, m.size.x, m.size.y)
}

/// A stable display order, independent of the discovery order: left-to-right, then
/// top-to-bottom (the discovery order can put the window's current display first).
fn ordered(mut monitors: Vec<MonitorInfo>) -> Vec<MonitorInfo> {
    monitors.sort_by_key(|m| (m.position.x, m.position.y));
    monitors
}

/// The index in `modes.monitors` of the display full screen goes to: the chosen monitor by
/// its name, else the system's primary display, else the first. The list is ordered left
/// to right, so the first is not the primary on a desk whose primary display is not the
/// leftmost (#3334: a portrait display left of the main one took the game). `None` while
/// no monitor is known.
fn chosen_index(modes: &MonitorModes, monitor: &MonitorChoice) -> Option<usize> {
    let chosen = monitor.0.as_ref().and_then(|name| modes.monitors.iter().position(|m| &m.name == name));
    chosen.or_else(|| modes.monitors.iter().position(|m| m.primary)).or_else(|| (!modes.monitors.is_empty()).then_some(0))
}

/// The monitor selection for [`MonitorChoice`] ([`chosen_index`]); no monitor known yet →
/// `Primary`.
fn borderless_selection(modes: &MonitorModes, monitor: &MonitorChoice) -> MonitorSelection {
    chosen_index(modes, monitor).map_or(MonitorSelection::Primary, |i| MonitorSelection::Entity(modes.monitors[i].entity))
}

pub struct WindowModePlugin;

/// Apply the chosen window settings before telemetry snapshots their physical size.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ApplyWindowMode;

impl Plugin for WindowModePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FullScreenSize>().init_resource::<ExclusiveStepDown>().init_resource::<MonitorModes>().init_resource::<MonitorChoice>();
        #[cfg(not(uikit))]
        app.add_systems(Update, (watch_monitor, apply_display, log_mode).chain().in_set(ApplyWindowMode));
        // UIKit owns the iPad window's size and scale: the display settings never apply there.
        #[cfg(uikit)]
        app.add_systems(Update, (watch_monitor, apply_display.run_if(|| false), log_mode).chain().in_set(ApplyWindowMode));
    }
}

/// The settings page's switch: full screen on or off (`apply_display` does it).
pub fn set_borderless(world: &mut World, on: bool) {
    world.resource_mut::<Args>().window = if on { WindowChoice::Borderless } else { WindowChoice::Windowed };
}

/// "WxH".
pub fn size_text(s: UVec2) -> String {
    format!("{}x{}", s.x, s.y)
}

/// A size from "WxH" (at least 320x240, at most 16384 a side).
pub fn parse_size(t: &str) -> Option<UVec2> {
    let (w, h) = t.trim().split_once(['x', 'X'])?;
    let s = UVec2::new(w.trim().parse().ok()?, h.trim().parse().ok()?);
    (s.x >= 320 && s.y >= 240 && s.x <= 16384 && s.y <= 16384).then_some(s)
}

/// The resolution row's choices: the monitor's sizes (in a window none larger than the
/// monitor), the chosen one among them.
pub fn resolution_names(world: &World) -> Vec<String> {
    let m = world.resource::<MonitorModes>();
    let windowed = world.resource::<Args>().window == WindowChoice::Windowed;
    let mut sizes: Vec<UVec2> = m.sizes().into_iter().filter(|s| !windowed || m.desktop.is_none_or(|d| s.x <= d.x && s.y <= d.y)).collect();
    if let Some(c) = parse_size(&resolution_chosen(world)) {
        if !sizes.contains(&c) {
            sizes.push(c);
            sizes.sort_by_key(|s| (u64::from(s.x) * u64::from(s.y), s.x));
        }
    }
    sizes.into_iter().map(size_text).collect()
}

/// The resolution in use: the window's, or full screen's (the monitor's own when it is
/// borderless).
pub fn resolution_chosen(world: &World) -> String {
    let args = world.resource::<Args>();
    match (args.window, world.resource::<FullScreenSize>().0, world.resource::<MonitorModes>().desktop) {
        (WindowChoice::Windowed, ..) => parse_size(&args.size).map_or(args.size.clone(), size_text),
        (WindowChoice::Borderless, Some(s), _) | (WindowChoice::Borderless, None, Some(s)) => size_text(s),
        (WindowChoice::Borderless, None, None) => "desktop".to_string(),
    }
}

/// Take a resolution from the row: the window's size, or full screen's.
pub fn resolution_pick(world: &mut World, name: &str) -> bool {
    let Some(s) = parse_size(name) else { return false };
    if world.resource::<Args>().window == WindowChoice::Windowed {
        world.resource_mut::<Args>().size = size_text(s);
    } else {
        let desktop = world.resource::<MonitorModes>().desktop;
        world.resource_mut::<FullScreenSize>().0 = (desktop != Some(s)).then_some(s);
    }
    true
}

/// Both resolutions as the INI keeps them: `<window>;<full screen>`.
pub fn resolution_save(world: &World) -> String {
    let full = world.resource::<FullScreenSize>().0.map_or("desktop".to_string(), size_text);
    format!("{};{full}", world.resource::<Args>().size)
}

/// Both resolutions from the INI's text (a window's size alone also does).
pub fn resolution_load(world: &mut World, text: &str) -> bool {
    let (window, full) = text.split_once(';').unwrap_or((text, ""));
    let Some(window) = parse_size(window) else { return false };
    let full = match full.trim() {
        "" => world.resource::<FullScreenSize>().0,
        f if f.eq_ignore_ascii_case("desktop") => None,
        f => match parse_size(f) {
            Some(s) => Some(s),
            None => return false,
        },
    };
    world.resource_mut::<Args>().size = size_text(window);
    world.resource_mut::<FullScreenSize>().0 = full;
    true
}

/// The Display "Monitor" list's choices: each display as "Display N (WxH)".
pub fn monitor_names(world: &World) -> Vec<String> {
    world.resource::<MonitorModes>().monitors.iter().enumerate().map(|(i, m)| monitor_label(i, m)).collect()
}

/// The chosen display: the saved choice while it is still attached, else the primary
/// display ([`chosen_index`]).
pub fn monitor_chosen(world: &World) -> String {
    let m = world.resource::<MonitorModes>();
    let c = world.resource::<MonitorChoice>();
    chosen_index(m, c).map(|i| monitor_label(i, &m.monitors[i])).unwrap_or_default()
}

/// Choose a display by its label; false when it is not attached now.
pub fn monitor_pick(world: &mut World, label: &str) -> bool {
    let found = world.resource::<MonitorModes>().monitors.iter().enumerate().find(|(i, m)| monitor_label(*i, m) == label).map(|(_, m)| m.name.clone());
    let Some(name) = found else { return false };
    world.resource_mut::<MonitorChoice>().0 = Some(name);
    true
}

/// The monitor choice as the INI keeps it: its connector name, or "" for none (the first
/// display).
pub fn monitor_save(world: &World) -> String {
    world.resource::<MonitorChoice>().0.clone().unwrap_or_default()
}

/// The monitor choice from its INI text; "" is none (the primary display).
pub fn monitor_load(world: &mut World, text: &str) -> bool {
    let name = text.trim();
    world.resource_mut::<MonitorChoice>().0 = (!name.is_empty()).then(|| name.to_string());
    true
}

/// The primary window, its monitor and its handle (for the window system), as
/// [`watch_monitor`] reads them.
type PrimaryWindowOn = (&'static Window, Option<&'static OnMonitor>, Option<&'static bevy::window::RawHandleWrapper>);

/// Note the monitor full screen goes to ([`chosen_index`]) for the resolution list (its
/// video modes and, while not in exclusive full screen, its size), and the window's actual
/// monitor (from `OnMonitor`, for comparing against a chosen display). The modes are those
/// of the display the window is sent to, not of the one it is on: #3334 asked the portrait
/// display for a 1920x1080 at 160 Hz mode read from the other one.
#[allow(clippy::too_many_arguments)]
fn watch_monitor(
    windows: Query<PrimaryWindowOn, With<PrimaryWindow>>,
    monitors: Query<(Entity, &Monitor, Has<PrimaryMonitor>)>,
    choice: Res<MonitorChoice>,
    full: Res<FullScreenSize>,
    hidden: Option<Res<crate::handoff::Hidden>>,
    adapter: Option<Res<RenderAdapterInfo>>,
    mut modes: ResMut<MonitorModes>,
) {
    let Ok((w, on, handle)) = windows.single() else { return };
    let all = ordered(monitors.iter().map(|(e, m, primary)| MonitorInfo { name: m.name.clone().unwrap_or_default(), entity: e, size: m.physical_size(), position: m.physical_position, primary }).collect());
    let target = chosen_index(&MonitorModes { monitors: all.clone(), ..default() }, &choice).map(|i| all[i].entity);
    let monitor = target.and_then(|e| monitors.get(e).ok()).or_else(|| on.and_then(|o| monitors.get(o.0).ok())).or_else(|| monitors.iter().find(|m| m.2)).or_else(|| monitors.iter().next());
    let Some((_, m, _)) = monitor else { return };
    // While waiting on an old run that may still hold an exclusive display mode, do not
    // record a smaller mode as the monitor's desktop size (#3393) [design].
    let handoff_waiting = hidden.as_ref().is_some_and(|h| !h.is_released()) && full.0.is_some();
    let desktop = if matches!(w.mode, WindowMode::Fullscreen(..)) || handoff_waiting { modes.desktop } else { Some(m.physical_size()) };
    let current = on.map(|o| o.0);
    let platform = FullScreenPlatform::of(cfg!(target_os = "macos"), handle.map(crate::hdr::WindowSystem::of)).on_adapter(adapter_scales(adapter.as_ref().map(|a| -> &wgpu::AdapterInfo { a })));
    if modes.desktop != desktop || modes.modes != m.video_modes || modes.monitors != all || modes.current != current || modes.platform != platform {
        info!("window: monitor {} {}, {} video modes{}", m.name.as_deref().unwrap_or("?"), desktop.map_or("?".to_string(), size_text), m.video_modes.len(), platform_note(platform));
        modes.platform = platform;
        modes.desktop = desktop;
        modes.modes = m.video_modes.clone();
        modes.monitors = all;
        modes.current = current;
    }
}

/// The monitor line's note on how full screen below the display's size is shown, where it is
/// not a video mode.
fn platform_note(platform: FullScreenPlatform) -> &'static str {
    match platform {
        FullScreenPlatform::VideoModes => "",
        FullScreenPlatform::MacOs => "; full screen below its size: borderless at its size, a render scale (macOS)",
        FullScreenPlatform::Wayland => "; full screen below its size: borderless at its size, a render scale (Wayland has no video modes)",
        FullScreenPlatform::AmdOnWindows => "; full screen below its size: borderless at its size, a render scale (AMD graphics on Windows, #8608)",
    }
}

/// Whether exclusive full screen is held back for a handoff: either this run is leaving
/// (step down to borderless before spawning the successor so Windows does not restore the
/// display mode beneath the new run's swapchain on exit) or this is the new run waiting
/// for the old one to finish (#3393) [design]; or the present mode is changing
/// ([`ExclusiveStepDown`], #7875).
fn defer_exclusive(handoff: Option<&crate::handoff::Handoff>, hidden: Option<&crate::handoff::Hidden>, step_down: Option<&ExclusiveStepDown>) -> bool {
    handoff.is_some_and(crate::handoff::Handoff::leaving) || hidden.is_some_and(|h| !h.is_released()) || step_down.is_some_and(|s| s.0)
}

/// The window mode for the current settings and handoff state (#3393).
fn desired_mode(window: WindowChoice, full: Option<UVec2>, defer: bool, selection: MonitorSelection, modes: &MonitorModes) -> WindowMode {
    match (window, full, defer) {
        (WindowChoice::Windowed, _, _) => WindowMode::Windowed,
        (WindowChoice::Borderless, None, _) | (WindowChoice::Borderless, Some(_), true) => WindowMode::BorderlessFullscreen(selection),
        // macOS, Wayland and AMD on Windows: borderless at the display's size, the scene drawn to cost the
        // chosen size (`full_screen_render_scale`).
        (WindowChoice::Borderless, Some(_), false) if modes.platform.scales() => WindowMode::BorderlessFullscreen(selection),
        (WindowChoice::Borderless, Some(s), false) => match modes.mode_of(s) {
            Some(m) => WindowMode::Fullscreen(selection, VideoModeSelection::Specific(m)),
            None => {
                // Not known yet (or not the monitor's): borderless until it is. Below the
                // display's size the scene is then drawn to cost the chosen size
                // (`full_screen_render_scale`), not the display's (#5657).
                if !modes.modes.is_empty() {
                    if below_display(s, modes.desktop) {
                        let t = size_text(s);
                        warn!("window: the monitor has no video mode {t}; borderless full screen at the display's size instead, the scene drawn to cost {t} (render scale)");
                    } else {
                        warn!("window: the monitor has no video mode {}; borderless full screen instead", size_text(s));
                    }
                }
                WindowMode::BorderlessFullscreen(selection)
            }
        },
    }
}

/// What [`apply_display`] last made the window: the mode, the window size, the full-screen
/// size, the chosen monitor and whether exclusive full screen was deferred for handoff.
type DisplayWant = (WindowChoice, String, Option<UVec2>, Option<String>, bool);

/// [`apply_display`]'s frame-to-frame state.
#[derive(Default)]
struct DisplayState {
    /// The frame after a monitor move bounced through windowed: the target mode to enter.
    bounce: Option<WindowMode>,
    /// Split screen had the window last frame ([`split_holds_window`]).
    held: bool,
    /// Windows refused to put the desktop's display mode back on leaving exclusive full
    /// screen: the window stays exclusive and the restore is asked again at this time (#3332).
    restore_retry: Option<Instant>,
}

/// How long after a refused restore of the desktop's display mode it is asked again.
const RESTORE_RETRY: Duration = Duration::from_secs(2);

/// What a change of the window's mode asks of the display before winit is given it: a video
/// mode to switch the monitor to (entering exclusive full screen, or another exclusive
/// mode), the desktop's own mode back (leaving exclusive full screen), or nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DisplayStep {
    Enter(VideoMode),
    Restore,
    Nothing,
}

/// The display step of a change from `from` to `to`. winit 0.30 makes these two changes of
/// the display's mode itself and panics on any answer but success from Windows
/// [documented: winit 0.30.13 `platform_impl/windows/window.rs` `set_fullscreen`, the
/// `assert_eq!(res, DISP_CHANGE_SUCCESSFUL)` after each `ChangeDisplaySettingsExW`;
/// observed: #3332, -1 on the restore after the 20 s revert], so [`apply_display`] asks
/// Windows first and does not hand winit a change Windows refuses.
fn display_step(from: WindowMode, to: WindowMode) -> DisplayStep {
    match (from, to) {
        _ if from == to => DisplayStep::Nothing,
        (_, WindowMode::Fullscreen(_, VideoModeSelection::Specific(m))) => DisplayStep::Enter(m),
        // Exclusive to exclusive (the current video mode): winit only enters, no restore.
        (WindowMode::Fullscreen(..), WindowMode::Fullscreen(..)) => DisplayStep::Nothing,
        (WindowMode::Fullscreen(..), _) => DisplayStep::Restore,
        _ => DisplayStep::Nothing,
    }
}

/// The name of an answer of `ChangeDisplaySettingsExW` other than success, for the log
/// [documented: Microsoft Learn, ChangeDisplaySettingsExW, return values].
fn refusal_text(code: i32) -> String {
    let name = match code {
        1 => "DISP_CHANGE_RESTART",
        -1 => "DISP_CHANGE_FAILED",
        -2 => "DISP_CHANGE_BADMODE",
        -3 => "DISP_CHANGE_NOTUPDATED",
        -4 => "DISP_CHANGE_BADFLAGS",
        -5 => "DISP_CHANGE_BADPARAM",
        -6 => "DISP_CHANGE_BADDUALVIEW",
        _ => "an unknown answer",
    };
    format!("{name} ({code})")
}

/// The display device of a monitor selection (winit names a Windows monitor by its device,
/// e.g. `\\.\DISPLAY1` [documented: winit 0.30.13 `platform_impl/windows/monitor.rs`
/// `name`]); `None`: the primary display.
fn device_of(modes: &MonitorModes, selection: MonitorSelection) -> Option<String> {
    match selection {
        MonitorSelection::Entity(e) => modes.monitors.iter().find(|m| m.entity == e).map(|m| m.name.clone()),
        _ => None,
    }
}

/// The mode to give the window for a change from `from` to `to`, once Windows has been
/// asked: a video mode Windows says it cannot set gives borderless full screen on the same
/// display instead, and a refused restore of the desktop's mode keeps the window as it is
/// (exclusive) until a later ask succeeds. Each refusal is logged.
fn checked(from: WindowMode, to: WindowMode, selection: MonitorSelection, modes: &MonitorModes, state: &mut DisplayState) -> WindowMode {
    let retrying = state.restore_retry.take();
    match display_step(from, to) {
        DisplayStep::Enter(m) => match display_check::can_enter(device_of(modes, selection).as_deref(), &m) {
            Ok(()) => to,
            Err(code) => {
                warn!("window: Windows cannot set the video mode {} at {:.0} Hz ({}): borderless full screen instead", size_text(m.physical_size), m.refresh_rate_millihertz as f32 / 1000.0, refusal_text(code));
                WindowMode::BorderlessFullscreen(selection)
            }
        },
        DisplayStep::Restore => match display_check::restore() {
            Ok(()) => {
                if retrying.is_some() {
                    info!("window: the display's own mode is back");
                }
                to
            }
            Err(code) => {
                if retrying.is_none() {
                    warn!("window: Windows refused to put the display's own mode back ({}): exclusive full screen stays, asked again every {} s", refusal_text(code), RESTORE_RETRY.as_secs());
                }
                state.restore_retry = Some(Instant::now() + RESTORE_RETRY);
                from
            }
        },
        DisplayStep::Nothing => to,
    }
}

/// Asking Windows about a display-mode change before winit makes it (#3332).
#[cfg(windows)]
mod display_check {
    use bevy::window::VideoMode;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Graphics::Gdi::{ChangeDisplaySettingsExW, CDS_FULLSCREEN, CDS_TEST, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH};

    fn answer(res: i32) -> Result<(), i32> {
        if res == DISP_CHANGE_SUCCESSFUL {
            Ok(())
        } else {
            Err(res)
        }
    }

    /// Whether Windows can switch `device` (`None`: the primary display) to `m`: the mode
    /// is only tested (`CDS_TEST`), nothing changes [documented: Microsoft Learn,
    /// ChangeDisplaySettingsExW, CDS_TEST].
    pub fn can_enter(device: Option<&str>, m: &VideoMode) -> Result<(), i32> {
        // SAFETY: DEVMODEW is a plain C struct; all zeros is a valid value, and only the
        // fields named in dmFields are read.
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL | DM_DISPLAYFREQUENCY;
        dm.dmPelsWidth = m.physical_size.x;
        dm.dmPelsHeight = m.physical_size.y;
        dm.dmBitsPerPel = u32::from(m.bit_depth);
        // winit reports dmDisplayFrequency * 1000 [documented: winit 0.30.13 monitor.rs].
        dm.dmDisplayFrequency = m.refresh_rate_millihertz / 1000;
        let name: Option<Vec<u16>> = device.map(|d| d.encode_utf16().chain([0]).collect());
        let name_ptr = name.as_ref().map_or(null(), |n| n.as_ptr());
        // SAFETY: name_ptr is null or a NUL-terminated UTF-16 string that outlives the call;
        // dm is a valid DEVMODEW with dmSize set.
        answer(unsafe { ChangeDisplaySettingsExW(name_ptr, &dm, null_mut(), CDS_TEST, null()) })
    }

    /// Put the desktop's own display mode back, as winit does on leaving exclusive full
    /// screen (the same call: no device, no mode, `CDS_FULLSCREEN`) [documented: winit
    /// 0.30.13 window.rs `set_fullscreen`]. Done first here so a refusal is an error and not
    /// winit's panic; winit's own call after it then has nothing to change [hypothesis].
    pub fn restore() -> Result<(), i32> {
        // SAFETY: null device and mode are the documented "back to the registry's mode" call.
        answer(unsafe { ChangeDisplaySettingsExW(null(), null(), null_mut(), CDS_FULLSCREEN, null()) })
    }
}

/// Elsewhere winit does not change the display's mode with a panic on refusal: nothing to ask.
#[cfg(not(windows))]
mod display_check {
    use bevy::window::VideoMode;

    pub fn can_enter(_device: Option<&str>, _m: &VideoMode) -> Result<(), i32> {
        Ok(())
    }

    pub fn restore() -> Result<(), i32> {
        Ok(())
    }
}

/// Make the window what `Args` (`window`, `size`) and [`FullScreenSize`] ask, when they
/// change (and again once the monitor's modes are known, for exclusive full screen). Runs
/// on the main thread, where winit changes the display's mode too.
#[allow(clippy::too_many_arguments)]
fn apply_display(
    args: Res<Args>,
    full: Res<FullScreenSize>,
    modes: Res<MonitorModes>,
    monitor: Res<MonitorChoice>,
    handoff: Option<Res<crate::handoff::Handoff>>,
    hidden: Option<Res<crate::handoff::Hidden>>,
    step_down: Option<Res<ExclusiveStepDown>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut last: Local<Option<DisplayWant>>,
    mut state: Local<DisplayState>,
    scale_wanted: Option<ResMut<crate::upscaler::scale::RenderScaleWanted>>,
    _main_thread: NonSendMarker,
) {
    // macOS, Wayland, AMD on Windows, or no video mode of the size: full screen below the display's own size
    // is a render scale, not a video mode (`full_screen_render_scale`).
    if let Some(mut wanted) = scale_wanted {
        let aid = test_render_scale();
        let scale = full_screen_render_scale(args.window, full.0, &modes, split_holds_window(&args));
        let next = crate::upscaler::scale::RenderScaleWanted(aid.or(scale.map(|(s, _)| s)));
        if *wanted != next {
            match (next.0, scale) {
                (Some(s), _) if aid.is_some() => info!("window: the test aid's render scale, the scene drawn to cost {} (NVF_PLAY_TEST_RENDER_SCALE)", size_text(s)),
                (Some(s), Some((_, why))) => info!("{}", render_scale_line(s, modes.desktop, why)),
                (Some(s), None) => info!("window: full screen at the display's size, the scene drawn to cost {} (render scale)", size_text(s)),
                (None, _) if wanted.0.is_some() => info!("window: render scale off"),
                (None, _) => {}
            }
            *wanted = next;
        }
    }
    // Split screen places its windows itself (`crate::split`, each on its half, no frame):
    // full screen from the settings first put player 2's window over the whole screen,
    // its loading screen and black syncing screen there for 6 s, and leaving it showed
    // the window's title bar [design: borderless full screen on].
    // Once split screen ends, the settings' mode again.
    if split_holds_window(&args) {
        state.held = true;
        state.bounce = None;
        return;
    }
    if std::mem::take(&mut state.held) {
        *last = None;
    }
    let defer = defer_exclusive(handoff.as_deref(), hidden.as_deref(), step_down.as_deref());
    // The frame after a monitor move bounced through windowed: enter the target mode.
    if let Some(mode) = state.bounce {
        if let Ok(mut w) = windows.single_mut() {
            let selection = borderless_selection(&modes, &monitor);
            let mode = if defer && matches!(mode, WindowMode::Fullscreen(..)) { WindowMode::BorderlessFullscreen(selection) } else { mode };
            let mode = checked(w.mode, mode, selection, &modes, &mut state);
            if w.mode != mode {
                w.mode = mode;
            }
            state.bounce = None;
        }
        return;
    }
    let want = (args.window, args.size.clone(), full.0, monitor.0.clone(), defer);
    let retry_due = state.restore_retry.is_some_and(|t| Instant::now() >= t);
    // Re-applied when the choice or the monitors change: a chosen monitor's entity is only
    // known after the monitors are discovered, a frame or so after the start. Also when a
    // refused restore of the desktop's mode is due to be asked again.
    if last.as_ref() == Some(&want) && !modes.is_changed() && !retry_due {
        return;
    }
    let prev = last.replace(want);
    let Ok(mut w) = windows.single_mut() else { return };
    let prev_mode = w.mode;
    let selection = borderless_selection(&modes, &monitor);
    let mode = desired_mode(args.window, full.0, defer, selection, &modes);
    if w.mode == mode {
        // Back to the mode the window has (a refused restore no longer wanted).
        state.restore_retry = None;
    } else {
        // Moving full screen to a different display: the compositor ignores a full-screen
        // request to another output while already full screen [observed: #1641], so bounce
        // through windowed (one frame) and re-enter on the next. Only when the chosen
        // display is a specific monitor other than the one the window is already on.
        let target = match selection {
            MonitorSelection::Entity(e) => Some(e),
            _ => None,
        };
        let moving = target.is_some() && modes.current != target
            && matches!(w.mode, WindowMode::BorderlessFullscreen(_) | WindowMode::Fullscreen(..))
            && matches!(mode, WindowMode::BorderlessFullscreen(_) | WindowMode::Fullscreen(..));
        let next = if moving { WindowMode::Windowed } else { mode };
        let next = checked(w.mode, next, selection, &modes, &mut state);
        if next != w.mode {
            if moving {
                state.bounce = Some(mode);
            }
            w.mode = next;
        }
    }
    // A window of --size (leaving full screen keeps no size of its own [observed:
    // 800x600]). main checked --size at the start. Only apply --size on initial apply,
    // when --size itself changed, or when returning to windowed mode from full screen;
    // a window resized or maximized by the user must not be snapped back on monitor
    // refreshes (module doc).
    if should_apply_windowed_size(prev.as_ref().map(|p| p.1.as_str()), &args.size, prev_mode) {
        if let (WindowMode::Windowed, WindowMode::Windowed, Some(s)) = (mode, w.mode, parse_size(&args.size)) {
            if w.resolution.physical_size() != s {
                w.resolution.set_physical_resolution(s.x, s.y);
            }
        }
    }
}

/// Whether `s` has fewer pixels than the display's own size (`desktop`; not known yet: no).
fn below_display(s: UVec2, desktop: Option<UVec2>) -> bool {
    desktop.is_some_and(|d| u64::from(s.x) * u64::from(s.y) < u64::from(d.x) * u64::from(d.y))
}

/// The render scale full screen asks for, and why: a full-screen resolution below the
/// display's own stays borderless at the display's size, and the scene is drawn to cost the
/// chosen size instead (upscaler/scale.rs), where full screen cannot be that video mode:
///
/// - macOS ([`FullScreenPlatform::MacOs`], #5424): an exclusive video mode there changes the
///   whole desktop's resolution, and a mode of another aspect than the display's (1920x1080
///   on a 3440x1440 ultrawide) shows the game as a box in the middle of the screen.
/// - A Wayland window ([`FullScreenPlatform::Wayland`], #5657): there is no exclusive full
///   screen, so full screen was the display's size and the scene drawn at all of it (4x the
///   pixels of 1920x1080 on a 3840x2160 display).
/// - AMD's own Windows driver ([`FullScreenPlatform::AmdOnWindows`], #8608): the switch to a
///   video mode can freeze the game or lose the graphics device there.
/// - Windows and X11, when the monitor lists video modes but none of this size (#5657: the
///   same fallback to the display's size [`desired_mode`] makes).
///
/// Elsewhere the video mode stays. `None` in a window, while split screen holds the window,
/// while the monitor's modes are not known yet on Windows and X11, and unless the size has
/// fewer pixels than the display's own ([`below_display`]): an INI full-screen size at the
/// display's own (`1920x1080;3440x1440` on a 3440x1440 display) would otherwise turn the
/// multisampling off with nothing to scale (`scale::render_size` is `None` there).
fn full_screen_render_scale(window: WindowChoice, full: Option<UVec2>, modes: &MonitorModes, split: bool) -> Option<(UVec2, ScaleWhy)> {
    let s = full.filter(|s| window == WindowChoice::Borderless && !split && below_display(*s, modes.desktop))?;
    let why = match modes.platform {
        FullScreenPlatform::MacOs => ScaleWhy::MacOs,
        FullScreenPlatform::Wayland => ScaleWhy::Wayland,
        FullScreenPlatform::AmdOnWindows => ScaleWhy::AmdOnWindows,
        FullScreenPlatform::VideoModes if !modes.modes.is_empty() && modes.mode_of(s).is_none() => ScaleWhy::NoVideoMode,
        FullScreenPlatform::VideoModes => return None,
    };
    Some((s, why))
}

/// The log line for full screen's render scale: the display's size the window has, the size
/// the scene is drawn to cost, and why it is not a video mode.
fn render_scale_line(s: UVec2, desktop: Option<UVec2>, why: ScaleWhy) -> String {
    let at = desktop.map_or("the display's size".to_string(), |d| format!("the display's size {}", size_text(d)));
    format!("window: full screen borderless at {at}, the scene drawn to cost {} (render scale; {})", size_text(s), why.text())
}

/// Test aid `NVF_PLAY_TEST_RENDER_SCALE=<W>x<H>`: the scene drawn to cost that size on any
/// platform and in any window mode, so a smoke run on Windows and Linux covers the render
/// scale's pass (upscaler/scale.rs) where full screen keeps the video mode.
fn test_render_scale() -> Option<UVec2> {
    static AID: std::sync::OnceLock<Option<UVec2>> = std::sync::OnceLock::new();
    *AID.get_or_init(|| std::env::var("NVF_PLAY_TEST_RENDER_SCALE").ok().and_then(|v| parse_size(&v)))
}

/// Split screen has the window: player 2's game always, player 1's while split screen is
/// on (`NVF_SPLIT_P1`, set by `crate::split` and on a load's new run in split screen).
fn split_holds_window(args: &Args) -> bool {
    args.split_p2.is_some() || crate::split::is_p1()
}

/// Whether `apply_display` should enforce `args.size` on a windowed surface: true on
/// first apply, when the requested size changed, or when leaving a full-screen mode;
/// false when re-running for monitor-list changes while already windowed with the same
/// requested size [design].
fn should_apply_windowed_size(prev_size: Option<&str>, current_size: &str, prev_mode: WindowMode) -> bool {
    prev_size != Some(current_size) || prev_mode != WindowMode::Windowed
}

#[cfg(test)]
mod windowed_resize_tests;

/// [`log_mode`]'s frame-to-frame state: the mode and physical size it last printed, and the one
/// the window had the frame before.
#[derive(Default)]
struct LogState {
    printed: Option<(WindowMode, UVec2)>,
    before: Option<(WindowMode, UVec2)>,
}

impl LogState {
    /// This frame's `(mode, physical size)` when it is to be printed: at once while nothing has
    /// been printed yet (the start's), and otherwise once the size has held for a frame — a
    /// frame's border dragged across the screen changes the size every frame, and only the size
    /// it comes to rest at is worth a line [observed: the log before #4381 printed a window's
    /// size only when it equaled `--size`, so the surface 1280x721 of `--size 1280x720` (#3884)
    /// was never printed].
    fn holds(&mut self, now: (WindowMode, UVec2)) -> Option<(WindowMode, UVec2)> {
        let before = self.before;
        self.before = Some(now);
        let first = self.printed.is_none();
        if self.printed == Some(now) || !(first || before == Some(now)) {
            return None;
        }
        self.printed = Some(now);
        Some(now)
    }
}

/// The size the window was asked to have in `mode`: `--size` for a window, the display's own
/// size for borderless full screen ([`MonitorModes::desktop`], as the desktop has it), the video
/// mode's own for exclusive full screen. `None` while it is not known: the monitors are
/// discovered a frame or so after the start.
fn asked_size(mode: WindowMode, args: &Args, modes: &MonitorModes) -> Option<UVec2> {
    match mode {
        WindowMode::Windowed => parse_size(&args.size),
        WindowMode::BorderlessFullscreen(_) => modes.desktop,
        WindowMode::Fullscreen(_, VideoModeSelection::Specific(m)) => Some(m.physical_size),
        WindowMode::Fullscreen(..) => None,
    }
}

/// The line one mode and surface size is logged as: the mode and the size the window's surface
/// really has — [`Window::physical_size`], which bevy_winit keeps from winit's own `PhysicalSize`
/// on each resize [documented: engine/vendor/bevy_winit/src/state.rs `react_to_resize`] — and,
/// when that is not the size the mode asked for ([`asked_size`]), the size asked for as well
/// (#4381).
fn mode_line(mode: WindowMode, asked: Option<UVec2>, surface: UVec2) -> String {
    let line = |base: &str| match asked {
        Some(a) if a != surface => format!("{base}, asked {}, surface {}", size_text(a), size_text(surface)),
        _ => format!("{base}, {}", size_text(surface)),
    };
    match mode {
        WindowMode::Windowed => line("window: windowed"),
        WindowMode::BorderlessFullscreen(_) => line("window: borderless full screen"),
        // The video mode names the size asked for; the surface's own is printed only when it
        // differs, so the line reads "…, 1280x720 at 60 Hz, surface 1280x721".
        WindowMode::Fullscreen(_, VideoModeSelection::Specific(m)) => {
            let base = format!("window: exclusive full screen, {} at {:.0} Hz", size_text(m.physical_size), m.refresh_rate_millihertz as f32 / 1000.0);
            if m.physical_size == surface {
                base
            } else {
                format!("{base}, surface {}", size_text(surface))
            }
        }
        WindowMode::Fullscreen(..) => line("window: exclusive full screen"),
    }
}

/// Last physical surface reported by [`log_mode`], to log the actual physical size and
/// scale factor on startup, mode switches, scale changes, full-screen compositor resizes,
/// and windowed mismatches against `--size` without spamming every pixel of an interactive
/// border drag [design, #3884].
#[derive(Default)]
struct SurfaceLog {
    last: Option<(WindowMode, UVec2, u32)>,
    last_asked: Option<String>,
}

/// Format the `window: surface ...` diagnostic line when the window's physical surface
/// state should be logged; `None` when unchanged or suppressed mid-drag.
fn surface_line(state: &mut SurfaceLog, mode: WindowMode, physical: UVec2, logical: Vec2, scale: f32, asked: &str) -> Option<String> {
    let scale_bits = scale.to_bits();
    let now = (mode, physical, scale_bits);
    let asked_size = parse_size(asked);
    let should_log = match state.last {
        None => true,
        Some(prev) if prev == now => false,
        Some((prev_mode, prev_size, prev_scale)) => {
            prev_mode != mode
                || prev_scale != scale_bits
                || mode != WindowMode::Windowed
                || state.last_asked.as_deref() != Some(asked)
                || asked_size == Some(physical)
                || asked_size == Some(prev_size)
        }
    };
    state.last_asked = Some(asked.to_string());
    if !should_log {
        return None;
    }
    state.last = Some(now);
    let mismatch = if mode == WindowMode::Windowed && asked_size.is_some_and(|a| a != physical) {
        format!(" (asked {asked})")
    } else {
        String::new()
    };
    Some(format!(
        "window: surface {} physical, {:.0}x{:.0} logical, scale {scale:.3}{mismatch}",
        size_text(physical),
        logical.x,
        logical.y
    ))
}

/// One line each time the primary window settles on a mode and a surface size (the first: the
/// start's), in every mode including borderless full screen, so a size that is not the one asked
/// for is diagnosable from the log alone (#4381, the pixels #3884 cost a code trace over). The
/// physical size, logical size and scale factor print apart ([`surface_line`], #3884).
fn log_mode(args: Res<Args>, modes: Res<MonitorModes>, windows: Query<&Window, With<PrimaryWindow>>, mut log: Local<LogState>, mut surface: Local<SurfaceLog>) {
    let Ok(w) = windows.single() else { return };
    if let Some((mode, size)) = log.holds((w.mode, w.physical_size())) {
        info!("{}", mode_line(mode, asked_size(mode, &args, &modes), size));
    }
    if let Some(line) = surface_line(&mut surface, w.mode, w.physical_size(), Vec2::new(w.resolution.width(), w.resolution.height()), w.resolution.scale_factor(), &args.size) {
        info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_screen_below_the_display_is_a_render_scale_on_macos_and_wayland() {
        let hd = Some(UVec2::new(1920, 1080));
        let ultrawide = UVec2::new(3440, 1440);
        let mode = |s: UVec2| VideoMode { physical_size: s, bit_depth: 32, refresh_rate_millihertz: 60_000 };
        let on = |platform, desktop: Option<UVec2>, sizes: &[UVec2]| MonitorModes { platform, desktop, modes: sizes.iter().map(|s| mode(*s)).collect(), ..default() };
        let mac = on(FullScreenPlatform::MacOs, Some(ultrawide), &[ultrawide, UVec2::new(1920, 1080)]);
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &mac, false), Some((UVec2::new(1920, 1080), ScaleWhy::MacOs)));
        // Wayland (#5657): the monitor lists only its current mode, 3840x2160.
        let uhd = UVec2::new(3840, 2160);
        let wayland = on(FullScreenPlatform::Wayland, Some(uhd), &[uhd]);
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &wayland, false), Some((UVec2::new(1920, 1080), ScaleWhy::Wayland)));
        // Wayland even when the compositor lists the mode: it cannot be entered there.
        let listed = on(FullScreenPlatform::Wayland, Some(uhd), &[uhd, UVec2::new(1920, 1080)]);
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &listed, false), Some((UVec2::new(1920, 1080), ScaleWhy::Wayland)));
        // Windows and X11: the video mode stays when the monitor has it...
        let video = on(FullScreenPlatform::VideoModes, Some(uhd), &[uhd, UVec2::new(1920, 1080)]);
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &video, false), None);
        // ...and without it, the display's size with the scene at the size asked.
        let missing = on(FullScreenPlatform::VideoModes, Some(uhd), &[uhd]);
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &missing, false), Some((UVec2::new(1920, 1080), ScaleWhy::NoVideoMode)));
        // Modes not known yet there: nothing until they are.
        let unknown = on(FullScreenPlatform::VideoModes, Some(uhd), &[]);
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &unknown, false), None);
        for m in [&mac, &wayland, &missing] {
            // The display's own size, a window, or split screen: no scale.
            assert_eq!(full_screen_render_scale(WindowChoice::Borderless, None, m, false), None);
            assert_eq!(full_screen_render_scale(WindowChoice::Windowed, hd, m, false), None);
            assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, m, true), None);
            // The INI's full-screen size at (or above) the display's own: no scale, so the
            // multisampling stays (#5424 review, point 2).
            assert_eq!(full_screen_render_scale(WindowChoice::Borderless, m.desktop, m, false), None);
            assert_eq!(full_screen_render_scale(WindowChoice::Borderless, Some(UVec2::new(5120, 2880)), m, false), None);
            // The display not known yet: no scale.
            let no_desktop = MonitorModes { desktop: None, ..m.clone() };
            assert_eq!(full_screen_render_scale(WindowChoice::Borderless, hd, &no_desktop, false), None);
        }
    }

    #[test]
    fn full_screen_below_the_display_is_borderless_where_it_scales_and_a_video_mode_elsewhere() {
        let sel = MonitorSelection::Primary;
        let uhd = UVec2::new(3840, 2160);
        let hd = UVec2::new(1920, 1080);
        let m = VideoMode { physical_size: hd, bit_depth: 32, refresh_rate_millihertz: 60_000 };
        let native = VideoMode { physical_size: uhd, ..m };
        for platform in [FullScreenPlatform::MacOs, FullScreenPlatform::Wayland] {
            let modes = MonitorModes { platform, desktop: Some(uhd), modes: vec![native, m], ..default() };
            assert_eq!(desired_mode(WindowChoice::Borderless, Some(hd), false, sel, &modes), WindowMode::BorderlessFullscreen(sel), "{platform:?}");
        }
        let modes = MonitorModes { platform: FullScreenPlatform::VideoModes, desktop: Some(uhd), modes: vec![native, m], ..default() };
        assert_eq!(desired_mode(WindowChoice::Borderless, Some(hd), false, sel, &modes), WindowMode::Fullscreen(sel, VideoModeSelection::Specific(m)));
        // No such mode: borderless (and `full_screen_render_scale` scales it).
        let modes = MonitorModes { modes: vec![native], ..modes };
        assert_eq!(desired_mode(WindowChoice::Borderless, Some(hd), false, sel, &modes), WindowMode::BorderlessFullscreen(sel));
    }

    /// #8608: on AMD's Vulkan driver on Windows, and there alone, a video mode is not used.
    #[test]
    fn full_screen_is_a_render_scale_on_amd_s_windows_driver_alone() {
        use wgpu::Backend::{Dx12, Vulkan};
        const AMD: u32 = 0x1002;
        assert!(amd_on_windows(AMD, Vulkan, true, false, None));
        assert!(!amd_on_windows(0x10DE, Vulkan, true, false, None), "NVIDIA");
        assert!(!amd_on_windows(0x8086, Vulkan, true, false, None), "Intel");
        assert!(!amd_on_windows(AMD, Dx12, true, false, None), "another graphics API");
        assert!(!amd_on_windows(AMD, Vulkan, false, false, None), "Linux");
        assert!(!amd_on_windows(AMD, Vulkan, true, true, None), "Wine, Proton");
        assert!(amd_on_windows(0x10DE, Vulkan, true, false, Some(true)) && !amd_on_windows(AMD, Vulkan, true, false, Some(false)), "the test aid");
        use FullScreenPlatform::{AmdOnWindows, MacOs, VideoModes, Wayland};
        assert_eq!([VideoModes, MacOs, Wayland].map(|p| p.on_adapter(true)), [AmdOnWindows, MacOs, Wayland]);
        assert_eq!(VideoModes.on_adapter(false), VideoModes);
    }

    /// #8608's picks (1600x900 and 1280x720 on a 1920x1080 display) never leave borderless full
    /// screen: the size is drawn instead, and going back to the display's own ends the scale.
    #[test]
    fn a_resolution_picked_on_amd_in_windows_never_enters_a_video_mode() {
        let sel = MonitorSelection::Primary;
        let mode = |w, h| VideoMode { physical_size: UVec2::new(w, h), bit_depth: 32, refresh_rate_millihertz: 60_000 };
        let hd = UVec2::new(1920, 1080);
        let modes = MonitorModes { platform: FullScreenPlatform::AmdOnWindows, desktop: Some(hd), modes: vec![mode(1280, 720), mode(1600, 900), mode(1920, 1080), mode(2560, 1440)], ..default() };
        // A larger size (a driver's virtual one) could only be a video mode: not offered.
        assert_eq!(modes.sizes(), [UVec2::new(1280, 720), UVec2::new(1600, 900), hd]);
        for size in [UVec2::new(1280, 720), UVec2::new(1600, 900), UVec2::new(2560, 1440)] {
            assert_eq!(desired_mode(WindowChoice::Borderless, Some(size), false, sel, &modes), WindowMode::BorderlessFullscreen(sel), "{size}");
        }
        let small = Some(UVec2::new(1280, 720));
        assert_eq!(full_screen_render_scale(WindowChoice::Borderless, small, &modes, false), Some((UVec2::new(1280, 720), ScaleWhy::AmdOnWindows)));
        for back in [None, Some(hd)] {
            assert_eq!(full_screen_render_scale(WindowChoice::Borderless, back, &modes, false), None);
        }
        // A window keeps its size: nothing is scaled.
        assert_eq!(full_screen_render_scale(WindowChoice::Windowed, small, &modes, false), None);
    }

    #[test]
    fn the_resolution_note_says_so_on_amd_in_windows() {
        let mut world = World::new();
        assert_eq!(resolution_note(&world), None);
        world.insert_resource(MonitorModes { platform: FullScreenPlatform::VideoModes, ..default() });
        assert_eq!(resolution_note(&world), None);
        world.insert_resource(MonitorModes { platform: FullScreenPlatform::AmdOnWindows, ..default() });
        assert!(resolution_note(&world).is_some_and(|n| !n.is_empty()));
        assert_eq!(nvf_play::settings::note_over_budget(AMD_RESOLUTION_NOTE), None);
    }

    #[test]
    fn the_platform_is_macos_by_the_build_and_wayland_by_the_window() {
        use crate::hdr::WindowSystem as W;
        assert_eq!(FullScreenPlatform::of(true, None), FullScreenPlatform::MacOs);
        assert_eq!(FullScreenPlatform::of(false, Some(W::Wayland)), FullScreenPlatform::Wayland);
        // XWayland is an X11 window: its video modes are used (#5657: faster there).
        assert_eq!(FullScreenPlatform::of(false, Some(W::X11)), FullScreenPlatform::VideoModes);
        assert_eq!(FullScreenPlatform::of(false, Some(W::Windows)), FullScreenPlatform::VideoModes);
        assert_eq!(FullScreenPlatform::of(false, None), FullScreenPlatform::VideoModes);
        assert!(!FullScreenPlatform::VideoModes.scales() && FullScreenPlatform::Wayland.scales() && FullScreenPlatform::MacOs.scales());
    }

    #[test]
    fn the_render_scale_line_says_what_is_drawn_and_why() {
        let line = render_scale_line(UVec2::new(1920, 1080), Some(UVec2::new(3840, 2160)), ScaleWhy::Wayland);
        assert_eq!(line, "window: full screen borderless at the display's size 3840x2160, the scene drawn to cost 1920x1080 (render scale; Wayland has no video modes: a render scale)");
        assert!(render_scale_line(UVec2::new(1920, 1080), None, ScaleWhy::NoVideoMode).contains("no video mode of that size"));
        assert!(platform_note(FullScreenPlatform::VideoModes).is_empty());
        assert!(platform_note(FullScreenPlatform::Wayland).contains("render scale"));
    }

    #[test]
    fn a_wayland_monitor_s_list_offers_sizes_below_its_own() {
        let uhd = UVec2::new(3840, 2160);
        let one = vec![VideoMode { physical_size: uhd, bit_depth: 32, refresh_rate_millihertz: 60_000 }];
        let wayland = MonitorModes { platform: FullScreenPlatform::Wayland, desktop: Some(uhd), modes: one.clone(), ..default() };
        assert_eq!(wayland.sizes(), vec![UVec2::new(1920, 1080), UVec2::new(2560, 1440), UVec2::new(2880, 1620), uhd]);
        // Even sizes, none under 640x480.
        let odd = MonitorModes { desktop: Some(UVec2::new(2560, 1080)), modes: vec![], ..wayland.clone() };
        assert!(odd.sizes().iter().all(|s| s.x % 2 == 0 && s.y % 2 == 0), "{:?}", odd.sizes());
        let small = MonitorModes { desktop: Some(UVec2::new(800, 600)), modes: vec![], ..wayland.clone() };
        assert_eq!(small.sizes(), vec![UVec2::new(800, 600)]);
        // Elsewhere only the monitor's own modes.
        let x11 = MonitorModes { platform: FullScreenPlatform::VideoModes, ..wayland };
        assert_eq!(x11.sizes(), vec![uhd]);
    }

    #[test]
    fn the_line_names_the_surface_size_and_the_size_asked_when_they_differ() {
        let (w, tall) = (UVec2::new(1280, 720), UVec2::new(1280, 721));
        // The size asked, met: the line reads as it always has.
        assert_eq!(mode_line(WindowMode::Windowed, Some(w), w), "window: windowed, 1280x720");
        // #4381: a surface one row off the size asked read as the size asked (the line printed
        // the logical size, and only when it equaled --size); now both are named.
        assert_eq!(mode_line(WindowMode::Windowed, Some(w), tall), "window: windowed, asked 1280x720, surface 1280x721");
        // Borderless prints the monitor's surface in every case, not no size at all.
        let borderless = WindowMode::BorderlessFullscreen(MonitorSelection::Primary);
        let (desk, one_more) = (UVec2::new(3840, 2160), UVec2::new(3840, 2161));
        assert_eq!(mode_line(borderless, Some(desk), desk), "window: borderless full screen, 3840x2160");
        assert_eq!(mode_line(borderless, Some(desk), one_more), "window: borderless full screen, asked 3840x2160, surface 3840x2161");
        // The size is printed even when what was asked is not known yet (no monitor discovered).
        assert_eq!(mode_line(borderless, None, one_more), "window: borderless full screen, 3840x2161");
        // Exclusive full screen names the video mode it asked for; the surface only when it differs.
        let mode = VideoMode { physical_size: w, bit_depth: 32, refresh_rate_millihertz: 60_000 };
        let full = WindowMode::Fullscreen(MonitorSelection::Primary, VideoModeSelection::Specific(mode));
        assert_eq!(mode_line(full, Some(w), w), "window: exclusive full screen, 1280x720 at 60 Hz");
        assert_eq!(mode_line(full, Some(w), tall), "window: exclusive full screen, 1280x720 at 60 Hz, surface 1280x721");
    }

    #[test]
    fn a_size_is_printed_once_it_holds_and_each_state_once() {
        let (a, b, c) = ((WindowMode::Windowed, UVec2::new(1280, 720)), (WindowMode::Windowed, UVec2::new(1280, 721)), (WindowMode::Windowed, UVec2::new(1290, 730)));
        let mut log = LogState::default();
        // The start's state is printed at once, and once.
        assert_eq!(log.holds(a), Some(a));
        assert_eq!(log.holds(a), None);
        // A size that changes every frame (a border dragged) is passed over...
        assert_eq!(log.holds(b), None);
        // ...and printed when it comes to rest.
        assert_eq!(log.holds(b), Some(b));
        assert_eq!(log.holds(c), None);
        assert_eq!(log.holds(c), Some(c));
        // A change of mode is printed once its size holds, and the way back too, at the same size.
        let borderless = (WindowMode::BorderlessFullscreen(MonitorSelection::Primary), UVec2::new(3840, 2160));
        assert_eq!(log.holds(borderless), None, "the frame the mode changed is still settling");
        assert_eq!(log.holds(borderless), Some(borderless));
        let back = (WindowMode::Windowed, UVec2::new(3840, 2160));
        assert_eq!(log.holds(back), None);
        assert_eq!(log.holds(back), Some(back));
        // The mode bounce through windowed while moving displays is one frame: it is not printed.
        let bounce = (WindowMode::Windowed, UVec2::new(1280, 800));
        assert_eq!(log.holds(bounce), None);
        let target = (WindowMode::BorderlessFullscreen(MonitorSelection::Primary), UVec2::new(3840, 2160));
        assert_eq!(log.holds(target), None);
        assert_eq!(log.holds(target), Some(target));
    }

    #[test]
    fn the_size_asked_is_size_for_a_window_and_the_display_or_the_mode_in_full_screen() {
        use clap::Parser;
        let args = Args::parse_from(["nvforever", "--size", "1280x720"]);
        let modes = MonitorModes { desktop: Some(UVec2::new(1920, 1080)), ..default() };
        assert_eq!(asked_size(WindowMode::Windowed, &args, &modes), Some(UVec2::new(1280, 720)));
        assert_eq!(asked_size(WindowMode::BorderlessFullscreen(MonitorSelection::Primary), &args, &modes), Some(UVec2::new(1920, 1080)), "borderless asks for the display's own size, not --size");
        let mode = VideoMode { physical_size: UVec2::new(1600, 900), bit_depth: 32, refresh_rate_millihertz: 144_000 };
        assert_eq!(asked_size(WindowMode::Fullscreen(MonitorSelection::Primary, VideoModeSelection::Specific(mode)), &args, &modes), Some(UVec2::new(1600, 900)));
        // No display discovered yet: nothing is asked of the window.
        assert_eq!(asked_size(WindowMode::BorderlessFullscreen(MonitorSelection::Primary), &args, &MonitorModes::default()), None);
    }

    #[test]
    fn sizes_read_and_write_as_wxh() {
        assert_eq!(parse_size(" 1600x900 "), Some(UVec2::new(1600, 900)));
        assert_eq!(parse_size("1600X900"), Some(UVec2::new(1600, 900)));
        assert_eq!(parse_size("100x100"), None);
        assert_eq!(parse_size("wide"), None);
        assert_eq!(size_text(UVec2::new(1280, 800)), "1280x800");
    }

    #[test]
    fn the_monitor_sizes_are_listed_smallest_first_once_each() {
        let mode = |x, y, hz| VideoMode { physical_size: UVec2::new(x, y), bit_depth: 32, refresh_rate_millihertz: hz };
        let m = MonitorModes { desktop: Some(UVec2::new(1920, 1080)), modes: vec![mode(1280, 720, 60000), mode(1920, 1080, 60000), mode(1920, 1080, 144000), mode(640, 400, 60000), mode(1600, 900, 60000)], ..default() };
        assert_eq!(m.sizes(), [UVec2::new(1280, 720), UVec2::new(1600, 900), UVec2::new(1920, 1080)]);
        assert_eq!(m.mode_of(UVec2::new(1920, 1080)).map(|m| m.refresh_rate_millihertz), Some(144000), "the highest refresh rate");
        assert_eq!(m.mode_of(UVec2::new(1024, 768)), None);
    }

    #[test]
    fn borderless_opens_on_the_chosen_display_else_the_first() {
        let e1 = Entity::from_raw_u32(1).unwrap();
        let e2 = Entity::from_raw_u32(2).unwrap();
        let info = |name: &str, e| MonitorInfo { name: name.to_string(), entity: e, size: UVec2::new(1920, 1080), position: IVec2::ZERO, primary: false };
        let modes = MonitorModes { monitors: vec![info("DP-1", e1), info("HDMI-A-1", e2)], ..default() };
        // No choice and no display marked primary: the first display.
        assert_eq!(borderless_selection(&modes, &MonitorChoice(None)), MonitorSelection::Entity(e1));
        // A chosen display that is attached: its entity.
        assert_eq!(borderless_selection(&modes, &MonitorChoice(Some("HDMI-A-1".into()))), MonitorSelection::Entity(e2));
        // A chosen display that is not attached now (unplugged): the first display (none is
        // marked primary here).
        assert_eq!(borderless_selection(&modes, &MonitorChoice(Some("DP-2".into()))), MonitorSelection::Entity(e1));
        // No monitors known yet: the initial (primary) selection.
        assert_eq!(borderless_selection(&MonitorModes::default(), &MonitorChoice(None)), MonitorSelection::Primary);
    }

    /// #3334: a portrait display left of the primary one. With no choice kept the game goes
    /// to the primary display, not the leftmost, and the Monitor row says so.
    #[test]
    fn with_no_choice_full_screen_goes_to_the_primary_display() {
        let (portrait, main) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap());
        let monitors = ordered(vec![
            MonitorInfo { name: "DISPLAY1".into(), entity: main, size: UVec2::new(3840, 2160), position: IVec2::ZERO, primary: true },
            MonitorInfo { name: "DISPLAY2".into(), entity: portrait, size: UVec2::new(1080, 1920), position: IVec2::new(-1080, 0), primary: false },
        ]);
        let modes = MonitorModes { monitors, ..default() };
        assert_eq!(modes.monitors[0].entity, portrait, "the list stays left to right");
        assert_eq!(borderless_selection(&modes, &MonitorChoice(None)), MonitorSelection::Entity(main));
        assert_eq!(borderless_selection(&modes, &MonitorChoice(Some("DISPLAY2".into()))), MonitorSelection::Entity(portrait));
        // A kept choice that is unplugged: the primary again.
        assert_eq!(borderless_selection(&modes, &MonitorChoice(Some("DISPLAY3".into()))), MonitorSelection::Entity(main));
        let mut world = World::new();
        world.insert_resource(modes);
        world.init_resource::<MonitorChoice>();
        assert_eq!(monitor_chosen(&world), "Display 2 (3840x2160)");
    }

    #[test]
    fn the_monitor_list_picks_a_display_by_label() {
        let mut world = World::new();
        world.init_resource::<MonitorModes>();
        world.init_resource::<MonitorChoice>();
        world.resource_mut::<MonitorModes>().monitors = vec![MonitorInfo { name: "HDMI-A-1".to_string(), entity: Entity::from_raw_u32(1).unwrap(), size: UVec2::new(1920, 1080), position: IVec2::ZERO, primary: true }];
        // The list shows each display's label, and the default (nothing saved) is the first.
        assert_eq!(monitor_names(&world), vec!["Display 1 (1920x1080)".to_string()]);
        assert_eq!(monitor_chosen(&world), "Display 1 (1920x1080)");
        // Pick it by label; a label that is not attached is refused.
        assert!(monitor_pick(&mut world, "Display 1 (1920x1080)"));
        assert_eq!(monitor_chosen(&world), "Display 1 (1920x1080)");
        assert!(!monitor_pick(&mut world, "Display 2 (2560x1440)"));
        // A saved display that is then unplugged reads as the first (the effective selection).
        world.resource_mut::<MonitorModes>().monitors.clear();
        assert_eq!(monitor_chosen(&world), "");
    }

    #[test]
    fn displays_are_ordered_left_to_right_then_top_to_bottom() {
        let m = |x, y| MonitorInfo { name: format!("({x},{y})"), entity: Entity::PLACEHOLDER, size: UVec2::ZERO, position: IVec2::new(x, y), primary: false };
        let ordered = ordered(vec![m(0, 100), m(-200, 0), m(0, 0), m(200, 0)]);
        let pos: Vec<IVec2> = ordered.iter().map(|m| m.position).collect();
        assert_eq!(pos, vec![IVec2::new(-200, 0), IVec2::new(0, 0), IVec2::new(0, 100), IVec2::new(200, 0)]);
    }

    #[test]
    fn only_leaving_or_entering_exclusive_full_screen_asks_the_display() {
        let mode = |x, y, hz| VideoMode { physical_size: UVec2::new(x, y), bit_depth: 32, refresh_rate_millihertz: hz };
        let sel = MonitorSelection::Primary;
        let small = WindowMode::Fullscreen(sel, VideoModeSelection::Specific(mode(640, 480, 144_000)));
        let other = WindowMode::Fullscreen(sel, VideoModeSelection::Specific(mode(800, 600, 60_000)));
        let borderless = WindowMode::BorderlessFullscreen(sel);
        // #3332: the 20 s revert from 640x480 exclusive to borderless is a restore.
        assert_eq!(display_step(small, borderless), DisplayStep::Restore);
        assert_eq!(display_step(small, WindowMode::Windowed), DisplayStep::Restore);
        assert_eq!(display_step(borderless, small), DisplayStep::Enter(mode(640, 480, 144_000)));
        assert_eq!(display_step(WindowMode::Windowed, small), DisplayStep::Enter(mode(640, 480, 144_000)));
        // One exclusive mode to another: winit only enters the new one.
        assert_eq!(display_step(small, other), DisplayStep::Enter(mode(800, 600, 60_000)));
        assert_eq!(display_step(small, small), DisplayStep::Nothing);
        assert_eq!(display_step(borderless, WindowMode::Windowed), DisplayStep::Nothing);
        assert_eq!(display_step(WindowMode::Windowed, borderless), DisplayStep::Nothing);
    }

    #[test]
    fn a_refused_display_change_is_named_in_the_log() {
        assert_eq!(refusal_text(-1), "DISP_CHANGE_FAILED (-1)");
        assert_eq!(refusal_text(-2), "DISP_CHANGE_BADMODE (-2)");
        assert_eq!(refusal_text(7), "an unknown answer (7)");
    }

    #[test]
    fn the_display_device_is_the_chosen_monitor_s_name() {
        let mut modes = MonitorModes::default();
        let e = Entity::from_raw_u32(3).unwrap();
        modes.monitors = vec![MonitorInfo { name: r"\.\DISPLAY2".to_string(), entity: e, size: UVec2::new(1920, 1080), position: IVec2::ZERO, primary: false }];
        assert_eq!(device_of(&modes, MonitorSelection::Entity(e)).as_deref(), Some(r"\.\DISPLAY2"));
        assert_eq!(device_of(&modes, MonitorSelection::Primary), None);
    }

    /// #3884: the physical surface size and scale factor are logged on startup (including
    /// when the OS hands back a different height than `--size`), on scale or full-screen
    /// surface changes, and on transitions away from `--size`, without spamming mid-drag.
    #[test]
    fn surface_log_reports_mismatches_and_full_screen_resizes_without_drag_spam() {
        let mut s = SurfaceLog::default();
        let first = surface_line(&mut s, WindowMode::Windowed, UVec2::new(1280, 720), Vec2::new(1280.0, 720.0), 1.0, "1280x720");
        assert_eq!(first.as_deref(), Some("window: surface 1280x720 physical, 1280x720 logical, scale 1.000"));
        assert_eq!(surface_line(&mut s, WindowMode::Windowed, UVec2::new(1280, 720), Vec2::new(1280.0, 720.0), 1.0, "1280x720"), None);
        // OS configure hands back 1280x721 while --size asked for 1280x720: logged once with "(asked 1280x720)".
        let off = surface_line(&mut s, WindowMode::Windowed, UVec2::new(1280, 721), Vec2::new(1280.0, 721.0), 1.0, "1280x720");
        assert_eq!(off.as_deref(), Some("window: surface 1280x721 physical, 1280x721 logical, scale 1.000 (asked 1280x720)"));
        // Subsequent drag frames away from --size stay quiet.
        assert_eq!(surface_line(&mut s, WindowMode::Windowed, UVec2::new(1284, 725), Vec2::new(1284.0, 725.0), 1.0, "1280x720"), None);
        // Scale factor change logs immediately.
        let scaled = surface_line(&mut s, WindowMode::Windowed, UVec2::new(1284, 725), Vec2::new(642.0, 362.5), 2.0, "1280x720");
        assert_eq!(scaled.as_deref(), Some("window: surface 1284x725 physical, 642x362 logical, scale 2.000 (asked 1280x720)"));
        // Borderless full screen logs both the mode switch and the compositor's subsequent resize.
        let fs = WindowMode::BorderlessFullscreen(MonitorSelection::Primary);
        let enter = surface_line(&mut s, fs, UVec2::new(1280, 721), Vec2::new(1280.0, 721.0), 1.0, "1280x720");
        assert_eq!(enter.as_deref(), Some("window: surface 1280x721 physical, 1280x721 logical, scale 1.000"));
        let full = surface_line(&mut s, fs, UVec2::new(3840, 2161), Vec2::new(3840.0, 2161.0), 1.0, "1280x720");
        assert_eq!(full.as_deref(), Some("window: surface 3840x2161 physical, 3840x2161 logical, scale 1.000"));
    }

    #[test]
    fn exclusive_full_screen_defers_to_borderless_during_handoff() {
        let m = VideoMode { physical_size: UVec2::new(1366, 768), bit_depth: 32, refresh_rate_millihertz: 144_000 };
        let sel = MonitorSelection::Primary;
        let modes = MonitorModes { desktop: Some(UVec2::new(2560, 1440)), modes: vec![m], ..default() };
        // During handoff (old run leaving or new run waiting): borderless instead of exclusive (#3393).
        assert_eq!(desired_mode(WindowChoice::Borderless, Some(UVec2::new(1366, 768)), true, sel, &modes), WindowMode::BorderlessFullscreen(sel));
        // Once handoff finishes: enters the chosen exclusive video mode.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(desired_mode(WindowChoice::Borderless, Some(UVec2::new(1366, 768)), false, sel, &modes), WindowMode::Fullscreen(sel, VideoModeSelection::Specific(m)));
        // Windowed mode stays windowed either way.
        assert_eq!(desired_mode(WindowChoice::Windowed, Some(UVec2::new(1366, 768)), true, sel, &modes), WindowMode::Windowed);
        // Native desktop full screen stays borderless either way.
        assert_eq!(desired_mode(WindowChoice::Borderless, None, false, sel, &modes), WindowMode::BorderlessFullscreen(sel));
    }

    #[test]
    fn watch_monitor_does_not_record_desktop_size_while_hidden_new_run_waits_for_exclusive() {
        let mut world = World::new();
        world.init_resource::<MonitorChoice>();
        world.init_resource::<MonitorModes>();
        world.insert_resource(FullScreenSize(Some(UVec2::new(1366, 768))));
        world.insert_resource(crate::handoff::Hidden::new(std::path::PathBuf::new(), false));
        let mon = world.spawn((
            Monitor {
                name: Some("DISPLAY2".into()),
                physical_height: 768,
                physical_width: 1366,
                physical_position: IVec2::ZERO,
                refresh_rate_millihertz: Some(144_000),
                scale_factor: 1.0,
                video_modes: vec![
                    VideoMode { physical_size: UVec2::new(1366, 768), bit_depth: 32, refresh_rate_millihertz: 144_000 },
                    VideoMode { physical_size: UVec2::new(2560, 1440), bit_depth: 32, refresh_rate_millihertz: 144_000 },
                ],
            },
            PrimaryMonitor,
        )).id();
        world.spawn((Window { mode: WindowMode::BorderlessFullscreen(MonitorSelection::Entity(mon)), ..default() }, PrimaryWindow, OnMonitor(mon)));
        let mut sched = Schedule::default();
        sched.add_systems(watch_monitor);
        sched.run(&mut world);
        // While Hidden is not released, 1366x768 must not be recorded as the native desktop size.
        assert_eq!(world.resource::<MonitorModes>().desktop, None);
        // Once the old run exits and Hidden is removed (monitor back at 2560x1440), desktop is recorded.
        world.remove_resource::<crate::handoff::Hidden>();
        let mut m = world.get_mut::<Monitor>(mon).unwrap();
        m.physical_width = 2560;
        m.physical_height = 1440;
        sched.run(&mut world);
        assert_eq!(world.resource::<MonitorModes>().desktop, Some(UVec2::new(2560, 1440)));
    }
}
