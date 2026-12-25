//! Adaptive quality: an opt-in governor that lowers a few costly picture settings for a while
//! when the frame rate stays under its target, and raises them again once there is room.
//! Off by default: the Display › Frame Rate row Adaptive quality
//! (Off, Balanced, Aggressive) turns it on. With the row Off its system does not run
//! ([`wanted`]) and nothing it owns is in force.
//!
//! **What it watches** [design]: the mean time of a frame over [`WINDOW_SECS`] of play, less
//! what the frame limiter here waited (`frame_pace::LIMITER_WAITED_NANOS`), so a capped frame
//! that was done early counts as the room it had; one frame counts as at most [`HITCH_RATIO`]
//! of the target's frame time, and a window closes only with [`MIN_WINDOW_FRAMES`] in it, so a
//! single hitch is not a load. It is compared with a target ([`target`]): the cap the limiter
//! keeps (`frame_pace::own_cap`, with the Android thermal policy's cap standing in for the
//! page's as `frame_pace::wait_for_cap` has it), else the display's refresh
//! rate while vertical sync holds the frames, else [`FALLBACK_FPS`], held to
//! [`MIN_TARGET_FPS`]..[`MAX_TARGET_FPS`]. Frames that are not the GPU's load in play do not
//! count ([`counts`]): a loading screen, the pause menu, another menu or a conversation, cells
//! being loaded or unloaded around the player, the game's window not in front, and
//! [`SETTLE_SECS`] after any of those (a
//! travel's first frames, a menu closing). Nor do frames while DLSS frame generation runs:
//! Reflex paces those, and the room they have cannot be seen here.
//!
//! **How it decides**: each window's ratio to the target is a reading of the Android thermal
//! policy (mobile_performance_policy.rs; [`reading`]), so it has the same hysteresis: a step
//! down after 5 s of sustained load, two at once under heavy load, one step back up after each
//! 60 s of continuous room. Balanced never takes the second step (switched to from Aggressive
//! at its second step, it holds the first). Where vertical sync holds the
//! frames to the refresh rate the room cannot be seen, so a window on the target counts as
//! room; a step back up that has to be undone within [`PROBE_FAIL_SECS`] holds the next one
//! back by [`BACKOFF_FIRST_SECS`], twice that each time after, at most [`BACKOFF_MOST_SECS`]
//! ([`Governor`]), so a machine on the edge does not see its picture change every minute.
//!
//! **What it lowers** ([`Overrides::for_level`]): only settings that already switch live,
//! never a row. One step: the sun's shadows in Performance mode (shadow_rate.rs
//! `govern_performance`, the mode the Sun shadows row sets live; with the sun's shadows off
//! nothing changes until they come on), the volumetric clouds a
//! level lower (their far buffer's scale, medium.rs `scale_in_force`, and the probe spacing,
//! volumetric_clouds.rs `follow_volume`; the buffer is made again once at the change) and the
//! upscaling mode a step lower (upscaler.rs `follow_request`, never past Performance, never
//! turning an upscaler on). Two steps: the clouds and the upscaling mode two lower. The rows,
//! the settings page and `NVForever.ini` keep the player's choices; the overrides are only in
//! force ([`QualityOverrides`]) and are taken from whatever the rows hold, so they compose with
//! memory_budget.rs's "Giving memory back" (which lowers the Shadow resolution and
//! Anti-aliasing rows themselves) and with the Android thermal policy's upscaling: each lowers
//! the row's own mode and the lower wins, they do not stack (upscaler.rs `lower_of`). Each
//! change is one log line (`adaptive quality: ...`) with the frame time that caused it.
//! Turning the row Off restores everything at once.
//!
//! **Across a load** (#8572): every load is a new run (handoff.rs), which would start at the
//! rows' full values and step down again only after [`SETTLE_SECS`] and 5 s of load, so the
//! picture changed after each death or load. The old run gives the new one the step in force
//! ([`carry_args`], `--adaptive-quality-step=<1|2>`) and the new run's governor starts at it
//! ([`Governor::carried`]): the overrides are in force from its first frame (log:
//! `adaptive quality: lowered to ... (carried over from the run before the load)`) and are
//! raised again as after any other step, after 60 s of room. A new run whose row is Off, or
//! Balanced given the second step, holds what its mode allows ([`Governor::frame`]).
//!
//! Test aids (smoke runs; the row and the INI are not changed):
//! `NVF_PLAY_TEST_ADAPTIVE_QUALITY=balanced|aggressive` runs the governor in that mode whatever
//! the row says; `NVF_PLAY_TEST_ADAPTIVE_QUALITY_TARGET=<fps>` (a whole number over 0) is the
//! target whatever the cap and the display, not held to [`MIN_TARGET_FPS`]..[`MAX_TARGET_FPS`],
//! and frames count while the window is not in front (smoke games share one screen), so a
//! target no frame meets forces the steps down.

use crate::mobile_performance::policy::{Level, Policy, Sample};
use crate::upscaler::{UpscaleQuality, UpscalerChoice};
use crate::volumetric_clouds::CloudLevel;
use bevy::prelude::*;
use nvf_play::settings::{self, ChoiceList, Setting};

/// The row's key, label and note (Display › Frame Rate; note within 200 characters,
/// settings-page.md §0 rule 7).
pub const KEY: &str = "adaptive-quality";
pub const LABEL: &str = "Adaptive quality";
pub const NOTE: &str = "Under the target frame rate, lowers sun shadows, clouds and upscaling, raising them when there is room. Aggressive lowers more. Saved choices stay.";

/// The test aid that forces a mode (module notes).
pub const TEST_ENV: &str = "NVF_PLAY_TEST_ADAPTIVE_QUALITY";
/// The test aid that forces the target, frames a second (module notes).
pub const TARGET_TEST_ENV: &str = "NVF_PLAY_TEST_ADAPTIVE_QUALITY_TARGET";

