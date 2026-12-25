//! Part P (docs/design/layer4-play.md §4): the player — input, character movement, the
//! first-person camera.
//!
//! Each frame: keys and mouse become a [`MoveIntent`] and the look angles (Input set);
//! the character is placed on the ground once its cell is loaded, then moved in fixed
//! steps through the `Stepper` (Physics set); the simulation's player reference follows
//! the feet; a player body, when one is drawn, poses itself in [`BodySet`] and gives the
//! eye; the camera (`control::place_camera`) sits at the eye, interpolated between the
//! last two steps, or behind the player in third person.
//! Nothing moves in `PlayState::Menu` (physics time stops). Movement values are
//! [hypothesis] (docs/spec-notes/physics.md §6).
//!
//! Safety nets ([`safe`]): an interior start or door destination with nothing under it
//! moves to the nearest door arrival into the cell; a player who falls out of an
//! interior's geometry goes back to where they last stood. Test aid
//! `NVF_PLAY_TEST_NEAR=<reference FormID, hex, or its editor id>`: start on a standing spot from which that
//! reference can be activated, looking at it.

mod jump_event;
#[cfg(test)]
mod root_motion_tests;
pub mod safe;

#[cfg(test)]
#[path = "player_control_event_tests.rs"]
mod control_event_tests;

#[cfg(test)]
mod rate_feel_tests;

#[cfg(test)]
mod vats_hold_tests;

use crate::bindings::{Bindings, Control, ControlInput};
use crate::control::PlayerControl;
use crate::phys::cells::Space;
use crate::phys::PhysState;
use crate::sim::SimState;
use crate::{space, PlaySet, PlayState, PlayWorld, Travel};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::tasks::{ComputeTaskPool, ParallelSliceMut};
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use fnv_phys::{CharacterInput, CharacterStep, Owner, Stroke};
use fnv_sim::FormId;
use fnv_world::cell_of;
use std::collections::BTreeSet;

/// Eye height above the feet, game units [hypothesis: placeholder for a standing human at
/// about 70 units per metre; not captured].
pub const EYE_HEIGHT: f32 = 112.0;
/// Test aid `NVF_PLAY_TEST_NEAR`: how far the first-person body's eye stands above
/// [`EYE_HEIGHT`] [observed: 121 above the feet, GSGasStation 2026-10-12], and the reach
/// kept to spare when choosing the spot [engineering choice].
const NEAR_EYE_ABOVE: f32 = 9.0;
const NEAR_REACH_SPARE: f32 = 5.0;

/// FalloutNV.esm's `fMoveBaseSpeed` and `fMoveRunMult` [observed: GMST records, physics.md
/// §6], used when the loaded plugins lack them.
pub const DEFAULT_MOVE_BASE_SPEED: f32 = 77.0;
pub const DEFAULT_MOVE_RUN_MULT: f32 = 4.0;

/// Mouse look, radians per mouse count: the game's `fMouseSensitivity` (bindings.rs).
pub const LOOK_RADIANS_PER_COUNT: f32 = crate::bindings::MOUSE_SENSITIVITY;
/// Steepest look up or down [engineering choice].
pub const MAX_PITCH: f32 = 89.0 * std::f32::consts::PI / 180.0;

/// Set while an animation drives the first-person view (the opening's wake-up, an idle
/// with a `Camera1st` track; nvforever `idles.rs`, docs/spec-notes/idles.md §4): mouse
/// look, the look test aid and the movement keys are ignored, so the clip alone places
/// the camera [design: the owner's playtest of 2026-10-11, "locked in place so the idle
/// kf has control of camera position"].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewDriven(pub bool);

/// Whether the view takes the look input: the pointer is captured, or this is split
/// screen's player 2 (`crate::split_screen::PlayerTwo`), whose window never takes the
/// focus, so its pointer is never captured; its view turns with the right stick all the
/// same [design].
pub fn look_input_on(cursor: &Query<&CursorOptions, With<PrimaryWindow>>, without_focus: bool) -> bool {
    without_focus || cursor.single().is_ok_and(|c| c.grab_mode != CursorGrabMode::None)
}

/// UIKit owns pointer locking on iPad; winit's cursor-grab API is unsupported there.
#[cfg(target_os = "ios")]
#[derive(Resource, Default)]
pub struct IosMouseCapture(pub bool);

/// The console's ToggleCollision (`tcl`, `crate::console`): the character passes through
/// everything, falls no more and flies where the player looks, by the swimming rule
/// (forward and back along the view, sideways level) at the walking and running speeds [hypothesis: as the
/// original's `tcl` plays; its speed not measured]. Off again, it falls from where it is.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoClip(pub bool);

/// The player's pose in game space.
#[derive(Resource, Debug, Clone, Copy)]
pub struct Player {
    /// Compass heading, radians (0 north, π/2 east).
    pub heading: f32,
    /// Pitch, radians (negative looks down).
    pub pitch: f32,
    pub eye_height: f32,
    /// Feet position, game space (interpolated between fixed steps: where the camera
    /// shows the player; `PhysState::player` holds the stepped position).
    pub feet: [f32; 3],
    /// The eye of the player's body this frame (game space), when a body is drawn
    /// (nvforever's player body writes it in [`BodySet`]): its head, crouching and
    /// swaying with the animation.
    pub body_eye: Option<[f32; 3]>,
    /// The rotation of the first-person view this frame (game space, of a node looking
    /// along its +Y with +Z up), when the body's animation turns the view (an idle that
    /// drives the camera node, a body lying on a bed); the heading and pitch give it
    /// otherwise. A conversation's close-up eases all but an idle's out as it comes in,
    /// and back as it goes (nvforever's `player_body::TalkZoom`,
    /// docs/design/dialogue-play.md §8.8).
    pub body_view: Option<Quat>,
    /// Where the game last put the player (the start of a game, a door, a script's
    /// move), until the player moves by themselves. The collision may have pushed the
    /// character away from it since (a start marker in a bed): a scripted scene plays
    /// where the game put the player, not where the collision left them.
    pub placed: Option<[f32; 3]>,
}

impl Player {
    /// Eye position, game space: the body's when one is drawn, else `eye_height` above
    /// the feet.
    pub fn eye(&self) -> [f32; 3] {
        self.body_eye.unwrap_or([self.feet[0], self.feet[1], self.feet[2] + self.eye_height])
    }

    /// Unit view direction, game space.
    pub fn look_dir(&self) -> [f32; 3] {
        space::look_dir(self.heading, self.pitch)
    }
}

/// Movement speeds, game units per second.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct MoveSpeeds {
    pub walk: f32,
    pub run: f32,
}

impl MoveSpeeds {
    /// The player's speeds measured in game with no one at the controls: running (Always
    /// Run on, forward held) 344 units/s, walking (the Run key held as well) 86.8 units/s,
    /// at full speed from the first loop [observed: capture mv_trial, 2026-10-08, a level-1
    /// character in Doc Mitchell's save, Speed Mult 100; physics.md §6.3]. They are 11–13%
    /// above `fMoveBaseSpeed` (77) and `× fMoveRunMult` (308); the game's formula is not
    /// known [hypothesis: animation, armour, weapon and encumbrance may all enter it].
    pub const OBSERVED: MoveSpeeds = MoveSpeeds { walk: 86.8, run: 344.0 };

    /// Walking at `fMoveBaseSpeed`, running at `fMoveBaseSpeed × fMoveRunMult`
    /// [hypothesis: meanings guessed from the setting names; the game's formula (Speed
    /// Mult, encumbrance, sneaking, weapon drawn) is not known — physics.md §6]. Missing
    /// settings take FalloutNV.esm's values.
    pub fn from_settings(base: Option<f32>, run_mult: Option<f32>) -> MoveSpeeds {
        let base = base.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(DEFAULT_MOVE_BASE_SPEED);
        let mult = run_mult.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(DEFAULT_MOVE_RUN_MULT);
        MoveSpeeds { walk: base, run: base * mult }
    }
}

/// `SetPCToddler` state mirrored from scripts each frame, plus the active toddler walk
/// clip's measured root speed when a player body rig has loaded one
/// (`nvforever::player_body`, `docs/spec-notes/pc-toddler-young.md`).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerToddler {
    pub active: bool,
    /// Unscaled ground speed (units/s) of the loaded toddler forward walk clip, if any.
    pub clip_walk_speed: Option<f32>,
}

/// Effective movement speeds after applying `SetPCToddler`: normal `base` when inactive,
/// or walking at the toddler clip's root speed (falling back to `base.walk`) for both
/// walk and run when active [hypothesis: `docs/spec-notes/pc-toddler-young.md`].
pub fn effective_speeds(base: MoveSpeeds, toddler: PlayerToddler) -> MoveSpeeds {
    if !toddler.active {
        return base;
    }
    let walk = toddler.clip_walk_speed.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(base.walk);
    MoveSpeeds { walk, run: walk }
}

/// What the player asks for this frame.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct MoveIntent {
    /// +1 forward (W, or Auto Move), −1 back (S).
    pub forward: f32,
    /// +1 right (D), −1 left (A).
    pub right: f32,
    /// Walk instead of run: the Run key (Shift) held with Always Run on, or not held with
    /// it off [observed: Always Run is on by default and holding Run walks, physics.md
    /// §6.3; that Run runs with Always Run off is hypothesis].
    pub walk: bool,
    /// Sneaking (toggled by Ctrl).
    pub sneak: bool,
    /// Jump (Space) on the next fixed step; kept until a step uses it.
    pub jump: bool,
    /// Touch analog speed share. One preserves legacy keyboard/controller speed.
    pub analog_scale: f32,
    /// `walk` comes from a stick pushed less than `pad::STICK_WALK_BELOW` alone (a full
    /// push would run): for a code mod's view of the push (`codemod_p4a::player_frame`).
    pub walk_by_push: bool,
}
impl Default for MoveIntent {
    fn default() -> Self { Self { forward: 0.0, right: 0.0, walk: false, sneak: false, jump: false, analog_scale: 1.0, walk_by_push: false } }
}

/// The player's toggles: Always Run (Caps Lock), sneaking (Ctrl), Auto Move (Q).
/// Kept across menus [hypothesis].
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct Controls {
    /// [observed: `bAlwaysRunByDefault=1` in the original's default INI and the owner's]
    pub always_run: bool,
    pub sneaking: bool,
    pub auto_move: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Controls { always_run: true, sneaking: false, auto_move: false }
    }
}

/// The keys of the original's control map for the controls NVForever has, by physical
/// key (Bevy's `KeyCode` names the key's position, as DirectInput scan codes do)
/// [observed: the owner's `FalloutPrefs.ini` [Controls], read-only: Forward 0x11 (W),
/// Back 0x1F (S), Slide Left 0x1E (A), Slide Right 0x20 (D), Activate 0x12 (E),
/// Crouch/Sneak 0x1D (left Ctrl), Run 0x2A (left Shift), Always Run 0x3A (Caps Lock),
/// Auto Move 0x10 (Q), Jump 0x39 (Space), Menu Mode 0x0F (Tab); the byte is the
/// DirectInput scan code (DIK_*); that these are the shipped defaults and not the
/// owner's own choice is hypothesis]. Activate (E) is `crate::activate`'s, Menu Mode
/// (Tab) `crate::menu`'s.
pub mod keys {
    use bevy::prelude::KeyCode;
    pub const FORWARD: KeyCode = KeyCode::KeyW;
    pub const BACK: KeyCode = KeyCode::KeyS;
    pub const LEFT: KeyCode = KeyCode::KeyA;
    pub const RIGHT: KeyCode = KeyCode::KeyD;
    pub const JUMP: KeyCode = KeyCode::Space;
    /// Also the right Shift (unbound in the original) [engineering choice].
    pub const RUN: [KeyCode; 2] = [KeyCode::ShiftLeft, KeyCode::ShiftRight];
    pub const ALWAYS_RUN: KeyCode = KeyCode::CapsLock;
    pub const SNEAK: KeyCode = KeyCode::ControlLeft;
    pub const AUTO_MOVE: KeyCode = KeyCode::KeyQ;
}

/// This frame's intent from the keys held (`pressed`) and pressed this frame (`just`),
/// updating the toggles: Caps Lock flips Always Run, Ctrl flips sneaking [observed: the
/// Crouch/Sneak control toggles, `IsSneaking` 1 after one tap and 0 after the next,
/// capture mv_values], Q flips Auto Move, which walks forward until Forward or Back is
/// pressed [hypothesis]. `jump` is only ever set here (a step clears it).
pub fn read_keys(c: &mut Controls, intent: &mut MoveIntent, pressed: impl Fn(KeyCode) -> bool, just: impl Fn(KeyCode) -> bool) {
    intent.analog_scale = 1.0;
    if just(keys::ALWAYS_RUN) {
        c.always_run = !c.always_run;
        info!("always run {}", if c.always_run { "on" } else { "off" });
    }
    if just(keys::SNEAK) {
        c.sneaking = !c.sneaking;
        info!("sneaking {}", if c.sneaking { "on" } else { "off" });
    }
    if just(keys::AUTO_MOVE) {
        c.auto_move = !c.auto_move;
    } else if c.auto_move && (just(keys::FORWARD) || just(keys::BACK)) {
        c.auto_move = false;
    }
    let axis = |plus: KeyCode, minus: KeyCode| pressed(plus) as i32 as f32 - pressed(minus) as i32 as f32;
    intent.forward = if c.auto_move { 1.0 } else { axis(keys::FORWARD, keys::BACK) };
    intent.right = axis(keys::RIGHT, keys::LEFT);
    intent.walk = keys::RUN.into_iter().any(&pressed) == c.always_run;
    intent.sneak = c.sneaking;
    if just(keys::JUMP) {
        intent.jump = true;
    }
}

/// Jump is held now (the Jump Swims Upwards tweak reads it in the step) [design: docs/design/tweaks.md].
static JUMP_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Speed backwards as a fraction of the forward speed [observed: 272.8 against 344 units/s
/// running, capture mv_values, physics.md §6.3]. Sideways and diagonal speeds were not
/// measured (the strafe runs hit a wall); they take the forward speed [hypothesis].
pub const BACK_SPEED_FRACTION: f32 = 272.8 / 344.0;

/// Speed while sneaking as a fraction of the speed otherwise [observed: 197.7 against 344
/// units/s running forward, capture mv_values, physics.md §6.3; `fMoveSneakMult` is 0.57;
/// the same fraction walking is hypothesis].
pub const SNEAK_SPEED_FRACTION: f32 = 197.7 / 344.0;

/// Horizontal velocity (game x, y) for an intent at a compass heading: diagonals not
/// faster; straight backwards at [`BACK_SPEED_FRACTION`] of the speed, scaling with the
/// backward share of a diagonal [hypothesis for diagonals]; sneaking at
/// [`SNEAK_SPEED_FRACTION`].
pub fn velocity(intent: &MoveIntent, heading: f32, speeds: MoveSpeeds) -> [f32; 2] {
    let (s, c) = heading.sin_cos();
    // Forward is (sin h, cos h); right is forward turned 90° clockwise, (cos h, −sin h).
    let v = [s * intent.forward + c * intent.right, c * intent.forward - s * intent.right];
    let len = v[0].hypot(v[1]);
    if len < 1e-6 {
        return [0.0, 0.0];
    }
    let mut speed = if intent.walk { speeds.walk } else { speeds.run };
    if intent.forward < 0.0 {
        let back_share = -intent.forward / intent.forward.hypot(intent.right);
        speed *= 1.0 - back_share * (1.0 - BACK_SPEED_FRACTION);
    }
    if intent.sneak {
        speed *= SNEAK_SPEED_FRACTION;
    }
    let speed = speed * analog_scale(intent);
    [v[0] / len * speed, v[1] / len * speed]
}

fn analog_scale(intent: &MoveIntent) -> f32 {
    if intent.analog_scale.is_finite() { intent.analog_scale.clamp(0.0, 1.0) } else { 0.0 }
}

/// Swimming speeds, units/s, before the stroke cycle (`fnv_phys::swim`): run (Always Run)
/// 339, walk (Shift) 86, the same forwards, backwards and sideways [observed: sw_trial at
/// Lake Mead; physics.md §6.6].
pub const SWIM_SPEEDS: MoveSpeeds = MoveSpeeds { walk: fnv_phys::swim::SWIM_WALK_SPEED, run: fnv_phys::swim::SWIM_RUN_SPEED };

/// Velocity (game x, y, z) while swimming: forward and back along the view, pitch
/// included (the game swims along the view [observed]), sideways level; backwards at the
/// full speed and diagonals not faster [observed for straight and forward-right runs;
/// other diagonals hypothesis].
pub fn swim_velocity(intent: &MoveIntent, heading: f32, pitch: f32, speeds: MoveSpeeds) -> [f32; 3] {
    let (s, c) = heading.sin_cos();
    let (ps, pc) = pitch.sin_cos();
    let f = intent.forward;
    let r = intent.right;
    let v = [s * pc * f + c * r, c * pc * f - s * r, ps * f];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-6 {
        return [0.0, 0.0, 0.0];
    }
    let speed = (if intent.walk { speeds.walk } else { speeds.run }) * analog_scale(intent);
    [v[0] / len * speed, v[1] / len * speed, v[2] / len * speed]
}

/// New look angles after a mouse motion (counts; +x right, +y down).
pub fn look(heading: f32, pitch: f32, delta: Vec2) -> (f32, f32) {
    look_with(heading, pitch, delta, LOOK_RADIANS_PER_COUNT, false)
}

/// [`look`] at a sensitivity (radians per count), with the vertical axis inverted or not
/// (the game's `bInvertYValues`).
pub fn look_with(heading: f32, pitch: f32, delta: Vec2, sensitivity: f32, invert_y: bool) -> (f32, f32) {
    let dy = if invert_y { -delta.y } else { delta.y };
    let h = (heading + delta.x * sensitivity).rem_euclid(std::f32::consts::TAU);
    let p = (pitch - dy * sensitivity).clamp(-MAX_PITCH, MAX_PITCH);
    (h, p)
}

/// How far the look input turned the player's view this frame ([`mouse_look`]), for the
/// scripts' GetCameraMovement: about Z, then about X, in radians with the game's signs
/// (`fnv_game::functions::senses::Senses::camera_movement`). Zero on a frame the input
/// turned nothing; a script's own turn (SetAngle, such as B42 Recoil's kick) is never in it.
/// While a script has looking disabled, the turn the input asked for ([`asked_turn`]), the
/// view not turning (#8451).
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub struct LookTurn(pub [f32; 2]);

/// The turn from one `(heading, pitch)` to the next as GetCameraMovement gives it: the
/// heading's change the short way round (it wraps at a full turn), growing to the right,
/// and the pitch's with the game's sign, growing looking down (ours grows looking up).
pub fn look_turn(before: (f32, f32), after: (f32, f32)) -> [f32; 2] {
    use std::f32::consts::{PI, TAU};
    let yaw = (after.0 - before.0 + PI).rem_euclid(TAU) - PI;
    [yaw, before.1 - after.1]
}

/// The turn a look input asks for (counts at a sensitivity, the vertical axis inverted or
/// not), as [`look_turn`] gives it, without turning anything and without the pitch's
/// limit: what GetCameraMovement reads while a script holds the view still (#8451).
pub fn asked_turn(delta: Vec2, sensitivity: f32, invert_y: bool) -> [f32; 2] {
    let dy = if invert_y { -delta.y } else { delta.y };
    [delta.x * sensitivity, dy * sensitivity]
}

/// Tell the scripts the frame's look turn ([`LookTurn`]), after [`mouse_look`] set it.
/// It is taken, so a frame the look does not run on (a menu) tells no turn.
fn tell_look_turn(mut turned: ResMut<LookTurn>, mut script: Option<ResMut<crate::script::ScriptState>>, mut told: Local<u32>) {
    let turn = turned.0;
    if turn != [0.0; 2] {
        turned.0 = [0.0; 2];
    }
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    if rt.game.senses.camera_movement != turn {
        rt.game.senses.camera_movement = turn;
        // The first few turns only, so a player's own mouse does not fill the log.
        if turn != [0.0; 2] && *told < 4 {
            *told += 1;
            info!("scripts: look turn {} told (GetCameraMovement): z {:.4} x {:.4} rad", *told, turn[0], turn[1]);
        }
    }
}

#[cfg(test)]
mod look_turn_tests {
    use super::look_turn;

    /// Right and left are mirror images, across the heading's wrap too, and the pitch
    /// takes the game's sign.
    #[test]
    fn the_turn_is_signed_and_takes_the_short_way() {
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
        assert!(near(look_turn((1.0, 0.0), (1.02, 0.0)), [0.02, 0.0]), "right");
        assert!(near(look_turn((1.0, 0.0), (0.98, 0.0)), [-0.02, 0.0]), "left");
        let tau = std::f32::consts::TAU;
        assert!(near(look_turn((tau - 0.01, 0.0), (0.01, 0.0)), [0.02, 0.0]), "right over the wrap");
        assert!(near(look_turn((0.01, 0.0), (tau - 0.01, 0.0)), [-0.02, 0.0]), "left over the wrap");
        assert!(near(look_turn((0.0, 0.1), (0.0, 0.13)), [0.0, -0.03]), "looking up: X falls");
        assert!(near(look_turn((0.0, 0.1), (0.0, 0.07)), [0.0, 0.03]), "looking down: X grows");
    }
}

/// Where `a` is `t` of the way to `b`.
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Once-a-second status (debug log).
#[derive(Resource, Default)]
struct Status {
    elapsed: f32,
    steps: u32,
    grounded_steps: u32,
    swimming_steps: u32,
    moved: f32,
    commanded: f32,
    touched: BTreeSet<u32>,
    touched_terrain: bool,
    last: Option<CharacterStep>,
    waiting_frames: u32,
}

impl Status {
    fn record(&mut self, s: &CharacterStep, from: [f32; 3], vel: [f32; 2], dt: f32) {
        self.steps += 1;
        self.grounded_steps += s.grounded as u32;
        self.swimming_steps += s.swimming as u32;
        self.moved += (s.feet[0] - from[0]).hypot(s.feet[1] - from[1]);
        self.commanded += vel[0].hypot(vel[1]) * dt;
        for o in &s.touched {
            match o {
                Owner::Ref { form_id, .. } => {
                    self.touched.insert(*form_id);
                }
                Owner::Terrain { .. } => self.touched_terrain = true,
                Owner::Character { .. } | Owner::Actor { .. } => {}
            }
        }
        self.last = Some(s.clone());
    }
}

/// Within `PlaySet::Physics`, after the character has moved and before the camera is
/// placed: where a player body poses itself and writes [`Player::body_eye`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BodySet;

/// Named NVForever option `sneak-bounding-box` (off by default; #3845): when enabled,
/// crouching shrinks the character collider height for the player and crouching human
/// companions and keeps sneak active if overhead geometry blocks standing back up
/// [documented: JIP LN NVSE v57.30 / Settings INI v56.24 `jip_nvse.ini`
/// `bSneakBoundingBoxFix`; no DLL or source consulted; design:
/// `docs/spec-notes/sneak-bounding-box.md`].
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SneakBoundingBox(pub bool);

/// Keep [`PhysState::sneak_bounding_box_fix`] and crouching human companions'
/// [`crate::phys::NpcBody::sneak_crouch`] aligned with the live [`SneakBoundingBox`]
/// setting so toggling it from the pause menu takes effect immediately.
pub(crate) fn sync_sneak_bounding_box(
    setting: Option<Res<SneakBoundingBox>>,
    script: Option<Res<crate::script::ScriptState>>,
    mut phys: Option<ResMut<PhysState>>,
) {
    let Some(p) = phys.as_deref_mut() else { return };
    let enabled = setting.as_deref().is_some_and(|s| s.0);
    if p.sneak_bounding_box_fix != enabled {
        p.sneak_bounding_box_fix = enabled;
    }
    if let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) {
        for (&id, body) in &mut p.npcs {
            let r = FormId(id);
            body.sneak_crouch = enabled && rt.game.is_teammate(r) && rt.game.is_human_npc(r) && rt.game.sneaks(r);
        }
    } else if !enabled {
        for body in p.npcs.values_mut() {
            body.sneak_crouch = false;
        }
    }
}

/// The game setting a jump out of the water multiplies the jump height by
/// [observed: `fJumpSwimmingMult` reads 2 in FalloutNV.esm, physics.md §6.6].
pub const SWIM_JUMP_SETTING: &str = "fJumpSwimmingMult";

/// The swim jump multiplier the load order sets, as it is now (a script's or the console's
/// SetGameSetting included): the running game's settings, else the plugins', else
/// `fnv_phys`'s default (2, the value FalloutNV.esm sets) [design: #7377 gap 5].
pub(crate) fn swim_jump_mult(game: Option<&fnv_sim::World>, plugins: Option<&fnv_sim::World>) -> f32 {
    game.and_then(|w| w.setting_f32(SWIM_JUMP_SETTING))
        .or_else(|| plugins.and_then(|w| w.setting_f32(SWIM_JUMP_SETTING)))
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or_else(|| fnv_phys::CharacterParams::default().swim_jump_mult)
}

/// Keep the player's and the actors' swim jump ([`fnv_phys::CharacterParams::swim_jump_mult`])
/// on the load order's `fJumpSwimmingMult` ([`swim_jump_mult`]): it was the built-in 2
/// whatever a mod or SetGameSetting set (#7377).
pub(crate) fn sync_swim_jump(
    sim: Option<Res<SimState>>,
    script: Option<Res<crate::script::ScriptState>>,
    mut phys: Option<ResMut<PhysState>>,
) {
    let Some(p) = phys.as_deref_mut() else { return };
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game.world);
    let mult = swim_jump_mult(game, sim.as_deref().map(|s| &s.world));
    if let Some(c) = p.player.as_mut() {
        c.params.swim_jump_mult = mult;
    }
    for body in p.npcs.values_mut() {
        body.ch.params.swim_jump_mult = mult;
    }
}

/// The steps that change the player's [`MoveIntent`] between the controls' read
/// ([`PlaySet::Input`]) and the body's step ([`PlaySet::Physics`]), in this order (#7899):
/// the scripts' moves go on the controls as keys would; the controls scripts locked are
/// struck and the walking rules applied; then what holds the player still (grabbing,
/// a co-op conversation, the kill camera), V.A.T.S.'s keys, sprinting and its Action
/// Point costs [design].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveStep {
    Scripts,
    Walks,
    GrabHold,
    SocialHold,
    KillCamHold,
    Vats,
    Sprint,
    Costs,
}

