//! The free camera in a conversation (#6623): with the player's option on (off by default,
//! `nvforever --dialogue-free-camera`, the settings row `dialogue-free-camera`) the close-up
//! of `crate::dialogue_zoom` is where the camera starts, and the player may circle the
//! speaker and pull back from them for the rest of the conversation. The original holds
//! the view on the speaker's face with mouse look and the camera's zoom off until the
//! conversation ends [observed: the issue's description of the original, #6623]; this is
//! NVForever's option over it, every number here a design choice.
//!
//! - **Only over the close-up.** The camera can be moved while the close-up holds the
//!   view (`crate::dialogue_look::view_locked`): without the close-up the player already
//!   looks around with the mouse, and the two would fight over it.
//! - **What moves it, and what it leaves to the dialogue screen.** The screen takes the
//!   left button, the wheel, W / S and the arrows, the digits, Enter, Space, Tab and E
//!   (`crate::dialogue::input`); a controller's D-pad, A and B. The camera takes what that
//!   leaves: the mouse moved with the right button held circles it, the wheel with the
//!   right button held pulls back or comes in (the screen does not see that wheel, nor a
//!   pointer that hovers a choice while the button is held: [`DialogueOrbit::grabs`]);
//!   Page Up / Page Down (on a controller the bumpers, `crate::pad`'s menu keys) come in
//!   and pull back; the right stick circles it; the middle button or the right stick's
//!   click (R3) puts it back on the close-up.
//! - **Limits.** It goes all the way round ([`DialogueOrbit::turn`]), from
//!   [`MIN_PITCH`] under the face to [`MAX_PITCH`] over it, and from the close-up's
//!   own distance (no nearer) to [`OUT_DISTANCE`] further back ([`DialogueOrbit::zoom`]).
//!   A wall or a floor between the face and the spot brings it in front of it, as the
//!   third-person camera ([`WALL_MARGIN`]).
//! - **The view widens as it pulls back**: the close-up's narrowed field of view goes back
//!   towards the player's own with the share pulled back ([`DialogueOrbit::widen`],
//!   `DialogueZoom::set_widen`), so all the way back the scene is seen at the player's
//!   field of view. Circling alone keeps the close-up's framing.
//! - **The body.** Once the camera is [`BODY_CLEAR`] from the eye the player's own body is
//!   drawn, as in third person (`PlayerControl::talk_orbit`); scripts and saves still see
//!   the player's own view.
//! - **The return.** When the conversation ends (or the close-up stops holding, or the
//!   option goes off, or the middle button / R3) the camera eases back onto the close-up
//!   over [`RETURN_SECONDS`] ([`DialogueOrbit::step`]), the field of view with it; the
//!   close-up then eases out as before.
//! - **Clocks.** Real time: with `--menu-pause original` the world's clock stands still in a
//!   conversation and the camera still moves. The Esc pause menu holds it where it is.
//!
//! Log, starting `dialogue orbit:`: the camera leaves the close-up (from how far), and is
//! back on it.

use crate::control::{PlayerControl, WALL_MARGIN};
use crate::dialogue_look::{smooth, wrap, SpeakerFace};
use crate::dialogue_zoom::DialogueZoom;
use crate::pause::Paused;
use crate::phys::PhysState;
use crate::player::Player;
use crate::script::ScriptState;
use crate::{space, PlayerCamera, PlaySet};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use fnv_phys::Filter;

/// The camera goes no lower than this under the face, radians (about 30°) [design: under
/// that it looks up the speaker's nose and into the floor].
pub const MIN_PITCH: f32 = -0.52;
/// Nor higher than this over it, radians (about 70°) [design].
pub const MAX_PITCH: f32 = 1.22;
/// All the way back the camera stands this much further from the face than the close-up's
/// distance, game units [design: about three times a human's height, room for the two
/// talkers and what stands around them].
pub const OUT_DISTANCE: f32 = 300.0;
/// One notch of the wheel pulls back or comes in by this share of the way [design].
pub const WHEEL_STEP: f32 = 0.1;
/// Page Up / Page Down (the bumpers) held: this share of the way each second [design].
pub const KEY_RATE: f32 = 0.8;
/// The right stick pushed all the way turns the camera this fast, radians a second [design].
pub const STICK_RATE: f32 = 2.0;
/// The shown distance follows the one asked for over about this long, seconds, so a
/// wheel's notch is no jump [design].
pub const OUT_FOLLOW_SECONDS: f32 = 0.12;
/// The face the camera circles follows the drawn head over about this long, seconds, so
/// the head's idle sway does not shake the camera [design].
pub const FACE_FOLLOW_SECONDS: f32 = 0.3;
/// Seconds of the ease back onto the close-up [design].
pub const RETURN_SECONDS: f32 = 0.5;
/// From this far off the eye, game units, the player's body is drawn [design: clear of
/// the head, so the camera is never inside it].
pub const BODY_CLEAR: f32 = 30.0;

