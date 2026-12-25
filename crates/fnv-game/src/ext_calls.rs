//! The one place where the rules call up into the extender functions (#9648).
//!
//! The extender modules (`nvse*`, `ext_probes`) are in `fnv-extender`, the crate above this
//! one, which this crate cannot name. What they share with the rules is plain data in
//! [`crate::ext_state`] and the readers in [`crate::live_reads`]; what the rules call is a
//! function of [`ExtenderCalls`], which `fnv_extender::install` fills.
//!
//! That holds for the `Game` methods too: one that an extender module defines and the rules
//! need is in `ext_state` when it only reads or sets state, and in the table when it runs
//! scripts or raises events.

use crate::combat_style_session::RawCombatStyle;
use crate::data::{GameData, Response};
use crate::dialogue::Choice;
use crate::ext_state::{ext_probes::QueryStep, nvse_jg8::Ev, nvse_jip3::JgEvent, nvse_pp::{PpSession, PpState}};
use crate::functions::{camera::CameraView, Args, Ctx};
use crate::game::{Game, RunCtx};
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::ops::Deref;
use std::sync::OnceLock;

/// An extender function's answer; `None` when the name is not one of theirs.
pub type Answer = Option<Result<XVal, String>>;

/// The place on screen and depth of the point in the arguments, and whether it shows.
pub type LegacyWorldToScreen = fn(Option<&CameraView>, &[XVal]) -> ([f64; 3], bool);

