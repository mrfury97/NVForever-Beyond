//! Loading a save, or going back to the main menu, while playing, without the window
//! closing and another opening (docs/design/save-load.md, "Loading while playing").
//! NVForever still starts again, so a save always lands in a world built fresh from the
//! plugins and nothing of the run before carries over; the change of program is hidden
//! behind a loading screen [design, owner 2026-10-16]. The two runs overlap only for the
//! new run's first moments, not for its whole load [owner 2026-11-01, #1357: the old run
//! held its whole game, about 3.7 GB, while the new one loaded]:
//!
//! 1. This run brings a loading screen up (`nvf_play::loading::CoverRequest`, its picture
//!    one for the save's place), which holds the game. Once it is drawn, the new run
//!    starts with `--handoff <file>` and this window's place and size (`--window-at`,
//!    `--size`, `--window-maximized`), and its mode and the area it covers in physical
//!    pixels (`--handoff-window`, [`OldWindow`]: in full screen the display's, #8040);
//!    this run then updates a few times a second only.
//! 2. The new run opens its window hidden at that place ([`Hidden`]), and shows it only
//!    once it is in the old window's mode and place ([`placed_like`], at most
//!    [`PLACE_WAIT_SECS`] more), so the cover goes to the same picture in the same place. A save it cannot
//!    load (made with plugins that cannot be loaded now, damaged, of another format) opens
//!    the main menu instead, and once the window is up a message box says why
//!    ([`LoadFailed`]; owner 2026-11-01), as for `--load` given by hand. As soon as its own
//!    loading screen (or the main menu) is up and drawn for [`SETTLE_SECS`], it shows its
//!    window over the old one, takes the focus and writes the file; it loads behind its
//!    screen from then on, alone. (Holding its script data build until then took the
//!    swap's peak from 7.6 to 6.1 GB but the load from 6-12 s to 16 s: not done.) Only
//!    the last step, making its game and putting the save back
//!    (`nvf_play::script::ScriptState::held`, set from the first frame: #2210), waits until the old run has taken the file
//!    away as it ends, or [`ACK_WAIT_SECS`] after the file was written: on a busy machine
//!    the screen's first frames were slow enough for the save to be put back before the
//!    window was shown, while the old run still held its game (#1651).
//!    Its world (`world::stream`, `readahead::read_ahead`) waits until the old process
//!    has ended ([`OldRun`]; at most [`OLD_RUN_WAIT_SECS`] after the file is written),
//!    so the two runs never hold a world each: before that, streaming went on in the
//!    frames before the window was shown, and on a 4 GB card a load held
//!    both runs' games for 13 s and lost both GPU devices [design].
//!    The new run, once its game data
//!    is read and before it opens its GPU device, writes a second file ([`gpu_file`]) and
//!    waits for this run's process to end ([`before_gpu`], at most [`OLD_GPU_WAIT_SECS`]):
//!    the two runs never have a GPU device each, and the old window goes a few seconds
//!    before the new one shows. That gap is never seen: just before writing the file, the
//!    new run puts a copy of the old window's picture over it, a plain window with no GPU
//!    surface, and takes it down once its own window shows its screen under it
//!    ([`cover`], [`lower_cover`]; [design: there should be no gap or visible
//!    switch between programs]). Steps 2 and 3 below are then what is left of the old
//!    order, kept for a new run that could not wait.
//! 3. This run sees the file, takes it away and ends: the frame's exit logs are written
//!    (`Last`), then the process ends at once ([`EndNow`]) instead of taking its world
//!    apart piece by piece, which held its memory for about 2 s more. Streamline (DLSS,
//!    DLSS Frame Generation) is shut down first, as at any other exit (`crate::dlss::end_now`,
//!    #2733: `main`'s shutdown after `App::run` never runs on this path).
//!
//! If the new run ends before it is shown (it stops at the start: a damaged archive, say),
//! the screen comes down and this game goes on; when the new run's log says why it
//! stopped, the player is told in a message box (not in unattended runs) and the log line
//! carries it. A new run that fails later, behind its own screen, is on its own: its crash
//! report is the player's. Closing this window while it waits ends the new run too. A new
//! run still hidden after [`SHOW_AFTER_SECS`] shows itself anyway. The new run writes a
//! marker beside the file as it starts ([`started_marker`]); a new run still running
//! without one after [`JOIN_WAIT_SECS`] is not taking part (a Linux report, #1903: it
//! loaded with its window shown and never wrote the file, and the old run waited until
//! its window was closed, two games playing), and neither is one that has not written the
//! file [`GIVE_UP_MARGIN_SECS`] past its own time limit: this run then ends, leaving the
//! new one to play. A run whose restore fails
//! after the save was read (`nvf_play::save::LoadRefused`) has no game to go on with: it
//! hands over like the return to the main menu, and gives the new run the reason
//! (`--load-refused`) for its message box.
//!
//! Adaptive quality's step in force goes on in the new run (`--adaptive-quality-step`,
//! quality_governor.rs, #8572), so the picture does not go back to the rows' full values
//! after each load and step down again a little later.
//!
//! A timed run (`--run-seconds`) keeps its limit across the hand-over: the new run is given
//! the seconds left ([`Budget`]), and a run whose time is up ends instead of handing over
//! (log: `load: the run's time (--run-seconds) is up: the run ends ...`) [design, #6186].
//!
//! The new run gets this run's arguments but none of its test aids (`NVF_PLAY_TEST_*`:
//! a console line that loads would load again in every new run), except test aid
//! `NVF_PLAY_TEST_HANDOFF_EXIT=1`: the new run ends once it has taken over and its world
//! is in (the save put back) or its main menu is open, so a smoke run does not leave it
//! running; `NVF_PLAY_TEST_HANDOFF_HOLD=<s>`: once the old run has ended, the new run's main
//! thread stops that long (a slow machine's load or one long frame); and the aids that
//! only measure (`nvf_play::MEASURING_AIDS`), so a session played by hand logs its hitches
//! after a load.
//!
//! Log: `load: the new run is about to open its GPU device after <s> s; ending this one`
//! (the old run), `handoff: the old run (process <pid>) ended <s> s after it was told;
//! this run's GPU device opens` (the new run; `is still going ... opens anyway` past the
//! time limit), `handoff: the world waits for the old run (process <pid>) to end`, `handoff: the
//! old run has ended after <s> s; the world loads` (or `... is still going <s> s after it
//! was told; the world loads anyway`),
//! `load: handing over to a new run with --load <path>` (`with --menu`), `load: the
//! new run's command line: <exe> <args>`, `handoff: started as the new run (ready file
//! <file>)` (the new run's), `load: the new run (process <pid>) is running but <why> after
//! <s> s; ending this one so one game runs`, `load:
//! <why>; opening the main menu` (the new run's, a save it could not load), `handoff: window shown after <s>
//! s` (`, before its screen was up` past the time limit), `handoff: the window is as the
//! old one was (<WxH> at <X,Y>, <mode>)` (or `is not ... : <how it is>`, #8040), `load: the new run is up after
//! <s> s; ending this one`, `load: the new run ended (<status>) before it was ready[:
//! <why>]; staying`.

use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowMode};
use bevy::winit::WINIT_WINDOWS;
#[cfg(not(target_os = "android"))]
use bevy::winit::{UpdateMode, WinitSettings};
use nvf_play::loading::{CoverRequest, Loading, Uncover};
use nvf_play::save::{LoadRequest, Restoring, SaveWrites};
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
#[cfg(any(not(target_os = "android"), test))]
use std::time::Duration;

/// Real seconds (and at least [`SETTLE_FRAMES`] frames) the new run stays hidden after
/// its loading screen (or the main menu) is up, so the first frame shown is the screen
/// [engineering choice, as `nvf_play::loading::SETTLE_SECS`].
pub const SETTLE_SECS: f64 = 0.25;
pub const SETTLE_FRAMES: u32 = 3;

/// Seconds the new run waits, after telling the old run, for it to take the file away
/// before putting the save back anyway (an old run that died) [engineering choice: the
/// old run looks a few times a second, `WAIT_TICK`].
pub const ACK_WAIT_SECS: f64 = 2.0;

/// A new run shows its window after this many seconds whatever is still loading
/// [engineering choice: as long as a loading screen waits, `nvf_play::loading`].
pub const SHOW_AFTER_SECS: f64 = 120.0;

/// Frames the old run's loading screen is up before the new run starts
/// [engineering choice: the screen is on screen before the long frame of starting it].
const COVER_FRAMES: u32 = 3;

/// Maximum frames `Leaving::Covered` waits for exclusive full screen to step down to
/// borderless before spawning the new run (#3393) [design: prevents spawning the child
/// while the old run still holds `CDS_FULLSCREEN`, without hanging if Windows refuses
/// the mode restore].
const LEAVE_FULLSCREEN_MAX_FRAMES: u32 = 30;

/// Whether `Leaving::Covered` has waited long enough to spawn the new run: at least
/// [`COVER_FRAMES`], and until exclusive full screen has been left (capped at
/// [`LEAVE_FULLSCREEN_MAX_FRAMES`]) (#3393) [design].
// Wait for the requested window mode, not an OS acknowledgement of presentation.
fn cover_wait_done(frames: u32, exclusive_fullscreen: bool) -> bool {
    frames >= COVER_FRAMES && (!exclusive_fullscreen || frames >= LEAVE_FULLSCREEN_MAX_FRAMES)
}

/// Seconds the old run waits for the new run's start marker ([`started_marker`]) before
/// taking it for a run that is not taking part in the handoff, and ending itself so one
/// game runs (#1903) [engineering choice: the marker is written before the data loads,
/// within the first second or two seen in logs; the rest is room for a slow disk].
pub const JOIN_WAIT_SECS: f64 = 30.0;

/// Seconds past [`SHOW_AFTER_SECS`] the old run still waits for a new run that has
/// started but not said it is up, before ending itself all the same (#1903)
/// [engineering choice].
#[cfg(any(not(target_os = "android"), test))]
pub const GIVE_UP_MARGIN_SECS: f64 = 15.0;

/// The one test aid the new run keeps (module notes).
const EXIT_AID: &str = "NVF_PLAY_TEST_HANDOFF_EXIT";
/// Test aid `NVF_PLAY_TEST_HANDOFF_HOLD=<seconds>`, kept for the new run like
/// [`EXIT_AID`]: once the old run has ended, the new run's main thread stops this long
/// (once), as a slow machine's load or one long frame would (#2407: loads of 20-37 s), so
/// a check can see what waits on it (split screen's player 2, #7090). A run that is not a
/// load's new run ignores it.
const HOLD_AID: &str = "NVF_PLAY_TEST_HANDOFF_HOLD";

