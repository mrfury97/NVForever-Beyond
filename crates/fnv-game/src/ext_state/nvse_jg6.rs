//! What `nvse_jg6` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use fnv_sim::FormId;
use std::collections::HashMap;
use std::collections::HashSet;

/// The session's changes of this batch.
#[derive(Debug, Default)]
pub struct Jg6State {
    /// An actor value's base before the first SetActorValue on it, for UnsetAV.
    pub set_av_before: HashMap<(FormId, u16), f64>,
    /// SetLightingTemplateCell's cells, by lighting template.
    pub template_cells: HashMap<FormId, FormId>,
    /// SetRefActivationPromptOverride's prompts, by reference (read by
    /// [`activation_prompt`]).
    pub prompts: HashMap<FormId, String>,
    /// References whose primitive RemovePrimitive took away.
    pub removed_primitives: HashSet<FormId>,
    /// Every live mine not going off, the player's included (the engine's mines,
    /// `nvf-play` mines.rs); GetMineArmed's set leaves the player's out.
    pub armed_mines_all: HashSet<FormId>,
    /// Last exterior worldspace the player entered, retained indoors so `GetMoonPhase`
    /// keeps using that worldspace's active climate (`Game::player_entered`).
    pub last_exterior_world: Option<FormId>,
}
