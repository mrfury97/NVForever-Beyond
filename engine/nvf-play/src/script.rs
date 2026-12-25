//! Layer 5 in the game (workstream 5D, docs/design/layer5-play.md): the `fnv-game`
//! runtime runs next to the simulation in `nvforever --play`.
//!
//! - [`ScriptState`] holds the `fnv_game::Game` (script instances, quests, dispatch).
//!   The Layer 4 world stays in [`SimState`]; for each script run it is swapped into the
//!   game and back ([`with_world`]), so every other part of the game keeps reading
//!   `SimState::world` as before.
//! - The script data (`fnv_game::GameData`: every unit decoded, quests, messages) is
//!   built on its own thread at the start; scripts start once it is ready and the player
//!   stands in the world. The new-game state starts every quest flagged "Start game
//!   enabled" (`Game::new_game`).
//! - Each frame (`PlaySet::Scripts`, after activation, before the menus): inventory
//!   changes made by the menus become OnAdd / OnEquip / OnUnequip / OnDrop; a new player
//!   cell loads cells (OnLoad); trigger volumes give OnTriggerEnter / OnTrigger /
//!   OnTriggerLeave ([`crate::script_trigger`]); then `Game::tick` with the frame's real
//!   time: quest scripts by their delay, then GameMode (or MenuMode while a menu or a
//!   message box is open) of the scripted references in loaded cells, then the dialogue
//!   lines being said.
//! - The trace events of the frame become engine effects
//!   ([`crate::script_events::effects`]): `RefChanged` for enabled / disabled / deleted
//!   references (and their enable children), `Travel` when a script moves the player or
//!   activates a door for them, `OpenContainer`, lines on screen, the text of message
//!   boxes and dialogue lines for the overlay ([`crate::script_hud`]).
//! - Menus and message boxes go through the runtime's API (scripts.md §7.2, §7.7): the
//!   container and inventory menus call [`engine_menu_opened`] / [`engine_menu_closed`]
//!   (`Game::open_menu` / `close_menu` with 1008 / 1002); a script's message box or
//!   character-creation menu stays open until the player closes it
//!   ([`ScriptState::answer`], keys in [`crate::script_hud`]); the player is held in
//!   `PlayState::Menu` meanwhile ([`hold_player`]). The engine no longer sets
//!   `Game::menu` itself.
//! - Activation by hand goes through [`activate_by_hand`] (called by `activate.rs`): a
//!   reference whose script has an OnActivate block runs it *instead of* the default
//!   action, which then runs only if the script calls `Activate` (`fnv_game`'s rule).
//! - Conversations (`crate::dialogue`, docs/design/dialogue-play.md): activating an actor
//!   whose default action is to talk starts one ([`Runtime::talk_after`]: by hand, from an
//!   OnActivate block's `Activate` and from any script's `Activate player`); scripts start
//!   them with StartConversation. The dialogue screen reads `Game::dialogue` and acts on
//!   it between ticks through [`Runtime::player_action`].
//! - `--new-game` ([`NewGame`]): the opening starts as the New Game menu starts it (VCG00
//!   at stage 0, or the INI's `sCharGenQuest`, [`Runtime::start_opening`],
//!   `crate::game_start`); the player starts at
//!   `VCG01PlayerStartMarkerREF` ([`new_game_start`]).
//! - `DisablePlayerControls` / `EnablePlayerControls` hold the player: after each frame's
//!   scripts the runtime's seven flags go to `control::ControlLocks` ([`sync_locks`]),
//!   which the input, activation, the HUD and the inventory key obey
//!   (docs/spec-notes/controls.md §5).
//!
//! Switches and test aids (environment):
//! - `NVF_PLAY_SCRIPTS=0` turns scripts off (Layer 4 play as before).
//! - `NVF_PLAY_SCRIPT_TRACE=<path>` writes the trace events as JSON lines (one
//!   `fnv.script.trace/1` event per line, with `t` = seconds since scripts started and `gt`
//!   = the runtime's game time, `Game::time`), the test aids (`aid`), the player's
//!   answers to menus (`menu_answer`) and the control groups scripts have off whenever
//!   they change (`controls`), and a `final` line at exit (quests touched, unhandled and
//!   stubbed calls, tick times).
//! - `NVF_PLAY_SCRIPT_FUNCTIONS=<functions.json>` overrides the function catalogue
//!   (default: the one built into the program, `schemas/script/functions.json` as the
//!   build found it; an override that differs from it is used and warned about in the
//!   log, [`function_catalogue`]).
//! - `NVF_PLAY_TEST_SCRIPT=<when>:<op>[,...]`: stand-ins for Layer 6 and the player
//!   ([`crate::script_events::ScriptAid`]; `<when>` is seconds after the start, or
//!   `<seconds>@<quest>=<stage>`, seconds after the stage was first seen done; when the
//!   scripts first run after the first timed step's time, the timed steps all come that
//!   much later, [`script_events::delay_late_aids`]; with `NVF_PLAY_AIDS_FROM_SCRIPTS=1`
//!   the seconds are on the world aids' clock, [`crate::pause::WorldAidClock`]):
//!   `start:<quest>`, `stop:<quest>`, `stage:<quest>:<n>`, `objective:<quest>:<n>`,
//!   `objective_done:<quest>:<n>`, `info:<INFO>[:<speaker>]`, `button:<n>`, `close`,
//!   `message:<MESG>`, `menu:<code>`,
//!   `var:<form>:<variable>:<value>`, `walk:<reference>`, `activate:<reference>`,
//!   `enable:<reference>`, `combat:<actor>:<target>`, `moveto:<reference>:<marker>[:x:y:z]`,
//!   `say_to:<speaker>:<target>:<topic>[:<noTargetLookFlag>]`.
//! - `NVF_PLAY_TEST_SCRIPT_MENUS=<seconds>|off`: every menu or message box a script opens
//!   is closed (OK / Done, button 0) after it has been on screen that long. Unattended
//!   runs (any `NVF_PLAY_TEST_*` variable, or `--auto-walk`) default to
//!   [`UNATTENDED_MENU_SECONDS`], so a check that does not answer the boxes is not held by
//!   them [decision]; other runs to off.
//! - `nvforever --play --no-messages` ([`NoMessages`]): a message box that asks nothing
//!   (an OK button only, or none) is answered with OK: one a script shows never opens
//!   (`fnv_game::GameConfig::answer_ok_boxes`, so game time does not stop for it), one
//!   the engine shows closes as soon as it is on screen; a box with two or more buttons
//!   stays for the player [decision: the flag never chooses an answer].

use fnv_extender::traits::*;
use crate::activate::outcome::{self, Destination, Effect};
use crate::control::ControlLocks;
use crate::menu::model::Mode;
use crate::menu::ActiveMenu;
use crate::phys::PhysState;
use crate::player::Player;
use crate::script_events::{self, Capsule, EffectCtx, InvView, ScriptAid, ScriptEffect, TimedAid};
use crate::script_hud::ScriptHud;
use crate::sim::SimState;
use crate::loading::TravelRequest;
use crate::{ItemUsed, Location, OpenContainer, PlayData, PlaySet, PlayState, PlayWorld, RefChanged, Travel};
use bevy::prelude::*;
use fnv_game::game::{event, menus, ActMode};
use fnv_game::script_runner::Moment;
use fnv_game::trace::{Event, EventKind};
use fnv_game::{Game, GameConfig, GameData, InstKey};
use fnv_script::vm::{ArgValue, Value};
use fnv_script::FunctionTable;
use fnv_sim::world::{ActivateOpts, Activation, Outcome};
use crate::game_start::GameStart;
use fnv_sim::{FormId, RefTable, World};
use fnv_world::WorldIndex;
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;
use std::time::Instant;

/// Game frames after which a new game's or a load's Script Runner files stop waiting for
/// the player's first-person model whose load state never settled (#4491, #7900). A
/// watchdog only: the wait ends when the model is told or the engine says it will not
/// come ([`files_wait`]), which takes the same course on a slow machine and a fast one;
/// this is for a run whose body is never built at all, and it warns [design: about a
/// minute at 60 FPS, far past any measured load].
const FILES_WATCHDOG_FRAMES: u32 = 3600;

/// What a new game's or a load's Script Runner files do this frame ([`files_wait`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilesWait {
    /// The player's first-person model is still loading.
    Wait,
    /// Run them: the model is in place, or this run has no separate player models.
    Run,
    /// Run them without the model, for this reason (logged and counted).
    RunWithout(&'static str),
}

/// Whether the Script Runner files wait on: on the model's load state, not on a count of
/// frames, so a slow asset load and a fast one run them with the same player (#7900).
/// `separate`: the engine draws separate player models; `waited`: frames waited so far.
fn files_wait(separate: bool, state: fnv_game::nif_blocks::ModelState, waited: u32) -> FilesWait {
    use fnv_game::nif_blocks::ModelState;
    if !separate {
        return FilesWait::Run;
    }
    match state {
        ModelState::Told => FilesWait::Run,
        ModelState::Missing => FilesWait::RunWithout("the engine built no first-person model for it"),
        ModelState::Loading if waited >= FILES_WATCHDOG_FRAMES => FilesWait::RunWithout("its first-person model was still loading when the watchdog's frames ran out"),
        ModelState::Loading => FilesWait::Wait,
    }
}

/// MenuMode code while a message box is open (`fnv_game::game::menus::MESSAGE`): shipped
/// scripts read the chosen button in `Begin MenuMode 1001` blocks [observed: FalloutNV
/// SCPT 0x00105236, the Goodsprings chemistry set] as well as in GameMode (SCPT
/// 0x0011F291).
pub const MENU_MESSAGE: u16 = menus::MESSAGE;

#[cfg(test)]
mod pipboy_message_tests;
/// The SayTo function's opcode [observed: schemas/script/functions.json].
const SAY_TO: u16 = 0x1034;
/// `MoveTo` [observed: schemas/script/functions.json, 0x109E].
const MOVE_TO: u16 = 0x109E;
/// `PlayGroup` [observed: activators.md §5].
const PLAY_GROUP: u16 = 0x1013;
/// The container menu [documented: GECK wiki MenuMode, as used in
/// docs/spec-notes/xnvse-capture.md and simulation.md captures].
pub const MENU_CONTAINER: u16 = 1008;
/// The inventory menu, the Pip-Boy (`menus::INVENTORY`, documented). While the Pip-Boy is
/// up its page's code is reported instead (`crate::pipboy`: STATS 1003, ITEMS 1002, DATA
/// 1023, the repair list 1035), `MenuMode 1` for any of them.
pub const MENU_INVENTORY: u16 = menus::INVENTORY;

/// The Sleep / Wait menu (`crate::wait`) [observed: `Begin MenuMode 1012` blocks of six
/// FalloutNV.esm scripts, one commented as the rest menu; docs/spec-notes/wait-menu.md
/// §5].
pub const MENU_SLEEP_WAIT: u16 = 1012;

/// The barter menu (`crate::menu`), which scripts open with ShowBarterMenu
/// (`fnv_game::game::menus::BARTER`).
pub const MENU_BARTER: u16 = menus::BARTER;

/// The MenuMode code of an engine menu.
pub fn menu_code(mode: Mode) -> u16 {
    match mode {
        Mode::Container(_) => MENU_CONTAINER,
        Mode::Inventory => MENU_INVENTORY,
        Mode::Barter(_) => MENU_BARTER,
    }
}

/// A menu the scripts opened (a message box, a character-creation menu), as opposed to
/// the engine's container, inventory, barter, wait, recipe, roulette and slot machine menus: the script overlay shows it
/// and the player closes it there.
pub fn is_script_menu(code: u16) -> bool {
    code != MENU_CONTAINER
        && !menus::is_pipboy(code)
        && code != MENU_SLEEP_WAIT
        && code != MENU_BARTER
        && code != crate::terminal::MENU_HACKING
        && code != crate::terminal::MENU_TERMINAL
        && code != crate::lockpick::MENU_LOCKPICK
        && code != crate::blackjack::MENU_BLACKJACK
        && code != crate::caravan::MENU_CARAVAN
        && code != fnv_game::crafting::RECIPE_MENU
        && code != fnv_game::repair::REPAIR_SERVICES_MENU
        && code != crate::roulette::MENU_ROULETTE
        && code != crate::slots::MENU_SLOTS
        && code != fnv_game::companion_wheel::MENU_CODE
}

/// Default of `NVF_PLAY_TEST_SCRIPT_MENUS` in unattended runs, seconds.
pub const UNATTENDED_MENU_SECONDS: f32 = 0.25;

/// The game's periodic package choice, seconds [documented: GECK wiki; packages.md §3].
pub const PACKAGE_INTERVAL: f64 = 10.0;

/// `nvforever --play --no-messages`: message boxes that ask nothing are answered at once;
/// scripts' never open (inserted before the play plugin).
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct NoMessages;

/// `nvforever --play --new-game`: the game starts as a new game does (inserted before
/// the play plugin).
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct NewGame;

/// Launch clock components applied after the New Game quest's opening script.
#[derive(Resource, Clone, Copy)]
pub struct NewGameClock {
    pub hour: Option<f32>,
    pub days_passed: Option<f32>,
}

impl NewGameClock {
    fn apply(self, game: &mut Game<'_>) {
        let hour = self.hour.map(|hour| hour.rem_euclid(24.0));
        let calendar = [(fnv_sim::clock::GAME_HOUR, hour), (fnv_sim::clock::GAME_DAYS_PASSED, self.days_passed)];
        for (name, value) in calendar.into_iter().filter_map(|(name, value)| value.map(|value| (name, value))) {
            if let Some((id, _)) = game.world.forms.global_by_edid(name) {
                if let Err(err) = game.set_global_by_script(id, value) {
                    warn!("new game clock: {name}: {err}");
                }
            }
        }
    }
}

/// The interior a new game starts in: VCG00 stage 0 moves the player to
/// `VCG01PlayerStartMarkerREF` [observed in the masters], which the new-game save `nvfnew`
/// has in Doc Mitchell's house, cell 0x00103DF9 [observed: layer5-captures.md §10.2].
pub const NEW_GAME_CELL: &str = "GSDocMitchellHouse";

/// Where `--new-game` puts the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewGameStart {
    pub interior: u32,
    pub feet: [f32; 3],
    pub heading_deg: f32,
}

/// The new game's start: the marker the opening moves the player to
/// (`fnv_game::runner::NEW_GAME_START`) in [`NEW_GAME_CELL`].
pub fn new_game_start(lo: &fnv_esm::LoadOrder, schema: &fnv_esm::Schema, index: &WorldIndex) -> Result<NewGameStart, String> {
    let cell = index.cell_by_name(NEW_GAME_CELL).filter(|c| c.world.is_none()).ok_or_else(|| format!("no interior cell {NEW_GAME_CELL}"))?;
    for &r in &cell.refs {
        let Some((pi, rec)) = fnv_world::fields::winner(lo, r) else { continue };
        let Ok(f) = fnv_world::fields::Fields::new(rec, pi, schema) else { continue };
        if f.string(b"EDID").is_some_and(|e| e.eq_ignore_ascii_case(fnv_game::runner::NEW_GAME_START)) {
            let p = fnv_world::placed::placement(lo, schema, r).ok_or_else(|| format!("{r:08X}: no placement"))?;
            return Ok(NewGameStart { interior: cell.form_id, feet: p.position, heading_deg: outcome::heading_deg(p.rotation) });
        }
    }
    Err(format!("no {} in {NEW_GAME_CELL}", fnv_game::runner::NEW_GAME_START))
}

/// The function catalogue scripts run with (its JSON and its table): the one built into
/// the program (`fnv_script::table::FUNCTIONS_JSON`), or the file `NVF_PLAY_SCRIPT_FUNCTIONS`
/// names as an explicit override, compared with the built-in one. The log says which,
/// and warns when an override differs from the build's (#7897). Also read by the
/// residents' AI (nvforever `residents.rs`).
pub fn function_catalogue() -> Result<(serde_json::Value, FunctionTable), String> {
    let path = std::env::var_os("NVF_PLAY_SCRIPT_FUNCTIONS").filter(|p| !p.is_empty()).map(PathBuf::from);
    let (text, source) = fnv_script::table::function_catalogue(path.as_deref()).map_err(|e| e.to_string())?;
    match source {
        fnv_script::table::CatalogueSource::File { same: false, .. } => warn!("{}", source.describe()),
        _ => info!("{}", source.describe()),
    }
    let label = path.map_or_else(|| "built-in functions.json".to_string(), |p| p.display().to_string());
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{label}: {e}"))?;
    let table = FunctionTable::from_json(&text, fnv_script::table::ENCODINGS_JSON).map_err(|e| format!("{label}: {e}"))?;
    Ok((json, table))
}

type Loaded = Result<(&'static GameData, f64), String>;

/// The Layer 5 runtime of the game being played.
#[derive(Resource)]
pub struct ScriptState {
    loader: Option<Mutex<Receiver<Loaded>>>,
    pub rt: Option<Runtime>,
    /// Why scripts are not running (switched off, data failed), for the log.
    pub off: Option<String>,
    trace: Option<TraceLog>,
    aids: Vec<TimedAid>,
    /// The timed aids were looked at in a frame the scripts ran
    /// ([`script_events::delay_late_aids`] then).
    aids_started: bool,
    /// Gated aids: when each (quest, stage) was first seen done (seconds since start).
    gates: HashMap<(String, i32), f32>,
    /// `NVF_PLAY_TEST_SCRIPT_MENUS`: close a script's menu after this many seconds.
    auto_close: Option<f32>,
    /// `--no-messages`: close a message box without a choice at once.
    no_messages: bool,
    /// The script menu on screen (code, front box) and since when (seconds).
    on_screen: Option<(u16, Option<FormId>, f32)>,
    /// `walk:` test aids due: where to put the player's feet.
    walks: Vec<(String, [f32; 3])>,
    new_game: bool,
    /// What a new game starts with (`crate::game_start`, the INI's `[General]`).
    start: GameStart,
    /// Aid items the player used that the runtime has not taken yet (used before the
    /// scripts were ready, or under a loading screen or the pause menu).
    used: Vec<(FormId, Option<u16>)>,
    /// Console lines for the next script frame (`crate::console`).
    pub console: Vec<crate::console::ConsoleCall>,
    /// What the script frame answered to them.
    pub console_out: Vec<crate::console::ConsoleReply>,
    /// Test aid `NVF_PLAY_TEST_QUERIES`: the extender lab's query job (`crate::query_job`).
    pub query_job: Option<crate::query_job::QueryJob>,
    /// Test aid `NVF_PLAY_TEST_OBSERVE`: an AI observer session job (`crate::observe_job`).
    pub observe_job: Option<crate::observe_job::ObserveJob>,
    /// A save to restore when the runtime is made (`crate::save`, nvforever `--load`).
    pending_game: Option<PendingGame>,
    /// The runtime is not made (nor the save put back) while this is set: a load while
    /// playing holds it until the old run has ended (nvforever `handoff`; owner
    /// 2026-11-01, #1357, #1651).
    pub held: bool,
    /// Test aid `NVF_PLAY_TEST_MOD_LOG` (`crate::mod_log`): how the mods loaded and what
    /// their scripts met, in the log; none when the aid is off.
    pub mod_log: Option<crate::mod_log::ModLog>,
    /// Host renders separate 1st/3rd-person player scene trees (`nvforever::nif_mirror`):
    /// applied to every `Runtime` created or restored by `run_scripts` before
    /// `Moment::Restart`, `files_wait` (#7900), and `Moment::Load` run [design].
    separate_player_models: bool,
    /// Which script errors the log has said (`crate::script_error_log`, #9619).
    error_log: crate::script_error_log::ScriptErrorLog,
}

/// A save's game snapshot for the runtime to restore when it is made (`crate::save`).
#[derive(Resource)]
pub(crate) struct PendingGame(pub Box<fnv_game::game::GameSnapshot>, pub PathBuf, pub crate::codemods::Saved);

impl ScriptState {
    /// The scripts are being loaded: not running yet, and not switched off.
    pub fn loading(&self) -> bool {
        self.rt.is_none() && self.off.is_none()
    }

    /// A save is waiting to be restored into the runtime.
    pub fn pending_game_waiting(&self) -> bool {
        self.pending_game.is_some()
    }

    /// Start the usual load path again with a fresh runtime and the already decoded plugins.
    pub(crate) fn queue_pilot_reload(&mut self, pending: PendingGame) -> Result<(), String> {
        let data = self.rt.as_ref().ok_or("the script runtime is unavailable")?.game.data;
        let (tx, rx) = mpsc::channel();
        tx.send(Ok((data, 0.0))).map_err(|e| e.to_string())?;
        self.rt = None;
        self.loader = Some(Mutex::new(rx));
        self.pending_game = Some(pending);
        self.new_game = false;
        self.aids_started = false;
        self.gates.clear();
        self.on_screen = None;
        self.walks.clear();
        self.used.clear();
        self.console.clear();
        self.console_out.clear();
        self.mod_log = None;
        Ok(())
    }

    /// Whether any startup hooks or files still need to run, including files waiting for the model.
    pub(crate) fn startup_hooks_pending(&self) -> bool {
        self.rt.as_ref().is_some_and(|rt| {
            !rt.came_through || rt.loaded_pending.is_some() || rt.load_files || rt.new_game_files
        })
    }

    #[cfg(test)]
    pub(crate) fn settle_startup_for_test(&mut self) {
        settle_startup(self.rt.as_mut().unwrap());
    }

    /// Whether one-shot startup/load script hooks (`start_menu_frames`, `LoadGame` /
    /// `PostLoadGame`, `observe_inventory`, `Moment::Load` / `Moment::NewGame`) are still
    /// runnable under the loading screen's settle cover. Model-dependent files that
    /// cannot run yet wait on uncovered gameplay frames [design: covered startup pre-tick].
    pub(crate) fn needs_settle_prewarm(&self) -> bool {
        self.rt.as_ref().is_some_and(|rt| {
            !rt.came_through || rt.loaded_pending.is_some()
                || ((rt.load_files || rt.new_game_files) && start_files_model_ready(rt))
        })
    }

    /// A script message box owns pause/main-menu input through its answer frame.
    pub fn pause_message_has_input(&self) -> bool {
        self.rt.as_ref().is_some_and(Runtime::pause_message_has_input)
    }

    /// Record that the host renders separate 1st/3rd-person player scene trees
    /// (`nvforever::nif_mirror`), applying it immediately to any active runtime and to
    /// every runtime created later in `run_scripts` before `files_wait` (#7900) and
    /// `Moment::Load` run [design].
    pub fn set_separate_player_models(&mut self) {
        self.separate_player_models = true;
        if let Some(rt) = self.rt.as_mut() {
            rt.game.scene.use_separate_player_models();
        }
    }

    /// Whether the host has enabled separate 1st/3rd-person player scene trees on this
    /// `ScriptState` [design].
    pub fn separate_player_models_enabled(&self) -> bool {
        self.separate_player_models
    }

    /// Construct a fresh [`Runtime`] inheriting the host flags recorded on `ScriptState`
    /// with opt-in Native MCM disabled (default) [design].
    #[cfg(test)]
    pub(crate) fn init_runtime(
        &self,
        data: &'static GameData,
        sim: &mut SimState,
        packages: bool,
        tweaks: Option<&fnv_game::tweaks::Tweaks>,
        fast_silent: bool,
    ) -> Runtime {
        self.init_runtime_with_native_mcm(data, sim, packages, tweaks, fast_silent, false)
    }

    /// Construct a fresh [`Runtime`] propagating the single authoritative opt-in
    /// `native_mcm` gate into [`GameConfig::native_mcm`] before `Game::new` [design].
    pub(crate) fn init_runtime_with_native_mcm(
        &self,
        data: &'static GameData,
        sim: &mut SimState,
        packages: bool,
        tweaks: Option<&fnv_game::tweaks::Tweaks>,
        fast_silent: bool,
        native_mcm: bool,
    ) -> Runtime {
        let mut rt = Runtime::new_with_native_mcm(data, sim, self.new_game, packages, tweaks, native_mcm);
        if self.separate_player_models {
            rt.game.scene.use_separate_player_models();
        }
        // A save loaded later keeps the game's configuration (`Runtime::restore_save`).
        rt.game.cfg.answer_ok_boxes = self.no_messages;
        rt.game.cfg.fast_silent_voice = fast_silent;
        rt.start = self.start.clone();
        rt
    }
}

/// Monotonic runtime instance counter so UI services can detect runtime replacement
/// across new-game and load transitions [design].
static NEXT_RUNTIME_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_runtime_id() -> u64 {
    NEXT_RUNTIME_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The running game and what the engine side remembers between frames.
pub struct Runtime {
    pub game: Game<'static>,
    /// Monotonic identifier unique to this `Runtime` instance [design].
    pub(crate) runtime_id: u64,
    pub(crate) codemods: Option<Box<crate::codemods::Session>>,
    /// The cell last handed to `Game::player_entered`.
    player_cell: Option<FormId>,
    /// The player's inventory after the last script run (changes since are the menus').
    inventory: InvView,
    /// The newest created reference seen (a newer one of a removed item is a drop).
    created_seen: Option<FormId>,
    /// References seen marked for delete (MarkForDelete has no trace event).
    marked: BTreeSet<FormId>,
    /// Indices into `game.events` whose effects the caller applied (activation by hand).
    skip: BTreeSet<usize>,
    /// The player answered the open script menu: it closes after this frame's tick (so a
    /// `MenuMode 1001` block still runs once with the button pressed). The menu and the
    /// box that was in front.
    closing: Option<(u16, Option<fnv_game::game::BoxIdentity>)>,
    /// A pause/main-menu message box owned this frame's inputs, even if its answer closed it.
    pause_message_input: bool,
    /// The game in place is a save's, not a new game's: its clock is the save's (the
    /// residents leave it alone, `Core::prepare` in `nvforever::residents`). A restore that
    /// fails installs no runtime ([`run_scripts`]), so `false` is always a new game.
    pub restored_from_save: bool,
    /// Monotonic counter incremented only after a save restore commits (failed loads leave
    /// this unchanged), so engine UI services can separate committed session epochs from
    /// transient loading gates [design: docs/spec-notes/local-map-ui-service.md].
    pub(crate) session_epoch: u64,
    /// `--new-game`: the opening starts on the first frame scripts run.
    opening_pending: bool,
    /// A run without a save: the Script Runner's new-game files (`gn_`, `ln_`) run on the
    /// first frame scripts run, when the new game begins, not when the runtime is made:
    /// behind the main menu no game has begun yet, and Continue or Load there starts
    /// another run that never runs them (#1548) [hypothesis: the original runs them when
    /// a new game starts, docs/spec-notes/ext-script-runner.md §2].
    new_game_files: bool,
    /// Frames the new game's files have waited for the player's models.
    new_game_files_waited: u32,
    /// A save's Script Runner files (`Moment::Load`) wait for the player's models too.
    load_files: bool,
    /// The identity of the pending wake tracked by `Game::wake_talk`.
    wake_talk_request: Option<WakeTalkId>,
    /// The request and the conversation it actually opened, for the original caller.
    wake_talk_opened: Option<(WakeTalkId, u32)>,
    /// The quest the opening starts (`crate::game_start`).
    start: GameStart,
    /// The corner message of a New Game whose `sCharGenQuest` named no quest of the load
    /// order (#3229), taken by `crate::game_start::notice`.
    pub opening_notice: Option<String>,
    /// Where the player was last frame, and frames left whose time does not count (a
    /// door's loading screen).
    location: Option<Location>,
    frozen_frames: u32,
    /// The start menu's MenuMode 1013 frames have run before the first GameMode frame
    /// (`Game::came_through_start_menu`).
    came_through: bool,
    /// The start menu's frames ran before the save was read (a run that begins in a save,
    /// issue #2944): the first frame does not run them again.
    start_frames_before_load: bool,
    /// A save restored before the start menu's frames: its LoadGame and PostLoadGame
    /// events, and the Script Runner's load files, wait for the end of those frames.
    loaded_pending: Option<std::path::PathBuf>,
    pub triggers: crate::script_trigger::Triggers,
    /// Enable parent → references that follow it.
    children: HashMap<FormId, Vec<FormId>>,
    started: Instant,
    /// The scripts have run a frame (`Game::tick`). Under the start's loading screen the
    /// runtime is made but holds its first frame, so OnLoad has not run and the state
    /// read from it is the stored one, not yet the scripts' (`crate::loading`).
    pub ticked: bool,
    pub stats: TickStats,
    /// What the player's aid items did (`crate::aid`).
    pub aid: crate::aid::AidStats,
    /// The perks' choice list answered with the default action: the target is activated
    /// again as E does (`crate::activate`), without the list (`fnv_game::activate_choices`).
    pub activate_again: Option<FormId>,
    choices_passed: Option<FormId>,
    /// The button picked in the perks' choice list, taken in the next tick (its script
    /// needs the world).
    activate_pick: Option<usize>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TickStats {
    pub frames: u64,
    pub total_ms: f64,
    pub worst_ms: f64,
    pub events: u64,
}

impl ScriptState {
    fn new(d: PlayData, refs: &'static RefTable, new_game: bool, unattended: bool, no_messages: bool) -> ScriptState {
        let off = match std::env::var("NVF_PLAY_SCRIPTS").as_deref() {
            Ok("0") | Ok("off") | Ok("false") => Some("NVF_PLAY_SCRIPTS=0".to_string()),
            _ => None,
        };
        let aids = match std::env::var("NVF_PLAY_TEST_SCRIPT") {
            Ok(v) => match script_events::parse_aids(&v) {
                Ok(a) => a,
                Err(e) => {
                    warn!("NVF_PLAY_TEST_SCRIPT: {e}");
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        let auto_close = match std::env::var("NVF_PLAY_TEST_SCRIPT_MENUS").as_deref() {
            Ok("off") | Ok("false") => None,
            Ok(v) => match v.trim().parse::<f32>() {
                Ok(s) if s >= 0.0 => Some(s),
                _ => {
                    warn!("NVF_PLAY_TEST_SCRIPT_MENUS={v}: expected seconds or off");
                    None
                }
            },
            Err(_) => (unattended || d.auto_walk > 0.0).then_some(UNATTENDED_MENU_SECONDS),
        };
        if let Some(s) = auto_close {
            info!("test aid: menus and message boxes that scripts open close themselves after {s} s");
        }
        if no_messages {
            info!("--no-messages: message boxes without a choice close at once; scripts' never open");
        }
        let trace = std::env::var_os("NVF_PLAY_SCRIPT_TRACE").map(PathBuf::from).and_then(|p| match TraceLog::create(&p) {
            Ok(t) => {
                info!("script trace: {} (process {})", t.path.display(), std::process::id());
                Some(t)
            },
            Err(e) => {
                warn!("NVF_PLAY_SCRIPT_TRACE {}: {e}", p.display());
                None
            }
        });
        // A benchmark's play mode (#5421) reads nothing of the player's INI.
        if !crate::benchmark_run() {
            source_compile_mode(unattended);
        }
        // Mods' files are written under NVForever's own mods layer, never the game folder;
        // an unattended run in the player's home keeps them in memory, as the settings
        // (fnv_game::mod_files), and so does a benchmark's play mode, which writes nothing
        // into the home (#5421).
        let own_home = std::env::var_os(fnv_install::HOME_ENV).is_some_and(|h| !h.is_empty());
        let write = (!crate::benchmark_run() && (!unattended || own_home)).then(|| fnv_install::EngineHome::default_root().map(|r| fnv_install::EngineHome::new(r).mods())).flatten();
        fnv_game::mod_files::update_roots(|r| r.write = write);
        let loader = off.is_none().then(|| Mutex::new(start_loading(d, refs)));
        ScriptState { loader, rt: None, off, trace, aids, aids_started: false, gates: HashMap::new(), auto_close, no_messages, on_screen: None, walks: Vec::new(), new_game, start: GameStart::default(), used: Vec::new(), console: Vec::new(), console_out: Vec::new(), query_job: crate::query_job::QueryJob::from_env(), observe_job: crate::observe_job::ObserveJob::from_env(), pending_game: None, held: false, mod_log: None, separate_player_models: false, error_log: Default::default() }
    }

    /// The player answers the script's open menu: `Some(b)` picks button b (0 = first) of
    /// the front message box, `None` is OK / Done. The menu closes after this frame's
    /// scripts ran (`Game::close_menu`; the next queued box then opens). `how` is for the
    /// trace. Returns whether there was a script menu to answer.
    pub fn answer(&mut self, button: Option<i32>, how: &str) -> bool {
        let Some(rt) = self.rt.as_mut() else { return false };
        let menu = rt.game.menu;
        let ok = rt.answer(button);
        if ok {
            if let Some(log) = self.trace.as_mut() {
                log.write(&serde_json::json!({"kind": "menu_answer", "frame": rt.game.frame, "menu": menu, "button": button, "by": how,
                    "t": secs(rt.started), "gt": rt.game.time}));
            }
        }
        ok
    }

    /// A new game whose opening has not started yet (the scripts are loading, or wait for
    /// the player to stand in the world).
    fn before_opening(&self) -> bool {
        match self.rt.as_ref() {
            Some(rt) => rt.opening_pending,
            None => self.new_game && self.loader.is_some(),
        }
    }

    /// The control groups scripts have off now (`Game::player.controls_disabled`). A new
    /// game holds every control until its opening has started: VCG00's first frame turns
    /// the controls off, and the scripts take about a second to load [decision: the
    /// player must not walk off meanwhile].
    pub fn locks(&self) -> ControlLocks {
        match self.rt.as_ref() {
            _ if self.before_opening() => ControlLocks::ALL,
            // The player is dead: nothing more to do [design] (`crate::combat`).
            Some(rt) if rt.game.is_dead(FormId::PLAYER_REF) => ControlLocks::ALL,
            // Knocked down: until the get-up clip is over (docs/spec-notes/unconscious.md
            // §5.4; `nvforever` player_knockdown.rs).
            Some(rt) if rt.game.knockout(FormId::PLAYER_REF).is_some() => ControlLocks::ALL,
            Some(rt) => ControlLocks::from_flags(rt.game.controls_locked()),
            None => ControlLocks::default(),
        }
    }

    /// A line of the engine's own in the trace log (a test aid's step, the player's
    /// input on the dialogue screen), with `frame`, `t` and `gt` added.
    pub(crate) fn trace_note(&mut self, mut v: serde_json::Value) {
        let (Some(rt), Some(log)) = (self.rt.as_ref(), self.trace.as_mut()) else { return };
        v["frame"] = serde_json::json!(rt.game.frame);
        v["t"] = serde_json::json!(secs(rt.started));
        v["gt"] = serde_json::json!(rt.game.time);
        log.write(&v);
        let _ = log.out.flush();
    }
}

fn secs(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 1000.0).round() / 1000.0
}

/// The container or inventory menu opened (menu.rs): it is the runtime's open menu
/// (`Game::open_menu`), MenuMode 1008 / 1002 from the next frame.
pub fn engine_menu_opened(script: Option<&mut ScriptState>, mode: Mode) {
    engine_menu_opened_in_world(script, None, mode);
}

/// Like [`engine_menu_opened`], running `OnMenuOpen` handlers against the live simulation
/// world when `sim` is provided so equipment queries and session overrides (`GetEquipped`,
/// `EquipItem`, `SetEquipmentSlotsMask`) read and persist on the real world [design].
/// On a fresh Pip-Boy open (`Mode::Inventory` while no Pip-Boy menu is open yet), publishes
/// `GetPipBoyMode == 2` (raising) before dispatching `OnMenuOpen 1002` so Pip-Boy animation
/// and Power Armor holo-panel handlers guarding on `GetPipBoyMode == 3` execute cleanly.
pub fn engine_menu_opened_in_world(script: Option<&mut ScriptState>, sim: Option<&mut crate::sim::SimState>, mode: Mode) {
    if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
        let code = menu_code(mode);
        let run = |rt: &mut Runtime| {
            if matches!(mode, Mode::Inventory) && !rt.game.menu_open(fnv_game::game::menus::PIPBOY) {
                rt.game.ui.pipboy_mode = Some(2);
            }
            rt.game.open_menu(code);
            // The container's OnOpen, next frame with the world in place (`Game::queue_ref_event`).
            if let Mode::Container(c) = mode {
                rt.game.queue_ref_event(c, event::ON_OPEN, Some(FormId::PLAYER_REF));
            }
        };
        match sim {
            Some(sim) => with_world(rt, sim, run),
            None => run(rt),
        }
    }
}

/// The container or inventory menu closed (menu.rs): `Game::close_menu` when it is still
/// the runtime's open menu (the Pip-Boy by any of its page codes; a message box shown
/// meanwhile then opens), or forgotten when it waits under the tutorial menu
/// (`Game::engine_menu_closed`).
pub fn engine_menu_closed(script: Option<&mut ScriptState>, mode: Mode) {
    engine_menu_closed_in_world(script, None, mode);
}

/// Like [`engine_menu_closed`], running `OnMenuClose` handlers against the live simulation
/// world when `sim` is provided and publishing `GetPipBoyMode == 4` (lowering) when closing
/// an open Pip-Boy menu so dismissal handlers (e.g. `GetPipBoyMode <= 3` guards) observe
/// the lowering phase rather than `0` [design].
pub fn engine_menu_closed_in_world(script: Option<&mut ScriptState>, sim: Option<&mut crate::sim::SimState>, mode: Mode) {
    if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
        let code = menu_code(mode);
        let run = |rt: &mut Runtime| {
            if matches!(mode, Mode::Inventory) && rt.game.menu_open(fnv_game::game::menus::PIPBOY) {
                rt.game.ui.pipboy_mode = Some(4);
            }
            rt.game.engine_menu_closed(code);
            if let Mode::Container(c) = mode {
                rt.game.queue_ref_event(c, event::ON_CLOSE, Some(FormId::PLAYER_REF));
            }
        };
        match sim {
            Some(sim) => with_world(rt, sim, run),
            None => run(rt),
        }
    }
}

/// JIP's Script Runner files of a moment (`fnv_game::script_runner`), in the played world;
/// each file's outcome in the log.
fn script_runner(rt: &mut Runtime, sim: &mut SimState, m: Moment) {
    // A benchmark's play mode runs no Script Runner files (#5421): the installed mods'
    // loose scripts would change the measured scene and may write files.
    if crate::benchmark_run() {
        return;
    }
    let runs = with_world(rt, sim, |rt| rt.game.run_script_runner(m));
    log_script_runner(runs, m);
}

/// Each Script Runner file's outcome in the log.
fn log_script_runner(runs: Vec<fnv_game::script_runner::SrRun>, m: Moment) {
    for r in runs {
        match r.result {
            Ok(()) => info!("script runner: {} ran ({})", r.path, m.name()),
            Err(e) => warn!("script runner: {} skipped ({}): {e}", r.path, m.name()),
        }
    }
}

/// `[Extenders] CompileSource` of NVForever.ini: which units run from their source text
/// (fnv_game::source_compile; `NVF_COMPILE_SOURCE` overrides it). Read before the script
/// data is built; an unattended run in the player's home leaves the INI alone, as for every
/// setting (crate::settings).
fn source_compile_mode(unattended: bool) {
    use fnv_game::source_compile::{self as sc, Mode};
    let Some(path) = crate::settings::SettingsFile::for_run(unattended).0 else { return };
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let Some(v) = fnv_install::ini_get(&text, sc::SECTION, sc::KEY) else { return };
    match Mode::parse(&v) {
        Some(m) => {
            info!("[{}] {}={v}: scripts compiled from source: {m:?}", sc::SECTION, sc::KEY);
            sc::set_mode(m);
        }
        None => warn!("[{}] {}={v}: expected auto, always or never", sc::SECTION, sc::KEY),
    }
}

/// The game INI text the script VM's INI functions read (`fnv_extender::nvse_settings`),
/// lowest precedence first. `--mo2` sets the profile's own INIs and `initweaks.ini`
/// (#1526 phase 2b). The LAND default is added below these layers at load.
static INI_TEXTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Give the script VM the game INI text to read (start-up, before the scripts load).
pub fn set_ini_texts(texts: Vec<String>) {
    *INI_TEXTS.lock().unwrap_or_else(|e| e.into_inner()) = texts;
}

/// Seed only this native setting, below the profile and its tweaks.
fn landscape_ini(defaults: &str) -> String {
    let value = fnv_install::mo2::ini_value(defaults, "Landscape", "fLandFriction")
        .and_then(|s| s.parse::<f32>().ok()).unwrap_or(2.5);
    format!("[Landscape]\nfLandFriction={value}")
}

pub(crate) fn ini_texts() -> Vec<String> {
    let defaults = fnv_game::mod_files::data_dir()
        .and_then(|data| fnv_install::child_ci(data.parent()?, "Fallout_default.ini"))
        .and_then(|path| std::fs::read(path).ok())
        .unwrap_or_default();
    let mut texts = vec![landscape_ini(&String::from_utf8_lossy(&defaults))];
    texts.extend(INI_TEXTS.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned());
    texts
}

#[test]
fn land_friction_reads_defaults_profile_and_native_writes() {
    use fnv_script::vm::XVal;
    let defaults = landscape_ini("[Other]\nfLandFriction=6\n[Landscape]\nfLandFriction=1.25");
    assert_eq!(defaults, "[Landscape]\nfLandFriction=1.25");
    assert_eq!(landscape_ini(""), "[Landscape]\nfLandFriction=2.5");
    let mut script = ScriptState::over_plugins_with(&[], |data| {
        data.ini_texts = vec![defaults, "[Landscape]\nfLandFriction=3.75".into()];
    });
    let game = &mut script.rt.as_mut().unwrap().game;
    assert_eq!(crate::phys::land_friction(game), 3.75);
    for n in [0.0, 5.0, 2.5] {
        let args = [XVal::Str("fLandFriction:Landscape".into()), XVal::Num(n)];
        let result = fnv_extender::nvse::call(game, &fnv_game::game::RunCtx::default(), "setnumericinisetting", None, &args).unwrap().unwrap();
        assert!(matches!(result, XVal::Num(1.0)));
        assert_eq!(crate::phys::land_friction(game), n as f32);
    }
}

/// Build the script data on its own thread (decoding every unit takes about a second;
/// render streaming and physics start meanwhile).
fn start_loading(d: PlayData, refs: &'static RefTable) -> Receiver<Loaded> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("nvf-scripts".into()).spawn(move || {
        let t = Instant::now();
        let r = (|| {
            let (json, table) = function_catalogue()?;
            info!("script build: function catalogue and table: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
            let data: &'static GameData = Box::leak(Box::new({
                let mut data = GameData::build(d.lo, d.schema, table, &json, refs);
                if d.index.merge_region_lists {
                    data.enable_hnvse_region_merge(d.lo, d.schema);
                }
                // The LAND default followed by any profile INIs and tweaks.
                data.ini_texts = ini_texts();
                // The co-op perks (fnv_game::coop_perks): NVForever's own records.
                fnv_game::coop_perks::add(&mut data);
                data
            }));
            info!("script build: the whole thread: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
            Ok((data, t.elapsed().as_secs_f64()))
        })();
        let _ = tx.send(r);
    });
    if let Err(e) = spawned {
        let (tx2, rx2) = mpsc::channel();
        let _ = tx2.send(Err(format!("cannot start the script loader thread: {e}")));
        return rx2;
    }
    rx
}

