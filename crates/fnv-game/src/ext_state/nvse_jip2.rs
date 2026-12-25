//! The state `nvse_jip2` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::{HashMap, HashSet};

/// This batch's session state.
#[derive(Debug, Default)]
pub struct Jip2State {
    pub told: PlayerTold,
    /// AssignKeyword's keywords, lower case, by base form.
    pub keywords: HashMap<FormId, HashSet<String>>,
    /// SetHardcoreStageThreshold's thresholds.
    pub stage_thresholds: HashMap<FormId, u32>,
    pub hardcore_tracking_off: bool,
    /// SetNthPerkEntryValue1's values: (perk, entry index).
    pub perk_values: HashMap<(FormId, usize), f32>,
    /// SetLinkedReference's links (`None`: cleared back to the record's).
    pub links: HashMap<FormId, FormId>,
    /// Actors GetActorVelocity follows: last position and the velocity from it.
    pub velocity: HashMap<FormId, ([f32; 3], [f32; 3])>,
    pub velocity_time: f64,
    /// Engine-synced physics velocities for characters (game units/s, world axes),
    /// preferred over frame-to-frame position diffs by actor velocity getters [design].
    /// The engine fills it each frame for the actors in `velocity_asked` only.
    pub phys_velocity: HashMap<FormId, [f32; 3]>,
    /// The actors a velocity getter has asked about (`Game::actor_velocity`): the ones the
    /// engine syncs into `phys_velocity`, so a frame no script asks costs nothing [design].
    pub velocity_asked: HashSet<FormId>,
    /// Monotonic frame counter advanced once per `Game::expire_aux_timers` tick for
    /// frame-counting aux timers (`flags & 4 == 0`) [design].
    pub aux_timer_frames: u64,
    /// ShowOff's aux timers: (owner, name lower case) -> timer state.
    pub timers: HashMap<(FormId, String), AuxTimer>,
    /// JohnnyGuitar's extra misc stats.
    pub misc_stats: HashMap<String, f64>,
}

/// What the engine tells about the player each frame for these functions.
#[derive(Debug, Default, Clone)]
pub struct PlayerTold {
    pub auto_move: bool,
    /// Block held with a gun out (aiming down the sights).
    pub aiming: bool,
    /// The sights are up now: a gun with sights in hand, ready, Block held, and no reload
    /// or jam holding them down (the engine's `Combat::player_sights_up`); false while a
    /// melee weapon blocks. For SUP's HUD bars' aiming condition (`crate::ui_hudbar`).
    pub sights_up: bool,
    /// A kill camera (`nvf_play::kill_cam::KillCam::kill_playing`) currently has the view.
    pub kill_cam: bool,
    pub pad: Pad,
}

/// A running ShowOff aux timer's state.
#[derive(Debug, Clone, Copy)]
pub struct AuxTimer {
    /// Countdown remaining at `started_at` (seconds when `in_frames` is false, frames when true).
    pub remaining: f64,
    /// Original countdown given to `AuxTimerStart`, never changed by pause or resume, so elapsed
    /// time survives a pause [design].
    pub countdown: f64,
    /// Clock anchor when `remaining` was recorded (`Game::time` or `Jip2State::aux_timer_frames`).
    pub started_at: f64,
    /// Whether `AuxTimerPaused` is active.
    pub paused: bool,
    /// Whether this timer counts frames (`flags & 4 == 0`) instead of seconds (`flags & 4 != 0`).
    pub in_frames: bool,
}

/// The gamepad as the engine tells it each frame, and what scripts changed of it
/// [documented: the Controller Functions pages; observed: player-state, buttons are a
/// bit mask and Enable/DisableButton take several at once]. Button bits: 4 is DPad Left
/// [documented: IsButtonPressed]; the rest in the same pad's order, 1 up, 2 down, 8
/// right, 0x10 Start, 0x20 Back, 0x40/0x80 the sticks, 0x100/0x200 the shoulders,
/// 0x1000 A, 0x2000 B, 0x4000 X, 0x8000 Y [hypothesis: the probes used 4096 and 8192 as
/// buttons].
#[derive(Debug, Default, Clone)]
pub struct Pad {
    pub connected: bool,
    pub buttons: u32,
    /// Left, right, 0–1.
    pub triggers: [f32; 2],
    /// Left x, y; right x, y; −1–1.
    pub sticks: [f32; 4],
    pub disabled_buttons: u32,
    pub disabled_triggers: [bool; 2],
    pub disabled_sticks: [bool; 2],
    pub held_buttons: u32,
    pub held_triggers: [bool; 2],
    /// The dead zones SetDeadZoneLS/RS set (`None`: the engine's own).
    pub dead_zones: [Option<f32>; 2],
}

pub fn default_aux_timer_flags() -> u32 {
    7
}

/// Snapshot of one persistent ShowOff aux timer for `GameSnapshot::aux_timers`,
/// re-anchored to the restored game clock (`Game::time`) or frame counter
/// (`Jip2State::aux_timer_frames`) on load [design].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedAuxTimer {
    pub owner: FormId,
    pub name: String,
    /// Remaining countdown (seconds if `flags & 4 != 0`, frames if `flags & 4 == 0`) at save time.
    pub remaining: f64,
    /// Original countdown passed to `AuxTimerStart`.
    pub countdown: f64,
    /// Original flags passed to `AuxTimerStart` (default `7`: bit `4` selects seconds vs frames).
    #[serde(default = "default_aux_timer_flags")]
    pub flags: u32,
    /// Whether `AuxTimerPaused` was active at save time.
    #[serde(default)]
    pub paused: bool,
    /// Originating plugin (lower case) for `ClearShowoffSavedData`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin: String,
}

