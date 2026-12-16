//! A controller in the lockpicking menu on every build (#5255): the right stick's push
//! left or right turns the bobby pin at a rate, and the right trigger held puts torque on
//! the lock, as the movement controls (the left stick) already do.
//!
//! [design, #5255] The original's controller layout for this menu is not in the data
//! files NVForever reads (the help message `HelpLockpicking` names the keyboard's
//! movement controls only) [documented: docs/spec-notes/lockpicking.md §1, §2.0]; players
//! on 0.8.1 to 0.9.2 expected the right stick to turn the pin and the left stick to turn
//! the screwdriver [observed: issue #5255, its comments and report R-7RJUBQGR]. What the
//! original does is observer check 5255-lockpick-controller-sticks.
//!
//! - A rate, not an angle from the stick's direction [design]: the pin keeps its angle
//!   when the stick is let go, as it does when the mouse stops, and a small push moves
//!   it slowly (the push squared, as the right stick's look, `crate::player`), a full
//!   push at the arrow keys' [`KEY_DEGREES`] a second.
//! - The right stick's dead zone is the game's for that stick (`crate::pad::stick`: the
//!   Controller Dead Zones tweak's, else [`crate::pad::STICK_DEAD`]).
//! - Neutral first [design, as the Android controls, `touch::Gestures::pad`]: after the
//!   menu opens or the help box closes, the stick moves nothing and the trigger holds no
//!   torque until both have been let go once, so the push that was looking around or the
//!   trigger that was firing does not carry into the lock.
//! - The world's view does not take the stick from the menu: the look reads it only while
//!   playing (`crate::player`'s look system, `PlayState::Playing`).
use super::{touch, LockpickInput, LockpickScreen, KEY_DEGREES};
use crate::{bindings::ControlInput, pad::ActionPads, pause::AidTime};
use bevy::prelude::*;

/// A right trigger pulled past this holds torque [design: the Android controls' share,
/// `touch::Gestures::pad`].
pub const TRIGGER_TORQUE: f32 = 0.55;
/// The right trigger counts as let go under this [design: as the Android controls].
pub const TRIGGER_FREE: f32 = 0.15;
/// The longest frame a stick's turn is reckoned over, so a hitch does not throw the pin
/// [design: as the Android controls].
const MAX_STEP: f32 = 0.1;

/// The controller's state in the menu: whether the stick and trigger were let go since
/// the menu (or its help box) came up, and whether the trigger holds torque this frame
/// (read by `super::step`).
#[derive(Resource, Debug, Default)]
pub struct PadPin {
    armed: bool,
    pub(super) torque: bool,
    /// The menu this was armed for (its reference and when it opened), so a new menu
    /// starts unarmed though the system does not run between menus.
    session: Option<(u32, u32)>,
}

/// Degrees the pin turns this frame for the right stick's push sideways `x` (dead zone
/// already taken off, -1 to 1) over `dt` seconds: the push squared, keeping its sign,
/// times [`KEY_DEGREES`] a second.
pub fn pin_turn(x: f32, dt: f32) -> f32 {
    if !x.is_finite() || !dt.is_finite() {
        return 0.0;
    }
    let x = x.clamp(-1.0, 1.0);
    x * x.abs() * KEY_DEGREES * dt.clamp(0.0, MAX_STEP)
}

/// One frame of the controller: `stick` the right stick (dead zone taken off), `trigger`
/// the right trigger (0 to 1), `active` whether a controller is the device and the pin
/// can be moved now. Returns the pin's turn in degrees and whether torque is held.
pub fn frame(pin: &mut PadPin, active: bool, stick: Vec2, trigger: f32, dt: f32) -> (f32, bool) {
    if !active || !stick.is_finite() || !trigger.is_finite() {
        pin.armed = false;
        pin.torque = false;
        return (0.0, false);
    }
    if !pin.armed {
        pin.armed = stick == Vec2::ZERO && trigger <= TRIGGER_FREE;
        pin.torque = false;
        return (0.0, false);
    }
    pin.torque = trigger > TRIGGER_TORQUE;
    (pin_turn(stick.x, dt), pin.torque)
}