/// Run `f` with the simulation's world inside the game (and put it back after).
/// Run `f` with scripts' ray casts going through the physics (`fnv_game::ray`).
/// Neither the player's own capsule nor the terrain is hit [observed: engine2, a cast
/// from 500 above the player meets the floor at the feet; engine3, casts from 100 to
/// 1000 above the ground 200 away read past it with every flag; hypothesis: terrain
/// is left out].
/// The speed one unit of PushObject's force gives a body, game units per second
/// [observed: phys2, a tin can gained about 23 units a frame at 50 frames a second from a
/// force of 500 and 237 from 5000, up or sideways; hypothesis: the same speed whatever
/// the body's mass].
const SCRIPT_PUSH_SPEED: f32 = 2.3;
/// The most speed one PushObject gives a body, game units per second [design: above the
/// fastest observed, 11,900 from a force of 5000].
const SCRIPT_PUSH_MAX_SPEED: f32 = 20_000.0;

/// Scripts' PushObject pushes (`fnv_extender::nvse_gaps`): each loose body is pushed along the
/// line from the push's origin to its centre (straight up from the origin itself).
fn apply_pushes(g: &mut Game, phys: &mut PhysState) {
    for (r, origin, force) in std::mem::take(&mut g.gaps.pushes) {
        let Some(c) = phys.world.ref_center(r.0) else { continue };
        let d = [c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let dir = if len > 1e-3 { [d[0] / len, d[1] / len, d[2] / len] } else { [0.0, 0.0, 1.0] };
        let Some(m) = phys.world.ref_mass(r.0) else { continue };
        let k = force * SCRIPT_PUSH_SPEED * m;
        let pushed = phys.world.push_ref(r.0, c, [dir[0] * k, dir[1] * k, dir[2] * k], SCRIPT_PUSH_MAX_SPEED);
        debug!("script: PushObject {r} force {force}: {}", pushed.map_or("no loose body".to_string(), |v| format!("{v:.0} units/s")));
    }
}

/// JIP's ClampToGround requests (`fnv_game::Game::take_clamp_requests`; the JIP page:
/// the reference is put on the ground below it [documented]), all taken each frame after
/// the scripts ran: each reference's origin goes down (or up, from a hair under its floor)
/// to the ground straight below it ([`PhysState::clamp_ground`]; [hypothesis: the
/// origin, not the bottom of its model, goes to the ground, as a placed object's origin
/// sits at its base]), moved as SetPos moves it, so its collision and drawn model follow
/// (`Game::turned`, an actor's `teleported`, the player's `Moved`). A reference outside
/// the loaded physics, or with no ground below it, stays where it is and its request is
/// dropped, not kept for a later frame [design: the call's moment is when the script asked;
/// a request kept until its cell loads could drop the reference long after]. Requests
/// on a reference the simulation does not know are dropped the same way.
pub(crate) fn apply_clamps(g: &mut Game, phys: &mut PhysState, index: &fnv_world::WorldIndex) {
    for r in g.take_clamp_requests() {
        let Some((pos, cell)) = g.world.peek(r).map(|s| (s.pos, s.cell)) else { continue };
        match phys.clamp_ground(index, r.0, pos, cell.map(|c| c.0)) {
            Ok(z) => {
                debug!("script: ClampToGround {r}: from {:.1} to {z:.1}", pos[2]);
                if (z - pos[2]).abs() > f32::EPSILON {
                    if let Err(e) = g.set_ref_position_by_script(r, [pos[0], pos[1], z]) {
                        debug!("script: ClampToGround {r}: {e}");
                    }
                }
            }
            Err(miss) => debug!("script: ClampToGround {r} left where it is: {miss:?}"),
        }
    }
}

/// The landscape texture (LTEX) showing most at game-space `p` in exterior cell (`x`,
/// `y`) of `world`: the BTXT and ATXT layers' coverage there; `None` where the default
/// texture shows more than any one of them (as footsteps choose their sound, nvforever
/// `anim_sounds.rs`) (JohnnyGuitar's GetLandTextureUnderFeet, `fnv_extender::nvse_jg10`).
fn land_texture_at(play: &PlayData, world: u32, x: i32, y: i32, p: [f32; 3]) -> Option<u32> {
    let cell = play.index.worldspaces.get(&world)?.grid.get(&(x, y))?;
    let land = play.index.cells.get(cell)?.land?;
    let parts = fnv_world::land::LandParts { heights: false, normals: false, colors: false, layers: true };
    let cover = fnv_world::grass::Coverage::new(&fnv_world::land::load_land(play.lo, play.schema, land, parts)?);
    let size = fnv_world::CELL_SIZE;
    let (lx, ly) = (p[0] - x as f32 * size, p[1] - y as f32 * size);
    let (best, share) = cover.textures().into_iter().map(|t| (t, cover.at(t, lx, ly))).fold((None, 0.0f32), |b, (t, a)| if a > b.1 { (Some(t), a) } else { b });
    best.filter(|_| share >= 1.0 - share)
}

fn with_ray_caster<R>(phys: &mut PhysState, play: &PlayData, worldspace: u32, f: impl FnOnce() -> R) -> R {
    with_ray_and_p2b(phys, play, worldspace, &[], None, f)
}

fn with_ray_and_p2b<R>(
    phys: &mut PhysState,
    play: &PlayData,
    worldspace: u32,
    p2b_candidates: &[crate::codemod_p2b::SpatialCandidate],
    p2b_regions: Option<&std::collections::HashMap<FormId, fnv_game::data::RegionDef>>,
    f: impl FnOnce() -> R,
) -> R {
    let filter = fnv_phys::world::Filter { exclude: phys.player.as_ref().map(|c| vec![c.key()]).unwrap_or_default(), no_terrain: true, ..Default::default() };
    let phys_cell = std::cell::RefCell::new(phys);
    let caster = |a: [f32; 3], b: [f32; 3], kind: fnv_game::ray::CastKind| {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let mut p = phys_cell.borrow_mut();
        let w = &mut p.world;
        let hit = match kind {
            fnv_game::ray::CastKind::Scene => w.queries_for_ray(a, d, len, &filter).ray(a, d, len, &filter),
            fnv_game::ray::CastKind::World => {
                let filter = fnv_phys::world::Filter { no_terrain: false, ..filter.clone() };
                w.queries_for_ray(a, d, len, &filter).ray(a, d, len, &filter)
            }
            fnv_game::ray::CastKind::CameraClearance => w.queries_no_hitvol().ray(a, d, len, &fnv_phys::world::Filter {
                exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()),
                no_dynamic: true,
                no_actors: true,
                ..Default::default()
            }),
            // The terrain's own hit, past anything standing on it.
            fnv_game::ray::CastKind::Terrain | fnv_game::ray::CastKind::LandTexture => {
                let terrain = fnv_phys::world::Filter { no_actors: true, no_dynamic: true, ..Default::default() };
                w.queries_no_hitvol().ray_all(a, d, len, &terrain).into_iter().find(|h| matches!(h.owner, fnv_phys::world::Owner::Terrain { .. }))
            }
        };
        if kind == fnv_game::ray::CastKind::LandTexture {
            return hit.map(|h| {
                let texture = match h.owner {
                    fnv_phys::world::Owner::Terrain { x, y } => land_texture_at(play, worldspace, x, y, h.point),
                    _ => None,
                };
                fnv_game::ray::Hit { distance: h.distance, point: h.point, form: texture, material: h.material }
            });
        }
        hit.map(|h| {
            let form = match h.owner {
                fnv_phys::world::Owner::Ref { form_id, .. } | fnv_phys::world::Owner::Actor { form_id, .. } => Some(form_id),
                fnv_phys::world::Owner::Character { id } => Some(id),
                fnv_phys::world::Owner::Terrain { .. } => None,
            };
            fnv_game::ray::Hit { distance: h.distance, point: h.point, form, material: h.material }
        })
    };
    let queries = crate::codemod_p2b::ScriptTickPhase2bQueries::new(
        &phys_cell,
        p2b_candidates,
        worldspace,
        p2b_regions,
    );
    // A script's first JIP physics question about a reference is answered now (#7900).
    let answer = crate::jip_physics::PhysAnswer(&phys_cell);
    crate::codemod_p2b::with_live_phase2b_queries(&queries, || fnv_game::phys_ask::with_phys(&answer, || fnv_game::ray::with_caster(&caster, f)))
}

pub(crate) fn with_itr_weapon_events(
    script: Option<&mut ScriptState>, sim: &mut SimState, f: impl FnOnce(&mut Game),
) {
    if let Some(rt) = script.and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.has_itr_weapon_listeners()) {
        with_world(rt, sim, |rt| f(&mut rt.game));
    }
}

pub fn with_world<R>(rt: &mut Runtime, sim: &mut SimState, f: impl FnOnce(&mut Runtime) -> R) -> R {
    std::mem::swap(&mut rt.game.world, &mut sim.world);
    let r = f(rt);
    std::mem::swap(&mut rt.game.world, &mut sim.world);
    r
}

/// Where the player plays: the load order and the worldspace a script's ray (a land
/// texture's hit reads the worldspace's LAND) is cast in.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub play: PlayData,
    pub worldspace: u32,
}

/// What a script reaches of the engine besides the played world: the physics world for
/// the ray functions (`fnv_game::ray`) and the code mods' spatial queries
/// (`crate::codemod_p2b`), in the [`Place`] played.
pub(crate) struct WorldReach<'a> {
    pub phys: &'a mut PhysState,
    pub place: Place,
}

impl<'a> WorldReach<'a> {
    pub(crate) fn new(phys: Option<&'a mut PhysState>, place: Option<Place>) -> Option<Self> {
        Some(WorldReach { phys: phys?, place: place? })
    }
}

/// The [`Place`] as a system reads it, for a system that already holds the physics state
/// (`ScriptPlace::reach`).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ScriptPlace<'w> {
    play: Option<Res<'w, PlayWorld>>,
    location: Option<Res<'w, Location>>,
}

impl ScriptPlace<'_> {
    pub(crate) fn get(&self) -> Option<Place> {
        Some(Place { play: self.play.as_deref()?.0, worldspace: self.location.as_deref()?.world })
    }

    pub(crate) fn reach<'a>(&self, phys: &'a mut PhysState) -> Option<WorldReach<'a>> {
        WorldReach::new(Some(phys), self.get())
    }
}

/// The physics state and the [`Place`], for a system that does not hold the physics
/// state otherwise.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ScriptReach<'w> {
    phys: Option<ResMut<'w, PhysState>>,
    place: ScriptPlace<'w>,
}

impl ScriptReach<'_> {
    pub(crate) fn get(&mut self) -> Option<WorldReach<'_>> {
        let place = self.place.get();
        WorldReach::new(self.phys.as_deref_mut(), place)
    }
}

/// A script run outside `run_scripts`' frame (an extender event a menu, a save, the
/// console or a camera fires): the played world ([`with_world`]) with the ray caster and
/// the spatial queries lent as `run_scripts` lends them to the frame's scripts, so a
/// handler's ray or spatial function answers there as it does in GameMode (#7915). Every
/// such dispatch goes through here, so none can lend one and forget the other. Without a
/// physics world (headless runs, tests) only the world is lent, and a ray hits nothing,
/// as before.
pub(crate) fn with_script_world<R>(rt: &mut Runtime, sim: &mut SimState, reach: Option<WorldReach<'_>>, f: impl FnOnce(&mut Runtime) -> R) -> R {
    let Some(WorldReach { phys, place }) = reach else { return with_world(rt, sim, f) };
    // As `run_scripts`: the spatial candidates are read from the simulation before its
    // world is lent, and only when a code mod can ask for them.
    let candidates = if rt.codemods.is_some() { crate::codemod_p2b::collect_spatial_candidates(sim, phys, None) } else { Vec::new() };
    let data = rt.game.data;
    let regions = rt.codemods.is_some().then_some(&data.regions);
    with_world(rt, sim, |rt| with_ray_and_p2b(phys, &place.play, place.worldspace, &candidates, regions, || f(rt)))
}

/// The placed actors whose carried items are another actor base's (template flag
/// "Inventory", or a leveled pick), each pick made as the game makes it: at the level the
/// reference reads leveled lists at in `sim`'s world, with its pick seed (a saved
/// ResurrectActor roll included; `SimState::pick`, docs/spec-notes/actors.md §1.3).
fn inventory_sources(_data: &GameData, sim: &SimState, game: &Game<'_>) -> std::collections::BTreeMap<FormId, FormId> {
    sim.refs.refs.iter().filter(|(_, p)| matches!(&p.sig, b"ACHR" | b"ACRE")).filter_map(|(&r, p)| {
        let (seed, at) = sim.pick(game, r);
        game.runtime_template_source(p.base, seed, at, |d| d.template_inventory).map(|(source, _)| source).filter(|&source| source != p.base).map(|source| (r, source))
    }).collect()
}

impl Runtime {
    #[allow(dead_code)]
    fn new(
        data: &'static GameData,
        sim: &mut SimState,
        new_game: bool,
        packages: bool,
        tweaks: Option<&fnv_game::tweaks::Tweaks>,
    ) -> Runtime {
        Self::new_with_native_mcm(data, sim, new_game, packages, tweaks, false)
    }

    fn new_with_native_mcm(
        data: &'static GameData,
        sim: &mut SimState,
        new_game: bool,
        packages: bool,
        tweaks: Option<&fnv_game::tweaks::Tweaks>,
        native_mcm: bool,
    ) -> Runtime {
        // Message boxes are menus until the player closes them (the default,
        // `GameConfig::modal_message_boxes`). With actors living by their packages, the
        // packages' scripts and idles run from the first frame (the residents ask for the
        // same interval when they start).
        let cfg = GameConfig { frame_seconds: 1.0 / 60.0, package_interval: packages.then_some(PACKAGE_INTERVAL), resolve_scripted_dismemberment: true, native_mcm, ..GameConfig::default() };
        let mut game = fnv_extender::new_game(data, World::new(sim.forms, sim.refs, sim.world.config()), cfg);
        if let Some(tweaks) = tweaks {
            game.bind_stewie_stat_settings(tweaks);
        }
        // The simulation's world is the one played (`with_world`): its placed actors carry
        // their template's items too (template flag "Inventory"), each picked at the
        // level it reads leveled lists at, as `Game::new` picks them (not level 1).
        sim.world.set_inventory_sources(inventory_sources(data, sim, &game));
        let children = enable_children_index(sim.refs);
        let mut rt = Runtime {
            game,
            runtime_id: next_runtime_id(),
            codemods: None,
            player_cell: None,
            inventory: InvView::default(),
            created_seen: None,
            marked: BTreeSet::new(),
            skip: BTreeSet::new(),
            closing: None,
            pause_message_input: false,
            restored_from_save: false,
            session_epoch: 0,
            opening_pending: new_game,
            new_game_files: false,
            new_game_files_waited: 0,
            load_files: false,
            wake_talk_request: None,
            wake_talk_opened: None,
            start: GameStart::default(),
            opening_notice: None,
            location: None,
            frozen_frames: 0,
            came_through: false,
            start_frames_before_load: false,
            loaded_pending: None,
            triggers: Default::default(),
            children,
            started: Instant::now(),
            ticked: false,
            stats: TickStats::default(),
            aid: crate::aid::AidStats::default(),
            activate_again: None,
            choices_passed: None,
            activate_pick: None,
        };
        with_world(&mut rt, sim, |rt| {
            rt.game.new_game();
            rt.snapshot_inventory();
        });
        // Placed actors with Base Health 0 lie dead from the start (docs/spec-notes/dead-on-spawn.md).
        let corpses = rt.game.extra.values().filter(|e| e.dead).count();
        info!("new game: {corpses} placed actors start dead (Base Health 0)");
        rt
    }

    /// Monotonic counter incremented when a save restore commits (unchanged on failed loads).
    pub fn session_epoch(&self) -> u64 {
        self.session_epoch
    }

    /// [`Runtime::children`] built over `refs` again (tests whose played world is not the
    /// runtime's own).
    #[cfg(test)]
    pub(crate) fn index_enable_children(&mut self, refs: &RefTable) {
        self.children = enable_children_index(refs);
    }

    /// Run `source` as a script whose calling reference is `on` and return the references
    /// the frame would then name in `RefChanged` ([`script_events::effects`] over the
    /// events of the run, with this runtime's enable children): what the drawing and the
    /// collision are told of a script's Enable or Disable.
    #[cfg(test)]
    pub(crate) fn changed_by_script(&mut self, sim: &mut SimState, index: &WorldIndex, on: FormId, source: &str) -> Vec<FormId> {
        let events = with_world(self, sim, |rt| {
            let from = rt.game.events.len();
            rt.game.run_source(source, fnv_game::game::RunCtx { self_ref: Some(on), ..Default::default() }).expect("the script runs");
            rt.game.events.split_off(from)
        });
        let ctx = PlayCtx { sim, data: self.game.data, index, children: &self.children, quests: &self.game.quests, game: &self.game };
        script_events::effects(&events, &BTreeSet::new(), &ctx)
            .into_iter()
            .filter_map(|e| match e {
                ScriptEffect::RefChanged(id) => Some(FormId(id)),
                _ => None,
            })
            .collect()
    }