/// Seconds of counted frames in one reading [design: long enough that a burst of a few frames
/// (an explosion, a turn into a busy view) is not a load, short enough that the policy's 5 s
/// of sustained load are two or three readings].
pub const WINDOW_SECS: f64 = 2.0;
/// The fewest frames in one reading, however long they took [design: a hitch counts as at
/// most [`HITCH_RATIO`] targets of work, so among 30 frames otherwise on the target it reads
/// (3 + 29) / 30 = 1.07 of it, under [`WARM_RATIO`]; a hitch of 2 s alone no longer closes a
/// window with one or two frames read as heavy load. At the 15 fps of a heavily loaded 30 fps
/// target, 30 frames are the window's 2 s].
pub const MIN_WINDOW_FRAMES: u32 = 30;
/// Seconds not counted after a frame that did not count (module notes) [design: a travel's
/// and a menu's first frames stream, compile and settle].
pub const SETTLE_SECS: f64 = 3.0;
/// The most one frame counts for, as a share of the target's frame time [design: a single
/// hitch of a second in a window of 16 ms frames would otherwise read as two steps of load;
/// a GPU at a third of the target still reads as heavily loaded].
pub const HITCH_RATIO: f64 = 3.0;
/// The target without a cap or vertical sync, and with vertical sync on a display whose
/// refresh rate is not known, frames a second [design].
pub const FALLBACK_FPS: u32 = 60;
/// The target is held to these, frames a second [design: under 30 the governor would chase
/// a slide show; over 144 a fast display's refresh rate is not a promise a mid-range GPU was
/// meant to keep].
pub const MIN_TARGET_FPS: u32 = 30;
pub const MAX_TARGET_FPS: u32 = 144;
/// A reading's work over the target's frame time from which it is a load (one step after the
/// policy's 5 s) and a heavy load (two steps at once) [design: 10 % over the target is about
/// 54 fps for a 60 fps target; 50 % over is 40 fps].
pub const WARM_RATIO: f64 = 1.10;
pub const HOT_RATIO: f64 = 1.50;
/// Under this a reading is room (60 s of it raise one step) [design: a step down is worth a
/// tenth to a quarter of a frame, so 15 % of room covers most step-ups].
pub const COOL_RATIO: f64 = 0.85;
/// While vertical sync holds the frames, a reading up to this is on the target, which counts
/// as room ([`reading`]) [design: room cannot be seen under vertical sync; the back-off
/// ([`PROBE_FAIL_SECS`]) keeps a wrong guess from repeating often].
pub const AT_TARGET_RATIO: f64 = 1.05;
/// A step back up undone within this many seconds was a failed guess [design: the policy
/// takes a little over 5 s to step down again; 30 s leaves room for a reading or two of a
/// heavier scene].
pub const PROBE_FAIL_SECS: u64 = 30;
/// After a failed guess, room is not counted for this long, seconds, doubled after each
/// further one up to the most [design: 2 min, then 4 and 8, then 10 at most].
pub const BACKOFF_FIRST_SECS: u64 = 120;
pub const BACKOFF_MOST_SECS: u64 = 600;
/// The thermal policy's readings the frame-time ratios become: its thresholds are 1000 (hot,
/// at once), 800 (warm, after 5 s) and under 650 (cool); 700 is neither
/// (mobile_performance_policy.rs `Sample::desired`, `Sample::cool`).
const HOT_MILLI: i32 = 1000;
const WARM_MILLI: i32 = 800;
const HOLD_MILLI: i32 = 700;
const COOL_MILLI: i32 = 0;

/// The row's choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Off,
    /// At most one step down.
    Balanced,
    /// Two steps down under heavy load.
    Aggressive,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::Balanced, Mode::Aggressive];

    /// The name the row shows and the INI keeps.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Off => "Off",
            Mode::Balanced => "Balanced",
            Mode::Aggressive => "Aggressive",
        }
    }

    /// The mode of this name, any case, spaces around it ignored.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// The row's choice (kept in `NVForever.ini` by name).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdaptiveQuality(pub Mode);

/// The command-line argument a load's new run is given the step in force with (module notes).
pub const CARRY_ARG: &str = "--adaptive-quality-step";

/// The test aid's mode, read once.
static AID: std::sync::LazyLock<Option<Mode>> = std::sync::LazyLock::new(|| std::env::var(TEST_ENV).ok().and_then(|v| Mode::named(&v)));

/// The target test aid's frames a second (a whole number over 0), read once.
static TARGET_AID: std::sync::LazyLock<Option<u32>> = std::sync::LazyLock::new(|| std::env::var(TARGET_TEST_ENV).ok().and_then(|v| v.trim().parse::<u32>().ok()).filter(|&fps| fps > 0));

/// The mode in force: the test aid's, else the row's.
fn mode_in_force(row: Mode) -> Mode {
    AID.unwrap_or(row)
}

/// What the governor holds in force over the rows. Each lever only lowers the row's value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// The sun's shadows in Performance mode.
    pub shadows: bool,
    /// Levels the volumetric clouds are drawn below the row's.
    pub cloud_steps: u8,
    /// Steps the upscaling mode is drawn below the row's.
    pub upscale_steps: u8,
}

impl Overrides {
    /// Nothing in force: the rows as they are.
    pub const NONE: Overrides = Overrides { shadows: false, cloud_steps: 0, upscale_steps: 0 };
    const ONE: Overrides = Overrides { shadows: true, cloud_steps: 1, upscale_steps: 1 };
    const TWO: Overrides = Overrides { shadows: true, cloud_steps: 2, upscale_steps: 2 };

    /// The overrides for the policy's level in `mode`: none at Manual (or Off), one step at
    /// Warm (and at Hot in Balanced), two at Hot in Aggressive.
    pub fn for_level(mode: Mode, level: Level) -> Overrides {
        match (mode, level) {
            (Mode::Off, _) | (_, Level::Manual) => Overrides::NONE,
            (Mode::Aggressive, Level::Hot) => Overrides::TWO,
            _ => Overrides::ONE,
        }
    }

    /// The clouds' level in force for the row's `chosen` level: [`Self::cloud_steps`] lower,
    /// no lower than Performance.
    pub fn cloud_level(self, chosen: CloudLevel) -> CloudLevel {
        const ORDER: [CloudLevel; 3] = [CloudLevel::Performance, CloudLevel::Normal, CloudLevel::High];
        let i = ORDER.iter().position(|&l| l == chosen).unwrap_or(1);
        ORDER[i.saturating_sub(usize::from(self.cloud_steps))]
    }

