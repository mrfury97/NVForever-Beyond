//! The player's controls beyond walking and looking, on the game's bindings
//! ([`crate::bindings`]; docs/design/player-body.md §1.2):
//!
//! - Crouch/Sneak (Left Ctrl) toggles sneaking.
//! - Ready Item (R): with the weapon away, draws it; with it out, a tap reloads and a hold
//!   of [`HOLSTER_HOLD`] puts it away [hypothesis: the game's tap/hold split]. Reloading
//!   is `crate::combat`'s.
//! - Lower Weapon (H, NVForever's own) lowers the drawn weapon or raises it again
//!   ([`PlayerControl::lowered`]) [design: the owner 2026-10-26 asked for it on Ready
//!   Item tapped twice; 2026-10-27 moved to its own key, since waiting for a second tap
//!   held every reload back].
//! - Use (left mouse) attacks while held ([`PlayerControl::trigger`], `crate::combat`);
//!   with the weapon away it draws it first [hypothesis].
//! - Ammo Swap (hotkey 2) asks `crate::combat` for the next carried ammo type; the
//!   hotkeys 1 to 8 are the weapon wheel's (`crate::weapon_wheel`, which sets
//!   [`PlayerControl::ammo_swap`] on a tap of 2).
//! - Block (right mouse, Left Alt), held: guns aim down the sights, fists and melee
//!   weapons block.
//! - Always Run (Caps Lock) toggles running as the default (on by default:
//!   `bAlwaysRunByDefault=1`); Run (Left Shift) held does the other; Auto Move (Q) walks
//!   forward until Forward or Back is pressed (player.rs).
//! - Sprint (no key until the player binds one; Run keeps Left Shift), NVForever's own, only with its NVF Features switch
//!   on: read here into [`PlayerControl::sprint_held`] for the feature (`crate::stance`, the
//!   contract).
//! - Toggle POV (F, middle mouse): a tap switches first and third person even while looking.
//!   After a short hold, mouse movement circles the camera around the player without turning them
//!   ([`Orbit`]; from first person the view goes to third person meanwhile), and when it
//!   is let go the camera swings back behind and the view stays third person [hypothesis:
//!   the game's hold-POV camera; design: the owner 2026-10-19, replacing playtest list 5
//!   item 23's return to first person].
//!   The mouse wheel zooms the third-person camera.
//!   On a controller, Toggle POV held with the right stick pushed forward or back zooms it
//!   instead, on to first person at the near end, and letting go switches nothing
//!   ([`stick_zoom`]; docs/design/controller.md, #8014).
//! - Detached camera (the settings page's Gameplay › Camera switch, off by default): 360-degree
//!   movement in third person. The mouse turns the camera around the player, not the player,
//!   and the player turns to run the way they are pushed, seen from the camera, playing the
//!   forward clips ([`detach_camera`]) [design: the owner 2026-10-27, "360 movement in third
//!   person with your weapon holstered"; 2026-12-07, #6536, its rows; not in the original].
//!   With the weapon out (unless its experimental row says otherwise), aiming, or a posture
//!   its sneaking row leaves out, the player turns to where the camera looks and the camera
//!   is behind them again; a special idle pauses the turning ([`free_mode`]). Firing (Use
//!   held with the weapon out: shots, melee swings, throws) does so too, while the trigger is
//!   held and for [`FIRE_HOLD`] seconds after, so the shot goes where the crosshair points
//!   [design: owner 2026-12-16, #8374].
//! - VATS (V) is VATS mode's (`crate::vats_mode`, docs/design/vats-mode.md), which also
//!   takes Use, Block and Activate while it is on.
//! - Grab (Z) held picks up what is under the crosshair and carries it (`crate::grab`,
//!   docs/spec-notes/grab.md).
//! - Quick Save (F5) and Quick Load (F9) are `crate::save`'s. A control bound but not built
//!   would go in [`NOT_BUILT`], which says so on screen when it is pressed; none is now.
//! - While the weapon wheel holds the input ([`PlayerControl::wheel`]) Use and Block are
//!   not the game's.
//! - Scripts turn groups of controls off and on (`DisablePlayerControls`,
//!   `EnablePlayerControls`): [`ControlLocks`], applied to every frame's requests by
//!   [`enforce_locks`].
//!
//! This module holds the requests; what they look like is the player body's job
//! (nvforever `player_body.rs`), which also writes the eye it sees from into
//! [`crate::player::Player::body_eye`]. The camera ([`place_camera`]) sits at that eye in
//! first person, and behind the shoulder in third person, pulled in where collision is in
//! the way. With the settings page's Holstered camera spot on, the shoulder is a spot of
//! its own while the weapon is away ([`HolsteredCamera`]).

use crate::activate::HudMessage;
use crate::bindings::{Bindings, Control, ControlInput};
use crate::phys::PhysState;
use crate::player::{MoveIntent, Player};
use crate::sim::SimState;
use crate::{space, PlayState, PlayerCamera};
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use fnv_phys::Filter;
use std::time::Duration;

/// [design: #5368] Separate taps from holds on the shared keyboard/mouse binding.
/// The original hold-POV threshold is uncaptured [hypothesis: docs/spec-notes/controls.md].
const ORBIT_HOLD: Duration = Duration::from_millis(250);

/// First- or third-person view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pov {
    #[default]
    First,
    Third,
}

/// The camera circling the player while Toggle POV is held: angles added to the view's
/// heading and pitch for the camera only.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    /// Toggle POV is down.
    pub held: bool,
    /// Look input circled the camera (so letting go does not switch the view).
    pub moved: bool,
    /// The shared keyboard/mouse press is still waiting to accept orbit input.
    pub(crate) look_after: Option<Duration>,
    /// The camera is detached ([`detach_camera`]): `yaw` is where it looks off the
    /// player's heading, and it does not swing back.
    pub free: bool,
    /// On a controller, this hold's right stick zooms the third-person camera instead of
    /// circling it ([`stick_zoom`]), so letting go does not switch the view either
    /// [design: #8014].
    pub zooming: bool,
}

impl Orbit {
    /// Whether the camera is off its place behind the player (circling, or swinging back).
    pub fn active(&self) -> bool {
        (self.held && self.moved) || self.yaw.abs() + self.pitch.abs() > 1e-3
    }

    /// Toggle POV let go after circling: the camera swings back behind the player, and a
    /// view that was first person stays third person (the owner 2026-10-19, replacing
    /// playtest list 5 item 23's return to first person) [design: the original's hold-POV
    /// camera is not captured].
    pub fn released(self) -> Orbit {
        Orbit { held: false, look_after: None, zooming: false, ..self }
    }

    pub(crate) fn looks_around_player(&self) -> bool {
        self.held && self.look_after.is_none()
    }
}

/// The camera in front of the player looking back at them, while the character creator
/// is open (`crate::creator`) [design, docs/spec-notes/character-creator.md §5].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Portrait {
    /// Turned about the player from straight in front of them, radians.
    pub yaw: f32,
    /// From the point looked at, game units.
    pub distance: f32,
    /// The point looked at, this far under the eye, game units.
    pub drop: f32,
    /// Looking down (positive) or up, radians.
    pub pitch: f32,
    /// The camera stepped this far to its left, game units (to its right when negative,
    /// so the player stands left of the picture's middle, clear of the creator's panel).
    pub shift: f32,
}

impl Portrait {
    /// Where the camera stands and the heading and pitch it looks with, for a player
    /// whose eye is at `eye` and who faces `heading`.
    pub fn spot(&self, eye: [f32; 3], heading: f32) -> ([f32; 3], f32, f32) {
        let target = [eye[0], eye[1], eye[2] - self.drop];
        let out = space::look_dir(heading + self.yaw, self.pitch);
        let look = heading + self.yaw + std::f32::consts::PI;
        // The camera's right, level: (cos h, −sin h) for the heading it looks with.
        let (s, c) = look.sin_cos();
        let at = [target[0] + out[0] * self.distance - c * self.shift, target[1] + out[1] * self.distance + s * self.shift, target[2] + out[2] * self.distance];
        (at, look, -self.pitch)
    }
}

/// What the player asks of their character besides moving.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct PlayerControl {
    /// Crouched (sneaking).
    pub sneak: bool,
    /// Wants the weapon out (fists without one).
    pub weapon_out: bool,
    /// Ready Item or Holster Weapon accepted a holster this frame. Script and lock
    /// changes to weapon_out do not create this action.
    pub holstered_by_input: bool,
    /// Block held: aiming down the sights, or blocking. With Aim down sights on Toggle
    /// ([`AimMode`]) and a gun out, a press switches it on and the next off.
    pub aiming: bool,
    /// The toggled aim is on ([`AimMode::Toggle`], [`aim_step`]).
    pub aim_latched: bool,
    /// Block was held last frame (a toggle switches on a new press only). Set when the aim
    /// is dropped ([`Self::drop_aim`]), so a Block still held from before counts as no press.
    pub aim_held: bool,
    /// Running is the default (Always Run).
    pub always_run: bool,
    /// Walking forward on its own (Auto Move).
    pub auto_move: bool,
    pub pov: Pov,
    /// Third-person camera distance behind the pivot, game units.
    pub distance: f32,
    pub orbit: Orbit,
    /// How long Ready Item has been held with the weapon out (a hold holsters).
    pub ready_held: Option<f32>,
    /// A Ready Item tap waiting [`DOUBLE_TAP`] for a second one (the player's Double-Tap
    /// Reload Changes Ammo tweak): seconds since it.
    pub reload_wait: Option<f32>,
    /// Use held with the weapon out (the trigger; `crate::combat` reads it).
    pub trigger: bool,
    /// The VATS mode or a kill camera struck a held [`Self::trigger`] this frame
    /// ([`Self::suspend_trigger`]): a Use still held when they give the controls back fires
    /// without a new press, so an automatic weapon keeps firing (#9034) [design: the
    /// player's report; the original's behaviour is not captured].
    pub trigger_suspended: bool,
    /// A reload was asked for (Ready Item tapped with the weapon out); `crate::combat`
    /// clears it.
    pub reload: bool,
    /// The player lowered the weapon by hand (Lower Weapon): it stays down until Lower
    /// Weapon again, a reload, aiming, the trigger or putting it away (the first-person pose
    /// is `nvforever`'s `weapon_lower.rs`).
    pub lowered: bool,
    /// Ammo Swap pressed; `crate::combat` clears it.
    pub ammo_swap: bool,
    /// The weapon wheel has the mouse and the attack keys (`crate::weapon_wheel`).
    pub wheel: bool,
    /// The Sprint control is held with Sprint on (`crate::stance`; the Sprint feature reads
    /// it). Struck by the movement lock.
    pub sprint_held: bool,
    /// The third-person camera's line through the crosshair, set by [`place_camera`]
    /// each frame; `None` in first person and while the camera circles. Activation and
    /// the player's shots aim along it ([`Crosshair::ray`]).
    pub crosshair: Option<Crosshair>,
    /// The character creator's camera, while it is open.
    pub portrait: Option<Portrait>,
    /// A kill camera has the view (`crate::kill_cam`): it counts as a third-person view,
    /// so the body is drawn and the first-person arms are not.
    pub cinematic: bool,
    /// A minigame's camera has the view (the slot machine's, nvforever `slots_view.rs`):
    /// counted as a third-person view, as [`Self::cinematic`] is.
    pub scene_cam: bool,
    /// A conversation's close-up from third person (`crate::dialogue_zoom`): how far the
    /// camera has travelled from its place behind the player to the first-person eye, 0 to 1.
    /// [`Self::pov`] stays the player's own.
    pub talk_camera: f32,
    /// A conversation's free camera stands clear of the eye (`crate::dialogue_orbit`, #6623):
    /// counted as a third-person view, so the player's body is drawn. [`Self::pov`] stays
    /// the player's own, and [`place_camera`] places the close-up under it as before.
    pub talk_orbit: bool,
}

impl Default for PlayerControl {
    fn default() -> Self {
        PlayerControl {
            sneak: false,
            weapon_out: false,
            holstered_by_input: false,
            aiming: false,
            aim_latched: false,
            aim_held: false,
            always_run: crate::bindings::ALWAYS_RUN_BY_DEFAULT,
            auto_move: false,
            pov: Pov::First,
            distance: DEFAULT_DISTANCE,
            orbit: Orbit::default(),
            ready_held: None,
            reload_wait: None,
            trigger: false,
            trigger_suspended: false,
            reload: false,
            lowered: false,
            ammo_swap: false,
            wheel: false,
            sprint_held: false,
            crosshair: None,
            portrait: None,
            cinematic: false,
            scene_cam: false,
            talk_camera: 0.0,
            talk_orbit: false,
        }
    }
}

impl PlayerControl {
    /// Drops the aim, a toggled one too; Block must be let go before a press toggles it
    /// again ([`aim_step`]).
    pub fn drop_aim(&mut self) {
        self.aiming = false;
        self.aim_latched = false;
        self.aim_held = true;
    }

    /// Cancel holds owned by the previous input device without performing their tap
    /// actions. Keep intentional toggles and the camera's angles [design, #2200].
    pub(crate) fn cancel_input_holds(&mut self) {
        self.orbit = self.orbit.released();
        self.orbit.moved = false;
        self.ready_held = None;
        self.holstered_by_input = false;
        self.reload_wait = None;
        self.drop_aim();
        self.trigger = false;
        self.trigger_suspended = false;
        self.sprint_held = false;
    }

    /// Holds the trigger back for a mode that has Use for itself (the VATS mode, a kill
    /// camera): it does not fire, but a Use held through is still the trigger when the mode
    /// gives the controls back ([`Self::trigger_suspended`], #9034).
    pub fn suspend_trigger(&mut self) {
        if self.trigger {
            self.trigger = false;
            self.trigger_suspended = true;
        }
    }

    /// Whether the player's own view is from outside (third person, or circling), whatever a
    /// conversation's close-up does with the camera.
    pub fn own_third_person(&self) -> bool {
        self.pov == Pov::Third || self.orbit.active()
    }

    /// Whether the camera shows the player from outside: the player's own view, unless a
    /// conversation's close-up has come so close that the body goes
    /// ([`TALK_CAMERA_CLOSE`]), or a camera that does (the creator's, a kill camera).
    pub fn third_person_view(&self) -> bool {
        self.portrait.is_some() || self.cinematic || self.scene_cam || self.talk_orbit || (self.own_third_person() && self.talk_camera < TALK_CAMERA_CLOSE)
    }

    /// The heading the view looks along for a player facing `heading`: turned by the
    /// orbit in third person (circling, or the detached camera), else the player's own.
    /// The compass follows it, so it shows where the camera looks [owner 2026-10-27].
    pub fn view_heading(&self, heading: f32) -> f32 {
        if self.third_person_view() && self.portrait.is_none() {
            (heading + self.orbit.yaw).rem_euclid(std::f32::consts::TAU)
        } else {
            heading
        }
    }
}

/// The third-person camera's view line: the crosshair sits in the middle of the view, so
/// what is under it lies along this line, not along the eye's (the camera is off to the
/// side, over the shoulder: playtest list 4, items 11 and 12).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crosshair {
    /// The camera, game space.
    pub camera: [f32; 3],
    /// The view direction (unit), game space.
    pub dir: [f32; 3],
    /// The pivot the camera was placed from, and where the camera's line passes it:
    /// right of it and up, level with it along the view (the shoulder offset, less what
    /// collision pulled in).
    pub pivot: [f32; 3],
    pub shoulder: [f32; 2],
}

impl Crosshair {
    /// The line of a camera placed at `camera`, looking along `heading` and `pitch`.
    pub fn placed(camera: [f32; 3], heading: f32, pitch: f32, pivot: [f32; 3]) -> Crosshair {
        let dir = space::look_dir(heading, pitch);
        let (s, c) = heading.sin_cos();
        let rel = [camera[0] - pivot[0], camera[1] - pivot[1], camera[2] - pivot[2]];
        let side = rel[0] * c - rel[1] * s;
        // Along the view to where the line is level with the pivot horizontally.
        let ahead = rel[0] * s + rel[1] * c;
        let level = dir[0] * s + dir[1] * c;
        let up = if level > 1e-3 { rel[2] - dir[2] * ahead / level } else { rel[2] };
        Crosshair { camera, dir, pivot, shoulder: [side, up] }
    }

    /// The ray under the crosshair, `(start, dir)`: from the point on the camera's line
    /// level with the eye (so nothing between the camera and the player is picked, and
    /// reaches stay measured from about the player), along the view.
    pub fn ray(this: Option<&Crosshair>, eye: [f32; 3], look: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let Some(c) = this else { return (eye, look) };
        let rel = [eye[0] - c.camera[0], eye[1] - c.camera[1], eye[2] - c.camera[2]];
        let t = (rel[0] * c.dir[0] + rel[1] * c.dir[1] + rel[2] * c.dir[2]).max(0.0);
        ([c.camera[0] + c.dir[0] * t, c.camera[1] + c.dir[1] * t, c.camera[2] + c.dir[2] * t], c.dir)
    }

    /// The direction from `eye` to the point under the crosshair, given where the
    /// crosshair ray first hits (`hit`, `None`: nothing within `reach`): what the
    /// player's shot follows, so it lands under the crosshair as in first person. The view
    /// direction itself when that point is not ahead of the eye.
    pub fn aim_from(eye: [f32; 3], start: [f32; 3], dir: [f32; 3], reach: f32, hit: Option<[f32; 3]>) -> [f32; 3] {
        let p = hit.unwrap_or([start[0] + dir[0] * reach, start[1] + dir[1] * reach, start[2] + dir[2] * reach]);
        let to = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
        let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
        // Under a hand's breadth ahead, or behind: keep the view's direction.
        if len < 1.0 || (to[0] * dir[0] + to[1] * dir[1] + to[2] * dir[2]) < 0.5 * len {
            return dir;
        }
        [to[0] / len, to[1] / len, to[2] / len]
    }

    /// The heading and pitch that put `point` under the crosshair: from `eye` in first
    /// person (`None`), else turned so the camera's line, offset by the shoulder from the
    /// pivot, passes through it (collision pulling the camera in is left out).
    pub fn aim_at(this: Option<&Crosshair>, eye: [f32; 3], point: [f32; 3]) -> (f32, f32) {
        let (from, side, up) = match this {
            Some(c) => (c.pivot, c.shoulder[0], c.shoulder[1]),
            None => (eye, 0.0, 0.0),
        };
        let (dx, dy, dz) = (point[0] - from[0], point[1] - from[1], point[2] - from[2]);
        let r = dx.hypot(dy).max(1e-3);
        let side = side.clamp(-0.99 * r, 0.99 * r);
        let heading = dx.atan2(dy) - (side / r).asin();
        let along = (r * r - side * side).sqrt();
        (heading, (dz - up).atan2(along))
    }
}

/// The control groups scripts have turned off with `DisablePlayerControls` and not yet
/// back on with `EnablePlayerControls` (docs/spec-notes/controls.md §5): the script
/// runtime's seven flags, copied here after each frame's scripts (`script::sync_locks`).
/// What each stops [documented: GECK wiki DisablePlayerControls, "Flag Definitions"]:
///
/// - `movement`: moving (and jumping, Auto Move [hypothesis]), activating world objects,
///   and the crosshair (`activate.rs`) and health (`combat.rs`) on the HUD.
/// - `pipboy`: opening the Pip-Boy (`menu.rs`).
/// - `fighting`: bringing up a weapon; a weapon that is out is put away.
/// - `pov`: third person; a third-person view goes back to first person.
/// - `looking`: turning the view (`player::mouse_look`).
/// - `rollover`: the prompt on world objects (`activate.rs`).
/// - `sneaking`: sneaking; a sneaking player stands up.
///
/// The keys are still read; [`enforce_locks`] strikes what is locked from the frame's
/// requests, so test aids that press controls are held like the keys.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ControlLocks {
    pub movement: bool,
    pub pipboy: bool,
    pub fighting: bool,
    pub pov: bool,
    pub looking: bool,
    pub rollover: bool,
    pub sneaking: bool,
}

/// The player's weapon, view and stance as they were when an activation idle (a drink)
/// began (#8933): unlike [`ControlLocks::apply`] for fighting, POV and sneaking, which
/// holster the weapon, force first person and stand the player up, the drink leaves weapon,
/// view and stance as they were while turning down requests to change them or act with the
/// weapon [observed: 2026-12-19, Fallout: New Vegas 1.4.0.525 (Steam), owner, first and
/// third person, crouched and standing, several weapon types].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrozenState {
    /// Whether the weapon was out when the drink began.
    pub weapon_out: bool,
    /// Whether the drawn weapon was lowered when the drink began (`PlayerControl::lowered`).
    pub lowered: bool,
    /// First- or third-person view when the drink began.
    pub pov: Pov,
    /// Whether the player was sneaking when the drink began: the toggle (`PlayerControl::sneak`).
    pub sneak: bool,
    /// The stance the player stood in (`MoveIntent::sneak`): with Sneak on hold the held key
    /// crouches over the toggle (`HeldSneakInput`), so the two can differ, and each is kept.
    pub intent_sneak: bool,
}