    /// Put a save's game state in place of the new game's (`crate::save`): the
    /// simulation's world and the game's own state. The random numbers start from a
    /// fresh position unless `NVF_PLAY_TEST_SAVE_SAME_ROLLS=1` (docs/design/save-load.md
    /// §5 q3). Returns the references the save changed or a saved fade move moved (to redraw).
    pub(crate) fn restore_save(&mut self, sim: &mut SimState, mut s: fnv_game::game::GameSnapshot) -> Result<Vec<FormId>, String> {
        if std::env::var_os("NVF_PLAY_TEST_SAVE_SAME_ROLLS").is_none_or(|v| v == "0") {
            let jump = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()) << 16;
            for pos in [&mut s.rng_word_pos, &mut s.sim.rng_word_pos] {
                let p: u128 = pos.parse().map_err(|_| format!("bad rng_word_pos {pos:?}"))?;
                *pos = p.wrapping_add(jump).to_string();
            }
        }
        let blasts = s.drop_explosions(sim.forms);
        if blasts > 0 {
            info!("load: {blasts} references of explosions long over left out");
        }
        let world = World::restore(sim.forms, sim.refs, &s.sim)?;
        // Moves the save caught during their fade are made as the game restores: those
        // references are redrawn too, changed by the save or not.
        // A reference shown or hidden only through its enable parent has no state of its
        // own in the save, so its parent's children (every level) are named too, as a
        // script's Enable and Disable name them: the collision built for the cell before
        // the restore, as the plugins place it, follows each one's effective state then
        // (#7225: Point Lookout's bookcase, hidden through its parent, kept blocking the
        // doorway after a load).
        let saved: BTreeSet<FormId> = s.sim.refs.keys().chain(s.fade_moves.keys()).copied().collect();
        let mut changed: BTreeSet<FormId> = saved.clone();
        for &r in &saved {
            changed.extend(enable_children(&self.children, r));
        }
        let mut changed: Vec<FormId> = changed.into_iter().collect();
        let data = self.game.data;
        let cfg = self.game.cfg;
        // The game restores on the played world, so that what it does there stays (the
        // moves above), and hands it back for `sim`; it keeps a stand-in between turns
        // (`with_world`).
        let stand_in = World::new(sim.forms, sim.refs, world.config());
        // A refused snapshot must not drain the active game's session.
        let mut restored = fnv_extender::restore(data, world, cfg, &s)?;
        // The world's session edits (game settings, leveled lists, base containers, zone
        // overrides changed by script) last for the run, not in the save
        // (`fnv_sim::world::WorldSession`). Empty here as the game's session is: a load
        // while playing starts a new run (`crate::save` module notes), where
        // GetGameRestarted is true again and scripts make their session edits anew; kept
        // for a restore within a run, and from start-menu frames. Handed over once the
        // snapshot is taken and before the game's session: `put_session` pins the loaded
        // actors the save has no leveled pins for at the levels this world reads (zone
        // overrides, level-modifier settings), as the runner's save and load does
        // (#8384).
        restored.world.put_session(sim.world.take_session());
        let session = self.game.take_session();
        restored.put_session(session);
        // Preserve the host's separate-player-model mode across save restores so
        // load-time `files_wait` (#7900) and `AttachModel Player` (`ln_*.txt`) do not
        // collapse to single-tree `ModelView::Reference` before `PostUpdate::mirror` runs
        // on the restored game [design].
        if self.game.scene.uses_separate_player_models() {
            restored.scene.use_separate_player_models();
        }
        // Preserve the live window surface size across save loads so load-time scripts
        // calling `GetCursorPos` / `SetCursorPos` (`nvse_jip9::window`) see the current
        // window bounds immediately before the next frame's refresh [design].
        restored.other.jip9.window = self.game.other.jip9.window;
        self.game = restored;
        self.pause_message_input = false;
        // Saves an earlier build left where the game's scripts would hold the player for
        // good get their one repair (`fnv_game::save_repairs`, #6059).
        for r in fnv_game::save_repairs::after_restore(&mut self.game) {
            if !changed.contains(&r) {
                changed.push(r);
            }
        }
        // The engine's seats are not saved, so a load stands the player and every NPC up
        // (docs/design/save-load.md §3.4): `Game::restore` clears each saved furniture use,
        // or GetSitting and its kin go on reading the seat (#1573, #2797).
        sim.world = std::mem::replace(&mut self.game.world, stand_in);
        // The leveled pins are in place: the save's (`Game::restore`), and those of the
        // loaded actors it had none for, pinned by `put_session` above on this same world
        // with both sessions back (#8384).
        sim.world.set_inventory_sources(inventory_sources(data, sim, &self.game));
        self.opening_pending = false;
        self.new_game_files = false;
        self.load_files = false;
        self.player_cell = None;
        self.restored_from_save = true;
        self.session_epoch = self.session_epoch.saturating_add(1);
        with_world(self, sim, |rt| {
            // `Game::restore` above reached only the stand-in, and the Script Runner's files
            // and the LoadGame events run ahead of the first tick.
            rt.game.sync_player_level();
            rt.snapshot_inventory();
        });
        Ok(changed)
    }

    /// The New Game menu starts the character-generation quest, VCG00 unless the INI's
    /// `sCharGenQuest` names another (`crate::game_start`) [documented: GECK wiki SetStage
    /// notes, scripts.md §5; Fallout_default.ini], and its MenuMode blocks run once, as
    /// in the main menu as the game starts [hypothesis] (`Game::start_chargen_quest`).
    /// VCG00's MenuMode block sets its stage 0 while the stage is below 5 [observed in the
    /// masters: SCPT 0x00102035]; stage 0 moves the player to the start marker and goes
    /// on to stage 90 and its 3 s countdown [observed in the masters].
    pub fn start_opening(&mut self) {
        let g = &mut self.game;
        match self.start.quest(g) {
            Ok(q) => {
                g.start_chargen_quest(q);
                let name = g.data.edid_of.get(&q).cloned().unwrap_or_else(|| q.to_string());
                let state = g.quest_state(q);
                let at = if state.stages_done.contains(&0) { " at stage 0" } else { "" };
                info!("new game: {name} started{at} (now at stage {})", state.stage());
            }
            Err(e) => {
                warn!("new game: {}={}: {e}", crate::game_start::CHARGEN_KEY, self.start.chargen_quest);
                // #3229: never a silent empty start; the New Vegas opening instead, with a
                // notice naming the setting.
                let fallback = GameStart { chargen_quest: crate::game_start::DEFAULT_CHARGEN_QUEST.into(), ..self.start.clone() };
                match fallback.quest(g) {
                    Ok(q) if g.start_chargen_quest(q) => {
                        info!("new game: falling back to {}: the New Vegas opening starts", crate::game_start::DEFAULT_CHARGEN_QUEST);
                        self.opening_notice = Some(crate::game_start::fallback_notice(&self.start.chargen_quest));
                    }
                    Ok(_) => warn!("new game: {} did not start; no opening quest started", crate::game_start::DEFAULT_CHARGEN_QUEST),
                    Err(e) => warn!("new game: {}: {e}; no opening quest started", crate::game_start::DEFAULT_CHARGEN_QUEST),
                }
            }
        }
    }

    /// See [`ScriptState::answer`].
    pub fn answer(&mut self, button: Option<i32>) -> bool {
        if self.closing.is_some() {
            return false;
        }
        // The perks' choice list (`fnv_game::activate_choices`): OK is its first button;
        // taken in the next tick, with the world.
        if self.game.activate_menu.is_some() {
            if self.activate_pick.is_some() {
                return false;
            }
            self.activate_pick = Some(button.unwrap_or(0).max(0) as usize);
            return true;
        }
        let Some(menu) = self.game.menu.filter(|&m| is_script_menu(m)) else { return false };
        let front = if menu == MENU_MESSAGE { self.game.front_box_identity() } else { None };
        if let Some((message, _)) = front {
            let b = button.unwrap_or(0);
            let count = self.game.front_box().and_then(|q| q.buttons)
                .or_else(|| self.game.front_box_state().map(|m| m.buttons))
                .or_else(|| self.game.data.messages.get(&message).map(|m| m.buttons.len()));
            // A box without buttons shows OK alone: button 0 (#2925).
            if b < 0 || count.is_some_and(|n| b as usize >= n.max(1))
                || self.game.set_front_box_button(b).is_err()
            {
                return false;
            }
        }
        info!(
            "script: menu {menu}{} answered ({})",
            front.map_or_else(String::new, |(f, _)| format!(" (message {})", self.game.data.name(f))),
            button.map_or("OK".to_string(), |b| format!("button {b}"))
        );
        self.closing = Some((menu, front));
        true
    }

    /// After the tick: close the menu the player answered, if it is still the one open.
    pub fn finish_answer(&mut self) {
        if let Some((menu, front)) = self.closing.take() {
            if self.game.menu == Some(menu) && (menu != MENU_MESSAGE || self.game.front_box_identity() == front) {
                self.game.close_menu();
            }
        }
    }

    pub(crate) fn pause_message_has_input(&self) -> bool {
        self.pause_message_input || self.game.menu == Some(MENU_MESSAGE)
    }

    /// The player's inventory and the newest created reference, as scripts left them.
    fn snapshot_inventory(&mut self) {
        let w = &self.game.world;
        self.inventory = InvView::of(w.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()));
        self.created_seen = w.created().map(|(id, _)| id).last().or(self.created_seen);
    }

    /// Inventory changes since the last script run (menus): OnAdd for items added,
    /// OnEquip / OnUnequip, OnDrop for items that left as new created references
    /// [hypothesis: the item's script runs on the player's copy, per change, not per
    /// unit; items stored into a container run nothing here].
    fn observe_inventory(&mut self) {
        let g = &mut self.game;
        let now = InvView::of(g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()));
        let changes = script_events::inventory_changes(&self.inventory, &now);
        if changes.is_empty() {
            return;
        }
        let seen = self.created_seen;
        let dropped: BTreeSet<FormId> = g.world.created().filter(|(id, _)| seen.is_none_or(|s| *id > s)).map(|(_, s)| s.base).collect();
        let player = Some(Value::Ref(FormId::PLAYER_REF.0));
        for (item, n) in &changes.added {
            debug!("script: {n} x {item} reached the player's inventory outside scripts");
            g.item_event(FormId::PLAYER_REF, *item, event::ON_ADD, player);
        }
        // What was taken off before what was put on, as the other equip paths do
        // (docs/spec-notes/ext-events.md; #1616): on a swap the old item's OnUnequip
        // must not undo what the new item's OnEquip has set.
        for item in &changes.unequipped {
            g.item_event(FormId::PLAYER_REF, *item, event::ON_UNEQUIP, player);
        }
        for item in &changes.equipped {
            g.equip_events(FormId::PLAYER_REF, *item, false);
        }
        for (item, _) in changes.removed.iter().filter(|(i, _)| dropped.contains(i)) {
            g.item_event(FormId::PLAYER_REF, *item, event::ON_DROP, player);
        }
        self.snapshot_inventory();
    }

    /// The player is in a new cell: the cells around it load (OnLoad).
    fn follow_player(&mut self) {
        let cell = self.game.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell);
        if let Some(c) = cell.filter(|&c| self.player_cell != Some(c)) {
            self.game.player_entered(cell);
            debug!("script: player in cell {:?}; {} cells loaded for scripts", cell, self.game.loaded_cells.len());
            self.crossed_into(c);
        }
    }

    /// The player is in `cell` and `Game::player_entered` ran for it ([`Runtime::follow_player`],
    /// or a seamless door crossing's `Game::complete_door_crossing`, #5771): it is not
    /// entered again, and what the cell load changed is tidied and logged.
    pub(crate) fn crossed_into(&mut self, cell: FormId) {
        self.player_cell = Some(cell);
        self.triggers.prune_unloaded_projectile_zones(&self.game);
        self.log_level_news();
    }

    /// Encounter zones entered and leveled actors fixed by the cell load
    /// (`fnv_game::zones`; the smoke test `encounter-zone-level` reads these lines).
    fn log_level_news(&mut self) {
        let g = &mut self.game;
        let edid = |g: &fnv_game::Game, id: FormId| g.data.edid_of.get(&id).cloned().unwrap_or_else(|| id.to_string());
        for n in g.take_level_news() {
            match n {
                fnv_game::zones::LevelNews::Zone { zone, level, min_level, player_level } => {
                    info!("zones: encounter zone {} ({zone}) entered: level {level} (minimum {min_level}, player level {player_level})", edid(g, zone));
                }
                fnv_game::zones::LevelNews::Actor { actor, list, at, base, at_display, zone } => {
                    let name = |b: Option<FormId>| b.map_or_else(|| "nothing".to_string(), |b| edid(g, b));
                    let line = format!(
                        "zones: leveled actor {actor} ({}) at level {}{} in zone {} stands for {} ({} at level 1)",
                        edid(g, list),
                        at.level,
                        if at.all_levels { " (all levels)" } else { "" },
                        zone.map_or_else(|| "none".to_string(), |z| edid(g, z)),
                        name(base),
                        if base == at_display { "the same".to_string() } else { name(at_display) },
                    );
                    if zone.is_some() {
                        info!("{line}");
                    } else {
                        debug!("{line}");
                    }
                }
            }
        }
    }

    /// References newly marked for delete (no trace event for it).
    fn newly_marked(&mut self) -> Vec<FormId> {
        let now = self.game.marked_for_delete_refs();
        now.into_iter().filter(|r| self.marked.insert(*r)).collect()
    }

    /// The player picks button `index` of the perks' choice list: a perk's choice runs
    /// its script now; the default action activates the target again as E does
    /// ([`Runtime::activate_again`]). Whether a list was open.
    pub fn pick_activate_choice(&mut self, index: usize) -> bool {
        self.observe_inventory();
        let picked = self.game.pick_activate_choice(index);
        let g = &self.game;
        match &picked {
            Some(fnv_game::activate_choices::Picked::Choice(c)) => info!("activate: the player chose {} ({})", c.label, g.data.name(c.perk)),
            Some(fnv_game::activate_choices::Picked::Default(t)) => {
                info!("activate: the player chose the default action on {}", g.data.name(*t));
                self.activate_again = Some(*t);
                self.choices_passed = Some(*t);
            }
            Some(fnv_game::activate_choices::Picked::Closed(t)) => info!("activate: the player closed the perks' choices on {}", g.data.name(*t)),
            None => return false,
        }
        self.snapshot_inventory();
        true
    }

    /// E on an actor it otherwise does nothing to (hostile, or a creature with nothing to
    /// say: `crate::activate`): the perks' choices on it open, if any are offered now
    /// (Robotics Expert's, #3479). Never the default action. Whether the list opened.
    fn choices_only(&mut self, target: FormId) -> bool {
        if self.game.activation_refused(target) || self.game.parent_activate_only(target) || !self.game.open_activate_menu_only(target) {
            return false;
        }
        let labels: Vec<&str> = self.game.activate_menu.iter().flat_map(|m| m.choices.iter().map(|c| c.label.as_str())).collect();
        info!("activate: {} offers the perks' choices {labels:?} and no default action", self.game.data.name(target));
        true
    }

    /// A living creature shown by name only (`Action::Name`, #3669): if its script has an
    /// OnActivate block, run that block through [`Game::activate`] (`ActMode::Hand`). The
    /// default activation behind it stays "nothing": any `Outcome::Talk` on `target`
    /// emitted by the block's own plain `Activate` is skipped so it neither opens a
    /// conversation nor posts a "has nothing to say" message. Returns `None` when
    /// `target`'s script has no OnActivate block.
    fn script_only(&mut self, target: FormId) -> Option<Result<ByHand, String>> {
        let has_block = self.game.ref_script(target).and_then(|s| self.game.data.script(s)).is_some_and(|u| u.has_block(event::ON_ACTIVATE));
        if !has_block {
            return None;
        }
        if self.game.activation_refused(target) {
            return Some(Ok(ByHand::Refused));
        }
        if self.game.parent_activate_only(target) {
            info!("activate: {} is set off by its activate parents only", self.game.data.name(target));
            return Some(Ok(ByHand::Refused));
        }
        self.observe_inventory();
        let player = FormId::PLAYER_REF;
        let from = self.game.events.len();
        info!("script: activating {target} runs its OnActivate block instead of the default action");
        let r = self.game.activate(player, target, ActMode::Hand).map(|done| {
            if matches!(done["result"].as_str(), Some("prevented" | "destroyed")) { ByHand::Refused } else { ByHand::Script }
        });
        // A name-only creature has no Talk default action (#3669): suppress any
        // Outcome::Talk on `target` emitted by the block's own `Activate` (e.g.
        // CRBrahminScript calling plain `Activate` when standing or weapon-out).
        let self_talks: Vec<usize> = self
            .game
            .events
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(i, e)| match &e.kind {
                EventKind::Activated { by, outcome: Some(o), .. } if *by == player => match script_events::activation_from_json(o)?.outcome {
                    Outcome::Talk { actor } if actor == target => Some(i),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        self.skip.extend(self_talks);
        let r = match r {
            Ok(done) => Ok(self.talk_after_except(from, Some(target)).unwrap_or(done)),
            r => r,
        };
        self.snapshot_inventory();
        Some(r)
    }

    /// Quick Loot's take from a container or body whose OnActivate block passes the
    /// activation on (`fnv_game::data::Compiled::on_activate_passes_on`, #9700): the
    /// player's activation of `target` as E makes it ([`Game::activate`], `ActMode::Hand`:
    /// the extender's events, then the block with what it does), except that the default
    /// action the block's own `Activate` reaches opens no menu: its
    /// `Outcome::OpenedContainer` on `target` is skipped, as the list is what the player
    /// takes from. Whether the take goes on: the block reached that default action
    /// (`false`: refused, vetoed by a pre-activation handler, or not opened after all).
    pub(crate) fn quick_loot_block(&mut self, target: FormId) -> bool {
        if self.game.activation_refused(target) || self.game.parent_activate_only(target) {
            return false;
        }
        self.observe_inventory();
        let player = FormId::PLAYER_REF;
        let from = self.game.events.len();
        info!("script: a Quick Loot take from {target} runs its OnActivate block; the block's own Activate opens no menu");
        let done = self.game.activate(player, target, ActMode::Hand);
        let opened: Vec<usize> = self
            .game
            .events
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(i, e)| match &e.kind {
                EventKind::Activated { reference, by, outcome: Some(o) } if *reference == target && *by == player => {
                    matches!(script_events::activation_from_json(o)?.outcome, Outcome::OpenedContainer { .. }).then_some(i)
                }
                _ => None,
            })
            .collect();
        let reached = !opened.is_empty();
        self.skip.extend(opened);
        self.snapshot_inventory();
        match done {
            Ok(_) => reached,
            Err(e) => {
                warn!("script: the OnActivate block of {target} failed in a Quick Loot take: {e}");
                false
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn is_event_skipped(&self, index: usize) -> bool {
        self.skip.contains(&index)
    }

    fn by_hand(&mut self, target: FormId) -> Result<ByHand, String> {
        self.by_hand_with(target, false)
    }

    /// [`Runtime::by_hand`]; `defer_door`: a load door's default action leaves the player
    /// where they are for a seamless crossing (`Game::default_activation_by_hand_with`,
    /// #5771). An OnActivate block runs as without it.
    fn by_hand_with(&mut self, target: FormId, defer_door: bool) -> Result<ByHand, String> {
        // A destroyed door or activator cannot be activated (`Game::activation_refused`).
        if self.game.activation_refused(target) {
            return Ok(ByHand::Refused);
        }
        // Only its activate parents set off a "Parent Activate Only" reference
        // (`fnv_game::traps`).
        if self.game.parent_activate_only(target) {
            info!("activate: {} is set off by its activate parents only", self.game.data.name(target));
            return Ok(ByHand::Refused);
        }
        // The player's perks offer choices on it (Cannibal, Mister Sandman): the list
        // opens first, unless it was just answered with the default action.
        if self.choices_passed.take() != Some(target) && self.game.open_activate_menu(target) {
            let labels: Vec<&str> = self.game.activate_menu.iter().flat_map(|m| m.choices.iter().map(|c| c.label.as_str())).collect();
            info!("activate: {} offers the perks' choices {labels:?} and its default action", self.game.data.name(target));
            return Ok(ByHand::Choices);
        }
        // A drink from water someone else owns is a crime, judged before the script runs:
        // the Kings' valve's own script gives the valve back to them after a paid drink
        // (`Game::player_drinks_owned_water`, docs/spec-notes/crime-karma.md §3.8, #5911).
        if let Some(o) = self.game.player_drinks_owned_water(target) {
            info!("crime: the player drank from {} ({target}), owned by {}", self.game.data.name(target), self.game.data.name(o.owner));
        }
        // Open water (a placed water, or the cell water the crosshair is on, #8372) has no
        // activation of its own: the drink is all it does (`Game::drink_open_water`).
        if self.game.open_water(target) {
            self.observe_inventory();
            self.game.drink_open_water(FormId::PLAYER_REF, target);
            self.snapshot_inventory();
            return Ok(ByHand::Default(Activation { outcome: Outcome::Activated, unlocked_with: None, script: None }));
        }
        self.observe_inventory();
        let player = FormId::PLAYER_REF;
        let from = self.game.events.len();
        let g = &mut self.game;
        let has_block = g.ref_script(target).and_then(|s| g.data.script(s)).is_some_and(|u| u.has_block(event::ON_ACTIVATE));
        let r = if has_block {
            info!("script: activating {target} runs its OnActivate block instead of the default action");
            g.activate(player, target, ActMode::Hand).map(|done| {
                if matches!(done["result"].as_str(), Some("prevented" | "destroyed")) { ByHand::Refused } else { ByHand::Script }
            })
        } else {
            // The shared default action; what is this path's own is that `activate.rs`
            // applies the outcome, so these events do not become effects as well.
            match g.default_activation_by_hand_with(target, defer_door) {
                Ok(Some(done)) => {
                    self.skip.insert(done.activated_event);
                    self.skip.extend(done.item_added_event);
                    // A script without OnActivate does not run on activation; the default
                    // action was all there is.
                    let mut a = done.activation;
                    a.script = None;
                    Ok(ByHand::Default(a))
                }
                Ok(None) => Ok(ByHand::Refused),
                Err(e) => Err(e),
            }
        };
        // An actor whose default action ran (no OnActivate block, or its block called
        // `Activate`) is talked to, if it has a greeting.
        // The target's own OnActivate passing the activation on (`Activate`) is still the
        // player's hand: held by the co-op story gate like any talk.
        let talker = self.game.talker(target).0;
        self.game.script_talks.retain(|t| *t != target && *t != talker);
        let r = match r {
            Ok(done) => Ok(self.talk_after(from).unwrap_or(done)),
            r => r,
        };
        self.snapshot_inventory();
        r
    }

    /// The player talks to `actor` through bars or a fence (#3233,
    /// `crate::activate::see_through`): only the conversation opens (`Game::start_dialogue`).
    /// Not an activation: no OnActivate block, perks' choices, companion wheel or default
    /// action; an actor asleep is not woken through the bars [design].
    fn talk_only(&mut self, actor: FormId) -> Result<ByHand, String> {
        if self.game.asleep(actor) {
            info!("dialogue: {} is asleep behind the bars: not woken", self.game.data.name(actor));
            return Ok(ByHand::Refused);
        }
        self.observe_inventory();
        let g = &mut self.game;
        let r = g.start_dialogue_with_serial(actor, None).map(|(info, serial)| {
            if g.dialogue.is_some() {
                info!("dialogue: the player talks to {} through the bars: its greeting is {}", g.data.name(actor), g.data.name(info));
                ByHand::Talk(serial)
            } else {
                ByHand::Greeted
            }
        });
        self.snapshot_inventory();
        r
    }

    /// The player's activations among the events from index `from` on whose default
    /// action is to talk (`Outcome::Talk`: a living actor): the conversation starts with
    /// the actor's greeting (`Game::start_dialogue`). An actor with nothing to say starts
    /// none, and the activation keeps the on-screen line it had ("… has nothing to say").
    /// An actor whose greeting has the Goodbye flag says it at the player and starts none
    /// either (the runtime's rule, docs/spec-notes/dialogue.md §5): the line is heard and
    /// shown like a SayTo line and the player stays free. Returns [`ByHand::Talk`] when a
    /// conversation started, else [`ByHand::Greeted`] when a greeting was said.
    fn talk_after(&mut self, from: usize) -> Option<ByHand> {
        self.talk_after_except(from, None)
    }

    fn talk_after_except(&mut self, from: usize, skip_actor: Option<FormId>) -> Option<ByHand> {
        let player = FormId::PLAYER_REF;
        let wanted: Vec<(usize, FormId)> = self
            .game
            .events
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(i, e)| match &e.kind {
                EventKind::Activated { by, outcome: Some(o), .. } if *by == player => match script_events::activation_from_json(o)?.outcome {
                    Outcome::Talk { actor } if skip_actor != Some(actor) => Some((i, actor)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let mut done = None;
        for (i, actor) in wanted {
            let g = &mut self.game;
            // Still saying its Goodbye greeting at the player: the line plays to its end and
            // the activation does nothing, neither cutting it nor saying another
            // [player report #4683: "New phrase should trigger only after previous phrase
            // has ended"; dialogue.md §5].
            if g.greets_player(actor) {
                self.skip.insert(i);
                info!("dialogue: the player talks to {}, still saying its greeting: it says it to the end", g.data.name(actor));
                done = done.or(Some(ByHand::Greeted));
                continue;
            }
            // A teammate: the companion wheel opens instead (`crate::companion_wheel`).
            if g.has_companion_wheel(actor) {
                if g.open_companion_wheel(actor) {
                    self.skip.insert(i);
                    info!("companion wheel: the player activates {}: the wheel opens", g.data.name(actor));
                    done = Some(ByHand::Wheel);
                    continue;
                }
                info!("companion wheel: {} is a teammate, but a menu or conversation is open: talked to instead", g.data.name(actor));
            }
            // Asleep in its bed: it wakes and gets up first; the conversation starts
            // once it is up ([`Runtime::talk_when_awake`]; `Game::wake`). An actor still
            // in its bed never talks [design, #7366]: activated again while its wake talk
            // is pending, the activation is swallowed and the pending talk kept; another
            // sleeper woken meanwhile takes the one pending talk over, so the first does
            // not open a conversation later.
            if g.asleep(actor) {
                self.skip.insert(i);
                let pending = g.wake_talk.is_some_and(|(woken, _)| woken == actor);
                let request = match self.wake_talk_request.filter(|_| pending) {
                    Some(request) => {
                        info!("dialogue: the player talks to {} again, still getting up: it talks once it is up", g.data.name(actor));
                        request
                    }
                    None => {
                        if !pending {
                            g.wake(actor);
                            g.wake_talk = Some((actor, g.time));
                        }
                        let request = WakeTalkId::next();
                        self.wake_talk_request = Some(request);
                        info!("dialogue: the player talks to {}, asleep: it wakes and gets up first", g.data.name(actor));
                        request
                    }
                };
                done = Some(ByHand::Woken(request));
                continue;
            }
            // A script's `Activate Player` on it: the script's scene, not held by the
            // co-op story gate (`Game::script_talks`).
            let scripted = g.script_talks.iter().position(|t| *t == actor).map(|k| g.script_talks.remove(k)).is_some();
            let started = if scripted {
                g.start_script_dialogue(actor, None).map(|info| (info, None))
            } else {
                g.start_dialogue_with_serial(actor, None)
            };
            match started {
                Ok((info, serial)) => {
                    // The activation's own effect (the "nothing to say" line) is void.
                    self.skip.insert(i);
                    if g.dialogue.is_some() {
                        info!("dialogue: the player talks to {}: its greeting is {}", g.data.name(actor), g.data.name(info));
                        done = Some(ByHand::Talk(serial));
                    } else if g.party.opening.is_some() {
                        info!("dialogue: the player talks to {}: the host is asked", g.data.name(actor));
                        done = done.or(Some(ByHand::Greeted));
                    } else {
                        info!("dialogue: {} says its greeting {} at the player (a Goodbye line: no conversation)", g.data.name(actor), g.data.name(info));
                        done = done.or(Some(ByHand::Greeted));
                    }
                }
                Err(e) => {
                    // Unconscious: the corner says so instead of "nothing to say"
                    // (`EventKind::TalkedToUnconscious`, docs/spec-notes/unconscious.md §3).
                    if g.is_out_cold(actor) {
                        self.skip.insert(i);
                    }
                    // A co-op host's story NPC waiting for the other players
                    // (`Game::story_gate`): the host's corner says so instead (`coop_progress::story_wait_notice`).
                    if g.coop_story_wait.as_ref().is_some_and(|w| w.actor == g.talker(actor).0) {
                        self.skip.insert(i);
                    }
                    info!("dialogue: no conversation: {e}");
                }
            }
        }
        // None carried to a later activation by hand.
        self.game.script_talks.clear();
        done
    }

    /// The conversation with an actor the player woke ([`ByHand::Woken`]) starts once it
    /// is off its bed (getting off played), or after [`WAKE_TALK_SECONDS`] whatever
    /// the engine did; not while a menu or another conversation holds the game.
    pub(crate) fn talk_when_awake(&mut self) {
        let g = &mut self.game;
        let Some((actor, since)) = g.wake_talk else { return };
        if g.dialogue.is_some() || g.in_menu() {
            return;
        }
        let up = g.furniture_use(actor).is_none();
        if !up && g.time - since < WAKE_TALK_SECONDS {
            return;
        }
        g.wake_talk = None;
        let request = self.wake_talk_request.take();
        match g.start_dialogue_with_serial(actor, None) {
            Ok((info, serial)) if g.dialogue.is_some() => {
                self.wake_talk_opened = serial.filter(|&id| id == g.dialogue_serial).zip(request).map(|(id, request)| (request, id));
                info!("dialogue: {} is up after {:.1} s{}: the player talks to it, its greeting is {}", g.data.name(actor), g.time - since, if up { "" } else { " (still on its bed)" }, g.data.name(info))
            }
            Ok((info, _)) => info!("dialogue: {} is up and says its greeting {} at the player (a Goodbye line: no conversation)", g.data.name(actor), g.data.name(info)),
            Err(e) => info!("dialogue: {} is up, no conversation: {e}", g.data.name(actor)),
        }
    }

    /// The dialogue serial opened by this wake request, once the actor has greeted.
    pub fn wake_talk_conversation(&self, request: WakeTalkId) -> Option<u32> {
        self.wake_talk_opened.filter(|(id, _)| *id == request).map(|(_, serial)| serial)
    }

    /// The Sleep menu opens for the player lying on `bed`: a bed with an OnActivate
    /// block is activated by the player again, without its default action (the player
    /// is on it already). Returns whether a block ran.
    ///
    /// [engineering choice] The game's bed script (FalloutNV.esm SCPT 0x000B5431) notes
    /// the activation in a variable that its next GameMode frame clears, and gives Well
    /// Rested only if it sees the player sleeping in a menu before that: in the original
    /// the menu must therefore open with the activation [hypothesis]. In NVForever the
    /// player lies down first and the menu opens seconds later, so the activation is
    /// told again when it does (docs/spec-notes/wait-menu.md §8).
    pub(crate) fn bed_activated_for_sleep(&mut self, bed: FormId) -> bool {
        let g = &mut self.game;
        if !g.ref_script(bed).and_then(|s| g.data.script(s)).is_some_and(|u| u.has_block(event::ON_ACTIVATE)) {
            return false;
        }
        let from = g.events.len();
        if let Err(e) = g.activate(FormId::PLAYER_REF, bed, ActMode::Hand) {
            warn!("wait menu: the bed's OnActivate block: {e}");
        }
        let again = g.events.iter().enumerate().skip(from).filter(|(_, e)| matches!(&e.kind, EventKind::Activated { reference, .. } if *reference == bed)).map(|(i, _)| i);
        self.skip.extend(again);
        true
    }

    /// Something the player does to the game between ticks (a choice on the dialogue
    /// screen, a skipped response): inventory changes the menus made are seen first, and
    /// what the action's scripts change is the scripts' own.
    pub fn player_action<R>(&mut self, f: impl FnOnce(&mut Game<'static>) -> R) -> R {
        self.observe_inventory();
        let r = f(&mut self.game);
        self.snapshot_inventory();
        r
    }

    /// The player activates `r` as E does, wherever the crosshair is (test aids). Nobody
    /// else applies a default action's outcome here: its trace events become effects like
    /// a script's.
    pub fn activate_as_player(&mut self, r: FormId) -> Result<ByHand, String> {
        let from = self.game.events.len();
        let done = self.by_hand(r)?;
        if !matches!(done, ByHand::Talk(_) | ByHand::Greeted | ByHand::Wheel) {
            self.skip.retain(|&i| i < from);
        }
        Ok(done)
    }

    /// One test-aid step (`walk:` is the caller's: it needs physics).
    fn aid(&mut self, a: &ScriptAid) -> Result<(), String> {
        use fnv_game::runner::resolve;
        let g = &mut self.game;
        match a {
            ScriptAid::Start(q) => {
                let q = resolve(g, q)?;
                g.start_quest(q);
            }
            ScriptAid::Combat(a, t) => {
                let (a, t) = (resolve(g, a)?, resolve(g, t)?);
                g.start_combat(a, t);
            }
            ScriptAid::MoveTo(r, m, off) => {
                let (r, m) = (resolve(g, r)?, resolve(g, m)?);
                let ctx = fnv_game::functions::Ctx { unit: "test aid".into(), opcode: MOVE_TO, on: Some(r), self_ref: Some(r), action_ref: None, quest: None, inst: None, in_condition: false };
                let args: Vec<ArgValue> = std::iter::once(ArgValue::Value(Value::Ref(m.0))).chain(off.iter().map(|v| ArgValue::Value(Value::Num(f64::from(*v))))).collect();
                // A MoveTo the game refuses fails the aid, as a `call:` does (#2841: a
                // scenario's forbid on failed steps must see it). Only the aid's own call
                // counts: a script the move sets off (a destination's OnLoad) may fail a
                // call of its own in the same frame.
                let from = g.events.len();
                g.call_function(&ctx, &args);
                let opcode = format!("0x{MOVE_TO:04X}");
                let own = |k: &EventKind| matches!(k, EventKind::CallFailed { unit, opcode: o, .. } if unit == "test aid" && *o == opcode);
                if let Some(EventKind::CallFailed { error, .. }) = g.events[from..].iter().map(|e| &e.kind).find(|k| own(k)) {
                    return Err(format!("MoveTo: {error}"));
                }
            }
            ScriptAid::Stop(q) => {
                let q = resolve(g, q)?;
                g.stop_quest(q);
            }
            ScriptAid::Stage(q, s) => {
                let q = resolve(g, q)?;
                g.set_stage(q, *s);
            }
            ScriptAid::Objective(q, i) => {
                let q = resolve(g, q)?;
                g.set_objective(q, *i, Some(true), None);
            }
            ScriptAid::ObjectiveDone(q, i) => {
                let q = resolve(g, q)?;
                g.set_objective(q, *i, None, Some(true));
            }
            ScriptAid::Info(i, speaker) => {
                let i = resolve(g, i)?;
                let sp = speaker.as_deref().map(|s| resolve(g, s)).transpose()?;
                g.run_info(i, sp, true)?;
            }
            ScriptAid::Button(b) => {
                if !self.answer(Some(*b)) {
                    return Err("no script menu or message box to answer with that button".into());
                }
            }
            ScriptAid::Close => {
                if !self.answer(None) {
                    return Err("no script menu or message box is open".into());
                }
            }
            ScriptAid::Message(m) => {
                let m = resolve(g, m)?;
                let def = g.data.messages.get(&m).ok_or_else(|| format!("{} is not a message", g.data.name(m)))?;
                let (text, buttons, is_box) = (def.text.clone(), def.buttons.clone(), def.message_box);
                let hidden = g.hidden_buttons(m, None);
                g.emit(EventKind::MessageShown { message: m, text, buttons: buttons.clone(), hidden });
                if is_box || !buttons.is_empty() {
                    g.show_box(m);
                }
            }
            ScriptAid::Menu(code) => g.open_menu(*code),
            ScriptAid::Activate(r) => {
                let r = resolve(g, r)?;
                let water = g.drink_water(r);
                if let ByHand::Default(a) = self.activate_as_player(r)? {
                    debug!("test aid: activated {r}: {:?}", a.outcome);
                    if let Some(w) = water {
                        info!("test aid: the player drinks from {r}: water {w}");
                    }
                }
            }
            ScriptAid::Kill(r) => {
                let r = resolve(g, r)?;
                if !g.kill(r, Some(FormId::PLAYER_REF)) {
                    return Err(format!("{r} is dead already"));
                }
                info!("test aid: the player killed {r}");
            }
            ScriptAid::Challenge(c, p) => {
                let c = resolve(g, c)?;
                if !g.set_challenge_progress(c, *p) {
                    return Err(format!("{} is not a challenge", g.data.name(c)));
                }
                info!("test aid: challenge {} at {}", g.data.name(c), g.player.challenges[&c].progress);
            }
            ScriptAid::Enable(r) => {
                let r = resolve(g, r)?;
                let ctx = fnv_game::functions::Ctx { unit: "test aid".into(), opcode: 0x1021, on: Some(r), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
                g.call_function(&ctx, &[]);
            }
            ScriptAid::SayTo(speaker, target, topic, no_look) => {
                let (speaker, target, topic) = (resolve(g, speaker)?, resolve(g, target)?, resolve(g, topic)?);
                let ctx = fnv_game::functions::Ctx { unit: "test aid".into(), opcode: SAY_TO, on: Some(speaker), self_ref: Some(speaker), action_ref: None, quest: None, inst: None, in_condition: false };
                let flag = if *no_look { 1.0 } else { 0.0 };
                g.call_function(&ctx, &[ArgValue::Value(Value::Ref(target.0)), ArgValue::Value(Value::Ref(topic.0)), ArgValue::Value(Value::Num(0.0)), ArgValue::Value(Value::Num(flag))]);
                if !g.speech.iter().any(|s| s.speaker == speaker && s.target == Some(target)) {
                    return Err(format!("{} has no line of {} to say to {}", g.data.name(speaker), g.data.name(topic), g.data.name(target)));
                }
            }
            ScriptAid::PlayGroup(r, group, flag) => {
                let r = resolve(g, r)?;
                let code = match group.parse::<u16>() {
                    Ok(c) => c,
                    Err(_) => g.anim_group_code(group).ok_or_else(|| format!("{group} is not an animation group"))?,
                };
                let ctx = fnv_game::functions::Ctx { unit: "test aid".into(), opcode: PLAY_GROUP, on: Some(r), self_ref: Some(r), action_ref: None, quest: None, inst: None, in_condition: false };
                g.call_function(&ctx, &[ArgValue::Enum(code), ArgValue::Value(Value::Num(f64::from(*flag)))]);
            }
            ScriptAid::PlayIdle(r, idle) => {
                let (r, idle) = (resolve(g, r)?, resolve(g, idle)?);
                if !g.ask_idle(r, idle, fnv_game::idles::IdleSource::Script) {
                    return Err(format!("{} does not play {}", g.data.name(r), g.data.name(idle)));
                }
            }
            ScriptAid::Call(on, func, args) => {
                let on = if on == "-" { None } else { Some(resolve(g, on)?) };
                let Some(opcode) = g.data.table.by_name(func) else {
                    // An extender's function has no number in the table: called by name, as a
                    // compiled script's does (`fnv_extender::nvse::call`, in lower case). Numbers and
                    // quoted strings as below, anything else a reference.
                    use fnv_script::vm::XVal;
                    let mut values = Vec::new();
                    for a in args {
                        values.push(match a.parse::<f64>() {
                            Ok(n) => XVal::Num(n),
                            Err(_) if a.len() >= 2 && a.starts_with('"') && a.ends_with('"') => XVal::Str(a[1..a.len() - 1].to_string()),
                            Err(_) => XVal::Ref(resolve(g, a)?.0),
                        });
                    }
                    let ctx = fnv_game::game::RunCtx { self_ref: on, ..Default::default() };
                    // The caller, as a compiled script's call names its own (`Game::other`):
                    // not the last script's (TogglePipBoy logs it, issue #5713).
                    (g.other.plugin, g.other.script) = ("test aid".to_string(), None);
                    return match fnv_extender::nvse::call(g, &ctx, &func.to_ascii_lowercase(), on, &values) {
                        Some(Ok(value)) => {
                            info!("script: test aid calls {func}{} = {value:?}", on.map(|r| format!(" on {}", g.data.name(r))).unwrap_or_default());
                            Ok(())
                        }
                        Some(Err(error)) => Err(format!("{func}: {error}")),
                        // One the script machine holds itself (MessageBoxEx): a line of script,
                        // as the console's. A line that compiles but stops on an error when it
                        // runs (a `ScriptError` in the trace) fails the aid, so a scenario's
                        // `call:` cannot pass on a line that did nothing.
                        None => {
                            let from = g.events.len();
                            match g.run_source(&format!("{func} {}", args.join(" ")), ctx) {
                                Ok(_) => match g.events[from..].iter().find_map(|e| match &e.kind {
                                    EventKind::ScriptError { error, .. } => Some(error.clone()),
                                    _ => None,
                                }) {
                                    Some(error) => Err(format!("{func}: {error}")),
                                    None => {
                                        info!("script: test aid calls {func}{}", on.map(|r| format!(" on {}", g.data.name(r))).unwrap_or_default());
                                        Ok(())
                                    }
                                },
                                Err(e) => Err(format!("{func} is not a script function: {e}")),
                            }
                        }
                    };
                };
                let mut values = Vec::new();
                for a in args {
                    values.push(match a.parse::<f64>() {
                        Ok(n) => ArgValue::Value(Value::Num(n)),
                        // An axis (Rotate, SetAngle): X, Y or Z.
                        Err(_) if matches!(a.as_str(), "x" | "y" | "z" | "X" | "Y" | "Z") => ArgValue::Axis(a.chars().next().unwrap_or('Z').to_ascii_uppercase()),
                        // A string ("…" in the aid; no comma or colon inside).
                        Err(_) if a.len() >= 2 && a.starts_with('"') && a.ends_with('"') => ArgValue::Str(a[1..a.len() - 1].to_string()),
                        Err(_) => ArgValue::Value(Value::Ref(resolve(g, a)?.0)),
                    });
                }
                let ctx = fnv_game::functions::Ctx { unit: "test aid".into(), opcode, on, self_ref: on, action_ref: None, quest: None, inst: None, in_condition: false };
                let from = g.events.len();
                let value = g.call_function(&ctx, &values);
                if let Some(EventKind::CallFailed { error, .. }) = g.events[from..].iter().map(|e| &e.kind).find(|k| matches!(k, EventKind::CallFailed { .. })) {
                    return Err(format!("{func}: {error}"));
                }
                // What it returned, for the smoke checks of what functions answer.
                let value = match value {
                    Value::Num(x) => format!("{x}"),
                    Value::Ref(f) => format!("{f:08X}"),
                };
                info!("script: test aid calls {func}{} = {value}", on.map(|r| format!(" on {}", g.data.name(r))).unwrap_or_default());
            }
            ScriptAid::Damage(r, value, amount) => {
                let r = resolve(g, r)?;
                let code = fnv_game::functions::av_code(g, value)?;
                fnv_game::functions::add_actor_value_damage(g, r, code, *amount);
                let now = fnv_game::functions::actor_value(g, r, code)?;
                info!("test aid: {} {value} damaged by {amount}: now {now:.1}", g.data.name(r));
            }
            ScriptAid::SetAv(r, value, v) => {
                let r = resolve(g, r)?;
                let code = fnv_game::functions::av_code(g, value)?;
                fnv_game::functions::set_actor_value_current(g, r, code, *v)?;
                info!("test aid: {} {value} set to {v}", g.data.name(r));
            }
            ScriptAid::Hardcore(on) => {
                g.set_hardcore(*on);
                info!("test aid: Hardcore mode {}", if *on { "on" } else { "off" });
            }
            ScriptAid::Perk(p) => {
                let p = resolve(g, p)?;
                if !g.data.is_perk(p) {
                    return Err(format!("{} is not a perk", g.data.name(p)));
                }
                *g.player.perks.entry(p).or_default() += 1;
                info!("test aid: the player has the perk {}", g.data.name(p));
            }
            ScriptAid::Walk(_) => unreachable!("handled by the caller"),
            ScriptAid::Var(of, var, value) => {
                let f = resolve(g, of)?;
                let (key, script) = g.instance_of(f).ok_or_else(|| format!("{of} runs no script"))?;
                let index = g.data.script(script).and_then(|c| c.var_index(var)).ok_or_else(|| format!("{of} has no variable {var}"))?;
                g.store(key, Some(script), index, Value::Num(*value), "test aid", false);
                if let InstKey::Quest { quest } = key {
                    debug!("script: test aid set {}.{var} = {value}", g.data.name(quest));
                }
            }
        }
        Ok(())
    }
}

/// What an activation by hand did.
pub enum ByHand {
    /// The target's OnActivate block ran instead of the default action (its effects
    /// arrive with the frame's script events).
    Script,
    /// The default action ran (no OnActivate block, or scripts are off).
    Default(Activation),
    /// The target is an actor with a greeting: a conversation with it started
    /// (`crate::dialogue` shows it). The serial identifies a conversation this activation
    /// opened itself, when there was one.
    Talk(Option<u32>),
    /// The target is an actor whose greeting has the Goodbye flag: it said the line at
    /// the player and no conversation started (`Runtime::talk_after`). Also a party guest's
    /// ask, until the host answers it (`fnv_game::coop_party`, `PartyState::opening`).
    Greeted,
    /// The player's perks offer choices on the target: their list opened
    /// (`fnv_game::activate_choices`, `crate::script_hud`).
    Choices,
    /// The target is the player's teammate: the companion wheel opened
    /// (`crate::companion_wheel`).
    Wheel,
    /// The target is a destroyed door or activator: nothing happened
    /// (`fnv_game::Game::activation_refused`).
    Refused,
    /// The target is an actor asleep in its bed: it wakes and gets up, and the
    /// conversation starts once it is up (`Runtime::talk_when_awake`).
    Woken(WakeTalkId),
}

/// Identifies one activation that asked an actor to get up and talk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WakeTalkId(u64);

impl WakeTalkId {
    fn next() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The longest wait for a woken actor to get off its bed before the conversation starts
/// anyway, seconds of game time [our choice: the getting-off clips of beds last a few
/// seconds].
pub const WAKE_TALK_SECONDS: f64 = 8.0;

/// The player talks to `target` through bars or a fence (`Runtime::talk_only`): only
/// the conversation opens. Without the scripts there is none.
pub fn talk_by_hand(script: Option<&mut ScriptState>, sim: &mut SimState, target: u32) -> Result<ByHand, String> {
    match script.and_then(|s| s.rt.as_mut()) {
        Some(rt) => with_world(rt, sim, |rt| rt.talk_only(FormId(target))),
        None => Err("the scripts are not running".into()),
    }
}

/// The perks' choices alone on `target` (`Runtime::choices_only`): whether their list
/// opened.
pub fn choices_by_hand(script: Option<&mut ScriptState>, sim: &mut SimState, target: u32) -> bool {
    script.and_then(|s| s.rt.as_mut()).is_some_and(|rt| with_world(rt, sim, |rt| rt.choices_only(FormId(target))))
}

/// A living creature shown by name only whose script has an OnActivate block
/// (`Runtime::script_only`, #3669): runs its OnActivate block while keeping the default
/// activation behind it "nothing". `None` when scripts are off or `target` has no
/// OnActivate block.
pub fn script_activate_by_hand(script: Option<&mut ScriptState>, sim: &mut SimState, target: u32) -> Option<Result<ByHand, String>> {
    script.and_then(|s| s.rt.as_mut()).and_then(|rt| with_world(rt, sim, |rt| rt.script_only(FormId(target))))
}

/// The player activates `target` by hand (E): through the scripts when they run.
pub fn activate_by_hand(script: Option<&mut ScriptState>, sim: &mut SimState, target: u32) -> Result<ByHand, String> {
    hand(script, sim, target, false)
}

/// [`activate_by_hand`] on a load door whose far side can be staged (seamless doors,
/// `crate::seamless`) [design, #5771]: its default action reports the teleport but
/// leaves the player where they are, and nothing of the arrival happens; the crossing
/// moves them and completes it (`Game::complete_door_crossing`). Its Activated event still
/// goes into `Runtime::skip`, so no `DoorTravel` comes of it (`script_events`). A door
/// whose OnActivate block runs instead is not deferred: an `Activate` in it moves the
/// simulation's player at once, and `run_scripts` crosses into the place staged and ready
/// behind it (`seamless::Staged::cross_scripted`), or sends that travel behind black.
pub fn activate_by_hand_deferred(script: Option<&mut ScriptState>, sim: &mut SimState, target: u32) -> Result<ByHand, String> {
    hand(script, sim, target, true)
}

/// [`activate_by_hand`]; `defer_door` as in [`activate_by_hand_deferred`].
fn hand(script: Option<&mut ScriptState>, sim: &mut SimState, target: u32, defer_door: bool) -> Result<ByHand, String> {
    match script.and_then(|s| s.rt.as_mut()) {
        Some(rt) => with_world(rt, sim, |rt| rt.by_hand_with(FormId(target), defer_door)),
        None => {
            let opts = ActivateOpts { scripted: false, defer_teleport: defer_door };
            sim.world.activate_with(FormId::PLAYER_REF, FormId(target), opts).map(ByHand::Default).map_err(|e| e.to_string())
        }
    }
}

/// Preserve the committed item and quantity even if OnAdd or a later script
/// consumes the entire stack before the engine reports the reference change.
pub(crate) fn scripted_pickups(events: &[Event], skip: &BTreeSet<usize>) -> Vec<RefChanged> {
    let mut pickups = Vec::new();
    for (index, e) in events.iter().enumerate() {
        // By-hand activations already publish their committed pickup in activate.rs.
        if skip.contains(&index) {
            continue;
        }
        let EventKind::Activated { reference, by, outcome: Some(value) } = &e.kind else { continue };
        if value["result"] != "picked_up" {
            continue;
        }
        let Some(activation) = crate::script_events::activation_from_json(value) else { continue };
        let fnv_sim::world::Outcome::PickedUp { item, count, .. } = activation.outcome else { continue };
        let change = RefChanged { transfer: Some((item, count)), ..RefChanged::picked_up(reference.0, by.0) };
        pickups.push(change);
    }
    pickups
}

// ---- effects context -----------------------------------------------------------------

/// The references each reference is the enable parent of, from the plugins' placements.
fn enable_children_index(refs: &RefTable) -> HashMap<FormId, Vec<FormId>> {
    let mut children: HashMap<FormId, Vec<FormId>> = HashMap::new();
    for (id, p) in &refs.refs {
        if let Some(ep) = p.enable_parent {
            children.entry(ep.reference).or_default().push(*id);
        }
    }
    children
}

/// The references `r` is the enable parent of, at every level (`r` itself left out).
fn enable_children(children: &HashMap<FormId, Vec<FormId>>, r: FormId) -> Vec<FormId> {
    let mut out = Vec::new();
    let mut todo = vec![r];
    let mut seen = BTreeSet::from([r]);
    while let Some(p) = todo.pop() {
        for &c in children.get(&p).map_or(&[][..], |v| v.as_slice()) {
            if seen.insert(c) {
                out.push(c);
                todo.push(c);
            }
        }
    }
    out
}

struct PlayCtx<'a> {
    sim: &'a SimState,
    data: &'a GameData,
    index: &'a WorldIndex,
    children: &'a HashMap<FormId, Vec<FormId>>,
    quests: &'a std::collections::BTreeMap<FormId, fnv_game::quest::QuestState>,
    /// The game, for what scripts changed of a form (SetMessageFlags, SetMessageDisplayTime).
    game: &'a Game<'static>,
}

impl PlayCtx<'_> {
    fn display(&self, form: FormId) -> String {
        let base = self.sim.base_of(form.0).unwrap_or(form);
        self.sim.name(base).map(std::borrow::Cow::into_owned).unwrap_or_else(|| self.data.name(form))
    }
}

impl EffectCtx for PlayCtx<'_> {
    fn name(&self, form: FormId) -> String {
        self.display(form)
    }

    fn tweaks(&self) -> Option<&fnv_game::tweaks::Tweaks> {
        Some(&self.game.tweaks)
    }

    fn is_actor_base(&self, base: FormId) -> bool {
        fnv_game::ai::is_actor_base(self.sim.world.forms, base)
    }

    fn setting_text(&self, name: &str) -> Option<String> {
        match self.sim.forms.settings.get(&name.to_ascii_lowercase()) {
            Some(fnv_sim::settings::Setting::Str(s)) => Some(s.clone()),
            _ => None,
        }
    }

    fn objective_text(&self, quest: FormId, index: i32) -> Option<String> {
        // SetObjectiveText's first (`fnv_extender::nvse_jip10`).
        self.game.objective_text(quest, index).map(|t| self.game.expand_codes(&t))
    }

    fn quest_title(&self, quest: FormId) -> Option<String> {
        self.data.quests.get(&quest)?.name.clone().filter(|n| !n.trim().is_empty())
    }

    fn quest_listed(&self, quest: FormId, besides: &[i32]) -> bool {
        let Some(q) = self.quests.get(&quest) else { return false };
        q.objectives.iter().any(|(i, o)| (o.displayed || o.completed) && !besides.contains(i))
    }

    fn is_message_box(&self, message: FormId) -> bool {
        self.data.messages.contains_key(&message) && self.game.message_flags(message) & 1 != 0
    }

    fn message_look(&self, message: FormId) -> (Option<String>, Option<f32>) {
        let Some(m) = self.data.messages.get(&message) else { return (None, None) };
        (m.icon.and_then(|i| self.data.menu_icons.get(&i).cloned()), self.game.message_seconds(message).map(|s| s as f32))
    }

    fn skill_name(&self, code: u16) -> String {
        let info = self.data.actor_value_info(code);
        let name = info.map(|i| i.name.clone()).filter(|n| !n.trim().is_empty());
        name.unwrap_or_else(|| fnv_game::functions::AV_NAMES.get(code as usize).copied().unwrap_or("?").to_string())
    }

    fn pops_in(&self, r: FormId) -> bool {
        self.sim.refs.refs.get(&r).and_then(|p| p.enable_parent).is_some_and(|ep| ep.pop_in)
    }

    fn enable_children(&self, r: FormId) -> Vec<FormId> {
        enable_children(self.children, r)
    }

    fn player_heading_deg(&self) -> f32 {
        self.sim.world.peek(FormId::PLAYER_REF).map_or(0.0, |s| s.rot[2].to_degrees().rem_euclid(360.0))
    }

    fn player_pitch_deg(&self) -> Option<f32> {
        // The simulation's X angle is positive looking down (`player::sim_pitch`).
        self.sim.world.peek(FormId::PLAYER_REF).map(|s| -s.rot[0].to_degrees())
    }

    fn destination(&self, cell: Option<FormId>) -> Destination {
        outcome::destination(self.index, cell)
    }

    fn activation_effects(&self, a: &Activation, target: FormId) -> Vec<Effect> {
        outcome::effects(a, target.0, &self.display(target), self.index, |id| self.display(id))
    }

    fn is_furniture(&self, r: FormId) -> bool {
        self.sim.base_of(r.0).and_then(|b| self.sim.forms.get(b)).is_some_and(|b| matches!(b.data, fnv_sim::forms::BaseData::Furniture))
    }

    fn is_terminal(&self, r: FormId) -> bool {
        self.sim.base_of(r.0).and_then(|b| self.sim.forms.get(b)).is_some_and(|b| &b.sig == b"TERM")
    }
}

/// The response texts (NAM1) of a dialogue line, in order.
/// The response texts (NAM1) of a dialogue line, in the record's order.
pub(crate) fn responses(play: &PlayWorld, info: FormId) -> Vec<String> {
    let Some((pi, rec)) = fnv_world::fields::winner(play.lo, info.0) else { return Vec::new() };
    let Ok(f) = fnv_world::fields::Fields::new(rec, pi, play.schema) else { return Vec::new() };
    f.subs.iter().filter(|s| &s.sig == b"NAM1").filter_map(|s| f.decode(s)).filter_map(|v| v.as_str().map(str::to_string)).collect()
}

// ---- trace log -------------------------------------------------------------------------

struct TraceFile(std::fs::File);

impl std::io::Write for TraceFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }

    fn write_vectored(&mut self, bufs: &[std::io::IoSlice<'_>]) -> std::io::Result<usize> {
        self.0.write_vectored(bufs)
    }
}

impl Drop for TraceFile {
    fn drop(&mut self) {
        // BufWriter attempts its final flush before dropping this guard. Release
        // ownership explicitly:
        // another thread's fork may still hold a duplicate until its child execs.
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
impl TraceFile {
    fn try_clone(&self) -> std::io::Result<std::fs::File> {
        self.0.try_clone()
    }
}

struct TraceLog {
    out: std::io::BufWriter<TraceFile>,
    path: PathBuf,
    lines: u64,
}

impl TraceLog {
    fn create(path: &std::path::Path) -> std::io::Result<TraceLog> {
        fnv_install::guard_write(path, None).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let (path, file) = Self::create_owned(path)?;
        let mut out = std::io::BufWriter::new(file);
        let head = serde_json::json!({"format": "nvforever.play.script_log/1",
            "processId": std::process::id(),
            "events": "one fnv.script.trace/1 event per line (frame, kind, ...), with t = seconds since scripts started and gt = game time (Game::time); aid, menu_answer and controls lines; a final line at exit"});
        writeln!(out, "{head}")?;
        out.flush()?;
        Ok(TraceLog { out, path, lines: 0 })
    }

    fn create_owned(requested: &std::path::Path) -> std::io::Result<(PathBuf, TraceFile)> {
        for attempt in 0..64 {
            let path = if attempt == 0 {
                requested.to_path_buf()
            } else {
                let mut name = requested.file_stem().unwrap_or_default().to_os_string();
                name.push(format!("-{}-{attempt}", std::process::id()));
                if let Some(ext) = requested.extension() {
                    name.push(".");
                    name.push(ext);
                }
                requested.with_file_name(name)
            };
            // Opening must not truncate: only the handle that acquires the OS lock
            // owns this destination. Keep that handle locked inside the BufWriter.
            let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)?;
            match file.try_lock() {
                Ok(()) => {
                    let file = TraceFile(file);
                    file.0.set_len(0)?;
                    return Ok((path, file));
                }
                Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(std::fs::TryLockError::Error(error)) => return Err(error),
            }
        }
        Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "all process trace filenames within the 64-file safety budget are locked"))
    }

    fn write(&mut self, v: &serde_json::Value) {
        if writeln!(self.out, "{v}").is_ok() {
            self.lines += 1;
        }
    }
}

#[cfg(test)]
mod trace_ownership_tests {
    use super::TraceLog;
    use std::io::Write;

    #[test]
    fn overlapping_trace_writers_never_truncate_or_share_the_requested_file() {
        let root = std::env::temp_dir().join(format!("nvf-owned-trace-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let path = root.join("script-trace.jsonl");
        let mut parent = TraceLog::create(&path).unwrap();
        parent.write(&serde_json::json!({"kind":"before-load"}));
        parent.out.flush().unwrap();
        let mut child = TraceLog::create(&path).unwrap();
        assert_ne!(parent.path, child.path);
        child.write(&serde_json::json!({"kind":"successor"}));
        parent.write(&serde_json::json!({"kind":"parent-exit"}));
        parent.out.flush().unwrap();
        child.out.flush().unwrap();
        let parent_path = parent.path.clone();
        let child_path = child.path.clone();
        // Windows file locks also exclude reads through another handle. Inspect the
        // completed traces after both owning handles have been closed.
        drop((parent, child));
        let parent_bytes = std::fs::read_to_string(&parent_path).unwrap();
        let child_bytes = std::fs::read_to_string(&child_path).unwrap();
        for bytes in [&parent_bytes, &child_bytes] {
            assert!(!bytes.contains('\0'));
            for line in bytes.lines() { serde_json::from_str::<serde_json::Value>(line).unwrap(); }
        }
        assert!(parent_bytes.contains("before-load") && parent_bytes.contains("parent-exit"));
        assert!(!parent_bytes.contains("successor"));
        assert!(child_bytes.contains("successor") && !child_bytes.contains("parent-exit"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_trace_runs_reuse_and_truncate_the_exact_requested_path() {
        let root = std::env::temp_dir().join(format!("nvf-sequential-trace-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("script-trace.jsonl");
        std::fs::write(&path, b"stale prior-run bytes that are not JSON\n").unwrap();
        for run in ["first-owned-run", "second-owned-run"] {
            let mut trace = TraceLog::create(&path).unwrap();
            assert_eq!(trace.path, path);
            trace.write(&serde_json::json!({"kind":run}));
            drop(trace);
            let bytes = std::fs::read_to_string(&path).unwrap();
            let rows: Vec<serde_json::Value> = bytes.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0]["format"], "nvforever.play.script_log/1");
            assert_eq!(rows[1]["kind"], run);
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "finished runs must not accumulate suffixed files");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dropped_trace_writer_releases_ownership_while_a_duplicate_handle_remains_open() {
        let root = std::env::temp_dir().join(format!("nvf-duplicate-trace-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let path = root.join("script-trace.jsonl");
        let mut first = TraceLog::create(&path).unwrap();
        let duplicate = first.out.get_ref().try_clone().unwrap();
        first.write(&serde_json::json!({"kind":"finished-owner"}));
        let overlapping = TraceLog::create(&path).unwrap();
        assert_ne!(overlapping.path, path, "the trace writer still owns the requested file");
        drop(overlapping);
        drop(first);

        // A duplicate models the descriptor retained between another thread's fork
        // and exec. Its lifetime must not extend the finished trace's ownership.
        let mut next = TraceLog::create(&path).unwrap();
        assert_eq!(next.path, path, "a duplicate handle must not retain a finished writer's lock");
        next.write(&serde_json::json!({"kind":"replacement-owner"}));
        drop(next);
        let bytes = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<serde_json::Value> = bytes.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["format"], "nvforever.play.script_log/1");
        assert_eq!(rows[0]["processId"], std::process::id());
        assert_eq!(rows[1]["kind"], "replacement-owner");
        assert!(!bytes.contains("finished-owner") && !bytes.contains('\0'));
        drop(duplicate);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn overlapping_trace_processes_hold_locks_until_their_writers_close() {
        const TEST: &str = "script::trace_ownership_tests::overlapping_trace_processes_hold_locks_until_their_writers_close";
        const CHILD: &str = "NVF_OWNED_TRACE_TEST_CHILD";
        if let Some(path) = std::env::var_os(CHILD) {
            let args: Vec<_> = std::env::args().collect();
            assert!(args.iter().any(|arg| arg == TEST) && args.iter().any(|arg| arg == "--exact"));
            let requested = std::path::PathBuf::from(path);
            let mut trace = TraceLog::create(&requested).unwrap();
            assert_ne!(trace.path, requested, "the parent process still owns the requested file");
            trace.write(&serde_json::json!({"kind":"child-only"}));
            let selected = trace.path.clone();
            drop(trace);
            println!("OWNED_TRACE_CHILD_PATH={}", selected.display());
            return;
        }
        let root = std::env::temp_dir().join(format!("nvf-process-trace-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let path = root.join("script-trace.jsonl");
        let mut parent = TraceLog::create(&path).unwrap();
        parent.write(&serde_json::json!({"kind":"parent-before-child"}));
        parent.out.flush().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap()).args([TEST, "--exact", "--nocapture"]).env(CHILD, &path).output().unwrap();
        assert!(output.status.success(), "child failed: {}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8(output.stdout).unwrap();
        let child_path = stdout.lines().find_map(|line| line.split_once("OWNED_TRACE_CHILD_PATH=").map(|(_, path)| path)).map(std::path::PathBuf::from).expect("child path receipt");
        assert_eq!(child_path.parent(), Some(root.as_path()));
        assert_ne!(child_path, path);
        parent.write(&serde_json::json!({"kind":"parent-after-child"}));
        drop(parent);
        let parent_bytes = std::fs::read_to_string(&path).unwrap();
        let child_bytes = std::fs::read_to_string(&child_path).unwrap();
        let parent_head: serde_json::Value = serde_json::from_str(parent_bytes.lines().next().unwrap()).unwrap();
        let child_head: serde_json::Value = serde_json::from_str(child_bytes.lines().next().unwrap()).unwrap();
        assert_eq!(parent_head["processId"], std::process::id());
        assert_ne!(child_head["processId"], parent_head["processId"]);
        for bytes in [&parent_bytes, &child_bytes] {
            assert!(!bytes.contains('\0'));
            for line in bytes.lines() { serde_json::from_str::<serde_json::Value>(line).unwrap(); }
        }
        assert!(parent_bytes.contains("parent-before-child") && parent_bytes.contains("parent-after-child"));
        assert!(!parent_bytes.contains("child-only"));
        assert!(child_bytes.contains("child-only") && !child_bytes.contains("parent-before-child"));
        // Dropping the writer releases ownership without a sidecar lock.
        let mut next = TraceLog::create(&path).unwrap();
        assert_eq!(next.path, path);
        next.write(&serde_json::json!({"kind":"next-run"}));
        drop(next);
        let next_bytes = std::fs::read_to_string(&path).unwrap();
        assert!(next_bytes.contains("next-run") && !next_bytes.contains("parent-before-child"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finished_trace_releases_ownership_while_a_duplicated_handle_remains_open() {
        let root = std::env::temp_dir().join(format!("nvf-duplicated-trace-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let path = root.join("script-trace.jsonl");
        let mut parent = TraceLog::create(&path).unwrap();
        parent.write(&serde_json::json!({"kind":"finished-owner"}));
        let duplicate = parent.out.get_ref().try_clone().unwrap();
        let overlap = TraceLog::create(&path).unwrap();
        assert_ne!(overlap.path, path, "an active writer retains its lock despite duplication");
        drop(overlap);
        drop(parent);
        let mut next = TraceLog::create(&path).unwrap();
        assert_eq!(next.path, path, "a finished writer must not leave its lock with a duplicated handle");
        next.write(&serde_json::json!({"kind":"next-owner"}));
        drop(duplicate);
        let overlap = TraceLog::create(&path).unwrap();
        assert_ne!(overlap.path, path, "closing an old duplicate must not release the new writer's lock");
        drop((overlap, next));
        let bytes = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<serde_json::Value> = bytes.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["format"], "nvforever.play.script_log/1");
        assert_eq!(rows[1]["kind"], "next-owner");
        assert!(!bytes.contains("finished-owner") && !bytes.contains('\0'));
        std::fs::remove_dir_all(root).unwrap();
    }
}

// ---- plugin and systems --------------------------------------------------------------

pub struct ScriptPlugin;

impl Plugin for ScriptPlugin {
    fn build(&self, app: &mut App) {
        // `errors_said_again` reads it; an app without the travel plugins has it too.
        app.add_message::<Travel>();
        crate::save::add_save_hook(app, crate::script_trigger::SAVE_HOOK);
        let d = app.world().resource::<PlayWorld>().0;
        let refs = app.world().resource::<SimState>().refs;
        let new_game = app.world().contains_resource::<NewGame>();
        let unattended = crate::test_aid::Unattended::from_env().0;
        let no_messages = app.world().contains_resource::<NoMessages>();
        let mut st = ScriptState::new(d, refs, new_game, unattended, no_messages);
        st.start = GameStart::of_app(app);
        crate::codemods::schedule_frame_begin(app);
        app.insert_resource(st)
            .insert_resource(crate::pause::WorldAidClock::from_env())
            .init_resource::<ClockScale>()
            .init_resource::<PlayerTimeScale>()
            .add_plugins((crate::script_hud::ScriptHudPlugin, crate::script_draw::ScriptDrawPlugin, crate::dialogue::DialoguePlugin))
            // The script set's steps (`crate::ScriptStep`, #7899).
            .configure_sets(
                Update,
                (
                    crate::ScriptStep::Handover,
                    crate::ScriptStep::Keys,
                    crate::ScriptStep::PipBoy,
                    crate::ScriptStep::Chargen,
                    crate::ScriptStep::CodeModForms,
                    crate::ScriptStep::CodeModWorld,
                    crate::ScriptStep::CodeModVehicles,
                    crate::ScriptStep::Dialogue,
                    crate::ScriptStep::Tutorial,
                    crate::ScriptStep::Run,
                    crate::ScriptStep::CodeModHooks,
                    crate::ScriptStep::CodeModPhase4b,
                    crate::ScriptStep::After,
                )
                    .chain()
                    .in_set(PlaySet::Scripts),
            )
            .add_systems(Update, (take_pending_game, crate::script_hud::menu_keys, crate::tutorial_menu::keys, (crate::book_menu::keys, crate::book_menu::consume_keys).chain()).chain().in_set(crate::ScriptStep::Keys))
            .add_systems(Update, (sync_player_heading_to_sim, run_scripts, apply_script_player_heading).chain().in_set(crate::ScriptStep::Run))
            .add_systems(Update, (start_world_aids, errors_said_again, sync_locks, walk_player, hold_player, time_multiplier, exit_game, exit_to_main_menu_event, crate::query_job::exit_when_done, crate::observe_job::exit_when_done).chain().in_set(crate::ScriptStep::After))
            .add_systems(
                Last,
                (
                    crate::aid::report,
                    crate::query_job::report,
                    crate::observe_job::report,
                    // After Bevy's window-closed exit (`ExitSystems` writes AppExit in Last):
                    // closing the window runs `gx_` exit scripts and writes the final summary,
                    // as Quit, `qqq`, and timed exits do (#2203).
                    (run_exit_scripts, write_final).chain().after(bevy::window::ExitSystems),
                ),
            );
    }
}

/// ExitGame (`UiRequests::exit_game`): back to the main menu, as the pause menu's Quit
/// to the main menu (`crate::pause::MainMenuRequest`) [documented: GECK wiki ExitGame,
/// "plays credits and returns the game to the main menu": `crate::credits` rolls them and
/// asks for the main menu at their end]. A run
/// a test aid drives quits instead, as the console's `qqq` does, so that it ends where
/// its log can be read [design]. Logged: `script: ExitGame: …`.
fn exit_game(
    mut script: ResMut<ScriptState>,
    unattended: Option<Res<crate::test_aid::Unattended>>,
    mut to_main: MessageWriter<crate::pause::MainMenuRequest>,
    mut exit: MessageWriter<AppExit>,
    (mut credits, data, mut images, formats): crate::credits::Start,
) {
    let Some(rt) = script.rt.as_mut() else { return };
    if std::mem::take(&mut rt.game.ui.exit_game) == 0 {
        return;
    }
    // Test aid `NVF_PLAY_TEST_CREDITS=1`: a driven run rolls the credits too.
    if unattended.is_some_and(|u| u.0) && std::env::var("NVF_PLAY_TEST_CREDITS").as_deref() != Ok("1") {
        info!("script: ExitGame: quit (a test aid drives this run)");
        exit.write(AppExit::Success);
    } else {
        let bc = crate::interface::bc_supported(formats.as_deref());
        if crate::credits::start(&mut credits, data.as_deref(), &mut images, bc) {
            info!("script: ExitGame: the credits, then the main menu");
        } else {
            info!("script: ExitGame: back to the main menu (Credits.txt could not be read)");
            to_main.write(crate::pause::MainMenuRequest);
        }
    }
}

/// The extender's ExitToMainMenu event when the game goes back to the main menu (the pause
/// menu's Quit, ExitGame's credits) [documented: NVSE Event Handling, ExitToMainMenu, one
/// of the plugin API's events; hypothesis: before the run hands over, #2275].
fn exit_to_main_menu_event(mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>, mut reach: ScriptReach, mut asked: MessageReader<crate::pause::MainMenuRequest>) {
    if asked.read().count() == 0 {
        return;
    }
    let Some(rt) = script.rt.as_mut() else { return };
    let n = with_script_world(rt, &mut sim, reach.get(), |rt| rt.game.dispatch_event("ExitToMainMenu", Vec::new(), None));
    info!("scripts: ExitToMainMenu ({n} handlers ran)");
}

/// A save handed over by `crate::save` waits in the script state until the runtime is
/// made.
fn take_pending_game(world: &mut bevy::prelude::World) {
    if let Some(p) = world.remove_resource::<PendingGame>() {
        world.resource_mut::<ScriptState>().pending_game = Some(p);
    }
}

/// SetGlobalTimeMultiplier (`UiRequests::time_multiplier`): the virtual clock runs at that
/// speed, so everything driven by `Time` (animations, physics, NPCs, the scripts' frame
/// time, the game clock) slows down or speeds up together [documented: GECK wiki
/// SetGlobalTimeMultiplier, "0.5 is slow mo"]. Sounds play at the multiplier too, as tape
/// played faster or slower, unless the call asked for them unchanged
/// (`UiRequests::time_keeps_sound`, the shipped slow motion's choice, QUST 0x00102037
/// stage 27) [documented: same page, keepSoundUnchanged; hypothesis: the sounds that
/// follow are those the engine's own slow motion slows, `audio_out::SoundCategory::slows`,
/// and they follow the multiplier itself].
/// Pausing (loading screens, menus) is the clock's own state and is not touched. The
/// engine's own slow motion ([`ClockScale`]) multiplies it, and so does VATS mode's
/// (`crate::vats_mode`, docs/design/vats-mode.md §4; a kill camera's shot in its place,
/// `crate::kill_cam`), and so does the weapon wheel's (`crate::weapon_wheel`,
/// docs/design/weapon-wheel.md §5), and so does the player's Turbo
/// ([`PlayerTimeScale`] keeps the player at full speed); those also slow sound
/// (`audio_out::SoundSpeed`, [`crate::audio_out::slowed_sound`] of their product).
#[allow(clippy::too_many_arguments)]
fn time_multiplier(
    mut script: ResMut<ScriptState>,
    scale: Option<Res<ClockScale>>,
    (vats, wheel): (Option<Res<crate::vats_mode::VatsMode>>, Option<Res<crate::weapon_wheel::WeaponWheel>>),
    kill_cam: Option<Res<crate::kill_cam::KillCam>>,
    sound: Option<ResMut<crate::audio_out::SoundSpeed>>,
    mut clock: ResMut<Time<Virtual>>,
    mut player_scale: ResMut<PlayerTimeScale>,
    (mod_time, coop_skip): (Option<Res<crate::codemod_p2b::TimeScaleLayerState>>, Option<Res<crate::coop_skip::CoopSkip>>),
    (mut told, mut told_turbo): (Local<Option<f32>>, Local<Option<f32>>),
) {
    let Some(rt) = script.rt.as_mut() else { return };
    let asked = rt.game.ui.time_multiplier.unwrap_or(1.0) as f32;
    let before = told.replace(asked).unwrap_or(1.0);
    if before != asked {
        info!("time multiplier: {before} -> {asked} (SetGlobalTimeMultiplier by {})", rt.game.ui.time_multiplier_by);
    }
    // Turbo slows the world but for the player (docs/spec-notes/magic-archetypes.md §2).
    let turbo = rt.game.turbo_time_scale() as f32;
    if (told_turbo.replace(turbo).unwrap_or(1.0) - turbo).abs() > 1e-6 {
        if turbo < 1.0 {
            info!("magic: Turbo on: the world runs at {turbo:.2}, the player at full speed");
        } else {
            info!("magic: Turbo off");
        }
    }
    // A VATS camera shot's Player time multiplier: the player against the world it slows
    // (`kill_cam::KillCam::player_scale`), plus any active Code Mods 0.2 time-scale layer
    // (empty-layer fast path leaves vanilla `sgtm` / Turbo / VATS 100% untouched).
    let mod_active = mod_time.as_deref().filter(|m| !m.is_empty());
    let mod_world = mod_active.map_or(1.0, |m| m.effective_world_scale());
    let mod_player_comp = mod_active.map_or(1.0, |m| m.player_compensation());
    let exempt = 1.0 / turbo.max(0.01) * kill_cam.as_deref().and_then(|k| k.player_scale()).unwrap_or(1.0) * mod_player_comp;
    if (player_scale.0 - exempt).abs() > 1e-6 {
        player_scale.0 = exempt;
    }
    // A kill camera's shot sets the world's speed in place of VATS mode's (vats-mode.md §19).
    let kill_scale = kill_cam.and_then(|k| k.time_scale());
    let vats_scale = kill_scale.unwrap_or_else(|| vats.as_deref().map_or(1.0, |v| v.time_scale()));
    // Sounds follow VATS's own sound scale: while targets are chosen, no slower than firing
    // (`VatsMode::sound_scale`, #3784).
    let vats_sound = kill_scale.unwrap_or_else(|| vats.as_deref().map_or(1.0, |v| v.sound_scale()));
    let others = scale.as_deref().map_or(1.0, |s| s.0.max(0.0)) * wheel.as_deref().map_or(1.0, |w| w.time_scale()) * turbo * mod_world;
    let engine = others * vats_scale;
    // A co-op host's skipped script scene runs fast until it lets the player go
    // (`crate::coop_skip`); not the sounds' speed: the lines end with their time.
    let want = asked * engine * coop_skip.as_deref().map_or(1.0, |s| s.fast_forward());
    if (clock.relative_speed() - want).abs() > 1e-6 {
        // A jump back towards full speed in one frame is no ease: say who asked for it (#6015).
        if want - clock.relative_speed() > 0.3 {
            info!(
                "time multiplier: the clock jumps {:.2} -> {want:.2} (script {asked:.2}, clock scale {:.2}, weapon wheel {:.2}, turbo {turbo:.2}, VATS {vats_scale:.2}, kill camera {:?})",
                clock.relative_speed(),
                scale.as_deref().map_or(1.0, |s| s.0),
                wheel.as_deref().map_or(1.0, |w| w.time_scale()),
                kill_scale,
            );
        }
        clock.set_relative_speed(want);
    }
    if let Some(mut sound) = sound {
        let script_sound = if rt.game.ui.time_keeps_sound { 1.0 } else { asked };
        sound.set_if_neq(crate::audio_out::SoundSpeed(crate::audio_out::slowed_sound(others * vats_sound) * script_sound));
    }
}

/// How much faster than the game's clock the player moves and animates (1 for the same):
/// Turbo slows the world's clock and the player keeps its own speed by this factor, the
/// clock's inverse (`fnv_game::magic_archetypes`, docs/spec-notes/magic-archetypes.md §2);
/// a VATS camera shot's Player time multiplier multiplies in while the shot plays
/// (`crate::kill_cam`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct PlayerTimeScale(pub f32);

impl Default for PlayerTimeScale {
    fn default() -> Self {
        PlayerTimeScale(1.0)
    }
}

/// The engine's own slow motion on top of SetGlobalTimeMultiplier (1 for none): the
/// death camera slows the game while the player dies (`nvforever` `death_cam.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ClockScale(pub f32);

impl Default for ClockScale {
    fn default() -> Self {
        ClockScale(1.0)
    }
}

/// The test aids due now: timed ones, and gated ones `at` seconds after their stage was
/// first seen done.
fn due_aids(st: &mut ScriptState, now: f32) -> Vec<ScriptAid> {
    let Some(rt) = st.rt.as_ref() else { return Vec::new() };
    // The first frame the scripts run: steps already due then (the script data took
    // long to load) keep their distances instead of all running in this frame.
    if !std::mem::replace(&mut st.aids_started, true) {
        if let Some(late) = script_events::delay_late_aids(&mut st.aids, now) {
            info!("test aid: the scripts run from {now:.1} s on, after the first script step's time: the timed script steps come {late:.1} s later, as far apart as asked");
        }
    }
    let g = &rt.game;
    for a in &st.aids {
        if let Some(gate) = &a.after {
            if !st.gates.contains_key(gate) {
                let done = fnv_game::runner::resolve(g, &gate.0).ok().is_some_and(|q| g.quests.get(&q).is_some_and(|s| s.stages_done.contains(&gate.1)));
                if done {
                    st.gates.insert(gate.clone(), now);
                }
            }
        }
    }
    let gates = &st.gates;
    let mut due = Vec::new();
    st.aids.retain(|a| {
        let start = match &a.after {
            None => Some(0.0),
            Some(gate) => gates.get(gate).copied(),
        };
        if start.is_some_and(|s| now >= s + a.at) {
            due.push(a.aid.clone());
            false
        } else {
            true
        }
    });
    due
}

/// Start the world aids' clock ([`crate::pause::WorldAidClock`]) in the first frame the
/// scripts ran (as [`run_scripts`] lets them: the player in the world, no pause menu, no
/// loading screen), or, with the scripts off, the first such frame. It reads the aids'
/// clock from its parts, not through `AidTime`, which holds the clock this system writes
/// (one system may not have both: Bevy's B0002, every `--play` run panicked on it).
pub(crate) fn start_world_aids(
    (time, play_clock): (Res<Time>, Res<crate::pause::PlayClock>),
    script: Res<ScriptState>,
    phys: Res<PhysState>,
    paused: Res<crate::pause::Paused>,
    loading: Res<crate::loading::Loading>,
    clock: Option<ResMut<crate::pause::WorldAidClock>>,
) {
    let Some(mut clock) = clock else { return };
    let ran = script.rt.is_some() || script.loader.is_none();
    if !ran || paused.0 || loading.active() || phys.player.is_none() {
        return;
    }
    // The aids' clock (`AidTime::elapsed_secs`).
    let now = time.elapsed_secs() + play_clock.stopped_secs();
    if let Some(held) = clock.start(now) {
        let why = if script.rt.is_some() { "the scripts first run" } else { "the player first stands in the world (scripts are off)" };
        if held > 0.0 {
            info!("test aids: clock starts when {why}, at {now:.1} s: the world aids' steps come {held:.1} s later than asked (a start after {} s), as far apart as asked", crate::pause::SCRIPTS_START_SECONDS);
        } else {
            info!("test aids: clock starts when {why}, at {now:.1} s: the world aids' steps come at the times asked");
        }
    }
}

/// Furniture, terminal and door messages, refused loads, the pending engine save
/// state, and the application settings to bind before startup and restore scripts.
type UsesAndLoads<'w> = (
    MessageWriter<'w, crate::furniture::UseFurniture>,
    MessageWriter<'w, crate::terminal::OpenTerminal>,
    MessageWriter<'w, crate::lockpick::OpenLockpick>,
    Option<ResMut<'w, crate::doors::Doors>>,
    MessageWriter<'w, crate::save::LoadRefused>,
    Option<Res<'w, crate::save::PendingEngine>>,
    // A co-op guest's join in progress: its triggers are not fired (`crate::save::KeepSolo`).
    Option<Res<'w, crate::save::KeepSolo>>,
    Option<Res<'w, crate::tweaks::TweakSettings>>,
    Option<Res<'w, NewGameClock>>,
    Option<Res<'w, crate::codemods::Launch>>,
    Option<Res<'w, bevy::diagnostic::FrameCount>>,
    // The archives a trigger's model is read from when the cell loader has not read it
    // yet (`script_trigger::update`, #7900).
    Option<Res<'w, nvf_assets::GameData>>,
);

/// [`run_scripts`]'s loading screen, keys, menu files, the pause menu's page and the
/// count of MenuMode frames under its Mods page (`crate::tiles::mods`), and the main menu
/// still to open (`--menu`).
/// The start menu's frames run before the game (`Game::came_through_start_menu`): a
/// second at 60 frames a second, longer than the half-second MenuMode timers MCM mods
/// wait before adding themselves to MCM's list [observed: Just Assorted Mods' scripts]
/// [design].
const START_MENU_FRAMES: u32 = 60;

/// The seamless doors' state, the staged place's physics world and the crossing's clock (real
/// time): a door a script activated into the place staged and ready is crossed
/// (`seamless::Staged::cross_scripted`), and the scripts wait while a crossing's black holds
/// the game (`seamless::Crossing::holds_world`). Absent in tests that build without them.
type SeamlessScripts<'w> = (Option<ResMut<'w, crate::seamless::Staged>>, Option<Res<'w, crate::phys::StagedPhys>>, Option<Res<'w, Time<Real>>>);

/// The pause, the co-op hold, the seamless doors' state, and the player's view and seat (a
/// move within the interior turns the view to the marker, #9289, and ends the seat, #9791).
type HoldAndPlayer<'w> = (
    Res<'w, crate::pause::Paused>,
    Option<Res<'w, crate::coop_hold::CoopHold>>,
    SeamlessScripts<'w>,
    (Option<ResMut<'w, crate::player::Player>>, Option<ResMut<'w, crate::furniture::PlayerSeat>>),
);

type ScreenAndMenus<'w, 's> = (
    Option<Res<'w, crate::loading::StartCover>>,
    ResMut<'w, crate::loading::Loading>,
    Option<Res<'w, crate::bindings::Bindings>>,
    crate::tiles::MenuFiles<'w, 's>,
    Res<'w, crate::pause::Page>,
    ResMut<'w, crate::tiles::mods::ModsPage>,
    Option<Res<'w, crate::main_menu::MainMenuStart>>,
    Option<Res<'w, crate::voice::VoiceSettings>>,
    Option<ResMut<'w, ActiveMenu>>,
    Option<Res<'w, crate::pause::mods_native::NativeMcmConfig>>,
);

/// Whether the runtime waits, its data ready or not: held, or with the main menu still to
/// open. `--menu` opens the menu in [`PlaySet::Ui`](crate::PlaySet), after the scripts in the
/// same first frame, and that frame takes seconds. Data ready within it would otherwise
/// start the runtime unpaused and run one frame of a new game behind the menu: its `ln_` files
/// and its opening, before New Game (#1548, #1732; the build used to finish well after it).
fn runtime_waits(held: bool, menu_to_open: bool) -> bool {
    held || menu_to_open
}

/// The start menu's frames before the game (`Game::came_through_start_menu`): with the start
/// menu's tiles in the tree, as under the original's main menu: MCM's install check reads
/// its own `_MCM` there and shows "cannot access its menu files" without it. A run that
/// begins in a save has no main menu, and a new game's was dropped already [observed: the
/// owner's run of 2026-11-12, the box after a settings change restarted the game into its
/// save]. The frame's own sync drops the menu again. The caller puts the played world in
/// the game (`with_world`).
pub(crate) fn start_menu_frames(rt: &mut Runtime) {
    if rt.game.ui_files.is_some() {
        for line in fnv_game::ui_loading::sync(&mut rt.game, false, true).changes {
            info!("ui: {line} (for the start menu's frames before the game)");
        }
        rt.game.ui_tree.update();
    }
    let progress = std::sync::Arc::new(fnv_game::start_frames::StartFramesProgress::default());
    let watchdog = start_menu_watchdog(progress.clone());
    let report = rt.game.came_through_start_menu_within(START_MENU_FRAMES, 1.0 / 60.0, start_menu_limit(), Some(progress));
    // Ends the watchdog: its channel closes.
    drop(watchdog);
    let slowest = slowest_line(&report.slowest);
    for line in start_menu_lines(&report) {
        warn!("{line}; slowest: {slowest}");
    }
    info!(
        "scripts: the start menu's MenuMode 1013 blocks ran {} frames before the game ({} asked for), as under the original's main menu, in {:.2} s; slowest: {slowest}",
        report.ran,
        report.asked,
        report.elapsed.as_secs_f64()
    );
}

/// The warnings a run of the start menu's frames calls for (#7900): over the watchdog's
/// time (nothing was skipped; the machine was slow, and the warning is counted in the
/// player reports' warnings), and the instances still short of their frames when the most
/// frames ran out. The numbers are in the lines' ends so the reports group them as one.
fn start_menu_lines(report: &fnv_game::start_frames::StartFramesReport) -> Vec<String> {
    let mut lines = Vec::new();
    if report.over_limit {
        lines.push(format!(
            "scripts: start menu watchdog: the start menu's MenuMode frames before the game took longer than the watchdog's limit; every frame still ran, so MCM's list is whole (issue #7900): {} frames in {:.1} s, limit {:.1} s",
            report.ran,
            report.elapsed.as_secs_f64(),
            start_menu_limit().as_secs_f64()
        ));
    }
    if !report.unfinished.is_empty() {
        lines.push(format!(
            "scripts: start menu frames: a MenuMode script started late and had not run its frames when the most frames ran out (an MCM mod it registers can be missing from MCM's list): {}",
            report.unfinished.join(", ")
        ));
    }
    lines
}

#[cfg(test)]
pub(crate) fn run_restored_hooks_for_test(rt: &mut Runtime, path: PathBuf) {
    rt.start_frames_before_load = true;
    rt.loaded_pending = Some(path);
    run_start_hooks(rt);
}

/// Whether a new game's opening quest (VCG00, or the INI's `sCharGenQuest`:
/// [`Runtime::start_opening`]) starts as the game's scripts begin. Never in a co-op guest's
/// game (`guest`: `Game::coop_guest`), nor while the host is welcoming it (`joining`:
/// `crate::save::KeepSolo`): a guest plays the host's world with a character of its own,
/// so its new game is never begun [design]. Split screen's player 2 starts on its main menu
/// over a held new game and joins the host's lobby there; its scripts run under that menu
/// while the host plays (`crate::coop_hold::CoopHold::world_runs`), and Tale of Two
/// Wastelands' start quest (`sCharGenQuest`, copied in with the host's `NVForever.ini`)
/// then moved player 2 to its own start and opened its message boxes over the character
/// picker, which was never reached [observed: TaleOfTwoWastelands.esm through the TTW
/// MO2 instance, player 2's log, 2026-12-21].
fn opening_starts(guest: bool, joining: bool) -> bool {
    !(guest || joining)
}

fn run_pending_script_runner_files(rt: &mut Runtime, allow_files: bool, covered: bool) {
    if !(rt.new_game_files || rt.load_files) {
        return;
    }
    let state = rt.game.scene.model_state(FormId::PLAYER_REF, fnv_game::nif_blocks::ModelView::FirstPerson);
    let wait = files_wait(rt.game.scene.uses_separate_player_models(), state, rt.new_game_files_waited);
    if covered && wait == FilesWait::Wait {
        return;
    }
    rt.new_game_files_waited += 1;
    if wait != FilesWait::Wait {
        if let FilesWait::RunWithout(why) = wait {
            warn!(
                "script runner: new game or load files run without the player's first-person model (reference {}): {why} (issue #7900); waited {} frames",
                FormId::PLAYER_REF,
                rt.new_game_files_waited
            );
        }
        rt.new_game_files_waited = 0;
        if std::mem::take(&mut rt.load_files) && allow_files {
            log_script_runner(rt.game.run_script_runner(Moment::Load), Moment::Load);
            #[cfg(test)]
            startup_tests::note(startup_tests::Hook::LoadFiles);
        }
        if std::mem::take(&mut rt.new_game_files) && allow_files {
            log_script_runner(rt.game.run_script_runner(Moment::NewGame), Moment::NewGame);
            #[cfg(test)]
            startup_tests::note(startup_tests::Hook::NewGameFiles);
        }
    }
}

fn run_start_hooks(rt: &mut Runtime) {
    // The original's main menu is its start menu: its MenuMode 1013 blocks run there
    // before the game, where MCM mods add themselves to MCM's list; NVForever comes
    // straight into the game, so a second of them runs first (fnv_game, module notes).
    if !rt.came_through {
        rt.came_through = true;
        // A run that begins in a save ran them before the save was read (`run_scripts`).
        if !std::mem::take(&mut rt.start_frames_before_load) {
            start_menu_frames(rt);
            #[cfg(test)]
            startup_tests::note(startup_tests::Hook::Title);
        }
        if let Some(path) = rt.loaded_pending.take() {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let load = rt.game.dispatch_event("LoadGame", vec![fnv_script::vm::XVal::Str(name)], None);
            #[cfg(test)]
            startup_tests::note(startup_tests::Hook::LoadEvent);
            let n = load + rt.game.dispatch_event("PostLoadGame", vec![fnv_script::vm::XVal::Num(1.0)], None);
            #[cfg(test)]
            startup_tests::note(startup_tests::Hook::PostLoadEvent);
            info!("scripts: LoadGame and PostLoadGame after the start menu's frames ({n} handlers ran)");
            if let Some(mods) = rt.codemods.as_deref() {
                mods.game_loaded(&mut rt.game);
                #[cfg(test)]
                startup_tests::note(startup_tests::Hook::CodeModLoad);
            }
            // Its Script Runner files wait for the player's models, as a new game's do.
            rt.load_files = true;
            rt.game.scene.watch(FormId::PLAYER_REF);
        }
    }
}

/// How long the start menu's frames may take before the log warns (#6102, #7900): a mod
/// list's 60 frames ran far longer than any measured, and froze a load [observed: a
/// player's 0.9.1 log, 2026-12-06] [design: 10 s, many times what the frames take]. A
/// watchdog only: the frames end on the game's state, never on this time, so a slow
/// machine registers the same MCM mods as a fast one.
const START_MENU_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Test aid `NVF_PLAY_TEST_START_MENU_LIMIT_MS=<ms>`: the start menu watchdog's limit in
/// milliseconds instead of [`START_MENU_LIMIT`]; 0 stands in for a machine slower than any
/// (smoke scenario pause-mods-load-jam-slow, #7900).
fn start_menu_limit() -> std::time::Duration {
    const VAR: &str = "NVF_PLAY_TEST_START_MENU_LIMIT_MS";
    match std::env::var(VAR) {
        Ok(v) => match v.trim().parse::<u64>() {
            Ok(ms) => {
                info!("test aid {VAR}: the start menu's watchdog limit is {ms} ms");
                std::time::Duration::from_millis(ms)
            }
            Err(e) => {
                warn!("{VAR}: {v:?}: {e}");
                START_MENU_LIMIT
            }
        },
        Err(_) => START_MENU_LIMIT,
    }
}

/// How long one script of the start menu's frames runs before the watchdog names it, and
/// how often it names it again while it still runs [design].
const START_MENU_STUCK: std::time::Duration = std::time::Duration::from_secs(5);

/// A thread that names a script of the start menu's frames that has run longer than
/// [`START_MENU_STUCK`] (#6102): a script that never returns stops the time limit from
/// being checked, and the log then still says which it is. It ends when the returned
/// sender is dropped.
fn start_menu_watchdog(progress: std::sync::Arc<fnv_game::start_frames::StartFramesProgress>) -> std::sync::mpsc::Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let spawned = std::thread::Builder::new().name("start-menu-watchdog".into()).spawn(move || {
        let mut told: Option<(fnv_sim::FormId, u32, std::time::Instant)> = None;
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
            let Some(r) = progress.running() else { continue };
            let ran = r.since.elapsed();
            if ran < START_MENU_STUCK {
                continue;
            }
            let again = match told {
                Some((s, f, at)) if s == r.script && f == r.frame => at.elapsed() >= START_MENU_STUCK * 2,
                _ => true,
            };
            if again {
                warn!("scripts: the start menu's frames before the game: {} has run for {:.0} s in frame {} and has not returned (a mod's script that never ends freezes the load; issue #6102)", r.label, ran.as_secs_f64(), r.frame);
                told = Some((r.script, r.frame, std::time::Instant::now()));
            }
        }
    });
    if let Err(e) = spawned {
        warn!("scripts: no watchdog for the start menu's frames: {e}");
    }
    tx
}

/// The slowest scripts of the start menu's frames, for the log.
fn slowest_line(slowest: &[(fnv_sim::FormId, std::sync::Arc<str>, std::time::Duration)]) -> String {
    if slowest.is_empty() {
        return "none ran".into();
    }
    slowest.iter().map(|(_, label, d)| format!("{label} {:.1} ms", d.as_secs_f64() * 1000.0)).collect::<Vec<_>>().join(", ")
}

fn start_files_model_ready(rt: &Runtime) -> bool {
    let state = rt.game.scene.model_state(FormId::PLAYER_REF, fnv_game::nif_blocks::ModelView::FirstPerson);
    files_wait(rt.game.scene.uses_separate_player_models(), state, rt.new_game_files_waited) != FilesWait::Wait
}

fn run_start_files(rt: &mut Runtime, covered: bool) {
    // The new game's files run once the player's models are in place, as in the
    // original, where a new game's scripts start with the player loaded [observed: B42
    // Inertia's `ln_B42Inertia.txt` asks `Player.GetNifScale "NeckController" 2` one
    // frame after it runs; on NVForever's first frame the first-person tree was not yet
    // told, the answer was 0 and its "Install latest Compatibility Skeleton" box showed,
    // log nvforever-20261125-152502-11852.log; from a save the same question reads 1,
    // log nvforever-20261125-153358-7876.log]. The wait ends on the model's load
    // state, not on a frame count (#7900, `files_wait`), and only uncovered frames
    // advance the watchdog because the cover may still be keeping the rig from being told.
    run_pending_script_runner_files(rt, !crate::benchmark_run(), covered);
}

/// [design] Run the one-shot startup hooks while the loading cover settles.
/// Ordinary game ticks, input and gameplay time remain held by the screen.
fn settle_startup(rt: &mut Runtime) {
    let previous_dt = std::mem::replace(&mut rt.game.cfg.frame_seconds, 0.0);
    // The hooks used to run on an uncovered frame. Only they see that state;
    // other systems still see the cover and the ordinary game tick stays held.
    let previous_loading = std::mem::replace(&mut rt.game.loading, false);
    run_start_hooks(rt);
    rt.observe_inventory();
    rt.follow_player();
    run_start_files(rt, true);
    rt.snapshot_inventory();
    rt.game.loading = previous_loading;
    rt.game.cfg.frame_seconds = previous_dt;
}

/// How far a script's move of the player goes within the place they are in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NearMove {
    /// The spot the player stands on: nothing to do.
    Here,
    /// A spot nearby: the player is put there, with no loading screen.
    Step,
    /// Farther within the interior the player is in, whose cell is loaded: the player is
    /// put there, facing the move's heading, with no loading screen and no autosave
    /// (#9289; [`script_move`]).
    Within,
    /// Anything else: a travel.
    Far,
}

/// How a script's move of the player to `t` goes, from `here` with the character's feet
/// at `feet`; `loaded` is whether the physics holds the cell around `t.feet`
/// (`PhysState::ready_around`). Another cell or worldspace is a travel; in the same place
/// [`near_move`] decides, except that a far move within an interior whose cell is loaded
/// is [`NearMove::Within`] [hypothesis, #9289: the original moves the player within an
/// interior with no loading screen however far (the Dunwich Building's vision, two
/// MoveTo a few thousand units apart in one cell, flashes in and out under an image-space
/// effect); observer check docs/handoff/observer-checks/9289-same-cell-moveto.md].
/// Outdoors a far move stays a travel: the cells around the target may need streaming.
fn script_move(here: Location, t: &Travel, feet: Option<[f32; 3]>, loaded: bool) -> NearMove {
    if t.destination(here) != here {
        return NearMove::Far;
    }
    let Some(f) = feet else { return NearMove::Far };
    match near_move(f, t.feet) {
        NearMove::Far if here.interior.is_some() && loaded => NearMove::Within,
        n => n,
    }
}

/// A script's move of the player from `from` to `to` (feet), both in the same place: on
/// the spot within a unit across and the contact shell's few units of height (the player
/// rests a little above the floor a marker sits on), a step within 32 units across and
/// 64 up or down, else far [design: the bounds are ours; the original moves the player
/// in each case, observed for 12.8 units in #8915].
fn near_move(from: [f32; 3], to: [f32; 3]) -> NearMove {
    let (across, up) = ((from[0] - to[0]).hypot(from[1] - to[1]), (from[2] - to[2]).abs());
    if across < 1.0 && up < 4.0 {
        NearMove::Here
    } else if across < 32.0 && up < 64.0 {
        NearMove::Step
    } else {
        NearMove::Far
    }
}

/// Put the player at `t` within the loaded interior they are in ([`NearMove::Within`]), as a
/// travel puts them (`phys::travel`) without the reload: furniture holding them lets go
/// (kept, the next step put them back on it, #9791), and the interior safety net counts the
/// move as an arrival (`PhysState::moved_within`). Returns where their feet rest.
fn move_within(phys: &mut PhysState, player: Option<&mut crate::player::Player>, seat: Option<&mut crate::furniture::PlayerSeat>, t: &Travel) -> [f32; 3] {
    if let Some(seat) = seat.filter(|s| s.hold.is_some() || s.on.is_some()) {
        info!("script: the player was held by furniture ({:08X}); it lets go", seat.on.unwrap_or(0));
        seat.travelled();
    }
    phys.arrive_player(t.feet);
    let at = phys.player.as_ref().map_or(t.feet, |c| c.feet);
    phys.placed_at = Some(at);
    phys.moved_within = true;
    if let Some(p) = player {
        p.feet = at;
        p.placed = Some(at);
        p.heading = t.heading_deg.to_radians();
        if let Some(pitch) = t.pitch_deg {
            p.pitch = pitch.to_radians().clamp(-crate::player::MAX_PITCH, crate::player::MAX_PITCH);
        }
    }
    at
}

#[cfg(test)]
mod near_move_tests {
    use super::{NearMove, near_move};

    /// #8915: the three SetPos of the Silver Rush campaign, from where `coc` put the
    /// player. The 12.8 units on Y and the 11.3 on Z are steps, not "where they stand".
    #[test]
    fn a_short_move_is_a_step_not_the_same_spot() {
        let at = [2884.0, -3491.8022, 768.7];
        assert_eq!(near_move(at, [2884.0, -3479.0, 768.7]), NearMove::Step);
        assert_eq!(near_move(at, [2884.0, -3491.8022, 780.0]), NearMove::Step);
        assert_eq!(near_move(at, [2884.0, -3460.5, 768.7]), NearMove::Step, "31.3 units across");
    }

    /// The marker the player already stands on (VCG00 stage 0), the contact shell above it.
    #[test]
    fn the_spot_stood_on_moves_nothing() {
        assert_eq!(near_move([100.0, 200.0, 0.7], [100.0, 200.0, 0.0]), NearMove::Here);
        assert_eq!(near_move([100.4, 200.3, 0.7], [100.0, 200.0, 0.0]), NearMove::Here);
    }

    #[test]
    fn farther_is_a_travel() {
        assert_eq!(near_move([0.0, 0.0, 0.0], [32.0, 0.0, 0.0]), NearMove::Far);
        assert_eq!(near_move([0.0, 0.0, 0.0], [0.0, 0.0, 64.0]), NearMove::Far);
    }
}

#[cfg(test)]
mod script_move_tests {
    use super::{NearMove, move_within, script_move};
    use crate::furniture::PlayerSeat;
    use crate::phys::PhysState;
    use crate::player::Player;
    use crate::{Location, Travel};

    /// The Dunwich Building's second level under Tale of Two Wastelands (#9289).
    const CELL: u32 = 0x0A01_7F51;
    const WORLD: u32 = 0x0000_003C;
    const HERE: Location = Location { world: WORLD, interior: Some(CELL) };
    /// Where the player stood on the trigger.
    const FEET: [f32; 3] = [400.0, -900.0, 3808.0];

    fn to(interior: Option<u32>, world: Option<u32>, feet: [f32; 3]) -> Travel {
        Travel { world, interior, feet, heading_deg: 90.0, pitch_deg: Some(0.0) }
    }

    /// The vision's MoveTo, thousands of units away in the same loaded interior: no travel.
    #[test]
    fn a_far_move_within_the_loaded_interior_is_no_travel() {
        let t = to(Some(CELL), None, [-1648.0, 2640.0, 3808.0]);
        assert_eq!(script_move(HERE, &t, Some(FEET), true), NearMove::Within);
        // Up or down a storey of the same cell too.
        let t = to(Some(CELL), None, [400.0, -900.0, 808.0]);
        assert_eq!(script_move(HERE, &t, Some(FEET), true), NearMove::Within);
    }

    /// Near moves keep their own rules (#8915).
    #[test]
    fn near_moves_within_the_interior_are_unchanged() {
        assert_eq!(script_move(HERE, &to(Some(CELL), None, FEET), Some(FEET), true), NearMove::Here);
        assert_eq!(script_move(HERE, &to(Some(CELL), None, [410.0, -900.0, 3808.0]), Some(FEET), true), NearMove::Step);
    }

    #[test]
    fn another_cell_or_the_outdoors_is_a_travel() {
        assert_eq!(script_move(HERE, &to(Some(0x0A01_7F52), None, FEET), Some(FEET), true), NearMove::Far);
        assert_eq!(script_move(HERE, &to(None, Some(WORLD), [0.0, 0.0, 0.0]), Some(FEET), true), NearMove::Far);
    }

    /// Outdoors a far move may need cells streamed: still a travel, even with them in.
    #[test]
    fn a_far_move_outdoors_is_a_travel() {
        let out = Location { world: WORLD, interior: None };
        let t = to(None, Some(WORLD), [FEET[0] + 3000.0, FEET[1], FEET[2]]);
        assert_eq!(script_move(out, &t, Some(FEET), true), NearMove::Far);
    }

    /// The interior's cell not loaded, or no character yet: the full travel.
    #[test]
    fn without_the_cell_or_the_character_it_is_a_travel() {
        let t = to(Some(CELL), None, [-1648.0, 2640.0, 3808.0]);
        assert_eq!(script_move(HERE, &t, Some(FEET), false), NearMove::Far);
        assert_eq!(script_move(HERE, &t, None, true), NearMove::Far);
    }

    fn player() -> Player {
        Player { heading: 0.0, pitch: 0.5, eye_height: 64.0, feet: FEET, body_eye: None, body_view: None, placed: None }
    }

    /// Doc Mitchell's couch (VCG01 stage 110, #9791): a player moved from their seat is let
    /// go, or the next step puts them back on it, and the holder is told they were moved away.
    #[test]
    fn a_move_within_the_interior_lets_go_of_the_seat() {
        let (mut phys, mut player) = (PhysState::default(), player());
        let mut seat = PlayerSeat { hold: Some(FEET), on: Some(0x0010_4C13), seated: true, ..Default::default() };
        let t = to(Some(CELL), None, [-1648.0, 2640.0, 3808.0]);
        let at = move_within(&mut phys, Some(&mut player), Some(&mut seat), &t);
        assert_eq!((seat.hold, seat.moved_away), (None, true));
        assert_eq!((at, player.feet, player.placed), (t.feet, t.feet, Some(t.feet)));
        assert_eq!((player.heading, player.pitch), (90f32.to_radians(), 0.0));
    }

    /// Nobody seated: the holder is told nothing.
    #[test]
    fn a_move_within_the_interior_leaves_an_empty_seat_alone() {
        let (mut phys, mut seat) = (PhysState::default(), PlayerSeat::default());
        move_within(&mut phys, None, Some(&mut seat), &to(Some(CELL), None, [-1648.0, 2640.0, 3808.0]));
        assert_eq!(seat, PlayerSeat::default());
    }

    /// The Sierra Madre casino (#9791): the interior safety net is told of the move
    /// (`player` `a_scripts_move_within_the_interior_is_an_arrival_for_the_net` has its side).
    #[test]
    fn a_move_within_the_interior_is_told_to_the_net() {
        let mut phys = PhysState::default();
        let t = to(Some(CELL), None, [-1648.0, 2640.0, 3808.0]);
        move_within(&mut phys, None, None, &t);
        assert!(phys.moved_within);
        assert_eq!(phys.placed_at, Some(t.feet));
    }
}

/// One frame of scripts, then their effects.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_scripts(
    time: crate::pause::AidTime,
    play: Res<PlayWorld>,
    mut phys: ResMut<PhysState>,
    location: Res<Location>,
    mut sim: ResMut<SimState>,
    mut script: ResMut<ScriptState>,
    mut hud: ResMut<ScriptHud>,
    mut corner: ResMut<crate::corner_messages::CornerMessages>,
    mut quest_lines: ResMut<crate::quest_messages::QuestMessages>,
    (mut changed, mut fades, mut repose, mut script_sounds): (MessageWriter<RefChanged>, MessageWriter<crate::fade::RefFade>, MessageWriter<crate::RefRepose>, Option<ResMut<crate::sfx::ScriptSounds>>),
    mut travel: MessageWriter<TravelRequest>,
    mut open: MessageWriter<OpenContainer>,
    mut used: MessageReader<ItemUsed>,
    (mut sit, mut terminals, mut lockpicks, mut doors, mut refused, pending_engine, joining, tweak_settings, new_game_clock, code_mods, frame, assets): UsesAndLoads,
    (paused, hold, (mut seamless, staged_phys, real), (mut player, mut seat)): HoldAndPlayer,
    (cover, mut screen, bindings, tiles, page, mut mods_ticks, menu_to_open, voice, mut active, native_mcm_cfg): ScreenAndMenus,
) {
    let _probe_span = bevy::log::info_span!("upd::play_scripts").entered();
    let _timed = crate::waits::SCRIPTS.enter();
    // Items the player used up in the inventory menu (the menu already removed them),
    // kept until the runtime runs.
    let st = &mut *script;
    // Co-op: another player in play keeps game time and the GameMode blocks going under this
    // player's menu (`crate::coop_hold`).
    if let Some(rt) = st.rt.as_mut() {
        // The script profiler's frame mark (`NVF_SCRIPT_PROFILE`; nothing when off).
        rt.game.script_profile_frame();
        rt.pause_message_input = false;
        rt.game.world_runs_in_menu = hold.as_deref().is_some_and(|h| h.world_runs());
    }
    st.used.extend(used.read().map(|u| (FormId(u.item), u.limb)));
    if st.rt.is_none() {
        if runtime_waits(st.held, menu_to_open.is_some()) {
            return;
        }
        let Some(rx) = st.loader.as_ref() else { return };
        let got = rx.lock().ok().and_then(|r| r.try_recv().ok());
        match got {
            None => return,
            Some(Err(e)) => {
                warn!("scripts are off: {e}");
                st.off = Some(e);
                st.loader = None;
                return;
            }
            Some(Ok((data, secs))) => {
                st.loader = None;
                let tweaks = tweak_settings.as_deref().map(|settings| &settings.game);
                let mut rt = st.init_runtime_with_native_mcm(
                    data,
                    &mut sim,
                    play.0.packages,
                    tweaks,
                    voice.is_some_and(|settings| settings.fast_silent),
                    native_mcm_cfg.as_deref().is_some_and(|c| c.enabled),
                );
                // Before any script runs, so the restart's and the load's questions count.
                if crate::mod_log::on() {
                    crate::mod_log::keep_questions(&mut rt.game);
                }
                tiles.install_measure(&mut rt.game);
                let mut restored = false;
                if let Some(PendingGame(snap, path, saved_code_mods)) = st.pending_game.take() {
                    // The original's main menu is its start menu, and a save is loaded
                    // from it: its MenuMode 1013 blocks run before the save is read, with
                    // the quests' variables at their start, where an MCM mod adds itself
                    // to MCM's list (ListAddForm, kept through the load as the session's,
                    // `Game::take_session`). Run after the restore, a mod whose timer the
                    // save holds at its end (Just Assorted Mods' fTimerStart) skipped it
                    // and MCM's list was empty after every load (issue #2944).
                    tiles.load(&mut rt.game, &sim.world, code_mods.as_deref());
                    with_world(&mut rt, &mut sim, start_menu_frames);
                    rt.start_frames_before_load = true;
                    #[cfg(test)]
                    startup_tests::note(startup_tests::Hook::Title);
                    // Phase 2C.1: hydrate `codemod_world_v1` (quests, discovered markers, active effects)
                    // for loaded mods while keeping uninstalled mods as inert tombstones.
                    if let Some(b2c1) = code_mods.as_deref().and_then(|l| l.phase2c1_bridge()) {
                        let active_mods = code_mods
                            .as_deref()
                            .map(|l| l.enabled_mod_ids())
                            .unwrap_or_default();
                        b2c1.import_world_section(
                            saved_code_mods.codemod_world_v1.clone(),
                            &active_mods,
                        );
                    }
                    // Phase 2D: hydrate `codemod_vehicles_v1` (vehicle poses & trunk items).
                    if let Some(b2d) = code_mods.as_deref().and_then(|l| l.phase2d_bridge()) {
                        b2d.restore_from_save(saved_code_mods.codemod_vehicles_v1.clone());
                    }
                    // Phase 2C: restore `runtime_forms_v1` bindings & inert tombstones BEFORE `World::restore`.
                    let snap = if let Some(ref rf_section) = saved_code_mods.runtime_forms_v1 {
                        let active_mods = code_mods
                            .as_deref()
                            .map(|l| l.enabled_mod_ids())
                            .unwrap_or_default();
                        let (rebind, tombstones) = if let Some(b2c) = code_mods.as_deref().and_then(|l| l.phase2c_bridge()) {
                            b2c.plan_runtime_forms_restore(rf_section, &active_mods)
                        } else {
                            let ts = rf_section
                                .bindings
                                .iter()
                                .filter(|b| fnv_save::is_codemod_runtime_form(b.form_id) && !active_mods.contains(&b.mod_id))
                                .map(|b| b.form_id)
                                .collect();
                            (Default::default(), ts)
                        };
                        if !rebind.is_empty() || !tombstones.is_empty() {
                            match serde_json::to_value(&*snap).ok().and_then(|mut v| {
                                let rep = fnv_save::rebind_runtime_forms_json(&mut v, &rebind, &tombstones);
                                info!(
                                    "load: runtime_forms_v1 restored: {} rebound, {} tombstoned forms, {} refs dropped, {} items dropped",
                                    rep.rebound_ids, rep.tombstoned_forms, rep.dropped_refs, rep.dropped_items
                                );
                                serde_json::from_value(v).ok()
                            }) {
                                Some(rebound) => Box::new(rebound),
                                None => snap,
                            }
                        } else {
                            snap
                        }
                    } else {
                        snap
                    };
                    // Test aid: `save::read_for_load` lets no save through that fails here.
                    let restore = if std::env::var_os("NVF_PLAY_TEST_LOAD_FAILS_LATE").is_some() { Err("test aid NVF_PLAY_TEST_LOAD_FAILS_LATE".to_string()) } else { rt.restore_save(&mut sim, *snap) };
                    match restore {
                        Ok(changed_refs) => {
                            info!("load: restored {}: {} changed references, {} quests, {} script instances", path.display(), changed_refs.len(), rt.game.quests.len(), rt.game.instances.len());
                            restored = true;
                            #[cfg(test)]
                            startup_tests::note(startup_tests::Hook::Restore);
                            if let Some(tweaks) = tweaks {
                                rt.game.bind_stewie_stat_settings(tweaks);
                            }
                            // SUP's GetSaveName and GetLoadedSaveSize read the last save
                            // loaded (`fnv_extender::nvse_sup4`).
                            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                            let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
                            rt.game.save_files.loaded = Some(fnv_extender::nvse_sup4::SaveFile { name, bytes });
                            if let Some(doors) = doors.as_deref_mut() {
                                doors.rest_as_restored(&sim);
                            }
                            tiles.load(&mut rt.game, &sim.world, code_mods.as_deref());
                            // The game's state the engine's part of the save holds goes
                            // back before the load's handlers run, so theirs wins: the
                            // custom map marker (`pipboy::data`, #1954).
                            crate::pipboy::data::restore_custom_marker(&mut rt.game, pending_engine.as_deref());
                            // The Script Runner's files after the save is in place (the
                            // restore takes the game's state, lambdas included, from the
                            // save): the game restart's, then the load's after LoadGame.
                            with_world(&mut rt, &mut sim, |rt| {
                                // Bind Phase 2C to the restored world before starting its guests.
                                if let Some(b2c) = code_mods.as_deref().and_then(|l| l.phase2c_bridge()) {
                                    b2c.reset_for_new_session(rt.game.world.instance_id());
                                }
                                rt.codemods = crate::codemods::Session::start(
                                    code_mods.as_deref(), saved_code_mods, &mut rt.game,
                                );
                                if let Some(mods) = rt.codemods.as_deref_mut() {
                                    mods.begin_frame(&rt.game, &rt.game.world, frame.as_deref().map(|frame| frame.0));
                                }
                            });
                            script_runner(&mut rt, &mut sim, Moment::Restart);
                            #[cfg(test)]
                            startup_tests::note(startup_tests::Hook::Restart);
                            // LoadGame, PostLoadGame and the load's files after the start
                            // menu's frames (`loaded_pending`), as the original loads a save
                            // from its main menu once those frames have run: a mod that
                            // registers its handlers there under GetGameRestarted
                            // (SetEventHandler "PostLoadGame" …) gets the load's events
                            // [documented: NVSE Event Handling, LoadGame "runs after the save
                            // has been mostly loaded"; design: run before them, as they were, a
                            // handler registered there could not get the first load, #2275].
                            rt.loaded_pending = Some(path.clone());
                            // The frames after a load are the loading screen's for the
                            // scripts, as after travel: their `Begin MenuMode 1007`
                            // blocks run (`game::menus::LOADING`) [hypothesis].
                            rt.frozen_frames = 2;
                            // The drawn world follows the restored simulation.
                            for id in changed_refs {
                                changed.write(RefChanged::restored(id.0));
                            }
                        }
                        Err(e) => {
                            // No game goes on: without a runtime no script runs, the engine
                            // part is not put back, nothing can be saved and the loading
                            // screen stays up until the next run has the main menu.
                            let why = format!("{}: {e}", path.display());
                            warn!("load: {why}; starting again on the main menu");
                            refused.write(crate::save::LoadRefused(why));
                            return;
                        }
                    }
                }
                if rt.game.ui_files.is_none() {
                    tiles.load(&mut rt.game, &sim.world, code_mods.as_deref());
                }
                if !restored {
                    if code_mods.is_some() {
                        with_world(&mut rt, &mut sim, |rt| {
                            if let Some(b2c) = code_mods.as_deref().and_then(|l| l.phase2c_bridge()) {
                                b2c.reset_for_new_session(rt.game.world.instance_id());
                            }
                            rt.codemods = crate::codemods::Session::start(
                                code_mods.as_deref(), Default::default(), &mut rt.game,
                            );
                            if let Some(mods) = rt.codemods.as_deref_mut() {
                                mods.begin_frame(&rt.game, &rt.game.world, frame.as_deref().map(|frame| frame.0));
                            }
                            if st.new_game {
                                rt.game.queue_code_mod_event(fnv_game::code_mod::Event::NewGame);
                            }
                        });
                    }
                    script_runner(&mut rt, &mut sim, Moment::Restart);
                    #[cfg(test)]
                    startup_tests::note(startup_tests::Hook::Restart);
                    // The new game's files wait for its first frame (`new_game_files`).
                    rt.new_game_files = true;
                    // The player's trees are told from the start, so a new-game file's
                    // first question about the player's model finds them.
                    rt.game.scene.watch(FormId::PLAYER_REF);
                }
                let from_source = data.issues.count("script_compiled_from_source");
                let failed = data.issues.count("script_source_does_not_compile");
                if from_source + failed > 0 {
                    info!("scripts: {from_source} units run from their source text, {failed} kept their bytes (the source does not compile)");
                    let issues = data.issues.to_json();
                    let samples = issues.as_array().into_iter().flatten().find(|x| x["kind"] == "script_source_does_not_compile").map(|x| x["samples"].clone());
                    if let Some(s) = samples {
                        info!("scripts: sources that do not compile, for example {s}");
                    }
                }
                // The functions mods call that NVForever has no entry for: their calls
                // do nothing and read 0, so a mod relying on one works in part only. Named
                // so a player's log says which (`fnvtool ext report` lists them by plugin).
                let unknown = fnv_game::source_compile::unknown_functions(&data.source_units);
                if !unknown.is_empty() {
                    const SHOWN: usize = 20;
                    let names: Vec<String> = unknown.iter().take(SHOWN).map(|(n, units)| format!("{n} ({units})")).collect();
                    warn!(
                        "scripts: {} functions the plugins' scripts call are not in NVForever, their calls do nothing (scripts calling each in brackets): {}{}",
                        unknown.len(),
                        names.join(", "),
                        if unknown.len() > SHOWN { ", ..." } else { "" }
                    );
                }
                let running = rt.game.quests.values().filter(|q| q.running).count();
                info!(
                    "scripts ready in {secs:.2} s: {} units, {} scripts, {} quests ({running} start-game-enabled quests running)",
                    data.units.len(),
                    data.scripts.len(),
                    data.quests.len()
                );
                if crate::mod_log::on() {
                    st.mod_log = Some(crate::mod_log::start(&mut rt.game));
                }
                // The AnimGroupOverride folders, read on a thread of their own from now on
                // (when the Data folder's roots are set; else once they are, `mod_file_roots`).
                rt.game.prefetch_anim_folders();
                st.rt = Some(rt);
            }
        }
    }
    // Activation, menu keys or a new runtime may have opened a menu since tiles' first
    // write. Build it before this tick's MenuMode blocks [design: ui-tile-tree.md §4.1].
    if let Some(rt) = st.rt.as_mut() {
        tiles.write(&mut rt.game);
    }
    // Scripts wait until the player stands in the world (its cell is known), and do not
    // run under the pause menu (`crate::pause`): no MenuMode code of the original's pause
    // menu is known, so script time simply stops there [decision; observer check
    // 7915-menumode-under-pause-menu asks the original]. Nor do they run under
    // a loading screen (`crate::loading`) [observed: loading-screen time does not count,
    // layer5-captures.md §8.3 e].
    // The exception: the pause menu's Mods page (`crate::tiles::mods`, T11), under which
    // the start menu's MenuMode blocks run each frame, as under the original's start menu,
    // so a mod's script fills in its page; nothing else of the frame runs [design].
    // Scripts precede begin_start in Sync. Finish installing the runtime above
    // so the cover can become ready, but hold gameplay from the first frame [design].
    let covered = cover.is_some() || screen.active();
    if crate::pause::mods_open(&paused, &page) && !covered {
        if let Some(rt) = st.rt.as_mut() {
            rt.game.cfg.frame_seconds = time.delta_secs_f64();
            // In the played world, as every run of the game's scripts (`with_world`).
            let place = Place { play: play.0, worldspace: location.world };
            with_script_world(rt, &mut sim, WorldReach::new(Some(&mut phys), Some(place)), |rt| crate::tiles::mods::tick(&mut rt.game, &mut mods_ticks));
            if mods_ticks.frames == 1 {
                info!("scripts: MenuMode {} blocks run under the pause menu's Mods page", fnv_game::game::menus::START);
            }
            if let Some(log) = st.mod_log.as_mut() {
                crate::mod_log::mods_page(log, &mut rt.game);
            }
        }
        return;
    }
    if mods_ticks.frames > 0 {
        info!("scripts: the Mods page closed after {} MenuMode frames", mods_ticks.frames);
        if let Some(rt) = st.rt.as_mut() {
            with_world(rt, &mut sim, |rt| crate::tiles::mods::close(&mut rt.game, &mut mods_ticks));
        } else {
            *mods_ticks = Default::default();
        }
    }
    let door_holds = seamless.as_deref().is_some_and(|s| s.holds_world());
    if (paused.0 && !hold.as_deref().is_some_and(|h| h.world_runs())) || covered || door_holds {
        // Under a loading screen the game is held for everyone, not only for the
        // scripts: the AI (`nvforever` residents: packages, Dialogue packages' force
        // greets, hellos, combat) reads `Game::loading` and does nothing until the
        // screen is down [owner's playtest list 7 item 24: Johnson Nash's Dialogue
        // package greeted the player in the Vikki and Vance casino while the loading
        // screen was still up]. The frozen frames after it (below) clear it again. A
        // seamless door's black holds the game the same way (`seamless::Crossing::holds_world`):
        // no conversation starts and nobody greets or fights the player through it [owner
        // 2026-12-06, #5771].
        if covered || door_holds {
            let prewarm = screen.active() && !paused.0 && screen.starting() && !screen.travelling()
                && screen.settling() && st.needs_settle_prewarm() && phys.player.is_some();
            if let Some(rt) = st.rt.as_mut() {
                rt.game.loading = true;
                if prewarm {
                    with_world(rt, &mut sim, |rt| {
                        // As on the uncovered path, refresh gameplay time before load hooks.
                        if let Some(mods) = rt.codemods.as_deref_mut() {
                            mods.begin_frame(&rt.game, &rt.game.world, frame.as_deref().map(|frame| frame.0));
                        }
                        settle_startup(rt);
                    });
                }
            }
        } else if tiles.main_menu_open() {
            if let Some(rt) = st.rt.as_mut() {
                // Startup Script Runner message boxes open under the main menu before any
                // gameplay script frame runs; hold main-menu/pause input through the answer
                // frame and finish closing the answered box so queued boxes advance and the
                // main menu unblocks once the queue drains [design].
                rt.pause_message_input = rt.game.menu == Some(MENU_MESSAGE);
                if rt.closing.is_some() {
                    with_world(rt, &mut sim, |rt| rt.finish_answer());
                }
            }
        }
        return;
    }
    let Some(character) = phys.player.as_ref() else { return };
    let player_capsule = Some(Capsule { feet: character.feet, radius: character.params.radius, height: character.params.height });
    // The aids' clock, which goes on while a menu holds the picture (`crate::pause`).
    let now = time.elapsed_secs();
    // The script steps are world aids (`crate::pause::WorldAidClock`): with
    // NVF_PLAY_AIDS_FROM_SCRIPTS they count on the clock [`start_world_aids`] starts,
    // and are moved as before when they start after the first step's time.
    let mut due = time.world_secs().map_or_else(Vec::new, |w| due_aids(st, w));
    let used = std::mem::take(&mut st.used);
    let console = std::mem::take(&mut st.console);
    let mut console_out = Vec::new();
    // What the console's lines moved (SetPos ...): the tick clears `Game::turned` first.
    let mut console_turned: BTreeSet<FormId> = BTreeSet::new();
    // A script's menu or box left open by an unattended run: answered with OK / Done.
    let on_screen = st.rt.as_ref().and_then(|rt| {
        let m = rt.game.menu.filter(|&m| is_script_menu(m))?;
        Some((m, if m == MENU_MESSAGE { rt.game.boxes.first().copied() } else { None }))
    });
    match (on_screen, st.on_screen) {
        (Some((m, f)), Some((m0, f0, _))) if (m, f) == (m0, f0) => {}
        (Some((m, f)), _) => st.on_screen = Some((m, f, now)),
        (None, _) => st.on_screen = None,
    }
    // A reputation's box (`crate::reputation`) is the engine's, not a plugin's message.
    let reputation_box = |st: &ScriptState, f: FormId| st.rt.as_ref().is_some_and(|rt| crate::reputation::is_reputation(&rt.game, f));
    if let (true, Some((MENU_MESSAGE, Some(front), _))) = (st.no_messages, st.on_screen.filter(|o| !o.1.is_some_and(|f| reputation_box(st, f)))) {
        // The buttons the front box declared, every one whatever its conditions (OK
        // answers button 0, `ScriptState::answer`, without asking whether it shows); else
        // its Message form's; neither known: left for the player.
        let buttons = st.rt.as_ref().and_then(|rt| rt.game.front_box().and_then(|b| b.buttons).or_else(|| rt.game.data.messages.get(&front).map(|m| m.buttons.len())));
        if buttons.is_some_and(asks_nothing) && st.answer(None, "--no-messages") {
            info!("--no-messages: closed message box {front}");
            st.on_screen = None;
        }
    }
    if let (Some(limit), Some((m, _, since))) = (st.auto_close, st.on_screen) {
        if now - since >= limit && st.answer(None, "test aid NVF_PLAY_TEST_SCRIPT_MENUS") {
            info!("test aid: closed menu {m} after {:.2} s", now - since);
            // The next box may show the same message: its time starts when it opens.
            st.on_screen = None;
        }
    }
    let world_secs = time.world_secs();
    let mut query_job = st.query_job.take();
    let mut observe_job = st.observe_job.take();
    let Some(rt) = st.rt.as_mut() else {
        st.query_job = query_job;
        st.observe_job = observe_job;
        return;
    };
    // Loading-screen time does not count [observed: layer5-captures.md §8.3 e]: the
    // runtime runs no script under a loading screen (`game.loading`): here, the two
    // frames after the player's place changed (the destination loads on the spot in one
    // of them). docs/spec-notes/scripts.md §7.2. Menus are the runtime's own
    // (`Game::menu`, opened by scripts and by the engine's menus).
    if rt.location.is_some_and(|l| l != *location) {
        rt.frozen_frames = 2;
    }
    rt.location = Some(*location);
    let loading = rt.frozen_frames > 0;
    rt.frozen_frames = rt.frozen_frames.saturating_sub(1);
    // The frame's time; real time while the virtual clock stands still under a menu
    // (`--menu-pause original`), so MenuMode scripts and a conversation's lines go on.
    let dt = time.delta_secs_f64();
    let t0 = Instant::now();
    let mut marked = Vec::new();
    // EnableLoadingMenu this frame (`fnv_game::functions::ui::enable_loading_menu`).
    let mut loading_menu = false;
    let mut aid_lines = Vec::new();
    let mut walks = Vec::new();
    // Apply any pre-`run_scripts` `ClearMessageQueue` (e.g. `PlaySet::Activation` or
    // dialogue result scripts) to `CornerMessages` without discarding the `Game::events`
    // watermark, and sync `corner.total()` when no undrained events are pending [design].
    if rt.game.hud.take_corner_clear() {
        let dropped = corner.clear();
        info!("corner messages: cleared {dropped} message(s) (ClearMessageQueue)");
    }
    if rt.game.events.is_empty() {
        rt.game.hud.sync_corner_queue(corner.total());
    }
    let p2b_candidates = if rt.codemods.is_some() {
        crate::codemod_p2b::collect_spatial_candidates(&sim, &phys, None)
    } else {
        Vec::new()
    };
    let p2b_data = rt.codemods.is_some().then_some(rt.game.data);
    with_world(rt, &mut sim, |rt| {
        if let Some(mods) = rt.codemods.as_deref_mut() {
            // Refresh gameplay time with the current world. The render-frame counter was
            // already rolled over in PreUpdate, so inline hook timings are retained.
            mods.begin_frame(&rt.game, &rt.game.world, frame.as_deref().map(|frame| frame.0));
        }
        // LoadGame and PostLoadGame handlers reach the world as the frame's scripts do
        // (`with_script_world`, #7915).
        with_ray_and_p2b(&mut phys, &play.0, location.world, &p2b_candidates, p2b_data.map(|d| &d.regions), || run_start_hooks(rt));
        rt.observe_inventory();
        let aid_from = rt.game.events.len();
        for &(item, limb) in &used {
            // A skill book is read (`fnv_game::books`); anything else is an aid item.
            if crate::aid::read_book(rt, item) {
                continue;
            }
            // A poison goes on the weapon in hand (`fnv_game::weapon_poison`).
            if rt.game.is_poison(item) {
                crate::aid::use_poison(rt, item);
                continue;
            }
            rt.game.forget_poison_question();
            let r = crate::aid::use_item(rt, item, limb);
            info!("script: the player used {item}: {} effect(s) started", r.effects.len());
        }
        rt.follow_player();
        run_start_files(rt, false);
        if std::mem::take(&mut rt.opening_pending) {
            // The extender's NewGame event as the new game begins; a `--cell` start is
            // the console's CenterOnCell from the main menu, which runs none
            // [documented: NVSE Event Handling, NewGame "Doesn't run for entering the
            // game using CenterOnCell from the main menu"].
            let n = with_ray_and_p2b(&mut phys, &play.0, location.world, &p2b_candidates, p2b_data.map(|d| &d.regions), || rt.game.dispatch_event("NewGame", Vec::new(), None));
            info!("scripts: NewGame ({n} handlers ran)");
            if opening_starts(rt.game.coop_guest, joining.is_some()) {
                rt.start_opening();
            } else {
                info!("new game: the opening quest is not started: a co-op guest's world is the host's");
            }
            if let Some(clock) = new_game_clock.as_deref() {
                clock.apply(&mut rt.game);
            }
        }
        for a in &due {
            let r = match a {
                ScriptAid::Walk(target) => fnv_game::runner::resolve(&rt.game, target).and_then(|r| {
                    let pos = rt.game.world.peek(r).map(|s| s.pos).or_else(|| rt.game.world.placed.get(r).map(|p| p.pos));
                    let pos = pos.ok_or_else(|| format!("{target} has no position"))?;
                    walks.push((target.clone(), pos));
                    Ok(())
                }),
                a => rt.aid(a),
            };
            match &r {
                Ok(()) => info!("test aid: script {a:?}"),
                Err(e) => warn!("test aid: script {a:?}: {e}"),
            }
            aid_lines.push(serde_json::json!({"kind": "aid", "frame": rt.game.frame, "op": format!("{a:?}"), "error": r.err(),
                "t": secs(rt.started), "gt": rt.game.time}));
        }
        due.clear();
        // Sync live physics character velocities for GetActorVelocity / GetActorVelocityAlt
        // / GetLinearVelocity / GetObjectVelocity before console calls, queries, and scripts
        // (#8370): only for the actors a getter has asked about, so a quiet frame costs
        // nothing; the first question about another is answered by the lent physics
        // (`fnv_game::phys_ask::velocity`).
        crate::jip_physics::sync_asked_velocities(&mut rt.game.jip2, &phys);
        with_ray_and_p2b(&mut phys, &play.0, location.world, &p2b_candidates, p2b_data.map(|d| &d.regions), || {
            for c in &console {
                console_out.push(crate::console::run_call(rt, c));
            }
            // Test aid NVF_PLAY_TEST_QUERIES: one query step a frame, where the console's
            // lines run (`crate::query_job`).
            if let Some(job) = query_job.as_mut() {
                job.frame(&mut rt.game, world_secs, loading);
            }
            // Test aid NVF_PLAY_TEST_OBSERVE: one tick of the observer job a frame
            // (`crate::observe_job`).
            if let Some(job) = observe_job.as_mut() {
                job.frame(&mut rt.game, world_secs, loading);
            }
        });
        console_turned.extend(rt.game.turned.iter().copied());
        if let Some(i) = rt.activate_pick.take() {
            rt.pick_activate_choice(i);
        }
        let from = rt.game.events.len();
        // A conversation with the player, a menu or a message box pauses the game:
        // nobody moves, and no trigger block runs (OnTrigger would, every frame) until it
        // is over. Under a message box GetSecondsPassed gave each OnTrigger run the time
        // since the last frame before it, again every frame, so a countdown kept in an
        // OnTrigger block ran down while the game stood still (Hidden Valley's virus
        // purge, issue #2455) [hypothesis: OnTrigger is a game-mode block, as GameMode's
        // are held under menus, scripts.md §7.7]. This frame's loading state is set first:
        // on the first frame after a loading screen the triggers are looked at before the
        // GameMode blocks run (a trigger waiting for its model holds its script,
        // `script_trigger::update`, #2571).
        rt.game.loading = loading;
        rt.game.player.live_capsule = player_capsule.map(|c| [c.radius, c.height]);
        if !rt.game.paused() {
            let objects = crate::script_trigger::objects_on_traps(&rt.triggers, &rt.game, &mut phys);
            crate::script_trigger::update(rt, &play, &phys, assets.as_deref(), player_capsule, joining.is_some(), &objects);
            if let Some(contacts) = crate::phys::itr_contacts::collect(&rt.game, &mut phys, &rt.triggers.inside) {
                with_ray_caster(&mut phys, &play.0, location.world, || rt.game.update_itr_contacts(contacts));
            } else {
                rt.game.update_itr_contacts(Default::default());
            }
        }
        rt.game.cfg.frame_seconds = dt;
        // Scripts' GetFallTimeElapsed (`fnv_extender::nvse_gaps`).
        rt.game.gaps.air_times = phys
            .player
            .iter()
            .map(|c| (FormId::PLAYER_REF, c.air_time))
            .chain(phys.npcs.iter().map(|(&r, b)| (FormId(r), b.ch.air_time)))
            .filter(|(_, t)| *t > 0.0)
            .collect();
        with_ray_and_p2b(&mut phys, &play.0, location.world, &p2b_candidates, p2b_data.map(|d| &d.regions), || {
            rt.game.tick();
            if let Some(mods) = rt.codemods.as_deref_mut() {
                mods.tick(&mut rt.game);
            }
        });
        apply_pushes(&mut rt.game, &mut phys);
        apply_clamps(&mut rt.game, &mut phys, play.index);
        rt.ticked = true;
        crate::aid::after_tick(rt, aid_from);
        // A script's `Activate player` on an actor: the player talks to it.
        rt.talk_after(from);
        rt.talk_when_awake();
        rt.finish_answer();
        rt.snapshot_inventory();
        marked = rt.newly_marked();
        loading_menu = std::mem::take(&mut rt.game.ui.loading_menu);
    });
    st.walks.extend(walks);
    st.console_out.extend(console_out);
    st.query_job = query_job;
    st.observe_job = observe_job;
    for m in rt.game.take_answered_boxes() {
        info!("--no-messages: answered message box {m} without opening it");
    }
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    rt.stats.frames += 1;
    rt.stats.total_ms += ms;
    if ms > rt.stats.worst_ms {
        rt.stats.worst_ms = ms;
        if rt.stats.frames > 1 && ms > 4.0 {
            debug!("scripts took {ms:.1} ms this frame (the longest so far)");
        }
    }
    // Effects of everything since the last frame (this frame's tick and any activation
    // by hand earlier in the frame).
    let events = std::mem::take(&mut rt.game.events);
    if let Some(active) = active.as_mut() {
        sync_closed_pipboy(&rt.game, &events, active);
    }
    let skip = std::mem::take(&mut rt.skip);
    let corner_clear_at = rt.game.hud.take_corner_clear_event_index();
    let corner_cleared = rt.game.hud.take_corner_clear();
    rt.stats.events += events.len() as u64;
    // References a `Disable 1` held enabled while they faded, disabled now: their visuals,
    // collision and enable children follow.
    let late = std::mem::take(&mut rt.game.script_looks.disabled_after_fade);
    // References a critical stage culled or brought back (SetCriticalStage,
    // `activate::drawn`), and MoveToMarkerWithFade's fades (`fade`).
    let culled = std::mem::take(&mut rt.game.script_looks.critical_changed);
    let move_fades = std::mem::take(&mut rt.game.script_looks.fades);
    let ctx = PlayCtx { sim: &sim, data: rt.game.data, index: play.index, children: &rt.children, quests: &rt.game.quests, game: &rt.game };
    let mut effects = script_events::effects_with_corner_clear(&events, &skip, corner_clear_at.unwrap_or(0), &ctx);
    if corner_cleared {
        let dropped = corner.clear();
        info!("corner messages: cleared {dropped} message(s) (ClearMessageQueue)");
    }
    // Objects a script moved, turned or resized: their collision follows (`crate::phys`).
    for r in rt.game.turned.union(&console_turned) {
        repose.write(crate::RefRepose { form_id: r.0 });
    }
    for r in late {
        info!("script: {} disabled after its fade", rt.game.data.name(r));
        effects.push(ScriptEffect::RefChanged(r.0));
        effects.extend(ctx.enable_children(r).into_iter().map(|c| ScriptEffect::RefChanged(c.0)));
    }
    for r in culled {
        info!("script: {} {} by its critical stage", rt.game.data.name(r), if rt.game.culled(r) { "culled" } else { "drawn again" });
        effects.push(ScriptEffect::RefChanged(r.0));
    }
    for (r, fade_in) in move_fades {
        info!("script: {} fades {} for MoveToMarkerWithFade", rt.game.data.name(r), if fade_in { "in after its move" } else { "out before its move" });
        effects.push(ScriptEffect::Fade { form_id: r.0, fade_in });
    }
    for r in marked {
        info!("script: {r} marked for delete");
        effects.push(ScriptEffect::RefChanged(r.0));
        effects.extend(ctx.enable_children(r).into_iter().map(|c| ScriptEffect::RefChanged(c.0)));
    }
    let t = secs(rt.started);
    let gt = rt.game.time;
    if let Some(log) = st.mod_log.as_mut() {
        crate::mod_log::frame(log, &mut rt.game, &events);
    }
    for e in &events {
        log_event(rt.game.data, &mut st.error_log, e);
        crate::dialogue::log_farewell(&mut rt.game, e);
        if let EventKind::LineStarted { info, .. } = &e.kind {
            if !hud.knows_line(*info) {
                hud.remember_line(*info, responses(&play, *info));
            }
        }
    }
    if let Some(log) = st.trace.as_mut() {
        for l in &aid_lines {
            log.write(l);
        }
        for e in &events {
            if let Ok(mut v) = serde_json::to_value(e) {
                v["t"] = serde_json::json!(t);
                v["gt"] = serde_json::json!(gt);
                log.write(&v);
            }
        }
        if !events.is_empty() || !aid_lines.is_empty() {
            let _ = log.out.flush();
        }
    }
    if loading_menu && !effects.iter().any(|e| matches!(e, ScriptEffect::Travel(_) | ScriptEffect::DoorTravel(..))) {
        info!("script: EnableLoadingMenu with no move of the player: no loading screen (a screen without travel is not built)");
    }
    let mut sent = BTreeSet::new();
    for pickup in scripted_pickups(&events, &skip) {
        sent.insert(pickup.form_id);
        changed.write(pickup);
    }
    let feet = phys.player.as_ref().map(|c| c.feet);
    // A co-op guest's quests are the host's: the guest's game shows those messages
    // (nvforever `coop`), not its own.
    let guest = rt.game.coop_guest;
    // Which script moved the player this frame; a move with no name (the engine's own) has none.
    let mover = rt.game.player_moved_by.take();
    for e in effects {
        if let ScriptEffect::Travel(t) = &e {
            let by = mover.as_ref().map_or_else(|| "not a script's SetPos or MoveTo".to_string(), |(unit, function)| format!("{function} in {unit}"));
            phys.script_move = Some((by, t.feet));
        }
        // The player's own trip through a door, not a script's MoveTo (`Loading::arriving`).
        let door = match e {
            ScriptEffect::DoorTravel(_, d) => Some(d),
            _ => None,
        };
        match e {
            ScriptEffect::RefChanged(id) => {
                if sent.insert(id) {
                    changed.write(RefChanged::new(id));
                }
            }
            ScriptEffect::Fade { form_id, fade_in } => {
                fades.write(crate::fade::RefFade { form_id, fade_in });
            }
            ScriptEffect::Travel(t) | ScriptEffect::DoorTravel(t, _) if crate::stress::holds_player() => {
                info!("test aid NVF_PLAY_TEST_STRESS: a script's move of the player to {:?} / {:?} at {:?} left out", t.interior, t.world, t.feet);
            }
            ScriptEffect::Travel(t) | ScriptEffect::DoorTravel(t, _) => {
                // A move to where the player already stands (VCG00 stage 0's MoveTo to the
                // new game's start) needs no loading; one to a spot a step away needs none
                // either, but the player is put there (#8915: `player.SetPos y` by 13 units
                // was dropped, and the player stayed outside the trigger it was moved into).
                // Farther within a loaded interior (the Dunwich Building's vision, #9289)
                // the player is put there too, facing the marker, with no loading screen.
                let near = script_move(*location, &t, feet, phys.ready_around(t.feet));
                if near == NearMove::Here {
                    info!("script: the player is moved to where they stand ({:?}); no travel", t.feet);
                } else if near == NearMove::Step {
                    phys.arrive_player(t.feet);
                    let at = phys.player.as_ref().map_or(t.feet, |c| c.feet);
                    info!("script: the player is moved a step to {:?} (asked {:?}); no travel", at, t.feet);
                } else if near == NearMove::Within {
                    let at = move_within(&mut phys, player.as_deref_mut(), seat.as_deref_mut(), &t);
                    info!("script: the player is moved within interior {:?} to {:?} (asked {:?}) heading {:.1}; no travel", t.interior, at, t.feet, t.heading_deg);
                } else {
                    // `+ 0.0` prints a level -0.0 as 0.0.
                    let pitch = t.pitch_deg.map_or_else(|| "kept".to_string(), |p| format!("{:.1}", p + 0.0));
                    info!("script: travel to {:?} / {:?} at {:?} heading {:.1} pitch {pitch}", t.interior, t.world, t.feet, t.heading_deg);
                    // With seamless doors on (`crate::seamless`) a door a script activated
                    // into the place staged and ready is crossed as by hand; any other
                    // travels behind black, not behind the loading screen [design, #5771].
                    let crossed = door.filter(|_| seamless.as_deref().is_some_and(|s| s.on)).and_then(|d| {
                        let s = seamless.as_deref_mut()?;
                        let link = crate::seamless::stage::stageable(&sim, &play, *location, d)?.ok().filter(|l| !s.declined.contains(&l.dest))?;
                        let physics = staged_phys.as_deref().and_then(|p| p.0.as_deref()).is_some_and(|p| p.ready_around(link.arrival.0));
                        let mode = s.cross_scripted(link, physics, real.as_ref().map_or(0.0, |r| r.elapsed_secs()))?;
                        info!("seamless: door 0x{d:08X}, activated by a script, crosses into {:?} ({mode:?}, {})", link.dest, s.why_held(d, link.dest));
                        Some(mode)
                    });
                    if crossed.is_some() {
                        // No loading screen comes of it, so none for anywhere either.
                        loading_menu = false;
                        continue;
                    }
                    if loading_menu {
                        // EnableLoadingMenu before the move: its screen is one for
                        // anywhere, not the destination's [documented: GECK wiki
                        // EnableLoadingMenu].
                        info!("script: EnableLoadingMenu: the travel's loading screen is one for anywhere");
                        screen.generic_next = true;
                        loading_menu = false;
                    }
                    screen.arriving = door.is_some();
                    if let Some(d) = door.filter(|_| seamless.as_deref().is_some_and(|s| s.on)) {
                        screen.black_next = true;
                        info!("seamless: door 0x{d:08X}, activated by a script, travels behind black");
                    }
                    travel.write(TravelRequest(t));
                }
            }
            ScriptEffect::OpenContainer(c) => {
                open.write(OpenContainer { container: c });
            }
            ScriptEffect::ItemAddedSound(item) => {
                if let Some(s) = script_sounds.as_deref_mut() {
                    s.items_added.push(item);
                }
            }
            ScriptEffect::Notify(mut note) => {
                // The player string codes (`&PCName;`) as they read now; ShowMessage's
                // text has them already, MessageEx's and the notes' not (`fnv_game::text_codes`).
                note.text = rt.game.expand_codes(&note.text);
                // Key strings (`&sUActnVats;`) name the keys bound now.
                if let Some(b) = bindings.as_deref() {
                    note.text = crate::lockpick::help::expand_keys(&note.text, b);
                }
                info!("on screen: {}{}", note.text.trim().replace('\n', " / "), note.log_tag());
                // ShowOff's and ITR's corner-message handlers hear it once it is queued
                // (`crate::corner_messages::CornerMessages::take_announced`, #9041).
                corner.push(note);
            }
            ScriptEffect::Quest(n) if guest && !matches!(n, crate::script_events::QuestNotice::Discovered(_)) => {
                debug!("quest message (this game's own, not shown to a co-op guest): {}", crate::quest_messages::describe(&n));
            }
            // ShowOff's ToggleQuestMessages 0: no quest line is shown (`UiRequests::quest_messages_off`).
            ScriptEffect::Quest(n) if rt.game.ui.quest_messages_off => info!("quest message dropped (ToggleQuestMessages 0): {}", crate::quest_messages::describe(&n)),
            ScriptEffect::Quest(n) => {
                info!("quest message: {}", crate::quest_messages::describe(&n));
                quest_lines.push(n);
            }
            ScriptEffect::MessageBox(mut b) => {
                // The player string codes in the text and the buttons (`fnv_game::text_codes`).
                b.text = rt.game.expand_codes(&b.text);
                b.buttons = b.buttons.iter().map(|t| rt.game.expand_codes(t)).collect();
                if let Some(k) = bindings.as_deref() {
                    b.text = crate::lockpick::help::expand_keys(&b.text, k);
                }
                hud.message_box(b)
            }
            ScriptEffect::UseFurniture(reference) => {
                info!("script: the player uses furniture {reference:08X} (a script's Activate)");
                sit.write(crate::furniture::UseFurniture { reference });
            }
            ScriptEffect::OpenTerminal(reference) => {
                info!("script: terminal {reference:08X} opens (a script's Activate)");
                terminals.write(crate::terminal::OpenTerminal { reference });
            }
            ScriptEffect::OpenLockpick(reference) => {
                info!("script: lock of {reference:08X}: the lockpicking menu is asked for (a script's Activate)");
                lockpicks.write(crate::lockpick::OpenLockpick { reference });
            }
        }
    }
    rt.game.hud.sync_corner_queue(corner.total());
}

/// Mirror the live player view's heading into `SimState`'s player reference right before
/// scripts tick so `player.GetAngle Z` observes changes made during `PlaySet::Activation`
/// rather than the pre-activation snapshot from `PlaySet::Physics` (`player::sync_sim`)
/// [hypothesis: scripts reading `player.GetAngle Z` see same-frame heading changes]. An
/// unapplied script heading write (`Game::player_heading`) is preserved until
/// [`apply_script_player_heading`] consumes it [design]. X pitch is left untouched as on
/// main pending `docs/handoff/observer-checks.md` check #124.
pub(crate) fn sync_player_heading_to_sim(
    player: Option<Res<crate::player::Player>>,
    script: Res<ScriptState>,
    mut sim: ResMut<SimState>,
) {
    let Some(player) = player else { return };
    if sim.world.peek(FormId::PLAYER_REF).is_none() {
        return;
    }
    if script.rt.as_ref().is_some_and(|rt| rt.game.player_heading.is_some()) {
        return;
    }
    let Ok(s) = sim.world.get(FormId::PLAYER_REF) else { return };
    s.rot[2] = player.heading;
}

/// Apply any player Z heading write made by scripts this frame (`SetAngle`, `SetAngleEx`,
/// `RotateAroundPoint`, `Rotate`) to [`crate::player::Player`]'s live view heading, and
/// mirror the normalized result back into `SimState` [hypothesis: player Z `SetAngle` /
/// `SetAngleEx` / `Rotate` writes update the live camera heading]. X pitch is intentionally
/// left untouched pending `docs/handoff/observer-checks.md` check #124.
///
/// NVForever choices [design]:
/// - Heading is normalized into `[0, 2pi)` via `rem_euclid(TAU)`.
/// - Non-finite values are skipped rather than poisoning view heading.
/// - Pending writes are drained and ignored while `ViewDriven(true)` (an animation owns
///   the first-person camera).
///
/// Zero-cost no-op when no script wrote the player's Z heading.
pub(crate) fn apply_script_player_heading(
    mut script: ResMut<ScriptState>,
    mut player: Option<ResMut<crate::player::Player>>,
    mut sim: ResMut<SimState>,
    view_driven: Option<Res<crate::player::ViewDriven>>,
) {
    let Some(rt) = script.rt.as_mut() else { return };
    let Some(rot_z) = rt.game.take_player_heading() else { return };
    if view_driven.as_deref().is_some_and(|v| v.0) {
        return;
    }
    let Some(player) = player.as_deref_mut() else { return };
    if rot_z.is_finite() {
        player.heading = rot_z.rem_euclid(std::f32::consts::TAU);
        if let Ok(s) = sim.world.get(FormId::PLAYER_REF) {
            s.rot[2] = player.heading;
        }
    }
}

/// The control groups scripts turned off or on this frame reach the player's controls
/// (`control::ControlLocks`; the next frame's input obeys them), the log and the trace
/// (a `controls` line with the groups now disabled).
fn sync_locks(mut script: ResMut<ScriptState>, mut locks: ResMut<ControlLocks>, mut stats: ResMut<crate::control::LockStats>) {
    let now = script.locks();
    if *locks == now {
        return;
    }
    *locks = now;
    let names = now.names();
    if script.before_opening() {
        info!("player controls: all held until the new game's opening starts");
        return;
    }
    if script.rt.as_ref().is_some_and(|rt| rt.game.is_dead(FormId::PLAYER_REF)) {
        info!("player controls: all held, the player is dead");
        return;
    }
    if script.rt.as_ref().is_some_and(|rt| rt.game.knockout(FormId::PLAYER_REF).is_some()) {
        info!("player controls: all held, the player is knocked down");
        return;
    }
    stats.changes += 1;
    if names.is_empty() {
        info!("player controls: all enabled");
    } else {
        info!("player controls: {} disabled by scripts", names.join(", "));
    }
    script.trace_note(serde_json::json!({"kind": "controls", "disabled": names}));
}

/// After a travel the script errors that repeat are said again (`crate::script_error_log`).
fn errors_said_again(mut travel: MessageReader<Travel>, mut script: ResMut<ScriptState>) {
    if travel.read().count() > 0 {
        script.error_log.moved();
    }
}

/// `walk:` test aids: the player's feet on the floor under the point (a stand-in for
/// walking there), as `NVF_PLAY_TEST_GOTO` does.
fn walk_player(mut script: ResMut<ScriptState>, mut phys: ResMut<PhysState>, mut player: ResMut<Player>) {
    if script.walks.is_empty() || phys.player.is_none() {
        return;
    }
    for (target, at) in std::mem::take(&mut script.walks) {
        let hit = phys.place_player(at, 60.0, 1000.0);
        let feet = phys.player.as_ref().map_or(at, |c| c.feet);
        player.feet = feet;
        info!("test aid: walk to {target} ({:.0}, {:.0}, {:.0}): feet ({:.1}, {:.1}, {:.1}) on {:?}", at[0], at[1], at[2], feet[0], feet[1], feet[2], hit.map(|h| h.owner));
    }
}

/// The engine's own menus that hold `PlayState::Menu` themselves (`hold_player`).
type EngineMenus<'w> = (
    Res<'w, crate::terminal::TerminalScreen>,
    Res<'w, crate::lockpick::LockpickScreen>,
    Res<'w, crate::console::Console>,
    Option<Res<'w, crate::crafting::RecipeMenu>>,
    Option<Res<'w, crate::roulette::RouletteScreen>>,
    Option<Res<'w, crate::repair::RepairServices>>,
);

/// An explicit script close also lowers the rendered Pip-Boy. The script's
/// remaining menu, if any, still holds play in `hold_player`. `active` is written only
/// when the Pip-Boy closes: a mutable look at a `ResMut` every frame marks the menu
/// changed, and the ITEMS page then drew again every frame and lost its clicks (#6117).
fn sync_closed_pipboy(game: &fnv_game::Game<'_>, events: &[Event], active: &mut impl std::ops::DerefMut<Target = ActiveMenu>) {
    if active.0.as_ref().is_some_and(|menu| menu.mode == Mode::Inventory)
        && !game.menu_open(menus::PIPBOY)
        && events.iter().any(|event| matches!(event.kind, EventKind::MenuClosed { menu } if menus::is_pipboy(menu)))
    {
        active.0 = None;
    }
}

/// While a script's menu or message box is open the player is in `PlayState::Menu`: no
/// moving, looking or activating, and the game clock stops (sim.rs) [observed: the pack
/// boxes held the world clock, layer5-captures.md §10.1]. The engine's own menus manage
/// the state themselves (menu.rs).
#[allow(clippy::type_complexity)]
fn hold_player(
    script: Res<ScriptState>,
    active: Res<ActiveMenu>,
    (paused, wait): (Res<crate::pause::Paused>, Res<crate::wait::WaitMenu>),
    (terminal, lockpick, console, recipe, roulette, repair): EngineMenus,
    (blackjack, poker, caravan, wheel, slots, darts, fillet, pool): (Option<Res<crate::blackjack::BlackjackScreen>>, Res<crate::poker::PokerScreen>, Option<Res<crate::caravan::CaravanScreen>>, Option<Res<crate::companion_wheel::WheelScreen>>, Option<Res<crate::slots::SlotsScreen>>, Option<Res<crate::minigames::DartsScreen>>, Option<Res<crate::minigames::FilletScreen>>, Option<Res<crate::pool::PoolScreen>>),
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
) {
    // The pause menu is also a `PlayState::Menu` without an engine menu: it is its own.
    // So are the wait menu (`crate::wait`), a terminal (`crate::terminal`), the
    // lockpicking menu (`crate::lockpick`), the console (`crate::console`), the recipe
    // menu (`crate::crafting`), the repair services (`crate::repair`), the blackjack table (`crate::blackjack`), the roulette
    // table (`crate::roulette`), the slot machines (`crate::slots`), the poker table (`crate::poker`), the Caravan table (`crate::caravan`) and the
    // companion wheel (`crate::companion_wheel`).
    let table = blackjack.is_some_and(|b| b.0.is_some()) || roulette.is_some_and(|r| r.0.is_some()) || poker.0.is_some() || caravan.is_some_and(|c| c.0.is_some()) || wheel.is_some_and(|w| w.0.is_some()) || slots.is_some_and(|s| s.0.is_some()) || darts.is_some_and(|d| d.0.is_some()) || fillet.is_some_and(|f| f.0.is_some()) || pool.is_some_and(|p| p.0.is_some());
    if active.0.is_some() || paused.0 || wait.is_open() || terminal.0.is_some() || lockpick.0.is_some() || console.open || recipe.is_some_and(|r| r.is_open()) || repair.is_some_and(|r| r.is_open()) || table {
        return;
    }
    let held = script.rt.as_ref().and_then(|rt| rt.game.menu).is_some_and(is_script_menu);
    match (*state.get(), held) {
        (PlayState::Playing, true) => next.set(PlayState::Menu),
        (PlayState::Menu, false) => next.set(PlayState::Playing),
        _ => {}
    }
}

/// The trace events worth a log line.
fn log_event(data: &GameData, errors: &mut crate::script_error_log::ScriptErrorLog, e: &Event) {
    let n = |f: FormId| data.name(f);
    match &e.kind {
        EventKind::StageSet { quest, stage, entries } => info!("script: {} stage {stage} set (entries {entries:?})", n(*quest)),
        EventKind::StageIgnored { quest, stage, reason } => debug!("script: {} stage {stage} ignored ({reason})", n(*quest)),
        EventKind::QuestCompleted { quest } => info!("script: quest {} completed", n(*quest)),
        EventKind::QuestStopped { quest } => debug!("script: quest {} stopped", n(*quest)),
        EventKind::ObjectiveDisplayed { quest, index, on } => info!("script: {} objective {index} displayed {on}", n(*quest)),
        EventKind::ObjectiveCompleted { quest, index, on, .. } => info!("script: {} objective {index} completed {on}", n(*quest)),
        EventKind::MessageShown { message, text, buttons, hidden } => {
            let hidden = if hidden.is_empty() { String::new() } else { format!(" (hidden by their conditions: {hidden:?})") };
            info!("script: message {} {:?}{}{hidden}", n(*message), text.as_deref().unwrap_or(""), if buttons.is_empty() { String::new() } else { format!(" buttons {buttons:?}") })
        }
        EventKind::RefEnabled { reference, fade } => info!("script: {} enabled{}", n(*reference), if *fade { " (fading in)" } else { "" }),
        EventKind::RefDisabled { reference, fade } => info!("script: {} disabled{}", n(*reference), if *fade { " (fading out)" } else { "" }),
        EventKind::Scaled { reference, scale } => info!("script: {} scaled to {scale}", n(*reference)),
        EventKind::Moved { reference, cell, pos } => info!("script: {} moved to {cell:?} {pos:?}", n(*reference)),
        EventKind::Activated { reference, by, outcome } => {
            info!("script: {} activated by {}: {}", n(*reference), n(*by), outcome.as_ref().map_or_else(String::new, |o| o.to_string()))
        }
        EventKind::ActivateChild { parent, child, delay } => info!("script: activate parent {} sets off {} after {delay:.2} s", n(*parent), n(*child)),
        EventKind::BlockRun { unit, block, on } if block != "OnTrigger" => info!("script: {block} of {unit} ran on {on:?}"),
        EventKind::MenuOpened { menu } => info!("script: menu {menu} open"),
        EventKind::MenuClosed { menu } => info!("script: menu {menu} closed"),
        EventKind::LineStarted { speaker, info, seconds, .. } => info!("script: {} says {} ({seconds:.2} s)", n(*speaker), n(*info)),
        EventKind::LineEnded { speaker, info, cut } => info!("script: {} {} line {}", n(*speaker), if *cut { "cut" } else { "ended" }, n(*info)),
        EventKind::ItemAdded { to, item, count, .. } => debug!("script: {count} x {} added to {}", n(*item), n(*to)),
        EventKind::ItemRemoved { from, item, count, .. } => debug!("script: {count} x {} removed from {}", n(*item), n(*from)),
        EventKind::Unhandled { name, unit, .. } => debug!("script: unhandled {name} in {unit}"),
        EventKind::ScriptError { unit, error } => {
            if let Some(line) = errors.line(unit, error) {
                warn!("{line}");
            }
        }
        EventKind::MalformedExpression { unit, text } => warn!("script: {unit} stops at the expression: {text}"),
        EventKind::ScriptPrint { unit, text } => info!("script: print {text:?} ({unit})"),
        EventKind::CallFailed { name, unit, error, .. } => debug!("script: {name} failed in {unit}: {error}"),
        EventKind::ArgUnread { name, unit, param, got, wanted, .. } => {
            debug!("script: {name} in {unit} could not read parameter {} ({got} as {wanted}) and went on with a default", param + 1)
        }
        _ => crate::dialogue::log_event(data, e),
    }
}

/// At exit: JIP's Script Runner `gx_` files (`fnv_game::script_runner::Moment::Exit`),
/// run once in the played world before `write_final` and process teardown so cached mod
/// INI and JSON writes flush synchronously to disk [design]. No-op when no `gx_` files
/// exist or exit scripts have already run.
fn run_exit_scripts(mut exit: MessageReader<AppExit>, mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>) {
    // A benchmark's play mode runs no Script Runner files (#5421).
    if exit.read().next().is_none() || crate::benchmark_run() {
        return;
    }
    let st = &mut *script;
    let Some(rt) = st.rt.as_mut() else {
        return;
    };
    let from = rt.game.events.len();
    let runs = with_world(rt, &mut sim, |rt| rt.game.run_exit_scripts());
    if runs.is_empty() {
        return;
    }
    log_script_runner(runs, Moment::Exit);
    let events = rt.game.events.split_off(from);
    rt.stats.events += events.len() as u64;
    if let Some(log) = st.mod_log.as_mut() {
        crate::mod_log::frame(log, &mut rt.game, &events);
    }
    for e in &events {
        log_event(rt.game.data, &mut st.error_log, e);
    }
    if let Some(log) = st.trace.as_mut() {
        let t = secs(rt.started);
        let gt = rt.game.time;
        for e in &events {
            if let Ok(mut v) = serde_json::to_value(e) {
                v["t"] = serde_json::json!(t);
                v["gt"] = serde_json::json!(gt);
                log.write(&v);
            }
        }
        if !events.is_empty() {
            let _ = log.out.flush();
        }
    }
}

/// At exit: the trace's final line and a summary in the log.
fn write_final(mut exit: MessageReader<AppExit>, mut script: ResMut<ScriptState>) {
    if exit.read().next().is_none() {
        return;
    }
    let st = &mut *script;
    if let (Some(log), Some(rt)) = (st.mod_log.as_mut(), st.rt.as_mut()) {
        crate::mod_log::finish(log, &mut rt.game);
    }
    let Some(rt) = st.rt.as_ref() else {
        info!("scripts: never ran ({})", st.off.as_deref().unwrap_or("not ready before exit"));
        return;
    };
    let g = &rt.game;
    let s = rt.stats;
    let name = |op: &u16| g.data.table.get(*op).map(|f| f.name.clone()).unwrap_or_default();
    let counts = |m: &std::collections::BTreeMap<u16, u64>| -> serde_json::Map<String, serde_json::Value> {
        m.iter().map(|(op, n)| (format!("0x{op:04X}"), serde_json::json!({"name": name(op), "calls": n}))).collect()
    };
    // Quests something happened to (most of the hundreds started at the new game only run).
    let quests: serde_json::Map<String, serde_json::Value> = g
        .quests
        .iter()
        .filter(|(_, q)| !q.stages_done.is_empty() || q.completed || !q.objectives.is_empty() || !q.running)
        .map(|(id, q)| {
            let objectives: Vec<serde_json::Value> =
                q.objectives.iter().map(|(i, o)| serde_json::json!({"index": i, "displayed": o.displayed, "completed": o.completed})).collect();
            (
                id.to_string(),
                serde_json::json!({"edid": g.data.edid_of.get(id), "running": q.running, "completed": q.completed,
                    "stage": q.stage(), "stages_done": q.stages_done, "objectives": objectives}),
            )
        })
        .collect();
    let mean = if s.frames > 0 { s.total_ms / s.frames as f64 } else { 0.0 };
    info!(
        "scripts: {} frames, {:.3} ms per frame on average, longest {:.1} ms; {} events; {} quests running; menu {:?}, {} boxes waiting; unhandled calls {}, stubbed {}",
        s.frames,
        mean,
        s.worst_ms,
        s.events,
        g.quests.values().filter(|q| q.running).count(),
        g.menu,
        g.boxes.len(),
        g.unhandled.values().sum::<u64>(),
        g.stubbed.values().sum::<u64>()
    );
    // What the scripts asked for and did not get, every run (#7896): the smoke runner
    // compares it with tools/smoke/expected/script-misses.toml.
    info!("{}", fnv_game::script_misses::ScriptMisses::of(g).line());
    if let Some(log) = st.trace.as_mut() {
        let v = serde_json::json!({"kind": "final", "frame": g.frame, "game_seconds": g.time, "frames": s.frames,
            "tick_ms": {"mean": mean, "worst": s.worst_ms}, "events": s.events,
            "quests_running": g.quests.values().filter(|q| q.running).count(), "menu": g.menu, "boxes": g.boxes,
            "quests": quests, "player": g.player, "unhandled": counts(&g.unhandled), "stubbed": counts(&g.stubbed)});
        log.write(&v);
        let _ = log.out.flush();
        info!("script trace: {} lines in {}", log.lines, log.path.display());
    }
}

/// Whether a box of `buttons` declared buttons asks nothing (none, or an OK alone), so
/// `--no-messages` closes it ([`NoMessages`]): a box with two or more stays for the player.
/// The count comes with the box (`fnv_game::Game::front_box`), else from its Message form;
/// a box with neither (a form-less box whose count was lost) is left open. A form-less
/// MessageBoxEx box has no form to count from, and until 2026-10-31 counted 0 and closed.
pub fn asks_nothing(buttons: usize) -> bool {
    buttons <= 1
}

#[cfg(any(test, feature = "test-support", feature = "report-test-support", feature = "test-fixtures"))]
impl ScriptState {
    /// A runtime over an empty load order, for tests of what works the open menu: nothing
    /// has run, no menu is open.
    #[cfg(any(test, feature = "report-test-support"))]
    pub(crate) fn over_no_plugins() -> ScriptState {
        Self::over_plugins(&[])
    }

    /// [design, #2652] A runtime over authored plugins, without loading assets or
    /// running scripts; available to downstream engine tests through `test-support`.
    pub fn over_plugins(plugins: &[fnv_esm::Plugin]) -> ScriptState {
        Self::over_plugins_with(plugins, |_| {})
    }

    /// [`ScriptState::over_plugins`], the game's data adjusted by `tweak` before it is
    /// shared (tests that need records no plugin of theirs authors, such as casinos and Caravan cards).
    pub(crate) fn over_plugins_with(plugins: &[fnv_esm::Plugin], tweak: impl FnOnce(&mut GameData)) -> ScriptState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let lo = fnv_esm::LoadOrder::new(plugins).unwrap();
        let schema = fnv_esm::Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(fnv_sim::FormStore::build(&lo, &schema)));
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::build(&lo, &schema)));
        let mut data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, refs);
        tweak(&mut data);
        let data: &'static GameData = Box::leak(Box::new(data));
        let game = fnv_extender::new_game(data, World::new(forms, refs, fnv_sim::SimConfig::default()), GameConfig::default());
        let rt = Runtime {
            game,
            runtime_id: next_runtime_id(),
            codemods: None,
            player_cell: None,
            inventory: InvView::default(),
            created_seen: None,
            marked: BTreeSet::new(),
            skip: BTreeSet::new(),
            closing: None,
            pause_message_input: false,
            restored_from_save: false,
            session_epoch: 0,
            opening_pending: false,
            new_game_files: false,
            new_game_files_waited: 0,
            load_files: false,
            wake_talk_request: None,
            wake_talk_opened: None,
            start: GameStart::default(),
            opening_notice: None,
            location: None,
            frozen_frames: 0,
            came_through: false,
            start_frames_before_load: false,
            loaded_pending: None,
            triggers: Default::default(),
            children: HashMap::new(),
            started: Instant::now(),
            ticked: false,
            stats: TickStats::default(),
            aid: crate::aid::AidStats::default(),
            activate_again: None,
            choices_passed: None,
            activate_pick: None,
        };
        ScriptState { loader: None, rt: Some(rt), off: None, trace: None, aids: Vec::new(), aids_started: false, gates: HashMap::new(), auto_close: None, no_messages: false, on_screen: None, walks: Vec::new(), new_game: false, start: GameStart::default(), used: Vec::new(), console: Vec::new(), console_out: Vec::new(), query_job: None, observe_job: None, pending_game: None, held: false, mod_log: None, separate_player_models: false, error_log: Default::default() }
    }

    /// The player answered the open menu: it closes after this frame's scripts.
    #[cfg(test)]
    pub(crate) fn answered(&self) -> bool {
        self.rt.as_ref().is_some_and(|rt| rt.closing.is_some())
    }
}

// Shared only with the wrapper's dev-dependency: private Runtime fields and the
// actual authored constructor stay owned by this module.
#[cfg(all(feature = "test-fixtures", feature = "test-support"))]
mod opening_clock_fixture;

#[cfg(all(feature = "test-fixtures", feature = "test-support"))]
mod codemod_save_fixture;

#[cfg(all(test, feature = "test-fixtures", feature = "test-support"))]
mod guest_opening_tests;

#[cfg(feature = "test-fixtures")]
#[doc(hidden)]
pub mod fixtures {
    #[cfg(feature = "test-support")]
    pub use super::opening_clock_fixture::opening_clock_app;

    #[cfg(feature = "test-support")]
    pub use super::codemod_save_fixture::insert_codemod_save_fixture;

    pub fn over_plugins(plugins: &[fnv_esm::Plugin]) -> super::ScriptState {
        super::ScriptState::over_plugins(plugins)
    }

    pub fn poll_wake_talk(state: &mut super::ScriptState) {
        state.rt.as_mut().unwrap().talk_when_awake();
    }
}

/// [design, #2403] Empty-load-order runtime for detector regressions only.
#[cfg(feature = "report-test-support")]
#[doc(hidden)]
pub fn report_progress_fixture(menu: u16) -> ScriptState {
    let mut s = ScriptState::over_no_plugins();
    s.rt.as_mut().unwrap().game.menu = Some(menu);
    s
}

#[cfg(test)]
#[path = "script_hand_tests.rs"]
mod hand_tests;

#[cfg(test)]
mod menu_open_tests;

#[cfg(test)]
mod dehydration_stage_tests;

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::activate::tests::placed;

    const ACTOR: FormId = FormId(0x100);
    const MARKER: FormId = FormId(0x200);
    const MARKER_CELL: FormId = FormId(0x301);
    const SAVED_AT: [f32; 3] = [100.0, 200.0, 300.0];

    /// A runtime and a played world over two placed references: an actor no save changed
    /// and a marker. The snapshot: the marker moved by the save, so a world without the
    /// save's changes sends the actor to the wrong place, and the actor in its fade.
    fn in_fade() -> (Runtime, SimState, fnv_game::game::GameSnapshot) {
        let mut rt = ScriptState::over_no_plugins().rt.unwrap();
        let mut refs = RefTable::default();
        refs.refs.insert(ACTOR, placed(ACTOR.0, 0x300, 0x302));
        refs.refs.insert(MARKER, placed(MARKER.0, 0x300, MARKER_CELL.0));
        let refs: &'static RefTable = Box::leak(Box::new(refs));
        let forms = rt.game.world.forms;
        let plugins = || World::new(forms, refs, fnv_sim::SimConfig::default());
        let mut sim = SimState { forms, refs, world: plugins() };
        let mut s = with_world(&mut rt, &mut sim, |rt| {
            rt.game.world.get(MARKER).unwrap().pos = SAVED_AT;
            rt.game.snapshot()
        });
        s.fade_moves.insert(ACTOR, fnv_game::functions::misc::FadeMove { marker: MARKER, offset: [1.0, 0.0, 0.0], at: s.time + 1.0 });
        sim.world = plugins();
        (rt, sim, s)
    }

    /// #1589: the move a save caught during its fade is on the played world from the
    /// restore, before any tick, and is redrawn though the save did not change the actor.
    #[test]
    fn a_fade_move_in_a_save_is_made_on_the_played_world() {
        let (mut rt, mut sim, s) = in_fade();
        let changed = rt.restore_save(&mut sim, s).unwrap();
        assert_eq!(changed, [ACTOR, MARKER], "the actor once, with what the save changed");
        let there = [SAVED_AT[0] + 1.0, SAVED_AT[1], SAVED_AT[2]];
        let moved = sim.world.peek(ACTOR).expect("on the played world");
        assert_eq!((moved.pos, moved.cell), (there, Some(MARKER_CELL)));
        assert!(rt.game.world.peek(ACTOR).is_none(), "the game holds its stand-in between turns");
        assert!(rt.game.script_looks.fade_moves.is_empty(), "nothing is left to make it again");
        // What a script reads in its turn.
        with_world(&mut rt, &mut sim, |rt| assert_eq!(rt.game.world.peek(ACTOR).unwrap().pos, there));
    }

    /// #1590: a refused restore touches neither world.
    #[test]
    fn a_refused_restore_leaves_the_played_world_as_it_was() {
        let (mut rt, mut sim, mut s) = in_fade();
        s.format = "fnv.game.state/2".into();
        let e = rt.restore_save(&mut sim, s).unwrap_err();
        assert!(e.contains("unsupported snapshot format"), "{e}");
        assert!(sim.world.peek(ACTOR).is_none() && sim.world.peek(MARKER).is_none());
        assert!(!rt.restored_from_save);
    }

    /// The session fields that `take_session` drains survive a `Game::restore` refusal.
    #[test]
    fn a_refused_restore_keeps_active_save_file_session_sentinels() {
        use fnv_extender::nvse_sup4::{SaveFile, SaveFiles};
        let (mut rt, mut sim, good) = in_fade();
        rt.game.save_files = SaveFiles {
            saved: Some(SaveFile { name: "owned-active-save".into(), bytes: 41 }),
            loaded: Some(SaveFile { name: "owned-active-load".into(), bytes: 73 }),
        };
        let before = rt.game.save_files.clone();
        let played = sim.world.snapshot();
        let stand_in = rt.game.world.snapshot();
        let mut refused = good.clone();
        refused.format = "fnv.game.state/unsupported-test".into();
        // World restoration is valid: the refusal is in Game::restore, after the
        // old ordering had already drained these active session fields.
        fnv_sim::World::restore(sim.forms, sim.refs, &refused.sim).unwrap();
        let error = rt.restore_save(&mut sim, refused).unwrap_err();
        assert!(error.contains("unsupported snapshot format"), "{error}");
        assert_eq!(rt.game.save_files, before, "a refused Game restore must not drain the active session");
        assert_eq!(sim.world.snapshot(), played);
        assert_eq!(rt.game.world.snapshot(), stand_in);
        assert!(!rt.restored_from_save);
        assert_eq!(rt.session_epoch, 0, "a refused restore must not advance the committed session epoch");
        // The successful neighbor still transfers this same active session.
        rt.restore_save(&mut sim, good).unwrap();
        assert_eq!(rt.game.save_files, before);
        assert!(rt.restored_from_save);
        assert_eq!(rt.session_epoch, 1, "a committed restore advances the session epoch");
        assert_eq!(sim.world.peek(ACTOR).unwrap().cell, Some(MARKER_CELL));
    }

    #[test]
    fn a_loaded_game_rolls_at_the_players_level_before_any_tick() {
        let mut state = ScriptState::over_no_plugins();
        let rt = state.rt.as_mut().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let mut sim = SimState { forms, refs, world: World::new(forms, refs, fnv_sim::SimConfig::default()) };
        rt.game.player.level = Some(20);
        let save = rt.game.snapshot();
        assert_eq!(save.sim.config.player_level, 1);
        rt.restore_save(&mut sim, save).unwrap();
        assert_eq!(sim.world.roll_level(), 20);
        assert_eq!(sim.world.config().player_level, 1);
    }

    /// #2797 (and #1573 for the player): a save made while an NPC and the player sat
    /// loads with both standing in the game's state; the engine reports a new seat.
    #[test]
    fn a_load_stands_every_seated_actor_up() {
        use fnv_game::game::FurnitureUse;
        let (mut rt, mut sim, _) = in_fade();
        let seat = FurnitureUse { reference: MARKER, marker_id: 11, state: 3 };
        rt.game.set_furniture_use(ACTOR, Some(seat));
        rt.game.set_furniture_use(FormId::PLAYER_REF, Some(seat));
        let save = with_world(&mut rt, &mut sim, |rt| rt.game.snapshot());
        assert_eq!(save.extra[&ACTOR].furniture, Some(seat));
        rt.restore_save(&mut sim, save).unwrap();
        assert_eq!(rt.game.furniture_use(ACTOR), None, "the NPC stands");
        assert_eq!(rt.game.furniture_use(FormId::PLAYER_REF), None, "the player stands");
        assert!(!rt.game.furniture_used_by_other(FormId::PLAYER_REF, MARKER), "the seat is free");
    }

    #[test]
    fn start_menu_actor_list_edit_survives_restore_save() {
        use fnv_esm::raw::{write_subrecords, Subrecord};

        const ALPHA_TOKEN: u32 = 0x951;
        const BETA_TOKEN: u32 = 0x952;
        const ALPHA_CITIZEN: u32 = 0x801;
        const BETA_CITIZEN: u32 = 0x802;
        const ALPHA_CRITTER: u32 = 0x811;
        const BETA_CRITTER: u32 = 0x812;
        const CITIZEN_POOL: u32 = 0x821;
        const CRITTER_POOL: u32 = 0x831;
        const PATCH_SCRIPT: u32 = 0x900;
        const PATCH_QUEST: u32 = 0x901;
        const CELL_ALPHA: u32 = 0xA00;
        const LOADED_CRITTER: u32 = 0xA11;
        const LOADED_CITIZEN: u32 = 0xA21;

        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |s: &str| [s.as_bytes(), &[0]].concat();
        let rec = |sig: &[u8; 4], id: u32, subs: &[Subrecord]| {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        };
        let grup = |label: [u8; 4], gtype: i32, body: &[u8]| {
            [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
        };
        let top = |sig: &[u8; 4], body: &[u8]| grup(*sig, 0, body);
        let actor = |sig: &[u8; 4], id: u32, edid: &str, token: u32| {
            rec(sig, id, &[sub(b"EDID", z(edid)), sub(b"CNTO", [token.to_le_bytes(), 1i32.to_le_bytes()].concat())])
        };
        let lvlo = |entry: u32| {
            [1u16.to_le_bytes().to_vec(), vec![0; 2], entry.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), vec![0; 2]].concat()
        };
        let list = |sig: &[u8; 4], id: u32, edid: &str, entry: u32| {
            rec(sig, id, &[sub(b"EDID", z(edid)), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", lvlo(entry))])
        };
        let placed_ref = |sig: &[u8; 4], id: u32, base: u32| {
            rec(sig, id, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
        };

        // Minimal valid SCDA stub + extender SCTX so Auto mode compiles the MenuMode 1013 block.
        let scda: Vec<u8> = [
            0x1Du16.to_le_bytes().as_slice(),
            &0u16.to_le_bytes(),
            &0x10u16.to_le_bytes(),
            &6u16.to_le_bytes(),
            &0u16.to_le_bytes(),
            &4u32.to_le_bytes(),
            &0x11u16.to_le_bytes(),
            &0u16.to_le_bytes(),
        ]
        .concat();
        let mut schr = vec![0u8; 4];
        schr.extend(0u32.to_le_bytes());
        schr.extend((scda.len() as u32).to_le_bytes());
        schr.extend(0u32.to_le_bytes());
        schr.extend(1u16.to_le_bytes()); // Quest script
        schr.extend(1u16.to_le_bytes());
        let sctx = b"scn StartMenuPatchScript\n\
string_var sMarker\n\
Begin MenuMode 1013\n\
    if GetGameRestarted\n\
        LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n\
        LeveledListReplaceForm CitizenPool AlphaCitizen BetaCitizen\n\
    endif\n\
End\n";
        let scpt = rec(
            b"SCPT",
            PATCH_SCRIPT,
            &[sub(b"EDID", z("StartMenuPatchScript")), sub(b"SCHR", schr), sub(b"SCDA", scda), sub(b"SCTX", sctx.to_vec())],
        );
        let qust = rec(
            b"QUST",
            PATCH_QUEST,
            &[
                sub(b"EDID", z("StartMenuPatchQuest")),
                sub(b"SCRI", PATCH_SCRIPT.to_le_bytes().to_vec()),
                sub(b"DATA", [1u8, 50, 0, 0, 0, 0, 0, 0].to_vec()), // bit 0 = Start game enabled
            ],
        );
        let cell_alpha = [
            rec(b"CELL", CELL_ALPHA, &[sub(b"EDID", z("CellAlpha")), sub(b"DATA", vec![1])]),
            grup(
                CELL_ALPHA.to_le_bytes(),
                6,
                &grup(
                    CELL_ALPHA.to_le_bytes(),
                    9,
                    &[placed_ref(b"ACRE", LOADED_CRITTER, CRITTER_POOL), placed_ref(b"ACHR", LOADED_CITIZEN, CITIZEN_POOL)].concat(),
                ),
            ),
        ]
        .concat();
        let bytes = [
            rec(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
            top(b"MISC", &[rec(b"MISC", ALPHA_TOKEN, &[sub(b"EDID", z("AlphaToken"))]), rec(b"MISC", BETA_TOKEN, &[sub(b"EDID", z("BetaToken"))])].concat()),
            top(b"NPC_", &[actor(b"NPC_", ALPHA_CITIZEN, "AlphaCitizen", ALPHA_TOKEN), actor(b"NPC_", BETA_CITIZEN, "BetaCitizen", BETA_TOKEN)].concat()),
            top(b"CREA", &[actor(b"CREA", ALPHA_CRITTER, "AlphaCritter", ALPHA_TOKEN), actor(b"CREA", BETA_CRITTER, "BetaCritter", BETA_TOKEN)].concat()),
            top(b"LVLN", &list(b"LVLN", CITIZEN_POOL, "CitizenPool", ALPHA_CITIZEN)),
            top(b"LVLC", &list(b"LVLC", CRITTER_POOL, "CritterPool", ALPHA_CRITTER)),
            top(b"SCPT", &scpt),
            top(b"QUST", &qust),
            top(b"CELL", &grup(0i32.to_le_bytes(), 2, &grup(0i32.to_le_bytes(), 3, &cell_alpha))),
        ]
        .concat();
        let plugin = fnv_esm::Plugin::parse(&bytes, "StartMenuLeveled.esm".into()).unwrap();
        let mut state = ScriptState::over_plugins(&[plugin]);
        let mut rt = state.rt.take().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let mut sim = SimState { forms, refs, world: World::new(forms, refs, fnv_sim::SimConfig::default()) };

        // Save snapshot made before the start-menu script edited the lists, with CellAlpha loaded.
        let save = {
            let mut pre = fnv_extender::new_game(rt.game.data, World::new(forms, refs, fnv_sim::SimConfig::default()), rt.game.cfg);
            pre.loaded_cells.insert(FormId(CELL_ALPHA));
            pre.snapshot()
        };

        // Start-menu phase: start-game-enabled quest runs in MenuMode 1013 under GetGameRestarted.
        with_world(&mut rt, &mut sim, |rt| {
            rt.game.new_game();
            assert!(rt.game.other.lev_actors.is_empty());
            rt.game.page_tick(1013);
        });
        assert!(rt.game.other.lev_actors.contains_key(&FormId(CRITTER_POOL)));
        assert!(rt.game.other.lev_actors.contains_key(&FormId(CITIZEN_POOL)));

        // Restoring the save must preserve the start-menu LVLC/LVLN edits and apply them to
        // display_base, runtime_template_source, inventory sources, and loaded actor pins.
        rt.restore_save(&mut sim, save).unwrap();

        let at = fnv_sim::zones::LevelAt::plain(1);
        assert!(rt.game.other.lev_actors.contains_key(&FormId(CRITTER_POOL)));
        assert!(rt.game.other.lev_actors.contains_key(&FormId(CITIZEN_POOL)));
        assert_eq!(rt.game.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(rt.game.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(BETA_CITIZEN));
        assert_eq!(
            rt.game.runtime_template_source(FormId(CRITTER_POOL), FormId(LOADED_CRITTER), at, |d| d.template_stats).map(|(id, _)| id),
            Some(FormId(BETA_CRITTER)),
        );
        assert_eq!(
            rt.game.runtime_template_source(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN), at, |d| d.template_stats).map(|(id, _)| id),
            Some(FormId(BETA_CITIZEN)),
        );
        assert_eq!(sim.world.item_count(FormId(LOADED_CRITTER), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(sim.world.item_count(FormId(LOADED_CRITTER), FormId(ALPHA_TOKEN)).unwrap(), 0);
        assert_eq!(sim.world.item_count(FormId(LOADED_CITIZEN), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(sim.world.item_count(FormId(LOADED_CITIZEN), FormId(ALPHA_TOKEN)).unwrap(), 0);
        assert_eq!(
            rt.game.pinned_actor_picks().get(&FormId(LOADED_CRITTER)).and_then(|m| m.get(&FormId(CRITTER_POOL))).copied(),
            Some(Some(FormId(BETA_CRITTER))),
        );
        assert_eq!(
            rt.game.pinned_actor_picks().get(&FormId(LOADED_CITIZEN)).and_then(|m| m.get(&FormId(CITIZEN_POOL))).copied(),
            Some(Some(FormId(BETA_CITIZEN))),
        );
    }

    /// #8384: a load pins the loaded actors a save has no pins for (an older save) at the
    /// level the played world reads with its session back: a level-modifier setting a
    /// start-menu frame changed raises the actor's level, so its pick is the higher entry.
    #[test]
    fn restore_save_pins_unsaved_actors_at_the_world_sessions_level() {
        use fnv_esm::raw::{write_subrecords, Subrecord};

        const LOW_CRITTER: u32 = 0x811;
        const HIGH_CRITTER: u32 = 0x812;
        const CRITTER_POOL: u32 = 0x831;
        const BOSS_MULT: u32 = 0x960;
        const CELL_ALPHA: u32 = 0xA00;
        const BOSS_CRITTER: u32 = 0xA11;

        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |s: &str| [s.as_bytes(), &[0]].concat();
        let rec = |sig: &[u8; 4], id: u32, subs: &[Subrecord]| {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        };
        let grup = |label: [u8; 4], gtype: i32, body: &[u8]| {
            [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
        };
        let top = |sig: &[u8; 4], body: &[u8]| grup(*sig, 0, body);
        let lvlo = |level: u16, entry: u32| {
            [level.to_le_bytes().to_vec(), vec![0; 2], entry.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), vec![0; 2]].concat()
        };
        // Level 1: LowCritter; level 10: HighCritter. Made-up values throughout.
        let pool = rec(
            b"LVLC",
            CRITTER_POOL,
            &[sub(b"EDID", z("CritterPool")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", lvlo(1, LOW_CRITTER)), sub(b"LVLO", lvlo(10, HIGH_CRITTER))],
        );
        // The Boss level modifier (XLCM 3) at the setting's record value 2: level 1 reads
        // the list at 2 (LowCritter); the session's 10 reads it at 10 (HighCritter).
        let boss = rec(
            b"ACRE",
            BOSS_CRITTER,
            &[sub(b"NAME", CRITTER_POOL.to_le_bytes().to_vec()), sub(b"XLCM", 3i32.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])],
        );
        let cell_alpha = [
            rec(b"CELL", CELL_ALPHA, &[sub(b"EDID", z("CellAlpha")), sub(b"DATA", vec![1])]),
            grup(CELL_ALPHA.to_le_bytes(), 6, &grup(CELL_ALPHA.to_le_bytes(), 9, &boss)),
        ]
        .concat();
        let bytes = [
            rec(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
            top(b"GMST", &rec(b"GMST", BOSS_MULT, &[sub(b"EDID", z("fLeveledActorMultBoss")), sub(b"DATA", 2.0f32.to_le_bytes().to_vec())])),
            top(
                b"CREA",
                &[rec(b"CREA", LOW_CRITTER, &[sub(b"EDID", z("LowCritter"))]), rec(b"CREA", HIGH_CRITTER, &[sub(b"EDID", z("HighCritter"))])].concat(),
            ),
            top(b"LVLC", &pool),
            top(b"CELL", &grup(0i32.to_le_bytes(), 2, &grup(0i32.to_le_bytes(), 3, &cell_alpha))),
        ]
        .concat();
        let plugin = fnv_esm::Plugin::parse(&bytes, "SessionLevel.esm".into()).unwrap();
        let mut state = ScriptState::over_plugins(&[plugin]);
        let mut rt = state.rt.take().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let mut sim = SimState { forms, refs, world: World::new(forms, refs, fnv_sim::SimConfig::default()) };

        // A save with CellAlpha loaded and no pins (as an older save), no level fixed.
        let save = {
            let mut pre = fnv_extender::new_game(rt.game.data, World::new(forms, refs, fnv_sim::SimConfig::default()), rt.game.cfg);
            pre.loaded_cells.insert(FormId(CELL_ALPHA));
            assert_eq!(pre.display_base(FormId(CRITTER_POOL), FormId(BOSS_CRITTER)), FormId(LOW_CRITTER), "the record's share");
            pre.snapshot()
        };
        assert!(save.actor_picks.is_empty());

        // A start-menu frame changes the setting: a world session edit.
        with_world(&mut rt, &mut sim, |rt| {
            rt.game.world.change_setting("fLeveledActorMultBoss", fnv_sim::settings::Setting::Float(10.0)).unwrap();
        });

        rt.restore_save(&mut sim, save).unwrap();
        assert_eq!(sim.world.setting_f32("fLeveledActorMultBoss"), Some(10.0), "the session's setting is kept");
        assert_eq!(
            rt.game.pinned_actor_picks().get(&FormId(BOSS_CRITTER)).and_then(|m| m.get(&FormId(CRITTER_POOL))).copied(),
            Some(Some(FormId(HIGH_CRITTER))),
            "pinned at the session's level, not the record's",
        );
        assert_eq!(rt.game.display_base(FormId(CRITTER_POOL), FormId(BOSS_CRITTER)), FormId(HIGH_CRITTER));
    }
}

#[cfg(test)]
mod no_messages_tests {
    use super::*;

    #[test]
    fn a_box_of_one_button_asks_nothing() {
        assert!(asks_nothing(0) && asks_nothing(1));
        assert!(!asks_nothing(2));
    }

    /// The front box, waiting, of a message with `buttons` buttons.
    fn box_open(buttons: usize) -> ScriptState {
        let mut s = ScriptState::over_no_plugins();
        let g = &mut s.rt.as_mut().unwrap().game;
        let m = FormId(0x810);
        g.message_box = Some(fnv_game::game::MessageBox { message: m, buttons, pressed: None, owner: Some("owner".into()), hidden: Vec::new() });
        g.show_box_buttons(m, buttons);
        assert_eq!(g.menu, Some(MENU_MESSAGE));
        s
    }

    fn pressed(s: &ScriptState) -> Option<i32> {
        s.rt.as_ref().unwrap().game.message_box.as_ref().and_then(|m| m.pressed)
    }

    /// #2925: OK on a box without buttons (the Broken Mr. Handy's "the robot jumps to
    /// life") answers button 0, as the player's OK; before, the box's OK was refused once
    /// the box had a `message_box` of 0 buttons, and had none to answer before that.
    #[test]
    fn ok_on_a_box_without_buttons_answers_button_0() {
        let mut s = box_open(0);
        assert!(!s.answer(Some(1), "key"), "no second button");
        assert_eq!(pressed(&s), None);
        assert!(s.answer(None, "OK"));
        assert_eq!(pressed(&s), Some(0));
        assert!(s.answered(), "the box closes after the frame's scripts");
    }

    #[test]
    fn two_box_owners_read_their_own_reply_once_after_both_close() {
        use fnv_game::{data::Compiled, game::{GameEnv, RunCtx}};
        use fnv_script::{ScriptKind, ScriptUnit, UnitOwner};

        let mut st = ScriptState::over_no_plugins();
        let g = &mut st.rt.as_mut().unwrap().game;
        let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = fnv_esm::Schema::load_dir(schemas.join("fnv")).unwrap();
        let catalogue = serde_json::from_slice(&std::fs::read(schemas.join("script/functions.json")).unwrap()).unwrap();
        let order = fnv_esm::LoadOrder::new(&[]).unwrap();
        let mut data = GameData::build(&order, &schema, g.data.table.clone(), &catalogue, g.world.placed);
        let script = FormId(0x900);
        let source = r#"short picked
short again
Begin OnActivate
MessageBoxEx "Proceed?|Continue|More|Cancel"
End
Begin GameMode
set picked to GetButtonPressed
set again to GetButtonPressed
End"#;
        let compiled = fnv_script::compile::compile_runtime(source, &data.table, &GameEnv { g });
        assert!(compiled.errors().next().is_none(), "{:?}", compiled.diags);
        let decoded = fnv_script::decode(&compiled.bytes, &data.table);
        let unit = ScriptUnit {
            plugin: "fixture".into(), owner: UnitOwner::Other { sig: "SCPT".into(), form: script.0, ordinal: 0 },
            kind: ScriptKind::Object, header: Default::default(), variables: compiled.variables,
            refs: compiled.refs, has_scda: true, bytes: compiled.bytes, source: Some(source.into()),
        };
        data.scripts.insert(script, data.units.len());
        data.units.push(Compiled::new(unit, decoded.program, 0));
        g.data = Box::leak(Box::new(data));

        let owners = [FormId(0x901), FormId(0x902)];
        for reference in owners {
            let key = InstKey::Ref { reference };
            let ctx = RunCtx { self_ref: Some(reference), ..Default::default() };
            assert!(g.run_event(key, script, event::ON_ACTIVATE, None, ctx));
        }
        assert_eq!(g.boxes, [FormId(0), FormId(0)]);
        for button in [2, 1] {
            assert!(st.answer(Some(button), "fixture"));
            st.rt.as_mut().unwrap().finish_answer();
        }

        let g = &mut st.rt.as_mut().unwrap().game;
        assert!(g.boxes.is_empty() && g.menu.is_none());
        // Read after both closures, in reverse owner order.
        for (reference, button) in owners.into_iter().zip([2.0, 1.0]).rev() {
            let key = InstKey::Ref { reference };
            let ctx = RunCtx { self_ref: Some(reference), ..Default::default() };
            assert!(g.run_event(key, script, event::GAME_MODE, None, ctx));
            assert_eq!(g.var(key, 1), Value::Num(button));
            assert_eq!(g.var(key, 2), Value::Num(-1.0));
        }
    }

    /// A box with buttons still refuses a button it does not have.
    #[test]
    fn a_box_with_buttons_refuses_a_button_past_its_last() {
        let mut s = box_open(2);
        assert!(!s.answer(Some(2), "key"));
        assert_eq!(pressed(&s), None);
        assert!(s.answer(Some(1), "key"));
        assert_eq!(pressed(&s), Some(1));
    }
}

#[cfg(test)]
mod runtime_start_tests {
    use super::runtime_waits;

    #[test]
    fn the_runtime_waits_for_the_main_menu_to_open() {
        assert!(runtime_waits(false, true), "the menu opens later this frame");
        assert!(runtime_waits(true, false));
        assert!(!runtime_waits(false, false), "the menu is open, paused, or was never asked for");
    }
}

#[cfg(test)]
mod exit_script_tests {
    use super::*;
    use fnv_game::mod_files::{set_roots, Roots};

    fn fresh_app() -> App {
        let mut app = App::new();
        let st = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let rt = st.rt.as_ref().unwrap();
            (rt.game.world.forms, rt.game.world.placed)
        };
        let sim = SimState { forms, refs, world: World::new(forms, refs, fnv_sim::SimConfig::default()) };
        app.add_message::<AppExit>()
            .insert_resource(st)
            .insert_resource(sim)
            .add_systems(Last, (run_exit_scripts, write_final).chain().after(bevy::window::ExitSystems));
        app
    }

    #[test]
    fn app_exit_runs_gx_scripts_once_and_flushes_cached_ini_to_disk() {
        let _guard = crate::mod_roots_test_lock();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("nvf-play-gx-exit-{}-{stamp}", std::process::id()));
        let data = base.join("game/Data");
        let layer = base.join("mods");
        let scripts = data.join("NVSE/Plugins/Scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(&layer).unwrap();
        std::fs::write(
            scripts.join("gx_flush.txt"),
            "SaveCachedIni \"play_exit_test.ini\"\r\nCloseFileSO \"play_exit_test.ini\"\r\nPrintC \"play-gx-ran\"\r\n",
        )
        .unwrap();
        set_roots(Roots { read: vec![layer.clone(), data], write: Some(layer.clone()), ..Roots::default() });

        let mut app = fresh_app();
        // Seed cached INI value in memory (not written to disk until gx_flush.txt runs).
        {
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let rt = st.rt.as_mut().unwrap();
            rt.game
                .run_source("GetINIFloatOrCreate_Cached \"General:fPlayExit\" \"play_exit_test.ini\" 19.25\n", Default::default())
                .unwrap();
        }
        let ini_path = layer.join("Config/play_exit_test.ini");

        // An update without AppExit must not trigger exit scripts.
        app.update();
        assert!(!ini_path.is_file(), "gx_ script must not run before AppExit");

        // AppExit triggers run_exit_scripts once and flushes cached INI to disk.
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert!(ini_path.is_file(), "AppExit must run gx_ script and flush cached INI");
        let text = std::fs::read_to_string(&ini_path).unwrap();
        assert!(text.contains("19.25"), "flushed INI text: {text:?}");
        let events_after_first = app.world().resource::<ScriptState>().rt.as_ref().unwrap().stats.events;
        assert!(events_after_first >= 1, "gx_ PrintC event should be counted before write_final");

        // Repeated AppExit is idempotent and does not re-execute gx_flush.txt.
        std::fs::remove_file(&ini_path).unwrap();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert!(!ini_path.exists(), "repeated AppExit must not re-run gx_ scripts");
        assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().stats.events, events_after_first);

        set_roots(Roots::default());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn app_exit_without_gx_scripts_is_a_vanilla_no_op() {
        let _guard = crate::mod_roots_test_lock();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("nvf-play-gx-empty-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        set_roots(Roots { read: vec![base.clone()], ..Roots::default() });

        let mut app = fresh_app();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().stats.events, 0);

        set_roots(Roots::default());
        std::fs::remove_dir_all(&base).ok();
    }

    fn scripts_app(script: ScriptState) -> App {
        use crate::loading::Loading;
        let mut app = App::new();
        let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).unwrap()));
        let schema = Box::leak(Box::<fnv_esm::Schema>::default());
        let index = Box::leak(Box::<fnv_world::WorldIndex>::default());
        let sim = SimState::new_with_mod_roots(lo, schema, index, &[]);
        let mut main_menu = crate::main_menu::MainMenu::default();
        main_menu.open = true;
        app.insert_resource(PlayWorld(crate::PlayData {
                lo, schema, index, world: 0xDA726, interior: None, eye: [0.0; 3],
                heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0,
                start_at_cell_spot: false, packages: false,
            }))
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(Loading::default())
            .insert_resource(Location { world: 0xDA726, interior: None })
            .insert_resource(main_menu)
            .insert_resource(crate::pause::Paused(true))
            .init_resource::<Time>()
            .init_resource::<PhysState>()
            .init_resource::<crate::pause::PlayClock>()
            .init_resource::<crate::pause::Page>()
            .init_resource::<crate::tiles::mods::ModsPage>()
            .init_resource::<ScriptHud>()
            .init_resource::<crate::corner_messages::CornerMessages>()
            .init_resource::<crate::quest_messages::QuestMessages>()
            .add_message::<RefChanged>()
            .add_message::<TravelRequest>()
            .add_message::<crate::fade::RefFade>()
            .add_message::<crate::RefRepose>()
            .add_message::<OpenContainer>()
            .add_message::<ItemUsed>()
            .add_message::<crate::furniture::UseFurniture>()
            .add_message::<crate::terminal::OpenTerminal>()
            .add_message::<crate::lockpick::OpenLockpick>()
            .add_message::<crate::save::LoadRefused>();

        app
    }

    #[test]
    fn ready_loader_restores_save_but_holds_load_hooks_under_start_cover() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::loading::{Loading, StartCover};

        let _guard = crate::mod_roots_test_lock();
        let data = tempfile::tempdir().unwrap();
        let scripts = data.path().join("NVSE/Plugins/Scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(scripts.join("gl_probe.txt"), "CallAfterFrames 1 (Begin Function { }\nMessageBoxEx \"Probe|Ok\"\nEnd)\n").unwrap();
        set_roots(Roots { read: vec![data.path().to_owned()], ..Roots::default() });
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok((rt.game.data, 0.0))).unwrap();
        script.loader = Some(Mutex::new(rx));
        script.pending_game = Some(PendingGame(Box::new(rt.game.snapshot()), "test.sav".into(), Default::default()));
        let mut app = scripts_app(script);
        let world = app.world_mut();
        world.resource_mut::<crate::pause::Paused>().0 = false;
        world.resource_mut::<crate::main_menu::MainMenu>().open = false;
        let mut phys = world.resource_mut::<PhysState>();
        phys.player = Some(phys.world.add_character(0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 2.0]));
        world.insert_resource(StartCover);
        assert!(!world.resource::<Loading>().active());
        world.run_system_once(run_scripts).unwrap();
        let rt = world.resource::<ScriptState>().rt.as_ref().unwrap();
        assert!(rt.game.boxes.is_empty());
        assert!(rt.game.loading);
        assert!(!rt.came_through);
        assert_eq!(rt.loaded_pending.as_deref(), Some(std::path::Path::new("test.sav")));
        world.remove_resource::<StartCover>();
        world.run_system_once(run_scripts).unwrap();
        let rt = world.resource::<ScriptState>().rt.as_ref().unwrap();
        assert!(rt.came_through && rt.loaded_pending.is_none());
        // Let the two post-load MenuMode frames finish and the delayed call run.
        for _ in 0..2 {
            world.run_system_once(run_scripts).unwrap();
        }
        assert_eq!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.boxes.len(), 1);
        set_roots(Roots::default());
    }

    #[test]
    fn main_menu_run_scripts_advances_queued_message_boxes_and_clears_input_hold() {
        use bevy::ecs::system::RunSystemOnce;

        let mut script = ScriptState::over_no_plugins();
        {
            let rt = script.rt.as_mut().unwrap();
            for label in ["Startup Notice 1/3|Ok", "Startup Notice 2/3|Ok", "Startup Notice 3/3|Ok"] {
                rt.game.run_source(&format!("MessageBoxEx \"{label}\"\n"), Default::default()).unwrap();
            }
            assert_eq!(rt.game.menu, Some(MENU_MESSAGE));
            assert_eq!(rt.game.boxes.len(), 3);
        }

        let mut app = scripts_app(script);
        // Frame with box 1 open, unanswered: holds main-menu/pause input and keeps 3 boxes.
        app.world_mut().run_system_once(run_scripts).unwrap();
        {
            let st = app.world().resource::<ScriptState>();
            assert!(st.pause_message_has_input());
            let rt = st.rt.as_ref().unwrap();
            assert_eq!(rt.game.menu, Some(MENU_MESSAGE));
            assert_eq!(rt.game.boxes.len(), 3);
        }

        // Answer boxes 1, 2, 3 one by one: each run_scripts call closes the answered box and
        // advances the queue while holding input through the answer frame itself.
        for remaining in [2usize, 1, 0] {
            assert!(app.world_mut().resource_mut::<ScriptState>().answer(Some(0), "click"));
            app.world_mut().run_system_once(run_scripts).unwrap();
            let st = app.world().resource::<ScriptState>();
            assert!(st.pause_message_has_input(), "input stays held through the answer frame (remaining={remaining})");
            let rt = st.rt.as_ref().unwrap();
            assert_eq!(rt.game.boxes.len(), remaining);
            assert_eq!(rt.game.menu, (remaining > 0).then_some(MENU_MESSAGE));
        }

        // Next frame after the last box closed: main-menu/pause input is completely unblocked.
        app.world_mut().run_system_once(run_scripts).unwrap();
        let st = app.world().resource::<ScriptState>();
        assert!(!st.pause_message_has_input(), "input must unblock on the frame after the last box closes");
        assert_eq!(st.rt.as_ref().unwrap().game.menu, None);
    }
}

#[cfg(test)]
mod stewie_profile_tests;

#[cfg(test)]
mod clearance_tests;

#[cfg(test)]
mod window_size_restore_tests;

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Hook { Title, Restore, Restart, LoadEvent, PostLoadEvent, LoadFiles, NewGameFiles, CodeModLoad }

    std::thread_local! {
        static HOOKS: std::cell::RefCell<Option<Vec<Hook>>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn note(hook: Hook) {
        HOOKS.with_borrow_mut(|hooks| {
            if let Some(hooks) = hooks {
                hooks.push(hook);
            }
        });
    }

    #[test]
    fn code_mod_game_loaded_follows_extender_load_hooks() {
        use crate::codemods::{tests::{console, fixture, open_dev}, Session};
        use fnv_game::game::RunCtx;
        use fnv_ui::MemSource;

        let dir = tempfile::tempdir().unwrap();
        let (_, launch) = open_dev(&fnv_install::EngineHome::new(dir.path()), &fixture("", "unreachable", ""));
        let mut rt = ScriptState::over_no_plugins().rt.unwrap();
        let source = MemSource::default().with(
            "menus/startup.xml",
            "<menu name=\"HUDMainMenu\"><_order>0</_order></menu>",
        );
        rt.game.ui_tree.load_menu(&source, "menus/startup.xml").unwrap();
        rt.game.run_query(r#"
Begin Function {}
SetEventHandler "LoadGame" (Begin Function {string_var name}
    SetUIFloat "HUDMainMenu/_order" 1
End)
SetEventHandler "PostLoadGame" (Begin Function {int success}
    SetUIFloat "HUDMainMenu/_order" (GetUIFloat "HUDMainMenu/_order" + 1)
End)
End
"#, RunCtx::default()).unwrap();
        rt.codemods = Session::start(Some(&launch), Default::default(), &mut rt.game);
        assert!(console(&mut rt, "codemods").contains("loaded"));
        assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_order"), Some(0.0));

        HOOKS.with_borrow_mut(|hooks| *hooks = Some(Vec::new()));
        run_restored_hooks_for_test(&mut rt, PathBuf::from("code-mod-order.nvfsave"));
        let seen = HOOKS.with_borrow_mut(|hooks| hooks.take().unwrap());
        assert_eq!(seen, [Hook::LoadEvent, Hook::PostLoadEvent, Hook::CodeModLoad]);
        assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_order"), Some(2.0));
        assert!(console(&mut rt, "codemods").contains("faulted"));
    }

    #[test]
    fn covered_post_load_handler_reads_gameplay_mode() {
        use fnv_game::game::RunCtx;
        use fnv_ui::MemSource;

        let mut rt = ScriptState::over_no_plugins().rt.unwrap();
        let source = MemSource::default().with(
            "menus/startup.xml",
            "<menu name=\"HUDMainMenu\"><_menu>-1</_menu><_moving>-1</_moving></menu>",
        );
        rt.game.ui_tree.load_menu(&source, "menus/startup.xml").unwrap();
        rt.game.run_query(r#"
Begin Function {}
SetEventHandler "PostLoadGame" (Begin Function {int success}
    SetUIFloat "HUDMainMenu/_menu" (MenuMode)
    SetUIFloat "HUDMainMenu/_moving" (IsPlayerMovingIntoNewSpace)
End)
End
"#, RunCtx::default()).unwrap();
        rt.start_frames_before_load = true;
        rt.loaded_pending = Some(PathBuf::from("startup-fixture.fos"));
        rt.game.loading = true;
        rt.game.cfg.frame_seconds = 0.125;

        settle_startup(&mut rt);

        assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_menu"), Some(0.0));
        assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_moving"), Some(0.0));
        assert!(rt.game.loading && rt.game.paused());
        assert_eq!(rt.game.cfg.frame_seconds, 0.125);
    }

    #[test]
    fn covered_start_files_wait_for_the_first_person_tree_without_spending_the_fallback() {
        use fnv_game::nif_blocks::{ModelView, SceneNode};

        let mut state = ScriptState::over_no_plugins();
        let rt = state.rt.as_mut().unwrap();
        rt.came_through = true;
        rt.new_game_files = true;
        rt.load_files = true;
        rt.game.scene.use_separate_player_models();
        rt.game.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, Vec::new());

        for _ in 0..=FILES_WATCHDOG_FRAMES {
            run_start_files(rt, true);
        }
        assert!(rt.new_game_files && rt.load_files);
        assert_eq!(rt.new_game_files_waited, 0);
        assert!(!state.needs_settle_prewarm());

        let rt = state.rt.as_mut().unwrap();
        run_start_files(rt, false);
        assert_eq!(rt.new_game_files_waited, 1);
        rt.game.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, vec![SceneNode {
            name: "Fixture".into(), parent: None, translation: [0.0; 3], rotation: [0.0; 3],
            scale: 1.0, flags: 0, material: None, info: None,
        }]);
        assert!(state.needs_settle_prewarm());
        let rt = state.rt.as_mut().unwrap();
        run_start_files(rt, true);
        assert!(!rt.new_game_files && !rt.load_files);
        assert_eq!(rt.new_game_files_waited, 0);
    }

    #[test]
    fn run_scripts_starts_fresh_and_restored_games_once_in_hook_order() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::loading::Loading;

        for restore in [false, true] {
            let mut app = App::new();
            let mut script = ScriptState::over_no_plugins();
            let runtime = script.rt.take().unwrap();
            let data = runtime.game.data;
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Ok((data, 0.0))).unwrap();
            script.loader = Some(Mutex::new(rx));
            if restore {
                script.pending_game = Some(PendingGame(Box::new(runtime.game.snapshot()), PathBuf::from("startup-fixture.fos"), Default::default()));
            } else {
                script.new_game = true;
            }

            let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).unwrap()));
            let schema = Box::leak(Box::<fnv_esm::Schema>::default());
            let index = Box::leak(Box::<fnv_world::WorldIndex>::default());
            let sim = SimState::new_with_mod_roots(lo, schema, index, &[]);
            app.insert_resource(PlayWorld(crate::PlayData {
                    lo, schema, index, world: 0xDA726, interior: None, eye: [0.0; 3],
                    heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0,
                    start_at_cell_spot: false, packages: false,
                }))
                .insert_resource(sim)
                .insert_resource(script)
                .insert_resource(Loading::starting_for_test(false))
                .insert_resource(Location { world: 0xDA726, interior: None })
                .init_resource::<Time>()
                .init_resource::<PhysState>()
                .init_resource::<crate::pause::PlayClock>()
                .init_resource::<crate::pause::Paused>()
                .init_resource::<crate::pause::Page>()
                .init_resource::<crate::tiles::mods::ModsPage>()
                .init_resource::<ScriptHud>()
                .init_resource::<crate::corner_messages::CornerMessages>()
                .init_resource::<crate::quest_messages::QuestMessages>()
                .add_message::<RefChanged>()
                .add_message::<TravelRequest>()
                .add_message::<crate::fade::RefFade>()
                .add_message::<crate::RefRepose>()
                .add_message::<OpenContainer>()
                .add_message::<ItemUsed>()
                .add_message::<crate::furniture::UseFurniture>()
                .add_message::<crate::terminal::OpenTerminal>()
                .add_message::<crate::lockpick::OpenLockpick>()
                .add_message::<crate::save::LoadRefused>();

            {
                let mut phys = app.world_mut().resource_mut::<PhysState>();
                phys.player = Some(phys.world.add_character(0, fnv_phys::CharacterParams::default(), [0.0; 3]));
            }
            HOOKS.with_borrow_mut(|hooks| *hooks = Some(Vec::new()));
            app.world_mut().run_system_once(run_scripts).unwrap();

            // The fixture supplies the settle state produced when physics and render gates open.
            app.insert_resource(Loading::starting_for_test(true));

            let time = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.time;
            app.world_mut().run_system_once(run_scripts).unwrap();
            app.world_mut().run_system_once(run_scripts).unwrap();
            let state = app.world().resource::<ScriptState>();
            assert!(!state.needs_settle_prewarm());
            let game = &state.rt.as_ref().unwrap().game;
            assert_eq!(game.time, time);
            assert!(game.loading);
            let hooks = HOOKS.with_borrow_mut(|hooks| hooks.take().unwrap());
            if restore {
                assert_eq!(hooks, [Hook::Title, Hook::Restore, Hook::Restart, Hook::LoadEvent, Hook::PostLoadEvent, Hook::LoadFiles]);
            } else {
                assert_eq!(hooks, [Hook::Restart, Hook::Title, Hook::NewGameFiles]);
            }
        }
    }
}

#[cfg(test)]
mod start_menu_frames_tests {
    use super::slowest_line;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn the_slowest_scripts_read_in_order_with_their_time() {
        assert_eq!(slowest_line(&[]), "none ran");
        let a: Arc<str> = Arc::from("McmQuest (01000ADA) in Mod.esp");
        let b: Arc<str> = Arc::from("Other (02000800) in Other.esp");
        let line = slowest_line(&[(fnv_sim::FormId(0x0100_0ADA), a, Duration::from_micros(12_500)), (fnv_sim::FormId(0x0200_0800), b, Duration::from_micros(300))]);
        assert_eq!(line, "McmQuest (01000ADA) in Mod.esp 12.5 ms, Other (02000800) in Other.esp 0.3 ms");
    }
}


#[cfg(test)]
mod player_angle_tests {
    use super::*;

    #[test]
    fn script_player_heading_syncs_and_leaves_pitch_untouched() {
        use bevy::ecs::system::RunSystemOnce;

        let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).unwrap()));
        let schema = Box::leak(Box::<fnv_esm::Schema>::default());
        let index = Box::leak(Box::<fnv_world::WorldIndex>::default());
        let mut sim = SimState::new_with_mod_roots(lo, schema, index, &[]);
        sim.world.get(FormId::PLAYER_REF).unwrap().rot = [0.0, 0.0, 90.0f32.to_radians()];

        let mut app = App::new();
        app.insert_resource(sim)
            .insert_resource(ScriptState::over_no_plugins())
            .insert_resource(crate::player::Player {
                heading: 90.0f32.to_radians(),
                pitch: 12.0f32.to_radians(),
                eye_height: crate::player::EYE_HEIGHT,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            })
            .insert_resource(crate::player::ViewDriven(false));

        // Vanilla / no-write path: apply_script_player_heading is a no-op.
        app.world_mut().run_system_once(apply_script_player_heading).unwrap();
        let p = *app.world().resource::<crate::player::Player>();
        assert!((p.pitch.to_degrees() - 12.0).abs() < 1e-4);
        assert!((p.heading.to_degrees() - 90.0).abs() < 1e-4);

        // Same-frame heading change in PlaySet::Activation mirrors to SimState before scripts;
        // script SetAngle Z applies back to Player::heading while X pitch stays untouched.
        app.world_mut().resource_mut::<crate::player::Player>().heading += 5.0f32.to_radians();
        app.world_mut().run_system_once(sync_player_heading_to_sim).unwrap();
        {
            let rot = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).unwrap().rot;
            assert!((rot[2].to_degrees() - 95.0).abs() < 1e-4, "sync_player_heading_to_sim exposes heading: {}", rot[2].to_degrees());
            // Script writes both SetAngle X 80 and SetAngle Z 120: only Z syncs to view.
            let target_z = 120.0f32.to_radians();
            app.world_mut().resource_mut::<SimState>().world.get(FormId::PLAYER_REF).unwrap().rot[0] = 80.0f32.to_radians();
            app.world_mut().resource_mut::<SimState>().world.get(FormId::PLAYER_REF).unwrap().rot[2] = target_z;
            app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.player_heading = Some(target_z);
        }
        app.world_mut().run_system_once(apply_script_player_heading).unwrap();
        let p = *app.world().resource::<crate::player::Player>();
        assert!((p.heading.to_degrees() - 120.0).abs() < 1e-4, "script Z heading applied: {}", p.heading.to_degrees());
        assert!((p.pitch.to_degrees() - 12.0).abs() < 1e-4, "X pitch must not be overwritten: {}", p.pitch.to_degrees());

        // Negative Z normalizes to [0, 360) and mirrors back to SimState; sync_player_heading_to_sim
        // preserves pending script writes before apply_script_player_heading consumes them.
        {
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            st.rt.as_mut().unwrap().game.player_heading = Some((-10.0f32).to_radians());
        }
        app.world_mut().run_system_once(sync_player_heading_to_sim).unwrap();
        app.world_mut().run_system_once(apply_script_player_heading).unwrap();
        let p = *app.world().resource::<crate::player::Player>();
        assert!((p.heading.to_degrees() - 350.0).abs() < 1e-4, "heading normalized: {}", p.heading.to_degrees());
        assert!((p.pitch.to_degrees() - 12.0).abs() < 1e-4, "X pitch still untouched: {}", p.pitch.to_degrees());
        let rot = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).unwrap().rot;
        assert!((rot[2].to_degrees() - 350.0).abs() < 1e-4);

        // ViewDriven(true) suppresses script heading writeback while still draining pending writes.
        app.world_mut().resource_mut::<crate::player::ViewDriven>().0 = true;
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.player_heading = Some(0.0);
        app.world_mut().run_system_once(apply_script_player_heading).unwrap();
        let p = *app.world().resource::<crate::player::Player>();
        assert!((p.heading.to_degrees() - 350.0).abs() < 1e-4, "ViewDriven ignores script heading write");
        assert_eq!(app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.take_player_heading(), None);
    }
}

