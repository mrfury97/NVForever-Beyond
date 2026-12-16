//! The interaction wheel: three slices (Duel at the top, Trade lower right, Play Caravan
//! lower left), picked as the weapon wheel's are (`crate::weapon_wheel`): the pointer's
//! movement since it opened (as the weapon wheel moves its own pointer), past
//! [`crate::weapon_wheel::DEAD_ZONE`]; 1 to 3 pick by key.
//! A slice with a reason it cannot be chosen shows the reason and does nothing.

use super::wire::Kind;
use bevy::math::Vec2;

/// The most slices: every game on the wheel.
pub const SLICES: usize = Kind::ALL.len();
/// The slices while the Extra co-op games are off: only the games the original has (Duel
/// and Trade); Play Caravan is NVForever's own addition (`crate::extra_games`).
pub const PLAIN_SLICES: usize = SLICES - 1;
/// Each slice's span with `n` slices, degrees.
pub fn span(n: usize) -> f32 {
    360.0 / n as f32
}
/// The first slice's middle, degrees clockwise from straight up: the top [design].
const FIRST: f32 = 0.0;
/// With the two plain slices the wheel stays as it was: Duel left, Trade right.
const FIRST_PLAIN: f32 = 270.0;

fn first(n: usize) -> f32 {
    if n == 2 { FIRST_PLAIN } else { FIRST }
}

/// A slice's middle, degrees clockwise from straight up.
pub fn angle_of(i: usize, n: usize) -> f32 {
    (first(n) + i as f32 * span(n)).rem_euclid(360.0)
}

/// The slice in direction `p` from the centre (y down), of `n` slices.
pub fn slice_at(p: Vec2, n: usize) -> usize {
    let a = p.x.atan2(-p.y).to_degrees().rem_euclid(360.0);
    (((a - first(n) + span(n) / 2.0).rem_euclid(360.0) / span(n)).floor() as usize) % n
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wheel {
    /// The player the wheel is for.
    pub with: u8,
    pub name: String,
    pub picked: usize,
    /// How many slices are on the wheel: all of them, or [`PLAIN_SLICES`] while the Extra
    /// co-op games are off (the last slice is not there at all).
    pub n: usize,
    pointer: Vec2,
    /// Why each slice cannot be chosen, if it cannot.
    pub refusals: [Option<String>; SLICES],
}

/// What a frame of input did.
/// A controller's right stick picks once pushed this far (the weapon wheel's).
const STICK_DEAD: f32 = 0.5;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Nothing,
    /// The pick moved.
    Moved,
    Chose(Kind),
    /// A slice that cannot be chosen was: why.
    Refused(String),
    Cancelled,
}

impl Wheel {
    pub fn new(with: u8, name: String, extra: bool) -> Wheel {
        Wheel { with, name, picked: 0, n: if extra { SLICES } else { PLAIN_SLICES }, pointer: Vec2::ZERO, refusals: Default::default() }
    }

    /// One frame: the pointer's movement, a stick (y down; `None`: none), a number key
    /// (0-based), choose (click, Activate), cancel (Esc, right click, Menu Mode).
    pub fn step(&mut self, moved: Vec2, stick: Option<Vec2>, key: Option<usize>, choose: bool, cancel: bool) -> Step {
        if cancel {
            return Step::Cancelled;
        }
        let before = self.picked;
        self.pointer = match stick {
            Some(s) if s.length() >= STICK_DEAD => s.normalize() * crate::weapon_wheel::REACH,
            _ => (self.pointer + moved).clamp_length_max(crate::weapon_wheel::REACH),
        };
        if self.pointer.length() >= crate::weapon_wheel::DEAD_ZONE {
            self.picked = slice_at(self.pointer, self.n);
        }
        if let Some(k) = key.filter(|k| *k < self.n) {
            self.picked = k;
            return self.choose();
        }
        if choose {
            return self.choose();
        }
        if self.picked != before {
            Step::Moved
        } else {
            Step::Nothing
        }
    }