/// How often the old run updates while it waits [engineering choice: often enough to see
/// the new run's file soon, rarely enough to leave the computer to the new run].
#[cfg(not(target_os = "android"))]
const WAIT_TICK: Duration = Duration::from_millis(50);

/// Where the old window is, for the new run's arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// The window's outer top-left corner on the desktop.
    pub at: Option<IVec2>,
    /// Its drawing area in pixels.
    pub size: UVec2,
    pub maximized: bool,
    /// The old window's mode and the area it covers on the desktop, for the new run's
    /// cover and for its window's place before the cover goes (#8040).
    pub old: Option<OldWindow>,
}

impl Placement {
    /// The arguments that open the new run's window the same way.
    pub fn args(&self) -> Vec<String> {
        let mut out = vec!["--size".to_string(), format!("{}x{}", self.size.x, self.size.y)];
        if let Some(p) = self.at {
            // One word: a value starting with '-' is not taken for an option.
            out.push(format!("--window-at={},{}", p.x, p.y));
        }
        if self.maximized {
            out.push("--window-maximized".into());
        }
        if let Some(old) = self.old {
            out.push(format!("--handoff-window={}", old.text()));
        }
        out
    }

    /// The old window's placement from what it is now: `mode` (Bevy's), its outer rectangle
    /// and drawing area as winit reads them, and its display ([`old_window`]). In full
    /// screen the new run's hidden window opens on the display at the display's size, so it
    /// is on that display when it goes full screen there (the window stepped down from
    /// exclusive full screen, or one that did not, as well).
    pub fn of(mode: WindowMode, outer: Option<(IVec2, UVec2)>, inner: UVec2, maximized: bool, display: Option<Display>) -> Placement {
        let old = old_window(mode, outer, inner, display);
        match old {
            Some(o) if o.mode != ShownAs::Windowed => Placement { at: Some(o.at), size: o.size, maximized: false, old },
            _ => Placement { at: outer.map(|(at, _)| at), size: inner, maximized, old },
        }
    }
}

/// How the old window was shown when the new run started (`--handoff-window`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownAs {
    /// A window with a frame.
    Windowed,
    /// Borderless full screen on a display.
    Borderless,
    /// Exclusive full screen at a video mode of a display (it had not stepped down to
    /// borderless, #3393).
    Exclusive,
}

impl ShownAs {
    fn word(self) -> &'static str {
        match self {
            ShownAs::Windowed => "windowed",
            ShownAs::Borderless => "borderless",
            ShownAs::Exclusive => "exclusive",
        }
    }

    fn from_word(w: &str) -> Option<ShownAs> {
        [ShownAs::Windowed, ShownAs::Borderless, ShownAs::Exclusive].into_iter().find(|s| s.word() == w)
    }

    /// For the log.
    fn describe(self) -> &'static str {
        match self {
            ShownAs::Windowed => "windowed",
            ShownAs::Borderless => "borderless full screen",
            ShownAs::Exclusive => "exclusive full screen",
        }
    }

    /// The shown mode of a Bevy window mode.
    pub fn of(mode: WindowMode) -> ShownAs {
        match mode {
            WindowMode::Windowed => ShownAs::Windowed,
            WindowMode::BorderlessFullscreen(_) => ShownAs::Borderless,
            WindowMode::Fullscreen(..) => ShownAs::Exclusive,
        }
    }
}

/// A display as winit reads it: its top-left corner on the desktop and its size, both in
/// physical pixels, and its scale factor (Windows' "Scale" setting, 1.5 at 150 %)
/// [documented: winit 0.30 `MonitorHandle::position`, `size`, `scale_factor`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    pub at: IVec2,
    pub size: UVec2,
    pub scale: f64,
}

/// The old window as the new run covers it (`--handoff-window`, #8040): its mode and the
/// area it covers on the desktop in physical pixels, whatever the display's scale. A
/// window's outer rectangle (frame included); in full screen its display's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OldWindow {
    pub mode: ShownAs,
    pub at: IVec2,
    pub size: UVec2,
}

impl OldWindow {
    /// `--handoff-window`'s value: `<mode>,<x>,<y>,<w>x<h>`.
    pub fn text(&self) -> String {
        format!("{},{},{},{}x{}", self.mode.word(), self.at.x, self.at.y, self.size.x, self.size.y)
    }

    /// From `--handoff-window`'s value ([`OldWindow::text`]); none for an empty area.
    pub fn parse(s: &str) -> Option<OldWindow> {
        let mut parts = s.splitn(4, ',');
        let mode = ShownAs::from_word(parts.next()?.trim())?;
        let at = IVec2::new(parts.next()?.trim().parse().ok()?, parts.next()?.trim().parse().ok()?);
        let (w, h) = parts.next()?.trim().split_once(['x', 'X'])?;
        let size = UVec2::new(w.trim().parse().ok()?, h.trim().parse().ok()?);
        (size.x > 0 && size.y > 0).then_some(OldWindow { mode, at, size })
    }

    /// For the log: "1920x1080 at 0,0, borderless full screen".
    pub fn describe(&self) -> String {
        format!("{}x{} at {},{}, {}", self.size.x, self.size.y, self.at.x, self.at.y, self.mode.describe())
    }
}

/// The area the old window covers ([`OldWindow`]), from what the old run knows of it:
/// its Bevy mode, its outer rectangle (`None` where the system does not say, as on
/// Wayland), its drawing area, and its display. All in physical pixels, never divided by
/// the display's scale: a borderless window on a 1920x1080 display at 150 % covers
/// 1920x1080, not 1280x720 (#8040). In full screen the display's rectangle; without a
/// display, the window's own (its drawing area where no outer rectangle is known, as
/// borderless has no frame). A window without a known place: none.
pub fn old_window(mode: WindowMode, outer: Option<(IVec2, UVec2)>, inner: UVec2, display: Option<Display>) -> Option<OldWindow> {
    let shown = ShownAs::of(mode);
    let (at, size) = match (shown, display, outer) {
        (ShownAs::Borderless | ShownAs::Exclusive, Some(d), _) => (d.at, d.size),
        (ShownAs::Borderless | ShownAs::Exclusive, None, Some((at, _))) => (at, inner),
        (ShownAs::Windowed, _, Some((at, size))) => (at, size),
        (_, _, None) => return None,
    };
    (size.x > 0 && size.y > 0).then_some(OldWindow { mode: shown, at, size })
}

/// Pixels a new window's place may be off the old one's and still count as the same
/// [engineering choice: a rounding of the frame's size at a scaled display].
const PLACE_SLACK: i32 = 2;

/// Whether the new run's window is shown as the old one was ([`OldWindow`]), so the cover
/// leaves the same picture in the same place (#8040): in full screen (borderless; exclusive
/// waits for the handoff to end, #3393) on the old window's display; in a window at its
/// place and size (a maximized one is maximized when shown, so only its mode counts).
/// `outer`: the new window's outer rectangle, `display_at`: its display's top-left; a
/// place the system does not say counts as the same (nothing to wait for).
pub fn placed_like(old: &OldWindow, maximize: bool, mode: WindowMode, outer: Option<(IVec2, UVec2)>, display_at: Option<IVec2>) -> bool {
    let near = |a: IVec2, b: IVec2| (a - b).abs().max_element() <= PLACE_SLACK;
    match (old.mode, ShownAs::of(mode)) {
        (ShownAs::Windowed, ShownAs::Windowed) => {
            maximize || outer.is_none_or(|(at, size)| near(at, old.at) && near(size.as_ivec2(), old.size.as_ivec2()))
        }
        (ShownAs::Borderless | ShownAs::Exclusive, ShownAs::Borderless | ShownAs::Exclusive) => display_at.is_none_or(|d| d == old.at),
        _ => false,
    }
}

/// Real seconds the new run's window waits, once its screen is up, to be placed as the old
/// one was ([`placed_like`]) before it is shown anyway [engineering choice: the settings'
/// mode and display are applied within a frame or two of the start].
pub const PLACE_WAIT_SECS: f64 = 2.0;

/// Whether a hidden new run's window, its screen up, is shown now: `Some(true)` it is placed
/// as the old one was, `Some(false)` not after [`PLACE_WAIT_SECS`] (shown anyway), `None`
/// it waits; `since` is when it started waiting.
fn place_wait(placed: bool, since: &mut Option<Instant>, now: Instant) -> Option<bool> {
    if placed {
        return Some(true);
    }
    let t = *since.get_or_insert(now);
    (now.duration_since(t).as_secs_f64() >= PLACE_WAIT_SECS).then_some(false)
}

