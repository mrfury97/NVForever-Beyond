//! Combat (Layer 6, docs/design/combat.md). Headless: no engine, no physics world.
//!
//! - [`data`] (step C1): the combat content of the masters: weapons, ammo and its
//!   effects, projectiles, explosions, body parts, the effect forms weapons apply, and
//!   the chain a shot follows (weapon → ammo → projectile → explosion). Field meanings
//!   and sources: docs/spec-notes/combat-data.md.
//! - [`fx`]: the effect content of shots (sounds, shell casings, add-on nodes, impacts;
//!   docs/spec-notes/combat-rules.md §16).
//! - Step C2, the rules: [`tuning`] (game settings with documented defaults, and our own
//!   [`tuning::CombatTuning`]), [`damage`] (damage, criticals, armour, knockdown,
//!   knockback), [`spread`] (spread cone, bloom, recoil), [`attack`] (fire rate, magazine,
//!   reload), [`projectile`] (flight, melee swings, blasts against a [`projectile::CombatWorld`]
//!   the caller provides), [`shot`] (a trigger pull to projectiles). The rules are
//!   described in docs/spec-notes/combat-rules.md.
//! - [`melee`]: melee and unarmed swings: combos by the clips' `a:` keys, power attacks
//!   by the direction moved (docs/spec-notes/combat-rules.md §10).
//! - [`mine`]: mines' trigger radius, fuse and ticking (docs/spec-notes/combat-rules.md
//!   §11a).
//! - [`dismember`]: whether a hit severs or explodes the part it lands on
//!   (docs/spec-notes/dismemberment.md).
//! - [`body_weapon`]: which of a creature's body weapons it fights with at a distance
//!   (docs/design/combat-ai.md §19).
//! - [`condition`]: how weapons and armour wear and what a worn item is worth
//!   (docs/spec-notes/combat-rules.md §17).

pub mod attack;
pub mod body_weapon;
pub mod bullet_snap;
pub mod burst;
pub mod condition;
pub mod damage;
pub mod data;
pub mod dismember;
pub mod fx;
pub mod melee;
pub mod mine;
pub mod projectile;
pub mod projectile_overrides;
pub mod rng;
pub mod shot;
pub mod spread;
pub mod swim_melee;
pub mod tuning;
pub mod vats;
pub mod vec;

pub use data::{CombatForms, ShotChain};
pub use tuning::{CombatTuning, Rules};