/// The kinds of request [`FrozenState::apply`] turns down, in its return array's order, for
/// [`enforce_locks`]'s edge log.
pub mod frozen_kind {
    pub const WEAPON: usize = 0;
    pub const VIEW: usize = 1;
    pub const SNEAKING: usize = 2;
    pub const NAMES: [&str; 3] = ["weapon", "view", "sneaking"];
}

impl FrozenState {
    /// Snapshot the player's weapon, view and stance as they stand now; without the frame's
    /// intent the stance is the toggle's.
    pub fn from_control(control: &PlayerControl, intent: Option<&MoveIntent>) -> FrozenState {
        FrozenState {
            weapon_out: control.weapon_out,
            lowered: control.lowered,
            pov: control.pov,
            sneak: control.sneak,
            intent_sneak: intent.map_or(control.sneak, |i| i.sneak),
        }
    }

    /// Hold weapon, view and stance at their captured values and strike the frame's
    /// fire, aim, reload, ammo-swap, ready-hold, holster and view-switch requests, skipping
    /// any group a script's [`ControlLocks`] already locks. Returns `[weapon, view,
    /// sneaking]` ([`frozen_kind`]) for what was reverted or struck this frame.
    pub fn apply(&self, intent: &mut MoveIntent, control: &mut PlayerControl, locks: &ControlLocks) -> [bool; 3] {
        let mut struck = [false; 3];
        // A double-tap reload pending from before the drink or a script's lock never fires
        // after it, whoever holds the weapon [design, #8933].
        let reload_pending = control.reload_wait.take().is_some();
        if !locks.fighting {
            let had_aim = control.aiming || control.aim_latched;
            let weapon_changed = control.weapon_out != self.weapon_out
                || control.lowered != self.lowered
                || control.trigger
                || had_aim
                || control.reload
                || reload_pending
                || control.ammo_swap
                || control.ready_held.is_some()
                || control.holstered_by_input;
            control.weapon_out = self.weapon_out;
            control.lowered = self.lowered;
            control.holstered_by_input = false;
            control.ready_held = None;
            (control.trigger, control.aiming, control.aim_latched, control.reload, control.ammo_swap) = (false, false, false, false, false);
            if had_aim {
                control.aim_held = true;
            }
            struck[frozen_kind::WEAPON] = weapon_changed;
        }
        if !locks.pov {
            let view_changed = control.pov != self.pov || control.orbit.held || control.orbit.zooming;
            control.pov = self.pov;
            if control.orbit.held || control.orbit.zooming {
                control.orbit = control.orbit.released();
                control.orbit.moved = false;
            }
            struck[frozen_kind::VIEW] = view_changed;
        }
        if !locks.sneaking {
            let sneak_changed = control.sneak != self.sneak || intent.sneak != self.intent_sneak;
            control.sneak = self.sneak;
            intent.sneak = self.intent_sneak;
            struck[frozen_kind::SNEAKING] = sneak_changed;
        }
        struck
    }
}

/// What the player's activation idle (a drink) holds this frame beside the scripts' own
/// (`nvforever` `idles.rs`, #8582, #8933):
/// - `added`: the [`ControlLocks`] groups it turned on that scripts had left off (movement,
///   looking, Pip-Boy), for `release_activate_idle` to turn off again, for refusals to name
///   the drink (`seamless::fade::lock_holder`), and so [`LockStats::held`] does not count
///   them;
/// - `frozen`: the weapon, view and stance captured when the drink began, held unchanged by
///   [`enforce_locks`] without holstering, switching to first person or standing up.
/// - `by`: what holds them, the drink or the Cannibal act (#9523), for the refusals.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IdleHold {
    pub added: Option<ControlLocks>,
    pub frozen: Option<FrozenState>,
    pub by: HeldBy,
}

/// What an [`IdleHold`] is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HeldBy {
    /// An activation idle: drinking from placeable water.
    #[default]
    Drink,
    /// Cannibal's Devour (`fnv_game::activate_choices`).
    Devour,
}

impl HeldBy {
    pub fn holder(self) -> crate::seamless::fade::LockHolder {
        match self {
            HeldBy::Drink => crate::seamless::fade::LockHolder::Drink,
            HeldBy::Devour => crate::seamless::fade::LockHolder::Devour,
        }
    }
}

/// Why an [`IdleHold`] turns something down, for the log.
pub fn idle_hold_why(hold: Option<&IdleHold>) -> &'static str {
    hold.map_or(HeldBy::Drink, |h| h.by).holder().why()
}

/// The player's own view while the Cannibal act shows them in third person (#9523,
/// `nvforever` `idles.rs`): it comes back when the act ends, and a save made meanwhile
/// keeps it. A load drops it: the save's view stands.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewBeforeAct(pub Option<Pov>);

/// Whether the player's drink or Cannibal act currently freezes weapon, view and stance (`IdleHold::frozen`).
pub fn drink_frozen(hold: Option<&IdleHold>) -> bool {
    hold.is_some_and(|h| h.frozen.is_some())
}

/// The groups' places in the functions' parameter lists (and in [`LockStats::held`]).
pub mod group {
    pub const MOVEMENT: usize = 0;
    pub const PIPBOY: usize = 1;
    pub const FIGHTING: usize = 2;
    pub const POV: usize = 3;
    pub const LOOKING: usize = 4;
    pub const ROLLOVER: usize = 5;
    pub const SNEAKING: usize = 6;
    pub const NAMES: [&str; 7] = ["movement", "Pip-Boy", "fighting", "POV", "looking", "rollover text", "sneaking"];
}

impl ControlLocks {
    /// Every group locked.
    pub const ALL: ControlLocks = ControlLocks { movement: true, pipboy: true, fighting: true, pov: true, looking: true, rollover: true, sneaking: true };

    /// From the runtime's flags, in the functions' parameter order: movement, Pip-Boy,
    /// fighting, POV, looking, rollover text, sneaking.
    pub fn from_flags(f: [bool; 7]) -> ControlLocks {
        let [movement, pipboy, fighting, pov, looking, rollover, sneaking] = f;
        ControlLocks { movement, pipboy, fighting, pov, looking, rollover, sneaking }
    }

    pub fn flags(&self) -> [bool; 7] {
        [self.movement, self.pipboy, self.fighting, self.pov, self.looking, self.rollover, self.sneaking]
    }

    pub fn any(&self) -> bool {
        *self != ControlLocks::default()
    }

    /// The locked groups by name, in parameter order.
    pub fn names(&self) -> Vec<&'static str> {
        self.flags().into_iter().zip(group::NAMES).filter(|(on, _)| *on).map(|(_, n)| n).collect()
    }

    /// Strike from the frame's requests what is locked; returns the groups (by
    /// [`group`] index) that had something to strike. Nothing comes back by itself when
    /// a group is enabled again: the weapon stays away, the view in first person and the
    /// player standing [hypothesis: not captured].
    pub fn apply(&self, intent: &mut MoveIntent, control: &mut PlayerControl) -> [bool; 7] {
        let mut struck = [false; 7];
        if self.movement {
            let before = (*intent, *control);
            (intent.forward, intent.right, intent.jump) = (0.0, 0.0, false);
            control.auto_move = false;
            control.sprint_held = false;
            struck[group::MOVEMENT] = (*intent, *control) != before;
        }
        if self.fighting {
            let before = *control;
            // Blocking and aiming go with the weapon [hypothesis].
            control.weapon_out = false;
            control.holstered_by_input = false;
            control.ready_held = None;
            (control.trigger, control.aiming, control.reload, control.ammo_swap) = (false, false, false, false);
            // A toggled aim does not come back when the controls do.
            control.aim_latched = false;
            struck[group::FIGHTING] = *control != before;
            control.aim_held = true;
        }
        if self.pov {
            let before = *control;
            // The circling camera is a view from outside too.
            control.pov = Pov::First;
            control.orbit = Orbit::default();
            struck[group::POV] = *control != before;
        }
        if self.sneaking {
            struck[group::SNEAKING] = control.sneak || intent.sneak;
            control.sneak = false;
            intent.sneak = false;
        }
        struck
    }
}

/// What the locks did, for the log line at exit.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LockStats {
    /// Times scripts changed which groups are off.
    pub changes: u32,
    /// Per group ([`group`] index): frames in which something the player asked for was
    /// struck (movement), or times a request was turned down (the others).
    pub held: [u32; 7],
}

impl LockStats {
    /// "movement 120, looking 2": the groups that held something back.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self.held.iter().zip(group::NAMES).filter(|(n, _)| **n > 0).map(|(n, name)| format!("{name} {n}")).collect();
        if parts.is_empty() {
            "nothing".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// After the frame's input (keys, mouse, test aids), before anything acts on it: what
/// scripts have locked is struck from it ([`ControlLocks::apply`]), and while an activation
/// idle (a drink) freezes weapon, view and stance ([`IdleHold::frozen`]), those are held as
/// they were when the drink began with one log line per turned-down kind on the rising edge
/// (#8933). A locked movement control does not get the player up from furniture either
/// [hypothesis]; groups added by a crossing or a drink are not counted in [`LockStats::held`].
#[allow(clippy::too_many_arguments)]
pub fn enforce_locks(
    locks: Res<ControlLocks>,
    crossing: Option<Res<crate::seamless::fade::Held>>,
    idle_hold: Option<Res<IdleHold>>,
    mut stats: ResMut<LockStats>,
    mut intent: ResMut<MoveIntent>,
    mut control: ResMut<PlayerControl>,
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    mut turned_down: Local<[bool; 3]>,
) {
    let frozen = idle_hold.as_deref().and_then(|h| h.frozen);
    if frozen.is_none() {
        *turned_down = [false; 3];
    }
    if !locks.any() && frozen.is_none() {
        return;
    }
    let (mut i, mut c) = (*intent, *control);
    let mut struck = if locks.any() { locks.apply(&mut i, &mut c) } else { [false; 7] };
    if locks.movement && seat.leave {
        seat.leave = false;
        struck[group::MOVEMENT] = true;
    }
    if struck != [false; 7] {
        for (k, (n, s)) in stats.held.iter_mut().zip(struck).enumerate() {
            if s && crate::seamless::fade::lock_holder(crossing.as_deref(), idle_hold.as_deref(), k) == crate::seamless::fade::LockHolder::Script {
                *n += 1;
            }
        }
    }
    if let Some(frozen) = frozen {
        let drink_struck = frozen.apply(&mut i, &mut c, &locks);
        for (k, s) in drink_struck.into_iter().enumerate() {
            if s && !turned_down[k] {
                info!("controls: {} turned down, {}", frozen_kind::NAMES[k], idle_hold_why(idle_hold.as_deref()));
            }
            turned_down[k] = s;
        }
    }
    intent.set_if_neq(i);
    control.set_if_neq(c);
}

/// At exit, when scripts ever changed the player's controls: how often, what is off now
/// and what was held back.
/// Tell the scripts the camera's view (IsPC1stPerson) and whether the player sneaks
/// (IsSneaking) every frame; movement is told by detection (`nvforever` `detection.rs`).
/// First JIP's ToggleFirstPerson and TogglePlayerSneaking take effect
/// (`fnv_extender::nvse_gaps`), and the scripted draws and holsters (`fnv_extender::nvse_hud`).
pub fn tell_scripts(mut control: ResMut<PlayerControl>, mut script: Option<ResMut<crate::script::ScriptState>>, mut held_sneak: Option<ResMut<HeldSneakInput>>) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let g = &mut rt.game;
    if let Some(first) = g.gaps.view_request.take() {
        control.pov = if first { Pov::First } else { Pov::Third };
    }
    if let Some(sneak) = g.gaps.sneak_request.take() {
        control.sneak = sneak;
        if let Some(held) = held_sneak.as_deref_mut() { held.record_base(sneak); }
    }
    // SetWeaponOut and HolsterWeapon on the player (`fnv_extender::nvse_hud`); an NPC's draw
    // follows the rule the engine draws by, which SetWeaponOut 1 holds.
    for (who, out) in std::mem::take(&mut g.hud.weapon_asks) {
        if who == fnv_sim::FormId::PLAYER_REF {
            control.weapon_out = out;
        }
    }
    if let Some(run) = g.gaps.always_run_request.take() {
        control.always_run = run;
    }
    g.gaps.always_run = control.always_run;
    // The player's own view: a conversation's close-up does not change what scripts see.
    g.set_first_person(!PlayerControl { talk_camera: 0.0, talk_orbit: false, ..*control }.third_person_view());
    let mut m = g.motion(fnv_sim::FormId::PLAYER_REF);
    if m.sneaking != control.sneak {
        m.sneaking = control.sneak;
        g.set_motion(fnv_sim::FormId::PLAYER_REF, m);
    }
}

pub fn report_locks(mut exit: MessageReader<AppExit>, locks: Res<ControlLocks>, stats: Res<LockStats>) {
    if exit.read().next().is_none() || stats.changes == 0 {
        return;
    }
    let off = locks.names();
    info!(
        "controls summary: scripts changed the player's controls {} times; disabled at exit: {}; held back: {}",
        stats.changes,
        if off.is_empty() { "none".to_string() } else { off.join(", ") },
        stats.summary()
    );
}

/// A conversation's close-up from third person: from this much of the camera's travel to
/// the eye the view counts as first person, so the body goes while the camera is still
/// behind the head, not through it [design].
pub const TALK_CAMERA_CLOSE: f32 = 0.85;
/// Under the player's Double-Tap Reload Changes Ammo tweak, a second Ready Item tap within
/// this many seconds swaps the ammo instead of reloading, seconds [design].
pub const DOUBLE_TAP: f32 = 0.3;
/// Holding Ready Item this long with the weapon out holsters it, seconds [hypothesis].
pub const HOLSTER_HOLD: f32 = 0.5;
/// The circling camera swings back behind the player with this time constant, seconds
/// [engineering choice].
pub const ORBIT_RETURN: f32 = 0.15;
/// Third-person distance range and default, game units [engineering choice].
pub const MIN_DISTANCE: f32 = 60.0;
pub const MAX_DISTANCE: f32 = 450.0;
pub const DEFAULT_DISTANCE: f32 = 170.0;
/// Third-person camera offset from the pivot, to the right and up (game units):
/// FalloutNV.esm's `fOverShoulderPosX` (40) and `fOverShoulderPosZ` (−10) [observed:
/// GMST values; hypothesis: their meaning, from the names], used when the plugins lack
/// them.
pub const DEFAULT_SHOULDER: [f32; 2] = [40.0, -10.0];
/// The holstered camera spot by default, right and up of the pivot as [`DEFAULT_SHOULDER`]
/// (game units): straight behind the player, as low as the drawn shoulder [design: owner
/// 2026-12-07, #6536].
pub const HOLSTERED_SHOULDER: [f32; 2] = [0.0, -10.0];
/// The aiming camera spot by default, right and up of the pivot as [`DEFAULT_SHOULDER`], and
/// how far behind it (game units; no farther than the wheel's distance): close behind the
/// right shoulder, looking past it, the head and shoulder large at the lower left and the
/// crosshair clear of them [design: owner 2026-12-08, #6536; chosen from screenshots aiming
/// the 10mm and 9mm pistols and the varmint rifle at a man 500 units (7 m) off in
/// Goodsprings, among 35-50 across, 0-10 up and 60-100 behind: 40/5/60 cut the rifle off at
/// the bottom, 45/10 pushed the head into the corner, 80 or more left the shoulder small].
pub const AIM_SHOULDER: [f32; 2] = [35.0, 5.0];
pub const AIM_DISTANCE: f32 = 70.0;
/// The spots' sliders: sideways, up, and the aiming spot's distance, from the first to the
/// second, game units in whole steps of [`SPOT_SLIDER_STEP`] [design].
pub const SPOT_X: (f32, f32) = (-60.0, 60.0);
pub const SPOT_Z: (f32, f32) = (-40.0, 40.0);
pub const AIM_DISTANCES: (f32, f32) = (40.0, 170.0);
pub const SPOT_SLIDER_STEP: f32 = 5.0;
/// The most the third-person camera's spot (its shoulder offset and distance) moves on its
/// way to another spot, game units per 1/60 s, so the move takes as long at any frame rate
/// [design: owner 2026-12-07, #6536].
pub const SHOULDER_STEP: f32 = 25.0;
/// How close the third-person camera may come to what is behind it, game units
/// [engineering choice].
pub(crate) const WALL_MARGIN: f32 = 8.0;

/// Speed while sneaking as a fraction of walking or running: `fMoveSneakMult`, 0.57 in
/// FalloutNV.esm (used when the plugins lack it) [observed: the player sneaking forward
/// at a run moved 197.7 units/s = 344 × 0.575, physics.md §6.3; hypothesis: the same
/// factor walking, backwards and sideways].
pub const DEFAULT_SNEAK_MULT: f32 = 0.57;

/// Game settings the controls use.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ControlSettings {
    pub sneak_mult: f32,
    /// Right and up offset of the third-person camera.
    pub shoulder: [f32; 2],
}

impl ControlSettings {
    pub fn from_settings(sneak: Option<f32>, x: Option<f32>, z: Option<f32>) -> ControlSettings {
        let ok = |v: Option<f32>| v.filter(|v| v.is_finite());
        ControlSettings {
            sneak_mult: ok(sneak).filter(|v| *v > 0.0).unwrap_or(DEFAULT_SNEAK_MULT),
            shoulder: [ok(x).unwrap_or(DEFAULT_SHOULDER[0]), ok(z).unwrap_or(DEFAULT_SHOULDER[1])],
        }
    }
}

/// The body that shows the player, written by the body each frame (nvforever), read by
/// the camera.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct BodyView {
    /// Third-person pivot (game space): above the body, following crouching.
    pub pivot: Option<[f32; 3]>,
}

impl BodyView {
    /// The drawn body's eye (the pivot is 5 above it, at the feet), for the character
    /// creator's camera.
    pub fn portrait_eye(&self) -> Option<[f32; 3]> {
        self.pivot.map(|p| [p[0], p[1], p[2] - 5.0])
    }
}

/// The holstered camera spot (the settings page's Gameplay › Camera rows, off by default):
/// on, in third person with the weapon away the camera sits at `spot` instead of the drawn
/// shoulder, moving between the two ([`ease_spot`]) as the weapon is drawn and put away
/// [design: owner 2026-12-07, #6536; not in the original].
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct HolsteredCamera {
    pub on: bool,
    /// Right and up of the pivot, game units, as [`ControlSettings::shoulder`].
    pub spot: [f32; 2],
}

impl Default for HolsteredCamera {
    fn default() -> Self {
        HolsteredCamera { on: false, spot: HOLSTERED_SHOULDER }
    }
}

/// The aiming camera spot (the settings page's Gameplay › Camera rows): on, in third person
/// with a gun drawn and the aim (Block) held, the camera comes in to `spot`, `distance` behind
/// (no farther than the wheel's distance), close behind the right shoulder, and goes back as
/// the aim is let go ([`ease_spot`]) [design: owner 2026-12-08, #6536, off by
/// default until the owner settles it; not in the original].
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct AimCamera {
    pub on: bool,
    /// Right and up of the pivot, game units, as [`ControlSettings::shoulder`].
    pub spot: [f32; 2],
    /// How far behind, game units.
    pub distance: f32,
}

impl Default for AimCamera {
    fn default() -> Self {
        AimCamera { on: false, spot: AIM_SHOULDER, distance: AIM_DISTANCE }
    }
}

/// Which spot the third-person camera is at, or on its way to ([`wanted_spot`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraSpot {
    Drawn,
    Holstered,
    Aiming,
}

impl CameraSpot {
    fn name(self) -> &'static str {
        match self {
            CameraSpot::Drawn => "drawn",
            CameraSpot::Holstered => "holstered",
            CameraSpot::Aiming => "aiming",
        }
    }
}

/// The spot the third-person camera goes to: its shoulder offset (right, up) and its
/// distance behind. The aiming spot while that is on and a gun is aimed (`gun_aimed`), never
/// farther than the wheel's `zoom`; else the holstered spot while that is on and the weapon
/// is away; else the `drawn` shoulder; both of those at the wheel's distance.
pub fn wanted_spot(drawn: [f32; 2], zoom: f32, holstered: Option<&HolsteredCamera>, aiming: Option<&AimCamera>, weapon_out: bool, gun_aimed: bool) -> (CameraSpot, [f32; 3]) {
    match (aiming.filter(|a| a.on && gun_aimed), holstered.filter(|h| h.on && !weapon_out)) {
        (Some(a), _) => (CameraSpot::Aiming, [a.spot[0], a.spot[1], zoom.min(a.distance)]),
        (None, Some(h)) => (CameraSpot::Holstered, [h.spot[0], h.spot[1], zoom]),
        (None, None) => (CameraSpot::Drawn, [drawn[0], drawn[1], zoom]),
    }
}

