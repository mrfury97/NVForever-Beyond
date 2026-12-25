//! When a moving ragdoll counts as calm (docs/spec-notes/ragdoll.md §4 "Rest"): the game
//! (`nvforever` `ragdoll.rs`) judges its bones' net motion a window at a time and holds the
//! corpse at rest after [`CALM_TIME`] of calm. Here, so that tests on hand-built corpses are
//! judged by the game's own rule.
//!
//! The speeds are the bones' net motion over windows of [`CALM_WINDOW`] seconds, not the
//! bodies' velocities: a limb pressed between the ground and a joint limit shivers, its
//! velocity flipping from step to step at up to several radians per second while it goes
//! nowhere, and read from the velocities such a corpse never came to rest.

use fnv_collide::Iso;

/// A bone that moves slower than this (game units a second) and turns slower than
/// [`CALM_SPIN`] (radians a second) over a window is calm.
pub const CALM_SPEED: f32 = 12.0;
pub const CALM_SPIN: f32 = 0.6;
/// This many seconds of calm windows in a row set a corpse at rest.
pub const CALM_TIME: f32 = 1.5;
pub const CALM_WINDOW: f32 = 0.25;

/// A corpse is going nowhere when for [`CALM_TIME`] no point of it has been farther than
/// this from where it is now, game units, however fast it moves there and back: limbs
/// shivering against their joints' limits, the ground or furniture [design, #9261, #8921:
/// under half of the [`CALM_SPEED`] × [`CALM_TIME`], 18 units, that a calm corpse may drift
/// in that time].
pub const NOWHERE: f32 = 8.0;

/// Whether a bone was calm over a window: its speed and spin ([`net_motion`]), and how far
/// its shape reaches from it, game units (`PhysWorld::ragdoll_reach`; infinite when not
/// known).
///
/// Calm is slower than [`CALM_SPEED`] and [`CALM_SPIN`], or turning faster with no point of
/// it moving [`CALM_SPEED`]: 0.6 radians a second is 12 units a second at the end of a
/// person's forearm (20 units) and 3 at a small creature's antenna, so a flat limit on the
/// spin held a small corpse to a quarter of the motion it allows a person's
/// [design, #9261].
pub fn bone_calm(moved: (f32, f32), reach: f32) -> bool {
    bone_under(1.0, moved, reach)
}

/// [`bone_calm`] at `share` of its limits.
fn bone_under(share: f32, (speed, spin): (f32, f32), reach: f32) -> bool {
    let (fast, turning) = (share * CALM_SPEED, share * CALM_SPIN);
    speed < fast && (spin < turning || speed + spin * reach < fast)
}

/// Whether every bone was calm ([`bone_calm`]). Bones past the end of `reach` are judged by
/// their spin alone.
pub fn all_calm(moved: &[(f32, f32)], reach: &[f32]) -> bool {
    all_under(1.0, moved, reach)
}

/// Whether every bone was under `share` of the limits of [`bone_calm`].
pub fn all_under(share: f32, moved: &[(f32, f32)], reach: &[f32]) -> bool {
    moved.iter().enumerate().all(|(i, &m)| bone_under(share, m, reach_of(reach, i)))
}

/// How long a ragdoll has been calm after a window of `window` seconds, `before` it: every
/// bone was `calm` over it ([`all_calm`]), or the ragdoll is going `nowhere`
/// ([`Past::going_nowhere`]), which counts for the whole of [`CALM_TIME`].
pub fn calm_for(before: f32, window: f32, calm: bool, nowhere: bool) -> f32 {
    let so_far = if calm { before + window } else { 0.0 };
    if nowhere { so_far.max(CALM_TIME) } else { so_far }
}

fn reach_of(reach: &[f32], i: usize) -> f32 {
    reach.get(i).copied().unwrap_or(f32::INFINITY)
}

/// The poses of a ragdoll's bones at the ends of its last windows, for
/// [`Past::going_nowhere`], newest first with the length of the window each ended.
#[derive(Debug, Clone, Default)]
pub struct Past(std::collections::VecDeque<(f32, Vec<Option<Iso>>)>);