impl AuxTimer {
    /// Remaining countdown (seconds or frames) at clock value `now`.
    pub fn left(&self, now: f64) -> f64 {
        if self.paused {
            self.remaining
        } else {
            (self.remaining - (now - self.started_at)).max(0.0)
        }
    }
}

/// Whether a ShowOff aux timer name is save-persistent (savebaked): plain private
/// (`"name"`) and `_`-prefixed public (`"_name"`) timers are saved with the game, while
/// `*`-prefixed temporary timers (`"*name"`, `"*_name"`) are not saved [documented: GECK
/// Wiki `AuxTimerStart` (ShowOff 1.55, <https://geckwiki.com/index.php?title=AuxTimerStart>)
/// and `Auxiliary Variables` (<https://geckwiki.com/index.php?title=Auxiliary_Variables>),
/// where `*`-prefixed temporary names do not save with the game; no ShowOff DLL or source
/// consulted].
pub fn is_persistent_aux_timer(name: &str) -> bool {
    !name.starts_with('*')
}

impl Game<'_> {
    /// GetActorVelocity's followed actors move on (`Game::tick`).
    pub fn track_velocity(&mut self) {
        let dt = self.time - self.jip2.velocity_time;
        self.jip2.velocity_time = self.time;
        if self.jip2.velocity.is_empty() || dt <= 0.0 {
            return;
        }
        let actors: Vec<FormId> = self.jip2.velocity.keys().copied().collect();
        for a in actors {
            let Some((p, _)) = self.ref_pos_rot(a) else { continue };
            if let Some((last, v)) = self.jip2.velocity.get_mut(&a) {
                *v = [0, 1, 2].map(|i| ((p[i] - last[i]) as f64 / dt) as f32);
                *last = p;
            }
        }
    }

    /// Snapshot all live, save-persistent ShowOff aux timers (`!name.starts_with('*')`)
    /// with positive remaining time/frames, sorted deterministically by `(owner, name)`
    /// [documented: GECK wiki `AuxTimerStart` / `Auxiliary Variables`; design: remaining
    /// countdown is evaluated against the live clock at snapshot time and expired timers
    /// (`left <= 0`) are omitted].
    pub fn saved_aux_timers(&self) -> Vec<SavedAuxTimer> {
        let time_now = self.time;
        let frame_now = self.jip2.aux_timer_frames as f64;
        let mut out: Vec<SavedAuxTimer> = self
            .jip2
            .timers
            .iter()
            .filter_map(|(k, t)| {
                if !is_persistent_aux_timer(&k.1) {
                    return None;
                }
                let now = if t.in_frames { frame_now } else { time_now };
                let remaining = t.left(now);
                if !remaining.is_finite() || remaining <= 0.0 {
                    return None;
                }
                let countdown = if t.countdown.is_finite() { t.countdown.max(remaining) } else { remaining };
                let default_flags = if t.in_frames { 0 } else { default_aux_timer_flags() };
                let flags = self.showoff.countdowns.get(k).map_or(default_flags, |c| c.1);
                let plugin = self.showoff.timer_mods.get(k).cloned().unwrap_or_default();
                Some(SavedAuxTimer {
                    owner: k.0,
                    name: k.1.clone(),
                    remaining,
                    countdown,
                    flags,
                    paused: t.paused,
                    plugin,
                })
            })
            .collect();
        out.sort_by(|a, b| (a.owner, &a.name).cmp(&(b.owner, &b.name)));
        out
    }

    /// Restore saved ShowOff aux timers from `GameSnapshot::aux_timers`, clearing any
    /// prior in-memory timers and re-anchoring each restored timer to `self.time` (seconds)
    /// or `self.jip2.aux_timer_frames` (frames) [design].
    pub fn restore_aux_timers(&mut self, saved: &[SavedAuxTimer]) {
        self.jip2.timers.clear();
        self.showoff.countdowns.clear();
        self.showoff.timer_mods.clear();
        let time_now = self.time;
        let frame_now = self.jip2.aux_timer_frames as f64;
        for s in saved {
            let name = s.name.to_ascii_lowercase();
            if !is_persistent_aux_timer(&name) || !s.remaining.is_finite() || s.remaining <= 0.0 {
                continue;
            }
            let in_frames = s.flags & 4 == 0;
            let countdown = if s.countdown.is_finite() { s.countdown.max(s.remaining) } else { s.remaining };
            let key = (s.owner, name);
            self.jip2.timers.insert(
                key.clone(),
                AuxTimer {
                    remaining: s.remaining,
                    countdown,
                    started_at: if in_frames { frame_now } else { time_now },
                    paused: s.paused,
                    in_frames,
                },
            );
            self.showoff.countdowns.insert(key.clone(), (countdown, s.flags));
            if !s.plugin.is_empty() {
                self.showoff.timer_mods.insert(key, s.plugin.to_ascii_lowercase());
            } else {
                self.showoff.timer_mods.remove(&key);
            }
        }
    }
}