/// `--window-at X,Y`.
pub fn parse_at(s: &str) -> Option<IVec2> {
    let (x, y) = s.split_once(',')?;
    Some(IVec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// The new run, while this one waits for it. Dropped while still waiting (this run ending
/// some other way, as by its window being closed), it ends the new run too.
#[cfg(not(target_os = "android"))]
struct Successor {
    child: Child,
    file: PathBuf,
    started: Instant,
    /// The update mode before the wait.
    settings: WinitSettings,
    /// The new run is up: it goes on alone.
    handed_over: bool,
}

#[cfg(not(target_os = "android"))]
impl Drop for Successor {
    fn drop(&mut self) {
        // After handover only end_now can release the markers safely. An abnormal
        // exit before then leaves them behind until the successor times out.
        if !self.handed_over {
            if matches!(self.child.try_wait(), Ok(None)) {
                let _ = self.child.kill();
            }
            let _ = std::fs::remove_file(&self.file);
            let _ = std::fs::remove_file(gpu_file(&self.file));
            let _ = std::fs::remove_file(started_marker(&self.file));
        }
    }
}

/// The file beside the ready file the new run writes as soon as it starts with
/// `--handoff` (before its data loads), so the old run knows it is taking part (#1903).
pub fn started_marker(ready: &Path) -> PathBuf {
    let mut name = ready.as_os_str().to_owned();
    name.push(".started");
    PathBuf::from(name)
}

/// The new run's first step: say it started as the handoff's new run ([`started_marker`]).
/// Called before the log is up; the failure is reported again once it is.
pub fn mark_started(ready: &Path) -> std::io::Result<()> {
    std::fs::write(started_marker(ready), b"")
}

/// Whether the old run, still waiting for a new run that is running, stops waiting and
/// ends (#1903): `Some(why)` when the new run never said it started as a handoff run, or
/// has not said it is up well past the time it shows itself anyway.
#[cfg(any(not(target_os = "android"), test))]
fn give_up(waited_secs: f64, joined: bool) -> Option<&'static str> {
    if !joined && waited_secs >= JOIN_WAIT_SECS {
        Some("it did not start as a handoff run (no start marker)")
    } else if waited_secs >= SHOW_AFTER_SECS + GIVE_UP_MARGIN_SECS {
        Some("it never said it was up")
    } else {
        None
    }
}

/// What the old run is doing about a load or a return to the main menu.
#[derive(Default)]
enum Leaving {
    #[default]
    No,
    /// Asked; saves in flight are still being written. `None`: the main menu.
    Asked(Option<LoadRequest>),
    /// The screen is up since this many frames.
    Covered(Option<LoadRequest>, u32),
    #[cfg(not(target_os = "android"))]
    Waiting(Successor),
    /// The new run is up: this one ends after this frame's `Last` ([`EndNow`]), removing
    /// the ready file right before exiting so the new run does not take exclusive full
    /// screen or restore its save while shutdown (telemetry, DLSS) is still running (#3393).
    HandedOver(Option<PathBuf>),
}

/// What this run is doing, and why the load it was started for was refused
/// (`nvf_play::save::LoadRefused`), for the new run.
#[derive(Resource, Default)]
pub struct Handoff(Leaving, Option<String>);

impl Handoff {
    /// The screen is covered for a load or the main menu, and a new run takes over, or is
    /// about to start: what this run holds for others (the co-op host's port, `crate::coop`)
    /// and exclusive full screen (`crate::window_mode`, #3393) go now. False again when the
    /// new run failed and this one stays.
    pub fn leaving(&self) -> bool {
        match &self.0 {
            Leaving::Covered(..) | Leaving::HandedOver(..) => true,
            #[cfg(not(target_os = "android"))]
            Leaving::Waiting(_) => true,
            _ => false,
        }
    }

    /// The new run's process while this run waits for it to take over (split screen names
    /// it to player 2's game, `crate::split`).
    pub fn new_run(&self) -> Option<u32> {
        match &self.0 {
            #[cfg(not(target_os = "android"))]
            Leaving::Waiting(s) => Some(s.child.id()),
            _ => None,
        }
    }

    /// Whether what it is leaving for is a load (not the main menu).
    pub fn loading(&self) -> bool {
        matches!(&self.0, Leaving::Covered(Some(_), _) | Leaving::Asked(Some(_)))
    }
}

/// Seconds of a timed run's limit (`--run-seconds`) that have counted so far, kept by the
/// limit's own system (main.rs), so a hand-over to a new run can give it what is left.
#[derive(Resource, Default)]
pub struct RunTime(pub f32);

/// A timed run's limit is for the whole run, however many processes it takes: a new run
/// started by a load or the return to the main menu (a guest whose host's lobby ended,
/// say) is given the seconds that are left, and no new run starts when none are [design:
/// the unattended runs that give `--run-seconds` end on time; before this a new run had
/// the whole limit again, and a second game ran after the first one's end].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Budget {
    /// No limit given: a game played by hand.
    Untimed,
    /// This many seconds are left for the new run.
    Left(f32),
    /// The time is up (or too little is left for a new run to show anything): end.
    Over,
}

/// Seconds a new run for the main menu needs to be worth starting [design: its loading
/// screen alone takes longer; a limit that ends sooner would stop before it showed].
pub const MENU_RUN_MIN_SECS: f32 = 10.0;

/// The `--run-seconds` value in a command line, if there is one.
fn run_seconds_of(args: &[String]) -> Option<f32> {
    let mut found = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--run-seconds" {
            found = it.next().and_then(|v| v.parse().ok());
        } else if let Some(v) = a.strip_prefix("--run-seconds=") {
            found = v.parse().ok();
        }
    }
    found
}

/// What is left of a timed run's limit after `elapsed` seconds counted. `menu`: the new
/// run is only the main menu, which is not started for a few seconds ([`MENU_RUN_MIN_SECS`]).
pub fn run_budget(args: &[String], elapsed: f32, menu: bool) -> Budget {
    let Some(limit) = run_seconds_of(args) else { return Budget::Untimed };
    let left = limit - elapsed;
    if left <= 0.0 || (menu && left < MENU_RUN_MIN_SECS) { Budget::Over } else { Budget::Left(left) }
}

/// The new run's command line with its `--run-seconds` set to what is left.
pub fn with_run_seconds(args: &mut [String], left: f32) {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--run-seconds" && i + 1 < args.len() {
            args[i + 1] = format!("{left:.1}");
            i += 1;
        } else if args[i].starts_with("--run-seconds=") {
            args[i] = format!("--run-seconds={left:.1}");
        }
        i += 1;
    }
}

/// The new run's arguments: this run's without those the save or the window decide
/// (`keep`), and what to open.
pub fn new_run_args(keep: &[String], what: Option<&LoadRequest>, placement: Option<Placement>, file: &Path) -> Vec<String> {
    let mut args = keep.to_vec();
    match what {
        Some(r) => args.extend(["--load".to_string(), r.path.display().to_string()]),
        None => args.push("--menu".into()),
    }
    args.extend(placement.map(|p| p.args()).unwrap_or_default());
    args.push("--handoff".into());
    args.push(file.display().to_string());
    args
}

/// A successor keeps its profile and measuring aids, but does not repeat the
/// script clock or driving aids from the run that requested the handoff.
#[cfg(any(not(target_os = "android"), test))]
fn remove_driving_aids(command: &mut std::process::Command, keys: impl IntoIterator<Item = std::ffi::OsString>) {
    for key in keys {
        if key.to_str().is_some_and(|key| key == "NVF_PLAY_AIDS_FROM_SCRIPTS" || (nvf_play::drives_run(key) && key != EXIT_AID && key != HOLD_AID)) {
            command.env_remove(&key);
        }
    }
}

/// The new run's stderr (#8657). A run the launcher started writes its stderr into the
/// launcher's pipe ([`fnv_install::LAUNCHER_STDERR_ENV`]), which the launcher reads only
/// until this run's process ends; a new run that inherited it would write into a pipe nobody
/// reads [observed: crash signature `panic-ee1695f37bd50b42`, 0.10.0: `failed printing to
/// stderr: The pipe is being closed`]. It gets no stderr instead (its lines are all in its
/// run log, crash.rs) and no mark, so its own handoff passes the same on. Any other stderr
/// (a terminal, the smoke runner's log file) is inherited as before.
#[cfg(not(target_os = "android"))]
fn not_the_launchers_pipe(command: &mut std::process::Command, launcher_pipe: bool) {
    if launcher_pipe {
        command.env_remove(fnv_install::LAUNCHER_STDERR_ENV).stderr(std::process::Stdio::null());
    }
}

/// Where the save starts, for the loading screen's picture.
fn destination_of(r: &LoadRequest, here: nvf_play::Location) -> Option<fnv_world::loadscreen::Destination> {
    let f = fnv_save::read_header(&r.path).ok()?;
    let pl = &f.header.place;
    Some(fnv_world::loadscreen::Destination {
        interior: pl.interior,
        exterior: pl.interior.is_none().then(|| (pl.world.unwrap_or(here.world), fnv_world::cell_of(pl.feet[0], pl.feet[1]))),
    })
}

fn placement(window: &Window, entity: Entity) -> Placement {
    let size = UVec2::new(window.resolution.physical_width(), window.resolution.physical_height());
    WINIT_WINDOWS.with_borrow(|windows| match windows.get_window(entity) {
        Some(w) => {
            let (outer, screen) = winit_place(w);
            let p = Placement::of(window.mode, outer, size, w.is_maximized(), screen);
            if let Some(old) = p.old {
                info!("load: the old window: {}{}", old.describe(), screen.map_or(String::new(), |d| format!(", its display's scale {:.0} %", d.scale * 100.0)));
            }
            p
        }
        None => Placement { at: None, size, maximized: false, old: None },
    })
}

/// A winit window's outer rectangle and display, in physical pixels (each `None` where the
/// system does not say).
fn winit_place(w: &winit::window::Window) -> (Option<(IVec2, UVec2)>, Option<Display>) {
    let outer = w.outer_position().ok().map(|p| {
        let s = w.outer_size();
        (IVec2::new(p.x, p.y), UVec2::new(s.width, s.height))
    });
    let display = w.current_monitor().map(|m| {
        let (p, s) = (m.position(), m.size());
        Display { at: IVec2::new(p.x, p.y), size: UVec2::new(s.width, s.height), scale: m.scale_factor() }
    });
    (outer, display)
}

/// A message box saying why a load did not happen, on its own thread so the game goes on
/// drawing behind it; none in unattended runs, which would wait on it.
fn tell_player(why: &str) {
    // Unattended: a test aid drives this run (as nvf_play's test_aid::Unattended).
    if std::env::vars_os().any(|(k, _)| k.to_str().is_some_and(nvf_play::drives_run)) {
        info!("load: message box not shown (unattended run): the save could not be loaded: {why}");
        return;
    }
    info!("load: message box: the save could not be loaded: {why}");
    // rfd is a Windows-only dependency; elsewhere the log line carries the reason.
    #[cfg(windows)]
    {
        let text = format!("The save could not be loaded.

{why}");
        std::thread::spawn(move || {
            rfd::MessageDialog::new().set_title("NVForever").set_level(rfd::MessageLevel::Warning).set_description(text).show();
        });
    }
    #[cfg(not(windows))]
    let _ = why;
}

/// A file name no other handoff uses.
fn ready_file() -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("nvforever-handoff-{}-{nanos}.ready", std::process::id()))
}