impl MoveStep {
    /// Puts this step between [`PlaySet::Input`] and [`PlaySet::Physics`]: done by each
    /// plugin that adds a system to it, so the system keeps that place in apps built
    /// without [`PlayerPlugin`] (tests), which chains the steps.
    pub(crate) fn configure(self, app: &mut App) {
        app.configure_sets(Update, self.after(PlaySet::Input).before(PlaySet::Physics));
    }
}

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(target_os = "ios")]
        app.init_resource::<IosMouseCapture>();
        app.init_resource::<MoveIntent>()
            .init_resource::<SneakBoundingBox>()
            .init_resource::<crate::phys::deferred::PhysStepOffChain>()
            .add_message::<crate::rumble::Landed>()
            .add_message::<jump_event::JumpStarted>()
            .add_systems(Update, jump_event::dispatch.after(PlaySet::Physics).before(PlaySet::Activation))
            .init_resource::<Controls>()
            .init_resource::<Status>()
            .init_resource::<Net>()
            .init_resource::<PlayerControl>()
            .init_resource::<crate::control::ControlLocks>()
            .init_resource::<crate::control::LockStats>()
            .init_resource::<Bindings>()
            .init_resource::<crate::control::BodyView>()
            .init_resource::<crate::control::HolsteredCamera>()
            .init_resource::<crate::control::AimCamera>()
            .init_resource::<ViewDriven>()
            .init_resource::<NoClip>()
            .insert_resource(NearAid::from_env())
            .add_systems(Startup, (init_player, crate::control::init_settings))
            .add_systems(Update, (grab_cursor, read_input, crate::control::read_controls, mouse_look).chain().in_set(PlaySet::Input))
            .init_resource::<LookTurn>()
            // A hand-over to the scripts: after the scripts' moves, before they run (#7899).
            .add_systems(Update, tell_look_turn.after(mouse_look).after(MoveStep::Scripts).before(PlaySet::Scripts))
            .add_plugins(crate::vanity::VanityPlugin)
            .init_resource::<RunPace>()
            .init_resource::<PerkSpeed>()
            .init_resource::<StatSpeed>()
            .init_resource::<ReloadPace>()
            .init_resource::<PlayerToddler>()
            .init_resource::<Lunge>()
            .add_systems(Update, take_knockbacks.after(PlaySet::Input).before(PlaySet::Physics))
            .add_systems(
                Update,
                (crate::control::enforce_locks, aiming_walks, encumbered_walks, toddler_walks, flinch_holds_walk, crate::control::detach_camera).chain().in_set(MoveStep::Walks),
            )
            .configure_sets(
                Update,
                (MoveStep::Scripts, MoveStep::Walks, MoveStep::GrabHold, MoveStep::SocialHold, MoveStep::KillCamHold, MoveStep::Vats, MoveStep::Sprint, MoveStep::Costs)
                    .chain()
                    .after(PlaySet::Input)
                    .before(PlaySet::Physics),
            )
            .add_systems(Update, crate::control::tell_scripts.after(MoveStep::Scripts).before(PlaySet::Scripts))
            .add_systems(Last, crate::control::report_locks)
            .configure_sets(Update, BodySet.in_set(PlaySet::Physics).after(log_status).before(crate::control::place_camera))
            // `interior_net` reads a seamless crossing (#5771), also in apps without its plugin.
            .add_message::<crate::seamless::PlaceSwap>()
            .add_systems(
                Update,
                (place_initial, interior_net, crate::phys::piles_pass_their_corpses, sync_sneak_bounding_box, sync_swim_jump, step, crate::phys::settle_created, sync_sim, log_status)
                    .chain()
                    .in_set(PlaySet::Physics)
                    .after(crate::phys::PhysSystems),
            )
            .add_systems(Update, crate::control::place_camera.in_set(PlaySet::Physics).after(log_status));
        app.init_resource::<crate::inertia::MovementInertia>().add_systems(Update, (crate::inertia::follow_weapon.after(PlaySet::Sync).after(crate::combat::draw_marks), crate::inertia::log_switches));
        // Sprint's shared state and the bindings kept on its switch.
        app.add_plugins(crate::stance::StancePlugin);
        // Sprint (`crate::sprint`): between the frame's walk rules and the physics steps.
        app.add_plugins(crate::sprint::SprintPlugin);
        // The Advanced Movement section's switches kept here (NVF Features; Weapon Inertia and
        // Camera Motion are nvforever's `settings.rs`): the Global Toggle, then Gameplay's and
        // Animation Smoothing [design: the owner, 2026-11-15, the menu's names and order].
        type Inertia = crate::inertia::MovementInertia;
        let switch = |key, label, note, switches, get: fn(&World) -> bool, set: fn(&mut World, bool)| crate::settings::Setting { key, group: crate::pause::GROUP_MENUS, label, note, switches, get, set, slider: None };
        for s in [
            switch(
                "advanced-movement",
                "Global Toggle",
                "On: the movement switches below act. Off: they don't, as in the original, and each keeps its own choice. Weapon Inertia and Advanced Recoil go by their own switches alone.",
                "--no-advanced-movement",
                |w| w.resource::<Inertia>().advanced,
                |w, on| w.resource_mut::<Inertia>().advanced = on,
            ),
            switch(
                "movement-inertia",
                "Movement Inertia",
                "On: you speed up, glide to a stop and brake before turning; crouching eases and landings dip and slow you by the fall. Off: as in the original.",
                "--movement-inertia --no-movement-inertia",
                |w| w.resource::<Inertia>().on,
                |w, on| w.resource_mut::<Inertia>().on = on,
            ),
            switch(
                "weapon-handling",
                "Weapon Handling",
                "On: drawing, putting away and aiming a weapon take a moment longer, and longer still for heavier weapons. Off: the original's timing.",
                "--weapon-handling --no-weapon-handling",
                |w| w.resource::<Inertia>().weapon_handling,
                |w, on| w.resource_mut::<Inertia>().weapon_handling = on,
            ),
            switch(
                "advanced-recoil",
                "Advanced Recoil",
                "On: a shot's kick eases the view up and part of it settles back down, and the view nudges back. Off: the whole kick stays, as in the original.",
                "--no-advanced-recoil",
                |w| w.resource::<Inertia>().recoil,
                |w, on| w.resource_mut::<Inertia>().recoil = on,
            ),
            // Sprint, off by default; its control (`crate::bindings`) is greyed while it is
            // off, its shared state is `crate::stance`'s.
            switch(
                "sprint",
                "Sprint",
                SPRINT_NOTE,
                "--sprint --no-sprint",
                |w| w.resource::<Inertia>().sprint,
                |w, on| w.resource_mut::<Inertia>().sprint = on,
            ),
            switch(
                "animation-smoothing",
                "Animation Smoothing",
                "On: in first person drawing, aiming, attacks, reloads and the Pip-Boy ease in and settle softly, taking no longer. Off: the original's clips.",
                "--animation-smoothing --no-animation-smoothing",
                |w| w.resource::<Inertia>().smooth,
                |w, on| w.resource_mut::<Inertia>().smooth = on,
            ),
        ] {
            crate::settings::add_setting(app, s);
        }
        // A Global Toggle saved off from before Advanced Recoil and Weapon Inertia went by their
        // own switches alone keeps both off (#9744).
        crate::settings::add_ini_migration(app, crate::settings_layout::GLOBAL_TOGGLE_KEY, crate::settings::with_freed_rows);
        // Under the Global Toggle: how heavy all of it is [design: the owner, 2026-11-15,
        // "add it as Movement Weight under the global toggle ... a dropdown with 25-100%"].
        crate::settings::add_choice_list(
            app,
            crate::settings::Setting {
                key: "movement-weight",
                group: crate::pause::GROUP_MENUS,
                label: "Movement Weight",
                note: "How heavy it all feels: 100% as made; lower makes speeding up, stopping and crouching quicker and cuts the extra time drawing and aiming take.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            crate::settings::ChoiceList {
                names: |_| crate::inertia::MOVEMENT_WEIGHTS.iter().map(|(_, n)| n.to_string()).collect(),
                chosen: |w| crate::inertia::movement_weight_name(w.resource::<Inertia>().weight()).to_string(),
                pick: movement_weight_pick,
                save: |w| crate::inertia::movement_weight_name(w.resource::<Inertia>().weight()).to_string(),
                load: movement_weight_pick,
                ask_keep: false,
            },
        );
        // The detached camera's switch and its 360-degree movement rows (`crate::control`).
        crate::control::add_detached_camera(app);
        crate::control::add_aim_mode(app);
        // Sprint's Hold or Toggle (Controls › Movement, after its control; #6634).
        crate::sprint::add_sprint_mode(app);
        // The holstered and the aiming camera spots and where they are: each slider greyed
        // while its switch is off (`settings_layout::NEEDS`) [design: owner 2026-12-07 and
        // 2026-12-08, #6536].
        type Holstered = crate::control::HolsteredCamera;
        type Aiming = crate::control::AimCamera;
        use crate::control::{spot_part, spot_stops, spot_units, AIM_DISTANCES, SPOT_X, SPOT_Z};
        for s in [
            crate::settings::Setting {
                key: "holstered-camera",
                group: crate::pause::GROUP_MENUS,
                label: "Holstered camera spot",
                note: "On: in third person with your weapon away the camera sits at a spot of its own, set below, and moves back over your shoulder as you draw. Off: one spot.",
                switches: "",
                get: |w| w.resource::<Holstered>().on,
                set: |w, on| w.resource_mut::<Holstered>().on = on,
                slider: None,
            },
            crate::settings::Setting::slider(
                "holstered-camera-x",
                crate::pause::GROUP_MENUS,
                "Holstered camera sideways",
                "How far right of you the camera sits with your weapon away, in game units: 0 straight behind you, below 0 to your left (the drawn shoulder is 40).",
                crate::settings::Slider::choice(
                    spot_stops(SPOT_X),
                    |w| spot_part(w.resource::<Holstered>().spot[0], SPOT_X),
                    |w, v| w.resource_mut::<Holstered>().spot[0] = spot_units(v, SPOT_X),
                    |v| format!("{:.0}", spot_units(v, SPOT_X)),
                ),
            ),
            crate::settings::Setting::slider(
                "holstered-camera-z",
                crate::pause::GROUP_MENUS,
                "Holstered camera height",
                "How high the camera sits with your weapon away, in game units: -10 is the drawn shoulder's height; higher numbers raise it over your head.",
                crate::settings::Slider::choice(
                    spot_stops(SPOT_Z),
                    |w| spot_part(w.resource::<Holstered>().spot[1], SPOT_Z),
                    |w, v| w.resource_mut::<Holstered>().spot[1] = spot_units(v, SPOT_Z),
                    |v| format!("{:.0}", spot_units(v, SPOT_Z)),
                ),
            ),
            crate::settings::Setting {
                key: "aim-shoulder-camera",
                group: crate::pause::GROUP_MENUS,
                label: "Closer camera while aiming",
                note: "On: in third person, aiming a gun brings the camera in close behind your right shoulder, set below; letting go takes it back. Off: it stays where it is.",
                switches: "",
                get: |w| w.resource::<Aiming>().on,
                set: |w, on| w.resource_mut::<Aiming>().on = on,
                slider: None,
            },
            crate::settings::Setting::slider(
                "aim-shoulder-camera-x",
                crate::pause::GROUP_MENUS,
                "Aiming camera sideways",
                "How far right of you the camera sits while you aim, in game units (the camera over your shoulder sits at 40 when you do not aim).",
                crate::settings::Slider::choice(
                    spot_stops(SPOT_X),
                    |w| spot_part(w.resource::<Aiming>().spot[0], SPOT_X),
                    |w, v| w.resource_mut::<Aiming>().spot[0] = spot_units(v, SPOT_X),
                    |v| format!("{:.0}", spot_units(v, SPOT_X)),
                ),
            ),
            crate::settings::Setting::slider(
                "aim-shoulder-camera-z",
                crate::pause::GROUP_MENUS,
                "Aiming camera height",
                "How high the camera sits while you aim, in game units: -10 is the shoulder camera's height when you do not aim; higher numbers raise it.",
                crate::settings::Slider::choice(
                    spot_stops(SPOT_Z),
                    |w| spot_part(w.resource::<Aiming>().spot[1], SPOT_Z),
                    |w, v| w.resource_mut::<Aiming>().spot[1] = spot_units(v, SPOT_Z),
                    |v| format!("{:.0}", spot_units(v, SPOT_Z)),
                ),
            ),
            crate::settings::Setting::slider(
                "aim-shoulder-camera-distance",
                crate::pause::GROUP_MENUS,
                "Aiming camera distance",
                "How far behind you the camera sits while you aim, in game units, never farther than the mouse wheel has it (170 at the start).",
                crate::settings::Slider::choice(
                    spot_stops(AIM_DISTANCES),
                    |w| spot_part(w.resource::<Aiming>().distance, AIM_DISTANCES),
                    |w, v| w.resource_mut::<Aiming>().distance = spot_units(v, AIM_DISTANCES),
                    |v| format!("{:.0}", spot_units(v, AIM_DISTANCES)),
                ),
            ),
        ] {
            crate::settings::add_setting(app, s);
        }
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "sneak-bounding-box",
                group: crate::pause::GROUP_MENUS,
                label: "Crouch height collision",
                note: "On: crouching lowers your and human companions' collision to fit under low spaces, holding sneak if the head is blocked. Off: standing height.",
                switches: "",
                get: |w| w.resource::<SneakBoundingBox>().0,
                set: |w, on| w.resource_mut::<SneakBoundingBox>().0 = on,
                slider: None,
            },
        );
    }
}

/// The Sprint row's note (NVF Features › Advanced Movement › Gameplay).
pub const SPRINT_NOTE: &str = "On: hold the Sprint key (set it in Controls) to run faster, spending AP every second; stopping low on AP leaves you out of breath. Off: as in the original.";

/// The Movement Weight dropdown's choice, by its name or its number.
fn movement_weight_pick(w: &mut World, name: &str) -> bool {
    match crate::inertia::movement_weight_by_name(name) {
        Some(weight) => {
            w.resource_mut::<crate::inertia::MovementInertia>().weight = weight;
            true
        }
        None => false,
    }
}

fn init_player(mut commands: Commands, d: Res<PlayWorld>, sim: Res<SimState>, mut near: ResMut<NearAid>) {
    let [x, y, z] = d.eye;
    let mut feet = [x, y, z - EYE_HEIGHT];
    if let Some(name) = near.named.take() {
        match sim.refs.by_edid(&name) {
            Some(id) => near.target = Some(id.0),
            None => warn!("NVF_PLAY_TEST_NEAR: no reference named {name:?} in the load order"),
        }
    }
    if let Some(id) = near.target {
        // Where the reference stands, so physics streams its cells; only in the space played.
        let here = sim.refs.get(FormId(id)).filter(|r| match d.interior {
            Some(cell) => r.cell == Some(FormId(cell)),
            None => r.cell.is_some_and(|c| sim.refs.cell_world.get(&c) == Some(&FormId(d.world))),
        });
        match here {
            Some(r) => {
                (near.pos, near.start) = (Some(r.pos), feet);
                feet = r.pos;
            }
            None => {
                warn!("NVF_PLAY_TEST_NEAR: {id:08X} is not a reference of the cell or worldspace played (use its --cell)");
                near.target = None;
            }
        }
    }
    let mut heading = d.heading_deg.to_radians();
    // An interior start with no position asked for: where `coc` puts the player (physics.md
    // §6.7).
    if let Some(spot) = d.interior.filter(|_| d.start_at_cell_spot && near.target.is_none()).and_then(|c| safe::cell_spot(sim.refs, c)) {
        info!("interior start at the cell's own spot ({:?}): ({:.1}, {:.1}, {:.1}), heading {:.0}°", spot.source, spot.feet[0], spot.feet[1], spot.feet[2], spot.heading.to_degrees());
        (feet, heading) = (spot.feet, spot.heading);
    }
    commands.insert_resource(Player { heading, pitch: d.pitch_deg.to_radians(), eye_height: EYE_HEIGHT, feet, body_eye: None, body_view: None, placed: None });
    let settings = MoveSpeeds::from_settings(sim.forms.setting_f32("fMoveBaseSpeed"), sim.forms.setting_f32("fMoveRunMult"));
    let speeds = MoveSpeeds::OBSERVED;
    info!(
        "player speeds: walk {:.1}, run {:.0} units/s (measured in game; fMoveBaseSpeed and fMoveRunMult give {:.0} and {:.0})",
        speeds.walk, speeds.run, settings.walk, settings.run
    );
    commands.insert_resource(speeds);
}

/// The cursor is grabbed and hidden while playing in a focused window, released in menus
/// and while a script's message box is on screen (its buttons are clickable). Not with
/// `--auto-walk` (a test aid: the window must not hold the desktop's mouse).
///
/// The pointer shows only where it is used: menus (the console, the Pip-Boy, the
/// inventory), message boxes and a conversation's choices. Not while the intro film plays
/// (`crate::intro`) nor while an idle drives the view (the opening's wake-up,
/// [`ViewDriven`]) unless a menu or box is up [design: the owner's playtest of 2026-10-16].
/// The character creator (`crate::creator`) always has it, whatever state the game is in
/// when the opening opens it [owner 2026-10-17: "we should have mouse pointer in this
/// menu"].
///
/// With Input Device = Controller the pointer sleeps until the mouse is used
/// (`crate::pad::pointer`): hidden wherever it would show [design, #2310].
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn grab_cursor(
    state: Res<State<PlayState>>,
    d: Res<PlayWorld>,
    (unattended, hands_on): (Option<Res<crate::test_aid::Unattended>>, Option<Res<crate::test_aid::HandsOn>>),
    hud: Option<Res<crate::script_hud::ScriptHud>>,
    look: Option<Res<crate::dialogue::FreeLook>>,
    over_lock: Option<Res<crate::lockpick::PointerOverLock>>,
    (free_cam, live_tool): (Option<Res<crate::free_cam::FreeCam>>, Option<Res<crate::live_tool::LiveTool>>),
    (intro, view, creator, panel, talk, tweaks, vats, photo): (
        Option<Res<crate::intro::Intro>>,
        Option<Res<ViewDriven>>,
        Option<Res<crate::creator::CreatorMenu>>,
        Option<Res<crate::message_menu::MessagePanel>>,
        Option<Res<crate::dialogue_menu::DialogueMenu>>,
        Option<Res<crate::tweaks::TweakSettings>>,
        Option<Res<crate::vats_mode::VatsMode>>,
        Option<Res<crate::photo_mode::PhotoMode>>,
    ),
    mut windows: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut wanted_before: Local<Option<(bool, bool)>>,
    switches: Option<Res<crate::script_switches::ScriptSwitches>>,
    pad_pointer: Option<Res<crate::pad::pointer::PadPointer>>,
    (glance, phase3f, phase3g, overlay): (
        Option<Res<crate::pipboy::glance::Glance>>,
        Option<Res<crate::codemod_p3f::Phase3fBridge>>,
        Option<Res<crate::codemod_p3g::Phase3gBridge>>,
        Option<Res<crate::bindings::OverlayCapture>>,
    ),
    #[cfg(target_os = "ios")] mut ios_capture: ResMut<IosMouseCapture>,
) {
    let Ok((window, mut cursor)) = windows.single_mut() else { return };
    // A floating shader/debug overlay keeps the world running while freeing the pointer.
    let overlay_open = overlay.is_some_and(|o| o.0);
    // The Pip-Boy glance has the pointer free while it is up (its screen is picked with it);
    // the view does not turn with the mouse then, the walk goes on.
    let glanced = glance.is_some_and(|g| g.open());
    // A modal API 0.3 `ui-menus` panel or the Code Mod DevTools panel unlocks the cursor cleanly.
    let codemod_modal = phase3f.is_some_and(|b| b.has_modal_open())
        || phase3g.is_some_and(|b| b.is_devtools_open());
    // A script's HUD cursor (ToggleHUDCursor, `crate::script_switches`): the pointer shows
    // over the world, free.
    let hud_cursor = switches.is_some_and(|s| s.hud_cursor) && *state.get() == PlayState::Playing;
    // An unattended run leaves the mouse to the desktop, unless whoever watches it takes it
    // (`NVF_PLAY_HANDS_ON`, `crate::test_aid::HandsOn`).
    let driven = d.auto_walk > 0.0 || (unattended.is_some_and(|u| u.0) && !hands_on.is_some_and(|h| h.0));
    let boxed = hud.is_some_and(|h| h.front().is_some());
    // Also while an actor speaks in a conversation (free look, `crate::dialogue`), and
    // kept through a loading screen: the player is back in the world after it.
    // And while the console's free camera flies, also when it holds the world.
    let creating = creator.is_some_and(|c| c.is_open());
    // Photo mode turns its camera with the mouse, also while it holds the world. A live
    // tool (`crate::live_tool`) has the pointer free over the running game.
    let tool = live_tool.is_some_and(|t| t.holds());
    let playing = !creating && !tool && (matches!(*state.get(), PlayState::Playing | PlayState::Loading) || look.is_some_and(|l| l.0) || free_cam.is_some_and(|f| f.active) || photo.is_some_and(|p| p.active));
    let film = intro.as_ref().is_some_and(|i| i.holds_game());
    let scene = view.is_some_and(|v| v.0) && *state.get() != PlayState::Menu && !boxed && !creating;
    // The classic VATS style's target screen has the pointer: its parts and arrows are
    // chosen with it [observed: the owner's screenshots of the original's VATS, 2026-11-10].
    let targeting = vats.is_some_and(|v| v.pointer_wanted());
    let sleeping = crate::pad::pointer::asleep(pad_pointer.as_deref());
    let wanted = overlay_open || (!sleeping && (creating || targeting || glanced || codemod_modal || ((!playing || boxed) && !film && !scene)));
    // Logged when it changes, and when a film starts or ends over a pointer already hidden.
    if *wanted_before != Some((wanted, film)) {
        let why = if sleeping {
            " (the controller has the controls)"
        } else if creating {
            " (the character creator)"
        } else if film && intro.is_some_and(|i| i.playing_script_film()) {
            " (a film)"
        } else if film {
            " (the intro film)"
        } else if scene {
            " (an idle drives the view)"
        } else {
            ""
        };
        info!("pointer: {}{why}", if wanted { "shown" } else { "hidden" });
        *wanted_before = Some((wanted, film));
    }
    let grab = playing && !driven && !boxed && window.focused && !hud_cursor && !targeting && !glanced && !codemod_modal && !overlay_open;
    // Windows cannot lock the cursor in place; confining it still gives raw motion.
    // NativeActivity has no desktop pointer-lock API. Touch supplies look deltas
    // directly; repeatedly requesting a lock makes winit retry/log every frame.
    // UIKit locks the pointer on iPad (IosMouseCapture); winit's grab is unsupported there.
    let mode = match (grab && !cfg!(any(target_os = "android", target_os = "ios")), cfg!(target_os = "windows")) {
        (false, _) => CursorGrabMode::None,
        (true, true) => CursorGrabMode::Confined,
        (true, false) => CursorGrabMode::Locked,
    };
    #[cfg(target_os = "ios")]
    { ios_capture.0 = grab; }
    // Out of focus or under a test aid the mouse is the desktop's: its pointer stays. The
    // lockpicking menu hides the pointer over the lock (`crate::lockpick`).
    // The player's tweak hides it over a message box, worked with the keys then [design: docs/design/tweaks.md].
    // So does its other tweak over a conversation's choices.
    let message_box = tweaks.as_ref().is_some_and(|t| t.no_pointer_in_message_box) && panel.is_some_and(|p| p.view.is_some()) && window.focused && !driven;
    let message_box = message_box || (tweaks.as_ref().is_some_and(|t| t.no_pointer_in_dialogue) && talk.is_some_and(|t| t.view.is_some()) && window.focused && !driven);
    let visible = (cfg!(target_os = "android") || (!grab && (wanted || driven || !window.focused || hud_cursor) && !over_lock.is_some_and(|o| o.0))) && !message_box;
    if !cfg!(target_os = "android") && (cursor.grab_mode != mode || cursor.visible != visible) {
        cursor.grab_mode = mode;
        cursor.visible = visible;
    }
}

type MovementContext<'w> = (
    Option<Res<'w, crate::control::HeldSneakInput>>,
    Option<Res<'w, crate::pad::TouchDeviceSwitch>>,
    Option<Res<'w, crate::touch_movement::TouchMovementInput>>,
    Option<Res<'w, crate::tweaks::TweakSettings>>,
);

type MoveGateContext<'w> = (
    Option<Res<'w, ViewDriven>>,
    Option<Res<'w, crate::codemod_p2b::CameraLayerState>>,
    Option<Res<'w, crate::codemod_p3f::Phase3fBridge>>,
    Option<Res<'w, crate::codemod_p3g::Phase3gBridge>>,
);

/// The movement controls: Forward, Back, Slide Left and Right; running unless Run is held
/// while Always Run is on (and the other way round); Auto Move walks forward until
/// Forward or Back is pressed [hypothesis]; Jump.
pub fn read_input(
    input: ControlInput,
    state: Res<State<PlayState>>,
    mut control: ResMut<PlayerControl>,
    mut intent: ResMut<MoveIntent>,
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    (driven, cam_layers, phase3f, phase3g): MoveGateContext<'_>,
    (held_sneak, touch_switch, touch_move, tweaks): MovementContext<'_>,
) {
    // All early-return paths publish neutral Jump, including a loading/arm cover.
    JUMP_HELD.store(false, std::sync::atomic::Ordering::Relaxed);
    if *state.get() != PlayState::Playing || input.platform_capture.as_ref().is_some_and(|g| !g.allows_actions()) {
        *intent = MoveIntent::default();
        return;
    }
    if driven.is_some_and(|d| d.0)
        || cam_layers.as_deref().is_some_and(|c| c.locks_player_movement())
        || phase3f.as_deref().is_some_and(|b| b.has_modal_open())
        || phase3g.as_deref().is_some_and(|b| b.is_devtools_open())
    {
        // An animation has the view: the player stays where it plays it.
        control.auto_move = false;
        *intent = MoveIntent::default();
        return;
    }
    if seat.hold.is_some() {
        // Held by furniture: no movement; a movement control asks to get up, unless a
        // game played from the seat has the keys (`PlayerSeat::game`).
        let moving = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight, Control::Jump];
        if !seat.game && moving.into_iter().any(|c| input.just_pressed(c)) {
            seat.leave = true;
        }
        control.auto_move = false;
        *intent = MoveIntent::default();
        return;
    }
    intent.analog_scale = 1.0;
    let touch_axes = touch_move.as_deref().map_or(Vec2::ZERO, |m| m.admitted(&input, touch_switch.as_deref()));
    let axis = |plus: Control, minus: Control| input.digital_movement_pressed(plus) as i32 as f32 - input.digital_movement_pressed(minus) as i32 as f32;
    if control.auto_move && (input.just_pressed(Control::Forward) || input.just_pressed(Control::Back)) {
        control.auto_move = false;
    }
    intent.forward = if control.auto_move { 1.0 } else { axis(Control::Forward, Control::Back) };
    intent.right = axis(Control::SlideRight, Control::SlideLeft);
    intent.walk = control.always_run == input.pressed(Control::Run);
    intent.walk_by_push = false;
    // A controller's left stick moves the way it is pushed; pushed a little the player
    // walks (with Always Run on) [design, `crate::pad`].
    if let Some(v) = input.move_stick().filter(|v| *v != Vec2::ZERO) {
        if !control.auto_move {
            intent.forward = v.y;
        }
        intent.right = v.x;
        if control.always_run && v.length() < crate::pad::STICK_WALK_BELOW {
            intent.walk_by_push = !intent.walk;
            intent.walk = true;
        }
    }
    // Even opposing physical directions own movement rather than reviving touch.
    let digital_direction = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight].into_iter().any(|c| input.digital_movement_pressed(c));
    if touch_axes != Vec2::ZERO && !digital_direction {
        if !control.auto_move {
            intent.forward = touch_axes.y; intent.right = touch_axes.x;
            intent.analog_scale = touch_axes.length().min(1.0);
            if control.always_run && touch_axes.length() < crate::pad::STICK_WALK_BELOW { intent.walk_by_push = !intent.walk; intent.walk = true; }
        } else { intent.right = touch_axes.x; }
    }
    intent.sneak = held_sneak.as_deref().map_or(control.sneak, |held| {
        held.effective(control.sneak, input.virtual_action_allowed(Control::CrouchSneak)
            && touch_switch.as_deref().is_none_or(crate::pad::TouchDeviceSwitch::allows_actions))
    });
    // The player's tweak: holding Jump jumps again on landing [design: docs/design/tweaks.md].
    let repeat = tweaks.as_ref().is_some_and(|t| t.repeat_jumping);
    if input.just_pressed(Control::Jump) || (repeat && input.pressed(Control::Jump)) {
        intent.jump = true;
    }
    JUMP_HELD.store(input.pressed(Control::Jump), std::sync::atomic::Ordering::Relaxed);
}

