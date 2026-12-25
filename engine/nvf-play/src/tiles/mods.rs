//! T11: the pause menu's Mods page, a mod's part of `StartMenu` drawn from its tiles
//! (issue #976) [design: ui-tile-tree.md §7, owner-review.md #34: NVForever's column
//! stays; a "Mods" entry joins it only when a mod added one, and opens the mod's page
//! from tiles; docs/handoff/ui-tile-tree-tasks.md, T11].
//!
//! - **The switch**: `[UI] TileMenus=StartMenu` (`super::vanilla::TileMenus::start`), on
//!   by default (`-StartMenu` in the list turns it off; `super::vanilla`). With it on and a
//!   mod's tiles in `StartMenu` (MCM's include, menu-xml.md §10;
//!   `fnv_ui::Ui::has_mod_added_tiles`), the column has a Mods entry
//!   (`crate::pause::ModsEntry`, [`available`]). `StartMenu` itself is built from the files
//!   whenever the pause menu is open (T3b, `fnv_game::ui_loading::sync`).
//! - **The page** (`crate::pause::Page::Mods`): the mod's tiles of `StartMenu` are drawn
//!   over the pause menu (`super::draw`, [`MODS_Z`]; only the tiles mods added, as T5 draws
//!   the HUD's: a loose replacement of the start menu's file draws its own tiles, not the
//!   archived file's), in interface units; T8's pointer and keys go to `StartMenu`
//!   (`super::input`); and the start menu's MenuMode blocks run each frame
//!   (`Begin MenuMode 1013`, [`tick`]), as they do under the original's start menu, so a
//!   mod's script fills in its page. Esc or Back leave it.
//! - **The original's pause column, for MCM** ([`prepare_column`]): MCM shows its trigger
//!   only while `StartMenu/NOGLOW_BRANCH/main_container` reports `childcount` 8 and places
//!   it from that column. The original's code fills the column with six rows of the file's
//!   `lb_item_template` and writes `childcount` 8, `_alpha` 255 and `_enabled` 1 [observed:
//!   menu-xml.md §10.1]; NVForever's column is hand-built, so the page writes those traits
//!   and makes one code row (the one MCM reads) when it opens. `_enabled` is MCM's after
//!   that (it turns the column off while its window is open).
//! - **MCM opens with the page** ([`tick`]): a click on MCM's trigger once the
//!   trigger has been placed and a mod has registered with MCM, as the
//!   player's click on the original's "Mod Configuration" row; MCM's window closing itself
//!   (its Back, its trigger: `_Menu` back to 0) closes the page ([`ModsPage::closed`])
//!   [design].
//! - **The click waits for MCM's list** (issue #2944): an MCM mod adds itself to MCM's list
//!   (`MCMMods`) from its own `MenuMode 1013` block, Just Assorted Mods after half a second
//!   of `GetSecondsPassed` and then `ListAddForm` [observed: its script source]. The start
//!   menu's frames before the game normally do it (`crate::script`, before a save is read),
//!   but a mod that registers only under the page would meet a click on its 3rd frame with
//!   an empty list, and MCM stops at its "No MCM Mods" check [observed: MCM's script source].
//!   The click waits for the list to have members, at most [`WAIT_FOR`] frames (a list no
//!   mod fills still gets its click) [design].
use fnv_extender::traits::*;
use bevy::prelude::info;
use fnv_game::game::menus;
use fnv_ui::Ui;
use std::collections::HashSet;

/// The start menu's name [documented: start_menu.xml].
pub const START_MENU: &str = "StartMenu";
const MCM_QUEST: &str = "MCM";
const MCM_INSTALLED: &str = "MCMInstalled";

/// The Mods page's stacking level: over the pause menu's (110 to 113, `crate::pause`)
/// [design].
pub const MODS_Z: i32 = 115;

/// Stacking level for non-interactive `StartMenu` Pause tiles below Pause chrome [design].
pub const PAUSE_OVERLAY_Z: i32 = 105;

/// The archived start menu file's tile names, kept per file path (`super::draw`).
pub type KeptNames = Option<(String, Option<HashSet<String>>)>;

/// Whether the column has a Mods entry: the switch on and a tile in `StartMenu` that a mod
/// adds, as the HUD's mod tiles are told apart (`Ui::mod_tile_drawn`): injected, a
/// template's, a loose UIO include's, or a tile of a loose replacement that the archived
/// file does not have. A loose `start_menu.xml` that only reskins the menu adds none
/// [design]. `files` reads the archived file's names, once per path into `kept`.
pub fn available(switch: super::vanilla::TileMenus, ui: &Ui, files: Option<&dyn fnv_ui::Source>, kept: &mut KeptNames) -> bool {
    if !switch.start {
        return false;
    }
    let Some(menu) = ui.menu(START_MENU).filter(|&m| ui.has_mod_added_tiles(m)) else { return false };
    let vanilla = files.and_then(|f| super::draw::archived_names(ui, menu, f, kept));
    let mut stack = ui.mod_added_tiles(menu);
    while let Some(t) = stack.pop() {
        if !ui.tile(t).live {
            continue;
        }
        if ui.mod_tile_drawn(t, vanilla) {
            return true;
        }
        stack.extend(ui.tile(t).children.iter().copied());
    }
    false
}

/// The start menu's column of the original, the one MCM reads [observed: menu-xml.md §10.1].
pub const COLUMN: &str = "StartMenu/NOGLOW_BRANCH/main_container";
/// MCM's own rect and its trigger [observed: MCM's `MCM.xml`, menu-xml.md §10].
pub const MCM: &str = "StartMenu/MCM";
pub const MCM_TRIGGER: &str = "StartMenu/MCM/MCM_Trigger";
/// The frame of the page MCM's trigger is clicked on: after MCM's first frames have placed
/// it (its install checks run on the first) [design].
const CLICK_AT: u64 = 3;
/// The most frames the click is held for [design].
const CLICK_FOR: u64 = 60;
/// The most frames past [`CLICK_AT`] the click waits for a mod in MCM's list (`MCMMods`):
/// Just Assorted Mods registers after half a second of the start menu's frames; three
/// seconds at 60 frames a second leave room for slower mods [design].
pub const WAIT_FOR: u64 = 180;
/// MCM's list of the mods registered with it [observed: The Mod Configuration Menu.esp].
pub const MCM_MODS: &str = "MCMMods";

