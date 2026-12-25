//! Third-person body motion (NVF Features › Visual Only, `third-person-motion`, off by
//! default: owner 2026-12-07, #6536) [design; every constant an engineering choice, to be judged
//! by eye]. The player's third-person body and the camera behind it move with the player's
//! own motion, on top of the clips the body plays:
//!
//! - **Body lean** ([`ThirdMotionSettings::lean`]): the body tips toward where it is going,
//!   forward when running ahead, to the side when strafing, about 6° at a full run.
//! - **Movement lag** ([`ThirdMotionSettings::lag`]): the body trails a little behind its
//!   movement, and the camera trails a rise or a fall, so a jump or a drop lifts or lowers
//!   the view a moment late.
//! - **Diagonal body turn** ([`ThirdMotionSettings::diagonal`]): running forward at an
//!   angle, the hips turn toward the way the player goes and the upper body turns back,
//!   so it still faces where the player aims.
//! - **Turn sway** ([`ThirdMotionSettings::turn_sway`]): turning fast, the body swings a
//!   little behind the turn while the head stays on the view; less while aiming.
//! - **Third-person head bob** ([`ThirdMotionSettings::head_bob`]): each footstep dips the
//!   camera and lifts it again, more the faster the player goes.
//! - **Lower camera indoors** ([`ThirdMotionSettings::interior_drop`]): in an interior the
//!   camera sits lower (8 units by default, up to 16), easing down and up at the door.
//! - **Head follows the view** ([`ThirdMotionSettings::head_look`]): with the weapon away
//!   the head tilts up and down with the camera, and turns left and right toward where it
//!   looks when the camera looks off the body's heading (the Detached camera, Toggle POV
//!   circling; #7805), at most [`MAX_HEAD_YAW`]; a camera come round toward the face lets
//!   the head ease back ahead ([`HEAD_YAW_BACK_FROM`], [`HEAD_YAW_GONE`]). With the weapon
//!   out the chest leads a fast look up or down instead.
//! - **Free-turning camera** ([`ThirdMotionInput::turns_to_travel`]): while the body already
//!   turns toward where it goes (the Detached camera's 360-degree movement, the weapon away
//!   or out), the diagonal turn and the body's lag are off.
//! - **Lean into starts, stops and turns** ([`ThirdMotionSettings::accel_lean`], the
//!   Detached camera's `detached-camera-lean` row, on by default: owner 2026-12-08, #6536):
//!   while the Detached camera turns the body toward travel with the weapon away, the body
//!   leans forward into a start at a run and back against a stop (by how fast the run's
//!   speed changes, at most 25° and 17.5°), and into a turn at any gait (by the forward speed
//!   times the turn, at most 12.5°), about the feet. With Third-person body motion on too, the
//!   two leans add within one most lean in all (`MAX_TOTAL_LEAN`, 24°; #7657).
//!
//! Everything runs only in third person with the main switch on; otherwise it all fades
//! out through one gain that ends at exactly nothing ([`GAIN_FLOOR`], as `view_sway.rs`
//! and `head_bob.rs` do), so switched off the pose is the clips' own, as before. The lean
//! into starts, stops and turns has a gain of its own, faded the same way, which needs the
//! player's own body in third person but not the main switch.
//! Every smoothed value follows its target by `1 - exp(-dt/tau)` a frame, exact for any
//! split of time into frames, so the motion is the same at any frame rate.
//!
//! Conventions [design]:
//! - `Player::heading` is a compass heading in radians, 0 north (+Y), π/2 east (+X), so it
//!   grows turning right (clockwise seen from above); `Player::pitch` is radians, positive
//!   looking up (`nvf_play::space::look_dir` is `(sin h cos p, cos h cos p, sin p)`).
//! - The body frame is x right, y ahead, z up; `player_body` turns it to the world by
//!   `Quat::from_rotation_z(-heading)` and multiplies [`ThirdMotionPose::root_rotation`]
//!   after that, as it does `sprint_view::lean` (whose forward lean is a negative turn about
//!   x: it tips the head toward +y).
//! - Every angle of [`ThirdMotionPose`] is right-handed about its body axis: a positive yaw
//!   about z turns left, a positive pitch about x tips the face up, a positive roll about y
//!   tips the head to the right. So a forward lean is a negative pitch, a turn to the right
//!   a negative yaw, and [`ThirdMotionPose::neck_pitch`] has `Player::pitch`'s sign.

use bevy::math::{Quat, Vec2, Vec3};
use std::f32::consts::{PI, TAU};

/// Game units per second in one motion unit: the player's run over 20, so a full run is
/// 20 motion units and leans the body about 6° at the default strength [design; the run is
/// `nvf_play::player::MoveSpeeds::OBSERVED`'s 344 units/s, observed in game].
pub const MOTION_UNIT: f32 = 344.0 / 20.0;
/// Fading out, below this share the motion is gone: the last of an exponential fade, at
/// most a few thousandths of a degree or a unit (as `view_sway::GAIN_FLOOR`).
pub const GAIN_FLOOR: f32 = 1e-3;
/// Seconds (time constant) the whole motion takes to fade in or out.
const FADE_SECONDS: f32 = 0.2;
/// Lean: degrees per motion unit forward and sideways, the velocity's smoothing (seconds)
/// and the most lean (degrees).
const LEAN_FORWARD: f32 = 0.3;
const LEAN_SIDE: f32 = 0.2;
const VELOCITY_SECONDS: f32 = 0.12;
const MAX_LEAN: f32 = 12.0;
/// Lag: units behind per motion unit forward and sideways, and the most (units).
const LAG_FORWARD: f32 = 0.6;
const LAG_SIDE: f32 = 0.4;
const MAX_LAG: f32 = 12.0;
/// The camera's vertical lag: units per motion unit of vertical speed, its smoothing
/// (seconds) and the most (units).
const LAG_VERTICAL: f32 = 0.2;
const VERTICAL_SECONDS: f32 = 0.18;
const MAX_VERTICAL_LAG: f32 = 10.0;
/// Diagonal turn: degrees per unit of sideways over half the forward speed, that ratio's
/// limit, the forward speed it needs (motion units) and its smoothing (seconds). The body's
/// lag comes and goes with the free-turning camera over the same time.
const DIAGONAL_STEP: f32 = 20.0;
const DIAGONAL_RATIO: f32 = 2.0;
const DIAGONAL_FROM: f32 = 1.0;
const DIAGONAL_SECONDS: f32 = 0.2;
/// Turn sway: degrees per degree/s of turn, the turn rate's smoothing (seconds), the share
/// while aiming and its smoothing (seconds), the most sway (degrees).
const SWAY_PER_RATE: f32 = 0.04;
const RATE_SECONDS: f32 = 0.125;
const AIMING_SWAY: f32 = 0.7;
const AIM_SECONDS: f32 = 0.2;
const MAX_SWAY: f32 = 15.0;
/// A frame whose heading or pitch changes faster than this (radians/s) is a jump (a
/// teleport, a snap of the view), not a turn: a rate, so the rule is the same at any frame
/// rate. 12π rad/s is 2160°/s, well above any mouse turn (whose sway `MAX_SWAY` caps
/// anyway) and well below a one-frame snap [design]. Placements reset the motion anyway
/// (`ThirdMotion::reset`).
const SNAP_RATE: f32 = 12.0 * PI;
/// Head bob: seconds from a footstep's dip to the rise, the bob's smoothing (seconds), its
/// size (units per motion unit of speed) and the most (units).
const BOB_RISE_AFTER: f32 = 0.2;
const BOB_SECONDS: f32 = 0.4;
const BOB_PER_SPEED: f32 = 0.1;
const MAX_BOB: f32 = 4.0;
/// Lower camera indoors: units at the slider's full part, and the smoothing (seconds).
const INTERIOR_DROP_FULL: f32 = 16.0;
const INTERIOR_SECONDS: f32 = 0.5;
/// Head follows the view: the weights' smoothing (seconds), the most head pitch (degrees),
/// degrees of lead per degree/s of pitch rate, the most chest lead (degrees).
const HEAD_SECONDS: f32 = 0.33;
const MAX_HEAD_PITCH: f32 = 45.0;
const LEAD_PER_RATE: f32 = 0.05;
const MAX_CHEST_LEAD: f32 = 10.0;
/// Head follows the view, left and right (#7805): the most the neck turns the head toward
/// where the camera looks off the body's heading (degrees, as `dialogue_look`'s
/// `HEAD_YAW_LIMIT`), held there up to [`HEAD_YAW_BACK_FROM`] degrees off and eased back to
/// ahead by [`HEAD_YAW_GONE`]: a camera come round toward the face would otherwise have the
/// head look away from it or wring the neck round [design].
pub const MAX_HEAD_YAW: f32 = 60.0;
pub const HEAD_YAW_BACK_FROM: f32 = 100.0;
pub const HEAD_YAW_GONE: f32 = 140.0;
/// Lean into starts, stops and turns: the change of the smoothed forward speed (motion
/// units/s²) that leans fully (a standing start to a full run peaks at 67), the most lean
/// ahead and back (degrees); the pull of a turn (forward speed in motion units times the
/// turn in radians/s) that leans fully and the most lean to the side (degrees); each lean's
/// smoothing (seconds). The smoothing holds the peaks to about 12° ahead and 8° back.
/// Halved from 50°, 35° and 25° and smoothed over 0.12 s instead of 0.05 s: the owner
/// found the lean over-exaggerated with Third-person body motion on too (#7657).
const ACCEL_FULL: f32 = 100.0;
const ACCEL_MAX_AHEAD: f32 = 25.0;
const ACCEL_MAX_BACK: f32 = 17.5;
const TURN_PULL_FULL: f32 = 150.0;
const ACCEL_MAX_SIDE: f32 = 12.5;
const ACCEL_SECONDS: f32 = 0.12;
/// The most the body leans in all, Third-person body motion's lean and the lean into
/// starts, stops and turns together (degrees, a soft clamp whose knee is half of it): the
/// two add, and both at once leaned the body past 35° (#7657).
const MAX_TOTAL_LEAN: f32 = 24.0;