/// The old run's side (module notes, steps 1 and 3): loads asked for while playing
/// (`LoadRequest`) and the pause menu's return to the main menu (`MainMenuRequest`).
/// A save not yet on disk (its thumbnail, its writer thread) is waited for.
#[allow(clippy::too_many_arguments)]
pub fn leave(
    (mut asked, mut to_menu, mut refused): (MessageReader<LoadRequest>, MessageReader<nvf_play::pause::MainMenuRequest>, MessageReader<nvf_play::save::LoadRefused>),
    (writes, hold, run_time): (Res<SaveWrites>, Option<Res<crate::coop::HoldLeave>>, Option<Res<RunTime>>),
    governor: Option<Res<crate::quality_governor::Governor>>,
    mut handoff: ResMut<Handoff>,
    (mut cover, mut uncover): (MessageWriter<CoverRequest>, MessageWriter<Uncover>),
    #[cfg(not(target_os = "android"))]
    mut exit: MessageWriter<AppExit>,
    location: Res<nvf_play::Location>,
    window: Query<(Entity, &Window), With<PrimaryWindow>>,
    #[cfg(not(target_os = "android"))]
    mut winit: ResMut<WinitSettings>,
    _main_thread: NonSendMarker,
) {
    let handoff = &mut *handoff;
    let why = refused.read().last().map(|r| r.0.clone());
    let request = asked.read().last().cloned().map(Some).or(to_menu.read().last().map(|_| None)).or(why.is_some().then_some(None));
    handoff.1 = why.or(handoff.1.take());
    let h = &mut handoff.0;
    if let Some(r) = request {
        match h {
            Leaving::No => *h = Leaving::Asked(r),
            _ => info!("load: already going; {} ignored", r.map_or("the main menu".to_string(), |r| r.path.display().to_string())),
        }
    }
    match std::mem::take(h) {
        Leaving::No => {}
        Leaving::HandedOver(file) => *h = Leaving::HandedOver(file),
        Leaving::Asked(r) if writes.busy() => *h = Leaving::Asked(r),
        // A co-op guest going to the main menu saves its own game first (`crate::coop`;
        // only a guest in a host's world holds).
        Leaving::Asked(None) if hold.as_deref().is_some_and(|h| h.holds()) => *h = Leaving::Asked(None),
        Leaving::Asked(r) => {
            cover.write(CoverRequest { to: r.as_ref().and_then(|r| destination_of(r, *location)) });
            *h = Leaving::Covered(r, 0);
        }
        Leaving::Covered(r, n) if !cover_wait_done(n, window.single().is_ok_and(|(_, w)| matches!(w.mode, WindowMode::Fullscreen(..)))) => {
            *h = Leaving::Covered(r, n + 1);
        }
        // A co-op follower (`--pilot-follow`, a test run) has nothing to play once its
        // lobby ends: the run ends instead of starting a new one at the main menu, which
        // stood there until its time ran out (the co-op pilot sweep, 2026-12-01 [observed]).
        #[cfg(not(target_os = "android"))]
        Leaving::Covered(None, _) if crate::command_line().iter().any(|a| a == "--pilot-follow") => {
            info!("load: a co-op follower going to the main menu: the run ends");
            *h = Leaving::HandedOver(None);
            exit.write(AppExit::Success);
        }
        // A timed run (`--run-seconds`) whose time is up ends instead of starting a new run
        // with the whole limit again (`Budget`): a guest whose host's run ended first
        // started a second game that ran on for the full time.
        #[cfg(not(target_os = "android"))]
        Leaving::Covered(r, _) if run_budget(&crate::command_line(), run_time.as_deref().map_or(0.0, |t| t.0), r.is_none()) == Budget::Over => {
            info!("load: the run's time (--run-seconds) is up: the run ends instead of handing over to a new run");
            *h = Leaving::HandedOver(None);
            exit.write(AppExit::Success);
        }
        Leaving::Covered(r, _) => {
            if window.single().is_ok_and(|(_, w)| matches!(w.mode, WindowMode::Fullscreen(..))) {
                warn!("load: exclusive full screen did not step down before handoff; starting the new run anyway");
            }
            let file = ready_file();
            let _ = std::fs::remove_file(&file);
            let _ = std::fs::remove_file(started_marker(&file));
            let keep = crate::restart_args(&crate::command_line());
            #[cfg(target_os = "android")]
            {
                // Android has no executable to spawn. The private launcher kills only
                // this app's :game process before starting a fresh NativeActivity.
                // The successor is shown normally, without the desktop overlap protocol.
                let mut args = new_run_args(&keep, r.as_ref(), None, &file);
                args.truncate(args.len() - 2);
                args.extend(handoff.1.iter().map(|why| format!("--load-refused={why}")));
                args.extend(crate::quality_governor::carry_args(governor.as_deref()));
                match crate::android::restart(&args) {
                    Ok(()) => { *h = Leaving::HandedOver(None); }
                    Err(error) => { warn!("load: {error}; staying"); uncover.write(Uncover); }
                }
            }
            #[cfg(not(target_os = "android"))]
            let started = {
                let mut args = new_run_args(&keep, r.as_ref(), window.single().ok().map(|(e, w)| placement(w, e)), &file);
                if let Budget::Left(left) = run_budget(&crate::command_line(), run_time.as_deref().map_or(0.0, |t| t.0), r.is_none()) {
                    with_run_seconds(&mut args, left);
                }
                args.extend(handoff.1.iter().map(|why| format!("--load-refused={why}")));
                // Adaptive quality's step goes on in the new run (quality_governor.rs, #8572).
                args.extend(crate::quality_governor::carry_args(governor.as_deref()));
                std::env::current_exe()
                    .map_err(|e| format!("cannot find this program to start it again: {e}"))
                    .and_then(|exe| {
                        let mut cmd = std::process::Command::new(&exe);
                        cmd.args(&args);
                        // The whole line, so a report shows what the new run was given (#1903).
                        info!("load: the new run's command line: {} {}", exe.display(), args.join(" "));
                        remove_driving_aids(&mut cmd, std::env::vars_os().map(|(key, _)| key));
                        not_the_launchers_pipe(&mut cmd, std::env::var_os(fnv_install::LAUNCHER_STDERR_ENV).is_some());
                        cmd.spawn().map_err(|e| format!("could not start {}: {e}", exe.display()))
                    })
            };
            #[cfg(not(target_os = "android"))]
            match started {
                Ok(child) => {
                    info!("load: handing over to a new run with {}", r.as_ref().map_or("--menu".to_string(), |r| format!("--load {}", r.path.display())));
                    let settings = winit.clone();
                    *winit = WinitSettings { focused_mode: UpdateMode::reactive_low_power(WAIT_TICK), unfocused_mode: UpdateMode::reactive_low_power(WAIT_TICK) };
                    *h = Leaving::Waiting(Successor { child, file, started: Instant::now(), settings, handed_over: false });
                }
                Err(e) => {
                    warn!("load: {e}; staying");
                    uncover.write(Uncover);
                }
            }
        }
        #[cfg(not(target_os = "android"))]
        Leaving::Waiting(mut s) => {
            // The new run's process must still be alive: the old run is the player's game
            // until then, and if the new one has died the old one stays (below). Whether the
            // device then opens cannot be waited for: the old run holding its own meanwhile
            // is what ran a 4 GB card out of GPU memory.
            if gpu_file(&s.file).exists() && matches!(s.child.try_wait(), Ok(None)) {
                info!("load: the new run is about to open its GPU device after {:.2} s; ending this one", s.started.elapsed().as_secs_f64());
                let file = s.file.clone();
                s.handed_over = true;
                exit.write(AppExit::Success);
                *h = Leaving::HandedOver(Some(file));
                return;
            }
            if s.file.exists() {
                info!("load: the new run is up after {:.2} s; ending this one", s.started.elapsed().as_secs_f64());
                let file = s.file.clone();
                s.handed_over = true;
                exit.write(AppExit::Success);
                *h = Leaving::HandedOver(Some(file));
                return;
            }
            let ended = match s.child.try_wait() {
                Ok(None) => {
                    let waited = s.started.elapsed().as_secs_f64();
                    if let Some(why) = give_up(waited, started_marker(&s.file).exists()) {
                        // The new run plays on with its own window: one game is left (#1903).
                        warn!("load: the new run (process {}) is running but {why} after {waited:.0} s; ending this one so one game runs", s.child.id());
                        let file = s.file.clone();
                        s.handed_over = true;
                        exit.write(AppExit::Success);
                        *h = Leaving::HandedOver(Some(file));
                        return;
                    }
                    *h = Leaving::Waiting(s);
                    return;
                }
                Ok(Some(status)) => match crate::crash::stopped_at_start(s.child.id()) {
                    Some(why) => {
                        tell_player(&why);
                        format!("the new run ended ({status}) before it was ready: {why}")
                    }
                    None => format!("the new run ended ({status}) before it was ready"),
                },
                Err(e) => format!("cannot tell whether the new run is still going ({e})"),
            };
            warn!("load: {ended}; staying");
            *winit = s.settings.clone();
            uncover.write(Uncover);
        }
    }
}

/// The schedule after `Last` in which a run that handed over ends ([`end_now`]).
#[derive(bevy::ecs::schedule::ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct EndNow;

/// Run [`end_now`] after every `Last` system of each frame.
pub fn add_end_now(app: &mut App) {
    app.init_schedule(EndNow);
    app.world_mut().resource_mut::<bevy::app::MainScheduleOrder>().insert_after(Last, EndNow);
    app.add_systems(EndNow, end_now);
}

/// The old run, once the new one is up: its exit logs are written, its saves on disk
/// (waited for before the screen came up), a frame capture finished (`--frame-telemetry`:
/// its writer otherwise finishes in the teardown this skips), Streamline shut down
/// (`crate::dlss::end_now`: `main`'s shutdown after `App::run` is skipped too; a player's
/// runs that left DLSS Frame Generation to the DLLs' detach crashed on this exit [observed],
/// the detach being the cause is [hypothesis], #2733), the device-polling thread stopped
/// (`crate::gpu_poll::stop`: `main` stops it after `App::run`, which this exit never reaches;
/// on NVIDIA's Linux driver a poll still running while `exit` tears the driver down faults
/// at `0xa0` in `libnvidia-glcore` and leaves this run's window and audio up, #1825, #3065);
/// the process ends here, the system freeing its memory at once.
fn end_now(world: &mut World) {
    let handed_over = match &mut world.resource_mut::<Handoff>().0 {
        Leaving::HandedOver(file) => Some(file.take()),
        _ => None,
    };
    if let Some(file) = handed_over {
        crate::frame_telemetry::finish_for_exit(world);
        // A pipeline-cache save still running makes driver calls: waited for, with a
        // limit, as in `main` (#8480).
        crate::pipeline_disk_cache::wait_for_save();
        // Before Streamline's shutdown, as in `main`: no Vulkan call alongside it.
        crate::gpu_poll::stop();
        crate::dlss::end_now(world, "the run hands over to a new one");
        // Remove the ready file right before exiting so the new run does not take
        // exclusive full screen or restore its save while this run is still shutting down
        // (#3393).
        if let Some(file) = file {
            let _ = std::fs::remove_file(gpu_file(&file));
            let _ = std::fs::remove_file(&file);
            let _ = std::fs::remove_file(started_marker(&file));
        }
        // The log lines still queued (log_queue.rs): the writer threads end with the process.
        crate::crash::flush_logs();
        // Not `std::process::exit`: that runs the driver's teardown, which faults on NVIDIA
        // and leaves this run's window up with its audio stream (#3065, #1825).
        #[cfg(not(target_os = "android"))]
        crate::crash::exit_now(AppExit::Success);
        // Android's private restart activity owns termination and relaunch ordering.
        #[cfg(target_os = "android")]
        std::process::exit(0);
    }
}