/// StartMenu mod search-focus trait: `0` inactive, `1` typing into the search bar, `2` submitted
/// after Enter [observed: MCM Extender 1.6.3 (Nexus mod 93642):
/// Menus\Prefabs\MCMExtender\StartMenu.xml declares <_MCMExt+Search> 0 </_MCMExt+Search>;
/// NVSE\user_defined_functions\MCMExtender\OnMenuClick.gek sets StartMenu\_MCMExt+Search to 1 on
/// search-box click; MenuSearchInput.gek guards typing on == 1 and sets 2 on Enter;
/// MenuRefresh.gek resets it to 0].
pub const MCM_SEARCH_ACTIVE: &str = "StartMenu/_MCMExt+Search";

/// Help-overlay search-focus trait on `StartMenu` (`1` while typing into the help overlay
/// search box) [documented: Modern Help Menu v1.0.6, Nexus Mods #94135
/// (<https://www.nexusmods.com/newvegas/mods/94135>),
/// `Menus\Prefabs\Stentorious\ModernHelpMenu\StartMenu\Main.xml`; plain-text XML only,
/// no DLL consulted].
pub const HELP_SEARCH_ACTIVE: &str = "StartMenu/_HelpMenu+Search";

/// Help-overlay visibility trait on `StartMenu` (`> 0` while the help overlay takes over
/// the Pause screen) [documented: Modern Help Menu v1.0.6, Nexus Mods #94135
/// (<https://www.nexusmods.com/newvegas/mods/94135>),
/// `Menus\Prefabs\Stentorious\ModernHelpMenu\StartMenu\Main.xml` and `BackButtonClone.xml`;
/// plain-text XML only, no DLL consulted].
pub const HELP_MENU_VISIBLE: &str = "StartMenu/_HelpMenu+Visible";

/// Help-overlay Back button tile on `StartMenu` [documented: Modern Help Menu v1.0.6,
/// Nexus Mods #94135 (<https://www.nexusmods.com/newvegas/mods/94135>),
/// `Menus\Prefabs\Stentorious\ModernHelpMenu\StartMenu\BackButtonClone.xml`; plain-text XML
/// only, no DLL consulted].
pub const HELP_MENU_BACK: &str = "StartMenu/NOGLOW_BRANCH/ModernHelpMenuBack";

/// [design] Whether a mod-installed `StartMenu` Help overlay is present in the loaded
/// `StartMenu` UI tree. Returns `false` on unmodded vanilla `StartMenu` so the Pause menu
/// stays completely unchanged when no Help overlay mod is installed.
pub fn help_overlay_installed(ui: &Ui) -> bool {
    ui.menu(START_MENU).is_some()
        && (ui.get_float(HELP_MENU_VISIBLE).is_some() || ui.find_tile(HELP_MENU_BACK).is_some())
}

/// Whether a StartMenu mod currently holds keyboard focus for text entry (`MCM_SEARCH_ACTIVE == 1`
/// or `HELP_SEARCH_ACTIVE == 1`, used to suppress Pause Backspace and tile hotkeys while typing
/// [design, #6376]).
pub fn text_input_active(ui: &Ui) -> bool {
    ui.get_float(MCM_SEARCH_ACTIVE) == Some(1.0)
        || ui.get_float(HELP_SEARCH_ACTIVE) == Some(1.0)
}

/// The Mods page's state over its frames (`crate::script` keeps it; `crate::pause` reads
/// [`ModsPage::closed`] and [`ModsPage::text_input`]).
#[derive(bevy::prelude::Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct ModsPage {
    /// Frames of the page so far (0 before its first).
    pub frames: u64,
    /// MCM's window was seen open on this page.
    pub mcm_open: bool,
    /// MCM's window closed itself after being open: the page goes back to the column.
    pub closed: bool,
    /// MCM's trigger is held clicked, until its window opens.
    pub clicking: bool,
    /// The page's frame the trigger was clicked on (one click a page).
    pub clicked_at: Option<u64>,
    /// True while a mod on the Mods page is capturing keyboard text input, so Backspace edits
    /// text instead of closing the Mods page [design, #6376].
    pub text_input: bool,
}

/// Whether the page clicks MCM's trigger on this frame: its first frames done, MCM's
/// trigger placed, its window shut, no click yet on this page, and a mod in MCM's list
/// (`listed`) or the wait over ([`WAIT_FOR`]) [design: issue #2944].
pub fn click_now(page: &ModsPage, trigger: bool, open: bool, listed: usize) -> bool {
    page.frames >= CLICK_AT && trigger && !open && page.clicked_at.is_none() && (listed > 0 || page.frames >= CLICK_AT + WAIT_FOR)
}

/// The original's column as MCM reads it, written into `StartMenu` when it was (re)built
/// (with the menu's `alpha` 255, its fade-in done): `childcount` 8, `_alpha` 255 and `_enabled` 1 on [`COLUMN`], and one code row of the
/// file's `lb_item_template` (`lb_item_hotrect`, `target` 1) under it [observed: menu-xml.md
/// §10.1, the pause menu's column; design: one row stands for the six, MCM reads only the
/// first's `target`]. Whether it wrote anything (a fresh tree).
pub fn prepare_column(ui: &mut Ui, files: Option<&dyn fnv_ui::Source>) -> bool {
    use fnv_ui::value::Value;
    let Some(column) = ui.find_tile(COLUMN) else { return false };
    if ui.tile(column).get("childcount").is_some() {
        return false;
    }
    // The menu faded in, as the code does for a menu it shows (its file starts it at 0;
    // `super::vats_menu::write` likewise) [design].
    if let Some(menu) = ui.menu(START_MENU) {
        ui.set_trait(menu, "alpha", Value::Num(255.0));
    }
    ui.set_trait(column, "childcount", Value::Num(8.0));
    ui.set_trait(column, "_alpha", Value::Num(255.0));
    ui.set_trait(column, "_enabled", Value::Num(1.0));
    if ui.find_tile(&format!("{COLUMN}/lb_item_hotrect")).is_none() {
        let empty = fnv_ui::MemSource::default();
        if let Some(row) = ui.add_code_tile_from_template(files.unwrap_or(&empty), COLUMN, "lb_item_template", None) {
            ui.set_trait(row, "target", Value::Num(1.0));
        }
    }
    true
}