/// Whether the camera may be moved in a conversation (the settings row
/// `dialogue-free-camera`, `nvforever --dialogue-free-camera`): off by default.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OrbitSettings {
    pub enabled: bool,
}

/// The conversation's free camera: where it stands about the speaker's face and how far
/// it has come off the close-up (the module notes).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct DialogueOrbit {
    /// The player has moved the camera off the close-up in this conversation.
    engaged: bool,
    /// 1 while engaged; eases to 0 on the way back ([`RETURN_SECONDS`]).
    weight: f32,
    /// The compass heading from the face to the camera, radians in [0, 2π).
    yaw: f32,
    /// How high the camera stands over the face, radians ([`MIN_PITCH`] to [`MAX_PITCH`]).
    pitch: f32,
    /// How far back it is asked to be: 0 the close-up's distance, 1 [`OUT_DISTANCE`] more.
    out: f32,
    /// `out` as shown, following it ([`OUT_FOLLOW_SECONDS`]).
    shown_out: f32,
    /// The close-up's distance from the face when the camera left it, game units.
    close: f32,
    /// The face circled, game space.
    face: [f32; 3],
    /// Where the camera was last put, game space: a move on the way back takes it from
    /// there, not from the close-up.
    last: [f32; 3],
    /// Unblended widen override preserved across a mid-return re-engage, easing toward
    /// `smooth(shown_out)` while `widen()` stays multiplied by [`Self::blend`] so an
    /// immediate re-release still decays continuously to 0.
    widen_base: Option<f32>,
    /// The camera may be moved this frame (the option is on and the close-up holds): the
    /// dialogue screen leaves the wheel and the pointer's hover to it while the right
    /// button is held ([`Self::grabs`]).
    armed: bool,
}

impl DialogueOrbit {
    /// Leave the close-up: the camera, at `camera` (game space), starts circling `face`
    /// from where it is, so nothing moves until the player moves it. When re-engaged
    /// mid-return ([`Self::active`]), keeps the original close-up distance (never ratcheting
    /// it outward), resumes zoom from `camera`'s current distance, and preserves the current
    /// [`Self::widen`] to ease smoothly into the resumed zoom.
    pub fn engage(&mut self, face: [f32; 3], camera: [f32; 3]) {
        let d = [camera[0] - face[0], camera[1] - face[1], camera[2] - face[2]];
        let flat = d[0].hypot(d[1]);
        let dist = flat.hypot(d[2]).max(1.0);
        let (close, out, widen_base) = if self.active() && self.close > 0.0 {
            let prev_widen = self.widen();
            let close = self.close.min(dist);
            let out = ((dist - close) / OUT_DISTANCE).clamp(0.0, 1.0);
            (close, out, Some(prev_widen))
        } else {
            (dist, 0.0, None)
        };
        self.close = close;
        self.yaw = d[0].atan2(d[1]).rem_euclid(std::f32::consts::TAU);
        self.pitch = d[2].atan2(flat).clamp(MIN_PITCH, MAX_PITCH);
        (self.out, self.shown_out, self.face, self.widen_base) = (out, out, face, widen_base);
        (self.engaged, self.weight) = (true, 1.0);
    }