    fn choose(&self) -> Step {
        match &self.refusals[self.picked] {
            Some(why) => Step::Refused(why.clone()),
            None => Step::Chose(Kind::ALL[self.picked]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weapon_wheel::point;

    #[test]
    fn slices_by_direction() {
        for n in [SLICES, PLAIN_SLICES] {
            let sp = span(n);
            for i in 0..n {
                assert_eq!(slice_at(point(angle_of(i, n), 100.0), n), i);
                assert_eq!(slice_at(point(angle_of(i, n) + sp / 2.0 - 5.0, 100.0), n), i);
                assert_eq!(slice_at(point(angle_of(i, n) - sp / 2.0 + 5.0, 100.0), n), i);
            }
        }
        assert_eq!(Kind::ALL, [Kind::Duel, Kind::Trade, Kind::Caravan]);
        assert_eq!(SLICES, 3);
        assert_eq!(slice_at(Vec2::new(0.0, -50.0), 3), 0, "the top is Duel");
        assert_eq!(slice_at(Vec2::new(50.0, 40.0), 3), 1, "the lower right is Trade");
        assert_eq!(slice_at(Vec2::new(-50.0, 40.0), 3), 2, "the lower left is Play Caravan");
        assert_eq!(span(3), 120.0);
        assert_eq!(slice_at(Vec2::new(-50.0, 40.0), 2), 0, "with two slices the left half is Duel");
        assert_eq!(slice_at(Vec2::new(50.0, -40.0), 2), 1, "with two slices the right half is Trade");
        assert_eq!(span(2), 180.0);
    }

    #[test]
    fn picking_and_refusals() {
        let mut w = Wheel::new(1, "B".into(), true);
        assert_eq!(w.step(Vec2::new(5.0, 0.0), None, None, false, false), Step::Nothing, "inside the dead zone");
        assert_eq!(w.step(point(angle_of(1, 3), 150.0), None, None, false, false), Step::Moved);
        assert_eq!(w.picked, 1);
        assert_eq!(w.step(Vec2::ZERO, None, None, true, false), Step::Chose(Kind::Trade));
        w.refusals[0] = Some("Not enough room to duel here".into());
        assert_eq!(w.step(Vec2::ZERO, None, Some(0), false, false), Step::Refused("Not enough room to duel here".into()));
        assert_eq!(w.step(Vec2::ZERO, None, Some(1), false, false), Step::Chose(Kind::Trade));
        assert_eq!(w.step(Vec2::ZERO, None, Some(2), false, false), Step::Chose(Kind::Caravan), "the third key");
        let mut fresh = Wheel::new(1, "B".into(), true);
        assert_eq!(fresh.step(Vec2::ZERO, None, Some(3), false, false), Step::Nothing, "no fourth slice");
        assert_eq!(w.step(Vec2::ZERO, None, None, false, true), Step::Cancelled);
    }

    #[test]
    fn a_greyed_caravan_slice_says_why_and_stays_on_the_wheel() {
        let mut w = Wheel::new(1, "B".into(), true);
        w.refusals[2] = Some("Needs 30 Caravan cards".into());
        assert_eq!(w.step(point(angle_of(2, 3), 150.0), None, None, false, false), Step::Moved);
        assert_eq!(w.picked, 2, "it can still be pointed at");
        assert_eq!(w.step(Vec2::ZERO, None, None, true, false), Step::Refused("Needs 30 Caravan cards".into()));
        assert_eq!(w.step(Vec2::ZERO, None, Some(2), false, false), Step::Refused("Needs 30 Caravan cards".into()));
        assert_eq!(w.step(Vec2::ZERO, None, Some(0), false, false), Step::Chose(Kind::Duel), "the others are not greyed with it");
        assert_eq!(w.step(Vec2::ZERO, None, Some(1), false, false), Step::Chose(Kind::Trade));
    }

    #[test]
    fn with_the_extra_games_off_the_wheel_has_no_caravan_slice() {
        let mut w = Wheel::new(1, "B".into(), false);
        assert_eq!(w.n, 2);
        assert_eq!(w.step(Vec2::ZERO, None, Some(2), false, false), Step::Nothing, "no third key");
        assert_eq!(w.step(Vec2::ZERO, None, Some(1), false, false), Step::Chose(Kind::Trade));
        // Every direction lands on Duel or Trade, however the pointer moves.
        for deg in (0..360).step_by(15) {
            let mut v = Wheel::new(1, "B".into(), false);
            v.step(point(deg as f32, 150.0), None, None, false, false);
            assert!(v.picked < 2, "{deg}");
        }
    }
}