/// Leave the Mods page: unload `StartMenu` so `OnMenuClose 1013` handlers see the start
/// menu closed (and a subsequent Pause open or return to the Mods page rebuilds a fresh
/// `StartMenu` tree without stale MCM or MCM Extender traits), send JIP's close handlers
/// for `menus::START`, and reset [`ModsPage`] [design: issue #3916].
pub fn close(game: &mut fnv_game::Game<'_>, page: &mut ModsPage) {
    if game.cfg.native_mcm {
        fnv_game::mcm_driver::McmDriver::close(game);
        game.page_menu_event(menus::START, false);
        *page = ModsPage::default();
        return;
    }
    if let Some(root) = game.ui_tree.menu(START_MENU) {
        game.ui_tree.unload_tile(root);
    }
    game.page_menu_event(menus::START, false);
    *page = ModsPage::default();
}

/// Whether a `StartMenu` mod overlay has taken over Pause on `Page::Main`:
/// - Modern Help Menu (`StartMenu/_HelpMenu+Visible > 0`), even before `prepare_column`; or
/// - a modded `StartMenu` (`has_mod_added_tiles`) whose pause column was already prepared
///   (`childcount` set by [`prepare_column`]) and then disabled by a mod (`_enabled == 0`).
///
/// `_enabled` 0 alone is no sign of a mod: the original's file leaves it false and the code
/// writes 1 [observed: menu-xml.md §10.1], which here only [`prepare_column`] does (with
/// `childcount`). So it counts only on a start menu with a mod's tiles whose column was
/// made ready first; otherwise the unmodded pause menu lost every entry (#6798) [design:
/// #6800, #6837].
pub fn pause_overlay_active(ui: &Ui) -> bool {
    let Some(menu) = ui.menu(START_MENU) else { return false };
    if ui.get_float(HELP_MENU_VISIBLE).is_some_and(|v| v > 0.0) {
        return true;
    }
    let Some(column) = ui.find_tile(COLUMN) else { return false };
    ui.has_mod_added_tiles(menu)
        && ui.tile(column).get("childcount").is_some()
        && ui.get_float(&format!("{COLUMN}/_enabled")).is_some_and(|v| v == 0.0)
}

/// [design] Stacking level for `StartMenu` mod tiles: raised above Pause chrome (`MODS_Z`) on
/// `Page::Mods` or while an interactive `StartMenu` overlay is active on `Page::Main`.
pub fn pause_overlay_z(ui: Option<&Ui>, mods: bool) -> i32 {
    if mods || ui.is_some_and(pause_overlay_active) {
        MODS_Z
    } else {
        PAUSE_OVERLAY_Z
    }
}

/// [design] Close an active `StartMenu` Pause overlay on Escape: dispatches `OnMenuClick` on
/// [`HELP_MENU_BACK`] if present, clears [`HELP_MENU_VISIBLE`] and [`HELP_SEARCH_ACTIVE`] if
/// present on `StartMenu`, and restores `COLUMN/_enabled = 1`.
pub fn close_pause_overlay(game: &mut fnv_game::Game<'_>) {
    use fnv_ui::value::Value;
    if let Some(back) = game.ui_tree.find_tile(HELP_MENU_BACK) {
        let path = game.ui_tree.indexed_path_of(back);
        let id = fnv_game::ui_input::tile_id(&game.ui_tree, back);
        let name = game.ui_tree.indexed_name_of(back);
        game.jip_menu_click(START_MENU, &path, f64::from(menus::START), id, &name);
    }
    if let Some(root) = game.ui_tree.menu(START_MENU) {
        if game.ui_tree.get_float(HELP_MENU_VISIBLE).is_some() {
            game.ui_tree.set_trait(root, "_HelpMenu+Visible", Value::Num(0.0));
        }
        if game.ui_tree.get_float(HELP_SEARCH_ACTIVE).is_some() {
            game.ui_tree.set_trait(root, "_HelpMenu+Search", Value::Num(0.0));
        }
    }
    if let Some(column) = game.ui_tree.find_tile(COLUMN) {
        game.ui_tree.set_trait(column, "_enabled", Value::Num(1.0));
    }
    game.ui_tree.update_values();
}

/// [design] Ensure the code-owned `lb_item_hotrect` row exists under
/// `StartMenu/NOGLOW_BRANCH/main_container` with its `string` set to the `sHelp` game setting
/// (default `"Help"`) so pause-menu scripts hooking `lb_item_hotrect` find the Help entry
/// without polluting mod-tile detection (`Origin::Code`).
pub fn ensure_help_hotrect(game: &mut fnv_game::Game<'_>) -> Option<fnv_ui::TileId> {
    use fnv_ui::value::Value;
    let help_label = match game.world.setting_value("sHelp") {
        Some(fnv_sim::settings::Setting::Str(s)) => s.clone(),
        _ => "Help".to_string(),
    };
    let files = game.ui_files.as_deref().map(|f| f as &dyn fnv_ui::Source);
    let empty = fnv_ui::MemSource::default();
    let src = files.unwrap_or(&empty);
    let ui = &mut game.ui_tree;
    ui.find_tile(COLUMN)?;
    let tile = ui
        .find_tile(&format!("{COLUMN}/lb_item_hotrect"))
        .or_else(|| ui.add_code_tile_from_template(src, COLUMN, "lb_item_template", None))?;
    ui.set_trait(tile, "target", Value::Num(1.0));
    ui.set_trait(tile, "visible", Value::Num(1.0));
    ui.set_trait(tile, "string", Value::Str(help_label));
    Some(tile)
}