/// Actors walked by another system whose moves are planned on the compute pool when at
/// least this many move, one actor a task ([`MOVE_CHUNK`]). A plan costs far more than a
/// task on the pool: about 0.44 ms on a Steam Deck in Novac (parry's hull queries against
/// the town's collision), where 6.3 actors were walked a step and, from 8 in chunks of 4,
/// all planned in turn on this thread: `phys::npc_plan` 2.76 ms a frame, 1.66 ms from 1
/// actor in chunks of 1, 1.76 ms in chunks of 2 [observed, #3924]. One actor a task also
/// keeps a slow move (#1797) from holding others in its chunk [design].
const PARALLEL_MOVES: usize = 2;
const MOVE_CHUNK: usize = 1;

/// While the player aims (Block held with a weapon out) they move at walking speed, not
/// running, and the body walks [design: the owner's wish, playtest of 2026-10-11, "reduced
/// to walk speed while aiming"; the original's rule is not captured]. Sneaking still
/// slows the walk. NPCs that aim are for the combat AI (docs/design/combat-ai.md, open).
pub fn aiming_walks(control: Res<PlayerControl>, mut intent: ResMut<MoveIntent>, mut was: Local<bool>, tweaks: Option<Res<crate::tweaks::TweakSettings>>) {
    // The player's tweak keeps the pace while aiming or blocking [design: docs/design/tweaks.md].
    let aiming = control.aiming && control.weapon_out && !tweaks.is_some_and(|t| t.no_aiming_slowdown);
    if aiming && !intent.walk {
        intent.walk = true;
    }
    if aiming != *was {
        *was = aiming;
        info!("aiming: {}", if aiming { "the player moves at walking speed" } else { "over, running speed again" });
    }
}

/// Over-encumbered, the player can only walk [observed: with capacity 200 the player
/// walked at 85 units/s carrying 201 and more, xNVSE capture `cl_b_encumbrance_speed`,
/// docs/spec-notes/simulation.md §3; the owner's playtest list 5 item 21]. Not in god
/// mode [hypothesis: the original's tgm lifts the carry limit]. The weight is read twice
/// a second [design].
/// The player is over the carry limit now (for the Overencumbered Running tweak,
/// `crate::tweaks`) [design: docs/design/tweaks.md].
pub static OVERENCUMBERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn encumbered_walks(time: Res<Time>, sim: Option<ResMut<crate::sim::SimState>>, mut intent: ResMut<MoveIntent>, mut st: Local<(f32, bool)>, tweaks: Option<Res<crate::tweaks::TweakSettings>>, grab: Option<Res<crate::grab::GrabState>>) {
    let Some(mut sim) = sim else { return };
    st.0 -= time.delta_secs();
    if st.0 <= 0.0 {
        st.0 = ENCUMBRANCE_CHECK;
        let mut e = sim.world.encumbrance(fnv_sim::FormId::PLAYER_REF).ok();
        // The player's tweak: an item held up by the grab weighs as if carried [design: docs/design/tweaks.md].
        let held = grab.as_ref().and_then(|g| g.held.as_ref()).filter(|_| tweaks.as_ref().is_some_and(|t| t.grabbed_weighs)).map(|h| h.on);
        if let (Some(e), Some(fnv_phys::GripOn::Ref(id))) = (e.as_mut(), held) {
            let id = fnv_sim::FormId(id);
            let base = sim.base_of(id.0);
            let weight = base.and_then(|b| sim.forms.item(b)).and_then(|i| i.weight).unwrap_or(0.0);
            let count = sim.world.peek(id).map(|s| s.count).or_else(|| base.map(|b| sim.forms.placed_count(b, sim.refs.get(id).and_then(|p| p.count)))).unwrap_or(1);
            e.weight += f64::from(weight) * f64::from(count.max(1));
            e.over |= e.weight > e.capacity;
        }
        let over = e.as_ref().is_some_and(|e| e.over) && !crate::combat::god_mode();
        if over != st.1 {
            st.1 = over;
            match (over, e) {
                (true, Some(e)) => info!("encumbrance: {:.1} / {:.0}, over the limit: the player walks", e.weight, e.capacity),
                _ => info!("encumbrance: within the limit (or god mode), running again"),
            }
        }
    }
    OVERENCUMBERED.store(st.1, std::sync::atomic::Ordering::Relaxed);
    // The player's tweak lets them run, paying Action Points (`crate::tweaks::ap_costs`).
    if st.1 && !intent.walk && !tweaks.is_some_and(|t| t.run_overencumbered) {
        intent.walk = true;
    }
}

/// While `SetPCToddler 1` is active (Fallout 3 / TTW childhood), mirror the flag into
/// [`PlayerToddler`] and force walking pace so a toddler moves at toddler walk speed rather
/// than running at adult run speed [hypothesis: `docs/spec-notes/pc-toddler-young.md`].
pub fn toddler_walks(script: Option<Res<crate::script::ScriptState>>, mut toddler: ResMut<PlayerToddler>, mut intent: ResMut<MoveIntent>) {
    let active = script.as_ref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.pc_toddler());
    if active != toddler.active {
        toddler.active = active;
        if !active {
            toddler.clip_walk_speed = None;
        }
        info!("toddler: {}", if active { "SetPCToddler on, moving at toddler walk pace" } else { "SetPCToddler off, normal movement again" });
    }
    if active && !intent.walk {
        intent.walk = true;
    }
}

/// While the player flinches from a staggering hit (`crate::combat`, crippled-limbs.md
/// §3) they do not walk or jump: the hit's stagger holds them where they stand, as it
/// holds NPCs and creatures (`nvforever` residents.rs) [design: owner's playtest list 7
/// item 13, "npcs/creatures and the player should be stopped from moving whilst a
/// crippled animation or stagger is currently playing"].
pub fn flinch_holds_walk(combat: Option<Res<crate::combat::Combat>>, mut intent: ResMut<MoveIntent>, mut held: Local<bool>) {
    let now = combat.is_some_and(|c| c.player_flinching());
    if now != *held {
        *held = now;
        if now {
            info!("player: held where they stand while they flinch");
        }
    }
    if now && (intent.forward != 0.0 || intent.right != 0.0 || intent.jump) {
        (intent.forward, intent.right, intent.jump) = (0.0, 0.0, false);
    }
}

/// Seconds between reads of the player's carried weight ([`encumbered_walks`]).
const ENCUMBRANCE_CHECK: f32 = 0.5;

/// A share of the running speed the player keeps: below 1 with a two-handed weapon drawn
/// (`crate::combat`, the owner's playtest list 5 item 61). Walking is not slowed.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct RunPace(pub f32);

impl Default for RunPace {
    fn default() -> Self {
        RunPace(1.0)
    }
}

/// A share of the player's speed, walking and running, kept while a reload runs
/// (`crate::combat::reload_pace`); 1 otherwise or with the setting off.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ReloadPace(pub f32);

impl Default for ReloadPace {
    fn default() -> Self {
        ReloadPace(1.0)
    }
}

/// The step's settings: the tweaks, the console's control of the player, and what the other
/// co-op players are doing ([`crate::coop_hold`]).
/// What takes the mouse look away from the player: the free camera, Photo Mode and a live tool.
type LookHolds<'w> = (
    Option<Res<'w, crate::free_cam::FreeCam>>,
    Option<Res<'w, crate::photo_mode::PhotoMode>>,
    Option<Res<'w, crate::live_tool::LiveTool>>,
    Option<Res<'w, crate::codemod_p3f::Phase3fBridge>>,
    Option<Res<'w, crate::codemod_p3g::Phase3gBridge>>,
);
/// The seat, landings, code-mod movement hooks and code-mod root motion (Code Mods 0.4).
type StepHooks<'w> = (
    ResMut<'w, crate::furniture::PlayerSeat>,
    MessageWriter<'w, crate::rumble::Landed>,
    Option<ResMut<'w, crate::codemod_p2b::Phase2bEventQueue>>,
    Option<Res<'w, crate::codemod_p4a::RootMotionOverride>>,
);

/// The step's blocks, collision switch and inertia, and what VATS holds (#8919).
type StepHolds<'w, 's> = (
    Option<ResMut<'w, crate::blocking::ActorBlocks>>,
    Res<'w, NoClip>,
    ResMut<'w, crate::inertia::MovementInertia>,
    Option<Res<'w, crate::vats_mode::VatsMode>>,
    Local<'s, VatsWatch>,
);

type StepSettings<'w> = (
    Option<Res<'w, crate::tweaks::TweakSettings>>,
    Option<ResMut<'w, PlayerControl>>,
    Option<Res<'w, crate::coop_hold::CoopHold>>,
    Option<Res<'w, crate::phys::deferred::PhysStepOffChain>>,
);

/// What slows or speeds the player's steps: crippled legs, a two-handed weapon's run, the
/// Modify Run Speed perks, a reload, Speed Mult and body armour, and `SetPCToddler`.
type Paces<'w> = (
    Option<Res<'w, crate::combat::PlayerLimbs>>,
    Option<Res<'w, RunPace>>,
    Option<Res<'w, PerkSpeed>>,
    Option<Res<'w, ReloadPace>>,
    Option<Res<'w, StatSpeed>>,
    Option<Res<'w, PlayerToddler>>,
    Sprinting<'w>,
);

/// Sprint's share and speed (`crate::sprint`): from the gait's speed to a multiple of the run's.
type Sprinting<'w> = (Option<Res<'w, crate::stance::StanceMotion>>, Option<Res<'w, crate::sprint::SprintTuning>>);

/// Turbo's clock for the player, and where the steps' cost is measured: `--log-frame-times`'
/// counts and the physics rate's guard (`crate::phys_load::Meter`).
type Meters<'w> = (Option<Res<'w, crate::script::PlayerTimeScale>>, Option<ResMut<'w, crate::phys_load::PhysLoad>>, Option<ResMut<'w, crate::phys_rate::PhysRate>>);

/// The player's Speed Mult and body armour's factor on its movement, walking, running
/// and sneaking, as people's (`fnv_game::Game::move_speed_mult`, `crate::combat`'s
/// `stat_speed`; actors.md §8.10, issue #1364).
/// The second number is the player's Agility Scales Jump Height tweak, a factor on the
/// jump height (1 with the tweak off); the third the Armor Causes Sinking tweak's sinking
/// speed in water, units a second (0 off) [design: docs/design/tweaks.md].
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct StatSpeed(pub f32, pub f32, pub f32);

impl Default for StatSpeed {
    fn default() -> Self {
        StatSpeed(1.0, 1.0, 0.0)
    }
}

/// The player's Modify Run Speed perks' factor on its movement, walking, running and
/// sneaking (`crate::combat`'s `perk_speed`; perk-entry-points.md §8).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct PerkSpeed(pub f32);

impl Default for PerkSpeed {
    fn default() -> Self {
        PerkSpeed(1.0)
    }
}

/// What the player's attack clip carries them through (docs/spec-notes/actors.md §8.13):
/// the body's attack clip whose `Bip01` travels (Legion Assault's
/// `h2hattackcustom1power.kf`, 332 units forward; the forward power attacks) gives the
/// player its root's travel, added every frame by the body (nvforever `player_body`).
/// `step` moves the character by the travel owed, spread over its physics steps, as well
/// as where the player walks; walls and actors stop it as they stop walking. Travel, not
/// a velocity, so a long frame after a short one moves the player the clip's own travel
/// (review of #1209).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct Lunge {
    /// Game-space travel (x, y, units) the clip has carried the player by that the
    /// physics steps have not moved yet.
    pub owed: [f32; 2],
    /// An attack clip that carries the player plays now.
    pub carrying: bool,
    /// Where the feet were when it started, for the log at its end.
    from: Option<[f32; 3]>,
    /// A melee blow's knockback on the player and its seconds left
    /// (`crate::combat::Knockback`), with where the feet were when it began.
    knock: Option<(crate::combat::Knockback, f32, Option<[f32; 3]>)>,
}

/// What VATS holds of the player's ground movement this frame (#8919, docs/design/
/// vats-mode.md §11.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct VatsHold {
    /// Held where they stand: no glide, push, knockback or ranged attack clip moves them.
    pub on: bool,
    /// An attack clip's travel still carries them (melee swings, whose approach is theirs).
    pub carry: bool,
}

/// [`VatsHold`] for the frame: held while the mode holds the player
/// ([`crate::vats_mode::VatsMode::holds_player`]) and no movement key is asked for (the
/// Dead Eye style lets the player walk on purpose; the classic style clears the keys
/// itself).
pub(crate) fn vats_hold(vats: Option<&crate::vats_mode::VatsMode>, intent: &MoveIntent) -> VatsHold {
    let Some(v) = vats.filter(|v| v.holds_player()) else { return VatsHold { on: false, carry: true } };
    let keyed = intent.forward != 0.0 || intent.right != 0.0;
    VatsHold { on: !keyed, carry: keyed || v.melee_playing() }
}

/// Where the player stood when VATS opened, and the shots logged since (#8919): one line
/// at opening, at each shot and at closing with the player's place and speed.
#[derive(Debug, Default)]
pub(crate) struct VatsWatch {
    from: Option<[f32; 3]>,
    shots: u32,
    /// A script's `SetActorVelocity` dropped by the hold was logged since VATS opened: one
    /// line a stay, not one a frame from a script that asks every frame.
    script_dropped: bool,
}

impl VatsWatch {
    /// Log what changed since the last frame: `feet` and `velocity` (horizontal, units/s)
    /// are the character's before this frame's steps.
    fn see(&mut self, vats: Option<&crate::vats_mode::VatsMode>, feet: [f32; 3], velocity: [f32; 2], held: bool) {
        let on = vats.is_some_and(crate::vats_mode::VatsMode::active);
        let speed = velocity[0].hypot(velocity[1]);
        match (self.from, on) {
            (None, true) => {
                self.from = Some(feet);
                self.shots = 0;
                self.script_dropped = false;
                let how = if held { "held still" } else { "free to walk" };
                info!("vats mode: the player at ({:.0}, {:.0}, {:.0}), moving {speed:.0} units/s on opening ({how})", feet[0], feet[1], feet[2]);
            }
            (Some(from), true) => {
                let shots = vats.map_or(0, crate::vats_mode::VatsMode::shots_fired);
                if shots > self.shots {
                    self.shots = shots;
                    let moved = (feet[0] - from[0]).hypot(feet[1] - from[1]);
                    info!("vats mode: shot {shots}: the player {moved:.0} units from where VATS opened, moving {speed:.0} units/s");
                }
            }
            (Some(from), false) => {
                self.from = None;
                let moved = (feet[0] - from[0]).hypot(feet[1] - from[1]);
                info!("vats mode: closing: the player at ({:.0}, {:.0}, {:.0}), {moved:.0} units from where VATS opened, moving {speed:.0} units/s", feet[0], feet[1], feet[2]);
            }
            (None, false) => {}
        }
    }
}

impl Lunge {
    /// Be pushed back by `k`; a new knockback takes over from one still going [design].
    pub fn knock(&mut self, k: crate::combat::Knockback) {
        self.knock = Some((k, k.secs, None));
    }

    /// The knockback's velocity (game x, y) over a step of `dt` seconds at `feet`, using
    /// that time up; logged when it ends.
    fn knock_step(&mut self, dt: f32, feet: [f32; 3]) -> [f32; 2] {
        let Some((k, left, from)) = self.knock.as_mut() else { return [0.0; 2] };
        let from = *from.get_or_insert(feet);
        if *left <= 0.0 || dt <= 0.0 {
            info!("player: knockback done: {:.0} units of {:.0} from where it started", (feet[0] - from[0]).hypot(feet[1] - from[1]), k.distance());
            self.knock = None;
            return [0.0; 2];
        }
        let v = k.step(*left, dt) / dt;
        *left -= dt;
        [k.dir[0] * v, k.dir[1] * v]
    }
}

/// Melee blows' knockbacks on the player start here (`Lunge::knock`).
fn take_knockbacks(knocks: Option<MessageReader<crate::combat::Knockback>>, mut lunge: ResMut<Lunge>) {
    let Some(mut knocks) = knocks else { return };
    for k in knocks.read().filter(|k| k.form_id == FormId::PLAYER_REF.0) {
        info!("player: knocked back at {:.0} units/s for {:.2} s ({:.0} units)", k.speed, k.secs, k.distance());
        lunge.knock(*k);
    }
}

/// Optional mobile sensor contribution, in view radians (+x right, +y down).
/// The producer replaces it each frame; it never changes physical input ownership.
#[derive(Resource, Default, Clone, Copy)]
pub struct GyroLook {
    pub radians: Vec2,
}

type LookContext<'w, 's> = (
    Option<Res<'w, crate::dialogue_zoom::DialogueZoom>>,
    Option<Res<'w, crate::script_switches::ScriptSwitches>>,
    Local<'s, DialogueMouseGuard>,
    Option<Res<'w, GyroLook>>,
    Option<Res<'w, crate::pad::PlatformInputGate>>,
    Option<Res<'w, crate::pad::TouchDeviceSwitch>>,
    Option<Res<'w, crate::controller_aim::Options>>,
    Option<Res<'w, crate::aim_zoom::AimZoom>>,
);

/// How fast the Smooth Camera tweak's look catches up with the input, per second (ours)
/// [design: docs/design/tweaks.md].
const SMOOTH_LOOK_RATE: f32 = 8.0;