/// When the head follows the view (its pitch, and its turn off the body's heading).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HeadLook {
    Off,
    #[default]
    Always,
    WhileMoving,
}

impl HeadLook {
    pub const ALL: [HeadLook; 3] = [HeadLook::Off, HeadLook::Always, HeadLook::WhileMoving];

    /// The settings page's label.
    pub fn name(self) -> &'static str {
        match self {
            HeadLook::Off => "Off",
            HeadLook::Always => "Always",
            HeadLook::WhileMoving => "While moving",
        }
    }

    /// The choice at `i` in [`HeadLook::ALL`]'s order; past the end the default.
    pub fn from_index(i: usize) -> HeadLook {
        HeadLook::ALL.get(i).copied().unwrap_or_default()
    }
}

/// The settings page's rows. A strength is a slider part `p` in 0–1 that multiplies its
/// effect by `2p` (0.5, the default, is 100%).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThirdMotionSettings {
    pub on: bool,
    pub head_look: HeadLook,
    pub diagonal: bool,
    pub lean: f32,
    pub lag: f32,
    pub turn_sway: f32,
    pub head_bob: f32,
    /// 0–1 of [`INTERIOR_DROP_FULL`] units (0.5: 8 units).
    pub interior_drop: f32,
    /// The lean into starts, stops and turns (`detached-camera-lean`), which does not need
    /// [`ThirdMotionSettings::on`].
    pub accel_lean: bool,
}

impl Default for ThirdMotionSettings {
    fn default() -> Self {
        ThirdMotionSettings { on: false, head_look: HeadLook::Always, diagonal: true, lean: 0.5, lag: 0.5, turn_sway: 0.5, head_bob: 0.5, interior_drop: 0.5, accel_lean: true }
    }
}

/// What one frame's motion depends on.
#[derive(Clone, Copy, Debug, Default)]
pub struct ThirdMotionInput {
    pub dt: f32,
    /// Third-person view, body drawn, not in furniture, a dialogue close-up or an idle
    /// cutscene.
    pub active: bool,
    /// Planar velocity in the heading's frame, units/s: x right, y ahead.
    pub velocity: Vec2,
    /// Units/s, up positive.
    pub vertical_speed: f32,
    pub airborne: bool,
    /// `Player::heading` (module notes).
    pub heading: f32,
    /// `Player::pitch` (module notes).
    pub pitch: f32,
    /// How far the view's heading is turned off the body's, radians, positive to the
    /// right as `Player::heading` grows (`PlayerControl::view_heading` less the heading:
    /// the Detached camera, Toggle POV circling; 0 when the camera is behind the body).
    pub look_yaw: f32,
    pub aiming: bool,
    pub weapon_out: bool,
    /// Movement input held and speed above a small floor.
    pub moving: bool,
    pub interior: bool,
    /// The forward movement clip is playing (not a strafe run or a jump).
    pub diagonal_allowed: bool,
    /// The body already turns toward travel: the Detached camera's 360-degree movement
    /// (`nvf_play::control::FreeMode::Travel`).
    pub turns_to_travel: bool,
    /// Running (the run gait, not a walk).
    pub running: bool,
    /// Third person and the player's own body to move: no furniture, idle, close-up,
    /// Pip-Boy or script's sequence, no script moving it by nodes (the lean into starts,
    /// stops and turns needs this, not [`ThirdMotionInput::active`]).
    pub body_own: bool,
    /// A player footstep landed since the last update.
    pub footstep: bool,
}

/// Body frame: x right, y ahead, z up (game space, before the heading turn). Angles are
/// in radians, right-handed about the named body axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThirdMotionPose {
    /// Lean, diagonal yaw and turn sway, in the body frame.
    pub root_rotation: Quat,
    /// Lag, in the body frame, game units.
    pub root_offset: Vec3,
    /// `Bip01 Spine` about body up (the diagonal turn's counter-turn).
    pub spine_yaw: f32,
    /// `Bip01 Spine2` about body right.
    pub spine2_pitch: f32,
    /// `Bip01 Neck1` about body up: the counter-turn of the sway and
    /// [`ThirdMotionPose::neck_look_yaw`] together.
    pub neck_yaw: f32,
    /// The part of [`ThirdMotionPose::neck_yaw`] that follows the view's turn off the
    /// body's heading (negative to the right): the neck's pitch tips about the right of the
    /// head so turned, so a head turned aside nods without rolling (#7805).
    pub neck_look_yaw: f32,
    /// `Bip01 Neck1` about body right.
    pub neck_pitch: f32,
    /// Added to the third-person camera pivot's height, game units.
    pub pivot_z: f32,
}

impl ThirdMotionPose {
    pub const NONE: ThirdMotionPose = ThirdMotionPose { root_rotation: Quat::IDENTITY, root_offset: Vec3::ZERO, spine_yaw: 0.0, spine2_pitch: 0.0, neck_yaw: 0.0, neck_look_yaw: 0.0, neck_pitch: 0.0, pivot_z: 0.0 };

    pub fn is_none(&self) -> bool {
        *self == ThirdMotionPose::NONE
    }
}

/// The most of each effect shown, for the end-of-run summary line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThirdMotionPeaks {
    /// Frames the motion was active (gain above 0).
    pub frames: u32,
    /// Most lean (forward or sideways), degrees.
    pub lean_deg: f32,
    pub diagonal_deg: f32,
    pub turn_sway_deg: f32,
    /// Most `|root_offset|`, units.
    pub lag_units: f32,
    /// Most `|pivot_z|`, units.
    pub camera_units: f32,
    pub head_pitch_deg: f32,
    /// Most head turn toward the view, left or right, degrees (#7805).
    pub head_yaw_deg: f32,
    /// Footsteps that started a bob.
    pub bobs: u32,
    /// Frames the lean into starts, stops and turns showed (its gain above 0), and its most
    /// lean ahead, back and to the side, degrees.
    pub accel_frames: u32,
    pub accel_ahead_deg: f32,
    pub accel_back_deg: f32,
    pub accel_side_deg: f32,
    /// The most the body leaned in all, both leans together after [`MAX_TOTAL_LEAN`], degrees
    /// (#7657).
    pub total_lean_deg: f32,
}

/// The last update's effects, signed, after strength and gain (all 0 while nothing
/// shows), for the debug line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThirdMotionReadout {
    /// The lean ahead (positive) or back, degrees.
    pub lean_forward_deg: f32,
    /// The lean to the right (positive) or left, degrees.
    pub lean_side_deg: f32,
    /// The hips' diagonal turn to the right (positive) or left, degrees.
    pub diagonal_deg: f32,
    /// The turn sway, degrees: positive for a turn to the right (the body swings left).
    pub turn_sway_deg: f32,
    /// `|root_offset|`, units: negative while the body trails behind (its y below 0).
    pub lag_units: f32,
    /// `pivot_z`, units (positive up).
    pub camera_units: f32,
    /// `neck_pitch`, degrees (positive looking up).
    pub head_deg: f32,
    /// The head's turn toward the view, degrees (positive to the right).
    pub head_yaw_deg: f32,
    /// The lean into a start (positive) or back from a stop, and into a turn (positive to
    /// the right), degrees, after its own gain.
    pub accel_forward_deg: f32,
    pub accel_side_deg: f32,
}

