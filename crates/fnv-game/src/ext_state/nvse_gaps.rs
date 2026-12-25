//! The state `nvse_gaps` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use crate::game::RunCtx;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use std::collections::{BTreeMap, HashMap, HashSet};

/// This file's session state.
#[derive(Debug, Default)]
pub struct GapsState {
    /// SetCombatDisabled's actors.
    pub combat_disabled: HashSet<FormId>,
    /// The Pip-Boy light, and when a script turned it off: the light reads off from the
    /// next frame on [observed: gaps2, `TogglePipBoyLight 0` still reads 1 in its frame
    /// and 0 in the next; on reads 1 at once].
    pub pipboy_light: bool,
    pub light_off_at: Option<f64>,
    /// What a script's TogglePipBoyLight asked of the engine's light since the engine last
    /// took it ([`Game::sync_pipboy_light`], #7045).
    pub pipboy_light_asked: Option<bool>,
    /// SetRefName's names, by reference; GetName does not read them [observed: gaps4].
    pub ref_names: HashMap<FormId, String>,
    /// SetActorGravityMult's multipliers.
    pub gravity: HashMap<FormId, f64>,
    /// ToggleBipedSlotVisibility's hidden slots.
    pub hidden_slots: HashSet<u32>,
    /// References whose activation SetInteractionDisabled turned off.
    pub interaction_disabled: HashSet<FormId>,
    /// SetNthEffectBase's bases: (item, effect index).
    pub effect_bases: HashMap<(FormId, usize), FormId>,
    /// Actors whose special idle scripts stopped (StopIdle, ForceStopIdle), for the
    /// engine to take.
    pub idle_stops: Vec<FormId>,
    /// POV-scoped `ForceStopIdle` requests (`1` third-person, `2` first-person), for the
    /// engine to take without stopping the other player rig [documented: ForceStopIdle].
    pub idle_stop_pov: Vec<(FormId, crate::idles::IdlePov)>,
    /// The placed radio stations, from the engine; `None` until the engine sets them.
    pub radio_sites: Option<Vec<RadioSite>>,
    /// The armed mines of the loaded cells that someone other than the player put down,
    /// from the engine's mines at their last frame.
    pub armed_mines: HashSet<FormId>,
    /// Seconds each actor's body has been off the ground, from the engine's physics at
    /// the last step (absent on the ground).
    pub air_times: HashMap<FormId, f32>,
    /// The third JIP batch's state (`crate::nvse_jip3`).
    pub jip3: crate::ext_state::nvse_jip3::Jip3State,
    /// The fourth JIP batch's state (`crate::nvse_jip4`).
    pub jip4: crate::ext_state::nvse_jip4::Jip4State,
    /// The shots in flight, for the projectile functions (`crate::nvse_proj`).
    pub projs: crate::ext_state::nvse_proj::ProjState,
    /// The sounds scripts played, for the sound functions (`crate::nvse_sound`).
    pub sounds: crate::ext_state::nvse_sound::SoundState,
    /// PushObject's pushes, for the engine to take: (the reference, the push's origin,
    /// its force).
    pub pushes: Vec<(FormId, [f32; 3], f32)>,
    /// ToggleFirstPerson's and TogglePlayerSneaking's asks, for the engine to take.
    pub view_request: Option<bool>,
    pub sneak_request: Option<bool>,
    /// JohnnyGuitar's actor value change handlers: (the function, the code it waits for,
    /// whether it takes the values as they are rather than rounded: flag bit 0).
    pub av_handlers: Vec<(XVal, Option<u16>, bool)>,
    /// An actor value change handler runs: the changes it makes are not told again.
    pub av_telling: bool,
    /// SetMapMarkerName's names, by marker reference.
    pub marker_names: HashMap<FormId, String>,
    /// JohnnyGuitar's quest handlers: (on start, the function, the quest it waits for).
    pub quest_handlers: Vec<(bool, XVal, Option<FormId>)>,
    /// JohnnyGuitar's perk handlers: (on add, the function, the perk it waits for).
    pub perk_handlers: Vec<(bool, XVal, Option<FormId>)>,
    /// The angles GetAngle still reads after a SetAngle this frame: (reference, axis) ->
    /// degrees.
    pub angles_shown: HashMap<(FormId, usize), f64>,
    /// SetMapMarkerRep's reputations, by marker reference (`None`: cleared).
    pub marker_reputations: HashMap<FormId, Option<FormId>>,
    /// SetRecipeCategory's and SetRecipeSubcategory's forms: (recipe, sub).
    pub recipe_categories: HashMap<(FormId, bool), FormId>,
    /// The music type a script last asked for (PlayMusic), and whether the engine plays
    /// any music.
    pub music_type: Option<FormId>,
    pub music_any: bool,
    /// The player's always-run switch as the engine tells it, and SetAlwaysRun's ask.
    pub always_run: bool,
    pub always_run_request: Option<bool>,
    /// RunScriptSnippet's snippets waiting: (frames left, source, reference).
    pub snippets: Vec<(u32, String, FormId)>,
    /// ToggleItemUnique's unique weapon/armor base forms (excluded as repair-part sources).
    pub unique_items: HashSet<FormId>,
    /// Session weapon-sound overrides (`SetWeaponSound`, `SetPickupSound`/`SetPutdownSound`
    /// on `WEAP`, plus `TempCloneForm` snapshots): `(weapon, slot 0..14) -> Some(SOUN)` or
    /// `None` when cleared.
    pub weapon_sounds: HashMap<(FormId, u8), Option<FormId>>,
    /// Transient one-shot `ReloadEquippedModels` slot masks by actor (not saved) [design].
    pub equipped_model_reloads: BTreeMap<FormId, u32>,
}

