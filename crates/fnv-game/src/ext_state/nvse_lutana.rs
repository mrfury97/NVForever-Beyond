//! What `nvse_lutana` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::casino::CasinoDef;
use crate::challenges::ChallengeDef;
use fnv_sim::FormId;
use std::collections::HashMap;
use crate::crafting::RecipeDef;

/// What this batch's setters changed, for the session.
#[derive(Debug, Default)]
pub struct LutanaState {
    /// Batch 2's state: map markers, radio data, hotkey units (`nvse_lu2`).
    pub lu2: crate::ext_state::nvse_lu2::State,
    /// Whole copies of the records a setter changed, read by the getters (and by
    /// [`challenge`], [`casino`], [`recipe`]).
    pub challenges: HashMap<FormId, ChallengeDef>,
    pub casinos: HashMap<FormId, CasinoDef>,
    pub recipes: HashMap<FormId, RecipeDef>,
    /// SetServiceFlag's flags and LNSetAggroRadius's radius, by the actor record changed
    /// (`Game::services`, `Game::aggro_radius`).
    pub services: HashMap<FormId, u32>,
    pub aggro_radius: HashMap<FormId, u32>,
    /// SetRadius on a reference (its XRDS), read by `GetRadius` and
    /// `Game::radiation_markers_in`, and carried across same-run loads in `Game::Session`.
    pub ref_radius: HashMap<FormId, f32>,
    /// SetDefaultMessageTime's seconds.
    pub message_time: Option<f64>,
    /// SetRecipeRequiredSkillLevel's level and the level SetRecipeRequiredSkill keeps when
    /// it takes the skill away: the level stands apart from the skill [observed: lutana1
    /// rcpe.setskill.neg, rcpe.setlevel.noskill].
    pub recipe_levels: HashMap<FormId, u32>,
}