/// A save given with `--load` that could not be loaded: the run opened the main menu
/// instead and tells the player why once its window is up ([`tell_load_failed`]).
#[derive(Resource)]
pub struct LoadFailed(pub String);

/// The message box for [`LoadFailed`], once the window is shown (a handoff's new run
/// shows it over the old run's window first).
pub fn tell_load_failed(mut commands: Commands, failed: Option<Res<LoadFailed>>, hidden: Option<Res<Hidden>>, windows: Query<&Window, With<PrimaryWindow>>) {
    let Some(failed) = failed else { return };
    if hidden.as_ref().is_some_and(|h| !h.told) || !windows.single().is_ok_and(|w| w.visible) {
        return;
    }
    tell_player(&failed.0);
    #[cfg(target_os = "android")]
    if crate::android::activity_string("loadRefused", Some(&failed.0)).is_err() {
        warn!("load: the Android load refusal view could not be opened");
    }
    commands.remove_resource::<LoadFailed>();
}

/// The new run while its window is hidden (`--handoff <file>`; module notes, step 2).
#[derive(Resource)]
pub struct Hidden {
    file: PathBuf,
    maximize: bool,
    started: Instant,
    /// Since when (and for how many frames) the screen has been up.
    ready: Option<(Instant, u32)>,
    /// Frames since the window was shown: the focus follows a frame later (a hidden window
    /// takes none), then the file.
    shown: Option<u32>,
    /// Test aid `NVF_PLAY_TEST_HANDOFF_EXIT`.
    exit_after: bool,
    /// The file is written (and when): with the test aid, the run waits for its world,
    /// then ends.
    told: bool,
    told_at: Option<Instant>,
    /// The save may be put back: the old run has ended ([`ACK_WAIT_SECS`]).
    released: bool,
    /// The old window's mode and place (`--handoff-window`): the window is shown once it
    /// is placed the same way ([`placed_like`]), and since when it waits for that.
    old: Option<OldWindow>,
    place_since: Option<Instant>,
}

impl Hidden {
    pub fn new(file: PathBuf, maximize: bool) -> Self {
        let exit_after = std::env::var(EXIT_AID).is_ok_and(|v| v == "1");
        Hidden { file, maximize, started: Instant::now(), ready: None, shown: None, exit_after, told: false, told_at: None, released: false, old: None, place_since: None }
    }

    /// The old window's mode and place (`--handoff-window`), for this one to take before
    /// it shows (#8040).
    pub fn with_old(mut self, old: Option<OldWindow>) -> Self {
        self.old = old;
        self
    }

    /// Whether the old run has finished handing over (or the ack wait expired), so the
    /// new run owns the display alone (#3393).
    pub fn is_released(&self) -> bool {
        self.released
    }
}

/// The new run waits this long for the old one to end after telling it, then loads its
/// world anyway (a warning) [engineering choice: the old run ends within a frame or two
/// of seeing the file; this only covers one that hangs].
pub const OLD_RUN_WAIT_SECS: f64 = 10.0;

/// False while a new run's world waits for the old run to end ([`OldRun`]).
static OLD_RUN_GONE: AtomicBool = AtomicBool::new(true);

/// Whether the world may load: no old run is still holding its memory (module notes,
/// step 2). `world::stream` and `readahead::read_ahead` do nothing until then.
pub fn old_run_gone() -> bool {
    OLD_RUN_GONE.load(Ordering::Relaxed)
}

/// The old run's process handle `before_gpu` still holds when the old run did not end in
/// its wait, for [`OldRun::open`] to take: the process number and the handle.
static OLD_HANDLE: std::sync::Mutex<Option<(u32, usize)>> = std::sync::Mutex::new(None);

/// Set once [`before_gpu`] saw the old run's process end (Windows only: elsewhere nothing
/// can be waited on), so that nothing is left waiting for the ready file.
static OLD_RUN_ENDED: AtomicBool = AtomicBool::new(false);

/// Whether the old run was seen to end before this run's GPU device opened.
fn old_run_ended() -> bool {
    OLD_RUN_ENDED.load(Ordering::Relaxed)
}

/// The old run's process id, from the file name it gave ([`ready_file`]).
pub fn old_pid(file: &Path) -> Option<u32> {
    let name = file.file_name()?.to_str()?;
    let rest = name.strip_prefix("nvforever-handoff-")?;
    rest.split_once('-')?.0.parse().ok()
}

/// The new run's hold on the old one (`--handoff`): the old process, opened at the start
/// so a later process with the same id is never taken for it. Until it has ended, this
/// run's world does not load ([`old_run_gone`]), so the two runs never hold a world each
/// [design: a load on a 4 GB card ran both out of GPU
/// memory, the new run streaming its world in for 13 s while the old run's game was
/// still there].
#[derive(Resource)]
pub struct OldRun {
    /// The process handle (`HANDLE`, as an integer to be `Send`).
    handle: usize,
    pid: u32,
    opened: Instant,
    /// When this run wrote the file (or its window was shown without one).
    told: Option<Instant>,
}

impl OldRun {
    /// Open the old run named by `file`; `None` when it cannot be (it has ended already,
    /// or not on Windows): the world loads at once.
    pub fn open(file: &Path) -> Option<OldRun> {
        let pid = old_pid(file)?;
        // Seen to have ended by `before_gpu`: nothing to wait for (and the number may be
        // another process's by now).
        if old_run_ended() {
            return None;
        }
        // The handle `before_gpu` opened, for this same process: one handle, so a process
        // number reused since is never waited on.
        let kept = OLD_HANDLE.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|(p, _)| *p == pid);
        let handle = match kept {
            Some((_, h)) => h,
            None => open_process(pid).ok()?,
        };
        OLD_RUN_GONE.store(false, Ordering::Relaxed);
        info!("handoff: the world waits for the old run (process {pid}) to end");
        Some(OldRun { handle, pid, opened: Instant::now(), told: None })
    }
}

impl Drop for OldRun {
    fn drop(&mut self) {
        close_process(self.handle);
        OLD_RUN_GONE.store(true, Ordering::Relaxed);
    }
}

/// Open process `pid` to wait on it: its handle, or `Err(true)` when there is no such
/// process (it has ended) and `Err(false)` when it cannot be opened for another reason
/// (access denied...): then nothing is known of it.
#[cfg(windows)]
fn open_process(pid: u32) -> Result<usize, bool> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_INVALID_PARAMETER};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
    // SAFETY: plain Win32 calls; a null handle is checked.
    let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if !h.is_null() {
        return Ok(h as usize);
    }
    Err(unsafe { GetLastError() } == ERROR_INVALID_PARAMETER)
}

#[cfg(not(windows))]
fn open_process(pid: u32) -> Result<usize, bool> {
    // Nothing can be waited on here, but a process that is not there is known to have ended;
    // any other system knows nothing of it.
    Err(process_gone(pid))
}

/// Whether process `pid` is known not to exist. Linux lists processes under /proc.
#[cfg(target_os = "linux")]
fn process_gone(pid: u32) -> bool {
    !Path::new("/proc").join(pid.to_string()).exists()
}

/// Whether process `pid` is known not to exist: `kill(pid, 0)` delivers no signal and fails
/// with `ESRCH` when there is no such process [documented: POSIX kill(2), macOS kill(2)];
/// `EPERM` (another user's process) means it exists. A number above `pid_t`'s range names
/// no process; 0 is never sent (it names this process group) (#7433).
#[cfg(target_os = "macos")]
fn process_gone(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return true };
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
    let r = unsafe { libc::kill(pid, 0) };
    r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn process_gone(_pid: u32) -> bool {
    false
}

/// Whether the process behind `handle` has ended.
#[cfg(windows)]
fn process_ended(handle: usize) -> bool {
    use windows_sys::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    // SAFETY: the handle is open until `close_process`.
    unsafe { WaitForSingleObject(handle as HANDLE, 0) != WAIT_TIMEOUT }
}

#[cfg(not(windows))]
fn process_ended(_handle: usize) -> bool {
    true
}

#[cfg(windows)]
fn close_process(handle: usize) {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    // SAFETY: closed once, from `OldRun`'s drop.
    unsafe { CloseHandle(handle as HANDLE) };
}

#[cfg(not(windows))]
fn close_process(_handle: usize) {}

/// The new run waits this long for the old run to end before opening its own GPU device,
/// then opens it anyway (a warning) [engineering choice: the old run ends within a frame or
/// two of seeing the file; this only covers one that hangs].
pub const OLD_GPU_WAIT_SECS: f64 = 15.0;

/// The file the new run writes when it is about to open its GPU device: the old run ends
/// when it appears ([`before_gpu`]).
pub fn gpu_file(file: &Path) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".gpu");
    PathBuf::from(s)
}

/// What the new run's wait before its GPU device came to, for the log once it is up.
static BEFORE_GPU: std::sync::Mutex<Option<(bool, String)>> = std::sync::Mutex::new(None);