/// [design] Dispatch a JIP `OnMenuClick` on the Pause column's `Help` hotrect with
/// `GetActiveUIComponentFullName` focused on it. Returns the number of handlers invoked
/// (0 when unmodded).
pub fn click_pause_help(game: &mut fnv_game::Game<'_>) -> usize {
    let Some(tile) = ensure_help_hotrect(game) else {
        return 0;
    };
    game.ui_tree.update_values();
    game.ui_pointer.over = Some(tile);
    let path = game.ui_tree.indexed_path_of(tile);
    let id = fnv_game::ui_input::tile_id(&game.ui_tree, tile);
    let name = game.ui_tree.indexed_name_of(tile);
    game.jip_menu_click(START_MENU, &path, f64::from(menus::START), id, &name)
}

/// Drive the input to MCM's XML expression, which applies its own one-frame mask.
fn set_trigger_click(ui: &mut Ui, pressed: bool) {
    if let Some(trigger) = ui.find_tile(MCM_TRIGGER) {
        ui.set_trait(trigger, fnv_ui::input::CLICKED, fnv_ui::value::Value::Num(f64::from(u8::from(pressed))));
        ui.update_values();
    }
}

fn format_script_value(value: fnv_script::vm::Value) -> String {
    match value {
        fnv_script::vm::Value::Num(v) => v.to_string(),
        fnv_script::vm::Value::Ref(r) => format!("{r:#010x}"),
    }
}

fn quest_var(
    game: &fnv_game::Game<'_>,
    quest: fnv_sim::FormId,
    script: Option<fnv_sim::FormId>,
    name: &str,
) -> Option<String> {
    let script = script?;
    let idx = game.data.enabled_script(script)?.var_index(name)?;
    Some(format_script_value(game.var(fnv_game::game::InstKey::Quest { quest }, idx)))
}

/// [design] Format diagnostic context when MCM's window fails to open on the Mods page:
/// UI visibility/childcount plus `MCM` quest running state, `MCMInstalled` (global or
/// quest variable), `MCM` quest script variables `iInstallCheck` / `iMenu`, and whether
/// the `MCM` quest script is disabled (`SetScriptDisabled` or uncompiled/SCHR-disabled).
pub(crate) fn mcm_open_failure_details(game: &fnv_game::Game<'_>) -> String {
    let ui = &game.ui_tree;
    let read = |p: &str| ui.get_float(p).map_or_else(|| "none".to_string(), |v| v.to_string());
    let quest = game.data.by_edid(MCM_QUEST).filter(|q| game.data.quests.contains_key(q));
    let script = quest.and_then(|q| game.data.quests.get(&q)?.script);

    let running = match quest {
        Some(q) => game.quest_state(q).running.to_string(),
        None => "missing".to_string(),
    };
    let mcm_installed = game
        .world
        .forms
        .global_by_edid(MCM_INSTALLED)
        .and_then(|(id, _)| game.world.global(id).ok())
        .map(|v| v.to_string())
        .or_else(|| quest.and_then(|q| quest_var(game, q, script, MCM_INSTALLED)))
        .unwrap_or_else(|| "none".to_string());
    let install_check = quest
        .and_then(|q| quest_var(game, q, script, "iInstallCheck"))
        .unwrap_or_else(|| "none".to_string());
    let i_menu = quest
        .and_then(|q| quest_var(game, q, script, "iMenu"))
        .unwrap_or_else(|| "none".to_string());
    let script_disabled = match script {
        Some(s) => (game.is_script_disabled(s) || game.data.enabled_script(s).is_none()).to_string(),
        None => "missing".to_string(),
    };

    format!(
        "tiles: MCM's window did not open: MCM visible {}, its trigger visible {}, {COLUMN} childcount {}; \
         MCM quest running={running}, {MCM_INSTALLED}={mcm_installed}, iInstallCheck={install_check}, \
         iMenu={i_menu}, script_disabled={script_disabled}",
        read(&format!("{MCM}/visible")),
        read(&format!("{MCM_TRIGGER}/visible")),
        read(&format!("{COLUMN}/childcount")),
    )
}

/// One frame of the start menu's scripts under the Mods page: the column made ready
/// ([`prepare_column`]), MCM's trigger clicked at [`CLICK_AT`] if its window is not open,
/// then only the `MenuMode 1013` blocks run (`Game::page_tick`; no GameMode block, no game
/// time) and the open menu is left alone, so a box a block shows stays open [design: the
/// original runs them under its start menu, as MCM's mods expect, menu-xml.md §10;
/// NVForever's pause menu otherwise holds every script, `crate::script`]. The caller puts
/// the played world in the game first (`crate::script::with_world`).
pub fn tick(game: &mut fnv_game::Game<'_>, page: &mut ModsPage) {
    if game.cfg.native_mcm {
        if page.frames == 0 {
            *page = ModsPage::default();
            fnv_game::mcm_driver::McmDriver::open(game);
            game.page_menu_event(menus::START, true);
        }
        game.page_tick(menus::START);
        page.frames += 1;
        page.mcm_open = true;
        return;
    }
    if page.frames == 0 {
        *page = ModsPage::default();
        // JIP's menu-open handlers for the start menu, as the original's pause menu opens
        // (`Game::page_menu_event`); MCM Extender adds its menus to MCM's list there.
        let ran = game.page_menu_event(menus::START, true);
        let listed = game.data.by_edid(MCM_MODS).map(|l| fnv_game::functions::list_members(game, l).len());
        info!("tiles: the start menu's opening sent to {ran} JIP handlers; MCM's list of mods (MCMMods) holds {listed:?}");
    }
    let files = game.ui_files.as_deref().map(|f| f as &dyn fnv_ui::Source);
    if prepare_column(&mut game.ui_tree, files) {
        info!("tiles: {COLUMN}: the original's column traits written for MCM");
    }
    let listed = game.data.by_edid(MCM_MODS).map_or(0, |l| fnv_game::functions::list_members(game, l).len());
    let ui = &mut game.ui_tree;
    let open = |ui: &Ui| ui.get_float(&format!("{MCM}/_Menu")) == Some(1.0);
    // The click is held until MCM's window is open, at most [`CLICK_FOR`] frames: MCM skips
    // a click in the frame after it reset itself (its `_UnClick`) [observed: MCM's script
    // source; the original opened with `_clicked` left at 1, menu-xml.md §10.1]. Keep
    // asserting the native input while holding so UI reads can reevaluate the expression
    // with the current mask before MCM consumes it [design: mcm.md, First visit to Mods].
    if click_now(page, ui.find_tile(MCM_TRIGGER).is_some(), open(ui), listed) {
        set_trigger_click(ui, true);
        page.clicking = true;
        page.clicked_at = Some(page.frames);
        if listed > 0 {
            info!("tiles: MCM's trigger clicked: its window opens with the Mods page ({listed} mods in MCM's list, page frame {})", page.frames);
        } else {
            info!("tiles: MCM's trigger clicked with no mod in MCM's list after {WAIT_FOR} frames: its window opens with the Mods page");
        }
    } else if page.clicking && (open(ui) || page.clicked_at.is_some_and(|at| page.frames >= at + CLICK_FOR)) {
        if !open(ui) {
            bevy::prelude::warn!("{}", mcm_open_failure_details(game));
        }
        set_trigger_click(&mut game.ui_tree, false);
        page.clicking = false;
    } else if page.clicking {
        set_trigger_click(ui, true);
    }
    game.page_tick(menus::START);
    // Let go as soon as the window is open: a click held into the next frame is a second
    // click on the trigger, which closes MCM again (its script: `iMenu` 1 and the trigger
    // closes; the close resets its mod list's quest) [observed: MCM's script source].
    if page.clicking && open(&game.ui_tree) {
        set_trigger_click(&mut game.ui_tree, false);
        page.clicking = false;
    }
    if open(&game.ui_tree) {
        if !page.mcm_open {
            info!("tiles: MCM's window is open on the Mods page (visible {:?})", game.ui_tree.get_float(&format!("{MCM}/visible")));
        }
        page.mcm_open = true;
    } else if page.mcm_open && !page.closed {
        page.closed = true;
        info!("tiles: MCM's window closed: the Mods page closes");
    }
    page.text_input = text_input_active(&game.ui_tree);
    page.frames += 1;
}