/// The pads, the game and real clocks and VATS mode (the aim's clock while marking, #6873).
type LookClocks<'w, 's> = (crate::pad::ActionPads<'w, 's>, Res<'w, Time>, Option<Res<'w, crate::vats_mode::VatsMode>>, Option<Res<'w, Time<Real>>>);

/// Mouse look while the cursor is grabbed, or with a controller working the controls the
/// right stick's (`crate::pad`); after the Toggle POV hold it circles the camera instead
/// (control.rs). Not while a script has locked looking: the view stays where it is
/// [documented: GECK wiki DisablePlayerControls, LookingFlag], the input's turn still told
/// to GetCameraMovement ([`LookTurn`], #8451).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn mouse_look(
    motion: Res<AccumulatedMouseMotion>,
    (pads, time, vats, real): LookClocks<'_, '_>,
    state: Res<State<PlayState>>,
    bindings: Res<Bindings>,
    #[cfg(not(target_os = "ios"))]
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    #[cfg(target_os = "ios")]
    ios_capture: Res<IosMouseCapture>,
    look: Option<Res<crate::dialogue::FreeLook>>,
    locks: Res<crate::control::ControlLocks>,
    mut control: ResMut<PlayerControl>,
    mut player: ResMut<Player>,
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    driven: Option<Res<ViewDriven>>,
    (free_cam, photo, live_tool, phase3f, phase3g): LookHolds<'_>,
    kill_cam: Option<Res<crate::kill_cam::KillCam>>,
    assist: Option<Res<crate::aim_assist::AimAssistState>>,
    (talk, switches, mut mouse_guard, gyro, platform, touch_switch, controller_aim, ads): LookContext<'_, '_>,
    (tweaks, mut smooth, without_focus, vanity, mut turned): (Option<Res<crate::tweaks::TweakSettings>>, Local<Vec2>, Option<Res<crate::split_screen::PlayerTwo>>, Option<Res<crate::vanity::Vanity>>, Option<ResMut<LookTurn>>),
) {
    // Nothing turned the view until the look below does (every early return included).
    if let Some(t) = turned.as_deref_mut() {
        t.0 = [0.0; 2];
    }
    if platform.as_deref().is_some_and(|gate| !gate.allows_actions()) { *smooth = Vec2::ZERO; return; }
    let dialogue = *state.get() == PlayState::Dialogue;
    // Android touch-look is available without an unsupported OS cursor lock.
    #[cfg(not(target_os = "ios"))]
    let grabbed = cfg!(target_os = "android") || look_input_on(&cursor, without_focus.is_some());
    // iPad: UIKit's pointer lock stands in for the cursor grab (IosMouseCapture).
    #[cfg(target_os = "ios")]
    let grabbed = ios_capture.0 || without_focus.is_some();
    let playing = *state.get() == PlayState::Playing || look.is_some_and(|l| l.0);
    let mouse_delta = mouse_guard.filter(motion.delta, grabbed && playing, dialogue);
    // Discard the Smooth Camera remainder when a script locks looking: nothing should
    // turn the player after the lock is released. The frame's input still reaches the
    // scripts' GetCameraMovement below, the view staying where it is (#8451).
    let held = locks.looking;
    if held {
        *smooth = Vec2::ZERO;
    }
    // A zoomed conversation locks the view: the mouse moves only the cursor, even if the
    // capture has not caught up yet (`dialogue::sync_state` frees the pointer), and the
    // right stick does not turn it either [owner decision 2026-11-13, #2254;
    // `crate::dialogue_look::view_locked`].
    if dialogue && talk.as_deref().is_some_and(crate::dialogue_look::view_locked) {
        return;
    }
    // The classic VATS style turns the view itself (`crate::vats_mode`, vats-classic.md §5).
    if vats.as_deref().is_some_and(|v| v.holds_view()) {
        return;
    }
    // The console's free camera takes the mouse (`crate::free_cam`), and so do photo mode
    // (`crate::photo_mode`) and the weapon wheel while it is open (`crate::weapon_wheel`);
    // a playing kill camera holds it (`crate::kill_cam`). A script's HUD cursor has the
    // mouse too (ToggleHUDCursor, `crate::script_switches`), a live tool its panel
    // (`crate::live_tool`; the right stick does not turn the view either), an open
    // modal `ui-menus` panel (`crate::codemod_p3f`), and the Code Mod DevTools
    // panel (`crate::codemod_p3g`).
    if driven.is_some_and(|d| d.0)
        || free_cam.is_some_and(|f| f.on)
        || photo.is_some_and(|p| p.on)
        || live_tool.is_some_and(|t| t.holds())
        || control.wheel
        || kill_cam.is_some_and(|k| k.active())
        || switches.as_deref().is_some_and(|s| s.hud_cursor)
        || phase3f.as_deref().is_some_and(|b| b.has_modal_open())
        || phase3g.as_deref().is_some_and(|b| b.is_devtools_open())
    {
        return;
    }
    // The right stick's turn this frame, as mouse counts of a thousandth of a radian
    // (`crate::bindings::LOOK_SPEED_HORIZONTAL`), pushed a little turning slowly
    // (squared) [design], slower on a nearby hostile (`crate::aim_assist`; never the
    // mouse).
    // With the player's Keyboard and Mouse With a Controller tweak, a mouse that moves
    // looks as the mouse does [design: docs/design/tweaks.md].
    let mouse_too = crate::bindings::keys_with_pad() && motion.delta != Vec2::ZERO;
    let (delta, s) = if bindings.device == crate::bindings::InputDevice::Controller && !mouse_too {
        let v = crate::pad::stick(&pads, false);
        // The player's tweak: the turn grows straight with the push past the dead zone,
        // not with its square, so a small push turns at once [design: docs/design/tweaks.md].
        let linear = tweaks.as_ref().is_some_and(|t| t.responsive_stick);
        let dz = pads.dead_zone(false);
        let curve = |x: f32| if linear { x.signum() * ((x.abs() - dz) / (1.0 - dz).max(0.01)).max(0.0) } else { x * x.abs() };
        // The Controls tab's Stick Sensitivity scales the stick's look speeds.
        let ads_scale = if cfg!(any(target_os = "android", test)) {
            controller_aim.as_deref().map_or(1.0, |o| o.look_scale(ads.as_deref().is_some_and(|a| a.aimed)))
        } else {
            1.0
        };
        // Aiming while VATS mode marks, the stick turns the view at its usual pace on the
        // real clock, the world still slowed (#6873, vats-mode.md §11.5); the mouse's turn
        // takes no clock.
        let clock = if control.aiming { crate::vats_mode::aim_seconds_in(vats.as_deref(), time.delta_secs(), real.as_ref().map_or(0.0, |r| r.delta_secs())) } else { time.delta_secs() };
        let dt = clock * assist.map_or(1.0, |a| a.look_scale) * bindings.stick_sensitivity * ads_scale;
        (Vec2::new(curve(v.x) * bindings.look_speed[0] * dt, -curve(v.y) * bindings.look_speed[1] * dt), STICK_LOOK_RADIANS)
    } else {
        // The axes ToggleMouseMovement left on (`crate::script_switches`).
        (switches.as_deref().map_or(mouse_delta, |s| s.look(mouse_delta)), bindings.mouse_sensitivity)
    };
    // The Controls tab's Vertical Sensitivity of the device in use (#2201).
    let delta = vertical_scaled(delta, bindings.vertical_sensitivity());
    // The player's tweak: the look eases after the mouse or stick, a cinematic camera;
    // not while aiming [design: docs/design/tweaks.md].
    let smoothing = !held && tweaks.as_ref().is_some_and(|t| t.smooth_look) && !control.aiming;
    let delta = if smoothing {
        *smooth += delta;
        let out = *smooth * (1.0 - (-time.delta_secs() * SMOOTH_LOOK_RATE).exp());
        *smooth -= out;
        if smooth.length() < 1e-3 {
            *smooth = Vec2::ZERO;
        }
        out
    } else {
        *smooth = Vec2::ZERO;
        delta
    };
    // Device-only Tweaks precede mixing independently signed sensor radians.
    let delta = Vec2::new(delta.x * tweaks.as_ref().map_or(1.0, |t| t.horizontal_look as f32), delta.y);
    let delta = if tweaks.as_ref().is_some_and(|t| t.invert_x) { Vec2::new(-delta.x, delta.y) } else { delta };
    let delta = match tweaks.as_deref().filter(|_| control.aiming && control.weapon_out) {
        Some(t) => delta * Vec2::new(t.aim_turn_x, t.aim_turn_y),
        None => delta,
    };
    let gyro_radians = if bindings.device == crate::bindings::InputDevice::KeyboardMouse
        && !dialogue
        && touch_switch.as_deref().is_none_or(crate::pad::TouchDeviceSwitch::allows_actions)
    {
        gyro.as_deref()
            .filter(|g| g.radians.is_finite() && g.radians.abs().max_element() <= 1.0)
            .map_or(Vec2::ZERO, |g| switches.as_deref().map_or(g.radians, |s| s.look(g.radians)))
    } else {
        Vec2::ZERO
    };
    // Main's device Aim Sensitivity (or Monitor Distance 0% Pixel Velocity Match when
    // enabled) follows the actual zoom. Apply it before mixing sensor radians, which already
    // have their own ADS gain/signs.
    let aim_mult = if bindings.aim_pixel_velocity() {
        ads.as_deref().map_or(1.0, crate::aim_zoom::AimZoom::pixel_velocity_scale)
    } else {
        aim_scale(bindings.aim_sensitivity(), ads.as_deref().map_or(0.0, crate::aim_zoom::AimZoom::share))
    };
    let s = s * aim_mult;
    let (delta, s, inv) = if gyro_radians != Vec2::ZERO {
        // Invert device counts before mixing: gyro has its own independent signs.
        let device = Vec2::new(delta.x, if bindings.invert_y { -delta.y } else { delta.y });
        (device * s + gyro_radians, 1.0, false)
    } else {
        (delta, s, bindings.invert_y)
    };
    if !grabbed || !playing || delta == Vec2::ZERO {
        return;
    }
    // Looking locked by a script (DisablePlayerControls): the view does not turn, but the
    // scripts still read the turn the input asked for, as mods that steer something else
    // with the mouse while the view is held do (HipControl's weapon editor, #8451)
    // [hypothesis: observer check 8451-get-camera-movement-while-looking-disabled].
    if held {
        if let Some(t) = turned.as_deref_mut() {
            t.0 = asked_turn(delta, s, inv);
        }
        return;
    }
    // A conversation's zoom as it eases out: the picture moves as far as it does unzoomed.
    let s = s * talk.as_deref().map_or(1.0, crate::dialogue_zoom::DialogueZoom::look_scale);
    // Toggle View held on a controller with the right stick zooming (`crate::control::stick_zoom`,
    // #8014): the stick neither circles the camera nor turns the view.
    if control.orbit.held && control.orbit.zooming && bindings.device == crate::bindings::InputDevice::Controller && !mouse_too {
        return;
    }
    if control.orbit.looks_around_player() {
        // The player's tweak: a controller turns the circling camera twice as fast [design: docs/design/tweaks.md].
        let fast = bindings.device == crate::bindings::InputDevice::Controller && tweaks.as_ref().is_some_and(|t| t.faster_pad_orbit);
        let delta = if fast { delta * 2.0 } else { delta };
        // The vanity camera on a key: the mouse swings it as its rows ask (`crate::vanity::swing`).
        let delta = crate::vanity::swing(delta, vanity.as_deref(), bindings.device == crate::bindings::InputDevice::Controller && !mouse_too);
        let o = &mut control.orbit;
        let (yaw, pitch) = look_with(o.yaw, o.pitch, delta, s, inv);
        // Keep the yaw in (−π, π] so the swing back takes the short way.
        o.yaw = (yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        o.pitch = pitch;
        o.moved = true;
        return;
    }
    if control.orbit.free && control.talk_camera == 0.0 {
        // The detached camera (`crate::control::detach_camera`): the camera turns, the
        // player does not.
        let (yaw, pitch) = look_with(control.orbit.yaw, player.pitch, delta, s, inv);
        control.orbit.yaw = crate::control::wrap_angle(yaw);
        player.pitch = pitch;
        return;
    }
    let before = (player.heading, player.pitch);
    (player.heading, player.pitch) = look_with(player.heading, player.pitch, delta, s, inv);
    if let Some(t) = turned.as_deref_mut() {
        t.0 = look_turn(before, (player.heading, player.pitch));
    }
    if seat.hold.is_some() {
        // Held by furniture: what was asked for, for a holder with a frame of its own.
        let dy = if inv { -delta.y } else { delta.y };
        seat.look[0] += delta.x * s;
        seat.look[1] -= dy * s;
    }
}

/// Discard dialogue capture-transition motion in the current and following input frame:
/// the window backend applies capture asynchronously [design, #2254; grab_cursor and
/// Bevy bevy_winit::system::changed_cursor_options]. This is a guard, not a measured artifact.
#[derive(Default)]
pub(crate) struct DialogueMouseGuard {
    active: bool,
    settling: u8,
}

/// Ignore the transition frame and the next input frame [design, #2254].
const DIALOGUE_CURSOR_SETTLE_FRAMES: u8 = 2;

impl DialogueMouseGuard {
    pub(crate) fn filter(&mut self, delta: Vec2, active: bool, dialogue: bool) -> Vec2 {
        if dialogue && active != self.active {
            self.settling = DIALOGUE_CURSOR_SETTLE_FRAMES;
        }
        self.active = active;
        let settling = self.settling > 0;
        self.settling = self.settling.saturating_sub(1);
        if dialogue && settling { Vec2::ZERO } else { delta }
    }
}

/// `delta` (mouse counts, or the right stick's turn) with its vertical part times
/// `vertical`, the Controls tab's Vertical Sensitivity of the device in use [design:
/// #2201]; 1 leaves it exactly as it is.
pub fn vertical_scaled(delta: Vec2, vertical: f32) -> Vec2 {
    Vec2::new(delta.x, delta.y * vertical)
}

/// What the look's radians per count are multiplied by for `aim`, the Controls tab's Aim
/// Sensitivity of the device in use, with the view `zoomed` of the way to the aim's zoom
/// (`crate::aim_zoom::AimZoom::share`: 0 unzoomed, 1 down the sights or through a scope)
/// [design: owner 2026-11-15]. Exactly 1 unzoomed, and at an Aim Sensitivity of 1 (the
/// look as before); `aim` at the full zoom, in step with the zoom between.
pub fn aim_scale(aim: f32, zoomed: f32) -> f32 {
    1.0 + (aim - 1.0) * zoomed.clamp(0.0, 1.0)
}

/// Radians per unit of the right stick's turn (a look speed of 1000 turns a radian a
/// second) [hypothesis, `crate::bindings::LOOK_SPEED_HORIZONTAL`].
const STICK_LOOK_RADIANS: f32 = 0.001;

/// Put the character on the ground under the start position once the cells around it are
/// loaded ([`PhysState::ready_around`]: a save made on a walkway whose reference lies in
/// the next square loads on it, #1103): a ray down from the start eye, else (outdoors)
/// from far above (a start under the terrain). Indoors with nothing below, the start moves to the nearest door arrival into
/// the cell ([`safe`]). With the `NVF_PLAY_TEST_NEAR` aid, a standing spot next to its
/// reference replaces the start.
fn place_initial(mut phys: ResMut<PhysState>, mut player: ResMut<Player>, mut near: ResMut<NearAid>, sim: Res<SimState>) {
    if phys.player.is_some() || !phys.ready_around(player.feet) {
        return;
    }
    if let (Some(id), Some(pos)) = (near.target, near.pos.take()) {
        // The view's eye is the first-person body's head once the body is drawn, above
        // `eye_height` [observed: 121 above the feet in GSGasStation, where a spot chosen
        // with 112 at 147 units from Ringo's floor safe left it 154 away, out of reach];
        // the spot is chosen with that eye and a few units to spare.
        match safe::reach_spot(&mut phys, player.eye_height + NEAR_EYE_ABOVE, id, pos, crate::activate::pick::REACH - NEAR_REACH_SPARE) {
            Some((feet, heading, pitch)) => {
                info!(
                    "test aid NVF_PLAY_TEST_NEAR: standing at ({:.0}, {:.0}, {:.1}) facing {id:08X} at ({:.0}, {:.0}, {:.0}), heading {:.0}°, pitch {:.0}°",
                    feet[0],
                    feet[1],
                    feet[2],
                    pos[0],
                    pos[1],
                    pos[2],
                    heading.to_degrees(),
                    pitch.to_degrees()
                );
                (player.feet, player.heading, player.pitch) = (feet, heading, pitch);
            }
            None => {
                let [x, y, z] = near.start;
                warn!("test aid NVF_PLAY_TEST_NEAR: no standing spot within reach of {id:08X}; the start is kept ({x:.0}, {y:.0}, {z:.0})");
                player.feet = near.start;
                if !phys.ready_around(player.feet) {
                    return; // its cells stream in first
                }
            }
        }
    }
    let start = player.feet;
    let mut hit = phys.place_player(start, player.eye_height, 100_000.0);
    if hit.is_none() {
        if let Space::Interior(cell) = phys.space {
            if let Some((spot, feet)) = rescue(&mut phys, &sim, cell, start, "the start has nothing under it") {
                (player.feet, player.heading) = (feet, spot.heading);
                phys.placed_at = Some(feet);
                return;
            }
        } else {
            hit = phys.place_player(start, 100_000.0, 100_000.0);
        }
    }
    // A start above water deeper than the swimming depth: the character starts where it
    // was asked to and falls in (into the swimming state), as the game's player does after
    // a SetPos there [observed: physics.md §6.6], instead of standing on the bed.
    let swim_depth = phys.player.as_ref().map_or(0.0, |c| c.params.swim_depth);
    let deep = phys.world.water_surface_at(start[0], start[1]).filter(|&w| {
        let bed = hit.as_ref().map_or(f32::NEG_INFINITY, |h| h.point[2]);
        bed < w - swim_depth && start[2] > bed
    });
    if let Some(w) = deep {
        let p = &mut *phys;
        let c = p.player.as_mut().expect("placed");
        p.world.place_character(c, start);
        p.prev_feet = start;
        info!("player starts above water (surface z {w:.1}): falling in");
    }
    let feet = phys.player.as_ref().expect("placed").feet;
    player.feet = feet;
    player.placed = Some(feet);
    phys.placed_at = Some(feet);
    info!(
        "player placed: feet ({:.0}, {:.0}, {:.1}), ground {}, terrain z {}",
        feet[0],
        feet[1],
        feet[2],
        hit.map_or("none below the start".to_string(), |h| format!("z {:.1} ({:?})", h.point[2], h.owner)),
        phys.terrain_z(feet[0], feet[1]).map_or("-".to_string(), |z| format!("{z:.1}")),
    );
}

/// Test aid `NVF_PLAY_TEST_NEAR=<reference FormID, hex or editor id>`: start next to this
/// reference (an editor id is looked up in the load order when the world starts).
#[derive(Resource, Default)]
struct NearAid {
    target: Option<u32>,
    /// An editor id still to look up.
    named: Option<String>,
    /// The reference's position until the start is placed.
    pos: Option<[f32; 3]>,
    /// The start asked for (`--pos` or the cell's), kept when no spot is found.
    start: [f32; 3],
}

impl NearAid {
    fn from_env() -> NearAid {
        let Ok(v) = std::env::var("NVF_PLAY_TEST_NEAR") else { return NearAid::default() };
        match v.trim().parse::<FormId>() {
            Ok(id) => NearAid { target: Some(id.0), ..default() },
            Err(_) if !v.trim().is_empty() => NearAid { named: Some(v.trim().to_string()), ..default() },
            Err(e) => {
                warn!("NVF_PLAY_TEST_NEAR: {e}");
                NearAid::default()
            }
        }
    }
}

/// The interior safety net's state.
#[derive(Resource, Default)]
struct Net {
    /// Where the character last stood on something, in the current space (cleared by
    /// `Travel`, a seamless door's `PlaceSwap` and a script's move within the interior).
    last_grounded: Option<[f32; 3]>,
    /// A `Travel`, a seamless crossing or a script's move within the interior arrived:
    /// check its destination once the character is there.
    check_arrival: bool,
    /// Lowest z of the interior's static collision, for (cell, cells loaded so far).
    floor: Option<(u32, usize, Option<f32>)>,
    /// This interior offered no door arrival with footing.
    hopeless: Option<u32>,
}

/// Put the player on the nearest door arrival into interior `cell` where they can stand
/// ([`safe`]), logging why and what replaced `from`. `None` (and a warning) when the cell
/// offers none; the character stays where it is.
fn rescue(phys: &mut PhysState, sim: &SimState, cell: u32, from: [f32; 3], why: &str) -> Option<(safe::Spot, [f32; 3])> {
    let spots = safe::door_arrivals(sim.refs, cell);
    // The cell's own spot first (the game put a player who fell out of the gas station
    // there [observed: pc_coc]), else the nearest door arrival with footing.
    let own = safe::cell_spot(sim.refs, cell).and_then(|s| safe::stand(phys, s.feet, None).map(|f| (s, f)));
    let Some((spot, _)) = own.or_else(|| safe::choose(&spots, from, |s| safe::stand(phys, s.feet, None))) else {
        warn!(
            "{why} at ({:.0}, {:.0}, {:.0}) in interior {cell:08X}, and none of its {} door arrivals has footing: left there",
            from[0],
            from[1],
            from[2],
            spots.len()
        );
        return None;
    };
    // The arrival rule (physics.md §6.2) settles the feet, as a door would.
    let a = phys.arrive_player(spot.feet);
    let to = match spot.source {
        safe::Source::DoorArrival { from, door } => format!("the arrival of door {from:08X} (beside {door:08X})"),
        safe::Source::Marker(m) => format!("the cell's marker {m:08X}"),
    };
    warn!(
        "{why} at ({:.0}, {:.0}, {:.0}) in interior {cell:08X}: moved to {to}, feet ({:.0}, {:.0}, {:.1}), heading {:.0}°",
        from[0],
        from[1],
        from[2],
        a.feet[0],
        a.feet[1],
        a.feet[2],
        spot.heading.to_degrees()
    );
    Some((spot, a.feet))
}

/// Interiors have no terrain to fall back onto: a character more than
/// [`safe::INTERIOR_FELL_THROUGH`] below the cell's lowest static collision goes back to
/// where it last stood, else to a door arrival; a door destination with nothing under it
/// moves to a door arrival at once. A seamless door's crossing (`crate::seamless::PlaceSwap`,
/// #5771) is an arrival as a travel is: where the player stood was the place left's, at its
/// coordinates, and is forgotten. The crossing's swap comes at the end of the frame's
/// physics, so it is read here in the next frame, before that frame's step [design, #5771].
/// A script's move within the interior (`PhysState::moved_within`) is an arrival too: where
/// the player stood before it is not where a fall at its target goes back to (#9791).
fn interior_net(
    (mut travel, mut swaps): (MessageReader<Travel>, MessageReader<crate::seamless::PlaceSwap>),
    state: Res<State<PlayState>>,
    sim: Res<SimState>,
    mut net: ResMut<Net>,
    mut phys: ResMut<PhysState>,
    mut player: ResMut<Player>,
    noclip: Res<NoClip>,
) {
    // Taken whatever else arrived, so that none is left for a later place.
    let within = std::mem::take(&mut phys.moved_within);
    if travel.read().count() + swaps.read().count() > 0 || within {
        net.last_grounded = None;
        net.check_arrival = true;
    }
    // ToggleCollision: it may fly below the floor; where it stood is not where it flies.
    if noclip.0 {
        net.last_grounded = None;
        return;
    }
    let Space::Interior(cell) = phys.space else {
        net.check_arrival = false;
        return;
    };
    let Some((feet, grounded)) = phys.player.as_ref().map(|c| (c.feet, c.grounded)) else { return };
    if *state.get() != PlayState::Playing || !phys.ready_at(feet) {
        return;
    }
    if std::mem::take(&mut net.check_arrival) {
        let h = safe::params(&phys).height;
        if phys.ground_below(feet, h / 2.0, 100_000.0).is_none() {
            if let Some((spot, at)) = rescue(&mut phys, &sim, cell, feet, "the door's destination has nothing under it") {
                (player.feet, player.heading) = (at, spot.heading);
            }
            return;
        }
    }
    if grounded {
        net.last_grounded = Some(feet);
    }
    let key = (cell, phys.stats.cells_loaded);
    let floor = match net.floor {
        Some((c, n, z)) if (c, n) == key => z,
        _ => {
            let z = phys.world.fixed_bounds().map(|b| b.0[2]);
            net.floor = Some((key.0, key.1, z));
            z
        }
    };
    let Some(floor) = floor.filter(|&z| safe::fell_out(feet[2], z)) else { return };
    let back = net.last_grounded.and_then(|g| safe::stand(&mut phys, g, None));
    match back {
        Some(g) => {
            warn!(
                "player fell out of interior {cell:08X} at ({:.0}, {:.0}, {:.0}), lowest collision z {floor:.0}: back to where they last stood ({:.0}, {:.0}, {:.1})",
                feet[0], feet[1], feet[2], g[0], g[1], g[2]
            );
            phys.place_player(g, 1.0, 100.0);
            player.feet = phys.player.as_ref().map_or(g, |c| c.feet);
        }
        None => {
            let why = format!("player fell out of the interior (lowest collision z {floor:.0})");
            let found = if net.hopeless == Some(cell) { None } else { rescue(&mut phys, &sim, cell, feet, &why) };
            match found {
                Some((spot, at)) => (player.feet, player.heading) = (at, spot.heading),
                None => {
                    // Nowhere to stand: hold the character where the rule caught it (warned
                    // once per cell).
                    net.hopeless = Some(cell);
                    phys.place_player([feet[0], feet[1], floor - safe::INTERIOR_FELL_THROUGH], 0.0, 0.0);
                    player.feet = phys.player.as_ref().map_or(feet, |c| c.feet);
                }
            }
        }
    }
}

/// Below the terrain by this much the character has fallen through [engineering choice]:
/// it is put back on the ground (logged as a warning).
pub(crate) const FELL_THROUGH: f32 = 1000.0;

/// Within this many units of the worldspace's origin on both axes a position is taken for
/// a default (an unset `[0; 3]` with something added), not a place [engineering choice,
/// #6805: reports from four installs found the player at (0, 0, 2) and (0, 0, 103) under
/// the terrain of WastelandNV's cell (0, 0), z 7256, in a session's first seconds].
const ORIGIN_SLACK: f32 = 1.0;

/// What the fall-through rule does with the character this frame ([`fall_rule`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FallRule {
    /// Nothing: above the terrain, no terrain here, or not placed by the game yet.
    Stay,
    /// Fell through: back on the terrain at this height, where it is.
    Ground(f32),
    /// At the world origin under the terrain (z given), but the game put the player
    /// elsewhere: the position is a default, not a fall; back where the game put them.
    BackToPlaced([f32; 3], f32),
}

/// Whether `p` is at the worldspace's origin ([`ORIGIN_SLACK`]).
fn at_origin(p: [f32; 3]) -> bool {
    p[0].abs() < ORIGIN_SLACK && p[1].abs() < ORIGIN_SLACK
}

/// The fall-through rule for a character with feet at `feet` over terrain at `terrain`,
/// the game's own placement having last put the player at `placed` (`PhysState::placed_at`).
/// It waits until the game has put the player somewhere: before that the position may be
/// a default, and the rule used to put such a player on the terrain at the world origin
/// (#6805). A player under the terrain at the origin when the game put them elsewhere
/// goes back there instead of onto the origin's terrain [hypothesis: nothing in the game
/// puts the player within a unit of (0, 0); an origin is a position not yet applied].
pub(crate) fn fall_rule(feet: [f32; 3], terrain: Option<f32>, placed: Option<[f32; 3]>) -> FallRule {
    let Some(placed) = placed else { return FallRule::Stay };
    let Some(t) = terrain.filter(|t| feet[2] < t - FELL_THROUGH) else { return FallRule::Stay };
    if at_origin(feet) && !at_origin(placed) {
        return FallRule::BackToPlaced(placed, t);
    }
    FallRule::Ground(t)
}

/// What the fall-through warning says of the last move of the player by a script, so a fall
/// from a round height names what put the player there (#9615).
fn script_move_text(last: Option<&(String, [f32; 3])>) -> String {
    last.map_or_else(String::new, |(by, to)| format!("; the last scripted move put the player at ({:.0}, {:.0}, {:.0}): {by}", to[0], to[1], to[2]))
}

/// Optional `sneak-bounding-box` setting (#3845): shrink crouch collider height for the
/// player and crouching human companions once per frame before movement substeps. If
/// standing up is refused because headroom is blocked, keep `intent.sneak` and
/// `control.sneak` crouched so camera height, movement speed, and `IsSneaking` stay in sync
/// with the collider [design: `docs/spec-notes/sneak-bounding-box.md`].
fn sync_sneak_heights(p: &mut PhysState, intent: &mut MoveIntent, control: Option<&mut PlayerControl>, own_body: bool) {
    if let Some(c) = p.player.as_mut().filter(|_| own_body) {
        let want_height = if p.sneak_bounding_box_fix && intent.sneak && !c.swimming {
            fnv_phys::character::HEIGHT * fnv_phys::character::CROUCH_HEIGHT_SCALE
        } else {
            fnv_phys::character::HEIGHT
        };
        if (c.params.height - want_height).abs() > 1e-3 {
            let growing = want_height > c.params.height;
            if !p.world.set_character_height(c, want_height) && growing {
                intent.sneak = true;
                if let Some(ctrl) = control {
                    ctrl.sneak = true;
                }
            }
        }
    }
    for n in p.npcs.values_mut() {
        let npc_want = if p.sneak_bounding_box_fix && n.sneak_crouch {
            n.standing_height * fnv_phys::character::CROUCH_HEIGHT_SCALE
        } else {
            n.standing_height
        };
        if (n.ch.params.height - npc_want).abs() > 1e-3 {
            p.world.set_character_height(&mut n.ch, npc_want);
        }
    }
}

/// Fixed steps of the character for the frame's time; the camera's feet between the last
/// two.
fn move_player_with_tracking(
    world: &mut fnv_phys::PhysWorld,
    character: &mut fnv_phys::Character,
    input: CharacterInput,
    hooks: Option<&crate::codemod_p2b::Phase2bEventQueue>,
) -> fnv_phys::CharacterStep {
    let wants = hooks.is_some_and(|q| {
        q.wants(crate::codemod_p2b::Phase2bHook::MovementTick)
            || q.wants(crate::codemod_p2b::Phase2bHook::Footstep)
    });
    character.set_track_ground_info(wants);
    world.move_character(character, input)
}

/// A menu or a conversation is open: the player stands, so no glide is left from the speed
/// it opened at, once the picture goes on under it (`--menu-pause living`: `elapsed` > 0).
/// Kept, the speed never eased off (only a played step moves its springs), and
/// `MovementInertia::clip_intent` had the body run and step on the spot until the menu
/// closed (#9451). With the clock held the body does not move either, and the player goes
/// on at the speed it had.
fn stand_in_menu(inertia: &mut crate::inertia::MovementInertia, elapsed: f32) {
    if elapsed > 0.0 && inertia.velocity() != [0.0; 2] {
        info!("movement inertia: a menu or a conversation is open: the player stands");
        inertia.reset();
    }
}