/// The new run, after its game data is read and before its GPU device opens: tell the
/// old run ([`gpu_file`]) and wait until its process has ended, so the two runs never
/// have a GPU device each [design: on a 4 GB
/// card the old run, still holding 3 GB, lost its device while the new run opened its
/// own and its main menu]. The old run's window goes when it ends, under the cover put up
/// here first ([`cover`]); the new one shows once its loading screen (or main menu) is
/// drawn, and the cover goes after ([`lower_cover`]). `old`: the old window's mode and
/// place as the old run gave it (`--handoff-window`), which the cover takes (#8040).
pub fn before_gpu(file: &Path, old: Option<OldWindow>) {
    let note = match old_pid(file) {
        None => (true, "the old run had already ended; this run's GPU device opens".to_string()),
        Some(pid) => match open_process(pid) {
            // No such process: it ended before this run got here (Windows only flags it;
            // elsewhere nothing can be waited on).
            Err(true) => {
                if cfg!(windows) {
                    OLD_RUN_ENDED.store(true, Ordering::Relaxed);
                }
                (true, format!("the old run (process {pid}) had already ended; this run's GPU device opens"))
            }
            opened => {
                // The old window's picture goes up first, so its going is never seen (`cover`).
                let covered = cover::up_over(pid, old);
                let started = Instant::now();
                let handle = opened.ok();
                let mut still_going = handle.is_some();
                let note = match std::fs::write(gpu_file(file), b"") {
                    Err(e) => (false, format!("cannot tell the old run (process {pid}) to end ({}: {e}); this run's GPU device opens with it still going", gpu_file(file).display())),
                    Ok(()) => match handle {
                        None => (false, format!("cannot watch the old run (process {pid}); this run's GPU device opens without waiting for it")),
                        Some(h) if wait_process(h, OLD_GPU_WAIT_SECS) => {
                            OLD_RUN_ENDED.store(true, Ordering::Relaxed);
                            still_going = false;
                            (true, format!("the old run (process {pid}) ended {:.2} s after it was told; this run's GPU device opens", started.elapsed().as_secs_f64()))
                        }
                        Some(_) => (false, format!("the old run (process {pid}) is still going {OLD_GPU_WAIT_SECS} s after it was told; this run's GPU device opens anyway")),
                    },
                };
                // The old run did not end: its window is the one that shows, not a frozen
                // picture of it (the cover would otherwise stay until this run's window drew).
                if !note.0 && covered.is_ok() {
                    cover::down();
                }
                // The handle goes to `OldRun` while the old run may still be going; else it is done.
                match handle {
                    Some(h) if still_going => *OLD_HANDLE.lock().unwrap_or_else(|e| e.into_inner()) = Some((pid, h)),
                    Some(h) => close_process(h),
                    None => {}
                }
                let (ok, text) = note;
                match covered {
                    Ok(at) => (ok, format!("{text}; the old window's picture covered it ({at})")),
                    Err(why) => (false, format!("{text}; no cover over the old window: {why}")),
                }
            }
        },
    };
    *BEFORE_GPU.lock().unwrap_or_else(|e| e.into_inner()) = Some(note);
}

/// Logs what [`before_gpu`] came to as soon as the log is up: added right after Bevy's
/// `LogPlugin` and so before `RenderPlugin`, whose device (and its `AdapterInfo` line) comes
/// after. In the log the wait's line then stands before the device it held back, as it
/// happened; logged from a startup system it came after the adapter line (#5533).
pub struct BeforeGpuLogPlugin;

impl Plugin for BeforeGpuLogPlugin {
    fn build(&self, _app: &mut App) {
        log_before_gpu();
    }
}

/// Log what [`before_gpu`] came to (once: it is taken).
pub fn log_before_gpu() {
    match BEFORE_GPU.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some((true, n)) => info!("handoff: {n}"),
        Some((false, n)) => warn!("handoff: {n}"),
        None => {}
    }
}

/// Wait up to `secs` for the process behind `handle` to end; whether it did.
#[cfg(windows)]
fn wait_process(handle: usize, secs: f64) -> bool {
    use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    // SAFETY: the handle is open until `close_process`.
    unsafe { WaitForSingleObject(handle as HANDLE, (secs * 1000.0) as u32) == WAIT_OBJECT_0 }
}

#[cfg(not(windows))]
fn wait_process(_handle: usize, _secs: f64) -> bool {
    true
}

/// Whether the old run has ended or the wait is over: `Some(true)` it ended, `Some(false)`
/// this run stops waiting.
fn old_run_done(ended: bool, told: Option<Instant>, now: Instant) -> Option<bool> {
    if ended {
        return Some(true);
    }
    told.filter(|t| now.duration_since(*t).as_secs_f64() >= OLD_RUN_WAIT_SECS).map(|_| false)
}

/// The new run's side, each frame until the old run has ended: then the world loads.
pub fn watch_old_run(mut commands: Commands, old: Option<ResMut<OldRun>>, hidden: Option<Res<Hidden>>) {
    let Some(mut old) = old else { return };
    let now = Instant::now();
    if old.told.is_none() && hidden.is_none_or(|h| h.told) {
        old.told = Some(now);
    }
    match old_run_done(process_ended(old.handle), old.told, now) {
        Some(true) => info!("handoff: the old run has ended after {:.2} s; the world loads", old.opened.elapsed().as_secs_f64()),
        Some(false) => warn!("handoff: the old run (process {}) is still going {OLD_RUN_WAIT_SECS} s after it was told; the world loads anyway", old.pid),
        None => return,
    }
    commands.remove_resource::<OldRun>();
}

/// Whether a hidden new run's screen is up, and for how long; `Some(late)` once the window
/// is to be shown (`late`: the time limit was reached first).
fn settle(h: &mut Hidden, up: bool, now: Instant) -> Option<bool> {
    if up {
        let (since, frames) = h.ready.get_or_insert((now, 0));
        *frames += 1;
        if *frames >= SETTLE_FRAMES && now.duration_since(*since).as_secs_f64() >= SETTLE_SECS {
            return Some(false);
        }
    } else {
        h.ready = None;
    }
    (now.duration_since(h.started).as_secs_f64() >= SHOW_AFTER_SECS).then_some(true)
}

/// Frames the new run's window has drawn under the cover before the cover goes
/// ([`lower_cover`]) [engineering choice: one for the window's first picture, one for
/// Windows to put it on the screen, one to spare].
const COVER_FRAMES_UNDER: u32 = 3;
/// The cover goes this long after the new run's window shows, whatever else holds it
/// [engineering choice: a window that never seems drawn never holds the cover for good].
const COVER_MAX_SECS: f64 = 3.0;

/// The new run's side: the cover over the change of program ([`cover`]) goes once this
/// run's window shows, has drawn its own screen for [`COVER_FRAMES_UNDER`] frames, has a
/// picture in it ([`cover::drawn`]) and is in front ([`cover::in_front`]); at most
/// [`COVER_MAX_SECS`] after the window shows.
pub fn lower_cover(windows: Query<(&Window, &bevy::window::RawHandleWrapper), With<PrimaryWindow>>, mut since: Local<Option<(u32, Instant)>>, mut raised: Local<bool>, _main_thread: NonSendMarker) {
    let Ok((window, handle)) = windows.single() else { return };
    if !cover::is_up() {
        *since = None;
        *raised = false;
        return;
    }
    if !window.visible {
        return;
    }
    let mine = match handle.get_window_handle() {
        wgpu::rwh::RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    };
    if since.is_none() {
        if let Some(mine) = mine {
            cover::raise(mine);
        }
    }
    let (frames, at) = since.get_or_insert((0, Instant::now()));
    *frames += 1;
    let waited = at.elapsed().as_secs_f64();
    // Its own picture on the screen under the cover ([`cover::drawn`]), read only once
    // enough frames are drawn (a copy of the window each frame).
    let drawn = *frames >= COVER_FRAMES_UNDER && mine.is_none_or(cover::drawn);
    // And in front: what the cover leaves is this window, not another program
    // ([`cover::in_front`]); raised again, harder, while it is not.
    let in_front = !drawn || mine.is_none_or(cover::in_front);
    if drawn && !in_front {
        if let Some(mine) = mine {
            cover::raise_hard(mine);
        }
        if !*raised {
            *raised = true;
            info!("handoff: another window was under the cover over this one's place; this one raised");
        }
    }
    if (drawn && in_front) || waited >= COVER_MAX_SECS {
        cover::down();
        let why = if !drawn {
            ", before this window's picture was seen"
        } else if !in_front {
            ", with another window still in front of this one"
        } else {
            ""
        };
        info!("handoff: the cover goes after {frames} frames under it ({waited:.2} s){why}");
    }
}

/// The new run's save waits while [`Hidden`] says the old run has not ended
/// (`ScriptState::held`; module notes, step 2).
pub fn hold_restore(hidden: Option<Res<Hidden>>, script: Option<ResMut<nvf_play::script::ScriptState>>, mut aid: Local<(bool, bool)>) {
    // Test aid [`HOLD_AID`]: once, as the old run has ended (`Hidden` is there from the
    // new run's first frame; `reveal` takes it away as soon as it is released).
    let (seen, stalled) = &mut *aid;
    *seen |= hidden.is_some();
    if *seen && !*stalled && hidden.as_deref().is_none_or(|h| h.released) {
        *stalled = true;
        if let Some(secs) = std::env::var(HOLD_AID).ok().and_then(|v| v.parse::<f64>().ok()) {
            info!("test aid {HOLD_AID}: the old run has ended; this run's main thread stops {secs} s");
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
            info!("test aid {HOLD_AID}: this run goes on");
        }
    }
    let held = hidden.is_some_and(|h| !h.released);
    if let Some(mut s) = script.filter(|s| s.held != held) {
        s.held = held;
    }
}