    /// The upscaler request in force for the row's `requested`: the same upscaler,
    /// [`Self::upscale_steps`] modes lower, no lower than Performance (a mode already at or
    /// past it stays). Off stays Off: the governor never turns an upscaler on.
    pub fn upscale(self, requested: UpscalerChoice) -> UpscalerChoice {
        let Some(quality) = requested.quality() else { return requested };
        let rank = |q: UpscaleQuality| UpscaleQuality::ALL.iter().position(|&a| a == q).unwrap_or(0);
        let most = rank(UpscaleQuality::Performance);
        let now = rank(quality);
        if self.upscale_steps == 0 || now >= most {
            return requested;
        }
        let to = (now + usize::from(self.upscale_steps)).min(most);
        UpscalerChoice::new(requested.upscaler(), UpscaleQuality::ALL[to])
    }

    /// How many steps: 0, 1 or 2.
    fn steps(self) -> u8 {
        self.cloud_steps.max(self.upscale_steps).max(u8::from(self.shadows))
    }

    /// For the log.
    fn describe(self) -> String {
        if self == Overrides::NONE {
            return "the player's settings".to_string();
        }
        let mut parts = Vec::new();
        if self.shadows {
            parts.push("sun shadows Performance".to_string());
        }
        if self.cloud_steps > 0 {
            parts.push(format!("volumetric clouds {} level(s) lower", self.cloud_steps));
        }
        if self.upscale_steps > 0 {
            parts.push(format!("upscaling mode {} step(s) lower", self.upscale_steps));
        }
        parts.join(", ")
    }
}

/// The overrides in force, read by the levers' own systems (upscaler.rs `follow_request`,
/// volumetric_clouds.rs `follow_volume`; the shadows are switched by command, shadow_rate.rs
/// `govern_performance`).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QualityOverrides(pub Overrides);

/// What a frame was, for whether it counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameState {
    /// In play: not a menu, a conversation or a loading screen (`nvf_play::PlayState`; the
    /// explorer, which has none, is in play).
    pub in_play: bool,
    /// The pause menu is open (`nvf_play::pause::Paused`).
    pub paused: bool,
    /// A loading screen is up (`nvf_play::loading::Loading::active`).
    pub loading: bool,
    /// Cells are being loaded or unloaded around the player (`world::Streamer`).
    pub cells_changing: bool,
    /// DLSS frame generation runs (`dlss::frame_generation_running`).
    pub generated_frames: bool,
    /// The primary window is not focused (`Window::focused`): the player is in another
    /// program, whose load is not the game's.
    pub unfocused: bool,
}

/// Whether a frame counts towards a reading (module notes).
pub fn counts(s: FrameState) -> bool {
    s.in_play && !s.paused && !s.loading && !s.cells_changing && !s.generated_frames && !s.unfocused
}

/// The frame rate a reading is compared with, and whether vertical sync holds the frames to it
/// (then the room under it cannot be seen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub fps: u32,
    pub bounded: bool,
}

/// The target from the cap the limiter here keeps (`own_cap`, 0: none), whether the window
/// presents with vertical sync and the display's refresh rate (whole Hz, if known).
pub fn target(own_cap: u32, vsync: bool, refresh_hz: Option<u32>) -> Target {
    let (fps, bounded) = if own_cap > 0 {
        (own_cap, false)
    } else if vsync {
        (refresh_hz.filter(|&hz| hz > 0).unwrap_or(FALLBACK_FPS), true)
    } else {
        (FALLBACK_FPS, false)
    };
    Target { fps: fps.clamp(MIN_TARGET_FPS, MAX_TARGET_FPS), bounded }
}

/// A policy reading of this kind (the module's thresholds, [`HOT_MILLI`] ...).
fn sample(headroom_milli: i32) -> Sample {
    Sample { active: true, status: -1, headroom_milli, age_ms: 0 }
}

/// The policy reading for a window whose work is `ratio` of the target's frame time:
/// heavy load from [`HOT_RATIO`], load from [`WARM_RATIO`], room under [`COOL_RATIO`] (or, with
/// vertical sync holding the frames, up to [`AT_TARGET_RATIO`]), neither between.
pub fn reading(ratio: f64, bounded: bool) -> Sample {
    sample(if ratio >= HOT_RATIO {
        HOT_MILLI
    } else if ratio >= WARM_RATIO {
        WARM_MILLI
    } else if ratio < COOL_RATIO || (bounded && ratio <= AT_TARGET_RATIO) {
        COOL_MILLI
    } else {
        HOLD_MILLI
    })
}

/// The policy's levels in order of load.
fn rank(level: Level) -> u8 {
    match level {
        Level::Manual => 0,
        Level::Warm => 1,
        Level::Hot => 2,
    }
}

/// The frames counted towards the next reading.
#[derive(Clone, Copy, Debug, Default)]
struct Window {
    /// Seconds of frames, as they came.
    wall: f64,
    /// Seconds of work: each frame less the limiter's wait, at most [`HITCH_RATIO`] targets.
    busy: f64,
    frames: u32,
}

/// A change of the overrides in force, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub from: Overrides,
    pub to: Overrides,
    pub why: String,
}

impl Change {
    /// The log line's text.
    pub fn describe(&self) -> String {
        let verb = if self.to.steps() > self.from.steps() { "lowered to" } else { "raised to" };
        format!("{verb} {} ({})", self.to.describe(), self.why)
    }
}

/// The governor's state (module notes): the thermal policy fed frame-time readings, the
/// window being counted, the settling after frames that did not count, and the back-off
/// after a step up that had to be undone.
#[derive(Resource, Debug, Default)]
pub struct Governor {
    /// Running: the mode was on at the last frame.
    on: bool,
    policy: Policy,
    window: Window,
    /// The last frame did not count.
    ignoring: bool,
    /// No frame counts before this (real milliseconds).
    settle_until_ms: u64,
    /// When the last step back up was taken, while it may still be undone.
    raised_at_ms: Option<u64>,
    /// The back-off now (milliseconds; 0: none).
    backoff_ms: u64,
    /// Room is not counted before this (real milliseconds).
    hold_until_ms: u64,
    in_force: Overrides,
    /// Started at a step carried over from the run before a load, not yet put in force.
    carried: bool,
}