/// A placed radio station, as the engine reads it.
#[derive(Debug, Clone)]
pub struct RadioSite {
    pub station: FormId,
    pub initially_disabled: bool,
    /// On the Pip-Boy's list (the station has no Non-Pipboy flag).
    pub on_pipboy: bool,
    pub broadcast: fnv_world::radio::Broadcast,
}

impl GapsState {
    pub fn queue_equipped_model_reload(&mut self, actor: FormId, mask: u32) {
        if mask == 0 {
            return;
        }
        let map = &mut self.equipped_model_reloads;
        if actor != FormId::PLAYER_REF && !map.contains_key(&actor) {
            let non_player = map.len().saturating_sub(usize::from(map.contains_key(&FormId::PLAYER_REF)));
            if non_player >= EQUIP_RELOAD_QUEUE_LIMIT {
                if let Some(evict) = map.keys().copied().find(|&id| id != FormId::PLAYER_REF) {
                    map.remove(&evict);
                }
            }
        }
        *map.entry(actor).or_insert(0) |= mask;
    }

    pub fn take_player_equipped_model_reload(&mut self) -> u32 {
        self.equipped_model_reloads.remove(&FormId::PLAYER_REF).unwrap_or(0)
    }

    pub fn take_npc_equipped_model_reloads(&mut self) -> BTreeMap<FormId, u32> {
        let player = self.equipped_model_reloads.remove(&FormId::PLAYER_REF);
        let npcs = std::mem::take(&mut self.equipped_model_reloads);
        if let Some(mask) = player {
            self.equipped_model_reloads.insert(FormId::PLAYER_REF, mask);
        }
        npcs
    }
}

/// Bound on queued non-player `ReloadEquippedModels` requests when no renderer drains them
/// [design].
pub const EQUIP_RELOAD_QUEUE_LIMIT: usize = 1024;

/// Run a snippet's lines on a reference, as the console runs a line; an error is logged.
pub fn run_snippet(g: &mut Game, src: &str, on: FormId) {
    if let Err(e) = g.run_source(src, RunCtx { self_ref: Some(on), ..Default::default() }) {
        tracing::warn!("RunScriptSnippet: {e}");
    }
}

impl Game<'_> {
    /// RunScriptSnippet's snippets whose delay has passed run (`Game::tick`).
    pub fn run_due_snippets(&mut self) {
        self.gaps.angles_shown.clear();
        if self.gaps.snippets.is_empty() {
            return;
        }
        for s in &mut self.gaps.snippets {
            s.0 = s.0.saturating_sub(1);
        }
        let (due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.gaps.snippets).into_iter().partition(|s| s.0 == 0);
        self.gaps.snippets = wait;
        for (_, src, on) in due {
            run_snippet(self, &src, on);
        }
    }
}