/// How many stops a spot's slider over `range` has, one each [`SPOT_SLIDER_STEP`].
pub fn spot_stops((lo, hi): (f32, f32)) -> usize {
    ((hi - lo) / SPOT_SLIDER_STEP).round() as usize + 1
}

/// The units a spot slider's part stands for over `range`.
pub fn spot_units(part: f32, range: (f32, f32)) -> f32 {
    stop_value(part, range.0, SPOT_SLIDER_STEP, spot_stops(range))
}

/// The spot slider's part for `units` over `range`, on the nearest stop.
pub fn spot_part(units: f32, range: (f32, f32)) -> f32 {
    stop_part(units, range.0, SPOT_SLIDER_STEP, spot_stops(range))
}

/// The value a slider of `stops` stops, `least` and on by `step` each, stands for at `part`.
pub(crate) fn stop_value(part: f32, least: f32, step: f32, stops: usize) -> f32 {
    least + step * crate::settings::choice_index(part, stops) as f32
}

/// The part of that slider for `value`, on the nearest stop.
pub(crate) fn stop_part(value: f32, least: f32, step: f32, stops: usize) -> f32 {
    crate::settings::choice_part(((value - least) / step).round().max(0.0) as usize, stops)
}

/// The camera's spot (shoulder offset right and up, distance behind) `dt` seconds on from
/// `now`, on its way to `want` in a straight line by at most [`SHOULDER_STEP`] units per
/// 1/60 s.
pub fn ease_spot(now: [f32; 3], want: [f32; 3], dt: f32) -> [f32; 3] {
    let d: [f32; 3] = std::array::from_fn(|i| want[i] - now[i]);
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let step = SHOULDER_STEP * 60.0 * dt;
    if len <= step {
        want
    } else {
        std::array::from_fn(|i| now[i] + d[i] / len * step)
    }
}

pub fn init_settings(mut commands: Commands, sim: Res<SimState>) {
    let f = |n: &str| sim.forms.setting_f32(n);
    let s = ControlSettings::from_settings(f("fMoveSneakMult"), f("fOverShoulderPosX"), f("fOverShoulderPosZ"));
    info!("player controls: the game's bindings; sneak speed × {:.2}, third-person shoulder offset {:?}", s.sneak_mult, s.shoulder);
    commands.insert_resource(s);
}

/// Optional momentary touch/controller sneak sources. Native toggle input stays
/// independent underneath it; no resource means the ordinary behavior is unchanged.
#[derive(Resource, Default, Debug)]
pub struct HeldSneakInput {
    pub active: bool,
    pub(crate) controller_active: bool,
    base: Option<bool>,
    applied: bool,
}
impl HeldSneakInput {
    fn base(&self, visible: bool) -> bool {
        // A changed value from a script/lock becomes the new base, rather than being
        // overwritten with the remembered state from before the touch hold.
        self.base.filter(|_| visible == self.applied).unwrap_or(visible)
    }
    pub(crate) fn effective(&self, visible: bool, permitted: bool) -> bool {
        self.base(visible) || (self.active && permitted) || self.controller_active
    }
    fn record_base(&mut self, value: bool) {
        // Explicit script requests matter even if they equal the visible held state.
        if self.base.is_some() { self.base = Some(value); self.applied = value; }
    }
    fn apply(&mut self, base: bool, permitted: bool) -> bool {
        let held = (self.active && permitted) || self.controller_active;
        self.base = held.then_some(base);
        self.applied = base || held;
        self.applied
    }
}

/// The controls that are bound but not built yet.
const NOT_BUILT: [Control; 0] = [];

type ControlContext<'w, 's> = (
    ResMut<'w, PlayerControl>, Option<ResMut<'w, HeldSneakInput>>,
    Option<Res<'w, crate::pad::TouchDeviceSwitch>>, Option<Res<'w, crate::controller_aim::Options>>,
    Option<Res<'w, crate::controller_aim::Gestures>>, Local<'s, bool>,
);

/// Aim down sights' row, the player's weapon and the weapon it had last frame (a swap drops a
/// toggled aim).
type AimContext<'w, 's> = (Option<Res<'w, AimMode>>, (Option<Res<'w, crate::combat::Combat>>, Local<'s, Option<fnv_sim::FormId>>));

/// Aim down sights: held, as the original, or toggled by a press (the settings page's
/// Gameplay › Camera row, `aim-down-sights`) [design: #5952, a player's request].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AimMode {
    #[default]
    Hold,
    Toggle,
}

impl AimMode {
    pub const ALL: [AimMode; 2] = [AimMode::Hold, AimMode::Toggle];

    /// As the page lists it.
    pub fn name(self) -> &'static str {
        match self {
            AimMode::Hold => "Hold",
            AimMode::Toggle => "Toggle",
        }
    }

    pub fn by_name(name: &str) -> Option<AimMode> {
        AimMode::ALL.into_iter().find(|m| m.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// One frame of the aim: (aiming, toggled aim on). `held`: Block is held now; `was_held`:
/// it was last frame ([`PlayerControl::aim_held`]); `latched`: the toggled aim was on.
/// Hold, and Toggle without a gun out (blocking with a melee weapon or the fists), aim while
/// Block is held, as before. Toggle with a gun: a new press switches the aim on, the next off;
/// it drops by itself while it cannot hold (`can_hold` false: the weapon away or swapped,
/// sprinting, the weapon wheel, V.A.T.S.). A menu, dialogue, the Pip-Boy, a load and the
/// player's controls taken drop it through [`PlayerControl::drop_aim`]. A reload keeps it, as a
/// held Block does (the sights come down for the reload and back up after).
pub fn aim_step(mode: AimMode, held: bool, was_held: bool, latched: bool, gun: bool, can_hold: bool) -> (bool, bool) {
    if mode == AimMode::Hold || !gun {
        return (held, false);
    }
    if !can_hold {
        return (false, false);
    }
    let on = latched ^ (held && !was_held);
    (on, on)
}

/// The real clock for input holds and the tweaks (`crate::tweaks`).
type HoldClock<'w> = (Option<Res<'w, Time<Real>>>, Option<Res<'w, crate::tweaks::TweakSettings>>);

/// Sprint's input (`crate::stance`, the contract): [`PlayerControl::sprint_held`] while the
/// Sprint control is held with Sprint on (on the key the player bound it to: none by default).
fn read_stance(input: &ControlInput, stance: Option<&crate::inertia::MovementInertia>, c: &mut PlayerControl) {
    c.sprint_held = stance.is_some_and(crate::inertia::MovementInertia::sprint_on) && input.pressed(Control::Sprint);
}

/// Toggles, holds, the third-person zoom; see the module notes.
#[allow(clippy::too_many_arguments)]
pub fn read_controls(
    input: ControlInput,
    time: Res<Time>,
    (real, tweaks): HoldClock,
    scroll: Res<AccumulatedMouseScroll>,
    state: Res<State<PlayState>>,
    (mut control, mut held_sneak, touch_switch, controller_options, controller_gestures, mut native_sneak_hold): ControlContext<'_, '_>,
    hud: Option<ResMut<HudMessage>>,
    switches: Option<Res<crate::script_switches::ScriptSwitches>>,
    stance: Option<Res<crate::inertia::MovementInertia>>,
    campfire: Option<Res<crate::campfire::SecondAction>>,
    weapon_wheel: Option<Res<crate::weapon_wheel::WeaponWheel>>,
    vats: Option<Res<crate::vats_mode::VatsMode>>,
    (phase3f, phase3g): (
        Option<Res<crate::codemod_p3f::Phase3fBridge>>,
        Option<Res<crate::codemod_p3g::Phase3gBridge>>,
    ),
    aim: AimContext<'_, '_>,
) {
    control.holstered_by_input = false;
    if let Some(held) = held_sneak.as_deref_mut() {
        control.sneak = held.base(control.sneak);
    }
    if *state.get() != PlayState::Playing
        || phase3f.as_deref().is_some_and(|b| b.has_modal_open())
        || phase3g.as_deref().is_some_and(|b| b.is_devtools_open())
    {
        if (cfg!(target_os = "android") || held_sneak.is_some()) && std::mem::take(&mut *native_sneak_hold) {
            control.sneak = false;
        }
        if let Some(held) = held_sneak.as_deref_mut() {
            held.controller_active = false;
            control.sneak = held.apply(control.sneak, false);
        }
        control.drop_aim();
        control.trigger = false;
        control.trigger_suspended = false;
        control.ready_held = None;
        control.reload_wait = None;
        control.orbit = control.orbit.released();
        control.sprint_held = false;
        return;
    }
    read_stance(&input, stance.as_deref(), &mut control);
    let mut message: Option<String> = None;
    let c = &mut *control;
    let was_out = c.weapon_out;
    let android_sneak_hold = cfg!(target_os = "android") || held_sneak.is_some();
    let controller_hold = android_sneak_hold && input.controller() && controller_options.as_deref().is_some_and(|o|o.hold_sneak);
    let sneak_pressed = if controller_hold { crate::bindings::keys_with_pad() && input.physical_pressed(Control::CrouchSneak) } else { input.pressed(Control::CrouchSneak) };
    let sneak_start = if controller_hold { crate::bindings::keys_with_pad() && input.physical_just_pressed(Control::CrouchSneak) } else { input.just_pressed(Control::CrouchSneak) };
    let sneak_end = if controller_hold { crate::bindings::keys_with_pad() && input.physical_just_released(Control::CrouchSneak) } else { input.just_released(Control::CrouchSneak) };
    let native_hold_mode = tweaks.as_ref().is_some_and(|t| t.hold_to_sneak);
    if *native_sneak_hold && (!native_hold_mode || !sneak_pressed) {
        c.sneak = false;
        *native_sneak_hold = false;
    }
    // Native hold affects only the restored base; virtual/controller holds apply below.
    if native_hold_mode {
        if sneak_start { *native_sneak_hold = true; }
        if sneak_pressed != c.sneak && (sneak_start || sneak_end) {
            c.sneak = sneak_pressed;
            info!("Crouch/Sneak held: sneaking {} asked", if c.sneak { "on" } else { "off" });
        }
    } else if sneak_start {
        c.sneak = !c.sneak;
        info!("Crouch/Sneak pressed: sneaking {} asked", if c.sneak { "on" } else { "off" });
    }
    if let Some(held) = held_sneak.as_deref_mut() {
        c.sneak = held.apply(c.sneak, input.virtual_action_allowed(Control::CrouchSneak)
            && touch_switch.as_deref().is_none_or(crate::pad::TouchDeviceSwitch::allows_actions));
    }
    if input.just_pressed(Control::AlwaysRun) {
        c.always_run = !c.always_run;
    }
    if input.just_pressed(Control::AutoMove) {
        c.auto_move = !c.auto_move;
    }
    // Ready Item: draw at once; with the weapon out, tap to reload, hold to holster.
    // Not while Quick Loot has the key (its full menu, `crate::quick_loot`), nor for a
    // press that lit a cold campfire (`crate::campfire`).
    if input.just_pressed(Control::ReadyItem) && !campfire.is_some_and(|c| c.took) && !crate::quick_loot::holds_input() {
        if c.weapon_out {
            c.ready_held = Some(0.0);
        } else if tweaks.as_ref().is_some_and(|t| t.ready_does_not_draw) {
            // The player's tweak: Ready Item does not draw [design: docs/design/tweaks.md].
            info!("Ready Item pressed: not drawn (tweak)");
        } else {
            c.weapon_out = true;
            info!("Ready Item pressed: the weapon drawn");
        }
    }
    if let Some(t) = c.ready_held.as_mut() {
        // The player's tweak times the hold on the real clock, not the slowed one [design: docs/design/tweaks.md].
        *t += match real.as_ref().filter(|_| tweaks.as_ref().is_some_and(|t| t.holster_real_time)) {
            Some(r) => r.delta_secs(),
            None => time.delta_secs(),
        };
        // With Holster Weapon on a controller binding of its own (the split holds,
        // `crate::bindings::SPLITS`), Ready Item's hold holsters nothing
        // [design: the split holds].
        if *t >= HOLSTER_HOLD && !input.bindings.split_moved(Control::HolsterWeapon) {
            c.holstered_by_input = c.weapon_out;
            c.weapon_out = false;
            c.ready_held = None;
            info!("Ready Item held: the weapon holstered");
        } else if input.just_released(Control::ReadyItem) || !input.pressed(Control::ReadyItem) {
            c.ready_held = None;
            c.lowered = false;
            // The player's tweak: a second tap within [`DOUBLE_TAP`] swaps the ammo, so a
            // tap waits for it before reloading [design: docs/design/tweaks.md].
            if tweaks.as_ref().is_some_and(|t| t.double_tap_ammo) {
                if c.reload_wait.take().is_some() {
                    c.ammo_swap = true;
                    info!("Ready Item tapped twice: ammo swap (tweak)");
                } else {
                    c.reload_wait = Some(0.0);
                }
            } else {
                c.reload = true;
            }
        }
    }
    if let Some(t) = c.reload_wait.as_mut() {
        *t += time.delta_secs();
        if *t >= DOUBLE_TAP && c.ready_held.is_none() {
            c.reload_wait = None;
            c.reload = true;
        }
    }
    // The Tweaks tab's Holster Weapon key [design: docs/design/tweaks.md].
    if input.just_pressed(Control::HolsterWeapon) && c.weapon_out {
        c.holstered_by_input = true;
        c.weapon_out = false;
        c.ready_held = None;
        info!("Holster Weapon pressed: the weapon holstered");
    }
    if input.just_pressed(Control::LowerWeapon) && c.weapon_out {
        c.lowered = !c.lowered;
        info!("Lower Weapon pressed: the weapon {}", if c.lowered { "lowered" } else { "raised" });
    }
    // Use draws the weapon when it is away; held with it out, it is the trigger. The
    // press that draws does not fire. A pending hotkey swap owns the holster until
    // the next weapon is equipped. Ready Item can still explicitly draw and cancel it.
    let swapping = weapon_wheel.as_deref().is_some_and(crate::weapon_wheel::WeaponWheel::swap_pending);
    // A trigger the VATS mode or a kill camera held back last frame is still latched
    // (#9034): held through, it fires when they let go of it.
    let latched = c.trigger || std::mem::take(&mut c.trigger_suspended);
    if input.kill_cam.as_ref().is_some_and(|k| k.active()) {
        // A playing kill camera hides Use from the frame (`ControlInput::held`): the latch
        // waits it out, and Use still held when it ends fires (#9034).
        c.trigger = false;
        c.trigger_suspended = latched;
    } else if c.wheel || swapping {
        c.trigger = false;
    } else if input.just_pressed(Control::Use) && !c.weapon_out {
        c.weapon_out = true;
        c.trigger = false;
    } else {
        c.trigger = c.weapon_out && input.pressed(Control::Use) && (latched || input.just_pressed(Control::Use));
    }
    for ctl in NOT_BUILT {
        if input.just_pressed(ctl) {
            message = Some(format!("{}: not available yet", Bindings::name(ctl)));
        }
    }
    let held = if input.controller() {
        // A genuine mouse/key hold remains native even when pad aim is a toggle.
        controller_gestures.as_deref().map_or_else(||input.pad_pressed(Control::Block),|g|g.aim_requested)
            || (crate::bindings::keys_with_pad() && input.physical_pressed(Control::Block))
    } else {input.pressed(Control::Block)} && !c.wheel;
    // Aim down sights, held or toggled (#5952). The port's own controller toggle
    // (`crate::controller_aim`) already toggles a controller's aim, so it is not toggled twice.
    let (aim_mode, (combat, mut aim_weapon)) = aim;
    let mode = match aim_mode.as_deref() {
        Some(m) if !(input.controller() && controller_gestures.is_some()) => *m,
        _ => AimMode::Hold,
    };
    let weapon = combat.as_deref().and_then(crate::combat::Combat::player_weapon);
    // The player's tweak "aiming draws the weapon" draws it below on this frame's aim, so a
    // weapon a new press of Block will draw counts as out: that press is the toggling press.
    // Only a new press: a weapon put away drops a toggled aim, it is not drawn again.
    let draws = held && !c.aim_held && !c.weapon_out && !swapping && tweaks.as_ref().is_some_and(|t| t.aiming_draws_weapon);
    let out = c.weapon_out || draws;
    let gun = out && weapon.is_some() && !combat.as_deref().is_some_and(crate::combat::Combat::player_weapon_blocks);
    // A weapon put in the hands from none (the fists, or the first frame) is no swap: there
    // was no gun's aim to drop.
    let before = std::mem::replace(&mut *aim_weapon, weapon);
    let swapped = before.is_some() && before != weapon;
    let can_hold = out && !swapping && !swapped && !c.sprint_held && !c.wheel && !vats.as_deref().is_some_and(crate::vats_mode::VatsMode::holds_input);
    let was_latched = c.aim_latched;
    (c.aiming, c.aim_latched) = aim_step(mode, held, c.aim_held, c.aim_latched, gun, can_hold);
    c.aim_held = held;
    if c.aim_latched != was_latched {
        info!("aim: toggled {}", if c.aim_latched { "on (a press)" } else if held { "off (a press)" } else { "off (it cannot hold)" });
    }
    // The player's tweak: aiming draws the weapon [design: docs/design/tweaks.md].
    if c.aiming && !c.weapon_out && !swapping && tweaks.as_ref().is_some_and(|t| t.aiming_draws_weapon) {
        c.weapon_out = true;
        info!("Block/aim held: the weapon drawn (tweak)");
    }
    if c.lowered && (c.aiming || c.trigger || !c.weapon_out) {
        c.lowered = false;
    }
    // Toggle POV: a tap switches the view. Once the shared keyboard/mouse hold is ready,
    // look input circles the camera (player::mouse_look). With Orbit Camera on a
    // controller binding of its own (`crate::bindings::SPLITS`), Toggle POV switches the
    // view as it is pressed and Orbit Camera's binding circles the camera while held
    // [design: the split holds].
    let orbit_split = input.bindings.split_moved(Control::OrbitCamera);
    let orbit_key = if orbit_split { Control::OrbitCamera } else { Control::TogglePov };
    if orbit_split && input.just_pressed(Control::TogglePov) {
        c.pov = match c.pov {
            Pov::First => Pov::Third,
            Pov::Third => Pov::First,
        };
    }
    let now = real.as_ref().map_or_else(|| time.elapsed(), |clock| clock.elapsed());
    if input.just_pressed(orbit_key) {
        c.orbit.held = true;
        c.orbit.moved = false;
        c.orbit.look_after = (!orbit_split && input.physical_just_pressed(orbit_key)).then(|| now + ORBIT_HOLD);
    }
    if c.orbit.look_after.is_some_and(|deadline| now >= deadline) {
        c.orbit.look_after = None;
    }
    // On a controller, Toggle View held with the right stick pushed forward or back zooms
    // the third-person camera as the mouse wheel does (#8014); a push to the side still
    // circles it. Only on Toggle View's own hold (not Orbit Camera's split binding, where
    // Toggle View switches the view as it is pressed).
    if c.orbit.held && !orbit_split && input.controller() && !c.orbit.moved {
        let v = crate::pad::stick(&input.pads, false);
        let allowed = switches.as_ref().is_none_or(|s| s.vanity_wheel)
            && !input.suppressed()
            && !input.hold.as_deref().is_some_and(|h| h.glance)
            && !crate::quick_loot::holds_input()
            && !vats.as_deref().is_some_and(|v| v.holds_view());
        if !c.orbit.zooming && allowed && stick_picks_zoom(v) {
            c.orbit.zooming = true;
            info!("Toggle View held: the right stick zooms the camera");
        }
        if c.orbit.zooming && allowed {
            // On the game clock, as the right stick's look turns (`crate::player::mouse_look`).
            let before = c.pov;
            (c.pov, c.distance) = stick_zoom(c.pov, c.distance, v.y, time.delta_secs());
            if c.pov != before {
                info!("view: {:?} (Toggle View held, the right stick zoomed)", c.pov);
            }
        }
    }
    if c.orbit.held && input.just_released(orbit_key) {
        let zoomed = c.orbit.zooming;
        c.orbit = c.orbit.released();
        if zoomed {
            // The stick zoomed: the view stays as the zoom left it.
        } else if c.orbit.moved {
            // The player's tweak puts a first-person view back [design: docs/design/tweaks.md].
            c.pov = crate::vanity::end_view(c.pov == Pov::First, tweaks.as_ref().is_some_and(|t| t.vanity_returns_first));
        } else if !orbit_split {
            c.pov = match c.pov {
                Pov::First => Pov::Third,
                Pov::Third => Pov::First,
            };
        }
    }
    // Not while a script turned the vanity wheel off (ToggleVanityWheel,
    // `crate::script_switches`).
    let wheel = switches.is_none_or(|s| s.vanity_wheel);
    // The player's tweak: the wheel moves the camera only with Toggle View held [design: docs/design/tweaks.md].
    let wheel = wheel && !(tweaks.as_ref().is_some_and(|t| t.camera_wheel_needs_pov) && !input.pressed(Control::TogglePov));
    if wheel && !input.wheel_consumed(scroll.delta.y) && c.third_person_view() && scroll.delta.y != 0.0 && !input.suppressed() && !input.hold.as_deref().is_some_and(|h| h.glance) && !crate::quick_loot::holds_input() && !vats.as_deref().is_some_and(|v| v.holds_view()) {
        c.distance = zoom(c.distance, scroll.delta.y);
    }
    // The player's tweak: drawing goes to first person, holstering to third [design: docs/design/tweaks.md].
    // Another accepted action can draw the weapon again on the same input frame.
    c.holstered_by_input &= !c.weapon_out;
    if c.weapon_out != was_out && tweaks.as_ref().is_some_and(|t| t.pov_follows_weapon) {
        c.pov = if c.weapon_out { Pov::First } else { Pov::Third };
        info!("view: {:?} with the weapon {} (tweak)", c.pov, if c.weapon_out { "drawn" } else { "holstered" });
    }
    if let Some(m) = message {
        info!("{m}");
        if let Some(mut h) = hud {
            h.show(m);
        }
    }
}

/// Third-person distance after a wheel motion (+ towards the player).
pub fn zoom(distance: f32, wheel: f32) -> f32 {
    (distance * 0.9f32.powf(wheel)).clamp(MIN_DISTANCE, MAX_DISTANCE)
}

/// The right stick's full push zooms as fast as this many mouse-wheel lines a second, so it
/// crosses from the farthest to the nearest third-person distance in about 2.4 s
/// [engineering choice: #8014 asks only for the wheel's zoom on the stick].
pub const STICK_ZOOM_LINES: f32 = 8.0;
/// How far the right stick must be pushed (past its dead zone, 0 to 1) before a Toggle View
/// hold decides whether it zooms or circles the camera [engineering choice: a stick at rest
/// can drift a little either way].
pub const STICK_PICK: f32 = 0.25;

/// Whether this right-stick push, Toggle View held on a controller, zooms (mostly forward or
/// back) rather than circles the camera (mostly to the side) [design: #8014].
pub fn stick_picks_zoom(stick: Vec2) -> bool {
    stick.length() >= STICK_PICK && stick.y.abs() > stick.x.abs()
}

/// One frame (`dt` seconds) of the right stick's zoom with Toggle View held: `push` forward
/// (+) brings the camera closer as the wheel does ([`zoom`]), and once it is as close as it
/// comes the view goes to first person; back (−) from first person comes out to the nearest
/// third-person distance, then farther out up to [`MAX_DISTANCE`] [design: #8014, "down to
/// first person at the end"]. Returns the view and the distance.
pub fn stick_zoom(pov: Pov, distance: f32, push: f32, dt: f32) -> (Pov, f32) {
    let lines = push * STICK_ZOOM_LINES * dt;
    match pov {
        Pov::First if lines < 0.0 => (Pov::Third, MIN_DISTANCE),
        Pov::First => (Pov::First, distance),
        Pov::Third if lines > 0.0 && distance <= MIN_DISTANCE => (Pov::First, MIN_DISTANCE),
        Pov::Third => (Pov::Third, zoom(distance, lines)),
    }
}

/// Where the third-person camera wants to be: from the pivot, offset right and up, then
/// back along the view by `distance` (game space).
pub fn third_person_spot(pivot: [f32; 3], heading: f32, pitch: f32, shoulder: [f32; 2], distance: f32) -> ([f32; 3], [f32; 3]) {
    let (s, c) = heading.sin_cos();
    let right = [c, -s, 0.0];
    let base = [pivot[0] + right[0] * shoulder[0], pivot[1] + right[1] * shoulder[0], pivot[2] + shoulder[1]];
    let d = space::look_dir(heading, pitch);
    (base, [base[0] - d[0] * distance, base[1] - d[1] * distance, base[2] - d[2] * distance])
}

/// The shoulder offset while circling: it fades to the centre as the camera turns away
/// from behind, so the camera keeps looking at the player [engineering choice].
pub fn orbit_shoulder(shoulder: [f32; 2], yaw: f32) -> [f32; 2] {
    let k = 1.0 - (yaw.abs() / 0.5).min(1.0);
    [shoulder[0] * k, shoulder[1]]
}

/// The detached camera's rows (Gameplay › Camera; module notes): the switch, and how the body
/// turns under it [design: the owner 2026-10-27; 2026-12-07, #6536, the rows of the 360-degree
/// movement it gives]. Not in the original.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct DetachedCamera {
    /// `detached-camera`: in third person the camera comes away from the player's back.
    pub on: bool,
    /// `detached-camera-sneak`: turning to the way the player sneaks.
    pub sneak: SneakTurn,
    /// `detached-camera-weapon-out`: turning to the way the player walks or runs standing with
    /// the weapon out (experimental: the weapon then points the way the body goes).
    pub weapon_out: bool,
    /// `detached-camera-idles`: no turning while a special idle plays on the player
    /// ([`special_idle`]).
    pub pause_for_idles: bool,
    /// `detached-camera-turn`: how briskly the body turns to the way it moves, as the share of
    /// the turn left made each [`SHARE_FPS`]th of a second ([`turn_rate`]).
    pub turn: f32,
    /// `detached-camera-face-turn`: as briskly it turns to face where the camera looks
    /// ([`FreeMode::Face`]), and to the camera's way on Auto Move.
    pub face_turn: f32,
}

impl Default for DetachedCamera {
    fn default() -> Self {
        DetachedCamera { on: false, sneak: SneakTurn::Full, weapon_out: false, pause_for_idles: true, turn: TRAVEL_SHARE, face_turn: FACE_SHARE }
    }
}

/// `detached-camera-sneak`'s choices [design: owner 2026-12-07, #6536: Full by default].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SneakTurn {
    /// Sneaking turns to the way it goes, the weapon out or away.
    Full,
    /// Only with the weapon away; with it out the body faces where the camera looks.
    WeaponAway,
    /// Sneaking faces where the camera looks.
    Off,
}