/// The motion's state across frames.
#[derive(Clone, Debug, Default)]
pub struct ThirdMotion {
    /// How much of everything shows (0–1).
    gain: f32,
    /// Planar velocity in motion units (x right, y ahead) and vertical speed in motion
    /// units, smoothed.
    velocity: Vec2,
    vertical: f32,
    /// The diagonal turn, degrees, positive to the right.
    diagonal: f32,
    /// How much of the body's lag shows: 0 with the free-turning camera.
    lag_share: f32,
    /// Turn rate (degrees/s, positive turning right) and pitch rate (degrees/s, positive
    /// looking up), smoothed.
    yaw_rate: f32,
    pitch_rate: f32,
    /// The turn sway's share: [`AIMING_SWAY`] while aiming, 1 otherwise.
    aim_share: f32,
    /// The bob, its target (−1 down, +1 up), and the seconds left until the rise.
    bob: f32,
    bob_target: f32,
    rise_in: Option<f32>,
    /// The interior's camera drop, units.
    drop: f32,
    /// The head's and the chest's weight in following the view (0–1).
    head_weight: f32,
    chest_weight: f32,
    /// The head's turn toward the view, degrees, positive to the right, smoothed (before
    /// the head's weight).
    head_yaw: f32,
    /// Last frame's heading and pitch; `None` from rest.
    last: Option<(f32, f32)>,
    /// The pose given last.
    pose: Option<ThirdMotionPose>,
    peaks: ThirdMotionPeaks,
    readout: ThirdMotionReadout,
    /// The lean into starts, stops and turns: its own share (0–1), its lean ahead (positive)
    /// and to the right (positive), degrees, and last frame's smoothed forward speed.
    accel_gain: f32,
    accel_forward: f32,
    accel_side: f32,
    last_ahead: Option<f32>,
}

impl ThirdMotion {
    pub fn update(&mut self, s: &ThirdMotionSettings, i: &ThirdMotionInput) -> ThirdMotionPose {
        if i.dt <= 0.0 {
            return self.pose.unwrap_or(ThirdMotionPose::NONE);
        }
        let dt = i.dt;
        let follow = |tau: f32| 1.0 - (-dt / tau).exp();
        let on = s.on && i.active;
        self.gain = ease_share(self.gain, on, follow(FADE_SECONDS));

        // The view's turn and tilt this frame; a jump of either is no turn.
        let (mut yaw_rate, mut pitch_rate) = (0.0, 0.0);
        if let Some((h, p)) = self.last {
            let dh = angle_diff(i.heading, h);
            if dh.abs() / dt <= SNAP_RATE {
                yaw_rate = dh.to_degrees() / dt;
            }
            let dp = i.pitch - p;
            if dp.abs() / dt <= SNAP_RATE {
                pitch_rate = dp.to_degrees() / dt;
            }
        }
        let fresh = self.last.is_none();
        self.last = Some((i.heading, i.pitch));
        self.yaw_rate += (yaw_rate - self.yaw_rate) * follow(RATE_SECONDS);
        self.pitch_rate += (pitch_rate - self.pitch_rate) * follow(RATE_SECONDS);

        // Lean and lag, from the smoothed velocity. From rest (a placement) the input's at
        // once: the player's own speed carries through a door, and smoothed up from still it
        // read as a start (the lean into one about 36° ahead at a run).
        self.velocity += (i.velocity / MOTION_UNIT - self.velocity) * follow(VELOCITY_SECONDS);
        if fresh {
            self.velocity = i.velocity / MOTION_UNIT;
        }
        self.vertical += (i.vertical_speed / MOTION_UNIT - self.vertical) * follow(VERTICAL_SECONDS);
        let v = self.velocity;
        let lean = 2.0 * s.lean;
        let lean_forward = soft_clamp(LEAN_FORWARD * v.y * lean, MAX_LEAN);
        let lean_side = soft_clamp(LEAN_SIDE * v.x * lean, MAX_LEAN);
        let lag = 2.0 * s.lag;
        self.lag_share = ease_share(self.lag_share, !i.turns_to_travel, follow(DIAGONAL_SECONDS));
        let offset = Vec3::new(soft_clamp(-LAG_SIDE * v.x * lag, MAX_LAG), soft_clamp(-LAG_FORWARD * v.y * lag, MAX_LAG), 0.0) * self.lag_share;
        let vertical_lag = soft_clamp(-LAG_VERTICAL * self.vertical * lag, MAX_VERTICAL_LAG);

        // Lean into starts, stops and turns, with its own share: while the Detached camera
        // turns the body to travel with the weapon away, the body leans into the change of
        // the smoothed forward speed (at a run only) and into a turn (at any gait).
        let accel_on = s.accel_lean && i.body_own && i.turns_to_travel && !i.weapon_out;
        self.accel_gain = ease_share(self.accel_gain, accel_on, follow(FADE_SECONDS));
        // Seeded from the frame's speed on the first update after a reset (`fresh`): no
        // change of speed that frame.
        let speed_change = self.last_ahead.map_or(0.0, |last| (v.y - last) / dt);
        self.last_ahead = Some(v.y);
        let start_stop = if i.running { (speed_change / ACCEL_FULL).clamp(-1.0, 1.0) } else { 0.0 };
        let start_stop = start_stop * if start_stop >= 0.0 { ACCEL_MAX_AHEAD } else { ACCEL_MAX_BACK };
        let into_turn = (v.y * self.yaw_rate.to_radians() / TURN_PULL_FULL).clamp(-1.0, 1.0) * ACCEL_MAX_SIDE;
        self.accel_forward += (start_stop - self.accel_forward) * follow(ACCEL_SECONDS);
        self.accel_side += (into_turn - self.accel_side) * follow(ACCEL_SECONDS);

        // Diagonal turn: forward at an angle, on the ground, in the forward clip.
        let diagonal = s.diagonal && i.diagonal_allowed && !i.airborne && !i.turns_to_travel && v.y > DIAGONAL_FROM;
        let target = if diagonal { (v.x / (v.y * 0.5)).clamp(-DIAGONAL_RATIO, DIAGONAL_RATIO) * DIAGONAL_STEP } else { 0.0 };
        self.diagonal += (target - self.diagonal) * follow(DIAGONAL_SECONDS);

        // Turn sway: the body swings back against the turn, the neck brings the head round.
        self.aim_share += ((if i.aiming { AIMING_SWAY } else { 1.0 }) - self.aim_share) * follow(AIM_SECONDS);
        if fresh {
            self.aim_share = if i.aiming { AIMING_SWAY } else { 1.0 };
        }
        let sway = soft_clamp(self.yaw_rate * SWAY_PER_RATE * 2.0 * s.turn_sway * self.aim_share, MAX_SWAY);

        // Head bob: a footstep dips it, the rise follows, standing still it settles.
        let mut bobbed = false;
        if i.moving {
            if let Some(t) = self.rise_in {
                let t = t - dt;
                self.rise_in = (t > 0.0).then_some(t);
                if t <= 0.0 {
                    self.bob_target = 1.0;
                }
            }
            if i.footstep {
                self.bob_target = -1.0;
                self.rise_in = Some(BOB_RISE_AFTER);
                bobbed = true;
            }
        } else {
            self.bob_target = 0.0;
            self.rise_in = None;
        }
        self.bob += (self.bob_target - self.bob) * follow(BOB_SECONDS);
        let bob = soft_clamp(self.bob * 2.0 * s.head_bob * BOB_PER_SPEED * (v.x.abs() + v.y.abs()), MAX_BOB);

        // Lower camera indoors; from rest (a load, a teleport) at once.
        let drop = if i.interior { s.interior_drop.clamp(0.0, 1.0) * INTERIOR_DROP_FULL } else { 0.0 };
        self.drop += (drop - self.drop) * follow(INTERIOR_SECONDS);
        if fresh {
            self.drop = drop;
        }

        // Head follows the view: the neck with the weapon away, the chest leads with it out.
        let looks = match s.head_look {
            HeadLook::Off => false,
            HeadLook::Always => true,
            HeadLook::WhileMoving => i.moving,
        };
        self.head_weight = ease_share(self.head_weight, looks && !i.weapon_out, follow(HEAD_SECONDS));
        self.chest_weight = ease_share(self.chest_weight, looks && i.weapon_out, follow(HEAD_SECONDS));
        let lead = self.pitch_rate * LEAD_PER_RATE;
        let head_pitch = self.head_weight * (i.pitch.to_degrees().clamp(-MAX_HEAD_PITCH, MAX_HEAD_PITCH) + lead);
        // Left and right: toward the view's turn off the body's heading (#7805), smoothed so
        // the camera coming round past the face, where the turn wants ahead again, eases.
        self.head_yaw += (head_yaw_toward(angle_diff(i.look_yaw, 0.0).to_degrees()) - self.head_yaw) * follow(HEAD_SECONDS);
        let head_yaw = self.head_weight * self.head_yaw;
        let chest_pitch = self.chest_weight * soft_clamp(lead, MAX_CHEST_LEAD);

        let (g, ga) = (self.gain, self.accel_gain);
        let pose = if g == 0.0 && ga == 0.0 {
            ThirdMotionPose::NONE
        } else {
            // The lean is about the heading's frame, where the velocity is, the lean into
            // starts, stops and turns with it; the hips' yaw (the diagonal turn to the right,
            // the sway back against a turn) under it.
            let yaw = (sway - self.diagonal).to_radians() * g;
            // The two leans add, within one most lean in all (#7657).
            let ahead = soft_clamp(lean_forward * g + self.accel_forward * ga, MAX_TOTAL_LEAN);
            let aside = soft_clamp(lean_side * g + self.accel_side * ga, MAX_TOTAL_LEAN);
            self.peaks.total_lean_deg = self.peaks.total_lean_deg.max(ahead.abs().max(aside.abs()));
            let root_rotation = Quat::from_rotation_x(-ahead.to_radians()) * Quat::from_rotation_y(aside.to_radians()) * Quat::from_rotation_z(yaw);
            ThirdMotionPose {
                root_rotation,
                root_offset: offset * g,
                spine_yaw: self.diagonal.to_radians() * g,
                spine2_pitch: chest_pitch.to_radians() * g,
                neck_yaw: -(sway + head_yaw).to_radians() * g,
                neck_look_yaw: -head_yaw.to_radians() * g,
                neck_pitch: head_pitch.to_radians() * g,
                pivot_z: (vertical_lag + bob - self.drop) * g,
            }
        };
        if g > 0.0 {
            let p = &mut self.peaks;
            p.frames += 1;
            p.lean_deg = p.lean_deg.max(lean_forward.abs().max(lean_side.abs()) * g);
            p.diagonal_deg = p.diagonal_deg.max(self.diagonal.abs() * g);
            p.turn_sway_deg = p.turn_sway_deg.max(sway.abs() * g);
            p.lag_units = p.lag_units.max(pose.root_offset.length());
            p.camera_units = p.camera_units.max(pose.pivot_z.abs());
            p.head_pitch_deg = p.head_pitch_deg.max(pose.neck_pitch.abs().to_degrees());
            p.head_yaw_deg = p.head_yaw_deg.max(pose.neck_look_yaw.abs().to_degrees());
            if bobbed && s.head_bob > 0.0 {
                p.bobs += 1;
            }
        }
        if ga > 0.0 {
            let p = &mut self.peaks;
            p.accel_frames += 1;
            p.accel_ahead_deg = p.accel_ahead_deg.max(self.accel_forward * ga);
            p.accel_back_deg = p.accel_back_deg.max(-self.accel_forward * ga);
            p.accel_side_deg = p.accel_side_deg.max(self.accel_side.abs() * ga);
        }
        let lag_units = pose.root_offset.length();
        let motion = if g == 0.0 {
            ThirdMotionReadout::default()
        } else {
            ThirdMotionReadout {
                lean_forward_deg: lean_forward * g,
                lean_side_deg: lean_side * g,
                diagonal_deg: self.diagonal * g,
                turn_sway_deg: sway * g,
                lag_units: if pose.root_offset.y < 0.0 { -lag_units } else { lag_units },
                camera_units: pose.pivot_z,
                head_deg: pose.neck_pitch.to_degrees(),
                head_yaw_deg: -pose.neck_look_yaw.to_degrees(),
                ..ThirdMotionReadout::default()
            }
        };
        self.readout = if ga == 0.0 { motion } else { ThirdMotionReadout { accel_forward_deg: self.accel_forward * ga, accel_side_deg: self.accel_side * ga, ..motion } };
        self.pose = Some(pose);
        pose
    }