#[allow(clippy::too_many_arguments)]
fn step(
    mut stroke_time: Local<f32>,
    time: Res<Time>,
    state: Res<State<PlayState>>,
    d: Res<PlayWorld>,
    speeds: Res<MoveSpeeds>,
    mut intent: ResMut<MoveIntent>,
    mut phys: ResMut<PhysState>,
    mut player: ResMut<Player>,
    mut status: ResMut<Status>,
    (limbs, pace, perk_pace, reload_pace, stat_pace, toddler, sprinting): Paces,
    (turbo, mut load, mut rate): Meters,
    (mut seat, mut landed, mut p2b_hooks, root_motion): StepHooks,
    (mut blocks, noclip, mut inertia, vats, mut watch): StepHolds,
    (mut falls, mut fell, mut lunge): (Option<ResMut<crate::falls::Falls>>, MessageWriter<crate::falls::Fell>, ResMut<Lunge>),
    (tweaks, mut control, hold, off_chain): StepSettings,
    mut jump_events: jump_event::JumpEvents,
) {
    let _timed = crate::waits::PHYSICS.enter();
    // Owed by the last frame's step off the chain and not settled since (an app without
    // `crate::phys::settle_created`): before anything moves.
    if phys.sinks_owed {
        let p = &mut *phys;
        p.sinks_owed = false;
        p.update_drawn_sinks();
    }
    // The frame's last step on a thread of its own (the Debug row, `crate::phys::deferred`).
    let off_chain = off_chain.is_some_and(|o| o.0);
    // The world goes on behind this player's own menu in a co-op game while another player
    // is in play (`crate::coop_hold`): the bodies step, the player stands (no movement is
    // asked for in a menu, `read_input`).
    if !crate::coop_hold::world_goes_on(*state.get(), hold.as_deref().copied().unwrap_or_default()) {
        // No time reaches the stepper while not playing, so nothing steps; its remainder is
        // kept, and with it the share of a step everything is drawn at (`draw_alpha`), so
        // nothing drawn between steps shifts when a menu opens or closes. (Zeroed, it drew
        // every actor, corpse and moved clutter at its pose before the last step under a
        // menu, and a frame later back where it was.)
        // A one-frame script velocity override (`SetActorVelocity`) queued for the
        // player or an actor is for a frame that does not step: dropped, so it does not
        // fire on the first frame after the menu closes (#8370) [design].
        phys.player_script_vel.clear();
        clear_npc_script_vel(&mut phys.npcs);
        stand_in_menu(&mut inertia, time.delta_secs());
        return;
    }
    if *state.get() != PlayState::Playing {
        stand_in_menu(&mut inertia, time.delta_secs());
    }
    // Measuring: the frame's time, always, for the physics rate's guard (`PhysRate`); with
    // `--log-frame-times` each step's time and the counts too, into `PhysLoad`.
    let mut meter = crate::phys_load::Meter::start(load.as_deref_mut(), rate.as_deref_mut());
    if let Some(at) = seat.hold.filter(|_| phys.player.is_some()) {
        // Held by furniture (`crate::furniture`): the world steps on, the character
        // stays where the furniture has it and collides with nothing. Movement asked
        // for by a test aid (the keys are read in `read_input`) asks to get up. A
        // knockback is dropped: not kept to push the player when it gets up.
        lunge.knock = None;
        phys.player_script_vel.clear();
        if intent.forward != 0.0 || intent.right != 0.0 || intent.jump {
            seat.leave = true;
            intent.jump = false;
        }
        let p = &mut *phys;
        let n = p.stepper.advance(&p.world.params, time.delta_secs());
        let body = p.player.as_ref().map(|c| (at, c.params.radius, c.params.height));
        if n > 0 {
            apply_npc_script_z(&mut p.npcs);
        }
        for _ in 0..n {
            let _tick = info_span!("phys::tick").entered();
            let began = meter.now();
            let listed = step_npcs_alone(&mut p.world, &mut p.npcs, &p.actor_block_radii, body, blocks.as_deref_mut(), falls.as_deref_mut(), &mut fell, &mut jump_events);
            p.world.step();
            meter.tick(began, p.npcs.len(), listed);
        }
        if n > 0 {
            clear_npc_script_vel(&mut p.npcs);
        }
        if let Some(c) = p.player.as_mut() {
            p.world.place_character(c, at);
            if let Some(f) = falls.as_deref_mut() {
                f.forget(c.id);
            }
            // Held up by the furniture: not in the air (the body's fall and landing).
            c.grounded = true;
            c.ground_gap = Some(0.0);
            p.prev_feet = at;
        }
        p.prev_feet = at;
        p.player_lift.reset();
        player.feet = at;
        inertia.reset();
        return;
    }
    if noclip.0 && phys.player.is_some() {
        lunge.knock = None;
        phys.player_script_vel.clear();
        // ToggleCollision: moved where the player asks, through everything; the cells
        // ahead load as the camera reaches them.
        let p = &mut *phys;
        let dt = p.world.params.dt;
        let n = p.stepper.advance(&p.world.params, time.delta_secs());
        let v = swim_velocity(&intent, player.heading, player.pitch, *speeds);
        intent.jump = false;
        let c = p.player.as_mut().expect("placed");
        if let Some(f) = falls.as_deref_mut() {
            f.forget(c.id);
        }
        if n > 0 {
            apply_npc_script_z(&mut p.npcs);
        }
        for _ in 0..n {
            let _tick = info_span!("phys::tick").entered();
            let began = meter.now();
            p.prev_feet = c.feet;
            let to = [c.feet[0] + v[0] * dt, c.feet[1] + v[1] * dt, c.feet[2] + v[2] * dt];
            p.world.place_character(c, to);
            // Not falling: no fall, landing or fall damage while it flies.
            c.grounded = true;
            c.ground_gap = Some(0.0);
            let listed = step_npcs_alone(&mut p.world, &mut p.npcs, &p.actor_block_radii, None, blocks.as_deref_mut(), falls.as_deref_mut(), &mut fell, &mut jump_events);
            p.world.step();
            meter.tick(began, p.npcs.len(), listed);
        }
        if n > 0 {
            clear_npc_script_vel(&mut p.npcs);
        }
        if v != [0.0; 3] {
            player.placed = None;
        }
        p.player_lift.reset();
        inertia.reset();
        let feet = c.feet;
        player.feet = lerp3(p.prev_feet, feet, p.draw_alpha());
        return;
    }
    // A code mod's pass-through (Code Mods 0.4 `motion-out.pass-through`, a vault or a
    // climb whose way the mod checked): the capsule moves by the mod's displacement as
    // given, height too, through what it meets, with no gravity, fall or jump; the game's
    // movement takes over on the next frame without it.
    if let (Some(d), true) = (root_motion.as_deref().and_then(|r| r.player_pass), phys.player.is_some()) {
        lunge.knock = None;
        phys.player_script_vel.clear();
        intent.jump = false;
        player.placed = None;
        let p = &mut *phys;
        let n = p.stepper.advance(&p.world.params, time.delta_secs());
        let c = p.player.as_mut().expect("placed");
        if let Some(f) = falls.as_deref_mut() {
            f.forget(c.id);
        }
        // Spread over the frame's steps; a frame with none places it at once, so the
        // mod's path is kept.
        let steps = n.max(1);
        let part = [d[0] / steps as f32, d[1] / steps as f32, d[2] / steps as f32];
        if n > 0 {
            apply_npc_script_z(&mut p.npcs);
        }
        for _ in 0..steps {
            let _tick = info_span!("phys::tick").entered();
            let began = meter.now();
            p.prev_feet = c.feet;
            let to = [c.feet[0] + part[0], c.feet[1] + part[1], c.feet[2] + part[2]];
            p.world.place_character(c, to);
            c.grounded = true;
            c.ground_gap = Some(0.0);
            if n > 0 {
                let listed = step_npcs_alone(&mut p.world, &mut p.npcs, &p.actor_block_radii, None, blocks.as_deref_mut(), falls.as_deref_mut(), &mut fell, &mut jump_events);
                p.world.step();
                meter.tick(began, p.npcs.len(), listed);
            }
        }
        if n > 0 {
            clear_npc_script_vel(&mut p.npcs);
        }
        p.player_lift.reset();
        inertia.reset();
        let feet = c.feet;
        player.feet = if n > 0 { lerp3(p.prev_feet, feet, p.draw_alpha()) } else { feet };
        return;
    }
    // A frame with no player character or waiting for a cell is not a played frame for
    // `PhysLoad`: the meter is dropped without recording it.
    // Nothing steps on these frames either: a pending `SetActorVelocity` override is
    // dropped, not fired when the cell arrives, as in a menu (#8370) [design].
    let Some(feet) = phys.player.as_ref().map(|c| c.feet) else {
        meter.skip();
        phys.player_script_vel.clear();
        clear_npc_script_vel(&mut phys.npcs);
        return;
    };
    if !phys.ready_at(feet) {
        // Walked into a cell that is not loaded yet: wait for it. The frames' time does
        // not reach the stepper; its remainder, and the drawn blend, stay as they were.
        meter.skip();
        status.waiting_frames += 1;
        phys.player_script_vel.clear();
        clear_npc_script_vel(&mut phys.npcs);
        return;
    }
    match fall_rule(feet, phys.terrain_z(feet[0], feet[1]), phys.placed_at) {
        FallRule::Stay => {}
        FallRule::Ground(t) => {
            warn!("player fell through at ({:.0}, {:.0}, {:.0}), terrain z {t:.0}: back on the ground{}", feet[0], feet[1], feet[2], script_move_text(phys.script_move.as_ref()));
            phys.place_player([feet[0], feet[1], t], 100_000.0, 100_000.0);
        }
        FallRule::BackToPlaced(at, t) => {
            warn!(
                "player stood at the world origin ({:.0}, {:.0}, {:.0}), terrain z {t:.0}, not where the game put them: back to ({:.0}, {:.0}, {:.1})",
                feet[0], feet[1], feet[2], at[0], at[1], at[2]
            );
            phys.place_player(at, 60.0, 1000.0);
        }
    }
    if intent.forward != 0.0 || intent.right != 0.0 || intent.jump || !phys.player_script_vel.is_empty() {
        // Moving by themselves: the player is no longer where the game put them.
        player.placed = None;
    }
    let p = &mut *phys;
    let dt = p.world.params.dt;
    let n = p.stepper.advance(&p.world.params, time.delta_secs());
    let playing = *state.get() == PlayState::Playing;
    // A menu has no stance to ask for: the player's body keeps the height it had; the
    // others' bodies still follow theirs.
    sync_sneak_heights(p, &mut intent, control.as_deref_mut(), playing);
    let c = p.player.as_mut().expect("placed");
    inertia.check_game_placed(player.placed);
    inertia.check_placed(c.feet);
    // VATS holds the player where they stand (#8919, `VatsMode::holds_player`).
    let held = vats_hold(vats.as_deref(), &intent);
    watch.see(vats.as_deref(), c.feet, c.velocity, held.on);
    if held.on {
        // No glide left from the speed VATS was opened at, no knockback; a ranged
        // attack's clip carries nobody.
        if inertia.velocity() != [0.0; 2] {
            inertia.reset();
        }
        if lunge.knock.take().is_some() {
            info!("vats mode: a knockback on the player is dropped: VATS holds the player still");
        }
        if !held.carry {
            lunge.owed = [0.0; 2];
        }
        // Nor does a script's `SetActorVelocity` along the ground (#8370): the knockback
        // it used to be was dropped here too. Its vertical axis stays, as a SetVel's up or
        // down does: the hold is of the ground movement only [design].
        if p.player_script_vel.drop_horizontal() && !watch.script_dropped {
            watch.script_dropped = true;
            info!("vats mode: a SetActorVelocity along the ground on the player is dropped: VATS holds the player still");
        }
    }
    // One-frame script velocity overrides (`SetActorVelocity`): apply vertical
    // once before the substeps (gravity takes it from there) and pass horizontal overrides
    // into each substep so they replace rather than add to movement keys; the vertical one
    // too, read only while swimming, where no gravity acts and each substep would set the
    // stroke's speed over it; leave untouched on 0-substep frames (#8370).
    let player_vel = if playing && n > 0 { p.player_script_vel } else { crate::phys::ScriptVelocity::default() };
    if n > 0 {
        if playing {
            if let Some(vz) = player_vel.vertical() {
                c.vertical_speed = vz;
                if vz > 0.0 {
                    c.grounded = false;
                }
            }
        }
        apply_npc_script_z(&mut p.npcs);
    }
    // The clip's travel owed, spread over this frame's steps (none: kept for the next).
    let carry = if n > 0 { lunge.owed.map(|o| o / (n as f32 * dt)) } else { [0.0; 2] };
    if n > 0 {
        lunge.owed = [0.0; 2];
    }
    for i in 0..n {
        let _tick = info_span!("phys::tick").entered();
        let began = meter.now();
        // Swimming or not is the character's state after the last step.
        let [vx, vy, vz] = if d.auto_walk > 0.0 {
            let (s, c) = player.heading.sin_cos();
            [s * d.auto_walk, c * d.auto_walk, 0.0]
        } else if c.swimming {
            // Running strokes follow the stroke cycle from when the swimmer started to
            // move [observed]; walking stays at its start speed [hypothesis].
            let mut v = swim_velocity(&intent, player.heading, player.pitch, SWIM_SPEEDS);
            // The player's tweak: heavy armour pulls the swimmer down (`StatSpeed`'s third).
            v[2] -= stat_pace.as_deref().map_or(0.0, |p| p.2);
            // The player's tweak: Jump held swims up, at the walking stroke's speed [design: docs/design/tweaks.md].
            if tweaks.as_deref().is_some_and(|t| t.jump_swims_up) && JUMP_HELD.load(std::sync::atomic::Ordering::Relaxed) {
                v[2] = v[2].max(SWIM_SPEEDS.walk);
            }
            match Stroke::of(intent.forward, intent.right) {
                Some(stroke) => {
                    let f = if intent.walk { 1.0 } else { stroke.factor(*stroke_time + dt / 2.0) };
                    *stroke_time += dt;
                    v.map(|x| x * f)
                }
                None => {
                    *stroke_time = 0.0;
                    v
                }
            }
        } else {
            *stroke_time = 0.0;
            // Crippled legs slow the player (combat C8) [design].
            let k = limbs.as_deref().map_or(1.0, crate::combat::PlayerLimbs::speed_mult);
            // Running with a two-handed weapon drawn is slower (`RunPace`): on the run's speed
            // only (below, with the gait).
            let run_pace = pace.as_deref().map_or(1.0, |p| p.0);
            // The Modify Run Speed perks (Travel Light, Tunnel Runner, Implant M-5 …).
            let k = k * perk_pace.as_deref().map_or(1.0, |p| p.0);
            // Slower while reloading, when the setting is on (`crate::combat::reload_pace`).
            let k = k * reload_pace.as_deref().map_or(1.0, |p| p.0);
            // Speed Mult and the body armour's class, as people's (`StatSpeed`).
            let k = k * stat_pace.as_deref().map_or(1.0, |p| p.0);
            // The player's tweak: wading slows the player, the deeper the more [design: docs/design/tweaks.md].
            let wade = tweaks.as_deref().map_or(1.0, |t| t.wading_pace);
            let k = if wade < 1.0 && !c.swimming {
                let depth = p.world.water_surface_at(c.feet[0], c.feet[1]).map_or(0.0, |w| w - c.feet[2]);
                let t = (depth / c.params.swim_depth.max(1.0)).clamp(0.0, 1.0);
                k * (1.0 - t * (1.0 - wade))
            } else {
                k
            };
            // The player's movement penalty tweaks: backwards and sideways at their own
            // share of the pace, a diagonal between them by how much of each it is [design: docs/design/tweaks.md].
            let k = match tweaks.as_deref() {
                Some(t) if t.back_pace < 1.0 || t.strafe_pace < 1.0 => {
                    let (f, r) = (intent.forward.abs(), intent.right.abs());
                    let ahead = if intent.forward < 0.0 { t.back_pace } else { 1.0 };
                    if f + r > 0.0 { k * (f * ahead + r * t.strafe_pace) / (f + r) } else { k }
                }
                _ => k,
            };
            let move_speeds = effective_speeds(*speeds, toddler.as_deref().copied().unwrap_or_default());
            let [x, y] = velocity(&intent, player.heading, move_speeds);
            let gait = if intent.walk { k } else { k * run_pace };
            let key = [x * gait, y * gait];
            // Sprint: from the gait's velocity to a multiple of the run's, all of the paces
            // above with it, by its eased share, walking or running (`crate::sprint`).
            let sprint = sprinting.0.as_deref().zip(sprinting.1.as_deref()).map_or((0.0, 1.0), |(s, t)| (s.sprint_share, t.speed));
            let key = if sprint.0 > 0.0 {
                let [rx, ry] = velocity(&MoveIntent { walk: false, ..*intent }, player.heading, move_speeds);
                let run = k * run_pace;
                crate::sprint::sprint_velocity(key, [rx * run, ry * run], sprint.0, sprint.1)
            } else {
                key
            };
            // On the ground the velocity speeds up and slows down (`crate::inertia`); in
            // the air the controller's own rules take the keys' velocity.
            let [x, y] = if inertia.ground() && c.grounded { inertia.step(key, intent.walk && sprint.0 < crate::sprint::RUN_GAIT_FROM, dt) } else { key };
            // A code mod's root motion on the ground (Code Mods 0.4 `movement-control`,
            // docs/design/code-mods-0.4-animation.md §6.3) replaces the keys' speed.
            let [x, y] = root_motion.as_deref().and_then(|r| r.player).filter(|_| c.grounded).unwrap_or([x, y]);
            // An attack's clip carries the player (`Lunge`).
            if lunge.carrying && lunge.from.is_none() {
                lunge.from = Some(c.feet);
            }
            [x + carry[0], y + carry[1], 0.0]
        };
        // A blow's knockback pushes the player back (`crate::combat::Knockback`), walking,
        // swimming or not, so it never waits to push later (review of #1219).
        let kb = lunge.knock_step(dt, c.feet);
        let (vx, vy) = (vx + kb[0], vy + kb[1]);
        // Turbo slows the world's clock, not the player: its own movement goes faster by
        // the clock's inverse; falling and jumping stay on the clock (magic-archetypes.md
        // §2) [design].
        let fast = turbo.as_deref().map_or(1.0, |t| t.0);
        let (vx, vy) = (vx * fast, vy * fast);
        let vz = if c.swimming { vz * fast } else { vz };
        p.prev_feet = c.feet;
        let view = Some([player.heading.sin(), player.heading.cos()]);
        // Actors stand in the way where they are now, and those that stand still give
        // way (`crate::blocking`). The characters (the player's, and those of the actors
        // another system walks) are blocks too, where they are at this step, and pass
        // through each other's bodies: this rule alone keeps them apart. The player's
        // block gives way when the player stands still on the ground.
        let blocks_span = info_span!("phys::blocks").entered();
        let mut listed = None;
        let mut go = [vx, vy];
        let mut player_ov = player_vel.horizontal();
        // A code mod's root motion (Code Mods 0.4) replaces the velocity the walking system asked for.
        let mut walking: Vec<([f32; 2], [Option<f32>; 2])> = p
            .npcs
            .iter()
            .map(|(id, b)| {
                let base = root_motion.as_deref().and_then(|r| r.npcs.get(id).copied()).filter(|_| b.ch.grounded).unwrap_or(b.velocity);
                (base, b.script_vel.horizontal())
            })
            .collect();
        let mut pushed = [0.0f32; 2];
        c.passes_characters = blocks.is_some();
        for n in p.npcs.values_mut() {
            n.ch.passes_characters = blocks.is_some();
        }
        if let Some(b) = blocks.as_deref_mut() {
            use crate::blocking::{clip, Block, Push, PLAYER};
            b.player_held = (b.player_held - dt).max(0.0);
            let mut block_go = [player_ov[0].unwrap_or(go[0]), player_ov[1].unwrap_or(go[1])];
            if player_ov.iter().any(Option::is_some) {
                block_go = fnv_phys::clamp_char_horizontal(block_go);
            }
            // Held by VATS, the player does not give way: the actors walk round them.
            let standing = !held.on && block_go == [0.0, 0.0] && c.grounded && !c.swimming && b.player_held <= dt * 0.5;
            let placed = b.list.len();
            let mut all = std::mem::take(&mut b.list);
            all.extend(p.npcs.values().map(|n| Block::character(n.ch.id, n.ch.feet, crate::blocking::walking_radius(n.ch.params.radius, p.actor_block_radii.get(&n.ch.id).copied()), n.ch.params.height, false)));
            all.push(Block::character(PLAYER, c.feet, c.params.radius, c.params.height, standing));
            listed = Some(all.len());
            // First the walking actors: what they push is their owner's to move, but for
            // the player, which their pushes move in this step.
            let mut pushes: Vec<Push> = Vec::new();
            let mut stopped = false;
            for ((v, ov), n) in walking.iter_mut().zip(p.npcs.values()) {
                let mut asked = [ov[0].unwrap_or(v[0]), ov[1].unwrap_or(v[1])];
                if ov.iter().any(Option::is_some) {
                    asked = fnv_phys::clamp_char_horizontal(asked);
                }
                let radius = crate::blocking::walking_radius(n.ch.params.radius, p.actor_block_radii.get(&n.ch.id).copied());
                let clipped = if b.carried.contains(&n.ch.id) {
                    crate::blocking::clip_pushing_nobody(n.ch.id, asked, n.ch.feet, radius, n.ch.params.height, dt, &mut all)
                } else {
                    clip(n.ch.id, asked, n.ch.feet, radius, n.ch.params.height, dt, &mut all, &mut pushes)
                };
                stopped |= clipped != asked;
                for a in 0..2 {
                    if ov[a].is_some() {
                        ov[a] = Some(clipped[a]);
                    } else {
                        v[a] = clipped[a];
                    }
                }
            }
            b.steps_actor_blocked += u64::from(stopped);
            for push in pushes.iter().filter(|p| p.actor == PLAYER && !held.on) {
                pushed = [pushed[0] + push.by[0], pushed[1] + push.by[1]];
            }
            pushes.retain(|p| p.actor != PLAYER);
            b.steps_pushing[1] += u64::from(!pushes.is_empty());
            b.steps_pushing[2] += u64::from(pushed != [0.0, 0.0]);
            b.pushes.extend(pushes);
            block_go = [block_go[0] + pushed[0] / dt, block_go[1] + pushed[1] / dt];
            let (asked, before) = (block_go, b.pushes.len());
            let clipped = clip(PLAYER, block_go, c.feet, c.params.radius, c.params.height, dt, &mut all, &mut b.pushes);
            b.steps_blocked += u64::from(clipped != asked);
            b.steps_pushing[0] += u64::from(b.pushes.len() > before);
            for a in 0..2 {
                if player_ov[a].is_some() {
                    player_ov[a] = Some(clipped[a]);
                } else {
                    go[a] = clipped[a];
                }
            }
            // The placed actors' blocks, moved by what pushed them, are kept.
            all.truncate(placed);
            b.list = all;
        }
        drop(blocks_span);
        let move_span = info_span!("phys::player_move").entered();
        let was_swimming = c.swimming;
        let was_footing = crate::phys::step_lift::footing(c);
        // The player's tweaks: the steepest walkable slope, and a crippled leg's jump [design: docs/design/tweaks.md].
        if let Some(t) = tweaks.as_deref() {
            let base = fnv_phys::CharacterParams::default();
            c.params.max_slope_deg = t.walk_angle;
            let legs = limbs.as_deref().map_or(0, |l| i32::from(l.crippled(29)) + i32::from(l.crippled(30)));
            // Speed Mult (and armour) scale it too with the player's tweak [design: docs/design/tweaks.md].
            let speed = if t.game.speed_scales_jump { stat_pace.as_deref().map_or(1.0, |p| p.0) } else { 1.0 };
            let agility = stat_pace.as_deref().map_or(1.0, |p| p.1);
            c.params.jump_height = base.jump_height * t.crippled_leg_jump.powi(legs) * speed * agility;
        }
        let s = move_player_with_tracking(
            &mut p.world, c,
            CharacterInput { velocity: go, override_velocity: player_ov, override_vertical: player_vel.vertical(), jump: intent.jump && i == 0, vertical: vz, view },
            p2b_hooks.as_deref(),
        );
        jump_events.record(FormId::PLAYER_REF, &s);
        if let Some(f) = c.freed.take() {
            info!(
                "physics: the player was pinned by the feet at ({:.0}, {:.0}, {:.0}) under an edge {:.1} units up; put at ({:.0}, {:.0}, {:.0})",
                f.from[0], f.from[1], f.from[2], f.overhang, f.to[0], f.to[1], f.to[2]
            );
        }
        record_p2b_step(p2b_hooks.as_deref_mut(), FormId::PLAYER_REF, dt, c, &s);
        if inertia.ground() {
            // A landing lands into the inertia, not the game's landing speed profile; a
            // hard one takes speed out of it (Landing weight).
            c.since_landing = None;
            if let Some(speed) = s.landed_speed.filter(|_| inertia.landing_weight()) {
                inertia.land(speed);
            }
        }
        if !inertia.ground() || !c.grounded || c.swimming || d.auto_walk > 0.0 || !player_vel.is_empty() {
            // Off the ground, in the water, switched off, or script-overridden: the spring
            // takes what the character did, so the ground picks up from there.
            inertia.follow(c.velocity);
        }
        // The drawn body and view climb steps and bumps smoothly (`phys::step_lift`).
        let moved = (c.feet[0] - p.prev_feet[0]).hypot(c.feet[1] - p.prev_feet[1]);
        p.player_lift.step(c.feet[2] - p.prev_feet[2], moved, was_footing && crate::phys::step_lift::footing(c), dt);
        if s.swimming != was_swimming {
            let depth = p.world.water_surface_at(s.feet[0], s.feet[1]).map_or("no water".to_string(), |w| format!("feet {:.1} below the water", w - s.feet[2]));
            info!("player: {} at ({:.0}, {:.0}, {:.1}), {depth}", if s.swimming { "starts swimming" } else { "stops swimming" }, s.feet[0], s.feet[1], s.feet[2]);
        }
        if let Some(speed) = s.landed_speed {
            landed.write(crate::rumble::Landed { speed });
        }
        // A fall's damage (`crate::falls`).
        if let Some(f) = falls.as_deref_mut() {
            f.note_player(c.id);
        }
        if let Some((height, air_time)) = falls.as_deref_mut().and_then(|f| f.step(c.id, p.prev_feet[2], &s, dt)) {
            fell.write(crate::falls::Fell { actor: FormId::PLAYER_REF, height, air_time, feet: s.feet });
        }
        // Pushed and held by something: the actors walk round the player for a while.
        let want = pushed[0].hypot(pushed[1]);
        if want > 1e-4 {
            let got = ((c.feet[0] - p.prev_feet[0]) * pushed[0] + (c.feet[1] - p.prev_feet[1]) * pushed[1]) / want;
            if let Some(b) = blocks.as_deref_mut().filter(|_| got < crate::blocking::HELD_SHARE * want) {
                b.player_held = crate::blocking::HELD_SECS;
            }
        }
        drop(move_span);
        move_npcs(&mut p.world, &mut p.npcs, walking, Some(c.feet), falls.as_deref_mut(), &mut fell, p2b_hooks.as_deref_mut(), dt, &mut jump_events);
        if off_chain && i + 1 == n {
            // The frame's last step: nothing below reads the world, so it runs on the step
            // thread and the first reader waits for it (`crate::phys::deferred`). Earlier
            // steps stay here: the next step's moves read the world each leaves.
            let _span = info_span!("phys::world_step_handoff").entered();
            p.world.step_off_chain();
        } else {
            let _span = info_span!("phys::world_step").entered();
            p.world.step();
        }
        status.record(&s, p.prev_feet, [vx, vy], dt);
        // The player's controller and each walked actor's.
        meter.tick(began, 1 + p.npcs.len(), listed);
    }
    let _after = info_span!("phys::after").entered();
    if n > 0 {
        intent.jump = false;
        clear_npc_script_vel(&mut p.npcs);
    }
    // The player's override, as the actors': gone after a stepped frame, and not kept
    // through a frame the player does not move in (its own menu while the world goes on
    // in a co-op game), so a `SetActorVelocity` from MenuMode never fires when the menu
    // closes (#8370) [design].
    if n > 0 || !playing {
        p.player_script_vel.clear();
    }
    if let Some(from) = lunge.from.filter(|_| !lunge.carrying) {
        lunge.from = None;
        info!("player: lunge done: {:.0} units from where it started", (c.feet[0] - from[0]).hypot(c.feet[1] - from[1]));
    }
    inertia.end_frame(c.feet, c.grounded && !c.swimming);
    for r in std::mem::take(&mut inertia.reports) {
        match r {
            crate::inertia::Report::Started { seconds, speed } => info!("movement inertia: up to {speed:.0} units/s in {seconds:.2}s"),
            crate::inertia::Report::Stopped { seconds, distance, speed } => info!("movement inertia: glided {distance:.1} units in {seconds:.2}s from {speed:.0} units/s"),
        }
    }
    let feet = c.feet;
    // `PhysState::draw_alpha` by the step read above, so a step off the chain is not waited
    // for here: the step leaves the world's step length as it was.
    player.feet = lerp3(p.prev_feet, feet, p.stepper.alpha(dt));
    if n > 0 && p.world.pending() {
        // Where the bodies are drawn after the steps: read from the stepped world, so owed
        // to `crate::phys::settle_created`, next in the chain, which waits for the step.
        p.sinks_owed = true;
    } else if n > 0 {
        // Where the bodies are drawn after the steps (the drawn ground under each).
        p.update_drawn_sinks();
    }
}

/// Target NPC character-controller step period (seconds), decoupled from high display
/// physics rates (`physics-rate=144`/`160`) while keeping smooth `npc_drawn_feet`
/// interpolation across frames. Near/airborne/jumping NPCs run at 60 Hz; mid-range at
/// 30 Hz; far NPCs at 20 Hz. During VATS/kill-cam slow-mo (`dt < 1/165`), follow `dt`.
pub(crate) fn npc_step_period(dist_sq: f32, grounded: bool, jumping: bool, dt: f32) -> f32 {
    if dt < 1.0 / 165.0 {
        return dt;
    }
    let target: f32 = if jumping || !grounded || dist_sq <= 1500.0 * 1500.0 {
        1.0 / 60.0
    } else if dist_sq <= 3000.0 * 3000.0 {
        1.0 / 30.0
    } else {
        1.0 / 20.0
    };
    target.max(dt)
}

/// Set the actors' pending vertical overrides, once before a frame's substeps; they stay
/// pending until [`clear_npc_script_vel`] for [`move_npcs`], which passes them to swimmers.
fn apply_npc_script_z(npcs: &mut std::collections::BTreeMap<u32, crate::phys::NpcBody>) {
    for b in npcs.values_mut() {
        if let Some(vz) = b.script_vel.vertical() {
            b.ch.vertical_speed = vz;
            if vz > 0.0 {
                b.ch.grounded = false;
            }
        }
    }
}

fn clear_npc_script_vel(npcs: &mut std::collections::BTreeMap<u32, crate::phys::NpcBody>) {
    for b in npcs.values_mut() {
        b.script_vel.clear();
    }
}