impl SneakTurn {
    pub const ALL: [SneakTurn; 3] = [SneakTurn::Full, SneakTurn::WeaponAway, SneakTurn::Off];

    /// As the page lists it.
    pub fn name(self) -> &'static str {
        match self {
            SneakTurn::Full => "Full",
            SneakTurn::WeaponAway => "Not with the weapon out",
            SneakTurn::Off => "Off",
        }
    }

    pub fn by_name(name: &str) -> Option<SneakTurn> {
        SneakTurn::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// The frame rate the turn rows' shares are counted at: a share is what is made of the turn
/// left in a 60th of a second, at any frame rate ([`turn_rate`]) [engineering choice: the
/// original's usual 60 frames a second; a share made each frame would turn faster at a higher
/// frame rate and slower at a lower one].
pub const SHARE_FPS: f32 = 60.0;
/// `detached-camera-turn`'s default: a tenth of the turn left each 60th of a second; an eighth
/// of a turn comes within 3 degrees in 0.44 s, a quarter turn in 0.57 s, a half turn in 0.7 s
/// [design: owner 2026-12-07, #6536: 0.1 a frame].
pub const TRAVEL_SHARE: f32 = 0.1;
/// `detached-camera-face-turn`'s default: a fifth each 60th of a second, a half turn within 3
/// degrees in 0.33 s [design: owner 2026-12-07, #6536: 0.2 a frame].
pub const FACE_SHARE: f32 = 0.2;
/// How long after the trigger is let go the detached camera keeps the body facing the
/// camera's way ([`fire_hold`]) [design: owner 2026-12-16, #8374: 2 s; not in the original].
pub const FIRE_HOLD: f32 = 2.0;
/// The turn rows' least share and their step [engineering choice: below a fiftieth the body
/// takes seconds to turn round].
pub const MIN_SHARE: f32 = 0.02;
pub const SHARE_STEP: f32 = 0.01;
/// How fast a turn may speed up, as a multiple of its rate squared: from rest a half turn is up
/// to the follower's pace in about a tenth of a second, a quarter turn in a twentieth, so it
/// eases in as well as out, at every speed the row gives; slowing down is the follower's alone
/// [engineering choice, after the owner 2026-10-27: a constant-rate turn "looks very slightly
/// unnatural"].
pub const FREE_TURN_EASE: f32 = 4.0;
/// The face turn is over within this of the camera's way, radians (half a degree): the rest is
/// made at once and the camera is behind the player again [engineering choice].
pub const FACE_DONE: f32 = 0.5 * std::f32::consts::PI / 180.0;

/// An angle in (−π, π].
pub fn wrap_angle(a: f32) -> f32 {
    std::f32::consts::PI - (std::f32::consts::PI - a).rem_euclid(std::f32::consts::TAU)
}

/// The rate, a second, of a turn that makes `share` of what is left of it each [`SHARE_FPS`]th
/// of a second, whatever the frame rate: infinite at 1 (at once).
pub fn turn_rate(share: f32) -> f32 {
    -SHARE_FPS * (1.0 - share.clamp(0.0, 1.0)).ln()
}

/// One frame (`dt` seconds) of a turn `off` radians short of where it goes, turning at `spin`
/// radians a second: how far it turns, never past `off`, and its new spin. It follows at
/// `rate` ([`turn_rate`]): each moment it closes the gap at `rate` times what is left. From
/// rest it first speeds up at no more than [`FREE_TURN_EASE`] times `rate` squared until it is
/// up to that pace; turning the other way starts from rest. Worked out exactly over the frame,
/// so the same turn comes out at any frame rate.
pub fn follow(off: f32, spin: f32, rate: f32, dt: f32) -> (f32, f32) {
    if rate.is_infinite() {
        return (off, 0.0);
    }
    let (sign, gap) = (off.signum(), off.abs());
    if rate.is_nan() || rate <= 0.0 || dt <= 0.0 || gap == 0.0 {
        return (0.0, 0.0);
    }
    let w = (spin * sign).max(0.0);
    let ease = FREE_TURN_EASE * rate * rate;
    let (mut left, mut follows) = (gap, dt);
    if w < rate * gap {
        // Speeding up meets the pace after `s`: w + ease s = rate (gap − w s − ease s² / 2),
        // solved without the cancellation of the textbook root.
        let (a, b, c) = (0.5 * rate * ease, ease + rate * w, rate * gap - w);
        let s = 2.0 * c / (b + (b * b + 4.0 * a * c).sqrt());
        if s >= dt {
            return (sign * (w * dt + 0.5 * ease * dt * dt).min(gap), sign * (w + ease * dt));
        }
        left -= w * s + 0.5 * ease * s * s;
        follows -= s;
    }
    left *= (-rate * follows).exp();
    (sign * (gap - left), sign * rate * left)
}

/// A turn of `off` (in (−π, π]) close to a half turn goes the way `spin` already turns, so it
/// does not dither at ±π.
fn half_turn_way(off: f32, spin: f32) -> f32 {
    if off.abs() > 0.95 * std::f32::consts::PI && off * spin < 0.0 {
        off + std::f32::consts::TAU.copysign(spin)
    } else {
        off
    }
}

/// One frame (`dt` seconds) of 360-degree movement: from the player's `heading`, the camera's
/// `yaw` off it, the pushed `forward`/`right` and the turn's `spin` (radians a second, carried
/// from frame to frame), the new heading (turned at `rate` towards the pushed way as the
/// camera sees it: [`follow`]), the yaw that keeps the camera where it was, how hard the player
/// is pushed straight ahead, and the new spin. Not pushed, nothing turns and the spin is lost.
pub fn steer(heading: f32, yaw: f32, forward: f32, right: f32, spin: f32, rate: f32, dt: f32) -> (f32, f32, f32, f32) {
    let push = forward.hypot(right).min(1.0);
    if push == 0.0 {
        return (heading, yaw, 0.0, 0.0);
    }
    let camera = heading + yaw;
    let off = half_turn_way(wrap_angle(camera + right.atan2(forward) - heading), spin);
    let (turn, spin) = follow(off, spin, rate, dt);
    let h = (heading + turn).rem_euclid(std::f32::consts::TAU);
    (h, wrap_angle(camera - h), push, spin)
}

/// One frame of turning the body to face where the camera looks ([`FreeMode::Face`]): the new
/// heading, the yaw that keeps the camera where it was, the new spin.
pub fn face(heading: f32, yaw: f32, spin: f32, rate: f32, dt: f32) -> (f32, f32, f32) {
    let (turn, spin) = follow(half_turn_way(wrap_angle(yaw), spin), spin, rate, dt);
    ((heading + turn).rem_euclid(std::f32::consts::TAU), wrap_angle(yaw - turn), spin)
}

/// The keys' `forward`/`right`, pushed as the camera sees them, for a body that faces `yaw` off
/// the camera's way: the same way on the ground, so the keys keep their meaning while the body
/// does not turn to them.
pub fn keys_for_body(forward: f32, right: f32, yaw: f32) -> (f32, f32) {
    let (s, c) = yaw.sin_cos();
    (forward * c - right * s, forward * s + right * c)
}

/// What the detached camera does with the player's body ([`FreeTurn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FreeMode {
    /// The camera is behind the player: not detached, or the face turn is over.
    #[default]
    Behind,
    /// 360-degree movement: the body turns to the way it is pushed and runs straight ahead.
    Travel,
    /// The body turns to face where the camera looks, the keys keeping their meaning; then
    /// the camera is behind it again.
    Face,
    /// A special idle plays: the body keeps its heading and moves the way the keys push, as
    /// the camera sees them.
    Paused,
}

/// What the detached camera does with the body while it applies: by the rows, the player's
/// posture and weapon, whether a special idle pauses it (`idle`, the row's switch already
/// taken into account) and whether the player fired lately (`fired`: [`fire_hold`] left)
/// [design: owner 2026-12-07, #6536: with the weapon out the body stays as the original has
/// it unless the experimental row is on; aiming faces the camera's way; owner 2026-12-16,
/// #8374: so does firing, for [`FIRE_HOLD`] after the last shot].
pub fn free_mode(settings: &DetachedCamera, c: &PlayerControl, idle: bool, fired: bool) -> FreeMode {
    if idle {
        return FreeMode::Paused;
    }
    let travels = if c.sneak {
        match settings.sneak {
            SneakTurn::Full => true,
            SneakTurn::WeaponAway => !c.weapon_out,
            SneakTurn::Off => false,
        }
    } else {
        !c.weapon_out || settings.weapon_out
    };
    if travels && !(c.weapon_out && (c.aiming || fired)) {
        FreeMode::Travel
    } else {
        FreeMode::Face
    }
}

/// One frame of the fire hold: the seconds left of it, from `left` last frame. Use held with
/// the weapon out ([`PlayerControl::trigger`]) fills it, every frame it is held, so a held
/// automatic counts from its last shot; let go, it runs down over [`FIRE_HOLD`] [design:
/// owner 2026-12-16, #8374: each new shot restarts the 2 s; melee swings and throws, which
/// the same trigger drives, count too].
pub fn fire_hold(left: f32, trigger: bool, dt: f32) -> f32 {
    if trigger { FIRE_HOLD } else { (left - dt).max(0.0) }
}

/// Whether a special idle plays on the player: what the game's IsIdlePlaying answers for them
/// (`fnv_game` `Game::idle_playing`, told by nvforever `idles.rs`: a script's PlayIdle, an
/// activation's such as drinking at a tap, a fidget).
fn special_idle(script: Option<&crate::script::ScriptState>) -> bool {
    script.and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.idle_playing(fnv_sim::FormId::PLAYER_REF).is_some())
}

/// What the detached camera does with the body this frame and the turn's spin, carried from
/// frame to frame ([`detach_camera`]); nvforever's player body reads [`FreeTurn::mode`].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct FreeTurn {
    pub mode: FreeMode,
    /// Radians a second.
    pub spin: f32,
    /// Seconds left of the fire hold ([`fire_hold`]).
    pub fired: f32,
}

/// What the detached camera did this run, for the exit summary ([`report_free_turn`], a smoke
/// check).
#[derive(Resource, Debug, Default)]
pub struct FreeTurnStats {
    /// Frames it applied, turning to travel: all, sneaking, the weapon out.
    travel: [u32; 3],
    /// Turning to face where the camera looks.
    face: u32,
    /// The camera behind the player: all, the weapon out.
    behind: [u32; 2],
    paused: u32,
    /// Moving, but for the face turns: how far the body faced off the camera's way at most,
    /// radians: all, sneaking, the weapon out.
    away: [f32; 3],
    /// The face turn under way: since when (seconds) and from how far off (radians).
    facing: Option<(f32, f32)>,
}

impl FreeTurnStats {
    fn count(&mut self, mode: FreeMode, c: &PlayerControl, moving: bool, yaw: f32) {
        let (sneak, out) = (u32::from(c.sneak), u32::from(c.weapon_out));
        match mode {
            FreeMode::Travel => {
                self.travel[0] += 1;
                self.travel[1] += sneak;
                self.travel[2] += out;
            }
            FreeMode::Face => self.face += 1,
            FreeMode::Behind => {
                self.behind[0] += 1;
                self.behind[1] += out;
            }
            FreeMode::Paused => self.paused += 1,
        }
        if moving && mode != FreeMode::Face {
            let off = wrap_angle(yaw).abs();
            for (most, counts) in self.away.iter_mut().zip([true, c.sneak, c.weapon_out]) {
                if counts {
                    *most = most.max(off);
                }
            }
        }
    }
}

/// The posture the log names with a change of what the detached camera does.
fn posture(c: &PlayerControl) -> String {
    let mut s = String::from(if c.sneak { "sneaking" } else { "standing" });
    s.push_str(if c.weapon_out { ", weapon out" } else { ", weapon away" });
    if c.aiming && c.weapon_out {
        s.push_str(", aiming");
    } else if c.trigger && c.weapon_out {
        s.push_str(", firing");
    }
    if c.auto_move {
        s.push_str(", Auto Move");
    }
    s
}

/// The camera detached or behind the player again; behind, the player faces where it looked.
fn set_free(orbit: &mut Orbit, player: &mut Player, free: bool) {
    orbit.free = free;
    if !free {
        player.heading = (player.heading + orbit.yaw).rem_euclid(std::f32::consts::TAU);
        player.pitch = (player.pitch + orbit.pitch).clamp(-crate::player::MAX_PITCH, crate::player::MAX_PITCH);
        (orbit.yaw, orbit.pitch) = (0.0, 0.0);
    }
    info!("third-person camera: {}", if free { "detached, the player turns to the way they move" } else { "behind the player again" });
}

