//! One111's weapon stat vectors where combat reads the weapon (`one111_vectors`,
//! ext-one111.md §3.1): the damage vector (type 0) through `damage::hit`, the projectile
//! speed vector (type 6); with no vector the record and the condition rule stand.
use super::one111_vectors;
use crate::script::ScriptState;
use fnv_combat::damage::{self, Attacker, HitInput, HitPart, NoPerks, Target};
use fnv_combat::data::WeaponStats;
use fnv_combat::{CombatTuning, Rules};
use fnv_extender::nvse_one111::vector;
use fnv_sim::FormId;

const GUN: FormId = FormId(0x0000_6001);

fn gun() -> WeaponStats {
    WeaponStats { base_damage: 40, anim_type: Some("1 Hand Pistol".into()), ..WeaponStats::default() }
}

/// The hit's base damage (before perks and armour) with `w` at `condition`.
fn base(w: &WeaponStats, condition: f32) -> f32 {
    let h = HitInput { weapon: w, projectiles: 1, condition, ammo_effects: &[], part: HitPart::default(), power: 1.0 };
    damage::hit(&Rules::defaults(), &CombatTuning::default(), &h, &Attacker::default(), &Target::default(), &NoPerks, &NoPerks, 1.0).base
}

#[test]
fn no_vector_leaves_the_record_and_the_condition_rule() {
    let script = ScriptState::over_plugins(&[]);
    let game = script.rt.as_ref().map(|rt| &rt.game);
    let mut w = gun();
    for c in [1.0, 0.7, 0.3] {
        assert_eq!(one111_vectors::damage(game, GUN, c, &mut w), c);
        assert_eq!(w.split_beam_mult, None);
        assert_eq!(base(&w, c), base(&gun(), c));
    }
    // No game (no scripts) is the same.
    assert_eq!(one111_vectors::damage(None, GUN, 0.4, &mut w), 0.4);
    assert_eq!(one111_vectors::projectile_speed(game, GUN, 0.4), None);
    // The condition rule lowers a worn gun's damage without a vector.
    assert!(base(&gun(), 0.3) < base(&gun(), 1.0));
}

#[test]
fn the_damage_vector_stands_in_for_the_condition_penalty() {
    let mut script = ScriptState::over_plugins(&[]);
    let rt = script.rt.as_mut().unwrap();
    // The page's example pairs: 1 at 90 %, 0.2 at 50 % [documented: GetWeapAdditionalVectorValueScale].
    rt.game.one111.vectors.insert((GUN, vector::DAMAGE), vec![(0.5, 0.2), (0.9, 1.0)]);
    let game = Some(&rt.game);
    let whole = base(&gun(), 1.0);
    for (c, m) in [(1.0_f32, 1.0_f32), (0.9, 1.0), (0.7, 0.6), (0.5, 0.2), (0.1, 0.2)] {
        let mut w = gun();
        let at = one111_vectors::damage(game, GUN, c, &mut w);
        assert_eq!(at, 1.0, "the condition's own penalty is not applied as well");
        let got = base(&w, at);
        assert!((got - whole * m).abs() < 1e-3, "condition {c}: {got} against {}", whole * m);
    }
    // A split-beam multiplier already on the weapon is kept beside the vector's.
    let mut w = WeaponStats { split_beam_mult: Some(1.3), ..gun() };
    let at = one111_vectors::damage(game, GUN, 0.7, &mut w);
    assert!((base(&w, at) - whole * 1.3 * 0.6).abs() < 1e-3);
    // Another weapon has no vector.
    let mut other = gun();
    assert_eq!(one111_vectors::damage(game, FormId(0x0000_6002), 0.7, &mut other), 0.7);
    assert_eq!(other.split_beam_mult, None);
}

#[test]
fn other_types_do_not_change_the_damage() {
    let mut script = ScriptState::over_plugins(&[]);
    let rt = script.rt.as_mut().unwrap();
    for kind in [vector::VALUE, vector::MIN_SPREAD, vector::AFTER_ARMOUR_DAMAGE, vector::DT, vector::DR, vector::PROJECTILE_SPEED] {
        rt.game.one111.vectors.insert((GUN, kind), vec![(0.0, 3.0)]);
    }
    let mut w = gun();
    assert_eq!(one111_vectors::damage(Some(&rt.game), GUN, 0.6, &mut w), 0.6);
    assert_eq!(base(&w, 0.6), base(&gun(), 0.6));
}

#[test]
fn the_projectile_speed_vector_is_read_at_the_condition() {
    let mut script = ScriptState::over_plugins(&[]);
    let rt = script.rt.as_mut().unwrap();
    rt.game.one111.vectors.insert((GUN, vector::PROJECTILE_SPEED), vec![(0.0, 0.5), (1.0, 1.5)]);
    let game = Some(&rt.game);
    assert_eq!(one111_vectors::projectile_speed(game, GUN, 1.0), Some(1.5));
    assert!((one111_vectors::projectile_speed(game, GUN, 0.25).unwrap() - 0.75).abs() < 1e-6);
    // A vector of 0 would stop the shot: not applied.
    rt.game.one111.vectors.insert((GUN, vector::PROJECTILE_SPEED), vec![(0.0, 0.0)]);
    assert_eq!(one111_vectors::projectile_speed(Some(&rt.game), GUN, 0.5), None);
}