#[cfg(test)]
mod first_open_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_ui::MemSource;

    #[test]
    fn the_click_waits_for_a_mod_in_mcms_list() {
        let at = |frames| ModsPage { frames, ..Default::default() };
        assert!(!click_now(&at(CLICK_AT - 1), true, false, 1), "before the first frames are done");
        assert!(click_now(&at(CLICK_AT), true, false, 1), "a mod registered: clicked at once");
        assert!(!click_now(&at(CLICK_AT + 30), true, false, 0), "an empty list (after a load): waits");
        assert!(click_now(&at(CLICK_AT + 31), true, false, 1), "clicked once the mod registers");
        assert!(click_now(&at(CLICK_AT + WAIT_FOR), true, false, 0), "a list no mod fills: clicked after the wait");
        assert!(!click_now(&at(CLICK_AT), false, false, 1), "no trigger");
        assert!(!click_now(&at(CLICK_AT), true, true, 1), "the window already open");
        let clicked = ModsPage { frames: CLICK_AT + 5, clicked_at: Some(CLICK_AT), ..Default::default() };
        assert!(!click_now(&clicked, true, false, 1), "one click a page");
    }

    #[test]
    fn the_entry_needs_the_switch_and_a_mods_tiles() {
        let on = super::super::vanilla::TileMenus { start: true, ..Default::default() };
        let off = super::super::vanilla::TileMenus::default();
        let path = r"menus\options\start_menu.xml";
        let vanilla = r#"<menu name="StartMenu"> <rect name="Panel"/> </menu>"#;
        let mut kept = None;
        let mut ui = Ui::new();
        assert!(!available(on, &ui, None, &mut kept), "no start menu");
        // The vanilla file from the archive: no mod's tiles.
        let src = MemSource::default().with(path, vanilla);
        ui.load_menu(&src, path).unwrap();
        assert!(!available(on, &ui, Some(&src), &mut kept));
        // A mod's tile injected into it.
        assert!(ui.inject_text(&src, "StartMenu", r#"<rect name="MCM"/>"#));
        assert!(available(on, &ui, Some(&src), &mut kept));
        assert!(!available(off, &ui, Some(&src), &mut kept), "the switch off");
    }

    /// #6798: the original's start menu (its column's `_enabled` left false, no mod's tiles)
    /// is no overlay, nor is a modded one whose column was never made ready; a mod turning
    /// off the column [`prepare_column`] enabled is.
    #[test]
    fn only_a_mod_turning_off_the_ready_column_is_a_pause_overlay() {
        let path = r"menus\options\start_menu.xml";
        let vanilla = r#"<menu name="StartMenu">
            <rect name="NOGLOW_BRANCH"> <rect name="main_container"> <_enabled>&false;</_enabled> </rect> </rect>
        </menu>"#;
        let src = MemSource::default().with(path, vanilla);
        let mut ui = Ui::new();
        assert!(!pause_overlay_active(&ui), "no start menu");
        ui.load_menu(&src, path).unwrap();
        ui.update();
        assert_eq!(ui.get_float(&format!("{COLUMN}/_enabled")), Some(0.0), "the file leaves the column off");
        assert!(!pause_overlay_active(&ui), "the original's start menu is no overlay");
        // A mod's tile (MCM's), the column not made ready yet: still none.
        assert!(ui.inject_text(&src, "StartMenu", r#"<rect name="MCM"/>"#));
        ui.update();
        assert!(!pause_overlay_active(&ui), "a modded start menu before the column is ready");
        // Made ready (`_enabled` 1), then a mod's overlay turns the column off.
        assert!(prepare_column(&mut ui, Some(&src)));
        ui.update();
        assert!(!pause_overlay_active(&ui), "the column on");
        let column = ui.find_tile(COLUMN).unwrap();
        ui.set_trait(column, "_enabled", fnv_ui::value::Value::Num(0.0));
        ui.update();
        assert!(pause_overlay_active(&ui), "a mod turned the ready column off");
    }

    #[test]
    fn a_loose_reskin_of_the_start_menu_is_no_mods_page() {
        let on = super::super::vanilla::TileMenus { start: true, ..Default::default() };
        let path = r"menus\options\start_menu.xml";
        let vanilla = r#"<menu name="StartMenu"> <rect name="Panel"/> </menu>"#;
        // A UI overhaul's loose copy: the same tiles, other looks.
        let reskin = MemSource::default().with_loose_over(path, r#"<menu name="StartMenu"> <rect name="Panel"> <width>300</width> </rect> </menu>"#, vanilla);
        let mut ui = Ui::new();
        ui.load_menu(&reskin, path).unwrap();
        assert!(ui.has_mod_added_tiles(ui.menu(START_MENU).unwrap()), "the loose file's tiles count as loose");
        assert!(!available(on, &ui, Some(&reskin), &mut None));
        // A loose copy that adds a tile of its own.
        let added = MemSource::default().with_loose_over(path, r#"<menu name="StartMenu"> <rect name="Panel"/> <rect name="ModPage"/> </menu>"#, vanilla);
        let mut ui = Ui::new();
        ui.load_menu(&added, path).unwrap();
        assert!(available(on, &ui, Some(&added), &mut None));
    }

    #[test]
    fn close_unloads_start_menu_before_close_event_and_resets_page() {
        let mut state = crate::script::ScriptState::over_no_plugins();
        let game = &mut state.rt.as_mut().unwrap().game;
        let src = MemSource::default()
            .with(r"menus\main\hud_main_menu.xml", r#"<menu name="HUDMainMenu"><class>&HUDMainMenu;</class><_CloseVis>0</_CloseVis></menu>"#)
            .with(r"menus\options\start_menu.xml", r#"<menu name="StartMenu"><class>&StartMenu;</class><visible>1</visible><_MCMExt+Init>1</_MCMExt+Init></menu>"#);
        game.ui_tree.load_menu(&src, r"menus\main\hud_main_menu.xml").unwrap();
        game.ui_tree.load_menu(&src, r"menus\options\start_menu.xml").unwrap();
        game.ui_tree.update();
        assert!(game.ui_tree.menu(START_MENU).is_some());

        game.run_query(
            "Begin Function { }\nSetOnMenuCloseEventHandler (begin function {int i}\nSetUIFloat \"HUDMainMenu/_CloseVis\" (GetUIFloatAlt \"StartMenu\\visible\")\nend) 1 1013\nEnd\n",
            Default::default(),
        )
        .unwrap();

        let mut page = ModsPage { frames: 5, mcm_open: true, closed: false, clicking: true, clicked_at: Some(3), text_input: true };
        close(game, &mut page);

        assert!(game.ui_tree.menu(START_MENU).is_none(), "StartMenu must be unloaded on close");
        assert_eq!(page, ModsPage::default(), "ModsPage must reset to default");
        assert_eq!(
            game.ui_tree.get_float("HUDMainMenu/_CloseVis"),
            Some(-999.0),
            "OnMenuClose 1013 handler must observe StartMenu already unloaded"
        );
    }

    #[test]
    fn text_input_tracks_search_focus_and_extended_dik_keys_resolve() {
        let mut state = crate::script::ScriptState::over_no_plugins();
        let game = &mut state.rt.as_mut().unwrap().game;
        let src = MemSource::default().with(
            r"menus\options\start_menu.xml",
            r#"<menu name="StartMenu"><class>&StartMenu;</class><_MCMExt+Search>0</_MCMExt+Search><_HelpMenu+Search>0</_HelpMenu+Search></menu>"#,
        );
        game.ui_tree.load_menu(&src, r"menus\options\start_menu.xml").unwrap();
        game.ui_tree.update();

        let mut page = ModsPage::default();
        tick(game, &mut page);
        assert!(!page.text_input, "search inactive when trait is 0");

        let root = game.ui_tree.menu(START_MENU).unwrap();
        game.ui_tree.set_trait(root, "_MCMExt+Search", fnv_ui::value::Value::Num(1.0));
        game.ui_tree.update();
        tick(game, &mut page);
        assert!(page.text_input, "search active when StartMenu/_MCMExt+Search == 1");

        game.ui_tree.set_trait(root, "_MCMExt+Search", fnv_ui::value::Value::Num(2.0));
        game.ui_tree.update();
        tick(game, &mut page);
        assert!(!page.text_input, "search inactive again after Enter sets trait to 2");

        game.ui_tree.set_trait(root, "_HelpMenu+Search", fnv_ui::value::Value::Num(1.0));
        game.ui_tree.update();
        assert!(text_input_active(&game.ui_tree), "search active when StartMenu/_HelpMenu+Search == 1");

        // Navigation, editing, and numpad DirectInput scancodes must resolve.
        use bevy::prelude::KeyCode;
        for (dik, expected) in [
            (0x47, KeyCode::Numpad7),
            (0x48, KeyCode::Numpad8),
            (0x49, KeyCode::Numpad9),
            (0x4A, KeyCode::NumpadSubtract),
            (0x4B, KeyCode::Numpad4),
            (0x4C, KeyCode::Numpad5),
            (0x4D, KeyCode::Numpad6),
            (0x4E, KeyCode::NumpadAdd),
            (0x4F, KeyCode::Numpad1),
            (0x50, KeyCode::Numpad2),
            (0x51, KeyCode::Numpad3),
            (0x52, KeyCode::Numpad0),
            (0x53, KeyCode::NumpadDecimal),
            (0x9C, KeyCode::NumpadEnter),
            (0xB5, KeyCode::NumpadDivide),
            (0xC7, KeyCode::Home),
            (0xCF, KeyCode::End),
            (0xD2, KeyCode::Insert),
            (0xD3, KeyCode::Delete),
        ] {
            assert_eq!(crate::bindings::dik_key(dik), Some(expected), "DIK 0x{dik:02X}");
        }
    }

    fn mcm_test_state() -> crate::script::ScriptState {
        use fnv_game::data::Compiled;
        use fnv_game::quest::QuestDef;
        use fnv_script::ir::Program;
        use fnv_script::unit::{Header, ScriptKind, ScriptUnit, UnitOwner, VarDecl, VarType};
        use fnv_sim::FormId;

        const QUEST_ID: FormId = FormId(0x0100_0800);
        const SCRIPT_ID: FormId = FormId(0x0100_0801);

        crate::script::ScriptState::over_plugins_with(&[], |d| {
            let unit = ScriptUnit {
                plugin: "TestMCM.esp".into(),
                owner: UnitOwner::Script { form: SCRIPT_ID.0 },
                kind: ScriptKind::Quest,
                header: Header { flags: 1, variable_count: 3, ..Default::default() },
                variables: vec![
                    VarDecl { index: 1, name: "iInstallCheck".into(), ty: VarType::Int },
                    VarDecl { index: 2, name: "iMenu".into(), ty: VarType::Int },
                    VarDecl { index: 3, name: "MCMInstalled".into(), ty: VarType::Int },
                ],
                refs: Vec::new(),
                has_scda: true,
                bytes: Vec::new(),
                source: None,
            };
            let idx = d.units.len();
            d.units.push(Compiled::new(unit, Program::default(), 0));
            d.scripts.insert(SCRIPT_ID, idx);
            d.edids.insert("mcm".into(), QUEST_ID);
            d.quests.insert(
                QUEST_ID,
                QuestDef {
                    form: QUEST_ID,
                    edid: Some("MCM".into()),
                    script: Some(SCRIPT_ID),
                    ..Default::default()
                },
            );
        })
    }

    #[test]
    fn mcm_open_failure_details_reports_missing_stopped_running_and_disabled_states() {
        use fnv_game::game::InstKey;
        use fnv_script::vm::Value;
        use fnv_sim::FormId;

        // (a) Missing MCM quest.
        let missing_state = crate::script::ScriptState::over_no_plugins();
        let missing_msg = mcm_open_failure_details(&missing_state.rt.as_ref().unwrap().game);
        assert!(missing_msg.contains("MCM quest running=missing"), "{missing_msg}");
        assert!(missing_msg.contains("MCMInstalled=none"), "{missing_msg}");
        assert!(missing_msg.contains("iInstallCheck=none"), "{missing_msg}");
        assert!(missing_msg.contains("iMenu=none"), "{missing_msg}");
        assert!(missing_msg.contains("script_disabled=missing"), "{missing_msg}");

        // (b) Stopped MCM quest with default vars (0).
        let mut state = mcm_test_state();
        let quest_id = FormId(0x0100_0800);
        let script_id = FormId(0x0100_0801);
        let game = &mut state.rt.as_mut().unwrap().game;
        let stopped_msg = mcm_open_failure_details(game);
        assert!(stopped_msg.contains("MCM quest running=false"), "{stopped_msg}");
        assert!(stopped_msg.contains("MCMInstalled=0"), "{stopped_msg}");
        assert!(stopped_msg.contains("iInstallCheck=0"), "{stopped_msg}");
        assert!(stopped_msg.contains("iMenu=0"), "{stopped_msg}");
        assert!(stopped_msg.contains("script_disabled=false"), "{stopped_msg}");

        // (c) Running MCM quest with populated vars and SetScriptDisabled toggled.
        assert!(game.start_quest(quest_id));
        let key = InstKey::Quest { quest: quest_id };
        game.store(key, Some(script_id), 1, Value::Num(2.0), "test", true);
        game.store(key, Some(script_id), 2, Value::Num(1.0), "test", true);
        game.store(key, Some(script_id), 3, Value::Num(1.0), "test", true);
        let running_msg = mcm_open_failure_details(game);
        assert!(running_msg.contains("MCM quest running=true"), "{running_msg}");
        assert!(running_msg.contains("MCMInstalled=1"), "{running_msg}");
        assert!(running_msg.contains("iInstallCheck=2"), "{running_msg}");
        assert!(running_msg.contains("iMenu=1"), "{running_msg}");
        assert!(running_msg.contains("script_disabled=false"), "{running_msg}");

        // Disabling the MCM quest script via SetScriptDisabled flips script_disabled=true.
        fnv_extender::nvse::call(
            game,
            &Default::default(),
            "setscriptdisabled",
            None,
            &[fnv_script::vm::XVal::Ref(script_id.0), fnv_script::vm::XVal::Num(1.0)],
        )
        .unwrap()
        .unwrap();
        let disabled_msg = mcm_open_failure_details(game);
        assert!(disabled_msg.contains("MCM quest running=true"), "{disabled_msg}");
        assert!(disabled_msg.contains("script_disabled=true"), "{disabled_msg}");
    }

    #[test]
    fn pause_help_hotrect_exists_and_dispatches_on_menu_click() {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |s: &str| [s.as_bytes(), &[0]].concat();
        let rec = |sig: &[u8; 4], fid: u32, subs: &[Subrecord]| {
            let p = write_subrecords(subs);
            [&sig[..], &(p.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &p].concat()
        };
        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let tp = write_subrecords(&[sub(b"HEDR", hedr)]);
        let tes4 = [&b"TES4"[..], &(tp.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &tp].concat();
        let gmst = rec(b"GMST", 0x900, &[sub(b"EDID", z("sHelp")), sub(b"DATA", z("Help"))]);
        let grup = [&b"GRUP"[..], &((24 + gmst.len()) as u32).to_le_bytes(), &b"GMST"[..], &0i32.to_le_bytes(), &[0; 8], &gmst].concat();
        let plugin = fnv_esm::Plugin::parse(&[tes4, grup].concat(), "HelpGmst.esm".into()).unwrap();

        let mut state = crate::script::ScriptState::over_plugins(&[plugin]);
        let game = &mut state.rt.as_mut().unwrap().game;
        let src = MemSource::default().with(
            r"menus\options\start_menu.xml",
            r#"<menu name="StartMenu">
                <class>&StartMenu;</class>
                <_HelpClicks>0</_HelpClicks>
                <_HelpMenuId>0</_HelpMenuId>
                <_HelpTileId>0</_HelpTileId>
                <_HelpMenu+Visible>0</_HelpMenu+Visible>
                <rect name="NOGLOW_BRANCH">
                    <rect name="main_container">
                        <template name="lb_item_template">
                            <hotrect name="lb_item_hotrect">
                                <id>42</id>
                                <target>1</target>
                                <string></string>
                            </hotrect>
                        </template>
                    </rect>
                </rect>
            </menu>"#,
        );
        game.ui_tree.load_menu(&src, r"menus\options\start_menu.xml").unwrap();
        game.ui_tree.update();

        let mut vanilla_ui = Ui::new();
        let vanilla_src = MemSource::default().with(
            r"menus\options\start_menu.xml",
            r#"<menu name="StartMenu"><class>&StartMenu;</class><rect name="NOGLOW_BRANCH"><rect name="main_container"></rect></rect></menu>"#,
        );
        vanilla_ui.load_menu(&vanilla_src, r"menus\options\start_menu.xml").unwrap();
        vanilla_ui.update();
        assert!(!help_overlay_installed(&vanilla_ui), "unmodded vanilla StartMenu has no Help overlay");

        let tile = ensure_help_hotrect(game).expect("Help hotrect created under main_container");
        game.ui_tree.update_values();
        assert!(help_overlay_installed(&game.ui_tree), "mod-installed Help overlay trait is detected");
        assert!(!pause_overlay_active(&game.ui_tree), "overlay inactive on initial Pause");
        assert_eq!(pause_overlay_z(Some(&game.ui_tree), false), PAUSE_OVERLAY_Z);
        assert_eq!(
            game.ui_tree.get_string("StartMenu/NOGLOW_BRANCH/main_container/lb_item_hotrect/string").as_deref(),
            Some("Help"),
        );
        assert!(
            !available(
                super::super::vanilla::TileMenus { start: true, ..Default::default() },
                &game.ui_tree,
                Some(&src),
                &mut None,
            ),
            "code-owned Help hotrect must not trigger ModsEntry on vanilla StartMenu"
        );
        assert_eq!(fnv_game::ui_input::tile_id(&game.ui_tree, tile), 42.0);

        game.run_query(
            r#"Begin Function { }
SetOnMenuClickEventHandler (begin function {int iMenuID, int iTileID, string_var sTileName}
    if eval sTileName == "lb_item_hotrect" && GetUIString (GetActiveUIComponentFullName + "/string") == GetStringSetting "sHelp"
        SetUIFloat "StartMenu/_HelpClicks" ((GetUIFloat "StartMenu/_HelpClicks") + 1)
        SetUIFloat "StartMenu/_HelpMenuId" iMenuID
        SetUIFloat "StartMenu/_HelpTileId" iTileID
        SetUIFloatAlt "StartMenu/_HelpMenu+Visible" 1
    endif
end) 1 "StartMenu\NOGLOW_BRANCH\main_container\lb_item_hotrect"
End
"#,
            Default::default(),
        )
        .unwrap();

        let ran = click_pause_help(game);
        assert_eq!(ran, 1);
        assert_eq!(game.ui_tree.get_float("StartMenu/_HelpClicks"), Some(1.0));
        assert_eq!(game.ui_tree.get_float("StartMenu/_HelpMenuId"), Some(1013.0));
        assert_eq!(game.ui_tree.get_float("StartMenu/_HelpTileId"), Some(42.0));
        assert!(pause_overlay_active(&game.ui_tree), "Help overlay activates after click");
        assert_eq!(pause_overlay_z(Some(&game.ui_tree), false), MODS_Z, "active Help overlay elevates above Pause chrome");

        close_pause_overlay(game);
        assert!(!pause_overlay_active(&game.ui_tree), "close_pause_overlay cleanly dismisses Help overlay");
        assert_eq!(pause_overlay_z(Some(&game.ui_tree), false), PAUSE_OVERLAY_Z);
    }

    #[test]
    fn pause_overlay_active_guards_vanilla_disabled_column_default() {
        use fnv_ui::{MemSource, Ui};
        use fnv_ui::value::Value;

        let xml = r#"<menu name="StartMenu">
            <class>&StartMenu;</class>
            <_HelpMenu+Visible>0</_HelpMenu+Visible>
            <rect name="NOGLOW_BRANCH">
                <rect name="main_container">
                    <_enabled>&false;</_enabled>
                    <template name="lb_item_template">
                        <hotrect name="lb_item_hotrect"><string></string></hotrect>
                    </template>
                </rect>
            </rect>
        </menu>"#;
        let src = MemSource::default().with(r"menus\options\start_menu.xml", xml);

        // 1. Unmodded StartMenu with default `<_enabled>&false;</_enabled>` must stay inactive.
        let mut ui = Ui::new();
        ui.load_menu(&src, r"menus\options\start_menu.xml").unwrap();
        ui.update();
        assert_eq!(ui.get_float(&format!("{COLUMN}/_enabled")), Some(0.0));
        assert!(
            !pause_overlay_active(&ui),
            "unmodded StartMenu with default _enabled=0 must not trigger pause_overlay_active"
        );

        // 2. Modern Help Menu (`HELP_MENU_VISIBLE > 0`) activates even before `prepare_column`.
        ui.set_float(HELP_MENU_VISIBLE, 1.0);
        ui.update_values();
        assert!(
            pause_overlay_active(&ui),
            "Modern Help Menu visible trait must activate even before prepare_column"
        );
        ui.set_float(HELP_MENU_VISIBLE, 0.0);
        ui.update_values();
        assert!(!pause_overlay_active(&ui));

        // 3. Modded StartMenu (`<rect name="MCM"/>`) BEFORE `prepare_column` stays inactive.
        assert!(ui.inject_text(&src, START_MENU, r#"<rect name="MCM"/>"#));
        ui.update();
        assert!(ui.has_mod_added_tiles(ui.menu(START_MENU).unwrap()));
        assert!(
            !pause_overlay_active(&ui),
            "modded StartMenu before prepare_column (no childcount) must stay inactive"
        );

        // 4. Modded StartMenu AFTER `prepare_column` (childcount set, _enabled=1):
        //    inactive while _enabled=1, active once a mod sets _enabled=0.
        assert!(prepare_column(&mut ui, Some(&src)));
        ui.update_values();
        assert!(!pause_overlay_active(&ui), "prepared column with _enabled=1 is inactive");

        let col = ui.find_tile(COLUMN).unwrap();
        ui.set_trait(col, "_enabled", Value::Num(0.0));
        ui.update_values();
        assert!(
            pause_overlay_active(&ui),
            "modded StartMenu after prepare_column with _enabled=0 must activate pause_overlay_active"
        );
    }
}
