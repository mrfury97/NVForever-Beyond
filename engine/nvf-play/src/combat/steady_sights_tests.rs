//! #6527: the held breath steadies a crippled arm's sway down a non-scoped gun's sights,
//! to the Hold Breath tweak's Held Breath Sway share, as it steadies a scope's.

use super::arm_sway_turn;
use crate::tweaks::{steadied, TweakSettings};

#[test]
fn a_held_breath_steadies_the_crippled_arm_sway_down_the_sights() {
    let t = TweakSettings::default();
    let (amp, period) = (3.0, 2.5);
    for i in 1..50 {
        let s = i as f32 * 0.137;
        let free = arm_sway_turn(amp * steadied(false, t.breath_sway), s, period);
        let held = arm_sway_turn(amp * steadied(true, t.breath_sway), s, period);
        assert_eq!(free, arm_sway_turn(amp, s, period), "not held: the sway is unchanged");
        for k in 0..2 {
            assert!((held[k] - free[k] * t.breath_sway).abs() < 1e-5, "{s} s: {held:?} is {} of {free:?}", t.breath_sway);
        }
    }
    let most = |share: f32| (0..400).map(|i| arm_sway_turn(amp * share, i as f32 * 0.01, period)[0].abs()).fold(0.0f32, f32::max);
    assert!(most(steadied(true, t.breath_sway)) < 0.25 * most(1.0), "held, the figure of eight is a fifth as wide");
}