/// The detached camera (module notes), after the frame's input and the locks. It applies in
/// third person with the player's own view not taken by anything else, and does with the body
/// what [`free_mode`] says: turning it to the way it moves, which plays the forward clips
/// whichever way that is, or to face where the camera looks before the camera goes behind it
/// again, or holding it while a special idle plays. Going off (first person, the switch) turns
/// the player to where the camera looked at once.
#[allow(clippy::too_many_arguments)]
pub fn detach_camera(
    time: Res<Time>,
    state: Res<State<PlayState>>,
    settings: Res<DetachedCamera>,
    seat: Res<crate::furniture::PlayerSeat>,
    driven: Option<Res<crate::player::ViewDriven>>,
    script: Option<Res<crate::script::ScriptState>>,
    mut control: ResMut<PlayerControl>,
    mut player: ResMut<Player>,
    mut intent: ResMut<MoveIntent>,
    mut turn: ResMut<FreeTurn>,
    mut stats: ResMut<FreeTurnStats>,
) {
    if *state.get() != PlayState::Playing {
        return;
    }
    let c = *control;
    let dt = time.delta_secs();
    let applies = settings.on && c.pov == Pov::Third && c.portrait.is_none() && !c.cinematic && seat.hold.is_none() && !driven.is_some_and(|d| d.0);
    // The hold ends with the weapon put away or the detached camera not applying: a quick
    // redraw or a return to third person starts without it.
    turn.fired = if applies && c.weapon_out { fire_hold(turn.fired, c.trigger, dt) } else { 0.0 };
    let want = if applies { free_mode(&settings, &c, settings.pause_for_idles && special_idle(script.as_deref()), turn.fired > 0.0) } else { FreeMode::Behind };
    // Detached while it turns to travel, and while a face turn or a pause began detached.
    let free = match want {
        FreeMode::Travel => true,
        FreeMode::Face | FreeMode::Paused => c.orbit.free,
        FreeMode::Behind => false,
    };
    if free != c.orbit.free {
        set_free(&mut control.orbit, &mut player, free);
    }
    let mode = if free { want } else { FreeMode::Behind };
    if mode != turn.mode {
        if turn.mode == FreeMode::Face {
            // Left before it finished: no turn to log.
            stats.facing = None;
        }
        match mode {
            FreeMode::Travel => info!("detached camera: 360-degree movement, the body turns to the way it moves ({})", posture(&c)),
            FreeMode::Face => {
                info!("detached camera: the body turns to face where the camera looks ({})", posture(&c));
                stats.facing = Some((time.elapsed_secs(), wrap_angle(control.orbit.yaw).abs()));
            }
            FreeMode::Paused => info!("detached camera: 360-degree movement paused while a special idle plays ({})", posture(&c)),
            FreeMode::Behind => {}
        }
        turn.mode = mode;
    }
    let moving = intent.forward != 0.0 || intent.right != 0.0;
    match mode {
        FreeMode::Behind => turn.spin = 0.0,
        FreeMode::Travel => {
            // Auto Move turns to the camera's way as briskly as facing it does.
            let share = if c.auto_move { settings.face_turn } else { settings.turn };
            let (heading, yaw, push, spin) = steer(player.heading, control.orbit.yaw, intent.forward, intent.right, turn.spin, turn_rate(share), dt);
            turn.spin = spin;
            if push > 0.0 {
                player.heading = heading;
                control.orbit.yaw = yaw;
                (intent.forward, intent.right) = (push, 0.0);
            }
        }
        FreeMode::Face => {
            let (heading, yaw, spin) = face(player.heading, control.orbit.yaw, turn.spin, turn_rate(settings.face_turn), dt);
            (player.heading, control.orbit.yaw, turn.spin) = (heading, yaw, spin);
            if yaw.abs() <= FACE_DONE {
                if let Some((since, from)) = stats.facing.take() {
                    info!("detached camera: the body faces the camera's way after {:.2} s (a turn of {:.0} degrees); the camera is behind it again", time.elapsed_secs() - since, from.to_degrees());
                }
                set_free(&mut control.orbit, &mut player, false);
                turn.mode = FreeMode::Behind;
                turn.spin = 0.0;
            } else {
                (intent.forward, intent.right) = keys_for_body(intent.forward, intent.right, yaw);
            }
        }
        FreeMode::Paused => {
            turn.spin = 0.0;
            (intent.forward, intent.right) = keys_for_body(intent.forward, intent.right, control.orbit.yaw);
        }
    }
    if applies {
        stats.count(turn.mode, &c, moving, control.orbit.yaw);
    }
}

/// The detached camera's exit summary (a smoke check), once it applied this run.
pub fn report_free_turn(mut exit: MessageReader<AppExit>, stats: Res<FreeTurnStats>) {
    let s = &*stats;
    if exit.read().next().is_none() || s.travel[0] + s.face + s.behind[0] + s.paused == 0 {
        return;
    }
    let [all, sneaking, out] = s.away.map(f32::to_degrees);
    info!(
        "detached camera summary: travel turns {} frames (sneaking {}, weapon out {}); face turns {} frames; camera behind {} frames (weapon out {}); paused {} frames; most off the camera's way while moving {all:.0} degrees (sneaking {sneaking:.0}, weapon out {out:.0})",
        s.travel[0], s.travel[1], s.travel[2], s.face, s.behind[0], s.behind[1], s.paused
    );
}

/// Take `detached-camera-sneak`'s choice by its name.
fn pick_sneak(w: &mut World, name: &str) -> bool {
    match SneakTurn::by_name(name) {
        Some(s) => {
            w.resource_mut::<DetachedCamera>().sneak = s;
            true
        }
        None => false,
    }
}

fn pick_aim_mode(w: &mut World, name: &str) -> bool {
    match AimMode::by_name(name) {
        Some(m) => {
            *w.resource_mut::<AimMode>() = m;
            true
        }
        None => false,
    }
}

/// Aim down sights' row (Gameplay › Camera, a list: Hold or Toggle) [design: #5952].
pub(crate) fn add_aim_mode(app: &mut App) {
    use crate::settings::{add_choice_list, ChoiceList, Setting};
    app.init_resource::<AimMode>();
    add_choice_list(
        app,
        Setting {
            key: "aim-down-sights",
            group: crate::pause::GROUP_MENUS,
            label: "Aim down sights",
            note: "Hold: aim while the Block control is held, as in the original. Toggle: with a gun out, a press aims and the next stops; blocking stays held.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList {
            names: |_| AimMode::ALL.iter().map(|m| m.name().to_string()).collect(),
            chosen: |w| w.resource::<AimMode>().name().to_string(),
            pick: pick_aim_mode,
            save: |w| w.resource::<AimMode>().name().to_string(),
            load: pick_aim_mode,
            ask_keep: false,
        },
    );
}

/// The detached camera's state, its rows in the page's order (the switch, then what applies
/// only with it on: `settings_layout::NEEDS`) and its exit summary.
pub(crate) fn add_detached_camera(app: &mut App) {
    use crate::settings::{add_choice_list, add_setting, ChoiceList, Setting, Slider};
    app.init_resource::<DetachedCamera>().init_resource::<FreeTurn>().init_resource::<FreeTurnStats>().add_systems(Last, report_free_turn);
    let group = crate::pause::GROUP_MENUS;
    let switch = |key: &'static str, label: &'static str, note: &'static str, get: fn(&World) -> bool, set: fn(&mut World, bool)| Setting { key, group, label, note, switches: "", get, set, slider: None };
    add_setting(
        app,
        switch(
            "detached-camera",
            "Detached third-person camera",
            "On: 360-degree movement in third person: the mouse turns the camera around you and you turn to run whichever way you push. Off: the camera stays behind you.",
            |w| w.resource::<DetachedCamera>().on,
            |w, on| w.resource_mut::<DetachedCamera>().on = on,
        ),
    );
    add_choice_list(
        app,
        switch(
            "detached-camera-sneak",
            "360 while sneaking",
            "Full: sneaking, you turn to the way you go, the weapon out or away. Not with the weapon out: only with it away. Off: you face where the camera looks.",
            |_| false,
            |_, _| {},
        ),
        ChoiceList {
            names: |_| SneakTurn::ALL.iter().map(|s| s.name().to_string()).collect(),
            chosen: |w| w.resource::<DetachedCamera>().sneak.name().to_string(),
            pick: pick_sneak,
            save: |w| w.resource::<DetachedCamera>().sneak.name().to_string(),
            load: pick_sneak,
            ask_keep: false,
        },
    );
    add_setting(
        app,
        switch(
            "detached-camera-weapon-out",
            "360 with the weapon out",
            "Experimental. On: weapon out, you run the way you push and face the camera's way to aim or fire. Off: you face where the camera looks.",
            |w| w.resource::<DetachedCamera>().weapon_out,
            |w, on| w.resource_mut::<DetachedCamera>().weapon_out = on,
        ),
    );
    add_setting(
        app,
        switch(
            "detached-camera-idles",
            "Pause 360 during special idles",
            "On: while an idle animation plays on you (drinking at a tap, a script's), you keep your facing and move as you push. Off: you turn to the way you move.",
            |w| w.resource::<DetachedCamera>().pause_for_idles,
            |w, on| w.resource_mut::<DetachedCamera>().pause_for_idles = on,
        ),
    );
    let share = |get: fn(&World) -> f32, set: fn(&mut World, f32)| Slider { get, set, min: MIN_SHARE, step: SHARE_STEP, shown: None };
    add_setting(
        app,
        Setting::slider(
            "detached-camera-turn",
            group,
            "Turn speed while moving",
            "How quickly you turn to the way you move: the share of the turn left made each 60th of a second, at any frame rate. 100% turns at once.",
            share(|w| w.resource::<DetachedCamera>().turn, |w, v| w.resource_mut::<DetachedCamera>().turn = v),
        ),
    );
    add_setting(
        app,
        Setting::slider(
            "detached-camera-face-turn",
            group,
            "Turn speed, weapon out or aiming",
            "How quickly you turn to face the camera's way as you draw your weapon, aim or use Auto Move: the share of the turn left made each 60th of a second.",
            share(|w| w.resource::<DetachedCamera>().face_turn, |w, v| w.resource_mut::<DetachedCamera>().face_turn = v),
        ),
    );
}