/// What the rules ask of the extender functions.
pub struct ExtenderCalls {
    /// Any extender function by name (lower case).
    pub call: fn(&mut Game, &RunCtx, &str, Option<FormId>, &[XVal]) -> Answer,
    /// The families Code Mods may call by name (lower case), on the subject.
    pub gameplay_call: fn(&mut Game, &str, Option<FormId>, &[XVal]) -> Answer,
    /// Whether a command reads no placed actor's inventory source.
    pub keeps_actor_sources: fn(&str) -> bool,
    /// JGLegacyWorldToScreen's projection, and whether the point is on screen.
    pub legacy_world_to_screen: LegacyWorldToScreen,
    /// Before SetActorValue changes a value, for UnsetAV.
    pub note_set_av: fn(&mut Game, &Ctx, &Args),
    /// An InsertNode or AttachModel call, for JIPPPLN's runtime node lists.
    pub record_runtime_node: fn(&mut Game, FormId, bool, &str, f64),
    /// A combat style's traits and flags as the scripts left them.
    pub combat_style_snapshot: fn(&Game, FormId) -> RawCombatStyle,
    /// The console's GetINISetting: the lines it prints.
    pub ini_get: fn(&mut Game, &[XVal]) -> Vec<String>,
    /// The console's SetINISetting.
    pub ini_set: fn(&mut Game, &[XVal]),
    /// Starts GetTimePlayed's clock.
    pub mark_launch: fn(),
    /// Loads the ppNVSE devkit files into a new game's state.
    pub load_devkit: fn(&GameData, &mut PpState) -> usize,
    /// Runs one query step of an observe job.
    pub run_query_step: fn(&mut Game<'_>, &QueryStep) -> Map<String, Value>,
    /// A perk is gained or lost, with the ranks before and after.
    pub perk_event: fn(&mut Game<'_>, FormId, bool, u8, u8),
    /// An actor's value changes.
    pub av_event: fn(&mut Game<'_>, FormId, u16, f64, f64),
    /// A corner message comes up, with its icon and seconds.
    pub queue_corner_message: fn(&mut Game<'_>, &str, &str, f64),
    /// ITR's key taps and holds, each frame.
    pub itr_key_gestures: fn(&mut Game<'_>),
    /// The player is banned from a casino.
    pub itr_queue_casino_ban: fn(&mut Game<'_>, FormId),
    /// ITR's handlers of the dialogue menu; the choices they leave.
    pub itr_menu: fn(&mut Game<'_>, FormId, Vec<Choice>) -> Vec<Choice>,
    /// A JohnnyGuitar event: its handlers' filter keys and arguments.
    pub jg8_fire: fn(&mut Game<'_>, Ev, &[XVal], Vec<XVal>),
    /// An NPC's value changes, for JohnnyGuitar.
    pub jg8_actor_value: fn(&mut Game<'_>, FormId, u16, f64, f64),
    /// An NPC says a response.
    pub jg8_npc_response: fn(&mut Game<'_>, FormId, FormId, usize, &Response),
    /// The activation prompt comes up on a reference.
    pub jg8_crosshair: fn(&mut Game<'_>, FormId),
    /// The keyboard moves the selection in a menu.
    pub jg8_keyboard_selection: fn(&mut Game<'_>, f64),
    /// A JohnnyGuitar event on a form.
    pub jg_event: fn(&mut Game<'_>, JgEvent, Option<FormId>),
    /// Before an inventory item is used; whether it may be.
    pub pre_activate_inventory_item_alt: fn(&mut Game<'_>, FormId, FormId, i32, bool) -> bool,
    /// The view goes to first or third person.
    pub showoff_on_pov_change: fn(&mut Game<'_>, bool),
    /// An actor starts to draw their weapon.
    pub showoff_begin_unholster: fn(&mut Game<'_>, FormId),
    /// MessageBoxExAlt's callback once its box is answered, each frame.
    pub run_box_callback: fn(&mut Game<'_>),
    /// kNVSE's AnimGroupOverride folders, each frame.
    pub anim_folders_tick: fn(&mut Game<'_>),
    /// A quest starts or stops.
    pub quest_event: fn(&mut Game<'_>, FormId, bool),
    /// The corner message's end and the weapon changes due, each frame.
    pub hud_tick: fn(&mut Game<'_>),
    /// ITR's alert timers and watched tile values, each frame.
    pub itr_tick: fn(&mut Game<'_>),
    /// A cell is loaded: the references first seen, and those there before.
    pub jg8_loaded: fn(&mut Game<'_>, &[FormId], Option<BTreeSet<FormId>>),
    /// JIP LN's auxiliary timers, each frame.
    pub expire_aux_timers: fn(&mut Game<'_>),
    /// SetAnimCurrentTime's calls take effect, each frame.
    pub knvse_tick: fn(&mut Game<'_>),
    /// Lutana's cell enter and exit events, each frame.
    pub lu3_tick: fn(&mut Game<'_>),
    /// ppNVSE's handlers and instances are taken over after a load.
    pub pp_put_session: fn(&mut Game<'_>, PpSession),
    /// ppNVSE's loops, each frame.
    pub run_pp_loops: fn(&mut Game<'_>),
    /// An actor has drawn their weapon.
    pub showoff_on_weapon_unholster: fn(&mut Game<'_>, FormId),
    /// An actor fires a weapon; the number of handlers run.
    pub showoff_on_fire_weapon: fn(&mut Game<'_>, FormId, FormId, bool) -> usize,
    /// An objective is displayed.
    pub showoff_on_display_objective: fn(&mut Game<'_>, FormId, i32),
    /// An objective is completed.
    pub showoff_on_complete_objective: fn(&mut Game<'_>, FormId, i32),
    /// Before a script activates a reference; whether it may.
    pub pre_scripted_activation_allows: fn(&mut Game<'_>, FormId, FormId, bool) -> bool,
    /// An item is added to an inventory.
    pub showoff_on_add: fn(&mut Game<'_>, FormId, FormId, Option<FormId>),
    /// CacheUI's loops, tile scripts and typewriter animations, each frame.
    pub small_tick: fn(&mut Game<'_>),
    /// SUP's interpolations and bar values, each frame.
    pub sup7_tick: fn(&mut Game<'_>),
    /// The moon's fade, DeferRefUpdate3D and the queued console command, each frame.
    pub vheyes_tick: fn(&mut Game<'_>),
}

/// The extender functions the crate above gave, reached as `(EXTENDER.call)(..)`.
pub(crate) static EXTENDER: Extender = Extender(OnceLock::new());

pub(crate) struct Extender(OnceLock<&'static ExtenderCalls>);

/// Gives the rules the extender functions. Once is enough; a second call changes nothing.
pub fn install(calls: &'static ExtenderCalls) {
    let _ = EXTENDER.0.set(calls);
}

impl Deref for Extender {
    type Target = ExtenderCalls;

    /// Stops the program when nothing was installed: a game whose extender functions do
    /// nothing would look like one that works. The unit tests of this crate build the
    /// extender's files with it (lib.rs) and need no install.
    fn deref(&self) -> &ExtenderCalls {
        #[cfg(test)]
        let calls = self.0.get_or_init(|| &crate::install::CALLS);
        #[cfg(not(test))]
        let calls = self.0.get().expect(
            "the script extender functions are not installed: make the game with fnv_extender::new_game or restore, or call fnv_extender::install first",
        );
        calls
    }
}