    /// Snap to rest (a teleport, a load): the smoothed motion starts again, the velocity
    /// from the next update's input as it is (a run kept through a door is no start); the
    /// fade, the peaks and the head's and chest's weights in following the view carry on, so
    /// the head keeps the view's pitch and turn through a door instead of starting level
    /// and ahead.
    pub fn reset(&mut self) {
        *self = ThirdMotion {
            gain: self.gain,
            accel_gain: self.accel_gain,
            peaks: self.peaks,
            head_weight: self.head_weight,
            chest_weight: self.chest_weight,
            head_yaw: self.head_yaw,
            ..ThirdMotion::default()
        };
    }

    /// The last update's effects, signed (`ThirdMotionReadout`).
    pub fn readout(&self) -> ThirdMotionReadout {
        self.readout
    }

    pub fn peaks(&self) -> ThirdMotionPeaks {
        self.peaks
    }

    /// How much of the motion shows, 0–1.
    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// How much of the lean into starts, stops and turns shows, 0–1.
    pub fn accel_gain(&self) -> f32 {
        self.accel_gain
    }
}

/// A 0–1 share `x` one frame of `k` toward 1 (`up`) or 0, landing exactly on its end once
/// within [`GAIN_FLOOR`] of it (the exponential tail never reaches it by itself).
fn ease_share(x: f32, up: bool, k: f32) -> f32 {
    let to = f32::from(u8::from(up));
    let x = x + (to - x) * k;
    if (to - x).abs() < GAIN_FLOOR {
        to
    } else {
        x
    }
}

/// The head's turn (degrees, positive to the right) for a view turned `off` degrees off the
/// body's heading (−180 to 180): as far as the view up to [`MAX_HEAD_YAW`], held there to
/// [`HEAD_YAW_BACK_FROM`], then back to ahead, straight, by [`HEAD_YAW_GONE`].
fn head_yaw_toward(off: f32) -> f32 {
    let a = off.abs();
    let turn = if a <= HEAD_YAW_BACK_FROM {
        a.min(MAX_HEAD_YAW)
    } else {
        MAX_HEAD_YAW * ((HEAD_YAW_GONE - a) / (HEAD_YAW_GONE - HEAD_YAW_BACK_FROM)).clamp(0.0, 1.0)
    };
    turn.copysign(off)
}

/// `x` unchanged up to half of `max`, then bending smoothly toward `max` (a tanh with the
/// same slope where it starts) and never past it, so a normal amount shows as asked and
/// only an extreme one is held back.
fn soft_clamp(x: f32, max: f32) -> f32 {
    let knee = 0.5 * max;
    let a = x.abs();
    if a <= knee {
        x
    } else {
        (knee + (max - knee) * ((a - knee) / (max - knee)).tanh()).copysign(x)
    }
}