#[cfg(test)]
pub(crate) mod world_reach_tests;

/// #7900: the start menu's frames and the Script Runner files' wait end on the game's
/// state, not on the clock or a count of frames.
#[cfg(test)]
mod timing_tests {
    use super::*;
    use fnv_game::nif_blocks::ModelState;

    /// The frame the files run in and how, with the model's state frame by frame.
    fn files_run(state: impl Fn(u32) -> ModelState) -> (u32, FilesWait) {
        let mut waited = 0;
        loop {
            let w = files_wait(true, state(waited), waited);
            if w != FilesWait::Wait {
                return (waited, w);
            }
            waited += 1;
        }
    }

    #[test]
    fn script_runner_files_run_with_the_model_however_slow_its_load() {
        let fast = files_run(|f| if f >= 2 { ModelState::Told } else { ModelState::Loading });
        // Slower than the 300 frames the files used to wait at most.
        let slow = files_run(|f| if f >= 900 { ModelState::Told } else { ModelState::Loading });
        assert_eq!((fast.1, slow.1), (FilesWait::Run, FilesWait::Run), "both run with the model in place");
        assert_eq!((fast.0, slow.0), (2, 900));
    }

    #[test]
    fn script_runner_files_stop_waiting_for_a_model_that_will_not_come() {
        let (at, w) = files_run(|f| if f >= 40 { ModelState::Missing } else { ModelState::Loading });
        assert_eq!(at, 40, "on the load state, not on a frame count");
        assert!(matches!(w, FilesWait::RunWithout(_)));
        // Without separate player models nothing is waited for.
        assert_eq!(files_wait(false, ModelState::Loading, 0), FilesWait::Run);
        // The watchdog, for a body never built at all.
        let (at, w) = files_run(|_| ModelState::Loading);
        assert_eq!(at, FILES_WATCHDOG_FRAMES);
        assert!(matches!(w, FilesWait::RunWithout(why) if why.contains("watchdog")));
    }

    #[test]
    fn the_start_menus_watchdog_warns_and_names_late_scripts() {
        let mut report = fnv_game::start_frames::StartFramesReport { ran: 60, asked: 60, ..Default::default() };
        assert!(start_menu_lines(&report).is_empty(), "a run within the time and complete says nothing");
        report.over_limit = true;
        let lines = start_menu_lines(&report);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("every frame still ran") && lines[0].contains("watchdog"), "{lines:?}");
        report.unfinished = vec!["quest LateMcmQuest (12 of 60 frames)".into()];
        let lines = start_menu_lines(&report);
        assert!(lines[1].contains("LateMcmQuest"), "{lines:?}");
    }
}