/// The system: the right stick turns the pin, the right trigger holds torque.
pub(super) fn input(
    screen: Res<LockpickScreen>,
    controls: ControlInput,
    pads: ActionPads,
    time: AidTime,
    mut pin: ResMut<PadPin>,
    mut out: MessageWriter<LockpickInput>,
) {
    let session = screen.0.as_ref().map(|s| (s.reference.0, s.opened.to_bits()));
    if pin.session != session {
        *pin = PadPin { session, ..default() };
    }
    let active = touch::picking(&screen) && controls.controller() && !controls.suppressed() && pads.iter().next().is_some();
    let stick = crate::pad::stick(&pads, false);
    let trigger = pads.iter().map(|p| p.get(GamepadButton::RightTrigger2).unwrap_or(0.0)).fold(0.0_f32, f32::max);
    let (turn, _) = frame(&mut pin, active, stick, trigger, time.delta_secs_f64() as f32);
    if turn != 0.0 {
        out.write(LockpickInput::Turn(turn));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_push_turns_at_the_arrow_keys_rate() {
        assert!((pin_turn(1.0, 0.05) - KEY_DEGREES * 0.05).abs() < 1e-4);
        assert!((pin_turn(-1.0, 0.05) + KEY_DEGREES * 0.05).abs() < 1e-4);
        assert_eq!(pin_turn(0.0, 0.05), 0.0);
    }

    #[test]
    fn a_small_push_turns_slowly_and_keeps_its_side() {
        let half = pin_turn(0.5, 0.1);
        assert!((half - KEY_DEGREES * 0.25 * 0.1).abs() < 1e-4);
        assert!(pin_turn(-0.5, 0.1) < 0.0);
        assert!(pin_turn(0.2, 0.1) < pin_turn(0.5, 0.1));
    }

    #[test]
    fn odd_input_turns_nothing_and_a_hitch_is_capped() {
        assert_eq!(pin_turn(f32::NAN, 0.1), 0.0);
        assert_eq!(pin_turn(1.0, f32::INFINITY), 0.0);
        assert_eq!(pin_turn(1.0, -1.0), 0.0);
        assert!((pin_turn(1.0, 5.0) - KEY_DEGREES * MAX_STEP).abs() < 1e-4);
        assert!((pin_turn(3.0, 0.1) - pin_turn(1.0, 0.1)).abs() < 1e-6);
    }

    #[test]
    fn nothing_moves_until_the_stick_and_trigger_are_let_go() {
        let mut pin = PadPin::default();
        // Opened with the stick pushed and the trigger pulled: nothing.
        assert_eq!(frame(&mut pin, true, Vec2::X, 1.0, 0.1), (0.0, false));
        assert_eq!(frame(&mut pin, true, Vec2::ZERO, 1.0, 0.1), (0.0, false));
        assert_eq!(frame(&mut pin, true, Vec2::X, 0.0, 0.1), (0.0, false));
        // Both let go: now they work.
        assert_eq!(frame(&mut pin, true, Vec2::ZERO, 0.0, 0.1), (0.0, false));
        let (turn, torque) = frame(&mut pin, true, Vec2::new(1.0, 0.3), 0.0, 0.1);
        assert!(turn > 0.0 && !torque);
        let (turn, torque) = frame(&mut pin, true, Vec2::new(-1.0, 0.0), 0.9, 0.1);
        assert!(turn < 0.0 && torque && pin.torque);
        // The trigger part-way pulled holds no torque.
        assert!(!frame(&mut pin, true, Vec2::ZERO, 0.4, 0.1).1);
        // The menu goes (or the keyboard takes over): it must be let go again.
        frame(&mut pin, false, Vec2::ZERO, 0.0, 0.1);
        assert!(!pin.torque);
        assert_eq!(frame(&mut pin, true, Vec2::X, 0.0, 0.1), (0.0, false));
    }

    #[test]
    fn the_stick_up_or_down_turns_nothing() {
        let mut pin = PadPin::default();
        frame(&mut pin, true, Vec2::ZERO, 0.0, 0.1);
        assert_eq!(frame(&mut pin, true, Vec2::Y, 0.0, 0.1).0, 0.0);
        assert_eq!(frame(&mut pin, true, -Vec2::Y, 0.0, 0.1).0, 0.0);
    }
}