/// The new run's side: once its loading screen (or the main menu) is up, show the window
/// over the old run's, take the focus and tell the old run.
#[allow(clippy::too_many_arguments)]
pub fn reveal(
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    hidden: Option<ResMut<Hidden>>,
    mut loading: ResMut<Loading>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    streamer: Res<crate::world::Streamer>,
    phys: Option<Res<nvf_play::phys::PhysState>>,
    restoring: Restoring,
    mut windows: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    _main_thread: NonSendMarker,
) {
    let Some(mut h) = hidden else { return };
    // The save waits for the old run to end (module notes, step 2).
    if !h.released {
        if let Some(t) = h.told_at.filter(|t| !h.file.exists() || t.elapsed().as_secs_f64() >= ACK_WAIT_SECS) {
            h.released = true;
            let _ = std::fs::remove_file(started_marker(&h.file));
            let _ = std::fs::remove_file(gpu_file(&h.file));
            let gone = !h.file.exists();
            info!("handoff: {} after {:.2} s; the save goes back now", if gone { "the old run has ended" } else { "no word from the old run" }, t.elapsed().as_secs_f64());
        }
    }
    let Ok((entity, mut window)) = windows.single_mut() else { return };
    match h.shown {
        None => {
            if !loading.unseen {
                loading.unseen = true;
            }
            let up = loading.active() || main_menu.is_some_and(|m| m.open);
            let now = Instant::now();
            let Some(late) = settle(&mut h, up, now) else { return };
            // Shown only once it is as the old window was, so the cover goes to the same
            // picture in the same place (#8040): the settings' mode and display are applied
            // while it is hidden (`crate::window_mode`). Only where there is a cover
            // (Windows, `cover`); split screen places its windows itself (`crate::split`).
            let wait_for_place = cfg!(windows) && !crate::split::is_p1() && std::env::var_os(crate::split::P2_ENV).is_none();
            let old = h.old.filter(|_| wait_for_place);
            let (outer, screen) = WINIT_WINDOWS.with_borrow(|ws| ws.get_window(entity).map(|w| winit_place(w)).unwrap_or((None, None)));
            let placed = old.is_none_or(|old| placed_like(&old, h.maximize, window.mode, outer, screen.map(|d| d.at)));
            let mut since = h.place_since;
            let on_place = if late { Some(placed) } else { place_wait(placed, &mut since, now) };
            h.place_since = since;
            let Some(on_place) = on_place else { return };
            info!("handoff: window shown after {:.2} s{}", h.started.elapsed().as_secs_f64(), if late { ", before its screen was up" } else { "" });
            match old {
                None => {}
                Some(old) if on_place => info!("handoff: the window is as the old one was ({})", old.describe()),
                Some(old) => warn!(
                    "handoff: the window is not as the old one was ({}){}: {} on the display at {}",
                    old.describe(),
                    if late { "" } else { " after waiting for it" },
                    outer.map_or(ShownAs::of(window.mode).describe().to_string(), |(at, size)| format!("{}x{} at {},{}, {}", size.x, size.y, at.x, at.y, ShownAs::of(window.mode).describe())),
                    screen.map_or("?".to_string(), |d| format!("{},{}", d.at.x, d.at.y)),
                ),
            }
            window.visible = true;
            if h.maximize {
                window.set_maximized(true);
            }
            loading.unseen = false;
            h.shown = Some(0);
        }
        Some(0) => {
            // Player 2's window in split screen never takes the focus (`crate::split`).
            if std::env::var_os(crate::split::P2_ENV).is_none() {
                window.focused = true;
            }
            h.shown = Some(1);
        }
        Some(_) if !h.told => {
            if old_run_ended() {
                // Nothing waits for the file: none is written, so the save goes back now and
                // no file is left in the temp folder.
                let _ = std::fs::remove_file(&h.file);
                let _ = std::fs::remove_file(gpu_file(&h.file));
                info!("handoff: the old run had already ended; not telling it");
            } else if let Err(e) = std::fs::write(&h.file, b"") {
                warn!("handoff: cannot tell the old run ({}: {e}); it ends when its own window closes", h.file.display());
            }
            h.told = true;
            h.told_at = Some(Instant::now());
        }
        Some(_) if !h.exit_after => {
            if h.released {
                commands.remove_resource::<Hidden>();
            }
        }
        Some(_) => {
            // Test aid: the world in, as a player would first see it, or the main menu.
            let menu = main_menu.is_some_and(|m| m.open);
            let world_in = streamer.settled && phys.is_none_or(|p| p.loading_done()) && !restoring.busy() && !loading.starting();
            if menu || world_in {
                info!("test aid {EXIT_AID}: the new run took over and its {} is in; ending it", if menu { "main menu" } else { "world" });
                commands.remove_resource::<Hidden>();
                exit.write(AppExit::Success);
            }
        }
    }
}

pub mod cover;