    /// Circle by `yaw` (all the way round) and `pitch` (within [`MIN_PITCH`] and
    /// [`MAX_PITCH`]), radians.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + pitch).clamp(MIN_PITCH, MAX_PITCH);
    }

    /// Pull back (`by` > 0) or come in, as a share of the way: never nearer than the
    /// close-up, never further than [`OUT_DISTANCE`] behind it.
    pub fn zoom(&mut self, by: f32) {
        self.out = (self.out + by).clamp(0.0, 1.0);
    }

    /// Start back onto the close-up.
    pub fn release(&mut self) {
        self.engaged = false;
    }

    /// Advance `dt` seconds: the shown distance follows the asked one, the face follows
    /// `face`, and off the close-up's hold (`holds` false) the camera starts back and eases
    /// onto the close-up over [`RETURN_SECONDS`]. Returns true on the frame it is back.
    pub fn step(&mut self, dt: f32, holds: bool, face: Option<[f32; 3]>) -> bool {
        let dt = dt.max(0.0);
        if !holds {
            self.release();
        }
        if let (Some(f), true) = (face, self.engaged) {
            let k = 1.0 - (-dt / FACE_FOLLOW_SECONDS).exp();
            for (a, b) in self.face.iter_mut().zip(f) {
                *a += (b - *a) * k;
            }
        }
        let k = 1.0 - (-dt / OUT_FOLLOW_SECONDS).exp();
        self.shown_out += (self.out - self.shown_out) * k;
        let done = if self.engaged || self.weight <= 0.0 {
            false
        } else {
            self.weight = (self.weight - dt / RETURN_SECONDS).max(0.0);
            self.weight == 0.0
        };
        if let Some(w) = self.widen_base {
            if done || self.weight <= 0.0 {
                self.widen_base = None;
            } else {
                let target = smooth(self.shown_out);
                let eased = w + (target - w) * k;
                let next = if self.engaged { eased } else { eased.min(w) };
                self.widen_base = if (target - next).abs() < 1e-4 { None } else { Some(next) };
            }
        }
        done
    }

    /// Whether the camera is off the close-up, or on its way back.
    pub fn active(&self) -> bool {
        self.weight > 0.0
    }

    /// Whether the player has the camera (off the close-up and not on the way back).
    pub fn engaged(&self) -> bool {
        self.engaged
    }

    /// How far off the close-up the picture is, eased: 0 the close-up, 1 the free camera.
    pub fn blend(&self) -> f32 {
        smooth(self.weight)
    }

    /// The share of the close-up's narrowing given back: with the distance pulled back,
    /// and back to none on the way back onto the close-up.
    pub fn widen(&self) -> f32 {
        self.widen_base.unwrap_or_else(|| smooth(self.shown_out)) * self.blend()
    }

    /// The distance from the face, game units.
    pub fn distance(&self) -> f32 {
        self.close + self.shown_out * OUT_DISTANCE
    }

    /// Whether the dialogue screen leaves the wheel and the pointer's hover to the camera:
    /// the right button is held (`right_held`) while the camera may be moved.
    pub fn grabs(&self, right_held: bool) -> bool {
        self.armed && right_held
    }

    /// The face circled and where the camera would stand at `reach` from it (game space).
    fn spot_at(&self, reach: f32) -> [f32; 3] {
        let d = space::look_dir(self.yaw, self.pitch);
        [self.face[0] + d[0] * reach, self.face[1] + d[1] * reach, self.face[2] + d[2] * reach]
    }

    /// Where the camera stands with nothing in the way (game space).
    pub fn spot(&self) -> [f32; 3] {
        self.spot_at(self.distance())
    }

    /// The view from `at` onto the face, Bevy space.
    fn view_from(&self, at: [f32; 3]) -> Quat {
        let look = [self.face[0] - at[0], self.face[1] - at[1], self.face[2] - at[2]];
        let flat = look[0].hypot(look[1]);
        if flat < 1e-3 && look[2].abs() < 1e-3 {
            return space::look_rotation(wrap(self.yaw + std::f32::consts::PI), -self.pitch);
        }
        space::look_rotation(look[0].atan2(look[1]), look[2].atan2(flat))
    }

    /// The camera between `close_up` (where the close-up puts it this frame) and the free
    /// camera standing at `reach` from the face, by [`Self::blend`].
    pub fn place(&self, close_up: Transform, reach: f32) -> Transform {
        let b = self.blend();
        if b <= 0.0 {
            return close_up;
        }
        let at = self.spot_at(reach);
        let mut t = close_up;
        t.translation = close_up.translation.lerp(space::to_bevy(at), b);
        t.rotation = close_up.rotation.slerp(self.view_from(at), b);
        t
    }
}