/// The actors another system walks, by the velocity it gave each: their moves planned at
/// once on the compute pool (`PhysWorld::plan_move_dt`, which only reads the world), then
/// put into the world in turn, as each would have been alone.
#[allow(clippy::too_many_arguments)]
fn move_npcs(
    world: &mut fnv_phys::PhysWorld,
    npcs: &mut std::collections::BTreeMap<u32, crate::phys::NpcBody>,
    walking: Vec<([f32; 2], [Option<f32>; 2])>,
    player_feet: Option<[f32; 3]>,
    mut falls: Option<&mut crate::falls::Falls>,
    fell: &mut MessageWriter<crate::falls::Fell>,
    mut p2b_hooks: Option<&mut crate::codemod_p2b::Phase2bEventQueue>,
    dt: f32,
    jump_events: &mut jump_event::JumpEvents,
) {
    let plan_span = info_span!("phys::npc_plan").entered();
    struct MovingNpc<'a> {
        id: u32,
        body: &'a mut crate::phys::NpcBody,
        velocity: [f32; 2],
        override_velocity: [Option<f32>; 2],
        step_dt: f32,
    }
    let mut moving: Vec<MovingNpc<'_>> = Vec::new();
    for ((&id, b), (velocity, override_velocity)) in npcs.iter_mut().zip(walking) {
        b.step_accum += dt;
        let dist_sq = player_feet.map_or(0.0, |pf| {
            let dx = b.ch.feet[0] - pf[0];
            let dy = b.ch.feet[1] - pf[1];
            let dz = b.ch.feet[2] - pf[2];
            dx * dx + dy * dy + dz * dz
        });
        let period = player_feet.map_or(dt, |_| npc_step_period(dist_sq, b.ch.grounded, b.jump, dt));
        let waking = b.ch.velocity == [0.0, 0.0] && velocity != [0.0, 0.0];
        let has_override = override_velocity.iter().any(|v| v.is_some()) || b.script_vel.vertical().is_some();
        if b.last_step_dt == 0.0 || b.jump || waking || has_override || b.step_accum + 1e-5 >= period {
            let step_dt = b.step_accum;
            moving.push(MovingNpc { id, body: b, velocity, override_velocity, step_dt });
        }
    }
    if moving.is_empty() {
        return;
    }
    world.update_queries_for(fnv_phys::QueryConsumer::Npc);
    let reader = &*world;
    let plan = |m: &mut MovingNpc<'_>| {
        m.body.prev_feet = m.body.ch.feet;
        let was_footing = crate::phys::step_lift::footing(&m.body.ch);
        let (s, push) = reader.plan_move_dt(
            &mut m.body.ch,
            CharacterInput {
                velocity: m.velocity,
                override_velocity: m.override_velocity,
                override_vertical: m.body.script_vel.vertical(),
                jump: std::mem::take(&mut m.body.jump),
                ..Default::default()
            },
            m.step_dt,
        );
        (was_footing, s, push)
    };
    let plans: Vec<_> = if moving.len() < PARALLEL_MOVES {
        moving.iter_mut().map(&plan).collect()
    } else {
        moving.par_chunk_map_mut(ComputeTaskPool::get(), MOVE_CHUNK, |_, chunk| chunk.iter_mut().map(&plan).collect::<Vec<_>>()).into_iter().flatten().collect()
    };
    drop(plan_span);
    let _apply = info_span!("phys::npc_apply").entered();
    for (MovingNpc { id, body: b, step_dt, .. }, (was_footing, s, push)) in moving.into_iter().zip(plans) {
        b.last_step_dt = step_dt;
        b.step_accum = 0.0;
        world.apply_move(&b.ch, push);
        jump_events.record(FormId(id), &s);
        record_p2b_step(p2b_hooks.as_deref_mut(), FormId(id), dt, &b.ch, &s);
        let (f, from) = (b.ch.feet, b.prev_feet);
        b.lift.step(f[2] - from[2], (f[0] - from[0]).hypot(f[1] - from[1]), was_footing && crate::phys::step_lift::footing(&b.ch), step_dt);
        if let Some((height, air_time)) = falls.as_deref_mut().and_then(|f| f.step(id, b.prev_feet[2], &s, step_dt)) {
            fell.write(crate::falls::Fell { actor: FormId(id), height, air_time, feet: s.feet });
        }
    }
}

/// One step of the actors another system walks while the player's character is not
/// moved by [`step`]'s own rule: held by furniture, or flying with ToggleCollision. Without
/// it they stood still the whole time, and the residents' stuck rule moved them on along
/// their paths every second (owner report 2026-10-27: Doc Mitchell "teleporting" to his
/// chair with the player already on the couch). They keep apart by `crate::blocking` as in
/// a step of the player's; the player's block is where the furniture holds it, not pushed,
/// or none when the player passes through everything. Returns the length of the step's
/// block list (none without `ActorBlocks`), for `crate::phys_load`.
#[allow(clippy::too_many_arguments)]
fn step_npcs_alone(
    world: &mut fnv_phys::PhysWorld,
    npcs: &mut std::collections::BTreeMap<u32, crate::phys::NpcBody>,
    actor_block_radii: &std::collections::HashMap<u32, f32>,
    player: Option<([f32; 3], f32, f32)>,
    blocks: Option<&mut crate::blocking::ActorBlocks>,
    falls: Option<&mut crate::falls::Falls>,
    fell: &mut MessageWriter<crate::falls::Fell>,
    jump_events: &mut jump_event::JumpEvents,
) -> Option<usize> {
    use crate::blocking::{clip, Block, Push, PLAYER};
    let dt = world.params.dt;
    let mut listed = None;
    let mut walking: Vec<([f32; 2], [Option<f32>; 2])> = npcs.values().map(|b| (b.velocity, b.script_vel.horizontal())).collect();
    for n in npcs.values_mut() {
        n.ch.passes_characters = blocks.is_some();
    }
    if let Some(b) = blocks {
        let placed = b.list.len();
        let mut all = std::mem::take(&mut b.list);
        all.extend(npcs.values().map(|n| Block::character(n.ch.id, n.ch.feet, crate::blocking::walking_radius(n.ch.params.radius, actor_block_radii.get(&n.ch.id).copied()), n.ch.params.height, false)));
        if let Some((feet, radius, height)) = player {
            all.push(Block::character(PLAYER, feet, radius, height, false));
        }
        listed = Some(all.len());
        let mut pushes: Vec<Push> = Vec::new();
        let mut stopped = false;
        for ((v, ov), n) in walking.iter_mut().zip(npcs.values()) {
            let mut asked = [ov[0].unwrap_or(v[0]), ov[1].unwrap_or(v[1])];
            if ov.iter().any(Option::is_some) {
                asked = fnv_phys::clamp_char_horizontal(asked);
            }
            let radius = crate::blocking::walking_radius(n.ch.params.radius, actor_block_radii.get(&n.ch.id).copied());
            let clipped = if b.carried.contains(&n.ch.id) {
                crate::blocking::clip_pushing_nobody(n.ch.id, asked, n.ch.feet, radius, n.ch.params.height, dt, &mut all)
            } else {
                clip(n.ch.id, asked, n.ch.feet, radius, n.ch.params.height, dt, &mut all, &mut pushes)
            };
            stopped |= clipped != asked;
            for a in 0..2 {
                if ov[a].is_some() {
                    ov[a] = Some(clipped[a]);
                } else {
                    v[a] = clipped[a];
                }
            }
        }
        b.steps_actor_blocked += u64::from(stopped);
        pushes.retain(|p| p.actor != PLAYER);
        b.steps_pushing[1] += u64::from(!pushes.is_empty());
        b.pushes.extend(pushes);
        all.truncate(placed);
        b.list = all;
    }
    move_npcs(world, npcs, walking, player.map(|p| p.0), falls, fell, None, dt, jump_events);
    listed
}

fn record_p2b_step(
    p2b: Option<&mut crate::codemod_p2b::Phase2bEventQueue>,
    actor: FormId,
    dt: f32,
    c: &fnv_phys::Character,
    step: &fnv_phys::CharacterStep,
) {
    let Some(q) = p2b else { return };
    if step.jump_started && q.wants(crate::codemod_p2b::Phase2bHook::Jump) {
        q.push(crate::codemod_p2b::Phase2bEvent::Jump { actor, feet: step.feet });
    }
    if q.wants(crate::codemod_p2b::Phase2bHook::MovementTick) {
        q.push(crate::codemod_p2b::Phase2bEvent::MovementTick {
            actor,
            dt,
            feet: step.feet,
            velocity: c.get_velocity(),
            grounded: step.grounded,
            swimming: step.swimming,
            sliding: step.sliding,
            wall_normal: c.ground_info().wall_contact_normal,
        });
    }
}

/// Feet, cell, heading and pitch last written to the simulation.
type SimPose = ([f32; 3], Option<u32>, f32, f32);

/// The simulation's X angle of the player (radians) for a view pitch: the view's pitch with
/// the sign turned, so that GetAngle X reads -89 looking up and 89 looking at the feet
/// [documented: GECK wiki GetAngle]; [`Player::pitch`] is negative looking down.
pub fn sim_pitch(pitch: f32) -> f32 {
    -pitch
}

/// Whether [`sync_sim`] writes the character's pose into the simulation's player this frame:
/// when it `changed` since the last write, or when the simulation no longer `held` it (a
/// save put back replaced the simulation's world, #6805), except while a travel is under
/// its loading screen (`travelling`, [`crate::loading::Loading::travelling`]). The game has
/// then put the player at the far side of a door (or of a MoveTo), which the character
/// reaches only when the `Travel` goes out; writing the old pose back put the player in the
/// cell left until then, so the actors brought along through the door were checked against
/// a player still indoors and nvforever's `residents.rs` `brought_onto_navmesh` left Boone
/// in a wall [observed: smoke `follower-door-off-navmesh`, #7233].
pub(crate) fn writes_sim_pose(changed: bool, held: bool, travelling: bool) -> bool {
    changed || !(held || travelling)
}

/// The simulation's player reference stands where the character does, in the cell of the
/// worldspace being played (`PhysState::worldspace`, which door travel changes) or the interior.
/// Whether it writes this frame: [`writes_sim_pose`].
fn sync_sim(
    phys: Res<PhysState>,
    player: Res<Player>,
    d: Res<PlayWorld>,
    loading: Option<Res<crate::loading::Loading>>,
    mut sim: ResMut<SimState>,
    mut last: Local<Option<SimPose>>,
) {
    let Some(c) = &phys.player else { return };
    let cell = match phys.space {
        Space::Interior(id) => Some(id),
        Space::Exterior => {
            let g = cell_of(c.feet[0], c.feet[1]);
            d.index.worldspaces.get(&phys.worldspace).and_then(|w| w.grid.get(&g)).copied()
        }
    };
    let now = (c.feet, cell, player.heading, player.pitch);
    // Unchanged since the last write, and the simulation still holds it: a save put back
    // (`crate::script`'s `restore_save`) replaces the simulation's world, whose player then
    // stood where the save had it until the player moved (#6805).
    let held = sim.world.peek(FormId::PLAYER_REF).is_some_and(|s| s.pos == c.feet && s.cell == cell.map(FormId));
    let travelling = loading.is_some_and(|l| l.travelling());
    if !writes_sim_pose(*last != Some(now), held, travelling) {
        return;
    }
    *last = Some(now);
    match sim.world.get(FormId::PLAYER_REF) {
        Ok(s) => {
            s.pos = c.feet;
            s.cell = cell.map(FormId);
            // The reference's z rotation is its compass heading in radians [hypothesis:
            // as door teleport markers' rotations are read for Travel]. Script writes to
            // the player's Z heading (`SetAngle`, `SetAngleEx`, `RotateAroundPoint`,
            // `Rotate`) are read back into `Player::heading` in
            // `script::apply_script_player_heading` (TAU heading normalization,
            // non-finite skips, and dropping writes under `ViewDriven(true)` are
            // NVForever choices, [design]).
            s.rot[2] = player.heading;
            // Its x rotation is the view's pitch (`sim_pitch`); a script's SetAngle X on
            // the player is not read back into the view pending observer check #124
            // (`docs/handoff/observer-checks.md`).
            s.rot[0] = sim_pitch(player.pitch);
        }
        Err(e) => warn_once!("simulation player reference: {e}"),
    }
}