#[cfg(test)]
mod death_smoke_tests;
#[cfg(all(test, not(target_os = "android")))]
mod stderr_pipe_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_run_finds_the_old_runs_process_in_the_file_name() {
        let f = std::env::temp_dir().join("nvforever-handoff-44808-1762617963920963000.ready");
        assert_eq!(old_pid(&f), Some(44808));
        assert_eq!(old_pid(Path::new("ready")), None);
        assert_eq!(old_pid(Path::new("nvforever-handoff-x-1.ready")), None);
        let f = ready_file();
        assert_eq!(old_pid(&f), Some(std::process::id()), "{}", f.display());
    }

    #[test]
    fn the_gpu_file_sits_beside_the_handoff_file() {
        let f = std::env::temp_dir().join("nvforever-handoff-44808-17.ready");
        assert_eq!(gpu_file(&f), std::env::temp_dir().join("nvforever-handoff-44808-17.ready.gpu"));
        assert_eq!(old_pid(&gpu_file(&f)), Some(44808));
    }

    #[test]
    fn the_new_run_waits_for_no_old_run_when_there_is_none() {
        // No such process: nothing to wait for, logged as ended.
        let f = std::env::temp_dir().join(format!("nvforever-handoff-{}-1.ready", u32::MAX - 1));
        before_gpu(&f, None);
        let note = BEFORE_GPU.lock().unwrap().take();
        assert!(matches!(&note, Some((true, n)) if n.contains("already ended")), "{note:?}");
        assert!(!gpu_file(&f).exists());
        // Seen to have ended: the world does not wait, and the flag is cleared for the other tests.
        assert_eq!(old_run_ended(), cfg!(windows));
        assert!(OldRun::open(&f).is_none());
        OLD_RUN_ENDED.store(false, Ordering::Relaxed);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_running_process_is_not_taken_for_ended() {
        assert_eq!(open_process(std::process::id()), Err(false));
        assert_eq!(open_process(u32::MAX - 1), Err(cfg!(any(target_os = "linux", target_os = "macos"))));
    }

    #[test]
    fn the_world_waits_for_the_old_run_or_gives_up_after_telling_it() {
        let t0 = Instant::now();
        let s = |secs: f64| t0 + Duration::from_secs_f64(secs);
        assert_eq!(old_run_done(true, None, s(0.0)), Some(true));
        // Not told yet: waits however long the start takes.
        assert_eq!(old_run_done(false, None, s(300.0)), None);
        assert_eq!(old_run_done(false, Some(s(5.0)), s(5.0 + OLD_RUN_WAIT_SECS - 0.1)), None);
        assert_eq!(old_run_done(false, Some(s(5.0)), s(5.0 + OLD_RUN_WAIT_SECS)), Some(false));
    }

    fn line(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn a_timed_run_hands_over_only_the_time_it_has_left() {
        // Played by hand: no limit.
        assert_eq!(run_budget(&line(&["--play", "--menu"]), 500.0, true), Budget::Untimed);
        // The guest of a pair: the host's lobby ended 143 s into a 170 s run.
        let timed = line(&["--play", "--run-seconds", "170", "--no-music"]);
        assert_eq!(run_budget(&timed, 143.0, false), Budget::Left(27.0));
        assert_eq!(run_budget(&timed, 143.0, true), Budget::Left(27.0));
        // Time up: no new run, with or without a save to load.
        assert_eq!(run_budget(&timed, 170.0, false), Budget::Over);
        assert_eq!(run_budget(&timed, 171.5, true), Budget::Over);
        // A main-menu run for the last seconds is not worth starting; a load still is.
        assert_eq!(run_budget(&timed, 165.0, true), Budget::Over);
        assert_eq!(run_budget(&timed, 165.0, false), Budget::Left(5.0));
        // The `=` form counts too, and the last value wins as it does for the parser.
        assert_eq!(run_budget(&line(&["--run-seconds=60"]), 20.0, true), Budget::Left(40.0));
    }

    #[test]
    fn the_new_run_is_given_the_time_left_not_the_whole_limit() {
        let keep = crate::restart_args(&line(&["--play", "--run-seconds", "170", "--join", "x", "--no-music"]));
        let mut args = new_run_args(&keep, None, None, Path::new("ready"));
        with_run_seconds(&mut args, 27.0);
        assert_eq!(args, ["--play", "--run-seconds", "27.0", "--no-music", "--menu", "--handoff", "ready"]);
        assert_eq!(run_seconds_of(&args), Some(27.0));
        let mut eq = line(&["--run-seconds=90", "--menu"]);
        with_run_seconds(&mut eq, 12.5);
        assert_eq!(eq, ["--run-seconds=12.5", "--menu"]);
        // No limit given: nothing is added.
        let mut none = line(&["--play"]);
        with_run_seconds(&mut none, 5.0);
        assert_eq!(none, ["--play"]);
    }

    #[test]
    fn the_new_run_opens_where_the_old_window_is() {
        let keep = vec!["--play".to_string(), "--msaa".into(), "8".into()];
        let r = LoadRequest { path: PathBuf::from(r"C:\saves\quicksave.nvfsave") };
        let p = Placement { at: Some(IVec2::new(-1910, 40)), size: UVec2::new(1600, 900), maximized: true, old: None };
        let args = new_run_args(&keep, Some(&r), Some(p), Path::new("ready"));
        assert_eq!(args, ["--play", "--msaa", "8", "--load", r"C:\saves\quicksave.nvfsave", "--size", "1600x900", "--window-at=-1910,40", "--window-maximized", "--handoff", "ready"]);
        let args = new_run_args(&keep, None, None, Path::new("ready"));
        assert_eq!(args, ["--play", "--msaa", "8", "--menu", "--handoff", "ready"]);
        assert_eq!(parse_at("-1910,40"), Some(IVec2::new(-1910, 40)));
        assert_eq!(parse_at("12"), None);
    }

    const BORDERLESS: WindowMode = WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Primary);

    fn display(x: i32, y: i32, w: u32, h: u32, scale: f64) -> Option<Display> {
        Some(Display { at: IVec2::new(x, y), size: UVec2::new(w, h), scale })
    }

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Option<(IVec2, UVec2)> {
        Some((IVec2::new(x, y), UVec2::new(w, h)))
    }

    /// #8040: a window on a display at 150 %: the cover is its outer rectangle, the new run's
    /// window its drawing area at the same corner, in physical pixels.
    #[test]
    fn a_window_is_covered_at_its_outer_rectangle_whatever_the_scale() {
        let p = Placement::of(WindowMode::Windowed, rect(-1910, 40, 1616, 939), UVec2::new(1600, 900), false, display(-1920, 0, 1920, 1080, 1.5));
        let old = OldWindow { mode: ShownAs::Windowed, at: IVec2::new(-1910, 40), size: UVec2::new(1616, 939) };
        assert_eq!(p, Placement { at: Some(IVec2::new(-1910, 40)), size: UVec2::new(1600, 900), maximized: false, old: Some(old) });
        assert_eq!(p.args(), ["--size", "1600x900", "--window-at=-1910,40", "--handoff-window=windowed,-1910,40,1616x939"]);
        // A maximized window stays so: the new one is maximized as it shows.
        assert!(Placement::of(WindowMode::Windowed, rect(-8, -8, 1936, 1056), UVec2::new(1920, 1017), true, display(0, 0, 1920, 1080, 1.0)).maximized);
        // No outer rectangle (Wayland): no place to cover.
        assert_eq!(old_window(WindowMode::Windowed, None, UVec2::new(1600, 900), display(0, 0, 1920, 1080, 1.0)), None);
    }

    /// #8040: borderless full screen at 1920x1080 on a display at 150 % is covered at
    /// 1920x1080, not 1280x720 (the size divided by the scale, as the report's log had it).
    #[test]
    fn borderless_full_screen_is_covered_at_its_displays_physical_size() {
        let p = Placement::of(BORDERLESS, rect(0, 0, 1920, 1080), UVec2::new(1920, 1080), false, display(0, 0, 1920, 1080, 1.5));
        let old = p.old.unwrap();
        assert_eq!(old, OldWindow { mode: ShownAs::Borderless, at: IVec2::ZERO, size: UVec2::new(1920, 1080) });
        assert_ne!(old.size, UVec2::new(1280, 720));
        assert_eq!(p.args(), ["--size", "1920x1080", "--window-at=0,0", "--handoff-window=borderless,0,0,1920x1080"]);
        // On a second display left of the main one, at 125 %, whatever winit says of the
        // window's own rectangle: the display's.
        let p = Placement::of(BORDERLESS, None, UVec2::new(2560, 1440), false, display(-2560, -200, 2560, 1440, 1.25));
        assert_eq!(p.old, Some(OldWindow { mode: ShownAs::Borderless, at: IVec2::new(-2560, -200), size: UVec2::new(2560, 1440) }));
        assert_eq!((p.at, p.size), (Some(IVec2::new(-2560, -200)), UVec2::new(2560, 1440)));
        // No display known: the window's own corner and drawing area (no frame).
        assert_eq!(old_window(BORDERLESS, rect(0, 0, 1920, 1080), UVec2::new(1920, 1080), None).map(|o| (o.at, o.size)), rect(0, 0, 1920, 1080));
    }

    /// Exclusive full screen that had not stepped down (#3393): the display at its video
    /// mode, as winit reads the display then; the new window opens on that display.
    #[test]
    fn exclusive_full_screen_is_covered_at_the_displays_video_mode() {
        let mode = WindowMode::Fullscreen(bevy::window::MonitorSelection::Primary, bevy::window::VideoModeSelection::Current);
        let p = Placement::of(mode, rect(1920, 0, 1280, 720), UVec2::new(1280, 720), true, display(1920, 0, 1280, 720, 1.0));
        assert_eq!(p.old, Some(OldWindow { mode: ShownAs::Exclusive, at: IVec2::new(1920, 0), size: UVec2::new(1280, 720) }));
        assert!(!p.maximized);
        assert_eq!(p.args(), ["--size", "1280x720", "--window-at=1920,0", "--handoff-window=exclusive,1920,0,1280x720"]);
    }

    #[test]
    fn the_old_windows_argument_reads_back() {
        for old in [
            OldWindow { mode: ShownAs::Windowed, at: IVec2::new(-1910, 40), size: UVec2::new(1616, 939) },
            OldWindow { mode: ShownAs::Borderless, at: IVec2::ZERO, size: UVec2::new(1920, 1080) },
            OldWindow { mode: ShownAs::Exclusive, at: IVec2::new(1920, -300), size: UVec2::new(1280, 720) },
        ] {
            assert_eq!(OldWindow::parse(&old.text()), Some(old));
        }
        assert_eq!(OldWindow::parse("borderless,0,0,0x1080"), None);
        assert_eq!(OldWindow::parse("fullscreen,0,0,1920x1080"), None);
        assert_eq!(OldWindow::parse("borderless,0,1920x1080"), None);
        assert_eq!(OldWindow::parse("borderless, 0, 0, 1920X1080").map(|o| o.size), Some(UVec2::new(1920, 1080)));
        assert_eq!(OldWindow { mode: ShownAs::Borderless, at: IVec2::ZERO, size: UVec2::new(1920, 1080) }.describe(), "1920x1080 at 0,0, borderless full screen");
    }

    /// The new run's window shows once it is as the old one was (#8040).
    #[test]
    fn the_new_window_shows_once_placed_as_the_old_one() {
        let borderless = OldWindow { mode: ShownAs::Borderless, at: IVec2::new(-2560, 0), size: UVec2::new(2560, 1440) };
        // Still a window (the settings not applied yet), or full screen on another display: not yet.
        assert!(!placed_like(&borderless, false, WindowMode::Windowed, rect(-2560, 0, 2576, 1479), Some(IVec2::new(-2560, 0))));
        assert!(!placed_like(&borderless, false, BORDERLESS, rect(0, 0, 1920, 1080), Some(IVec2::ZERO)));
        assert!(placed_like(&borderless, false, BORDERLESS, rect(-2560, 0, 2560, 1440), Some(IVec2::new(-2560, 0))));
        // Exclusive waits for the handoff to end as borderless on the display (#3393).
        let exclusive = OldWindow { mode: ShownAs::Exclusive, ..borderless };
        assert!(placed_like(&exclusive, false, BORDERLESS, None, Some(IVec2::new(-2560, 0))));
        // A display the system does not name: nothing to wait for.
        assert!(placed_like(&borderless, false, BORDERLESS, None, None));
        let windowed = OldWindow { mode: ShownAs::Windowed, at: IVec2::new(100, 50), size: UVec2::new(1616, 939) };
        assert!(placed_like(&windowed, false, WindowMode::Windowed, rect(101, 50, 1616, 938), None));
        assert!(!placed_like(&windowed, false, WindowMode::Windowed, rect(100, 50, 1296, 759), None));
        assert!(!placed_like(&windowed, false, BORDERLESS, rect(0, 0, 1920, 1080), None));
        assert!(placed_like(&windowed, true, WindowMode::Windowed, rect(0, 0, 800, 600), None));
        // The wait: shown at once when placed, else at most PLACE_WAIT_SECS later.
        let t0 = Instant::now();
        let mut since = None;
        assert_eq!(place_wait(false, &mut since, t0), None);
        assert_eq!(place_wait(false, &mut since, t0 + Duration::from_secs_f64(PLACE_WAIT_SECS - 0.1)), None);
        assert_eq!(place_wait(true, &mut since, t0 + Duration::from_secs_f64(0.5)), Some(true));
        assert_eq!(place_wait(false, &mut since, t0 + Duration::from_secs_f64(PLACE_WAIT_SECS)), Some(false));
    }

    /// #8040: the cover takes the area the old run gave over one read here at 150 % in a
    /// process that was not DPI aware, and says both in its log line.
    #[test]
    fn the_cover_takes_the_old_runs_area_over_a_scaled_read() {
        let given = OldWindow { mode: ShownAs::Borderless, at: IVec2::ZERO, size: UVec2::new(1920, 1080) };
        let (at, why) = cover::area(Some(given), rect(0, 0, 1280, 720)).unwrap();
        assert_eq!(Some(at), rect(0, 0, 1920, 1080));
        assert_eq!(why, "1920x1080 at 0,0, borderless full screen, as the old run gave it; its window read here as 1280x720 at 0,0");
        assert_eq!(cover::area(Some(given), rect(0, 0, 1920, 1080)).unwrap().1, "1920x1080 at 0,0, borderless full screen, as the old run gave it");
        // No area given: the one read; no old window showing: no cover.
        assert_eq!(cover::area(None, rect(10, 20, 800, 600)), Some(((IVec2::new(10, 20), UVec2::new(800, 600)), "800x600 at 10,20, as its window read here".to_string())));
        assert_eq!(cover::area(Some(given), None), None);
    }

    #[test]
    fn the_window_waits_for_the_world_then_settles() {
        let t0 = Instant::now();
        let mut h = Hidden::new(PathBuf::new(), false);
        h.started = t0;
        assert_eq!(settle(&mut h, false, t0), None);
        let late = |s: f64| t0 + Duration::from_secs_f64(s);
        // In, but not for long enough (frames, then time).
        assert_eq!(settle(&mut h, true, late(1.0)), None);
        assert_eq!(settle(&mut h, true, late(1.1)), None);
        assert_eq!(settle(&mut h, true, late(1.2)), None);
        assert_eq!(settle(&mut h, true, late(1.3)), Some(false));
        // Out again starts the wait over.
        let mut h = Hidden::new(PathBuf::new(), false);
        h.started = t0;
        for s in [1.0, 1.1, 1.2] {
            settle(&mut h, true, late(s));
        }
        assert_eq!(settle(&mut h, false, late(1.3)), None);
        assert_eq!(settle(&mut h, true, late(1.4)), None);
        // Never in: shown at the time limit.
        assert_eq!(settle(&mut h, false, late(SHOW_AFTER_SECS)), Some(true));
    }

    #[test]
    fn the_old_run_stops_waiting_for_a_new_run_that_does_not_take_part() {
        // A new run without its start marker: given time to start, then left alone (#1903).
        assert_eq!(give_up(JOIN_WAIT_SECS - 1.0, false), None);
        assert!(give_up(JOIN_WAIT_SECS, false).is_some());
        // A new run that started as one: waited for until well past its own time limit.
        assert_eq!(give_up(JOIN_WAIT_SECS, true), None);
        assert_eq!(give_up(SHOW_AFTER_SECS, true), None);
        assert!(give_up(SHOW_AFTER_SECS + GIVE_UP_MARGIN_SECS, true).is_some());
        assert_eq!(started_marker(Path::new("/tmp/nvforever-handoff-1-2.ready")), PathBuf::from("/tmp/nvforever-handoff-1-2.ready.started"));
    }

    #[test]
    fn handoff_waits_for_exclusive_full_screen_to_step_down_within_cap() {
        // Non-exclusive: spawns after COVER_FRAMES.
        assert!(!cover_wait_done(COVER_FRAMES - 1, false));
        assert!(cover_wait_done(COVER_FRAMES, false));
        // Exclusive full screen: waits past COVER_FRAMES until stepped down or cap reached (#3393).
        assert!(!cover_wait_done(COVER_FRAMES, true));
        assert!(!cover_wait_done(LEAVE_FULLSCREEN_MAX_FRAMES - 1, true));
        assert!(cover_wait_done(LEAVE_FULLSCREEN_MAX_FRAMES, true));
    }

    #[test]
    fn leaving_and_released_reflect_handoff_state() {
        let mut h = Handoff::default();
        assert!(!h.leaving());
        assert!(!h.loading());
        // Asked waits for saves/co-op holds before covering the screen, so leaving() stays false.
        h.0 = Leaving::Asked(None);
        assert!(!h.leaving());
        assert!(!h.loading());
        h.0 = Leaving::Asked(Some(LoadRequest { path: PathBuf::from("save.nvfsave") }));
        assert!(!h.leaving());
        assert!(h.loading());
        h.0 = Leaving::Covered(None, 0);
        assert!(h.leaving());
        assert!(!h.loading());
        h.0 = Leaving::Covered(Some(LoadRequest { path: PathBuf::from("save.nvfsave") }), 0);
        assert!(h.leaving());
        assert!(h.loading());
        h.0 = Leaving::HandedOver(None);
        assert!(h.leaving());

        let mut hidden = Hidden::new(PathBuf::new(), false);
        assert!(!hidden.is_released());
        hidden.released = true;
        assert!(hidden.is_released());
    }
}