impl Governor {
    /// A governor starting at `step` (0, 1 or 2; more is 2) carried over from the run before a
    /// load (module notes): its first frame with the row on puts that step in force.
    pub fn carried(step: u8) -> Governor {
        let level = match step {
            0 => Level::Manual,
            1 => Level::Warm,
            _ => Level::Hot,
        };
        let mut policy = Policy::default();
        policy.level = level;
        Governor { policy, carried: step > 0, ..Governor::default() }
    }

    /// The step in force: 0 (the player's settings), 1 or 2.
    pub fn step(&self) -> u8 {
        self.in_force.steps()
    }

    /// The overrides in force.
    pub fn in_force(&self) -> Overrides {
        self.in_force
    }

    /// Whether it ran at the last frame (with the row Off it runs once more to restore).
    pub fn running(&self) -> bool {
        self.on
    }

    /// One frame of `frame_secs`, of which the limiter waited `waited_secs`, at `now_ms` (real
    /// time) in `mode`. Returns the change of the overrides in force, if any.
    pub fn frame(&mut self, now_ms: u64, mode: Mode, state: FrameState, frame_secs: f64, waited_secs: f64, target: Target) -> Option<Change> {
        if mode == Mode::Off {
            let was = self.in_force;
            *self = Governor::default();
            return (was != Overrides::NONE).then(|| Change { from: was, to: Overrides::NONE, why: "turned off".to_string() });
        }
        if !self.on {
            self.on = true;
            self.settle_until_ms = now_ms.saturating_add(settle_ms());
        }
        if mode == Mode::Balanced && self.policy.level == Level::Hot {
            // Switched from Aggressive at its second step: Balanced holds one step, so a
            // minute of room raises it to the player's settings, not to the first step.
            self.policy.level = Level::Warm;
        }
        let mut why = None;
        if !counts(state) {
            if !self.ignoring {
                self.ignoring = true;
                self.window = Window::default();
                // Neither load nor room: the policy's clocks start again after.
                self.policy.update(now_ms, true, Some(sample(HOLD_MILLI)));
            }
            self.settle_until_ms = now_ms.saturating_add(settle_ms());
        } else {
            self.ignoring = false;
            if now_ms >= self.settle_until_ms {
                why = self.count(now_ms, mode, frame_secs, waited_secs, target);
            }
        }
        let to = Overrides::for_level(mode, self.policy.level);
        if to == self.in_force {
            return None;
        }
        let from = std::mem::replace(&mut self.in_force, to);
        let carried = std::mem::take(&mut self.carried);
        Some(Change {
            from,
            to,
            why: why.unwrap_or_else(|| if carried { "carried over from the run before the load".to_string() } else { format!("{} chosen", mode.name()) }),
        })
    }

    /// Count one frame; at the end of a window, give the policy its reading. Returns the
    /// reading's figures for the log when one was given.
    fn count(&mut self, now_ms: u64, mode: Mode, frame_secs: f64, waited_secs: f64, target: Target) -> Option<String> {
        let period = 1.0 / f64::from(target.fps.max(1));
        let frame = frame_secs.max(0.0);
        self.window.wall += frame;
        self.window.busy += (frame - waited_secs.max(0.0)).clamp(0.0, HITCH_RATIO * period);
        self.window.frames += 1;
        // A long hitch can fill the window's time alone: it closes only with enough frames
        // that one capped hitch among them cannot read as a load.
        if self.window.wall < WINDOW_SECS || self.window.frames < MIN_WINDOW_FRAMES {
            return None;
        }
        let w = std::mem::take(&mut self.window);
        let n = f64::from(w.frames.max(1));
        let (shown_ms, busy_ms, target_ms) = (w.wall * 1e3 / n, w.busy * 1e3 / n, period * 1e3);
        let mut s = reading(busy_ms / target_ms, target.bounded);
        if mode == Mode::Balanced && s.headroom_milli == HOT_MILLI {
            s.headroom_milli = WARM_MILLI;
        }
        if now_ms < self.hold_until_ms && s.headroom_milli == COOL_MILLI {
            s.headroom_milli = HOLD_MILLI;
        }
        let before = self.policy.level;
        self.policy.update(now_ms, true, Some(s));
        self.after_step(before, self.policy.level, now_ms);
        Some(format!(
            "{busy_ms:.1} ms of work a frame ({shown_ms:.1} ms shown) over {:.0} s against a {target_ms:.1} ms target, {} fps{}",
            w.wall,
            target.fps,
            if target.bounded { " by vertical sync" } else { "" }
        ))
    }

    /// The back-off (module notes): a step back up is remembered; undone within
    /// [`PROBE_FAIL_SECS`], room is not counted for the back-off, which doubles each time;
    /// kept longer, the back-off is forgotten.
    fn after_step(&mut self, before: Level, after: Level, now_ms: u64) {
        if self.raised_at_ms.is_some_and(|at| now_ms.saturating_sub(at) > PROBE_FAIL_SECS * 1000) {
            self.raised_at_ms = None;
            self.backoff_ms = 0;
        }
        match rank(after).cmp(&rank(before)) {
            std::cmp::Ordering::Less => self.raised_at_ms = Some(now_ms),
            std::cmp::Ordering::Greater => {
                if self.raised_at_ms.take().is_some() {
                    self.backoff_ms = if self.backoff_ms == 0 { BACKOFF_FIRST_SECS * 1000 } else { (self.backoff_ms * 2).min(BACKOFF_MOST_SECS * 1000) };
                    self.hold_until_ms = now_ms.saturating_add(self.backoff_ms);
                }
            }
            std::cmp::Ordering::Equal => {}
        }
    }
}

/// The arguments that give a load's new run the step in force (module notes): none at the
/// player's settings or without a governor.
pub fn carry_args(governor: Option<&Governor>) -> Vec<String> {
    match governor.map_or(0, Governor::step) {
        0 => Vec::new(),
        step => vec![format!("{CARRY_ARG}={step}")],
    }
}

fn settle_ms() -> u64 {
    (SETTLE_SECS * 1000.0) as u64
}

