//! What `nvse_itr2` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// A temporary NIF effect at a position and normal in game space.
#[derive(Debug, Clone, PartialEq)]
pub struct TempParticleRequest {
    pub nif_path: String,
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub scale: f32,
    pub duration: f32,
}

/// A gesture an actor plays (Gesture), for the engine's head bone.
#[derive(Debug, Clone, PartialEq)]
pub struct Gesture {
    /// "nod", "shake" or "tilt".
    pub kind: String,
    /// Peak angle in degrees, total seconds, seconds a cycle.
    pub amplitude: f64,
    pub duration: f64,
    pub speed: f64,
    /// `Game::time` when it started.
    pub started: f64,
}

/// A ragdoll asked for (Ragdoll, RagdollLimb), for the engine's physics.
#[derive(Debug, Clone, PartialEq)]
pub struct RagdollAsk {
    pub actor: FormId,
    /// The limb, -1 the whole body.
    pub limb: i64,
    pub push: [f64; 3],
    pub spin: f64,
    pub duration: f64,
    pub flags: i64,
}

/// ITR's batch-2 state. The session keeps pending temporary particle requests.
/// Loading clears the remaining state.
#[derive(Debug, Clone, Default)]
pub struct Itr2State {
    /// AddDialogueTopicEntry's entries (prompt, id) for the dialogue menu now shown.
    pub topic_entries: Vec<(String, u32)>,
    /// SetDialogueTopicEntryAlpha's alphas by entry index, for the menu now shown.
    pub entry_alpha: BTreeMap<usize, i64>,
    /// SetDialogueTopicHidden's and SetDialogueTopicOrder's rules, by topic or info.
    pub hidden: Vec<FormId>,
    pub order: Vec<(FormId, i64)>,
    /// The dialogue menu's entries are being built (ITR:OnDialogueMenuBuild runs).
    pub building: bool,
    /// ForceCombatTarget's targets by actor.
    pub forced_targets: BTreeMap<FormId, FormId>,
    pub gestures: BTreeMap<FormId, Gesture>,
    /// ForceReload's actors, FakeImpact's (reference, weapon, material) and the ragdolls,
    /// for the engine to take.
    pub reloads: Vec<FormId>,
    pub impacts: Vec<(FormId, FormId, Option<u8>)>,
    pub ragdolls: Vec<RagdollAsk>,
    /// SetRaceAlt's races by reference (not saved [documented: "Not save baked"]).
    pub races: BTreeMap<FormId, FormId>,
    /// The barter menu's sale filter: the form list and whether it is a whitelist.
    pub barter_filter: Option<(FormId, bool)>,
    /// StartNewGame was called: the engine goes to a new game.
    pub start_new_game: bool,
    /// ToggleAllPrimitives: primitives and markers shown.
    pub primitives_shown: bool,
    /// Waiting for the live renderer to consume them.
    pub temp_particles: Vec<TempParticleRequest>,
}

impl Game<'_> {
    /// SetRaceAlt's race for a reference (`Game::actor_race` reads it first).
    pub fn itr_race(&self, r: FormId) -> Option<FormId> {
        self.other.itr2.races.get(&r).copied()
    }

    /// ForceCombatTarget's target while it is alive (`Game::combat_target_of`).
    pub fn itr_forced_target(&self, actor: FormId) -> Option<FormId> {
        self.other.itr2.forced_targets.get(&actor).copied().filter(|&t| !self.is_dead(t))
    }
}

impl Game<'_> {
    /// Drain the pending requests once the current world's renderer can consume them.
    pub fn take_temp_particle_requests(&mut self) -> Vec<TempParticleRequest> {
        std::mem::take(&mut self.other.itr2.temp_particles)
    }
}