/// How far from the face the camera can stand towards `want`, in front of what is in the
/// way (as `crate::control::place_camera` keeps the third-person camera in front of walls).
fn reach(phys: &mut PhysState, face: [f32; 3], want: [f32; 3]) -> f32 {
    let d = [want[0] - face[0], want[1] - face[1], want[2] - face[2]];
    let len = d[0].hypot(d[1]).hypot(d[2]);
    if len < 1e-3 {
        return len;
    }
    let filter = Filter { exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()), ..Default::default() };
    match phys.ray(face, d, len + WALL_MARGIN, filter) {
        Some(h) => (h.distance - WALL_MARGIN).max(0.0).min(len),
        None => len,
    }
}

type OrbitInput<'w, 's> = (
    Res<'w, ButtonInput<MouseButton>>,
    Res<'w, AccumulatedMouseMotion>,
    Res<'w, AccumulatedMouseScroll>,
    Res<'w, ButtonInput<KeyCode>>,
    crate::pad::ActionPads<'w, 's>,
    Option<Res<'w, crate::bindings::Bindings>>,
);

/// Move the conversation's camera and put it on the view, after the camera is placed (the
/// module notes).
#[allow(clippy::too_many_arguments)]
pub(crate) fn orbit(
    real: Res<Time<Real>>,
    settings: Res<OrbitSettings>,
    paused: Res<Paused>,
    script: Option<Res<ScriptState>>,
    face: Res<SpeakerFace>,
    (mouse, motion, scroll, keys, pads, bindings): OrbitInput<'_, '_>,
    mut zoom: ResMut<DialogueZoom>,
    mut phys: ResMut<PhysState>,
    player: Option<Res<Player>>,
    mut control: ResMut<PlayerControl>,
    mut cams: Query<&mut Transform, With<PlayerCamera>>,
    mut orbit: ResMut<DialogueOrbit>,
) {
    let conv = script.as_ref().and_then(|s| s.rt.as_ref()).and_then(|rt| rt.game.dialogue.as_ref());
    // The face: the drawn head of the conversation's actor, else the close-up's.
    let drawn = conv.and_then(|c| face.0.filter(|(id, _)| *id == c.actor.0)).map(|(_, p)| p);
    let face_now = drawn.or(zoom.face()).filter(|_| conv.is_some());
    let holds = settings.enabled && conv.is_some() && zoom.wanted() && face_now.is_some();
    orbit.armed = holds;
    if !paused.0 {
        let dt = real.delta_secs().min(0.25);
        let (right, middle) = (mouse.pressed(MouseButton::Right), mouse.just_pressed(MouseButton::Middle));
        let back = middle || pads.iter().any(|g| g.just_pressed(GamepadButton::RightThumb));
        let (turn, pull) = if holds && !back {
            let b = bindings.as_deref();
            let (s, invert) = b.map_or((0.002, false), |b| (b.mouse_sensitivity, b.invert_y));
            let flip = if invert { -1.0 } else { 1.0 };
            let mouse_turn = if right { motion.delta * s } else { Vec2::ZERO };
            let stick = crate::pad::stick(&pads, false) * STICK_RATE * dt;
            let turn = Vec2::new(mouse_turn.x + stick.x, flip * (mouse_turn.y - stick.y));
            let wheel = if right && scroll.delta.y != 0.0 { -scroll.delta.y.signum() * WHEEL_STEP } else { 0.0 };
            let keyed = (f32::from(u8::from(keys.pressed(KeyCode::PageDown))) - f32::from(u8::from(keys.pressed(KeyCode::PageUp)))) * KEY_RATE * dt;
            (turn, wheel + keyed)
        } else {
            (Vec2::ZERO, 0.0)
        };
        if back && orbit.engaged {
            orbit.release();
            info!("dialogue orbit: back onto the close-up (asked)");
        }
        let moved = turn != Vec2::ZERO || pull != 0.0;
        if moved && !orbit.engaged {
            if let (Some(f), Ok(t)) = (face_now, cams.single()) {
                let from = if orbit.active() { orbit.last } else { space::to_game(t.translation) };
                orbit.engage(f, from);
                info!("dialogue orbit: the camera leaves the close-up, {:.0} units from the face", orbit.close);
            }
        }
        if orbit.engaged {
            orbit.turn(turn.x, turn.y);
            orbit.zoom(pull);
        }
        if orbit.step(dt, holds, face_now) {
            info!("dialogue orbit: the camera is back on the close-up");
        }
    }
    zoom.set_widen(orbit.widen());
    let body = orbit.active()
        && match (cams.single_mut(), player.as_deref()) {
            (Ok(mut t), Some(p)) => {
                let spot = orbit.spot();
                let r = reach(&mut phys, orbit.face, spot);
                let placed = orbit.place(*t, r);
                *t = placed;
                orbit.last = space::to_game(placed.translation);
                let eye = space::to_bevy(p.eye());
                placed.translation.distance(eye) > BODY_CLEAR
            }
            _ => false,
        };
    if control.talk_orbit != body {
        control.talk_orbit = body;
    }
}