/// The camera: at the eye in first person; behind the shoulder in third person (turned by
/// the orbit while circling), in front of whatever collision lies between the pivot and
/// that spot. The shoulder and the distance are the aiming spot's with a gun aimed, the
/// holstered spot's with the weapon away, each while it is on ([`wanted_spot`]), eased
/// between them ([`ease_spot`]).
#[allow(clippy::too_many_arguments)]
pub fn place_camera(
    time: Res<Time>,
    player: Option<Res<Player>>,
    mut control: ResMut<PlayerControl>,
    settings: Option<Res<ControlSettings>>,
    (holstered, aiming): (Option<Res<HolsteredCamera>>, Option<Res<AimCamera>>),
    combat: Option<Res<crate::combat::Combat>>,
    body: Res<BodyView>,
    mut phys: ResMut<PhysState>,
    mut cams: Query<&mut Transform, With<PlayerCamera>>,
    mut told: Local<Option<bool>>,
    mut eased: Local<(Option<[f32; 3]>, Option<CameraSpot>)>,
    switches: Option<Res<crate::script_switches::ScriptSwitches>>,
    vanity: Option<Res<crate::vanity::Vanity>>,
    cam_layers: Option<Res<crate::codemod_p2b::CameraLayerState>>,
) {
    // Say which line the crosshair follows when it changes (smoke tests read it).
    let third = control.crosshair.is_some();
    if *told != Some(third) {
        *told = Some(third);
        match control.crosshair {
            Some(c) => info!("crosshair: the third-person camera's line (shoulder {:?})", c.shoulder),
            None => info!("crosshair: the eye's view"),
        }
    }
    if !control.orbit.held && !control.orbit.free {
        // Swing back behind the player.
        let k = (-time.delta_secs() / ORBIT_RETURN).exp();
        let o = &mut control.orbit;
        (o.yaw, o.pitch) = (o.yaw * k, o.pitch * k);
        if o.yaw.abs() + o.pitch.abs() < 1e-3 {
            (o.yaw, o.pitch) = (0.0, 0.0);
        }
    }
    // The spot: the drawn shoulder at the wheel's distance, the holstered spot with the
    // weapon away or the aiming spot with a gun aimed, eased between them in every view, so
    // a change of view finds the camera in place. Told when it reaches another spot.
    let drawn = settings.map_or(DEFAULT_SHOULDER, |s| s.shoulder);
    let zoom = crate::vanity::camera_distance(control.distance, vanity.as_deref());
    let gun_aimed = control.aiming && control.weapon_out && !combat.as_deref().is_some_and(crate::combat::Combat::player_weapon_blocks);
    let (spot, wanted) = wanted_spot(drawn, zoom, holstered.as_deref(), aiming.as_deref(), control.weapon_out, gun_aimed);
    let (at, arrived) = &mut *eased;
    let now = ease_spot(at.unwrap_or(wanted), wanted, time.delta_secs());
    if now == wanted && *arrived != Some(spot) {
        if arrived.is_some() {
            info!("camera: shoulder eased to {} ({:.0}, {:.0}), {:.0} behind", spot.name(), now[0], now[1], now[2]);
        }
        *arrived = Some(spot);
    }
    *at = Some(now);
    let (shoulder, distance) = ([now[0], now[1]], now[2]);
    let (Some(p), Ok(mut t)) = (player, cams.single_mut()) else { return };
    let eye = p.eye();
    control.crosshair = None;
    if let Some(portrait) = control.portrait {
        // No collision: the creator's room is the player's own space [design]. Aimed from
        // the drawn body's eye ([`BodyView::portrait_eye`]): the first-person eye can lag
        // where an idle put it (the opening's wake-up) while the body already stands.
        let (at, heading, pitch) = portrait.spot(body.portrait_eye().unwrap_or(eye), p.heading);
        t.translation = space::to_bevy(at);
        t.rotation = space::look_rotation(heading, pitch);
        return;
    }
    let pose_mod = cam_layers
        .as_deref()
        .filter(|cl| cl.has_pose_overrides())
        .map(|cl| cl.resolve_pose(control.distance));
    if let Some(op) = pose_mod.and_then(|pm| pm.override_pos) {
        // Full camera pose takeover (Photo Mode, Free-Cam, Bullet-Cam, CCTV, cutscenes):
        // places camera directly at `override_pos` and aims at `look_at` / `world_target`.
        t.translation = space::to_bevy(op);
        if let Some(target) = pose_mod.and_then(|pm| pm.look_at.or(pm.world_target)) {
            let look = [target[0] - op[0], target[1] - op[1], target[2] - op[2]];
            let hlen = look[0].hypot(look[1]);
            if hlen > 1e-3 || look[2].abs() > 1e-3 {
                t.rotation = space::look_rotation(look[0].atan2(look[1]), look[2].atan2(hlen));
            }
        } else {
            t.rotation = space::look_rotation(p.heading, p.pitch);
        }
        control.crosshair = None;
        return;
    }
    // The conversation's free camera starts from the close-up placed here, as if it were not
    // there (`crate::dialogue_orbit`).
    let third_view = PlayerControl { talk_orbit: false, ..*control }.third_person_view();
    // On its way to or from a conversation's close-up the camera is between the two places.
    let close = control.talk_camera;
    if !third_view && (close <= 0.0 || close >= 1.0) {
        let pitch = match pose_mod {
            Some(pm) => {
                let lo = pm.pitch_min_rad.unwrap_or(-crate::player::MAX_PITCH);
                let hi = pm.pitch_max_rad.unwrap_or(crate::player::MAX_PITCH);
                p.pitch.clamp(lo.min(hi), lo.max(hi))
            }
            None => p.pitch,
        };
        t.rotation = if pose_mod.is_none() {
            p.body_view.map_or_else(|| space::look_rotation(p.heading, p.pitch), space::view_rotation)
        } else {
            space::look_rotation(p.heading, pitch)
        };
        let mut cam_pos = eye;
        if let Some(pm) = pose_mod {
            if pm.local_offset != [0.0; 3] {
                let (s, c) = p.heading.sin_cos();
                let right = [c, -s, 0.0];
                let fwd = [s, c, 0.0];
                let want = [
                    eye[0] + right[0] * pm.local_offset[0] + fwd[0] * pm.local_offset[1],
                    eye[1] + right[1] * pm.local_offset[0] + fwd[1] * pm.local_offset[1],
                    eye[2] + pm.local_offset[2],
                ];
                let d = [want[0] - eye[0], want[1] - eye[1], want[2] - eye[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let collides = switches.as_deref().is_none_or(|sw| sw.camera_collision);
                if len > 1e-3 && collides {
                    let filter = Filter { exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()), ..Default::default() };
                    let reach = match phys.ray(eye, d, len + WALL_MARGIN, filter) {
                        Some(h) => (h.distance - WALL_MARGIN).max(0.0).min(len),
                        None => len,
                    };
                    cam_pos = [eye[0] + d[0] / len * reach, eye[1] + d[1] / len * reach, eye[2] + d[2] / len * reach];
                } else {
                    cam_pos = want;
                }
            }
            if let Some(wt) = pm.world_target {
                let look = [wt[0] - cam_pos[0], wt[1] - cam_pos[1], wt[2] - cam_pos[2]];
                let hlen = look[0].hypot(look[1]);
                if hlen > 1e-3 || look[2].abs() > 1e-3 {
                    t.rotation = space::look_rotation(look[0].atan2(look[1]), look[2].atan2(hlen));
                }
            }
        }
        t.translation = space::to_bevy(cam_pos);
        return;
    }
    let o = control.orbit;
    let heading = control.view_heading(p.heading);
    let (pitch_lo, pitch_hi) = match pose_mod {
        Some(pm) => {
            let lo = pm.pitch_min_rad.unwrap_or(-crate::player::MAX_PITCH);
            let hi = pm.pitch_max_rad.unwrap_or(crate::player::MAX_PITCH);
            (lo.min(hi), lo.max(hi))
        }
        None => (-crate::player::MAX_PITCH, crate::player::MAX_PITCH),
    };
    let pitch = (p.pitch + o.pitch).clamp(pitch_lo, pitch_hi);
    t.rotation = space::look_rotation(heading, pitch);
    // Detached, the camera keeps its shoulder wherever it looks.
    let shoulder = if o.free { shoulder } else { orbit_shoulder(shoulder, o.yaw) };
    let pivot = body.pivot.unwrap_or(eye);
    let eff_distance = match pose_mod {
        Some(pm) => {
            let mut d = pm.orbit_distance.unwrap_or(distance);
            if let Some(lo) = pm.orbit_distance_min {
                d = d.max(lo);
            }
            if let Some(hi) = pm.orbit_distance_max {
                d = d.min(hi);
            }
            d.clamp(MIN_DISTANCE, MAX_DISTANCE * 2.0)
        }
        None => distance,
    };
    let shoulder = match pose_mod {
        Some(pm) => [shoulder[0] + pm.local_offset[0], shoulder[1] + pm.local_offset[2]],
        None => shoulder,
    };
    let (base, mut want) = third_person_spot(pivot, heading, pitch, shoulder, eff_distance);
    if let Some(pm) = pose_mod {
        if pm.local_offset[1].abs() > 1e-4 {
            let d = space::look_dir(heading, pitch);
            want = [want[0] + d[0] * pm.local_offset[1], want[1] + d[1] * pm.local_offset[1], want[2] + d[2] * pm.local_offset[1]];
        }
    }
    // The camera is not pushed in by actors' hit volumes (combat C3).
    let filter = Filter { exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()), ..Default::default() };
    // From the pivot sideways to the shoulder, then back along the view.
    let mut from = pivot;
    let mut to = base;
    let mut out = base;
    for leg in 0..2 {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        // ToggleCameraCollision 0: the camera goes through walls (`crate::script_switches`).
        let collides = switches.as_deref().is_none_or(|s| s.camera_collision);
        if len > 1e-3 && collides {
            let reach = match phys.ray(from, d, len + WALL_MARGIN, filter.clone()) {
                Some(h) => (h.distance - WALL_MARGIN).max(0.0).min(len),
                None => len,
            };
            out = [from[0] + d[0] / len * reach, from[1] + d[1] / len * reach, from[2] + d[2] / len * reach];
            if reach < len {
                break;
            }
        }
        if leg == 0 {
            (from, to) = (out, want);
        }
    }
    for (o, e) in out.iter_mut().zip(eye) {
        *o += (e - *o) * close;
    }
    t.translation = space::to_bevy(out);
    if let Some(wt) = pose_mod.and_then(|pm| pm.world_target) {
        let look = [wt[0] - out[0], wt[1] - out[1], wt[2] - out[2]];
        let hlen = look[0].hypot(look[1]);
        if hlen > 1e-3 || look[2].abs() > 1e-3 {
            t.rotation = space::look_rotation(look[0].atan2(look[1]), look[2].atan2(hlen));
        }
    }
    // While circling, the camera does not look where the player does: aim from the eye.
    // Detached, what the player uses is what the camera looks at.
    if third_view && (!control.orbit.active() || control.orbit.free) {
        control.crosshair = Some(Crosshair::placed(out, heading, pitch, pivot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5952: Aim down sights on Hold behaves as before; on Toggle a press switches the aim of
    /// a gun on and the next off, it drops when it can no longer hold, and blocking stays held.
    #[test]
    fn aim_down_sights_holds_or_toggles() {
        use AimMode::{Hold, Toggle};
        // Hold: aiming is Block held, whatever else.
        for (gun, can) in [(true, true), (false, true), (true, false)] {
            assert_eq!(aim_step(Hold, true, true, false, gun, can), (true, false));
            assert_eq!(aim_step(Hold, false, true, false, gun, can), (false, false));
        }
        // Toggle with a gun, frame by frame: press, hold, let go, idle, press again.
        let frames = [true, true, false, false, true, false, false];
        let want = [true, true, true, true, false, false, false];
        let (mut held_before, mut latched) = (false, false);
        for (i, (&held, &on)) in frames.iter().zip(&want).enumerate() {
            let (aiming, l) = aim_step(Toggle, held, held_before, latched, true, true);
            assert_eq!(aiming, on, "frame {i}");
            (held_before, latched) = (held, l);
        }
        // Drops when it cannot hold (weapon away or swapped, sprint, wheel, V.A.T.S.) and stays
        // off when it can again.
        assert_eq!(aim_step(Toggle, false, false, true, true, false), (false, false));
        assert_eq!(aim_step(Toggle, false, false, false, true, true), (false, false));
        // Melee or fists: blocking stays held.
        assert_eq!(aim_step(Toggle, true, false, false, false, true), (true, false));
        assert_eq!(aim_step(Toggle, false, true, false, false, true), (false, false));
        assert_eq!(aim_step(Toggle, true, true, true, false, true), (true, false), "a latch does not carry to a melee weapon");
        // The list's names.
        assert_eq!(AimMode::by_name("toggle"), Some(Toggle));
        assert_eq!(AimMode::ALL.map(AimMode::name), ["Hold", "Toggle"]);
        assert_eq!(AimMode::by_name("Sometimes"), None);
    }

    /// #5952: a dropped toggled aim (a menu, controls taken, an input handoff) does not come
    /// back, and Block still held from before it counts as no new press.
    #[test]
    fn a_dropped_toggled_aim_waits_for_a_new_press() {
        let mut c = PlayerControl { aiming: true, aim_latched: true, aim_held: false, weapon_out: true, ..default() };
        c.drop_aim();
        assert!(!c.aiming && !c.aim_latched && c.aim_held);
        // Block still held after the menu: no toggle.
        assert_eq!(aim_step(AimMode::Toggle, true, c.aim_held, c.aim_latched, true, true), (false, false));
        // Let go, then pressed: on.
        assert_eq!(aim_step(AimMode::Toggle, false, true, false, true, true), (false, false));
        assert_eq!(aim_step(AimMode::Toggle, true, false, false, true, true), (true, true));
        // The fighting lock (DisablePlayerControls) drops it too.
        let mut c = PlayerControl { aiming: true, aim_latched: true, weapon_out: true, ..default() };
        let mut intent = MoveIntent::default();
        let struck = ControlLocks::from_flags([false, false, true, false, false, false, false]).apply(&mut intent, &mut c);
        assert!(struck.iter().any(|s| *s));
        assert!(!c.aiming && !c.aim_latched && c.aim_held);
        // An input handoff (`cancel_input_holds`).
        let mut c = PlayerControl { aiming: true, aim_latched: true, ..default() };
        c.cancel_input_holds();
        assert!(!c.aiming && !c.aim_latched && c.aim_held);
    }

    /// #5952 (review): with Toggle and the tweak "aiming draws the weapon", the press of Block
    /// that draws a gun is the toggling press: the aim stays up while Block is held, after it
    /// is let go, and the next press stops it. A toggled aim dropped by holstering is not drawn
    /// again.
    #[test]
    fn the_press_that_draws_a_gun_through_the_tweak_toggles_the_aim() {
        let mut app = app();
        app.insert_resource(AimMode::Toggle)
            .insert_resource(crate::combat::Combat::for_test_sighted_gun(fnv_sim::FormId(5), 55.0))
            .insert_resource(crate::tweaks::TweakSettings { aiming_draws_weapon: true, ..default() });
        app.update();
        assert!(!control(&app).weapon_out && !control(&app).aiming);
        let set_block = |app: &mut App, down: bool| {
            let mut m = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            m.clear();
            if down { m.press(MouseButton::Right) } else { m.release(MouseButton::Right) }
        };
        // The press draws the gun and aims; Block held on: the aim stays up.
        set_block(&mut app, true);
        for frame in 0..4 {
            app.update();
            let c = control(&app);
            assert!(c.weapon_out && c.aiming && c.aim_latched, "frame {frame} of the hold: {c:?}");
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        }
        // Let go: still aiming (toggled).
        set_block(&mut app, false);
        app.update();
        assert!(control(&app).aiming && control(&app).aim_latched);
        // The next press stops it.
        set_block(&mut app, true);
        app.update();
        assert!(!control(&app).aiming && !control(&app).aim_latched);
        set_block(&mut app, false);
        app.update();
        assert!(!control(&app).aiming);
        // Toggled on again, then the weapon put away: the aim drops and the gun stays away.
        set_block(&mut app, true);
        app.update();
        set_block(&mut app, false);
        app.update();
        assert!(control(&app).aiming);
        app.world_mut().resource_mut::<PlayerControl>().weapon_out = false;
        app.update();
        let c = control(&app);
        assert!(!c.weapon_out && !c.aiming && !c.aim_latched, "{c:?}");
    }
    include!("control/toggle_pov_tests.rs");
    include!("control/steep_hill_tests.rs");
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn the_view_heading_follows_the_detached_camera() {
        // First person: where the player faces.
        let mut c = PlayerControl { pov: Pov::First, ..Default::default() };
        assert_eq!(c.view_heading(1.0), 1.0);
        // Third person with the camera turned a quarter round off the player: the camera's.
        c.pov = Pov::Third;
        c.orbit = Orbit { free: true, yaw: FRAC_PI_2, ..Default::default() };
        assert!((c.view_heading(1.0) - (1.0 + FRAC_PI_2)).abs() < 1e-6);
        // Wrapped into a turn.
        c.orbit.yaw = -2.0;
        assert!((c.view_heading(1.0) - (std::f32::consts::TAU - 1.0)).abs() < 1e-5);
    }

    /// The distance from `p` to the line through `a` along unit `d`.
    fn off_line(p: [f32; 3], a: [f32; 3], d: [f32; 3]) -> f32 {
        let r = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
        let t = r[0] * d[0] + r[1] * d[1] + r[2] * d[2];
        let q = [r[0] - d[0] * t, r[1] - d[1] * t, r[2] - d[2] * t];
        (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt()
    }

    #[test]
    fn the_portrait_camera_stands_in_front_and_looks_back() {
        let p = Portrait { yaw: 0.0, distance: 50.0, drop: 10.0, pitch: 0.0, shift: 0.0 };
        // Facing +y (heading 0): the camera is 50 in front, level with the point under the eye.
        let (at, heading, pitch) = p.spot([0.0, 0.0, 120.0], 0.0);
        assert!(at[0].abs() < 1e-4 && (at[1] - 50.0).abs() < 1e-4 && (at[2] - 110.0).abs() < 1e-4, "{at:?}");
        let back = space::look_dir(heading, pitch);
        assert!((back[1] + 1.0).abs() < 1e-5);
        // Turned a quarter: beside the player, still looking at them.
        let (at, heading, _) = Portrait { yaw: FRAC_PI_2, ..p }.spot([0.0, 0.0, 120.0], 0.0);
        assert!((at[0] - 50.0).abs() < 1e-3 && at[1].abs() < 1e-3);
        assert!((space::look_dir(heading, 0.0)[0] + 1.0).abs() < 1e-5);
        // Stepped left: looking back along −y from +y, the camera's left is +x.
        let (at, ..) = Portrait { shift: 10.0, ..p }.spot([0.0, 0.0, 120.0], 0.0);
        assert!((at[0] - 10.0).abs() < 1e-3 && (at[1] - 50.0).abs() < 1e-3, "{at:?}");
    }

    #[test]
    fn the_crosshair_ray_is_the_cameras_line_level_with_the_eye() {
        let (pivot, shoulder) = ([0.0, 0.0, 100.0], [40.0, -10.0]);
        let (_, cam) = third_person_spot(pivot, 0.0, 0.0, shoulder, 170.0);
        let cross = Crosshair { camera: cam, dir: space::look_dir(0.0, 0.0), pivot, shoulder };
        let eye = [0.0, 5.0, 100.0];
        let (start, dir) = Crosshair::ray(Some(&cross), eye, [0.0, 1.0, 0.0]);
        // Right of the eye by the shoulder, level with it along the view.
        assert!((start[0] - 40.0).abs() < 1e-3 && (start[1] - 5.0).abs() < 1e-3 && (start[2] - 90.0).abs() < 1e-3, "{start:?}");
        assert_eq!(dir, cross.dir);
        // First person: the eye's own ray.
        assert_eq!(Crosshair::ray(None, eye, [0.0, 1.0, 0.0]), (eye, [0.0, 1.0, 0.0]));
    }

    #[test]
    fn a_shot_aims_from_the_eye_at_the_point_under_the_crosshair() {
        let (eye, start, dir) = ([0.0, 0.0, 100.0], [40.0, 0.0, 90.0], [0.0, 1.0, 0.0]);
        let hit = [40.0, 500.0, 90.0];
        let aim = Crosshair::aim_from(eye, start, dir, 1000.0, Some(hit));
        // It crosses the crosshair's line at the hit, not 40 units to its left.
        assert!(off_line(hit, eye, aim) < 1e-3, "{aim:?}");
        assert!(aim[0] > 0.0);
        // Nothing hit: towards the end of the reach.
        let far = Crosshair::aim_from(eye, start, dir, 1000.0, None);
        assert!(off_line([40.0, 1000.0, 90.0], eye, far) < 1e-2);
        // A hit beside the eye (not ahead of it): the view's direction.
        assert_eq!(Crosshair::aim_from(eye, start, dir, 1000.0, Some([40.0, 0.5, 90.0])), dir);
    }

    #[test]
    fn a_placed_camera_gives_its_lines_shoulder_offset() {
        let pivot = [10.0, -20.0, 120.0];
        for (h, p, sh) in [(0.3, -0.2, [40.0, -10.0]), (2.0, 0.5, [12.0, -10.0])] {
            let (_, cam) = third_person_spot(pivot, h, p, sh, 150.0);
            let c = Crosshair::placed(cam, h, p, pivot);
            assert!((c.shoulder[0] - sh[0]).abs() < 1e-3 && (c.shoulder[1] - sh[1]).abs() < 1e-3, "{:?}", c.shoulder);
        }
    }

    #[test]
    fn aiming_puts_the_point_on_the_cameras_line() {
        let (pivot, shoulder) = ([10.0, -20.0, 120.0], [40.0, -10.0]);
        for point in [[300.0, 400.0, 80.0], [-200.0, 150.0, 200.0], [60.0, -20.0, 120.0]] {
            let probe = Crosshair { camera: pivot, dir: [0.0, 1.0, 0.0], pivot, shoulder };
            let (h, p) = Crosshair::aim_at(Some(&probe), pivot, point);
            let (base, _) = third_person_spot(pivot, h, p, shoulder, 170.0);
            assert!(off_line(point, base, space::look_dir(h, p)) < 1e-2, "{point:?}");
        }
        // First person: straight at it from the eye.
        let (h, p) = Crosshair::aim_at(None, [0.0, 0.0, 0.0], [100.0, 0.0, 100.0]);
        assert!((h - FRAC_PI_2).abs() < 1e-5 && (p - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }

    #[test]
    fn a_detached_player_turns_to_the_way_pushed_and_the_camera_stays() {
        use std::f32::consts::{FRAC_PI_4, PI};
        let rate = turn_rate(TRAVEL_SHARE);
        // At 60 frames a second: the frames' headings, from facing a little off the
        // camera's way (north: heading 0.3 + yaw −0.3) with forward/right pushed a second.
        let run = |forward: f32, right: f32| {
            let (mut h, mut yaw, mut spin) = (0.3, -0.3, 0.0);
            (0..60)
                .map(|_| {
                    let push;
                    (h, yaw, push, spin) = steer(h, yaw, forward, right, spin, rate, 1.0 / 60.0);
                    // The camera stays put; pushed straight ahead, never faster on a diagonal.
                    assert!(wrap_angle(h + yaw).abs() < 1e-4 && push == 1.0, "{h} {yaw} {push}");
                    h
                })
                .collect::<Vec<f32>>()
        };
        // Back: about a half turn to face south, easing in (the first frame turns less than
        // half of the default's tenth of the turn left), one way round, within 3 degrees in
        // 0.75 s.
        let back = run(-1.0, 0.0);
        assert!(wrap_angle(back[0] - 0.3).abs() < 0.5 * TRAVEL_SHARE * (PI - 0.3), "{}", back[0]);
        assert!(back.windows(2).all(|w| wrap_angle(w[1] - w[0]) >= -1e-5), "one way round");
        assert!(back[44..].iter().all(|h| wrap_angle(h - PI).abs() < 3f32.to_radians()), "{:?}", &back[35..45]);
        // Forward and right: north-east, within 2 degrees in half a second, never past it.
        let diag = run(1.0, 1.0);
        assert!(diag[29..].iter().all(|h| (h - FRAC_PI_4).abs() < 2f32.to_radians()), "{:?}", &diag[20..30]);
        assert!(diag.iter().all(|h| *h <= FRAC_PI_4 + 1e-4));
        // Not pushed: nothing turns and the spin goes.
        assert_eq!(steer(1.0, 2.0, 0.0, 0.0, 3.0, rate, 0.1), (1.0, 2.0, 0.0, 0.0));
        assert!((wrap_angle(3.0 * PI / 2.0) + FRAC_PI_2).abs() < 1e-5 && (wrap_angle(PI) - PI).abs() < 1e-5);
        // A share of 1 turns at once.
        let (h, yaw, _, _) = steer(0.0, 0.0, 0.0, 1.0, 0.0, turn_rate(1.0), 1.0 / 60.0);
        assert!((h - FRAC_PI_2).abs() < 1e-5 && (yaw + FRAC_PI_2).abs() < 1e-5, "{h} {yaw}");
    }

    /// The rows' shares are a 60th of a second's, not a frame's: the same turn at 30, 60 and
    /// 120 frames a second, settled in the same time.
    #[test]
    fn the_turn_is_the_same_at_30_60_and_120_frames_a_second() {
        for share in [MIN_SHARE, TRAVEL_SHARE, FACE_SHARE, 0.5] {
            for to in [45f32, 90.0, 180.0].map(f32::to_radians) {
                // The headings every 30th of a second for 6 s, the camera north, pushed `to`.
                let run = |fps: usize| {
                    let (mut h, mut yaw, mut spin) = (0.0, 0.0, 0.0);
                    let mut out = Vec::new();
                    for f in 1..=fps * 6 {
                        (h, yaw, _, spin) = steer(h, yaw, to.cos(), to.sin(), spin, turn_rate(share), 1.0 / fps as f32);
                        if f % (fps / 30) == 0 {
                            out.push(h);
                        }
                    }
                    out
                };
                let settled = |hs: &[f32]| hs.iter().position(|h| wrap_angle(h - to).abs() < 1f32.to_radians());
                let [a, b, c] = [run(30), run(60), run(120)];
                for ((x, y), z) in a.iter().zip(&b).zip(&c) {
                    assert!(wrap_angle(x - y).abs() < 1e-3 && wrap_angle(y - z).abs() < 1e-3, "share {share}, {to}: {x} {y} {z}");
                }
                assert!(settled(&a).is_some() && settled(&a) == settled(&b) && settled(&b) == settled(&c), "share {share}, {to}");
            }
        }
    }

    #[test]
    fn the_rows_choose_what_the_body_does() {
        let on = DetachedCamera { on: true, ..default() };
        let c = |sneak: bool, weapon_out: bool, aiming: bool| PlayerControl { pov: Pov::Third, sneak, weapon_out, aiming, ..default() };
        // By default: 360 with the weapon away, standing or sneaking, and sneaking with it out
        // too; standing with it out the body faces where the camera looks.
        assert_eq!(free_mode(&on, &c(false, false, false), false, false), FreeMode::Travel);
        assert_eq!(free_mode(&on, &c(false, true, false), false, false), FreeMode::Face);
        assert_eq!(free_mode(&on, &c(true, false, false), false, false), FreeMode::Travel);
        assert_eq!(free_mode(&on, &c(true, true, false), false, false), FreeMode::Travel);
        // Aiming faces the camera's way, whatever the rows.
        assert_eq!(free_mode(&on, &c(true, true, true), false, false), FreeMode::Face);
        let out = DetachedCamera { weapon_out: true, ..on };
        assert_eq!(free_mode(&out, &c(false, true, false), false, false), FreeMode::Travel);
        assert_eq!(free_mode(&out, &c(false, true, true), false, false), FreeMode::Face);
        // Sneaking's list.
        let away = DetachedCamera { sneak: SneakTurn::WeaponAway, ..on };
        assert_eq!(free_mode(&away, &c(true, false, false), false, false), FreeMode::Travel);
        assert_eq!(free_mode(&away, &c(true, true, false), false, false), FreeMode::Face);
        let off = DetachedCamera { sneak: SneakTurn::Off, ..on };
        assert_eq!(free_mode(&off, &c(true, false, false), false, false), FreeMode::Face);
        assert_eq!(free_mode(&off, &c(false, false, false), false, false), FreeMode::Travel, "standing is not sneaking");
        // A special idle pauses it.
        assert_eq!(free_mode(&on, &c(false, false, false), true, false), FreeMode::Paused);
        // Firing lately with the weapon out faces the camera's way too, whatever the rows
        // (#8374); with the weapon away there is nothing to fire.
        assert_eq!(free_mode(&out, &c(false, true, false), false, true), FreeMode::Face);
        assert_eq!(free_mode(&on, &c(true, true, false), false, true), FreeMode::Face);
        assert_eq!(free_mode(&out, &c(false, false, false), false, true), FreeMode::Travel);
        assert_eq!(free_mode(&on, &c(false, true, false), true, true), FreeMode::Paused, "a special idle still pauses it");
        // The INI keeps the choice by its name.
        for s in SneakTurn::ALL {
            assert_eq!(SneakTurn::by_name(s.name()), Some(s));
        }
    }

    /// Facing a quarter turn and more off the camera's way, the keys still move the player
    /// the way the camera sees them.
    #[test]
    fn the_keys_keep_their_meaning_for_a_body_turned_off_the_camera() {
        let speeds = crate::player::MoveSpeeds { walk: 100.0, run: 300.0 };
        for (forward, right) in [(1.0, 0.0), (0.0, -1.0), (-1.0, 1.0)] {
            for (heading, yaw) in [(0.4f32, 1.2f32), (2.0, -2.9), (5.0, 3.1)] {
                let wanted = crate::player::velocity(&MoveIntent { forward, right, ..default() }, heading + yaw, speeds);
                let (f, r) = keys_for_body(forward, right, yaw);
                let got = crate::player::velocity(&MoveIntent { forward: f, right: r, ..default() }, heading, speeds);
                let (lw, lg) = (wanted[0].hypot(wanted[1]), got[0].hypot(got[1]));
                assert!((wanted[0] / lw - got[0] / lg).abs() < 1e-4 && (wanted[1] / lw - got[1] / lg).abs() < 1e-4, "{wanted:?} {got:?}");
            }
        }
    }

    /// The detached camera through a run: running back to the camera the body turns to face
    /// it; the weapon drawn, it turns to where the camera looks, the camera stays where it
    /// was and goes behind the player once it does; put away, it turns to the way it runs
    /// again.
    #[test]
    fn drawing_the_weapon_turns_the_body_to_the_camera_and_holstering_frees_it_again() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .init_resource::<Time>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .init_resource::<MoveIntent>()
            .init_resource::<FreeTurn>()
            .init_resource::<FreeTurnStats>()
            .insert_resource(DetachedCamera { on: true, ..default() })
            .insert_resource(PlayerControl { pov: Pov::Third, ..default() })
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_systems(Update, detach_camera);
        // Frames of 60th of a second with Back held (the keys are read again every frame).
        let frames = |app: &mut App, n: usize| {
            for _ in 0..n {
                *app.world_mut().resource_mut::<MoveIntent>() = MoveIntent { forward: -1.0, ..default() };
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
                app.update();
            }
        };
        let view = |app: &App| control(app).view_heading(app.world().resource::<Player>().heading);
        frames(&mut app, 60);
        let heading = app.world().resource::<Player>().heading;
        assert!(control(&app).orbit.free && wrap_angle(heading - std::f32::consts::PI).abs() < 3f32.to_radians(), "{heading}");
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Travel);
        assert_eq!(*app.world().resource::<MoveIntent>(), MoveIntent { forward: 1.0, ..default() }, "the forward clip, towards the camera");
        assert!(wrap_angle(view(&app)).abs() < 1e-4, "the camera still looks north");
        app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
        frames(&mut app, 3);
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Face);
        assert!(wrap_angle(view(&app)).abs() < 1e-4, "the view does not move while the body turns");
        let i = *app.world().resource::<MoveIntent>();
        let heading = app.world().resource::<Player>().heading;
        let v = crate::player::velocity(&i, heading, crate::player::MoveSpeeds { walk: 100.0, run: 300.0 });
        assert!(v[1] < 0.0 && v[0].abs() < 0.1 * v[1].abs(), "still running south, towards the camera: {v:?}");
        frames(&mut app, 30);
        assert!(!control(&app).orbit.free && control(&app).orbit.yaw == 0.0, "{:?}", control(&app).orbit);
        assert!(wrap_angle(app.world().resource::<Player>().heading).abs() < 1f32.to_radians(), "facing where the camera looked");
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Behind);
        assert_eq!(*app.world().resource::<MoveIntent>(), MoveIntent { forward: -1.0, ..default() }, "backing towards the camera");
        app.world_mut().resource_mut::<PlayerControl>().weapon_out = false;
        frames(&mut app, 2);
        assert!(control(&app).orbit.free);
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Travel);
        let s = app.world().resource::<FreeTurnStats>();
        assert!(s.travel[0] > 0 && s.face > 0 && s.behind[1] > 0 && s.travel[2] == 0, "{s:?}");
        assert!(s.away[0] > 170f32.to_radians() && s.away[2] < 1e-3, "{s:?}");
    }

    /// The fire hold (#8374): fire, the hold is full; held (an automatic), it stays full; let
    /// go, it runs down and is out after [`FIRE_HOLD`]; a new shot fills it again.
    #[test]
    fn the_fire_hold_lasts_two_seconds_after_the_last_shot() {
        let out = DetachedCamera { on: true, weapon_out: true, ..default() };
        let c = PlayerControl { pov: Pov::Third, weapon_out: true, ..default() };
        let dt = 1.0 / 60.0;
        let mut left = 0.0;
        assert_eq!(free_mode(&out, &c, false, left > 0.0), FreeMode::Travel, "before the shot");
        for _ in 0..90 {
            left = fire_hold(left, true, dt);
            assert_eq!(free_mode(&out, &c, false, left > 0.0), FreeMode::Face, "the trigger held");
        }
        assert_eq!(left, FIRE_HOLD);
        // 1.9 s after: still facing; past 2 s: 360 again.
        for _ in 0..114 {
            left = fire_hold(left, false, dt);
        }
        assert_eq!(free_mode(&out, &c, false, left > 0.0), FreeMode::Face, "1.9 s after the last shot: {left}");
        // A new shot restarts the 2 s.
        left = fire_hold(left, true, dt);
        assert_eq!(left, FIRE_HOLD);
        for _ in 0..114 {
            left = fire_hold(left, false, dt);
        }
        assert_eq!(free_mode(&out, &c, false, left > 0.0), FreeMode::Face, "1.9 s after the new shot: {left}");
        for _ in 0..7 {
            left = fire_hold(left, false, dt);
        }
        assert_eq!(left, 0.0);
        assert_eq!(free_mode(&out, &c, false, left > 0.0), FreeMode::Travel, "over 2 s after the last shot");
    }

    /// The fire hold ends when the weapon is put away (#8374 review): a shot, the weapon put
    /// away and drawn again at once, and the body runs the way it goes, not to the camera.
    #[test]
    fn holstering_ends_the_fire_hold() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .init_resource::<Time>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .init_resource::<MoveIntent>()
            .init_resource::<FreeTurn>()
            .init_resource::<FreeTurnStats>()
            .insert_resource(DetachedCamera { on: true, weapon_out: true, ..default() })
            .insert_resource(PlayerControl { pov: Pov::Third, weapon_out: true, ..default() })
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_systems(Update, detach_camera);
        let frame = |app: &mut App, trigger: bool, out: bool| {
            *app.world_mut().resource_mut::<MoveIntent>() = MoveIntent { forward: -1.0, ..default() };
            {
                let mut c = app.world_mut().resource_mut::<PlayerControl>();
                (c.trigger, c.weapon_out) = (trigger, out);
            }
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
            app.update();
        };
        frame(&mut app, false, true);
        frame(&mut app, true, true);
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Face, "the shot");
        frame(&mut app, false, false);
        assert_eq!(app.world().resource::<FreeTurn>().fired, 0.0, "put away");
        frame(&mut app, false, true);
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Travel, "drawn again: no hold left");
    }

    /// The detached camera with 360 with the weapon out on, through a shot (#8374): running
    /// back to the camera the body faces it; firing turns it to where the camera looks and
    /// the camera goes behind it, the keys keeping their meaning; it stays so for 2 s after
    /// the last shot, a new shot restarting them; then it turns to the way it runs again.
    #[test]
    fn firing_turns_the_body_to_the_camera_for_two_seconds_after_the_last_shot() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .init_resource::<Time>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .init_resource::<MoveIntent>()
            .init_resource::<FreeTurn>()
            .init_resource::<FreeTurnStats>()
            .insert_resource(DetachedCamera { on: true, weapon_out: true, ..default() })
            .insert_resource(PlayerControl { pov: Pov::Third, weapon_out: true, ..default() })
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_systems(Update, detach_camera);
        // Frames of 60th of a second with Back held, and Use as given.
        let frames = |app: &mut App, n: usize, trigger: bool| {
            for _ in 0..n {
                *app.world_mut().resource_mut::<MoveIntent>() = MoveIntent { forward: -1.0, ..default() };
                app.world_mut().resource_mut::<PlayerControl>().trigger = trigger;
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
                app.update();
            }
        };
        let heading = |app: &App| app.world().resource::<Player>().heading;
        let view = |app: &App| control(app).view_heading(heading(app));
        let facing_camera = |app: &App| !control(app).orbit.free && wrap_angle(heading(app)).abs() < 1f32.to_radians();
        let running_back = |app: &App| control(app).orbit.free && wrap_angle(heading(app) - std::f32::consts::PI).abs() < 3f32.to_radians();
        // Before: the weapon out, 360 as the row says; the body runs to the camera.
        frames(&mut app, 60, false);
        assert!(running_back(&app), "{}", heading(&app));
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Travel);
        // The shot: the body turns to where the camera looks; the view stays.
        frames(&mut app, 1, true);
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Face);
        assert!(wrap_angle(view(&app)).abs() < 1e-4, "the view does not move while the body turns");
        // Held (an automatic), it ends facing the camera's way, the camera behind it, backing
        // towards the camera.
        frames(&mut app, 30, true);
        assert!(facing_camera(&app), "{} {:?}", heading(&app), control(&app).orbit);
        assert_eq!(*app.world().resource::<MoveIntent>(), MoveIntent { forward: -1.0, ..default() }, "backing towards the camera");
        // Let go: 1.9 s on it still faces the camera's way.
        frames(&mut app, 114, false);
        assert!(facing_camera(&app), "1.9 s after the last shot: {}", heading(&app));
        assert_ne!(app.world().resource::<FreeTurn>().mode, FreeMode::Travel);
        // A new shot restarts the 2 s: 1.9 s after it, still facing.
        frames(&mut app, 1, true);
        frames(&mut app, 114, false);
        assert!(facing_camera(&app), "1.9 s after the new shot: {}", heading(&app));
        // Past 2 s it is 360 again: the body turns to run to the camera.
        frames(&mut app, 7, false);
        assert_eq!(app.world().resource::<FreeTurn>().mode, FreeMode::Travel);
        assert!(control(&app).orbit.free);
        frames(&mut app, 60, false);
        assert!(running_back(&app), "{}", heading(&app));
        let s = app.world().resource::<FreeTurnStats>();
        assert!(s.face > 0 && s.behind[1] > 0 && s.travel[2] > 0, "{s:?}");
    }

    #[test]
    fn a_conversations_close_up_leaves_the_players_own_view_alone() {
        let mut c = PlayerControl { pov: Pov::Third, ..Default::default() };
        assert!(c.third_person_view() && c.own_third_person());
        // On the way the body is still drawn; close to the eye it goes.
        c.talk_camera = TALK_CAMERA_CLOSE - 0.01;
        assert!(c.third_person_view());
        c.talk_camera = TALK_CAMERA_CLOSE;
        assert!(!c.third_person_view() && c.own_third_person() && c.pov == Pov::Third);
        // The view looks along the heading then.
        c.orbit.yaw = 0.5;
        assert_eq!(c.view_heading(1.0), 1.0);
        // A camera that shows the player from outside still does.
        c.cinematic = true;
        assert!(c.third_person_view());
    }

    #[test]
    fn third_person_sits_behind_and_right() {
        // Facing north, level: right is east, behind is south.
        let (base, cam) = third_person_spot([0.0, 0.0, 100.0], 0.0, 0.0, [40.0, -10.0], 170.0);
        assert!((base[0] - 40.0).abs() < 1e-4 && base[1].abs() < 1e-4 && (base[2] - 90.0).abs() < 1e-4);
        assert!((cam[0] - 40.0).abs() < 1e-4 && (cam[1] + 170.0).abs() < 1e-4 && (cam[2] - 90.0).abs() < 1e-4);
        // Facing east and looking down: behind is west and up.
        let (_, cam) = third_person_spot([0.0, 0.0, 0.0], FRAC_PI_2, -0.5, [0.0, 0.0], 100.0);
        assert!(cam[0] < -50.0 && cam[2] > 40.0, "{cam:?}");
        // Circling half way round: in front of the player, centred.
        assert_eq!(orbit_shoulder([40.0, -10.0], std::f32::consts::PI), [0.0, -10.0]);
        assert_eq!(orbit_shoulder([40.0, -10.0], 0.0), [40.0, -10.0]);
    }

    #[test]
    fn zoom_steps_and_clamps() {
        assert!(zoom(170.0, 1.0) < 170.0 && zoom(170.0, -1.0) > 170.0);
        assert_eq!(zoom(170.0, 100.0), MIN_DISTANCE);
        assert_eq!(zoom(170.0, -100.0), MAX_DISTANCE);
    }

    #[test]
    fn stick_zoom_follows_the_wheel_and_ends_in_first_person() {
        // Forward a second at full push: as close as 8 wheel lines bring it.
        assert_eq!(stick_zoom(Pov::Third, 170.0, 1.0, 1.0), (Pov::Third, zoom(170.0, STICK_ZOOM_LINES)));
        assert_eq!(stick_zoom(Pov::Third, 170.0, -0.5, 0.5).1, zoom(170.0, -0.25 * STICK_ZOOM_LINES));
        // At the near end forward goes to first person; there it stays.
        assert_eq!(stick_zoom(Pov::Third, MIN_DISTANCE, 0.3, 0.016), (Pov::First, MIN_DISTANCE));
        assert_eq!(stick_zoom(Pov::First, 120.0, 1.0, 0.016), (Pov::First, 120.0));
        // Back from first person comes out to the nearest third-person distance, then the farthest.
        assert_eq!(stick_zoom(Pov::First, 300.0, -0.3, 0.016), (Pov::Third, MIN_DISTANCE));
        assert_eq!(stick_zoom(Pov::Third, MAX_DISTANCE, -1.0, 1.0), (Pov::Third, MAX_DISTANCE));
        // The stick at rest changes nothing.
        assert_eq!(stick_zoom(Pov::Third, MIN_DISTANCE, 0.0, 1.0), (Pov::Third, MIN_DISTANCE));
    }

    #[test]
    fn the_first_firm_push_picks_zoom_only_forward_or_back() {
        assert!(stick_picks_zoom(Vec2::new(0.1, 1.0)) && stick_picks_zoom(Vec2::new(0.0, -0.3)));
        assert!(!stick_picks_zoom(Vec2::new(1.0, 0.9)) && !stick_picks_zoom(Vec2::new(-0.5, 0.0)));
        assert!(!stick_picks_zoom(Vec2::new(0.0, 0.2)), "a small drift decides nothing");
    }

    #[test]
    fn settings_fall_back_to_the_masters() {
        let s = ControlSettings::from_settings(None, Some(f32::NAN), Some(-12.0));
        assert_eq!(s, ControlSettings { sneak_mult: DEFAULT_SNEAK_MULT, shoulder: [40.0, -12.0] });
    }

    #[test]
    fn the_spot_eases_at_the_same_pace_at_any_frame_rate() {
        // From the drawn shoulder to the holstered spot: 40 units at 25 per 1/60 s, about
        // 27 ms whatever the frame rate (a frame more at most), never more in one frame.
        let (from, to) = ([DEFAULT_SHOULDER[0], DEFAULT_SHOULDER[1], 170.0], [HOLSTERED_SHOULDER[0], HOLSTERED_SHOULDER[1], 170.0]);
        let arrive = |fps: f32| {
            let (mut s, mut t) = (from, 0.0);
            while s != to {
                let next = ease_spot(s, to, 1.0 / fps);
                let moved = (0..3).map(|i| (next[i] - s[i]).powi(2)).sum::<f32>().sqrt();
                assert!(moved <= SHOULDER_STEP * 60.0 / fps + 1e-3, "{moved} units in a frame at {fps} fps");
                (s, t) = (next, t + 1.0 / fps);
            }
            t
        };
        let least = 40.0 / (SHOULDER_STEP * 60.0);
        for fps in [30.0, 60.0, 144.0] {
            let t = arrive(fps);
            assert!(t >= least - 1e-4 && t < least + 1.0 / fps + 1e-4, "{t} s at {fps} fps");
        }
        // With the clock stopped (a menu) it stays.
        assert_eq!(ease_spot(from, to, 0.0), from);
    }

    #[test]
    fn the_camera_goes_to_the_spot_for_the_weapon_and_the_aim() {
        let (drawn, zoom) = (DEFAULT_SHOULDER, 170.0);
        let holstered = HolsteredCamera { on: true, ..default() };
        let aiming = AimCamera { on: true, ..default() };
        let at = |h: Option<&HolsteredCamera>, a: Option<&AimCamera>, out: bool, aimed: bool, zoom: f32| wanted_spot(drawn, zoom, h, a, out, aimed);
        // A gun aimed: the aiming spot, close behind the shoulder.
        assert_eq!(at(Some(&holstered), Some(&aiming), true, true, zoom), (CameraSpot::Aiming, [AIM_SHOULDER[0], AIM_SHOULDER[1], AIM_DISTANCE]));
        // Zoomed in closer than the aiming distance, the camera does not go back out.
        assert_eq!(at(None, Some(&aiming), true, true, MIN_DISTANCE).1[2], MIN_DISTANCE);
        // Drawn and not aimed (or blocking with a melee weapon: not `gun_aimed`), the drawn
        // shoulder at the wheel's distance; away, the holstered spot.
        assert_eq!(at(Some(&holstered), Some(&aiming), true, false, zoom), (CameraSpot::Drawn, [drawn[0], drawn[1], zoom]));
        assert_eq!(at(Some(&holstered), Some(&aiming), false, false, zoom), (CameraSpot::Holstered, [HOLSTERED_SHOULDER[0], HOLSTERED_SHOULDER[1], zoom]));
        // Each spot only while its switch is on.
        let off = AimCamera { on: false, ..aiming };
        assert_eq!(at(None, Some(&off), true, true, zoom).0, CameraSpot::Drawn);
        assert_eq!(at(Some(&HolsteredCamera::default()), None, false, false, zoom).0, CameraSpot::Drawn);
    }

    #[test]
    fn the_spot_sliders_stop_on_the_defaults_and_their_ends() {
        let ranges = [
            (SPOT_X, vec![-60.0, HOLSTERED_SHOULDER[0], DEFAULT_SHOULDER[0], AIM_SHOULDER[0], 60.0]),
            (SPOT_Z, vec![-40.0, HOLSTERED_SHOULDER[1], AIM_SHOULDER[1], 40.0]),
            (AIM_DISTANCES, vec![40.0, AIM_DISTANCE, DEFAULT_DISTANCE]),
        ];
        for (range, stops) in ranges {
            let slider = crate::settings::Slider::choice(spot_stops(range), |_| 0.0, |_, _| {}, |_| String::new());
            assert!(crate::settings::slider_values(&slider) > crate::settings::LIST_MOST, "a slider of many values, not a list");
            for units in stops {
                let part = spot_part(units, range);
                assert_eq!(slider.fit(part), part, "{units} is a stop of the slider");
                assert_eq!(spot_units(part, range), units);
            }
        }
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Bindings>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<PlayerControl>()
            .init_resource::<Time>()
            .insert_state(PlayState::Playing)
            .add_systems(Update, read_controls);
        app
    }

    /// Press and release `key` over two frames (clearing the frame's edges as the input
    /// plugin would).
    fn tap(app: &mut App, key: KeyCode) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        app.update();
        let mut k = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        k.clear();
        k.release(key);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    }

    fn control(app: &App) -> PlayerControl {
        *app.world().resource::<PlayerControl>()
    }

    #[test]
    fn code_mod_modal_and_devtools_drop_aim_and_require_a_new_fire_press() {
        for devtools in [false, true] {
            let mut app = app();
            app.init_resource::<crate::codemod_p3f::Phase3fBridge>()
                .init_resource::<crate::codemod_p3g::Phase3gBridge>();
            app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            app.update();
            assert!(control(&app).trigger);
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
            {
                let mut c = app.world_mut().resource_mut::<PlayerControl>();
                c.aiming = true;
                c.aim_latched = true;
            }
            if devtools {
                app.world().resource::<crate::codemod_p3g::Phase3gBridge>().set_devtools_open(true);
            } else {
                app.world().resource::<crate::codemod_p3f::Phase3fBridge>().set_modal_open(true);
            }
            app.update();
            let c = control(&app);
            assert!(!c.trigger && !c.aiming && !c.aim_latched, "devtools={devtools}");
            app.world().resource::<crate::codemod_p3f::Phase3fBridge>().set_modal_open(false);
            app.world().resource::<crate::codemod_p3g::Phase3gBridge>().set_devtools_open(false);
            app.update();
            assert!(!control(&app).trigger, "held fire must not resume on close");
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().reset_all();
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            app.update();
            assert!(control(&app).trigger, "a new fire press must work");
        }
    }

    #[test]
    fn momentary_sneak_keeps_the_independent_native_toggle_base() {
        let mut app=app();app.init_resource::<HeldSneakInput>();
        app.world_mut().resource_mut::<HeldSneakInput>().active=true;app.update();assert!(control(&app).sneak);
        tap(&mut app,KeyCode::ControlLeft);
        app.world_mut().resource_mut::<HeldSneakInput>().active=false;app.update();
        assert!(control(&app).sneak,"keyboard toggle on survives releasing touch hold");
        tap(&mut app,KeyCode::ControlLeft);assert!(!control(&app).sneak);
        app.world_mut().resource_mut::<HeldSneakInput>().active=true;app.update();
        tap(&mut app,KeyCode::ControlLeft);tap(&mut app,KeyCode::ControlLeft);
        assert!(control(&app).sneak,"touch still holds sneak over a toggled-off base");
        app.world_mut().resource_mut::<HeldSneakInput>().active=false;app.update();assert!(!control(&app).sneak);
    }
    #[test]
    fn explicit_script_sneak_requests_survive_even_when_the_held_value_is_the_same() {
        for requested in [false,true] {
            let mut app=app();app.init_resource::<HeldSneakInput>();
            app.world_mut().resource_mut::<HeldSneakInput>().active=true;app.update();assert!(control(&app).sneak);
            // tell_scripts records JIP's explicit state request, including true->true.
            app.world_mut().resource_mut::<PlayerControl>().sneak=requested;
            app.world_mut().resource_mut::<HeldSneakInput>().record_base(requested);
            app.update();assert!(control(&app).sneak,"held input still owns the visible momentary state");
            app.world_mut().resource_mut::<HeldSneakInput>().active=false;app.update();
            assert_eq!(control(&app).sneak,requested);
        }
    }
    #[test]
    fn momentary_sneak_respects_capture_disabled_bindings_controller_and_menu() {
        for case in 0..4 {
            let mut app=app();app.init_resource::<HeldSneakInput>();
            app.world_mut().resource_mut::<HeldSneakInput>().active=true;
            match case {
                0=>{app.insert_resource(crate::bindings::KeyboardCapture(true));},
                1=>{app.insert_resource(crate::script_input::ScriptBlocked {keys:vec![KeyCode::ControlLeft],..default()});},
                2=>app.world_mut().resource_mut::<Bindings>().device=crate::bindings::InputDevice::Controller,
                _=>{app.insert_state(PlayState::Menu);},
            }
            app.update();assert!(!control(&app).sneak,"restriction {case} cannot be bypassed by platform input");
        }
    }
    #[test]
    fn momentary_sneak_uses_the_same_primary_binding_as_touch_translation() {
        let mut app=app();app.init_resource::<HeldSneakInput>();
        app.world_mut().resource_mut::<Bindings>().set(Control::CrouchSneak,crate::bindings::Binding {key:Some(KeyCode::ControlLeft),mouse:Some(MouseButton::Right)});
        app.insert_resource(crate::script_input::ScriptBlocked {keys:vec![KeyCode::ControlLeft],..default()});
        app.world_mut().resource_mut::<HeldSneakInput>().active=true;app.update();
        assert!(!control(&app).sneak,"touch cannot bypass its disabled primary through a secondary binding");
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Right);app.update();
        assert!(control(&app).sneak,"the independent physical secondary binding keeps native behavior");
    }
    #[test]
    fn momentary_sneak_does_not_restore_a_base_that_a_lock_changed() {
        let mut app=app();app.init_resource::<HeldSneakInput>();
        app.world_mut().resource_mut::<PlayerControl>().sneak=true;
        app.world_mut().resource_mut::<HeldSneakInput>().active=true;app.update();assert!(control(&app).sneak);
        app.world_mut().resource_mut::<PlayerControl>().sneak=false;
        app.world_mut().resource_mut::<HeldSneakInput>().active=false;app.update();assert!(!control(&app).sneak);
    }
    #[cfg(not(target_os = "android"))]
    #[test]
    fn desktop_hold_to_sneak_is_not_dropped_on_menu_entry() {
        let mut app = app();
        app.insert_resource(crate::tweaks::TweakSettings { hold_to_sneak: true, ..default() });
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ControlLeft);
        app.update();
        assert!(control(&app).sneak, "hold to sneak starts sneaking while held");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        app.insert_state(PlayState::Menu);
        app.update();
        assert!(control(&app).sneak, "desktop does not clear hold-to-sneak on entering a menu");
    }
    #[test]
    fn game_keys_toggle() {
        let mut app = app();
        tap(&mut app, KeyCode::ControlLeft);
        assert!(control(&app).sneak);
        tap(&mut app, KeyCode::CapsLock);
        assert!(!control(&app).always_run);
        tap(&mut app, KeyCode::KeyQ);
        assert!(control(&app).auto_move);
        // Ready Item draws; a tap with the weapon out does not put it away.
        tap(&mut app, KeyCode::KeyR);
        assert!(control(&app).weapon_out);
        tap(&mut app, KeyCode::KeyR);
        assert!(control(&app).weapon_out && control(&app).ready_held.is_none());
        // Toggle POV tapped without moving the mouse switches the view.
        tap(&mut app, KeyCode::KeyF);
        assert_eq!(control(&app).pov, Pov::Third);
    }

    /// Sprint's input (`crate::stance`): no key by default, so Shift (Run's) holds none; a key
    /// the player binds holds it while Sprint is on, nothing with it off; the movement lock
    /// strikes it.
    #[test]
    fn sprint_input_follows_its_switch_and_key() {
        let mut app = app();
        app.init_resource::<crate::inertia::MovementInertia>();
        let step = |app: &mut App, secs: f32| {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        };
        fn keys(app: &mut App) -> Mut<'_, ButtonInput<KeyCode>> {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>()
        }
        // Unbound by default (#3000): Shift, Run's key, holds no sprint, on or off.
        keys(&mut app).press(KeyCode::ShiftLeft);
        for _ in 0..4 {
            step(&mut app, 0.4);
        }
        assert!(!control(&app).sprint_held, "off and unbound: nothing");
        app.world_mut().resource_mut::<crate::inertia::MovementInertia>().sprint = true;
        step(&mut app, 0.1);
        assert!(!control(&app).sprint_held, "on but unbound: Shift is Run's, no sprint");
        keys(&mut app).release_all();
        step(&mut app, 0.1);
        // A key the player binds holds it while Sprint is on, and Run keeps Shift.
        app.world_mut().resource_mut::<Bindings>().rebind(Control::Sprint, crate::bindings::Input::Key(KeyCode::KeyG));
        assert_eq!(app.world().resource::<Bindings>().get(Control::Run).key, Some(KeyCode::ShiftLeft));
        keys(&mut app).press(KeyCode::KeyG);
        step(&mut app, 0.1);
        assert!(control(&app).sprint_held, "the bound key sprints");
        keys(&mut app).release(KeyCode::KeyG);
        step(&mut app, 0.1);
        assert!(!control(&app).sprint_held);
        // Off again: the bound key holds nothing.
        app.world_mut().resource_mut::<crate::inertia::MovementInertia>().sprint = false;
        keys(&mut app).press(KeyCode::KeyG);
        step(&mut app, 0.1);
        assert!(!control(&app).sprint_held, "off: nothing");
        keys(&mut app).release_all();
        step(&mut app, 0.1);
        // The sneaking lock leaves it; the movement lock strikes it.
        let mut i = MoveIntent::default();
        let mut c = PlayerControl { sprint_held: true, ..control(&app) };
        ControlLocks { sneaking: true, ..Default::default() }.apply(&mut i, &mut c);
        assert!(c.sprint_held);
        ControlLocks { movement: true, ..Default::default() }.apply(&mut i, &mut c);
        assert!(!c.sprint_held);
    }

    #[test]
    fn orbit_from_first_person_stays_third() {
        let mut app = app();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Middle);
        app.update();
        assert!(control(&app).orbit.held);
        // mouse_look's part: the camera circled half round.
        let mut c = app.world_mut().resource_mut::<PlayerControl>();
        (c.orbit.moved, c.orbit.yaw, c.orbit.pitch) = (true, 3.0, 0.3);
        let mut m = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        m.clear();
        m.release(MouseButton::Middle);
        app.update();
        // Let go in first person: the view stays third person, the camera swinging back.
        let c = control(&app);
        assert!(!c.orbit.held && c.pov == Pov::Third && c.orbit.active() && c.third_person_view());
    }

    #[test]
    fn orbit_released_swings_back() {
        let o = Orbit { yaw: 1.0, pitch: 0.2, held: true, moved: true, ..default() };
        assert_eq!(o.released(), Orbit { held: false, ..o });
        assert!(o.released().active());
    }

    #[test]
    fn locks_follow_the_parameter_order() {
        let l = ControlLocks::from_flags([true, false, true, false, false, false, true]);
        assert_eq!(l, ControlLocks { movement: true, fighting: true, sneaking: true, ..Default::default() });
        assert_eq!(l.names(), ["movement", "fighting", "sneaking"]);
        assert!(l.any() && !ControlLocks::default().any());
        assert_eq!(ControlLocks::from_flags([true; 7]), ControlLocks::ALL);
        assert_eq!(ControlLocks::ALL.names().len(), 7);
    }

    /// Everything a player can ask for at once.
    fn busy() -> (MoveIntent, PlayerControl) {
        let intent = MoveIntent { forward: 1.0, right: -1.0, walk: true, sneak: true, jump: true, ..default() };
        let control = PlayerControl {
            sneak: true,
            weapon_out: true,
            aiming: true,
            auto_move: true,
            pov: Pov::Third,
            orbit: Orbit { yaw: 1.0, pitch: 0.2, held: true, moved: true, ..default() },
            ready_held: Some(0.1),
            trigger: true,
            reload: true,
            ammo_swap: true,
            ..Default::default()
        };
        (intent, control)
    }

    #[test]
    fn each_lock_strikes_its_own_group() {
        let (i0, c0) = busy();
        // Nothing locked: nothing changes.
        let (mut i, mut c) = (i0, c0);
        assert_eq!(ControlLocks::default().apply(&mut i, &mut c), [false; 7]);
        assert_eq!((i, c), (i0, c0));
        // Movement: no moving, jumping or Auto Move; the rest is the player's.
        let (mut i, mut c) = (i0, c0);
        let struck = ControlLocks { movement: true, ..Default::default() }.apply(&mut i, &mut c);
        assert_eq!(struck, [true, false, false, false, false, false, false]);
        // Asked again with nothing left to strike: nothing is counted.
        assert_eq!(ControlLocks { movement: true, ..Default::default() }.apply(&mut i, &mut c), [false; 7]);
        assert_eq!(i, MoveIntent { forward: 0.0, right: 0.0, jump: false, ..i0 });
        assert_eq!(c, PlayerControl { auto_move: false, ..c0 });
        // Fighting: the weapon goes away and nothing fires; a toggled aim drops and waits for
        // Block to be let go (#5952).
        let (mut i, mut c) = (i0, c0);
        ControlLocks { fighting: true, ..Default::default() }.apply(&mut i, &mut c);
        assert_eq!(i, i0);
        assert_eq!(c, PlayerControl { weapon_out: false, aiming: false, aim_latched: false, aim_held: true, ready_held: None, trigger: false, reload: false, ammo_swap: false, ..c0 });
        // POV: back to first person, the camera behind the eyes.
        let (mut i, mut c) = (i0, c0);
        ControlLocks { pov: true, ..Default::default() }.apply(&mut i, &mut c);
        assert_eq!(i, i0);
        assert_eq!(c, PlayerControl { pov: Pov::First, orbit: Orbit::default(), ..c0 });
        assert!(!c.third_person_view());
        // Sneaking: the player stands up.
        let (mut i, mut c) = (i0, c0);
        ControlLocks { sneaking: true, ..Default::default() }.apply(&mut i, &mut c);
        assert_eq!(i, MoveIntent { sneak: false, ..i0 });
        assert_eq!(c, PlayerControl { sneak: false, ..c0 });
        // Pip-Boy, looking and rollover text are held where they are read (menu.rs,
        // player.rs, activate.rs).
        let (mut i, mut c) = (i0, c0);
        assert_eq!(ControlLocks { pipboy: true, looking: true, rollover: true, ..Default::default() }.apply(&mut i, &mut c), [false; 7]);
        assert_eq!((i, c), (i0, c0));
        // Everything at once.
        let (mut i, mut c) = (i0, c0);
        assert_eq!(ControlLocks::ALL.apply(&mut i, &mut c), [true, false, true, true, false, false, true]);
    }

    fn locked_app(locks: ControlLocks) -> App {
        let mut app = app();
        app.init_resource::<MoveIntent>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .init_resource::<LockStats>()
            .insert_resource(locks)
            .add_systems(Update, enforce_locks.after(read_controls));
        app
    }

    #[test]
    fn locked_keys_do_nothing() {
        // DisablePlayerControls with no parameters: movement, Pip-Boy, fighting, POV.
        let mut app = locked_app(ControlLocks::from_flags([true, true, true, true, false, false, false]));
        tap(&mut app, KeyCode::KeyR);
        tap(&mut app, KeyCode::KeyF);
        tap(&mut app, KeyCode::KeyQ);
        let c = control(&app);
        assert!(!c.weapon_out && c.pov == Pov::First && !c.auto_move);
        // Sneaking is still the player's.
        tap(&mut app, KeyCode::ControlLeft);
        assert!(control(&app).sneak);
        // The sneaking flag stands the player up, and Ctrl does nothing.
        app.world_mut().resource_mut::<ControlLocks>().sneaking = true;
        app.update();
        assert!(!control(&app).sneak);
        tap(&mut app, KeyCode::ControlLeft);
        assert!(!control(&app).sneak);
        // Enabled again: the keys work, and nothing came back by itself.
        *app.world_mut().resource_mut::<ControlLocks>() = ControlLocks::default();
        app.update();
        let c = control(&app);
        assert!(!c.sneak && !c.weapon_out && c.pov == Pov::First);
        tap(&mut app, KeyCode::KeyR);
        tap(&mut app, KeyCode::ControlLeft);
        assert!(control(&app).weapon_out && control(&app).sneak);
    }

    #[test]
    fn a_lock_puts_the_weapon_away_and_the_view_inside() {
        let mut app = locked_app(ControlLocks::default());
        tap(&mut app, KeyCode::KeyR);
        tap(&mut app, KeyCode::KeyF);
        assert!(control(&app).weapon_out && control(&app).pov == Pov::Third);
        *app.world_mut().resource_mut::<ControlLocks>() = ControlLocks { fighting: true, pov: true, ..Default::default() };
        app.update();
        assert!(!control(&app).weapon_out && control(&app).pov == Pov::First);
    }

    #[test]
    fn locked_movement_keeps_the_player_seated() {
        let mut app = locked_app(ControlLocks { movement: true, ..Default::default() });
        // A movement key was pressed on furniture and a test aid holds Forward.
        app.world_mut().resource_mut::<crate::furniture::PlayerSeat>().leave = true;
        *app.world_mut().resource_mut::<MoveIntent>() = MoveIntent { forward: 1.0, jump: true, ..Default::default() };
        app.update();
        assert!(!app.world().resource::<crate::furniture::PlayerSeat>().leave);
        assert_eq!(*app.world().resource::<MoveIntent>(), MoveIntent::default());
        let stats = *app.world().resource::<LockStats>();
        assert_eq!(stats.held, [1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(stats.summary(), "movement 1");
        assert_eq!(LockStats::default().summary(), "nothing");
    }

    /// #8933: a double-tap reload pending when a drink begins is cleared even while a script's
    /// fighting lock holds the weapon group, so it cannot fire once both have let go.
    #[test]
    fn a_drink_clears_a_pending_reload_under_a_scripts_fighting_lock() {
        let fighting = ControlLocks { fighting: true, ..ControlLocks::default() };
        let frozen = FrozenState { weapon_out: true, lowered: false, pov: Pov::First, sneak: false, intent_sneak: false };
        let mut intent = MoveIntent::default();
        let mut c = PlayerControl { weapon_out: true, reload_wait: Some(0.05), ..default() };
        assert_eq!(frozen.apply(&mut intent, &mut c, &fighting), [false, false, false], "the weapon group stays the script's");
        assert!(c.reload_wait.is_none(), "the pending reload is gone");
    }

    /// #8933: while a drink freezes weapon, view and stance, drawn stays drawn (and lowered
    /// stays lowered), third person stays third person, crouched stays crouched (and vice
    /// versa), while fire/aim/reload/pending-double-tap-reload/ammo-swap/ready-hold/holster
    /// and view-switch requests are struck; a script's own lock still takes precedence.
    #[test]
    fn a_drink_freezes_weapon_view_and_stance_without_holstering_or_standing() {
        let none = ControlLocks::default();
        let frozen = FrozenState { weapon_out: true, lowered: true, pov: Pov::Third, sneak: true, intent_sneak: true };
        let mut intent = MoveIntent { sneak: false, ..default() };
        let mut c = PlayerControl {
            weapon_out: false,
            lowered: false,
            holstered_by_input: true,
            trigger: true,
            aiming: true,
            aim_latched: true,
            reload: true,
            reload_wait: Some(0.1),
            ammo_swap: true,
            ready_held: Some(0.2),
            pov: Pov::First,
            orbit: Orbit { yaw: 0.8, pitch: 0.1, held: true, moved: true, free: true, zooming: true, look_after: None },
            sneak: false,
            ..default()
        };
        assert_eq!(frozen.apply(&mut intent, &mut c, &none), [true, true, true]);
        assert!(c.weapon_out && c.lowered && c.pov == Pov::Third && c.sneak && intent.sneak);
        assert!(!c.trigger && !c.aiming && !c.aim_latched && c.aim_held && !c.reload && c.reload_wait.is_none() && !c.ammo_swap && c.ready_held.is_none() && !c.holstered_by_input);
        assert!(!c.orbit.held && !c.orbit.moved && !c.orbit.zooming && c.orbit.free && (c.orbit.yaw - 0.8).abs() < 1e-6);
        assert_eq!(frozen.apply(&mut intent, &mut c, &none), [false, false, false], "nothing left to strike");

        // Lowered toggled or a pending double-tap reload alone counts as a struck weapon request.
        c.lowered = false;
        assert_eq!(frozen.apply(&mut intent, &mut c, &none), [true, false, false]);
        assert!(c.lowered, "lowered restored");
        c.reload_wait = Some(0.05);
        assert_eq!(frozen.apply(&mut intent, &mut c, &none), [true, false, false]);
        assert!(c.reload_wait.is_none(), "pending double-tap reload cleared");

        // Holstered, first person, standing: drawing, lowering, switching to third or crouching are reverted.
        let frozen_away = FrozenState { weapon_out: false, lowered: false, pov: Pov::First, sneak: false, intent_sneak: false };
        let mut intent = MoveIntent { sneak: true, ..default() };
        let mut c = PlayerControl { weapon_out: true, lowered: true, pov: Pov::Third, sneak: true, ..default() };
        assert_eq!(frozen_away.apply(&mut intent, &mut c, &none), [true, true, true]);
        assert!(!c.weapon_out && !c.lowered && c.pov == Pov::First && !c.sneak && !intent.sneak);

        // Sneak on hold: crouched by the held key over a standing toggle, the player stays
        // crouched when the key is let go, and the toggle stays standing for after the drink.
        let held = FrozenState { weapon_out: false, lowered: false, pov: Pov::First, sneak: false, intent_sneak: true };
        let mut intent = MoveIntent { sneak: false, ..default() };
        let mut c = PlayerControl { sneak: false, ..default() };
        assert!(held.apply(&mut intent, &mut c, &none)[frozen_kind::SNEAKING]);
        assert!(intent.sneak && !c.sneak);

        // A script's own fighting/POV/sneaking locks still win over the drink's frozen snapshot.
        let script = ControlLocks { fighting: true, pov: true, sneaking: true, ..default() };
        let mut intent = MoveIntent { sneak: true, ..default() };
        let mut c = PlayerControl { weapon_out: true, lowered: true, pov: Pov::Third, sneak: true, ..default() };
        script.apply(&mut intent, &mut c);
        assert_eq!(frozen.apply(&mut intent, &mut c, &script), [false, false, false]);
        assert!(!c.weapon_out && c.pov == Pov::First && !c.sneak && !intent.sneak);

        // `drink_frozen` keys on `frozen`, not `added`.
        assert!(!drink_frozen(None));
        assert!(!drink_frozen(Some(&IdleHold { added: Some(ControlLocks::ALL), frozen: None, ..Default::default() })));
        assert!(drink_frozen(Some(&IdleHold { added: None, frozen: Some(frozen), ..Default::default() })));
    }

    /// #8933: real key input through `read_controls` + `enforce_locks` during a drink cannot
    /// change weapon, view or stance or act with the weapon, and what the drink added to
    /// `ControlLocks` is not counted in the scripts' `LockStats::held`.
    #[test]
    fn drink_hold_blocks_keys_and_does_not_count_in_lock_stats() {
        let drink_locks = ControlLocks { movement: true, pipboy: true, looking: true, ..default() };
        let mut app = locked_app(drink_locks);
        {
            let mut c = app.world_mut().resource_mut::<PlayerControl>();
            (c.weapon_out, c.pov, c.sneak) = (true, Pov::Third, true);
        }
        let snap = FrozenState::from_control(&control(&app), None);
        app.insert_resource(IdleHold { added: Some(drink_locks), frozen: Some(snap), ..Default::default() });
        app.world_mut().resource_mut::<MoveIntent>().sneak = true;
        app.world_mut().resource_mut::<MoveIntent>().forward = 1.0;
        app.world_mut().resource_mut::<crate::furniture::PlayerSeat>().leave = true;
        // Press F (view), Ctrl (sneak), R (ready/holster), fire and aim during the drink.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyF);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ControlLeft);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Right);
        app.update();
        let c = control(&app);
        assert!(c.weapon_out && c.pov == Pov::Third && c.sneak && app.world().resource::<MoveIntent>().sneak);
        assert!(!c.trigger && !c.aiming && !c.aim_latched && !c.reload && !c.ammo_swap && c.ready_held.is_none() && !c.holstered_by_input && !c.orbit.held);
        assert_eq!(app.world().resource::<MoveIntent>().forward, 0.0);
        assert!(!app.world().resource::<crate::furniture::PlayerSeat>().leave);
        assert_eq!(app.world().resource::<LockStats>().held, [0; 7], "what the drink added is not counted in LockStats");
        // Release the keys: F releasing does not flip the view either.
        {
            let mut k = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            k.clear();
            k.release(KeyCode::KeyF);
            k.release(KeyCode::ControlLeft);
            k.release(KeyCode::KeyR);
            let mut m = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            m.clear();
            m.release(MouseButton::Left);
            m.release(MouseButton::Right);
        }
        app.update();
        let c = control(&app);
        assert!(c.weapon_out && c.pov == Pov::Third && c.sneak);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();

        // When a script already locked movement (not added by the drink), LockStats still counts it.
        app.world_mut().resource_mut::<IdleHold>().added = Some(ControlLocks { pipboy: true, looking: true, ..default() });
        app.world_mut().resource_mut::<MoveIntent>().forward = 1.0;
        app.update();
        assert_eq!(app.world().resource::<LockStats>().held[group::MOVEMENT], 1);

        // Once the drink ends, the preserved state stays and keys work again.
        *app.world_mut().resource_mut::<IdleHold>() = IdleHold::default();
        *app.world_mut().resource_mut::<ControlLocks>() = ControlLocks::default();
        app.update();
        assert!(control(&app).weapon_out && control(&app).pov == Pov::Third && control(&app).sneak);
        tap(&mut app, KeyCode::KeyF);
        tap(&mut app, KeyCode::ControlLeft);
        assert_eq!(control(&app).pov, Pov::First);
        assert!(!control(&app).sneak);
    }

    #[test]
    fn third_person_wheel_zoom_yields_while_classic_vats_holds_view() {
        use crate::vats_mode::{Phase, VatsMode};

        let mut a = app();
        a.world_mut().resource_mut::<PlayerControl>().pov = Pov::Third;
        let start = a.world().resource::<PlayerControl>().distance;

        // Classic VATS marking holds the view: scroll wheel must not change third-person distance.
        a.insert_resource(VatsMode::for_test_classic(Phase::Marking, Some(1)));
        a.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = -2.0;
        a.update();
        assert_eq!(a.world().resource::<PlayerControl>().distance, start, "Classic VATS holds wheel from third-person camera zoom");

        // Dead Eye does not hold the view: scroll wheel still zooms third-person distance.
        a.insert_resource(VatsMode::for_test_dead_eye(Phase::Marking));
        a.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = -2.0;
        a.update();
        assert!(a.world().resource::<PlayerControl>().distance > start, "Dead Eye leaves third-person wheel zoom active");
    }
}