/// `a - b` as the shorter way round, radians.
fn angle_diff(a: f32, b: f32) -> f32 {
    (a - b + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: f32 = 344.0;

    fn on() -> ThirdMotionSettings {
        ThirdMotionSettings { on: true, ..ThirdMotionSettings::default() }
    }

    fn input() -> ThirdMotionInput {
        ThirdMotionInput { dt: 1.0 / 60.0, active: true, diagonal_allowed: true, ..ThirdMotionInput::default() }
    }

    fn running(velocity: Vec2) -> ThirdMotionInput {
        ThirdMotionInput { velocity, moving: true, ..input() }
    }

    /// `seconds` of frames of `i` at `fps`, turning the heading at `turn` (radians/s) and
    /// the pitch at `tilt`; the last pose.
    fn run_turning(m: &mut ThirdMotion, s: &ThirdMotionSettings, i: &mut ThirdMotionInput, seconds: f32, fps: f32, turn: f32, tilt: f32) -> ThirdMotionPose {
        i.dt = 1.0 / fps;
        let mut pose = ThirdMotionPose::NONE;
        for _ in 0..(seconds * fps).round() as usize {
            i.heading += turn * i.dt;
            i.pitch += tilt * i.dt;
            pose = m.update(s, i);
        }
        pose
    }

    fn run(m: &mut ThirdMotion, s: &ThirdMotionSettings, i: &mut ThirdMotionInput, seconds: f32) -> ThirdMotionPose {
        run_turning(m, s, i, seconds, 60.0, 0.0, 0.0)
    }

    /// The forward lean (degrees, positive ahead) and the roll (positive to the right) of a
    /// root rotation: where it tips the body's up.
    fn tilt(q: Quat) -> (f32, f32) {
        let up = q * Vec3::Z;
        (up.y.asin().to_degrees(), up.x.asin().to_degrees())
    }

    #[test]
    fn switched_off_or_first_person_fades_to_exactly_none_and_stays() {
        for first_person in [false, true] {
            let (mut m, mut s) = (ThirdMotion::default(), on());
            let mut i = ThirdMotionInput { interior: true, aiming: true, pitch: 0.4, ..running(Vec2::new(200.0, RUN)) };
            let shown = run_turning(&mut m, &s, &mut i, 2.0, 60.0, 1.5, 0.0);
            assert!(!shown.is_none() && m.gain() == 1.0, "{shown:?}");
            if first_person {
                i.active = false;
            } else {
                s.on = false;
            }
            run_turning(&mut m, &s, &mut i, 2.0, 60.0, 1.5, 0.0);
            assert_eq!(m.gain(), 0.0);
            for _ in 0..300 {
                i.heading += 0.02;
                i.footstep = !i.footstep;
                assert!(m.update(&s, &i).is_none());
            }
            assert_eq!(m.gain(), 0.0);
        }
        // Never switched on, nothing ever shows and nothing counts.
        let mut m = ThirdMotion::default();
        let mut i = running(Vec2::new(0.0, RUN));
        assert!(run(&mut m, &ThirdMotionSettings::default(), &mut i, 1.0).is_none());
        assert_eq!(m.peaks(), ThirdMotionPeaks::default());
    }

    #[test]
    fn a_run_leans_the_body_forward_and_a_strafe_to_its_side() {
        let mut m = ThirdMotion::default();
        let pose = run(&mut m, &on(), &mut running(Vec2::new(0.0, RUN)), 3.0);
        let (ahead, side) = tilt(pose.root_rotation);
        assert!((ahead - 6.0).abs() < 0.05 && side.abs() < 1e-3, "{ahead} {side}");
        // It trails its run backward.
        assert!(pose.root_offset.y < -5.0 && pose.root_offset.x.abs() < 1e-3, "{pose:?}");
        // Backing up leans it back.
        let (back, _) = tilt(run(&mut m, &on(), &mut running(Vec2::new(0.0, -RUN)), 3.0).root_rotation);
        assert!(back < -5.0, "{back}");

        let none = ThirdMotionSettings { lean: 0.0, ..on() };
        let (ahead, side) = tilt(run(&mut ThirdMotion::default(), &none, &mut running(Vec2::new(0.0, RUN)), 3.0).root_rotation);
        assert!(ahead.abs() < 1e-4 && side.abs() < 1e-4, "{ahead} {side}");

        // Strafing right tips the head right (4° at a run's speed), left the other way.
        let (_, right) = tilt(run(&mut ThirdMotion::default(), &on(), &mut running(Vec2::new(RUN, 0.0)), 3.0).root_rotation);
        let (_, left) = tilt(run(&mut ThirdMotion::default(), &on(), &mut running(Vec2::new(-RUN, 0.0)), 3.0).root_rotation);
        assert!((right - 4.0).abs() < 0.05 && (left + 4.0).abs() < 0.05, "{right} {left}");
        // Twice the strength, twice the lean, but held under the limit.
        let full = ThirdMotionSettings { lean: 1.0, ..on() };
        let (ahead, _) = tilt(run(&mut ThirdMotion::default(), &full, &mut running(Vec2::new(0.0, 3.0 * RUN)), 3.0).root_rotation);
        assert!(ahead > 9.0 && ahead < MAX_LEAN, "{ahead}");
    }

    #[test]
    fn the_settled_pose_is_the_same_at_any_frame_rate() {
        let s = ThirdMotionSettings { head_look: HeadLook::Always, ..on() };
        let at = |fps: f32| {
            let mut m = ThirdMotion::default();
            let mut i = ThirdMotionInput { interior: true, aiming: true, vertical_speed: -120.0, look_yaw: 0.6, ..running(Vec2::new(150.0, 300.0)) };
            run_turning(&mut m, &s, &mut i, 4.0, fps, 1.2, 0.15)
        };
        let (slow, fast) = (at(30.0), at(144.0));
        assert!(!slow.is_none());
        assert!(slow.root_rotation.abs_diff_eq(fast.root_rotation, 1e-5), "{slow:?} {fast:?}");
        assert!((slow.root_offset - fast.root_offset).length() < 1e-3, "{slow:?} {fast:?}");
        for (a, b) in [(slow.spine_yaw, fast.spine_yaw), (slow.spine2_pitch, fast.spine2_pitch), (slow.neck_yaw, fast.neck_yaw), (slow.neck_look_yaw, fast.neck_look_yaw), (slow.neck_pitch, fast.neck_pitch), (slow.pivot_z, fast.pivot_z)] {
            assert!((a - b).abs() < 1e-3, "{slow:?} {fast:?}");
        }
    }

    #[test]
    fn forward_right_turns_the_hips_right_and_the_chest_back() {
        // Sideways half the forward speed: one step of the turn, 20°.
        let mut m = ThirdMotion::default();
        let pose = run(&mut m, &on(), &mut running(Vec2::new(150.0, 300.0)), 3.0);
        let ahead = pose.root_rotation * Vec3::Y;
        assert!(ahead.x > 0.3, "the hips face right of ahead: {ahead}");
        assert!((pose.spine_yaw - 20f32.to_radians()).abs() < 1e-3, "the chest turns back left: {pose:?}");
        assert!(m.peaks().diagonal_deg > 19.9);
        // Going left, the other way.
        let left = run(&mut ThirdMotion::default(), &on(), &mut running(Vec2::new(-150.0, 300.0)), 3.0);
        assert!((left.spine_yaw + 20f32.to_radians()).abs() < 1e-3 && (left.root_rotation * Vec3::Y).x < -0.3);
        // Mostly sideways: held at 40°.
        let wide = run(&mut ThirdMotion::default(), &on(), &mut running(Vec2::new(RUN, 100.0)), 3.0);
        assert!((wide.spine_yaw - 40f32.to_radians()).abs() < 1e-3, "{wide:?}");

        // Switched off, with the free-turning camera, in the air or in a strafe clip: none.
        let off = ThirdMotionSettings { diagonal: false, ..on() };
        for (s, i) in [
            (off, running(Vec2::new(150.0, 300.0))),
            (on(), ThirdMotionInput { turns_to_travel: true, ..running(Vec2::new(150.0, 300.0)) }),
            (on(), ThirdMotionInput { airborne: true, ..running(Vec2::new(150.0, 300.0)) }),
            (on(), ThirdMotionInput { diagonal_allowed: false, ..running(Vec2::new(150.0, 300.0)) }),
        ] {
            let pose = run(&mut ThirdMotion::default(), &s, &mut { i }, 3.0);
            assert!(pose.spine_yaw == 0.0 && (pose.root_rotation * Vec3::Y).x.abs() < 1e-6, "{i:?} {pose:?}");
            if i.turns_to_travel {
                assert!(pose.root_offset.length() < 1e-6, "no lag either: {pose:?}");
            }
        }
    }

    /// A turn mirrored left for right (x to −x): about the mirrored axis, the other way.
    fn mirrored(q: Quat) -> Quat {
        Quat::from_xyzw(q.x, -q.y, -q.z, q.w)
    }

    #[test]
    fn going_left_is_the_mirror_image_of_going_right() {
        // Every effect at once and past the soft clamps (200 %, a fast run ahead and to the
        // side while turning that way): the input mirrored left for right gives the pose's
        // mirror image, so no sign, clamp or guard favours a side.
        let s = ThirdMotionSettings { lean: 1.0, lag: 1.0, turn_sway: 1.0, head_bob: 1.0, ..on() };
        let settle = |side: f32| {
            let (mut m, mut pose) = (ThirdMotion::default(), ThirdMotionPose::NONE);
            let mut i = ThirdMotionInput { pitch: -0.3, vertical_speed: 150.0, look_yaw: side * 0.7, ..running(Vec2::new(side * 2.0 * RUN, 1.5 * RUN)) };
            for k in 0..240 {
                i.heading += side * 3.0 * i.dt;
                i.footstep = k % 20 == 0;
                pose = m.update(&s, &i);
            }
            (pose, m.readout(), m.peaks())
        };
        let ((right, right_said, right_most), (left, left_said, left_most)) = (settle(1.0), settle(-1.0));
        assert!(right_said.diagonal_deg > 39.0 && right_said.turn_sway_deg > 7.5 && right_said.lean_side_deg > 6.0 && right_said.head_yaw_deg > 39.0, "past the clamps' knees: {right_said:?}");
        assert!(left.root_rotation.abs_diff_eq(mirrored(right.root_rotation), 1e-5), "{left:?} {right:?}");
        assert!((left.root_offset - right.root_offset * Vec3::new(-1.0, 1.0, 1.0)).length() < 1e-4, "{left:?} {right:?}");
        for (l, r) in [(left.spine_yaw, -right.spine_yaw), (left.neck_yaw, -right.neck_yaw), (left.neck_look_yaw, -right.neck_look_yaw), (left.spine2_pitch, right.spine2_pitch), (left.neck_pitch, right.neck_pitch), (left.pivot_z, right.pivot_z)] {
            assert!((l - r).abs() < 1e-5, "{left:?} {right:?}");
        }
        for (l, r) in [(left_said.lean_side_deg, -right_said.lean_side_deg), (left_said.diagonal_deg, -right_said.diagonal_deg), (left_said.turn_sway_deg, -right_said.turn_sway_deg), (left_said.head_yaw_deg, -right_said.head_yaw_deg), (left_said.lean_forward_deg, right_said.lean_forward_deg), (left_said.lag_units, right_said.lag_units)] {
            assert!((l - r).abs() < 1e-3, "{left_said:?} {right_said:?}");
        }
        assert!((left_most.lean_deg - right_most.lean_deg).abs() < 1e-3 && (left_most.turn_sway_deg - right_most.turn_sway_deg).abs() < 1e-3 && left_most.bobs == right_most.bobs, "{left_most:?} {right_most:?}");
    }

    #[test]
    fn turn_sway_swings_the_body_back_and_the_neck_round() {
        // Standing, turning right at 90°/s: 3.6° of sway at the default strength.
        let sway = |aiming: bool| run_turning(&mut ThirdMotion::default(), &on(), &mut ThirdMotionInput { aiming, ..input() }, 2.0, 60.0, 90f32.to_radians(), 0.0);
        let free = sway(false);
        let ahead = free.root_rotation * Vec3::Y;
        assert!(ahead.x < 0.0, "the body swings left, behind a right turn: {ahead}");
        assert!((free.neck_yaw + 3.6f32.to_radians()).abs() < 1e-4, "the neck turns right: {free:?}");
        assert!((ahead.x.asin() - free.neck_yaw).abs() < 1e-4, "the neck makes up the body's sway");
        let aimed = sway(true);
        assert!((aimed.neck_yaw / free.neck_yaw - AIMING_SWAY).abs() < 1e-3, "{aimed:?} {free:?}");

        // A heading change faster than SNAP_RATE in one frame is no turn.
        let (mut m, mut i) = (ThirdMotion::default(), input());
        run(&mut m, &on(), &mut i, 1.0);
        i.heading += 2.0;
        let pose = m.update(&on(), &i);
        assert_eq!(pose.neck_yaw, 0.0);
        assert!(pose.root_rotation.abs_diff_eq(Quat::IDENTITY, 1e-6), "{pose:?}");
        // Across ±π: a small step right, a small rate.
        let (mut m, mut i) = (ThirdMotion::default(), ThirdMotionInput { heading: PI - 0.01, ..input() });
        run(&mut m, &on(), &mut i, 1.0);
        i.heading = -PI + 0.01;
        let pose = m.update(&on(), &i);
        assert!(pose.neck_yaw < 0.0 && pose.neck_yaw.to_degrees() > -1.0, "{pose:?}");
    }

    #[test]
    fn the_snap_rule_is_the_same_at_any_frame_rate() {
        let sway = |fps: f32, degrees: f32, seconds: f32| {
            let (mut m, mut i) = (ThirdMotion::default(), input());
            run(&mut m, &on(), &mut i, 1.0);
            run_turning(&mut m, &on(), &mut i, seconds, fps, degrees.to_radians() / seconds, 0.0).neck_yaw
        };
        // 120° over 0.1 s (1200°/s, a turn): the same sway at 30 and 60 fps.
        let (at30, at60) = (sway(30.0, 120.0, 0.1), sway(60.0, 120.0, 0.1));
        assert!(at60 < -1f32.to_radians() && (at30 - at60).abs() < 1e-3, "{at30} {at60}");
        // 120° in one frame at 60 fps (7200°/s): a snap, no sway.
        assert_eq!(sway(60.0, 120.0, 1.0 / 60.0), 0.0);
        // 120° over 0.25 s (480°/s, a turn): the same sway, even in one frame at 4 fps.
        let at60 = sway(60.0, 120.0, 0.25);
        assert!(at60 < -1f32.to_radians(), "{at60}");
        for fps in [4.0, 20.0] {
            let at = sway(fps, 120.0, 0.25);
            assert!((at - at60).abs() < 1e-3, "{fps}: {at} {at60}");
        }
    }

    #[test]
    fn a_reset_keeps_the_head_on_the_views_pitch_and_turn() {
        let s = ThirdMotionSettings { head_look: HeadLook::Always, ..on() };
        let (mut m, mut i) = (ThirdMotion::default(), ThirdMotionInput { pitch: 0.5, look_yaw: 0.5, weapon_out: false, ..input() });
        let before = run(&mut m, &s, &mut i, 3.0);
        assert!(before.neck_pitch > 0.2 && before.neck_look_yaw < -0.2, "{before:?}");
        m.reset();
        let after = m.update(&s, &i);
        assert!((after.neck_pitch - before.neck_pitch).abs() < 1e-3 && (after.neck_look_yaw - before.neck_look_yaw).abs() < 1e-3, "{before:?} {after:?}");
    }

    #[test]
    fn a_footstep_dips_the_camera_then_lifts_it_and_standing_settles_it() {
        let (mut m, s) = (ThirdMotion::default(), on());
        let mut i = running(Vec2::new(0.0, RUN));
        assert!(run(&mut m, &s, &mut i, 2.0).pivot_z.abs() < 1e-6);
        i.footstep = true;
        let mut lowest: f32 = 0.0;
        for _ in 0..12 {
            lowest = lowest.min(m.update(&s, &i).pivot_z);
            i.footstep = false;
        }
        assert!(lowest < -0.5, "{lowest}");
        let mut highest: f32 = lowest;
        for _ in 0..60 {
            highest = highest.max(m.update(&s, &i).pivot_z);
        }
        assert!(highest > 0.5, "{highest}");
        assert_eq!(m.peaks().bobs, 1);
        let mut still = ThirdMotionInput { moving: false, ..input() };
        assert!(run(&mut m, &s, &mut still, 4.0).pivot_z.abs() < 1e-3);
        // Strength 0: no bob.
        let none = ThirdMotionSettings { head_bob: 0.0, ..on() };
        let (mut m, mut i) = (ThirdMotion::default(), ThirdMotionInput { footstep: true, ..running(Vec2::new(0.0, RUN)) });
        assert!(run(&mut m, &none, &mut i, 2.0).pivot_z.abs() < 1e-6);
    }

    #[test]
    fn indoors_the_camera_settles_lower() {
        for (part, units) in [(0.5, 8.0), (1.0, 16.0), (0.0, 0.0)] {
            let s = ThirdMotionSettings { interior_drop: part, ..on() };
            let mut m = ThirdMotion::default();
            run(&mut m, &s, &mut input(), 0.5);
            let pose = run(&mut m, &s, &mut ThirdMotionInput { interior: true, ..input() }, 5.0);
            assert!((pose.pivot_z + units).abs() < 1e-2, "{part}: {pose:?}");
            // Outside again, back up.
            assert!(run(&mut m, &s, &mut input(), 5.0).pivot_z.abs() < 1e-2);
        }
    }

    #[test]
    fn the_head_follows_the_view_unless_off_still_or_armed() {
        let look = |head_look: HeadLook, i: ThirdMotionInput| run(&mut ThirdMotion::default(), &ThirdMotionSettings { head_look, ..on() }, &mut { i }, 3.0);
        let up = ThirdMotionInput { pitch: 0.5, ..input() };
        // Looking up, the head looks up with it.
        assert!((look(HeadLook::Always, up).neck_pitch - 0.5).abs() < 1e-3);
        // Far up, held at 45°.
        assert!((look(HeadLook::Always, ThirdMotionInput { pitch: 1.2, ..input() }).neck_pitch - 45f32.to_radians()).abs() < 1e-3);
        assert_eq!(look(HeadLook::Off, up).neck_pitch, 0.0);
        assert_eq!(look(HeadLook::WhileMoving, up).neck_pitch, 0.0);
        let walking = ThirdMotionInput { moving: true, velocity: Vec2::new(0.0, 80.0), ..up };
        assert!((look(HeadLook::WhileMoving, walking).neck_pitch - 0.5).abs() < 1e-3);

        // The weapon out: the neck stays, the chest leads a look up.
        let s = on();
        let (mut m, mut i) = (ThirdMotion::default(), ThirdMotionInput { weapon_out: true, ..input() });
        let pose = run_turning(&mut m, &s, &mut i, 2.0, 60.0, 0.0, 20f32.to_radians());
        assert_eq!(pose.neck_pitch, 0.0);
        assert!((pose.spine2_pitch - 1f32.to_radians()).abs() < 1e-3, "{pose:?}");
        // Holstering hands the look back to the neck.
        i.weapon_out = false;
        let pose = run(&mut m, &s, &mut i, 3.0);
        assert!((pose.neck_pitch - i.pitch).abs() < 1e-3 && pose.spine2_pitch == 0.0, "{pose:?}");
        assert!(m.peaks().head_pitch_deg > 30.0);
    }

    #[test]
    fn the_head_turns_left_and_right_toward_where_the_camera_looks() {
        // #7805: the Detached camera turned off the body's heading; the head turns toward it.
        let look = |head_look: HeadLook, off_deg: f32, i: ThirdMotionInput| {
            let mut m = ThirdMotion::default();
            let pose = run(&mut m, &ThirdMotionSettings { head_look, ..on() }, &mut ThirdMotionInput { look_yaw: off_deg.to_radians(), ..i }, 3.0);
            (pose, m.readout(), m.peaks())
        };
        // 40° to the right: the head turns 40° right (a negative turn about up), and the
        // readout says so.
        let (right, said, most) = look(HeadLook::Always, 40.0, input());
        assert!((right.neck_look_yaw + 40f32.to_radians()).abs() < 1e-3 && right.neck_yaw == right.neck_look_yaw, "{right:?}");
        assert!((said.head_yaw_deg - 40.0).abs() < 0.05 && (most.head_yaw_deg - 40.0).abs() < 0.05, "{said:?} {most:?}");
        // The left the mirror image.
        let (left, ..) = look(HeadLook::Always, -40.0, input());
        assert!((left.neck_look_yaw + right.neck_look_yaw).abs() < 1e-6, "{left:?}");
        // Far aside, held at the limit; a heading given past a full turn is the short way round.
        assert!((look(HeadLook::Always, 90.0, input()).0.neck_look_yaw + MAX_HEAD_YAW.to_radians()).abs() < 1e-3);
        assert!((look(HeadLook::Always, 40.0 - 360.0, input()).0.neck_look_yaw - right.neck_look_yaw).abs() < 1e-4);
        // The camera come round toward the face: the head eases back toward ahead, then is
        // ahead.
        let toward = look(HeadLook::Always, 120.0, input()).0.neck_look_yaw;
        assert!((toward + 30f32.to_radians()).abs() < 1e-3, "halfway back: {toward}");
        for off in [150.0, 180.0, -170.0] {
            assert!(look(HeadLook::Always, off, input()).0.neck_look_yaw.abs() < 1e-4, "{off}");
        }
        // Off, standing still under While moving, or with the weapon out: no turn.
        assert_eq!(look(HeadLook::Off, 40.0, input()).0.neck_look_yaw, 0.0);
        assert_eq!(look(HeadLook::WhileMoving, 40.0, input()).0.neck_look_yaw, 0.0);
        let walking = ThirdMotionInput { moving: true, velocity: Vec2::new(0.0, 80.0), ..input() };
        assert!((look(HeadLook::WhileMoving, 40.0, walking).0.neck_look_yaw - right.neck_look_yaw).abs() < 1e-3);
        assert_eq!(look(HeadLook::Always, 40.0, ThirdMotionInput { weapon_out: true, ..input() }).0.neck_look_yaw, 0.0);
        // The turn and the sway's counter-turn add on the neck.
        let (mut m, mut i) = (ThirdMotion::default(), ThirdMotionInput { look_yaw: 40f32.to_radians(), ..input() });
        let pose = run_turning(&mut m, &on(), &mut i, 2.0, 60.0, 90f32.to_radians(), 0.0);
        assert!((pose.neck_yaw - pose.neck_look_yaw + 3.6f32.to_radians()).abs() < 1e-4, "{pose:?}");
    }

    #[test]
    fn the_heads_turn_toward_the_view_eases_and_is_continuous() {
        // Its target never jumps as the camera circles: the head never snaps round.
        let mut last = head_yaw_toward(-180.0);
        for k in -3600..=3600 {
            let t = head_yaw_toward(k as f32 * 0.05);
            assert!((t - last).abs() < 0.1, "{k}: {last} -> {t}");
            last = t;
        }
        // A camera swung aside at once: the head follows over a third of a second.
        let (mut m, s) = (ThirdMotion::default(), on());
        let mut i = input();
        run(&mut m, &s, &mut i, 1.0);
        i.look_yaw = 50f32.to_radians();
        let first = m.update(&s, &i).neck_look_yaw.to_degrees();
        assert!(first < -0.5 && first > -5.0, "{first}");
        let later = run(&mut m, &s, &mut i, 3.0).neck_look_yaw.to_degrees();
        assert!((later + 50.0).abs() < 0.05, "{later}");
    }

    #[test]
    fn the_readout_matches_the_pose_of_a_forward_run() {
        let mut m = ThirdMotion::default();
        let mut i = ThirdMotionInput { pitch: 0.3, ..running(Vec2::new(0.0, RUN)) };
        let pose = run(&mut m, &on(), &mut i, 3.0);
        let r = m.readout();
        let (ahead, side) = tilt(pose.root_rotation);
        assert!((r.lean_forward_deg - ahead).abs() < 1e-3 && (r.lean_forward_deg - 6.0).abs() < 1e-3, "{r:?}");
        assert!((r.lean_side_deg - side).abs() < 1e-3 && r.diagonal_deg == 0.0 && r.turn_sway_deg == 0.0, "{r:?}");
        assert!((r.lag_units + pose.root_offset.length()).abs() < 1e-4 && r.lag_units < -5.0, "trails behind: {r:?}");
        assert!((r.camera_units - pose.pivot_z).abs() < 1e-6 && (r.head_deg - pose.neck_pitch.to_degrees()).abs() < 1e-4, "{r:?}");
        // Switched off, it fades to nothing with the pose.
        run(&mut m, &ThirdMotionSettings::default(), &mut i, 3.0);
        assert_eq!(m.readout(), ThirdMotionReadout::default());
    }

    /// The Detached camera turning the body to travel, the weapon away, the player's own
    /// body: the lean into starts, stops and turns applies (the main switch need not be on).
    fn free(running: bool) -> ThirdMotionInput {
        ThirdMotionInput { running, body_own: true, turns_to_travel: true, moving: true, ..input() }
    }

    /// `phases` of (seconds, game units/s ahead) at `fps`, the input velocity smoothed as the
    /// body's is (`player_body`, 0.1 s); for each phase, each frame's (seconds into it, lean
    /// ahead in degrees from the readout).
    fn free_run(m: &mut ThirdMotion, s: &ThirdMotionSettings, i: &mut ThirdMotionInput, fps: f32, phases: &[(f32, f32)]) -> Vec<Vec<(f32, f32)>> {
        i.dt = 1.0 / fps;
        let mut speed = i.velocity.y;
        let mut out = Vec::new();
        for &(seconds, to) in phases {
            let mut phase = Vec::new();
            for k in 1..=(seconds * fps).round() as usize {
                speed += (to - speed) * (1.0 - (-i.dt / 0.1).exp());
                i.velocity = Vec2::new(0.0, speed);
                m.update(s, i);
                phase.push((k as f32 * i.dt, m.readout().accel_forward_deg));
            }
            out.push(phase);
        }
        out
    }

    #[test]
    fn a_start_and_a_stop_at_a_run_lean_the_body_ahead_and_back_then_upright_at_any_frame_rate() {
        let s = ThirdMotionSettings::default();
        assert!(!s.on && s.accel_lean, "the lean is on by default, the main switch is not");
        let mut peaks = Vec::new();
        for fps in [30.0, 60.0, 120.0] {
            let mut m = ThirdMotion::default();
            let phases = free_run(&mut m, &s, &mut free(true), fps, &[(1.0, 0.0), (2.0, RUN), (2.0, 0.0)]);
            let (start, stop) = (&phases[1], &phases[2]);
            let ahead = start.iter().map(|&(_, a)| a).fold(0.0, f32::max);
            let back = stop.iter().map(|&(_, a)| a).fold(0.0, f32::min);
            // A share of the most, the smoothings taking the edge off; upright again once
            // the run's speed settles (the two smoothings before the change leave about 4°
            // half a second in).
            // About 12° ahead and 8° back since #7657 (29° and 21° before).
            assert!((0.4..=0.55).contains(&(ahead / ACCEL_MAX_AHEAD)), "{fps} fps: {ahead}° ahead");
            assert!((0.4..=0.55).contains(&(-back / ACCEL_MAX_BACK)), "{fps} fps: {back}° back");
            for (phase, what) in [(start, "running"), (stop, "standing")] {
                assert!(phase.iter().filter(|&&(t, _)| t >= 0.8).all(|&(_, a)| a.abs() < 1.0), "{fps} fps: still leaning {what}");
            }
            let p = m.peaks();
            assert!((p.accel_ahead_deg - ahead).abs() < 1e-4 && (p.accel_back_deg + back).abs() < 1e-4 && p.accel_frames > 0, "{p:?}");
            peaks.push((ahead, back));
        }
        for &(ahead, back) in &peaks {
            assert!((ahead - peaks[1].0).abs() < 0.5 && (back - peaks[1].1).abs() < 0.5, "the same at any frame rate: {peaks:?}");
        }
        // Walking, no lean ahead or back.
        let mut m = ThirdMotion::default();
        let phases = free_run(&mut m, &s, &mut free(false), 60.0, &[(1.0, 0.0), (2.0, 150.0), (2.0, 0.0)]);
        assert!(phases.iter().flatten().all(|&(_, a)| a == 0.0), "{phases:?}");
    }

    #[test]
    fn a_turn_leans_the_body_into_it_at_any_gait_within_its_most() {
        let s = ThirdMotionSettings::default();
        for (running, speed) in [(true, RUN), (false, 150.0)] {
            for turn in [6.0f32, -6.0, 20.0, -20.0] {
                let mut m = ThirdMotion::default();
                let mut i = ThirdMotionInput { velocity: Vec2::new(0.0, speed), ..free(running) };
                run(&mut m, &s, &mut i, 2.0);
                let pose = run_turning(&mut m, &s, &mut i, 0.5, 60.0, turn, 0.0);
                let side = m.readout().accel_side_deg;
                assert!(side * turn > 0.0 && side.abs() <= ACCEL_MAX_SIDE, "{running} {turn}: {side}°");
                assert!((tilt(pose.root_rotation).1 - side).abs() < 0.05, "into the turn about the feet: {pose:?}");
                if running {
                    // At a run a quick turn leans near the most, a slower one less.
                    let want = if turn.abs() > 10.0 { 0.95 * ACCEL_MAX_SIDE..=ACCEL_MAX_SIDE } else { 0.7 * ACCEL_MAX_SIDE..=0.85 * ACCEL_MAX_SIDE };
                    assert!(want.contains(&side.abs()), "{turn}: {side}°");
                }
            }
        }
    }

    /// The body's whole lean (ahead, to the right; degrees) through a stand, a start at a
    /// run, a quick turn and a stop, the input velocity smoothed as in [`free_run`]: the
    /// most each way.
    fn whole_lean(s: &ThirdMotionSettings, fps: f32) -> (f32, f32, f32) {
        let (mut m, mut i) = (ThirdMotion::default(), free(true));
        i.dt = 1.0 / fps;
        let (mut speed, mut most) = (0.0, (0.0f32, 0.0f32, 0.0f32));
        for (seconds, to, turn) in [(1.0, 0.0, 0.0), (1.5, RUN, 0.0), (0.5, RUN, 20.0), (1.0, RUN, 0.0), (1.5, 0.0, 0.0)] {
            for _ in 0..(seconds * fps).round() as usize {
                speed += (to - speed) * (1.0 - (-i.dt / 0.1).exp());
                i.velocity = Vec2::new(0.0, speed);
                i.heading += turn * i.dt;
                let (ahead, side) = tilt(m.update(s, &i).root_rotation);
                // A forward lean tips the head toward +y.
                most = (most.0.max(ahead), most.1.min(ahead), most.2.max(side.abs()));
            }
        }
        most
    }

    #[test]
    fn with_both_switches_on_the_leans_stay_within_one_most_lean() {
        // #7657: Third-person body motion's lean and the Detached camera's lean into starts,
        // stops and turns add; together they lean the body no more than MAX_TOTAL_LEAN, and
        // a start, a stop and a quick turn at a run each lean it well under that.
        let lean_only = ThirdMotionSettings::default();
        let both = on();
        for fps in [30.0, 60.0, 144.0] {
            let (ahead, back, side) = whole_lean(&both, fps);
            // Measured: about 15.7° ahead, 6.3° back and 12.4° to the side (a start alone
            // passed 35° before); never more than the Detached camera's lean alone plus
            // Third-person body motion's 6° at a run.
            let alone = whole_lean(&lean_only, fps);
            assert!(ahead <= alone.0 + 6.0 && side <= alone.2 + 0.1, "{fps} fps: {ahead}° ahead, {side}° aside against {alone:?}");
            for (what, deg) in [("ahead", ahead), ("back", -back), ("to the side", side)] {
                assert!(deg < MAX_TOTAL_LEAN, "{fps} fps: {deg}° {what}");
            }
        }
    }

    #[test]
    fn no_lean_with_the_row_off_the_weapon_out_the_body_facing_the_camera_or_not_the_players_own() {
        let row = ThirdMotionSettings::default();
        for (s, i) in [
            (ThirdMotionSettings { accel_lean: false, ..row }, free(true)),
            (row, ThirdMotionInput { weapon_out: true, ..free(true) }),
            (row, ThirdMotionInput { turns_to_travel: false, ..free(true) }),
            (row, ThirdMotionInput { body_own: false, ..free(true) }),
        ] {
            let mut m = ThirdMotion::default();
            let mut i = i;
            for (seconds, to) in [(1.0, RUN), (1.0, 0.0), (1.0, RUN)] {
                i.velocity = Vec2::new(0.0, to);
                assert!(run_turning(&mut m, &s, &mut i, seconds, 60.0, 4.0, 0.0).is_none(), "{i:?}");
            }
            assert_eq!((m.accel_gain(), m.peaks().accel_frames), (0.0, 0), "{i:?}");
        }
    }

    #[test]
    fn a_reset_at_a_run_leans_no_start() {
        // Running at full speed, the lean shown (a start leans it), then placed through a
        // door with the run held: the speed it keeps is no start, at any frame rate.
        let s = ThirdMotionSettings::default();
        for fps in [30.0, 60.0, 144.0] {
            let (mut m, mut i) = (ThirdMotion::default(), free(true));
            let start = free_run(&mut m, &s, &mut i, fps, &[(0.5, 0.0), (2.0, RUN)]);
            assert!(start[1].iter().any(|&(_, a)| a > 1.0) && m.accel_gain() == 1.0, "{fps} fps: the start leans it and the lean shows");
            m.reset();
            let after = free_run(&mut m, &s, &mut i, fps, &[(2.0, RUN)]);
            assert!(after[0].iter().all(|&(_, a)| a.abs() < 1.0), "{fps} fps: {:?}", after[0]);
        }
    }

    #[test]
    fn head_look_choices_round_trip() {
        for (n, h) in HeadLook::ALL.into_iter().enumerate() {
            assert_eq!(HeadLook::from_index(n), h);
        }
        assert_eq!(HeadLook::WhileMoving.name(), "While moving");
    }
}