impl Past {
    /// Forget them: it was shoved, or started again.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Its bones are at `now` after a window of `window` seconds: whether it is going
    /// nowhere ([`NOWHERE`]), its bones reaching `reach` as [`bone_calm`] takes it.
    pub fn going_nowhere(&mut self, now: &[Option<Iso>], window: f32, reach: &[f32]) -> bool {
        let near = |past: &[Option<Iso>]| net_motion(past, now, 1.0).iter().enumerate().all(|(i, &(d, turn))| d + 2.0 * (turn / 2.0).sin() * reach_of(reach, i).min(1e6) < NOWHERE);
        // From the newest back to the one `CALM_TIME` old: `age` is the pose's at hand.
        let (mut age, mut keep, mut stayed) = (window, 0, true);
        let mut nowhere = false;
        for (w, past) in &self.0 {
            keep += 1;
            stayed = stayed && past.len() == now.len() && near(past);
            if age >= CALM_TIME - 1e-3 {
                nowhere = stayed;
                break;
            }
            age += w;
        }
        self.0.truncate(keep);
        self.0.push_front((window, now.to_vec()));
        nowhere
    }
}

/// Per body, how fast its bone moved and turned on average between the poses `a` and `b`
/// taken `seconds` apart: game units per second and radians per second (0 for a body
/// missing from either).
pub fn net_motion(a: &[Option<Iso>], b: &[Option<Iso>], seconds: f32) -> Vec<(f32, f32)> {
    let t = seconds.max(1e-6);
    a.iter()
        .zip(b)
        .map(|(a, b)| {
            let (Some(a), Some(b)) = (a, b) else { return (0.0, 0.0) };
            let d = (0..3).map(|i| (a.translation[i] - b.translation[i]).powi(2)).sum::<f32>().sqrt();
            // The angle of the turn from a to b: trace(aᵀ b) = 1 + 2 cos θ.
            let trace: f32 = a.rotation.iter().zip(&b.rotation).map(|(x, y)| x * y).sum();
            let angle = ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos();
            (d / t, angle / t)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_bone_may_turn_faster_than_a_long_one() {
        assert!(bone_calm((0.5, 0.9), 5.0));
        assert!(!bone_calm((0.5, 0.9), 20.0));
        // Under both limits a bone is calm whatever its reach, as it was.
        assert!(bone_calm((11.9, 0.59), 100.0));
        // One that goes somewhere moves, however little it turns.
        assert!(!bone_calm((12.0, 0.0), 1.0));
        // Reach not known, or not a number: the spin's own limit.
        assert!(all_calm(&[(0.0, 0.59)], &[]) && !all_calm(&[(0.0, 0.7)], &[]));
        assert!(all_under(0.25, &[(0.1, 0.5)], &[4.0]) && !all_under(0.25, &[(0.1, 0.5)], &[8.0]));
        assert_eq!([calm_for(0.5, 0.25, true, false), calm_for(0.5, 0.25, false, false), calm_for(0.5, 0.25, false, true), calm_for(3.0, 0.25, true, true)], [0.75, 0.0, CALM_TIME, 3.25]);
        assert!(!bone_calm((0.0, 0.7), f32::NAN) && !bone_calm((f32::NAN, 0.0), 5.0));
    }

    /// Windows of a bone of reach 10 at `x` and turned `angle` about z: in which of them it
    /// is going nowhere.
    fn nowhere(poses: &[(f32, f32)]) -> Vec<bool> {
        let mut past = Past::default();
        let pose = |&(x, angle): &(f32, f32)| {
            let (s, c) = angle.sin_cos();
            vec![Some(Iso { translation: [x, 0.0, 0.0], rotation: [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0] })]
        };
        poses.iter().map(|p| past.going_nowhere(&pose(p), CALM_WINDOW, &[10.0])).collect()
    }

    #[test]
    fn a_shiver_goes_nowhere_and_a_drift_or_a_turn_does_not() {
        // Shaken 4 units and 0.3 radians (3 at its end) there and back each window, 16 units
        // a second: 1.5 s of it are six windows, from the first pose to the seventh.
        let shiver: Vec<(f32, f32)> = (0..8).map(|i| if i % 2 == 0 { (0.0, 0.0) } else { (4.0, 0.3) }).collect();
        assert_eq!(nowhere(&shiver), [false, false, false, false, false, false, true, true]);
        // Creeping on at 8 units a second, or turning on at 0.8 radians a second.
        assert!(!nowhere(&(0..20).map(|i| (2.0 * i as f32, 0.0)).collect::<Vec<_>>()).contains(&true));
        assert!(!nowhere(&(0..20).map(|i| (0.0, 0.2 * i as f32)).collect::<Vec<_>>()).contains(&true));
        // One jump, and it starts over.
        let mut jumped = vec![(0.0, 0.0); 7];
        jumped.extend([(9.0, 0.0); 7]);
        let n = nowhere(&jumped);
        assert!(n[6] && !n[7] && !n[12] && n[13], "{n:?}");
    }
}
