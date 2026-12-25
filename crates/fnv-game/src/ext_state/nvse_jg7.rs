//! What `nvse_jg7` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use std::collections::BTreeSet;
use fnv_sim::FormId;
use std::collections::HashMap;

/// A cinematic text QueueCinematicText asked for [documented: QueueCinematicText].
#[derive(Debug, Clone, PartialEq)]
pub struct CinematicText {
    pub title: String,
    pub subtitle: String,
    pub sound: Option<String>,
    /// 0 append, 1 prepend, 2 clear the queue and show at once.
    pub priority: i64,
    /// 0 left, 1 centre, 2 right.
    pub justification: i64,
    pub title_font: Option<i64>,
    pub subtitle_font: Option<i64>,
}

/// An objective text QueueObjectiveText asked for [documented: QueueObjectiveText].
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectiveText {
    pub text: String,
    pub completed: bool,
    pub multiple: bool,
}

/// What the engine is asked to do once (taken with [`Game::take_jg7_requests`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// ExitGameAlt: back to the main menu without the credits.
    ExitToMainMenu,
    /// RollCredits.
    RollCredits,
    /// StopVATSCam.
    StopVatsCamera,
    /// SetCameraShake: multiplier, seconds.
    CameraShake(f64, f64),
    /// SetHUDShudderPower.
    HudShudder(f64),
}

/// The session's switches and settings of this batch.
#[derive(Debug, Default)]
pub struct Jg7State {
    /// ToggleLevelUpMenu 0 [documented: re-enabled when a save is loaded].
    pub level_up_menu_off: bool,
    /// DisableMenuArrowKeys.
    pub menu_arrow_keys_off: bool,
    /// SetYieldTimer: the seconds and the game time ([`Game::time`]) they were set at.
    pub yield_timer: Option<(f64, f64)>,
    /// SetViewmodelClipDistance (0: the default).
    pub viewmodel_clip: f64,
    /// SetNiLODLevel's global override; `None` reads -1, the default [observed:
    /// jg7 diagnostics, GetNiLODLevel -1 before any SetNiLODLevel].
    pub lod_level: Option<i64>,
    /// ToggleDisableSaves: the calling script's plugin (its lower-case name) that disabled
    /// saving. Every console, query and Script Runner call counts as one shared plugin,
    /// `CONSOLE_OR_RUNTIME` (#7229: those share one mod index
    /// [documented: "the console ... share one mod index"]).
    pub saves_disabled_by: BTreeSet<String>,
    /// SetUIUpdateSound: 1 quest failed, 2 quest added, 3 quest completed, 4 location
    /// discovered.
    pub ui_sounds: HashMap<i64, FormId>,
    /// SetCustomReputationChangeIcon: (reputation, tier 1-4) → icon path.
    pub reputation_icons: HashMap<(FormId, i64), String>,
    /// SetDisablePlayerControlsHUDVisibilityFlags' bitmask.
    pub dpc_hud_flags: Option<u32>,
    /// ToggleNthPipboyLight: the Stats, Items and Data button lights.
    pub pipboy_lights: [bool; 3],
    /// PushUIQuestToTop's quest.
    pub top_quest: Option<FormId>,
    /// HideItemBarterEx: (item, vendor) → the flag IsItemBarterHiddenEx reads (1 shown
    /// on the player's side, 2 on the vendor's, 3 hidden on both).
    pub barter_hidden: HashMap<(FormId, Option<FormId>), i64>,
    /// The texts queued for the HUD.
    pub cinematic: Vec<CinematicText>,
    pub objectives: Vec<ObjectiveText>,
    /// SetCustomMapMarkerIcon's paths, by map marker reference.
    pub marker_icons: HashMap<FormId, String>,
    pub requests: Vec<Request>,
}

impl Game<'_> {
    /// GetYieldTimer's value: what is left of a positive SetYieldTimer (down to 0), a
    /// negative one raw, 0 when never set (the `getyieldtimer` arm's notes).
    /// `Game::player_yields` refuses the yield while it is above 0 (#7066).
    pub fn yield_timer(&self) -> f64 {
        self.other.jg7.yield_timer.map_or(0.0, |(v, at)| if v < 0.0 { v } else { (v - (self.time - at)).max(0.0) })
    }

    /// Whether the level-up menu is enabled (`ToggleLevelUpMenu`, on by default) [documented].
    pub fn level_up_menu_enabled(&self) -> bool {
        !self.other.jg7.level_up_menu_off
    }
}