/// The run condition: the row (or the test aid) is on, or the governor ran last frame and has
/// to restore. With the row Off from the start nothing of it runs.
fn wanted(row: Res<AdaptiveQuality>, governor: Res<Governor>) -> bool {
    mode_in_force(row.0) != Mode::Off || governor.running()
}

/// Each frame while [`wanted`]: count the frame, and on a change put the overrides in force
/// and log one line.
#[allow(clippy::type_complexity)]
fn govern(
    mut commands: Commands,
    time: Res<Time<Real>>,
    row: Res<AdaptiveQuality>,
    mut governor: ResMut<Governor>,
    mut in_force: ResMut<QualityOverrides>,
    (play, paused, loading, streamer, window): (Option<Res<State<nvf_play::PlayState>>>, Option<Res<nvf_play::pause::Paused>>, Option<Res<nvf_play::loading::Loading>>, Option<Res<crate::world::Streamer>>, Query<&bevy::window::Window, With<bevy::window::PrimaryWindow>>),
    (pace, refresh, fg_cap, dlssg, thermal): (Option<Res<crate::frame_pace::FramePace>>, Option<Res<crate::frame_pace::Refresh>>, Option<Res<crate::frame_gen::FrameGenCap>>, Option<Res<crate::frame_gen::DlssgRequest>>, Option<Res<crate::mobile_performance::ThermalRuntime>>),
) {
    let now_ms = u64::try_from(time.elapsed().as_millis()).unwrap_or(u64::MAX);
    let waited = std::time::Duration::from_nanos(crate::frame_pace::LIMITER_WAITED_NANOS.swap(0, std::sync::atomic::Ordering::Relaxed)).as_secs_f64();
    let state = FrameState {
        in_play: play.as_deref().is_none_or(|s| *s.get() == nvf_play::PlayState::Playing),
        paused: paused.is_some_and(|p| p.0),
        loading: loading.as_deref().is_some_and(nvf_play::loading::Loading::active),
        cells_changing: streamer.as_deref().is_some_and(|s| !s.spawning.is_empty() || !s.dying.is_empty()),
        generated_frames: crate::dlss::frame_generation_running(),
        // Under the target test aid, smoke games share one screen: focus is not asked.
        unfocused: TARGET_AID.is_none() && window.single().is_ok_and(|w| !w.focused),
    };
    let goal = match (*TARGET_AID, pace.as_deref()) {
        (Some(fps), _) => Target { fps, bounded: false },
        (None, Some(p)) => {
            let r = refresh.as_deref().copied().unwrap_or_default();
            // The cap the limiter keeps: the thermal policy's stands in for the page's, as in
            // frame_pace.rs `wait_for_cap` (`mobile_performance::runtime_cap`).
            let runtime = crate::frame_pace::FramePace { cap: thermal.as_deref().map_or(p.cap, |t| t.cap(p.cap)), ..*p };
            let cap = crate::frame_pace::own_cap(&runtime, &r, fg_cap.map_or(0, |c| c.0));
            target(cap, p.presents_vsync(dlssg.is_some_and(|d| d.on)), r.millihertz.map(|m| (m + 500) / 1000))
        }
        (None, None) => target(0, false, None),
    };
    let Some(change) = governor.frame(now_ms, mode_in_force(row.0), state, time.delta_secs_f64(), waited, goal) else { return };
    info!("adaptive quality: {}", change.describe());
    in_force.0 = governor.in_force();
    if change.from.shadows != change.to.shadows {
        let on = change.to.shadows;
        commands.queue(move |world: &mut World| crate::shadow_rate::govern_performance(world, on));
    }
}

fn chosen(world: &World) -> String {
    world.get_resource::<AdaptiveQuality>().map_or(Mode::Off, |r| r.0).name().to_string()
}

fn take(world: &mut World, name: &str) -> bool {
    let Some(mode) = Mode::named(name) else { return false };
    world.get_resource_or_insert_with(AdaptiveQuality::default).0 = mode;
    true
}

