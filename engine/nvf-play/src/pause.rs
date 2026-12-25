//! The pause menu: Esc in the world opens it instead of quitting (the original opens its
//! pause menu there [observed by the coordinator playing the original, 2026-10-09]). It is
//! a `PlayState::Menu` like the container and inventory menus, so the world, the game
//! clock and mouse look stop and the cursor is released (`crate::menu`).
//!
//! **The look is the original's** (`crate::start_menu`, the main menu shares it) [owner,
//! todo 5 item 8; observed: the owner's screenshots of the original's pause menu, its
//! settings pages and its quit question, C:\fnv-private\Pause Menu; start_menu.xml]: the
//! pause screen over the held world, the column of entries at the right (Continue, Save,
//! Load, Settings, Quit; the original's Help is left out), the highlight box round the
//! chosen one. A page opened from the column dims the column but for its own entry; a
//! click on that entry again closes the page (back to the column), and a click on Quit
//! while its question is up cancels it [owner 2026-10-16: the entries toggle their page].
//! Up/Down choose, Enter or Space take, a click takes, the pointer chooses the entry it
//! moves onto; Esc resumes; N saves, L opens the load page, S the settings, Q the quit
//! question.
//!
//! **Save** (N) opens the save page (`Page::Save`), listing "New Save" first (which
//! saves to a new slot named `Save <n>`, one more than the highest such name in the saves
//! folder) followed by existing manual saves newest first (`fnv_save::list`, excluding
//! quick, auto and system slots) [design: #3758]. Picking "New Save" queues a manual
//! `crate::save::SaveRequest` and returns to the column, where the status line says when
//! it is written. Picking an existing manual slot shows its thumbnail and details and asks
//! "Overwrite save?" right of the thumbnail with "Yes" and "No" (defaulting to No); Y,
//! Enter on Yes, or a click on Yes overwrites that slot through `crate::save::SaveRequest`
//! and returns to the column; N, Esc, Backspace, Enter on No, or a click on No cancel and
//! leave the existing file untouched. Log `pause menu: save page: <n> manual save(s), ...`,
//! `pause menu: overwrite <name>?`, `pause menu: overwriting save "<name>"`,
//! `pause menu: overwrite cancelled`. **The load page** (L) shows the chosen save's
//! thumbnail and details (player and level, place and game date, play time, when it was
//! saved) over the saves' rows, newest first (`fnv_save::list`), left of the column. Up/Down (W/S) or the
//! mouse wheel choose, the pointer chooses the row it moves onto, Enter, Space or a click
//! load it through `crate::save::LoadRequest` (nvforever starts again with `--load`); Esc,
//! Backspace or Back go back. Only the chosen save's thumbnail is read and decoded.
//! **Deleting a save** (2026-10-19; docs/design/save-load.md §6.1): Delete (or a click
//! on "Delete  Del)" right of the thumbnail) asks "Delete this save?" there, with "Yes
//! Y)" and "No  N)"; Y, Enter or a click on Yes deletes the chosen save's file from the
//! saves folder and lists the saves again; N, Esc, Backspace or a click on No keep it
//! [documented: the original's load and save menus have a Delete hint,
//! `load_and_save_menus.xml` `save_delete_text`, shown with a controller; design: the key,
//! the question and its place]. Log `pause menu: delete <name>?`, `pause menu: deleted
//! <path>`, `pause menu: delete cancelled`.
//! **Renaming a save** (#9049; docs/design/save-load.md §6.1.2): R (Y on a controller, or a
//! click on "Rename  R)" under Delete) puts the chosen save's name in a box on its row,
//! with "Rename  Enter)" and "Cancel  Esc)" right of the thumbnail. Typing edits it
//! (letters, digits, spaces, '-' and '_'; Backspace the last, Delete all of it); with a
//! controller the D-pad's Up and Down step the last character through those, Right adds
//! one, Left removes one, X clears. Enter (A) or a click renames it through
//! `fnv_save::rename` and lists the saves again on it; a name refused (another save's, a
//! rolling slot's, none) says why there and keeps the box; Esc (B) or a click on Cancel
//! keeps the old name [design: the original has no rename; the keys, the words and the
//! place are NVForever's]. Log `pause menu: rename <name>?`, `pause menu: renamed <old>
//! to <new>`, `pause menu: rename refused: <why>`, `pause menu: rename cancelled`.
//!
//! **The settings page** (#1953; docs/design/settings-page.md) lists the rows of
//! [`crate::settings`] and the controls of `crate::bindings` in nine standard tabs, the original's
//! four categories first: Gameplay, Display, Audio, Controls, then Graphics, NVF Features,
//! Tweaks and Debug. Code Mods follows Debug when packages are discovered
//! (`crate::settings_layout` says each row's tab and category; a row it does
//! not name stays under the group it registered with) [design: #1953, the menu overhaul].
//! Left of the column, from the rows' top, the rail lists Changed and the tabs; the search's
//! box is over the rows on every tab ([design: #6625]); the
//! chosen tab's rows are in the middle over the darkened band (from near the view's top, as
//! wide as the room left of the rail allows up to 1300 units and centred in it, the band
//! clear of the rail: [`ListBox::of`], #1210, #2377), under bright category headings in the
//! titles' face that the keys and the pointer choose and that open and close
//! (`crate::settings_view::Folding`; the Tweaks tab shows one group at a time, picked by
//! its Category row's list); each row with its value as the game is using it now, the
//! chosen line's note under them (three lines at most), Previous and Next Category under
//! the note, Defaults and Back at the bottom right, "Report a Bug" and the version under
//! the column [design: the menu overhaul, owner 2026-11-15]. The view model is
//! `crate::settings_view`.
//!
//! **Where it opens** [design: #1953, the fork owner's request 2026-11-09]: Settings opens
//! the page where it was left this run, its tab (or the Changed list), chosen row and first
//! line ([`open_settings`]; left from the search, on what the search came from). The tab is
//! kept across runs too, as `[UI] SettingsTab=<tab>` of `NVForever.ini`, written when it
//! changes and read at start ([`SettingsTabStore`]; an unknown name opens the first tab;
//! an unattended run in the player's home neither reads nor writes it). Log `pause menu:
//! settings open on <tab>; selected <row>`, `settings page: [UI] SettingsTab=<tab> kept in
//! <ini>` / `read from <ini>`. A rail line under the pointer is drawn bright with the
//! highlight box's line round it, unfilled, and the focus sound plays once as the pointer
//! comes onto it (`pause menu: hover <line>`); the keys' line keeps its filled box.
//!
//! The keys [design: #1953, the menu overhaul]: Up/Down (or W/S) choose a row or heading of
//! the tab, round its ends, passing the empty lines (Enter or a click on a heading opens or
//! closes it, Left closes, Right opens); Page Up/Page Down the category before or after, its
//! first row while open, else its heading (a controller's LB/RB; "Previous Category" and
//! "Next Category" under the note take a click too); Tab the next tab, Shift+Tab or F1 the one before (a controller's RT and LT); F6
//! (Y) puts the keys on the rail, where Up/Down choose among Changed, the tabs, Defaults
//! and Back (Up from its first line puts them in the search's box), Enter (A) takes one
//! and F6 gives the keys back to the rows; a click
//! on a tab shows it. Enter, Space, Left or Right flip a switch, as does a click on it; a
//! flip acts at once and is kept in `NVForever.ini` (`crate::settings`). A colour's red,
//! green and blue rows show only while the colour's list has Custom (`crate::ui_colour`);
//! a row chosen while hidden (a test aid's) gives the choice to its colour's row. A slider's row
//! shows a meter as the "How many?" prompt's (`crate::menu::look`: a ground at a quarter
//! of the colour, tick marks 8 apart as far as the value, an arrow at each end) and the
//! value as a percentage; Left/Right or the arrows move it a step, a press or drag on the
//! meter sets the value under the pointer, and it is kept in the INI too. **A value can be
//! typed** (issue #6632) [design]: with the keyboard, Enter (or Space) on a slider's row, or
//! a click on its number, puts the keys in the number ([`TypedValue`]; the Controls tab's
//! sensitivities too); what is typed shows there with the mark after it, Backspace takes
//! a character off, Enter or a click takes it and Esc leaves the row as it was. The value is
//! what the row shows (a percentage, "75" or "75%"; a row's own numbers, degrees or "Off" by
//! name), held to the slider's range and steps (`crate::settings::typed_slider`); a text it
//! cannot read changes nothing. While it is open the keys are its own, as the search's.
//! A controller types nothing: A on a slider only chooses it, as before. Log `pause menu:
//! typing a value for <key>`, `pause menu: typed value "<text>" for <key>: <value>`. Defaults puts
//! back every row as the command line left it before the INI was read
//! (`crate::settings::StartStates`; without it, as the page was first shown in this run);
//! on the Controls tab, the controls' keys (or buttons) and the tab's controller rows; on
//! the Changed list, the rows it lists. On the search it is the global Defaults.
//! Esc or Backspace go back. With a controller B goes back a step at a time: from the rows
//! to the rail (on the tab's line), and from the rail to the column (`pause menu: back to
//! the rail (<line>)`) [design].
//!
//! **The search** [design: #1953 point 5; #6625]: its box is over the rows on every tab,
//! the Changed list and the results alike, "Search:" and the text typed. Ctrl+F anywhere on
//! the page (not while a key is awaited, a dropdown is open or the keep question is up:
//! those have the keys), a click on the box, or Up from the rail's first line (a
//! controller's Y, then D-pad Up) put the keys in it; what is listed stays until a letter
//! is typed. What is typed (the window's text, `KeyboardInput`, read every frame in
//! `PreUpdate` so nothing typed before comes in late) goes into it and lists the results
//! at once, Backspace takes the last letter off, and taking the last one off shows again
//! what was listed before (the tab, its row and first line), the keys still in the box.
//! While the keys are in the box, or the results are listed, the letters are its own: N, L,
//! S, Q, W/S, A/D and Space do nothing else, and the game's controls read no key
//! (`crate::bindings::KeyboardCapture`; nvforever's hand-report form holds the keys the
//! same way while it is over the menu, [`FormOver`]). It finds every row of every
//! tab whose label or note (in the language shown or in English) or INI key holds each
//! word typed, any case (`crate::settings_view::search`), the Controls tab's own rows too
//! by their label, note and INI name. The results are in
//! the page's order, under crumbs saying where each lives ("Gameplay > Dialogue"), which
//! open and close as headings do, for the run only;
//! a hidden row is listed as the row that stands for it (a colour's channel as its colour;
//! a controller's row, a binding or sensitivity of the device not in use, as Input Device,
//! so it is never edited through the device in use), its note naming what it stands for.
//! Down or Enter (D-pad Down, A) put the keys on the results (or on an empty box, on the
//! tab's rows), where they act as on the row's own tab
//! (Enter, Left/Right, a click; Page Up/Down from place to place) and the search stays
//! open; typing again goes back to the text; F6 (Y) puts the keys on the rail. A frame's
//! keys go in the order typed. Esc (B), Back or the rail's Back clears the text and shows
//! what was listed before, the same row chosen, the keys on its rows, and goes no further;
//! from an empty box Esc (B) only gives the keys back to the rows.
//! A controller reaches and leaves the box but types nothing of its own (a keyboard, the
//! phone's soft keyboard or the system's on-screen one types), and works the results.
//!
//! **The Changed list** [design: #1953 point 6]: every row of every tab set away from
//! what Defaults puts back (`crate::settings::changed_rows`: a switch by its state, a
//! slider as it keeps its value, a list by its text as the INI keeps it; hidden and
//! disabled rows too), and the Controls rows away from the game's (each control's key and
//! its controller button, the sensitivities, Invert Y, Rumble, the input device:
//! `crate::bindings::changed_controls`), under headings saying where each lives; "No changed
//! settings." when there is none. Defaults there puts back exactly the rows it lists, the
//! controls' each by itself with no swap (`crate::bindings::restore_rows`); a row that goes
//! back leaves the list and the choice moves to the row after it. Log `pause menu: changed
//! <n> row(s); keys <key>,…` as the list changes, `pause menu: changed defaults; keys …`.
//!
//! A list's row (the resolution, `crate::settings::ChoiceList`) shows its choice in a box
//! with a down arrow, as a dropdown [design; owner 2026-10-18]: Enter, Space or a click
//! open the list under it (over it near the bottom), the chosen one boxed; Up/Down (W/S),
//! the wheel and the pointer choose, Enter, Space or a click take, Esc, Backspace or a
//! click outside close it. Left/Right on the row take the choice before or after without
//! opening it. A choice that asks to be kept puts a question over the page: "Keep this
//! resolution?" with the seconds left and Keep / Revert (Left/Right/Up/Down choose, Enter
//! or Space take, Esc reverts, a click takes); unanswered it goes back by itself
//! (`crate::settings::KEEP_SECS`).
//! A list may show its choices by other words than their names and hold some out of reach
//! (`crate::settings::set_choice_labels`, `set_choice_unavailable`) [design:
//! docs/design/dlss-upscaling.md]: the box and the open list show the words; a choice out
//! of reach is drawn dim, the keys and the pointer still come onto it and the note under
//! the rows then gives its reason, but Enter, Space, A or a click leave the list open and
//! take nothing (`settings: <key> <name> not taken: <reason>`), and Left/Right on the row
//! pass over it. The test aids still name a choice by its name; one out of reach is
//! refused the same way.
//!
//! **The Controls tab** [design; owner 2026-10-16: keys can be mapped from the settings]
//! lists every control of `crate::bindings` with its key and mouse button. Up/Down (W/S)
//! choose; Enter, Space or a click on a row make it wait for its new key ("Press a
//! key..."; [`Listening`]): the next key or mouse button pressed is bound
//! (`crate::bindings::rebind`: a control that had it gets the old one), Esc cancels.
//! Delete clears the row's key and mouse button; Defaults puts back the game's keys. Each change acts at
//! once and is kept in `[Controls]` of `NVForever.ini`. Its first row, Input
//! Device, switches between the keyboard and mouse and a controller (`crate::pad`);
//! with Controller chosen the list shows and rebinds each control's controller button
//! (kept in `[Controller]`), a row waiting for the next button pressed ("Press a
//! button..."), Start cancelling. After the controls, Invert Y turns the vertical look
//! upside down, and a slider as the settings page's sets how fast the view turns as a
//! percentage of the game's: Mouse Sensitivity with keyboard and mouse
//! (`fMouseSensitivity`), Stick Sensitivity with a controller (the right stick's look
//! speeds), each kept apart (Left/Right or the arrows a step of `crate::bindings::SENSITIVITY_STEPS`,
//! about a tenth apart, a press or drag on the logarithmic meter the value under the
//! pointer; `crate::bindings::SENSITIVITY_LEAST`..`SENSITIVITY_MOST`, 5%-300%), and under
//! it Vertical Sensitivity, each device's own, sets the vertical look's speed as a
//! percentage of the horizontal's on the same steps (100% as the game has it, #2201), and
//! under that Aim Sensitivity, each device's own too, sets the look's speed while aiming
//! down the sights or through a scope as a percentage of the unzoomed look's on the same
//! steps (100% leaves it as unzoomed; owner 2026-11-15, `crate::player::aim_scale`)
//! [design: owner 2026-11-03, #1451; #1632]; with a controller Rumble comes after, then
//! the registered controller rows, Button style and the aim assist's (`crate::pad`,
//! `crate::aim_assist`; shown with the controller only) [design: #1953].
//!
//! **Quit** asks first [observed: the original's question and its choices]: Main Menu
//! (nvforever starts again with `--menu`, [`MainMenuRequest`]), Exit Game, Cancel.
//!
//! **Mods** (issue #976, T11; `crate::tiles::mods`): with a mod's tiles in the start menu
//! (MCM's include), a Mods entry stands before Quit ([`ModsEntry`]). Its page draws the
//! mod's tiles from the tree over this menu, gives them the pointer and keys, and runs the
//! start menu's MenuMode scripts each frame; MCM's window opens with it. Esc, Backspace,
//! Back or MCM's own Back go back to the column [design: owner-review.md #34]. On by
//! default; `[UI] TileMenus=-StartMenu` turns it off.
//!
//! **What a menu holds** (docs/design/dialogue.md §8, Pausing). Every menu holds game
//! logic by its own means (`PlayState`, the runtime's menu mode). Whether the picture
//! stands still too is one switch for all of them, [`MenuPause`] (`nvforever
//! --menu-pause living|original`, default `living`): the dialogue screen, the inventory
//! and container menus, a script's message boxes and the menus scripts open [owner
//! decision 2026-10-10]. `original` pauses Bevy's virtual clock while such a menu is
//! open ([`freeze_picture`]), so animations, wind, water and clouds stand still.
//! **The pause menu is the exception: it always holds everything**, in both modes: the
//! picture (the virtual clock), scripts (`script.rs` does not tick under it) and sound
//! (`voice.rs` pauses the lines being said and resumes them).
//!
//! While the virtual clock stands still, what must go on reads [`AidTime`]: the timed
//! test aids, the menus' own timers and the scripts' frame time (MenuMode blocks and a
//! conversation's lines run in real time under an `original` menu). `nvforever
//! --run-seconds` counts real time then as well, so an unattended run always ends. The
//! test aids that act on the world can count from the scripts' first frame instead
//! ([`WorldAidClock`], `NVF_PLAY_AIDS_FROM_SCRIPTS=1`; which aids: `crate::test_aid`), or,
//! with `NVF_PLAY_TEST_WAIT_READY=1`, from when the game is fully loaded, and then the aids
//! that set the stage count so too ([`AidTime::stage_secs`]).
//!
//! Test aid `NVF_PLAY_TEST_PAUSE=<seconds>:<seconds>[,…]`: opens the pause menu at the
//! first time (as Esc) and resumes at the second (as Esc again, from either page), on
//! the aids' clock ([`AidTime::stage_secs`]). `NVF_PLAY_TEST_SETTINGS=<seconds>:<key>[,…]`: at each time, with the
//! pause menu open, shows the settings page and flips the switch of that key (as a
//! click on its row); `<key>=<value>` sets a slider (e.g. `actor-distance=0.5`) or takes a
//! list's choice (`resolution=1024x768`, as a click on it in the open list); the key
//! `page` only shows the page, `controls` the Controls tab, and `bind:<control>=<input>`
//! (INI names, e.g. `bind:Jump=J`) binds a control there as Enter on its row and that key
//! would, `padbind:<control>=<button>` (`padbind:Jump=RB`) a controller button,
//! `device:<name>` (`device:Controller`) picks the input device, `rumble:1` or `rumble:0`
//! sets the controller's Rumble row, `invert:1` or `invert:0` the Invert Y row and
//! `automatic-input:0|1` toggles automatic device selection [design, #2200];
//! `sensitivity:<percent>` (`sensitivity:150`) the sensitivity slider of the device in use,
//! `vertical:<percent>` (`vertical:80`) its Vertical Sensitivity,
//! `aim-pixel-velocity:0|1` its Pixel Velocity Match toggle,
//! `aim-sensitivity:<percent>` (`aim-sensitivity:50`) its Aim Sensitivity;
//! `tab:<name>` (`tab:Tweaks`, an empty tab too) shows a tab on its first row,
//! `select:<key>` chooses a row without changing it (a hidden one: the row that stands for
//! it), `layout` logs the tabs and each row's place (`settings layout: menu-pause ->
//! Gameplay > Dialogue`), `search:<text>` opens the search on that text with the keys on
//! its results (`pause menu: search "<text>": <n> result(s); keys …`) and `changed` the
//! Changed list [design: #1953]. An older list's key (`crate::settings::set_list_alias`:
//! nvforever's `fsr-upscaling=<choice>`) shows the row that took over and takes the older
//! row's choice there.
//! `NVF_PLAY_TEST_PAUSE_MENU=<seconds>:<action>[,…]`: with the pause menu open, `save` (the
//! Save button), `load` (the load page), `down`, `up`, `pick` (Enter on the load page, the
//! quit question, a settings row or its open dropdown, where `down` and `up` move too),
//! `back` (from the load or the settings page, the question or an open dropdown),
//! `defaults` (the settings page's Defaults), `wheel-down`, `wheel-up` (a notch of the
//! mouse wheel on the settings page or the Controls tab),
//! `keep` and `revert` (the keep question's answers),
//! `quit` (the question), `delete`, `yes` and `no` (the load page's delete question;
//! `rename` opens its rename prompt, where `yes` and `no` answer and `type:` types),
//! `mods` (the Mods page, when the column has its entry: [`ModsEntry`]),
//! `shot` (a screenshot `pause_<page>.png` in the working folder); on the settings page
//! `heading-down`, `heading-up` (Page Down, Page Up), `tab-down`, `tab-up` (Tab, F1),
//! `rail` (F6), `left`, `right` (the arrow keys), `pad:<button>` (`pad:RB`, `pad:D-Pad
//! Down`: the key the controller's button presses on this menu, `crate::pad::menu_key_at`)
//! and `inspect` (logs the tab, the chosen row, the lines shown, every shown row's key and
//! the words drawn) [design: #1953]. These press the keys they stand for, so they go the
//! keys' way. `search` (the keys in the search's box, as Ctrl+F), `settings` (the column's Settings, as S: the
//! page where it was left), and as real input the next frame, through the
//! window's messages: `type:<text>` (each character's key pressed with its text, so the
//! keys' state has them too), `backspace`, `ctrl-f`; `point:<target>` (the pointer onto the
//! middle of what is drawn: `search` or `search-field` (the search's box), `changed`, `defaults`, `back`,
//! `heading-up`, `heading-down`, `tab:<name>`, `row:<key>`, `value:<key>` (a slider's
//! number), `choice:<n>`), `press` and
//! `release` (the left mouse button) [design: #1953].

mod codemod_settings;
pub mod mods_native;
mod save_rename;
mod touch;
pub use touch::SettingsTouch;

use crate::interface::{bc_supported, u, Face};
use crate::menu_shapes::{Dir, Kind};
use crate::settings::{add_choice_list, add_setting, Setting, Settings};
use crate::settings_layout::{ResolvedLayout, CONTROLS_TAB};
use crate::settings_view::{ControlRow, Folding, Found, RailItem, RowId, SettingsFocus, SettingsLayout, SettingsScope, ViewEntry, Visibility, NO_ROW_SOUND, SEARCH};
use fnv_util::words::{tr, tr_str, trf};

mod fos_import;
pub mod left_out_notice;
pub mod restart_prompt;
use crate::start_menu::{color, highlight_colors, text as sm_text, Faces, Shade, BASE, COLUMN, ITEM, LINE, RIGHT, SUB_RIGHT, SUB_WIDTH};
use crate::{PlaySet, PlayState};
use bevy::ecs::system::SystemParam;
use bevy::image::CompressedImageFormatSupport;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::input::ButtonState;
use bevy::prelude::*;
use crate::ui_pointer::{Button, PointerState};
use bevy::ui::{ComputedNode, RelativeCursorPosition, UiGlobalTransform};
use fnv_save::{SaveHeader, SaveKind};
use nvf_assets::GameData;
use std::path::{Path, PathBuf};

/// What an open menu holds besides game logic (`nvforever --menu-pause`; the old name
/// `--dialogue-pause` still works). Not the pause menu's business: that one always holds
/// everything.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuPause {
    /// Only game logic stands still; the picture lives on.
    #[default]
    Living,
    /// The virtual clock stops: animations, wind, water and sky stand still too.
    Original,
}

/// Whether the picture stands still: always under the pause menu and under a loading
/// screen (`crate::loading`: nothing happens in the world behind it); under any other
/// menu (every state but `Playing`) with [`MenuPause::Original`].
///
/// The loading screen's own pause of the clock once lasted a frame in `living`: the pause
/// menu or the main menu closing under it (a load from them) cleared [`Paused`], so this
/// let the clock run again, and the world behind the screen went on while the next run
/// loaded the save — from the main menu, the new game's opening in Doc Mitchell's house,
/// heard as his footsteps and his sitting down [owner 2026-10-23].
pub fn picture_held(mode: MenuPause, paused: bool, state: PlayState) -> bool {
    paused || state == PlayState::Loading || (mode == MenuPause::Original && state != PlayState::Playing)
}

/// Whether game logic stands still for the player's own per-second clocks that the engine
/// runs on `Time<Virtual>` outside [`fnv_game::game::Game::tick`] (the AP's regeneration,
/// `crate::vats_mode`; the scope's held breath, `crate::tweaks`): the rule the runtime
/// already keeps for active effects, radiation, needs and the NPCs' fights
/// (`Game::time_held` or `Game::loading`), and, for the frame between a menu's state and
/// its code reaching the runtime, any state but `Playing` unless another co-op player keeps
/// the world going (`world_runs_in_menu`). Under [`MenuPause::Living`] the virtual clock
/// runs in every menu but the pause menu, so a system reading `Time` alone would tick
/// through the Pip-Boy (issue #7009).
pub fn game_logic_held(state: PlayState, time_held: bool, loading: bool, world_runs_in_menu: bool) -> bool {
    state == PlayState::Loading || time_held || loading || (state != PlayState::Playing && !world_runs_in_menu)
}

/// [`game_logic_held`] read from the script runtime (held whenever the state is not
/// `Playing` without one).
pub fn game_logic_held_in(state: PlayState, script: Option<&crate::script::ScriptState>) -> bool {
    match script.and_then(|s| s.rt.as_ref()) {
        Some(rt) => game_logic_held(state, rt.game.time_held(), rt.game.loading, rt.game.world_runs_in_menu),
        None => state != PlayState::Playing,
    }
}

/// [`picture_held`] in co-op: while another player is in play (`runs`, [`crate::coop_hold`]) a
/// menu of this player holds nothing; only a loading screen still does.
pub fn picture_held_in_coop(mode: MenuPause, paused: bool, state: PlayState, runs: bool) -> bool {
    if runs {
        state == PlayState::Loading
    } else {
        picture_held(mode, paused, state)
    }
}

/// Real time spent while the virtual clock stood still, and this frame's share of it.
#[derive(Resource, Default, Debug)]
pub struct PlayClock {
    stopped: f32,
    frame: Option<f32>,
}

impl PlayClock {
    /// Real seconds spent so far while the virtual clock stood still.
    pub fn stopped_secs(&self) -> f32 {
        self.stopped
    }

    /// This frame's real time while the virtual clock stands still (capped at 0.25 s).
    pub fn frame_secs(&self) -> Option<f32> {
        self.frame
    }

    /// A clock whose frame stood still for `secs` of real time (tests).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn frozen_frame(secs: f32) -> PlayClock {
        PlayClock { stopped: 0.0, frame: Some(secs) }
    }
}

/// The clock of what goes on while a menu holds the picture: timed test aids, menu
/// timers, the scripts' frame time.
#[derive(SystemParam)]
pub struct AidTime<'w> {
    time: Res<'w, Time>,
    clock: Res<'w, PlayClock>,
    world: Option<Res<'w, WorldAidClock>>,
}

impl AidTime<'_> {
    /// Seconds since the start: the virtual clock's, plus the real time it stood still.
    pub fn elapsed_secs(&self) -> f32 {
        self.time.elapsed_secs() + self.clock.stopped
    }

    /// The clock of the test aids that act on the world ([`WorldAidClock`]): the aids'
    /// clock, or, with `NVF_PLAY_AIDS_FROM_SCRIPTS=1`, `None` until the scripts first run
    /// and then the aids' clock less what the scripts' late start held it back (with
    /// `NVF_PLAY_TEST_WAIT_READY=1`, `None` until the game is ready, then from 0 there).
    pub fn world_secs(&self) -> Option<f32> {
        let now = self.elapsed_secs();
        self.world.as_deref().map_or(Some(now), |w| w.at(now))
    }

    /// The clock of the test aids that set the stage (the face and go-to aids, the pause
    /// menu's): the aids' clock, as they also work before the world, or with
    /// `NVF_PLAY_TEST_WAIT_READY=1` the world aids' clock, held until the game is ready
    /// ([`WorldAidClock::waits_ready`]).
    pub fn stage_secs(&self) -> Option<f32> {
        match self.world.as_deref() {
            Some(w) if w.waits_ready() => self.world_secs(),
            _ => Some(self.elapsed_secs()),
        }
    }

    /// The frame's time: the virtual clock's, or real time (at most 0.25 s, the virtual
    /// clock's own cap) while it stands still.
    pub fn delta_secs_f64(&self) -> f64 {
        self.clock.frame.map_or_else(|| self.time.delta_secs_f64(), f64::from)
    }
}

/// When the scripts start on a machine that is not busy, at the latest (seconds on the
/// aids' clock) [observed: the desktop's smoke logs of 2026-10-15/16 load the script data
/// in 4.2–6.5 s ("scripts ready in"); the scripts run from the first frame after it in
/// which the player stands in the world; busy runs started them at 8.7 s and 9.5 s].
/// Up to this the world aids' clock is not held back, so a scenario's times mean what
/// they meant before the switch.
pub const SCRIPTS_START_SECONDS: f32 = 6.5;

/// `NVF_PLAY_AIDS_FROM_SCRIPTS=1` (the smoke runner sets it for `--play` runs): the test
/// aids that act on the world count from when the scripts first run, not from the start,
/// so on a busy machine (the script data loads late) they do not run before the world
/// can take them [design; the console then answered "Scripts are not running", docs/
/// outstanding.md §5].
///
/// Such an aid waits until the scripts first run (`crate::script`; with scripts off,
/// until the player first stands in the world). From then its clock is the aids' clock
/// ([`AidTime::elapsed_secs`]) less what the late start held it back: the start's time
/// past [`SCRIPTS_START_SECONDS`]. A step due before then runs in the first frame the
/// scripts run; every later step keeps its time on an unbusy machine and its distance
/// from the others on a busy one. The script steps are still moved on their own when
/// the scripts start after the first one's time (`script_events::delay_late_aids`),
/// now by at most `SCRIPTS_START_SECONDS` less that time: a busy run then looks like
/// the slowest unbusy one [design; follower-boone failed when only its script steps
/// came 7.2 s late, 2026-10-17]. Aids that also work before the world (the main menu,
/// the intro, the pause menu and its settings page, an audio device reopen) keep the
/// aids' clock. `nvforever --run-seconds` is lengthened by the held-back seconds, so
/// the last steps still run.
///
/// `NVF_PLAY_TEST_WAIT_READY=1` (the seamless doors' smoke scenarios): instead, such an aid
/// waits until the game is fully loaded, as `crate::test_aid`'s readiness gate finds it
/// ([`WorldAidClock::ready`]: its cells drawn and in physics, its pipelines made, a staged
/// door's place staged and drawable), and its clock counts from 0 there, as if the run began
/// then; so do the aids that set the stage ([`AidTime::stage_secs`]). `--run-seconds` is
/// lengthened by the wait, while it lasts too ([`WorldAidClock::waiting`]).
///
/// `NVF_PLAY_TEST_WAIT_CROSSING=1` (with either switch or alone): the clock also stands
/// still while a seamless door's crossing moves the player (`crate::seamless::Staged::
/// crossing`, from E until a held black has cleared), and goes on from where it stood
/// after it, so a step due during the crossing comes once it is over and every later step
/// keeps its distance from the E ([`WorldAidClock::crossing`]; `--run-seconds` is
/// lengthened by the crossings too). A held crossing into a place never drawn waits for its
/// pipelines, 2.3-4.7 s with the compile pool's 8 threads and 9-12 s with its 2 [observed
/// 2026-12-10/11, #7325]; E pressed meanwhile is ignored (`activate.rs`), so a scenario's
/// next E would depend on the machine [design, #7325].
///
/// Without either switch the world clock is the aids' clock, as before.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct WorldAidClock {
    from_scripts: bool,
    /// `NVF_PLAY_TEST_WAIT_READY`: the clock starts when the game is ready, not when the
    /// scripts first run.
    wait_ready: bool,
    /// `NVF_PLAY_TEST_WAIT_CROSSING`: the clock stands still while a seamless crossing is
    /// under way.
    wait_crossings: bool,
    /// The seconds held back, once the scripts ran (once the game was ready).
    held: Option<f32>,
    /// With `wait_ready`, until the game is ready: the aids' clock at the gate's last look,
    /// the wait so far.
    waited: f32,
    /// With `wait_crossings`: the seconds the crossings that are over held the clock.
    crossed: f32,
    /// With `wait_crossings`, while a crossing is under way: the aids' clock when it began
    /// and at the last look.
    crossing: Option<(f32, f32)>,
}

impl WorldAidClock {
    pub fn new(from_scripts: bool) -> WorldAidClock {
        WorldAidClock { from_scripts, ..default() }
    }

    /// The clock that starts when the game is ready (`NVF_PLAY_TEST_WAIT_READY`).
    pub fn waiting_ready() -> WorldAidClock {
        WorldAidClock { wait_ready: true, ..default() }
    }

    pub fn from_env() -> WorldAidClock {
        let set = |name: &str| std::env::var(name).is_ok_and(|v| !matches!(v.trim(), "" | "0" | "off" | "false"));
        let clock = if set("NVF_PLAY_TEST_WAIT_READY") { WorldAidClock::waiting_ready() } else { WorldAidClock::new(set("NVF_PLAY_AIDS_FROM_SCRIPTS")) };
        clock.waiting_crossings(set("NVF_PLAY_TEST_WAIT_CROSSING"))
    }

    /// The same clock, standing still or not while a seamless crossing is under way
    /// (`NVF_PLAY_TEST_WAIT_CROSSING`).
    pub fn waiting_crossings(self, on: bool) -> WorldAidClock {
        WorldAidClock { wait_crossings: on, ..self }
    }

    /// Whether the clock waits for the game to be ready (`NVF_PLAY_TEST_WAIT_READY`).
    pub fn waits_ready(&self) -> bool {
        self.wait_ready
    }

    /// Whether the clock stands still while a seamless crossing is under way
    /// (`NVF_PLAY_TEST_WAIT_CROSSING`).
    pub fn waits_crossings(&self) -> bool {
        self.wait_crossings
    }

    /// Whether the clock stands still for a seamless crossing now.
    pub fn crossing_under_way(&self) -> bool {
        self.crossing.is_some()
    }

    /// The world aids' clock at `now` on the aids' clock (`None`: not started yet).
    pub fn at(&self, now: f32) -> Option<f32> {
        // A crossing under way: the clock as it stood when it began.
        let now = self.crossing.map_or(now, |(from, _)| from.min(now)) - self.crossed;
        if !self.from_scripts && !self.wait_ready {
            return Some(now);
        }
        self.held.map(|h| now - h)
    }

    /// The seconds the world aids' clock was held back (0 without the switches or before
    /// the start; while it waits for the game to be ready, the wait so far, so
    /// `--run-seconds` does not run out under it), the crossings it stood still for
    /// included, the one under way so far too.
    pub fn held_secs(&self) -> f32 {
        let crossing = self.crossing.map_or(0.0, |(from, last)| (last - from).max(0.0));
        self.held.unwrap_or(self.waited) + self.crossed + crossing
    }

    /// `NVF_PLAY_TEST_WAIT_CROSSING`: whether a seamless crossing is `under_way` at `now`
    /// (the aids' clock), each frame. While one is, the clock stands still; once it is over
    /// it goes on from there. Only once the clock has started (a crossing before then is
    /// the readiness gate's, or the scripts' late start's, to wait for). Returns the
    /// seconds the clock stood still, the frame a crossing is over.
    pub fn crossing(&mut self, under_way: bool, now: f32) -> Option<f32> {
        let started = self.held.is_some() || (!self.from_scripts && !self.wait_ready);
        if !self.wait_crossings || !started {
            return None;
        }
        match (under_way, self.crossing) {
            (true, Some((from, _))) => {
                self.crossing = Some((from, now));
                None
            }
            (true, None) => {
                self.crossing = Some((now, now));
                None
            }
            (false, Some((from, _))) => {
                self.crossing = None;
                let stood = (now - from).max(0.0);
                self.crossed += stood;
                Some(stood)
            }
            (false, None) => None,
        }
    }

    /// The scripts first ran at `now` (the aids' clock): starts the clock and returns the
    /// seconds it is held back, the first time and with `NVF_PLAY_AIDS_FROM_SCRIPTS` only.
    pub fn start(&mut self, now: f32) -> Option<f32> {
        if !self.from_scripts || self.held.is_some() {
            return None;
        }
        let held = (now - SCRIPTS_START_SECONDS).max(0.0);
        self.held = Some(held);
        Some(held)
    }

    /// The game is not ready yet at `now` (the aids' clock; `crate::test_aid`'s gate, each
    /// frame it waits): the wait so far counts as held back ([`Self::held_secs`]). With
    /// `NVF_PLAY_TEST_WAIT_READY` only, until [`Self::ready`].
    pub fn waiting(&mut self, now: f32) {
        if self.wait_ready && self.held.is_none() {
            self.waited = now;
        }
    }

    /// The game is ready at `now` (the aids' clock; `crate::test_aid`'s gate): starts the
    /// clock from 0 and returns the seconds held back, the first time and with
    /// `NVF_PLAY_TEST_WAIT_READY` only.
    pub fn ready(&mut self, now: f32) -> Option<f32> {
        if !self.wait_ready || self.held.is_some() {
            return None;
        }
        self.held = Some(now);
        Some(now)
    }
}

/// The virtual clock is not paused and yet runs at no speed: real time is to be counted
/// for it by the clocks that must not stop with the world ([`tick_play_clock`], nvforever's
/// `--run-seconds`).
pub fn stands_still(paused: bool, relative_speed: f32) -> bool {
    !paused && relative_speed <= 0.0
}

/// The start's loading screen (`crate::loading::StartCover`) counts on neither clock: the
/// test aids count from when it comes down, as if the run began then.
pub(crate) fn tick_play_clock(virt: Res<Time<Virtual>>, real: Res<Time<Real>>, loading: Option<Res<crate::loading::Loading>>, mut clock: ResMut<PlayClock>) {
    clock.frame = virt.is_paused().then(|| real.delta_secs().min(0.25));
    if loading.is_some_and(|l| l.starting()) {
        return;
    }
    clock.stopped += clock.frame.unwrap_or(0.0);
    // A clock running at no speed (the classic VATS style's full stop, `crate::vats_mode`)
    // stands still too, but nothing takes the picture: the frame's time stays the
    // world's, none, and only the aids' clock goes on, so a timed key still comes.
    if stands_still(virt.is_paused(), virt.relative_speed()) {
        clock.stopped += real.delta_secs().min(0.25);
    }
}

/// Pause the virtual clock while the picture is held ([`picture_held`]), while the
/// console's free camera holds the world (`crate::free_cam`, mode 1), while photo mode
/// does (`crate::photo_mode`, which stands the picture still), or while a seamless door's
/// black holds the game as a loading screen does (`crate::seamless::Staged::holds_world`),
/// and let it run again after. Nothing else pauses it.
#[allow(clippy::too_many_arguments)]
fn freeze_picture(
    mode: Res<MenuPause>,
    paused: Res<Paused>,
    state: Res<State<PlayState>>,
    free_cam: Option<Res<crate::free_cam::FreeCam>>,
    photo: Option<Res<crate::photo_mode::PhotoMode>>,
    hold: Res<crate::coop_hold::CoopHold>,
    seamless: Option<Res<crate::seamless::Staged>>,
    mut clock: ResMut<Time<Virtual>>,
) {
    let held_by_photo = photo.is_some_and(|p| p.holds_world());
    // In co-op the console's free camera cannot stop the shared world either.
    let held_by_cam = (free_cam.is_some_and(|f| f.holds_world()) && !hold.active) || held_by_photo;
    let held_by_door = seamless.is_some_and(|s| s.holds_world());
    let stop = picture_held_in_coop(*mode, paused.0, *state.get(), hold.world_runs()) || held_by_cam || held_by_door;
    if clock.is_paused() != stop {
        let why = if paused.0 {
            "the pause menu"
        } else if *state.get() == PlayState::Loading {
            "a loading screen"
        } else if held_by_door {
            "a seamless door's black"
        } else if held_by_photo {
            "photo mode"
        } else if held_by_cam {
            "the free camera"
        } else {
            "--menu-pause original"
        };
        if stop {
            info!("menu pause: the picture stands still ({why})");
            clock.pause();
        } else {
            info!("menu pause: the picture runs again");
            clock.unpause();
        }
    }
}

/// `NVF_PLAY_TEST_PAUSE`: when to open the pause menu and when to resume;
/// `NVF_PLAY_TEST_SETTINGS`: when to flip which switch of the settings page.
#[derive(Resource, Default, Debug, PartialEq)]
struct PauseAid {
    open: Vec<f32>,
    resume: Vec<f32>,
    switches: Vec<(f32, String)>,
    /// `NVF_PLAY_TEST_PAUSE_MENU`: save, load, down, up, pick, back.
    actions: Vec<(f32, String)>,
}

/// Parse `<open seconds>:<resume seconds>[,…]`.
fn parse_pause_aid(v: &str) -> Result<PauseAid, String> {
    let mut aid = PauseAid::default();
    for item in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (a, b) = item.split_once(':').ok_or_else(|| format!("{item:?}: expected <open seconds>:<resume seconds>"))?;
        let num = |s: &str| s.trim().parse::<f32>().map_err(|_| format!("{item:?}: bad seconds {s:?}"));
        let (a, b) = (num(a)?, num(b)?);
        if b <= a {
            return Err(format!("{item:?}: the menu resumes after it opens"));
        }
        aid.open.push(a);
        aid.resume.push(b);
    }
    Ok(aid)
}

/// Parse `<seconds>:<key>[,…]`.
fn parse_settings_aid(v: &str) -> Result<Vec<(f32, String)>, String> {
    v.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|item| {
            let (t, key) = item.split_once(':').ok_or_else(|| format!("{item:?}: expected <seconds>:<key>"))?;
            let t = t.trim().parse::<f32>().map_err(|_| format!("{item:?}: bad seconds {t:?}"))?;
            Ok((t, key.trim().to_string()))
        })
        .collect()
}

/// Whether a time of `due` has come (each fires once).
fn fire(due: &mut Vec<f32>, now: f32) -> bool {
    let before = due.len();
    due.retain(|&t| t > now);
    due.len() < before
}

/// Whether the pause menu is the open menu.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paused(pub bool);

/// The Pip-Boy the pause menu is open over (#8986, an owner request: Esc in the Pip-Boy
/// pauses, `crate::pipboy::esc_pauses`) [design]. The Pip-Boy stays open under the pause
/// menu, its page, tab and selection as they were, and Continue goes back to it:
/// - `Full`: the paused Pip-Boy (Tab). It holds `PlayState::Menu` already, so the pause
///   menu leaves the state as it is and resumes by closing itself only ([`release_resume`]);
///   leaving the state would close the Pip-Boy (`crate::menu::close_menu` on leaving `Menu`).
/// - `Live`: the live Pip-Boy (`crate::pipboy::glance`), up while the game goes on: the pause
///   menu holds the game (`Menu`) and it waits up meanwhile; `BackToLive` while Continue
///   goes back to `Playing`, so the inventory it shows is kept (`crate::menu::close_menu`).
///
/// Anything else leaving the pause menu (a load, the main menu) closes the Pip-Boy with
/// it, as a load closes any menu. Logged: `pause menu: open over the Pip-Boy (full|live),
/// <page> <tab>`, `pause menu: back to the Pip-Boy (full|live), <page> <tab>`.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverPipBoy {
    #[default]
    No,
    Full,
    Live,
    BackToLive,
}

impl OverPipBoy {
    /// The live Pip-Boy waits under the pause menu, or is being gone back to.
    pub fn live(self) -> bool {
        matches!(self, OverPipBoy::Live | OverPipBoy::BackToLive)
    }
}

/// A form of nvforever's own is up over the pause menu (the hand report,
/// nvforever's `reports/form.rs`, player-reports.md §3.3): the pause menu takes no key or
/// click while it is, and a text field has the keyboard ([`crate::bindings::KeyboardCapture`]).
/// The form clears it the frame after it closes, so the key that closed it does nothing
/// here.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormOver(pub bool);

/// Whether the active [`FormOver`] overlay is a text-entry form (such as the desktop
/// bug-report form) that wants the soft keyboard. Non-text overlays (Customize Touch
/// Layout, Controls Help, DLSS download dialog) leave this `false` so Android never
/// pops up the on-screen keyboard over them.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormTextInput(pub bool);

/// Where a form over the pause menu stands among the interface's roots: above the pause
/// menu (`PauseRoot`'s 110 and its boxes' 111-113) and the tile menus over it (Mods, 115),
/// under the loading screen (200).
pub const FORM_Z: i32 = 180;
// Over the pause menu (110-113) and its Mods tiles (115), under the loading screen (200).
const _: () = assert!(FORM_Z > 115 && FORM_Z < 200);

/// How much of the light under a form its full-screen shade lets through, as the alpha of
/// black. The interface blends in linear light, so an alpha keeps `1 - alpha` of the light and
/// that reads far brighter than it sounds: 0.7 left the menu under it at 58 % of its
/// brightness on screen [observed: #2250's pictures, the pause menu's amber (255, 182, 66)
/// read (149, 105, 35) beside the dialog]. 0.93 leaves about 29 % on screen [design].
pub const FORM_SHADE: f32 = 0.93;

/// The full-screen shade under a form ([`FORM_SHADE`]).
pub fn form_shade() -> BackgroundColor {
    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, FORM_SHADE))
}

/// A form's panel: opaque, so no text of the menu under it shows through [design: an alpha of
/// 0.95 still let it show at about 14 % of its brightness over the shade, #2250's pictures].
pub fn form_panel() -> BackgroundColor {
    BackgroundColor(Color::srgb(0.02, 0.02, 0.02))
}

/// What share of a colour's value on screen is left under black of `alpha`, blending in linear
/// light (the sRGB encoding of `1 - alpha`).
pub fn shown_under(alpha: f32) -> f32 {
    let linear = (1.0 - alpha).clamp(0.0, 1.0);
    if linear <= 0.003_130_8 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
}

/// The "Report a Bug" entry under the pause menu's column, over the version (owner
/// 2026-11-12; under the column since the menu overhaul): `shown` when nvforever's hand-report form is there to open
/// (`reports/form.rs` sets it); a click sets `asked`, which the form takes. Only over a
/// game, never under the main menu.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportEntry {
    pub shown: bool,
    pub asked: bool,
}

/// The report entry's words [design: NVForever's own].
const REPORT_LABEL: &str = "Report a Bug";

pub(crate) fn no_form(form: Option<Res<FormOver>>) -> bool {
    !form.is_some_and(|f| f.0)
}

/// The page of the pause menu that is up; on the settings page, the row the keys are on.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    #[default]
    Main,
    /// The settings page: the chosen row (`None`: the first of the tab, or none on an empty
    /// one), on the tab or list [`PauseView`] says (`crate::settings_view`).
    Settings {
        selected: Option<RowId>,
    },
    /// The save page; row 0 is "New Save", rows 1..=N are existing manual saves in
    /// [`LoadList`] (#3758).
    Save {
        selected: usize,
    },
    /// The load page; the chosen save (index in [`LoadList`]).
    Load {
        selected: usize,
    },
    /// The Mods page: a mod's page of `StartMenu` drawn from its tiles (MCM's), with the
    /// start menu's MenuMode scripts running (issue #976, T11; [`ModsEntry`]).
    Mods,
}

impl Page {
    /// On the settings page, the chosen row's number (`crate::ui_sounds` hears it move;
    /// [`RowId::sound_id`], [`NO_ROW_SOUND`] on an empty tab).
    pub(crate) fn settings_row(self) -> Option<usize> {
        match self {
            Page::Main | Page::Save { .. } | Page::Load { .. } | Page::Mods => None,
            Page::Settings { selected } => Some(selected.map_or(NO_ROW_SOUND, RowId::sound_id)),
        }
    }

    /// Whether `label`, an entry of the column, is the one this page stands for: a click
    /// on it closes the page again [owner 2026-10-16].
    fn opened_by(self, label: &str) -> bool {
        match self {
            Page::Main => false,
            Page::Settings { .. } => label.starts_with("Settings"),
            Page::Save { .. } => label.starts_with("Save"),
            Page::Load { .. } => label.starts_with("Load"),
            Page::Mods => label.starts_with(MODS_LABEL),
        }
    }
}

/// A control of the Controls tab waiting for its new key or button, and the device it
/// was asked with (Enter on its row); `None`: none waits. `crate::pad` presses no menu key
/// for the controller's buttons meanwhile.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listening(pub Option<(crate::bindings::Control, crate::bindings::InputDevice)>);

/// Whether the column has a Mods entry this frame: with the start menu's switch on (the
/// default, `crate::tiles::vanilla::TileMenus::for_run`), a mod added tiles to `StartMenu`
/// (MCM's include) [design: owner-review.md #34, "a Mods entry appears only when a mod
/// added one"; ui-tile-tree.md §7]. Written by `crate::tiles` each frame.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModsEntry(pub bool);

/// Whether the Mods page is up: the pause menu open on [`Page::Mods`].
pub fn mods_open(paused: &Paused, page: &Page) -> bool {
    paused.0 && *page == Page::Mods
}

/// The Mods entry's label [design: NVForever's word].
const MODS_LABEL: &str = "Mods";
/// The Console entry's word [design: our own].
const CONSOLE_LABEL: &str = "Console";

type PendingThumbTask = (usize, PathBuf, bevy::tasks::Task<Option<(u32, u32, Vec<u8>)>>);

/// The saves the load or save page lists, newest first, and the chosen one's thumbnail.
#[derive(Resource, Default)]
struct LoadList {
    import: fos_import::Import,
    saves: Vec<(PathBuf, SaveHeader)>,
    /// The next numbered slot name shown on the save page's "New Save" row.
    next_name: String,
    /// The thumbnail of the save at this index (None: it has none or it did not decode).
    thumb: Option<(usize, Option<Handle<Image>>)>,
    /// In-flight background thumbnail read + decode for row `usize` so browsing saves never
    /// blocks the main thread [design].
    pending_thumb: Option<PendingThumbTask>,
    /// Decoded thumbnails cached for the current open of the load/save page [design].
    thumb_cache: std::collections::HashMap<PathBuf, Option<Handle<Image>>>,
}

impl LoadList {
    fn open(&mut self, dir: Option<&Path>) {
        self.import = fos_import::Import::default();
        self.refresh(dir);
    }

    fn refresh(&mut self, dir: Option<&Path>) {
        self.saves = dir.map(fnv_save::list).unwrap_or_default();
        self.next_name.clear();
        self.thumb = None;
        self.pending_thumb = None;
        self.thumb_cache.clear();
        let names: Vec<String> = self.saves.iter().take(8).map(|(p, h)| format!("{:?} ({})", stem(p), kind_name(h.kind))).collect();
        info!("pause menu: load page: {} save(s), newest first: {}", self.saves.len(), names.join(", "));
    }

    /// List existing manual saves (newest first) for the save page, excluding rolling slots
    /// (`quicksave`, `autosave`, `systemsave`), and compute the next numbered slot name once.
    fn open_save(&mut self, cfg: &crate::save::SaveConfig) {
        self.saves = cfg
            .dir
            .as_deref()
            .map(fnv_save::list)
            .unwrap_or_default()
            .into_iter()
            .filter(|(p, h)| h.kind == SaveKind::Manual && fnv_save::check_manual_name(&stem(p)).is_ok())
            .collect();
        self.next_name = new_save_name(cfg);
        self.thumb = None;
        self.pending_thumb = None;
        self.thumb_cache.clear();
        let names: Vec<String> = self.saves.iter().take(8).map(|(p, _)| format!("{:?}", stem(p))).collect();
        info!("pause menu: save page: {} manual save(s), newest first: {}", self.saves.len(), names.join(", "));
    }

    fn finish_thumb(&mut self, i: usize, path: &Path, decoded: Option<(u32, u32, Vec<u8>)>, images: &mut Assets<Image>) {
        let handle = decoded.and_then(|(w, h, rgba)| {
            info!("pause menu: load page row {i} {:?}: thumbnail {w}x{h}", stem(path));
            // A broken save's picture is left out rather than handed to the GPU.
            let format = bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb;
            let mut img = nvf_assets::texture::checked_image(w, h, 1, format, rgba).map_err(|e| warn!("pause menu: load page row {i}: thumbnail: {e}")).ok()?;
            img.asset_usage = bevy::asset::RenderAssetUsages::default();
            Some(images.add(img))
        });
        if handle.is_none() {
            info!("pause menu: load page row {i} {:?}: no thumbnail", stem(path));
        }
        self.thumb_cache.insert(path.to_path_buf(), handle.clone());
        self.thumb = Some((i, handle));
    }

    /// Read and decode the thumbnail of save `i` unless it is the one held, offloading file
    /// I/O and decoding to `IoTaskPool` when available so opening or scrolling the Load page
    /// never hitches the main thread [design].
    fn ensure_thumb(&mut self, i: usize, images: &mut Assets<Image>) {
        if self.thumb.as_ref().is_some_and(|(t, _)| *t == i) {
            return;
        }
        let Some((path, _)) = self.saves.get(i) else { return };
        let path = path.clone();
        if let Some(cached) = self.thumb_cache.get(&path) {
            self.pending_thumb = None;
            self.thumb = Some((i, cached.clone()));
            return;
        }
        if let Some((pi, ppath, mut task)) = self.pending_thumb.take() {
            if pi == i && ppath == path {
                if let Some(decoded) = bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task)) {
                    self.finish_thumb(i, &path, decoded, images);
                } else {
                    self.pending_thumb = Some((pi, ppath, task));
                }
                return;
            }
        }
        if let Some(pool) = bevy::tasks::IoTaskPool::try_get() {
            let task_path = path.clone();
            let task = pool.spawn(async move {
                fnv_save::read_header(&task_path).ok().and_then(|f| crate::save::decode_thumbnail(&f.shot))
            });
            self.thumb = None;
            self.pending_thumb = Some((i, path, task));
        } else {
            let decoded = fnv_save::read_header(&path).ok().and_then(|f| crate::save::decode_thumbnail(&f.shot));
            self.finish_thumb(i, &path, decoded, images);
        }
    }
}

/// The line under the main page's buttons: how the save asked from this menu went.
#[derive(Resource, Default)]
struct PauseStatus {
    waiting_for: Option<PathBuf>,
    line: String,
}

#[derive(Component)]
struct PauseStatusText;

/// The main page's line while Continue/Esc waits for graphics pipelines to be ready
/// (`crate::graphics_resume`, #6638): its words and the bar's fill in hundredths.
#[derive(Clone, PartialEq, Eq, Debug)]
struct ResumeLine {
    text: String,
    fill: u8,
}

/// The bar under [`ResumeLine`]'s words: its width and height in page units.
const RESUME_BAR: (f32, f32) = (300.0, 3.0);

/// The words and fill a resume wait's progress shows [design: #6638; NVForever's own
/// words, `lang/*.toml`].
fn resume_line(p: crate::graphics_resume::Progress) -> ResumeLine {
    use crate::graphics_resume::Stage;
    let text = match p.stage {
        Stage::Compiling { done, total } => trf("Preparing graphics: {done} of {total} ready", &[("done", &done), ("total", &total)]),
        // Already resuming: a press now needs no answer of its own.
        Stage::Settling => return ResumeLine { text: tr("Graphics ready, resuming").to_string(), fill: 100 },
        Stage::Waiting { elapsed, cap } => trf("Preparing graphics: {secs} of {cap} s", &[("secs", &(elapsed.floor() as u32)), ("cap", &(cap.round() as u32))]),
    };
    let text = if p.nudged { trf("{line}, resuming when done", &[("line", &text)]) } else { text };
    ResumeLine { text, fill: (p.fill.clamp(0.0, 1.0) * 100.0).round() as u8 }
}

/// [`resume_line`] of the wait running now, if one is.
fn resume_line_now(world: &World) -> Option<ResumeLine> {
    let now = world.get_resource::<Time<Real>>()?.elapsed_secs_f64();
    world.get_resource::<crate::graphics_resume::GraphicsResume>()?.progress(now).map(resume_line)
}

/// What the Save button and the load page use.
#[derive(SystemParam)]
struct SaveMenu<'w> {
    list: ResMut<'w, LoadList>,
    images: ResMut<'w, Assets<Image>>,
    cfg: Res<'w, crate::save::SaveConfig>,
    saves: MessageWriter<'w, crate::save::SaveRequest>,
    loads: MessageWriter<'w, crate::save::LoadRequest>,
    script: Option<Res<'w, crate::script::ScriptState>>,
    code_mods: Option<Res<'w, crate::codemods::Launch>>,
    status: ResMut<'w, PauseStatus>,
    motion: Option<Res<'w, AccumulatedMouseMotion>>,
    scroll: Option<Res<'w, AccumulatedMouseScroll>>,
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn kind_name(k: SaveKind) -> &'static str {
    match k {
        SaveKind::Manual => "manual",
        SaveKind::Quick => "quick",
        SaveKind::Auto => "auto",
        SaveKind::System => "system",
    }
}

/// Delete a save: its file, which holds the header, the thumbnail and the game
/// (`fnv_save`; docs/design/save-load.md §6.1), and the `.bak` a quick or auto slot keeps
/// of the one before. Only files of the saves' own extension are removed.
fn delete_save(path: &Path) -> std::io::Result<()> {
    if path.extension().is_none_or(|x| x != fnv_save::EXTENSION) {
        return Err(std::io::Error::other("not a save file"));
    }
    std::fs::remove_file(path)?;
    let _ = std::fs::remove_file(path.with_extension(format!("{}.bak", fnv_save::EXTENSION)));
    Ok(())
}

/// The name of a new save in the saves folder ([`next_save_name`] of the files there).
pub fn new_save_name(cfg: &crate::save::SaveConfig) -> String {
    let stems: Vec<String> = cfg.dir.as_deref().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == fnv_save::EXTENSION)).map(|p| stem(&p)).collect();
    next_save_name(stems.iter().map(String::as_str))
}

/// The name of a new save: `Save <n>`, one more than the highest such name in `stems`.
fn next_save_name<'a>(stems: impl IntoIterator<Item = &'a str>) -> String {
    let n = stems.into_iter().filter_map(|s| s.strip_prefix("Save ")).filter_map(|n| n.parse::<u32>().ok()).max().unwrap_or(0);
    format!("Save {}", n + 1)
}

/// Play time as hours and minutes.
fn play_time(seconds: f64) -> String {
    let m = (seconds.max(0.0) / 60.0) as u64;
    if m < 60 {
        format!("{m} min")
    } else {
        format!("{} h {:02} min", m / 60, m % 60)
    }
}

/// How long ago a save was made (real time).
fn saved_ago(saved_unix: u64, now_unix: u64) -> String {
    let s = now_unix.saturating_sub(saved_unix);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86400),
    }
}

#[derive(Component)]
struct PauseRoot;

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum PauseButton {
    /// An entry of the column at the right (its index).
    Column(usize),
    /// A line of the settings page's rail: Changed or a tab.
    Rail(RailItem),
    /// The search's box over the rows: a click puts the keys in it.
    SearchField,
    /// A row of the settings page.
    Row(RowId),
    CodeModsAnswer(bool),
    /// "Previous heading" (-1) or "Next heading" (1) over the settings page's rows: as Page
    /// Up and Page Down [design: #1953].
    HeadingStep(i32),
    /// A save's row on the load page (its index in [`LoadList`]).
    LoadRow(usize),
    OpenImport,
    BrowseImport,
    ImportRow(usize),
    /// A row on the save page: 0 is "New Save", 1..=N are the manual saves in [`LoadList`].
    SaveRow(usize),
    /// A slider's arrow: its row and the steps it moves (-1 or 1).
    SliderStep(RowId, i32),
    /// A slider's meter (its row): a press or drag sets the value under the pointer.
    Meter(RowId),
    /// A slider's number (its row): a click puts the keys in it to type a value (issue #6632).
    SliderValue(RowId),
    /// The scroll bar's arrow: the rows it moves the list (-1 or 1).
    ScrollStep(i32),
    /// The scroll bar's track: a press or drag puts the marker under the pointer.
    ScrollTrack,
    /// The settings page's Defaults.
    Defaults,
    /// From the settings or load page back to the first page.
    Back,
    /// A choice of the quit question (its index in [`CONFIRM`]).
    Confirm(usize),
    /// A choice in a list's open dropdown: its row and the choice's index.
    Choice(usize, usize),
    /// An answer of the keep question (its index in [`KEEP_ANSWERS`]).
    Keep(usize),
    /// The load page's "Delete  Del)".
    Delete,
    /// An answer of the delete question: yes or no.
    DeleteAnswer(bool),
    /// The load page's "Rename  R)".
    Rename,
    /// An answer of the rename prompt: rename (true) or cancel.
    RenameAnswer(bool),
    /// An answer of the newer-build question before loading: load (true) or cancel.
    LoadAnswer(bool),
    /// An answer of the save page's overwrite question: yes or no.
    OverwriteAnswer(bool),
    /// "Report a Bug" under the column ([`ReportEntry`]).
    Report,
}

/// A row's value, kept as text too (tests read it).
#[derive(Component)]
struct SwitchState(#[allow(dead_code)] RowId);

/// A heading's line, kept as text too (tests read it).
#[derive(Component)]
struct HeadingLine;

/// The chosen switch's note, kept as text too (tests read it).
#[derive(Component)]
struct SwitchNote;

/// The column's entries in the world [observed: the owner's screenshots of the original's
/// pause menu: Continue, Save, Load, Settings, Help, Quit; Help is left out, NVForever has
/// no help pages].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Continue,
    Save,
    Load,
    /// Back to the world in photo mode (`crate::photo_mode`), the way a controller opens it
    /// [design].
    Photo,
    /// Co-op: the Co-op screen, `crate::lobby` (its switch and the lobby) [design].
    Coop,
    /// Co-op, while the switch is on: the Lobby settings (Gameplay, Progression, Social),
    /// `crate::lobby`; Back closes them to this menu [design].
    LobbySettings,
    Settings,
    /// Mod-installed Help entry (shown only when a `StartMenu` Help overlay is present in
    /// the loaded UI tree and not replaced by `Console`): fires `OnMenuClick` on
    /// `StartMenu/NOGLOW_BRANCH/main_container/lb_item_hotrect` [design].
    Help,
    /// Where the original has Help, under the player's Replace Help With Console tweak: the
    /// game goes on and the console opens [design: docs/design/tweaks.md].
    Console,
    /// Only with [`ModsEntry`], before Quit [design].
    Mods,
    Quit,
}

/// The column's entries, with the Console entry when `console` (the tweak) and the Mods
/// entry when `mods` ([`ModsEntry`]), and the Co-op entry only while the Co-op switch is on
/// (`coop`, `crate::lobby::CoopSwitch`): a single-player game shows nothing of co-op here.
fn entries(mods: bool, help: bool, console: bool, coop: bool) -> Vec<Entry> {
    let mut v = vec![Entry::Continue, Entry::Save, Entry::Load];
    if coop {
        v.push(Entry::Coop);
        v.push(Entry::LobbySettings);
    }
    v.push(Entry::Photo);
    v.push(Entry::Settings);
    if console {
        v.push(Entry::Console);
    } else if help {
        v.push(Entry::Help);
    }
    if mods {
        v.push(Entry::Mods);
    }
    v.push(Entry::Quit);
    v
}

impl Entry {
    fn label(self) -> &'static str {
        match self {
            Entry::Continue => "Continue",
            Entry::Save => "Save",
            Entry::Load => "Load",
            Entry::Photo => "Photo Mode",
            Entry::Coop => "Co-op",
            Entry::LobbySettings => "Lobby",
            Entry::Settings => "Settings",
            Entry::Help => "Help",
            Entry::Console => CONSOLE_LABEL,
            Entry::Mods => MODS_LABEL,
            Entry::Quit => "Quit",
        }
    }

    fn label_with(self, console_label: &str) -> std::borrow::Cow<'static, str> {
        match self {
            Entry::Console if console_label != CONSOLE_LABEL => std::borrow::Cow::Owned(console_label.to_string()),
            _ => std::borrow::Cow::Borrowed(self.label()),
        }
    }
}

/// The quit question and its choices [observed: screen-strings-observed.md,
/// `o40a_probe.059.quit_click`: "WARNING:  Any unsaved progress will be lost." over "Are you
/// sure you want to quit?", beside Main Menu, Exit Game and Cancel]. The original writes
/// the warning word and its sentence on one line; here the word is the bold title line of
/// the owner's layout [design: owner 2026-11-15].
const WARNING_TITLE: &str = "Warning";
const WARNING: &str = "Any unsaved progress will be lost.";
const QUESTION: &str = "Are you sure you want to quit?";
const CONFIRM: [&str; 3] = ["Main Menu", "Exit Game", "Cancel"];
/// The keep question's answers [design].
const KEEP_ANSWERS: [&str; 2] = ["Keep", "Revert"];

/// What an empty tab shows, a search that finds nothing and an empty Changed list
/// [design: #1953].
const NO_ROWS: &str = "No settings here.";
const NO_RESULTS: &str = "No results.";
const NO_CHANGED: &str = "No changed settings.";
/// The mark after the search's text while it has the keys [design].
const CARET: &str = "_";
/// The links under the note to the category before and after [design: #1953; the menu
/// overhaul].
const HEADING_LINKS: [&str; 2] = ["Previous Category", "Next Category"];
/// The short words Title Case leaves in lower case inside a label (articles, the short
/// conjunctions and prepositions) [design: owner 2026-11-15: "words like and, of, at etc
/// should stay lowercase"].
const MINOR_WORDS: [&str; 20] = ["a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at", "by", "in", "of", "off", "on", "per", "to", "via"];

/// `en` (a label, a heading or a list's words, as registered in English) as the page shows
/// it: its translation as the chosen language writes it, else in English and in Title Case
/// ([`title_case`]) [design: owner 2026-11-15, the menu overhaul: "the original uses
/// Capitalized Case for the menus"]. A word with no line in the chosen language's file is
/// still in Title Case (owner 2026-11-16: "Latency reduction" read so in Russian). The rows
/// keep their words as registered (the INI, the log, the search and the translations go by
/// them); only the page shows them so, so a new row is in Title Case without anyone writing
/// it so.
pub(crate) fn on_page(en: &str) -> String {
    let t = tr_str(en);
    if std::ptr::eq(t, en) {
        title_case(en)
    } else {
        t.to_string()
    }
}

/// English `text` in Title Case: each word capitalised but the short words of
/// [`MINOR_WORDS`] inside it; each part of a hyphenated word; a word with a capital already,
/// as "HUD", "Pip-Boy", "V.A.T.S.", and a word that starts with a figure, as "16x", left as
/// they are.
fn title_case(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let last = words.len().saturating_sub(1);
    let mut after_colon = false;
    let mut out = Vec::with_capacity(words.len());
    for (k, w) in words.iter().enumerate() {
        let letters: String = w.chars().filter(|c| c.is_alphabetic()).collect();
        let bare = letters.to_lowercase();
        let keep = letters.is_empty() || letters.chars().any(char::is_uppercase) || w.chars().next().is_some_and(|c| c.is_ascii_digit());
        let minor = k > 0 && k < last && !after_colon && MINOR_WORDS.contains(&bare.as_str());
        out.push(if keep || minor { (*w).to_string() } else { w.split('-').map(capitalise).collect::<Vec<_>>().join("-") });
        after_colon = w.ends_with(':');
    }
    out.join(" ")
}

/// `part` with its first letter a capital (a leading bracket or quote kept before it).
fn capitalise(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    let mut done = false;
    for c in part.chars() {
        if !done && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            done = true;
        } else {
            out.push(c);
        }
    }
    out
}

/// A switch's states, in the lists' casing [design: the menu overhaul, one casing].
const ON: &str = "On";
const OFF: &str = "Off";
/// A category heading's note and the Tweaks tab's Category row's [design: the menu
/// overhaul; NVForever's own words].
const HEADING_NOTE: &str = "Enter or a click opens or closes this category; Left closes it, Right opens it.";
const GROUP_NOTE: &str = "Which group of tweaks the list shows: Enter or a click opens the groups, Left and Right step. The search finds every tweak.";
/// The Tweaks tab's Category row's label [design: owner 2026-11-15].
const GROUP_ROW: &str = "Category";
/// A control's value while it waits for its new key.
const WAITING: &str = "Press a key...";
/// The same with a controller.
const WAITING_PAD: &str = "Press a button...";
/// The Controls tab's first row.
const DEVICE_ROW: &str = "Input Device";
// [design, #2200] NVForever's own label and help, translated by `tr`.
const AUTOMATIC_INPUT_ROW: &str = "Automatic Input Switching";
const AUTOMATIC_INPUT_NOTE: &str = "On: a controller button, stick or trigger selects Controller; a key or mouse click selects Keyboard and Mouse (mouse motion does not). Off: choose Input Device yourself.";
/// The Controls tab's last row with a controller chosen (`crate::rumble`).
const RUMBLE_ROW: &str = "Rumble";
/// The controller's Hold bindings' time, Double-tap bindings' window and Combo bindings'
/// window (docs/design/controller.md §2a) [design].
const HOLD_TIME_ROW: &str = "Hold time";
const DOUBLE_TAP_ROW: &str = "Double-tap window";
const COMBO_WINDOW_ROW: &str = "Combo window";
/// The Controls tab's row after the controls (`bInvertYValues`).
const INVERT_ROW: &str = "Invert Y";
/// The Controls tab's slider after Invert Y, with keyboard and mouse and with a controller.
const SENSITIVITY_ROWS: [&str; 2] = ["Mouse Sensitivity", "Stick Sensitivity"];
/// The Controls tab's slider under the sensitivity, each device's own (#2201).
const VERTICAL_ROW: &str = "Vertical Sensitivity";
/// The Controls tab's On/Off switch above Aim Sensitivity, each device's own: Monitor
/// Distance 0% pixel velocity matching while aiming down the sights or through a scope.
const AIM_PIXEL_VELOCITY_ROW: &str = "Match Hip-Fire Speed";
const AIM_PIXEL_VELOCITY_GREYED: &str = "Match Hip-Fire Speed is on.";
/// The Controls tab's slider under Pixel Velocity Match, each device's own: the look
/// while aiming down the sights or through a scope [design: owner 2026-11-15].
const AIM_ROW: &str = "Aim Sensitivity";

/// The settings page's rows: each this high [observed: 39 of 720 pixels], the list this
/// wide and its left edge this far left of the view's middle, the switch's state centred
/// this far into a row [design: the original's list is 520 wide and centred, its values at
/// 360; NVForever's labels are longer]. How many lines show at once is the layout's
/// ([`window_lines`]): the original shows nine [documented: `options_container`
/// `_number_of_visible_items` 9], NVForever's page as many as fit over the note [design:
/// #2377].
const OPTION_ROW: f32 = 52.0;
/// The scroll bar right of the settings page's rows when not all of them fit, 32 wide
/// with 16-high arrows at its ends, its marker 6 wide, 12 in [design: as the barter
/// menu's (`crate::menu::look`), from the game's `interface\shared\scrollbar` pictures].
const BAR_W: f32 = 32.0;
const BAR_ARROW: f32 = 16.0;
const BAR_GAP: f32 = 4.0;
const BAR_MARKER_MIN: f32 = 32.0;
/// Mouse wheel movement counted in pixels (a touchpad): this many make a notch.
const WHEEL_PIXELS: f32 = 20.0;
/// The settings list's band starts this far from the view's left edge where the list is as
/// wide as the room allows, and the list is never wider than [`OPTIONS_MAX`] (a wide view
/// centres it in the room) [design: #2377].
const LEFT_MARGIN: f32 = 60.0;
const OPTIONS_MAX: f32 = 1300.0;
/// While the Settings View row has its views (#7674) the page is drawn this much smaller, so
/// two columns of rows fit a 16:9 view beside the pause column, the rail in a row over them.
const COLUMNS_SCALE: f32 = 0.8;
/// A column of rows is at least this wide (room for a label beside a list's box) and at most
/// as wide as a row of the single list, the columns this far apart (#7674).
const COLUMN_MIN: f32 = 640.0;
const COLUMN_MAX: f32 = ROW_BASE;
const COLUMN_GAP: f32 = 40.0;
/// The most columns in the Advanced view (#7674).
const ADVANCED_COLUMNS: usize = 3;
/// The Settings View row's note (#7674).
const SETTINGS_VIEW_NOTE: &str = "Simple: one list beside the pause menu. Advanced: the rows in columns, the tabs in a row across the top. The View button or F2 switches.";
/// The row the in-row places below were laid out in: the list's width before #2377. Each
/// place is kept as its distance from the row's right end ([`RowX`]), so a row of this width
/// is drawn as before and a wider row gives its extra room to the label [design: #2377].
const ROW_BASE: f32 = 820.0;
/// The least room between a row's label and its value; a label keeps at least
/// [`LABEL_MIN`] where a value is wide (a long reason or binding), and text that still does
/// not fit is cut with [`CUT_MARK`] at its measured width instead of running into its
/// neighbour [design: #2377].
const LABEL_GAP: f32 = 16.0;
const LABEL_MIN: f32 = 160.0;
const CUT_MARK: &str = "...";
/// A row narrower than [`ROW_BASE`] (a column of the Advanced view) takes the difference, up
/// to this much, from its list's box and its slider's meter, so its label keeps the room
/// [design: owner 2026-12-14, "is there anyway we can get the setting name to not be cut
/// off"]. The meter keeps a little more than [`METER_MIN`] for wide words.
const VALUE_NARROW_MAX: f32 = METER_WIDTH - METER_MIN - 4.0;
/// A value's text keeps this far from the row's right end, and a slider's words this far
/// from its right arrow [design: #2377].
const VALUE_PAD: f32 = 6.0;
/// A slider's meter gives room to wide value words down to this width [design: #2377].
const METER_MIN: f32 = 100.0;
/// The settings page's rows' top: higher than the column's (360 with the pause menu's
/// five entries), where nine rows and the note under them ran off the bottom [design:
/// #1210]. The rail starts there too: Search, Changed and the nine standard tabs are eleven lines
/// [design: #1953, the menu overhaul].
const OPTIONS_TOP: f32 = 120.0;
/// The search's line over the rows [design: #1953; the heading links were there before the
/// menu overhaul moved them under the note].
const SEARCH_TOP: f32 = OPTIONS_TOP - ITEM - 8.0;
/// The note under the rows: its lines this far apart, the last one above the view's bottom
/// margin [design; "Report a Bug" and the version moved under the column, the menu
/// overhaul].
const NOTE_STEP: f32 = 26.0;
const NOTE_BOTTOM_MARGIN: f32 = 20.0;

/// The page's height in interface units: the original's 960, more where a smaller menu
/// scale leaves room (`crate::interface::menu_room`) [design: the menu overhaul].
fn page_h() -> f32 {
    960.0 * crate::interface::menu_room()
}

/// The note's last line ends above this ([`NOTE_BOTTOM_MARGIN`] over the page's foot).
fn note_bottom() -> f32 {
    page_h() - NOTE_BOTTOM_MARGIN
}
/// The note's room under the window, in lines: two for a row's note and one for what it
/// stands for or a choice's reason (#2377) [design]; never more are drawn.
const NOTE_LINES: usize = 3;
/// A row's own note keeps to this many of the note's lines, the last of [`NOTE_LINES`] left
/// for what it stands for or a choice's reason [design: #2377].
const NOTE_ROW_LINES: usize = 2;
/// The rows a stand-in's note names before "and N more" ([`note_of`]) [design: #2377].
const STAND_IN_NAMES: usize = 3;
/// The room between the window's last line and the note: the note stands apart from the rows
/// by an empty line more than the 32 it had [design: the menu overhaul, owner 2026-11-15;
/// second test: "remove the small line between menu options and description and move the
/// description one empty space down"].
const NOTE_GAP: f32 = 32.0 + OPTION_ROW;
/// The empty line between the note's room and the heading links under it (a line of the
/// note) [design: owner 2026-11-15, the fifth build].
const LINKS_GAP: f32 = NOTE_STEP;
/// The room between the band's right edge and the categories [design: #1210, the scroll
/// bar and band ran under them at 16:9].
const TABS_GAP: f32 = 20.0;
/// The view's width in interface units when no window says (16:9).
const VIEW_W: f32 = 960.0 * 16.0 / 9.0;
/// **The value cell** [design: the menu overhaul, owner 2026-11-15: "all text should be
/// aligned the same"]: every row's value is drawn in one cell, the list's box (its left edge
/// and width, [`LIST_LEFT`], [`LIST_WIDTH`]), and nothing outside it. A list's words, a
/// switch's state, a binding and a greyed row's value are centred on one point, the list's
/// words' centre left of its arrow ([`VALUE_AT`]); a slider's meter lies between its two
/// arrows from the cell's left edge, its number right-aligned after the right arrow at the
/// cell's right end, so numbers line up down the page [design: owner 2026-11-15, third test:
/// "the sliders should have the arrows on each side and the % values should be behind them
/// aligned to the right side"]. The places are in a [`ROW_BASE`] row; [`RowX`] keeps them at
/// their distance from the row's right end.
const LIST_LEFT: f32 = 372.0;
const LIST_WIDTH: f32 = 434.0;
/// The strip at a list box's right end that holds its arrow.
const LIST_ARROW_STRIP: f32 = 30.0;
/// A list box's top and bottom from its row's [design: owner 2026-11-15, second test: "the
/// font does not fit into the dropdown boxes"].
const LIST_BOX_INSET: f32 = 5.0;
const VALUE_AT: f32 = LIST_LEFT + (LIST_WIDTH - LIST_ARROW_STRIP) / 2.0;
/// A slider's arrows (their size and left edges) and meter (its left edge, width and
/// height) [design: the "How many?" meter's height and arrows (`crate::menu::look`), fitted
/// into the value cell].
const METER_ARROW: Vec2 = Vec2::new(17.5, 35.0);
/// The room between an arrow and the meter.
const METER_GAP: f32 = 7.5;
const METER_LEFT: f32 = LIST_LEFT + METER_ARROW.x + METER_GAP;
const METER_WIDTH: f32 = 264.0;
const METER_ARROWS: [f32; 2] = [LIST_LEFT, METER_LEFT + METER_WIDTH + METER_GAP];
/// A slider's number lane after its right arrow, to the cell's right end less [`VALUE_PAD`]
/// (wider words take room from the meter, the right arrow moving with it), and the room
/// between the arrow and the lane.
const READOUT_GAP: f32 = 14.0;
const READOUT_W: f32 = LIST_LEFT + LIST_WIDTH - VALUE_PAD - (METER_ARROWS[1] + METER_ARROW.x + READOUT_GAP);
/// The drawn arrows: a slider's (each side of its meter), a list's (down, in its strip), a
/// category's (right while closed, down while open), the scroll bar's (`crate::menu_shapes`).
const SLIDER_ARROW: Vec2 = Vec2::new(10.0, 16.0);
const LIST_ARROW: Vec2 = Vec2::new(14.0, 8.0);
const HEADING_ARROW: Vec2 = Vec2::new(13.0, 8.0);
const BAR_CHEVRON: Vec2 = Vec2::new(22.0, 12.0);
/// The scroll bar's marker and track widths.
const BAR_MARKER_W: f32 = 6.0;
const BAR_TRACK_W: f32 = 2.0;
const METER_HEIGHT: f32 = 24.0;
const DROP_ROWS: usize = 8;
const DROP_ITEM: f32 = 44.0;
/// A tick of the meter: 8 apart, the picture's top 8 × 20 texels stretched to the meter's
/// height (as the "How many?" meter's [observed]).
const METER_TICK: f32 = 8.0;
const TICK_TEXTURE: &str = "textures\\interface\\hud\\hud_tick_mark.dds";
/// The darkened band behind a page's list [documented: `container_background`
/// `fuzzy.dds` at alpha 160 the height of the screen, a little wider than the list].
const BAND: &str = "textures\\interface\\shared\\background\\fuzzy.dds";
const BAND_ALPHA: f32 = 160.0 / 255.0;
const BAND_MARGIN: f32 = 30.0;
/// The black under the band [design: the band alone left the main menu's logo and
/// pictures showing through, observed 2026-10-16].
const BAND_SHEET: f32 = 0.55;
/// How far the sheet's sides fade out past the band, in interface units [design: the menu
/// overhaul; by eye].
const BAND_FEATHER: f32 = 90.0;
/// The load page: rows shown at once, the panel's width, its rows' top, the thumbnail and
/// the details' lines [documented: `saveload_container` width 650, y 521; the player's
/// name, level and play time at y 347, 388, 429; the thumbnail above the name; design:
/// eight rows].
const LOAD_ROWS: usize = 8;
const LOAD_WIDTH: f32 = 650.0;
const LOAD_TOP: f32 = 521.0;
const THUMB_DRAWN: Vec2 = Vec2::new(448.0, 252.0);
const DETAILS_TOP: f32 = 347.0;
const DETAILS_STEP: f32 = 41.0;
/// "Delete  Del)" and its question: right of the thumbnail, in what the panel leaves
/// [design].
const DELETE_WIDTH: f32 = LOAD_WIDTH - THUMB_DRAWN.x - 20.0;
/// The page's Defaults and Back at the bottom right [observed: the owner's screenshots].
/// Back's top at the bottom right (Defaults a line over it).
fn back_top() -> f32 {
    page_h() - 30.0 - ITEM
}
/// The pause screen behind the menu in the world: the original shows a model,
/// `meshes\interface\pausescreen\pausescreen01.nif`, whose textures are these [observed:
/// the file's texture names]; drawn here flat over the held picture, the half picture
/// at the left and mirrored at the right [hypothesis: the model's two slides], the world
/// behind darkened [design]. The model's glare (`loading_glare.dds`) is left out: drawn
/// over the picture, not added to it, it came out a dark slab [observed 2026-10-16].
const SCREEN: &str = "textures\\interface\\pause\\pausescreen01.dds";
const SCREEN_ALPHA: f32 = 0.82;
/// How much of the pause screen picture lies past the view's edges, as parts of the drawn
/// picture: its outer side (the left of the half picture, mirrored at the right), its top
/// and its bottom, so the frame's edge meets the view's [observed: the owner's screenshot
/// of 2026-10-16 marking where the edge belongs, at about 7% in from the sides, 5% from
/// the top and 9% from the bottom of the stretched picture].
const SCREEN_CROP_SIDE: f32 = 0.147;
const SCREEN_CROP_TOP: f32 = 0.051;
const SCREEN_CROP_BOTTOM: f32 = 0.088;
const WORLD_SHADE: f32 = 0.35;

/// The settings page's group of switches about conversations, sound and menus.
pub const GROUP_MENUS: &str = "Gameplay";

/// The fonts and pictures of the pause menu, read once.
#[derive(Resource)]
struct PauseLook {
    faces: Faces,
    band: Option<Handle<Image>>,
    screen: Option<Handle<Image>>,
    /// The sliders' tick mark.
    tick: Option<Handle<Image>>,
    /// The arrows and the scroll bar's pieces, drawn (`crate::menu_shapes`); none in the tests.
    shapes: Option<crate::menu_shapes::Shapes>,
}

impl PauseLook {
    fn load(world: &mut World) -> PauseLook {
        let bc = bc_supported(world.get_resource::<CompressedImageFormatSupport>());
        world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
            let data = world.get_resource::<GameData>();
            let pic = |path: &str, images: &mut Assets<Image>| data.and_then(|d| crate::interface::texture(path, d, images, bc)).map(|(h, _)| h);
            let look = PauseLook {
                faces: Faces::load(data, &mut images, bc),
                band: pic(BAND, &mut images),
                screen: pic(SCREEN, &mut images),
                tick: pic(TICK_TEXTURE, &mut images),
                shapes: Some(crate::menu_shapes::Shapes::make(&mut images)),
            };
            info!("pause menu: the original's look (band {}, pause screen {})", look.band.is_some(), look.screen.is_some());
            look
        })
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    fn plain() -> PauseLook {
        PauseLook { faces: Faces::plain(), band: None, screen: None, tick: None, shapes: None }
    }
}

/// The menus' letters: the game's own raster font (the default) or the vector font, sharp
/// at any resolution [design: owner 2026-11-15, the menu overhaul: "current typeface is raster
/// therefore it does look blurry"; Roboto Condensed, `crate::vector_font`; owner 2026-11-16:
/// "the vanilla font is enabled by default"]. The INI's `menu-font`; a change draws the page
/// again with it. The game's font has only its code page's letters, so where the chosen
/// language's are not among them (Russian on an English install) the menus are drawn sharp
/// whatever the row says ([`MenuFont::drawn_sharp`]; owner 2026-11-16: Russian read as `?`).
#[derive(Resource, Clone, Debug, Default)]
pub struct MenuFont {
    /// The vector font; false (the default): the game's own.
    pub sharp: bool,
}

impl MenuFont {
    /// Whether the menus are drawn in the vector font: the row says Sharp, or the game's
    /// font and its fallbacks cannot write the chosen language ([`language_fits_raster`]).
    pub fn drawn_sharp(&self) -> bool {
        self.sharp || !language_fits_raster()
    }

    /// The vector font's asset, the one every screen draws with (`crate::vector_font::FONT_HANDLE`).
    pub fn handle(&mut self, fonts: &mut Assets<bevy::text::Font>) -> Handle<bevy::text::Font> {
        crate::vector_font::ensure_font(fonts)
    }

    /// `faces` (the game's raster fonts) as the menus draw them: in the vector font where the
    /// Menu Font row says Sharp and the font reads (`Faces::sharp`); else as they are.
    pub fn faces(&mut self, faces: &Faces, fonts: Option<&mut Assets<bevy::text::Font>>) -> Faces {
        match (self.drawn_sharp(), crate::vector_font::metrics(), fonts) {
            (true, Some(m), Some(fonts)) => faces.sharp(m, self.handle(fonts)),
            _ => faces.clone(),
        }
    }

    /// The main menu's entries' face: font 7 `raster` as [`MenuFont::faces`] draws the titles.
    pub fn title(&mut self, raster: &Face, fonts: Option<&mut Assets<bevy::text::Font>>) -> Face {
        let faces = Faces { entry: raster.clone(), title: raster.clone(), small: raster.clone() };
        self.faces(&faces, fonts).title
    }
}

/// Whether the raster fonts and the active CJK fallback can render the language's name.
pub fn language_fits_raster() -> bool {
    let id = fnv_util::words::language();
    fnv_util::words::languages().into_iter().find(|(i, _)| *i == id).is_none_or(|(_, name)| {
        language_name_fits_raster(name, fnv_util::text::code_page(), crate::cjk_font::enabled())
    })
}

fn language_name_fits_raster(name: &str, page: fnv_util::text::CodePage, cjk: bool) -> bool {
    name.chars().all(|ch| page.code_of(ch).is_some() || (cjk && fnv_font::is_cjk(ch)))
}

/// The menus' letters may have changed (the Menu Font row, the language): the pause menu's
/// look is made again and its page drawn again.
pub fn letters_changed(w: &mut World) {
    w.remove_resource::<PauseLook>();
    if let Some(mut v) = w.get_resource_mut::<PauseView>() {
        v.drawn = None;
    }
}

/// The Menu Font row's choices, Original first (the default).
const MENU_FONTS: [&str; 2] = ["Original", "Sharp"];

/// Settings menu UI scale key in `[Settings]` (7-choice list: 80%..=200%, default 100%).
pub const SETTINGS_MENU_SCALE_KEY: &str = "settings-menu-scale-v1";
#[cfg(any(target_os = "android", test))]
const SETTINGS_MENU_SCALES: [f32; 7] = [0.8, 1.0, 1.2, 1.4, 1.6, 1.8, 2.0];

/// Independent UI scale for the pause Settings page, taking effect immediately.
/// Defaults to `1.0` (100%, identical to desktop proportions).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SettingsMenuScale(f32);

impl Default for SettingsMenuScale {
    fn default() -> Self {
        Self(1.0)
    }
}

impl SettingsMenuScale {
    pub fn scale(self) -> f32 {
        if self.0.is_finite() { self.0.clamp(0.8, 2.0) } else { 1.0 }
    }
}

#[cfg(any(target_os = "android", test))]
fn settings_menu_scale_names() -> Vec<String> {
    SETTINGS_MENU_SCALES.iter().map(|s| format!("{:.0}%", s * 100.0)).collect()
}

#[cfg(target_os = "android")]
fn settings_menu_scale_chosen(w: &World) -> String {
    let scale = w.get_resource::<SettingsMenuScale>().map_or(1.0, |s| s.scale());
    settings_menu_scale_names()[crate::settings::nearest(&SETTINGS_MENU_SCALES, scale)].clone()
}

#[cfg(any(target_os = "android", test))]
fn take_settings_menu_scale(w: &mut World, text: &str) -> bool {
    let names = settings_menu_scale_names();
    let Some(i) = crate::settings::choice_of(text, &names, |v| {
        crate::settings::nearest(&SETTINGS_MENU_SCALES, v)
    }) else {
        return false;
    };
    w.get_resource_or_insert_with(SettingsMenuScale::default).0 = SETTINGS_MENU_SCALES[i];
    if let Some(mut v) = w.get_resource_mut::<PauseView>() {
        v.drawn = None;
    }
    true
}

/// The narrowest view the settings page is laid out for, in interface units: 4:3 (the
/// tests' `VIEW_WIDTHS`). A narrower view (a portrait display: 9:16 is 540 units) gets
/// the page drawn smaller over the whole view until it is this wide, rather than a list 0
/// wide beside the rail [design: #3334].
const NARROW_VIEW_W: f32 = 1280.0;

/// The window's width over its height, as `drawn_now` last read it (`f32` bits; 0: not
/// known yet).
static WINDOW_ASPECT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How much smaller than `scale` the settings page is drawn to be [`NARROW_VIEW_W`] wide in
/// a view `aspect` wide for 1 high, at the menus' scale `menu` (1: the view is wide enough
/// as it is) [design: #3334].
fn narrow_fit(aspect: f32, menu: f32, scale: f32) -> f32 {
    let s = menu * scale;
    if !(aspect > 0.0 && s > 0.0) {
        return 1.0;
    }
    // The page's width as it would be drawn: its spread frame's room at this scale.
    let wide = {
        let _units = crate::interface::units_at(s);
        960.0 * aspect * crate::interface::menu_room()
    };
    if wide >= NARROW_VIEW_W {
        1.0
    } else {
        (960.0 * aspect / (s * NARROW_VIEW_W)).min(1.0)
    }
}

/// The scopes the pause Settings page is drawn in ([`settings_units`]).
struct SettingsUnits {
    _units: Option<crate::interface::HudUnits>,
    _whole: Option<crate::interface::WholeView>,
}

/// Scope interface units for the pause Settings page: `scale` (the Android menu scale; 1
/// elsewhere), smaller still in a view narrower than [`NARROW_VIEW_W`] (then over the
/// whole view, [`crate::interface::whole_view`], #3334). At 100% in a wide enough view,
/// no scope, so desktop and default Android use the untouched `menu_scale()` units.
/// `whole`: the page with the views' columns (#7674), over the whole view too, so the room
/// its smaller scale frees is the columns' (a spread frame would keep part of it).
fn settings_units(scale: f32, whole: bool) -> SettingsUnits {
    let aspect = f32::from_bits(WINDOW_ASPECT.load(std::sync::atomic::Ordering::Relaxed));
    let fit = narrow_fit(aspect, crate::interface::menu_scale(), scale);
    let scale = scale * fit;
    SettingsUnits {
        _units: (scale != 1.0).then(|| crate::interface::units_at(crate::interface::menu_scale() * scale)),
        _whole: (fit < 1.0 || whole).then(crate::interface::whole_view),
    }
}

fn menu_font_chosen(w: &World) -> String {
    MENU_FONTS[usize::from(w.get_resource::<MenuFont>().is_some_and(|f| f.sharp))].to_string()
}

/// The Menu Font row's choice `text`: the page drawn again with its letters.
fn take_menu_font(w: &mut World, text: &str) -> bool {
    let Some(k) = MENU_FONTS.iter().position(|n| n.eq_ignore_ascii_case(text.trim())) else { return false };
    w.get_resource_or_insert_with(MenuFont::default).sharp = k == 1;
    letters_changed(w);
    true
}

/// `faces` (the game's raster fonts) as the pause menu draws them ([`MenuFont::faces`]).
fn menu_faces(world: &mut World, faces: Faces) -> Faces {
    world.init_resource::<MenuFont>();
    world.resource_scope(|world, mut menu_font: Mut<MenuFont>| {
        let out = menu_font.faces(&faces, world.get_resource_mut::<Assets<bevy::text::Font>>().as_deref_mut());
        if let (Some(e), Some(t), Some(s)) = (&out.entry.vector, &out.title.vector, &out.small.vector) {
            info!("pause menu: letters Roboto Condensed at {:.1} (titles weight {}) and {:.1} units, glow (Menu Font Sharp)", e.em, t.weight, s.em);
        }
        out
    })
}

/// What the keys have on the first page and in the quit question, and what Defaults goes
/// back to (taken when the settings page is first shown).
#[derive(Resource, Default)]
pub struct PauseView {
    code_mods: codemod_settings::Panel,
    main_selected: usize,
    confirm: Option<usize>,
    defaults: Option<Vec<f32>>,
    drawn: Option<Drawn>,
    /// The slider whose meter is being dragged (pressed and held).
    dragging: Option<RowId>,
    /// The settings page's first line shown (headings count), counted from its tab's
    /// first; on the load page, the saves' first row shown.
    scroll: usize,
    /// The settings page's window's lines ([`window_lines`]), set before the keys and the
    /// pointer are read each frame; 0 until then (taken as [`window_lines`]).
    lines: usize,
    /// What the settings page lists: a tab (or the search, the Changed list).
    scope: SettingsScope,
    /// Where the settings page's keys are: the rows or the rail.
    focus: SettingsFocus,
    /// The colours' sliders shown when last looked (the log says when that changes).
    colours_shown: Option<[bool; 2]>,
    /// The scroll bar's marker is being dragged.
    bar_dragging: bool,
    /// The chosen row the settings page's window last followed (the wheel and the scroll
    /// bar leave the window where they put it until the choice changes).
    followed: Option<RowId>,
    /// Where the settings page was left this run: what it listed (from the search: what
    /// the search came from), the chosen row and the first line; it opens there again
    /// ([`open_settings`]). Kept while the pause menu is closed.
    last: Option<(SettingsScope, Option<RowId>, usize)>,
    /// The rail's line under the pointer (boxed unfilled, bright).
    rail_hover: Option<RailItem>,
    /// "Report a bug" is under the pointer (boxed unfilled).
    report_hover: bool,
    /// The wheel's movement short of a notch.
    wheel: f32,
    /// A list's open dropdown.
    dropdown: Option<Dropdown>,
    /// The keep question's chosen answer.
    keep_selected: usize,
    /// The load page asks whether to delete the save at this row.
    delete_ask: Option<usize>,
    /// The load page's rename prompt (module notes).
    rename: Option<save_rename::RenameAsk>,
    /// The load page asks whether to load the save at this row, which a newer build or save
    /// format made, and says why (`fnv_save::SaveHeader::load_warning`; a nightly's,
    /// docs/design/nightly-channel.md §6; a newer release's or format's, #7912).
    load_ask: Option<(usize, String)>,
    /// The save page asks whether to overwrite the manual save at this index in
    /// `LoadList::saves`, and whether Yes (true) or No (false, default) is focused.
    overwrite_ask: Option<(usize, bool)>,
    /// The settings page's search: its text and what it came from.
    search: SearchState,
    /// The rows the search finds and the rows away from their default, as last worked out.
    found: Found,
    /// The Changed list's rows when last logged (the log says when they change).
    changed_logged: Option<Vec<RowId>>,
    /// The settings list's place when last logged ([`log_list_box`]).
    list_logged: Option<ListBox>,
    /// Which categories are open and the Tweaks tab's group (kept in `[UI]`,
    /// [`SettingsTabStore`]).
    folding: Folding,
    /// A slider's value being typed (issue #6632; [`TypedValue`]); `None`: none is.
    typed: Option<TypedValue>,
    /// The Settings View row's choice (#7674): its index in
    /// `settings_layout::SETTINGS_VIEW_CHOICES` (0, the default: Simple).
    view_mode: usize,
    /// The Advanced view is shown (#7674): set by the row's choice as the page first opens
    /// (and when the row changes), then kept as the player leaves it, as the tab is; the
    /// View button (top right) and F2 switch it. Not shown: the Simple view, the single list.
    advanced_view: bool,
    /// The row's choice has set [`PauseView::advanced_view`] this run.
    view_seeded: bool,
    /// The settings list's columns as last laid out (0 until then: one) (#7674).
    cols: usize,
    /// The first line shown as last settled on a column's start (#7674).
    settled: usize,
}

/// A slider's value being typed into its row (issue #6632) [design]: Enter on a slider's row
/// with the keyboard, or a click on its number, puts the keys in its number; what is typed
/// replaces it, Backspace takes the last character off, Enter (or a click anywhere) takes
/// the value, held to the slider's range and steps (`crate::settings::typed_slider`, the
/// Controls tab's sensitivities by [`typed_sensitivity`]), Esc leaves it as it was. While it
/// is open the keys are its own, as the search's are.
#[derive(Clone, Debug, PartialEq)]
struct TypedValue {
    row: RowId,
    text: String,
}

/// The most characters a typed value takes: enough for any number a slider shows.
const TYPED_MOST: usize = 12;

impl PauseView {
    /// [design, #2403] Read-only logical progress for the reports watchdog. Excludes
    /// hover, dragging and render caches; the caller hashes this without sending text.
    pub fn progress(&self) -> impl std::fmt::Debug + '_ {
        (self.main_selected, self.confirm, self.scroll, self.scope, self.focus, self.keep_selected, self.delete_ask, self.rename.as_ref().map(|r| (r.row, r.text.len())), self.load_ask.as_ref().map(|a| a.0), self.overwrite_ask, self.dropdown, &self.search.query)
    }

    /// The settings page's window's lines: as set this frame ([`PauseView::set_lines`]), else
    /// the layout's; with columns, every column's lines (#7674).
    fn lines(&self) -> usize {
        if self.lines == 0 {
            window_lines_at(row_step(self.advanced())) * self.columns()
        } else {
            self.lines
        }
    }

    /// The Advanced view is shown (#7674): the rows in columns, the rail in a row over them.
    fn advanced(&self) -> bool {
        self.advanced_view
    }

    /// The Simple view is shown (#7674): the single list beside the pause column.
    pub fn simple(&self) -> bool {
        !self.advanced()
    }

    /// The settings list's columns now: as last laid out in Advanced, one in Simple.
    fn columns(&self) -> usize {
        if self.advanced() {
            self.cols.max(1)
        } else {
            1
        }
    }

    /// The settings window's last first line over a list of `len` lines: in columns a
    /// column's start, so the last column may be part-filled and every line reachable (#7958).
    fn window_last(&self, len: usize) -> usize {
        let (lines, cols) = (self.lines(), self.columns());
        crate::settings_view::last_first(len, lines, if cols > 1 { lines / cols } else { lines })
    }

    /// The settings page's scale from the menu's (`base`): smaller in Advanced's columns.
    fn page_scale(&self, base: f32) -> f32 {
        if self.advanced() {
            base * COLUMNS_SCALE
        } else {
            base
        }
    }

    /// The window's lines from the layout, before the keys and the pointer are read; a new
    /// count is logged, and the first line shown is brought into the new window by
    /// `settings_now` (`settings_view::follow`) [design: #2377].
    fn set_lines(&mut self, settings_scale: f32) {
        let _units = settings_units(settings_scale, self.advanced());
        let cols = self.columns();
        let lines = window_lines_at(row_step(self.advanced())) * cols;
        if lines != self.lines {
            if cols > 1 {
                info!("pause menu: settings window of {} lines in {cols} columns", lines / cols);
            } else {
                info!("pause menu: settings window of {lines} lines");
            }
            self.lines = lines;
            // A drag of the scroll bar's marker was for the window before.
            self.bar_dragging = false;
        }
    }
}

/// The settings page's search (module notes) [design: #1953].
#[derive(Clone, Debug, Default, PartialEq)]
struct SearchState {
    query: String,
    /// What the page listed when the search opened: its scope, chosen row and first line
    /// (Esc goes back to it); `None`: the search is not open.
    from: Option<(SettingsScope, Option<RowId>, usize)>,
    /// What [`Found::search`] was worked out for: the query, the language's count of
    /// changes and the rows registered.
    key: Option<(String, u32, usize)>,
    /// The query last logged.
    logged: Option<String>,
}

/// What the search took this frame, in the order typed ([`collect_search_keys`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum SearchKey {
    Text(String),
    Backspace,
    /// Enter: from the text to the results.
    Enter,
    /// Esc: the search closes.
    Escape,
}

/// The search's keys of this frame, gathered in `PreUpdate` before the pause menu reads
/// its keys.
#[derive(Resource, Default, Debug)]
struct SearchKeys(Vec<SearchKey>);

/// What the pause menu aid feeds the next frame's input as real input
/// (`NVF_PLAY_TEST_PAUSE_MENU` `type:`, `backspace`, `ctrl-f`, `point:`, `press`,
/// `release`): keyboard messages, and the pointer's moves and left button.
#[derive(Resource, Default, Debug)]
struct PauseInputAid {
    keys: Vec<KeyboardInput>,
    /// The keys pressed last frame, let go this one.
    up: Vec<KeyboardInput>,
    pointer: Vec<PointerStep>,
}

/// A step of the pointer aid.
#[derive(Clone, Debug, PartialEq)]
enum PointerStep {
    /// Onto the middle of what is drawn there (the aid's word for it, and what it means).
    Point(String, PointAt),
    Press,
    Release,
}

/// What `point:<target>` names: a button by what it is, a tab, a row by its key (or a
/// Controls row's name), a choice of the open dropdown by its place.
#[derive(Clone, Debug, PartialEq)]
enum PointAt {
    Button(PauseButton),
    Tab(String),
    Row(String),
    /// A slider's number, by its row's name (issue #6632).
    Value(String),
    Choice(usize),
}

/// A list's open dropdown: its row (a list row's index, or [`GROUP_LIST`]: [`list_row_id`]),
/// the choice the keys are on and the first shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Dropdown {
    row: usize,
    at: usize,
    first: usize,
}

/// Everything the page drawn shows: drawn again when it changes.
#[derive(Clone, PartialEq, Debug, Default)]
struct Drawn {
    page: Page,
    code_mods: Option<(codemod_settings::Panel, Vec<codemod_settings::Row>)>,
    /// The settings page's lines, what it lists, where its keys are, its rail.
    entries: Vec<ViewEntry>,
    scope: SettingsScope,
    focus: SettingsFocus,
    rail: Vec<RailItem>,
    /// The rail's line under the pointer.
    rail_hover: Option<RailItem>,
    /// The Controls tab's control waiting for its new key or button.
    listening: Option<crate::bindings::Control>,
    main_selected: usize,
    confirm: Option<usize>,
    /// Every row's state (`Setting::value`).
    states: Vec<f32>,
    /// Explanations replacing disabled rows' saved values.
    disabled: Vec<Option<&'static str>>,
    /// The words a row's note gives now in place of its own (`crate::settings::set_note_now`).
    notes: Vec<Option<String>>,
    status: String,
    /// The status line and bar while Continue waits for graphics pipelines (#6638).
    resume: Option<ResumeLine>,
    /// The column's labels and whether each can be taken.
    column: Vec<(std::borrow::Cow<'static, str>, bool)>,
    /// Under the main menu (its entries make the column; no pause screen).
    under_main: bool,
    /// The Mods page shows a mod's own window with its own Back (MCM's): ours is not
    /// drawn over it (`crate::tiles::mods::ModsPage::mcm_open`) [design].
    mod_window: bool,
    /// A `StartMenu` mod overlay has taken over Pause on `Page::Main`
    /// (`crate::tiles::mods::pause_overlay_active`): hide the native Pause right
    /// column, report link, and version while the overlay is open [design].
    pause_overlay: bool,
    /// The settings page's Advanced view (#7674): the rows in [`Drawn::cols`] columns, the
    /// rail in a row over them, the pause column in its place.
    advanced: bool,
    cols: usize,
    /// The load page's thumbnail: the row it is of and whether there is one.
    thumb: Option<(usize, bool)>,
    load_codemod_warnings: Vec<String>,
    /// The Controls tab's values, in `GAME_CONTROLS`' order, on the device in use.
    controls: Vec<String>,
    /// Why each control's row is greyed now, in `GAME_CONTROLS`' order
    /// (`crate::stance::binding_greyed`: Sprint with its switch off).
    controls_greyed: Vec<Option<&'static str>>,
    /// The controller bindings' overlap warning for each control, in `GAME_CONTROLS`' order
    /// (`crate::bindings::overlap_note`), with a controller.
    controls_warn: Vec<Option<String>>,
    /// The controller gesture a waiting row has so far ("Hold X", "LB + A";
    /// `crate::pad::capture`).
    capture: Option<String>,
    /// The Hold time, Double-tap window and Combo window, seconds.
    hold_time: f32,
    double_tap: f32,
    combo_window: f32,
    /// The device in use: its name, and whether it is a controller.
    device: (&'static str, bool),
    automatic_input: bool,
    /// The controller rumbles.
    rumble: bool,
    /// The vertical look is inverted.
    invert_y: bool,
    /// The device in use's look sensitivity, a multiple of the game's.
    sensitivity: f32,
    /// The device in use's Vertical Sensitivity, a multiple of its horizontal look.
    vertical: f32,
    /// Whether Pixel Velocity Match (Monitor Distance 0%) is on for the device in use.
    aim_pixel_velocity: bool,
    /// The device in use's Aim Sensitivity, a multiple of its unzoomed look.
    aim: f32,
    /// The settings page's (or the load page's) first row shown ([`PauseView::scroll`]).
    scroll: usize,
    /// The settings page's window's lines ([`PauseView::lines`]).
    lines: usize,
    /// Touch enhancements active on the desktop settings layout (Android / touch fixtures).
    touch: bool,
    /// Settings menu UI scale as `f32::to_bits()` (1.0 = exact desktop).
    settings_scale: u32,
    /// The list rows: each one's row, choices and chosen one.
    lists: Vec<(usize, Vec<String>, String)>,
    /// The list rows that show their choices by other words or hold some out of reach
    /// (`crate::settings::ChoiceLooks`; the others have none here): each one's row and its
    /// words and reasons.
    looks: Vec<(usize, ListLooks)>,
    dropdown: Option<Dropdown>,
    /// The keep question: its row's label, the seconds left and the chosen answer.
    keep: Option<(&'static str, u32, usize)>,
    /// The load page's delete question: the row it asks about.
    delete_ask: Option<usize>,
    /// The load page's rename prompt.
    rename: Option<save_rename::RenameAsk>,
    /// The load page's newer-build question: the row it asks about and the warning.
    load_ask: Option<(usize, String)>,
    /// The save page's overwrite question: the manual save index and whether Yes is focused.
    overwrite_ask: Option<(usize, bool)>,
    /// The next numbered slot name shown on the save page's "New Save" row.
    new_save_name: Option<String>,
    /// The view's width in interface units (960 high), rounded.
    view_w: u32,
    /// The language's count of changes (`fnv_util::words::generation`): a new language
    /// draws the page again in it.
    language: u32,
    /// On the settings page (every tab): the search's text and whether the keys are in it.
    search: Option<(String, bool)>,
    /// A slider's value being typed: its row and the text so far (issue #6632).
    typed: Option<(RowId, String)>,
    /// On the search and the Changed list: the rows listed as another row, by that row,
    /// their names as the page shows them (`crate::settings_view::stands_for`).
    stand_ins: Vec<(RowId, Vec<String>)>,
    /// "Report a Bug" under the column ([`ReportEntry`]), and whether the pointer is on it.
    report: Option<bool>,
    /// Each category listed: how many rows it holds now and whether it is open.
    headings: Vec<(crate::settings_layout::Placement, usize, bool)>,
    /// The Tweaks tab's group shown (its Category row).
    group: Option<&'static str>,
}

impl Drawn {
    /// What row `id`'s number shows while a value is typed into it: the text so far and
    /// the mark after it (issue #6632); `None`: no value is typed there.
    fn typed_text(&self, id: RowId) -> Option<String> {
        self.typed.as_ref().filter(|(row, _)| *row == id).map(|(_, text)| format!("{text}{CARET}"))
    }

    fn scale(&self) -> f32 {
        if self.settings_scale == 0 { 1.0 } else { f32::from_bits(self.settings_scale) }
    }

    /// Why Controls row `c` is greyed (Sprint's binding with its switch off, or Aim Sensitivity
    /// while Pixel Velocity Match is on); `None`: it is not.
    fn control_greyed(&self, c: ControlRow) -> Option<&'static str> {
        match c {
            ControlRow::AimSensitivity(_) if self.aim_pixel_velocity => Some(AIM_PIXEL_VELOCITY_GREYED),
            ControlRow::Binding(k, _) => {
                let at = crate::bindings::GAME_CONTROLS.iter().position(|(x, _, _)| *x == k)?;
                self.controls_greyed.get(at).copied().flatten()
            }
            _ => None,
        }
    }

    /// Controller row `c`'s overlap warning; `None`: it has none.
    fn control_warn(&self, c: ControlRow) -> Option<&str> {
        let ControlRow::Binding(k, crate::bindings::InputDevice::Controller) = c else { return None };
        let at = crate::bindings::GAME_CONTROLS.iter().position(|(x, _, _)| *x == k)?;
        self.controls_warn.get(at).and_then(|w| w.as_deref())
    }

    /// Category `p`'s rows shown and whether it is open (unknown: none, open).
    fn heading(&self, p: crate::settings_layout::Placement) -> (usize, bool) {
        self.headings.iter().find(|h| h.0 == p).map_or((0, true), |h| (h.1, h.2))
    }

    /// List row `i`'s choices and chosen one.
    fn list(&self, i: usize) -> Option<(&[String], &str)> {
        self.lists.iter().find(|l| l.0 == i).map(|l| (l.1.as_slice(), l.2.as_str()))
    }

    fn looks(&self, i: usize) -> Option<&ListLooks> {
        self.looks.iter().find(|l| l.0 == i).map(|l| &l.1)
    }

    /// The words shown for choice `k` (named `name`) of list row `i`.
    fn choice_words<'a>(&'a self, i: usize, k: usize, name: &'a str) -> &'a str {
        self.looks(i).and_then(|l| l.labels.get(k)).map_or(name, String::as_str)
    }

    /// Why choice `k` of list row `i` cannot be taken now; `None`: it can.
    fn choice_reason(&self, i: usize, k: usize) -> Option<&str> {
        self.looks(i)?.reasons.get(k)?.as_deref()
    }

    /// List row `i`'s chosen one as shown: its words (`chosen`, its name, without any) and
    /// whether it is out of reach now (a stored request it cannot meet).
    fn chosen_words<'a>(&'a self, i: usize, chosen: &'a str) -> (&'a str, bool) {
        self.looks(i).map_or((chosen, false), |l| (l.chosen.0.as_str(), l.chosen.1.is_some()))
    }
}

/// A list row's choices as the page shows them (`crate::settings::ChoiceLooks`), in the
/// order of its names.
#[derive(Clone, PartialEq, Debug, Default)]
struct ListLooks {
    labels: Vec<String>,
    /// Why each cannot be taken now; `None`: it can.
    reasons: Vec<Option<String>>,
    /// The chosen one's words and reason (it may be out of reach: loaded from the INI).
    chosen: (String, Option<String>),
}

impl Drawn {
    /// The column's entry that stands for the page.
    fn page_entry(&self) -> usize {
        let find = |label: &str| self.column.iter().position(|(l, _)| l.starts_with(label)).unwrap_or(0);
        match self.page {
            Page::Main if self.confirm.is_some() => find("Quit"),
            Page::Main => self.main_selected,
            Page::Settings { .. } => find("Settings"),
            Page::Save { .. } => find("Save"),
            Page::Load { .. } => find("Load"),
            Page::Mods => find(MODS_LABEL),
        }
    }
}

/// A list's window: the rows shown at once and each one's height.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Window {
    shown: usize,
    row: f32,
}

/// How many lines the settings page's window shows at once (headings count): as many as fit
/// between the rows' top and a note of [`NOTE_LINES`] lines over [`note_bottom`], at least
/// one; 11 with today's layout [design: #2377, the menu overhaul; observed: `pause menu: inspect: window 11 lines` at 1280x720, 2026-11-22, #3375]. Worked out here only and carried as a value
/// ([`PauseView::lines`], [`Drawn::lines`]) to everything that draws, scrolls or points at
/// the window, so a later layout can make it depend on the view.
#[cfg(test)]
fn window_lines() -> usize {
    window_lines_at(OPTION_ROW)
}

/// [`window_lines`] for rows `step` apart: the Advanced view's ([`row_step`]).
fn window_lines_at(step: f32) -> usize {
    let room = note_bottom() - OPTIONS_TOP - NOTE_GAP - NOTE_LINES as f32 * NOTE_STEP - LINKS_GAP - ITEM;
    // The last row needs only its own height, not the gap after it.
    (((room + step - OPTION_ROW) / step).floor().max(1.0)) as usize
}

/// The room between the Advanced view's rows, so its columns read less busy [design: owner
/// 2026-12-14, "on the advanced can we add more spacing between rows"].
const ADVANCED_ROW_GAP: f32 = 14.0;

/// How far apart the settings page's lines are: [`OPTION_ROW`], with [`ADVANCED_ROW_GAP`]
/// in the Advanced view.
fn row_step(advanced: bool) -> f32 {
    if advanced { OPTION_ROW + ADVANCED_ROW_GAP } else { OPTION_ROW }
}

/// The settings page's (and the Controls tab's) window of `lines` rows.
#[cfg(test)]
fn settings_window(lines: usize) -> Window {
    settings_window_in(lines, 1, OPTION_ROW)
}

/// The window of `lines` lines `step` apart in `cols` columns (#7674): its scroll bar as
/// tall as a column.
fn settings_window_in(lines: usize, cols: usize, step: f32) -> Window {
    Window { shown: lines.max(1), row: step / cols.max(1) as f32 }
}
/// The load page's window of saves.
const LOAD_WINDOW: Window = Window { shown: LOAD_ROWS, row: ITEM };

impl Window {
    /// The height of the scroll bar's track, between its arrows.
    fn track(self) -> f32 {
        self.shown as f32 * self.row - 2.0 * BAR_ARROW
    }

    /// The scroll bar's marker for a list of `rows` from `first`: its top in the track
    /// and its height, or `None` when all the rows fit. A track shorter than the marker's
    /// least height (a window of a line or two) is filled by the marker, which then stays
    /// at the top.
    fn marker(self, rows: usize, first: usize) -> Option<(f32, f32)> {
        let last = rows.checked_sub(self.shown).filter(|l| *l > 0)?;
        let track = self.track().max(0.0);
        let h = (track * self.shown as f32 / rows as f32).max(BAR_MARKER_MIN.min(track)).min(track);
        let travel = track - h;
        Some((if travel > 0.0 { first.min(last) as f32 / last as f32 * travel } else { 0.0 }, h))
    }

    /// The first row shown with the marker's middle at `y` down the track (0 its top, 1
    /// its bottom); with no room for the marker to move, `y` as a part of the list.
    #[cfg(test)]
    fn first_at(self, rows: usize, y: f32) -> usize {
        self.first_at_upto(rows, y, rows.saturating_sub(self.shown))
    }

    /// [`Window::first_at`] onto `0..=last`: the list's own last first row, which in columns
    /// is [`sv::last_first`], past `rows - shown` (#8312, peer review on #8315).
    fn first_at_upto(self, rows: usize, y: f32, last: usize) -> usize {
        let Some((_, h)) = self.marker(rows, 0) else { return 0 };
        let track = self.track().max(0.0);
        let travel = track - h;
        let at = if travel > 0.0 { (y * track - h / 2.0) / travel } else { y };
        ((at.clamp(0.0, 1.0) * last as f32).round() as usize).min(last)
    }

    /// Row `i` of a list shown from `first` is in the window (a row the pointer can take).
    fn holds(self, first: usize, i: usize) -> bool {
        (first..first + self.shown).contains(&i)
    }
}

/// The Settings View row's choice now (#7674).
fn settings_view_chosen(w: &World) -> String {
    let k = w.get_resource::<PauseView>().map_or(0, |v| v.view_mode);
    crate::settings_layout::SETTINGS_VIEW_CHOICES[k.min(crate::settings_layout::SETTINGS_VIEW_CHOICES.len() - 1)].to_string()
}

/// Take the Settings View row's choice `text` (#7674): the view the page opens in.
fn take_settings_view(w: &mut World, text: &str) -> bool {
    let Some(k) = crate::settings_layout::SETTINGS_VIEW_CHOICES.iter().position(|n| n.eq_ignore_ascii_case(text.trim())) else { return false };
    let mut v = w.get_resource_or_insert_with(PauseView::default);
    if v.view_mode != k {
        // A new choice: the next visit opens in the view it says.
        v.view_seeded = false;
    }
    v.view_mode = k;
    v.lines = 0;
    v.drawn = None;
    true
}

pub struct PausePlugin;

impl Plugin for PausePlugin {
    fn build(&self, app: &mut App) {
        let mut aid = match std::env::var("NVF_PLAY_TEST_PAUSE") {
            Ok(v) => parse_pause_aid(&v).unwrap_or_else(|e| {
                warn!("NVF_PLAY_TEST_PAUSE: {e}");
                PauseAid::default()
            }),
            Err(_) => PauseAid::default(),
        };
        if let Ok(v) = std::env::var("NVF_PLAY_TEST_SETTINGS") {
            match parse_settings_aid(&v) {
                Ok(s) => aid.switches = s,
                Err(e) => warn!("NVF_PLAY_TEST_SETTINGS: {e}"),
            }
        }
        if let Ok(v) = std::env::var("NVF_PLAY_TEST_PAUSE_MENU") {
            match parse_settings_aid(&v) {
                Ok(s) => aid.actions = s,
                Err(e) => warn!("NVF_PLAY_TEST_PAUSE_MENU: {e}"),
            }
        }
        add_choice_list(
            app,
            Setting {
                key: "menu-font",
                group: "Interface",
                label: "Menu font",
                note: "Menus, HUD and minigames, not the Pip-Boy or terminals. Original: the game's font (Sharp for a language it lacks). Sharp: Roboto Condensed, vector lines.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            crate::settings::ChoiceList { names: |_| MENU_FONTS.iter().map(|n| (*n).to_string()).collect(), chosen: menu_font_chosen, pick: take_menu_font, save: menu_font_chosen, load: take_menu_font, ask_keep: false },
        );
        // Box Background and Subtitle Position, under Menu Font (`crate::interface::box_rows`).
        crate::interface::box_rows(app, "Interface");
        // The settings page's Simple and Advanced views (#7674).
        add_choice_list(
            app,
            Setting {
                key: crate::settings_layout::SETTINGS_VIEW_KEY,
                group: "Interface",
                label: "Settings view",
                note: SETTINGS_VIEW_NOTE,
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            crate::settings::ChoiceList {
                names: |_| crate::settings_layout::SETTINGS_VIEW_CHOICES.iter().map(|n| (*n).to_string()).collect(),
                chosen: settings_view_chosen,
                pick: take_settings_view,
                save: settings_view_chosen,
                load: take_settings_view,
                ask_keep: false,
            },
        );
        app.init_resource::<MenuFont>();
        app.init_resource::<SettingsMenuScale>();
        #[cfg(target_os = "android")]
        add_choice_list(
            app,
            Setting {
                key: SETTINGS_MENU_SCALE_KEY,
                group: "Display",
                label: "Settings menu UI scale",
                note: "Size of the pause settings menu, independent of Menu scale. Takes effect immediately.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            crate::settings::ChoiceList {
                names: |_| settings_menu_scale_names(),
                chosen: settings_menu_scale_chosen,
                pick: take_settings_menu_scale,
                save: settings_menu_scale_chosen,
                load: take_settings_menu_scale,
                ask_keep: false,
            },
        );
        // The vector letters' glow, set from their laid-out size (`crate::interface::GLOW_RINGS`);
        // the highlight boxes drawn under what they box.
        app.add_systems(PostUpdate, crate::interface::glow_offsets.after(bevy::ui::UiSystems::Layout));
        // The HUD, the other menus and the minigames follow the row too
        // (`crate::vector_font::screen_face`); a faded vector line's glow fades with it.
        app.add_systems(PreUpdate, crate::vector_font::follow_menu_font);
        app.add_systems(PreUpdate, crate::interface::follow_view);
        app.add_systems(PostUpdate, crate::interface::glow_follows_ink.before(bevy::ui::UiSystems::Layout));
        app.add_systems(PostUpdate, crate::vector_font::follow_sharp_texts.before(bevy::ui::UiSystems::Prepare));
        app.add_observer(draw_boxed);
        let native_mcm_cfg = mods_native::NativeMcmConfig::for_run(crate::test_aid::Unattended::from_env().0);
        if !app.world().contains_resource::<mods_native::NativeMcmConfig>() {
            app.insert_resource(native_mcm_cfg);
        }
        app.init_resource::<Paused>()
            .init_resource::<PageRequest>()
            .init_resource::<Page>()
            .init_resource::<LoadList>()
            .init_resource::<PauseStatus>()
            .init_resource::<PauseView>()
            .init_resource::<Listening>()
            .init_resource::<SettingsLayout>()
            .init_resource::<SearchKeys>()
            .init_resource::<SettingsTabStore>()
            .init_resource::<crate::settings_view::HiddenRows>()
            .add_systems(Startup, read_settings_tab)
            .init_resource::<PauseInputAid>()
            .init_resource::<crate::bindings::KeyboardCapture>()
            .init_resource::<crate::bindings::OverlayCapture>()
            .init_resource::<FormOver>()
            .init_resource::<FormTextInput>()
            .init_resource::<ReportEntry>()
            .init_resource::<ModsEntry>()
            .init_resource::<mods_native::LegacyModsAvailable>()
            .init_resource::<mods_native::NativeMcmState>()
            .init_resource::<crate::tiles::mods::ModsPage>()
            .add_systems(
                Update,
                (
                    mods_native::sync_native_mcm
                        .after(crate::tiles::TilesWriteSet)
                        .after(PlaySet::Scripts)
                        .before(PlaySet::Ui),
                    mods_native::native_mods_input_system
                        .after(mods_native::sync_native_mcm)
                        .before(PlaySet::Ui)
                        .before(choose),
                    mods_native::draw_native_mods_overlay
                        .after(mods_native::native_mods_input_system)
                        .in_set(PlaySet::Ui),
                ),
            )
            .add_message::<MainMenuRequest>()
            .init_resource::<MenuPause>()
            .init_resource::<OverPipBoy>()
            .init_resource::<crate::coop_hold::CoopHold>()
            .init_resource::<PlayClock>()
            .init_resource::<crate::graphics_resume::GraphicsResume>()
            .insert_resource(aid)
            .add_systems(Update, tick_play_clock.before(PlaySet::Input))
            // The aid's keys go in as the window's would, before Bevy reads them; the search's
            // text is taken after (and after the controller's menu keys), before the game's
            // input reads the keys; the aid's pointer before the UI looks under it.
            .add_systems(PreUpdate, type_aid.before(bevy::input::InputSystems))
            .add_systems(PreUpdate, collect_search_keys.in_set(CaptureText).after(bevy::input::InputSystems).after(crate::pad::menu_keys))
            .add_systems(PreUpdate, pointer_aid.after(bevy::input::InputSystems).before(bevy::ui::UiSystems::Focus))
            .add_systems(Update, freeze_picture.after(PlaySet::Ui).before(PlaySet::Sync))
            .add_systems(
                Update,
                // Esc pauses a conversation too; resuming goes back to it (`crate::dialogue`).
                // Over a conversation, a barter menu takes Esc for itself (`crate::menu`).
                // In the Pip-Boy, full or live, Esc pauses over it ([`OverPipBoy`]); after the
                // pause menu's keys, so the Esc that opens it is not also its Back.
                (
                    open.run_if(
                        in_state(PlayState::Playing)
                            .or_else(in_state(PlayState::Dialogue))
                            .and_then(crate::menu::no_menu)
                            .or_else(crate::pipboy::esc_pauses.and_then(crate::pipboy::takes_keys)),
                    )
                    .after(choose),
                    (crate::settings_view::update_hidden_rows, choose.run_if(no_form), finish_resume, show_status, draw).chain().run_if(in_state(PlayState::Menu)),
                )
                    .in_set(PlaySet::Ui),
            )
            // After the menus' close, which keeps the live Pip-Boy going back to the game.
            .add_systems(OnExit(PlayState::Menu), close.after(crate::menu::close_menu));
        restart_prompt::add(app);
        left_out_notice::add(app);
        add_setting(
            app,
            Setting {
                key: "menu-pause",
                group: GROUP_MENUS,
                label: "Freeze the picture in dialogue and menus",
                note: "On: animations, wind, water and sky stand still in conversations, the inventory and other menus, as in the original. Off: only game logic waits.",
                switches: "--menu-pause",
                get: |w| *w.resource::<MenuPause>() == MenuPause::Original,
                set: |w, on| *w.resource_mut::<MenuPause>() = if on { MenuPause::Original } else { MenuPause::Living },
                slider: None,
            },
        );
    }
}

/// Use the real pause presenter with authored fonts and mobile layout in wrapper fixtures.
#[cfg(feature = "test-fixtures")]
pub fn use_touch_fixture(app: &mut App, tab: &'static str) {
    app.insert_resource(PauseLook::plain());
    app.insert_resource(SettingsTouch::enabled_fixture());
    app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::Tab(tab);
}

#[cfg(feature = "test-fixtures")]
pub fn fixture_row(world: &mut World, row: RowId) -> (Entity, Rect) {
    let density = world.query_filtered::<&bevy::window::Window, With<bevy::window::PrimaryWindow>>()
        .single(world).unwrap().scale_factor();
    let (entity, _, node, transform) = world.query::<(Entity, &PauseButton, &ComputedNode, &UiGlobalTransform)>()
        .iter(world).find(|(_, button, _, _)| **button == PauseButton::Row(row)).expect("painted settings row");
    (entity, Rect::from_center_size(transform.translation / density, node.size() / density))
}


fn full() -> Node {
    Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }
}

/// A node `width` wide whose right edge is `right` from the view's.
fn from_right(right: f32, top: f32, width: f32, height: f32) -> Node {
    Node { position_type: PositionType::Absolute, right: u(right), top: u(top), width: u(width), height: u(height), ..default() }
}

/// A node whose left edge is `left` from the view's middle.
fn from_middle(left: f32, top: f32, width: f32, height: f32) -> Node {
    Node { position_type: PositionType::Absolute, left: Val::Percent(50.0), margin: UiRect::left(u(left)), top: u(top), width: u(width), height: u(height), ..default() }
}

/// Back at the bottom right with its hint, as Delete has its own: "Back  Esc)", with a
/// controller "Back  B)" [observed, issue #1893: the original's Settings pages show
/// "Back" with the controller's B; the keyboard's key in the same place: design].
/// Defaults keeps no hint: the original's is Y, which here puts the keys on the rail
/// (#1953), not a press of Defaults.
fn back_label() -> String {
    back_label_as(crate::pad::labels())
}

/// [`back_label`] with the labels `l`: with the keyboard "Back" alone [design: owner
/// 2026-11-15, third test: "Remove the Esc, leave only Back"].
fn back_label_as(l: crate::pad::Labels) -> String {
    match l {
        crate::pad::Labels::Keys => tr("Back").to_string(),
        _ => format!("{}  {}", tr("Back"), crate::pad::hint_as(&[KeyCode::Escape], crate::pad::PAUSE_AT, l)),
    }
}

/// A right-aligned list entry: the whole row takes the pointer, the box round it when
/// `boxed`.
#[allow(clippy::too_many_arguments)]
fn right_entry(p: &mut ChildSpawnerCommands, face: &Face, label: &str, node: Node, width: f32, shade: Shade, boxed_on: bool, b: PauseButton, glyphs: &crate::pad::PadGlyphs) {
    let look = if boxed_on { BoxLook::Filled } else { BoxLook::None };
    right_entry_look(p, face, label, node, width, shade, look, b, glyphs);
}

/// How an entry is boxed: not, the highlight box filled (the keys' choice), or its line
/// alone (under the pointer) [design: #1953; as the screen menu's page names,
/// docs/design/screen-menu.md §3.1].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoxLook {
    None,
    Filled,
    Outline,
}

/// [`right_entry`] with its box's look.
#[allow(clippy::too_many_arguments)]
fn right_entry_look(p: &mut ChildSpawnerCommands, face: &Face, label: &str, node: Node, width: f32, shade: Shade, look: BoxLook, b: PauseButton, glyphs: &crate::pad::PadGlyphs) {
    let w = crate::pad::hint_width(face, label, glyphs);
    // The box hugs the words with the same room each side, right-aligned as the words are
    // [design: owner 2026-11-15, "the selection/hover box alignment does not look correct"],
    // and only the box takes the pointer, not the rest of the line [design: owner 2026-11-16,
    // "make the activation boxes the same size as the menu hover boxes"].
    let pad = ENTRY_BOX_PAD;
    let bw = (w + 2.0 * pad).min(width);
    p.spawn((node, Pickable::IGNORE)).with_children(|t| {
        t.spawn((Button, b, at(width - bw, 0.0, bw, ITEM))).with_children(|bt| {
            if look != BoxLook::None {
                let (line, fill) = highlight_colors();
                let fill = if look == BoxLook::Outline { Color::NONE } else { fill };
                bt.spawn((crate::menu_shapes::filling(), Pickable::IGNORE)).with_children(|c| crate::menu_shapes::framed(c, line, fill, LINE));
            }
            crate::pad::set_hint(bt, face, label, bw - w - pad, crate::start_menu::entry_base(face), color(shade), glyphs);
        });
    });
}

/// The room each side of an entry's words inside its box.
const ENTRY_BOX_PAD: f32 = 12.0;

/// A node with the highlight box round it when `on` ([`Boxed`], [`draw_boxed`]): the box and
/// its glow are drawn under the node's children and take no room, so the children stay where
/// they are either way [design: owner 2026-11-15, third test: a chosen row's border moved
/// its list box and words 2 units, "the dropdown menu is not really well aligned"].
fn boxed(node: Node, on: bool) -> (Node, Boxed) {
    (node, Boxed(on))
}

/// Whether a node has the highlight box ([`boxed`]).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
struct Boxed(bool);

/// The highlight box (with its glow, `crate::menu_shapes::framed`) of a [`Boxed`] node that
/// has it, put under its children the moment the node is made (an observer: drawn with the
/// page, so a page drawn again never shows a frame without it) [design: owner 2026-11-15, the
/// fourth build: "the menu selection box flickers"].
fn draw_boxed(add: On<Add<Boxed>>, boxed: Query<&Boxed>, mut commands: Commands) {
    if !boxed.get(add.entity).is_ok_and(|b| b.0) {
        return;
    }
    let (line, fill) = highlight_colors();
    let frame = commands.spawn((crate::menu_shapes::filling(), Pickable::IGNORE)).with_children(|c| crate::menu_shapes::framed(c, line, fill, LINE)).id();
    commands.entity(add.entity).insert_children(0, &[frame]);
}

/// The darkened band behind a page's list.
fn band(root: &mut ChildSpawnerCommands, look: &PauseLook, node: Node) {
    // Under it a sheet of black, so the list reads over a bright main menu screen too; its
    // sides fade out over [`BAND_FEATHER`] instead of ending in a hard edge [design: owner
    // 2026-11-15, the menu overhaul: "the black overlay behind the menu has hard edges"].
    let mut sheet = node.clone();
    // Placed from the view's middle (the settings page) or from its right (the load page):
    // each widened by the fade both ways [design: owner 2026-11-15, the fifth build: the load
    // page's band had hard sides].
    let widened = match (sheet.width, sheet.margin.left, sheet.right, u(BAND_FEATHER)) {
        (Val::Vh(w), Val::Vh(m), _, Val::Vh(f)) => {
            sheet.margin.left = Val::Vh(m - f);
            Some((w, f))
        }
        (Val::Vh(w), _, Val::Vh(r), Val::Vh(f)) => {
            sheet.right = Val::Vh(r - f);
            Some((w, f))
        }
        _ => None,
    };
    if let Some((w, f)) = widened {
        sheet.width = Val::Vh(w + 2.0 * f);
        let edge = 100.0 * f / (w + 2.0 * f);
        let black = Color::BLACK.with_alpha(BAND_SHEET);
        let stops = vec![
            bevy::ui::ColorStop::percent(Color::BLACK.with_alpha(0.0), 0.0),
            bevy::ui::ColorStop::percent(black, edge),
            bevy::ui::ColorStop::percent(black, 100.0 - edge),
            bevy::ui::ColorStop::percent(Color::BLACK.with_alpha(0.0), 100.0),
        ];
        root.spawn((sheet, bevy::ui::BackgroundGradient(vec![bevy::ui::LinearGradient::to_right(stops).into()])));
    } else {
        root.spawn((sheet, BackgroundColor(Color::BLACK.with_alpha(BAND_SHEET))));
    }
    match &look.band {
        Some(b) => {
            root.spawn((node, ImageNode { color: Color::WHITE.with_alpha(BAND_ALPHA), image_mode: NodeImageMode::Stretch, ..ImageNode::new(b.clone()) }));
        }
        None => {
            root.spawn((node, BackgroundColor(Color::BLACK.with_alpha(BAND_ALPHA * 0.6))));
        }
    }
}

/// Draw the page `d` (the one before it is gone already).
fn spawn_page(commands: &mut Commands, d: &Drawn, look: &PauseLook, settings: &[Setting], list: &LoadList, glyphs: &crate::pad::PadGlyphs) {
    if d.under_main && d.page == Page::Main {
        return;
    }
    let f = &look.faces;
    let _units = matches!(d.page, Page::Settings { .. }).then(|| settings_units(d.scale(), d.advanced));
    // The settings list's place, clear of the categories.
    let (lb, _) = list_box(d, f);
    commands.spawn((PauseRoot, full(), GlobalZIndex(110))).with_children(|root| {
        // The pause screen over the held world.
        if !d.under_main {
            root.spawn((full(), BackgroundColor(Color::BLACK.with_alpha(WORLD_SHADE))));
            if let Some(s) = &look.screen {
                // Each half drawn larger than the view's half, its cropped parts off the view.
                let width = 50.0 / (1.0 - SCREEN_CROP_SIDE);
                let height = 100.0 / (1.0 - SCREEN_CROP_TOP - SCREEN_CROP_BOTTOM);
                let half = |left: bool| Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(if left { 50.0 - width } else { 50.0 }),
                    top: Val::Percent(-SCREEN_CROP_TOP * height),
                    width: Val::Percent(width),
                    height: Val::Percent(height),
                    ..default()
                };
                let img = |flip: bool| ImageNode { color: screen_tint(Color::WHITE).with_alpha(SCREEN_ALPHA), flip_x: flip, image_mode: NodeImageMode::Stretch, ..ImageNode::new(s.clone()) };
                root.spawn((half(true), img(false)));
                root.spawn((half(false), img(true)));
            } else {
                root.spawn((full(), BackgroundColor(screen_tint(Color::srgb(0.30, 0.24, 0.14)).with_alpha(SCREEN_ALPHA))));
            }
        }
        // The page at the UI scale, in the middle of the view (`crate::interface::menu_frame`,
        // #1631); the sheet and the screen above keep to the view.
        crate::interface::in_spread_frame(root, crate::interface::MIDDLE, |root| {
            // The band behind a page's list, from the view's top to its bottom.
            let tall = |n: Node| crate::interface::over_spread_view(n, crate::interface::MIDDLE, false);
            match d.page {
                Page::Settings { .. } => {
                    let (band_left, band_w) = lb.band();
                    band(root, look, tall(Node { top: u(0.0), height: Val::Percent(100.0), ..from_middle(band_left, 0.0, band_w, 0.0) }));
                    // The dark column over the whole band, as on the load page, so the two
                    // pages' backgrounds match [design: owner 2026-11-15, the fifth build].
                    soft_column(root, tall(Node { top: u(0.0), height: Val::Percent(100.0), ..from_middle(band_left, 0.0, band_w, 0.0) }), LIST_SHADE);
                }
                // The band as far past the list's right side as past its left, the soft column
                // over it as on the settings page [design: owner 2026-11-15, the fourth build].
                Page::Save { .. } | Page::Load { .. } => {
                    let node = || tall(Node { height: Val::Percent(100.0), ..from_right(RIGHT + COLUMN - BAND_MARGIN, 0.0, LOAD_WIDTH + 2.0 * BAND_MARGIN, 0.0) });
                    band(root, look, node());
                    soft_column(root, node(), LIST_SHADE);
                }
                // The mod's page is drawn from its tiles over this one (`crate::tiles::draw`).
                Page::Main | Page::Mods => {}
            }
            // The column: the keys' list on the first page, else half bright but for the page's entry.
            let mut top = ((page_h() - d.column.len() as f32 * ITEM) / 2.0).max(12.0);
            if matches!(d.page, Page::Settings { .. }) && d.scale() > 1.0 {
                let extra = 2 + usize::from(d.report.is_some());
                let max_top = back_top() - (d.column.len() + extra + 1) as f32 * ITEM;
                top = top.min(max_top).max(20.0);
            }
            let on_column = d.page == Page::Main && d.confirm.is_none();
            let lit = d.page_entry();
            if !d.pause_overlay {
                for (i, (label, ok)) in d.column.iter().enumerate() {
                    let shade = if (on_column && *ok) || (!on_column && i == lit) { Shade::Bright } else { Shade::Dim };
                    right_entry(root, &f.title, tr_str(label), from_right(RIGHT, top + i as f32 * ITEM, COLUMN - 5.0, ITEM), COLUMN - 5.0, shade, on_column && i == d.main_selected, PauseButton::Column(i), glyphs);
                }
            }
            match d.page {
                Page::Main => {
                    if let Some(sel) = d.confirm {
                        // The question in two columns of three lines [design: owner 2026-11-15,
                        // third test]: at the left "Quit" (bold), what is lost and the
                        // question, ending left of the answers; at the right the answers, bold,
                        // each on the line of its left line; all at the titles' size.
                        let lines = [(&f.title, tr(WARNING_TITLE)), (&f.entry, tr(WARNING)), (&f.entry, tr(QUESTION))];
                        let lw = lines.iter().map(|(face, t)| face.font.width(t)).fold(0.0, f32::max);
                        let width = CONFIRM.iter().map(|c| f.title.font.width(tr(c))).fold(0.0, f32::max) + 2.0 * ENTRY_BOX_PAD;
                        // The two columns centred in the view [design: owner 2026-11-15, the
                        // fourth build: "center the quit menu also"].
                        let at = (lw + 30.0 - width) / 2.0;
                        let top = page_h() / 2.0 - 1.5 * ITEM;
                        for (i, (face, t)) in lines.into_iter().enumerate() {
                            root.spawn(from_middle(at - 30.0 - lw, top + i as f32 * ITEM, lw, ITEM)).with_children(|r| sm_text(r, face, t, 0.0, crate::start_menu::entry_base(face), color(Shade::Bright)));
                        }
                        for (i, c) in CONFIRM.iter().enumerate() {
                            root.spawn((Button, PauseButton::Confirm(i), boxed(from_middle(at, top + i as f32 * ITEM, width, ITEM), i == sel)))
                            .with_children(|t| sm_text(t, &f.title, tr(c), ENTRY_BOX_PAD, crate::start_menu::entry_base(&f.title), color(Shade::Bright)));
                        }
                    } else {
                        let mut row = d.column.len() + 3;
                        if !d.status.is_empty() {
                            root.spawn((PauseStatusText, from_right(RIGHT, top + row as f32 * ITEM + 10.0, 700.0, ITEM))).with_children(|t| {
                                let w = f.small.font.width(&d.status);
                                sm_text(t, &f.small, &d.status, 700.0 - w - 10.0, 30.0, color(Shade::Bright));
                            });
                            row += 1;
                        }
                        // Under the save's line, if there is one: what Continue waits for.
                        if let Some(line) = &d.resume {
                            let line_top = top + row as f32 * ITEM + 10.0;
                            root.spawn((PauseStatusText, from_right(RIGHT, line_top, 700.0, ITEM))).with_children(|t| {
                                let w = f.small.font.width(&line.text);
                                sm_text(t, &f.small, &line.text, 700.0 - w - 10.0, 30.0, color(Shade::Bright));
                            });
                            let (bar_w, bar_h) = RESUME_BAR;
                            root.spawn((from_right(RIGHT + 10.0, line_top + ITEM - 2.0, bar_w, bar_h), BackgroundColor(color(Shade::Dim).with_alpha(0.35)), Pickable::IGNORE)).with_children(|b| {
                                b.spawn((Node { width: Val::Percent(f32::from(line.fill)), height: Val::Percent(100.0), ..default() }, BackgroundColor(color(Shade::Bright)), Pickable::IGNORE));
                            });
                        }
                    }
                }
                Page::Settings { selected } => {
                    settings_page(root, d, look, settings, selected, lb, glyphs);
                }
                Page::Save { selected } => save_page(root, d, look, list, selected, glyphs),
                Page::Load { selected } => load_page(root, d, look, list, selected, glyphs),
                Page::Mods => {}
            }
            // Back (and Defaults) at the bottom right.
            if d.page != Page::Main && !d.mod_window {
                let on = |item| matches!(d.page, Page::Settings { .. }) && d.focus == SettingsFocus::Rail(item);
                right_entry(root, &f.title, &back_label(), from_right(RIGHT, back_top(), 200.0, ITEM), 200.0, Shade::Bright, on(RailItem::Back), PauseButton::Back, glyphs);
                if matches!(d.page, Page::Settings { .. }) && d.scope != codemod_settings::SCOPE {
                    right_entry(root, &f.title, tr("Defaults"), from_right(RIGHT, back_top() - ITEM, DEFAULTS_WIDTH, ITEM), DEFAULTS_WIDTH, Shade::Bright, on(RailItem::Defaults), PauseButton::Defaults, glyphs);
                }
            }
            // Under the column's last entry, after an empty line: "Report a Bug" (over a
            // game) and the version under it, right-aligned with the entries [design: owner
            // 2026-11-15, the menu overhaul; before it the bottom left]. A mod's own page
            // keeps the view to itself.
            if d.page != Page::Mods && !d.pause_overlay {
                let below = top + (d.column.len() + 1) as f32 * ITEM;
                if let Some(hovered) = d.report {
                    report_entry(root, f, hovered, glyphs, below);
                }
                version(root, f, below + if d.report.is_some() { ITEM } else { 0.0 });
            }
            if let Some((label, left, sel)) = d.keep {
                keep_question(root, f, label, left, sel);
            }
        });
    });
}

/// Colour `c` of the amber pause screen in the HUD's colour (#7674): the screen's picture is
/// amber, so each channel is scaled, in linear light, by the HUD colour's over amber's (at
/// most [`SCREEN_TINT_MAX`]); amber, the default, leaves it as it is.
fn screen_tint(c: Color) -> Color {
    let hud = crate::interface::hud_rgb();
    let amber = crate::interface::AMBER_RGB;
    let (h, a) = (Color::srgb_u8(hud[0], hud[1], hud[2]).to_linear(), Color::srgb_u8(amber[0], amber[1], amber[2]).to_linear());
    let k = |h: f32, a: f32| if a > 0.0 { (h / a).min(SCREEN_TINT_MAX) } else { 1.0 };
    let c = c.to_linear();
    Color::LinearRgba(LinearRgba::new(c.red * k(h.red, a.red), c.green * k(h.green, a.green), c.blue * k(h.blue, a.blue), c.alpha))
}

/// How far [`screen_tint`] brightens a channel the amber picture holds little of.
const SCREEN_TINT_MAX: f32 = 8.0;

/// The settings list's place on page `d` and its columns (#7674).
fn list_box(d: &Drawn, f: &Faces) -> (ListBox, usize) {
    if d.advanced {
        // The rail is the row over the rows (#7674): the room at the right is the pause
        // column's, in its place as in Simple [design: owner 2026-12-13, "move the main pause
        // menu options back to their original place in advanced mode"].
        ListBox::columns(d.view_w as f32, PAUSE_COLUMN_W, ADVANCED_COLUMNS)
    } else {
        (ListBox::of(d.view_w as f32, rail_width(f, &d.rail)), 1)
    }
}

/// The keep question over the page: whether to keep the choice of row `label`, the
/// seconds left, Keep and Revert.
fn keep_question(root: &mut ChildSpawnerCommands, f: &Faces, label: &str, left: u32, sel: usize) {
    // A sheet over the page that takes the pointer, so only the answers can be clicked.
    root.spawn((crate::interface::over_spread_view(full(), crate::interface::MIDDLE, true), BackgroundColor(Color::BLACK.with_alpha(0.6)), Button, GlobalZIndex(112)));
    let (w, h) = (640.0, 4.0 * ITEM + 40.0);
    let (line, _) = highlight_colors();
    // The row's name as the language writes it; English's in lower case ("Keep this resolution?").
    let row = tr_str(label);
    let row = if row == label { label.to_lowercase() } else { row.to_string() };
    let question = fnv_util::words::trf("Keep this {row}?", &[("row", &row)]);
    let count = fnv_util::words::trf("Going back in {left} s.", &[("left", &left)]);
    root.spawn((KeepLine, Text::new(format!("{question} {count}")), Node { display: Display::None, ..default() }));
    root.spawn((Node { border: UiRect::all(u(LINE)), ..from_middle(-w / 2.0, page_h() / 2.0 - h / 2.0, w, h) }, BorderColor::all(line), BackgroundColor(Color::BLACK), GlobalZIndex(113))).with_children(|b| {
        for (k, t) in [&question, &count].into_iter().enumerate() {
            let tw = f.entry.font.width(t);
            b.spawn(at(0.0, 20.0 + k as f32 * ITEM, w, ITEM)).with_children(|r| sm_text(r, &f.entry, t, (w - tw) / 2.0, BASE, color(Shade::Bright)));
        }
        let bw = 180.0;
        for (k, a) in KEEP_ANSWERS.iter().enumerate() {
            let x = w / 2.0 + if k == 0 { -bw - 20.0 } else { 20.0 };
            let a = tr(a);
            let aw = f.entry.font.width(a);
            b.spawn((Button, PauseButton::Keep(k), boxed(at(x, 20.0 + 2.0 * ITEM + 20.0, bw, ITEM), k == sel))).with_children(|r| sm_text(r, &f.entry, a, (bw - aw) / 2.0, BASE, color(Shade::Bright)));
        }
    });
}

/// The keep question's lines, kept as text too (tests read it).
#[derive(Component)]
struct KeepLine;

/// The settings page (module notes): the rail left of the column, the search's box over the
/// rows on every tab, the listed lines (headings, crumbs and rows) in a window of
/// [`Drawn::lines`] round the chosen line, the chosen line's note under them and the heading
/// links under the note.
fn settings_page(root: &mut ChildSpawnerCommands, d: &Drawn, look: &PauseLook, list: &[Setting], selected: Option<RowId>, lb: ListBox, glyphs: &crate::pad::PadGlyphs) {
    let f = &look.faces;
    view_button(root, f, d, glyphs);
    if d.advanced {
        rail_row(root, f, d, lb, glyphs);
    } else {
        rail_column(root, f, d, glyphs);
    }
    let top = OPTIONS_TOP;
    let left = lb.left;
    let entries = &d.entries;
    let lines = d.lines.max(1);
    // The window's lines in columns, each `per` lines down, filled one after the other (#7674).
    let cols = d.cols.clamp(1, lines);
    let per = (lines / cols).max(1);
    let step = row_step(d.advanced);
    if d.touch {
        root.spawn((touch::Surface::Rows, from_middle(lb.left, top, lb.width, per as f32 * step)));
    }
    if entries.is_empty() {
        root.spawn(from_middle(left, top, lb.width, OPTION_ROW)).with_children(|t| sm_text(t, &f.entry, tr(empty_words(d.scope)), 10.0, BASE, color(Shade::Dim)));
    }
    // The search's box over the rows, their whole width, on every tab [design: #1953, #6625].
    if let Some((query, typing)) = &d.search {
        // In Advanced the rail's row has the search's place: the line goes over it.
        let at = if d.advanced { RAIL_ROW_TOP - ITEM - 8.0 } else { SEARCH_TOP };
        search_line(root, f, query, *typing, left, lb.width - 10.0, at);
    }
    let first = if cols > 1 { d.scroll.min(entries.len()) } else { d.scroll.min(entries.len().saturating_sub(lines)) };
    let drawn = crate::settings_view::drawn_slots(entries, first, lines);
    scroll_bar(root, look, entries.len(), first, top, lb, settings_window_in(lines, cols, step));
    // Line `k`'s column and its top.
    let place = |k: usize| {
        let n = k - first;
        (lb.column(n / per, cols), top + (n % per) as f32 * step)
    };
    for k in drawn.clone() {
        let (lb, y) = place(k);
        match entries[k] {
            ViewEntry::Heading(p) => heading_line(root, look, d, p, selected == Some(RowId::Heading(p)), lb, y, false),
            ViewEntry::Crumb(p) => heading_line(root, look, d, p, selected == Some(RowId::Heading(p)), lb, y, true),
            ViewEntry::Row(id) => row_line(root, d, look, list, id, selected == Some(id), lb, y, glyphs),
            ViewEntry::Gap => {}
        }
    }
    // The chosen row's note under the rows; with its list open on a choice out of reach,
    // that choice's reason.
    let reason = d.dropdown.filter(|o| selected == Some(list_row_id(o.row))).and_then(|o| d.choice_reason(o.row, o.at));
    let note = match reason {
        Some(r) => tr_str(r).to_string(),
        None => selected.map_or_else(String::new, |id| note_of(list, id, d)),
    };
    root.spawn((SwitchNote, Text::new(note.clone()), Node { display: Display::None, ..default() }));
    let shown = (entries.len() - first.min(entries.len())).min(per) as f32;
    // Under the last row drawn, not the gap after it.
    let note_top = top + (shown * step - (step - OPTION_ROW)).max(0.0) + NOTE_GAP;
    let selected_key = selected.and_then(|id| match id { RowId::Setting(i) => list.get(i), _ => None }).map(|s| s.key);
    let appearance_row = selected_key.is_some_and(crate::dialogue_touch::appearance::is_row);
    // The crosshair's rows show their preview the same way (`crate::reticle::look`, #6663).
    let crosshair_row = selected_key.is_some_and(crate::reticle::look::is_row);
    let min_preview = if appearance_row { crate::dialogue_touch::appearance::MIN_PREVIEW_UNITS } else { crate::reticle::look::MIN_PREVIEW_UNITS };
    let preview_height = (note_bottom() - note_top).clamp(0.0, NOTE_STEP * NOTE_LINES as f32);
    // Keep the actual note, rail, scrollbar and all action rows available. This
    // passive sample lives only beside the note, above Report/Back/version.
    let preview_width = 200.0;
    let preview_note = ListBox{width:lb.width-preview_width-20.0,..lb};
    let fits_note = (appearance_row || crosshair_row) && lb.width >= 520.0 && preview_height >= min_preview && {
        let width=note_width(preview_note);
        // Test original glyph advances before note_wrapped can add CUT_MARK.
        let lines=f.small.font.lines(&note,Some(width));
        lines.iter().all(|line|line.width<=width) && note_fit(lines.len(),note_top)==lines.len()
    };
    if fits_note {
        note_lines(root, f, &note, preview_note, note_top);
        let node=from_middle(lb.left+lb.width-preview_width,note_top,preview_width,preview_height);
        if appearance_row {
            crate::dialogue_touch::appearance::preview(root,Node{flex_direction:FlexDirection::Column,padding:UiRect::all(u(6.)),border:UiRect::all(u(1.)),overflow:Overflow::clip(),..node});
        } else {
            crate::reticle::look::preview(root,Node{border:UiRect::all(u(1.)),overflow:Overflow::clip(),..node});
        }
    } else {
        note_lines(root, f, &note, lb, note_top);
    }
    // Previous and Next Category under the note's room, after an empty line [design: owner
    // 2026-11-15, the fifth build]; PgUp and PgDn (LB and RB) go from title to title on the
    // search too.
    if entries.iter().any(|e| e.titles()) {
        heading_links(root, f, lb, glyphs, note_top + NOTE_LINES as f32 * NOTE_STEP + LINKS_GAP);
    }
    if let Some((panel, _)) = &d.code_mods {
        codemod_settings::draw_prompt(root, f, lb, panel);
    }
    // The open dropdown over the rows under its own (over those above near the bottom).
    let Some((o, names)) = d.dropdown.and_then(|o| Some((o, d.list(o.row)?.0))) else { return };
    let Some(k) = drawn.clone().find(|k| entries[*k] == ViewEntry::Row(list_row_id(o.row))) else { return };
    let shown = names.len().min(DROP_ROWS);
    let h = shown as f32 * DROP_ITEM + 2.0 * LINE;
    let (row_lb, row_top) = place(k);
    let left = row_lb.left;
    let lb = row_lb;
    let y = if row_top + OPTION_ROW + h > page_h() - 10.0 { (row_top - h).max(10.0) } else { row_top + OPTION_ROW };
    let (line, _) = highlight_colors();
    let list_w = lb.row().list_width();
    root.spawn((touch::Surface::Choices, Node { border: UiRect::all(u(LINE)), ..from_middle(left + lb.row().list_left(), y, list_w, h) }, BorderColor::all(line), BackgroundColor(Color::BLACK), GlobalZIndex(111))).with_children(|b| {
        for (k, name) in names.iter().enumerate().skip(o.first).take(shown) {
            let name = fit_text(|t| f.entry.font.width(t), &on_page(d.choice_words(o.row, k, name)), list_w - 2.0 * LINE - 2.0 * VALUE_PAD);
            let name = name.as_str();
            let shade = if d.choice_reason(o.row, k).is_some() { Shade::Dim } else { Shade::Bright };
            let nw = f.entry.font.width(name);
            b.spawn((Button, PauseButton::Choice(o.row, k), boxed(at(0.0, (k - o.first) as f32 * DROP_ITEM, list_w - 2.0 * LINE, DROP_ITEM), k == o.at)))
            .with_children(|r| sm_text(r, &f.entry, name, (list_w - nw) / 2.0 - LINE, crate::start_menu::base_in(&f.entry, DROP_ITEM), color(shade)));
        }
    });
}


/// A category's heading or, on the search and the Changed list, a crumb (module notes): the
/// arrow (right while closed, down while open), its words bright, how many rows it holds
/// while chosen; a click opens or closes it [design: the menu overhaul, owner 2026-11-15].
/// Bright, so a heading is never taken for a greyed row.
#[allow(clippy::too_many_arguments)]
fn heading_line(root: &mut ChildSpawnerCommands, look: &PauseLook, d: &Drawn, p: crate::settings_layout::Placement, on: bool, lb: ListBox, y: f32, crumb: bool) {
    let (count, open) = d.heading(p);
    let name = if crumb { [Some(p.tab), p.subgroup, p.heading].into_iter().flatten().map(on_page).collect::<Vec<_>>().join(" > ") } else { on_page(p.heading.unwrap_or(p.tab)) };
    title_line(root, look, &name, count, open, Some((PauseButton::Row(RowId::Heading(p)), on)), lb, y);
}

/// A category's or a crumb's line (module notes of [`heading_line`]): the arrow (right while
/// closed, down while open), the words bright in the titles' face, the count at the right
/// while chosen; with `button` the line takes the keys and the pointer, never boxed [design:
/// owner 2026-11-15, the menu overhaul: no rule under the words; the fifth build: "no hover or
/// selection box" on the category titles].
#[allow(clippy::too_many_arguments)]
fn title_line(root: &mut ChildSpawnerCommands, look: &PauseLook, words: &str, count: usize, open: bool, button: Option<(PauseButton, bool)>, lb: ListBox, y: f32) {
    let f = &look.faces;
    // The aids read a closed category as "Screen (3)".
    let read = if open { words.to_string() } else { format!("{words} ({count})") };
    root.spawn((HeadingLine, Text::new(read), Node { display: Display::None, ..default() }));
    let bright = color(Shade::Bright);
    let node = from_middle(lb.left, y, lb.width, OPTION_ROW);
    let content = |r: &mut ChildSpawnerCommands| {
        let (dir, size) = if open { (Dir::Down, HEADING_ARROW) } else { (Dir::Right, Vec2::new(HEADING_ARROW.y, HEADING_ARROW.x)) };
        crate::menu_shapes::shape(r, look.shapes.as_ref(), Kind::Triangle, dir, Vec2::new(12.0 + HEADING_ARROW.x / 2.0, OPTION_ROW / 2.0), size, bright);
        let x = 12.0 + HEADING_ARROW.x + 12.0;
        // The count of its rows, no brackets, only while the line is chosen (the pointer on
        // it, or the keys), inside the highlight box round it [design: owner 2026-11-15, the
        // fifth build; 2026-11-16: the hover box back], its right edge where the heading
        // links' words end (right-aligned in the list, `ENTRY_BOX_PAD` in) [design: owner
        // 2026-11-16, "aligned with the hints"].
        let right = lb.row().value_left() - LABEL_GAP;
        let words = fit_text(|t| f.title.font.width(t), words, right - x);
        sm_text(r, &f.title, &words, x, BASE + 2.0, bright);
        if button.is_some_and(|(_, on)| on) {
            let n = count.to_string();
            sm_text(r, &f.title, &n, lb.width - ENTRY_BOX_PAD - f.title.font.width(&n), BASE + 2.0, bright);
        }
    };
    match button {
        Some((b, on)) => root.spawn((Button, b, boxed(node, on))).with_children(content),
        None => root.spawn(node).with_children(content),
    };
}

/// How dark the soft column behind the list is at its middle [design: owner 2026-11-15, third
/// test: the boxes behind the titles and the note made one, "the whole menu section from
/// bottom to the top of the screen and decrease its opacity by 15%": 0.38 × 0.85].
const LIST_SHADE: f32 = 0.32;
/// How far a soft box's sides fade, in interface units, and in how many steps.
const SOFT_EDGE: f32 = 16.0;
const SOFT_STEPS: usize = 6;

/// A dark column in `node` (from the view's top to its bottom), `alpha` dark at its middle,
/// its sides fading over [`SOFT_EDGE`] (boxes inset by a step each, each a little dark).
fn soft_column(root: &mut ChildSpawnerCommands, node: Node, alpha: f32) {
    let each = 1.0 - (1.0 - alpha).powf(1.0 / SOFT_STEPS as f32);
    root.spawn((node, Pickable::IGNORE)).with_children(|c| {
        for k in 0..SOFT_STEPS {
            let inset = SOFT_EDGE * k as f32 / SOFT_STEPS as f32;
            c.spawn((Node { position_type: PositionType::Absolute, left: u(inset), right: u(inset), top: u(0.0), bottom: u(0.0), ..default() }, BackgroundColor(Color::BLACK.with_alpha(each)), Pickable::IGNORE));
        }
    });
}


/// A heading's words, translated: on a tab its heading's (`Saving`); on the search and the
/// Changed list, which list rows of every tab, where its rows live (`Gameplay > Saving`,
/// `Controls`) [design: #1953].
fn heading_words(p: crate::settings_layout::Placement, crumbs: bool) -> String {
    if !crumbs {
        return tr(p.heading.unwrap_or(p.tab)).to_string();
    }
    [Some(p.tab), p.subgroup, p.heading].into_iter().flatten().map(tr).collect::<Vec<_>>().join(" > ")
}

/// What a list with no rows says: a tab, the search, the Changed list.
fn empty_words(scope: SettingsScope) -> &'static str {
    match scope {
        SettingsScope::Tab(_) => NO_ROWS,
        SettingsScope::Search => NO_RESULTS,
        SettingsScope::Changed => NO_CHANGED,
    }
}

/// The search's box over the rows, from the rows' left edge, `width` wide, on every tab:
/// "Search:" and its text (its start left out when it does not fit), the mark after it and
/// the box filled while the keys are in it, outlined otherwise; a click puts them there
/// [design: #1953, #6625].
fn search_line(root: &mut ChildSpawnerCommands, f: &Faces, query: &str, typing: bool, left: f32, width: f32, top: f32) {
    let width = width.max(160.0);
    let caret = if typing { CARET } else { "" };
    let line = |q: &str| format!("{}: {q}{caret}", tr(SEARCH));
    let mut shown = query.to_string();
    while !shown.is_empty() && f.entry.font.width(&line(&shown)) > width - 20.0 {
        shown.remove(0);
    }
    let words = line(&shown);
    root.spawn((SearchText, Text::new(words.clone()), Node { display: Display::None, ..default() }));
    // Always there, so it reads as a box to type in: outlined while the keys are elsewhere,
    // its words dim while it is empty [design: #6625].
    let shade = if typing || !query.is_empty() { Shade::Bright } else { Shade::Dim };
    root.spawn((Button, PauseButton::SearchField, boxed(from_middle(left, top, width, ITEM), typing))).with_children(|t| {
        if !typing {
            let (line, _) = highlight_colors();
            t.spawn((crate::menu_shapes::filling(), Pickable::IGNORE)).with_children(|c| crate::menu_shapes::framed(c, line, Color::NONE, LINE));
        }
        sm_text(t, &f.entry, &words, 10.0, BASE, color(shade));
    });
}

/// The search's line, kept as text too (tests read it).
#[derive(Component)]
struct SearchText;

/// "Previous Category" and "Next Category" at the rows' right end from `top`, each with its
/// key.
fn heading_links(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, glyphs: &crate::pad::PadGlyphs, top: f32) {
    // From the left, their words where the note's start [design: owner 2026-11-16, "category
    // controls aligned to the left side"]: an entry's words stand `ENTRY_BOX_PAD` in from its
    // box, the box 20 wider than the words.
    let mut left = lb.left + 10.0 - (20.0 - ENTRY_BOX_PAD);
    for (k, key) in [(0, KeyCode::PageUp), (1, KeyCode::PageDown)] {
        // The keyboard's keys by their short names ("PgUp)"): the original's "R)" shape
        // reads broken after two words [design: the menu overhaul].
        let hint = match crate::pad::labels() {
            crate::pad::Labels::Keys => format!("{})", if key == KeyCode::PageUp { "PgUp" } else { "PgDn" }),
            _ => crate::pad::hint(&[key], crate::pad::PAUSE_AT),
        };
        let label = format!("{}  {hint}", tr(HEADING_LINKS[k]));
        let w = crate::pad::hint_width(&f.small, &label, glyphs) + 20.0;
        right_entry(root, &f.small, &label, from_middle(left, top, w, ITEM), w, Shade::Bright, false, PauseButton::HeadingStep(if k == 0 { -1 } else { 1 }), glyphs);
        left += w + 10.0;
    }
}

/// A row's line: its label, its value (ON or OFF, a meter, a list's box, a key), the box
/// round it when chosen. The one drawing of a row wherever it is listed.
#[allow(clippy::too_many_arguments)]
fn row_line(root: &mut ChildSpawnerCommands, d: &Drawn, look: &PauseLook, list: &[Setting], id: RowId, on: bool, lb: ListBox, y: f32, glyphs: &crate::pad::PadGlyphs) {
    let f = &look.faces;
    let x = lb.row();
    let width = |t: &str| f.entry.font.width(t);
    let parts = |kind| row_parts(x, kind);
    let node = boxed(from_middle(lb.left, y, lb.width, OPTION_ROW), on);
    match id {
        RowId::Setting(i) => {
            let Some(s) = list.get(i) else { return };
            let v = d.states.get(i).copied().unwrap_or(0.0);
            let disabled = d.disabled.get(i).copied().flatten();
            let label = on_page(s.label);
            let label = label.as_str();
            let label_shade = color(if disabled.is_some() { Shade::Dim } else { Shade::Bright });
            root.spawn((Button, PauseButton::Row(id), node)).with_children(|r| {
                // A greyed row (it cannot apply now) shows its value dim; why is the note's
                // [design: the menu overhaul]. The aids read the reason as its state.
                let value_shade = if disabled.is_some() { Shade::Dim } else { Shade::Bright };
                if let Some(reason) = disabled {
                    r.spawn((SwitchState(id), Text::new(tr(reason)), Node { display: Display::None, ..default() }));
                }
                if let Some(slider) = &s.slider {
                    let value = d.typed_text(id).unwrap_or_else(|| slider.text(v));
                    let parts = parts(ValueKind::Slider(width(tr_str(&value))));
                    row_label(r, f, label, &parts, label_shade);
                    slider_row(r, look, &parts, id, v, &value, value_shade, disabled.is_none(), d.touch);
                    return;
                }
                if let Some((_, chosen)) = d.list(i) {
                    let shown = d.chosen_words(i, chosen);
                    let parts = parts(ValueKind::List(width(tr_str(shown.0))));
                    row_label(r, f, label, &parts, label_shade);
                    list_row(r, look, &parts, id, chosen, (shown.0, shown.1 || disabled.is_some()), d.dropdown.is_some_and(|o| o.row == i), disabled.is_none());
                    return;
                }
                let value = tr(if v > 0.5 { ON } else { OFF });
                if disabled.is_none() {
                    r.spawn((SwitchState(id), Text::new(value), Node { display: Display::None, ..default() }));
                }
                let parts = parts(ValueKind::Centred(width(value)));
                let value = fit_text(width, value, parts.text_room());
                row_label(r, f, label, &parts, label_shade);
                sm_text(r, &f.entry, &value, parts.text_x(width(&value)), BASE + 2.0, color(value_shade));
            });
        }
        RowId::Control(c) => {
            let (name, value) = control_line(d, c);
            let name = on_page(name);
            let name = name.as_str();
            let greyed = d.control_greyed(c);
            let shade = color(if greyed.is_some() { Shade::Dim } else { Shade::Bright });
            root.spawn((Button, PauseButton::Row(id), node)).with_children(|r| {
                if let ControlRow::Sensitivity(_) | ControlRow::Vertical(_) | ControlRow::AimSensitivity(_) = c {
                    let m = match c {
                        ControlRow::Vertical(_) => d.vertical,
                        ControlRow::AimSensitivity(_) => d.aim,
                        _ => d.sensitivity,
                    };
                    let value = d.typed_text(id).unwrap_or(value);
                    let value_shade = if greyed.is_some() { Shade::Dim } else { Shade::Bright };
                    if let Some(reason) = greyed {
                        r.spawn((SwitchState(id), Text::new(tr(reason)), Node { display: Display::None, ..default() }));
                    }
                    let parts = parts(ValueKind::Slider(width(tr_str(&value))));
                    row_label(r, f, name, &parts, shade);
                    slider_row(r, look, &parts, id, crate::bindings::sensitivity_part(m), &value, value_shade, greyed.is_none(), d.touch);
                    return;
                }
                let vw = crate::pad::button_width(&f.entry, &value, glyphs);
                let parts = parts(ValueKind::Binding(vw));
                // Draw unavailable bindings dim; the state below retains the reason.
                row_label(r, f, name, &parts, shade);
                // The full words stay in the state the aids read; what is drawn is cut to the
                // row (a button's picture is narrow and always fits).
                let state = greyed.map_or_else(|| value.clone(), |why| tr(why).to_string());
                r.spawn((SwitchState(id), Text::new(state), Node { display: Display::None, ..default() }));
                let (shown, sw) = if vw > parts.text_room() + 0.01 {
                    let cut = fit_text(width, &value, parts.text_room());
                    let w = width(&cut);
                    (cut, w)
                } else {
                    (value.clone(), vw)
                };
                crate::pad::set_button(r, &f.entry, &shown, parts.text_x(sw), BASE + 2.0, shade, glyphs);
            });
        }
        // The Tweaks tab's Category row: the group shown, in a list's box; Enter, Left and
        // Right step to the next or the one before [design: owner 2026-11-15].
        RowId::Package(i) => {
            if let Some(row) = d.code_mods.as_ref().and_then(|(_, rows)| rows.get(i)) {
                codemod_settings::draw_row(root, f, lb, row, i, y, on && d.focus == SettingsFocus::Rows);
            }
        }
        RowId::Group => {
            let group = d.group.unwrap_or("");
            root.spawn((Button, PauseButton::Row(id), node)).with_children(|r| {
                let parts = parts(ValueKind::List(width(tr(group))));
                row_label(r, f, &on_page(GROUP_ROW), &parts, color(Shade::Bright));
                list_row(r, look, &parts, id, group, (group, false), d.dropdown.is_some_and(|o| o.row == GROUP_LIST), true);
            });
        }
        // Drawn by `heading_line`.
        RowId::Heading(_) => {}
    }
}

/// A Controls row's label and value, on the device in use.
fn control_line(d: &Drawn, c: ControlRow) -> (&'static str, String) {
    let (device, controller) = d.device;
    let on_off = |on: bool| tr(if on { ON } else { OFF }).to_string();
    match c {
        ControlRow::Device => (DEVICE_ROW, device.to_string()),
        ControlRow::AutomaticInput => (AUTOMATIC_INPUT_ROW, on_off(d.automatic_input)),
        ControlRow::Binding(k, _) if d.listening == Some(k) => (crate::bindings::label(k), d.capture.clone().unwrap_or_else(|| (if controller { WAITING_PAD } else { WAITING }).to_string())),
        ControlRow::Binding(k, _) => {
            let at = crate::bindings::GAME_CONTROLS.iter().position(|(x, _, _)| *x == k);
            (crate::bindings::label(k), at.and_then(|i| d.controls.get(i)).cloned().unwrap_or_default())
        }
        ControlRow::Invert => (INVERT_ROW, on_off(d.invert_y)),
        ControlRow::Sensitivity(_) => (SENSITIVITY_ROWS[usize::from(controller)], crate::bindings::sensitivity_text(d.sensitivity)),
        ControlRow::Vertical(_) => (VERTICAL_ROW, crate::bindings::sensitivity_text(d.vertical)),
        ControlRow::AimPixelVelocity(_) => (AIM_PIXEL_VELOCITY_ROW, on_off(d.aim_pixel_velocity)),
        ControlRow::AimSensitivity(_) => (AIM_ROW, crate::bindings::sensitivity_text(d.aim)),
        ControlRow::Rumble => (RUMBLE_ROW, on_off(d.rumble)),
        ControlRow::HoldTime => (HOLD_TIME_ROW, format!("{:.2} s", d.hold_time)),
        ControlRow::DoubleTap => (DOUBLE_TAP_ROW, format!("{:.2} s", d.double_tap)),
        ControlRow::ComboWindow => (COMBO_WINDOW_ROW, format!("{:.0} ms", d.combo_window * 1000.0)),
    }
}

/// The note under the rows for row `id`.
fn row_note(list: &[Setting], id: RowId, d: &Drawn) -> String {
    use crate::bindings::label;
    let controller = d.device.1;
    let c = match id {
        RowId::Setting(i) => {
            // Other words for a while (`crate::settings::set_note_now`), else the row's own.
            return match d.notes.get(i).cloned().flatten() {
                Some(now) => now,
                None => list.get(i).map_or_else(String::new, |s| tr(s.note).to_string()),
            };
        }
        RowId::Control(c) => c,
        RowId::Package(i) => return d.code_mods.as_ref().and_then(|(panel, rows)| rows.get(i).map(|r| panel.note(r))).unwrap_or_default(),
        RowId::Heading(_) => return tr(HEADING_NOTE).to_string(),
        RowId::Group => return tr(GROUP_NOTE).to_string(),
    };
    match c {
        ControlRow::AutomaticInput => tr(AUTOMATIC_INPUT_NOTE).to_string(),
        ControlRow::Invert => format!("Enter or a click: look up and down the other way round (the mouse and the right stick). Kept as \"{INVERT_ROW}\" in [Controls]."),
        ControlRow::Sensitivity(_) if controller => format!(
            "Left/Right or a click on the meter: how fast the right stick turns the view, {} to {} of the game's. Kept as \"Stick Sensitivity\" in [Controller].",
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_LEAST),
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_MOST)
        ),
        ControlRow::Sensitivity(_) => format!(
            "Left/Right or a click on the meter: how far the view turns as the mouse moves, {} to {} of the game's. Kept as \"Mouse Sensitivity\" in [Controls].",
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_LEAST),
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_MOST)
        ),
        ControlRow::Vertical(_) if controller => format!(
            "Left/Right or a click on the meter: how fast the right stick turns the view up and down, as a part of left and right ({} to {}).",
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_LEAST),
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_MOST)
        ),
        ControlRow::Vertical(_) => format!(
            "Left/Right or a click on the meter: how far the view turns up and down as the mouse moves, as a part of left and right ({} to {}).",
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_LEAST),
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_MOST)
        ),
        ControlRow::AimPixelVelocity(_) if controller => "A or a click: match dead-center pixel velocity while aiming using Monitor Distance 0% (scales with weapon and scope wheel zoom). Disables Aim Sensitivity.".into(),
        ControlRow::AimPixelVelocity(_) => "Enter or a click: match dead-center pixel velocity while aiming using Monitor Distance 0% (scales with weapon and scope wheel zoom). Disables Aim Sensitivity.".into(),
        ControlRow::AimSensitivity(_) if controller => format!(
            "Left/Right or a click on the meter: how fast the right stick turns the view while you aim down the sights or through a scope ({} to {}). 100%: as without aiming.",
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_LEAST),
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_MOST)
        ),
        ControlRow::AimSensitivity(_) => format!(
            "Left/Right or a click on the meter: how far the view turns as the mouse moves while you aim down the sights or through a scope ({} to {}). 100%: as without aiming.",
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_LEAST),
            crate::bindings::sensitivity_text(crate::bindings::SENSITIVITY_MOST)
        ),
        ControlRow::Rumble => format!("A or a click: the controller shakes when you fire, take damage, land a hard fall or an explosion goes off near you. Kept as \"{RUMBLE_ROW}\" in [Controller]."),
        ControlRow::HoldTime => "Left/Right or A: how long a button is held before a Hold binding acts. Kept as \"Hold Time\" in [Controller].".into(),
        ControlRow::DoubleTap => "Left/Right or A: how soon the second press of a Double-tap binding must come. Kept as \"Double Tap Window\" in [Controller].".into(),
        ControlRow::ComboWindow => "Left/Right or A: how far apart a combo's two buttons may go down, in either order; a button in a combo waits this long. Kept as \"Combo Window\" in [Controller].".into(),
        ControlRow::Device => format!("Enter or a click: work the controls with the keyboard and mouse or with a controller. Kept as \"{DEVICE_ROW}\" in [Controls] of NVForever.ini."),
        ControlRow::Binding(c, _) if d.listening == Some(c) && controller => format!("Press, hold or double-tap a button for {}, or hold one and press another for a combo. Start cancels.", label(c)),
        ControlRow::Binding(c, _) if d.listening == Some(c) => format!("Press the new key or mouse button for {}. Esc cancels.", label(c)),
        ControlRow::Binding(c, _) if controller => format!("A or a click: bind a controller button to {} as a press, hold, double tap or combo (a control that had it gets the old one). X or Delete clears it.", label(c)),
        ControlRow::Binding(c, _) => format!("Enter or a click: bind a new key or mouse button to {} (a control that had it gets the old one). Delete clears both.", label(c)),
    }
}

/// A list's row: its choice in a box with a down arrow (lit while its dropdown is open),
/// shown by its words (`shown`, cut to the box where they do not fit), dim when out of reach
/// now; the whole box dim while the row is greyed (`live` false).
#[allow(clippy::too_many_arguments)]
fn list_row(r: &mut ChildSpawnerCommands, look: &PauseLook, parts: &RowParts, i: RowId, chosen: &str, shown: (&str, bool), open: bool, live: bool) {
    let bright = color(if live { Shade::Bright } else { Shade::Dim });
    let (line, fill) = highlight_colors();
    let list_left = parts.value.0;
    let list_width = parts.value.1 - list_left;
    let line = line.with_alpha(if open { 1.0 } else if live { 0.6 } else { 0.25 });
    r.spawn((at(list_left, LIST_BOX_INSET, list_width, OPTION_ROW - 2.0 * LIST_BOX_INSET), Pickable::IGNORE)).with_children(|c| crate::menu_shapes::framed(c, line, if open { fill } else { Color::NONE }, LINE));
    // The state kept as text stays the English name (tests and aids read it); the page
    // shows it in the language chosen.
    if live {
        r.spawn((SwitchState(i), Text::new(chosen), Node { display: Display::None, ..default() }));
    }
    let (words, out_of_reach) = shown;
    let font = &look.faces.entry.font;
    let words = fit_text(|t| font.width(t), &on_page(words), parts.text_room());
    sm_text(r, &look.faces.entry, &words, parts.text_x(font.width(&words)), BASE + 2.0, if out_of_reach { color(Shade::Dim) } else { bright });
    // The arrow pointing down, in the middle of its strip (inside the box's line) and of the
    // row [design: owner 2026-11-15, third test: "the arrow down symbol is not aligned"].
    let strip = LIST_ARROW_STRIP - LINE;
    let centre = Vec2::new(list_left + list_width - LINE - strip / 2.0, OPTION_ROW / 2.0);
    crate::menu_shapes::shape(r, look.shapes.as_ref(), Kind::Triangle, Dir::Down, centre, LIST_ARROW, bright);
}

/// Defaults' (and Back's) line at the bottom right.
const DEFAULTS_WIDTH: f32 = 200.0;

/// The pause column's width at the view's right, from [`RIGHT`] (its entries' and the version's).
const PAUSE_COLUMN_W: f32 = COLUMN - 5.0;

/// The rail's row just over the rows and their scroll bar, where Simple's search line is
/// [design: owner 2026-12-13, "bring the top buttons so they are in line just above the
/// scroll bar"].
const RAIL_ROW_TOP: f32 = SEARCH_TOP;
/// The room between the rail row's lines.
const RAIL_ROW_GAP: f32 = 16.0;

/// The rail of the Advanced view (#7674): Changed and the tabs in a
/// row just over the rows, from their left edge to the scroll bar's right, in the title face, or the small one
/// where the title face's would run past the list; framed buttons ([`row_button`])
/// [design: owner 2026-12-13, "move the side options ... into a button row across the top"].
fn rail_row(root: &mut ChildSpawnerCommands, f: &Faces, d: &Drawn, lb: ListBox, glyphs: &crate::pad::PadGlyphs) {
    let lines: Vec<RailItem> = d.rail.iter().copied().filter(|r| on_rail(*r)).collect();
    let widths = |face: &Face| -> Vec<f32> { lines.iter().map(|r| crate::pad::hint_width(face, rail_label(*r), glyphs) + 2.0 * ENTRY_BOX_PAD).collect() };
    // From the list's left edge to the scroll bar's right one [design: owner 2026-12-13, a
    // box drawn over the screenshot from the rows' left to the bar's right, just over them].
    let room = lb.width + BAR_GAP + BAR_W;
    let total = |w: &[f32]| w.iter().sum::<f32>() + RAIL_ROW_GAP * w.len().saturating_sub(1) as f32;
    let (face, w) = {
        let title = widths(&f.title);
        if total(&title) <= room { (&f.title, title) } else { (&f.small, widths(&f.small)) }
    };
    // The buttons widened alike to fill that span.
    let spare = ((room - total(&w)) / w.len().max(1) as f32).max(0.0);
    let mut x = lb.left;
    for (item, w) in lines.iter().zip(w.into_iter().map(|w| w + spare)) {
        let hovered = d.rail_hover == Some(*item);
        let state = RowButton { shown: RailItem::of(d.scope) == Some(*item), hovered, focused: d.focus == SettingsFocus::Rail(*item) };
        row_button(root, face, rail_label(*item), from_middle(x, RAIL_ROW_TOP, w, ITEM), w, state, PauseButton::Rail(*item), glyphs);
        x += w + RAIL_ROW_GAP;
    }
}

/// Whether a rail item is drawn on the rail (its column or its row): not Defaults and Back,
/// at the bottom right, nor the View switch, a button of its own ([`view_button`]).
fn on_rail(item: RailItem) -> bool {
    !matches!(item, RailItem::Defaults | RailItem::Back | RailItem::View(_))
}

/// The View switch's button at the top right, apart from the tabs, in the same place in
/// both views: its right edge on the pause column's, level with Advanced's tab row, as wide
/// as the longer of its two words so it does not move when they change [design: owner
/// 2026-12-14, "move the advanced view simple view button to the top right separate from
/// the options and do the same on the simple view"]. Still the rail's first item for the
/// keys (F6, the arrows) and the aids.
fn view_button(root: &mut ChildSpawnerCommands, f: &Faces, d: &Drawn, glyphs: &crate::pad::PadGlyphs) {
    let Some(item) = d.rail.iter().copied().find(|r| matches!(r, RailItem::View(_))) else { return };
    let face = &f.title;
    let w = [true, false].map(|simple| crate::pad::hint_width(face, rail_label(RailItem::View(simple)), glyphs)).into_iter().fold(0.0, f32::max) + 2.0 * ENTRY_BOX_PAD;
    let state = RowButton { shown: false, hovered: d.rail_hover == Some(item), focused: d.focus == SettingsFocus::Rail(item) };
    row_button(root, face, rail_label(item), from_right(RIGHT, VIEW_BUTTON_TOP, w, ITEM), w, state, PauseButton::Rail(item), glyphs);
}

/// The View switch's top: the rail row's, in both views.
const VIEW_BUTTON_TOP: f32 = RAIL_ROW_TOP;

/// How a button of [`rail_row`] (or [`view_button`]) stands: the tab the page lists, under the pointer, or
/// holding the keys.
#[derive(Clone, Copy)]
struct RowButton {
    shown: bool,
    hovered: bool,
    focused: bool,
}

/// A button of the top row: every one framed on a dark backing so the row reads apart from
/// the screen behind it, the frame brighter on the tab the page lists and under the pointer,
/// filled on the button the keys are on [design: owner 2026-12-13, "top level buttons are
/// too blended into the background ... maybe even a button border"].
#[allow(clippy::too_many_arguments)]
fn row_button(p: &mut ChildSpawnerCommands, face: &Face, label: &str, node: Node, width: f32, state: RowButton, b: PauseButton, glyphs: &crate::pad::PadGlyphs) {
    let w = crate::pad::hint_width(face, label, glyphs);
    let (bright_line, focus_fill) = highlight_colors();
    let lit = state.shown || state.hovered || state.focused;
    let line = if lit { bright_line } else { bright_line.with_alpha(0.55) };
    let fill = if state.focused { focus_fill } else { Color::BLACK.with_alpha(0.55) };
    let text = if lit { color(Shade::Bright) } else { color(Shade::Bright).with_alpha(0.8) };
    p.spawn((node, Pickable::IGNORE)).with_children(|t| {
        t.spawn((Button, b, at(0.0, 0.0, width, ITEM))).with_children(|bt| {
            bt.spawn((Node { position_type: PositionType::Absolute, left: u(0.0), right: u(0.0), top: u(0.0), bottom: u(0.0), ..default() }, BackgroundColor(fill), Pickable::IGNORE));
            bt.spawn((crate::menu_shapes::filling(), Pickable::IGNORE)).with_children(|c| crate::menu_shapes::framed(c, line, Color::NONE, if state.shown { 2.0 * LINE } else { LINE }));
            // Centred by the letters' drawn edges, not the room the font keeps round them, which
            // set the words a few units right of the middle [design: owner 2026-12-13, "the button
            // bar text is not centered properly in the buttons"]. A pad glyph in the words: by width.
            let line = face.font.lines(label, None).into_iter().next().unwrap_or_default();
            let x = match face.font.ink(&line).filter(|_| !crate::pad::hint_has_glyph(label)) {
                Some((l, r)) => (width - (r - l)) / 2.0 - l,
                None => (width - w) / 2.0,
            };
            crate::pad::set_hint(bt, face, label, x, crate::start_menu::entry_base(face), text, glyphs);
        });
    });
}

/// The rail left of the column, from the rows' top: Changed and the tabs, what the
/// page lists bright, the others dim, the box round the line the keys are on (F6)
/// [design: #1953]. Defaults and Back keep their place at the bottom right.
fn rail_column(root: &mut ChildSpawnerCommands, f: &Faces, d: &Drawn, glyphs: &crate::pad::PadGlyphs) {
    let lines: Vec<RailItem> = d.rail.iter().copied().filter(|r| on_rail(*r)).collect();
    let count = lines.len().max(1) as f32;
    let avail_bottom = back_top() - ITEM - 10.0;
    let (rail_top, rail_step) = if OPTIONS_TOP + count * ITEM <= avail_bottom {
        (OPTIONS_TOP, ITEM)
    } else {
        let lifted = (avail_bottom - count * ITEM).max(20.0);
        let step = ((avail_bottom - lifted) / count).clamp(32.0, ITEM);
        (lifted, step)
    };
    for (i, item) in lines.iter().enumerate() {
        let name = rail_label(*item);
        let w = SUB_WIDTH.max(f.title.font.width(name) + 20.0);
        // The line shown and the line under the pointer bright; the keys' line boxed
        // filled, the pointer's boxed unfilled [design: #1953].
        let hovered = d.rail_hover == Some(*item);
        let shade = if RailItem::of(d.scope) == Some(*item) || hovered { Shade::Bright } else { Shade::Dim };
        let look = if d.focus == SettingsFocus::Rail(*item) {
            BoxLook::Filled
        } else if hovered {
            BoxLook::Outline
        } else {
            BoxLook::None
        };
        let right = if d.advanced { RIGHT } else { SUB_RIGHT };
        right_entry_look(root, &f.title, name, from_right(right, rail_top + i as f32 * rail_step, w, ITEM), w, shade, look, PauseButton::Rail(*item), glyphs);
    }
}

/// The note under the settings page's rows from `top`, wrapped to the rows' width and cut
/// to the lines that are drawn ([`note_fit`]).
fn note_lines(root: &mut ChildSpawnerCommands, f: &Faces, note: &str, lb: ListBox, top: f32) {
    let (left, width) = (lb.left, note_width(lb));
    let lines = note_wrapped(&f.small.font, note, width);
    let fit = note_fit(lines.len(), top);
    let bright = color(Shade::Bright);
    root.spawn(from_middle(left + 10.0, top, width, fit as f32 * NOTE_STEP)).with_children(|t| {
        for (i, line) in lines.iter().take(fit).enumerate() {
            crate::interface::set_line(t, &f.small, line, 0.0, NOTE_STEP * (i as f32 + 0.8), bright);
        }
    });
}

/// A note wrapped at `width` in `font`: a line still wider (a word longer than the line,
/// which wrapping leaves whole) cut with [`CUT_MARK`] to the width, so it never runs past
/// the list [design: #2377]. The full note stays in the hidden text the aids read.
fn note_wrapped(font: &fnv_font::Font, note: &str, width: f32) -> Vec<fnv_font::Line> {
    font.lines(note, Some(width))
        .into_iter()
        .map(|line| {
            if line.width <= width {
                return line;
            }
            let cut = fit_text(|t| font.width(t), &line.text(), width);
            font.lines(&cut, None).into_iter().next().unwrap_or_default()
        })
        .collect()
}

/// The note's width in a list `lb`: the rows' less 10 at each side.
fn note_width(lb: ListBox) -> f32 {
    lb.width - 20.0
}

/// How many of a note's `lines` are drawn from `top`: at most [`NOTE_LINES`], and only those
/// above [`note_bottom`].
fn note_fit(lines: usize, top: f32) -> usize {
    lines.min(NOTE_LINES).min(((note_bottom() - top) / NOTE_STEP).max(0.0) as usize)
}

/// The rail's width: its widest line's, translated ([`rail_column`]).
fn rail_width(f: &Faces, rail: &[RailItem]) -> f32 {
    rail.iter().filter(|r| on_rail(**r)).map(|r| SUB_WIDTH.max(f.title.font.width(rail_label(*r)) + 20.0)).fold(SUB_WIDTH, f32::max)
}

/// A rail line's words, translated [design: #1953].
fn rail_label(item: RailItem) -> &'static str {
    match item {
        // The View line names the view it goes to (#7674).
        RailItem::View(true) => tr("Advanced View"),
        RailItem::View(false) => tr("Simple View"),
        _ => tr(item.name()),
    }
}

/// The settings list's place in the view: its left edge from the view's middle and its
/// width (the rows', the headings', the note's; the scroll bar is right of it, the band
/// round both) [design: #2377].
#[derive(Clone, Copy, Debug, PartialEq)]
struct ListBox {
    left: f32,
    width: f32,
}

impl ListBox {
    /// The list in a view `view_w` units wide whose rail is `tabs_w` wide: as wide as the room
    /// left of the rail allows (the band [`LEFT_MARGIN`] from the view's left edge and
    /// [`TABS_GAP`] clear of the rail), at most [`OPTIONS_MAX`], then centred in that room.
    /// A narrow view gets a narrow list rather than one that runs under the rail (#1210).
    fn of(view_w: f32, tabs_w: f32) -> ListBox {
        ListBox::beside(view_w, SUB_RIGHT + tabs_w + TABS_GAP, OPTIONS_MAX)
    }

    /// The list left of what takes `right` units at the view's right, at most `max` wide.
    fn beside(view_w: f32, right: f32, max: f32) -> ListBox {
        let room = (view_w - right - (BAR_GAP + BAR_W) - 2.0 * BAND_MARGIN - LEFT_MARGIN).max(0.0);
        let width = room.min(max);
        ListBox { left: -view_w / 2.0 + LEFT_MARGIN + BAND_MARGIN + (room - width) / 2.0, width }
    }

    /// The list of the page with the views (#7674): the rail at the view's right edge (the
    /// pause column beside them), as many columns as fit, up to `most`, each at most
    /// [`COLUMN_MAX`] wide; with the columns.
    fn columns(view_w: f32, tabs_w: f32, most: usize) -> (ListBox, usize) {
        let right = RIGHT + tabs_w + TABS_GAP;
        let room = ListBox::beside(view_w, right, f32::MAX).width;
        let cols = (((room + COLUMN_GAP) / (COLUMN_MIN + COLUMN_GAP)).floor() as usize).clamp(1, most.max(1));
        let max = cols as f32 * COLUMN_MAX + (cols - 1) as f32 * COLUMN_GAP;
        (ListBox::beside(view_w, right, if cols > 1 { max } else { OPTIONS_MAX }), cols)
    }

    /// Column `c` of `cols` (#7674).
    fn column(self, c: usize, cols: usize) -> ListBox {
        if cols <= 1 {
            return self;
        }
        let width = (self.width - (cols - 1) as f32 * COLUMN_GAP) / cols as f32;
        ListBox { left: self.left + c as f32 * (width + COLUMN_GAP), width }
    }

    /// The places in its rows.
    fn row(self) -> RowX {
        RowX(self.width)
    }

    /// The band behind the list and its scroll bar: its left edge from the view's middle and
    /// its width.
    fn band(self) -> (f32, f32) {
        (self.left - BAND_MARGIN, self.width + 2.0 * BAND_MARGIN + BAR_GAP + BAR_W)
    }
}

/// The places in a settings row `.0` units wide, from its left edge: each as far from the
/// row's right end as in a [`ROW_BASE`] row (module notes of the constants) [design: #2377].
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowX(f32);

impl RowX {
    fn kept_from_right(self, at: f32) -> f32 {
        self.0 - (ROW_BASE - at)
    }

    /// How much narrower than in a [`ROW_BASE`] row the list's box and the meter are: the
    /// row's shortfall, up to [`VALUE_NARROW_MAX`]. Their left edges move right by it, their
    /// right ends stay.
    fn narrow(self) -> f32 {
        (ROW_BASE - self.0).clamp(0.0, VALUE_NARROW_MAX)
    }

    /// A switch's state's and a reason's centre: the list box's words' (left of its arrow).
    fn value_at(self) -> f32 {
        self.kept_from_right(VALUE_AT) + self.narrow() / 2.0
    }

    /// The left edge of the row's value part: a slider's left arrow, a list's box.
    fn value_left(self) -> f32 {
        self.list_left()
    }

    fn meter_left(self) -> f32 {
        self.kept_from_right(METER_LEFT) + self.narrow()
    }

    fn meter_width(self) -> f32 {
        METER_WIDTH - self.narrow()
    }

    fn arrows(self) -> [f32; 2] {
        [self.kept_from_right(METER_ARROWS[0]) + self.narrow(), self.kept_from_right(METER_ARROWS[1])]
    }

    fn list_left(self) -> f32 {
        self.kept_from_right(LIST_LEFT) + self.narrow()
    }

    fn list_width(self) -> f32 {
        LIST_WIDTH - self.narrow()
    }
}

/// `text` as it fits in `room` units measured by `width_of` (a face's font): itself, or cut
/// at the end with [`CUT_MARK`]; only the mark, or nothing, where even that does not fit.
/// What is cut is only what is drawn: the search, the log and the hidden texts the aids read
/// keep the full words [design: #2377].
pub(crate) fn fit_text(width_of: impl Fn(&str) -> f32, text: &str, room: f32) -> String {
    let room = room + 0.01;
    if width_of(text) <= room {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.pop().is_some() {
        let cut = format!("{}{CUT_MARK}", chars.iter().collect::<String>().trim_end());
        if !chars.is_empty() && width_of(&cut) <= room {
            return cut;
        }
    }
    if width_of(CUT_MARK) <= room {
        CUT_MARK.to_string()
    } else {
        String::new()
    }
}

/// A row's value, for its layout ([`row_parts`]): what it is and its words' measured width.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ValueKind {
    /// A switch's state or a reason, centred at [`RowX::value_at`].
    Centred(f32),
    /// A slider's meter and arrows, its value's words right of them.
    Slider(f32),
    /// A list's box, the chosen one's words in it.
    List(f32),
    /// A Controls binding: its keys' words (cut like other words where they do not fit) or a
    /// button's picture.
    Binding(f32),
}

/// Where a row's label and value are drawn, from the row's left edge: the one place that
/// lays a row out, for the drawing and the checks ([`check_page_text`]) [design: #2377].
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowParts {
    /// The label's room: from its left edge to where it must end, [`LABEL_GAP`] before the
    /// value.
    label: (f32, f32),
    /// The value's part of the row.
    value: (f32, f32),
    /// The room of the value's words and the point they are centred on (kept inside the
    /// room); words wider than the room are cut.
    text: (f32, f32),
    centre: f32,
    /// A slider's meter (its left edge and width) and its right arrow's left edge (the
    /// meter gives room to wide words).
    meter: (f32, f32),
    right_arrow: f32,
}

impl RowParts {
    /// Where words `w` wide (cut to the room first) start.
    fn text_x(&self, w: f32) -> f32 {
        (self.centre - w / 2.0).clamp(self.text.0, (self.text.1 - w).max(self.text.0))
    }

    fn text_room(&self) -> f32 {
        (self.text.1 - self.text.0).max(0.0)
    }

    fn label_room(&self) -> f32 {
        (self.label.1 - self.label.0).max(0.0)
    }
}

/// The parts of a row laid out at `x` for a value of `kind` ([`RowParts`]): the value's
/// place as before #2377 where its words fit, a wide reason or binding taking room from the
/// label down to [`LABEL_MIN`], wide slider words from the meter down to [`METER_MIN`].
fn row_parts(x: RowX, kind: ValueKind) -> RowParts {
    let w = x.0;
    let label_left = 10.0;
    let fixed = x.value_left();
    // A wide value never starts left of this (unless the row is too narrow for its usual
    // value part already).
    let floor = (label_left + LABEL_MIN + LABEL_GAP).min(fixed);
    let right = w - VALUE_PAD;
    let [left_arrow, right_arrow] = x.arrows();
    let (value, text, centre, meter_w, right_arrow) = match kind {
        ValueKind::Centred(vw) => {
            let left = fixed.min(right - vw).max(floor);
            ((left, right), (left, right), x.value_at(), x.meter_width(), right_arrow)
        }
        ValueKind::Slider(vw) => {
            // The meter between its arrows, the number right-aligned after them at the cell's
            // right end; wide words take room from the meter, down to its least, the right
            // arrow moving left with its end.
            let text_right = x.list_left() + x.list_width() - VALUE_PAD;
            let extra = (vw - READOUT_W).clamp(0.0, x.meter_width() - METER_MIN);
            let right_arrow = right_arrow - extra;
            let text = (right_arrow + METER_ARROW.x + READOUT_GAP, text_right);
            ((left_arrow, text_right + VALUE_PAD), text, text_right - vw / 2.0, x.meter_width() - extra, right_arrow)
        }
        ValueKind::List(_) => {
            let left = x.list_left();
            let text = (left + VALUE_PAD, left + x.list_width() - LIST_ARROW_STRIP - VALUE_PAD);
            ((left, left + x.list_width()), text, x.value_at(), x.meter_width(), right_arrow)
        }
        ValueKind::Binding(vw) => {
            // Within the row: words wider than from `floor` to its right end are cut.
            let left = (x.value_at() - vw / 2.0).min(w - vw - 14.0).max(floor);
            let text = (left, (left + vw).min(right));
            ((left.min(fixed), right), text, (text.0 + text.1) / 2.0, x.meter_width(), right_arrow)
        }
    };
    RowParts { label: (label_left, (value.0 - LABEL_GAP).max(label_left)), value, text, centre, meter: (x.meter_left(), meter_w), right_arrow }
}

/// How a row's label is drawn in its room.
#[derive(Clone, Debug, PartialEq)]
enum LabelFit {
    /// On one line in the entry face: the whole label where it fits.
    One(String),
    /// Too long for that: on two lines in the small face, the second cut with [`CUT_MARK`]
    /// only where even both lines are too short.
    Two(String, String),
}

impl LabelFit {
    /// Whether the label is drawn whole.
    fn whole(&self, label: &str) -> bool {
        match self {
            LabelFit::One(t) => t == label,
            LabelFit::Two(a, b) => !a.ends_with(CUT_MARK) && !b.ends_with(CUT_MARK),
        }
    }
}

/// `label` laid out in `room`: one line of the entry face where it fits, else two of the
/// small face, so a name is cut only where even they do not hold it [design: owner
/// 2026-12-14, "is there anyway we can get the setting name to not be cut off"].
fn label_fit(f: &Faces, label: &str, room: f32) -> LabelFit {
    if f.entry.font.width(label) <= room + 0.01 {
        return LabelFit::One(label.to_string());
    }
    let small = &f.small.font;
    let width = |t: &str| small.width(t);
    // Wrapped by words (the font's lines keep no spaces in their text).
    let mut lines: Vec<String> = Vec::new();
    for word in label.split_whitespace() {
        match lines.last_mut() {
            Some(line) if width(&format!("{line} {word}")) <= room + 0.01 => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    match lines.as_slice() {
        [] => LabelFit::One(String::new()),
        [one] if width(one) <= room + 0.01 => LabelFit::Two(one.clone(), String::new()),
        [one] => LabelFit::Two(fit_text(width, one, room), String::new()),
        [first, rest @ ..] => LabelFit::Two(fit_text(width, first, room), fit_text(width, &rest.join(" "), room)),
    }
}

/// A row's label in its room ([`label_fit`]): one line level with the value, or two small
/// lines filling the row's height.
fn row_label(r: &mut ChildSpawnerCommands, f: &Faces, label: &str, parts: &RowParts, shade: Color) {
    match label_fit(f, label, parts.label_room()) {
        LabelFit::One(t) => sm_text(r, &f.entry, &t, parts.label.0, BASE + 2.0, shade),
        LabelFit::Two(a, b) if b.is_empty() => sm_text(r, &f.small, &a, parts.label.0, crate::start_menu::base_in(&f.small, OPTION_ROW), shade),
        LabelFit::Two(a, b) => {
            let half = OPTION_ROW / 2.0;
            let base = crate::start_menu::base_in(&f.small, half);
            sm_text(r, &f.small, &a, parts.label.0, base + 2.0, shade);
            sm_text(r, &f.small, &b, parts.label.0, half + base - 2.0, shade);
        }
    }
}

/// A row's label and value words as drawn in `parts`, each cut to its room where it does
/// not fit.
fn fit_row(width_of: impl Fn(&str) -> f32 + Copy, parts: &RowParts, label: &str, value: &str) -> (String, String) {
    (fit_text(width_of, label, parts.label_room()), fit_text(width_of, value, parts.text_room()))
}

/// The settings page's scroll bar, right of its window of `lines` rows.
fn scroll_bar(root: &mut ChildSpawnerCommands, look: &PauseLook, rows: usize, first: usize, top: f32, lb: ListBox, w: Window) {
    let bar = from_middle(lb.left + lb.width + BAR_GAP, top, BAR_W, w.shown as f32 * w.row);
    window_bar(root, look, rows, first, w, bar);
}

/// A list's scroll bar in `bar` when not all `rows` fit in `w`, from `first`: its arrows
/// step the list, a press or drag on its track puts the marker there.
fn window_bar(root: &mut ChildSpawnerCommands, look: &PauseLook, rows: usize, first: usize, w: Window, bar: Node) {
    let Some((y, h)) = w.marker(rows, first) else { return };
    let bright = color(Shade::Bright);
    let track = w.track();
    // Drawn, as sharp as the letters, with their glow [design: owner 2026-11-15, third test:
    // "the scrollbar is now the only element that is not vectorized"]: a faint track between
    // two chevrons, the marker on it.
    root.spawn(bar).with_children(|p| {
        use crate::menu_shapes::{bar_glow, shape};
        bar_glow(p, (BAR_W - BAR_TRACK_W) / 2.0, BAR_ARROW, BAR_TRACK_W, track, 0.6);
        p.spawn((at((BAR_W - BAR_TRACK_W) / 2.0, BAR_ARROW, BAR_TRACK_W, track), BackgroundColor(bright.with_alpha(0.25)), Pickable::IGNORE));
        for (step, dir, top) in [(-1, Dir::Up, 0.0), (1, Dir::Down, BAR_ARROW + track)] {
            shape(p, look.shapes.as_ref(), Kind::Chevron, dir, Vec2::new(BAR_W / 2.0, top + BAR_ARROW / 2.0), BAR_CHEVRON, bright);
            p.spawn((Button, PauseButton::ScrollStep(step), at(0.0, top, BAR_W, BAR_ARROW)));
        }
        p.spawn((Button, PauseButton::ScrollTrack, RelativeCursorPosition::default(), at(0.0, BAR_ARROW, BAR_W, track))).with_children(|t| {
            bar_glow(t, (BAR_W - BAR_MARKER_W) / 2.0, y, BAR_MARKER_W, h, 1.0);
            t.spawn((at((BAR_W - BAR_MARKER_W) / 2.0, y, BAR_MARKER_W, h), BackgroundColor(bright), Pickable::IGNORE));
        });
    });
}

/// The version under the column (and "Report a Bug"), from `top`, right-aligned with the
/// column's entries in the small face [design: owner 2026-11-15; the original shows its own
/// at the bottom left, observed].
fn version(root: &mut ChildSpawnerCommands, f: &Faces, top: f32) {
    // A nightly says so: "NVForever Nightly 10 Dec 2026 (after 0.9.2)" (docs/design/nightly-channel.md §3).
    let words = format!("NVForever {}", nvf_build::display());
    let words = words.as_str();
    let w = COLUMN - 5.0;
    root.spawn(from_right(RIGHT, top, w, ITEM)).with_children(|t| {
        sm_text(t, &f.small, words, w - f.small.font.width(words) - 10.0, 30.0, color(Shade::Bright));
    });
}

/// "Report a Bug" under the column from `top`, right-aligned as its entries are; dim, boxed
/// unfilled and bright while the pointer is on it, as the rail's lines.
fn report_entry(root: &mut ChildSpawnerCommands, f: &Faces, hovered: bool, glyphs: &crate::pad::PadGlyphs, top: f32) {
    let label = tr(REPORT_LABEL);
    let w = COLUMN - 5.0;
    let look = if hovered { BoxLook::Outline } else { BoxLook::None };
    right_entry_look(root, &f.small, label, from_right(RIGHT, top, w, ITEM), w, if hovered { Shade::Bright } else { Shade::Dim }, look, PauseButton::Report, glyphs);
}

/// A node at `x`, `y` in its parent, `w` × `h`.
fn at(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node { position_type: PositionType::Absolute, left: u(x), top: u(y), width: u(w), height: u(h), ..default() }
}

/// How many ticks of a slider's meter `meter_w` wide show for value `v` (a tick partly in
/// shows, cut).
fn meter_ticks(v: f32, meter_w: f32) -> usize {
    (meter_w * v.clamp(0.0, 1.0) / METER_TICK).ceil() as usize
}

/// A slider's meter, arrows and value (`value`: `v` as shown, e.g. a percentage) in its
/// row `i`, laid out by `parts` (wide words take room from the meter, then are cut).
#[allow(clippy::too_many_arguments)]
fn slider_row(r: &mut ChildSpawnerCommands, look: &PauseLook, parts: &RowParts, i: RowId, v: f32, value: &str, shade: Shade, live: bool, mobile: bool) {
    let bright = color(shade);
    let my = (OPTION_ROW - METER_HEIGHT) / 2.0;
    let (meter_left, meter_w) = parts.meter;
    // The ground, then the ticks as far as the value.
    crate::menu_shapes::bar_glow(r, meter_left, my, meter_w, METER_HEIGHT, bright.alpha());
    r.spawn((at(meter_left, my, meter_w, METER_HEIGHT), BackgroundColor(bright.with_alpha(0.25))));
    for t in 0..meter_ticks(v, meter_w) {
        let x = meter_left + t as f32 * METER_TICK;
        let w = METER_TICK.min(meter_left + meter_w - x);
        match &look.tick {
            Some(image) => r.spawn((at(x, my, w, METER_HEIGHT), ImageNode { rect: Some(Rect::new(0.0, 0.0, w, 20.0)), color: bright, ..ImageNode::new(image.clone()) })),
            None => r.spawn((at(x, my, (w - 3.0).max(1.0), METER_HEIGHT), BackgroundColor(bright))),
        };
    }
    // Over them what takes the pointer, a little taller than the meter; a greyed slider has
    // nothing to click.
    if live {
        let (top, height) = if mobile { (0.0, OPTION_ROW) } else { (my - 6.0, METER_HEIGHT + 12.0) };
        r.spawn((Button, PauseButton::Meter(i), RelativeCursorPosition::default(), at(meter_left, top, meter_w, height)));
    }
    for (x, step, dir) in [(parts.value.0, -1, Dir::Left), (parts.right_arrow, 1, Dir::Right)] {
        // The arrow level with the meter's middle; its old box takes the pointer.
        crate::menu_shapes::shape(r, look.shapes.as_ref(), Kind::Triangle, dir, Vec2::new(x + METER_ARROW.x / 2.0, OPTION_ROW / 2.0), SLIDER_ARROW, bright);
        if live {
            r.spawn((Button, PauseButton::SliderStep(i, step), at(x, (OPTION_ROW - METER_ARROW.y) / 2.0, METER_ARROW.x, METER_ARROW.y)));
        }
    }
    // A greyed slider's state as the aids read it is its reason (`row_line`).
    if live {
        r.spawn((SwitchState(i), Text::new(value), Node { display: Display::None, ..default() }));
        // Its number takes a click: the keys go in it to type a value (issue #6632).
        if !mobile {
            r.spawn((Button, PauseButton::SliderValue(i), at(parts.text.0, 0.0, parts.text_room(), OPTION_ROW)));
        }
    }
    // A value with words ("Off" on the frame rate limit) in the language shown.
    let font = &look.faces.entry.font;
    let value = fit_text(|t| font.width(t), &on_page(value), parts.text_room());
    sm_text(r, &look.faces.entry, &value, parts.text_x(font.width(&value)), BASE + 2.0, bright);
}

/// The load page: the chosen save's thumbnail and details over the saves' rows (a window
/// of [`LOAD_ROWS`] from [`PauseView::scroll`], moved by the wheel, the scroll bar or the
/// keys, never by the pointer), left of the column; the scroll bar at the rows' right
/// when not all of them fit.
/// The newer-build question's last line, under the warning.
const LOAD_ASK: &str = "Load it anyway?";
/// Under the rename prompt's answers: how the name is edited [design: our own words].
const RENAME_NOTE: &str = "Type the save's new name: letters, digits, spaces, - and _.";
const RENAME_PAD_NOTE: &str = "D-pad Up and Down change the last letter, Right adds one, Left removes one.";

/// The name in the rename prompt's box, kept as text too (tests read it).
#[derive(Component)]
struct RenameText;

fn load_page(root: &mut ChildSpawnerCommands, d: &Drawn, look: &PauseLook, list: &LoadList, selected: usize, glyphs: &crate::pad::PadGlyphs) {
    let f = &look.faces;
    let panel = |top: f32, height: f32| from_right(RIGHT + COLUMN, top, LOAD_WIDTH, height);
    if fos_import::draw(root, f, &list.import, d.delete_ask.is_some() || d.rename.is_some() || d.load_ask.is_some(), glyphs) {
        return;
    }
    let frame = from_right(RIGHT + COLUMN + LOAD_WIDTH - THUMB_DRAWN.x - 10.0, DETAILS_TOP - THUMB_DRAWN.y - 10.0, THUMB_DRAWN.x, THUMB_DRAWN.y);
    let load_ask = d.load_ask.as_ref().filter(|(r, _)| *r == selected).map(|(_, w)| w.as_str());
    if let Some(warning) = load_ask {
        // The newer-build question in the thumbnail's place (docs/design/nightly-channel.md §6).
        root.spawn((DetailLine, Text::new(format!("{warning} {LOAD_ASK}")), Node { display: Display::None, ..default() }));
        root.spawn((frame, BackgroundColor(Color::BLACK.with_alpha(0.8)))).with_children(|t| {
            sm_text(t, &f.small, "Made by a newer build", 10.0, 25.0, color(Shade::Bright));
            let lines = note_wrapped(&f.small.font, warning, THUMB_DRAWN.x - 20.0);
            for (i, line) in lines.iter().take(6).enumerate() {
                crate::interface::set_line(t, &f.small, line, 10.0, 52.0 + i as f32 * 25.0, color(Shade::Bright));
            }
            sm_text(t, &f.small, LOAD_ASK, 10.0, 227.0, color(Shade::Bright));
        });
    } else if !d.load_codemod_warnings.is_empty() {
        root.spawn((frame, BackgroundColor(Color::BLACK.with_alpha(0.8)))).with_children(|t| {
            sm_text(t, &f.small, "Code mod warnings", 10.0, 25.0, color(Shade::Bright));
            let lines: Vec<_> = d.load_codemod_warnings.iter()
                .flat_map(|warning| note_wrapped(&f.small.font, warning, THUMB_DRAWN.x - 20.0))
                .collect();
            let shown = lines.len().min(7);
            for (i, line) in lines.iter().take(shown).enumerate() {
                crate::interface::set_line(t, &f.small, line, 10.0, 52.0 + i as f32 * 25.0, color(Shade::Bright));
            }
            if lines.len() > shown {
                sm_text(t, &f.small, "More code mod warnings in the log after loading", 10.0, 227.0, color(Shade::Dim));
            }
        });
    // The import status uses the thumbnail's space until the player moves on.
    } else if let Some(status) = list.import.status.as_ref().filter(|_| d.delete_ask.is_none() && d.rename.is_none()) {
        status.draw_in_thumbnail(root, &f.small, frame);
    } else if !list.saves.is_empty() {
        if let Some(img) = list.thumb.as_ref().filter(|(t, _)| *t == selected && d.thumb.is_some_and(|t| t.1)).and_then(|(_, h)| h.clone()) {
            root.spawn((frame, ImageNode::new(img).with_mode(NodeImageMode::Stretch)));
        } else {
            root.spawn((frame, BackgroundColor(Color::BLACK.with_alpha(0.5)))).with_children(|t| sm_text(t, &f.small, "No picture", 20.0, 40.0, color(Shade::Dim)));
        }
    }
    if list.saves.is_empty() {
        root.spawn(panel(LOAD_TOP, ITEM)).with_children(|t| sm_text(t, &f.entry, "No saves yet.", 10.0, BASE, color(Shade::Dim)));
        return;
    }
    let n = list.saves.len();
    let first = crate::menu::model::keep_in_view(d.scroll, selected, n, LOAD_ROWS);
    if let Some((path, h)) = list.saves.get(selected) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let place = if h.location.is_empty() { "Unknown place".to_string() } else { h.location.clone() };
        let lines = [
            format!("{}, level {}", h.player_name, h.level),
            format!("{place}, {}", crate::save::game_date(h)),
            format!("Played {}", play_time(h.play_seconds)),
            format!("{}: saved {} ({})", stem(path), saved_ago(h.saved_unix, now), kind_name(h.kind)),
        ];
        for (i, line) in lines.iter().enumerate() {
            let face = if i == 0 { &f.entry } else { &f.small };
            root.spawn((DetailLine, Text::new(line.clone()), Node { display: Display::None, ..default() }));
            let words = fit_text(|s| face.font.width(s), line, LOAD_WIDTH - 20.0);
            root.spawn(panel(DETAILS_TOP + i as f32 * DETAILS_STEP, DETAILS_STEP)).with_children(|t| sm_text(t, face, &words, 10.0, 30.0, color(Shade::Bright)));
        }
    }
    // Delete, right of the thumbnail; asked, the question and its answers under it.
    let side = |top: f32, height: f32| from_right(RIGHT + COLUMN, top, DELETE_WIDTH, height);
    let top = DETAILS_TOP - THUMB_DRAWN.y - 10.0;
    if load_ask.is_some() {
        let (yes, no) = (crate::pad::hint(&[KeyCode::KeyY, KeyCode::Enter], crate::pad::PAUSE_AT), crate::pad::hint(&[KeyCode::KeyN, KeyCode::Escape], crate::pad::PAUSE_AT));
        right_entry(root, &f.small, &format!("Load  {yes}"), side(top, ITEM), DELETE_WIDTH, Shade::Bright, true, PauseButton::LoadAnswer(true), glyphs);
        right_entry(root, &f.small, &format!("Cancel  {no}"), side(top + ITEM, ITEM), DELETE_WIDTH, Shade::Bright, false, PauseButton::LoadAnswer(false), glyphs);
    } else if let Some(ask) = d.rename.as_ref().filter(|r| r.row == selected) {
        // The rename prompt's answers, then why a name was refused or, with a controller,
        // how the D-pad edits it (module notes).
        let (yes, no) = (crate::pad::hint(&[KeyCode::Enter], crate::pad::PAUSE_AT), crate::pad::hint(&[KeyCode::Escape], crate::pad::PAUSE_AT));
        right_entry(root, &f.small, &format!("Rename  {yes}"), side(top, ITEM), DELETE_WIDTH, Shade::Bright, true, PauseButton::RenameAnswer(true), glyphs);
        right_entry(root, &f.small, &format!("Cancel  {no}"), side(top + ITEM, ITEM), DELETE_WIDTH, Shade::Bright, false, PauseButton::RenameAnswer(false), glyphs);
        let pad = crate::pad::labels() != crate::pad::Labels::Keys;
        let (note, shade) = match &ask.error {
            Some(e) => (e.as_str(), Shade::Bright),
            None if pad => (RENAME_PAD_NOTE, Shade::Dim),
            None => (RENAME_NOTE, Shade::Dim),
        };
        root.spawn((DetailLine, Text::new(note.to_string()), Node { display: Display::None, ..default() }));
        root.spawn(side(top + 2.0 * ITEM + 10.0, THUMB_DRAWN.y - 2.0 * ITEM - 10.0)).with_children(|t| {
            for (i, line) in note_wrapped(&f.small.font, note, DELETE_WIDTH - 10.0).iter().take(6).enumerate() {
                crate::interface::set_line(t, &f.small, line, 0.0, 20.0 + i as f32 * 25.0, color(shade));
            }
        });
    } else { match d.delete_ask.filter(|r| *r == selected) {
        None => {
            right_entry(root, &f.small, &format!("Delete  {}", crate::pad::hint(&[KeyCode::Delete], crate::pad::PAUSE_AT)), side(top, ITEM), DELETE_WIDTH, Shade::Bright, false, PauseButton::Delete, glyphs);
            right_entry(root, &f.small, &format!("Rename  {}", crate::pad::hint(&[KeyCode::KeyR, KeyCode::F6], crate::pad::PAUSE_AT)), side(top + ITEM, ITEM), DELETE_WIDTH, Shade::Bright, false, PauseButton::Rename, glyphs);
        }
        Some(_) => {
            root.spawn((DetailLine, Text::new("Delete this save?"), Node { display: Display::None, ..default() }));
            root.spawn(side(top, ITEM)).with_children(|t| {
                let w = f.small.font.width("Delete this save?");
                sm_text(t, &f.small, "Delete this save?", DELETE_WIDTH - w - 10.0, BASE, color(Shade::Bright));
            });
            let (yes, no) = (crate::pad::hint(&[KeyCode::KeyY, KeyCode::Enter], crate::pad::PAUSE_AT), crate::pad::hint(&[KeyCode::KeyN, KeyCode::Escape], crate::pad::PAUSE_AT));
            right_entry(root, &f.small, &format!("Yes  {yes}"), side(top + ITEM, ITEM), DELETE_WIDTH, Shade::Bright, true, PauseButton::DeleteAnswer(true), glyphs);
            right_entry(root, &f.small, &format!("No  {no}"), side(top + 2.0 * ITEM, ITEM), DELETE_WIDTH, Shade::Bright, false, PauseButton::DeleteAnswer(false), glyphs);
        }
    } }
    // With the scroll bar the rows leave room for it at their right.
    let bar = LOAD_WINDOW.marker(n, first).is_some();
    let width = if bar { LOAD_WIDTH - BAR_W - BAR_GAP } else { LOAD_WIDTH };
    window_bar(root, look, n, first, LOAD_WINDOW, from_right(RIGHT + COLUMN, LOAD_TOP, BAR_W, LOAD_WINDOW.shown as f32 * LOAD_WINDOW.row));
    for (row, (i, (path, h))) in list.saves.iter().enumerate().skip(first).take(LOAD_ROWS).enumerate() {
        let node = from_right(RIGHT + COLUMN + LOAD_WIDTH - width, LOAD_TOP + row as f32 * ITEM, width, ITEM);
        root.spawn((Button, PauseButton::LoadRow(i), boxed(node, i == selected))).with_children(|r| {
            let date = format!("{}  {}", kind_name(h.kind), crate::save::game_date(h));
            let date_left = width - f.small.font.width(&date) - 14.0;
            // The row being renamed shows the name typed, with the mark after it.
            let shown = match d.rename.as_ref().filter(|r| r.row == i) {
                Some(ask) => format!("{}{CARET}", ask.text),
                None => stem(path),
            };
            if d.rename.as_ref().is_some_and(|r| r.row == i) {
                r.spawn((RenameText, Text::new(shown.clone()), Node { display: Display::None, ..default() }));
            }
            let name = fit_text(|s| f.entry.font.width(s), &shown, date_left - 24.0);
            sm_text(r, &f.entry, &name, 10.0, crate::start_menu::entry_base(&f.entry), color(Shade::Bright));
            sm_text(r, &f.small, &date, date_left, crate::start_menu::entry_base(&f.small), color(Shade::Dim));
        });
    }
}

/// The save page: row 0 is "New Save" (allocating the next numbered slot), followed by
/// existing manual saves newest first; selecting an existing manual save shows its
/// thumbnail and details and asks to confirm overwriting it [design: #3758].
fn save_page(root: &mut ChildSpawnerCommands, d: &Drawn, look: &PauseLook, list: &LoadList, selected: usize, glyphs: &crate::pad::PadGlyphs) {
    let f = &look.faces;
    let panel = |top: f32, height: f32| from_right(RIGHT + COLUMN, top, LOAD_WIDTH, height);
    let total = 1 + list.saves.len();
    let selected = selected.min(total - 1);
    let first = crate::menu::model::keep_in_view(d.scroll, selected, total, LOAD_ROWS);
    let next_name = d.new_save_name.as_deref().unwrap_or(&list.next_name);
    let frame = Node { position_type: PositionType::Absolute, right: u(RIGHT + COLUMN + LOAD_WIDTH - THUMB_DRAWN.x - 10.0), top: u(DETAILS_TOP - THUMB_DRAWN.y - 10.0), width: u(THUMB_DRAWN.x), height: u(THUMB_DRAWN.y), ..default() };
    if let Some(save_idx) = selected.checked_sub(1) {
        match list.thumb.as_ref().filter(|(t, _)| *t == save_idx && d.thumb.is_some_and(|t| t.1)).and_then(|(_, h)| h.clone()) {
            Some(img) => {
                root.spawn((frame, ImageNode::new(img).with_mode(NodeImageMode::Stretch)));
            }
            None => {
                root.spawn((frame, BackgroundColor(Color::BLACK.with_alpha(0.5)))).with_children(|t| sm_text(t, &f.small, "No picture", 20.0, 40.0, color(Shade::Dim)));
            }
        }
        if let Some((path, h)) = list.saves.get(save_idx) {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let place = if h.location.is_empty() { "Unknown place".to_string() } else { h.location.clone() };
            let lines = [
                format!("{}, level {}", h.player_name, h.level),
                format!("{place}, {}", crate::save::game_date(h)),
                format!("Played {}", play_time(h.play_seconds)),
                format!("{}: saved {} ({})", stem(path), saved_ago(h.saved_unix, now), kind_name(h.kind)),
            ];
            for (i, line) in lines.iter().enumerate() {
                let face = if i == 0 { &f.entry } else { &f.small };
                root.spawn((DetailLine, Text::new(line.clone()), Node { display: Display::None, ..default() }));
                root.spawn(panel(DETAILS_TOP + i as f32 * DETAILS_STEP, DETAILS_STEP)).with_children(|t| sm_text(t, face, line, 10.0, 30.0, color(Shade::Bright)));
            }
        }
        // Overwrite confirmation, right of the thumbnail when asked for this save.
        if let Some((_, yes_focus)) = d.overwrite_ask.filter(|(r, _)| *r == save_idx) {
            let side = |top: f32, height: f32| from_right(RIGHT + COLUMN, top, DELETE_WIDTH, height);
            let top = DETAILS_TOP - THUMB_DRAWN.y - 10.0;
            root.spawn((DetailLine, Text::new("Overwrite this save?"), Node { display: Display::None, ..default() }));
            root.spawn(side(top, ITEM)).with_children(|t| {
                let w = f.small.font.width("Overwrite save?");
                sm_text(t, &f.small, "Overwrite save?", DELETE_WIDTH - w - 10.0, BASE, color(Shade::Bright));
            });
            let (yes, no) = (crate::pad::hint(&[KeyCode::KeyY], crate::pad::PAUSE_AT), crate::pad::hint(&[KeyCode::KeyN, KeyCode::Escape], crate::pad::PAUSE_AT));
            right_entry(root, &f.small, &format!("Yes  {yes}"), side(top + ITEM, ITEM), DELETE_WIDTH, Shade::Bright, yes_focus, PauseButton::OverwriteAnswer(true), glyphs);
            right_entry(root, &f.small, &format!("No  {no}"), side(top + 2.0 * ITEM, ITEM), DELETE_WIDTH, Shade::Bright, !yes_focus, PauseButton::OverwriteAnswer(false), glyphs);
        }
    } else {
        root.spawn((frame, BackgroundColor(Color::BLACK.with_alpha(0.5)))).with_children(|t| sm_text(t, &f.small, "New save", 20.0, 40.0, color(Shade::Dim)));
        let lines = ["New Save".to_string(), format!("Creates slot \"{next_name}\"")];
        for (i, line) in lines.iter().enumerate() {
            let face = if i == 0 { &f.entry } else { &f.small };
            root.spawn((DetailLine, Text::new(line.clone()), Node { display: Display::None, ..default() }));
            root.spawn(panel(DETAILS_TOP + i as f32 * DETAILS_STEP, DETAILS_STEP)).with_children(|t| sm_text(t, face, line, 10.0, 30.0, color(Shade::Bright)));
        }
    }
    let bar = LOAD_WINDOW.marker(total, first).is_some();
    let width = if bar { LOAD_WIDTH - BAR_W - BAR_GAP } else { LOAD_WIDTH };
    window_bar(root, look, total, first, LOAD_WINDOW, from_right(RIGHT + COLUMN, LOAD_TOP, BAR_W, LOAD_WINDOW.shown as f32 * LOAD_WINDOW.row));
    for (row, idx) in (first..total).take(LOAD_ROWS).enumerate() {
        let node = from_right(RIGHT + COLUMN + LOAD_WIDTH - width, LOAD_TOP + row as f32 * ITEM, width, ITEM);
        root.spawn((Button, PauseButton::SaveRow(idx), boxed(node, idx == selected))).with_children(|r| {
            if idx == 0 {
                sm_text(r, &f.entry, "New Save", 10.0, crate::start_menu::entry_base(&f.entry), color(Shade::Bright));
                let w = f.small.font.width(next_name);
                sm_text(r, &f.small, next_name, width - w - 14.0, crate::start_menu::entry_base(&f.small), color(Shade::Dim));
            } else if let Some((path, h)) = list.saves.get(idx - 1) {
                sm_text(r, &f.entry, &stem(path), 10.0, crate::start_menu::entry_base(&f.entry), color(Shade::Bright));
                let date = format!("{}  {}", kind_name(h.kind), crate::save::game_date(h));
                let w = f.small.font.width(&date);
                sm_text(r, &f.small, &date, width - w - 14.0, crate::start_menu::entry_base(&f.small), color(Shade::Dim));
            }
        });
    }
}

/// Queue a manual save through the regular save writer safeguards (`fnv_save::check_manual_name`,
/// `SaveConfig::path_of`, and `SaveRequest` with `SaveKind::Manual`).
fn queue_manual_save(menu: &mut SaveMenu, name: String, overwrite: bool) {
    if let Err(e) = fnv_save::check_manual_name(&name) {
        menu.status.line = format!("Cannot save: {e}");
        return;
    }
    if overwrite {
        info!("pause menu: overwriting save {name:?}");
    } else {
        info!("pause menu: saving as {name:?}");
    }
    match menu.cfg.path_of(&name) {
        Ok(path) => {
            menu.status.waiting_for = Some(path);
            menu.status.line = format!("Saving \"{name}\"...");
            menu.saves.write(crate::save::SaveRequest { name, kind: SaveKind::Manual });
        }
        Err(e) => menu.status.line = format!("Cannot save: {e}"),
    }
}

/// A line of the details, kept as text too (tests read it).
#[derive(Component)]
struct DetailLine;


type PauseOpenBlocks<'w> = (
    Option<Res<'w, crate::photo_mode::PhotoMode>>,
    Option<Res<'w, crate::live_tool::LiveTool>>,
    Option<Res<'w, crate::codemod_p3f::Phase3fBridge>>,
    Option<Res<'w, crate::codemod_p3g::Phase3gBridge>>,
    Option<Res<'w, crate::bindings::OverlayCapture>>,
);

/// The play state and the Pip-Boy a pause menu opens over ([`OverPipBoy`]).
type PauseOpenUnder<'w> = (Option<Res<'w, State<PlayState>>>, PipBoyUnder<'w>, Option<ResMut<'w, OverPipBoy>>);

#[allow(clippy::too_many_arguments)]
fn open(
    keys: crate::pad::ActionButtons<KeyCode>,
    time: AidTime,
    mut aid: ResMut<PauseAid>,
    mut paused: ResMut<Paused>,
    mut page: ResMut<Page>,
    mut view: ResMut<PauseView>,
    mut status: ResMut<PauseStatus>,
    mut next: ResMut<NextState<PlayState>>,
    wheel: Option<Res<crate::weapon_wheel::WeaponWheel>>,
    (script, mut seen, mut request): (Option<Res<crate::script::ScriptState>>, Local<u64>, ResMut<PageRequest>),
    form: Option<Res<FormOver>>,
    (photo, live_tool, phase3f, phase3g, overlay): PauseOpenBlocks<'_>,
    (state, under, over): PauseOpenUnder<'_>,
) {
    let keys = keys.snapshot();
    // The stage's clock: nothing is due before it starts (`AidTime::stage_secs`).
    let by_aid = fire(&mut aid.open, time.stage_secs().unwrap_or(f32::NEG_INFINITY));
    // ShowOff's ShowPauseMenu: each new ask opens the menu, on the page its mode names
    // (1 load, 3 settings; the others the main page) (`fnv_extender::nvse_showoff5`).
    let asked = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| (rt.game.showoff.b5.pause_asks, rt.game.showoff.b5.pause_mode));
    let by_script = match asked {
        Some((n, mode)) if n != *seen => {
            *seen = n;
            (n > 0 && !paused.0).then_some(mode)
        }
        _ => None,
    };
    if !keys.just_pressed(KeyCode::Escape) && !by_aid && by_script.is_none() {
        return;
    }
    if let Some(mode) = by_script {
        info!("pause menu: opened by ShowPauseMenu {mode}");
        request.0 = match mode {
            1 => Some(Page::Load { selected: 0 }),
            2 => Some(Page::Save { selected: 0 }),
            3 => Some(Page::Settings { selected: None }),
            _ => None,
        };
    }
    // Esc closes the weapon wheel (`crate::weapon_wheel`), photo mode (`crate::photo_mode`),
    // a live tool (`crate::live_tool`, also in the frame it closed), an open modal
    // `ui-menus` panel (`crate::codemod_p3f`), or a floating engine overlay
    // (`crate::bindings::OverlayCapture`), not the game.
    // A form such as the co-op join error keeps Esc through its dismissal frame.
    if (!no_form(form)
        || wheel.is_some_and(|w| w.holds_input())
        || photo.is_some_and(|p| p.on)
        || live_tool.is_some_and(|t| t.holds())
        || phase3f.is_some_and(|b| b.has_modal_open())
        || phase3g.is_some_and(|b| b.is_devtools_open())
        || overlay.is_some_and(|o| o.0))
        && !by_aid
        && by_script.is_none()
    {
        return;
    }
    if by_aid {
        info!("test aid NVF_PLAY_TEST_PAUSE: Esc");
    }
    info!("pause menu: open");
    let over_now = under.over();
    if let Some(mut over) = over {
        over.set_if_neq(over_now);
    }
    match (over_now, under.pip.as_deref()) {
        (OverPipBoy::Full, Some(pip)) => info!("pause menu: open over the Pip-Boy (full), {}", pipboy_at(pip)),
        (OverPipBoy::Live, Some(pip)) => info!("pause menu: open over the Pip-Boy (live), {}", pipboy_at(pip)),
        _ => {}
    }
    paused.0 = true;
    *page = Page::Main;
    view.main_selected = 0;
    view.confirm = None;
    view.delete_ask = None;
    view.rename = None;
    view.load_ask = None;
    view.overwrite_ask = None;
    view.scroll = 0;
    *status = PauseStatus::default();
    // The full Pip-Boy holds `Menu` already: going into it again would close the Pip-Boy.
    if state.is_none_or(|s| *s.get() != PlayState::Menu) {
        next.set(PlayState::Menu);
    }
}

/// The Pip-Boy's page and tab, for the log ("ITEMS Weapons").
fn pipboy_at(pip: &crate::pipboy::PipBoy) -> String {
    format!("{} {}", pip.page.title(), pip.page.tabs()[pip.tab()])
}

/// The Pip-Boy open under a pause menu opening now ([`OverPipBoy`]).
#[derive(bevy::ecs::system::SystemParam)]
struct PipBoyUnder<'w> {
    active: Option<Res<'w, crate::menu::ActiveMenu>>,
    pip: Option<Res<'w, crate::pipboy::PipBoy>>,
}

impl PipBoyUnder<'_> {
    fn over(&self) -> OverPipBoy {
        let inventory = self.active.as_ref().and_then(|a| a.0.as_ref()).is_some_and(|m| m.mode == crate::menu::model::Mode::Inventory);
        match self.pip.as_deref() {
            Some(pip) if inventory && pip.opening() => if pip.live { OverPipBoy::Live } else { OverPipBoy::Full },
            _ => OverPipBoy::No,
        }
    }
}

/// Inserted when the player pressed Back on the Load Game page (not when the page went to
/// the column for any other reason, as a world load under it does): player 2's picker in
/// split screen ends split screen on this only (`nvforever::split`).
/// A flag, not a resource, so a system reading it the same frame sees it with the page
/// change (a resource inserted by a command would arrive a sync point later).
pub static LOAD_PAGE_PICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Back on the Load Game page (see [`LOAD_PAGE_PICKED`] for a pick).
pub static LOAD_PAGE_BACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A page another menu asks the pause menu to show (the main menu's Load Game and
/// Settings, `crate::main_menu`); taken on the next frame.
#[derive(Resource, Default)]
pub struct PageRequest(pub Option<Page>);

/// Asked from the quit question: back to the main menu (nvforever starts again with
/// `--menu`).
#[derive(Message, Clone, Copy, Debug)]
pub struct MainMenuRequest;

/// The row after `selected` (`step` 1) or before it (-1) of `rows`, round the ends.
fn step_row(selected: usize, step: i32, rows: usize) -> usize {
    if rows == 0 {
        return 0;
    }
    (selected.min(rows - 1) as i32 + step).rem_euclid(rows as i32) as usize
}

/// The keys pressed this frame, with those the test aids press ([`PauseAid`]'s settings
/// verbs, `pad:<button>`): the aids go the keys' way.
struct Pressed<'a> {
    keys: &'a ButtonInput<KeyCode>,
    extra: Vec<KeyCode>,
}

impl Pressed<'_> {
    fn any(&self, ks: impl IntoIterator<Item = KeyCode>) -> bool {
        ks.into_iter().any(|k| self.keys.just_pressed(k) || self.extra.contains(&k))
    }

    fn just(&self, k: KeyCode) -> bool {
        self.any([k])
    }

    fn shift(&self) -> bool {
        self.keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
    }

    fn ctrl(&self) -> bool {
        self.keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
    }
}

/// What a row is asked to do: the one way the keys, the pointer and the test aids act on
/// a row of the settings page, whatever lists it (a tab; the search and the Changed list
/// too) [design: #1953].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowAction {
    /// Enter, Space, A or a click on the row: a switch flips, a list opens, a control waits
    /// for its new key or button; a slider only is chosen.
    Activate,
    /// Left (-1) or Right (1), or a slider's arrow: a switch flips, a slider steps, a list
    /// takes the choice beside its own.
    Step(i32),
    /// Delete (a controller's X): a control's key or button is cleared.
    Clear,
}

/// The registered rows' changes asked this frame: taken after the frame's keys, in this
/// order, as before #1953 (the test aids' order within a frame depends on it).
#[derive(Default)]
struct RowEffects {
    flips: Vec<usize>,
    steps: Vec<(usize, i32)>,
    sets: Vec<(usize, f32)>,
    picks: Vec<(usize, String)>,
    /// The Tweaks tab's Category row stepped: to the group after (1) or before (-1).
    group_step: Option<i32>,
    /// The Category row's list is to open.
    group_open: bool,
}

/// The controls' state a Controls row's action needs.
#[derive(Clone, Copy, Debug)]
struct ControlState {
    device: crate::bindings::InputDevice,
    automatic_input: bool,
    rumble: bool,
    invert: bool,
    sensitivity: f32,
    vertical: f32,
    aim_pixel_velocity: bool,
    aim: f32,
    hold_time: f32,
    double_tap: f32,
    combo_window: f32,
}

/// The first row shown with the scroll bar's track touched or dragged at `y` ([`Window::first_at`])
/// for a list of `rows` whose last first row is `last`: in `cols` columns of `per` lines onto
/// the nearest column's start, so a pointer held still keeps the window still (#8312, peer
/// review on #8315; `settle_columns` rounds by the way the window moved, which swings
/// between two column starts frame after frame while the pointer stays).
fn track_first(w: Window, rows: usize, y: f32, last: usize, cols: usize, per: usize) -> usize {
    let at = w.first_at_upto(rows, y, last);
    if cols > 1 {
        let per = per.max(1);
        ((at + per / 2) / per * per).min(last)
    } else {
        at
    }
}

/// Whether row `id` takes A and D as Left and Right (a slider, a list; a switch takes the
/// arrows only, as before).
fn takes_letters(settings: &Settings, id: RowId) -> bool {
    match id {
        RowId::Setting(i) => settings.choices(i).is_some() || settings.list().get(i).is_some_and(|s| s.slider.is_some()),
        RowId::Control(c) => matches!(c, ControlRow::Sensitivity(_) | ControlRow::Vertical(_) | ControlRow::AimSensitivity(_) | ControlRow::HoldTime | ControlRow::DoubleTap | ControlRow::ComboWindow),
        RowId::Group => true,
        RowId::Heading(_) | RowId::Package(_) => false,
    }
}

/// Whether row `id` takes a typed value (issue #6632): a registered slider not greyed, or
/// a Controls tab sensitivity (Aim Sensitivity not while Pixel Velocity Match greys it,
/// `aim_pixel_velocity`, as [`act_on_row`] and the meter's drag leave it).
fn takes_typed_value(view: &PauseView, settings: &Settings, id: RowId, aim_pixel_velocity: bool) -> bool {
    match id {
        RowId::Setting(i) => settings.list().get(i).is_some_and(|s| s.slider.is_some()) && !view_disabled(view, i),
        RowId::Control(ControlRow::AimSensitivity(_)) => !aim_pixel_velocity,
        RowId::Control(c) => matches!(c, ControlRow::Sensitivity(_) | ControlRow::Vertical(_)),
        _ => false,
    }
}

/// Put the keys in row `id`'s number (issue #6632, [`TypedValue`]) when it takes a typed
/// value; whether it does.
fn open_typed_value(view: &mut PauseView, settings: &Settings, id: RowId, aim_pixel_velocity: bool, sounds: &mut MessageWriter<crate::ui_sounds::UiSound>) -> bool {
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    if !takes_typed_value(view, settings, id, aim_pixel_velocity) {
        return false;
    }
    info!("pause menu: typing a value for {}", id.name(settings.list()));
    view.typed = Some(TypedValue { row: id, text: String::new() });
    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
    true
}

/// What a typed value does with the frame's keys (issue #6632): the text typed goes in (at
/// most [`TYPED_MOST`] characters), Backspace takes one off, Enter or a click takes it
/// (the row and the text, when anything was typed), Esc leaves the row as it was. Keys
/// after the one that closed it are dropped. `enter` and `escape` are the keys that come
/// without text (a controller's, the aids'), taken after the typing.
fn typed_value_input(view: &mut PauseView, typed: &[SearchKey], enter: bool, escape: bool, clicked: bool) -> Option<(RowId, String)> {
    let mut entry = view.typed.take()?;
    let mut close: Option<bool> = None;
    for k in typed {
        match k {
            SearchKey::Text(t) => {
                for ch in t.chars().filter(|c| !c.is_control()) {
                    if entry.text.chars().count() < TYPED_MOST {
                        entry.text.push(ch);
                    }
                }
            }
            SearchKey::Backspace => {
                entry.text.pop();
            }
            SearchKey::Enter => {
                close = Some(true);
                break;
            }
            SearchKey::Escape => {
                close = Some(false);
                break;
            }
        }
    }
    let close = close.or(if escape { Some(false) } else if enter || clicked { Some(true) } else { None });
    match close {
        None => {
            view.typed = Some(entry);
            None
        }
        Some(false) => {
            info!("pause menu: typed value left");
            None
        }
        Some(true) if entry.text.trim().is_empty() => {
            info!("pause menu: typed value left (nothing typed)");
            None
        }
        Some(true) => Some((entry.row, entry.text)),
    }
}

/// The sensitivity (a multiple of the game's) that `text`, typed into a Controls tab
/// sensitivity row as a percentage ("150" or "150%"), names: on the sliders' steps and in
/// their range (`crate::bindings::step_sensitivity`, issue #6632). `None`: no number.
fn typed_sensitivity(text: &str) -> Option<f32> {
    let m = nvf_settings_layout::menu::typed_percent(text)?;
    Some(crate::bindings::step_sensitivity(m.max(0.0), 0))
}

/// Take the value typed into a row (issue #6632): a registered slider's through
/// `crate::settings::set_slider` (greyed: nothing), a sensitivity's through its own setter
/// (Aim Sensitivity greyed by Pixel Velocity Match, `aim_pixel_velocity`: nothing);
/// a text the row cannot read changes nothing and the log says so.
fn take_typed_value((row, text): (RowId, String), settings: &Settings, aim_pixel_velocity: bool, commands: &mut Commands, sounds: &mut MessageWriter<crate::ui_sounds::UiSound>) {
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    let refused = |key: &str| info!("pause menu: typed value \"{text}\" not taken by {key}: not a value it shows");
    match row {
        RowId::Setting(i) => {
            let Some(s) = settings.list().get(i).copied() else { return };
            let Some(slider) = s.slider else { return };
            match crate::settings::typed_slider(&slider, &text, on_page) {
                Some(v) => {
                    info!("pause menu: typed value \"{text}\" for {}: {}", s.key, slider.text(v));
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
                    commands.queue(move |world: &mut World| {
                        crate::settings::set_slider(world, i, v);
                    });
                }
                None => refused(s.key),
            }
        }
        RowId::Control(ControlRow::AimSensitivity(_)) if aim_pixel_velocity => {
            info!("pause menu: typed value \"{text}\" not taken: Aim Sensitivity is greyed (Pixel Velocity Match)");
        }
        RowId::Control(c @ (ControlRow::Sensitivity(_) | ControlRow::Vertical(_) | ControlRow::AimSensitivity(_))) => {
            let Some(m) = typed_sensitivity(&text) else { return refused(&c.name()) };
            info!("pause menu: typed value \"{text}\" for {}: {}", c.name(), crate::bindings::sensitivity_text(m));
            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
            commands.queue(move |world: &mut World| match c {
                ControlRow::Vertical(_) => crate::bindings::set_vertical(world, m),
                ControlRow::AimSensitivity(_) => crate::bindings::set_aim_sensitivity(world, m),
                _ => crate::bindings::set_sensitivity(world, m),
            });
        }
        _ => {}
    }
}

/// Do `action` on row `id` ([`RowAction`]).
#[allow(clippy::too_many_arguments)]
fn act_on_row(id: RowId, action: RowAction, settings: &Settings, launch: Option<&crate::codemods::Launch>, view: &mut PauseView, fx: &mut RowEffects, controls: ControlState, listening: &mut Listening, commands: &mut Commands, sounds: &mut MessageWriter<crate::ui_sounds::UiSound>) {
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    use RowAction::{Activate, Clear, Step};
    let flipped = UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped };
    match id {
        RowId::Package(i) => {
            if let (Some(launch), Activate) = (launch, action) {
                view.code_mods.activate_row(launch, i, commands);
            }
        }
        RowId::Setting(i) if settings.choices(i).is_some() => match action {
            Activate => {
                open_dropdown(view, i);
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Picked });
            }
            Step(s) => {
                if let Some(name) = neighbour(view, i, s) {
                    fx.picks.push((i, name));
                }
            }
            Clear => {}
        },
        RowId::Setting(i) if settings.list().get(i).is_some_and(|s| s.slider.is_some()) => {
            if let Step(s) = action {
                fx.steps.push((i, s));
            }
        }
        RowId::Setting(i) => {
            if action != Clear && i < settings.list().len() {
                fx.flips.push(i);
            }
        }
        RowId::Control(c) => match (c, action) {
            (ControlRow::AutomaticInput, Activate | Step(_)) => {
                let on = !controls.automatic_input;
                commands.queue(move |world: &mut World| crate::bindings::set_automatic_input_switching(world, on));
                sounds.write(flipped);
            }
            (ControlRow::Device, Activate | Step(_)) => {
                let d = controls.device.other();
                commands.queue(move |world: &mut World| crate::bindings::set_device(world, d));
                sounds.write(flipped);
            }
            // A greyed binding (Sprint with its switch off) cannot be rebound or
            // cleared; why is in its note.
            (ControlRow::Binding(..), Activate | Clear) if view.drawn.as_ref().and_then(|d| d.control_greyed(c)).is_some() => {}
            (ControlRow::Binding(k, _), Activate) => {
                listening.0 = Some((k, controls.device));
                let what = if controls.device == crate::bindings::InputDevice::Controller { "controller button" } else { "key" };
                info!("controls: {} waits for its new {what}", crate::bindings::Bindings::name(k));
            }
            (ControlRow::Binding(k, _), Clear) => {
                commands.queue(move |world: &mut World| crate::bindings::clear_binding(world, k));
                sounds.write(flipped);
            }
            (ControlRow::Invert, Activate | Step(_)) => {
                let on = !controls.invert;
                commands.queue(move |world: &mut World| crate::bindings::set_invert_y(world, on));
                sounds.write(flipped);
            }
            (ControlRow::Rumble, Activate | Step(_)) => {
                let on = !controls.rumble;
                commands.queue(move |world: &mut World| crate::bindings::set_rumble(world, on));
                sounds.write(flipped);
            }
            // The timings step through their choices; A steps on, wrapping [design].
            (ControlRow::HoldTime | ControlRow::DoubleTap | ControlRow::ComboWindow, Activate | Step(_)) => {
                use crate::bindings::TimingRow;
                let (row, now) = match c {
                    ControlRow::HoldTime => (TimingRow::Hold, controls.hold_time),
                    ControlRow::DoubleTap => (TimingRow::Double, controls.double_tap),
                    _ => (TimingRow::Combo, controls.combo_window),
                };
                let to = step_choice(now, row.choices(), if let Step(s) = action { s } else { 1 }, action == Activate);
                commands.queue(move |world: &mut World| crate::bindings::set_timing(world, row, to));
                sounds.write(flipped);
            }
            (ControlRow::Sensitivity(_), Step(s)) => {
                let m = crate::bindings::step_sensitivity(controls.sensitivity, s);
                commands.queue(move |world: &mut World| crate::bindings::set_sensitivity(world, m));
                sounds.write(flipped);
            }
            (ControlRow::Vertical(_), Step(s)) => {
                let m = crate::bindings::step_sensitivity(controls.vertical, s);
                commands.queue(move |world: &mut World| crate::bindings::set_vertical(world, m));
                sounds.write(flipped);
            }
            (ControlRow::AimPixelVelocity(_), Activate | Step(_)) => {
                let on = !controls.aim_pixel_velocity;
                commands.queue(move |world: &mut World| crate::bindings::set_aim_pixel_velocity(world, on));
                sounds.write(flipped);
            }
            (ControlRow::AimSensitivity(_), Step(_)) if controls.aim_pixel_velocity => {}
            (ControlRow::AimSensitivity(_), Step(s)) => {
                let m = crate::bindings::step_sensitivity(controls.aim, s);
                commands.queue(move |world: &mut World| crate::bindings::set_aim_sensitivity(world, m));
                sounds.write(flipped);
            }
            _ => {}
        },
        // A category: Enter and a click open or close it, Left closes, Right opens [design:
        // the menu overhaul, owner 2026-11-15].
        RowId::Heading(p) => {
            // On the search and the Changed list a place, for this run only.
            let crumb = !matches!(view.scope, SettingsScope::Tab(_));
            let now = if crumb { view.folding.crumb_open(&p) } else { view.folding.is_open(&p) };
            let open = match action {
                Activate => !now,
                Step(s) => s > 0,
                Clear => return,
            };
            let changed = if crumb { view.folding.put_crumb(&p, open) } else { view.folding.put(&p, open) };
            if changed {
                info!("pause menu: category {} {}", p.path(), if open { "opened" } else { "closed" });
                sounds.write(flipped);
            }
        }
        // The Tweaks tab's Category row: Enter or a click opens the list of its groups,
        // Left and Right step [design: owner 2026-11-15, the fifth build: "it switches to the
        // next category but does not open"].
        RowId::Group => match action {
            Activate => {
                fx.group_open = true;
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Picked });
            }
            Step(s) => fx.group_step = Some(s),
            Clear => {}
        },
    }
}

/// Show what `scope` lists on its first row (the scope's window from its top when it is
/// another than the one shown).
fn show_scope(page: &mut Page, view: &mut PauseView, scope: SettingsScope) {
    enter_view(page, view);
    show_scope_in(page, view, scope);
}

/// Coming to the settings page the first time (whichever way: the column's entry, a search
/// jump, a test aid): in the view the Settings View row says (#7674); later visits keep the
/// view it was left in.
fn enter_view(page: &Page, view: &mut PauseView) {
    if !matches!(*page, Page::Settings { .. }) && !view.view_seeded {
        view.advanced_view = view.view_mode == 1;
        view.view_seeded = true;
    }
}

/// [`show_scope`] in the view shown now.
fn show_scope_in(page: &mut Page, view: &mut PauseView, scope: SettingsScope) {
    if view.scope != scope || !matches!(*page, Page::Settings { .. }) {
        view.scroll = 0;
    }
    if scope != SettingsScope::Search {
        close_search(view);
    }
    view.scope = scope;
    view.focus = SettingsFocus::Rows;
    *page = Page::Settings { selected: None };
}

/// Show row `id` chosen, on its tab.
fn show_row(page: &mut Page, view: &mut PauseView, layout: &ResolvedLayout, id: RowId) {
    enter_view(page, view);
    show_scope_in(page, view, SettingsScope::Tab(crate::settings_view::home_tab(layout, id)));
    *page = Page::Settings { selected: Some(id) };
}

/// The settings page's Defaults: on the Changed list exactly its rows, on the Controls tab
/// the controls' keys (or buttons) and the tab's registered rows, elsewhere every
/// registered row (module notes).
fn defaults(view: &PauseView, layout: &ResolvedLayout, list: &[Setting], commands: &mut Commands, sounds: &mut MessageWriter<crate::ui_sounds::UiSound>) {
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    if view.scope == codemod_settings::SCOPE {
        return;
    }
    if view.scope == SettingsScope::Changed {
        changed_defaults(view, list, commands);
        sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
        return;
    }
    if view.scope == SettingsScope::Tab(CONTROLS_TAB) {
        commands.queue(crate::bindings::reset);
        if let Some(d) = view.defaults.clone() {
            let rows: Vec<usize> = layout.tab(CONTROLS_TAB).map(|t| t.sections.iter().flat_map(|s| s.rows.iter().copied()).collect()).unwrap_or_default();
            commands.queue(move |world: &mut World| {
                for i in rows {
                    if let Some(v) = d.get(i) {
                        crate::settings::restore(world, i, *v);
                    }
                }
            });
        }
        sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
    } else if let Some(d) = view.defaults.clone() {
        info!("pause menu: settings back to their defaults");
        // Twice over, so a row its parent held greyed (`settings_layout::NEEDS`) goes back
        // once the parent has.
        commands.queue(move |world: &mut World| {
            for _ in 0..2 {
                for (i, v) in d.iter().enumerate() {
                    crate::settings::restore(world, i, *v);
                }
            }
        });
        sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
    }
}

/// Defaults on the Changed list: the rows it lists now, hidden ones too, each put back as
/// Defaults would (`crate::settings::restore`; the Controls rows by
/// `crate::bindings::restore_rows`, without a swap), no other row touched [design: #1953
/// point 6]. Twice over the registered rows, so a row another one held disabled (the
/// anti-aliasing under FSR) goes back once that one has; a row still disabled stays as it
/// is and stays listed.
fn changed_defaults(view: &PauseView, list: &[Setting], commands: &mut Commands) {
    let ids = view.found.changed.clone();
    info!("pause menu: changed defaults; keys {}", ids.iter().map(|id| id.name(list)).collect::<Vec<_>>().join(","));
    let d = view.defaults.clone().unwrap_or_default();
    let rows: Vec<usize> = ids
        .iter()
        .filter_map(|id| match id {
            RowId::Setting(i) => Some(*i),
            RowId::Control(_) | RowId::Heading(_) | RowId::Group | RowId::Package(_) => None,
        })
        .collect();
    let controls: Vec<ControlRow> = ids
        .iter()
        .filter_map(|id| match id {
            RowId::Control(c) => Some(*c),
            RowId::Setting(_) | RowId::Heading(_) | RowId::Group | RowId::Package(_) => None,
        })
        .collect();
    commands.queue(move |world: &mut World| {
        for _ in 0..2 {
            for &i in &rows {
                if let Some(v) = d.get(i) {
                    crate::settings::restore(world, i, *v);
                }
            }
        }
        crate::bindings::restore_rows(world, &controls);
    });
}

/// Put the keys in the search's box over the rows, whatever is listed: a tab or the Changed
/// list stays listed until a letter is typed [design: #6625].
fn focus_search(view: &mut PauseView) {
    if view.focus != SettingsFocus::SearchText {
        view.focus = SettingsFocus::SearchText;
        info!("pause menu: the keys in the search box");
    }
}

/// The rail's line for what is listed; on the search's results, the line of what the
/// search came from [design: #6625].
fn rail_line(view: &PauseView) -> RailItem {
    RailItem::of(view.scope)
        .or_else(|| view.search.from.and_then(|(scope, _, _)| RailItem::of(scope)))
        .unwrap_or(RailItem::Tab(crate::settings_layout::TAB_ORDER[0]))
}

/// List the search's results with the keys in its text, noting what was listed for Esc
/// (or the last letter taken off) to go back to; on the search already, the keys go back
/// to its text [design: #1953, #6625].
fn open_search(view: &mut PauseView, selected: Option<RowId>) {
    if view.search.from.is_none() {
        view.search = SearchState { from: Some((view.scope, selected, view.scroll)), ..default() };
        view.scroll = 0;
        info!("pause menu: search open");
    }
    view.scope = SettingsScope::Search;
    view.focus = SettingsFocus::SearchText;
}

/// The settings page opened from the column (or the main menu, a script): where it was
/// left this run, its row and first line ([`PauseView::last`]); the first time, on the tab
/// the INI keeps (`kept`, [`SettingsTabStore`]) or the first tab [design: #1953, the fork
/// owner's request 2026-11-09]. A remembered row no longer listed gives way to the tab's
/// first row (`crate::settings_view::normalize`).
fn open_settings(page: &mut Page, view: &mut PauseView, kept: Option<&'static str>) {
    let (scope, selected, scroll) = view.last.unwrap_or((kept.map_or_else(SettingsScope::default, SettingsScope::Tab), None, 0));
    show_scope(page, view, scope);
    view.scroll = scroll;
    // The window as it was left: its row counts as followed, so it is not pulled back up
    // to its heading (a row gone since is followed anew by `normalize`).
    view.followed = selected;
    *page = Page::Settings { selected };
}

/// Note where the settings page is ([`PauseView::last`]): on the search, what it came
/// from (its text is not kept).
fn remember(view: &mut PauseView, selected: Option<RowId>) {
    view.last = Some(match view.search.from {
        Some(from) if view.scope == SettingsScope::Search => from,
        _ => (view.scope, selected, view.scroll),
    });
}

/// The INI section and key the settings page's tab is kept under, beside the other UI
/// switches (`[UI] TileMenus`, `crate::tiles::vanilla`) [design: #1953].
pub const TAB_SECTION: &str = crate::tiles::vanilla::SECTION;
pub const TAB_KEY: &str = "SettingsTab";
/// The categories opened or closed against their default ([`Folding::to_ini`]) and the
/// Tweaks tab's group shown, beside the tab [design: the menu overhaul, owner 2026-11-15:
/// "collapsing stays however the user left it"].
pub const FOLDING_KEY: &str = "SettingsCategories";
pub const GROUP_KEY: &str = "SettingsTweaksCategory";

/// The settings page's tab kept across runs (Continue and a save's load start NVForever
/// again): read once at start from `[UI] SettingsTab=` of the INI the settings page uses
/// (`crate::settings::SettingsFile`: an unattended run in the player's own home reads and
/// writes none), written when the tab shown changes, by its English name; an unknown or
/// missing name opens the first tab [design: #1953].
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct SettingsTabStore {
    pub path: Option<PathBuf>,
    pub tab: Option<String>,
    /// The categories' state and the Tweaks group as last kept or read ([`FOLDING_KEY`],
    /// [`GROUP_KEY`]).
    pub folding: Option<(String, String)>,
}

impl SettingsTabStore {
    /// The tab `t` shown: kept in the INI when it is not the one kept already.
    fn keep(&mut self, t: &str) {
        if self.tab.as_deref() == Some(t) {
            return;
        }
        self.tab = Some(t.to_string());
        let Some(path) = self.path.clone() else { return };
        match write_ui(&path, TAB_KEY, t) {
            Ok(()) => info!("settings page: [{TAB_SECTION}] {TAB_KEY}={t} kept in {}", path.display()),
            Err(e) => warn!("settings page: [{TAB_SECTION}] {TAB_KEY} not kept: {e}"),
        }
    }

    /// The categories' state `f` now: kept in the INI when it is not what is kept already.
    fn keep_folding(&mut self, f: &Folding) {
        let now = (f.to_ini(), f.group.clone().unwrap_or_default());
        if self.folding.as_ref() == Some(&now) || (self.folding.is_none() && now == (String::new(), String::new())) {
            return;
        }
        self.folding = Some(now.clone());
        let Some(path) = self.path.clone() else { return };
        for (key, value) in [(FOLDING_KEY, &now.0), (GROUP_KEY, &now.1)] {
            match write_ui(&path, key, value) {
                Ok(()) => info!("settings page: [{TAB_SECTION}] {key}={value} kept in {}", path.display()),
                Err(e) => warn!("settings page: [{TAB_SECTION}] {key} not kept: {e}"),
            }
        }
    }
}

/// `[UI] <key>=<value>` written into the INI at `path`, its other lines kept.
fn write_ui(path: &Path, key: &str, value: &str) -> Result<(), String> {
    fnv_install::guard_write(path, None).map_err(|e| e.to_string())?;
    let old = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, fnv_install::ini_set(&old, TAB_SECTION, key, value)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Read the kept tab, the categories' state and the Tweaks group at start (module notes).
fn read_settings_tab(file: Option<Res<crate::settings::SettingsFile>>, mut store: ResMut<SettingsTabStore>, view: Option<ResMut<PauseView>>) {
    let Some(path) = file.and_then(|f| f.0.clone()) else { return };
    let text = std::fs::read_to_string(&path).ok();
    let get = |key: &str| text.as_deref().and_then(|t| fnv_install::ini_get(t, TAB_SECTION, key)).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let tab = get(TAB_KEY);
    if let Some(t) = &tab {
        info!("settings page: [{TAB_SECTION}] {TAB_KEY}={t} read from {}", path.display());
    }
    let (fold, group) = (get(FOLDING_KEY).unwrap_or_default(), get(GROUP_KEY).unwrap_or_default());
    if !fold.is_empty() || !group.is_empty() {
        info!("settings page: [{TAB_SECTION}] {FOLDING_KEY}={fold}, {GROUP_KEY}={group} read from {}", path.display());
    }
    if let Some(mut view) = view {
        view.folding = Folding { set: Folding::from_ini(&fold), group: (!group.is_empty()).then_some(group.clone()), crumbs: std::mem::take(&mut view.folding.crumbs) };
    }
    let folding = (!fold.is_empty() || !group.is_empty()).then_some((fold, group));
    *store = SettingsTabStore { path: Some(path), tab, folding };
}

/// Esc, Back or the rail's Back on the search: the search closed and what was listed when
/// it opened shown again, its first line too, the keys on its rows; the row chosen then.
fn leave_search(view: &mut PauseView, sounds: &mut MessageWriter<crate::ui_sounds::UiSound>) -> Option<RowId> {
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    let sel = back_from_search(view);
    view.focus = SettingsFocus::Rows;
    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Back });
    sel
}

/// The search closed and what was listed when it opened shown again, its first line too;
/// the keys stay where they are (the last letter taken off leaves them in the box)
/// [design: #6625]. The row chosen then.
fn back_from_search(view: &mut PauseView) -> Option<RowId> {
    match close_search(view) {
        Some((scope, sel, scroll)) => {
            view.scope = scope;
            view.scroll = scroll;
            sel
        }
        // Only the keys in an empty box: what is listed stays.
        None => {
            if view.scope == SettingsScope::Search {
                view.scope = SettingsScope::default();
                view.scroll = 0;
            }
            None
        }
    }
}

/// Close the search, its text cleared; what was listed when it opened (`None`: it was not
/// open).
fn close_search(view: &mut PauseView) -> Option<(SettingsScope, Option<RowId>, usize)> {
    let from = view.search.from.take();
    if from.is_some() {
        info!("pause menu: search closed");
    }
    view.search = SearchState::default();
    from
}

/// The search's rows for its text, worked out again when the text, the language or the
/// registry changed.
fn refresh_search(view: &mut PauseView, layout: &ResolvedLayout, list: &[Setting]) {
    let key = (view.search.query.clone(), fnv_util::words::generation(), list.len());
    if view.search.key.as_ref() != Some(&key) {
        view.found.search = crate::settings_view::search(layout, list, &view.search.query, control_words);
        view.search.key = Some(key);
    }
}

/// The choice `step` places from `now` among `choices` (the nearest when `now` is none of
/// them); past either end it stops, or with `wrap` goes round.
fn step_choice(now: f32, choices: &[f32], step: i32, wrap: bool) -> f32 {
    let n = choices.len() as i32;
    let at = choices.iter().enumerate().min_by(|a, b| (a.1 - now).abs().total_cmp(&(b.1 - now).abs())).map_or(0, |(i, _)| i as i32);
    let to = if wrap { (at + step).rem_euclid(n) } else { (at + step).clamp(0, n - 1) };
    choices[to as usize]
}

/// The search's words for a Controls row: its label and note as the page shows them for
/// the row's device, and its name in the INI (`Jump`, `Invert Y`) [design: #1953; the
/// rows are not registered settings, so this stands in for their label and note].
fn control_words(c: ControlRow) -> String {
    use crate::bindings::InputDevice;
    let controller = matches!(c, ControlRow::Binding(_, InputDevice::Controller) | ControlRow::Sensitivity(InputDevice::Controller) | ControlRow::Vertical(InputDevice::Controller) | ControlRow::AimPixelVelocity(InputDevice::Controller) | ControlRow::AimSensitivity(InputDevice::Controller) | ControlRow::Rumble | ControlRow::HoldTime | ControlRow::DoubleTap | ControlRow::ComboWindow);
    let d = Drawn { device: ("", controller), ..default() };
    let (label, _) = control_line(&d, c);
    let key = match c {
        ControlRow::Binding(k, _) => crate::bindings::Bindings::name(k),
        ControlRow::HoldTime => "Hold Time",
        ControlRow::DoubleTap => "Double Tap Window",
        ControlRow::ComboWindow => "Combo Window",
        ControlRow::AimPixelVelocity(InputDevice::Controller) => "Stick Aim Pixel Velocity Match",
        ControlRow::AimPixelVelocity(InputDevice::KeyboardMouse) => "Mouse Aim Pixel Velocity Match",
        ControlRow::Device | ControlRow::AutomaticInput | ControlRow::Invert | ControlRow::Sensitivity(_) | ControlRow::Vertical(_) | ControlRow::AimSensitivity(_) | ControlRow::Rumble => label,
    };
    let note = row_note(&[], RowId::Control(c), &d);
    crate::settings_view::haystack(&[label, note.as_str(), key])
}

/// The search's keys among `events` (pressed, repeats too), in their order: Backspace,
/// Enter, Esc, and the text of the others unless Ctrl, Alt or the logo key is held
/// (`modifiers`); a control character or text the game's fonts cannot draw is left out (as
/// the console's) [design: #1953].
fn search_keys(events: &[KeyboardInput], modifiers: bool) -> Vec<SearchKey> {
    events
        .iter()
        .filter(|k| k.state.is_pressed())
        .filter_map(|k| match &k.logical_key {
            Key::Backspace => Some(SearchKey::Backspace),
            Key::Enter => Some(SearchKey::Enter),
            Key::Escape => Some(SearchKey::Escape),
            _ if modifiers => None,
            _ => k.text.as_deref().filter(|t| !t.is_empty() && t.chars().all(|ch| !ch.is_control()) && fnv_util::text::encodable(t)).map(|t| SearchKey::Text(t.to_string())),
        })
        .collect()
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CaptureText;

/// Text boxes that take the keyboard: a form, the live tool, the character creator, the co-op chat line.
type TypingOver<'w> = (Option<Res<'w, FormOver>>, Option<Res<'w, crate::live_tool::LiveTool>>, Option<Res<'w, crate::creator::CreatorMenu>>, Option<Res<'w, crate::coop_chat::ChatLine>>);

/// Every frame, open or not, so nothing typed before the search opened comes in later:
/// the keyboard's messages read, the search's keys kept for the pause menu while the
/// search is open, and the keyboard held for it then ([`crate::bindings::KeyboardCapture`])
/// [design: #1953].
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn collect_search_keys(
    (mut typed, switching): (MessageReader<KeyboardInput>, Option<Res<crate::pad::SwitchingInput>>),
    keys: crate::pad::ActionButtons<KeyCode>,
    paused: Option<Res<Paused>>,
    page: Option<Res<Page>>,
    view: Option<Res<PauseView>>,
    (form, live_tool, creator, chat): TypingOver,
    mut out: ResMut<SearchKeys>,
    mut capture: ResMut<crate::bindings::KeyboardCapture>,
) {
    let keys = keys.snapshot();
    let events: Vec<KeyboardInput> = typed.read().filter(|e| switching.as_ref().is_none_or(|s| s.allows(e))).cloned().collect();
    // The settings page's search or typed value, or the load page's rename prompt (module notes).
    let open = paused.is_some_and(|p| p.0) && page.zip(view).is_some_and(|(p, v)| match *p {
        Page::Settings { .. } => v.scope == SettingsScope::Search || v.focus == SettingsFocus::SearchText || v.typed.is_some() || (v.scope == codemod_settings::SCOPE && v.code_mods.editing()),
        Page::Load { .. } => v.rename.is_some(),
        _ => false,
    });
    let modifiers = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::AltRight, KeyCode::SuperLeft, KeyCode::SuperRight]);
    out.0 = if open { search_keys(&events, modifiers) } else { Vec::new() };
    // A live tool's text field (nvforever's visual preset editor) or the character creator's
    // preset name box holds the keys too. So does the co-op chat line (`crate::coop_chat`).
    let typing = live_tool.is_some_and(|t| t.typing()) || creator.is_some_and(|c| c.is_typing()) || chat.is_some_and(|c| c.open);
    capture.set_if_neq(crate::bindings::KeyboardCapture(open || form.is_some_and(|f| f.0) || typing));
}

/// A key the pause menu aid presses: its code, what it types and its text.
fn aid_key(code: KeyCode, logical_key: Key, text: Option<&str>) -> KeyboardInput {
    KeyboardInput { key_code: code, logical_key, state: ButtonState::Pressed, text: text.map(Into::into), repeat: false, window: Entity::PLACEHOLDER }
}

/// `type:<text>`'s keys: each character's key with its text (an unknown key for a
/// character without one of its own).
fn typed_keys(text: &str) -> Vec<KeyboardInput> {
    text.chars()
        .map(|ch| {
            let t = ch.to_string();
            match ch {
                ' ' => aid_key(KeyCode::Space, Key::Space, Some(" ")),
                _ => {
                    let code = match crate::test_aid::real_input(&t) {
                        Ok((crate::test_aid::RealInput::Key(k), _)) => k,
                        _ => KeyCode::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified),
                    };
                    aid_key(code, Key::Character(t.as_str().into()), Some(t.as_str()))
                }
            }
        })
        .collect()
}

/// The aid's keys as the window's messages, before Bevy reads them, so every reader of
/// the keys (the search's text, the keys' state, the game's controls) has them this frame;
/// each let go the next frame.
fn type_aid(mut aid: ResMut<PauseInputAid>, mut out: MessageWriter<KeyboardInput>, windows: Query<Entity, With<bevy::window::PrimaryWindow>>) {
    let aid = &mut *aid;
    if aid.keys.is_empty() && aid.up.is_empty() {
        return;
    }
    let window = windows.single().unwrap_or(Entity::PLACEHOLDER);
    for k in std::mem::take(&mut aid.up) {
        out.write(k);
    }
    for k in std::mem::take(&mut aid.keys) {
        let k = KeyboardInput { window, ..k };
        aid.up.push(KeyboardInput { state: ButtonState::Released, text: None, ..k.clone() });
        out.write(k);
    }
}

/// Whether the drawn button `b` is what `at` names.
fn points_at(at: &PointAt, b: PauseButton, list: &[Setting]) -> bool {
    match (at, b) {
        (PointAt::Button(x), b) => *x == b,
        (PointAt::Tab(name), PauseButton::Rail(RailItem::Tab(t))) => t.eq_ignore_ascii_case(name),
        (PointAt::Row(key), PauseButton::Row(id)) => id.name(list) == *key,
        (PointAt::Value(key), PauseButton::SliderValue(id)) => id.name(list) == *key,
        (PointAt::Choice(k), PauseButton::Choice(_, c)) => c == *k,
        _ => false,
    }
}

/// `point:<target>`: `search`, `search-field`, `changed`, `defaults`, `back`,
/// `heading-up`, `heading-down`, `report` ("Report a bug"), `tab:<name>`, `row:<key>` (a Controls row by its name,
/// `bind:Jump`), `value:<key>` (a slider's number, issue #6632), `choice:<n>` (the open
/// dropdown's, from 0).
fn parse_point(t: &str) -> Option<PointAt> {
    let t = t.trim();
    Some(match t {
        "search" | "search-field" => PointAt::Button(PauseButton::SearchField),
        "changed" => PointAt::Button(PauseButton::Rail(RailItem::Changed)),
        "defaults" => PointAt::Button(PauseButton::Defaults),
        "back" => PointAt::Button(PauseButton::Back),
        "heading-up" => PointAt::Button(PauseButton::HeadingStep(-1)),
        "heading-down" => PointAt::Button(PauseButton::HeadingStep(1)),
        "report" => PointAt::Button(PauseButton::Report),
        _ => {
            if let Some(n) = t.strip_prefix("tab:") {
                PointAt::Tab(n.trim().to_string())
            } else if let Some(k) = t.strip_prefix("row:") {
                PointAt::Row(k.trim().to_string())
            } else if let Some(k) = t.strip_prefix("value:") {
                PointAt::Value(k.trim().to_string())
            } else {
                PointAt::Choice(t.strip_prefix("choice:")?.trim().parse().ok()?)
            }
        }
    })
}

/// The aid's pointer: onto the middle of the button drawn for its target (as laid out
/// last frame), and the left button pressed and let go, after Bevy read the real input
/// and before the UI looks under the pointer (as `crate::wait`'s pointer aid).
fn pointer_aid(
    mut aid: ResMut<PauseInputAid>,
    buttons: Query<(&PauseButton, &UiGlobalTransform, &ComputedNode)>,
    settings: Option<Res<Settings>>,
    mut windows: Query<&mut bevy::window::Window, With<bevy::window::PrimaryWindow>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
) {
    if aid.pointer.is_empty() {
        return;
    }
    let list = settings.as_ref().map_or(&[][..], |s| s.list());
    for step in std::mem::take(&mut aid.pointer) {
        match step {
            PointerStep::Point(name, at) => {
                let found = buttons.iter().find(|(b, _, n)| points_at(&at, **b, list) && n.size().x > 0.0).map(|(_, t, _)| t.translation);
                match (found, windows.single_mut()) {
                    (Some(p), Ok(mut w)) => {
                        w.set_physical_cursor_position(Some(p.as_dvec2()));
                        info!("pause menu: the pointer on {name}");
                    }
                    _ => warn!("NVF_PLAY_TEST_PAUSE_MENU: \"point:{name}\": nothing drawn there"),
                }
            }
            PointerStep::Press => mouse.press(MouseButton::Left),
            PointerStep::Release => mouse.release(MouseButton::Left),
        }
    }
}

/// `layout`: the tabs and every registered row's place, in the page's order.
fn log_layout(list: &[Setting], layout: &ResolvedLayout) {
    info!("settings layout: tabs {}", layout.tab_names().join(", "));
    for i in layout.ordered_settings() {
        if let (Some(s), Some(p)) = (list.get(i), layout.placement_of(i)) {
            info!("settings layout: {} -> {}", s.key, p.path());
        }
    }
    info!("settings layout: {} row(s) in {} tab(s), {} not in the table", list.len(), layout.tabs.len(), layout.unnamed());
}

/// `inspect`: what the settings page lists and shows (module notes).
fn log_inspect(list: &[Setting], view: &PauseView, selected: Option<RowId>, entries: &[ViewEntry], rail: &[RailItem]) {
    let lines = view.lines();
    let first = view.scroll.min(view.window_last(entries.len()));
    let drawn = crate::settings_view::drawn_slots(entries, first, lines);
    let focus = match view.focus {
        SettingsFocus::Rows => "rows".to_string(),
        SettingsFocus::Rail(r) => format!("rail ({})", r.name()),
        SettingsFocus::SearchText => "search text".to_string(),
    };
    let chosen = selected.map_or_else(|| "none".to_string(), |id| id.name(list));
    info!("pause menu: inspect: {}, keys on the {focus}, selected {chosen}, lines {}-{} of {}", view.scope.name(), drawn.start + usize::from(!drawn.is_empty()), drawn.end, entries.len());
    info!("pause menu: inspect: window {lines} lines, {} drawn", drawn.len());
    let line = |e: &ViewEntry| match e {
        ViewEntry::Heading(p) | ViewEntry::Crumb(p) => format!("[{}]", p.path()),
        ViewEntry::Row(id) => id.name(list),
        ViewEntry::Gap => String::new(),
    };
    info!("pause menu: inspect: shown {}", entries[drawn].iter().map(line).collect::<Vec<_>>().join(", "));
    let rows: Vec<String> = entries.iter().filter(|e| matches!(e, ViewEntry::Row(_))).map(line).collect();
    info!("pause menu: inspect: rows {}", rows.join(","));
    // The words drawn: the rail's, the search's box (on every tab) and the headings'
    // (translated), or the empty list's.
    let mut words: Vec<String> = rail.iter().filter(|r| !matches!(r, RailItem::Defaults | RailItem::Back)).map(|r| rail_label(*r).to_string()).collect();
    words.push(format!("{}: {}", tr(SEARCH), view.search.query));
    let crumbs = !matches!(view.scope, SettingsScope::Tab(_));
    words.extend(entries.iter().filter_map(|e| match e {
        ViewEntry::Heading(p) | ViewEntry::Crumb(p) => Some(heading_words(*p, crumbs)),
        ViewEntry::Row(_) | ViewEntry::Gap => None,
    }));
    if entries.is_empty() {
        words.push(tr(empty_words(view.scope)).to_string());
    }
    info!("pause menu: inspect: words {}", words.join(" | "));
    info!("pause menu: inspect: hovered {}", view.rail_hover.map_or("none", |r| r.name()));
    info!("pause menu: inspect: back {}", back_label());
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn choose(
    keys: crate::pad::ActionButtons<KeyCode>,
    time: AidTime,
    mut aid: ResMut<PauseAid>,
    paused: Res<Paused>,
    mut page: ResMut<Page>,
    mut view: ResMut<PauseView>,
    settings: Res<Settings>,
    buttons: Query<(&PointerState, &PauseButton), Changed<PointerState>>,
    resume: Res<crate::graphics_resume::GraphicsResume>,
    mut exit: MessageWriter<AppExit>,
    mut commands: Commands,
    mut sounds: MessageWriter<crate::ui_sounds::UiSound>,
    mut menu: SaveMenu,
    (mut request, main_menu, intro, mut to_main, mouse, typed_in, mut input_aid, mut mods_page, script): (
        ResMut<PageRequest>,
        Option<Res<crate::main_menu::MainMenu>>,
        Option<Res<crate::intro::Intro>>,
        MessageWriter<MainMenuRequest>,
        crate::pad::ActionButtons<MouseButton>,
        Option<Res<SearchKeys>>,
        Option<ResMut<PauseInputAid>>,
        Option<ResMut<crate::tiles::mods::ModsPage>>,
        Option<Res<crate::script::ScriptState>>,
    ),
    (bindings, pads, sticks, pending, mods, mut listening, mut layout, colours, mut lobby, coop_switch, hidden): (
        Option<Res<crate::bindings::Bindings>>,
        crate::pad::ActionPads,
        Option<Res<crate::pad::StickButtons>>,
        Option<Res<crate::settings::PendingKeep>>,
        Option<Res<ModsEntry>>,
        ResMut<Listening>,
        ResMut<SettingsLayout>,
        Option<Res<crate::ui_colour::CustomColours>>,
        Option<ResMut<crate::lobby::LobbyScreen>>,
        Option<Res<crate::lobby::CoopSwitch>>,
        Option<Res<crate::settings_view::HiddenRows>>,
    ),
    (meters, pointed, mut tab_store, tweaks, mut report, mut capture, mut touch, mut photo_ask, import_context): (
        Query<(&PauseButton, &RelativeCursorPosition)>,
        Query<(&PointerState, &PauseButton)>,
        Option<ResMut<SettingsTabStore>>,
        Option<Res<crate::tweaks::TweakSettings>>,
        Option<ResMut<ReportEntry>>,
        Option<ResMut<crate::pad::capture::PadCapture>>,
        touch::Input,
        Option<ResMut<crate::photo_mode::PhotoRequest>>,
        fos_import::Inputs,
    ),
) {
    let keys = keys.snapshot();
    use crate::bindings::{Bindings, Input, InputDevice};
    let console_entry = tweaks.as_ref().is_some_and(|t| t.help_is_console);
    // The player's tweak: Tab goes back where it steps no tabs (the main page's question
    // and the load list) [design: docs/design/tweaks.md].
    let tab_back = tweaks.is_some_and(|t| t.tab_back_in_pause) && keys.just_pressed(KeyCode::Tab);
    use crate::pad::PadInput;
    use crate::settings_view as sv;
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    // Held for the intro film, which takes the keys (`crate::intro`).
    if !paused.0 || intro.is_some_and(|i| i.holds_game()) {
        return;
    }
    // The lobby screen over it takes the keys (`crate::lobby`).
    if lobby.as_ref().is_some_and(|l| l.holds_input()) {
        return;
    }
    // Under the main menu the first page is the main menu's own (`crate::main_menu`): its
    // pages come from here, and going back shows it again.
    let under_main = main_menu.as_ref().is_some_and(|m| m.open);
    let pause_overlay = *page == Page::Main
        && !under_main
        && script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| crate::tiles::mods::pause_overlay_active(&rt.game.ui_tree));
    let help_on = script
        .as_deref()
        .and_then(|s| s.rt.as_ref())
        .is_some_and(|rt| crate::tiles::mods::help_overlay_installed(&rt.game.ui_tree));
    let mods = mods.is_some_and(|m| m.0);
    let coop_on = coop_switch.is_some_and(|s| s.on);
    let entries = entries(mods, help_on, console_entry, coop_on);
    // The Mods page goes when its entry does (the mod's tiles were unloaded).
    if *page == Page::Mods && !mods {
        info!("pause menu: no mod page any more, back to the column");
        *page = Page::Main;
    }
    // The tab kept in the INI, among the tabs there are now.
    let kept_tab = tab_store.as_ref().and_then(|t| t.tab.clone()).and_then(|t| {
        layout.refresh(settings.list()).tab_names().into_iter().find(|n| *n == t)
    });
    let mut log_open = false;
    if let Some(p) = request.0.take() {
        if matches!(p, Page::Load { .. }) {
            menu.list.open(menu.cfg.dir.as_deref());
            view.scroll = 0;
            view.delete_ask = None;
            view.rename = None;
            view.load_ask = None;
        } else if matches!(p, Page::Save { .. }) {
            menu.list.open_save(&menu.cfg);
            view.scroll = 0;
            view.overwrite_ask = None;
        }
        info!("pause menu: {p:?} page for another menu");
        if matches!(p, Page::Settings { .. }) {
            enter_view(&page, &mut view);
        }
        *page = p;
        if let Page::Settings { selected } = p {
            open_settings(&mut page, &mut view, kept_tab);
            if selected.is_some() {
                *page = Page::Settings { selected };
            }
            log_open = true;
        }
    }
    if under_main && *page == Page::Main {
        return;
    }
    let now = time.stage_secs().unwrap_or(f32::NEG_INFINITY);
    let by_aid = fire(&mut aid.resume, now);
    if by_aid {
        info!("test aid NVF_PLAY_TEST_PAUSE: Esc (resume)");
        // As Esc back to the column and Continue there: a wait only holds on the bare
        // column (`finish_resume`), and the release would close the page anyway.
        *page = Page::Main;
        view.confirm = None;
        view.dropdown = None;
        view.delete_ask = None;
        view.rename = None;
        view.load_ask = None;
        view.overwrite_ask = None;
        if !resume.pending() {
            commands.queue(request_resume);
        }
        return;
    }
    let list = settings.list();
    let layout = layout.refresh(list);
    let settings_scale = view.page_scale(touch.scale());
    view.set_lines(settings_scale);
    let lines = view.lines();
    let device = bindings.as_ref().map_or(InputDevice::KeyboardMouse, |b| b.device);
    let mut vis = Visibility::of(device, colours.as_deref()).with_hidden(hidden.as_deref());
    if matches!(*page, Page::Settings { .. }) {
        vis.package_rows = crate::settings_view::package_rows(menu.code_mods.as_deref());
    }
    let mut fx = RowEffects::default();
    let is_slider = |i: usize| list.get(i).is_some_and(|s| s.slider.is_some());
    let is_list = |i: usize| settings.choices(i).is_some();
    // What the test aids asked to be logged once the page is made whole.
    let (mut log_tab, mut log_select, mut inspect) = (false, None::<String>, false);
    // The settings aid: show the page and flip the switch, as a click on its row, or set
    // the slider (`key=value`).
    let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut aid.switches).into_iter().partition(|(t, _)| *t <= now);
    aid.switches = later;
    for (_, item) in due {
        info!("test aid NVF_PLAY_TEST_SETTINGS: {item}");
        let control = |c: ControlRow| RowId::Control(c);
        if let Some(b) = item.strip_prefix("bind:") {
            // `bind:<control>=<key or button>`: as Enter on its row and that key.
            let parsed = b.split_once('=').and_then(|(c, i)| Some((Bindings::by_name(c)?, crate::bindings::parse_input(i)?)));
            match parsed {
                Some((c, input)) => {
                    show_row(&mut page, &mut view, layout, control(ControlRow::Binding(c, device)));
                    commands.queue(move |world: &mut World| crate::bindings::rebind(world, c, input));
                }
                None => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected bind:<control>=<key or mouse button name>"),
            }
            continue;
        }
        if let Some(b) = item.strip_prefix("padbind:") {
            // `padbind:<control>=<binding>`: as A on its row and that gesture (`A`, `Hold X`,
            // `Double Y`, `LB + A`, `With …` for a split hold's own place).
            let parsed = b.split_once('=').and_then(|(c, i)| Some((Bindings::by_name(c)?, crate::pad::binding::PadBinding::parse(i).ok()?)));
            match parsed {
                Some((c, p)) => {
                    show_row(&mut page, &mut view, layout, control(ControlRow::Binding(c, device)));
                    commands.queue(move |world: &mut World| crate::bindings::rebind_pad_binding(world, c, p));
                }
                None => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected padbind:<control>=<controller binding> (A, Hold X, Double Y, LB + A)"),
            }
            continue;
        }
        use crate::bindings::TimingRow;
        let timing = [("hold-time:", TimingRow::Hold, ControlRow::HoldTime), ("double-tap:", TimingRow::Double, ControlRow::DoubleTap), ("combo-window:", TimingRow::Combo, ControlRow::ComboWindow)]
            .into_iter()
            .find_map(|(prefix, row, shown)| item.strip_prefix(prefix).map(|v| (row, shown, v)));
        if let Some((row, shown, v)) = timing {
            // `hold-time:<seconds>` / `double-tap:<seconds>` / `combo-window:<seconds>`: the
            // timing rows set so.
            match v.trim().parse::<f32>() {
                Ok(s) if s > 0.0 => {
                    show_row(&mut page, &mut view, layout, control(shown));
                    commands.queue(move |world: &mut World| crate::bindings::set_timing(world, row, s));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected hold-time:, double-tap: or combo-window:<seconds>"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("rumble:") {
            // `rumble:1` or `rumble:0`: the Rumble row set so.
            match v {
                "1" | "0" => {
                    let on = v == "1";
                    show_row(&mut page, &mut view, layout, control(ControlRow::Rumble));
                    commands.queue(move |world: &mut World| crate::bindings::set_rumble(world, on));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected rumble:1 or rumble:0"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("invert:") {
            // `invert:1` or `invert:0`: the Invert Y row set so.
            match v {
                "1" | "0" => {
                    let on = v == "1";
                    show_row(&mut page, &mut view, layout, control(ControlRow::Invert));
                    commands.queue(move |world: &mut World| crate::bindings::set_invert_y(world, on));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected invert:1 or invert:0"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("automatic-input:") {
            match v {
                "0" | "1" => {
                    let on = v == "1";
                    show_row(&mut page, &mut view, layout, control(ControlRow::AutomaticInput));
                    commands.queue(move |world: &mut World| crate::bindings::set_automatic_input_switching(world, on));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected automatic-input:0 or 1"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("sensitivity:") {
            // `sensitivity:<percent>`: the device in use's sensitivity slider set to it (onto its
            // steps).
            match v.trim_end_matches('%').parse::<f32>() {
                Ok(p) if p.is_finite() => {
                    let m = crate::bindings::step_sensitivity(p / 100.0, 0);
                    show_row(&mut page, &mut view, layout, control(ControlRow::Sensitivity(device)));
                    commands.queue(move |world: &mut World| crate::bindings::set_sensitivity(world, m));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected sensitivity:<percent>"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("vertical:") {
            // `vertical:<percent>`: the device in use's Vertical Sensitivity set to it (onto
            // the sliders' steps).
            match v.trim_end_matches('%').parse::<f32>() {
                Ok(p) if p.is_finite() => {
                    let m = crate::bindings::step_sensitivity(p / 100.0, 0);
                    show_row(&mut page, &mut view, layout, control(ControlRow::Vertical(device)));
                    commands.queue(move |world: &mut World| crate::bindings::set_vertical(world, m));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected vertical:<percent>"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("aim-pixel-velocity:") {
            match v {
                "0" | "1" => {
                    let on = v == "1";
                    show_row(&mut page, &mut view, layout, control(ControlRow::AimPixelVelocity(device)));
                    commands.queue(move |world: &mut World| crate::bindings::set_aim_pixel_velocity(world, on));
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected aim-pixel-velocity:1 or aim-pixel-velocity:0"),
            }
            continue;
        }
        if let Some(v) = item.strip_prefix("aim-sensitivity:") {
            // `aim-sensitivity:<percent>`: the device in use's Aim Sensitivity set to it (onto
            // the sliders' steps).
            match v.trim_end_matches('%').parse::<f32>() {
                Ok(p) if p.is_finite() => {
                    show_row(&mut page, &mut view, layout, control(ControlRow::AimSensitivity(device)));
                    if bindings.as_ref().is_some_and(|b| b.aim_pixel_velocity()) {
                        info!("test aid NVF_PLAY_TEST_SETTINGS: aim-sensitivity is greyed now ({AIM_PIXEL_VELOCITY_GREYED}): not changed");
                    } else {
                        let m = crate::bindings::step_sensitivity(p / 100.0, 0);
                        commands.queue(move |world: &mut World| crate::bindings::set_aim_sensitivity(world, m));
                    }
                }
                _ => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected aim-sensitivity:<percent>"),
            }
            continue;
        }
        if let Some(d) = item.strip_prefix("device:") {
            match InputDevice::parse(d) {
                Some(d) => {
                    show_row(&mut page, &mut view, layout, control(ControlRow::Device));
                    commands.queue(move |world: &mut World| crate::bindings::set_device(world, d));
                }
                None => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: expected device:Keyboard and Mouse or device:Controller"),
            }
            continue;
        }
        if let Some(t) = item.strip_prefix("tab:") {
            // `tab:<name>`: the tab shown on its first row (none on an empty one).
            match layout.tab_names().into_iter().find(|n| n.eq_ignore_ascii_case(t.trim())) {
                Some(name) => {
                    enter_view(&page, &mut view);
                    show_scope_in(&mut page, &mut view, SettingsScope::Tab(name));
                    log_tab = true;
                }
                None => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: no such tab; there are {:?}", layout.tab_names()),
            }
            continue;
        }
        if let Some(k) = item.strip_prefix("select:") {
            // `select:<key>`: the row chosen, nothing changed.
            match settings.index(k.trim()) {
                Some(i) => {
                    show_row(&mut page, &mut view, layout, RowId::Setting(i));
                    log_select = Some(k.trim().to_string());
                }
                None => warn!("NVF_PLAY_TEST_SETTINGS: {item:?}: no row {:?}", k.trim()),
            }
            continue;
        }
        if let Some(q) = item.strip_prefix("search:") {
            // `search:<text>`: the search open on that text, the keys on its results.
            let selected = match *page {
                Page::Settings { selected } => selected,
                _ => {
                    show_scope(&mut page, &mut view, SettingsScope::default());
                    None
                }
            };
            // An empty text: the keys in the box, what is listed staying [design: #6625].
            if q.trim().is_empty() {
                focus_search(&mut view);
                continue;
            }
            open_search(&mut view, selected);
            view.search.query = q.trim().to_string();
            view.focus = SettingsFocus::Rows;
            view.scroll = 0;
            *page = Page::Settings { selected: None };
            continue;
        }
        if item == "changed" {
            // `changed`: the Changed list.
            show_scope(&mut page, &mut view, SettingsScope::Changed);
            log_tab = true;
            continue;
        }
        if item == "layout" {
            log_layout(list, layout);
            continue;
        }
        let (key, value) = match item.split_once('=') {
            Some((k, v)) => (k.trim().to_string(), v.trim().parse::<f32>().ok()),
            None => (item.clone(), None),
        };
        match (settings.index(&key), key.as_str()) {
            (Some(i), _) if is_list(i) => {
                show_row(&mut page, &mut view, layout, RowId::Setting(i));
                match item.split_once('=') {
                    // A number: as the INI takes it (a row that was a slider, the overhaul).
                    Some((_, v)) if value.is_some() => {
                        let text = v.trim().to_string();
                        let key = key.clone();
                        commands.queue(move |world: &mut World| {
                            // A row greyed now takes no edit, as a click on it would not
                            // (`settings::pick` refuses it). The number's way in below is the
                            // INI's, which does not ask: without this the aid wrote
                            // `anti-aliasing=0` through the lock FSR Native AA puts on the row,
                            // and the saved 8x was gone when FSR was turned off (#3355).
                            if let Some(why) = world.get_resource::<Settings>().and_then(|s| s.disabled_status(world, i)) {
                                info!("test aid NVF_PLAY_TEST_SETTINGS: {key} is greyed now ({why}): not changed");
                                return;
                            }
                            let named = world.get_resource::<Settings>().and_then(|s| s.choices(i)).is_some_and(|c| (c.names)(world).contains(&text));
                            if named {
                                crate::settings::pick(world, i, &text);
                            } else {
                                crate::settings::load_text(world, i, &text);
                            }
                        });
                    }
                    Some((_, v)) => fx.picks.push((i, v.trim().to_string())),
                    None => warn!("NVF_PLAY_TEST_SETTINGS: {key} is a list: give it a choice, {key}=<choice>"),
                }
            }
            (Some(i), _) if is_slider(i) => {
                show_row(&mut page, &mut view, layout, RowId::Setting(i));
                match value {
                    Some(v) => fx.sets.push((i, v)),
                    None => warn!("NVF_PLAY_TEST_SETTINGS: {key} is a slider: give it a value, {key}=0.5"),
                }
            }
            (Some(i), _) => {
                show_row(&mut page, &mut view, layout, RowId::Setting(i));
                // A greyed switch takes no flip, as a click on it would not: the flips below and
                // `settings::flip` pass it over without a line. The aid says so, as it does for a
                // list row's number above (#7926).
                let key = key.clone();
                commands.queue(move |world: &mut World| {
                    if let Some(why) = world.get_resource::<Settings>().and_then(|s| s.disabled_status(world, i)) {
                        info!("test aid NVF_PLAY_TEST_SETTINGS: {key} is greyed now ({why}): not changed");
                    }
                });
                fx.flips.push(i);
            }
            (None, _) if settings.alias(&key).is_some() => {
                // An older list's key (settings::set_list_alias): its row shown, its choice taken
                // by the older row's name.
                if let Some(i) = settings.alias(&key).and_then(|(_, a)| a.rows.first()).and_then(|row| settings.index(row)) {
                    show_row(&mut page, &mut view, layout, RowId::Setting(i));
                }
                match item.split_once('=') {
                    Some((_, v)) => {
                        let (key, name) = (key.clone(), v.trim().to_string());
                        commands.queue(move |world: &mut World| {
                            crate::settings::pick_alias(world, &key, &name);
                        });
                    }
                    None => warn!("NVF_PLAY_TEST_SETTINGS: {key} is a list: give it a choice, {key}=<choice>"),
                }
            }
            (None, "page") => show_scope(&mut page, &mut view, SettingsScope::default()),
            (None, "controls") => show_row(&mut page, &mut view, layout, RowId::Control(ControlRow::Device)),
            (None, _) => warn!("NVF_PLAY_TEST_SETTINGS: no switch {key:?}; there are {:?}", list.iter().map(|s| s.key).collect::<Vec<_>>()),
        }
    }
    // The menu aid's actions due now, as the keys they stand for.
    let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut aid.actions).into_iter().partition(|(t, _)| *t <= now);
    aid.actions = later;
    let mut acts: Vec<String> = Vec::new();
    let mut pressed = Pressed { keys: &keys, extra: Vec::new() };
    for (_, a) in due {
        info!("test aid NVF_PLAY_TEST_PAUSE_MENU: {a}");
        // `shot`, or `shot:<name>` to keep several frames of one page apart (`pause_controls_<name>.png`).
        if let Some(tag) = (a == "shot").then_some("").or_else(|| a.strip_prefix("shot:")) {
            let tag = if tag.is_empty() { String::new() } else { format!("_{}", tag.trim()) };
            let name = format!("{}pause_{}{tag}.png", if under_main { "main_menu_" } else { "" }, match *page {
                Page::Main if view.confirm.is_some() => "quit",
                Page::Main => "main",
                Page::Settings { .. } if view.scope == SettingsScope::Tab(CONTROLS_TAB) => "controls",
                Page::Settings { .. } => "settings",
                Page::Save { .. } => "save",
                Page::Load { .. } if menu.list.import.originals.is_some() => "import",
                Page::Load { .. } => "load",
                Page::Mods => "mods",
            });
            info!("pause menu: screenshot {name}");
            commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(name));
        }
        // The settings page's verbs press their keys [design: #1953].
        let key = match a.as_str() {
            "heading-down" => Some(KeyCode::PageDown),
            "heading-up" => Some(KeyCode::PageUp),
            "tab-down" => Some(KeyCode::Tab),
            "tab-up" => Some(KeyCode::F1),
            "rail" => Some(KeyCode::F6),
            "view" => Some(KeyCode::F2),
            "left" => Some(KeyCode::ArrowLeft),
            "right" => Some(KeyCode::ArrowRight),
            "inspect" => {
                inspect = true;
                None
            }
            // The search's verbs go in as real input next frame [design: #1953].
            "backspace" | "ctrl-f" | "press" | "release" => {
                if let Some(aid) = input_aid.as_mut() {
                    match a.as_str() {
                        "backspace" => aid.keys.push(aid_key(KeyCode::Backspace, Key::Backspace, None)),
                        "ctrl-f" => aid.keys.extend([aid_key(KeyCode::ControlLeft, Key::Control, None), aid_key(KeyCode::KeyF, Key::Character("f".into()), Some("f"))]),
                        "press" => aid.pointer.push(PointerStep::Press),
                        _ => aid.pointer.push(PointerStep::Release),
                    }
                }
                None
            }
            _ if a.starts_with("type:") || a.starts_with("point:") => {
                if let (Some(aid), Some(t)) = (input_aid.as_mut(), a.strip_prefix("type:")) {
                    aid.keys.extend(typed_keys(t));
                }
                if let Some(t) = a.strip_prefix("point:") {
                    match (input_aid.as_mut(), parse_point(t)) {
                        (Some(aid), Some(at)) => aid.pointer.push(PointerStep::Point(t.trim().to_string(), at)),
                        (_, None) => warn!("NVF_PLAY_TEST_PAUSE_MENU: {a:?}: expected point:search, changed, defaults, back, heading-up, heading-down, tab:<name>, row:<key> or choice:<n>"),
                        _ => {}
                    }
                }
                None
            }
            _ => a.strip_prefix("pad:").and_then(|b| match crate::pad::parse_pad(b) {
                Some(PadInput::Button(button)) => {
                    let k = crate::pad::menu_key_at(button, crate::pad::PAUSE_AT);
                    match k {
                        Some(k) => info!("pause menu: {} presses {k:?}", b.trim()),
                        None => warn!("NVF_PLAY_TEST_PAUSE_MENU: {a:?}: the button presses no key here"),
                    }
                    k
                }
                _ => {
                    warn!("NVF_PLAY_TEST_PAUSE_MENU: {a:?}: expected pad:<controller button name>");
                    None
                }
            }),
        };
        pressed.extra.extend(key);
        acts.push(a);
    }
    let act = |name: &str| acts.iter().any(|a| a == name);
    // A control waiting for its new key takes the next key or mouse button, whatever it
    // is over (with a controller, the gesture made: `crate::pad::capture`); Esc (Start)
    // cancels.
    if listening.0.is_none() {
        if let Some(cap) = capture.as_mut().filter(|c| !c.is_idle()) {
            cap.reset();
        }
    }
    if let Some((c, asked_with)) = listening.0 {
        if !matches!(*page, Page::Settings { .. }) {
            listening.0 = None;
        } else {
            let controller = asked_with == InputDevice::Controller;
            let touch_action = touch.read(&view, *page, &[], None, true);
            let key = keys.get_just_pressed().copied().find(|k| crate::bindings::key_name(*k).is_some() || *k == KeyCode::Escape);
            let start = pads.iter().any(|g| g.just_pressed(GamepadButton::Start));
            if key == Some(KeyCode::Escape) || (controller && start) || touch_action.click == Some(PauseButton::Back) {
                info!("controls: rebinding cancelled");
                listening.0 = None;
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Back });
                return;
            }
            // A stick direction is taken at once as a press; a button's gesture once it is
            // decided and every button is up.
            let buttons: Vec<GamepadButton> = crate::pad::PAD_NAMES.iter().filter_map(|(p, _)| match p {
                PadInput::Button(b) if !crate::pad::RESERVED_PAD.contains(p) => Some(*b),
                _ => None,
            }).collect();
            let down: Vec<GamepadButton> = buttons.iter().copied().filter(|b| pads.iter().any(|g| g.pressed(*b))).collect();
            let went: Vec<GamepadButton> = buttons.iter().copied().filter(|b| pads.iter().any(|g| g.just_pressed(*b))).collect();
            let stick = crate::pad::PAD_NAMES.iter().map(|(p, _)| *p).find(|p| matches!(p, PadInput::Stick(d) if sticks.as_ref().is_some_and(|s| s.just_pressed(*d))));
            let timing = bindings.as_ref().map_or_else(crate::pad::resolver::Timing::default, |b| b.timing());
            let dt = time.delta_secs_f64() as f32;
            let pad = match (stick, capture.as_mut()) {
                (Some(p), Some(cap)) if cap.is_idle() && down.is_empty() => Some(crate::pad::binding::PadBinding::Press(p)),
                (_, Some(cap)) if controller => cap.step(&down, &went, timing, dt),
                _ => None,
            };
            let input = match key {
                _ if controller => None,
                Some(k) if crate::bindings::RESERVED_KEYS.contains(&k) => None,
                Some(k) => Some(Input::Key(k)),
                None => mouse.get_just_pressed().next().map(|m| Input::Mouse(*m)),
            };
            match (input, pad) {
                (Some(input), _) => {
                    listening.0 = None;
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
                    commands.queue(move |world: &mut World| crate::bindings::rebind(world, c, input));
                }
                (None, Some(p)) if controller => {
                    listening.0 = None;
                    if let Some(cap) = capture.as_mut() {
                        cap.reset();
                    }
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
                    commands.queue(move |world: &mut World| crate::bindings::rebind_pad_binding(world, c, p));
                }
                _ => {}
            }
            return;
        }
    }
    let controls = ControlState {
        device,
        automatic_input: bindings.as_ref().is_some_and(|b| b.automatic_input_switching),
        rumble: bindings.as_ref().is_some_and(|b| b.rumble),
        invert: bindings.as_ref().is_some_and(|b| b.invert_y),
        sensitivity: bindings.as_ref().map_or(1.0, |b| b.sensitivity()),
        vertical: bindings.as_ref().map_or(1.0, |b| b.vertical_sensitivity()),
        aim_pixel_velocity: bindings.as_ref().is_some_and(|b| b.aim_pixel_velocity()),
        aim: bindings.as_ref().map_or(1.0, |b| b.aim_sensitivity()),
        hold_time: bindings.as_ref().map_or(crate::pad::resolver::HOLD_TIME, |b| b.hold_time),
        double_tap: bindings.as_ref().map_or(crate::pad::resolver::DOUBLE_TAP_WINDOW, |b| b.double_tap),
        combo_window: bindings.as_ref().map_or(crate::pad::resolver::COMBO_WINDOW, |b| b.combo_window),
    };
    // The settings page made whole for what the aids chose ([`sv::normalize`]).
    let mut rows: Vec<ViewEntry> = Vec::new();
    if let Page::Settings { selected } = *page {
        if view.scope == SettingsScope::Search {
            refresh_search(&mut view, layout, list);
        }
        let (scope, sel, e) = sv::normalize(layout, list, view.scope, selected, &vis, &view.found, &view.folding);
        view.scope = scope;
        page.set_if_neq(Page::Settings { selected: sel });
        rows = e;
    }
    let touch_action = touch.read(&view, *page, &rows, pending.as_ref().map(|p| p.row), false);
    let drop_rows = DROP_ROWS;
    let mut clicked = None;
    // A list takes the row the pointer moves onto (not one it rests on while the keys
    // move the choice, nor the one a redrawn page puts under it).
    let moved = menu.motion.as_ref().is_some_and(|m| m.delta != Vec2::ZERO);
    let (main_before, confirm_before) = (view.main_selected, view.confirm);
    // The keep question or an open dropdown over the page: the rows under it do not follow
    // the pointer.
    let over = pending.is_some() || view.dropdown.is_some();
    // Each list's first line drawn: the pointer takes only a row in its window, so a row
    // left over from the window before (or one drawn past it) never moves the window or
    // takes a press.
    let load_first = view.scroll.min(menu.list.saves.len().saturating_sub(LOAD_WINDOW.shown));
    let save_first = view.scroll.min((1 + menu.list.saves.len()).saturating_sub(LOAD_WINDOW.shown));
    let drawn = sv::drawn_slots(&rows, view.scroll.min(view.window_last(rows.len())), lines);
    let on_settings = matches!(*page, Page::Settings { .. });
    let on_save = matches!(*page, Page::Save { .. });
    let load_selection_before = if let Page::Load { selected } = *page { Some(selected) } else { None };
    let on_load = load_selection_before.is_some();
    let import_actions = on_load && view.delete_ask.is_none() && view.rename.is_none() && view.load_ask.is_none();
    let in_window = |b: &PauseButton| match b {
        PauseButton::SaveRow(i) => on_save && LOAD_WINDOW.holds(save_first, *i),
        PauseButton::LoadRow(i) => on_load && menu.list.import.originals.is_none() && LOAD_WINDOW.holds(load_first, *i),
        PauseButton::ImportRow(i) => on_load && menu.list.import.contains_row(*i),
        PauseButton::OpenImport | PauseButton::BrowseImport => import_actions,
        PauseButton::Row(id) | PauseButton::Meter(id) | PauseButton::SliderValue(id) | PauseButton::SliderStep(id, _) => on_settings && sv::slot_of(&rows, *id).is_some_and(|k| drawn.contains(&k)),
        _ => true,
    };
    for (interaction, b) in &buttons {
        match (interaction, b, &mut *page) {
            (PointerState::Hovered | PointerState::Pressed, b, _) if !in_window(b) => {}
            (PointerState::Hovered, PauseButton::Choice(r, k), _) if moved => {
                if let Some(o) = view.dropdown.as_mut().filter(|o| o.row == *r && (o.first..o.first + drop_rows).contains(k)) {
                    o.at = *k;
                }
            }
            (PointerState::Hovered, PauseButton::Keep(k), _) if moved => view.keep_selected = *k,
            (PointerState::Hovered, ..) if over => {}
            (PointerState::Pressed, PauseButton::Meter(id), Page::Settings { selected }) => {
                *selected = Some(*id);
                view.dragging = Some(*id);
                view.focus = SettingsFocus::Rows;
            }
            (PointerState::Pressed, PauseButton::ScrollTrack, _) => view.bar_dragging = true,
            (PointerState::Pressed, ..) => clicked = Some(*b),
            (PointerState::Hovered, PauseButton::Row(id), Page::Settings { selected }) if moved => {
                *selected = Some(*id);
                view.focus = SettingsFocus::Rows;
            }
            (PointerState::Hovered, PauseButton::SaveRow(i), Page::Save { selected }) if moved && view.overwrite_ask.is_none() => *selected = *i,
            (PointerState::Hovered, PauseButton::OverwriteAnswer(yes), Page::Save { .. }) if moved && view.overwrite_ask.is_some() => {
                if let Some((_, focus)) = view.overwrite_ask.as_mut() {
                    *focus = *yes;
                }
            }
            (PointerState::Hovered, PauseButton::LoadRow(i), Page::Load { selected }) if moved && view.delete_ask.is_none() && view.rename.is_none() && view.load_ask.is_none() => *selected = *i,
            (PointerState::Hovered, PauseButton::Column(i), Page::Main) if moved && view.confirm.is_none() && !under_main && !pause_overlay => view.main_selected = *i,
            (PointerState::Hovered, PauseButton::Confirm(i), Page::Main) if moved && view.confirm.is_some() => view.confirm = Some(*i),
            _ => {}
        }
    }
    if let Some(b) = touch_action.click.filter(in_window) {
        clicked = Some(b);
    }
    let touch_meter = touch_action.meter.filter(|(id, _)| in_window(&PauseButton::Meter(*id)));
    let load_selection_after_hover = if let Page::Load { selected } = *page { Some(selected) } else { None };
    if load_selection_before != load_selection_after_hover {
        menu.list.import.status = None;
    }
    // The rail's line under the pointer: boxed unfilled and bright, the focus sound once
    // as the pointer comes onto it (every button looked at: a redrawn page's are new)
    // [design: #1953; docs/design/screen-menu.md §3.1].
    let hover = if matches!(*page, Page::Settings { .. }) && !over {
        pointed.iter().find_map(|(s, b)| match (s, b) {
            // Only a pointer resting on it: a press keeps its state when dragged away.
            (PointerState::Hovered, PauseButton::Rail(item)) => Some(*item),
            _ => None,
        })
    } else {
        None
    };
    if hover != view.rail_hover {
        if let Some(item) = hover {
            info!("pause menu: hover {}", item.name());
            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
        }
        view.rail_hover = hover;
    }
    // "Report a bug" under the pointer: boxed unfilled, the focus sound once.
    let on_report = !over && pointed.iter().any(|(s, b)| *s == PointerState::Hovered && *b == PauseButton::Report);
    if on_report != view.report_hover {
        if on_report {
            sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Focus });
        }
        view.report_hover = on_report;
    }
    if act("defaults") && matches!(*page, Page::Settings { .. }) {
        clicked = Some(PauseButton::Defaults);
    }
    // The keep question takes every key and click until it is answered.
    if pending.is_some() {
        let answer = match clicked {
            Some(PauseButton::Keep(k)) => Some(k),
            _ if pressed.any([KeyCode::Escape, KeyCode::Backspace]) || act("revert") => Some(1),
            _ if act("keep") => Some(0),
            _ if pressed.any([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) => Some(view.keep_selected),
            _ => None,
        };
        let turn = [KeyCode::ArrowLeft, KeyCode::ArrowRight, KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::KeyA, KeyCode::KeyD, KeyCode::KeyW, KeyCode::KeyS, KeyCode::Tab];
        match answer {
            Some(0) => {
                commands.queue(crate::settings::keep);
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Picked });
            }
            Some(_) => {
                commands.queue(crate::settings::revert);
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Back });
            }
            None if pressed.any(turn) => {
                view.keep_selected = 1 - view.keep_selected.min(1);
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
            }
            None => {}
        }
        if answer.is_some() {
            view.keep_selected = 0;
        }
        return;
    }
    // An open dropdown takes the keys and clicks until it closes.
    if let (Some(mut o), Page::Settings { .. }) = (view.dropdown, *page) {
        let names = view.drawn.as_ref().and_then(|d| d.list(o.row)).map(|(n, _)| n.to_vec()).unwrap_or_default();
        let n = names.len();
        let before = o.at;
        let mut take = None;
        let mut shut = false;
        match clicked {
            Some(PauseButton::Choice(r, k)) if r == o.row => take = Some(k),
            Some(_) => shut = true,
            None if touch_action.outside || mouse.just_pressed(MouseButton::Left) => shut = true,
            None if pressed.any([KeyCode::Escape, KeyCode::Backspace]) || act("back") => shut = true,
            None if pressed.any([KeyCode::ArrowUp, KeyCode::KeyW]) || act("up") => o.at = o.at.saturating_sub(1),
            None if pressed.any([KeyCode::ArrowDown, KeyCode::KeyS]) || act("down") => o.at = (o.at + 1).min(n.saturating_sub(1)),
            None if pressed.any([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) || act("pick") => take = Some(o.at),
            None => {}
        }
        let last = n.saturating_sub(drop_rows);
        if let Some(first) = touch_action.first {
            o.first = first.min(last);
        }
        let wheel = menu.scroll.as_ref().map_or(0.0, |s| s.delta.y);
        if wheel > 0.0 {
            o.first = o.first.saturating_sub(1);
        } else if wheel < 0.0 {
            o.first = (o.first + 1).min(last);
        }
        if o.at != before {
            o.first = o.first.max((o.at + 1).saturating_sub(drop_rows)).min(o.at).min(last);
            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
        }
        let out_of_reach = take.is_some_and(|k| view.drawn.as_ref().is_some_and(|d| d.choice_reason(o.row, k).is_some()));
        if let Some((k, name)) = take.and_then(|k| Some((k, names.get(k)?))).filter(|_| out_of_reach) {
            // Out of reach: the list stays open on it, its reason under the rows.
            refuse_choice(&mut commands, o.row, name.clone());
            o.at = k;
        } else if let Some(name) = take.and_then(|k| names.get(k)).filter(|_| o.row == GROUP_LIST) {
            // The Tweaks tab's group.
            info!("pause menu: tweaks category {name}");
            view.folding.group = Some(name.clone());
            view.scroll = 0;
            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
            shut = true;
        } else if let Some(name) = take.and_then(|k| names.get(k)) {
            pick_choice(&mut commands, &mut sounds, o.row, name.clone());
            shut = true;
        } else if shut {
            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Back });
        }
        view.dropdown = (!shut).then_some(o);
        return;
    }
    view.dropdown = None;
    if let Page::Load { selected } = &mut *page {
        let import_took_input = view.delete_ask.is_none() && view.rename.is_none() && view.load_ask.is_none() && fos_import::choose(
            &mut menu, &mut view, selected, clicked, &pressed, &act, &import_context, &mut commands, tab_back,
        );
        if import_took_input {
            return;
        }
    }
    // "Report a bug": the form opens over the page (nvforever's `reports/form.rs`).
    if clicked == Some(PauseButton::Report) {
        if let Some(r) = report.as_mut().filter(|r| r.shown) {
            info!("pause menu: report a bug");
            r.asked = true;
            sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
        }
        return;
    }
    // A click on the column's entry of another page (the page's own entry closes it). From
    // an open search the search closes first, and the frame's keys (its text) reach no
    // other page [design: #1953].
    // Only a click that leaves the page closes it: on the main menu, an entry the column
    // does nothing with (New Game, a greyed one) leaves the search as it is.
    let search_open = matches!(*page, Page::Settings { .. }) && (view.search.from.is_some() || view.focus == SettingsFocus::SearchText);
    let column_exit = match clicked {
        Some(PauseButton::Column(_)) if !under_main => *page != Page::Main,
        Some(PauseButton::Column(i)) => main_menu.as_ref().and_then(|m| m.column().get(i).map(|c| c.0)).is_some_and(|l| page.opened_by(l) || l.starts_with("Load") || l.starts_with("Settings")),
        _ => false,
    };
    let mut swallow = false;
    if search_open && column_exit {
        let _ = leave_search(&mut view, &mut sounds);
        swallow = true;
    }
    match clicked {
        Some(PauseButton::Column(i)) if !under_main && *page != Page::Main => {
            let closes = entries.get(i).is_some_and(|e| page.opened_by(e.label()));
            *page = Page::Main;
            view.overwrite_ask = None;
            view.delete_ask = None;
            view.rename = None;
            view.load_ask = None;
            view.scroll = 0;
            view.main_selected = i;
            if closes {
                info!("pause menu: {} again, back to the column", entries[i].label());
                clicked = None;
            } else if entries.get(i).is_some_and(|e| matches!(e, Entry::Save | Entry::Load | Entry::Settings | Entry::Mods)) {
                clicked = Some(PauseButton::Column(i));
            } else {
                clicked = None;
            }
        }
        Some(PauseButton::Column(i)) if under_main => {
            let label = main_menu.as_ref().and_then(|m| m.column().get(i).map(|c| c.0));
            match label {
                Some(l) if page.opened_by(l) => {
                    info!("pause menu: {l} again, back to the main menu");
                    *page = Page::Main;
                }
                Some(l) if l.starts_with("Load") => *page = Page::Load { selected: 0 },
                Some(l) if l.starts_with("Settings") => {
                    open_settings(&mut page, &mut view, kept_tab);
                    log_open = true;
                }
                _ => {}
            }
            if matches!(*page, Page::Load { .. }) {
                menu.list.open(menu.cfg.dir.as_deref());
            }
            clicked = None;
        }
        Some(PauseButton::Defaults) if matches!(*page, Page::Settings { .. }) => defaults(&view, layout, list, &mut commands, &mut sounds),
        _ => {}
    }
    let no_keys = ButtonInput::<KeyCode>::default();
    let keys: &ButtonInput<KeyCode> = if swallow {
        // The systems after this one do not see them either.
        commands.queue(|world: &mut World| {
            if let Some(mut k) = world.get_resource_mut::<ButtonInput<KeyCode>>() {
                k.clear();
            }
        });
        // The aids' keys and the row actions read through `pressed` too.
        pressed.keys = &no_keys;
        pressed.extra.clear();
        &no_keys
    } else {
        &keys
    };
    match &mut *page {
        Page::Main if view.confirm.is_some() => {
            let sel = view.confirm.unwrap_or(2);
            let mut take = None;
            if keys.any_just_pressed([KeyCode::Escape, KeyCode::Backspace]) || tab_back || act("back") {
                take = Some(2);
            } else if let Some(PauseButton::Confirm(i)) = clicked {
                take = Some(i);
            } else if matches!(clicked, Some(PauseButton::Column(i)) if entries.get(i) == Some(&Entry::Quit)) {
                // Quit again: as Cancel.
                take = Some(2);
            } else if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) || act("up") {
                view.confirm = Some(step_row(sel, -1, CONFIRM.len()));
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) || act("down") {
                view.confirm = Some(step_row(sel, 1, CONFIRM.len()));
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) || act("pick") {
                take = Some(sel);
            }
            match take {
                Some(0) => {
                    info!("pause menu: quit to the main menu");
                    commands.queue(reset_resume);
                    to_main.write(MainMenuRequest);
                }
                Some(1) => {
                    info!("pause menu: quit");
                    commands.queue(reset_resume);
                    exit.write(AppExit::Success);
                }
                Some(_) => {
                    info!("pause menu: quit cancelled");
                    view.confirm = None;
                    sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Back });
                }
                None => {}
            }
            if take.is_some_and(|t| t < 2) {
                sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
            }
        }
        Page::Main if pause_overlay => {
            if keys.just_pressed(KeyCode::Escape) || act("back") {
                info!("pause menu: closing StartMenu overlay");
                sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Back });
                commands.queue(|w: &mut World| {
                    if w.contains_resource::<crate::script::ScriptState>() {
                        w.resource_scope(|w, mut script: Mut<crate::script::ScriptState>| {
                            if let Some(rt) = script.rt.as_mut() {
                                if w.contains_resource::<crate::sim::SimState>() {
                                    w.resource_scope(|_, mut sim: Mut<crate::sim::SimState>| {
                                        crate::script::with_world(rt, &mut sim, |rt| {
                                            crate::tiles::mods::close_pause_overlay(&mut rt.game);
                                        });
                                    });
                                } else {
                                    crate::tiles::mods::close_pause_overlay(&mut rt.game);
                                }
                            }
                        });
                    }
                });
            }
        }
        Page::Main => {
            let n = entries.len();
            let mut take = match clicked {
                Some(PauseButton::Column(i)) => entries.get(i).copied(),
                _ => None,
            };
            if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                view.main_selected = step_row(view.main_selected, -1, n);
            } else if keys.any_just_pressed([KeyCode::ArrowDown]) {
                view.main_selected = step_row(view.main_selected, 1, n);
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                take = entries.get(view.main_selected).copied();
            }
            if keys.just_pressed(KeyCode::KeyQ) || act("quit") {
                take = Some(Entry::Quit);
            } else if keys.just_pressed(KeyCode::KeyN) || act("save") {
                take = Some(Entry::Save);
            } else if keys.just_pressed(KeyCode::KeyL) || act("load") {
                take = Some(Entry::Load);
            } else if keys.just_pressed(KeyCode::KeyS) || act("settings") {
                take = Some(Entry::Settings);
            } else if act("photo") {
                take = Some(Entry::Photo);
            } else if act("mods") && mods {
                take = Some(Entry::Mods);
            } else if act("help") && entries.contains(&Entry::Help) {
                take = Some(Entry::Help);
            } else if act("coop") && entries.contains(&Entry::Coop) {
                // Only while the Co-op switch is on (the entry is not in the column otherwise).
                take = Some(Entry::Coop);
            } else if (act("lobby") || act("lobby-settings")) && entries.contains(&Entry::LobbySettings) {
                take = Some(Entry::LobbySettings);
            } else if keys.just_pressed(KeyCode::Escape) {
                take = Some(Entry::Continue);
            }
            if let Some(e) = take {
                view.main_selected = entries.iter().position(|x| *x == e).unwrap_or(0);
                if e != Entry::Continue {
                    sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
                }
            }
            // Any other choice while a resume waits ends the wait; the graphics change stays
            // latched, so the next Continue waits again [design: graphics_resume.rs]. Photo
            // Mode resumes as Continue does, so it rides a wait already under way.
            if take.is_some_and(|e| !matches!(e, Entry::Continue | Entry::Photo)) && resume.pending() {
                commands.queue(cancel_resume);
            }
            match take {
                Some(Entry::Quit) => {
                    info!("pause menu: quit?");
                    view.confirm = Some(2);
                }
                Some(Entry::Save) => {
                    info!("pause menu: save page");
                    menu.list.open_save(&menu.cfg);
                    view.scroll = 0;
                    view.overwrite_ask = None;
                    *page = Page::Save { selected: 0 };
                }
                Some(Entry::Load) => {
                    info!("pause menu: load page");
                    menu.list.open(menu.cfg.dir.as_deref());
                    view.scroll = 0;
                    view.delete_ask = None;
                    view.rename = None;
                    view.load_ask = None;
                    *page = Page::Load { selected: 0 };
                }
                Some(Entry::Settings) => {
                    info!("pause menu: settings");
                    open_settings(&mut page, &mut view, kept_tab);
                    log_open = true;
                }
                Some(Entry::Mods) => {
                    info!("pause menu: mods page");
                    if let Some(m) = mods_page.as_deref_mut() {
                        *m = Default::default();
                    }
                    *page = Page::Mods;
                }
                Some(Entry::Coop) => match lobby.as_mut() {
                    Some(l) => l.open(crate::lobby::Mode::Host),
                    None => warn!("pause menu: co-op is not in this build"),
                },
                Some(Entry::LobbySettings) => match lobby.as_mut() {
                    Some(l) => l.open_lobby_settings(),
                    None => warn!("pause menu: co-op is not in this build"),
                },
                Some(Entry::Help) => {
                    info!("pause menu: help");
                    commands.queue(|w: &mut World| {
                        if w.contains_resource::<crate::script::ScriptState>() {
                            w.resource_scope(|w, mut script: Mut<crate::script::ScriptState>| {
                                if let Some(rt) = script.rt.as_mut() {
                                    let ran = if w.contains_resource::<crate::sim::SimState>() {
                                        w.resource_scope(|_, mut sim: Mut<crate::sim::SimState>| {
                                            crate::script::with_world(rt, &mut sim, |rt| {
                                                crate::tiles::mods::click_pause_help(&mut rt.game)
                                            })
                                        })
                                    } else {
                                        crate::tiles::mods::click_pause_help(&mut rt.game)
                                    };
                                    info!("pause menu: help click dispatched ({ran} JIP handlers)");
                                }
                            });
                        }
                    });
                }
                Some(Entry::Console) => {
                    info!("pause menu: console (tweak)");
                    commands.queue(|w: &mut World| {
                        if let Some(mut c) = w.get_resource_mut::<crate::console::Console>() {
                            c.open_asked = true;
                        }
                    });
                    if !resume.pending() {
                        commands.queue(request_resume);
                    }
                }
                Some(Entry::Continue) if !resume.pending() => {
                    commands.queue(request_resume);
                }
                // Back to the world the way Continue goes (`crate::graphics_resume`); photo
                // mode opens once play has resumed.
                Some(Entry::Photo) => match photo_ask.as_mut() {
                    Some(p) => {
                        info!("pause menu: photo mode");
                        p.0 = true;
                        if !resume.pending() {
                            commands.queue(request_resume);
                        }
                    }
                    None => warn!("pause menu: photo mode is not in this build"),
                },
                // Continue while a resume is already pending: the status line says the game
                // resumes once the graphics are ready (`request_resume`), with the menu's
                // refusal sound, rather than nothing happening (#6638).
                Some(Entry::Continue) => {
                    sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Refused });
                    commands.queue(request_resume);
                }
                None => {}
            }
        }
        Page::Settings { selected } => {
            let tabs = layout.tab_names();
            // The tab `step` from what is listed, round the ends (from a search or the
            // Changed list: the first or the last).
            let tab_from = |scope: SettingsScope, step: i32| -> &'static str {
                let n = tabs.len() as i32;
                match tabs.iter().position(|t| SettingsScope::Tab(t) == scope) {
                    Some(at) => tabs[(at as i32 + step).rem_euclid(n) as usize],
                    None if step < 0 => tabs[tabs.len() - 1],
                    None => tabs[0],
                }
            };
            let mut sel = *selected;
            let mut leave = false;
            let mut to_scope: Option<SettingsScope> = None;
            let mut heading: Option<i32> = None;
            let mut row_step: Option<i32> = None;
            let mut row_act: Option<(RowId, RowAction)> = None;
            let mut rail_take: Option<RailItem> = None;
            let in_search = view.scope == SettingsScope::Search;
            let controller = device == InputDevice::Controller;
            // On the search the letters are its text: W/S, A/D and Space are no keys of
            // the page there [design: #1953].
            let (up, down): (&[KeyCode], &[KeyCode]) = if in_search { (&[KeyCode::ArrowUp], &[KeyCode::ArrowDown]) } else { (&[KeyCode::ArrowUp, KeyCode::KeyW], &[KeyCode::ArrowDown, KeyCode::KeyS]) };
            let take_keys: &[KeyCode] = if in_search { &[KeyCode::Enter, KeyCode::NumpadEnter] } else { &[KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] };
            let find = (pressed.just(KeyCode::KeyF) && pressed.ctrl()) || act("search");
            // The search has the keys it is given first (module notes): what is typed, then
            // Esc (which goes back to what was listed, and goes no further), then in its
            // text Down or Enter to its results; every other key in its text is its own.
            let typed = typed_in.as_ref().map_or(&[][..], |k| k.0.as_slice());
            let mut handled = false;
            // A slider's value being typed has every key first (issue #6632).
            if view.typed.is_some() {
                let enter = pressed.any([KeyCode::Enter, KeyCode::NumpadEnter]) || act("pick");
                let escape = pressed.just(KeyCode::Escape) || act("back");
                if let Some(take) = typed_value_input(&mut view, typed, enter, escape, clicked.is_some()) {
                    take_typed_value(take, &settings, controls.aim_pixel_velocity, &mut commands, &mut sounds);
                }
                // A click that took the value goes on to what it was on; keys do not.
                if clicked.is_none() || view.typed.is_some() {
                    return;
                }
            }
            if view.scope == codemod_settings::SCOPE && view.code_mods.modal_open() {
                view.code_mods.modal_input(&pressed, clicked, typed, &mut commands);
                return;
            }
            // The frame's typing, in its order: text and Backspace into the text, Enter from
            // the text to the results, Esc closes (what came after it is dropped). An Enter
            // alone on the results is the results' own (it acts on the row). The box is over
            // every tab: the first letter typed lists the results, the last one taken off
            // shows again what was listed before, the keys still in the box [design: #6625].
            let typing = view.focus == SettingsFocus::SearchText;
            let to_rows = |view: &mut PauseView, sounds: &mut MessageWriter<UiSound>| {
                view.focus = SettingsFocus::Rows;
                info!("pause menu: the keys on the {}", if view.scope == SettingsScope::Search { "results" } else { "rows" });
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
            };
            if (in_search || typing) && clicked.is_none() && (typing || typed.iter().any(|k| *k != SearchKey::Enter)) && !typed.is_empty() {
                let mut edited = false;
                for k in typed {
                    match k {
                        SearchKey::Text(t) => {
                            if view.scope != SettingsScope::Search {
                                open_search(&mut view, sel);
                            }
                            view.search.query.push_str(t);
                            view.focus = SettingsFocus::SearchText;
                            edited = true;
                        }
                        SearchKey::Backspace if view.scope == SettingsScope::Search => {
                            view.search.query.pop();
                            view.focus = SettingsFocus::SearchText;
                            edited = true;
                            if view.search.query.is_empty() {
                                // Cleared: back to the tab it came from, the keys in the box.
                                sel = back_from_search(&mut view);
                                log_tab = true;
                                edited = false;
                            }
                        }
                        // An empty box on a tab: nothing to take off.
                        SearchKey::Backspace => {}
                        SearchKey::Enter => {
                            if view.focus == SettingsFocus::SearchText {
                                to_rows(&mut view, &mut sounds);
                            }
                        }
                        SearchKey::Escape => {
                            if view.scope == SettingsScope::Search {
                                sel = leave_search(&mut view, &mut sounds);
                                log_tab = true;
                            } else {
                                to_rows(&mut view, &mut sounds);
                            }
                            edited = false;
                            break;
                        }
                    }
                }
                if edited && view.scope == SettingsScope::Search {
                    view.scroll = 0;
                    sel = None;
                }
                handled = true;
                // Then the commands that come as keys without text, after it: a controller's
                // B (Esc) and A (Enter) and D-pad Down, the aids' `back`, `pick` and `down`.
                // A key the window typed was taken in its place above.
                let typed_has = |k: SearchKey| typed.contains(&k);
                let esc = (pressed.just(KeyCode::Escape) && !typed_has(SearchKey::Escape)) || act("back");
                let enter = (pressed.any([KeyCode::Enter, KeyCode::NumpadEnter]) && !typed_has(SearchKey::Enter)) || pressed.just(KeyCode::ArrowDown) || act("down") || act("pick");
                if view.scope == SettingsScope::Search && esc {
                    sel = leave_search(&mut view, &mut sounds);
                    log_tab = true;
                } else if view.focus == SettingsFocus::SearchText && (esc || enter) {
                    to_rows(&mut view, &mut sounds);
                }
            } else if in_search && (pressed.just(KeyCode::Escape) || act("back") || clicked == Some(PauseButton::Back)) {
                sel = leave_search(&mut view, &mut sounds);
                log_tab = true;
                handled = true;
            } else if typing && clicked.is_none() {
                // The keys in the box (on a tab, or on the results with nothing typed this
                // frame): Down, Enter (D-pad Down, A) or Esc (B) give them to the rows, F6 (Y)
                // to the rail; every other key is the box's [design: #6625].
                if pressed.any([KeyCode::ArrowDown, KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape]) || act("down") || act("pick") || act("back") {
                    to_rows(&mut view, &mut sounds);
                } else if pressed.just(KeyCode::F6) {
                    let r = rail_line(&view);
                    view.focus = SettingsFocus::Rail(r);
                    info!("pause menu: the keys on the rail ({})", r.name());
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
                }
                handled = true;
            } else if find && clicked.is_none() {
                focus_search(&mut view);
                sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
                handled = true;
            }
            let back = !in_search && (pressed.any([KeyCode::Escape, KeyCode::Backspace]) || clicked == Some(PauseButton::Back) || act("back"));
            // With a controller, B goes back a step at a time: from the rows (a tab's, a
            // Tweaks group's, the Changed list's) to the rail on the tab's line, and from the
            // rail to the column [design; observed: buckallobill, in game: B left Settings
            // from a sub menu instead of stepping back]. The keyboard's Esc and a click on Back leave at once.
            let to_rail = back && controller && clicked.is_none() && matches!(view.focus, SettingsFocus::Rows);
            if !handled { match clicked {
                _ if to_rail => {
                    let r = rail_line(&view);
                    view.focus = SettingsFocus::Rail(r);
                    info!("pause menu: back to the rail ({})", r.name());
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Back });
                }
                _ if back => leave = true,
                Some(PauseButton::Row(id)) => {
                    sel = Some(id);
                    view.focus = SettingsFocus::Rows;
                    row_act = Some((id, RowAction::Activate));
                }
                Some(PauseButton::SliderStep(id, step)) => {
                    sel = Some(id);
                    view.focus = SettingsFocus::Rows;
                    row_act = Some((id, RowAction::Step(step)));
                }
                // A click on a slider's number puts the keys in it (issue #6632).
                Some(PauseButton::SliderValue(id)) => {
                    sel = Some(id);
                    view.focus = SettingsFocus::Rows;
                    open_typed_value(&mut view, &settings, id, controls.aim_pixel_velocity, &mut sounds);
                }
                Some(PauseButton::Rail(item)) => rail_take = Some(item),
                Some(PauseButton::SearchField) => {
                    focus_search(&mut view);
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Picked });
                }
                Some(PauseButton::HeadingStep(step)) => {
                    view.focus = SettingsFocus::Rows;
                    heading = Some(step);
                }
                _ if pressed.just(KeyCode::Tab) && !pressed.shift() => to_scope = Some(SettingsScope::Tab(tab_from(view.scope, 1))),
                _ if pressed.just(KeyCode::Tab) || pressed.just(KeyCode::F1) => to_scope = Some(SettingsScope::Tab(tab_from(view.scope, -1))),
                // The Simple and Advanced views (#7674): F2, as the View button.
                _ if pressed.just(KeyCode::F2) => rail_take = Some(RailItem::View(view.simple())),
                _ if pressed.just(KeyCode::F6) => {
                    view.focus = match view.focus {
                        SettingsFocus::Rows | SettingsFocus::SearchText => SettingsFocus::Rail(rail_line(&view)),
                        SettingsFocus::Rail(_) => SettingsFocus::Rows,
                    };
                    match view.focus {
                        SettingsFocus::Rail(r) => info!("pause menu: the keys on the rail ({})", r.name()),
                        SettingsFocus::Rows | SettingsFocus::SearchText => info!("pause menu: the keys on the rows"),
                    }
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
                }
                _ => match view.focus {
                    SettingsFocus::Rail(item) => {
                        let items: Vec<RailItem> = settings_rail(layout, view.simple(), view.scope);
                        let at = items.iter().position(|r| *r == item).unwrap_or(0);
                        // Advanced's rail is a row (#7674): Left and Right step along it too.
                        let across = !view.simple();
                        let step = if pressed.any(up.iter().copied()) || act("up") || (across && (pressed.just(KeyCode::ArrowLeft) || act("left"))) {
                            -1
                        } else if pressed.any(down.iter().copied()) || act("down") || (across && (pressed.just(KeyCode::ArrowRight) || act("right"))) {
                            1
                        } else {
                            0
                        };
                        if step < 0 && at == 0 && (pressed.any(up.iter().copied()) || act("up")) {
                            // Up from the rail's first line: the search's box over the rows,
                            // the keyboard's and a controller's way to it [design: #6625];
                            // Left there steps along Advanced's row as before (#7674).
                            focus_search(&mut view);
                            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
                        } else if step != 0 {
                            let to = items[step_row(at, step, items.len())];
                            view.focus = SettingsFocus::Rail(to);
                            info!("pause menu: rail {}", to.name());
                            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Focus });
                        } else if pressed.any(take_keys.iter().copied()) || act("pick") {
                            rail_take = Some(item);
                        }
                    }
                    SettingsFocus::SearchText => {}
                    SettingsFocus::Rows => {
                        let letters = !in_search && sel.is_some_and(|id| takes_letters(&settings, id));
                        if pressed.any(up.iter().copied()) || act("up") {
                            row_step = Some(-1);
                        } else if pressed.any(down.iter().copied()) || act("down") {
                            row_step = Some(1);
                        } else if pressed.just(KeyCode::PageUp) {
                            heading = Some(-1);
                        } else if pressed.just(KeyCode::PageDown) {
                            heading = Some(1);
                        } else if pressed.any(take_keys.iter().copied()) || act("pick") {
                            // On a slider with the keyboard, Enter puts the keys in its number
                            // (issue #6632); a controller types nothing, so A only chooses it.
                            match sel {
                                Some(id) if !controller && open_typed_value(&mut view, &settings, id, controls.aim_pixel_velocity, &mut sounds) => {}
                                _ => row_act = sel.map(|id| (id, RowAction::Activate)),
                            }
                        } else if pressed.just(KeyCode::ArrowLeft) || (letters && pressed.just(KeyCode::KeyA)) {
                            row_act = sel.map(|id| (id, RowAction::Step(-1)));
                        } else if pressed.just(KeyCode::ArrowRight) || (letters && pressed.just(KeyCode::KeyD)) {
                            row_act = sel.map(|id| (id, RowAction::Step(1)));
                        } else if pressed.just(KeyCode::Delete) {
                            row_act = sel.map(|id| (id, RowAction::Clear));
                        }
                    }
                },
            } }
            match rail_take {
                Some(RailItem::Tab(t)) => to_scope = Some(SettingsScope::Tab(t)),
                Some(RailItem::Changed) => to_scope = Some(SettingsScope::Changed),
                Some(RailItem::View(simple)) => {
                    view.advanced_view = simple;
                    if matches!(view.focus, SettingsFocus::Rail(RailItem::View(_))) {
                        view.focus = SettingsFocus::Rail(RailItem::View(!simple));
                    }
                    view.scroll = 0;
                    info!("pause menu: {} view", if simple { "Advanced" } else { "Simple" });
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Picked });
                }
                Some(RailItem::Defaults) => defaults(&view, layout, list, &mut commands, &mut sounds),
                // Back with the search open closes it, as Esc; only then does it leave.
                Some(RailItem::Back) if view.scope == SettingsScope::Search => {
                    sel = leave_search(&mut view, &mut sounds);
                    log_tab = true;
                }
                Some(RailItem::Back) => leave = true,
                None => {}
            }
            if !leave {
                if let Some(scope) = to_scope {
                    let on_rail = matches!(view.focus, SettingsFocus::Rail(_));
                    if scope != view.scope {
                        view.scroll = 0;
                    }
                    if scope != SettingsScope::Search {
                        close_search(&mut view);
                    }
                    view.scope = scope;
                    sel = None;
                    rows = sv::project(layout, list, scope, &vis, &view.found, &view.folding);
                    // On the rail the keys stay there, on the tab's line; a tab taken with
                    // rows to choose gives them to the rows (a click, Enter on the rail).
                    view.focus = if on_rail && (rail_take.is_none() || rows.is_empty()) { SettingsFocus::Rail(rail_line(&view)) } else { SettingsFocus::Rows };
                    log_tab = true;
                    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Picked });
                }
                if let Some(step) = row_step {
                    sel = sv::step_selectable(&rows, sel, step);
                }
                if let Some(step) = heading {
                    if let Some((id, p)) = sv::step_heading(&rows, sel, step) {
                        sel = Some(id);
                        // A jump always shows its heading, even onto the row already chosen
                        // (a single section wraps to its own first row) [design: #1953].
                        view.followed = None;
                        info!("pause menu: heading {}; selected {}", p.map_or_else(|| view.scope.name().to_string(), |p| p.path()), id.name(list));
                    }
                }
                if let Some((id, a)) = row_act {
                    act_on_row(id, a, &settings, menu.code_mods.as_deref(), &mut view, &mut fx, controls, &mut listening, &mut commands, &mut sounds);
                }
            }
            // Mouse and touch both deliver a position on the actual painted meter.
            let mut meter = touch_meter;
            if let Some((id, _)) = meter {
                sel = Some(id);
                view.focus = SettingsFocus::Rows;
            } else if let Some(id) = view.dragging {
                if mouse.pressed(MouseButton::Left) {
                    meter = meters.iter().find(|(b, _)| **b == PauseButton::Meter(id))
                        .and_then(|(_, at)| at.normalized).map(|p| (id, p.x + 0.5));
                } else {
                    view.dragging = None;
                }
            }
            match meter {
                Some((RowId::Setting(i), v)) => {
                    let v = v.clamp(0.0, 1.0);
                    if list.get(i).and_then(|s| s.slider).is_some_and(|s| s.fit(v) != s.fit(view_value(&view, i))) {
                        fx.sets.push((i, v));
                    }
                }
                Some((RowId::Control(ControlRow::Sensitivity(_)), v)) => {
                    let m = crate::bindings::sensitivity_at_part(v);
                    if (m - controls.sensitivity).abs() > 1e-4 {
                        commands.queue(move |world: &mut World| crate::bindings::set_sensitivity(world, m));
                    }
                }
                Some((RowId::Control(ControlRow::Vertical(_)), v)) => {
                    let m = crate::bindings::sensitivity_at_part(v);
                    if (m - controls.vertical).abs() > 1e-4 {
                        commands.queue(move |world: &mut World| crate::bindings::set_vertical(world, m));
                    }
                }
                Some((RowId::Control(ControlRow::AimSensitivity(_)), v)) if !controls.aim_pixel_velocity => {
                    let m = crate::bindings::sensitivity_at_part(v);
                    if (m - controls.aim).abs() > 1e-4 {
                        commands.queue(move |world: &mut World| crate::bindings::set_aim_sensitivity(world, m));
                    }
                }
                _ => {}
            }
            if leave {
                info!("pause menu: settings left, back to the column");
            }
            *page = if leave { Page::Main } else { Page::Settings { selected: sel } };
        }
        // The mod's page takes the pointer and the keys through its tiles
        // (`crate::tiles::input`); Esc, Backspace (when not typing in a mod search box) or
        // Back go back to the column [design, #6376]. MCM's window closing itself (its Back)
        // closes the page too (`crate::tiles::mods`).
        Page::Mods => {
            let by_mod = mods_page.as_deref().is_some_and(|m| m.closed);
            let typing = mods_page.as_deref().is_some_and(|m| m.text_input);
            let leave_key = keys.just_pressed(KeyCode::Escape) || (!typing && keys.just_pressed(KeyCode::Backspace));
            if by_mod || leave_key || clicked == Some(PauseButton::Back) || act("back") {
                info!("pause menu: mods page closed");
                *page = Page::Main;
            }
        }
        Page::Save { .. } if view.overwrite_ask.is_some() => {
            let (save_idx, mut yes_focus) = view.overwrite_ask.unwrap();
            let pick_key = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) || act("pick");
            let yes = keys.just_pressed(KeyCode::KeyY) || clicked == Some(PauseButton::OverwriteAnswer(true)) || act("yes") || (yes_focus && pick_key);
            let no = keys.any_just_pressed([KeyCode::KeyN, KeyCode::Escape, KeyCode::Backspace]) || tab_back || clicked == Some(PauseButton::OverwriteAnswer(false)) || clicked == Some(PauseButton::Back) || act("no") || act("back") || (!yes_focus && pick_key);
            let toggle = keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW, KeyCode::ArrowDown, KeyCode::KeyS, KeyCode::ArrowLeft, KeyCode::ArrowRight]) || act("up") || act("down");
            if yes {
                view.overwrite_ask = None;
                if let Some((path, _)) = menu.list.saves.get(save_idx).cloned() {
                    queue_manual_save(&mut menu, stem(&path), true);
                    sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
                    view.scroll = 0;
                    *page = Page::Main;
                }
            } else if no {
                view.overwrite_ask = None;
                info!("pause menu: overwrite cancelled");
                sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Back });
            } else if toggle {
                yes_focus = !yes_focus;
                view.overwrite_ask = Some((save_idx, yes_focus));
                sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Focus });
            }
        }
        Page::Save { selected } => {
            let rows = 1 + menu.list.saves.len();
            *selected = (*selected).min(rows - 1);
            let mut pick = None;
            if keys.any_just_pressed([KeyCode::Escape, KeyCode::Backspace]) || tab_back || clicked == Some(PauseButton::Back) || act("back") {
                *page = Page::Main;
                view.scroll = 0;
                sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Back });
            } else if let Some(PauseButton::SaveRow(i)) = clicked {
                if i < rows {
                    *selected = i;
                    pick = Some(i);
                }
            } else if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) || act("up") {
                *selected = (*selected).saturating_sub(1);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) || act("down") {
                *selected = (*selected + 1).min(rows - 1);
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) || act("pick") {
                pick = Some(*selected);
            }
            match pick {
                Some(0) => {
                    let name = new_save_name(&menu.cfg);
                    queue_manual_save(&mut menu, name, false);
                    sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
                    view.scroll = 0;
                    *page = Page::Main;
                }
                Some(i) => {
                    let save_idx = i - 1;
                    if let Some((path, _)) = menu.list.saves.get(save_idx) {
                        view.overwrite_ask = Some((save_idx, false));
                        info!("pause menu: overwrite {}?", stem(path));
                        sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
                    }
                }
                None => {}
            }
        }
        Page::Load { selected } if view.rename.is_some() => {
            // The rename prompt has the keys (module notes): the typed text from the
            // keyboard's messages, the rest from the keys' state (a controller's buttons
            // press keys there, `crate::pad::menu_keys`).
            let mut ask = view.rename.take().unwrap_or_default();
            for k in typed_in.as_ref().map_or(&[][..], |t| t.0.as_slice()) {
                match k {
                    SearchKey::Text(t) => ask.type_text(t),
                    SearchKey::Backspace => ask.backspace(),
                    SearchKey::Enter | SearchKey::Escape => {}
                }
            }
            if keys.just_pressed(KeyCode::ArrowUp) || act("up") {
                ask.step(-1);
            } else if keys.just_pressed(KeyCode::ArrowDown) || act("down") {
                ask.step(1);
            } else if keys.just_pressed(KeyCode::ArrowRight) {
                ask.add();
            } else if keys.just_pressed(KeyCode::ArrowLeft) {
                ask.backspace();
            } else if keys.just_pressed(KeyCode::Delete) {
                ask.clear();
            }
            let yes = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]) || clicked == Some(PauseButton::RenameAnswer(true)) || act("yes");
            let no = keys.just_pressed(KeyCode::Escape) || clicked == Some(PauseButton::RenameAnswer(false)) || clicked == Some(PauseButton::Back) || act("no") || act("back");
            let save = menu.list.saves.get(ask.row).map(|(p, _)| p.clone());
            match save {
                None => info!("pause menu: rename cancelled"),
                Some(_) if no => {
                    info!("pause menu: rename cancelled");
                    sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Back });
                }
                Some(path) if yes => match fnv_save::rename(&path, ask.name()) {
                    Ok(new) => {
                        info!("pause menu: renamed {} to {}", stem(&path), stem(&new));
                        // The extender's rename events, the old name's pair and then the new name's
                        // (#9155). The same name entered again renames nothing and sends nothing.
                        if new != path {
                            let new = new.clone();
                            commands.queue(move |world: &mut World| {
                                let n = crate::save::save_file_events(world, "RenameGame", "RenameGameName", &path)
                                    + crate::save::save_file_events(world, "RenameNewGame", "RenameNewGameName", &new);
                                info!("scripts: RenameGame, RenameGameName, RenameNewGame, RenameNewGameName ({n} handlers ran)");
                            });
                        }
                        sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Picked });
                        menu.list.open(menu.cfg.dir.as_deref());
                        *selected = menu.list.saves.iter().position(|(p, _)| *p == new).unwrap_or(*selected).min(menu.list.saves.len().saturating_sub(1));
                    }
                    Err(e) => {
                        let why = save_rename::refusal(&e);
                        info!("pause menu: rename refused: {why} ({e})");
                        ask.error = Some(why);
                        view.rename = Some(ask);
                    }
                },
                Some(_) => view.rename = Some(ask),
            }
        }
        Page::Load { selected } if view.delete_ask.is_some() => {
            // The delete question has the keys (module notes).
            let yes = keys.any_just_pressed([KeyCode::KeyY, KeyCode::Enter, KeyCode::NumpadEnter]) || clicked == Some(PauseButton::DeleteAnswer(true)) || act("yes");
            let no = keys.any_just_pressed([KeyCode::KeyN, KeyCode::Escape, KeyCode::Backspace]) || clicked == Some(PauseButton::DeleteAnswer(false)) || act("no") || act("back");
            if yes {
                let row = view.delete_ask.take().unwrap_or(*selected);
                if let Some((path, _)) = menu.list.saves.get(row).cloned() {
                    match delete_save(&path) {
                        Ok(()) => {
                            info!("pause menu: deleted {}", path.display());
                            // The extender's DeleteGame and DeleteGameName, once the file is gone (#9155).
                            commands.queue(move |world: &mut World| {
                                let n = crate::save::save_file_events(world, "DeleteGame", "DeleteGameName", &path);
                                info!("scripts: DeleteGame, DeleteGameName ({n} handlers ran)");
                            });
                        }
                        Err(e) => warn!("pause menu: could not delete {}: {e}", path.display()),
                    }
                    menu.list.open(menu.cfg.dir.as_deref());
                    *selected = (*selected).min(menu.list.saves.len().saturating_sub(1));
                }
            } else if no {
                view.delete_ask = None;
                view.rename = None;
                info!("pause menu: delete cancelled");
            }
        }
        Page::Load { selected } if view.load_ask.is_some() => {
            // The newer-build question has the keys, as the delete question does.
            let yes = keys.any_just_pressed([KeyCode::KeyY, KeyCode::Enter, KeyCode::NumpadEnter]) || clicked == Some(PauseButton::LoadAnswer(true)) || act("yes");
            let no = keys.any_just_pressed([KeyCode::KeyN, KeyCode::Escape, KeyCode::Backspace]) || clicked == Some(PauseButton::LoadAnswer(false)) || act("no") || act("back");
            if yes {
                let row = view.load_ask.take().map_or(*selected, |a| a.0);
                if let Some((path, _)) = menu.list.saves.get(row) {
                    info!("pause menu: load {} (newer build's save, the player went on)", path.display());
                    commands.queue(reset_resume);
                    LOAD_PAGE_BACK.store(false, std::sync::atomic::Ordering::Relaxed);
                    LOAD_PAGE_PICKED.store(true, std::sync::atomic::Ordering::Relaxed);
                    menu.loads.write(crate::save::LoadRequest { path: path.clone() });
                }
            } else if no {
                view.load_ask = None;
                info!("pause menu: load of a newer build's save cancelled");
            }
        }
        Page::Load { selected } => {
            let rows = menu.list.saves.len();
            let mut pick = None;
            if (keys.just_pressed(KeyCode::Delete) || clicked == Some(PauseButton::Delete) || act("delete")) && *selected < rows {
                view.delete_ask = Some(*selected);
                menu.list.import.status = None;
                info!("pause menu: delete {}?", menu.list.saves.get(*selected).map(|(p, _)| stem(p)).unwrap_or_default());
            } else if (keys.any_just_pressed([KeyCode::KeyR, KeyCode::F6]) || clicked == Some(PauseButton::Rename) || act("rename")) && *selected < rows {
                let name = menu.list.saves.get(*selected).map(|(p, _)| stem(p)).unwrap_or_default();
                info!("pause menu: rename {name}?");
                view.rename = Some(save_rename::RenameAsk::new(*selected, &name));
                menu.list.import.status = None;
            } else if keys.any_just_pressed([KeyCode::Escape, KeyCode::Backspace]) || tab_back || clicked == Some(PauseButton::Back) || act("back") {
                info!("pause menu: load page left, back to the column");
                *page = Page::Main;
                LOAD_PAGE_PICKED.store(false, std::sync::atomic::Ordering::Relaxed);
                LOAD_PAGE_BACK.store(true, std::sync::atomic::Ordering::Relaxed);
            } else if let Some(PauseButton::LoadRow(i)) = clicked {
                *selected = i;
                pick = Some(i);
            } else if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) || act("up") {
                *selected = (*selected).min(rows.saturating_sub(1)).saturating_sub(1);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) || act("down") {
                *selected = (*selected + 1).min(rows.saturating_sub(1));
            } else if (keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) || act("pick")) && *selected < rows {
                pick = Some(*selected);
            }
            if let Some((i, (path, header))) = pick.and_then(|i| menu.list.saves.get(i).map(|save| (i, save))) {
                let warnings = crate::codemods::load_menu_warnings(menu.script.as_deref(), menu.code_mods.as_deref(), header);
                if !warnings.is_empty() && !view.drawn.as_ref().is_some_and(|drawn|
                    drawn.page == (Page::Load { selected: i }) && drawn.load_codemod_warnings == warnings
                ) {
                    return;
                }
                // A save a newer build or save format made asks first (a nightly's,
                // docs/design/nightly-channel.md §6; a newer release's or format's, #7912).
                if let Some(warning) = header.load_warning(nvf_build::this()) {
                    info!("pause menu: load {}? {warning}", stem(path));
                    view.load_ask = Some((i, warning));
                    menu.list.import.status = None;
                    return;
                }
                info!("pause menu: load {}", path.display());
                commands.queue(reset_resume);
                LOAD_PAGE_BACK.store(false, std::sync::atomic::Ordering::Relaxed);
                LOAD_PAGE_PICKED.store(true, std::sync::atomic::Ordering::Relaxed);
                menu.loads.write(crate::save::LoadRequest { path: path.clone() });
            }
        }
    }
    // The settings page made whole again after the keys (a new tab, a row of another).
    if let Page::Settings { selected } = *page {
        if view.scope == SettingsScope::Search {
            refresh_search(&mut view, layout, list);
        }
        let (scope, sel, e) = sv::normalize(layout, list, view.scope, selected, &vis, &view.found, &view.folding);
        view.scope = scope;
        page.set_if_neq(Page::Settings { selected: sel });
        rows = e;
    }
    // The settings page's and the load page's window of rows: the wheel, the scroll bar's
    // arrows and its marker move it, and the choice with it where it would leave the
    // window; else the window follows the choice (the keys'; the pointer takes only rows in
    // the window, so it never moves it).
    let window = match *page {
        Page::Settings { .. } => Some((rows.len(), settings_window_in(lines, view.columns(), row_step(view.advanced())))),
        Page::Save { .. } if view.overwrite_ask.is_none() => Some((1 + menu.list.saves.len(), LOAD_WINDOW)),
        Page::Save { selected } => {
            view.scroll = crate::menu::model::keep_in_view(view.scroll, selected, 1 + menu.list.saves.len(), LOAD_ROWS);
            None
        }
        Page::Load { .. } if view.delete_ask.is_none() && view.rename.is_none() && view.load_ask.is_none() => Some((menu.list.saves.len(), LOAD_WINDOW)),
        Page::Load { selected } => {
            view.scroll = crate::menu::model::keep_in_view(view.scroll, selected, menu.list.saves.len(), LOAD_ROWS);
            None
        }
        Page::Main | Page::Mods => None,
    };
    if let Some((n, w)) = window.filter(|w| w.0 > 0) {
        use bevy::input::mouse::MouseScrollUnit;
        view.wheel += menu.scroll.as_ref().map_or(0.0, |s| match s.unit {
            MouseScrollUnit::Line => s.delta.y,
            MouseScrollUnit::Pixel => s.delta.y / WHEEL_PIXELS,
        });
        let notches = view.wheel.trunc();
        view.wheel -= notches;
        // The wheel turned down shows the rows further down.
        let mut by = -(notches as i64) + i64::from(act("wheel-down")) - i64::from(act("wheel-up"));
        if let Some(PauseButton::ScrollStep(s)) = clicked {
            by += i64::from(s);
        }
        // In columns a notch or an arrow moves the window a column (#7674).
        let cols = if matches!(*page, Page::Settings { .. }) { view.columns() } else { 1 };
        let per = (w.shown / cols).max(1);
        if cols > 1 {
            by *= per as i64;
        }
        let last = if cols > 1 { sv::last_first(n, w.shown, per) } else { n.saturating_sub(w.shown) };
        let mut first = view.scroll.min(last);
        let mut scrolled = by != 0;
        if let Some(next) = touch_action.first {
            by = next as i64 - first as i64;
            scrolled = true;
        }
        let on_track = |y: f32| track_first(w, n, y, last, cols, per);
        if let Some(track_y) = touch_action.track {
            first = on_track(track_y);
            by = 0;
            scrolled = true;
        }
        if view.bar_dragging {
            if mouse.pressed(MouseButton::Left) {
                if let Some(p) = meters.iter().find(|(b, _)| **b == PauseButton::ScrollTrack).and_then(|(_, at)| at.normalized) {
                    first = on_track(p.y + 0.5);
                    scrolled = true;
                }
            } else {
                view.bar_dragging = false;
            }
        }
        if scrolled {
            first = (first as i64 + by).clamp(0, last as i64) as usize;
        }
        match &mut *page {
            Page::Settings { selected } if scrolled => {
                first = sv::land(&rows, first, by, w.shown);
                *selected = sv::clamp_into_window(&rows, first, *selected, w.shown);
                view.followed = *selected;
            }
            Page::Settings { selected } => {
                first = sv::window_first_in(&rows, first, *selected, view.followed, w.shown, per);
                view.followed = *selected;
            }
            Page::Save { selected } | Page::Load { selected } if scrolled => *selected = (*selected).clamp(first, (first + w.shown).min(n) - 1),
            Page::Save { selected } | Page::Load { selected } => first = crate::menu::model::keep_in_view(first, *selected, n, w.shown),
            Page::Main | Page::Mods => {}
        }
        if cols > 1 && scrolled {
            first = settle_columns(first, view.scroll, None, per, w.shown, n);
        }
        if first != view.scroll {
            info!("pause menu: rows {}-{} of {} shown", first + 1, (first + w.shown).min(n), n);
            view.scroll = first;
        }
    }
    if let Page::Settings { selected } = *page {
        remember(&mut view, selected);
        let tab = match view.last {
            Some((SettingsScope::Tab(t), ..)) => Some(t),
            _ => None,
        };
        if let (Some(t), Some(store)) = (tab, tab_store.as_mut()) {
            store.keep(t);
        }
        if let Some(store) = tab_store.as_mut() {
            store.keep_folding(&view.folding);
        }
        if log_open {
            info!("pause menu: settings open on {}; selected {}", view.scope.name(), selected.map_or_else(|| "none".to_string(), |id| id.name(list)));
        }
        if log_tab {
            let what = if matches!(view.scope, SettingsScope::Tab(_)) { "tab" } else { "list" };
            info!("pause menu: {what} {}; selected {}", view.scope.name(), selected.map_or_else(|| "none".to_string(), |id| id.name(list)));
        }
        if let Some(k) = log_select {
            info!("pause menu: select {k}: {} on {}", selected.map_or_else(|| "none".to_string(), |id| id.name(list)), view.scope.name());
        }
        // The search's text changed: what it finds now (the rows as listed).
        if view.scope == SettingsScope::Search && view.search.logged.as_deref() != Some(view.search.query.as_str()) {
            let q = view.search.query.clone();
            if !q.is_empty() {
                let keys: Vec<String> = rows
                    .iter()
                    .filter_map(|e| match e {
                        ViewEntry::Row(id) => Some(id.name(list)),
                        ViewEntry::Heading(_) | ViewEntry::Crumb(_) | ViewEntry::Gap => None,
                    })
                    .collect();
                info!("pause menu: search \"{q}\": {} result(s); keys {}", keys.len(), keys.join(","));
            }
            view.search.logged = Some(q);
        }
        if inspect {
            log_inspect(list, &view, selected, &rows, &settings_rail(layout, view.simple(), view.scope));
        }
    }
    if let Page::Save { selected } = *page {
        if let Some(save_idx) = selected.checked_sub(1) {
            let SaveMenu { list, images, .. } = &mut menu;
            list.ensure_thumb(save_idx, images);
        }
    }
    if let Page::Load { selected } = *page {
        let SaveMenu { list, images, .. } = &mut menu;
        if load_selection_after_hover.is_some_and(|before| before != selected) {
            list.import.status = None;
        }
        list.ensure_thumb(selected, images);
    }
    // The pointer or the keys moved the first page's choice or the question's: its sound.
    if view.main_selected != main_before && *page == Page::Main || (view.confirm.is_some() && confirm_before.is_some() && view.confirm != confirm_before) {
        sounds.write(UiSound { menu: UiMenu::Pause, event: UiEvent::Focus });
    }
    // The Tweaks tab's Category row: the group after or before, the list from its top.
    if fx.group_open {
        open_dropdown(&mut view, GROUP_LIST);
    }
    if let (Some(step), SettingsScope::Tab(t)) = (fx.group_step, view.scope) {
        let groups = layout.tab(t).map(|t| t.subgroups()).unwrap_or_default();
        if !groups.is_empty() {
            let at = view.folding.group_of(&groups).and_then(|g| groups.iter().position(|x| *x == g)).unwrap_or(0);
            let to = groups[(at as i32 + step).rem_euclid(groups.len() as i32) as usize];
            view.folding.group = Some(to.to_string());
            view.scroll = 0;
            info!("pause menu: tweaks category {to}");
            sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
        }
    }
    for i in fx.flips {
        if view_disabled(&view, i) { continue; }
        sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
        commands.queue(move |world: &mut World| {
            crate::settings::flip(world, i);
        });
    }
    for (i, n) in fx.steps {
        if view_disabled(&view, i) { continue; }
        sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
        commands.queue(move |world: &mut World| {
            crate::settings::step_slider(world, i, n);
        });
    }
    for (i, v) in fx.sets {
        if view_disabled(&view, i) { continue; }
        commands.queue(move |world: &mut World| {
            crate::settings::set_slider(world, i, v);
        });
    }
    for (i, name) in fx.picks {
        if view_disabled(&view, i) { continue; }
        if view_out_of_reach(&view, i, &name) {
            refuse_choice(&mut commands, i, name);
            continue;
        }
        pick_choice(&mut commands, &mut sounds, i, name);
    }
}

/// A choice out of reach asked for: nothing taken, `crate::settings::pick` logs why.
fn refuse_choice(commands: &mut Commands, i: usize, name: String) {
    commands.queue(move |world: &mut World| {
        crate::settings::pick(world, i, &name);
    });
}

/// Whether choice `name` of list row `i` was out of reach when the page was last drawn.
fn view_out_of_reach(view: &PauseView, i: usize, name: &str) -> bool {
    let Some(d) = view.drawn.as_ref() else { return false };
    let Some((names, _)) = d.list(i) else { return false };
    names.iter().position(|n| n == name).is_some_and(|k| d.choice_reason(i, k).is_some())
}

/// Take choice `name` of list row `i` (`crate::settings::pick`).
fn pick_choice(commands: &mut Commands, sounds: &mut MessageWriter<crate::ui_sounds::UiSound>, i: usize, name: String) {
    use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
    sounds.write(UiSound { menu: UiMenu::Settings, event: UiEvent::Flipped });
    commands.queue(move |world: &mut World| {
        crate::settings::pick(world, i, &name);
    });
}

/// The Tweaks tab's Category row's list, in place of a list row's index ([`Dropdown::row`],
/// [`Drawn::lists`]).
const GROUP_LIST: usize = usize::MAX;

/// The row whose list is `i` ([`Dropdown::row`]): list row `i`, or the Category row for
/// [`GROUP_LIST`].
fn list_row_id(i: usize) -> RowId {
    if i == GROUP_LIST {
        RowId::Group
    } else {
        RowId::Setting(i)
    }
}

/// Open list row `i`'s dropdown on its chosen one.
fn open_dropdown(view: &mut PauseView, i: usize) {
    if view_disabled(view, i) { return; }
    let Some((names, chosen)) = view.drawn.as_ref().and_then(|d| d.list(i)) else { return };
    let at = names.iter().position(|n| n == chosen).unwrap_or(0);
    let shown = DROP_ROWS;
    let first = (at + 1).saturating_sub(shown).min(names.len().saturating_sub(shown));
    info!("pause menu: the list of {} choice(s) open", names.len());
    view.dropdown = Some(Dropdown { row: i, at, first });
}

/// The choice `step` (-1 or 1) from list row `i`'s chosen one, not past the ends, passing
/// over those out of reach.
fn neighbour(view: &PauseView, i: usize, step: i32) -> Option<String> {
    if view_disabled(view, i) { return None; }
    let d = view.drawn.as_ref()?;
    let (names, chosen) = d.list(i)?;
    let mut at = names.iter().position(|n| n == chosen)? as i32;
    loop {
        at += step;
        let k = usize::try_from(at).ok()?;
        let name = names.get(k)?;
        if d.choice_reason(i, k).is_none() {
            return Some(name.clone());
        }
    }
}

/// Whether row `i` was disabled when the page was last drawn.
fn view_disabled(view: &PauseView, i: usize) -> bool {
    view.drawn.as_ref().and_then(|d| d.disabled.get(i)).is_some_and(Option::is_some)
}

/// Row `i`'s value as the page last drew it.
fn view_value(view: &PauseView, i: usize) -> f32 {
    view.drawn.as_ref().and_then(|d| d.states.get(i).copied()).unwrap_or(0.0)
}

/// The main page's status line: the save asked from this menu, once written.
fn show_status(mut done: MessageReader<crate::save::SaveDone>, mut status: ResMut<PauseStatus>) {
    for d in done.read() {
        if status.waiting_for.as_ref() != Some(&d.path) {
            continue;
        }
        status.waiting_for = None;
        status.line = match &d.result {
            Ok(()) => format!("Saved \"{}\"", stem(&d.path)),
            Err(e) => format!("Save failed: {e}"),
        };
    }
}

/// The settings page made whole for the state the frame's changes left (a row hidden or
/// shown since the keys moved): what it lists, its choice, its window, an open dropdown or
/// drag on a row no longer listed closed; and the lines it lists and its rail.
fn settings_rail(layout: &ResolvedLayout, simple: bool, scope: SettingsScope) -> Vec<RailItem> {
    let mut rail = crate::settings_view::rail_shown(layout, simple);
    if scope == codemod_settings::SCOPE {
        rail.retain(|item| *item != RailItem::Defaults);
    }
    rail
}

fn settings_now(world: &mut World, list: &[Setting], selected: Option<RowId>) -> (Option<RowId>, Vec<ViewEntry>, Vec<RailItem>) {
    use crate::settings_view as sv;
    let vis = Visibility::of_world(world);
    if !world.contains_resource::<SettingsLayout>() {
        world.init_resource::<SettingsLayout>();
    }
    let (scope, sel, entries, rail) = world.resource_scope(|world, mut layout: Mut<SettingsLayout>| {
        let l = layout.refresh(list);
        let mut view = world.resource_mut::<PauseView>();
        if view.scope == SettingsScope::Search {
            refresh_search(&mut view, l, list);
        }
        let simple = view.simple();
        let (scope, sel, entries) = sv::normalize(l, list, view.scope, selected, &vis, &view.found, &view.folding);
        // A Changed row put back leaves the list: the choice goes to the row after it.
        let before = view.drawn.as_ref().filter(|d| d.scope == SettingsScope::Changed && scope == SettingsScope::Changed).map(|d| d.entries.clone()).unwrap_or_default();
        let sel = sv::reselect(&before, &entries, selected).filter(|id| sv::slot_of(&entries, *id).is_some()).or(sel);
        (scope, sel, entries, settings_rail(l, simple, scope))
    });
    let settings_scale = world.get_resource::<SettingsMenuScale>().map_or(1.0, |s| s.scale());
    let mut view = world.resource_mut::<PauseView>();
    let settings_scale = view.page_scale(settings_scale);
    view.scope = scope;
    // The Changed list: logged as its rows change [design: #1953].
    if scope == SettingsScope::Changed {
        if view.changed_logged.as_ref() != Some(&view.found.changed) {
            let keys: Vec<String> = view.found.changed.iter().map(|id| id.name(list)).collect();
            info!("pause menu: changed {} row(s); keys {}", keys.len(), keys.join(","));
            view.changed_logged = Some(view.found.changed.clone());
        }
    } else {
        view.changed_logged = None;
    }
    view.set_lines(settings_scale);
    let lines = view.lines();
    let at = sel.and_then(|id| sv::slot_of(&entries, id));
    // In columns the window moves a column at a time, so a row keeps its column (#7674), and
    // may start past the last full window, on the last column's start (#8312).
    let cols = view.columns();
    let per = if cols > 1 { (lines / cols).max(1) } else { lines.max(1) };
    view.scroll = settings_first(&entries, view.scroll, view.settled, at, lines, per);
    view.settled = view.scroll;
    if view.dropdown.is_some_and(|o| sv::slot_of(&entries, list_row_id(o.row)).is_none()) {
        view.dropdown = None;
    }
    if view.dragging.is_some_and(|id| sv::slot_of(&entries, id).is_none()) {
        view.dragging = None;
    }
    // The colours' sliders: logged as they show or hide [design: #1953].
    if view.colours_shown != Some(vis.colours) {
        let says = |on: bool| if on { "shown" } else { "hidden" };
        info!("pause menu: colour sliders HUD {}, Pip-Boy {}", says(vis.colours[0]), says(vis.colours[1]));
        view.colours_shown = Some(vis.colours);
    }
    if sel != selected {
        *world.resource_mut::<Page>() = Page::Settings { selected: sel };
    }
    (sel, entries, rail)
}

/// The settings page's first line this frame (`settings_now`), from the window's `scroll` and
/// where it last settled (`settled`), with the chosen line `at`, `lines` shown in columns of
/// `per` (`per` equal to `lines`: one list). The window follows the choice when it is not
/// drawn; in columns it then settles on a column's start [`settle_columns`]. Every step takes
/// [`crate::settings_view::last_first`] as the window's last start, so a window there stays (#8312).
fn settings_first(entries: &[crate::settings_view::ViewEntry], scroll: usize, settled: usize, at: Option<usize>, lines: usize, per: usize) -> usize {
    let first = scroll.min(crate::settings_view::last_first(entries.len(), lines, per));
    let first = if at.is_some_and(|k| !crate::settings_view::drawn_slots(entries, first, lines).contains(&k)) { crate::settings_view::follow_in(entries, first, at, lines, per) } else { first };
    if per < lines.max(1) {
        settle_columns(first, settled, at, per, lines, entries.len())
    } else {
        first
    }
}

/// The first line of a window of `lines` lines in columns of `per` (#7674): `first` moved to
/// a column's start (on, past `before`, when it moved down; back, else), then the chosen line
/// `at` kept in the window, the window never further than the list's last column needs.
fn settle_columns(first: usize, before: usize, at: Option<usize>, per: usize, lines: usize, len: usize) -> usize {
    let per = per.max(1);
    let mut first = if first.is_multiple_of(per) {
        first
    } else if first > before {
        first.div_ceil(per) * per
    } else {
        first / per * per
    };
    if let Some(k) = at {
        if k < first {
            first = k / per * per;
        } else if k >= first + lines {
            first = ((k / per + 1) * per).saturating_sub(lines);
        }
    }
    first.min(crate::settings_view::last_first(len, lines, per))
}

/// What the page shows now.
fn drawn_now(world: &mut World) -> Drawn {
    let on_settings = matches!(*world.resource::<Page>(), Page::Settings { .. });
    let settings_scale = world.get_resource::<SettingsMenuScale>().map_or(1.0, |s| s.scale());
    let settings_scale = if on_settings { world.resource::<PauseView>().page_scale(settings_scale) } else { settings_scale };
    let aspect = world.query_filtered::<&bevy::window::Window, With<bevy::window::PrimaryWindow>>().iter(world).next().filter(|w| w.height() > 0.0).map_or(VIEW_W / 960.0, |w| w.width() / w.height());
    // Kept for the settings page's scope ([`settings_units`]): a narrow view draws it smaller.
    WINDOW_ASPECT.store(aspect.to_bits(), std::sync::atomic::Ordering::Relaxed);
    let _units = on_settings.then(|| settings_units(settings_scale, world.resource::<PauseView>().advanced()));
    let view_w = 960.0 * aspect * crate::interface::menu_room();
    // In the page's units: wider where a smaller menu scale leaves room (`page_h`).
    let view_w = view_w.round() as u32;
    let list = world.resource::<Settings>().list().to_vec();
    let states: Vec<f32> = world.resource::<Settings>().values(world);
    if matches!(*world.resource::<Page>(), Page::Settings { .. }) {
        if world.resource::<PauseView>().defaults.is_none() {
            let start = world.get_resource::<crate::settings::StartStates>().map(|s| s.0.clone()).filter(|s| s.len() == states.len());
            // Without the start's states the lists' states are taken now too, as the INI
            // keeps them (what Defaults and the Changed list go by).
            if start.is_none() && !world.contains_resource::<crate::settings::StartChoices>() {
                let now = crate::settings::choices_now(world);
                world.insert_resource(now);
            }
            world.resource_mut::<PauseView>().defaults = Some(start.unwrap_or_else(|| states.clone()));
        }
        changed_now(world, &list);
    }
    let (page, lines, rail) = match *world.resource::<Page>() {
        Page::Settings { selected } => {
            let (sel, lines, rail) = settings_now(world, &list, selected);
            (Page::Settings { selected: sel }, lines, rail)
        }
        page => (page, Vec::new(), Vec::new()),
    };
    let disabled: Vec<_> = (0..list.len()).map(|i| world.resource::<Settings>().disabled_status(world, i)).collect();
    // Each category listed: its rows shown now and whether it is open; the Tweaks tab's group.
    let (headings, group) = {
        let vis = Visibility::of_world(world);
        let none = crate::settings_layout::ResolvedLayout::default();
        let layout = world.get_resource::<SettingsLayout>().map_or(&none, |l| &l.layout);
        let view = world.resource::<PauseView>();
        let ids = match view.scope {
            SettingsScope::Search => &view.found.search[..],
            SettingsScope::Changed => &view.found.changed[..],
            SettingsScope::Tab(_) => &[][..],
        };
        let places = if ids.is_empty() { Vec::new() } else { crate::settings_view::place_counts(layout, &list, ids, &vis) };
        let headings = lines
            .iter()
            .filter_map(|e| match e {
                ViewEntry::Heading(p) => Some((*p, crate::settings_view::category_count(layout, &list, p, &vis), view.folding.is_open(p))),
                ViewEntry::Crumb(p) => Some((*p, places.iter().find(|(q, _)| q == p).map_or(0, |(_, n)| *n), view.folding.crumb_open(p))),
                _ => None,
            })
            .collect();
        let group = match view.scope {
            SettingsScope::Tab(t) => view.folding.group_of(&layout.tab(t).map(|t| t.subgroups()).unwrap_or_default()),
            _ => None,
        };
        (headings, group)
    };
    let notes: Vec<_> = (0..list.len()).map(|i| world.resource::<Settings>().note_now(world, i)).collect();
    let mut lists: Vec<(usize, Vec<String>, String)> = {
        let settings = world.resource::<Settings>();
        (0..list.len()).filter_map(|i| settings.choices(i).map(|c| (i, (c.names)(world), (c.chosen)(world)))).collect()
    };
    // The Tweaks tab's groups, for its Category row's list ([`GROUP_LIST`]).
    if let (Some(g), SettingsScope::Tab(t)) = (group, world.resource::<PauseView>().scope) {
        let groups = world.get_resource::<SettingsLayout>().and_then(|l| l.layout.tab(t)).map(|t| t.subgroups()).unwrap_or_default();
        lists.push((GROUP_LIST, groups.iter().map(|s| s.to_string()).collect(), g.to_string()));
    }
    let looks: Vec<(usize, ListLooks)> = {
        let settings = world.resource::<Settings>();
        lists
            .iter()
            .filter(|(i, _, _)| settings.choice_looks(*i).is_some())
            .map(|(i, names, chosen)| {
                let i = *i;
                let looks = ListLooks {
                    labels: names.iter().map(|n| settings.choice_label(world, i, n)).collect(),
                    reasons: names.iter().map(|n| settings.choice_unavailable(world, i, n)).collect(),
                    chosen: (settings.choice_label(world, i, chosen), settings.choice_unavailable(world, i, chosen)),
                };
                (i, looks)
            })
            .collect()
    };
    let keep = world.get_resource::<crate::settings::PendingKeep>().map(|p| {
        let now = world.get_resource::<Time<Real>>().map_or(0.0, |t| t.elapsed_secs_f64());
        (list.get(p.row).map_or("choice", |s| s.label), p.left(now), world.resource::<PauseView>().keep_selected)
    });
    let main: Option<Vec<(std::borrow::Cow<'static, str>, bool)>> = world
        .get_resource::<crate::main_menu::MainMenu>()
        .filter(|m| m.open)
        .map(|m| m.column().into_iter().map(|(l, ok)| (std::borrow::Cow::Borrowed(l), ok)).collect());
    let stand_ins: Vec<(RowId, Vec<String>)> = {
        let view = world.resource::<PauseView>();
        let ids = match view.scope {
            SettingsScope::Search => view.found.search.as_slice(),
            SettingsScope::Changed => view.found.changed.as_slice(),
            SettingsScope::Tab(_) => &[],
        };
        let vis = Visibility::of_world(world);
        crate::settings_view::stands_for(&list, ids, &vis).into_iter().map(|(by, rows)| (by, rows.into_iter().map(|r| stand_in_name(&list, r)).collect())).collect()
    };
    // Over a game only, on the first page and the settings page (not over the load page's
    // rows or a mod's page).
    let report_shown = main.is_none() && matches!(page, Page::Main | Page::Settings { .. }) && world.get_resource::<ReportEntry>().is_some_and(|r| r.shown);
    let view = world.resource::<PauseView>();
    let list = world.resource::<LoadList>();
    let thumb = list.thumb.as_ref().map(|(i, h)| (*i, h.is_some()));
    let load_codemod_warnings = if let Page::Load { selected } = page {
        list.saves.get(selected).map_or_else(Vec::new, |(_, header)| {
            crate::codemods::load_menu_warnings(world.get_resource(), world.get_resource(), header)
        })
    } else {
        Vec::new()
    };
    let code_mods = (matches!(page, Page::Settings { .. }) && view.scope == codemod_settings::SCOPE)
        .then(|| world.get_resource::<crate::codemods::Launch>())
        .flatten()
        .map(|launch| (view.code_mods.clone(), codemod_settings::rows(launch)));
    Drawn {
        page,
        code_mods,
        entries: lines,
        scope: view.scope,
        focus: view.focus,
        rail,
        rail_hover: view.rail_hover.filter(|_| matches!(page, Page::Settings { .. })),
        listening: world.get_resource::<Listening>().and_then(|l| l.0).map(|l| l.0),
        main_selected: view.main_selected,
        confirm: view.confirm,
        states,
        disabled,
        notes,
        status: world.resource::<PauseStatus>().line.clone(),
        resume: if page == Page::Main && view.confirm.is_none() { resume_line_now(world) } else { None },
        under_main: main.is_some(),
        mod_window: page == Page::Mods && world.get_resource::<crate::tiles::mods::ModsPage>().is_some_and(|m| m.mcm_open),
        pause_overlay: page == Page::Main
            && main.is_none()
            && world
                .get_resource::<crate::script::ScriptState>()
                .and_then(|s| s.rt.as_ref())
                .is_some_and(|rt| crate::tiles::mods::pause_overlay_active(&rt.game.ui_tree)),
        column: main.unwrap_or_else(|| {
            let tweaks = world.get_resource::<crate::tweaks::TweakSettings>();
            let console_on = tweaks.is_some_and(|t| t.help_is_console);
            let console_label = tweaks.map_or(CONSOLE_LABEL, crate::tweaks::TweakSettings::console_label);
            let help_on = world
                .get_resource::<crate::script::ScriptState>()
                .and_then(|s| s.rt.as_ref())
                .is_some_and(|rt| crate::tiles::mods::help_overlay_installed(&rt.game.ui_tree));
            entries(world.get_resource::<ModsEntry>().is_some_and(|m| m.0), help_on, console_on, world.get_resource::<crate::lobby::CoopSwitch>().is_some_and(|s| s.on))
                .iter()
                .map(|e| (e.label_with(console_label), true))
                .collect()
        }),
        advanced: matches!(page, Page::Settings { .. }) && view.advanced(),
        cols: if matches!(page, Page::Settings { .. }) { view.columns() } else { 1 },
        thumb,
        load_codemod_warnings,
        controls: world.get_resource::<crate::bindings::Bindings>().map(|b| b.all().map(|(c, _)| b.text_on(c)).collect()).unwrap_or_default(),
        controls_greyed: crate::bindings::GAME_CONTROLS.iter().map(|(c, _, _)| crate::stance::binding_greyed(world, *c)).collect(),
        controls_warn: world.get_resource::<crate::bindings::Bindings>().map(|b| crate::bindings::GAME_CONTROLS.iter().map(|(c, _, _)| crate::bindings::overlap_note(b, *c)).collect()).unwrap_or_default(),
        capture: world.get_resource::<crate::bindings::Bindings>().zip(world.get_resource::<crate::pad::capture::PadCapture>()).and_then(|(b, c)| c.shown(b.timing())).and_then(|p| p.shown(crate::pad::pad_labels())),
        hold_time: world.get_resource::<crate::bindings::Bindings>().map_or(crate::pad::resolver::HOLD_TIME, |b| b.hold_time),
        double_tap: world.get_resource::<crate::bindings::Bindings>().map_or(crate::pad::resolver::DOUBLE_TAP_WINDOW, |b| b.double_tap),
        combo_window: world.get_resource::<crate::bindings::Bindings>().map_or(crate::pad::resolver::COMBO_WINDOW, |b| b.combo_window),
        device: world.get_resource::<crate::bindings::Bindings>().map_or(("Keyboard and Mouse", false), |b| (b.device.name(), b.device == crate::bindings::InputDevice::Controller)),
        automatic_input: world.get_resource::<crate::bindings::Bindings>().is_some_and(|b| b.automatic_input_switching),
        rumble: world.get_resource::<crate::bindings::Bindings>().is_some_and(|b| b.rumble),
        invert_y: world.get_resource::<crate::bindings::Bindings>().is_some_and(|b| b.invert_y),
        sensitivity: world.get_resource::<crate::bindings::Bindings>().map_or(1.0, |b| b.sensitivity()),
        vertical: world.get_resource::<crate::bindings::Bindings>().map_or(1.0, |b| b.vertical_sensitivity()),
        aim_pixel_velocity: world.get_resource::<crate::bindings::Bindings>().is_some_and(|b| b.aim_pixel_velocity()),
        aim: world.get_resource::<crate::bindings::Bindings>().map_or(1.0, |b| b.aim_sensitivity()),
        scroll: view.scroll,
        lines: view.lines(),
        touch: matches!(page, Page::Settings { .. }) && world.get_resource::<SettingsTouch>().is_some_and(|t| t.enabled()),
        settings_scale: if matches!(page, Page::Settings { .. }) { settings_scale.to_bits() } else { 1.0f32.to_bits() },
        lists,
        looks,
        dropdown: view.dropdown.filter(|_| matches!(page, Page::Settings { .. })),
        keep,
        delete_ask: view.delete_ask.filter(|_| matches!(page, Page::Load { .. })),
        rename: view.rename.clone().filter(|_| matches!(page, Page::Load { .. })),
        load_ask: view.load_ask.clone().filter(|_| matches!(page, Page::Load { .. })),
        overwrite_ask: view.overwrite_ask.filter(|_| matches!(page, Page::Save { .. })),
        new_save_name: matches!(page, Page::Save { .. }).then(|| world.resource::<LoadList>().next_name.clone()),
        view_w,
        language: fnv_util::words::generation(),
        search: matches!(page, Page::Settings { .. }).then(|| (view.search.query.clone(), view.focus == SettingsFocus::SearchText)),
        typed: view.typed.as_ref().filter(|_| matches!(page, Page::Settings { .. })).map(|t| (t.row, t.text.clone())),
        stand_ins,
        report: report_shown.then_some(view.report_hover),
        headings,
        group,
    }
}

/// The page's name for row `id` where another row stands for it: a setting's label, a
/// control's with its device ("Jump (Controller)"), the sensitivity of its device.
fn stand_in_name(list: &[Setting], id: RowId) -> String {
    use crate::bindings::InputDevice;
    match id {
        RowId::Setting(i) => list.get(i).map_or_else(String::new, |s| tr(s.label).to_string()),
        RowId::Control(c) => {
            let controller = matches!(c, ControlRow::Binding(_, InputDevice::Controller) | ControlRow::Sensitivity(InputDevice::Controller) | ControlRow::Vertical(InputDevice::Controller) | ControlRow::AimPixelVelocity(InputDevice::Controller) | ControlRow::AimSensitivity(InputDevice::Controller) | ControlRow::Rumble | ControlRow::HoldTime | ControlRow::DoubleTap | ControlRow::ComboWindow);
            let d = Drawn { device: ("", controller), ..default() };
            let (label, _) = control_line(&d, c);
            match c {
                ControlRow::Binding(_, dev) | ControlRow::Vertical(dev) | ControlRow::AimPixelVelocity(dev) | ControlRow::AimSensitivity(dev) => format!("{label} ({})", tr(dev.name())),
                _ => label.to_string(),
            }
        }
        RowId::Heading(p) => tr(p.heading.unwrap_or(p.tab)).to_string(),
        RowId::Package(_) => tr("Code Mods").to_string(),
        RowId::Group => tr(GROUP_ROW).to_string(),
    }
}

/// Row `id`'s note, after the names of the rows it stands for on the search or the Changed
/// list ("Stands for: Jump (Controller)."), so a choice there is plain [design: #1953].
fn note_of(list: &[Setting], id: RowId, d: &Drawn) -> String {
    let mut note = row_note(list, id, d);
    // A greyed row: why, after its own note [design: the menu overhaul]; a greyed binding
    // the same way (`crate::stance::binding_greyed`).
    let greyed = match id {
        RowId::Setting(i) => d.disabled.get(i).copied().flatten(),
        RowId::Control(c) => d.control_greyed(c),
        _ => None,
    };
    if let Some(why) = greyed {
        let why = fnv_util::words::trf("Greyed out: {why}", &[("why", &tr(why))]);
        note = if note.is_empty() { why } else { format!("{note} {why}") };
    }
    // A controller binding that overlaps another: the warning, after its note [design:
    // warn of every duplicate or overlap, refuse none].
    // It stands in for the row's how-to note, which would push it out of the note's lines.
    if let RowId::Control(c) = id {
        if let Some(w) = d.control_warn(c).filter(|_| d.listening.is_none()) {
            note = w.to_string();
        }
    }
    match d.stand_ins.iter().find(|(by, _)| *by == id) {
        Some((_, names)) => {
            // Three names at most, so the head and the note keep to the note's lines (#2377);
            // the page's state keeps them all.
            let head = if names.len() > STAND_IN_NAMES {
                let more = names.len() - STAND_IN_NAMES;
                fnv_util::words::trf("Stands for: {rows} and {n} more.", &[("rows", &names[..STAND_IN_NAMES].join(", ")), ("n", &more)])
            } else {
                fnv_util::words::trf("Stands for: {rows}.", &[("rows", &names.join(", "))])
            };
            if note.is_empty() { head } else { format!("{head} {note}") }
        }
        None => note,
    }
}

/// The Changed list's rows now ([`PauseView::found`]): the registered rows away from
/// Defaults' states (`crate::settings::changed_rows`) and the Controls rows away from the
/// game's (`crate::bindings::changed_controls`), in the page's order.
fn changed_now(world: &mut World, list: &[Setting]) {
    let base = world.resource::<PauseView>().defaults.clone().unwrap_or_default();
    let rows = crate::settings::changed_rows(world, &base);
    let controls = world.get_resource::<crate::bindings::Bindings>().map(crate::bindings::changed_controls).unwrap_or_default();
    if !world.contains_resource::<SettingsLayout>() {
        world.init_resource::<SettingsLayout>();
    }
    let changed = world.resource_scope(|_, mut layout: Mut<SettingsLayout>| crate::settings_view::changed(layout.refresh(list), &rows, |c| controls.contains(&c)));
    world.resource_mut::<PauseView>().found.changed = changed;
}

/// The values a registered row can show, as the page draws them (translated): a switch's ON
/// and OFF, a slider's value at each of its steps, a list's choices by their words, and the
/// reason it is dimmed now, each with its kind for [`row_parts`] (`width_of`: the entries'
/// font).
fn row_values(world: &World, settings: &Settings, i: usize, width_of: impl Fn(&str) -> f32) -> Vec<(ValueKind, String)> {
    let s = settings.list()[i];
    let mut out = Vec::new();
    if let Some(reason) = settings.disabled_status(world, i) {
        let reason = tr(reason).to_string();
        out.push((ValueKind::Centred(width_of(&reason)), reason));
    }
    if let Some(sl) = s.slider {
        let steps = (((1.0 - sl.min) / sl.step.max(1e-3)).round() as usize).min(1000);
        for k in 0..=steps {
            let words = tr_str(&sl.text(sl.fit(sl.min + k as f32 * sl.step))).to_string();
            out.push((ValueKind::Slider(width_of(&words)), words));
        }
    } else if let Some(c) = settings.choices(i) {
        for name in (c.names)(world) {
            let words = tr_str(&settings.choice_label(world, i, &name)).to_string();
            out.push((ValueKind::List(width_of(&words)), words));
        }
    } else {
        for v in ["ON", "OFF"] {
            out.push((ValueKind::Centred(width_of(tr(v))), tr(v).to_string()));
        }
    }
    out.dedup_by(|a, b| a.1 == b.1);
    out
}

/// The settings page's words checked with its faces `f`, once they are loaded (the first time
/// the pause menu draws) [design: #2377]: every registered row laid out at the page's width
/// in a 16:9 view, the rail as wide as its words; a row whose label or one of its values has
/// to be cut to fit logs `settings: text of `<key>` cut to fit: …`, then `settings: <n> rows
/// laid out, <cut> cut to fit`. Cutting is how the page keeps text from running into its
/// neighbour; the log says where a label or a value's words are too long for the page.
fn check_page_text(world: &mut World, f: &Faces) {
    let Some(list) = world.get_resource::<Settings>().map(|s| s.list().to_vec()) else { return };
    if !world.contains_resource::<SettingsLayout>() {
        world.init_resource::<SettingsLayout>();
    }
    let rail = world.resource_scope(|_, mut layout: Mut<SettingsLayout>| crate::settings_view::rail(layout.refresh(&list)));
    let lb = ListBox::of(VIEW_W, rail_width(f, &rail));
    let x = lb.row();
    let width = |t: &str| f.entry.font.width(t);
    let settings = world.resource::<Settings>();
    let mut cut = 0;
    for (i, s) in list.iter().enumerate() {
        let label = tr(s.label);
        let mut what = Vec::new();
        for (kind, value) in row_values(world, settings, i, width) {
            let parts = row_parts(x, kind);
            let (_, v) = fit_row(width, &parts, label, &value);
            if !label_fit(f, label, parts.label_room()).whole(label) && !what.iter().any(|w: &String| w.starts_with("label")) {
                what.push(format!("label \"{label}\" ({:.0} of {:.0} units)", width(label), parts.label_room()));
            }
            if v != value {
                what.push(format!("value \"{value}\" ({:.0} of {:.0} units)", width(&value), parts.text_room()));
            }
        }
        if !what.is_empty() {
            cut += 1;
            warn!("settings: text of `{}` cut to fit: {}", s.key, what.join(", "));
        }
    }
    info!("settings: {} rows laid out, {cut} cut to fit (a list {:.0} units wide in a 16:9 view)", list.len(), lb.width);
    // The notes: within the budget and two lines at the page's width in the small face
    // (`crate::settings::note_over_budget` checks the characters at the start too).
    let mut bad = 0;
    for s in &list {
        let note = tr(s.note);
        let lines = f.small.font.lines(note, Some(note_width(lb)));
        let widest = lines.iter().map(|l| l.width).fold(0.0, f32::max);
        let reason = crate::settings::note_over_budget(note)
            .or_else(|| (lines.len() > NOTE_ROW_LINES).then(|| format!("{} lines at the page's width", lines.len())))
            .or_else(|| (widest > note_width(lb)).then(|| format!("a word {widest:.0} units wide, wider than the page's {:.0}", note_width(lb))));
        if let Some(reason) = reason {
            bad += 1;
            warn!("settings: note of `{}` over the budget: {reason}", s.key);
        }
    }
    // The language measured, so a check run per language (settings-note-budget-languages, #9471)
    // can tell its lines apart.
    info!("settings: {} notes checked, {bad} over the budget ({} characters, two lines; language {})", list.len(), crate::settings::NOTE_BUDGET, fnv_util::words::language());
}

/// The settings list's place, logged when it changes (a new window size, a translated rail):
/// `pause menu: settings list <width> wide from <left> in a view <w> wide, band <l>-<r>`, in
/// interface units from the view's left edge [design: #2377].
fn log_list_box(view: &mut PauseView, lb: ListBox, view_w: u32) {
    if view.list_logged == Some(lb) {
        return;
    }
    let half = view_w as f32 / 2.0;
    let (band_left, band_w) = lb.band();
    info!("pause menu: settings list {:.0} wide from {:.0} in a view {view_w} wide, band {:.0}-{:.0}", lb.width, half + lb.left, half + band_left, half + band_left + band_w);
    view.list_logged = Some(lb);
}

/// Draw the page again when what it shows changed.
fn draw(world: &mut World) {
    // A film holds the game as the pause menu does (`crate::intro`) but shows no page.
    if !world.resource::<Paused>().0 || world.get_resource::<crate::intro::Intro>().is_some_and(|i| i.holds_game()) {
        return;
    }
    let now = drawn_now(world);
    if world.resource::<PauseView>().drawn.as_ref() == Some(&now) {
        return;
    }
    if !world.contains_resource::<PauseLook>() {
        let mut look = PauseLook::load(world);
        look.faces = menu_faces(world, look.faces);
        world.insert_resource(look);
        // The page's words checked once with the faces they are drawn in (#2377).
        world.resource_scope(|world, look: Mut<PauseLook>| check_page_text(world, &look.faces));
    }
    let roots: Vec<Entity> = world.query_filtered::<Entity, With<PauseRoot>>().iter(world).collect();
    for e in roots {
        world.despawn(e);
    }
    let settings = world.resource::<Settings>().list().to_vec();
    let glyphs = world.resource::<crate::pad::PadGlyphs>().clone();
    if matches!(now.page, Page::Settings { .. }) {
        let (lb, cols) = list_box(&now, &world.resource::<PauseLook>().faces);
        let mut view = world.resource_mut::<PauseView>();
        log_list_box(&mut view, lb, now.view_w);
        // The columns that fit, for the next frame's window (#7674).
        if now.advanced && cols != view.cols {
            info!("pause menu: settings list in {cols} column(s)");
            view.cols = cols;
            view.lines = 0;
        }
    }
    world.resource_scope(|world, look: Mut<PauseLook>| {
        world.resource_scope(|world, list: Mut<LoadList>| {
            let mut commands = world.commands();
            spawn_page(&mut commands, &now, &look, &settings, &list, &glyphs);
        });
    });
    world.flush();
    // What the first page's column shows, said when it changes: a pause menu that drew no
    // entry (#6798) looked the same in the log as one that did (#7901).
    let before = world.resource_mut::<PauseView>().drawn.replace(now);
    let now = world.resource::<PauseView>().drawn.clone();
    if let Some(now) = now.filter(|n| n.page == Page::Main && !n.under_main) {
        let same = before.is_some_and(|b| b.page == Page::Main && !b.under_main && b.column == now.column && b.pause_overlay == now.pause_overlay);
        if !same {
            let mut drawn: Vec<usize> = world.query::<&PauseButton>().iter(world).filter_map(|b| if let PauseButton::Column(i) = b { Some(*i) } else { None }).collect();
            drawn.sort_unstable();
            info!("{}", column_line(&drawn.iter().filter_map(|&i| now.column.get(i)).map(|c| c.0.as_ref()).collect::<Vec<_>>()));
        }
    }
}

/// The log's line of the entries the pause menu's column draws.
fn column_line(entries: &[&str]) -> String {
    match entries {
        [] => "pause menu: the column draws no entry".to_string(),
        e => format!("pause menu: the column draws {}", e.join(", ")),
    }
}

#[allow(clippy::too_many_arguments)]
fn close(mut commands: Commands, mut paused: ResMut<Paused>, mut page: ResMut<Page>, mut list: ResMut<LoadList>, mut view: ResMut<PauseView>, mut listening: ResMut<Listening>, roots: Query<Entity, With<PauseRoot>>, (mut resume, over): (ResMut<crate::graphics_resume::GraphicsResume>, Option<ResMut<OverPipBoy>>)) {
    resume.reset();
    paused.0 = false;
    if let Some(mut over) = over {
        over.set_if_neq(OverPipBoy::No);
    }
    *page = Page::Main;
    listening.0 = None;
    view.scope = SettingsScope::default();
    view.code_mods = codemod_settings::Panel::default();
    view.focus = SettingsFocus::Rows;
    view.colours_shown = None;
    *list = LoadList::default();
    view.drawn = None;
    view.confirm = None;
    view.delete_ask = None;
    view.rename = None;
    view.load_ask = None;
    view.overwrite_ask = None;
    view.dragging = None;
    view.bar_dragging = false;
    view.scroll = 0;
    view.followed = None;
    view.rail_hover = None;
    view.report_hover = false;
    view.dropdown = None;
    view.typed = None;
    view.search = SearchState::default();
    view.found = Found::default();
    view.changed_logged = None;
    for e in &roots {
        commands.entity(e).despawn();
    }
}

/// Back to the world unless a resume already waits (the Co-op screen's split screen
/// button, `crate::lobby`, as the pause menu's own entries go).
pub(crate) fn resume_game(world: &mut World) {
    if !world.resource::<crate::graphics_resume::GraphicsResume>().pending() {
        request_resume(world);
    }
}

/// Both Continue/Esc and the timed aid request the same release [design: this file].
/// A request while a wait runs keeps that wait and its cap; the status line acknowledges it.
fn request_resume(world: &mut World) {
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    if world.resource_mut::<crate::graphics_resume::GraphicsResume>().nudge(now) {
        info!("pause menu: resume asked again, still waiting for graphics");
        return;
    }
    if world.resource_mut::<crate::graphics_resume::GraphicsResume>().request(now) {
        release_resume(world);
    }
}

/// Close the pause menu cleanly from an external toggle (such as tapping the
/// on-screen Pause touch button while paused), returning from any pause subpage.
pub fn close_pause(world: &mut World) {
    if world.get_resource::<LoadList>().is_some_and(|list| list.import.busy()) {
        return;
    }
    if !world.get_resource::<Paused>().is_some_and(|p| p.0) {
        return;
    }
    if let Some(mut page) = world.get_resource_mut::<Page>() {
        *page = Page::Main;
    }
    if let Some(mut view) = world.get_resource_mut::<PauseView>() {
        view.confirm = None;
        view.delete_ask = None;
        view.rename = None;
        view.load_ask = None;
        view.overwrite_ask = None;
    }
    if world.contains_resource::<crate::graphics_resume::GraphicsResume>()
        && world.contains_resource::<Time<Real>>()
    {
        request_resume(world);
    } else {
        if let Some(mut next) = world.get_resource_mut::<NextState<PlayState>>() {
            next.set(PlayState::Playing);
        }
        if let Some(mut paused) = world.get_resource_mut::<Paused>() {
            paused.0 = false;
        }
    }
}

fn reset_resume(world: &mut World) {
    world.resource_mut::<crate::graphics_resume::GraphicsResume>().reset();
}

fn cancel_resume(world: &mut World) {
    if world.resource::<crate::graphics_resume::GraphicsResume>().pending() {
        info!("pause menu: resume cancelled, another choice was made");
        world.resource_mut::<crate::graphics_resume::GraphicsResume>().cancel();
    }
}

fn release_resume(world: &mut World) {
    info!("pause menu: resume");
    let over = world.get_resource::<OverPipBoy>().copied().unwrap_or_default();
    let menu_open = world.get_resource::<crate::menu::ActiveMenu>().is_some_and(|a| a.0.is_some());
    // The press that resumed is not also the Pip-Boy's (a controller's B puts it away).
    if over != OverPipBoy::No {
        if let Some(mut taken) = world.get_resource_mut::<crate::pipboy::KeysTaken>() {
            taken.take();
        }
    }
    let at = world.get_resource::<crate::pipboy::PipBoy>().map(pipboy_at).unwrap_or_default();
    match over {
        // The full Pip-Boy keeps `Menu`: the pause menu closes itself only ([`OverPipBoy`]).
        OverPipBoy::Full if menu_open && *world.resource::<State<PlayState>>().get() == PlayState::Menu => {
            info!("pause menu: back to the Pip-Boy (full), {at}");
            if let Err(e) = world.run_system_cached(close) {
                warn!("pause menu: cannot close: {e}");
            }
            return;
        }
        OverPipBoy::Live if menu_open => {
            info!("pause menu: back to the Pip-Boy (live), {at}");
            *world.resource_mut::<OverPipBoy>() = OverPipBoy::BackToLive;
        }
        _ => {}
    }
    world.resource_mut::<NextState<PlayState>>().set(PlayState::Playing);
}

fn finish_resume(world: &mut World) {
    // A cover/load may start earlier in this frame, before OnExit closes this menu.
    // Do not replace that pending transition with Playing [design: loading.rs].
    if !world.resource::<Paused>().0
        || matches!(world.resource::<NextState<PlayState>>(), NextState::Pending(state) if *state != PlayState::Menu)
        || world.get_resource::<crate::loading::Loading>().is_some_and(|loading| loading.active())
    {
        reset_resume(world);
        return;
    }
    // The wait belongs to the bare column Continue was chosen on. A page or the quit
    // question opened since (by any path: a choice, another menu's page request, a test
    // aid) ends it rather than being closed by the release. The keep question is left
    // out: it outlives the menu (`crate::settings::revert_unkept`).
    let column = *world.resource::<Page>() == Page::Main && world.resource::<PauseView>().confirm.is_none();
    if !column {
        cancel_resume(world);
        return;
    }
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    if let Some(done) = world.resource_mut::<crate::graphics_resume::GraphicsResume>().poll(now) {
        info!("pause menu: resume after graphics change: pipelines waited {:.2} s, pending {}, capped {}", done.waited, done.pending, done.capped);
        release_resume(world);
    }
}

/// The Mods page's nine past blank pages, one test each (#7901).
#[cfg(test)]
mod mods_page_regressions;

/// The mod of the Mods page's smoke scenarios (`tools/smoke/fixtures/mods-page-home`), headless.
#[cfg(test)]
mod mods_page_smoke_fixture;

/// The pause menu over the Pip-Boy (#8986).
#[cfg(test)]
mod pipboy_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn raster_language_names_use_cjk_only_when_enabled() {
        use fnv_util::text::CodePage::{Windows1251, Windows1252};
        assert!(super::language_name_fits_raster("English", Windows1252, false));
        assert!(super::language_name_fits_raster("Русский", Windows1251, false));
        assert!(!super::language_name_fits_raster("Русский", Windows1252, true));
        for name in ["한국어", "简体中文", "日本語"] {
            assert!(!super::language_name_fits_raster(name, Windows1252, false));
            assert!(super::language_name_fits_raster(name, Windows1252, true));
        }
    }

    #[test]
    fn report_progress_tracks_selection_and_confirmation_without_hover() {
        let mut view = super::PauseView::default();
        let first = format!("{:?}", view.progress());
        view.report_hover = true;
        assert_eq!(first, format!("{:?}", view.progress()));
        view.main_selected = 1;
        let selected = format!("{:?}", view.progress());
        assert_ne!(first, selected);
        view.confirm = Some(0);
        assert_ne!(selected, format!("{:?}", view.progress()));
    }

    #[test]
    fn the_console_entry_stands_where_help_was() {
        let labels: Vec<&str> = super::entries(true, false, true, true).iter().map(|e| e.label()).collect();
        assert_eq!(labels, ["Continue", "Save", "Load", "Co-op", "Lobby", "Photo Mode", "Settings", CONSOLE_LABEL, MODS_LABEL, "Quit"]);
        assert!(!super::entries(false, false, false, false).contains(&Entry::Console));
    }

    #[test]
    fn a_form_shades_the_menu_under_it_and_its_panel_hides_it() {
        use super::{form_panel, form_shade, shown_under, FORM_SHADE};
        // The pictures' numbers: 0.7 showed the menu's amber at 149 of 255, 0.95 at 14 % more.
        assert!((shown_under(0.7) * 255.0 - 149.0).abs() < 1.0, "{}", shown_under(0.7) * 255.0);
        assert!(shown_under(FORM_SHADE) <= 0.35, "the menu under a form reads at a third at most");
        assert_eq!(form_shade().0.alpha(), FORM_SHADE);
        assert_eq!(form_panel().0.alpha(), 1.0, "nothing shows through the panel");
    }

    use super::*;

    /// Issue #1893: Back carries its hint, the keyboard's Esc or the controller's B.
    #[test]
    fn back_names_its_key_and_button() {
        use crate::pad::Labels;
        assert_eq!(back_label_as(Labels::Keys), tr("Back"), "the keyboard's Back alone (owner, third test)");
        assert_eq!(back_label_as(Labels::Xbox), format!("{}  B)", tr("Back")));
        assert_eq!(back_label_as(Labels::PlayStation), format!("{}  Circle)", tr("Back")));
    }

    fn resume_app() -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time>().init_resource::<Time<Real>>().init_resource::<PlayClock>()
            .init_resource::<PauseAid>().insert_resource(Paused(true)).init_resource::<Page>()
            .init_resource::<PauseView>().init_resource::<Settings>().init_resource::<NextState<PlayState>>()
            .insert_resource(State::new(PlayState::Menu)).init_resource::<crate::graphics_resume::GraphicsResume>()
            .init_resource::<PageRequest>().init_resource::<LoadList>().init_resource::<PauseStatus>()
            .init_resource::<Listening>().init_resource::<SettingsLayout>()
            .init_resource::<Assets<Image>>().insert_resource(crate::save::SaveConfig::with_dir(None))
            .add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>()
            .add_message::<MainMenuRequest>().add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>()
            .add_systems(Update, (choose, finish_resume).chain());
        app
    }

    #[test]
    fn both_resume_paths_hold_the_pause_until_ready_and_unchanged_releases_immediately() {
        // Timed aid, Esc and Continue all run through choose, including deferred requests.
        for path in 0..3 {
            for changed in [false, true] {
                let mut app = resume_app();
                if changed {
                    app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().changed();
                }
                match path {
                    0 => app.world_mut().resource_mut::<PauseAid>().resume.push(0.0),
                    1 => app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape),
                    _ => app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter),
                }
                app.update();
                assert_eq!(app.world().resource::<crate::graphics_resume::GraphicsResume>().pending(), changed);
                if changed {
                    assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
                    assert!(app.world().resource::<Paused>().0);
                    assert_eq!(*app.world().resource::<State<PlayState>>().get(), PlayState::Menu);
                    assert!(picture_held(MenuPause::Living, true, PlayState::Menu));
                    // Repeated keys/requests do not replace the pending wait.
                    app.update();
                    app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().sample(1, 0, 0);
                    app.update();
                    app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(0.3));
                    app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().sample(4, 0, 0);
                    app.update();
                }
                assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
                assert!(!app.world().resource::<crate::graphics_resume::GraphicsResume>().pending());
            }
        }
    }

    fn pause_open_app() -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<Time>().init_resource::<PlayClock>()
            .init_resource::<PauseAid>().init_resource::<Paused>().init_resource::<Page>()
            .init_resource::<PauseView>().init_resource::<PauseStatus>().init_resource::<NextState<PlayState>>()
            .init_resource::<PageRequest>().init_resource::<crate::live_tool::LiveTool>()
            .add_systems(PreUpdate, crate::live_tool::settle)
            .add_systems(Update, open);
        app
    }

    fn esc(app: &mut App) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::Escape);
        keys.clear();
        keys.press(KeyCode::Escape);
    }

    #[test]
    fn esc_dismissing_a_form_does_not_pause_the_game() {
        let mut app = pause_open_app();
        app.insert_resource(FormOver(true));
        esc(&mut app);
        app.update();
        assert!(!app.world().resource::<Paused>().0);
        app.world_mut().resource_mut::<FormOver>().0 = false;
        esc(&mut app);
        app.update();
        assert!(app.world().resource::<Paused>().0);
    }

    /// Esc over a live tool (`crate::live_tool`) is the tool's: no pause menu, also in the
    /// frame the tool closed on it; the next Esc pauses.
    #[test]
    fn esc_over_a_live_tool_opens_no_pause_menu() {
        let mut app = pause_open_app();
        app.world_mut().resource_mut::<crate::live_tool::LiveTool>().open("test");
        esc(&mut app);
        app.update();
        assert!(!app.world().resource::<Paused>().0, "open: the tool's Esc");
        // The tool closes on this Esc before the menu looks: still the tool's.
        app.world_mut().resource_mut::<crate::live_tool::LiveTool>().close();
        esc(&mut app);
        app.world_mut().run_schedule(Update);
        assert!(!app.world().resource::<Paused>().0, "the closing frame: the tool's Esc");
        esc(&mut app);
        app.update();
        assert!(app.world().resource::<Paused>().0, "the next Esc pauses");
    }

    #[test]
    fn a_quit_or_menu_closure_discards_the_pending_resume() {
        let mut app = resume_app();
        app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().changed();
        request_resume(app.world_mut());
        app.world_mut().resource_mut::<PauseView>().confirm = Some(1);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        assert!(!app.world().resource::<crate::graphics_resume::GraphicsResume>().pending());
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
        app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().changed();
        request_resume(app.world_mut());
        use bevy::ecs::system::RunSystemOnce;
        app.world_mut().run_system_once(close).unwrap();
        assert!(!app.world().resource::<Paused>().0);
        assert!(app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().request(1.0));
    }

    #[test]
    fn a_load_discards_the_wait_and_the_cap_releases_through_the_same_system() {
        let mut app = resume_app();
        app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().changed();
        request_resume(app.world_mut());
        *app.world_mut().resource_mut::<Page>() = Page::Load { selected: 0 };
        {
            let mut list = app.world_mut().resource_mut::<LoadList>();
            list.saves.push((PathBuf::from("synthetic-resume-save.nvf"), SaveHeader::new(SaveKind::Manual)));
            list.thumb = Some((0, None));
        }
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        assert!(!app.world().resource::<crate::graphics_resume::GraphicsResume>().pending());
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
        assert_eq!(app.world().resource::<Messages<crate::save::LoadRequest>>().len(), 1);

        let mut app = resume_app();
        app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().changed();
        request_resume(app.world_mut());
        app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().sample(1, 2, 2);
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(crate::loading::PIPELINE_CAP_SECS));
        app.update();
        assert!(!app.world().resource::<crate::graphics_resume::GraphicsResume>().pending());
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));

        let mut app = resume_app();
        app.world_mut().resource_mut::<crate::graphics_resume::GraphicsResume>().changed();
        request_resume(app.world_mut());
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(crate::loading::PIPELINE_CAP_SECS));
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Loading);
        app.update();
        assert!(!app.world().resource::<crate::graphics_resume::GraphicsResume>().pending());
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Loading)), "a load beats a ready or capped resume in the same frame");
    }

    /// One fresh key press for the next update (the test app has no input system).
    fn press_only(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
    }

    #[test]
    fn another_choice_during_the_wait_cancels_it_and_a_later_continue_waits_again() {
        use crate::graphics_resume::GraphicsResume;
        let cap = std::time::Duration::from_secs_f64(crate::loading::PIPELINE_CAP_SECS);
        // Settings, the quit question, Load, Save: each chosen on the column after Continue.
        for (key, back) in [(KeyCode::KeyS, true), (KeyCode::KeyQ, true), (KeyCode::KeyL, true), (KeyCode::KeyN, true)] {
            let mut app = resume_app();
            app.world_mut().resource_mut::<GraphicsResume>().changed();
            app.world_mut().resource_mut::<GraphicsResume>().sample(1, 2, 2);
            press_only(&mut app, KeyCode::Enter);
            app.update();
            assert!(app.world().resource::<GraphicsResume>().pending(), "{key:?}: Continue waits");
            press_only(&mut app, key);
            app.update();
            let opened = (*app.world().resource::<Page>(), app.world().resource::<PauseView>().confirm);
            assert!(!app.world().resource::<GraphicsResume>().pending(), "{key:?}: the choice cancels the wait");
            // The cap (and busy pipelines) pass with the page or question open.
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            app.world_mut().resource_mut::<Time<Real>>().advance_by(cap);
            app.world_mut().resource_mut::<GraphicsResume>().sample(2, 2, 2);
            app.update();
            assert_eq!((*app.world().resource::<Page>(), app.world().resource::<PauseView>().confirm), opened, "{key:?}: still open");
            assert!(app.world().resource::<Paused>().0);
            assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged), "{key:?}: no release");
            if back {
                press_only(&mut app, KeyCode::Escape);
                app.update();
                assert_eq!(*app.world().resource::<Page>(), Page::Main);
                assert_eq!(app.world().resource::<PauseView>().confirm, None);
            }
            // Continue again: the change is still latched and the pipelines still busy, so it
            // waits, with the cap counted from this request.
            app.world_mut().resource_mut::<PauseView>().main_selected = 0;
            press_only(&mut app, KeyCode::Enter);
            app.update();
            assert!(app.world().resource::<GraphicsResume>().pending(), "{key:?}: the second Continue waits");
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            app.world_mut().resource_mut::<Time<Real>>().advance_by(cap / 2);
            app.world_mut().resource_mut::<GraphicsResume>().sample(3, 2, 2);
            app.update();
            assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
            app.world_mut().resource_mut::<Time<Real>>().advance_by(cap);
            app.update();
            assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)), "{key:?}: released by the new cap");
        }
    }

    #[test]
    fn the_resume_line_says_how_far_the_wait_is() {
        use crate::graphics_resume::{Progress, Stage};
        let line = |stage, fill, nudged| resume_line(Progress { stage, fill, nudged });
        assert_eq!(line(Stage::Compiling { done: 12, total: 48 }, 0.25, false), ResumeLine { text: "Preparing graphics: 12 of 48 ready".into(), fill: 25 });
        assert_eq!(line(Stage::Compiling { done: 12, total: 48 }, 0.3, true).text, "Preparing graphics: 12 of 48 ready, resuming when done");
        let cap = crate::loading::PIPELINE_CAP_SECS;
        assert_eq!(line(Stage::Waiting { elapsed: 3.7, cap }, 0.246, false), ResumeLine { text: format!("Preparing graphics: 3 of {} s", cap as u32), fill: 25 });
        assert_eq!(line(Stage::Settling, 1.0, true), ResumeLine { text: "Graphics ready, resuming".into(), fill: 100 });
    }

    #[test]
    fn the_resume_line_shows_while_continue_waits_and_answers_another_press() {
        use crate::graphics_resume::GraphicsResume;
        use crate::ui_sounds::{UiEvent, UiSound};
        let refused = |app: &mut App| app.world().resource::<Messages<UiSound>>().iter_current_update_messages().filter(|s| matches!(s.event, UiEvent::Refused)).count();
        // Unchanged: released on the same frame, never a line.
        let mut app = resume_app();
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert_eq!(resume_line_now(app.world()), None);
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));

        let mut app = resume_app();
        app.world_mut().resource_mut::<GraphicsResume>().sample(1, 0, 30);
        app.world_mut().resource_mut::<GraphicsResume>().changed();
        app.world_mut().resource_mut::<GraphicsResume>().sample(2, 8, 38);
        assert_eq!(resume_line_now(app.world()), None, "no line before Continue");
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert_eq!(resume_line_now(app.world()), Some(ResumeLine { text: "Preparing graphics: 0 of 8 ready".into(), fill: 0 }));
        assert_eq!(refused(&mut app), 0, "the first press is Continue's own");
        app.world_mut().resource_mut::<GraphicsResume>().sample(3, 2, 38);
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert!(app.world().resource::<GraphicsResume>().pending(), "a second Esc keeps the wait");
        assert_eq!(refused(&mut app), 1, "and is answered");
        assert_eq!(resume_line_now(app.world()), Some(ResumeLine { text: "Preparing graphics: 6 of 8 ready, resuming when done".into(), fill: 75 }));
        // The acknowledgement goes after a while; the line stays while the wait runs.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(crate::graphics_resume::NUDGE_SECS));
        app.update();
        assert_eq!(resume_line_now(app.world()).map(|l| l.text), Some("Preparing graphics: 6 of 8 ready".to_string()));
        // Ready: settling, then released and the line gone.
        app.world_mut().resource_mut::<GraphicsResume>().sample(4, 0, 38);
        app.update();
        assert_eq!(resume_line_now(app.world()), Some(ResumeLine { text: "Graphics ready, resuming".into(), fill: 100 }));
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(0.3));
        app.world_mut().resource_mut::<GraphicsResume>().sample(7, 0, 38);
        app.update();
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        assert_eq!(resume_line_now(app.world()), None);

        // Another choice cancels the wait: the line goes with it.
        let mut app = resume_app();
        app.world_mut().resource_mut::<GraphicsResume>().changed();
        app.world_mut().resource_mut::<GraphicsResume>().sample(1, 2, 2);
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert!(resume_line_now(app.world()).is_some());
        press_only(&mut app, KeyCode::KeyS);
        app.update();
        assert_eq!(resume_line_now(app.world()), None);
    }

    #[test]
    fn a_page_opened_by_another_path_during_the_wait_cancels_it_and_the_aid_resumes_from_a_page() {
        use crate::graphics_resume::GraphicsResume;
        let cap = std::time::Duration::from_secs_f64(crate::loading::PIPELINE_CAP_SECS);
        let mut app = resume_app();
        app.world_mut().resource_mut::<GraphicsResume>().changed();
        request_resume(app.world_mut());
        app.world_mut().resource_mut::<PageRequest>().0 = Some(Page::Settings { selected: None });
        app.world_mut().resource_mut::<Time<Real>>().advance_by(cap);
        app.update();
        assert!(!app.world().resource::<GraphicsResume>().pending());
        assert!(matches!(*app.world().resource::<Page>(), Page::Settings { .. }), "the settings page is open");
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
        // The timed aid's Esc from the settings page goes back to the column and waits there.
        app.world_mut().resource_mut::<PauseAid>().resume.push(0.0);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
        assert!(app.world().resource::<GraphicsResume>().pending());
        app.world_mut().resource_mut::<Time<Real>>().advance_by(cap);
        app.update();
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
    }

    /// The views the settings page is laid out for in the tests: 16:9 (1280x720 and 1920x1080
    /// are both 1707 units wide), 16:10, 4:3 and 3440x1440 (21:9, 2293 units).
    const VIEW_WIDTHS: [f32; 4] = [VIEW_W, 1536.0, 1280.0, 2293.0];

    /// #3334: a portrait view (9:16, 540 units at 100%) draws the settings page smaller
    /// until it is NARROW_VIEW_W wide, over the whole view; a view already that wide is left
    /// as it was, and an unknown window changes nothing.
    #[test]
    fn a_narrow_view_draws_the_settings_page_smaller() {
        for (aspect, menu) in [(9.0 / 16.0, 1.0), (9.0 / 16.0, 0.5), (3.0 / 4.0, 1.0), (1.0, 1.0)] {
            let fit = narrow_fit(aspect, menu, 1.0);
            assert!(fit < 1.0, "{aspect}/{menu}: {fit}");
            let _units = crate::interface::units_at(menu * fit);
            let _whole = crate::interface::whole_view();
            let view_w = 960.0 * aspect * crate::interface::menu_room();
            assert!((view_w - NARROW_VIEW_W).abs() < 0.5, "{aspect}/{menu}: a view {view_w} wide");
        }
        for aspect in [4.0 / 3.0, 16.0 / 9.0, 21.0 / 9.0] {
            assert_eq!(narrow_fit(aspect, 1.0, 1.0), 1.0, "{aspect}");
        }
        assert_eq!(narrow_fit(0.0, 1.0, 1.0), 1.0);
    }

    /// #7674: in columns the window moves a column at a time and keeps the chosen line in it.
    #[test]
    fn columns_scroll_a_column_at_a_time() {
        // Two columns of ten lines.
        assert_eq!(settle_columns(0, 0, Some(5), 10, 20, 50), 0);
        assert_eq!(settle_columns(1, 0, Some(20), 10, 20, 50), 10, "down: on to the next column's start");
        assert_eq!(settle_columns(9, 10, Some(9), 10, 20, 50), 0, "up: back to a column's start");
        assert_eq!(settle_columns(0, 0, Some(35), 10, 20, 50), 20, "the chosen line kept in the window");
        assert_eq!(settle_columns(40, 40, None, 10, 20, 50), 30, "never past the list's last column");
        assert_eq!(settle_columns(0, 0, None, 10, 20, 5), 0, "a short list stays at its start");
    }

    /// #8312: at the foot of a list whose length is not a whole number of columns, the window
    /// stays on the last column's start frame after frame, as the wheel, the scroll bar and the
    /// keys put it there; before, one step clamped it to the last full window and the next
    /// rounded it on to the next column's start, so it flickered between the two.
    #[test]
    fn columns_stay_put_at_the_foot_of_the_list() {
        use crate::settings_view::{last_first, window_first_in};
        // Two columns of ten lines over 55 rows: the last start is 40 (rows 40-54, the second
        // column part empty), past the last full window's 35.
        let (lines, per) = (20, 10);
        let e: Vec<ViewEntry> = (0..55).map(|i| ViewEntry::Row(RowId::Setting(i))).collect();
        assert_eq!(last_first(e.len(), lines, per), 40);
        assert_eq!(last_first(e.len(), lines, lines), 35, "one list: the last full window");
        assert_eq!(last_first(50, lines, per), 30, "a whole number of columns: the last full window");
        assert_eq!(last_first(5, lines, per), 0);
        for at in [None, Some(54), Some(45), Some(40)] {
            let selected = at.map(RowId::Setting);
            let (mut scroll, mut settled) = (40, 40);
            for frame in 0..6 {
                // The input system's frame (nothing scrolled), then the page's.
                scroll = window_first_in(&e, scroll, selected, selected, lines, per);
                scroll = settings_first(&e, scroll, settled, at, lines, per);
                settled = scroll;
                assert_eq!(scroll, 40, "choice {at:?}, frame {frame}");
            }
        }
        // Keys down to the last row from the top: on to the last column's start and kept there.
        let (mut scroll, mut settled) = (0, 0);
        let mut seen = Vec::new();
        for k in 0..55usize {
            let sel = Some(RowId::Setting(k));
            for _ in 0..2 {
                scroll = window_first_in(&e, scroll, sel, sel, lines, per);
                scroll = settings_first(&e, scroll, settled, Some(k), lines, per);
                settled = scroll;
                assert!(scroll.is_multiple_of(per) && (scroll..scroll + lines).contains(&k), "row {k}: window from {scroll}");
            }
            seen.push(scroll);
        }
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "the window only moves down: {seen:?}");
        assert_eq!(seen.last(), Some(&40));
        // One list: unchanged, the last full window.
        let at = Some(54);
        assert_eq!(settings_first(&e, 40, 40, at, lines, lines), 35);
    }

    /// Peer review on #8315: the scroll bar's marker held still in columns keeps the window
    /// still. Held at the track's foot it lands on the last column's start (40 for 55 rows in
    /// two columns of ten), not on `rows - shown` (35), which `settle_columns` rounded to 30
    /// and 40 by turns; held part-way down it stays on one column's start.
    #[test]
    fn a_held_scroll_bar_in_columns_keeps_the_window_still() {
        let (n, lines, cols, per) = (55, 20, 2, 10);
        let w = settings_window_in(lines, cols, OPTION_ROW);
        let last = crate::settings_view::last_first(n, lines, per);
        assert_eq!(w.first_at_upto(n, 1.0, last), 40, "the foot of the track: the last start");
        for y in [1.0, 0.9, 0.5, 0.31, 0.3, 0.29, 0.0] {
            let mut seen = Vec::new();
            for start in [0, 40] {
                let mut scroll = start;
                for _ in 0..4 {
                    let first = settle_columns(track_first(w, n, y, last, cols, per), scroll, None, per, lines, n);
                    scroll = first;
                    seen.push(scroll);
                }
            }
            assert!(seen.windows(2).all(|p| p[0] == p[1]), "held at {y}: {seen:?}");
            assert!(seen[0].is_multiple_of(per) && seen[0] <= last, "held at {y}: {seen:?}");
        }
        assert_eq!(track_first(w, n, 1.0, last, cols, per), 40);
        assert_eq!(track_first(w, n, 0.0, last, cols, per), 0);
        // One list: as before, the last full window.
        let one = settings_window_in(lines, 1, OPTION_ROW);
        assert_eq!(track_first(one, n, 1.0, n - lines, 1, lines), 35);
    }

    /// #7958: a list that ends part-way down a column: the window scrolls on to show that last
    /// column (past the list's end), never stops a whole window from the end with its lines
    /// out of reach, and stays there with the choice in it.
    #[test]
    fn columns_reach_a_part_filled_last_column() {
        // 45 lines in two columns of ten: the last window starts at 30, lines 31-45 shown.
        assert_eq!(crate::settings_view::last_first(45, 20, 10), 30);
        assert_eq!(crate::settings_view::last_first(50, 20, 10), 30);
        assert_eq!(crate::settings_view::last_first(15, 20, 10), 0);
        assert_eq!(settle_columns(25, 20, None, 10, 20, 45), 30, "down to the end: on to the last column");
        assert_eq!(settle_columns(30, 30, Some(44), 10, 20, 45), 30, "kept there with the choice in it");
        assert_eq!(settle_columns(25, 30, Some(44), 10, 20, 45), 30, "a window pulled back to a full one goes on again");
    }

    /// #7674: drawn at [`COLUMNS_SCALE`] beside the pause column, a 16:9 view holds two
    /// columns of rows, a 21:9 view three, each wide enough for a label beside a list's box.
    #[test]
    fn the_views_columns_fit_the_view() {
        for (view_w, advanced) in [(VIEW_W, 2), (2293.0, 3)] {
            for tabs_w in [SUB_WIDTH, PAUSE_COLUMN_W] {
                let view_w = view_w / COLUMNS_SCALE;
                let (lb, cols) = ListBox::columns(view_w, tabs_w, ADVANCED_COLUMNS);
                assert!(lb.column(1, cols).width >= COLUMN_MIN && lb.column(1, cols).width <= COLUMN_MAX, "{lb:?}");
                assert_eq!(cols, advanced, "{view_w} {tabs_w}");
                let last = lb.column(cols - 1, cols);
                assert!((last.left + last.width - (lb.left + lb.width)).abs() < 0.01, "the last column ends at the list's end");
                assert!(lb.left + view_w / 2.0 >= LEFT_MARGIN && lb.left + lb.width + view_w / 2.0 <= view_w - (RIGHT + tabs_w), "{lb:?}");
            }
        }
        assert_eq!(ListBox::of(VIEW_W, 220.0).column(0, 1), ListBox::of(VIEW_W, 220.0), "one column: the list itself");
    }

    /// #7674: the amber pause screen is drawn as it is with the amber HUD and in the HUD's
    /// colour with another.
    #[test]
    fn the_pause_screen_takes_the_hud_colour() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        {
            let _c = crate::interface::colours_at(crate::interface::AMBER_RGB, crate::interface::AMBER_RGB);
            let c = screen_tint(Color::WHITE).to_linear();
            assert!(close(c.red, 1.0) && close(c.green, 1.0) && close(c.blue, 1.0), "{c:?}");
        }
        let _c = crate::interface::colours_at([26, 255, 128], crate::interface::AMBER_RGB);
        let c = screen_tint(Color::WHITE).to_linear();
        assert!(c.red < 0.05 && c.green > 1.0 && c.blue > 1.0 && c.blue <= SCREEN_TINT_MAX, "{c:?}");
    }

    #[test]
    fn the_settings_page_fits_the_view() {
        for view_w in VIEW_WIDTHS {
            for tabs_w in [SUB_WIDTH, 220.0] {
                let lb = ListBox::of(view_w, tabs_w);
                let (band_left, band_w) = lb.band();
                let band_left = view_w / 2.0 + band_left;
                let band_right = band_left + band_w;
                let tabs_left = view_w - SUB_RIGHT - tabs_w;
                assert!(band_right + TABS_GAP <= tabs_left + 0.01, "{view_w}/{tabs_w}: the band ends at {band_right}, the categories start at {tabs_left}");
                assert!(band_left >= LEFT_MARGIN - 0.01, "{view_w}/{tabs_w}: the band starts at {band_left}");
                assert!(lb.width <= OPTIONS_MAX, "{view_w}/{tabs_w}: {}", lb.width);
                // Room for a label left of the value part; the list's box (and its dropdown,
                // as wide) inside the row.
                let x = lb.row();
                assert!(x.value_left() - 10.0 >= 150.0, "{view_w}/{tabs_w}: a label's room {}", x.value_left() - 10.0);
                assert!(x.list_left() >= 0.0 && x.list_left() + x.list_width() <= lb.width && x.meter_left() > x.arrows()[0] && x.arrows()[1] + METER_ARROW.x <= lb.width);
            }
        }
        // 16:9 with a 220-unit rail: the list is about 1036 units wide (820 before #2377),
        // its band from LEFT_MARGIN.
        let lb = ListBox::of(VIEW_W, 220.0);
        assert!((lb.width - 1035.7).abs() < 0.5, "{}", lb.width);
        assert!((VIEW_W / 2.0 + lb.band().0 - LEFT_MARGIN).abs() < 0.01);
        // 3440x1440: capped at OPTIONS_MAX and centred in the room left of the rail.
        let lb = ListBox::of(2293.0, 220.0);
        assert_eq!(lb.width, OPTIONS_MAX);
        let room = 2293.0 - (SUB_RIGHT + 220.0 + TABS_GAP) - (BAR_GAP + BAR_W) - 2.0 * BAND_MARGIN - LEFT_MARGIN;
        assert!((2293.0 / 2.0 + lb.band().0 - (LEFT_MARGIN + (room - OPTIONS_MAX) / 2.0)).abs() < 0.01);
        // A row of the width before #2377 has every place where it was; a wider one keeps
        // each as far from its right end.
        let x = RowX(ROW_BASE);
        assert_eq!((x.value_at(), x.value_left(), x.meter_left(), x.arrows(), x.list_left()), (VALUE_AT, LIST_LEFT, METER_LEFT, METER_ARROWS, LIST_LEFT));
        let x = RowX(1036.0);
        assert_eq!((x.0 - x.value_at(), x.0 - x.list_left(), x.0 - x.arrows()[1]), (ROW_BASE - VALUE_AT, ROW_BASE - LIST_LEFT, ROW_BASE - METER_ARROWS[1]));
        // The window's lines (11 today: the note's empty line above it took one, the owner's
        // second test; the heading links under the note another, the fifth build) and a note
        // of three lines and the links fit above the view's bottom margin, and one more line
        // would not (#2377, the menu overhaul).
        let lines = window_lines();
        assert_eq!(lines, 11);
        let note_top = OPTIONS_TOP + lines as f32 * OPTION_ROW + NOTE_GAP;
        let below = NOTE_LINES as f32 * NOTE_STEP + LINKS_GAP + ITEM;
        assert_eq!(note_fit(2, note_top), 2);
        assert_eq!(note_fit(30, note_top), NOTE_LINES);
        assert_eq!(note_fit(30, OPTIONS_TOP + NOTE_GAP), NOTE_LINES, "a short list's note is no longer either");
        assert!(note_top + below <= note_bottom() && note_bottom() < 960.0);
        assert!(note_top + OPTION_ROW + below > note_bottom(), "a 12th line would leave no room for the note and the links");
    }

    /// The systems that read or write the world aids' clock (directly or through
    /// [`AidTime`]) build into a schedule: Bevy checks each system's parameters for a
    /// resource taken twice (B0002) when it is initialized, which unit tests of the clock
    /// alone never do. `start_world_aids` once took the clock in `AidTime` and as
    /// `ResMut` and every `--play` run panicked (2026-10-18). The parameters are the same
    /// whatever NVF_PLAY_AIDS_FROM_SCRIPTS says; it is set as the smoke runner sets it.
    #[test]
    fn the_world_aids_clock_systems_build_into_a_schedule() {
        // SAFETY: this test's own variable; no other test reads it.
        unsafe { std::env::set_var("NVF_PLAY_AIDS_FROM_SCRIPTS", "1") };
        let mut world = World::new();
        world.insert_resource(WorldAidClock::from_env());
        let mut schedule = Schedule::default();
        schedule.add_systems((crate::script::run_scripts, crate::script::start_world_aids, crate::test_aid::wait_ready, crate::test_aid::wait_crossings, tick_play_clock).chain());
        schedule.initialize(&mut world).expect("the schedule builds");
        assert!(world.resource::<WorldAidClock>().from_scripts);
    }

    #[test]
    fn the_world_aids_clock_waits_for_the_scripts_and_is_held_back_only_by_a_late_start() {
        // Without the switch: the aids' clock, from the start.
        let mut off = WorldAidClock::new(false);
        assert_eq!(off.at(3.0), Some(3.0));
        assert_eq!(off.start(20.0), None);
        assert_eq!(off.at(25.0), Some(25.0));
        assert_eq!(off.held_secs(), 0.0);
        // With it: nothing before the scripts run.
        let mut on = WorldAidClock::new(true);
        assert_eq!(on.at(3.0), None);
        // An unbusy start (before SCRIPTS_START_SECONDS): not held back, the times mean
        // what they did; steps due already run in the first frame.
        assert_eq!(on.start(5.5), Some(0.0));
        assert_eq!(on.at(5.5), Some(5.5));
        assert_eq!(on.at(14.0), Some(14.0));
        // Only the first start counts.
        assert_eq!(on.start(30.0), None);
        assert_eq!(on.at(14.0), Some(14.0));
        // A busy start at 20 s: the clock reads SCRIPTS_START_SECONDS then and steps keep
        // their distances (a step 6 s after that runs 6 s after the start).
        let mut late = WorldAidClock::new(true);
        assert_eq!(late.start(20.0), Some(20.0 - SCRIPTS_START_SECONDS));
        assert_eq!(late.at(20.0), Some(SCRIPTS_START_SECONDS));
        assert_eq!(late.at(26.0), Some(SCRIPTS_START_SECONDS + 6.0));
        assert_eq!(late.held_secs(), 20.0 - SCRIPTS_START_SECONDS);
    }

    #[test]
    fn the_world_aids_clock_waits_for_the_game_to_be_ready_and_then_counts_from_0() {
        // Only with NVF_PLAY_TEST_WAIT_READY: the scripts' clock ignores the gate.
        let mut scripts = WorldAidClock::new(true);
        scripts.waiting(8.0);
        assert_eq!(scripts.ready(9.0), None);
        assert_eq!(scripts.held_secs(), 0.0);
        let mut c = WorldAidClock::waiting_ready();
        assert!(c.waits_ready() && !WorldAidClock::new(true).waits_ready());
        // Nothing before the game is ready, the scripts' first frame included.
        assert_eq!(c.at(3.0), None);
        assert_eq!(c.start(5.0), None);
        assert_eq!(c.at(12.0), None);
        // While it waits, the wait counts as held back: --run-seconds does not end the run
        // under it.
        c.waiting(12.0);
        assert_eq!(c.held_secs(), 12.0);
        // Ready at 20 s: the clock reads 0 there and keeps the steps' distances.
        assert_eq!(c.ready(20.0), Some(20.0));
        assert_eq!(c.at(20.0), Some(0.0));
        assert_eq!(c.at(26.5), Some(6.5));
        assert_eq!(c.held_secs(), 20.0);
        // Only the first readiness counts, and a late look changes nothing.
        assert_eq!(c.ready(30.0), None);
        c.waiting(31.0);
        assert_eq!((c.at(26.5), c.held_secs()), (Some(6.5), 20.0));
    }

    /// #7325: with `NVF_PLAY_TEST_WAIT_CROSSING` the world aids' clock stands still while a
    /// seamless crossing is under way and goes on from there after it, so the steps after
    /// the E keep their distance from it however long a held black lasts; `--run-seconds` is
    /// lengthened by it, the crossing under way included.
    #[test]
    fn the_world_aids_clock_stands_still_through_a_seamless_crossing_when_asked() {
        // Off: a crossing changes nothing.
        let mut off = WorldAidClock::waiting_ready();
        off.ready(2.0);
        assert_eq!(off.crossing(true, 5.5), None);
        assert_eq!((off.at(8.0), off.held_secs()), (Some(6.0), 2.0));
        let mut c = WorldAidClock::waiting_ready().waiting_crossings(true);
        assert!(c.waits_crossings() && !WorldAidClock::waiting_ready().waits_crossings());
        // Before the game is ready a crossing is not the clock's to wait for.
        assert_eq!(c.crossing(true, 1.0), None);
        assert_eq!(c.crossing(false, 1.5), None);
        assert_eq!(c.ready(2.0), Some(2.0));
        assert_eq!(c.held_secs(), 2.0);
        // E at 3.5 on the world clock (5.5 on the aids'): the crossing begins.
        assert_eq!(c.crossing(true, 5.5), None);
        assert_eq!(c.at(5.5), Some(3.5));
        // 9 s of held black: the clock stands at 3.5 and the run is lengthened as it goes.
        assert_eq!(c.crossing(true, 14.5), None);
        assert_eq!(c.at(14.5), Some(3.5));
        assert_eq!(c.held_secs(), 11.0);
        // Over at 14.5: the clock goes on from 3.5, so the next E (8 s) comes 4.5 s later.
        assert_eq!(c.crossing(false, 14.5), Some(9.0));
        assert_eq!(c.at(19.0), Some(8.0));
        assert_eq!(c.held_secs(), 11.0);
        // A cut is a frame or two: the clock stands still for them only.
        assert_eq!(c.crossing(true, 20.0), None);
        assert!(c.crossing(false, 20.02).is_some_and(|s| (s - 0.02).abs() < 1e-4));
        assert!((c.at(22.52).unwrap() - 11.5).abs() < 1e-4);
        // Without the other switches it holds the aids' clock alone.
        let mut alone = WorldAidClock::new(false).waiting_crossings(true);
        alone.crossing(true, 4.0);
        assert_eq!(alone.at(6.0), Some(4.0));
        alone.crossing(false, 7.0);
        assert_eq!((alone.at(8.0), alone.held_secs()), (Some(5.0), 3.0));
    }

    #[test]
    fn the_pause_menu_always_holds_the_picture_and_other_menus_by_the_switch() {
        use PlayState::*;
        for mode in [MenuPause::Living, MenuPause::Original] {
            // The pause menu (a `Menu` state with `Paused`), whatever the switch says.
            assert!(picture_held(mode, true, Menu));
            // In the world nothing is held.
            assert!(!picture_held(mode, false, Playing));
        }
        // The inventory, a container, a message box (`Menu`) and the dialogue screen.
        assert!(!picture_held(MenuPause::Living, false, Menu));
        assert!(!picture_held(MenuPause::Living, false, Dialogue));
        assert!(picture_held(MenuPause::Original, false, Menu));
        assert!(picture_held(MenuPause::Original, false, Dialogue));
    }

    /// Issue #7009: game logic stands still in every menu while the picture lives on.
    #[test]
    fn game_logic_is_held_in_any_menu_even_when_the_picture_lives() {
        use PlayState::*;
        // The Pip-Boy, a container, the dialogue screen: held by the runtime's menu...
        for s in [Menu, Dialogue] {
            assert!(game_logic_held(s, true, false, false));
            // ...and on the frame before its code reached the runtime.
            assert!(game_logic_held(s, false, false, false));
            // Living mode keeps the picture going, not the game logic.
            assert!(!picture_held(MenuPause::Living, false, s));
        }
        // In the world nothing is held; a script's menu over it (the state not yet `Menu`) is.
        assert!(!game_logic_held(Playing, false, false, false));
        assert!(game_logic_held(Playing, true, false, false));
        // A loading screen holds, by the state or the runtime's flag.
        assert!(game_logic_held(Loading, false, false, false));
        assert!(game_logic_held(Playing, false, true, false));
        assert!(game_logic_held(Loading, false, false, true));
        // Co-op: another player in play keeps the world going behind this player's menu
        // (`time_held` is then false too).
        assert!(!game_logic_held(Menu, false, false, true));
        // Without a runtime only the state tells.
        assert!(game_logic_held_in(Menu, None));
        assert!(!game_logic_held_in(Playing, None));
    }

    #[test]
    fn a_loading_screen_holds_the_picture_in_both_modes() {
        // A load from the main menu or the pause menu clears `Paused` as the menu closes
        // under the screen; the world behind it must still stand still.
        for mode in [MenuPause::Living, MenuPause::Original] {
            assert!(picture_held(mode, false, PlayState::Loading));
        }
    }

    #[test]
    fn the_pause_aid_parses_and_fires_once() {
        let mut a = parse_pause_aid("20:24, 30:31.5").unwrap();
        assert_eq!(a, PauseAid { open: vec![20.0, 30.0], resume: vec![24.0, 31.5], ..default() });
        assert!(!fire(&mut a.open, 19.9));
        assert!(fire(&mut a.open, 20.0));
        assert!(!fire(&mut a.open, 20.1));
        assert!(fire(&mut a.open, 40.0) && a.open.is_empty());
        assert!(parse_pause_aid("20").is_err());
        assert!(parse_pause_aid("24:20").is_err());
        assert!(parse_pause_aid("x:20").is_err());
        assert_eq!(parse_pause_aid("").unwrap(), PauseAid::default());
    }

    #[test]
    fn the_settings_aid_parses() {
        assert_eq!(parse_settings_aid("21:page, 22.5:menu-pause").unwrap(), vec![(21.0, "page".to_string()), (22.5, "menu-pause".to_string())]);
        assert!(parse_settings_aid("21").is_err());
        assert!(parse_settings_aid("x:voice").is_err());
        assert!(parse_settings_aid("").unwrap().is_empty());
    }

    /// An App with the settings page up over `rows` (key, group), drawn once a frame.
    fn settings_app(rows: &[(&'static str, &'static str)], page: Page) -> App {
        let mut app = App::new();
        app.init_resource::<Lamp>().init_resource::<Paused>().insert_resource(page);
        for (key, group) in rows {
            add_setting(&mut app, Setting { key, group, label: key, note: "", switches: "", get: |w| w.resource::<Lamp>().0, set: |w, on| w.resource_mut::<Lamp>().0 = on, slider: None });
        }
        app.insert_resource(PauseView::default()).init_resource::<LoadList>().init_resource::<PauseStatus>().init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.add_systems(Update, draw);
        app
    }

    /// The menu overhaul: the page shows English labels in Title Case, the short words inside
    /// in lower case, and leaves words with a capital or a figure as they are.
    #[test]
    fn labels_are_shown_in_title_case() {
        for (registered, shown) in [
            ("Freeze the picture in dialogue and menus", "Freeze the Picture in Dialogue and Menus"),
            ("Light and noise gauges while sneaking", "Light and Noise Gauges While Sneaking"),
            ("Detached third-person camera", "Detached Third-Person Camera"),
            ("Counter: frame rate", "Counter: Frame Rate"),
            ("Anisotropic filtering 16x", "Anisotropic Filtering 16x"),
            ("HUD colour", "HUD Colour"),
            ("Light glow (HDR)", "Light Glow (HDR)"),
            ("V.A.T.S. time slowdown", "V.A.T.S. Time Slowdown"),
            ("Use Pip-Boy", "Use Pip-Boy"),
            ("ALCS (experimental)", "ALCS (Experimental)"),
            ("Close In on the Speaker", "Close In on the Speaker"),
            ("Sky follows the game clock", "Sky Follows the Game Clock"),
            ("Aim lock-on", "Aim Lock-On"),
            ("38% slower", "38% Slower"),
            ("Last enemy", "Last Enemy"),
            ("a", "A"),
            ("", ""),
        ] {
            assert_eq!(title_case(registered), shown);
        }
    }

    #[test]
    fn a_tab_shows_bright_category_headings_the_keys_can_choose() {
        let rows = [("difficulty", "Gameplay"), ("hardcore", "Gameplay"), ("autosave-travel", "Saving"), ("god-mode", "Debug")];
        let mut app = settings_app(&rows, Page::Settings { selected: None });
        app.update();
        let world = app.world_mut();
        // The first tab, on its first row.
        assert_eq!(*world.resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(0)) });
        let mut headings: Vec<String> = world.query_filtered::<&Text, With<HeadingLine>>().iter(world).map(|t| t.0.clone()).collect();
        headings.sort();
        assert_eq!(headings, ["Game", "Saving"]);
        let texts: Vec<(String, Color)> = world.query::<(&Text, &TextColor)>().iter(world).map(|(t, c)| (t.0.clone(), c.0)).collect();
        assert!(texts.contains(&("Game".to_string(), color(Shade::Bright))), "a heading is bright, never taken for a greyed row: {texts:?}");
        // Rows and headings take the pointer; Debug's row is on its own tab.
        let buttons: Vec<PauseButton> = world.query::<&PauseButton>().iter(world).copied().collect();
        let rows_drawn: Vec<RowId> = buttons.iter().filter_map(|b| if let PauseButton::Row(r) = b { Some(*r) } else { None }).collect();
        assert_eq!(rows_drawn.len(), 5, "{rows_drawn:?}");
        assert_eq!(rows_drawn.iter().filter(|r| matches!(r, RowId::Heading(_))).count(), 2);
        assert!(!rows_drawn.contains(&RowId::Setting(3)));
        // The rail: the View button (#7674, drawn at the top right), Changed, the tabs (no
        // Search line: its box is over the rows, #6625); the heading links.
        let rail: Vec<RailItem> = buttons.iter().filter_map(|b| if let PauseButton::Rail(r) = b { Some(*r) } else { None }).collect();
        let standard_tabs = crate::settings_layout::TAB_ORDER
            .into_iter()
            .filter(|tab| *tab != codemod_settings::TAB)
            .map(RailItem::Tab);
        assert_eq!(rail, [RailItem::View(true), RailItem::Changed].into_iter().chain(standard_tabs).collect::<Vec<_>>());
        // The search's box over the rows, on a tab, with nothing typed.
        assert!(buttons.contains(&PauseButton::SearchField));
        assert_eq!(world.resource::<PauseView>().drawn.as_ref().unwrap().search, Some((String::new(), false)));
        assert!(buttons.contains(&PauseButton::HeadingStep(-1)) && buttons.contains(&PauseButton::HeadingStep(1)));
        // Three rows, two headings and the empty line after the open Game: six lines.
        assert_eq!(world.resource::<PauseView>().drawn.as_ref().unwrap().entries.len(), 6);
    }

    /// #7674: the Simple view is the single list beside the pause column, its rail's View line
    /// naming Advanced; the Advanced view folds the column (and Report a Bug, the version)
    /// away, its View line naming Simple; both list every row and every tab.
    #[test]
    fn the_views_fold_the_column_and_switch_on_the_rail() {
        let rows = [("difficulty", "Gameplay"), ("menu-pause", "Gameplay"), ("god-mode", "Debug")];
        let mut app = settings_app(&rows, Page::Settings { selected: None });
        app.insert_resource(ReportEntry { shown: true, asked: false });
        let drawn = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let buttons: Vec<PauseButton> = world.query::<&PauseButton>().iter(world).copied().collect();
            let version = world.query::<&Text>().iter(world).any(|t| t.0.starts_with("NVForever"));
            let rail: Vec<RailItem> = buttons.iter().filter_map(|b| if let PauseButton::Rail(r) = b { Some(*r) } else { None }).collect();
            let rows: Vec<RowId> = buttons.iter().filter_map(|b| if let PauseButton::Row(RowId::Setting(i)) = b { Some(RowId::Setting(*i)) } else { None }).collect();
            (buttons.contains(&PauseButton::Report), version, rail, rows)
        };
        let (report, version, rail, rows_drawn) = drawn(&mut app);
        assert!(report && version, "Simple keeps the column, Report a Bug and the version");
        assert_eq!(rail.first(), Some(&RailItem::View(true)), "{rail:?}");
        assert!(rail.contains(&RailItem::Tab("Debug")), "{rail:?}");
        assert_eq!(rows_drawn, [RowId::Setting(0), RowId::Setting(1)], "Simple lists every row");
        app.world_mut().resource_mut::<PauseView>().advanced_view = true;
        let (report, version, rail, rows_drawn) = drawn(&mut app);
        assert!(report && version, "Advanced keeps the column in its place, Report a Bug and the version");
        assert_eq!(rail.first(), Some(&RailItem::View(false)), "{rail:?}");
        assert!(rail.contains(&RailItem::Tab("Debug")), "{rail:?}");
        assert_eq!(rows_drawn, [RowId::Setting(0), RowId::Setting(1)], "Advanced lists every row");
    }

    /// The View switch is a button of its own at the top right, in the same place and the
    /// same width in both views, the tabs' row ending before it [design: owner 2026-12-14].
    #[test]
    fn the_view_switch_stands_at_the_top_right_in_both_views() {
        let rows = [("difficulty", "Gameplay"), ("god-mode", "Debug")];
        let mut app = settings_app(&rows, Page::Settings { selected: None });
        let vh = |v: Val| if let Val::Vh(x) = v { x } else { panic!("{v:?}") };
        // The button's right edge, top and width, as lengths of the view.
        let place = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let parent = world.query::<(&PauseButton, &ChildOf)>().iter(world).find(|(b, _)| matches!(b, PauseButton::Rail(RailItem::View(_)))).map(|(_, c)| c.parent()).expect("the View button is drawn");
            let node = world.get::<Node>(parent).unwrap();
            assert_eq!(node.left, Val::Auto, "placed from the right");
            [vh(node.right), vh(node.top), vh(node.width)]
        };
        let simple = place(&mut app);
        assert_eq!([simple[0], simple[1]], [vh(u(RIGHT)), vh(u(RAIL_ROW_TOP))], "{simple:?}");
        app.world_mut().resource_mut::<PauseView>().advanced_view = true;
        let advanced = place(&mut app);
        // The same units in both: the Advanced page's scale on all three alike.
        let k = advanced[0] / simple[0];
        assert!(simple.iter().zip(advanced).all(|(s, a)| (a - s * k).abs() < 1e-4), "{simple:?} {advanced:?}");
        let w = simple[2] / vh(u(1.0));
        for view_w in VIEW_WIDTHS {
            let view_w = view_w / COLUMNS_SCALE;
            let (lb, _) = ListBox::columns(view_w, PAUSE_COLUMN_W, ADVANCED_COLUMNS);
            let row_end = view_w / 2.0 + lb.left + lb.width + BAR_GAP + BAR_W;
            assert!(row_end + RAIL_ROW_GAP <= view_w - RIGHT - w, "{view_w}: the tabs' row ends at {row_end}, the View button starts at {}", view_w - RIGHT - w);
        }
    }

    #[test]
    fn report_a_bug_is_drawn_over_the_version_only_when_the_form_is_there() {
        let drawn = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let reports: Vec<PauseButton> = world.query::<&PauseButton>().iter(world).copied().filter(|b| *b == PauseButton::Report).collect();
            let version = world.query::<&Text>().iter(world).any(|t| t.0.starts_with("NVForever"));
            (reports, version)
        };
        // Without the form (a viewer or menu-only run): no entry; the version under the column.
        let mut app = settings_app(&[("difficulty", "Gameplay")], Page::Main);
        assert_eq!(drawn(&mut app), (vec![], true));
        // With it: once on the first page, over the version; the settings page has it too.
        for page in [Page::Main, Page::Settings { selected: None }] {
            let mut app = settings_app(&[("difficulty", "Gameplay")], page);
            app.insert_resource(ReportEntry { shown: true, asked: false });
            let (reports, version) = drawn(&mut app);
            assert_eq!(reports.len(), 1, "{page:?}");
            assert!(version, "{page:?}: the version under it");
        }
        // Not on the load page.
        let mut app = settings_app(&[("difficulty", "Gameplay")], Page::Load { selected: 0 });
        app.insert_resource(ReportEntry { shown: true, asked: false });
        assert!(drawn(&mut app).0.is_empty());
    }

    #[test]
    fn report_a_bug_points_like_the_other_buttons() {
        assert_eq!(parse_point("report"), Some(PointAt::Button(PauseButton::Report)));
    }

    #[test]
    fn an_empty_tab_says_so_and_chooses_nothing() {
        let mut app = settings_app(&[("difficulty", "Gameplay")], Page::Settings { selected: None });
        app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::Tab("Tweaks");
        app.update();
        let world = app.world_mut();
        assert_eq!(*world.resource::<Page>(), Page::Settings { selected: None });
        assert_eq!(world.resource::<PauseView>().scope, SettingsScope::Tab("Tweaks"));
        let texts: Vec<String> = world.query::<&Text>().iter(world).map(|t| t.0.clone()).collect();
        // The stand-in font keeps the spaces between words (#2298).
        assert!(texts.iter().any(|t| t == "No settings here."), "{texts:?}");
        assert!(!world.query::<&PauseButton>().iter(world).any(|b| matches!(b, PauseButton::Row(_))));
        assert_eq!(Page::Settings { selected: None }.settings_row(), Some(NO_ROW_SOUND));
    }

    #[test]
    fn a_row_chosen_on_another_tab_shows_its_tab_and_a_hidden_one_its_colour() {
        // A test aid's row of another tab: its tab is shown (Debug's, here).
        let rows = [("difficulty", "Gameplay"), ("god-mode", "Debug"), ("hud-colour", "Interface"), ("hud-red", "Interface")];
        let mut app = settings_app(&rows, Page::Settings { selected: Some(RowId::Setting(1)) });
        app.update();
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Tab("Debug"));
        // The HUD colour's red while the colour is a preset: hidden, its colour row chosen
        // (the colours are the game's globals; amber unless a script changed them).
        if crate::ui_colour::custom_shown(None, 0) {
            return;
        }
        *app.world_mut().resource_mut::<Page>() = Page::Settings { selected: Some(RowId::Setting(3)) };
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(2)) });
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Tab("Display"));
        // Custom chosen: the sliders show, the choice stays on the colour, red is listed.
        app.world_mut().insert_resource(crate::ui_colour::CustomColours([true, false]));
        app.update();
        let entries = app.world().resource::<PauseView>().drawn.as_ref().unwrap().entries.clone();
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(2)) });
        assert!(entries.contains(&ViewEntry::Row(RowId::Setting(3))));
    }

    /// The settings page's systems build into one schedule with the pause menu's others:
    /// Bevy checks their parameters for a resource taken twice when the schedule is
    /// initialized (`choose` takes the page's layout and the rebinding state too).
    #[test]
    fn the_settings_pages_systems_build_into_a_schedule() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((choose, show_status, draw).chain());
        schedule.initialize(&mut world).expect("the schedule builds");
    }

    /// The search's keys and the aid's input build into schedules too.
    #[test]
    fn the_search_input_systems_build_into_a_schedule() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((type_aid, collect_search_keys, pointer_aid).chain());
        schedule.initialize(&mut world).expect("the schedule builds");
    }

    #[test]
    fn the_search_takes_typed_text_and_backspace_but_no_control_or_chord() {
        let key = |code, logical: Key, text: Option<&str>, state| KeyboardInput { state, ..aid_key(code, logical, text) };
        let events = [
            key(KeyCode::KeyN, Key::Character("n".into()), Some("n"), ButtonState::Pressed),
            key(KeyCode::KeyN, Key::Character("n".into()), None, ButtonState::Released),
            KeyboardInput { repeat: true, ..key(KeyCode::KeyN, Key::Character("n".into()), Some("n"), ButtonState::Pressed) },
            key(KeyCode::Space, Key::Space, Some(" "), ButtonState::Pressed),
            key(KeyCode::Enter, Key::Enter, Some("\r"), ButtonState::Pressed),
            key(KeyCode::Backspace, Key::Backspace, Some("\u{8}"), ButtonState::Pressed),
            key(KeyCode::ArrowDown, Key::ArrowDown, None, ButtonState::Pressed),
            key(KeyCode::Escape, Key::Escape, Some("\u{1b}"), ButtonState::Pressed),
        ];
        let t = |s: &str| SearchKey::Text(s.to_string());
        assert_eq!(search_keys(&events, false), [t("n"), t("n"), t(" "), SearchKey::Enter, SearchKey::Backspace, SearchKey::Escape]);
        // With Ctrl (Ctrl+F opens the search) or Alt held, no text.
        assert_eq!(search_keys(&events, true), [SearchKey::Enter, SearchKey::Backspace, SearchKey::Escape]);
        // The aid types each character with its key, for the keys' state too.
        let typed = typed_keys("nq W-");
        assert_eq!(typed.iter().map(|k| k.key_code).collect::<Vec<_>>()[..4], [KeyCode::KeyN, KeyCode::KeyQ, KeyCode::Space, KeyCode::KeyW]);
        assert_eq!(search_keys(&typed, false), [t("n"), t("q"), t(" "), t("W"), t("-")]);
    }

    #[test]
    fn the_pointer_aid_names_what_is_drawn() {
        assert_eq!(parse_point("heading-down"), Some(PointAt::Button(PauseButton::HeadingStep(1))));
        assert_eq!(parse_point(" changed "), Some(PointAt::Button(PauseButton::Rail(RailItem::Changed))));
        assert_eq!(parse_point("tab:Debug"), Some(PointAt::Tab("Debug".into())));
        assert_eq!(parse_point("row:menu-pause"), Some(PointAt::Row("menu-pause".into())));
        assert_eq!(parse_point("choice:2"), Some(PointAt::Choice(2)));
        assert_eq!(parse_point("choice:x"), None);
        assert_eq!(parse_point("nowhere"), None);
        let list = [Setting { key: "lamp", group: "Test", label: "Lamp", note: "", switches: "", get: |_| false, set: |_, _| {}, slider: None }];
        assert!(points_at(&PointAt::Tab("debug".into()), PauseButton::Rail(RailItem::Tab("Debug")), &list));
        assert!(points_at(&PointAt::Row("lamp".into()), PauseButton::Row(RowId::Setting(0)), &list));
        let jump = RowId::Control(ControlRow::Binding(crate::bindings::Control::Jump, crate::bindings::InputDevice::KeyboardMouse));
        assert!(points_at(&PointAt::Row("bind:Jump".into()), PauseButton::Row(jump), &list));
        assert!(!points_at(&PointAt::Row("lamp".into()), PauseButton::Meter(RowId::Setting(0)), &list), "the row, not its meter");
    }

    #[test]
    fn a_controls_row_is_searched_by_its_label_note_and_ini_name() {
        use crate::bindings::{Control, InputDevice};
        let jump = control_words(ControlRow::Binding(Control::Jump, InputDevice::KeyboardMouse));
        assert!(jump.contains("jump") && jump.contains("key or mouse button"), "{jump}");
        let pad = control_words(ControlRow::Binding(Control::Jump, InputDevice::Controller));
        assert!(pad.contains("controller button"), "{pad}");
        assert!(control_words(ControlRow::Sensitivity(InputDevice::Controller)).contains("stick sensitivity"));
        for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
            let pvm = control_words(ControlRow::AimPixelVelocity(device));
            assert!(pvm.contains("match hip-fire speed") && pvm.contains("monitor distance"), "{pvm}");
            let aim = control_words(ControlRow::AimSensitivity(device));
            assert!(aim.contains("aim sensitivity") && aim.contains("scope") && aim.contains("sights"), "{aim}");
        }
        assert!(control_words(ControlRow::Invert).contains("invert y"));
    }

    #[test]
    fn the_search_lists_its_results_under_where_they_live_and_says_when_none() {
        let rows = [("difficulty", "Gameplay"), ("menu-pause", "Gameplay"), ("god-mode", "Debug")];
        let mut app = settings_app(&rows, Page::Settings { selected: None });
        {
            let mut view = app.world_mut().resource_mut::<PauseView>();
            view.scope = SettingsScope::Search;
            view.focus = SettingsFocus::SearchText;
            view.search = SearchState { query: "pause".into(), from: Some((SettingsScope::default(), None, 0)), ..default() };
        }
        app.update();
        let world = app.world_mut();
        let d = world.resource::<PauseView>().drawn.clone().unwrap();
        let line = |e: &ViewEntry| match e {
            ViewEntry::Heading(p) | ViewEntry::Crumb(p) => format!("[{}]", p.path()),
            ViewEntry::Row(RowId::Setting(i)) => rows[*i].0.to_string(),
            ViewEntry::Row(r) => format!("{r:?}"),
            ViewEntry::Gap => String::new(),
        };
        // Under the heading of where it lives, its tab too.
        let names: Vec<String> = d.entries.iter().map(line).collect();
        assert_eq!(names, ["[Gameplay > Dialogue]", "menu-pause"]);
        assert_eq!(d.search, Some(("pause".to_string(), true)));
        assert_eq!(*world.resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(1)) });
        // The headings name the tab too; the search's line shows the text and the mark.
        let headings: Vec<String> = world.query_filtered::<&Text, With<HeadingLine>>().iter(world).map(|t| t.0.clone()).collect();
        assert!(headings.contains(&"Gameplay > Dialogue".to_string()), "{headings:?}");
        let field: Vec<String> = world.query_filtered::<&Text, With<SearchText>>().iter(world).map(|t| t.0.clone()).collect();
        // Its start is left out when it does not fit (the test's stand-in font is wider
        // than the game's): what is shown is the query's end and the mark.
        assert_eq!(field.len(), 1, "{field:?}");
        let shown = field[0].strip_prefix("Search: ").expect("the line starts with its name");
        assert!(shown.len() > 1 && "pause_".ends_with(shown), "{field:?}");
        assert!(world.query::<&PauseButton>().iter(world).any(|b| *b == PauseButton::SearchField));
        // Nothing found: the page says so and chooses nothing.
        world.resource_mut::<PauseView>().search.query = "zzz".into();
        app.update();
        let world = app.world_mut();
        assert_eq!(*world.resource::<Page>(), Page::Settings { selected: None });
        let texts: Vec<String> = world.query::<&Text>().iter(world).map(|t| t.0.clone()).collect();
        assert!(texts.iter().any(|t| t == "No results."), "{texts:?}");
    }

    #[test]
    fn the_changed_list_shows_the_rows_away_from_defaults_and_empties_as_they_go_back() {
        let rows = [("difficulty", "Gameplay"), ("god-mode", "Debug")];
        let mut app = settings_app(&rows, Page::Settings { selected: None });
        app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::Changed;
        app.update();
        let world = app.world_mut();
        // Defaults' states are those the page was first shown with: nothing changed.
        assert!(world.resource::<PauseView>().found.changed.is_empty());
        let texts: Vec<String> = world.query::<&Text>().iter(world).map(|t| t.0.clone()).collect();
        assert!(texts.iter().any(|t| t == "No changed settings."), "{texts:?}");
        // Both rows share one switch here (Lamp): both are listed, each under its place.
        crate::settings::flip(world, 0);
        app.update();
        let world = app.world_mut();
        let view = world.resource::<PauseView>();
        assert_eq!(view.found.changed, [RowId::Setting(0), RowId::Setting(1)]);
        assert_eq!(view.drawn.as_ref().unwrap().entries.len(), 5, "two places, a row each, an empty line between");
        assert_eq!(view.changed_logged.as_deref(), Some(&[RowId::Setting(0), RowId::Setting(1)][..]));
        assert_eq!(*world.resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(0)) });
        crate::settings::flip(world, 0);
        app.update();
        assert!(app.world().resource::<PauseView>().found.changed.is_empty());
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: None });
    }

    #[derive(Resource, Default)]
    struct Torch(bool);
    #[derive(Resource, Default)]
    struct Fsr(bool);

    #[test]
    fn defaults_on_the_changed_list_put_back_only_its_rows_a_freed_one_too() {
        let mut app = App::new();
        app.insert_resource(Reach(0.5)).init_resource::<Torch>().init_resource::<Fsr>();
        // Listed before the row that disables it (the anti-aliasing under FSR).
        let slider = crate::settings::Slider { get: |w| w.resource::<Reach>().0, set: |w, v| w.resource_mut::<Reach>().0 = v, min: 0.1, step: 0.05, shown: None };
        add_setting(&mut app, Setting::slider("aa", "Test", "AA", "", slider));
        add_setting(&mut app, Setting { key: "fsr", group: "Test", label: "FSR", note: "", switches: "", get: |w| w.resource::<Fsr>().0, set: |w, on| w.resource_mut::<Fsr>().0 = on, slider: None });
        add_setting(&mut app, Setting { key: "torch", group: "Test", label: "Torch", note: "", switches: "", get: |w| w.resource::<Torch>().0, set: |w, on| w.resource_mut::<Torch>().0 = on, slider: None });
        crate::settings::set_disabled_status(&mut app, "aa", |w| w.resource::<Fsr>().0.then_some("Off (FSR active)"));
        app.init_resource::<PauseView>();
        {
            let world = app.world_mut();
            world.resource_mut::<Reach>().0 = 0.8;
            world.resource_mut::<Fsr>().0 = true;
            world.resource_mut::<Torch>().0 = true;
            // Defaults' states; the list holds the AA and FSR rows, not the torch's.
            let mut view = world.resource_mut::<PauseView>();
            view.defaults = Some(vec![0.5, 0.0, 0.0]);
            view.found.changed = vec![RowId::Setting(0), RowId::Setting(1)];
        }
        app.world_mut()
            .run_system_cached(|view: Res<PauseView>, settings: Res<Settings>, mut commands: Commands| changed_defaults(&view, settings.list(), &mut commands))
            .unwrap();
        let world = app.world();
        assert!(!world.resource::<Fsr>().0, "FSR back");
        assert_eq!(world.resource::<Reach>().0, 0.5, "the AA freed by it back too");
        assert!(world.resource::<Torch>().0, "a row not listed is left as it is");
    }

    /// An App running the pause menu's `choose` on the settings page over `rows` (key,
    /// group), the search open on `query` from Debug's first row, its keys `focus`.
    fn search_app(rows: &[(&'static str, &'static str)], query: &str, focus: SettingsFocus) -> App {
        let mut app = App::new();
        app.init_resource::<Lamp>().init_resource::<Time>().init_resource::<PlayClock>().init_resource::<PauseAid>();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(NextState::<PlayState>::default()).init_resource::<PageRequest>().init_resource::<Listening>().init_resource::<SettingsLayout>().init_resource::<crate::graphics_resume::GraphicsResume>();
        app.init_resource::<LoadList>().init_resource::<Assets<Image>>().init_resource::<crate::save::SaveConfig>().init_resource::<PauseStatus>().init_resource::<SearchKeys>();
        app.add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>().add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>().add_message::<MainMenuRequest>();
        for (key, group) in rows {
            add_setting(&mut app, Setting { key, group, label: key, note: "", switches: "", get: |w| w.resource::<Lamp>().0, set: |w, on| w.resource_mut::<Lamp>().0 = on, slider: None });
        }
        app.insert_resource(Paused(true)).insert_resource(Page::Settings { selected: None });
        let god = RowId::Setting(rows.iter().position(|r| r.0 == "god-mode").unwrap());
        let mut view = PauseView { scope: SettingsScope::Search, focus, ..default() };
        view.search = SearchState { query: query.into(), from: Some((SettingsScope::Tab("Debug"), Some(god), 0)), ..default() };
        app.insert_resource(view);
        app.add_systems(Update, choose);
        app
    }

    const SEARCHED: [(&str, &str); 3] = [("difficulty", "Gameplay"), ("menu-pause", "Gameplay"), ("god-mode", "Debug")];

    /// The page back on Debug's god-mode, the search closed.
    fn back_on_debug(app: &App) {
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.scope, view.focus, view.search.from), (SettingsScope::Tab("Debug"), SettingsFocus::Rows, None));
        assert!(view.search.query.is_empty());
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(2)) });
    }

    #[test]
    fn the_rails_back_closes_an_open_search_before_it_leaves_the_page() {
        let mut app = search_app(&SEARCHED, "pause", SettingsFocus::Rail(RailItem::Back));
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "pick".into())];
        app.update();
        back_on_debug(&app);
        // Again, with the search closed: Back leaves the settings page.
        app.world_mut().resource_mut::<PauseView>().focus = SettingsFocus::Rail(RailItem::Back);
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "pick".into())];
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
    }

    #[derive(Resource, Default)]
    struct Fov(f32);

    /// An App running the pause menu's `choose` on the settings page's search (every row
    /// listed, the keys on the rows) over two sliders: a percentage from 10% in steps of 5%
    /// (Reach, row 0) and degrees from 60 to 120 every 5 (Fov, row 1); row `selected` chosen.
    fn typed_app(selected: usize) -> App {
        let mut app = App::new();
        app.insert_resource(Reach(0.5)).init_resource::<Fov>().init_resource::<Lamp>().init_resource::<Time>().init_resource::<PlayClock>().init_resource::<PauseAid>();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(NextState::<PlayState>::default()).init_resource::<PageRequest>().init_resource::<Listening>().init_resource::<SettingsLayout>().init_resource::<crate::graphics_resume::GraphicsResume>();
        app.init_resource::<LoadList>().init_resource::<Assets<Image>>().init_resource::<crate::save::SaveConfig>().init_resource::<PauseStatus>().init_resource::<SearchKeys>();
        app.add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>().add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>().add_message::<MainMenuRequest>();
        let reach = crate::settings::Slider { get: |w| w.resource::<Reach>().0, set: |w, v| w.resource_mut::<Reach>().0 = v, min: 0.1, step: 0.05, shown: None };
        add_setting(&mut app, Setting::slider("volume-master", "Audio", "Master volume", "", reach));
        let fov = crate::settings::Slider { get: |w| w.resource::<Fov>().0, set: |w, v| w.resource_mut::<Fov>().0 = v, min: 0.0, step: 1.0 / 12.0, shown: Some(|v| format!("{:.0}°", 60.0 + v * 60.0)) };
        add_setting(&mut app, Setting::slider("field-of-view", "Gameplay", "Field of view", "", fov));
        app.insert_resource(Paused(true)).insert_resource(Page::Settings { selected: Some(RowId::Setting(selected)) });
        let mut view = PauseView { scope: SettingsScope::Search, focus: SettingsFocus::Rows, ..default() };
        view.search = SearchState { query: String::new(), from: Some((SettingsScope::Tab("Audio"), None, 0)), ..default() };
        app.insert_resource(view);
        app.add_systems(Update, choose);
        app
    }

    /// One frame of `typed_app` with these typed keys and this key pressed (if any).
    fn typed_frame(app: &mut App, typed: Vec<SearchKey>, key: Option<KeyCode>) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        if let Some(k) = key {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(k);
        }
        app.world_mut().resource_mut::<SearchKeys>().0 = typed;
        app.update();
    }

    fn typing(app: &App) -> Option<(RowId, String)> {
        app.world().resource::<PauseView>().typed.as_ref().map(|t| (t.row, t.text.clone()))
    }

    /// Issue #6632: Enter on a slider's row puts the keys in its number; what is typed is
    /// taken by Enter, held to the slider's range and steps; Esc leaves it as it was.
    #[test]
    fn a_value_typed_into_a_slider_is_taken_by_enter_and_left_by_esc() {
        let t = |s: &str| SearchKey::Text(s.to_string());
        let mut app = typed_app(0);
        typed_frame(&mut app, vec![], Some(KeyCode::Enter));
        assert_eq!(typing(&app), Some((RowId::Setting(0), String::new())), "Enter on the slider: the keys in its number");
        // Typed, a character taken off, more typed: the row's keys are its own meanwhile
        // (Left, Up and Backspace do nothing else; the page stays).
        typed_frame(&mut app, vec![t("7"), t("2")], Some(KeyCode::ArrowLeft));
        typed_frame(&mut app, vec![SearchKey::Backspace, t("5")], Some(KeyCode::ArrowUp));
        assert_eq!(typing(&app), Some((RowId::Setting(0), "75".to_string())));
        assert_eq!(app.world().resource::<Reach>().0, 0.5, "nothing taken yet, no step");
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(0)) });
        typed_frame(&mut app, vec![SearchKey::Enter], Some(KeyCode::Enter));
        assert_eq!(typing(&app), None);
        assert_eq!(app.world().resource::<Reach>().0, 0.75, "taken");
        // Off its steps: the nearest; past its ends: the end.
        for (text, want) in [("72", 0.7), ("3%", 0.1), ("900", 1.0)] {
            typed_frame(&mut app, vec![], Some(KeyCode::Enter));
            typed_frame(&mut app, vec![t(text), SearchKey::Enter], None);
            assert_eq!(app.world().resource::<Reach>().0, want, "{text}");
        }
        // Esc: left as it was, the page still up (Esc goes no further).
        typed_frame(&mut app, vec![], Some(KeyCode::Enter));
        typed_frame(&mut app, vec![t("20")], None);
        typed_frame(&mut app, vec![], Some(KeyCode::Escape));
        assert_eq!(typing(&app), None);
        assert_eq!(app.world().resource::<Reach>().0, 1.0);
        assert!(matches!(*app.world().resource::<Page>(), Page::Settings { .. }), "Esc closed the number, not the page");
        // Nothing it can read, or nothing typed: no change.
        for typed in [vec![t("loud"), SearchKey::Enter], vec![SearchKey::Enter]] {
            typed_frame(&mut app, vec![], Some(KeyCode::Enter));
            typed_frame(&mut app, typed, None);
            assert_eq!((typing(&app), app.world().resource::<Reach>().0), (None, 1.0));
        }
        // A controller's A (Enter, no text) takes the value too.
        typed_frame(&mut app, vec![], Some(KeyCode::Enter));
        typed_frame(&mut app, vec![t("40")], Some(KeyCode::Enter));
        assert_eq!((typing(&app), app.world().resource::<Reach>().0), (None, 0.4));
    }

    /// Issue #6632: a slider showing numbers of its own takes the number it shows.
    #[test]
    fn a_slider_of_degrees_takes_the_degrees_typed() {
        let t = |s: &str| SearchKey::Text(s.to_string());
        let mut app = typed_app(1);
        typed_frame(&mut app, vec![], Some(KeyCode::Enter));
        typed_frame(&mut app, vec![t("91"), SearchKey::Enter], None);
        let fov = app.world().resource::<Fov>().0;
        assert_eq!(format!("{:.0}°", 60.0 + fov * 60.0), "90°", "the nearest step to 91 degrees");
    }

    /// Issue #6632: with a controller, A on a slider only chooses it (it types nothing); a
    /// click on the number opens it whatever the device.
    #[test]
    fn a_controller_does_not_open_the_number_and_a_click_on_it_does() {
        let mut app = typed_app(0);
        let mut b = crate::bindings::Bindings::default();
        b.device = crate::bindings::InputDevice::Controller;
        app.insert_resource(b);
        typed_frame(&mut app, vec![], Some(KeyCode::Enter));
        assert_eq!(typing(&app), None);
        assert_eq!(app.world().resource::<Reach>().0, 0.5);
        // The click: its button pressed, as the pointer does.
        app.world_mut().spawn((Button, PauseButton::SliderValue(RowId::Setting(0)), PointerState::Pressed));
        typed_frame(&mut app, vec![], None);
        assert_eq!(typing(&app), Some((RowId::Setting(0), String::new())));
    }

    #[test]
    fn a_typed_sensitivity_is_on_the_steps_and_in_the_range() {
        assert_eq!(typed_sensitivity("150"), Some(1.5));
        assert_eq!(typed_sensitivity("117%"), Some(1.2), "the nearest step");
        assert_eq!(typed_sensitivity("1"), Some(crate::bindings::SENSITIVITY_LEAST));
        assert_eq!(typed_sensitivity("-40"), Some(crate::bindings::SENSITIVITY_LEAST));
        assert_eq!(typed_sensitivity("5000"), Some(crate::bindings::SENSITIVITY_MOST));
        assert_eq!(typed_sensitivity("fast"), None);
    }

    /// Peer review on #7793: Aim Sensitivity greyed by Pixel Velocity Match takes no typed
    /// value (as its step and its meter's drag take none); the other sensitivities do.
    #[test]
    fn a_greyed_aim_sensitivity_takes_no_typed_value() {
        use crate::bindings::InputDevice::KeyboardMouse;
        let (view, settings) = (PauseView::default(), Settings::default());
        let aim = RowId::Control(ControlRow::AimSensitivity(KeyboardMouse));
        assert!(takes_typed_value(&view, &settings, aim, false));
        assert!(!takes_typed_value(&view, &settings, aim, true), "greyed");
        assert!(takes_typed_value(&view, &settings, RowId::Control(ControlRow::Sensitivity(KeyboardMouse)), true));
        assert!(takes_typed_value(&view, &settings, RowId::Control(ControlRow::Vertical(KeyboardMouse)), true));
        // A value typed before the grey came on is not taken either.
        let mut app = App::new();
        app.add_message::<crate::ui_sounds::UiSound>().init_resource::<Settings>();
        let aim_before = crate::bindings::Bindings::default().aim_sensitivity();
        app.insert_resource(crate::bindings::Bindings::default());
        use bevy::ecs::system::RunSystemOnce;
        app.world_mut()
            .run_system_once(move |settings: Res<Settings>, mut commands: Commands, mut sounds: MessageWriter<crate::ui_sounds::UiSound>| {
                take_typed_value((aim, "150".to_string()), &settings, true, &mut commands, &mut sounds);
            })
            .unwrap();
        assert_eq!(app.world().resource::<crate::bindings::Bindings>().aim_sensitivity(), aim_before);
    }

    /// Peer review on #7793: closing the pause menu leaves no number being typed.
    #[test]
    fn closing_the_pause_menu_drops_a_typed_value() {
        let mut app = resume_app();
        app.world_mut().resource_mut::<PauseView>().typed = Some(TypedValue { row: RowId::Setting(0), text: "5".to_string() });
        use bevy::ecs::system::RunSystemOnce;
        app.world_mut().run_system_once(close).unwrap();
        assert!(app.world().resource::<PauseView>().typed.is_none());
    }

    /// Issue #6632: the number shows what is typed with the mark after it, and takes a click.
    #[test]
    fn the_number_shows_the_typed_text_and_takes_a_click() {
        let mut app = App::new();
        app.insert_resource(Reach(0.5)).init_resource::<Paused>().insert_resource(Page::Settings { selected: Some(RowId::Setting(0)) });
        let slider = crate::settings::Slider { get: |w| w.resource::<Reach>().0, set: |w, v| w.resource_mut::<Reach>().0 = v, min: 0.1, step: 0.05, shown: None };
        add_setting(&mut app, Setting::slider("reach", "Test", "Reach", "How far.", slider));
        app.init_resource::<PauseView>().init_resource::<LoadList>().init_resource::<PauseStatus>().init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.add_systems(Update, draw);
        app.update();
        let world = app.world_mut();
        assert!(world.query::<&PauseButton>().iter(world).any(|b| *b == PauseButton::SliderValue(RowId::Setting(0))));
        world.resource_mut::<PauseView>().typed = Some(TypedValue { row: RowId::Setting(0), text: "8".into() });
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<(&SwitchState, &Text)>().single(world).unwrap().1.0, format!("8{CARET}"));
        assert!(points_at(&parse_point("value:reach").unwrap(), PauseButton::SliderValue(RowId::Setting(0)), world.resource::<Settings>().list()));
    }

    #[test]
    fn text_then_esc_in_one_frame_closes_the_search_and_text_then_enter_goes_to_the_results() {
        let t = |s: &str| SearchKey::Text(s.to_string());
        // Typed, then Esc, in one frame: the search closes (and the page stays).
        let mut app = search_app(&SEARCHED, "pa", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![t("u"), SearchKey::Escape, t("x")];
        app.update();
        back_on_debug(&app);
        // Typed, then Enter: the text kept, the keys on its results, the first one chosen.
        let mut app = search_app(&SEARCHED, "pa", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![t("u"), t("se"), SearchKey::Enter];
        app.update();
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.scope, view.focus, view.search.query.as_str()), (SettingsScope::Search, SettingsFocus::Rows, "pause"));
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(RowId::Setting(1)) });
        // Enter alone on the results is the results' own: it flips the chosen switch.
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Enter];
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "pick".into())];
        app.update();
        app.update();
        assert!(app.world().resource::<Lamp>().0, "the switch was flipped");
        assert_eq!(app.world().resource::<PauseView>().focus, SettingsFocus::Rows);
    }

    #[test]
    fn a_controllers_command_in_the_frame_of_a_typed_letter_still_counts() {
        let t = |s: &str| SearchKey::Text(s.to_string());
        // A letter and a controller's B (Esc pressed, no text): the search closes.
        let mut app = search_app(&SEARCHED, "pa", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![t("u")];
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        back_on_debug(&app);
        // A letter and the aid's `back`: the same.
        let mut app = search_app(&SEARCHED, "pa", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![t("u")];
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "back".into())];
        app.update();
        back_on_debug(&app);
        // Letters and a controller's A (Enter pressed, no Enter typed): the text kept, the
        // keys on the results, nothing acted on.
        let mut app = search_app(&SEARCHED, "pau", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![t("se")];
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.scope, view.focus, view.search.query.as_str()), (SettingsScope::Search, SettingsFocus::Rows, "pause"));
        assert!(!app.world().resource::<Lamp>().0);
    }

    #[test]
    fn the_columns_settings_entry_closes_an_open_search_and_takes_its_keys() {
        // Typing N in the frame the column's Settings entry is clicked: back to the column,
        // the search closed, and N saves nothing.
        let mut app = search_app(&SEARCHED, "pa", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Text("n".into())];
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyN);
        let settings = entries(false, false, false, false).iter().position(|e| *e == Entry::Settings).unwrap();
        app.world_mut().spawn((Button, PauseButton::Column(settings), PointerState::Pressed));
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.search.from, view.search.query.as_str(), view.scope), (None, "", SettingsScope::Tab("Debug")));
        assert!(app.world().resource::<PauseStatus>().line.is_empty(), "no save was asked: {:?}", app.world().resource::<PauseStatus>().line);
        assert_eq!(view.confirm, None);
        assert!(!app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyN), "the systems after it do not see N");
    }

    /// [`search_app`] with no search: the page on Debug's god-mode, the keys `focus`.
    fn tab_app(focus: SettingsFocus) -> App {
        let mut app = search_app(&SEARCHED, "", focus);
        let mut view = app.world_mut().resource_mut::<PauseView>();
        view.scope = SettingsScope::Tab("Debug");
        view.search = SearchState::default();
        app.insert_resource(Page::Settings { selected: Some(RowId::Setting(2)) });
        app
    }

    /// The view's scope, keys and text, and the row chosen.
    fn page_state(app: &App) -> (SettingsScope, SettingsFocus, String, Page) {
        let view = app.world().resource::<PauseView>();
        (view.scope, view.focus, view.search.query.clone(), *app.world().resource::<Page>())
    }

    /// #6625: the box is over every tab; typing in it lists the results as each letter comes,
    /// and taking the last letter off shows the tab again, its row chosen, the keys still in
    /// the box.
    #[test]
    fn the_search_box_filters_live_from_a_tab_and_goes_back_to_it_when_cleared() {
        let t = |s: &str| SearchKey::Text(s.to_string());
        let mut app = tab_app(SettingsFocus::SearchText);
        app.update();
        // The keys in an empty box: the tab still listed.
        assert_eq!(page_state(&app), (SettingsScope::Tab("Debug"), SettingsFocus::SearchText, String::new(), Page::Settings { selected: Some(RowId::Setting(2)) }));
        // One letter: the results at once, from Debug's god-mode.
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![t("p")];
        app.update();
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.scope, view.focus, view.search.query.as_str()), (SettingsScope::Search, SettingsFocus::SearchText, "p"));
        assert_eq!(view.search.from, Some((SettingsScope::Tab("Debug"), Some(RowId::Setting(2)), 0)));
        // Each letter narrows it: "god" finds god-mode alone, "pause" menu-pause alone.
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Backspace, t("god")];
        app.update();
        assert_eq!(app.world().resource::<PauseView>().found.search, [RowId::Setting(2)]);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Backspace, SearchKey::Backspace, SearchKey::Backspace, t("pause")];
        app.update();
        assert_eq!(app.world().resource::<PauseView>().found.search, [RowId::Setting(1)]);
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Search, "the results stay while there is text");
        // Every letter taken off: Debug again, god-mode chosen, the keys still in the box.
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Backspace; 5];
        app.update();
        assert_eq!(page_state(&app), (SettingsScope::Tab("Debug"), SettingsFocus::SearchText, String::new(), Page::Settings { selected: Some(RowId::Setting(2)) }));
        assert_eq!(app.world().resource::<PauseView>().search.from, None);
        // A Backspace more on the empty box does nothing; typing lists the results again.
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Backspace, t("d")];
        app.update();
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Search);
        // Esc: the text cleared, Debug again with the keys on its rows.
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Escape];
        app.update();
        back_on_debug(&app);
    }

    /// #6625: from the Changed list too, the box goes back to it when cleared.
    #[test]
    fn a_search_typed_from_the_changed_list_goes_back_to_it_when_cleared() {
        let mut app = tab_app(SettingsFocus::SearchText);
        app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::Changed;
        app.insert_resource(Page::Settings { selected: None });
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Text("g".into())];
        app.update();
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Search);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Backspace];
        app.update();
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.scope, view.focus), (SettingsScope::Changed, SettingsFocus::SearchText));
    }

    /// #6625: Ctrl+F and a click put the keys in the box from a tab, leaving the tab listed;
    /// Down, Enter or Esc (a controller's D-pad Down, A, B) give them back to the rows.
    #[test]
    fn ctrl_f_or_a_click_reach_the_box_and_down_enter_or_esc_leave_it() {
        for leave in [KeyCode::ArrowDown, KeyCode::Enter, KeyCode::Escape] {
            let mut app = tab_app(SettingsFocus::Rows);
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.press(KeyCode::ControlLeft);
                keys.press(KeyCode::KeyF);
            }
            app.update();
            assert_eq!(page_state(&app), (SettingsScope::Tab("Debug"), SettingsFocus::SearchText, String::new(), Page::Settings { selected: Some(RowId::Setting(2)) }));
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.release_all();
                keys.clear();
                keys.press(leave);
            }
            app.update();
            assert_eq!(page_state(&app), (SettingsScope::Tab("Debug"), SettingsFocus::Rows, String::new(), Page::Settings { selected: Some(RowId::Setting(2)) }), "{leave:?}");
            assert!(!app.world().resource::<Lamp>().0, "{leave:?}: leaving the box acts on no row");
        }
        // A click on the box.
        let mut app = tab_app(SettingsFocus::Rows);
        app.world_mut().spawn((Button, PauseButton::SearchField, PointerState::Pressed));
        app.update();
        assert_eq!(page_state(&app).1, SettingsFocus::SearchText);
        assert_eq!(page_state(&app).0, SettingsScope::Tab("Debug"));
    }

    /// #6625: the rail has no Search line; Up from its first line (a controller's Y, then
    /// D-pad Up) puts the keys in the box, and F6 (Y) from the box puts them on the rail on
    /// the tab's line.
    #[test]
    fn the_rails_up_from_its_first_line_reaches_the_box_and_f6_leaves_it() {
        // The rail's first line: the Simple and Advanced views' View line (#7674), over Changed.
        let mut app = tab_app(SettingsFocus::Rail(RailItem::View(false)));
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "up".into())];
        app.update();
        assert_eq!(page_state(&app).1, SettingsFocus::SearchText);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::F6);
        app.update();
        assert_eq!(page_state(&app).1, SettingsFocus::Rail(RailItem::Tab("Debug")));
        // From the results, F6 goes to the line of the tab the search came from.
        let mut app = search_app(&SEARCHED, "pa", SettingsFocus::SearchText);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::F6);
        app.update();
        assert_eq!(page_state(&app).1, SettingsFocus::Rail(RailItem::Tab("Debug")));
    }

    /// #6625: while the keys are in the box on a tab, the page's letter keys and Space act on
    /// nothing (they are the box's text), and the game's controls are held.
    #[test]
    fn keys_in_the_box_on_a_tab_are_its_own() {
        let mut app = tab_app(SettingsFocus::SearchText);
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            for k in [KeyCode::KeyS, KeyCode::KeyW, KeyCode::KeyD, KeyCode::Space, KeyCode::Tab, KeyCode::Backspace] {
                keys.press(k);
            }
        }
        app.update();
        assert_eq!(page_state(&app), (SettingsScope::Tab("Debug"), SettingsFocus::SearchText, String::new(), Page::Settings { selected: Some(RowId::Setting(2)) }));
        assert!(!app.world().resource::<Lamp>().0);
        // The search's keys are read, and the keyboard held, with the keys in the box on a tab.
        let mut app = App::new();
        app.add_message::<KeyboardInput>().init_resource::<ButtonInput<KeyCode>>().init_resource::<SearchKeys>().init_resource::<crate::bindings::KeyboardCapture>();
        app.insert_resource(Paused(true)).insert_resource(Page::Settings { selected: None });
        app.insert_resource(PauseView { scope: SettingsScope::Tab("Debug"), focus: SettingsFocus::SearchText, ..default() });
        app.add_systems(Update, collect_search_keys);
        app.world_mut().write_message(aid_key(KeyCode::KeyW, Key::Character("w".into()), Some("w")));
        app.update();
        assert_eq!(app.world().resource::<SearchKeys>().0, [SearchKey::Text("w".into())]);
        assert!(app.world().resource::<crate::bindings::KeyboardCapture>().0);
        // The keys on the rows: nothing typed, the keyboard the game's.
        app.world_mut().resource_mut::<PauseView>().focus = SettingsFocus::Rows;
        app.world_mut().write_message(aid_key(KeyCode::KeyW, Key::Character("w".into()), Some("w")));
        app.update();
        assert!(app.world().resource::<SearchKeys>().0.is_empty());
        assert!(!app.world().resource::<crate::bindings::KeyboardCapture>().0);
    }

    #[test]
    fn a_result_of_the_device_not_in_use_names_what_its_input_device_row_stands_for() {
        use crate::bindings::{Bindings, Control, InputDevice};
        let mut app = settings_app(&[("difficulty", "Gameplay")], Page::Settings { selected: None });
        let mut b = Bindings::game_defaults();
        b.rebind_pad(Control::Jump, crate::pad::PadInput::Button(GamepadButton::RightTrigger));
        app.insert_resource(b);
        app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::Changed;
        app.update();
        let world = app.world_mut();
        let d = world.resource::<PauseView>().drawn.clone().unwrap();
        // Jump's and V.A.T.S.'s controller buttons changed, the keyboard in use: one Input
        // Device row, which names them.
        assert_eq!(d.entries.iter().filter(|e| matches!(e, ViewEntry::Row(_))).count(), 1);
        assert_eq!(*world.resource::<Page>(), Page::Settings { selected: Some(RowId::Control(ControlRow::Device)) });
        let note = world.query_filtered::<&Text, With<SwitchNote>>().single(world).unwrap().0.clone();
        assert!(note.starts_with("Stands for: Jump (Controller), V.A.T.S. (Controller)."), "{note}");
        let changed = &world.resource::<PauseView>().found.changed;
        assert_eq!(changed, &[RowId::Control(ControlRow::Binding(Control::Jump, InputDevice::Controller)), RowId::Control(ControlRow::Binding(Control::Vats, InputDevice::Controller))]);
    }

    #[test]
    fn the_settings_page_opens_where_it_was_left_and_from_the_search_where_it_came_from() {
        let mut view = PauseView { scope: SettingsScope::Tab("Debug"), scroll: 3, ..default() };
        remember(&mut view, Some(RowId::Setting(2)));
        let mut page = Page::Main;
        view.scope = SettingsScope::default();
        view.scroll = 0;
        open_settings(&mut page, &mut view, Some("Graphics"));
        assert_eq!((page, view.scope, view.scroll), (Page::Settings { selected: Some(RowId::Setting(2)) }, SettingsScope::Tab("Debug"), 3));
        // Left from the search: the tab, row and line it came from; its text not kept.
        view.scope = SettingsScope::Search;
        view.search = SearchState { query: "reverb".into(), from: Some((SettingsScope::Tab("Audio"), Some(RowId::Setting(1)), 0)), ..default() };
        remember(&mut view, None);
        open_settings(&mut page, &mut view, None);
        assert_eq!((page, view.scope, view.scroll), (Page::Settings { selected: Some(RowId::Setting(1)) }, SettingsScope::Tab("Audio"), 0));
        assert_eq!(view.search, SearchState::default());
        // The first time in a run: the INI's tab, else the first.
        let mut fresh = PauseView::default();
        open_settings(&mut page, &mut fresh, Some("Graphics"));
        assert_eq!((page, fresh.scope), (Page::Settings { selected: None }, SettingsScope::Tab("Graphics")));
        let mut fresh = PauseView::default();
        open_settings(&mut page, &mut fresh, None);
        assert_eq!(fresh.scope, SettingsScope::default());
    }

    #[test]
    fn back_out_and_settings_again_shows_the_same_tab_and_row() {
        let mut app = search_app(&SEARCHED, "", SettingsFocus::Rows);
        let god = RowId::Setting(2);
        {
            let mut view = app.world_mut().resource_mut::<PauseView>();
            view.scope = SettingsScope::Tab("Debug");
            view.search = SearchState::default();
        }
        *app.world_mut().resource_mut::<Page>() = Page::Settings { selected: Some(god) };
        app.update();
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "back".into())];
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
        app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::default();
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "settings".into())];
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(god) });
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Tab("Debug"));
    }

    #[test]
    fn a_controllers_b_backs_out_of_the_rows_to_the_rail_and_then_to_the_column() {
        // Backing out of a sub menu in Settings with the controller.
        let mut app = search_app(&SEARCHED, "", SettingsFocus::Rows);
        let mut b = crate::bindings::Bindings::default();
        b.device = crate::bindings::InputDevice::Controller;
        app.insert_resource(b);
        {
            let mut view = app.world_mut().resource_mut::<PauseView>();
            view.scope = SettingsScope::Tab("Debug");
            view.search = SearchState::default();
        }
        *app.world_mut().resource_mut::<Page>() = Page::Settings { selected: Some(RowId::Setting(2)) };
        app.update();
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "back".into())];
        app.update();
        assert!(matches!(*app.world().resource::<Page>(), Page::Settings { .. }), "still on the page");
        assert_eq!(app.world().resource::<PauseView>().focus, SettingsFocus::Rail(RailItem::Tab("Debug")));
        app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "back".into())];
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
    }

    #[test]
    fn the_tab_is_kept_in_the_ini_and_an_unknown_one_opens_the_first() {
        let dir = std::env::temp_dir().join(format!("nvf-settings-tab-{}", std::process::id()));
        let path = dir.join("NVForever.ini");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "[Settings]\ngrass=0\n").unwrap();
        let mut store = SettingsTabStore { path: Some(path.clone()), tab: None, folding: None };
        store.keep("Graphics");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("grass=0") && text.contains("[UI]") && text.contains("SettingsTab=Graphics"), "{text}");
        // Read back at the next start.
        let mut app = App::new();
        app.insert_resource(crate::settings::SettingsFile(Some(path.clone()))).init_resource::<SettingsTabStore>();
        app.world_mut().run_system_cached(read_settings_tab).unwrap();
        assert_eq!(app.world().resource::<SettingsTabStore>().tab.as_deref(), Some("Graphics"));
        // No INI (an unattended run in the player's home): nothing read, nothing written.
        let mut none = SettingsTabStore::default();
        none.keep("Debug");
        assert_eq!(none.tab.as_deref(), Some("Debug"));
        let _ = std::fs::remove_dir_all(&dir);
        // The settings page opens on the kept tab; an unknown name on the first.
        let rows = [("difficulty", "Gameplay"), ("grade", "Display"), ("god-mode", "Debug")];
        for (kept, shown) in [("Graphics", "Graphics"), ("Nope", "Gameplay")] {
            let mut app = search_app(&rows, "", SettingsFocus::Rows);
            *app.world_mut().resource_mut::<Page>() = Page::Main;
            app.insert_resource(PauseView::default()).insert_resource(SettingsTabStore { path: None, tab: Some(kept.into()), folding: None });
            app.world_mut().resource_mut::<PauseAid>().actions = vec![(0.0, "settings".into())];
            app.update();
            assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Tab(shown), "{kept}");
        }
    }

    #[test]
    fn a_rail_line_under_the_pointer_is_boxed_unfilled_and_bright() {
        let mut app = settings_app(&[("difficulty", "Gameplay"), ("god-mode", "Debug")], Page::Settings { selected: None });
        app.world_mut().resource_mut::<PauseView>().rail_hover = Some(RailItem::Tab("Debug"));
        app.update();
        let world = app.world_mut();
        // The box is the line's child, hugging its words (the menu overhaul).
        let look = |world: &mut World, item| {
            let kids: Vec<Entity> = world.query::<(&PauseButton, &Children)>().iter(world).find(|(b, _)| **b == PauseButton::Rail(item)).map(|(_, c)| c.to_vec()).unwrap();
            // Its line (`crate::menu_shapes::LineBox`) in a frame with its glow.
            let below: Vec<Entity> = kids.iter().flat_map(|k| std::iter::once(*k).chain(world.get::<Children>(*k).map(|c| c.to_vec()).unwrap_or_default())).collect();
            let mut boxes = world.query_filtered::<(&BorderColor, &BackgroundColor), With<crate::menu_shapes::LineBox>>();
            below.iter().find_map(|e| boxes.get(world, *e).ok().map(|(l, f)| (l.top != Color::NONE, f.0 != Color::NONE))).unwrap_or((false, false))
        };
        assert_eq!(look(world, RailItem::Tab("Debug")), (true, false), "the line, not filled");
        assert_eq!(look(world, RailItem::Tab("Audio")), (false, false), "another tab: no box");
        let texts: Vec<(String, Color)> = world.query::<(&Text, &TextColor)>().iter(world).map(|(t, c)| (t.0.clone(), c.0)).collect();
        assert!(texts.contains(&("Debug".to_string(), color(Shade::Bright))), "{texts:?}");
        assert!(texts.contains(&("Audio".to_string(), color(Shade::Dim))));
        // The keys' line on the rail keeps its filled box.
        world.resource_mut::<PauseView>().focus = SettingsFocus::Rail(RailItem::Tab("Debug"));
        app.update();
        let world = app.world_mut();
        assert_eq!(look(world, RailItem::Tab("Debug")), (true, true));
    }

    #[test]
    fn the_pointer_coming_onto_a_rail_line_sounds_once() {
        use crate::ui_sounds::{UiEvent, UiSound};
        let mut app = search_app(&SEARCHED, "", SettingsFocus::Rows);
        app.world_mut().resource_mut::<PauseView>().scope = SettingsScope::Tab("Gameplay");
        app.world_mut().resource_mut::<PauseView>().search = SearchState::default();
        let e = app.world_mut().spawn((Button, PauseButton::Rail(RailItem::Tab("Debug")), PointerState::Hovered)).id();
        let mut reader = bevy::ecs::system::SystemState::<MessageReader<UiSound>>::new(app.world_mut());
        let mut focus_sounds = |app: &mut App| reader.get_mut(app.world_mut()).unwrap().read().filter(|s| s.event == UiEvent::Focus).count();
        app.update();
        assert_eq!(app.world().resource::<PauseView>().rail_hover, Some(RailItem::Tab("Debug")));
        assert_eq!(focus_sounds(&mut app), 1);
        // Still there (or drawn again under it): no sound again.
        app.update();
        assert_eq!(focus_sounds(&mut app), 0);
        // Off it: no hover; the tab shown is unchanged.
        *app.world_mut().get_mut::<PointerState>(e).unwrap() = PointerState::None;
        app.update();
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.rail_hover, view.scope), (None, SettingsScope::Tab("Gameplay")));
    }

    /// The Lobby entry stands between Co-op and Photo Mode, only while the Co-op switch is on.
    #[test]
    fn the_lobby_entry_stands_between_co_op_and_photo_mode_only_while_co_op_is_on() {
        let on = entries(false, false, false, true);
        let at = |e| on.iter().position(|x| *x == e).unwrap();
        assert_eq!(at(Entry::LobbySettings), at(Entry::Coop) + 1);
        assert_eq!(at(Entry::Photo), at(Entry::LobbySettings) + 1);
        assert_eq!(Entry::LobbySettings.label(), "Lobby");
        assert!(!entries(false, false, false, false).contains(&Entry::LobbySettings));
    }

    #[test]
    fn the_mods_entry_stands_before_quit_only_when_a_mod_added_one() {
        let labels = |mods| entries(mods, false, false, true).iter().map(|e| e.label()).collect::<Vec<_>>();
        assert_eq!(labels(false), ["Continue", "Save", "Load", "Co-op", "Lobby", "Photo Mode", "Settings", "Quit"]);
        assert_eq!(labels(true), ["Continue", "Save", "Load", "Co-op", "Lobby", "Photo Mode", "Settings", "Mods", "Quit"]);
        // The Co-op switch off: the column has nothing of co-op, and vanilla has no Help entry.
        let off: Vec<&str> = entries(false, false, false, false).iter().map(|e| e.label()).collect();
        assert_eq!(off, ["Continue", "Save", "Load", "Photo Mode", "Settings", "Quit"]);
        // Mod-installed Help overlay adds Help before Mods/Quit; Console tweak replaces Help.
        let with_help: Vec<&str> = entries(true, true, false, false).iter().map(|e| e.label()).collect();
        assert_eq!(with_help, ["Continue", "Save", "Load", "Photo Mode", "Settings", "Help", "Mods", "Quit"]);
        let help_replaced: Vec<&str> = entries(true, true, true, false).iter().map(|e| e.label()).collect();
        assert_eq!(help_replaced, ["Continue", "Save", "Load", "Photo Mode", "Settings", CONSOLE_LABEL, MODS_LABEL, "Quit"]);
        assert!(Page::Mods.opened_by("Mods"));
        assert!(!Page::Mods.opened_by("Settings"));
        assert_eq!(Page::Mods.settings_row(), None);
        assert!(mods_open(&Paused(true), &Page::Mods));
        assert!(!mods_open(&Paused(false), &Page::Mods));
        assert!(!mods_open(&Paused(true), &Page::Main));
    }

    #[test]
    fn a_page_is_closed_by_its_own_entry() {
        // The pause menu's labels and the main menu's ("Load Game").
        assert!(Page::Settings { selected: Some(RowId::Setting(3)) }.opened_by("Settings"));
        assert!(Page::Load { selected: 0 }.opened_by("Load"));
        assert!(Page::Load { selected: 0 }.opened_by("Load Game"));
        assert!(!Page::Load { selected: 0 }.opened_by("Settings"));
        assert!(!Page::Settings { selected: None }.opened_by("Load Game"));
        assert!(!Page::Main.opened_by("Settings"));
    }

    #[test]
    fn the_keys_go_round_the_rows() {
        assert_eq!(step_row(0, 1, 3), 1);
        assert_eq!(step_row(2, 1, 3), 0);
        assert_eq!(step_row(0, -1, 3), 2);
        assert_eq!(step_row(7, -1, 3), 1);
        assert_eq!(step_row(0, 1, 0), 0);
    }

    /// #2377: the Controls tab's own notes, on either device and while a control waits for its
    /// key, are within the notes' budget (`crate::settings::note_over_budget`), and a row
    /// standing for many names three of them.
    #[test]
    fn the_controls_notes_are_within_the_budget() {
        use crate::bindings::{InputDevice, GAME_CONTROLS};
        assert_eq!(crate::settings::note_over_budget(AUTOMATIC_INPUT_NOTE), None);
        for controller in [false, true] {
            for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
                let mut rows = vec![ControlRow::Device, ControlRow::AutomaticInput, ControlRow::Invert, ControlRow::Sensitivity(device), ControlRow::Vertical(device), ControlRow::AimPixelVelocity(device), ControlRow::AimSensitivity(device), ControlRow::Rumble];
                rows.extend(GAME_CONTROLS.iter().map(|(c, _, _)| ControlRow::Binding(*c, device)));
                for listening in [None, Some(GAME_CONTROLS[0].0)] {
                    let d = Drawn { device: ("", controller), listening, ..default() };
                    for c in &rows {
                        let note = row_note(&[], RowId::Control(*c), &d);
                        assert!(!note.is_empty(), "{c:?}");
                        assert_eq!(crate::settings::note_over_budget(&note), None, "{c:?} ({controller}): {note}");
                    }
                }
            }
        }
        let id = RowId::Control(ControlRow::Rumble);
        let names: Vec<String> = ["A", "B", "C", "D", "E"].map(String::from).to_vec();
        let d = Drawn { stand_ins: vec![(id, names)], ..default() };
        assert!(note_of(&[], id, &d).starts_with("Stands for: A, B, C and 2 more. "), "{}", note_of(&[], id, &d));
    }

    /// #2731: a row's note gives other words while its `set_note_now` function says something.
    #[test]
    fn a_note_now_stands_in_for_the_rows_own() {
        let row = Setting { key: "frames", group: "Graphics", label: "Frames", note: "The row's own note.", switches: "", get: |_| false, set: |_, _| {}, slider: None };
        let d = Drawn::default();
        assert_eq!(row_note(&[row], RowId::Setting(0), &d), "The row's own note.");
        let d = Drawn { notes: vec![Some("Words for now.".to_string())], ..default() };
        assert_eq!(row_note(&[row], RowId::Setting(0), &d), "Words for now.");
        let d = Drawn { notes: vec![None], ..default() };
        assert_eq!(row_note(&[row], RowId::Setting(0), &d), "The row's own note.");
        // Through the registry.
        let mut app = App::new();
        crate::settings::add_setting(&mut app, row);
        crate::settings::set_note_now(&mut app, "frames", |_| Some("Words for now.".to_string()));
        let settings = app.world().resource::<Settings>();
        assert_eq!(settings.note_now(app.world(), 0).as_deref(), Some("Words for now."));
        assert_eq!(settings.note_now(app.world(), 1), None, "no such row");
    }

    /// #2377: a note line wider than the page (a word longer than the line, which wrapping
    /// leaves whole) is cut to the page's width with the mark.
    #[test]
    fn a_note_wider_than_the_page_is_cut() {
        let font = Faces::plain().small.font;
        let width = 300.0;
        let note = format!("Short words then {} and more words after it.", "x".repeat(80));
        let lines = note_wrapped(&font, &note, width);
        assert!(lines.len() >= 2 && lines.iter().all(|l| l.width <= width), "{:?}", lines.iter().map(|l| l.width).collect::<Vec<_>>());
        assert!(lines.iter().any(|l| l.text().ends_with(CUT_MARK)));
        assert_eq!(note_wrapped(&font, "Two short words.", width).len(), 1);
    }

    /// #2377: text cut to fit is cut at its measured width, with the mark, never into
    /// nothing while the mark fits; text that fits is left whole.
    #[test]
    fn text_that_does_not_fit_is_cut_with_a_mark() {
        let chars = |t: &str| t.chars().count() as f32;
        assert_eq!(fit_text(chars, "Bloom", 5.0), "Bloom");
        assert_eq!(fit_text(chars, "Anisotropic", 6.0), "Ani...");
        assert_eq!(fit_text(chars, "ab cdef", 5.0), "ab...", "no space before the mark");
        assert_eq!(fit_text(chars, "Größenänderung", 7.0), "Größ...", "by characters, not bytes");
        assert_eq!(fit_text(chars, "Anisotropic", 3.0), "...");
        assert_eq!(fit_text(chars, "Anisotropic", 2.0), "");
        assert_eq!(fit_text(chars, "", 0.0), "");
        let wide = |t: &str| t.chars().map(|c| if c == 'W' { 3.0 } else { 1.0 }).sum::<f32>();
        assert_eq!(fit_text(wide, "WWWW", 7.0), "W...", "measured, not counted");
    }

    /// #2377: no text runs into its neighbour: at every view width and rail, for every kind
    /// of value and long words, the label ends LABEL_GAP before the value, the value stays in
    /// its row, words drawn stay in their room, a slider's meter and arrows keep their order;
    /// a row of the width before #2377 draws a usual value where it did.
    /// #7958: a column of the Advanced view gives its label the room its list box and meter
    /// give up, and a name too long for one line goes on two small ones before it is cut
    /// [design: owner 2026-12-14].
    #[test]
    fn advanced_columns_keep_the_names_whole() {
        let (lb, cols) = ListBox::columns(VIEW_W / COLUMNS_SCALE, PAUSE_COLUMN_W, ADVANCED_COLUMNS);
        let column = lb.column(0, cols);
        let x = column.row();
        assert!(column.width < ROW_BASE && x.narrow() > 0.0, "{column:?}");
        for kind in [ValueKind::Centred(40.0), ValueKind::Slider(40.0), ValueKind::List(80.0)] {
            let before = column.width - (ROW_BASE - LIST_LEFT) - 10.0 - LABEL_GAP;
            assert!((row_parts(x, kind).label_room() - (before + x.narrow())).abs() < 0.01, "{kind:?}: the label gains what the value gives up");
        }
        assert!(x.meter_width() > METER_MIN && x.list_width() >= LIST_WIDTH - VALUE_NARROW_MAX, "{x:?}");
        // A row as wide as before #2377 or wider keeps its value part as it was.
        assert_eq!(RowX(ROW_BASE).narrow(), 0.0);
        assert_eq!(RowX(1036.0).list_width(), LIST_WIDTH);
        let f = Faces::plain();
        let room = row_parts(x, ValueKind::List(80.0)).label_room();
        assert_eq!(label_fit(&f, "Grass", room), LabelFit::One("Grass".into()));
        let long = "Pip-Boy Glance Size, First Person";
        assert!(f.entry.font.width(long) > room, "a name too long for one line");
        let fit = label_fit(&f, long, room);
        assert!(matches!(fit, LabelFit::Two(..)) && fit.whole(long), "{fit:?} in {room}");
        if let LabelFit::Two(a, b) = &fit {
            assert_eq!(format!("{a} {b}"), long);
            assert!(f.small.font.width(a) <= room + 0.01 && f.small.font.width(b) <= room + 0.01);
        }
        let endless = "An extremely long translated label that cannot fit in any settings row at all, not even on two lines of the small face";
        let fit = label_fit(&f, endless, room);
        assert!(!fit.whole(endless), "{fit:?}");
        if let LabelFit::Two(a, b) = &fit {
            assert!(b.ends_with(CUT_MARK) && f.small.font.width(a) <= room + 0.01 && f.small.font.width(b) <= room + 0.01, "{fit:?}");
        }
    }

    #[test]
    fn a_rows_label_and_value_never_overlap() {
        let font = Faces::plain().entry.font;
        let width = |t: &str| font.width(t);
        let long = "An extremely long translated label that cannot fit in any settings row at all";
        let values = ["ON", "Off (upscaling active)", "Controlled by another setting entirely, with more words", "Performance", "Ultra Performance mode at a very long name", "50%", "Right Bracket, Middle Mouse", "Left Shift, Right Bracket, Middle Mouse, Mouse Wheel Down"];
        // The single list's rows and the Advanced view's columns (#7958).
        let boxes = VIEW_WIDTHS.into_iter().flat_map(|view_w| {
            let (cols_lb, cols) = ListBox::columns(view_w / COLUMNS_SCALE, PAUSE_COLUMN_W, ADVANCED_COLUMNS);
            [(view_w, SUB_WIDTH, ListBox::of(view_w, SUB_WIDTH)), (view_w, 220.0, ListBox::of(view_w, 220.0)), (view_w, 0.0, cols_lb.column(0, cols))]
        });
        for (view_w, tabs_w, lb) in boxes {
            {
                let x = lb.row();
                for value in values {
                    let vw = width(value);
                    for kind in [ValueKind::Centred(vw), ValueKind::Slider(vw), ValueKind::List(vw), ValueKind::Binding(vw)] {
                        let p = row_parts(x, kind);
                        let at = format!("{view_w}/{tabs_w} {kind:?} {value:?}");
                        assert!(p.label_room() >= LABEL_MIN.min(x.value_left() - 10.0 - LABEL_GAP) - 0.01, "{at}: label room {}", p.label_room());
                        assert!(p.label.1 + LABEL_GAP <= p.value.0 + 0.01, "{at}: label to {}, value from {}", p.label.1, p.value.0);
                        assert!(p.value.1 <= lb.width + 0.01 && p.text.0 >= p.value.0 - 0.01 && p.text.1 <= p.value.1 + 0.01, "{at}: {p:?}");
                        let (l, v) = fit_row(width, &p, long, value);
                        assert!(width(&l) <= p.label_room() + 0.01 && p.label.0 + width(&l) + LABEL_GAP <= p.value.0 + 0.01, "{at}: label {l:?}");
                        let tx = p.text_x(width(&v));
                        assert!(width(&v) <= p.text_room() + 0.01 && tx >= p.text.0 - 0.01 && tx + width(&v) <= p.text.1 + 0.01 && tx + width(&v) <= lb.width, "{at}: value {v:?} at {tx}");
                        if let ValueKind::Slider(_) = kind {
                            let (ml, mw) = p.meter;
                            // ◀ meter ▶, then the number (the owner's third test).
                            assert!(p.value.0 + METER_ARROW.x <= ml && ml + mw <= p.right_arrow && p.right_arrow + METER_ARROW.x <= p.text.0 && p.text.1 <= p.value.1 && mw >= METER_MIN, "{at}: {p:?}");
                        }
                    }
                }
            }
        }
        // A row 820 wide, as before #2377: usual values where they were.
        let x = RowX(ROW_BASE);
        assert_eq!(row_parts(x, ValueKind::Centred(34.0)).text_x(34.0), VALUE_AT - 17.0);
        let p = row_parts(x, ValueKind::Slider(51.0));
        assert_eq!((p.text_x(51.0), p.right_arrow, p.meter), (LIST_LEFT + LIST_WIDTH - VALUE_PAD - 51.0, METER_ARROWS[1], (METER_LEFT, METER_WIDTH)), "the number right-aligned at the cell's end, after the right arrow");
        assert_eq!(METER_ARROWS[1], METER_LEFT + METER_WIDTH + METER_GAP, "the right arrow just after the meter");
        assert!(p.text.0 >= METER_ARROWS[1] + METER_ARROW.x + READOUT_GAP - 0.01 && READOUT_W >= 96.0);
        // The value cell: a list's words, a switch's state and a binding share one centre;
        // a slider's number ends where the list's words may.
        assert_eq!(row_parts(x, ValueKind::List(100.0)).centre, row_parts(x, ValueKind::Centred(100.0)).centre);
        assert_eq!(p.text.1, LIST_LEFT + LIST_WIDTH - VALUE_PAD);
        assert_eq!(row_parts(x, ValueKind::List(100.0)).text_x(100.0), LIST_LEFT + (LIST_WIDTH - 30.0 - 100.0) / 2.0);
        assert_eq!(row_parts(x, ValueKind::Binding(60.0)).text.0, VALUE_AT - 30.0);
        assert_eq!(row_parts(x, ValueKind::Centred(34.0)).label, (10.0, LIST_LEFT - LABEL_GAP));
        // Wide words: a slider's meter gives room ("Performance" at 17 units a letter), a
        // reason takes room from the label, both within their row.
        let p = row_parts(x, ValueKind::Slider(187.0));
        assert!(p.meter.1 < METER_WIDTH && p.text_room() >= 187.0, "{p:?}");
        let p = row_parts(x, ValueKind::Centred(500.0));
        assert!(p.value.0 < LIST_LEFT && p.label_room() >= LABEL_MIN && p.text_room() >= 500.0, "{p:?}");
    }

    #[test]
    fn the_window_moves_only_as_far_as_keeps_the_choice_in_view() {
        // A list of rows without headings (the Controls tab's): as before #1953.
        let e: Vec<ViewEntry> = (0..20).map(|i| ViewEntry::Row(RowId::Setting(i))).collect();
        for lines in [9, window_lines()] {
            let follow = |first, sel| crate::settings_view::follow(&e, first, Some(sel), lines);
            // Down past the window's foot: it moves one row; back up inside it: it stays.
            assert_eq!(follow(0, lines - 1), 0);
            assert_eq!(follow(0, lines), 1);
            assert_eq!(follow(1, 5), 1);
            assert_eq!(follow(5, 2), 2);
            // Never past the last full window, nor anywhere when all rows fit.
            assert_eq!(follow(15, 19), 20 - lines);
            assert_eq!(crate::settings_view::follow(&e[..6], 3, Some(2), lines), 0);
        }
    }

    #[test]
    fn the_scroll_bar_shows_only_when_rows_are_hidden_and_its_marker_follows_the_list() {
        for lines in [9, window_lines()] {
            let w = settings_window(lines);
            assert_eq!(w.marker(lines, 0), None);
            assert_eq!(w.marker(4, 0), None);
            let (top, h) = w.marker(30, 0).unwrap();
            assert_eq!(top, 0.0);
            assert!((h - w.track() * lines as f32 / 30.0).abs() < 1e-3);
            let last = 30 - lines;
            let (end, _) = w.marker(30, last).unwrap();
            assert!((end + h - w.track()).abs() < 1e-3);
            // A press at the track's ends scrolls to the list's ends, its middle halfway.
            assert_eq!(w.first_at(30, 0.0), 0);
            assert_eq!(w.first_at(30, 1.0), last);
            assert_eq!(w.first_at(30, 0.5), (last as f32 / 2.0).round() as usize);
            assert_eq!(w.first_at(5, 0.7), 0);
        }
        // A window of a line or two: the track is shorter than the marker's least height
        // (or none); the marker fills it and a press still picks a place in the list.
        for lines in [1, 2] {
            let w = settings_window(lines);
            let (top, h) = w.marker(30, 10).unwrap();
            assert!(h > 0.0 && top >= 0.0 && top + h <= w.track() + 1e-3, "{lines}: {top} {h} in {}", w.track());
            if lines == 1 {
                assert!(top == 0.0 && (h - w.track()).abs() < 1e-3, "one line: a 20-unit track, the marker fills it");
            }
            assert_eq!(w.first_at(30, 0.0), 0);
            assert_eq!(w.first_at(30, 1.0), 30 - lines);
            assert!(w.first_at(30, 0.5) <= 30 - lines);
        }
        assert_eq!(settings_window(0).shown, 1, "never a window of no lines");
        // The load page's bar shows past eight saves and reaches the last eight.
        assert_eq!(LOAD_WINDOW.marker(8, 0), None);
        assert!(LOAD_WINDOW.marker(21, 0).is_some());
        assert_eq!(LOAD_WINDOW.first_at(21, 1.0), 13);
    }

    #[test]
    fn the_pointer_takes_only_rows_in_the_window() {
        // Rows 5-12 shown: a row drawn before the window moved (4 or 13) is not taken.
        assert!(LOAD_WINDOW.holds(5, 5) && LOAD_WINDOW.holds(5, 12));
        assert!(!LOAD_WINDOW.holds(5, 4) && !LOAD_WINDOW.holds(5, 13));
        let w = settings_window(window_lines());
        assert!(w.holds(0, w.shown - 1) && !w.holds(0, w.shown));
    }

    #[test]
    fn a_new_save_takes_the_next_number() {
        assert_eq!(next_save_name([]), "Save 1");
        assert_eq!(next_save_name(["quicksave", "Save 2", "Save 10", "Save x", "autosave"]), "Save 11");
    }

    #[test]
    fn import_panel_shows_empty_state_and_error_with_browse_available() {
        let mut app = App::new();
        app.init_resource::<crate::pad::PadGlyphs>();
        let mut list = LoadList::default();
        list.import.originals = Some(Vec::new());
        list.import.status = Some(fos_import::Status::Failed);
        app.insert_resource(list);
        let drawn = Drawn { page: Page::Load { selected: 0 }, view_w: VIEW_W as u32, ..default() };
        app.world_mut().run_system_cached_with(|In(d): In<Drawn>, mut commands: Commands, list: Res<LoadList>, glyphs: Res<crate::pad::PadGlyphs>| {
            spawn_page(&mut commands, &d, &PauseLook::plain(), &[], &list, &glyphs);
        }, drawn).unwrap();
        let world = app.world_mut();
        let mut buttons = world.query::<&PauseButton>();
        assert!(buttons.iter(world).any(|b| *b == PauseButton::BrowseImport));
        let mut labels = world.query::<&Text>();
        let labels: Vec<&str> = labels.iter(world).map(|text| text.0.as_str()).collect();
        assert!(labels.contains(&"No original saves found. You can browse for a save file."));
        assert!(labels.contains(&"Could not import the save. See the log for details."));
    }

    #[test]
    fn load_import_status_wraps_left_of_delete_and_hides_during_confirmation() {
        for delete_ask in [None, Some(0)] {
            let mut app = App::new();
            app.init_resource::<crate::pad::PadGlyphs>();
            let mut list = LoadList::default();
            list.saves.push(("Save 1.nvfsave".into(), SaveHeader::new(SaveKind::Manual)));
            list.import.status = Some(fos_import::Status::Failed);
            app.insert_resource(list);
            let drawn = Drawn { page: Page::Load { selected: 0 }, delete_ask, view_w: VIEW_W as u32, ..default() };
            app.world_mut().run_system_cached_with(|In(d): In<Drawn>, mut commands: Commands, list: Res<LoadList>, glyphs: Res<crate::pad::PadGlyphs>| {
                spawn_page(&mut commands, &d, &PauseLook::plain(), &[], &list, &glyphs);
            }, drawn).unwrap();

            let world = app.world_mut();
            let mut text = world.query::<(&Text, &ChildOf)>();
            let status_line = text.iter(world).find(|(text, _)| text.0.starts_with("Could not import the save."));
            if delete_ask.is_some() {
                assert!(status_line.is_none());
                assert!(text.iter(world).any(|(text, _)| text.0 == "Delete this save?"));
                assert!(text.iter(world).any(|(text, _)| text.0 == "No picture"));
                continue;
            }

            let (_, line_parent) = status_line.expect("visible import status");
            let frame_entity = world.get::<ChildOf>(line_parent.parent()).unwrap().parent();
            let mut buttons = world.query::<(&PauseButton, &ChildOf)>();
            let (_, delete_parent) = buttons.iter(world).find(|(button, _)| **button == PauseButton::Delete).unwrap();
            let delete = world.get::<Node>(delete_parent.parent()).unwrap();
            let frame = world.get::<Node>(frame_entity).unwrap();
            assert_eq!(frame.top, u(85.0));
            assert_eq!(frame.width, u(THUMB_DRAWN.x));
            assert_eq!(frame.height, u(THUMB_DRAWN.y));
            let (Val::Vh(status_right), Val::Vh(delete_right), Val::Vh(delete_width)) = (frame.right, delete.right, delete.width) else {
                panic!("expected viewport-relative Load Game layout");
            };
            assert!(status_right > delete_right + delete_width);

            let by_line = world.get::<Children>(frame_entity).unwrap();
            let lines: Vec<_> = by_line[..].iter().map(|&row| {
                let child = world.get::<Children>(row).unwrap()[0];
                world.get::<Text>(child).unwrap().0.as_str()
            }).collect();
            assert!(lines.len() > 1);
            assert_eq!(lines.join(" "), "Could not import the save. See the log for details.");
            let face = Faces::plain().small;
            assert!(lines.iter().all(|line| face.font.width(line) <= THUMB_DRAWN.x - 20.0));
        }
    }

    #[test]
    fn the_load_page_says_times_plainly() {
        assert_eq!(play_time(59.0), "0 min");
        assert_eq!(play_time(3.0 * 3600.0 + 7.0 * 60.0), "3 h 07 min");
        assert_eq!(saved_ago(1000, 1030), "just now");
        assert_eq!(saved_ago(1000, 1000 + 5 * 60), "5 min ago");
        assert_eq!(saved_ago(1000, 1000 + 2 * 86400), "2 days ago");
        assert_eq!(saved_ago(2000, 1000), "just now");
    }

    #[test]
    fn the_load_page_lists_the_saves_and_shows_the_chosen_one() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>().init_resource::<crate::pad::PadGlyphs>();
        let mut list = LoadList::default();
        for (name, t) in [("Save 2", 20), ("autosave", 10)] {
            let mut h = SaveHeader::new(if name == "autosave" { SaveKind::Auto } else { SaveKind::Manual });
            h.saved_unix = t;
            h.player_name = "Courier".into();
            h.location = "Goodsprings".into();
            list.saves.push((PathBuf::from(format!("{name}.nvfsave")), h));
        }
        app.insert_resource(list);
        let drawn = Drawn { page: Page::Load { selected: 1 }, column: entries(false, false, false, false).iter().map(|e| (std::borrow::Cow::Borrowed(e.label()), true)).collect(), device: ("Keyboard and Mouse", false), rumble: true, sensitivity: 1.0, view_w: VIEW_W as u32, ..default() };
        app.world_mut().run_system_cached_with(|In(d): In<Drawn>, mut commands: Commands, list: Res<LoadList>, glyphs: Res<crate::pad::PadGlyphs>| spawn_page(&mut commands, &d, &PauseLook::plain(), &[], &list, &glyphs), drawn).unwrap();
        let world = app.world_mut();
        let mut rows = world.query::<(&PauseButton, &Boxed)>();
        let rows: Vec<(PauseButton, bool)> = rows.iter(world).filter(|(b, _)| matches!(b, PauseButton::LoadRow(_))).map(|(b, c)| (*b, c.0)).collect();
        assert_eq!(rows.len(), 2);
        // The chosen row has the box round it, and only it.
        assert!(rows.contains(&(PauseButton::LoadRow(1), true)) && rows.contains(&(PauseButton::LoadRow(0), false)));
        // Load is lit in the column, the others dimmed.
        let mut texts = world.query::<(&Text, &TextColor)>();
        let all: Vec<(String, Color)> = texts.iter(world).map(|(t, c)| (t.0.clone(), c.0)).collect();
        assert!(all.contains(&("Load".to_string(), color(Shade::Bright))) && all.contains(&("Save".to_string(), color(Shade::Dim))), "{all:?}");
        let mut details = world.query_filtered::<&Text, With<DetailLine>>();
        let details: Vec<String> = details.iter(world).map(|t| t.0.clone()).collect();
        assert!(details.iter().any(|t| t == "Courier, level 1"), "{details:?}");
        // The stand-in font keeps the spaces between words (#2298).
        assert!(all.iter().any(|t| t.0 == "No picture"), "{all:?}");
    }

    #[test]
    fn load_menu_surfaces_missing_and_older_code_mods_before_loading() {
        use crate::codemods::tests::{fixture, open_dev};

        let dir = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(dir.path());
        let (_, launch) = open_dev(&home, &fixture("", "", ""));
        let mut app = settings_app(&[], Page::Load { selected: 0 });
        app.init_resource::<Settings>();
        app.insert_resource(launch);
        let mut header = SaveHeader::new(SaveKind::Manual);
        header.codemods = vec![("absent".into(), "1.2.0".into()), ("hello".into(), "0.2.0".into())];
        app.world_mut().resource_mut::<LoadList>().saves.extend([
            (PathBuf::from("with-mods.nvfsave"), header),
            (PathBuf::from("old-save.nvfsave"), SaveHeader::new(SaveKind::Manual)),
        ]);
        app.update();

        let world = app.world_mut();
        let drawn = world.resource::<PauseView>().drawn.as_ref().unwrap();
        assert_eq!(drawn.load_codemod_warnings, [
            "codemod[absent]: save used 1.2.0, but the mod is missing or inactive",
            "codemod[hello]: save used 0.2.0, but loaded version 0.1.0 is older",
        ]);
        let mut texts = world.query::<&Text>();
        let text = texts.iter(world).map(|text| text.0.as_str()).collect::<Vec<_>>().join(" ");
        assert!(text.contains("Code mod warnings"));
        assert!(text.contains("codemod[absent]") && text.contains("codemod[hello]"), "{text}");

        *world.resource_mut::<Page>() = Page::Load { selected: 1 };
        app.update();
        assert!(app.world().resource::<PauseView>().drawn.as_ref().unwrap().load_codemod_warnings.is_empty());
    }

    #[derive(Resource, Default)]
    struct Lamp(bool);

    #[test]
    fn the_settings_page_shows_each_switch_as_the_game_has_it() {
        let mut app = App::new();
        app.init_resource::<Lamp>().init_resource::<Paused>().insert_resource(Page::Settings { selected: Some(RowId::Setting(0)) });
        add_setting(&mut app, Setting { key: "lamp", group: "Test", label: "Lamp", note: "A lamp.", switches: "", get: |w| w.resource::<Lamp>().0, set: |w, on| w.resource_mut::<Lamp>().0 = on, slider: None });
        app.init_resource::<PauseView>().init_resource::<LoadList>().init_resource::<PauseStatus>().init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.add_systems(Update, draw);
        let state = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let mut q = world.query::<(&SwitchState, &Text)>();
            q.single(world).unwrap().1 .0.clone()
        };
        assert_eq!(state(&mut app), "Off");
        crate::settings::flip(app.world_mut(), 0);
        assert_eq!(state(&mut app), "On");
        // Defaults go back to the state the page was first shown with.
        assert_eq!(app.world().resource::<PauseView>().defaults, Some(vec![0.0]));
        let world = app.world_mut();
        let mut note = world.query_filtered::<&Text, With<SwitchNote>>();
        assert_eq!(note.single(world).unwrap().0, "A lamp.");
    }

    #[derive(Resource)]
    struct Reach(f32);

    #[test]
    fn a_disabled_slider_shows_its_reason_without_controls_and_restores_its_saved_value() {
        let mut app = App::new();
        app.insert_resource(Reach(0.5)).insert_resource(Lamp(true)).init_resource::<Paused>().insert_resource(Page::Settings { selected: Some(RowId::Setting(0)) });
        let slider = crate::settings::Slider { get: |w| w.resource::<Reach>().0, set: |w, v| w.resource_mut::<Reach>().0 = v, min: 0.1, step: 0.05, shown: None };
        add_setting(&mut app, Setting::slider("reach", "Test", "Reach", "How far.", slider));
        crate::settings::set_disabled_status(&mut app, "reach", |w| w.resource::<Lamp>().0.then_some("Off (FSR active)"));
        app.init_resource::<PauseView>().init_resource::<LoadList>().init_resource::<PauseStatus>().init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.add_systems(Update, draw);
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<(&SwitchState, &Text)>().single(world).unwrap().1.0, "Off (FSR active)");
        let buttons: Vec<PauseButton> = world.query::<&PauseButton>().iter(world).copied().collect();
        assert!(!buttons.iter().any(|b| matches!(b, PauseButton::Meter(RowId::Setting(0)) | PauseButton::SliderStep(RowId::Setting(0), _))), "disabled sliders have no clickable adjustment controls");
        assert!(view_disabled(world.resource::<PauseView>(), 0));
        assert!(crate::settings::step_slider(world, 0, 1).is_none());
        assert_eq!(world.resource::<Reach>().0, 0.5);

        world.resource_mut::<Lamp>().0 = false;
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<(&SwitchState, &Text)>().single(world).unwrap().1.0, "50%");
        assert!(!view_disabled(world.resource::<PauseView>(), 0));
        assert!(world.query::<&PauseButton>().iter(world).any(|b| *b == PauseButton::Meter(RowId::Setting(0))));
        assert_eq!(crate::settings::step_slider(world, 0, 1), Some(0.55));
    }

    #[test]
    fn a_slider_row_shows_its_value_as_a_meter_and_a_percentage() {
        let mut app = App::new();
        app.insert_resource(Reach(0.5)).init_resource::<Paused>().insert_resource(Page::Settings { selected: Some(RowId::Setting(0)) });
        let slider = crate::settings::Slider { get: |w| w.resource::<Reach>().0, set: |w, v| w.resource_mut::<Reach>().0 = v, min: 0.1, step: 0.05, shown: None };
        add_setting(&mut app, Setting::slider("reach", "Test", "Reach", "How far.", slider));
        app.init_resource::<PauseView>().init_resource::<LoadList>().init_resource::<PauseStatus>().init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.add_systems(Update, draw);
        let shown = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let mut q = world.query::<(&SwitchState, &Text)>();
            let value = q.single(world).unwrap().1 .0.clone();
            let mut b = world.query::<&PauseButton>();
            let buttons: Vec<PauseButton> = b.iter(world).copied().collect();
            let r = RowId::Setting(0);
            assert!(buttons.contains(&PauseButton::Meter(r)) && buttons.contains(&PauseButton::SliderStep(r, -1)) && buttons.contains(&PauseButton::SliderStep(r, 1)), "{buttons:?}");
            value
        };
        assert_eq!(shown(&mut app), "50%");
        crate::settings::step_slider(app.world_mut(), 0, -2);
        assert_eq!(shown(&mut app), "40%");
        assert_eq!(app.world().resource::<PauseView>().defaults, Some(vec![0.5]));
        assert_eq!(meter_ticks(1.0, METER_WIDTH), 33);
        assert_eq!(meter_ticks(0.5, METER_WIDTH), 17);
        assert_eq!(meter_ticks(0.0, METER_WIDTH), 0);
    }

    /// The owner's third test (2026-11-15): a chosen row's border moved its children 2 units.
    /// The highlight box is drawn under the children of a node that is on, taking no room;
    /// a node that is off gets nothing.
    #[test]
    fn the_highlight_box_goes_under_the_children_and_moves_nothing() {
        let mut app = App::new();
        app.add_observer(draw_boxed);
        let world = app.world_mut();
        let on = world.spawn(boxed(at(0.0, 0.0, 100.0, 52.0), true)).with_children(|c| {
            c.spawn(at(10.0, 0.0, 50.0, 52.0));
        }).id();
        let off = world.spawn(boxed(at(0.0, 60.0, 100.0, 52.0), false)).with_children(|c| {
            c.spawn(at(10.0, 0.0, 50.0, 52.0));
        }).id();
        app.update();
        let world = app.world();
        let kids = world.get::<Children>(on).unwrap().to_vec();
        assert_eq!(kids.len(), 2, "the frame and the row's own child");
        let frame = world.get::<Children>(kids[0]).unwrap();
        assert!(frame.iter().any(|e| world.get::<crate::menu_shapes::LineBox>(e).is_some()), "the box first, under the child");
        assert!(frame.iter().filter(|e| world.get::<crate::menu_shapes::GlowRing>(*e).is_some()).count() >= 2, "with its glow");
        assert_eq!(world.get::<Node>(on).unwrap().border, UiRect::default(), "no border: the children keep their places");
        assert_eq!(world.get::<Children>(off).unwrap().len(), 1);
    }

    /// The owner's second test (2026-11-15): "100%" was cut to "10..." in the sharp letters.
    /// In them a slider's number fits its lane with room to spare, a list's longest usual
    /// words their box, and the cut never takes words exactly as wide as their room.
    #[test]
    fn the_sharp_letters_fit_the_value_cell() {
        let m = crate::vector_font::metrics().expect("the menus' font reads");
        let faces = Faces::plain().sharp(m, Handle::default());
        let width = |t: &str| faces.entry.font.width(t);
        for words in ["100%", "200%", "1000%", "Unlimited"] {
            assert!(width(words) <= READOUT_W * 0.9 || words == "Unlimited", "{words}: {}", width(words));
            let p = row_parts(RowX(ROW_BASE), ValueKind::Slider(width(words)));
            assert_eq!(fit_text(width, words, p.text_room()), words);
        }
        for words in ["Performance", "Ultra Performance", "Very High", "Borderless"] {
            let p = row_parts(RowX(ROW_BASE), ValueKind::List(width(words)));
            assert_eq!(fit_text(width, words, p.text_room()), words, "{words}");
        }
        assert_eq!(fit_text(|_| 80.0, "exact", 80.0 - 1e-4), "exact");
        // The titles bold, the rows regular, the small print smaller.
        let (e, t, s) = (faces.entry.vector.unwrap(), faces.title.vector.unwrap(), faces.small.vector.unwrap());
        assert_eq!((e.weight, t.weight, s.weight), (crate::vector_font::REGULAR, crate::vector_font::BOLD, crate::vector_font::REGULAR));
        assert!(s.em < e.em && e.em == t.em);
    }

    #[test]
    fn the_controls_tab_shows_each_key_and_waits_for_a_new_one() {
        use crate::bindings::{Bindings, Control, Input, InputDevice};
        let control = |c| RowId::Control(c);
        let jump = control(ControlRow::Binding(Control::Jump, InputDevice::KeyboardMouse));
        let mut app = App::new();
        app.init_resource::<Paused>().init_resource::<Settings>().init_resource::<Bindings>().init_resource::<Listening>().insert_resource(Page::Settings { selected: Some(jump) });
        app.init_resource::<PauseView>().init_resource::<LoadList>().init_resource::<PauseStatus>().init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.add_systems(Update, draw);
        // The value drawn on the row that is `which`, choosing it first.
        let value_of = |app: &mut App, which: fn(&RowId) -> bool| {
            app.update();
            let world = app.world_mut();
            let mut q = world.query::<(&SwitchState, &Text)>();
            q.iter(world).find(|(s, _)| which(&s.0)).map(|(_, t)| t.0.clone())
        };
        let is_jump = |r: &RowId| matches!(r, RowId::Control(ControlRow::Binding(Control::Jump, _)));
        assert_eq!(value_of(&mut app, is_jump).as_deref(), Some("Space"));
        assert_eq!(app.world().resource::<PauseView>().scope, SettingsScope::Tab(CONTROLS_TAB));
        crate::bindings::rebind(app.world_mut(), Control::Jump, Input::Key(KeyCode::KeyJ));
        assert_eq!(value_of(&mut app, is_jump).as_deref(), Some("J"));
        app.world_mut().resource_mut::<Listening>().0 = Some((Control::Jump, InputDevice::KeyboardMouse));
        assert_eq!(value_of(&mut app, is_jump).as_deref(), Some(WAITING));
        app.world_mut().resource_mut::<Listening>().0 = None;
        assert!(Page::Settings { selected: Some(jump) }.opened_by("Settings"));
        // With a controller the rows show its buttons: Jump is Y (see `crate::pad`);
        // the choice moves to the control's controller row.
        crate::bindings::set_device(app.world_mut(), InputDevice::Controller);
        assert_eq!(value_of(&mut app, is_jump).as_deref(), Some("Y"));
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(control(ControlRow::Binding(Control::Jump, InputDevice::Controller))) });
        let choose_row = |app: &mut App, c: ControlRow| *app.world_mut().resource_mut::<Page>() = Page::Settings { selected: Some(RowId::Control(c)) };
        choose_row(&mut app, ControlRow::AutomaticInput);
        assert_eq!(value_of(&mut app, |r| *r == RowId::Control(ControlRow::AutomaticInput)).as_deref(), Some("On"));
        crate::bindings::set_automatic_input_switching(app.world_mut(), false);
        assert_eq!(value_of(&mut app, |r| *r == RowId::Control(ControlRow::AutomaticInput)).as_deref(), Some("Off"));
        choose_row(&mut app, ControlRow::Device);
        assert_eq!(value_of(&mut app, |r| *r == RowId::Control(ControlRow::Device)).as_deref(), Some("Controller"));
        // With a controller Rumble comes after the sensitivity, on by default.
        let is_rumble = |r: &RowId| *r == RowId::Control(ControlRow::Rumble);
        choose_row(&mut app, ControlRow::Rumble);
        assert_eq!(value_of(&mut app, is_rumble).as_deref(), Some("On"));
        crate::bindings::set_rumble(app.world_mut(), false);
        assert_eq!(value_of(&mut app, is_rumble).as_deref(), Some("Off"));
        crate::bindings::set_device(app.world_mut(), InputDevice::KeyboardMouse);
        assert_eq!(value_of(&mut app, is_rumble), None, "no Rumble row with keyboard and mouse");
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(control(ControlRow::Device)) }, "its choice goes to the Input Device row");
        // Mouse Sensitivity, the game's at first, kept apart from the stick's.
        let is_sensitivity = |r: &RowId| matches!(r, RowId::Control(ControlRow::Sensitivity(_)));
        choose_row(&mut app, ControlRow::Sensitivity(InputDevice::KeyboardMouse));
        assert_eq!(value_of(&mut app, is_sensitivity).as_deref(), Some("100%"));
        crate::bindings::set_sensitivity(app.world_mut(), 1.5);
        assert_eq!(value_of(&mut app, is_sensitivity).as_deref(), Some("150%"));
        crate::bindings::set_device(app.world_mut(), InputDevice::Controller);
        assert_eq!(value_of(&mut app, is_sensitivity).as_deref(), Some("100%"), "the stick's own");
        crate::bindings::set_sensitivity(app.world_mut(), 0.5);
        assert_eq!(value_of(&mut app, is_sensitivity).as_deref(), Some("50%"));
        crate::bindings::set_device(app.world_mut(), InputDevice::KeyboardMouse);
        assert_eq!(value_of(&mut app, is_sensitivity).as_deref(), Some("150%"), "the mouse's kept");
        let mouse = control(ControlRow::Sensitivity(InputDevice::KeyboardMouse));
        let buttons: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(buttons.contains(&PauseButton::Meter(mouse)) && buttons.contains(&PauseButton::SliderStep(mouse, 1)), "a meter with arrows: {buttons:?}");
        // Aim Sensitivity, the unzoomed look's at first, a meter too, each device's own.
        let is_aim = |r: &RowId| matches!(r, RowId::Control(ControlRow::AimSensitivity(_)));
        choose_row(&mut app, ControlRow::AimSensitivity(InputDevice::KeyboardMouse));
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some("100%"));
        crate::bindings::set_aim_sensitivity(app.world_mut(), 0.5);
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some("50%"));
        let aim = control(ControlRow::AimSensitivity(InputDevice::KeyboardMouse));
        let buttons: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(buttons.contains(&PauseButton::Meter(aim)) && buttons.contains(&PauseButton::SliderStep(aim, -1)), "a meter with arrows: {buttons:?}");
        crate::bindings::set_device(app.world_mut(), InputDevice::Controller);
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some("100%"), "the stick's own");
        crate::bindings::set_device(app.world_mut(), InputDevice::KeyboardMouse);
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some("50%"), "the mouse's kept");
        // Match Hip-Fire Speed switch: toggles on, disables Aim Sensitivity slider, kept per device.
        let is_pvm = |r: &RowId| matches!(r, RowId::Control(ControlRow::AimPixelVelocity(_)));
        choose_row(&mut app, ControlRow::AimPixelVelocity(InputDevice::KeyboardMouse));
        assert_eq!(value_of(&mut app, is_pvm).as_deref(), Some("Off"));
        crate::bindings::set_aim_pixel_velocity(app.world_mut(), true);
        assert_eq!(value_of(&mut app, is_pvm).as_deref(), Some("On"));
        // Aim Sensitivity row is greyed, exposes the reason, and removes clickable slider controls.
        choose_row(&mut app, ControlRow::AimSensitivity(InputDevice::KeyboardMouse));
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some(AIM_PIXEL_VELOCITY_GREYED));
        let buttons: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(!buttons.iter().any(|b| matches!(b, PauseButton::Meter(r) | PauseButton::SliderStep(r, _) if *r == aim)));
        let drawn = app.world().resource::<PauseView>().drawn.clone().unwrap();
        assert!(note_of(&[], aim, &drawn).contains(AIM_PIXEL_VELOCITY_GREYED));
        let pvm_pos = drawn.entries.iter().position(|e| matches!(e, ViewEntry::Row(r) if is_pvm(r))).unwrap();
        let aim_pos = drawn.entries.iter().position(|e| matches!(e, ViewEntry::Row(r) if is_aim(r))).unwrap();
        assert_eq!(pvm_pos + 1, aim_pos, "Pixel Velocity Match sits directly above Aim Sensitivity");
        // Controller keeps its own Pixel Velocity Match state and slider remains active.
        crate::bindings::set_device(app.world_mut(), InputDevice::Controller);
        assert_eq!(value_of(&mut app, is_pvm).as_deref(), Some("Off"));
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some("100%"));
        // Turning Pixel Velocity Match back off restores the Aim Sensitivity slider and its 50% value.
        crate::bindings::set_device(app.world_mut(), InputDevice::KeyboardMouse);
        crate::bindings::set_aim_pixel_velocity(app.world_mut(), false);
        assert_eq!(value_of(&mut app, is_aim).as_deref(), Some("50%"));
        let buttons: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(buttons.contains(&PauseButton::Meter(aim)) && buttons.contains(&PauseButton::SliderStep(aim, 1)));
        let is_invert = |r: &RowId| *r == RowId::Control(ControlRow::Invert);
        choose_row(&mut app, ControlRow::Invert);
        assert_eq!(value_of(&mut app, is_invert).as_deref(), Some("Off"));
        crate::bindings::set_invert_y(app.world_mut(), true);
        assert_eq!(value_of(&mut app, is_invert).as_deref(), Some("On"));
    }

    #[test]
    fn pixel_velocity_match_row_action_toggles_and_blocks_aim_slider_step() {
        use crate::bindings::{Bindings, InputDevice};
        let mut app = App::new();
        app.init_resource::<Bindings>()
            .init_resource::<Settings>()
            .init_resource::<PauseView>()
            .init_resource::<Listening>()
            .add_message::<crate::ui_sounds::UiSound>();
        crate::bindings::set_aim_sensitivity(app.world_mut(), 0.5);

        let run_act = |app: &mut App, id: RowId, action: RowAction| {
            let device = app.world().resource::<Bindings>().device;
            let state = ControlState {
                device,
                automatic_input: true,
                rumble: true,
                invert: false,
                sensitivity: 1.0,
                vertical: 1.0,
                aim_pixel_velocity: app.world().resource::<Bindings>().aim_pixel_velocity(),
                aim: app.world().resource::<Bindings>().aim_sensitivity(),
                hold_time: crate::pad::resolver::HOLD_TIME,
                double_tap: crate::pad::resolver::DOUBLE_TAP_WINDOW,
                combo_window: crate::pad::resolver::COMBO_WINDOW,
            };
            app.world_mut()
                .run_system_cached_with(
                    |In((id, action, state)): In<(RowId, RowAction, ControlState)>,
                     settings: Res<Settings>,
                     mut view: ResMut<PauseView>,
                     mut listening: ResMut<Listening>,
                     mut commands: Commands,
                     mut sounds: MessageWriter<crate::ui_sounds::UiSound>| {
                        let mut fx = RowEffects::default();
                        act_on_row(id, action, &settings, None, &mut view, &mut fx, state, &mut listening, &mut commands, &mut sounds);
                    },
                    (id, action, state),
                )
                .unwrap();
            app.update();
        };

        // Activate Match Hip-Fire Speed switch -> turns on.
        run_act(&mut app, RowId::Control(ControlRow::AimPixelVelocity(InputDevice::KeyboardMouse)), RowAction::Activate);
        assert!(app.world().resource::<Bindings>().aim_pixel_velocity());

        // Stepping Aim Sensitivity while Pixel Velocity Match is on leaves Aim Sensitivity at 0.5.
        run_act(&mut app, RowId::Control(ControlRow::AimSensitivity(InputDevice::KeyboardMouse)), RowAction::Step(1));
        assert!((app.world().resource::<Bindings>().aim_sensitivity() - 0.5).abs() < 1e-6);

        // Activate again -> turns off; stepping Aim Sensitivity now changes it.
        run_act(&mut app, RowId::Control(ControlRow::AimPixelVelocity(InputDevice::KeyboardMouse)), RowAction::Activate);
        assert!(!app.world().resource::<Bindings>().aim_pixel_velocity());
        run_act(&mut app, RowId::Control(ControlRow::AimSensitivity(InputDevice::KeyboardMouse)), RowAction::Step(1));
        assert!(app.world().resource::<Bindings>().aim_sensitivity() > 0.5);
    }

    #[derive(Resource)]
    struct ListSize(String);

    /// 1920x1080 out of reach while this is false.
    #[derive(Resource)]
    struct ListBig(bool);

    /// A settings page with one list row, its choices shown by words, 1920x1080 out of
    /// reach; the page's input and its drawing both run.
    fn reach_app() -> App {
        const NAMES: [&str; 3] = ["800x600", "1280x800", "1920x1080"];
        let mut app = App::new();
        app.insert_resource(ListSize("1280x800".into())).insert_resource(ListBig(false));
        app.init_resource::<Time>().init_resource::<PlayClock>().init_resource::<PauseAid>();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(NextState::<PlayState>::default()).init_resource::<PageRequest>().init_resource::<Listening>().init_resource::<SettingsLayout>().init_resource::<crate::graphics_resume::GraphicsResume>();
        app.init_resource::<LoadList>().init_resource::<Assets<Image>>().init_resource::<crate::save::SaveConfig>().init_resource::<PauseStatus>();
        app.init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>().add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>().add_message::<MainMenuRequest>();
        let row = Setting { key: "size", group: "Test", label: "Size", note: "How big.", switches: "", get: |_| false, set: |_, _| {}, slider: None };
        let list = crate::settings::ChoiceList {
            names: |_| NAMES.map(String::from).to_vec(),
            chosen: |w| w.resource::<ListSize>().0.clone(),
            pick: |w, n| {
                let ok = NAMES.contains(&n);
                if ok {
                    w.resource_mut::<ListSize>().0 = n.to_string();
                }
                ok
            },
            save: |w| w.resource::<ListSize>().0.clone(),
            load: |w, t| {
                let ok = NAMES.contains(&t);
                if ok {
                    w.resource_mut::<ListSize>().0 = t.to_string();
                }
                ok
            },
            ask_keep: false,
        };
        crate::settings::add_choice_list(&mut app, row, list);
        crate::settings::set_choice_labels(&mut app, "size", |_, n| ["Small", "Medium", "Large"][NAMES.iter().position(|x| *x == n).unwrap_or(0)].to_string());
        crate::settings::set_choice_unavailable(&mut app, "size", |w, n| (n == "1920x1080" && !w.resource::<ListBig>().0).then(|| "Needs a bigger monitor".to_string()));
        app.insert_resource(Paused(true)).insert_resource(Page::Settings { selected: Some(RowId::Setting(0)) }).init_resource::<PauseView>();
        app.add_systems(Update, (choose, draw).chain());
        app
    }

    /// The owner's fifth build: Enter on the Tweaks tab's Category row opens the list of its
    /// groups, which stays open over the page drawn (the Category row's list is no list row:
    /// [`GROUP_LIST`]), and a choice there shows that group.
    #[test]
    fn the_category_rows_list_opens_stays_open_and_takes_a_group() {
        let mut app = App::new();
        app.init_resource::<Lamp>().init_resource::<Time>().init_resource::<PlayClock>().init_resource::<PauseAid>();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(NextState::<PlayState>::default()).init_resource::<PageRequest>().init_resource::<Listening>().init_resource::<SettingsLayout>().init_resource::<crate::graphics_resume::GraphicsResume>();
        app.init_resource::<LoadList>().init_resource::<Assets<Image>>().init_resource::<crate::save::SaveConfig>().init_resource::<PauseStatus>();
        app.init_resource::<crate::pad::PadGlyphs>().insert_resource(PauseLook::plain());
        app.add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>().add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>().add_message::<MainMenuRequest>();
        // A tweak of the Gameplay group and one of Combat (`settings_layout::SECTIONS`).
        for key in ["tweak-free-wild-wasteland", "tweak-no-combat-music"] {
            add_setting(&mut app, Setting { key, group: "Tweaks", label: key, note: "", switches: "", get: |w| w.resource::<Lamp>().0, set: |w, on| w.resource_mut::<Lamp>().0 = on, slider: None });
        }
        app.insert_resource(Paused(true)).insert_resource(Page::Settings { selected: Some(RowId::Group) });
        app.insert_resource(PauseView { scope: SettingsScope::Tab("Tweaks"), ..default() });
        app.add_systems(Update, (choose, draw).chain());
        app.update();
        assert_eq!(app.world().resource::<PauseView>().drawn.as_ref().and_then(|d| d.group), Some("Gameplay"));
        // Enter: the list open on the group shown, and still open once the page is drawn.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        let open = app.world().resource::<PauseView>().dropdown;
        assert_eq!(open.map(|o| (o.row, o.at)), Some((GROUP_LIST, 0)));
        assert_eq!(app.world().resource::<PauseView>().drawn.as_ref().and_then(|d| d.dropdown), open, "drawn open");
        let choices = |app: &mut App| app.world_mut().query::<&PauseButton>().iter(app.world()).filter(|b| matches!(b, PauseButton::Choice(GROUP_LIST, _))).count();
        assert_eq!(choices(&mut app), 2, "both groups listed");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.update();
        assert!(app.world().resource::<PauseView>().dropdown.is_some(), "still open a frame later");
        // Down and Enter: Combat shown, the list closed, the Category row still chosen.
        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        press_only(&mut app, KeyCode::Enter);
        app.update();
        let view = app.world().resource::<PauseView>();
        assert_eq!((view.folding.group.as_deref(), view.dropdown), (Some("Combat"), None));
        assert_eq!(view.drawn.as_ref().and_then(|d| d.group), Some("Combat"));
        assert_eq!(*app.world().resource::<Page>(), Page::Settings { selected: Some(RowId::Group) });
    }

    fn texts(app: &mut App) -> Vec<(String, Color)> {
        let world = app.world_mut();
        world.query::<(&Text, &TextColor)>().iter(world).map(|(t, c)| (t.0.clone(), c.0)).collect()
    }

    fn note(app: &mut App) -> String {
        let world = app.world_mut();
        world.query_filtered::<&Text, With<SwitchNote>>().single(world).unwrap().0.clone()
    }

    fn row_state(app: &mut App) -> String {
        let world = app.world_mut();
        world.query::<(&SwitchState, &Text)>().single(world).unwrap().1.0.clone()
    }

    #[test]
    fn a_choice_out_of_reach_is_drawn_dim_gives_its_reason_and_is_not_taken_by_any_input() {
        let mut app = reach_app();
        app.update();
        // The box shows the chosen one's words; the state kept as text stays its name.
        assert_eq!(row_state(&mut app), "1280x800");
        assert!(texts(&mut app).contains(&("Medium".to_string(), color(Shade::Bright))), "{:?}", texts(&mut app));
        assert_eq!(note(&mut app), "How big.");
        // Enter opens the list on the chosen one; Down comes onto the one out of reach:
        // drawn dim, its reason under the rows.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().dropdown.map(|o| o.at), Some(1));
        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().dropdown.map(|o| o.at), Some(2));
        let all = texts(&mut app);
        assert!(all.contains(&("Large".to_string(), color(Shade::Dim))) && all.contains(&("Small".to_string(), color(Shade::Bright))), "{all:?}");
        assert_eq!(note(&mut app), "Needs a bigger monitor");
        // Enter on it: nothing taken, the list stays open on it.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1280x800");
        assert_eq!(app.world().resource::<PauseView>().dropdown.map(|o| o.at), Some(2), "still open");
        // A click on it: the same.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.world_mut().spawn((Button, PauseButton::Choice(0, 2), PointerState::Pressed));
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1280x800");
        assert!(app.world().resource::<PauseView>().dropdown.is_some(), "still open");
        // Esc closes it; Right on the row passes over the one out of reach (nothing after
        // it), Left takes the one before.
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert!(app.world().resource::<PauseView>().dropdown.is_none());
        press_only(&mut app, KeyCode::ArrowRight);
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1280x800");
        press_only(&mut app, KeyCode::ArrowLeft);
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "800x600");
        // Right from there passes over nothing: 1280x800; again: still not 1920x1080.
        press_only(&mut app, KeyCode::ArrowRight);
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1280x800");
        press_only(&mut app, KeyCode::ArrowRight);
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1280x800");
        // The settings aid asks for it by name: refused the same way.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.world_mut().resource_mut::<PauseAid>().switches = vec![(0.0, "size=1920x1080".into())];
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1280x800");
        // In reach again: drawn bright and taken as any other.
        app.world_mut().resource_mut::<ListBig>().0 = true;
        app.update();
        app.world_mut().resource_mut::<PauseAid>().switches = vec![(0.0, "size=1920x1080".into())];
        app.update();
        assert_eq!(app.world().resource::<ListSize>().0, "1920x1080");
        app.update();
        assert_eq!(row_state(&mut app), "1920x1080");
        assert!(texts(&mut app).contains(&("Large".to_string(), color(Shade::Bright))));
        // Out of reach once chosen (a stored request): the box shows it dim.
        app.world_mut().resource_mut::<ListBig>().0 = false;
        app.update();
        assert!(texts(&mut app).contains(&("Large".to_string(), color(Shade::Dim))));
        assert_eq!(row_state(&mut app), "1920x1080");
    }
    include!("pause/dialogue_preview_tests.rs");

    #[test]
    fn console_entry_uses_custom_label_or_default() {
        let mut app = App::new();
        app.add_plugins(PausePlugin);
        app.insert_resource(crate::tweaks::TweakSettings {
            help_is_console: true,
            help_console_label: "Dev Console".to_string(),
            ..Default::default()
        });
        let custom = drawn_now(app.world_mut());
        assert!(custom.column.iter().any(|(l, ok)| l == "Dev Console" && *ok), "{:?}", custom.column);
        assert!(!custom.column.iter().any(|(l, _)| l == CONSOLE_LABEL), "{:?}", custom.column);

        app.world_mut().resource_mut::<crate::tweaks::TweakSettings>().help_console_label = "   ".to_string();
        let fallback = drawn_now(app.world_mut());
        assert!(fallback.column.iter().any(|(l, ok)| l == CONSOLE_LABEL && *ok), "{:?}", fallback.column);
    }

    #[test]
    fn console_entry_reads_custom_label_from_nvforever_ini() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("nvf-pause-console-label-{}-{stamp}", std::process::id()));
        let path = dir.join("NVForever.ini");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "[Settings]\ntweak-help-is-console=1\ntweak-help-console-label=Command Prompt\n").unwrap();

        let mut app = App::new();
        app.add_plugins((crate::tweaks::TweaksPlugin, PausePlugin));
        app.insert_resource(crate::settings::SettingsFile(Some(path.clone())));
        crate::settings::apply_stored(app.world_mut());
        app.world_mut().run_system_cached(crate::tweaks::read_help_console_label).unwrap();
        let drawn = drawn_now(app.world_mut());
        assert!(drawn.column.iter().any(|(l, ok)| l == "Command Prompt" && *ok), "{:?}", drawn.column);
        assert!(!drawn.column.iter().any(|(l, _)| l == CONSOLE_LABEL), "{:?}", drawn.column);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_page_only_scans_on_import_and_back_returns_to_load() {
        let mut app = resume_app();
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        assert!(matches!(*app.world().resource::<Page>(), Page::Load { .. }));
        assert!(app.world().resource::<LoadList>().import.originals.is_none());

        let world = app.world_mut();
        world.resource_mut::<ButtonInput<KeyCode>>().reset_all();
        world.spawn((PointerState::Pressed, PauseButton::BrowseImport));
        app.update();
        assert_eq!(app.world().resource::<LoadList>().import.status, Some(fos_import::Status::Unavailable));

        let source_dir = tempfile::tempdir().unwrap();
        let world = app.world_mut();
        world.resource_mut::<LoadList>().import.test_scan_dir = Some(source_dir.path().to_owned());
        world.spawn((PointerState::Pressed, PauseButton::OpenImport));
        app.update();
        assert!(app.world().resource::<LoadList>().import.originals.is_some());
        let start = std::time::Instant::now();
        while app.world().resource::<LoadList>().import.busy() {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.update();
        }
        let import = &app.world().resource::<LoadList>().import;
        assert!(import.originals.as_ref().is_some_and(Vec::is_empty));
        assert_eq!(import.status, None);
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert!(matches!(*app.world().resource::<Page>(), Page::Load { .. }));
        assert!(app.world().resource::<LoadList>().import.originals.is_none());
    }

    #[test]
    fn load_import_status_clears_on_selection_change_and_delete_confirmation() {
        let mut app = resume_app();
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        let put_status = |app: &mut App| {
            app.world_mut().resource_mut::<LoadList>().import.status = Some(fos_import::Status::Failed);
        };
        app.world_mut().resource_mut::<LoadList>().saves = ["Save 1", "Save 2"].into_iter()
            .map(|name| (PathBuf::from(format!("{name}.nvfsave")), SaveHeader::new(SaveKind::Manual)))
            .collect();
        put_status(&mut app);
        press_only(&mut app, KeyCode::ArrowUp);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: 0 });
        assert_eq!(app.world().resource::<LoadList>().import.status, Some(fos_import::Status::Failed));

        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: 1 });
        assert!(app.world().resource::<LoadList>().import.status.is_none());

        put_status(&mut app);
        let world = app.world_mut();
        world.resource_mut::<ButtonInput<KeyCode>>().reset_all();
        world.insert_resource(bevy::input::mouse::AccumulatedMouseMotion { delta: Vec2::X });
        let hovered = world.spawn((PointerState::Hovered, PauseButton::LoadRow(0))).id();
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: 0 });
        assert!(app.world().resource::<LoadList>().import.status.is_none());
        app.world_mut().despawn(hovered);

        put_status(&mut app);
        press_only(&mut app, KeyCode::Delete);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().delete_ask, Some(0));
        assert!(app.world().resource::<LoadList>().import.status.is_none());
    }

    /// R puts the chosen save's name in the rename prompt; a name another save has is
    /// refused there with why, Esc keeps the old name, and Enter on a free one renames the
    /// file and lists the saves again on it (#9049; save-load.md §6.1.2).
    #[test]
    fn the_load_page_renames_a_save_and_refuses_a_name_in_use() {
        let dir = std::env::temp_dir().join(format!("nvf-pause-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, body) in [("Save 1", b"one"), ("Save 2", b"two")] {
            fnv_save::write(&fnv_save::path_of(&dir, name).unwrap(), &SaveHeader::new(SaveKind::Manual), b"", body, false).unwrap();
        }
        let mut app = resume_app();
        app.insert_resource(crate::save::SaveConfig::with_dir(Some(dir.clone()))).init_resource::<SearchKeys>();
        let typed = |app: &mut App, keys: Vec<SearchKey>| {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            app.world_mut().resource_mut::<SearchKeys>().0 = keys;
            app.update();
            app.world_mut().resource_mut::<SearchKeys>().0.clear();
        };
        let ask = |app: &App| app.world().resource::<PauseView>().rename.clone();
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        let row = app.world().resource::<LoadList>().saves.iter().position(|(p, _)| stem(p) == "Save 1").unwrap();
        while *app.world().resource::<Page>() != (Page::Load { selected: row }) {
            press_only(&mut app, if row == 0 { KeyCode::ArrowUp } else { KeyCode::ArrowDown });
            app.update();
        }

        // Esc keeps the old name.
        press_only(&mut app, KeyCode::KeyR);
        app.update();
        assert_eq!(ask(&app).map(|a| (a.row, a.text)), Some((row, "Save 1".to_string())));
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert_eq!(ask(&app), None);
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: row }, "Esc leaves the prompt, not the page");

        // Another save's name is refused, with why; the prompt stays.
        press_only(&mut app, KeyCode::KeyR);
        app.update();
        press_only(&mut app, KeyCode::Delete);
        app.update();
        assert_eq!(ask(&app).unwrap().text, "", "Delete clears the name");
        typed(&mut app, vec![SearchKey::Text("Save 2".into())]);
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(ask(&app).and_then(|a| a.error).as_deref(), Some("Another save has that name."));
        assert!(fnv_save::path_of(&dir, "Save 1").unwrap().exists());

        // A controller's D-pad edits the last character: Down steps "2" to "3".
        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        assert_eq!(ask(&app).map(|a| (a.text, a.error)), Some(("Save 3".to_string(), None)));
        typed(&mut app, vec![SearchKey::Backspace, SearchKey::Text("Kept".into())]);
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(ask(&app), None);
        let list = app.world().resource::<LoadList>();
        let names: Vec<String> = list.saves.iter().map(|(p, _)| stem(p)).collect();
        let Page::Load { selected } = *app.world().resource::<Page>() else { panic!("still on the load page") };
        assert_eq!(names[selected], "Save Kept", "the list is read again and keeps the save chosen");
        assert!(names.contains(&"Save 2".to_string()) && !names.contains(&"Save 1".to_string()));
        assert_eq!(fnv_save::read(&fnv_save::path_of(&dir, "Save Kept").unwrap()).unwrap().body, b"one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #9155: deleting a save from the load page fires the extender's DeleteGame with the
    /// file's full path and DeleteGameName with its name in the saves folder, each with the
    /// name's length, once the file is gone.
    #[test]
    fn deleting_a_save_fires_delete_game_and_delete_game_name() {
        use crate::script_draw::tests::{play_over, record, sub, top};
        let play = play_over(&[top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", b"Player\0".to_vec())]))]);
        let dir = std::env::temp_dir().join(format!("nvf-delete-events-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Save 3.nvfsave");
        std::fs::write(&path, b"a save to delete").unwrap();
        let mut scripts = crate::script::ScriptState::over_plugins(play.lo.plugins);
        let game = &mut scripts.rt.as_mut().unwrap().game;
        for (event, key) in [("DeleteGame", "full"), ("DeleteGameName", "relative")] {
            game.run_source(&format!("SetEventHandler \"{event}\" (begin function {{string_var sName, int iLen}}\nSetModLocalData \"del.{key}\" sName\nSetModLocalData \"del.{key}.len\" iLen\nend)"), Default::default()).unwrap();
        }
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let mut app = resume_app();
        app.insert_resource(play).insert_resource(sim).insert_resource(scripts)
            .insert_resource(crate::save::SaveConfig::with_dir(Some(dir.clone())));
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        app.world_mut().resource_mut::<LoadList>().saves = vec![(path.clone(), SaveHeader::new(SaveKind::Manual))];
        press_only(&mut app, KeyCode::Delete);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().delete_ask, Some(0));
        press_only(&mut app, KeyCode::KeyY);
        app.update();
        assert!(!path.exists(), "the save is deleted");
        let query = |app: &mut App, key: &str| app.world_mut().resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game
            .run_query(&format!("Begin Function {{ }}\nSetFunctionValue (GetModLocalData \"{key}\")\nEnd\n"), Default::default()).unwrap();
        use fnv_script::vm::XVal;
        let full = path.to_string_lossy().into_owned();
        assert_eq!(query(&mut app, "del.full"), XVal::Str(full.clone()));
        assert_eq!(query(&mut app, "del.full.len"), XVal::Num(full.chars().count() as f64));
        assert_eq!(query(&mut app, "del.relative"), XVal::Str("Save 3.nvfsave".into()));
        assert_eq!(query(&mut app, "del.relative.len"), XVal::Num(14.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #9155: renaming a save from the load page fires the extender's RenameGame and
    /// RenameGameName with the old name, then RenameNewGame and RenameNewGameName with the
    /// new one, once each; a refused name and the same name again fire nothing.
    #[test]
    fn renaming_a_save_fires_the_rename_events_with_the_old_and_the_new_name() {
        use crate::script_draw::tests::{play_over, record, sub, top};
        use fnv_script::vm::XVal;
        let play = play_over(&[top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", b"Player\0".to_vec())]))]);
        let dir = temp_save_dir("rename-events");
        for name in ["Save 1", "Save 2"] {
            fnv_save::write(&fnv_save::path_of(&dir, name).unwrap(), &SaveHeader::new(SaveKind::Manual), b"", b"body", false).unwrap();
        }
        let (old, new) = (fnv_save::path_of(&dir, "Save 1").unwrap(), fnv_save::path_of(&dir, "Save Kept").unwrap());
        let mut scripts = crate::script::ScriptState::over_plugins(play.lo.plugins);
        let game = &mut scripts.rt.as_mut().unwrap().game;
        game.run_source("SetModLocalData \"ren.order\" 0", Default::default()).unwrap();
        // Each handler adds its digit to the order, so 1234 is each of them once, in that order.
        for (digit, event) in [(1, "RenameGame"), (2, "RenameGameName"), (3, "RenameNewGame"), (4, "RenameNewGameName")] {
            game.run_source(&format!("SetEventHandler \"{event}\" (begin function {{string_var sName, int iLen}}\nSetModLocalData \"ren.{event}\" sName\nSetModLocalData \"ren.{event}.len\" iLen\nSetModLocalData \"ren.order\" ((GetModLocalData \"ren.order\") * 10 + {digit})\nend)"), Default::default()).unwrap();
        }
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let mut app = resume_app();
        app.insert_resource(play).insert_resource(sim).insert_resource(scripts)
            .insert_resource(crate::save::SaveConfig::with_dir(Some(dir.clone()))).init_resource::<SearchKeys>();
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        app.world_mut().resource_mut::<LoadList>().saves = vec![(old.clone(), SaveHeader::new(SaveKind::Manual))];
        // R, the name typed over the old one, Enter.
        let rename_to = |app: &mut App, name: &str| {
            for key in [KeyCode::KeyR, KeyCode::Delete] {
                press_only(app, key);
                app.update();
            }
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Text(name.into())];
            app.update();
            app.world_mut().resource_mut::<SearchKeys>().0.clear();
            press_only(app, KeyCode::Enter);
            app.update();
        };
        let query = |app: &mut App, key: &str| app.world_mut().resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game
            .run_query(&format!("Begin Function {{ }}\nSetFunctionValue (GetModLocalData \"ren.{key}\")\nEnd\n"), Default::default()).unwrap();

        rename_to(&mut app, "Save 2");
        assert!(app.world().resource::<PauseView>().rename.as_ref().is_some_and(|a| a.error.is_some()), "a name in use is refused");
        assert_eq!(query(&mut app, "order"), XVal::Num(0.0), "a refused rename fires nothing");
        press_only(&mut app, KeyCode::Escape);
        app.update();

        rename_to(&mut app, "Save 1");
        assert!(app.world().resource::<PauseView>().rename.is_none() && old.exists(), "the same name is accepted");
        assert_eq!(query(&mut app, "order"), XVal::Num(0.0), "the same name again fires nothing");

        // The list was read again, with both saves, and the renamed one is still chosen.
        let row = app.world().resource::<LoadList>().saves.iter().position(|(p, _)| *p == old).unwrap();
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: row });
        rename_to(&mut app, "Save Kept");
        assert!(!old.exists() && new.exists(), "the save is renamed");
        assert_eq!(query(&mut app, "order"), XVal::Num(1234.0));
        for (event, name) in [
            ("RenameGame", old.to_string_lossy().into_owned()),
            ("RenameGameName", "Save 1.nvfsave".to_string()),
            ("RenameNewGame", new.to_string_lossy().into_owned()),
            ("RenameNewGameName", "Save Kept.nvfsave".to_string()),
        ] {
            assert_eq!(query(&mut app, &format!("{event}.len")), XVal::Num(name.chars().count() as f64), "{event}");
            assert_eq!(query(&mut app, event), XVal::Str(name), "{event}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stable build asks before loading a save a newer nightly made, says why, and loads
    /// it only on the player's word; Cancel stays on the page (docs/design/nightly-channel.md
    /// §6). A stable build's save loads at once.
    #[test]
    fn a_stable_build_asks_before_loading_a_newer_nightly_save() {
        if nvf_build::channel() != nvf_build::Channel::Stable {
            return; // a nightly or profiler build loads anything without asking
        }
        let loads = |app: &App| {
            let m = app.world().resource::<Messages<crate::save::LoadRequest>>();
            m.get_cursor().read(m).map(|r| r.path.clone()).collect::<Vec<_>>()
        };
        let mut app = resume_app();
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        let mut nightly = SaveHeader::new(SaveKind::Manual);
        nightly.build = Some(format!("{}+nightly.20261210.1", nvf_build::VERSION));
        app.world_mut().resource_mut::<LoadList>().saves = vec![
            (PathBuf::from("From nightly.nvfsave"), nightly),
            (PathBuf::from("From stable.nvfsave"), SaveHeader::new(SaveKind::Manual)),
        ];
        let warning = format!("Made by Nightly 10 Dec 2026 (after {0}); it may not load in {0}.", nvf_build::VERSION);

        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().load_ask, Some((0, warning.clone())));
        assert!(loads(&app).is_empty());

        // Cancel: no load, the page stays.
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().load_ask, None);
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: 0 });
        assert!(loads(&app).is_empty());

        // Asked again, the player goes on: it loads.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert!(app.world().resource::<PauseView>().load_ask.is_some());
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().load_ask, None);
        assert_eq!(loads(&app), [PathBuf::from("From nightly.nvfsave")]);

        // A stable build's save loads without the question.
        let mut app = resume_app();
        press_only(&mut app, KeyCode::KeyL);
        app.update();
        app.world_mut().resource_mut::<LoadList>().saves = vec![(PathBuf::from("From stable.nvfsave"), SaveHeader::new(SaveKind::Manual))];
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().load_ask, None);
        assert_eq!(loads(&app), [PathBuf::from("From stable.nvfsave")]);
    }

    /// The newer-build question is drawn in the thumbnail's place, with Load and Cancel where
    /// Delete was (docs/design/nightly-channel.md §6).
    #[test]
    fn the_newer_build_question_shows_the_warning_and_its_answers() {
        let warning = "Made by Nightly 10 Dec 2026 (after 0.9.2); it may not load in 0.9.2.";
        let mut app = settings_app(&[], Page::Load { selected: 0 });
        app.init_resource::<Settings>();
        app.world_mut().resource_mut::<LoadList>().saves = vec![(PathBuf::from("From nightly.nvfsave"), SaveHeader::new(SaveKind::Manual))];
        app.world_mut().resource_mut::<PauseView>().load_ask = Some((0, warning.to_string()));
        app.update();
        let world = app.world_mut();
        assert_eq!(world.resource::<PauseView>().drawn.as_ref().unwrap().load_ask, Some((0, warning.to_string())));
        let mut texts = world.query::<&Text>();
        let text = texts.iter(world).map(|t| t.0.as_str()).collect::<Vec<_>>().join(" | ");
        assert!(text.contains(warning) && text.contains("Load it anyway?") && text.contains("Made by a newer build"), "{text}");
        let mut buttons = world.query::<&PauseButton>();
        let buttons: Vec<PauseButton> = buttons.iter(world).copied().collect();
        assert!(buttons.contains(&PauseButton::LoadAnswer(true)) && buttons.contains(&PauseButton::LoadAnswer(false)) && !buttons.contains(&PauseButton::Delete), "{buttons:?}");
    }

    fn temp_save_dir(tag: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("nvf-pause-save-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_test_save(dir: &Path, name: &str, kind: SaveKind, saved_unix: u64, level: u32, location: &str, body: &[u8]) -> PathBuf {
        let path = fnv_save::path_of(dir, name).unwrap();
        let mut h = SaveHeader::new(kind);
        h.saved_unix = saved_unix;
        h.player_name = "Courier".into();
        h.level = level;
        h.location = location.into();
        fnv_save::write(&path, &h, b"", body, kind != SaveKind::Manual).unwrap();
        path
    }

    #[test]
    fn save_page_lists_new_save_and_manual_slots_only_and_creates_new_slot() {
        let dir = temp_save_dir("list");
        write_test_save(&dir, "Save 1", SaveKind::Manual, 100, 3, "Goodsprings", b"old1");
        write_test_save(&dir, "Save 3", SaveKind::Manual, 200, 5, "Primm", b"old3");
        write_test_save(&dir, fnv_save::AUTO_NAME, SaveKind::Auto, 300, 6, "Novac", b"auto");
        write_test_save(&dir, fnv_save::QUICK_NAME, SaveKind::Quick, 400, 7, "Novac", b"quick");
        write_test_save(&dir, fnv_save::SYSTEM_NAME, SaveKind::System, 500, 8, "Novac", b"sys");

        let mut app = resume_app();
        app.insert_resource(crate::save::SaveConfig::with_dir(Some(dir.clone())));
        press_only(&mut app, KeyCode::KeyN);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Save { selected: 0 });
        let stems: Vec<String> = app.world().resource::<LoadList>().saves.iter().map(|(p, _)| stem(p)).collect();
        assert_eq!(stems, vec!["Save 3", "Save 1"], "save page lists manual saves newest first without rolling slots");
        assert_eq!(app.world().resource::<LoadList>().next_name, "Save 4");

        // Picking row 0 ("New Save") queues a new numbered manual save and returns to Main.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
        assert_eq!(app.world().resource::<PauseStatus>().waiting_for, Some(dir.join("Save 4.nvfsave")));
        let mut cursor = app.world().resource::<Messages<crate::save::SaveRequest>>().get_cursor();
        let reqs: Vec<_> = cursor.read(app.world().resource::<Messages<crate::save::SaveRequest>>()).cloned().collect();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].name, "Save 4");
        assert_eq!(reqs[0].kind, SaveKind::Manual);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_page_overwrite_cancel_preserves_existing_file_and_accept_overwrites_for_load() {
        let dir = temp_save_dir("overwrite");
        let save1 = write_test_save(&dir, "Save 1", SaveKind::Manual, 100, 3, "Goodsprings", b"{\"v\":1}");
        write_test_save(&dir, "Save 2", SaveKind::Manual, 200, 5, "Primm", b"{\"v\":2}");
        let orig_bytes = std::fs::read(&save1).unwrap();

        let mut app = resume_app();
        app.insert_resource(crate::save::SaveConfig::with_dir(Some(dir.clone())));
        // Open Save page and move to "Save 1" (row 2: 0=New Save, 1=Save 2, 2=Save 1).
        press_only(&mut app, KeyCode::KeyN);
        app.update();
        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Save { selected: 2 });

        // Picking an existing slot opens the confirmation defaulting to No.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, Some((1, false)));
        assert!(app.world().resource::<Messages<crate::save::SaveRequest>>().is_empty());

        // Enter while No is focused cancels safely without touching the file.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, None);
        assert_eq!(*app.world().resource::<Page>(), Page::Save { selected: 2 });
        assert!(app.world().resource::<Messages<crate::save::SaveRequest>>().is_empty());
        assert_eq!(std::fs::read(&save1).unwrap(), orig_bytes);

        // Open again and cancel with Esc: still untouched.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, Some((1, false)));
        press_only(&mut app, KeyCode::Escape);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, None);
        assert_eq!(*app.world().resource::<Page>(), Page::Save { selected: 2 });
        assert_eq!(std::fs::read(&save1).unwrap(), orig_bytes);

        // Open again, toggle focus to Yes, and press Enter: queues overwrite for Save 1.
        press_only(&mut app, KeyCode::Enter);
        app.update();
        press_only(&mut app, KeyCode::ArrowUp);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, Some((1, true)));
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, None);
        assert_eq!(app.world().resource::<PauseStatus>().waiting_for, Some(save1.clone()));
        let mut cursor = app.world().resource::<Messages<crate::save::SaveRequest>>().get_cursor();
        let reqs: Vec<_> = cursor.read(app.world().resource::<Messages<crate::save::SaveRequest>>()).cloned().collect();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].name, "Save 1");
        assert_eq!(reqs[0].kind, SaveKind::Manual);

        // Perform the overwrite through the regular fnv_save::write safeguard and verify
        // the Load page lists it newest-first and loads the updated file.
        write_test_save(&dir, &reqs[0].name, reqs[0].kind, 300, 12, "Novac", b"{\"v\":99}");
        assert!(!save1.with_extension(format!("{}.tmp", fnv_save::EXTENSION)).exists());
        let reread = fnv_save::read(&save1).unwrap();
        assert_eq!(reread.header.level, 12);
        assert_eq!(reread.header.location, "Novac");
        assert_eq!(reread.body, b"{\"v\":99}");

        press_only(&mut app, KeyCode::KeyL);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Load { selected: 0 });
        assert_eq!(stem(&app.world().resource::<LoadList>().saves[0].0), "Save 1");
        press_only(&mut app, KeyCode::Enter);
        app.update();
        let mut lcur = app.world().resource::<Messages<crate::save::LoadRequest>>().get_cursor();
        let loads: Vec<_> = lcur.read(app.world().resource::<Messages<crate::save::LoadRequest>>()).cloned().collect();
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].path, save1);

        // Also verify Y shortcut accepts directly from the confirmation prompt.
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        press_only(&mut app, KeyCode::KeyN);
        app.update();
        press_only(&mut app, KeyCode::ArrowDown);
        app.update();
        press_only(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, Some((0, false)));
        press_only(&mut app, KeyCode::KeyY);
        app.update();
        assert_eq!(*app.world().resource::<Page>(), Page::Main);
        assert_eq!(app.world().resource::<PauseView>().overwrite_ask, None);
        assert_eq!(app.world().resource::<PauseStatus>().waiting_for, Some(save1));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_page_draw_shows_new_save_rows_and_overwrite_confirmation() {
        assert!(Page::Save { selected: 0 }.opened_by("Save"));
        assert!(!Page::Save { selected: 0 }.opened_by("Load"));
        assert_eq!(Page::Save { selected: 0 }.settings_row(), None);

        let mut view = PauseView::default();
        let before = format!("{:?}", view.progress());
        view.overwrite_ask = Some((0, false));
        assert_ne!(before, format!("{:?}", view.progress()));

        let mut app = settings_app(&[("difficulty", "Gameplay")], Page::Save { selected: 0 });
        app.insert_resource(ReportEntry { shown: true, asked: false });
        {
            let mut list = app.world_mut().resource_mut::<LoadList>();
            list.next_name = "Save 2".into();
            list.saves.push((PathBuf::from("Save 1.nvfsave"), SaveHeader::new(SaveKind::Manual)));
        }
        app.update();
        let buttons: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(buttons.contains(&PauseButton::SaveRow(0)));
        assert!(buttons.contains(&PauseButton::SaveRow(1)));
        assert!(!buttons.contains(&PauseButton::Report));
        assert!(!buttons.contains(&PauseButton::OverwriteAnswer(true)));
        let details: Vec<String> = app.world_mut().query_filtered::<&Text, With<DetailLine>>().iter(app.world()).map(|t| t.0.clone()).collect();
        assert!(details.contains(&"New Save".to_string()), "{details:?}");
        assert!(details.contains(&"Creates slot \"Save 2\"".to_string()), "{details:?}");

        *app.world_mut().resource_mut::<Page>() = Page::Save { selected: 1 };
        app.world_mut().resource_mut::<PauseView>().overwrite_ask = Some((0, false));
        app.update();
        let buttons: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(buttons.contains(&PauseButton::OverwriteAnswer(true)));
        assert!(buttons.contains(&PauseButton::OverwriteAnswer(false)));
        let details: Vec<String> = app.world_mut().query_filtered::<&Text, With<DetailLine>>().iter(app.world()).map(|t| t.0.clone()).collect();
        assert!(details.contains(&"Overwrite this save?".to_string()), "{details:?}");
    }

    #[test]
    fn pause_overlay_hides_right_column_when_active() {
        let mut app = settings_app(&[("difficulty", "Gameplay")], Page::Main);
        app.update();
        let before: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(before.iter().any(|b| matches!(b, PauseButton::Column(_))), "normal Pause shows right column: {before:?}");

        // Simulate spawn_page with `pause_overlay = true` (active StartMenu mod overlay on
        // Page::Main): the Pause right column and version/report entries must stay hidden.
        let mut d = drawn_now(app.world_mut());
        d.pause_overlay = true;
        let roots: Vec<Entity> = app.world_mut().query_filtered::<Entity, With<PauseRoot>>().iter(app.world()).collect();
        for e in roots {
            app.world_mut().despawn(e);
        }
        let mut q = bevy::ecs::world::CommandQueue::default();
        {
            let world = app.world();
            let look = world.resource::<PauseLook>();
            let settings = world.resource::<crate::settings::Settings>().list();
            let list = LoadList::default();
            let glyphs = world.resource::<crate::pad::PadGlyphs>();
            let mut commands = Commands::new(&mut q, world);
            spawn_page(&mut commands, &d, look, settings, &list, glyphs);
        }
        q.apply(app.world_mut());

        let during: Vec<PauseButton> = app.world_mut().query::<&PauseButton>().iter(app.world()).copied().collect();
        assert!(
            !during.iter().any(|b| matches!(b, PauseButton::Column(_) | PauseButton::Report)),
            "active StartMenu Pause overlay must hide right column & report link: {during:?}"
        );

        // What counts as an overlay: `tiles::mods` tests (#6798).
    }
}