fn log_status(time: Res<Time>, phys: Res<PhysState>, player: Res<Player>, mut status: ResMut<Status>) {
    status.elapsed += time.delta_secs();
    if status.elapsed < 1.0 {
        return;
    }
    let s = std::mem::take(&mut *status);
    let Some(c) = &phys.player else { return };
    let f = c.feet;
    let terrain = phys.terrain_z(f[0], f[1]);
    let water = phys.world.water_surface_at(f[0], f[1]);
    let touched: Vec<String> = s.touched.iter().map(|id| format!("{id:08X}")).collect();
    debug!(
        "player: feet ({:.0}, {:.0}, {:.1}) heading {:.1}° pitch {:.1}° terrain {} water {} swimming {}/{} grounded {}/{} sliding {} moved {:.0} of {:.0} units/s commanded, touched{} [{}]; physics: {} cells, {} refs with collision, {} steps{}",
        f[0],
        f[1],
        f[2],
        player.heading.to_degrees(),
        player.pitch.to_degrees(),
        terrain.map_or("-".to_string(), |t| format!("z {t:.1} (feet {:+.1})", f[2] - t)),
        water.map_or("-".to_string(), |w| format!("z {w:.1} (feet {:+.1})", f[2] - w)),
        s.swimming_steps,
        s.steps,
        s.grounded_steps,
        s.steps,
        s.last.as_ref().is_some_and(|l| l.sliding),
        s.moved / s.elapsed,
        s.commanded / s.elapsed,
        if s.touched_terrain { " terrain" } else { "" },
        touched.join(" "),
        phys.cells.len(),
        phys.world.stats().refs,
        phys.world.steps(),
        if s.waiting_frames > 0 { format!(", waited {} frames for its cell", s.waiting_frames) } else { String::new() },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The swim jump reads the load order's `fJumpSwimmingMult`, a run-time change before
    /// the plugins' value, and the built-in 2 without either (#7377 gap 5); the sync puts
    /// it on the player's character.
    #[test]
    fn swim_jump_follows_the_load_order_setting() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_sim::settings::Setting;
        use fnv_sim::{FormStore, RefTable, SimConfig, World};
        let empty: &'static FormStore = Box::leak(Box::default());
        let refs: &'static RefTable = Box::leak(Box::default());
        let mut store = FormStore::default();
        store.settings.insert(SWIM_JUMP_SETTING.to_ascii_lowercase(), Setting::Float(3.5));
        let forms: &'static FormStore = Box::leak(Box::new(store));
        let none = World::new(empty, refs, SimConfig::default());
        let plugins = World::new(forms, refs, SimConfig::default());
        let mut game = World::new(forms, refs, SimConfig::default());
        assert_eq!(swim_jump_mult(None, Some(&none)), 2.0, "the built-in default");
        assert_eq!(swim_jump_mult(None, Some(&plugins)), 3.5, "the plugins' value");
        game.change_setting(SWIM_JUMP_SETTING, Setting::Float(0.5)).unwrap();
        assert_eq!(swim_jump_mult(Some(&game), Some(&plugins)), 0.5, "a run-time change wins");

        let mut app = App::new();
        let mut phys = PhysState::default();
        phys.place_player([0.0; 3], 1.0, 1.0);
        assert_eq!(phys.player.as_ref().unwrap().params.swim_jump_mult, 2.0);
        app.insert_resource(phys).insert_resource(crate::sim::SimState { forms, refs, world: plugins });
        app.world_mut().run_system_once(sync_swim_jump).unwrap();
        assert_eq!(app.world().resource::<PhysState>().player.as_ref().unwrap().params.swim_jump_mult, 3.5);
    }

    #[test]
    fn player_ground_tracking_follows_live_subscriptions_on_move() {
        use crate::codemod_p2b::{Phase2bEventQueue, Phase2bHook};
        let mut world = fnv_phys::PhysWorld::new(fnv_phys::PhysParams::default());
        let mut player = world.add_character(0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 1.0]);
        let mut hooks = Phase2bEventQueue::default();
        move_player_with_tracking(&mut world, &mut player, CharacterInput::default(), None);
        assert!(!player.track_ground_info);
        hooks.subscribe("observer", Phase2bHook::MovementTick);
        move_player_with_tracking(&mut world, &mut player, CharacterInput::default(), Some(&hooks));
        assert!(player.track_ground_info);
        hooks.retire_owner("observer");
        move_player_with_tracking(&mut world, &mut player, CharacterInput::default(), Some(&hooks));
        assert!(!player.track_ground_info);
        hooks.subscribe("observer", Phase2bHook::Footstep);
        move_player_with_tracking(&mut world, &mut player, CharacterInput::default(), Some(&hooks));
        assert!(player.track_ground_info);
        hooks.unsubscribe("observer", Phase2bHook::Footstep);
        move_player_with_tracking(&mut world, &mut player, CharacterInput::default(), Some(&hooks));
        assert!(!player.track_ground_info);
    }

    include!("player/main_input_union_tests.rs");
    use std::f32::consts::{FRAC_PI_2, PI};

    /// #6805: the fall-through rule waits for the game's placement, and a player found
    /// under the terrain at the world origin goes back where the game put them, not onto
    /// the origin's terrain.
    /// #7233: the character's unchanged pose is not written back over the place the game
    /// put the player at while a travel is under its screen; a save put back (#6805) and a
    /// moved character still are.
    #[test]
    fn the_pose_is_not_written_back_over_a_travel_under_its_screen() {
        assert!(!writes_sim_pose(false, true, false), "unchanged and held: nothing to write");
        assert!(writes_sim_pose(false, false, false), "a save put back: written again (#6805)");
        assert!(!writes_sim_pose(false, false, true), "a door's travel waiting: the game's place stays");
        assert!(writes_sim_pose(true, false, true), "the character moved (the travel went out): written");
        assert!(writes_sim_pose(true, true, false));
    }

    /// #9615: the warning names the script that last moved the player, and says nothing of
    /// one when no script did.
    #[test]
    fn the_fall_warning_names_the_last_scripted_move() {
        assert_eq!(script_move_text(None), "");
        let last = ("SetPos in Test.esp|TestSCRIPT".to_string(), [-69_798.2, 4024.0, -26_000.0]);
        assert_eq!(script_move_text(Some(&last)), "; the last scripted move put the player at (-69798, 4024, -26000): SetPos in Test.esp|TestSCRIPT");
    }

    #[test]
    fn the_fall_rule_waits_for_the_placement_and_never_keeps_the_origin() {
        // WastelandNV's cell (0, 0) as the reports found it: terrain z 7256, feet at z 2.
        let (origin, terrain) = ([0.0, 0.0, 2.0], Some(7256.0));
        let saved = [-68_375.0, 4800.0, 8650.0];
        assert_eq!(fall_rule(origin, terrain, None), FallRule::Stay, "not placed yet: the position may be a default");
        assert_eq!(fall_rule(origin, terrain, Some(saved)), FallRule::BackToPlaced(saved, 7256.0));
        assert_eq!(fall_rule([0.4, -0.6, 103.0], terrain, Some(saved)), FallRule::BackToPlaced(saved, 7256.0));
        // A real fall elsewhere: back on the ground where it is, as before.
        let under = [-68_000.0, 4000.0, 2000.0];
        assert_eq!(fall_rule(under, Some(8600.0), Some(saved)), FallRule::Ground(8600.0));
        // Placed at the origin by the game (a worldspace built around it): a fall there is a fall.
        assert_eq!(fall_rule(origin, terrain, Some([0.0, 0.0, 7300.0])), FallRule::Ground(7256.0));
        // Above the terrain, within the slack under it, or with no terrain: nothing.
        assert_eq!(fall_rule([0.0, 0.0, 7300.0], terrain, Some(saved)), FallRule::Stay);
        assert_eq!(fall_rule([0.0, 0.0, 7256.0 - FELL_THROUGH + 1.0], terrain, Some(saved)), FallRule::Stay);
        assert_eq!(fall_rule(origin, None, Some(saved)), FallRule::Stay);
    }

    #[test]
    fn npc_plan_results_match_an_ordered_serial_snapshot() {
        use bevy::ecs::message::Messages;

        fn fixture(n: usize) -> crate::phys::PhysState {
            let mut phys = crate::phys::PhysState::default();
            phys.world = fnv_phys::PhysWorld::new(fnv_phys::PhysParams { dt: 1.0 / 60.0, ..Default::default() }).into();
            let side = fnv_world::land::SIDE;
            phys.world.add_terrain((0, 0), &vec![0.0; side * side]);
            for i in (0..n as u32).rev() {
                let id = 0x8000 + i;
                let mut ch = phys.world.add_character(
                    id, fnv_phys::CharacterParams::default(),
                    [256.0 + i as f32 * 96.0, 256.0, 220.0 + i as f32 * 5.0],
                );
                ch.hold_when_idle_static = i % 2 == 0;
                phys.npcs.insert(id, crate::phys::NpcBody {
                    prev_feet: ch.feet, standing_height: ch.params.height, ch,
                    velocity: [0.0; 2], script_vel: Default::default(), jump: false, sink: 0.0, lift: Default::default(), sneak_crouch: false,
                    step_accum: 0.0, last_step_dt: 0.0,
                });
            }
            phys.world.step();
            phys
        }

        fn velocity(i: usize, frame: usize) -> [f32; 2] {
            if (48..75).contains(&frame) || i.is_multiple_of(2) {
                [0.0; 2]
            } else {
                [i as f32 * 15.0, -20.0 - i as f32 * 10.0]
            }
        }

        ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        for n in [0, 1, 2, 6] {
            let mut oracle = fixture(n);
            let dt = oracle.world.params.dt;
            let mut oracle_falls = crate::falls::Falls::default();
            let mut app = App::new();
            app.insert_resource(fixture(n)).init_resource::<crate::falls::Falls>().add_message::<crate::falls::Fell>()
                .add_message::<jump_event::JumpStarted>();
            let movement = app.world_mut().register_system(move |
                mut phys: ResMut<crate::phys::PhysState>, mut falls: ResMut<crate::falls::Falls>,
                mut fell: MessageWriter<crate::falls::Fell>, mut frame: Local<usize>,
                mut jump_events: jump_event::JumpEvents,
            | {
                let crate::phys::PhysState { world, npcs, .. } = &mut *phys;
                for (i, body) in npcs.values_mut().enumerate() {
                    body.jump = *frame == 75 && i.is_multiple_of(2);
                }
                move_npcs(world, npcs, (0..n).map(|i| (velocity(i, *frame), [None; 2])).collect(), None, Some(&mut falls), &mut fell, None, dt, &mut jump_events);
                world.step();
                *frame += 1;
            });

            let mut fall_count = 0;
            for frame in 0..120 {
                oracle.world.update_queries_for(fnv_phys::QueryConsumer::Npc);
                let expected: Vec<_> = oracle.npcs.values_mut().enumerate().map(|(i, body)| {
                    body.prev_feet = body.ch.feet;
                    let footing = crate::phys::step_lift::footing(&body.ch);
                    let (step, push) = oracle.world.plan_move(&mut body.ch, CharacterInput {
                        velocity: velocity(i, frame), jump: frame == 75 && i.is_multiple_of(2), ..Default::default()
                    });
                    (footing, step, push)
                }).collect();
                let mut expected_falls = Vec::new();
                for ((&id, body), (footing, step, push)) in oracle.npcs.iter_mut().zip(expected) {
                    oracle.world.apply_move(&body.ch, push);
                    let (to, from) = (body.ch.feet, body.prev_feet);
                    body.lift.step(to[2] - from[2], (to[0] - from[0]).hypot(to[1] - from[1]),
                        footing && crate::phys::step_lift::footing(&body.ch), dt);
                    if let Some(height) = oracle_falls.step(id, from[2], &step, dt) {
                        expected_falls.push((FormId(id), height, step.feet));
                    }
                }
                oracle.world.step();

                app.world_mut().run_system(movement).unwrap();
                let actual_falls: Vec<_> = app.world_mut().resource_mut::<Messages<crate::falls::Fell>>()
                    .drain().map(|e| (e.actor, (e.height, e.air_time), e.feet)).collect();
                assert_eq!(actual_falls, expected_falls);
                fall_count += actual_falls.len();
                let actual = app.world().resource::<crate::phys::PhysState>();
                for (&id, body) in &oracle.npcs {
                    let result = &actual.npcs[&id];
                    assert_eq!(result.ch.feet, body.ch.feet, "{id:#x}, frame {frame}");
                    assert_eq!(result.ch.grounded, body.ch.grounded);
                    assert_eq!(result.ch.velocity, body.ch.velocity);
                    assert_eq!(result.ch.vertical_speed, body.ch.vertical_speed);
                    assert_eq!(result.ch.held_steps, body.ch.held_steps);
                    assert_eq!(result.prev_feet, body.prev_feet);
                    assert_eq!(result.jump, body.jump);
                    assert_eq!(result.lift, body.lift);
                }
            }
            assert!(n == 0 || fall_count >= n);
        }
    }

    fn gyro_look_app() -> App {
        let mut app = App::new();
        app.insert_resource(State::new(PlayState::Playing))
            .insert_resource(Time::<()>::default())
            .init_resource::<Bindings>()
            .init_resource::<crate::control::ControlLocks>()
            .init_resource::<PlayerControl>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(AccumulatedMouseMotion { delta: Vec2::ZERO })
            .insert_resource(GyroLook { radians: Vec2::new(0.02, -0.01) })
            .insert_resource(Player { heading: 1.0, pitch: 0.0, eye_height: 112.0,
                feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_systems(Update, mouse_look);
        app.world_mut().spawn((PrimaryWindow, CursorOptions {
            grab_mode: CursorGrabMode::Confined, ..default()
        }));
        app
    }

    fn consumable_look_app(looking_disabled: bool) -> App {
        let mut app = gyro_look_app();
        app.world_mut().remove_resource::<GyroLook>();
        // The arms rig supplies an animated camera pose without taking ownership
        // of the view; an optional consumable control mask only holds the Pip-Boy.
        app.insert_resource(ViewDriven(false))
            .insert_resource(crate::control::ControlLocks::from_flags([
                false, true, false, false, looking_disabled, false, false,
            ]));
        let world = app.world_mut();
        world.resource_mut::<Player>().body_view = Some(Quat::from_rotation_x(0.3));
        world.resource_mut::<Bindings>().mouse_sensitivity = 0.01;
        world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(10.0, 5.0);
        app
    }

    #[test]
    fn consumable_camera_overlay_leaves_both_mouse_axes_live() {
        let mut app = consumable_look_app(false);
        app.update();
        let player = app.world().resource::<Player>();
        assert!((player.heading - 1.1).abs() < 1e-6);
        assert!((player.pitch + 0.05).abs() < 1e-6);
    }

    #[test]
    fn consumable_camera_overlay_leaves_seated_look_in_the_furniture_frame() {
        let mut app = consumable_look_app(false);
        let feet = [10.0, 20.0, 30.0];
        app.insert_resource(crate::furniture::PlayerSeat {
            hold: Some(feet),
            bed: true,
            ..default()
        });
        app.update();
        let seat = app.world().resource::<crate::furniture::PlayerSeat>();
        assert_eq!(seat.hold, Some(feet));
        assert!((seat.look[0] - 0.1).abs() < 1e-6);
        assert!((seat.look[1] + 0.05).abs() < 1e-6);
    }

    #[test]
    fn explicit_look_lock_discards_smoothed_mouse_input_during_a_consumable_idle() {
        let mut app = consumable_look_app(true);
        app.insert_resource(crate::tweaks::TweakSettings {
            smooth_look: true,
            ..default()
        });
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
        app.update();
        let player = app.world().resource::<Player>();
        assert_eq!((player.heading, player.pitch), (1.0, 0.0));

        app.world_mut().resource_mut::<crate::control::ControlLocks>().looking = false;
        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ZERO;
        app.update();
        let player = app.world().resource::<Player>();
        assert_eq!((player.heading, player.pitch), (1.0, 0.0));

        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(10.0, 5.0);
        app.update();
        let player = app.world().resource::<Player>();
        assert!(player.heading > 1.0 && player.pitch < 0.0);
    }

    /// The frame's look turn [`mouse_look`] leaves for the scripts' GetCameraMovement.
    fn told_turn(app: &App) -> [f32; 2] {
        app.world().resource::<LookTurn>().0
    }

    fn near_turn(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    /// HipControl's editor (#8451): a script disables looking (and, with it, other
    /// controls) and steers the weapon with GetCameraMovement. The view stays still and
    /// the scripts still read the mouse's turn, with the signs of a free look.
    #[test]
    fn a_script_held_look_still_tells_the_mouse_turn_to_get_camera_movement() {
        for locks in [
            crate::control::ControlLocks::from_flags([false, true, false, true, true, false, false]),
            crate::control::ControlLocks::ALL,
        ] {
            for inverted in [false, true] {
                let mut app = consumable_look_app(true);
                app.init_resource::<LookTurn>().insert_resource(locks);
                app.world_mut().resource_mut::<Bindings>().invert_y = inverted;
                app.update();
                let player = app.world().resource::<Player>();
                assert_eq!((player.heading, player.pitch), (1.0, 0.0), "the view does not turn");
                let down = if inverted { -0.05 } else { 0.05 };
                assert!(near_turn(told_turn(&app), [0.1, down]), "{locks:?} inverted {inverted}: {:?}", told_turn(&app));

                // No motion the next frame: nothing told.
                app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ZERO;
                app.update();
                assert_eq!(told_turn(&app), [0.0; 2]);

                // Left and up: the mirror image.
                app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(-10.0, -5.0);
                app.update();
                assert!(near_turn(told_turn(&app), [-0.1, -down]), "{:?}", told_turn(&app));
                let player = app.world().resource::<Player>();
                assert_eq!((player.heading, player.pitch), (1.0, 0.0));
            }
        }
    }

    /// The held turn is the turn the same input makes with looking free, and the pitch's
    /// limit does not cut it (the view is not where the turn would take it).
    #[test]
    fn the_held_turn_matches_the_free_turn_and_ignores_the_pitch_limit() {
        let mut free = consumable_look_app(false);
        free.init_resource::<LookTurn>();
        free.update();
        let mut held = consumable_look_app(true);
        held.init_resource::<LookTurn>();
        held.update();
        assert!(near_turn(told_turn(&held), told_turn(&free)), "{:?} vs {:?}", told_turn(&held), told_turn(&free));

        // Looking all the way down: free, the clamp leaves no pitch turn; held, the
        // input's turn is told whole.
        for app in [&mut free, &mut held] {
            app.world_mut().resource_mut::<Player>().pitch = -MAX_PITCH;
            app.update();
        }
        assert!(told_turn(&free)[1].abs() < 1e-6, "{:?}", told_turn(&free));
        assert!(near_turn(told_turn(&held), [0.1, 0.05]), "{:?}", told_turn(&held));
    }

    /// The Smooth Camera tweak does not spread a held look over later frames: the whole
    /// turn is told on the frame of the input, and nothing is left over after the lock.
    #[test]
    fn a_held_look_is_told_unsmoothed_and_leaves_no_remainder() {
        let mut app = consumable_look_app(true);
        app.init_resource::<LookTurn>()
            .insert_resource(crate::tweaks::TweakSettings { smooth_look: true, ..default() });
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
        app.update();
        assert!(near_turn(told_turn(&app), [0.1, 0.05]), "{:?}", told_turn(&app));
        app.world_mut().resource_mut::<crate::control::ControlLocks>().looking = false;
        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ZERO;
        app.update();
        assert_eq!(told_turn(&app), [0.0; 2]);
        let player = app.world().resource::<Player>();
        assert_eq!((player.heading, player.pitch), (1.0, 0.0));
    }

    /// A controller's right stick, looking held: the stick's turn is told, the view stays.
    #[test]
    fn a_script_held_look_tells_the_right_stick_turn() {
        use bevy::input::gamepad::{Gamepad, GamepadAxis};
        let mut app = consumable_look_app(true);
        app.init_resource::<LookTurn>();
        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ZERO;
        app.world_mut().resource_mut::<Bindings>().device = crate::bindings::InputDevice::Controller;
        let mut pad = Gamepad::default();
        pad.analog_mut().set(GamepadAxis::RightStickX, 0.8);
        pad.analog_mut().set(GamepadAxis::RightStickY, -0.6);
        app.world_mut().spawn(pad);
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
        app.update();
        let turn = told_turn(&app);
        assert!(turn[0] > 0.0 && turn[1] > 0.0, "right and down: {turn:?}");
        let player = app.world().resource::<Player>();
        assert_eq!((player.heading, player.pitch), (1.0, 0.0));

        // The same push with looking free turns the view by what was told.
        app.world_mut().resource_mut::<crate::control::ControlLocks>().looking = false;
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
        app.update();
        let player = app.world().resource::<Player>();
        assert!(near_turn(look_turn((1.0, 0.0), (player.heading, player.pitch)), told_turn(&app)));
        assert!(near_turn(told_turn(&app), turn), "{:?} vs {turn:?}", told_turn(&app));
    }

    #[test]
    fn consumable_camera_overlay_respects_dialogue_and_classic_vats_camera_ownership() {
        use crate::vats_mode::{Phase, VatsMode};

        let mut dialogue = consumable_look_app(false);
        dialogue.insert_resource(State::new(PlayState::Dialogue))
            .insert_resource(crate::dialogue::FreeLook(true))
            .insert_resource(crate::dialogue_zoom::DialogueZoom::for_test_conversation());
        for _ in 0..3 {
            dialogue.update();
            let player = dialogue.world().resource::<Player>();
            assert_eq!((player.heading, player.pitch), (1.0, 0.0));
        }

        let mut vats = consumable_look_app(false);
        let mut mode = VatsMode::default();
        assert!(!mode.holds_view());
        mode.phase = Phase::Marking;
        assert!(mode.holds_view());
        vats.insert_resource(mode);
        vats.update();
        let player = vats.world().resource::<Player>();
        assert_eq!((player.heading, player.pitch), (1.0, 0.0));
    }
    #[test]
    fn gyro_signs_are_independent_of_device_inversion_in_the_actual_look_route() {
        for inverted in [false, true] {
            for gx in [-0.02, 0.02] {
                for gy in [-0.01, 0.01] {
                    let mut app = gyro_look_app();
                    {
                        let mut bindings = app.world_mut().resource_mut::<Bindings>();
                        bindings.invert_y = inverted;
                        bindings.mouse_sensitivity = 0.01;
                    }
                    app.world_mut().resource_mut::<GyroLook>().radians = Vec2::new(gx, gy);
                    app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(10.0, 5.0);
                    app.update();
                    let player = app.world().resource::<Player>();
                    assert!((player.heading - (1.1 + gx)).abs() < 1e-6);
                    let device_pitch = if inverted { 0.05 } else { -0.05 };
                    assert!((player.pitch - (device_pitch - gy)).abs() < 1e-6);
                    assert_eq!(app.world().resource::<Bindings>().invert_y, inverted);
                    assert_eq!(app.world().resource::<AccumulatedMouseMotion>().delta, Vec2::new(10.0, 5.0));
                }
            }
        }
    }
    #[test]
    fn gyro_does_not_change_the_controller_or_zero_sensor_inversion_route() {
        for inverted in [false, true] {
            let mut app = gyro_look_app();
            app.world_mut().resource_mut::<Bindings>().invert_y = inverted;
            app.world_mut().resource_mut::<Bindings>().mouse_sensitivity = 0.01;
            app.world_mut().resource_mut::<GyroLook>().radians = Vec2::ZERO;
            app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(10.0, 5.0);
            app.update();
            assert!((app.world().resource::<Player>().pitch - if inverted { 0.05 } else { -0.05 }).abs() < 1e-6);
            let mut controller = gyro_look_app();
            controller.world_mut().resource_mut::<Bindings>().device = crate::bindings::InputDevice::Controller;
            controller.world_mut().resource_mut::<Bindings>().invert_y = inverted;
            controller.update();
            assert_eq!((controller.world().resource::<Player>().heading, controller.world().resource::<Player>().pitch), (1.0, 0.0));
        }
    }
    #[test]
    fn gyro_uses_the_live_look_route_with_independent_gain_and_preserves_script_axes() {
        let mut app = gyro_look_app();
        app.world_mut().resource_mut::<Bindings>().mouse_sensitivity = 0.01;
        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(10.0, 5.0);
        app.init_resource::<crate::script_switches::ScriptSwitches>();
        app.world_mut().resource_mut::<crate::script_switches::ScriptSwitches>().mouse_axes = 1;
        let switches = *app.world().resource::<crate::script_switches::ScriptSwitches>();
        app.update();
        let player = app.world().resource::<Player>();
        assert!((player.heading - 1.12).abs() < 1e-6);
        assert_eq!(player.pitch, 0.0);
        assert_eq!(*app.world().resource::<crate::script_switches::ScriptSwitches>(), switches);
    }
    #[test]
    fn gyro_respects_modal_controller_script_and_camera_look_ownership() {
        for case in 0..5 {
            let mut app = gyro_look_app();
            match case {
                0 => app.insert_resource(State::new(PlayState::Menu)),
                1 => { app.world_mut().resource_mut::<Bindings>().device = crate::bindings::InputDevice::Controller; &mut app },
                2 => { app.world_mut().resource_mut::<crate::control::ControlLocks>().looking = true; &mut app },
                3 => app.insert_resource(ViewDriven(true)),
                _ => { app.world_mut().resource_mut::<PlayerControl>().wheel = true; &mut app },
            };
            app.update();
            let player = app.world().resource::<Player>();
            assert_eq!((player.heading, player.pitch), (1.0, 0.0), "case {case}");
        }
    }
    #[test]
    fn platform_loading_blocks_physical_mouse_and_gyro_without_changing_hardware_motion() {
        let mut app = gyro_look_app();
        app.init_resource::<crate::pad::PlatformInputGate>();
        app.world_mut().resource_mut::<crate::pad::PlatformInputGate>().set_blocked(true);
        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(100.0, 50.0);
        app.update();
        assert_eq!(app.world().resource::<Player>().heading, 1.0);
        assert_eq!(app.world().resource::<AccumulatedMouseMotion>().delta, Vec2::new(100.0, 50.0));
        app.world_mut().resource_mut::<crate::pad::PlatformInputGate>().set_blocked(false);
        app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ZERO;
        app.world_mut().resource_mut::<GyroLook>().radians = Vec2::ZERO;
        app.update();
        assert_eq!(app.world().resource::<Player>().heading, 1.0);
        app.world_mut().resource_mut::<GyroLook>().radians = Vec2::new(0.03, 0.0);
        app.update();
        assert!((app.world().resource::<Player>().heading - 1.03).abs() < 1e-6);
    }

    const SPEEDS: MoveSpeeds = MoveSpeeds { walk: 77.0, run: 308.0 };

    /// A menu, a conversation or a loading screen keeps the share of a step everything is
    /// drawn at: nothing drawn between steps shifts when one opens or closes.
    #[test]
    fn the_drawn_blend_holds_while_not_playing() {
        for state in [PlayState::Menu, PlayState::Dialogue, PlayState::Loading] {
            let mut app = App::new();
            let player = Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
            app.insert_resource(State::new(state))
                .insert_resource(crate::script_draw::tests::play_over(&[]))
                .insert_resource(SPEEDS)
                .insert_resource(player)
                .insert_resource(PhysState::default())
                .init_resource::<Time>()
                .init_resource::<MoveIntent>()
                .init_resource::<Status>()
                .init_resource::<crate::furniture::PlayerSeat>()
                .init_resource::<NoClip>()
                .init_resource::<Lunge>()
                .init_resource::<crate::inertia::MovementInertia>()
                .add_message::<crate::rumble::Landed>()
                .add_message::<crate::falls::Fell>()
                .add_message::<jump_event::JumpStarted>()
                .add_systems(Update, step);
            let dt = app.world().resource::<PhysState>().world.params.dt;
            app.world_mut().resource_mut::<PhysState>().stepper.accumulated = f64::from(dt) * 0.4;
            let before = app.world().resource::<PhysState>().draw_alpha();
            for _ in 0..3 {
                app.update();
            }
            let p = app.world().resource::<PhysState>();
            assert_eq!(p.draw_alpha(), before, "{state:?}");
            assert!((before - 0.4).abs() < 1e-5);
        }
    }

    /// #8370: a `SetActorVelocity` override queued while a menu is open (the player's and
    /// an actor's) is dropped on that frame, not carried to the first frame after the menu
    /// closes. Made-up values.
    #[test]
    fn script_velocity_overrides_from_a_menu_do_not_carry_over() {
        for state in [PlayState::Menu, PlayState::Dialogue, PlayState::Loading] {
            let mut app = App::new();
            let player = Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
            let mut phys = PhysState::default();
            let ch = phys.world.add_character(FormId::PLAYER_REF.0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 10.0]);
            phys.player = Some(ch);
            let npc_id = 0x7701;
            let npc_ch = phys.world.add_character(npc_id, fnv_phys::CharacterParams::default(), [100.0, 0.0, 10.0]);
            let standing_height = npc_ch.params.height;
            phys.npcs.insert(
                npc_id,
                crate::phys::NpcBody {
                    prev_feet: npc_ch.feet,
                    ch: npc_ch,
                    velocity: [0.0; 2],
                    script_vel: crate::phys::ScriptVelocity::default(),
                    jump: false,
                    sink: 0.0,
                    lift: Default::default(),
                    standing_height,
                    sneak_crouch: false,
                    step_accum: 0.0,
                    last_step_dt: 0.0,
                },
            );
            assert!(phys.apply_script_velocity(FormId::PLAYER_REF.0, [Some(240.0), None, Some(130.0)]));
            assert!(phys.apply_script_velocity(npc_id, [None, Some(-60.0), None]));
            app.insert_resource(State::new(state))
                .insert_resource(crate::script_draw::tests::play_over(&[]))
                .insert_resource(SPEEDS)
                .insert_resource(player)
                .insert_resource(phys)
                .init_resource::<Time>()
                .init_resource::<MoveIntent>()
                .init_resource::<Status>()
                .init_resource::<crate::furniture::PlayerSeat>()
                .init_resource::<NoClip>()
                .init_resource::<Lunge>()
                .init_resource::<crate::inertia::MovementInertia>()
                .add_message::<crate::rumble::Landed>()
                .add_message::<crate::falls::Fell>()
                .add_message::<jump_event::JumpStarted>()
                .add_systems(Update, step);
            app.update();
            let p = app.world().resource::<PhysState>();
            assert!(p.player_script_vel.is_empty(), "{state:?}: the player's override is dropped");
            assert!(p.npcs[&npc_id].script_vel.is_empty(), "{state:?}: the actor's override is dropped");
            assert_eq!(p.player.as_ref().unwrap().vertical_speed, 0.0, "{state:?}: nothing applied");
        }
    }

    /// A physics world with the player and one actor, each with a pending
    /// `SetActorVelocity` override (made-up values); the actor's id.
    fn phys_with_script_overrides() -> (PhysState, u32) {
        let mut phys = PhysState::default();
        let ch = phys.world.add_character(FormId::PLAYER_REF.0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 10.0]);
        phys.player = Some(ch);
        let npc_id = 0x7701;
        let npc_ch = phys.world.add_character(npc_id, fnv_phys::CharacterParams::default(), [100.0, 0.0, 10.0]);
        let standing_height = npc_ch.params.height;
        phys.npcs.insert(
            npc_id,
            crate::phys::NpcBody {
                prev_feet: npc_ch.feet,
                ch: npc_ch,
                velocity: [0.0; 2],
                script_vel: crate::phys::ScriptVelocity::default(),
                jump: false,
                sink: 0.0,
                lift: Default::default(),
                standing_height,
                sneak_crouch: false,
                step_accum: 0.0,
                last_step_dt: 0.0,
            },
        );
        assert!(phys.apply_script_velocity(FormId::PLAYER_REF.0, [Some(240.0), None, Some(130.0)]));
        assert!(phys.apply_script_velocity(npc_id, [None, Some(-60.0), None]));
        (phys, npc_id)
    }

    /// The step system alone in `state`, over `phys` (no frame time: nothing steps).
    fn step_app(state: PlayState, phys: PhysState) -> App {
        let mut app = App::new();
        let player = Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        app.insert_resource(State::new(state))
            .insert_resource(crate::script_draw::tests::play_over(&[]))
            .insert_resource(SPEEDS)
            .insert_resource(player)
            .insert_resource(phys)
            .init_resource::<Time>()
            .init_resource::<MoveIntent>()
            .init_resource::<Status>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .init_resource::<NoClip>()
            .init_resource::<Lunge>()
            .init_resource::<crate::inertia::MovementInertia>()
            .add_message::<crate::rumble::Landed>()
            .add_message::<crate::falls::Fell>()
            .add_message::<jump_event::JumpStarted>()
            .add_systems(Update, step);
        app
    }

    /// #8370: while the player waits for the cell underfoot nothing steps, so a pending
    /// override (the player's and an actor's) is dropped, not fired when the cell arrives.
    #[test]
    fn script_velocity_overrides_while_waiting_for_a_cell_do_not_carry_over() {
        let (phys, npc_id) = phys_with_script_overrides();
        // No cell loaded: the player's cell is not ready.
        let mut app = step_app(PlayState::Playing, phys);
        app.update();
        assert_eq!(app.world().resource::<Status>().waiting_frames, 1, "the frame waited for its cell");
        let p = app.world().resource::<PhysState>();
        assert!(p.player_script_vel.is_empty());
        assert!(p.npcs[&npc_id].script_vel.is_empty());
        assert_eq!(p.player.as_ref().unwrap().vertical_speed, 0.0, "nothing applied");
    }

    /// #8370: a vertical override reaches a swimmer, the player and an actor, for the one
    /// stepped frame; the swimming rule would set its own speed over the character's.
    #[test]
    fn a_vertical_script_velocity_moves_swimmers_for_one_frame() {
        let (mut phys, npc_id) = phys_with_script_overrides();
        phys.space = crate::phys::cells::Space::Interior(7);
        phys.cells.insert(crate::phys::cells::PhysCell::Interior(7), crate::phys::LoadedCell::default());
        phys.world.set_water(fnv_phys::WaterArea::Interior, Some(500.0));
        phys.player.as_mut().unwrap().swimming = true;
        phys.npcs.get_mut(&npc_id).unwrap().ch.swimming = true;
        assert!(phys.apply_script_velocity(npc_id, [None, None, Some(-70.0)]));
        let dt = phys.world.params.dt;
        let mut app = step_app(PlayState::Playing, phys);
        let mut tick = || {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(dt));
            app.update();
            let p = app.world().resource::<PhysState>();
            let (c, n) = (p.player.as_ref().unwrap(), &p.npcs[&npc_id].ch);
            assert!(c.swimming && n.swimming);
            [(c.feet[2], c.vertical_speed), (n.feet[2], n.vertical_speed)]
        };
        let [player, npc] = tick();
        assert_eq!((player.1, npc.1), (130.0, -70.0));
        assert!((player.0 - 10.0 - 130.0 * dt).abs() < 0.01 && (npc.0 - 10.0 + 70.0 * dt).abs() < 0.01, "{player:?} {npc:?}");
        // The next frame has no override: both stay at their depth.
        let [player2, npc2] = tick();
        assert_eq!((player2.1, npc2.1), (0.0, 0.0));
        assert!((player2.0 - player.0).abs() < 0.01 && (npc2.0 - npc.0).abs() < 0.01, "{player2:?} {npc2:?}");
    }

    /// #8370: in its own menu while another co-op player keeps the world going, the player
    /// stands, so its override is dropped; the actors' are kept for their next step.
    #[test]
    fn a_coop_menu_drops_the_players_override_and_keeps_the_actors() {
        let (mut phys, npc_id) = phys_with_script_overrides();
        phys.space = crate::phys::cells::Space::Interior(7);
        phys.cells.insert(crate::phys::cells::PhysCell::Interior(7), crate::phys::LoadedCell::default());
        let mut app = step_app(PlayState::Menu, phys);
        app.insert_resource(crate::coop_hold::CoopHold::of(&[false], true));
        app.update();
        assert_eq!(app.world().resource::<Status>().waiting_frames, 0, "the cell was ready: the frame went on");
        let p = app.world().resource::<PhysState>();
        assert!(p.player_script_vel.is_empty(), "the player's override is dropped");
        assert_eq!(p.npcs[&npc_id].script_vel, crate::phys::ScriptVelocity { axes: [None, Some(-60.0), None] }, "the actor's is kept");
        assert_eq!(p.player.as_ref().unwrap().vertical_speed, 0.0, "nothing applied to the player");
    }

    /// #9451: running with Movement Inertia on, a menu or a conversation over a world that
    /// goes on leaves no glide for the clips to play; with the clock held the speed is kept.
    #[test]
    fn a_menu_over_a_living_world_leaves_no_glide() {
        for (state, clock_runs) in [(PlayState::Menu, true), (PlayState::Dialogue, true), (PlayState::Menu, false)] {
            let (mut phys, _) = phys_with_script_overrides();
            phys.space = crate::phys::cells::Space::Interior(7);
            phys.cells.insert(crate::phys::cells::PhysCell::Interior(7), crate::phys::LoadedCell::default());
            let dt = phys.world.params.dt;
            let feet = phys.player.as_ref().unwrap().feet;
            let mut app = step_app(state, phys);
            {
                let mut m = app.world_mut().resource_mut::<crate::inertia::MovementInertia>();
                (m.advanced, m.on) = (true, true);
                m.follow([0.0, 344.0]);
                m.end_frame(feet, true);
                assert_eq!(m.clip_intent(0.0, 0.0, false, 0.0).0, 1.0, "no key held: the clips glide on");
            }
            if clock_runs {
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(dt * 1.5));
            }
            app.update();
            let m = app.world().resource::<crate::inertia::MovementInertia>();
            let clips = m.clip_intent(0.0, 0.0, false, 0.0);
            assert_eq!((clips.0, clips.1), (if clock_runs { 0.0 } else { 1.0 }, 0.0), "{state:?}, clock runs: {clock_runs}");
        }
    }

    /// #2201: at the default Vertical Sensitivity (1) the mouse and the right stick turn the
    /// view exactly as before; another value changes the pitch only.
    #[test]
    fn the_vertical_sensitivity_at_its_default_leaves_the_look_as_it_was() {
        let b = crate::bindings::Bindings::game_defaults();
        let mut pad = b.clone();
        pad.device = crate::bindings::InputDevice::Controller;
        // A mouse's counts, and a stick's turn as the look system builds it.
        let mouse = Vec2::new(37.0, -21.0);
        let stick = Vec2::new(0.6 * b.look_speed[0] * 0.016, -0.4 * b.look_speed[1] * 0.016);
        for (bind, delta, s) in [(&b, mouse, b.mouse_sensitivity), (&pad, stick, STICK_LOOK_RADIANS)] {
            assert_eq!(bind.vertical_sensitivity(), 1.0);
            let scaled = vertical_scaled(delta, bind.vertical_sensitivity());
            assert_eq!(scaled, delta);
            for inv in [false, true] {
                assert_eq!(look_with(0.3, 0.1, scaled, s, inv), look_with(0.3, 0.1, delta, s, inv));
            }
            // Half: the heading as before, the pitch turned half as far.
            let (h, p) = look_with(0.3, 0.1, vertical_scaled(delta, 0.5), s, false);
            let (h1, p1) = look_with(0.3, 0.1, delta, s, false);
            assert_eq!(h, h1);
            assert!(((p - 0.1) - (p1 - 0.1) / 2.0).abs() < 1e-6, "{p} {p1}");
        }
    }

    /// Owner 2026-11-15: the Aim Sensitivity scales the look by how far the view is zoomed
    /// for the aim (`crate::aim_zoom::AimZoom::share`); unzoomed (the hip look), and at 100%,
    /// the look is exactly as before.
    #[test]
    fn the_aim_sensitivity_scales_the_look_only_while_zoomed_for_the_aim() {
        use bevy::input::mouse::AccumulatedMouseMotion;
        use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
        for zoomed in [0.0, 0.25, 0.5, 1.0] {
            assert_eq!(aim_scale(1.0, zoomed), 1.0, "100%: as before");
        }
        for aim in [crate::bindings::SENSITIVITY_LEAST, 0.5, 1.5, crate::bindings::SENSITIVITY_MOST] {
            assert_eq!(aim_scale(aim, 0.0), 1.0, "unzoomed: as before");
            assert!((aim_scale(aim, 1.0) - aim).abs() < 1e-6, "{aim}");
        }
        assert!((aim_scale(0.5, 0.5) - 0.75).abs() < 1e-6, "in step with the zoom");
        // The zoom's share as the field of view moves: none at rest, all at the full zoom.
        let mut z = crate::aim_zoom::AimZoom::default();
        assert_eq!(z.share(), 0.0);
        z.blend = 1.0;
        assert_eq!(z.share(), 1.0);
        // Through the look system: the mouse's turn this frame at an Aim Sensitivity `aim`
        // with the aim's zoom at `blend`.
        let turned = |aim: f32, blend: f32| {
            let mut app = App::new();
            let mut zoom = crate::aim_zoom::AimZoom::default();
            zoom.blend = blend;
            let mut b = Bindings::game_defaults();
            b.aim = [aim, 1.0];
            app.insert_resource(State::new(PlayState::Playing))
                .insert_resource(Time::<()>::default())
                .insert_resource(b)
                .insert_resource(zoom)
                .init_resource::<crate::control::ControlLocks>()
                .init_resource::<PlayerControl>()
                .init_resource::<crate::furniture::PlayerSeat>()
                .insert_resource(AccumulatedMouseMotion { delta: Vec2::new(80.0, 20.0) })
                .insert_resource(Player { heading: 1.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_systems(Update, mouse_look);
            app.world_mut().spawn((PrimaryWindow, CursorOptions { grab_mode: CursorGrabMode::Confined, ..default() }));
            app.update();
            let p = app.world().resource::<Player>();
            (p.heading - 1.0, p.pitch)
        };
        let hip = turned(1.0, 0.0);
        assert!(hip.0 > 0.0 && hip.1 < 0.0, "{hip:?}");
        assert_eq!(turned(0.5, 0.0), hip, "unzoomed the Aim Sensitivity does nothing");
        assert_eq!(turned(1.0, 1.0), hip, "at 100% the zoomed look is as before");
        let half = turned(0.5, 1.0);
        assert!((half.0 - hip.0 / 2.0).abs() < 1e-6 && (half.1 - hip.1 / 2.0).abs() < 1e-6, "both axes half as far: {half:?} {hip:?}");
    }

    #[test]
    fn pixel_velocity_match_scales_mouse_look_with_zoom_and_overrides_aim_slider() {
        use bevy::input::mouse::AccumulatedMouseMotion;
        use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
        use crate::free_cam::vertical_fov;

        let turned = |pixel_vel: bool, aim_slider: f32, zoom: crate::aim_zoom::AimZoom| {
            let mut app = App::new();
            let mut b = Bindings::game_defaults();
            b.aim = [aim_slider, 1.0];
            b.aim_pixel_velocity = [pixel_vel, false];
            app.insert_resource(State::new(PlayState::Playing))
                .insert_resource(Time::<()>::default())
                .insert_resource(b)
                .insert_resource(zoom)
                .init_resource::<crate::control::ControlLocks>()
                .init_resource::<PlayerControl>()
                .init_resource::<crate::furniture::PlayerSeat>()
                .insert_resource(AccumulatedMouseMotion { delta: Vec2::new(80.0, 20.0) })
                .insert_resource(Player { heading: 1.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_systems(Update, mouse_look);
            app.world_mut().spawn((PrimaryWindow, CursorOptions { grab_mode: CursorGrabMode::Confined, ..default() }));
            app.update();
            let p = app.world().resource::<Player>();
            (p.heading - 1.0, p.pitch)
        };

        let base = vertical_fov(75.0);
        let hip = turned(true, 2.5, crate::aim_zoom::AimZoom::default());
        let hip_vel_x = hip.0 / (base * 0.5).tan();
        let hip_vel_y = hip.1 / (base * 0.5).tan();

        // Across iron sights (55°), scope (20°), and wheel-zoomed scopes (10°, 40°),
        // dead-center pixel velocity stays equal to hipfire and ignores Aim Sensitivity (2.5x).
        for sight_deg in [55.0_f32, 20.0, 10.0, 40.0] {
            let sight = vertical_fov(sight_deg);
            let turn = turned(true, 2.5, crate::aim_zoom::AimZoom::down_the_sights(base, sight));
            let ratio = (sight * 0.5).tan() / (base * 0.5).tan();
            assert!((turn.0 - hip.0 * ratio).abs() < 1e-6, "sight {sight_deg}: {:?} vs {:?}", turn.0, hip.0 * ratio);
            assert!((turn.1 - hip.1 * ratio).abs() < 1e-6, "sight {sight_deg}: {:?} vs {:?}", turn.1, hip.1 * ratio);
            assert!((turn.0 / (sight * 0.5).tan() - hip_vel_x).abs() < 1e-5);
            assert!((turn.1 / (sight * 0.5).tan() - hip_vel_y).abs() < 1e-5);
        }

        // Turning Pixel Velocity Match off reverts to manual Aim Sensitivity (2.5x).
        let sight = vertical_fov(20.0);
        let manual = turned(false, 2.5, crate::aim_zoom::AimZoom::down_the_sights(base, sight));
        assert!((manual.0 - hip.0 * 2.5).abs() < 1e-6);
        assert!((manual.1 - hip.1 * 2.5).abs() < 1e-6);
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn forward_follows_the_heading() {
        let fwd = MoveIntent { forward: 1.0, ..default() };
        assert!(close(velocity(&fwd, 0.0, SPEEDS), [0.0, 308.0])); // north
        assert!(close(velocity(&fwd, FRAC_PI_2, SPEEDS), [308.0, 0.0])); // east
        assert!(close(velocity(&fwd, PI, SPEEDS), [0.0, -308.0])); // south
        let back = MoveIntent { forward: -1.0, walk: true, ..default() };
        assert!(close(velocity(&back, 0.0, SPEEDS), [0.0, -77.0 * BACK_SPEED_FRACTION]));
    }

    #[test]
    fn strafing_is_to_the_right_of_the_view() {
        let right = MoveIntent { right: 1.0, ..default() };
        // Facing north, right is east; facing east, right is south.
        assert!(close(velocity(&right, 0.0, SPEEDS), [308.0, 0.0]));
        assert!(close(velocity(&right, FRAC_PI_2, SPEEDS), [0.0, -308.0]));
        let left = MoveIntent { right: -1.0, ..default() };
        assert!(close(velocity(&left, 0.0, SPEEDS), [-308.0, 0.0]));
    }

    #[test]
    fn diagonals_are_not_faster_and_nothing_is_still() {
        let d = MoveIntent { forward: 1.0, right: 1.0, ..default() };
        let v = velocity(&d, 0.3, SPEEDS);
        assert!((v[0].hypot(v[1]) - 308.0).abs() < 1e-3);
        assert_eq!(velocity(&MoveIntent::default(), 1.0, SPEEDS), [0.0, 0.0]);
    }

    #[test]
    fn speeds_from_settings() {
        assert_eq!(MoveSpeeds::from_settings(Some(77.0), Some(4.0)), SPEEDS);
        assert_eq!(MoveSpeeds::from_settings(None, None), SPEEDS);
        assert_eq!(MoveSpeeds::from_settings(Some(100.0), Some(-1.0)), MoveSpeeds { walk: 100.0, run: 400.0 });
    }

    #[test]
    fn the_simulation_pitch_is_positive_looking_down() {
        let (_, down) = look(0.0, 0.0, Vec2::new(0.0, 1.0e6));
        assert_eq!(sim_pitch(down).to_degrees().round(), 89.0, "GetAngle X 89 at the feet");
        let (_, up) = look(0.0, 0.0, Vec2::new(0.0, -1.0e6));
        assert_eq!(sim_pitch(up).to_degrees().round(), -89.0, "GetAngle X -89 looking up");
    }

    #[test]
    fn looking_turns_right_and_clamps_pitch() {
        let (h, p) = look(0.0, 0.0, Vec2::new(100.0, 0.0));
        assert!(h > 0.0 && p == 0.0, "mouse right turns clockwise (towards east)");
        let (h, _) = look(0.0, 0.0, Vec2::new(-1.0, 0.0));
        assert!(h > 6.0 && h < std::f32::consts::TAU, "headings wrap into [0, 2π)");
        let (_, p) = look(0.0, 0.0, Vec2::new(0.0, 1.0e6));
        assert_eq!(p, -MAX_PITCH, "mouse down looks down, at most straight down");
    }

    #[test]
    fn swimming_follows_the_view_at_full_speed_backwards() {
        let fwd = MoveIntent { forward: 1.0, ..default() };
        let down30 = -30f32.to_radians();
        let v = swim_velocity(&fwd, FRAC_PI_2, down30, SWIM_SPEEDS);
        assert!((v[0] - 339.0 * 30f32.to_radians().cos()).abs() < 1e-2 && v[1].abs() < 1e-3, "{v:?}");
        assert!((v[2] + 169.5).abs() < 1e-2, "{v:?}");
        let back = MoveIntent { forward: -1.0, ..default() };
        let v = swim_velocity(&back, 0.0, 0.0, SWIM_SPEEDS);
        assert!((v[1] + 339.0).abs() < 1e-3, "{v:?}");
        let right = MoveIntent { right: 1.0, walk: true, ..default() };
        let v = swim_velocity(&right, 0.0, down30, SWIM_SPEEDS);
        assert!((v[0] - 86.0).abs() < 1e-3 && v[2] == 0.0, "{v:?}");
        assert_eq!(swim_velocity(&MoveIntent::default(), 1.0, 0.5, SWIM_SPEEDS), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn first_touch_consumption_gates_both_movement_and_control_sneak_without_erasing_native_base() {
        for native_base in [false, true] {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, bevy::state::app::StatesPlugin,
                crate::pad::InputSwitchPlugin))
                .init_resource::<Bindings>().init_resource::<PlayerControl>().init_resource::<MoveIntent>()
                .init_resource::<crate::furniture::PlayerSeat>().init_resource::<crate::control::HeldSneakInput>()
                .init_resource::<crate::pad::TouchDeviceSwitch>()
                .insert_state(PlayState::Playing)
                .add_systems(Update, (read_input, crate::control::read_controls).chain());
            app.world_mut().spawn(Gamepad::default());
            app.world_mut().resource_mut::<Bindings>().device = crate::bindings::InputDevice::Controller;
            app.world_mut().resource_mut::<PlayerControl>().sneak = native_base;
            // Simulates source cleanup arriving after selection, so both readers
            // must honor the actual switch-frame gate rather than a stale hold.
            app.world_mut().resource_mut::<crate::control::HeldSneakInput>().active = true;
            app.world_mut().write_message(bevy::input::touch::TouchInput {
                phase: bevy::input::touch::TouchPhase::Started, position: Vec2::splat(10.0),
                window: Entity::PLACEHOLDER, force: None, id: 1,
            });
            app.update();
            assert_eq!(app.world().resource::<Bindings>().device, crate::bindings::InputDevice::KeyboardMouse);
            assert!(!app.world().resource::<crate::pad::TouchDeviceSwitch>().allows_actions());
            assert_eq!(app.world().resource::<PlayerControl>().sneak, native_base);
            assert_eq!(app.world().resource::<MoveIntent>().sneak, native_base);
            app.update();
            assert!(app.world().resource::<PlayerControl>().sneak && app.world().resource::<MoveIntent>().sneak);
            app.world_mut().resource_mut::<crate::control::HeldSneakInput>().active = false;
            app.update();
            assert_eq!(app.world().resource::<PlayerControl>().sneak, native_base);
            assert_eq!(app.world().resource::<MoveIntent>().sneak, native_base);
        }
    }
    #[test]
    fn momentary_touch_sneak_releases_in_the_same_movement_input_phase() {
        let mut app=App::new();
        app.add_plugins((MinimalPlugins,bevy::input::InputPlugin,bevy::state::app::StatesPlugin))
            .init_resource::<Bindings>().init_resource::<PlayerControl>().init_resource::<MoveIntent>()
            .init_resource::<crate::furniture::PlayerSeat>().init_resource::<crate::control::HeldSneakInput>()
            .insert_state(PlayState::Playing)
            .add_systems(Update,(read_input,crate::control::read_controls).chain());
        app.world_mut().resource_mut::<crate::control::HeldSneakInput>().active=true;app.update();
        assert!(app.world().resource::<PlayerControl>().sneak && app.world().resource::<MoveIntent>().sneak);
        app.world_mut().resource_mut::<crate::control::HeldSneakInput>().active=false;app.update();
        assert!(!app.world().resource::<PlayerControl>().sneak && !app.world().resource::<MoveIntent>().sneak);
    }
    #[test]
    fn toggles_and_the_run_key() {
        let mut c = Controls::default();
        let mut i = MoveIntent::default();
        let frame = |c: &mut Controls, i: &mut MoveIntent, held: &[KeyCode], pressed: &[KeyCode]| {
            read_keys(c, i, |k| held.contains(&k) || pressed.contains(&k), |k| pressed.contains(&k));
        };
        // Always Run on: W runs, Shift+W walks.
        frame(&mut c, &mut i, &[keys::FORWARD], &[]);
        assert!(i.forward == 1.0 && !i.walk && !i.sneak);
        frame(&mut c, &mut i, &[keys::FORWARD, KeyCode::ShiftLeft], &[]);
        assert!(i.walk);
        // Caps Lock turns it off: W walks, Shift+W runs.
        frame(&mut c, &mut i, &[keys::FORWARD], &[keys::ALWAYS_RUN]);
        assert!(!c.always_run && i.walk);
        frame(&mut c, &mut i, &[keys::FORWARD, KeyCode::ShiftLeft], &[]);
        assert!(!i.walk);
        // Ctrl toggles sneaking; it stays on with no key held.
        frame(&mut c, &mut i, &[], &[keys::SNEAK]);
        assert!(c.sneaking && i.sneak);
        frame(&mut c, &mut i, &[], &[]);
        assert!(i.sneak);
        frame(&mut c, &mut i, &[], &[keys::SNEAK]);
        assert!(!i.sneak);
        // Auto Move walks forward until Back (or Forward) is pressed.
        frame(&mut c, &mut i, &[], &[keys::AUTO_MOVE]);
        assert_eq!(i.forward, 1.0);
        frame(&mut c, &mut i, &[], &[]);
        assert_eq!(i.forward, 1.0);
        frame(&mut c, &mut i, &[keys::BACK], &[keys::BACK]);
        assert!(!c.auto_move && i.forward == -1.0);
        // Jump is latched until a step clears it.
        frame(&mut c, &mut i, &[], &[keys::JUMP]);
        frame(&mut c, &mut i, &[], &[]);
        assert!(i.jump);
    }

    #[test]
    fn sneaking_is_slower() {
        let run = MoveIntent { forward: 1.0, ..default() };
        let sneak = MoveIntent { sneak: true, ..run };
        let v = velocity(&sneak, 0.0, MoveSpeeds::OBSERVED);
        assert!((v[1] - 197.7).abs() < 1e-3, "{v:?}");
        assert!((velocity(&run, 0.0, MoveSpeeds::OBSERVED)[1] - 344.0).abs() < 1e-3);
    }

    #[test]
    fn interpolation() {
        assert_eq!(lerp3([0.0; 3], [2.0, 4.0, 6.0], 0.5), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn toddler_effective_speeds_and_scaled_eye() {
        let base = MoveSpeeds::OBSERVED;
        // Inactive: exact passthrough (zero regression).
        assert_eq!(effective_speeds(base, PlayerToddler::default()), base);
        assert_eq!(effective_speeds(base, PlayerToddler { active: false, clip_walk_speed: Some(42.0) }), base);

        // Active without a loaded toddler clip: walk speed caps both walk and run.
        let fallback = effective_speeds(base, PlayerToddler { active: true, clip_walk_speed: None });
        assert_eq!(fallback, MoveSpeeds { walk: base.walk, run: base.walk });
        let run = MoveIntent { forward: 1.0, ..default() };
        assert!((velocity(&run, 0.0, fallback)[1] - base.walk).abs() < 1e-3);

        // Active with a loaded toddler clip root speed: uses the clip's speed.
        let clip_driven = effective_speeds(base, PlayerToddler { active: true, clip_walk_speed: Some(62.5) });
        assert_eq!(clip_driven, MoveSpeeds { walk: 62.5, run: 62.5 });
        // At CG01 script scale 0.4, speed is 62.5 * 0.4 = 25 units/s (well below adult 138 units/s).
        assert!((velocity(&run, 0.0, clip_driven)[1] * 0.4 - 25.0).abs() < 1e-3);

        // Non-positive or non-finite clip speeds fall back safely to base.walk.
        assert_eq!(effective_speeds(base, PlayerToddler { active: true, clip_walk_speed: Some(0.0) }).walk, base.walk);
        assert_eq!(effective_speeds(base, PlayerToddler { active: true, clip_walk_speed: Some(f32::NAN) }).walk, base.walk);

        // Fallback eye height scales cleanly with SetScale.
        let p = Player { heading: 0.0, pitch: 0.0, eye_height: EYE_HEIGHT * 0.4, feet: [0.0, 0.0, 10.0], body_eye: None, body_view: None, placed: None };
        assert!((p.eye()[2] - (10.0 + EYE_HEIGHT * 0.4)).abs() < 1e-3);
    }

    #[test]
    fn sneak_bounding_box_setting_defaults_off_syncs_and_round_trips_ini() {
        use bevy::app::PostStartup;
        use bevy::ecs::system::RunSystemOnce;
        use bevy::MinimalPlugins;

        let dir = std::env::temp_dir().join(format!("nvf-sneak-bbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("NVForever.ini");

        let make_app = |ini_path: &std::path::Path| {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
                .init_state::<PlayState>()
                .insert_resource(crate::settings::SettingsFile(Some(ini_path.to_path_buf())))
                .init_resource::<crate::settings::GivenSwitches>()
                .add_plugins(PlayerPlugin)
                .add_systems(PostStartup, crate::settings::apply_stored);
            app.world_mut().run_schedule(PostStartup);
            app
        };

        // 1. Fresh start with no INI: defaults to off, within note budget.
        let mut app = make_app(&path);
        assert!(!app.world().resource::<SneakBoundingBox>().0, "must default to off");
        let idx = app.world().resource::<crate::settings::Settings>().index("sneak-bounding-box").expect("setting registered");
        let row = &app.world().resource::<crate::settings::Settings>().list()[idx];
        assert_eq!(crate::settings::note_over_budget(row.note), None, "note must fit within 200-char budget");

        // Live sync propagates to PhysState::sneak_bounding_box_fix and persists to NVForever.ini.
        app.insert_resource(PhysState::default());
        assert_eq!(crate::settings::flip(app.world_mut(), idx), Some(true));
        app.world_mut().run_system_once(sync_sneak_bounding_box).unwrap();
        assert!(app.world().resource::<SneakBoundingBox>().0);
        assert!(app.world().resource::<PhysState>().sneak_bounding_box_fix);
        let ini = std::fs::read_to_string(&path).unwrap();
        assert!(ini.contains("sneak-bounding-box=1"), "persisted to NVForever.ini: {ini}");

        // 2. Next start loads ON from NVForever.ini.
        let mut reloaded = make_app(&path);
        assert!(reloaded.world().resource::<SneakBoundingBox>().0, "restored from NVForever.ini");

        // 3. Flipping back off writes 0 and restores off on next start.
        let idx2 = reloaded.world().resource::<crate::settings::Settings>().index("sneak-bounding-box").unwrap();
        assert_eq!(crate::settings::flip(reloaded.world_mut(), idx2), Some(false));
        let ini_off = std::fs::read_to_string(&path).unwrap();
        assert!(ini_off.contains("sneak-bounding-box=0"), "off persisted: {ini_off}");
        let reloaded_off = make_app(&path);
        assert!(!reloaded_off.world().resource::<SneakBoundingBox>().0, "off restored from NVForever.ini");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sneak_bounding_box_off_keeps_vanilla_height_and_on_holds_sneak_under_lintel() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_phys::{CharacterParams, RefPose};

        let box_obj = |half_extents: [f32; 3]| CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: 1,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let pose = |id: u32, position: [f32; 3]| RefPose {
            form_id: id,
            position,
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        };

        let mut phys = PhysState::default();
        // Floor top at z = 0; low lintel spanning x = 80..180 with bottom at z = 100.
        phys.world.add_ref(&pose(1, [0.0, 0.0, -10.0]), &[box_obj([500.0, 500.0, 10.0])]);
        phys.world.add_ref(&pose(2, [130.0, 0.0, 125.0]), &[box_obj([50.0, 200.0, 25.0])]);
        phys.world.step();

        let ch = phys.world.add_character(FormId::PLAYER_REF.0, CharacterParams::default(), [0.0, 0.0, 1.0]);
        phys.player = Some(ch);
        let companion_id = 0x5001;
        let companion_ch = phys.world.add_character(companion_id, CharacterParams::default(), [20.0, 40.0, 1.0]);
        let companion_standing = companion_ch.params.height;
        phys.npcs.insert(
            companion_id,
            crate::phys::NpcBody {
                prev_feet: companion_ch.feet,
                ch: companion_ch,
                velocity: [0.0; 2],
                script_vel: Default::default(),
                jump: false,
                sink: 0.0,
                lift: Default::default(),
                standing_height: companion_standing,
                sneak_crouch: true,
                step_accum: 0.0,
                last_step_dt: 0.0,
            },
        );

        let mut intent = MoveIntent { sneak: true, ..default() };
        let mut control = PlayerControl { sneak: true, ..default() };
        let crouched = fnv_phys::character::HEIGHT * fnv_phys::character::CROUCH_HEIGHT_SCALE;

        // 1. Default off (vanilla unchanged): sneaking does not shrink player or companion collider.
        assert!(!phys.sneak_bounding_box_fix, "must default to off");
        sync_sneak_heights(&mut phys, &mut intent, Some(&mut control), true);
        assert!((phys.player.as_ref().unwrap().params.height - fnv_phys::character::HEIGHT).abs() < 1e-3);
        assert!((phys.npcs[&companion_id].ch.params.height - companion_standing).abs() < 1e-3);

        // 2. Enabled: crouching in open space shrinks both player and crouching human companion.
        phys.sneak_bounding_box_fix = true;
        sync_sneak_heights(&mut phys, &mut intent, Some(&mut control), true);
        assert!((phys.player.as_ref().unwrap().params.height - crouched).abs() < 1e-3);
        assert!((phys.npcs[&companion_id].ch.params.height - companion_standing * fnv_phys::character::CROUCH_HEIGHT_SCALE).abs() < 1e-3);

        // 3. Move player under the low lintel and attempt to un-crouch: headroom refuses stand-up,
        // and both intent.sneak and control.sneak stay true so camera/speed/IsSneaking stay synced.
        if let Some(c) = phys.player.as_mut() {
            phys.world.place_character(c, [130.0, 0.0, 0.0]);
        }
        phys.world.step();
        intent.sneak = false;
        control.sneak = false;
        sync_sneak_heights(&mut phys, &mut intent, Some(&mut control), true);
        assert!((phys.player.as_ref().unwrap().params.height - crouched).abs() < 1e-3);
        assert!(intent.sneak, "blocked stand-up must keep MoveIntent::sneak active");
        assert!(control.sneak, "blocked stand-up must keep PlayerControl::sneak active");

        // 4. Move clear of the lintel and release sneak: stands up cleanly.
        if let Some(c) = phys.player.as_mut() {
            phys.world.place_character(c, [240.0, 0.0, 0.0]);
        }
        phys.world.step();
        intent.sneak = false;
        control.sneak = false;
        sync_sneak_heights(&mut phys, &mut intent, Some(&mut control), true);
        assert!((phys.player.as_ref().unwrap().params.height - fnv_phys::character::HEIGHT).abs() < 1e-3);
        assert!(!intent.sneak, "clear headroom allows standing up");
        assert!(!control.sneak, "clear headroom clears PlayerControl::sneak");
    }
    #[test]
    fn overlay_capture_frees_and_shows_cursor_while_playing() {
        use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
        let mut app = App::new();
        app.insert_resource(PlayWorld(crate::PlayData {
            lo: Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).unwrap())),
            schema: Box::leak(Box::default()),
            index: Box::leak(Box::default()),
            world: 1,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
            .init_resource::<crate::bindings::OverlayCapture>()
            .insert_resource(State::new(PlayState::Playing))
            .add_systems(Update, grab_cursor);
        let mut window = Window::default();
        window.focused = true;
        let win = app.world_mut().spawn((window, CursorOptions::default(), PrimaryWindow)).id();

        app.update();
        let cursor = app.world().get::<CursorOptions>(win).unwrap();
        assert_ne!(cursor.grab_mode, CursorGrabMode::None);
        assert!(!cursor.visible);

        app.world_mut().resource_mut::<crate::bindings::OverlayCapture>().0 = true;
        app.update();
        let cursor = app.world().get::<CursorOptions>(win).unwrap();
        assert_eq!(cursor.grab_mode, CursorGrabMode::None);
        assert!(cursor.visible);
    }

    #[test]
    fn npc_step_period_decouples_high_hz_by_distance_and_preserves_slowmo() {
        let dt_144 = 1.0 / 144.0;
        let dt_60 = 1.0 / 60.0;
        let dt_vats = 1.0 / 240.0;
        // At 144 Hz: near/airborne/jumping cap to 60 Hz; mid 30 Hz; far 20 Hz.
        assert!((npc_step_period(500.0 * 500.0, true, false, dt_144) - 1.0 / 60.0).abs() < 1e-6);
        assert!((npc_step_period(4000.0 * 4000.0, false, false, dt_144) - 1.0 / 60.0).abs() < 1e-6);
        assert!((npc_step_period(4000.0 * 4000.0, true, true, dt_144) - 1.0 / 60.0).abs() < 1e-6);
        assert!((npc_step_period(2000.0 * 2000.0, true, false, dt_144) - 1.0 / 30.0).abs() < 1e-6);
        assert!((npc_step_period(4000.0 * 4000.0, true, false, dt_144) - 1.0 / 20.0).abs() < 1e-6);
        // At 60 Hz: near stays 60 Hz.
        assert!((npc_step_period(100.0 * 100.0, true, false, dt_60) - dt_60).abs() < 1e-6);
        // Slow-mo VATS step passes through unchanged.
        assert_eq!(npc_step_period(4000.0 * 4000.0, true, false, dt_vats), dt_vats);
    }
    /// #5771: a seamless door's crossing is an arrival for the interior safety net, as a
    /// travel is: where the player last stood was the place left's, at its coordinates (the
    /// place entered can share them), and is forgotten, and the arrival is checked for
    /// footing. Kept, a fall in the place entered put the player back on a spot of the place
    /// left, or into whatever stands there in the place entered.
    #[test]
    fn a_seamless_crossing_makes_the_interior_net_forget_the_place_left() {
        use crate::seamless::{PlaceSwap, SwapMode};
        use std::sync::LazyLock;
        static FORMS: LazyLock<fnv_sim::FormStore> = LazyLock::new(Default::default);
        static REFS: LazyLock<fnv_sim::RefTable> = LazyLock::new(Default::default);
        let (forms, refs) = (&*FORMS, &*REFS);
        let stood = [10.0, 20.0, 30.0];
        let mut phys = PhysState::default();
        phys.space = Space::Interior(7);
        let mut app = App::new();
        app.insert_resource(State::new(PlayState::Playing))
            .insert_resource(SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) })
            .insert_resource(Net { last_grounded: Some(stood), ..default() })
            .insert_resource(phys)
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(NoClip(false))
            .add_message::<Travel>()
            .add_message::<PlaceSwap>()
            .add_systems(Update, interior_net);
        app.update();
        assert_eq!(app.world().resource::<Net>().last_grounded, Some(stood), "nothing crossed: kept");
        let to = crate::Location { world: 1, interior: Some(7) };
        let swap = PlaceSwap { from: crate::Location { interior: Some(6), ..to }, to, door: 0x100, partner: 0x101, cell: 7, feet: [0.0; 3], heading_deg: 0.0, mode: SwapMode::Cut };
        app.world_mut().resource_mut::<bevy::ecs::message::Messages<PlaceSwap>>().write(swap);
        app.update();
        let net = app.world().resource::<Net>();
        assert_eq!((net.last_grounded, net.check_arrival), (None, true));
    }

    /// #9791: a script's move within the interior to a spot with no floor. Where the player
    /// stood before it is forgotten, so the net does not bring them back there from the fall;
    /// they are caught under the target (this made-up cell has nowhere else to stand).
    #[test]
    fn a_scripts_move_within_the_interior_is_an_arrival_for_the_net() {
        use std::sync::LazyLock;
        static FORMS: LazyLock<fnv_sim::FormStore> = LazyLock::new(Default::default);
        static REFS: LazyLock<fnv_sim::RefTable> = LazyLock::new(Default::default);
        let (forms, refs) = (&*FORMS, &*REFS);
        // How the player ends up after a fall at a target 2,000 units past the only floor.
        let falls_to = |moved_within: bool| {
            let mut phys = PhysState::default();
            phys.space = Space::Interior(7);
            let cell = phys.cell_at([0.0; 3]);
            phys.cells.insert(cell, Default::default());
            assert!(phys.world.add_static_box(0x10, [0.0, 0.0, -10.0], [200.0, 200.0, 10.0]));
            let stood = phys.arrive_player([0.0, 0.0, 1.0]).feet;
            phys.player.as_mut().unwrap().grounded = true;
            let mut app = App::new();
            app.insert_resource(State::new(PlayState::Playing))
                .insert_resource(SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) })
                .insert_resource(Net::default())
                .insert_resource(phys)
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: stood, body_eye: None, body_view: None, placed: None })
                .insert_resource(NoClip(false))
                .add_message::<Travel>()
                .add_message::<crate::seamless::PlaceSwap>()
                .add_systems(Update, interior_net);
            app.update();
            assert_eq!(app.world().resource::<Net>().last_grounded, Some(stood));
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            phys.arrive_player([2000.0, 0.0, 1.0]);
            phys.moved_within = moved_within;
            app.update();
            assert!(!app.world().resource::<PhysState>().moved_within, "taken once");
            app.world_mut().resource_mut::<PhysState>().arrive_player([2000.0, 0.0, -400.0]);
            app.update();
            app.world().resource::<Player>().feet
        };
        assert!(falls_to(true)[0] > 1900.0, "caught at the target");
        assert!(falls_to(false)[0].abs() < 1.0, "a plain fall still goes back to where they stood");
    }
}