/// The free camera in a conversation, its settings row and its system.
pub struct DialogueOrbitPlugin;

impl Plugin for DialogueOrbitPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OrbitSettings>().init_resource::<DialogueOrbit>().add_systems(
            Update,
            orbit
                .in_set(PlaySet::Physics)
                .after(crate::control::place_camera)
                .after(crate::free_cam::fly)
                .after(crate::script_camera::script_camera),
        );
        if app.world().resource::<OrbitSettings>().enabled {
            info!("dialogue orbit: the camera may be moved in conversations (--dialogue-free-camera)");
        }
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "dialogue-free-camera",
                group: crate::pause::GROUP_MENUS,
                label: "Free camera in conversations",
                note: "On: in the close-up, hold the right mouse button and move the mouse (or use the right stick) to circle the speaker; the wheel, held so, zooms out. Off: the close-up stays put.",
                switches: "--dialogue-free-camera",
                get: |w| w.resource::<OrbitSettings>().enabled,
                set: |w, on| w.resource_mut::<OrbitSettings>().enabled = on,
                slider: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{PI, TAU};

    const FACE: [f32; 3] = [100.0, 200.0, 150.0];

    fn engaged() -> DialogueOrbit {
        let mut o = DialogueOrbit::default();
        // The close-up's eye 90 units south of the face, a little under it.
        o.engage(FACE, [100.0, 110.0, 140.0]);
        o
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-2)
    }

    fn dist_to(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt()
    }

    #[test]
    fn the_camera_starts_where_the_close_up_left_it() {
        let o = engaged();
        assert!(near(o.spot(), [100.0, 110.0, 140.0]), "{:?}", o.spot());
        assert_eq!(o.widen(), 0.0, "circling alone keeps the close-up's framing");
        // Placed with nothing in the way and fully off the close-up: the same spot, looking
        // at the face.
        let t = o.place(Transform::default(), o.distance());
        assert!(t.translation.distance(space::to_bevy([100.0, 110.0, 140.0])) < 1e-2);
        let ahead = t.rotation * Vec3::NEG_Z;
        let to_face = (space::to_bevy(FACE) - t.translation).normalize();
        assert!(ahead.dot(to_face) > 0.9999, "{ahead} {to_face}");
    }

    #[test]
    fn it_goes_all_the_way_round_but_not_under_nor_over_the_limits() {
        let mut o = engaged();
        for _ in 0..10 {
            o.turn(1.0, 0.0);
        }
        assert!((0.0..TAU).contains(&o.yaw), "{}", o.yaw);
        o.turn(0.0, 10.0);
        assert_eq!(o.pitch, MAX_PITCH);
        o.turn(0.0, -10.0);
        assert_eq!(o.pitch, MIN_PITCH);
        // Under the face no lower than the limit: the spot stays above this height.
        let lowest = FACE[2] - o.distance() * (-MIN_PITCH).sin();
        assert!(o.spot()[2] >= lowest - 1e-3);
    }

    #[test]
    fn it_zooms_out_no_further_than_the_limit_and_in_no_nearer_than_the_close_up() {
        let mut o = engaged();
        let close = o.distance();
        o.zoom(-1.0);
        o.step(10.0, true, None);
        assert_eq!(o.distance(), close, "no nearer than the close-up");
        for _ in 0..30 {
            o.zoom(WHEEL_STEP);
        }
        o.step(10.0, true, None);
        assert!((o.distance() - (close + OUT_DISTANCE)).abs() < 1e-3, "{}", o.distance());
        // All the way back the close-up's narrowing is all given back.
        assert!((o.widen() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_wall_in_the_way_brings_it_in_front() {
        let mut o = engaged();
        o.zoom(1.0);
        o.step(10.0, true, None);
        let t = o.place(Transform::default(), 50.0);
        assert!((space::to_game(t.translation).iter().zip(FACE).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt() - 50.0).abs() < 1e-2);
    }

    #[test]
    fn it_returns_onto_the_close_up_when_the_conversation_ends() {
        let mut o = engaged();
        o.turn(PI, 0.4);
        o.zoom(1.0);
        o.step(1.0, true, Some(FACE));
        assert!(o.engaged() && o.blend() == 1.0 && o.widen() > 0.9);
        // The conversation is over: back over RETURN_SECONDS, the view narrowing with it.
        let close_up = Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)).looking_at(Vec3::new(5.0, 2.0, 3.0), Vec3::Y);
        let mut back_at = None;
        let mut widen = o.widen();
        for frame in 1..=60 {
            let back = o.step(1.0 / 60.0, false, None);
            assert!(o.widen() <= widen + 1e-6, "the view only narrows on the way back");
            widen = o.widen();
            if back {
                back_at = Some(frame);
                break;
            }
        }
        let frames = back_at.expect("back within a second");
        assert!((frames as f32 / 60.0 - RETURN_SECONDS).abs() < 0.03, "{frames} frames");
        assert!(!o.active() && o.widen() == 0.0);
        // Back: the picture is the close-up's, exactly.
        let t = o.place(close_up, o.distance());
        assert_eq!(t.translation, close_up.translation);
        assert_eq!(t.rotation, close_up.rotation);
        // Nothing more is said, and nothing more moves.
        assert!(!o.step(1.0, false, None));
    }

    #[test]
    fn the_middle_button_puts_it_back_and_a_new_move_takes_it_again() {
        let mut o = engaged();
        o.release();
        o.step(RETURN_SECONDS, true, None);
        assert!(!o.active());
        o.engage(FACE, [0.0, 200.0, 150.0]);
        assert!(o.engaged() && near(o.spot(), [0.0, 200.0, 150.0]));
    }

    #[test]
    fn reengaging_mid_return_preserves_close_distance_and_resumes_smoothly() {
        let close_up = Transform::from_translation(space::to_bevy([100.0, 110.0, 140.0]));
        let mut o = engaged();
        let original_close = o.distance();

        o.zoom(1.0);
        o.step(10.0, true, Some(FACE));
        assert!((o.distance() - (original_close + OUT_DISTANCE)).abs() < 1e-3);

        o.release();
        o.step(RETURN_SECONDS * 0.5, true, Some(FACE));
        assert!(o.active() && !o.engaged());

        let widen_before = o.widen();
        let placed = o.place(close_up, o.distance());
        o.last = space::to_game(placed.translation);
        let blended_dist = dist_to(FACE, o.last);

        o.engage(FACE, o.last);
        assert!((o.distance() - blended_dist).abs() < 1e-2, "expected no distance jump: {} vs {blended_dist}", o.distance());
        assert!((o.close - original_close).abs() < 1e-3, "close ratcheted from {original_close} to {}", o.close);
        assert!((o.widen() - widen_before).abs() < 1e-5, "widen jumped from {widen_before} to {}", o.widen());

        o.zoom(-1.0);
        o.step(10.0, true, Some(FACE));
        assert!((o.distance() - original_close).abs() < 1e-3, "could not zoom back in to {original_close}: {}", o.distance());

        o.zoom(1.0);
        o.step(10.0, true, Some(FACE));
        assert!((o.distance() - (original_close + OUT_DISTANCE)).abs() < 1e-3, "zoom out exceeded cap: {}", o.distance());
    }

    #[test]
    fn repeated_release_and_mid_return_reengage_does_not_ratchet_outward() {
        let close_up = Transform::from_translation(space::to_bevy([100.0, 110.0, 140.0]));
        let mut o = engaged();
        let original_close = o.close;

        o.zoom(1.0);
        o.step(10.0, true, Some(FACE));

        for _ in 0..4 {
            o.release();
            o.step(RETURN_SECONDS * 0.4, true, Some(FACE));
            let placed = o.place(close_up, o.distance());
            o.last = space::to_game(placed.translation);

            o.engage(FACE, o.last);
            o.zoom(1.0);
            o.step(10.0, true, Some(FACE));

            assert!((o.close - original_close).abs() < 1e-3, "close ratcheted to {}", o.close);
            assert!((o.distance() - (original_close + OUT_DISTANCE)).abs() < 1e-3, "max distance ratcheted to {}", o.distance());
        }
    }

    #[test]
    fn full_return_then_fresh_engage_updates_close_distance() {
        let mut o = engaged();
        o.zoom(1.0);
        o.step(10.0, true, Some(FACE));

        o.release();
        o.step(RETURN_SECONDS, true, Some(FACE));
        assert!(!o.active());

        o.engage(FACE, [100.0, 20.0, 150.0]);
        assert!((o.close - 180.0).abs() < 1e-3);
        assert!((o.distance() - 180.0).abs() < 1e-3);
        assert_eq!(o.widen(), 0.0);
    }

    #[test]
    fn reengaging_mid_return_closer_than_original_close_does_not_jump_outward() {
        let close_up = Transform::from_translation(space::to_bevy([100.0, 110.0, 140.0]));
        let mut o = engaged();
        let original_close = o.close;

        o.release();
        o.step(RETURN_SECONDS * 0.5, true, Some(FACE));
        assert!(o.active() && !o.engaged());

        let placed = o.place(close_up, 20.0);
        o.last = space::to_game(placed.translation);
        let obstacle_dist = dist_to(FACE, o.last);
        assert!(obstacle_dist < original_close);

        o.engage(FACE, o.last);
        assert!((o.distance() - obstacle_dist).abs() < 1e-2, "jumped outward from {obstacle_dist} to {}", o.distance());
        assert_eq!(o.out, 0.0);
        assert_eq!(o.shown_out, 0.0);
        assert!((o.close - obstacle_dist).abs() < 1e-2);
    }

    #[test]
    fn reengaging_off_midpoint_and_partial_zoom_keeps_widen_continuous() {
        let close_up = Transform::from_translation(space::to_bevy([100.0, 110.0, 140.0]));
        for (zoom_level, return_share) in [(1.0_f32, 0.75_f32), (1.0, 0.25), (0.6, 0.75), (0.6, 0.25)] {
            let mut o = engaged();
            let original_close = o.close;
            o.zoom(zoom_level);
            o.step(10.0, true, Some(FACE));

            o.release();
            o.step(RETURN_SECONDS * return_share, true, Some(FACE));
            assert!(o.active() && !o.engaged());

            let widen_before = o.widen();
            let placed = o.place(close_up, o.distance());
            o.last = space::to_game(placed.translation);

            o.engage(FACE, o.last);
            assert!(
                (o.widen() - widen_before).abs() < 1e-5,
                "widen snapped on re-engage (zoom={zoom_level}, share={return_share}): {widen_before} -> {}",
                o.widen()
            );
            assert!((o.close - original_close).abs() < 1e-3);

            let target = smooth(o.shown_out) * o.blend();
            o.step(1.0 / 60.0, true, Some(FACE));
            let after_one_frame = o.widen();
            let delta = after_one_frame - widen_before;
            let gap = target - widen_before;
            assert!(
                delta.abs() > 1e-5 && delta.abs() < gap.abs() - 1e-5 && delta * gap > 0.0,
                "expected strict partial progress toward target: before={widen_before}, next={after_one_frame}, target={target}"
            );

            o.step(10.0, true, Some(FACE));
            let settled_target = smooth(o.shown_out) * o.blend();
            assert!((o.widen() - settled_target).abs() < 1e-4, "widen did not converge: {} vs {settled_target}", o.widen());
        }
    }

    #[test]
    fn reengaging_rotated_and_obstructed_mid_return_keeps_widen_continuous() {
        let close_up = Transform::from_translation(space::to_bevy([100.0, 110.0, 140.0]));
        let mut o = engaged();
        let original_close = o.close;

        o.turn(std::f32::consts::FRAC_PI_2, 0.3);
        o.zoom(0.8);
        o.step(10.0, true, Some(FACE));

        o.release();
        o.step(RETURN_SECONDS * 0.75, true, Some(FACE));
        assert!(o.active() && !o.engaged());

        let widen_before = o.widen();
        let placed = o.place(close_up, 80.0);
        o.last = space::to_game(placed.translation);
        let blended_dist = dist_to(FACE, o.last);

        o.engage(FACE, o.last);
        assert!((o.widen() - widen_before).abs() < 1e-5, "widen snapped: {widen_before} -> {}", o.widen());
        assert!((o.distance() - blended_dist).abs() < 1e-2);
        assert!(o.close <= original_close + 1e-3);

        let target = smooth(o.shown_out) * o.blend();
        o.step(1.0 / 60.0, true, Some(FACE));
        let delta = o.widen() - widen_before;
        let gap = target - widen_before;
        assert!(
            delta.abs() > 1e-5 && delta.abs() < gap.abs() - 1e-5 && delta * gap > 0.0,
            "expected strict partial progress toward target: before={widen_before}, next={}, target={target}",
            o.widen()
        );

        o.step(10.0, true, Some(FACE));
        let settled_target = smooth(o.shown_out) * o.blend();
        assert!((o.widen() - settled_target).abs() < 1e-4);
    }

    #[test]
    fn reengaging_mid_return_then_immediately_releasing_decays_widen_smoothly_to_zero() {
        let close_up = Transform::from_translation(space::to_bevy([100.0, 110.0, 140.0]));
        let mut o = engaged();

        o.zoom(1.0);
        o.step(10.0, true, Some(FACE));
        o.release();
        o.step(RETURN_SECONDS * 0.25, true, Some(FACE));
        assert!(o.active() && !o.engaged());

        let widen_before = o.widen();
        let placed = o.place(close_up, o.distance());
        o.last = space::to_game(placed.translation);

        o.engage(FACE, o.last);
        assert!((o.widen() - widen_before).abs() < 1e-5);
        o.release();

        let mut prev = o.widen();
        let mut max_step = 0.0_f32;
        let mut final_step = None;
        for _ in 0..40 {
            let done = o.step(1.0 / 60.0, true, Some(FACE));
            let cur = o.widen();
            assert!(cur <= prev + 1e-6, "widen increased during release: {prev} -> {cur}");
            let step = prev - cur;
            max_step = max_step.max(step);
            prev = cur;
            if done {
                final_step = Some(step);
                break;
            }
        }
        let final_step = final_step.expect("should finish return within 40 frames");
        assert!(max_step < 0.06, "frame-to-frame widen step too large: {max_step}");
        assert!(final_step < 0.01, "final step jumped to 0: {final_step}");
        assert!(!o.active());
        assert_eq!(o.widen(), 0.0);
        assert_eq!(o.widen_base, None);
    }

    #[test]
    fn the_screen_keeps_the_wheel_unless_the_camera_can_move() {
        let mut o = DialogueOrbit::default();
        assert!(!o.grabs(true));
        o.armed = true;
        assert!(o.grabs(true) && !o.grabs(false));
    }

    #[test]
    fn the_row_is_off_by_default_and_its_note_fits() {
        let mut app = App::new();
        app.add_plugins(DialogueOrbitPlugin);
        assert!(!app.world().resource::<OrbitSettings>().enabled);
        let settings = app.world().resource::<crate::settings::Settings>();
        let row = &settings.list()[settings.index("dialogue-free-camera").expect("the row")];
        assert_eq!(crate::settings::note_over_budget(row.note), None, "{}", row.note);
        assert_eq!(crate::settings::note_switches(row.switches), ["--dialogue-free-camera"]);
    }
}
