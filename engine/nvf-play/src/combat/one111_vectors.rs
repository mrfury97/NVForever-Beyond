//! One111's weapon stat vectors (`SetWeapAdditionalVectorValue`) where combat reads the
//! weapon's figures: a script's vector, read at the weapon's condition
//! (`fnv_game::Game::one111_weapon_stat`), stands in for the condition's own effect on the
//! stat; with no vector the record's figures and the condition rule stand
//! (docs/spec-notes/ext-one111.md §3.1) [hypothesis: the value is a multiplier, from the
//! page's example pairs (0.9; 1) and (0.5; 0.2) for damage].
//!
//! Only the inputs of the damage are changed (`fnv_combat::damage::hit` is the same
//! function with or without a vector).

use fnv_extender::traits::*;
use fnv_combat::data::WeaponStats;
use fnv_extender::nvse_one111::vector;
use fnv_sim::FormId;

/// The damage vector (type 0): at `condition` its value multiplies the weapon's damage in
/// place of the condition's damage penalty. Returns the condition the hit is to be dealt
/// at: `condition` with no vector, else whole (1), the vector's multiplier then carried in
/// the weapon's damage multiplier (`split_beam_mult`, which multiplies the base damage
/// only).
pub(crate) fn damage(game: Option<&fnv_game::Game<'_>>, weapon: FormId, condition: f32, w: &mut WeaponStats) -> f32 {
    let Some(m) = game.and_then(|g| g.one111_weapon_stat(weapon, vector::DAMAGE, condition)) else { return condition };
    w.split_beam_mult = Some(w.split_beam_mult.unwrap_or(1.0) * m.max(0.0));
    1.0
}

/// The projectile speed vector (type 6): the multiplier on a shot's speed at the weapon's
/// `condition`; `None` with no vector (or a non-positive value, which would stop the shot
/// [design]).
pub(crate) fn projectile_speed(game: Option<&fnv_game::Game<'_>>, weapon: FormId, condition: f32) -> Option<f32> {
    game.and_then(|g| g.one111_weapon_stat(weapon, vector::PROJECTILE_SPEED, condition)).filter(|m| *m > 0.0)
}