/// Registers the row (Display › Frame Rate; `nvf-settings-layout` places it) and the governor.
pub fn register(app: &mut App, group: &'static str) {
    app.init_resource::<AdaptiveQuality>()
        .init_resource::<Governor>()
        .init_resource::<QualityOverrides>()
        .add_systems(Update, govern.run_if(wanted).before(crate::upscaler::follow_request));
    if let Some(mode) = *AID {
        info!("test aid {TEST_ENV}: adaptive quality {} whatever the row says", mode.name());
    }
    if let Some(fps) = *TARGET_AID {
        info!("test aid {TARGET_TEST_ENV}: adaptive quality target {fps} fps whatever the cap and display, frames counted unfocused");
    }
    settings::add_choice_list(
        app,
        Setting { key: KEY, group, label: LABEL, note: NOTE, switches: "", get: |_| false, set: |_, _| {}, slider: None },
        ChoiceList {
            names: |_| Mode::ALL.iter().map(|m| m.name().to_string()).collect(),
            chosen,
            pick: take,
            save: chosen,
            load: take,
            ask_keep: false,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYING: FrameState = FrameState { in_play: true, paused: false, loading: false, cells_changing: false, generated_frames: false, unfocused: false };
    const SIXTY: Target = Target { fps: 60, bounded: false };

    /// Frames for `secs` of real time from `*now`, each taking `ratio(in force, readings so
    /// far)` of the target's frame time; the changes made.
    fn play(g: &mut Governor, now: &mut u64, mode: Mode, secs: u64, target: Target, mut ratio: impl FnMut(Overrides, u32) -> f64) -> Vec<(u64, Change)> {
        let period = 1.0 / f64::from(target.fps);
        let end = *now + secs * 1000;
        let mut readings = 0;
        let mut changes = Vec::new();
        while *now < end {
            let frame = ratio(g.in_force(), readings) * period;
            *now += ((frame * 1000.0).round() as u64).max(1);
            let before = g.window.frames;
            if let Some(c) = g.frame(*now, mode, PLAYING, frame, 0.0, target) {
                changes.push((*now, c));
            }
            if before > 0 && g.window.frames == 0 {
                readings += 1;
            }
        }
        changes
    }

    #[test]
    fn frames_out_of_play_do_not_count_and_play_settles_first() {
        assert!(counts(PLAYING));
        for off in [
            FrameState { in_play: false, ..PLAYING },
            FrameState { paused: true, ..PLAYING },
            FrameState { loading: true, ..PLAYING },
            FrameState { cells_changing: true, ..PLAYING },
            FrameState { generated_frames: true, ..PLAYING },
            FrameState { unfocused: true, ..PLAYING },
        ] {
            assert!(!counts(off), "{off:?}");
        }
        // A minute of heavy frames behind a loading screen, in the pause menu and in another
        // program: nothing.
        let mut g = Governor::default();
        let mut now = 0;
        for state in [FrameState { loading: true, ..PLAYING }, FrameState { paused: true, ..PLAYING }, FrameState { unfocused: true, ..PLAYING }] {
            for _ in 0..1800 {
                now += 33;
                assert_eq!(g.frame(now, Mode::Aggressive, state, 0.033, 0.0, SIXTY), None);
            }
        }
        // Back in play, heavy at once: nothing for the settling and the first window.
        let resumed = now;
        let changes = play(&mut g, &mut now, Mode::Aggressive, 8, SIXTY, |_, _| 2.0);
        assert_eq!(changes.len(), 1, "{changes:?}");
        let at = changes[0].0 - resumed;
        assert!((4_900..6_000).contains(&at), "the settling (3 s) and one window (about 2 s) first: {at} ms");
        assert_eq!(changes[0].1.to, Overrides::TWO);
    }

    #[test]
    fn levels_map_to_overrides_that_only_lower_the_rows() {
        assert_eq!(Overrides::for_level(Mode::Off, Level::Hot), Overrides::NONE);
        assert_eq!(Overrides::for_level(Mode::Balanced, Level::Manual), Overrides::NONE);
        assert_eq!(Overrides::for_level(Mode::Balanced, Level::Warm), Overrides::ONE);
        assert_eq!(Overrides::for_level(Mode::Balanced, Level::Hot), Overrides::ONE, "Balanced never takes the second step");
        assert_eq!(Overrides::for_level(Mode::Aggressive, Level::Warm), Overrides::ONE);
        assert_eq!(Overrides::for_level(Mode::Aggressive, Level::Hot), Overrides::TWO);
        use CloudLevel::{High, Normal, Performance};
        assert_eq!([High, Normal, Performance].map(|l| Overrides::NONE.cloud_level(l)), [High, Normal, Performance]);
        assert_eq!([High, Normal, Performance].map(|l| Overrides::ONE.cloud_level(l)), [Normal, Performance, Performance]);
        assert_eq!([High, Normal, Performance].map(|l| Overrides::TWO.cloud_level(l)), [Performance, Performance, Performance]);
        use UpscaleQuality::{Balanced, NativeAa, Performance as Perf, Quality, UltraPerformance};
        assert_eq!(Overrides::TWO.upscale(UpscalerChoice::Off), UpscalerChoice::Off, "never turns an upscaler on");
        assert_eq!(Overrides::NONE.upscale(UpscalerChoice::Fsr(NativeAa)), UpscalerChoice::Fsr(NativeAa));
        assert_eq!(Overrides::ONE.upscale(UpscalerChoice::Fsr(NativeAa)), UpscalerChoice::Fsr(Quality));
        assert_eq!(Overrides::ONE.upscale(UpscalerChoice::Dlss(Quality)), UpscalerChoice::Dlss(Balanced), "the backend is kept");
        assert_eq!(Overrides::TWO.upscale(UpscalerChoice::Sgsr2(Quality)), UpscalerChoice::Sgsr2(Perf));
        assert_eq!(Overrides::TWO.upscale(UpscalerChoice::Fsr(Balanced)), UpscalerChoice::Fsr(Perf), "no lower than Performance");
        assert_eq!(Overrides::TWO.upscale(UpscalerChoice::Fsr(UltraPerformance)), UpscalerChoice::Fsr(UltraPerformance), "a lower choice stays");
        assert_eq!((Overrides::ONE.shadows, Overrides::TWO.shadows, Overrides::NONE.shadows), (true, true, false));
    }

    #[test]
    fn the_target_follows_the_cap_then_vertical_sync_then_sixty() {
        assert_eq!(target(90, true, Some(144)), Target { fps: 90, bounded: false }, "the limiter's own cap, its wait is seen");
        assert_eq!(target(0, true, Some(144)), Target { fps: 144, bounded: true });
        assert_eq!(target(0, true, None), Target { fps: 60, bounded: true });
        assert_eq!(target(0, false, Some(240)), Target { fps: 60, bounded: false }, "uncapped without vertical sync");
        assert_eq!(target(0, true, Some(240)), Target { fps: MAX_TARGET_FPS, bounded: true });
        assert_eq!(target(15, false, None), Target { fps: MIN_TARGET_FPS, bounded: false });
        // On the target is room only where vertical sync hides it.
        assert_eq!(reading(1.0, true).headroom_milli, COOL_MILLI);
        assert_eq!(reading(1.0, false).headroom_milli, HOLD_MILLI);
        assert_eq!(reading(0.8, false).headroom_milli, COOL_MILLI);
        assert_eq!(reading(1.2, true).headroom_milli, WARM_MILLI);
        assert_eq!(reading(1.6, false).headroom_milli, HOT_MILLI);
    }

    #[test]
    fn sustained_load_steps_down_and_the_limiters_wait_is_room() {
        // 20 % over a 60 fps target: one step after the policy's 5 s of load.
        let mut g = Governor::default();
        let mut now = 0;
        let changes = play(&mut g, &mut now, Mode::Aggressive, 20, SIXTY, |_, _| 1.2);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0].1.to, Overrides::ONE);
        assert!(changes[0].0 >= 3_000 + 5_000, "settling, then 5 s of load: {}", changes[0].0);
        assert!(changes[0].1.describe().starts_with("lowered to sun shadows Performance"), "{}", changes[0].1.describe());
        // Capped at 60 and done in 10 ms of each 16.7: the limiter's wait is room, not load.
        let mut capped = Governor::default();
        let mut t = 0;
        for _ in 0..3600 {
            t += 17;
            assert_eq!(capped.frame(t, Mode::Aggressive, PLAYING, 1.0 / 60.0, 1.0 / 60.0 - 0.010, SIXTY), None);
        }
    }

    #[test]
    fn sustained_room_steps_back_up_one_step_a_minute() {
        let mut g = Governor::default();
        let mut now = 0;
        play(&mut g, &mut now, Mode::Aggressive, 10, SIXTY, |_, _| 2.0);
        assert_eq!(g.in_force(), Overrides::TWO);
        // Plenty of room at every step: one step back after a minute, the next after another.
        let changes = play(&mut g, &mut now, Mode::Aggressive, 140, SIXTY, |_, _| 0.6);
        assert_eq!(changes.iter().map(|(_, c)| c.to).collect::<Vec<_>>(), [Overrides::ONE, Overrides::NONE]);
        assert!(changes[1].0 - changes[0].0 >= 60_000);
        assert!(changes[1].1.describe().starts_with("raised to the player's settings"));
    }

    #[test]
    fn no_oscillation_at_the_boundaries() {
        // Readings that cross the load threshold one window in two never step down: the load
        // must be sustained.
        let mut g = Governor::default();
        let mut now = 0;
        let changes = play(&mut g, &mut now, Mode::Aggressive, 300, SIXTY, |_, n| if n % 2 == 0 { 1.12 } else { 1.06 });
        assert!(changes.is_empty(), "{changes:?}");
        // Between the thresholds: nothing, either way.
        assert!(play(&mut g, &mut now, Mode::Aggressive, 300, SIXTY, |_, _| 1.0).is_empty());
        // One step down, then room one window in two: it stays down.
        play(&mut g, &mut now, Mode::Aggressive, 15, SIXTY, |_, _| 1.2);
        assert_eq!(g.in_force(), Overrides::ONE);
        let changes = play(&mut g, &mut now, Mode::Aggressive, 300, SIXTY, |_, n| if n % 2 == 0 { 0.80 } else { 0.90 });
        assert!(changes.is_empty(), "{changes:?}");
    }

    #[test]
    fn a_step_up_that_has_to_be_undone_backs_off() {
        // On the edge: too slow with everything on, room with one step down. Without the
        // back-off it would change every 66 s (27 raises in half an hour).
        let mut g = Governor::default();
        let mut now = 0;
        let changes = play(&mut g, &mut now, Mode::Balanced, 1800, SIXTY, |o, _| if o == Overrides::NONE { 1.2 } else { 0.7 });
        let raises: Vec<u64> = changes.iter().filter(|(_, c)| c.to == Overrides::NONE).map(|(t, _)| *t).collect();
        assert!((3..=6).contains(&raises.len()), "{raises:?}");
        let gaps: Vec<u64> = raises.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.windows(2).all(|w| w[1] >= w[0]), "the waits grow: {gaps:?}");
        assert!(gaps.iter().all(|&gap| gap <= (BACKOFF_MOST_SECS + 90) * 1000), "and stop growing: {gaps:?}");
    }

    #[test]
    fn balanced_takes_one_step_and_aggressive_two() {
        let mut g = Governor::default();
        let mut now = 0;
        play(&mut g, &mut now, Mode::Balanced, 30, SIXTY, |_, _| 2.0);
        assert_eq!(g.in_force(), Overrides::ONE);
        // Switching to Aggressive under the same load takes the second step.
        play(&mut g, &mut now, Mode::Aggressive, 5, SIXTY, |_, _| 2.0);
        assert_eq!(g.in_force(), Overrides::TWO);
    }

    #[test]
    fn balanced_after_aggressive_holds_one_step() {
        let mut g = Governor::default();
        let mut now = 0;
        play(&mut g, &mut now, Mode::Aggressive, 10, SIXTY, |_, _| 2.0);
        assert_eq!((g.in_force(), g.policy.level), (Overrides::TWO, Level::Hot));
        // Switched to Balanced with room: one step at once, and a minute of room raises it to
        // the player's settings, not to the first step.
        let changes = play(&mut g, &mut now, Mode::Balanced, 75, SIXTY, |_, _| 0.6);
        assert_eq!(changes.iter().map(|(_, c)| c.to).collect::<Vec<_>>(), [Overrides::ONE, Overrides::NONE], "{changes:?}");
        assert_eq!(g.policy.level, Level::Manual);
    }

    #[test]
    fn one_long_hitch_is_not_a_load() {
        let mut g = Governor::default();
        let mut now = 0;
        // On the target (neither load nor room) past the settling.
        assert!(play(&mut g, &mut now, Mode::Aggressive, 10, SIXTY, |_, _| 1.0).is_empty());
        // Up to the end of a window, so the hitch would open the next one alone.
        loop {
            now += 17;
            let before = g.window.frames;
            assert_eq!(g.frame(now, Mode::Aggressive, PLAYING, 1.0 / 60.0, 0.0, SIXTY), None);
            if before > 0 && g.window.frames == 0 {
                break;
            }
        }
        // A 2.5 s hitch (a save, a shader compile): longer than a window by itself.
        now += 2_500;
        assert_eq!(g.frame(now, Mode::Aggressive, PLAYING, 2.5, 0.0, SIXTY), None);
        assert_eq!(g.window.frames, 1, "the window stays open for its fewest frames");
        let changes = play(&mut g, &mut now, Mode::Aggressive, 20, SIXTY, |_, _| 1.0);
        assert!(changes.is_empty(), "{changes:?}");
        assert_eq!((g.in_force(), g.policy.level), (Overrides::NONE, Level::Manual));
    }

    #[test]
    fn turning_it_off_restores_everything_at_once() {
        let mut g = Governor::default();
        let mut now = 0;
        play(&mut g, &mut now, Mode::Aggressive, 10, SIXTY, |_, _| 2.0);
        assert_eq!(g.in_force(), Overrides::TWO);
        assert!(g.running());
        let change = g.frame(now + 16, Mode::Off, PLAYING, 0.016, 0.0, SIXTY).expect("a restore");
        assert_eq!((change.from, change.to), (Overrides::TWO, Overrides::NONE));
        assert!(change.describe().starts_with("raised to the player's settings (turned off"));
        assert!(!g.running() && g.in_force() == Overrides::NONE && g.policy.level == Level::Manual);
        assert_eq!(g.frame(now + 32, Mode::Off, PLAYING, 0.016, 0.0, SIXTY), None, "then nothing");
    }

    /// The shadows lever keeps the player's Sun shadows row: the page reads the player's
    /// choice while Performance is in force, a choice made meanwhile is kept, and letting go
    /// gives back what the player chose.
    #[test]
    #[allow(clippy::field_reassign_with_default)] // SkyState's other fields are private to its module
    fn governed_shadows_keep_the_players_choice() {
        use crate::shadow_rate::{govern_performance, set_sun_shadow_choice, sun_shadow_choice, GovernedShadows, PerformanceShadows};
        let mut world = World::new();
        world.init_resource::<PerformanceShadows>();
        let mut sky = crate::sky::SkyState::default();
        sky.shadows = true;
        world.insert_resource(sky);
        govern_performance(&mut world, true);
        assert!(world.resource::<PerformanceShadows>().0, "Performance in force");
        assert_eq!(sun_shadow_choice(&world), 2, "the row still reads Quality");
        govern_performance(&mut world, false);
        assert!(!world.resource::<PerformanceShadows>().0);
        assert_eq!(world.resource::<GovernedShadows>().0, None);
        // The player picks Performance while it is held: kept when it lets go.
        govern_performance(&mut world, true);
        set_sun_shadow_choice(&mut world, 1);
        assert_eq!(sun_shadow_choice(&world), 1);
        govern_performance(&mut world, false);
        assert!(world.resource::<PerformanceShadows>().0);
        assert_eq!(sun_shadow_choice(&world), 1);
        // Already Performance: holding and letting go change nothing.
        govern_performance(&mut world, true);
        govern_performance(&mut world, false);
        assert!(world.resource::<PerformanceShadows>().0);
    }

    /// With the sun's shadows off the governor's hold changes nothing in force; turned on
    /// while it holds, they come on in Performance, and letting go gives back Quality.
    #[test]
    fn governed_shadows_wait_while_the_sun_casts_none() {
        use crate::shadow_rate::{govern_performance, set_sun_shadow_choice, sun_shadow_choice, GovernedShadows, PerformanceShadows};
        let mut world = World::new();
        world.init_resource::<PerformanceShadows>();
        world.insert_resource(crate::sky::SkyState::default());
        assert!(!world.resource::<crate::sky::SkyState>().shadows);
        govern_performance(&mut world, true);
        assert!(!world.resource::<PerformanceShadows>().0, "nothing in force without shadows");
        assert_eq!(world.resource::<GovernedShadows>().0, Some(false), "the hold is recorded");
        set_sun_shadow_choice(&mut world, 2);
        assert!(world.resource::<crate::sky::SkyState>().shadows);
        assert!(world.resource::<PerformanceShadows>().0, "Performance in force as they come on");
        assert_eq!(sun_shadow_choice(&world), 2, "the row reads Quality");
        govern_performance(&mut world, false);
        assert!(!world.resource::<PerformanceShadows>().0);
    }

    /// A load's new run starts at the step the run before held (#8572): in force from its
    /// first frame, a loading screen's included, logged as carried over, and raised again
    /// only after a minute of room like any other step.
    #[test]
    fn a_carried_step_is_in_force_from_the_new_runs_first_frame() {
        let loading = FrameState { loading: true, ..PLAYING };
        let mut g = Governor::carried(1);
        let c = g.frame(16, Mode::Balanced, loading, 0.016, 0.0, SIXTY).expect("the step comes in force at once");
        assert_eq!((c.from, c.to), (Overrides::NONE, Overrides::ONE));
        assert_eq!(c.describe(), "lowered to sun shadows Performance, volumetric clouds 1 level(s) lower, upscaling mode 1 step(s) lower (carried over from the run before the load)");
        assert_eq!(g.step(), 1);
        assert_eq!(carry_args(Some(&g)), [format!("{CARRY_ARG}=1")]);
        let mut now = 16;
        // Still loading for 10 s, then 50 s of room: held.
        for _ in 0..100 {
            now += 100;
            assert!(g.frame(now, Mode::Balanced, loading, 0.1, 0.0, SIXTY).is_none());
        }
        assert!(play(&mut g, &mut now, Mode::Balanced, 50, SIXTY, |_, _| 0.5).is_empty(), "held through the settling and 50 s of room");
        let up = play(&mut g, &mut now, Mode::Balanced, 30, SIXTY, |_, _| 0.5);
        assert_eq!(up.len(), 1, "{up:?}");
        assert_eq!(up[0].1.to, Overrides::NONE);
        assert!(carry_args(Some(&g)).is_empty(), "nothing to carry at the player's settings");
    }

    /// A carried step holds only what the new run's mode allows: Balanced one step, Off none.
    #[test]
    fn a_carried_step_follows_the_new_runs_mode() {
        let mut g = Governor::carried(2);
        assert_eq!(g.frame(16, Mode::Aggressive, PLAYING, 0.016, 0.0, SIXTY).map(|c| c.to), Some(Overrides::TWO));
        assert_eq!(g.step(), 2);
        let mut g = Governor::carried(2);
        assert_eq!(g.frame(16, Mode::Balanced, PLAYING, 0.016, 0.0, SIXTY).map(|c| c.to), Some(Overrides::ONE));
        let mut g = Governor::carried(1);
        assert_eq!(g.frame(16, Mode::Off, PLAYING, 0.016, 0.0, SIXTY), None, "nothing was in force");
        assert_eq!(g.step(), 0);
        let mut g = Governor::carried(0);
        assert_eq!(g.frame(16, Mode::Aggressive, PLAYING, 0.016, 0.0, SIXTY), None);
        assert!(carry_args(None).is_empty());
        assert!(carry_args(Some(&Governor::default())).is_empty());
    }

    #[test]
    fn the_row_is_a_short_list_with_its_names() {
        assert!(settings::note_over_budget(NOTE).is_none(), "{:?}", settings::note_over_budget(NOTE));
        assert!(Mode::ALL.len() <= settings::LIST_MOST);
        for m in Mode::ALL {
            assert_eq!(Mode::named(&m.name().to_lowercase()), Some(m));
        }
        assert_eq!(Mode::named("Ludicrous"), None);
        assert_eq!(AdaptiveQuality::default().0, Mode::Off, "off by default");
    }
}
