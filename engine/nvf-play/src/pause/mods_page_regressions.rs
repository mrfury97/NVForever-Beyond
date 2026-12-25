//! The pause menu's Mods page (MCM) went blank nine times for nine reasons (issue #7901):
//! one test per reason here, each asserting what the page shows (MCM's window open, the
//! registered mods' rows listed, a mod's options on their rows), so any of them coming back
//! fails a test on every machine, with no game data and no mod files.
//!
//! The stand-in for an MCM load order is our own, written for these tests in the shape
//! docs/spec-notes/mcm.md and menu-xml.md §10 describe (no mod's file copied):
//!
//! - **`MCMRegress.esp`**: the quest `MCM` (start game enabled) whose `MenuMode 1013`
//!   block plays MCM's part: it shows its trigger only beside the original's column of
//!   eight, opens its window on a click of the trigger when its list `MCMMods` has members
//!   (it stops at "no MCM mods" otherwise), and lists one row per member; the quest
//!   `McmRegressMod` (start game enabled), an MCM mod in Just Assorted Mods' way: it adds
//!   its item to `MCMMods` after `McmRegressDelay` seconds of the start menu's frames,
//!   keeps that it did in a saved variable, and fills its page with one option whose value
//!   it keeps; and `McmRegressJsonLoop`, a function script standing for MCM Extender's
//!   menu-mode main loop that fills a JSON menu's page.
//! - **The menu files**: an archived `start_menu.xml` in the original's shape (the column
//!   `NOGLOW_BRANCH/main_container`, `_enabled` false, its row template, menu-xml.md
//!   §10.1), Vanilla UI Plus's kind of `globals.xml` (`_Has360Controller` 1), and MCM's
//!   window as a loose file that a UIO list injects into `StartMenu`.
//!
//! Each frame of a visit is what the engine does under the Mods page: the menu files'
//! sync and the controller trait (`crate::tiles::MenuFiles::write`), then
//! `crate::tiles::mods::tick`; leaving is `crate::tiles::mods::close`. A load is
//! `Runtime::restore_save` after `script::start_menu_frames`, as a run that begins in a
//! save does (`crate::script`).
//!
//! | test | report | cause | fixed by |
//! |---|---|---|---|
//! | [`a_mods_value_set_on_its_page_takes_and_is_kept_through_a_load`] | #2298 | pointer clicks taken for a controller's, option rows from bracketless sources | #2299 |
//! | [`a_load_keeps_mcms_list_and_the_click_waits_for_a_late_mod`] | #2944 | registration timing after a load | #2946 |
//! | [`a_save_from_before_mcm_loads_with_mcm_running`] | #3283, #4722 | plugins added since the save | #2946 (#3293, #4739 smoke only) |
//! | [`uio_injects_mcm_once_and_it_opens_on_every_visit`] | #3916 | UIO applied again on each open | #3936, #4403 |
//! | [`a_close_handlers_reset_quest_leaves_mcm_running`] | #3916 (#1232) | ResetQuest stopping the MCM quest | #3936 (undoing #1244) |
//! | [`the_first_visit_presses_the_triggers_own_input`] | #5446 | trigger input on the first visit | #5466 |
//! | [`a_json_menus_page_fills_from_a_menu_mode_main_loop_callback`] | #5900 | menu-mode callbacks not run | #5905 |
//! | [`a_save_holding_mcm_stopped_loads_with_mcm_running`] | #6455 | stale state kept in the save | #6458 |
//! | [`the_unmodded_pause_menu_draws_its_column`] | #6798 | a mod-overlay fix hid the unmodded pause menu | #6800 |

use super::*;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::tiles::mods::{self as mods, ModsPage};
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::game::GameSnapshot;
use fnv_game::ui_loading;
use fnv_sim::FormId;
use fnv_ui::MemSource;

/// Plugin 1 of the load order (`Base.esm` is 0): its forms read `0x01xxxxxx`.
const MOD_INDEX: f64 = 1.0;
const DELAY: FormId = FormId(0x0100_0800);
const MCM_MODS: FormId = FormId(0x0100_0801);
const ITEM: FormId = FormId(0x0100_0802);
const JSON_ITEM: FormId = FormId(0x0100_0803);
const MCM_SCRIPT: u32 = 0x810;
const MCM_QUEST: FormId = FormId(0x0100_0811);
const MOD_SCRIPT: u32 = 0x820;
const MOD_QUEST: FormId = FormId(0x0100_0821);
const JSON_LOOP: u32 = 0x830;

/// MCM's part: its trigger beside the column of eight, its window on a click of the trigger
/// when `MCMMods` has members, a row per member while it is open, and the column turned
/// off behind it [design: the shape of mcm.md's "First visit to Mods" and menu-xml.md
/// §10.1; our own script]. A start menu built anew shows its window shut, and so does
/// this script then.
const MCM_SOURCE: &str = r#"scn McmRegressMenuScript
short iMenu
short iCount

Begin MenuMode 1013
  if GetUIFloat "StartMenu/NOGLOW_BRANCH/main_container/childcount" != 8
    return
  endif
  SetUIFloat "StartMenu/MCM/MCM_Trigger/visible" 1
  if iMenu == 1 && GetUIFloat "StartMenu/MCM/_Menu" == 0
    set iMenu to 0
  endif
  if iMenu == 0
    SetUIFloat "StartMenu/MCM/_UnClick" 0
    if GetUIFloat "StartMenu/MCM/MCM_Trigger/_clicked" == 1
      set iCount to ListGetCount MCMMods
      if iCount > 0
        set iMenu to 1
        SetUIFloat "StartMenu/MCM/_Menu" 1
        SetUIFloat "StartMenu/MCM/visible" 1
        SetUIFloat "StartMenu/MCM/_UnClick" 1
        SetUIFloat "StartMenu/NOGLOW_BRANCH/main_container/_enabled" 0
      endif
    endif
  endif
  if iMenu == 1
    set iCount to ListGetCount MCMMods
    SetUIFloat "StartMenu/MCM/_Count" iCount
    if iCount >= 1
      SetUIFloat "StartMenu/MCM/MCM_ModList/Mod1/_enable" 1
    endif
    if iCount >= 2
      SetUIFloat "StartMenu/MCM/MCM_ModList/Mod2/_enable" 1
    endif
  endif
End
"#;

/// An MCM mod: it joins MCM's list after `McmRegressDelay` seconds of the start menu's
/// frames and keeps that it did (`iListed`, saved, as Just Assorted Mods keeps its timer,
/// issue #2944); on its page one option, whose value a pointer's entry sets unless MCM is in
/// controller mode (`_AltInput`), kept in `fValue` [design: the guide-style page of
/// `crates/fnv-game/tests/ui_mcm.rs`; our own script].
const MOD_SOURCE: &str = r#"scn McmRegressModScript
float fTimer
short iListed
float fValue

Begin MenuMode 1013
  if iListed == 0
    set fTimer to fTimer + GetSecondsPassed
    if fTimer >= McmRegressDelay
      ListAddForm MCMMods McmRegressItem
      set iListed to 1
    endif
  endif
  if GetUIFloat "StartMenu/MCM/_ActiveMod" != GetSelfModIndex
    return
  endif
  SetUIString "StartMenu/MCM/MCM_Options/Option1/_title" "Regression option"
  SetUIFloat "StartMenu/MCM/MCM_Options/Option1/_enable" 1
  SetUIString "StartMenu/MCM/MCM_Options/Option2/_title" "Second option"
  SetUIFloat "StartMenu/MCM/MCM_Options/Option2/_enable" 1
  if GetUIFloat "StartMenu/MCM/_NewValue" == 1
    if GetUIFloat "StartMenu/MCM/_AltInput" == 0
      set fValue to GetUIFloat "StartMenu/MCM/_Value"
    endif
    SetUIFloat "StartMenu/MCM/_NewValue" 0
  endif
  SetUIFloat "StartMenu/MCM/MCM_Options/Option1/_value" fValue
End
"#;

/// MCM Extender's kind of JSON menu: a menu-mode main-loop callback answers MCM's `_Reset`
/// for the mod index 255 the extender gives its menus [observed: issue #5900, MCM
/// Extender's MenuLoop.gek acts while `_ActiveMod` is 255; our own script].
const JSON_SOURCE: &str = r#"scn McmRegressJsonLoop
Begin Function { }
  if GetUIFloat "StartMenu/MCM/_ActiveMod" == 255
    if GetUIFloat "StartMenu/MCM/_Reset" == 1
      SetUIString "StartMenu/MCM/MCM_Options/Option1/_title" "JSON option"
      SetUIFloat "StartMenu/MCM/MCM_Options/Option1/_enable" 1
      SetUIFloat "StartMenu/MCM/_Reset" 0
    endif
  endif
End
"#;

pub(super) fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}

pub(super) fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

pub(super) fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    [&sig[..], &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
}

pub(super) fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
}

fn tes4() -> Vec<u8> {
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let payload = write_subrecords(&[sub(b"HEDR", hedr)]);
    [&b"TES4"[..], &(payload.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
}

/// A script record run from its source: its compiled bytes call an opcode no function has
/// (as bytes compiled with the script extender loaded may), so NVForever compiles the
/// source (`fnv_game::source_compile`), the way `crates/fnv-game/tests/ui_mcm.rs` does.
/// `kind` 1 a quest script, 0 an object (function) script; `vars` (index, name, 1 integer).
pub(super) fn scpt(id: u32, edid: &str, kind: u16, vars: &[(u32, &str, u8)], source: &str) -> Vec<u8> {
    let st = |op: u16, body: &[u8]| [op.to_le_bytes().to_vec(), (body.len() as u16).to_le_bytes().to_vec(), body.to_vec()].concat();
    let unknown = st(0x7FFF, &0u16.to_le_bytes());
    let end = st(0x11, &[]);
    let begin = [0u16.to_le_bytes().to_vec(), ((unknown.len() + end.len()) as u32).to_le_bytes().to_vec()].concat();
    let scda = [st(0x1D, &[]), st(0x10, &begin), unknown, end].concat();
    let schr = [&[0u8; 4][..], &0u32.to_le_bytes(), &(scda.len() as u32).to_le_bytes(), &(vars.len() as u32).to_le_bytes(), &kind.to_le_bytes(), &1u16.to_le_bytes()].concat();
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SCHR", schr), sub(b"SCDA", scda)];
    for (i, name, ty) in vars {
        let slsd = [&i.to_le_bytes()[..], &[0; 12], &[*ty], &[0; 7]].concat();
        subs.push(sub(b"SLSD", slsd));
        subs.push(sub(b"SCVR", z(name)));
    }
    subs.push(sub(b"SCTX", source.as_bytes().to_vec()));
    record(b"SCPT", id, &subs)
}

/// A start-game-enabled quest with its script, run every frame (delay 0.01).
pub(super) fn qust(id: u32, edid: &str, script: u32) -> Vec<u8> {
    let data = [vec![1u8, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat();
    record(b"QUST", id, &[sub(b"EDID", z(edid)), sub(b"SCRI", script.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugins() -> [fnv_esm::Plugin; 2] {
    let glob = record(b"GLOB", DELAY.0 & 0xFF_FFFF, &[sub(b"EDID", z("McmRegressDelay")), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0.5f32.to_le_bytes().to_vec())]);
    let flst = record(b"FLST", MCM_MODS.0 & 0xFF_FFFF, &[sub(b"EDID", z("MCMMods"))]);
    let misc = |id: FormId, edid: &str, name: &str| record(b"MISC", id.0 & 0xFF_FFFF, &[sub(b"EDID", z(edid)), sub(b"FULL", z(name))]);
    let scripts = [
        scpt(MCM_SCRIPT, "McmRegressMenuScript", 1, &[(1, "iMenu", 1), (2, "iCount", 1)], MCM_SOURCE),
        scpt(MOD_SCRIPT, "McmRegressModScript", 1, &[(1, "fTimer", 0), (2, "iListed", 1), (3, "fValue", 0)], MOD_SOURCE),
        scpt(JSON_LOOP, "McmRegressJsonLoop", 0, &[], JSON_SOURCE),
    ]
    .concat();
    let quests = [qust(MCM_QUEST.0 & 0xFF_FFFF, "MCM", MCM_SCRIPT), qust(MOD_QUEST.0 & 0xFF_FFFF, "McmRegressMod", MOD_SCRIPT)].concat();
    let bytes = [
        tes4(),
        top(b"GLOB", &glob),
        top(b"FLST", &flst),
        top(b"MISC", &[misc(ITEM, "McmRegressItem", "Regression Mod"), misc(JSON_ITEM, "McmRegressJsonItem", "Regression JSON Mod")].concat()),
        top(b"SCPT", &scripts),
        top(b"QUST", &quests),
    ]
    .concat();
    [fnv_esm::Plugin::parse(&tes4(), "Base.esm".into()).unwrap(), fnv_esm::Plugin::parse(&bytes, "MCMRegress.esp".into()).unwrap()]
}

/// The original's start menu in its shape: the column MCM reads, its `_enabled` left false
/// and its row template [observed: menu-xml.md §10.1; our own file].
const START_MENU: &str = r#"<menu name="StartMenu">
    <class>&StartMenu;</class>
    <rect name="NOGLOW_BRANCH">
        <rect name="main_container">
            <_enabled>&false;</_enabled>
            <template name="lb_item_template">
                <hotrect name="lb_item_hotrect"> <target>0</target> <string></string> </hotrect>
            </template>
        </rect>
    </rect>
</menu>"#;

/// MCM's window: its trigger's `_clicked` is MCM's own one-frame mask over the input
/// (`clicked` less the window's `_UnClick`, menu-xml.md §10.1, mcm.md "First visit to
/// Mods"); `_AltInput` is controller mode, read through a bracketless source as Vanilla
/// UI Plus writes them (issue #2298); each option's `y` copies its row's from its parent,
/// bracketless too. Our own file.
const MCM_XML: &str = r#"<rect name="MCM">
    <visible>0</visible>
    <_Menu>0</_Menu> <_UnClick>1</_UnClick> <_Count>0</_Count>
    <_ActiveMod>0</_ActiveMod> <_Reset>0</_Reset> <_Value>0</_Value> <_NewValue>0</_NewValue>
    <_AltInput> <copy src="globals" trait="_Has360Controller"/> </_AltInput>
    <hotrect name="MCM_Trigger">
        <visible>0</visible>
        <_clicked>
            <copy src="me()" trait="clicked"/>
            <sub src="parent()" trait="_UnClick"/>
            <max>0</max>
            <min>1</min>
        </_clicked>
    </hotrect>
    <rect name="MCM_Options">
        <rect name="Option1"> <_rowY>40</_rowY> <_title></_title> <_enable>0</_enable> <_value>0</_value>
            <text name="title"> <y> <copy src="parent" trait="_rowY"/> </y> </text> </rect>
        <rect name="Option2"> <_rowY>80</_rowY> <_title></_title> <_enable>0</_enable> <_value>0</_value>
            <text name="title"> <y> <copy src="parent" trait="_rowY"/> </y> </text> </rect>
    </rect>
    <rect name="MCM_ModList">
        <hotrect name="Mod1"> <_enable>0</_enable> </hotrect>
        <hotrect name="Mod2"> <_enable>0</_enable> </hotrect>
    </rect>
</rect>"#;

const START_MENU_PATH: &str = r"menus\options\start_menu.xml";

/// The menu files: with `mcm`, MCM's window injected into the start menu by a UIO list
/// (loose, as a mod installs it) [documented: UIO's supported-file lists, the
/// `file::menu` line and its `?plugin` condition, ui_mcm.rs's shape].
fn files(mcm: bool) -> MemSource {
    let src = MemSource::default()
        .with(START_MENU_PATH, START_MENU)
        .with(r"menus\globals.xml", r#"<rect name="globals"> <_Has360Controller>1</_Has360Controller> </rect>"#);
    if mcm {
        src.with_loose(r"menus\prefabs\MCM\MCM.xml", MCM_XML).with("uio/public/mcm_regress.txt", "MCM\\MCM.xml::StartMenu\n?MCMRegress.esp")
    } else {
        src
    }
}

/// The menu files loaded into `g`, as `crate::tiles::MenuFiles::load` does at the start
/// and again after a load.
fn load_files(g: &mut fnv_game::Game<'_>, mcm_files: bool) {
    let src = files(mcm_files);
    let paths = src.files.keys().cloned().collect::<Vec<_>>();
    ui_loading::load(g, Box::new(src), paths);
}

/// A new game over the stand-in load order, its menu files loaded.
fn new_game(mcm_files: bool) -> ScriptState {
    let mut state = ScriptState::over_plugins(&plugins());
    let g = &mut state.rt.as_mut().unwrap().game;
    g.cfg.frame_seconds = 1.0 / 60.0;
    g.new_game();
    load_files(g, mcm_files);
    state
}

pub(super) fn game(state: &mut ScriptState) -> &mut fnv_game::Game<'static> {
    &mut state.rt.as_mut().unwrap().game
}

pub(super) fn sim(state: &ScriptState) -> SimState {
    let g = &state.rt.as_ref().unwrap().game;
    let (forms, refs) = (g.world.forms, g.world.placed);
    SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
}

/// A new game whose start menu's frames ran first, as `crate::script` runs them.
fn played(mcm_files: bool) -> ScriptState {
    let mut state = new_game(mcm_files);
    let mut sim = sim(&state);
    with_world(state.rt.as_mut().unwrap(), &mut sim, crate::script::start_menu_frames);
    state
}

/// A run that begins in `save`: a fresh game, the start menu's frames, then the save read
/// over it with its repairs (`Runtime::restore_save`) and the menu files loaded again, the
/// order `crate::script` keeps.
fn loaded(save: GameSnapshot) -> ScriptState {
    let mut state = new_game(true);
    let mut sim = sim(&state);
    let rt = state.rt.as_mut().unwrap();
    with_world(rt, &mut sim, crate::script::start_menu_frames);
    rt.restore_save(&mut sim, save).unwrap();
    rt.game.cfg.frame_seconds = 1.0 / 60.0;
    load_files(&mut rt.game, true);
    state
}

/// One frame of the engine under the Mods page: the menu files' sync with the pause menu
/// open and no controller (`crate::tiles::MenuFiles::write`), then the page's frame.
fn frame(g: &mut fnv_game::Game<'_>, page: &mut ModsPage) {
    ui_loading::sync(g, true, false);
    crate::tiles::write_has_controller(&mut g.ui_tree, false);
    mods::tick(g, page);
}

/// Frames of the page until MCM's window opens, at most the page's wait and hold; whether
/// it opened.
fn open_page(g: &mut fnv_game::Game<'_>, page: &mut ModsPage) -> bool {
    for _ in 0..mods::WAIT_FOR + 120 {
        frame(g, page);
        if page.mcm_open {
            return true;
        }
    }
    false
}

fn get(g: &fnv_game::Game<'_>, path: &str) -> Option<f64> {
    g.ui_tree.get_float(&format!("StartMenu/MCM/{path}"))
}

/// What the page shows: MCM's window open and visible, `listed` mods counted, one row each.
fn assert_lists(g: &fnv_game::Game<'_>, page: &ModsPage, listed: usize, when: &str) {
    assert!(page.mcm_open, "{when}: MCM's window opens: {}", mods::mcm_open_failure_details(g));
    assert_eq!(get(g, "_Menu"), Some(1.0), "{when}: MCM's window open");
    assert_eq!(get(g, "visible"), Some(1.0), "{when}: MCM's window shown");
    assert_eq!(get(g, "_Count"), Some(listed as f64), "{when}: the mods in MCM's list");
    for row in 1..=2 {
        let want = if row <= listed { 1.0 } else { 0.0 };
        assert_eq!(get(g, &format!("MCM_ModList/Mod{row}/_enable")), Some(want), "{when}: MCM's row {row}");
    }
}

fn listed(g: &fnv_game::Game<'_>) -> Vec<FormId> {
    fnv_game::functions::list_members(g, MCM_MODS)
}

/// Leave the page as the engine does, and the pause menu with it.
fn leave(g: &mut fnv_game::Game<'_>, page: &mut ModsPage) {
    mods::close(g, page);
    ui_loading::sync(g, false, false);
}

/// #2298 (fixed by #2299): a value entered on a mod's page did nothing and its options piled
/// up at the top. Vanilla UI Plus's `_Has360Controller` stayed at its file's 1, so MCM
/// (`_AltInput`) took the pointer for a controller and ignored the entry; and its
/// bracketless sources (`src="parent"`) read as tile names, so every option's title copied
/// a `y` of 0. Here the mod's page fills, its two options stand on their own rows, a value
/// entered with the pointer is taken, and the next visit after a load shows it.
#[test]
fn a_mods_value_set_on_its_page_takes_and_is_kept_through_a_load() {
    let mut state = played(true);
    let g = game(&mut state);
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 1, "the first visit");
    assert_eq!(g.ui_tree.get_float("globals()/_Has360Controller"), Some(0.0), "no controller connected");
    assert_eq!(get(g, "_AltInput"), Some(0.0), "MCM takes the pointer");

    // MCM picks the mod (its load index): its page fills, each option on its row.
    assert!(g.ui_tree.set_float("StartMenu/MCM/_ActiveMod", MOD_INDEX));
    frame(g, &mut page);
    assert_eq!(g.ui_tree.get_string("StartMenu/MCM/MCM_Options/Option1/_title").as_deref(), Some("Regression option"));
    assert_eq!(get(g, "MCM_Options/Option2/_enable"), Some(1.0));
    let y = |g: &fnv_game::Game<'_>, n: u32| get(g, &format!("MCM_Options/Option{n}/title/y"));
    assert_eq!((y(g, 1), y(g, 2)), (Some(40.0), Some(80.0)), "each option's title on its own row");

    // A value entered with the pointer: the mod takes it and shows it.
    assert!(g.ui_tree.set_float("StartMenu/MCM/_Value", 7.0));
    assert!(g.ui_tree.set_float("StartMenu/MCM/_NewValue", 1.0));
    frame(g, &mut page);
    assert_eq!(get(g, "_NewValue"), Some(0.0), "the entry answered");
    assert_eq!(get(g, "MCM_Options/Option1/_value"), Some(7.0), "the value set");
    leave(g, &mut page);

    // Kept in the save: the next visit after a load shows it.
    let save = g.snapshot();
    let mut state = loaded(save);
    let g = game(&mut state);
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 1, "the visit after the load");
    assert!(g.ui_tree.set_float("StartMenu/MCM/_ActiveMod", MOD_INDEX));
    frame(g, &mut page);
    assert_eq!(get(g, "MCM_Options/Option1/_value"), Some(7.0), "the value kept through the load");
}

/// #2944 (fixed by #2946): after a load the page showed nothing. A mod adds itself to MCM's
/// list after a timer whose end the save keeps (Just Assorted Mods' `fTimerStart`), and
/// ListAddForm's edits are not saved, so the list came back empty and the mod never added
/// itself again; and the page clicked MCM's trigger on its 3rd frame, before a mod that
/// joins only under the page had. Here (a) a save made after the mod joined loads with it
/// in MCM's list (the start menu's frames run before the save is read, the list's edits
/// last for the session), and (b) on a new game whose mod joins only after a second and a
/// half of the page, the click waits for it.
#[test]
fn a_load_keeps_mcms_list_and_the_click_waits_for_a_late_mod() {
    // (a) The mod joined in the first run; its saved `iListed` is 1.
    let mut first = played(true);
    let save = game(&mut first).snapshot();
    assert_eq!(listed(game(&mut first)), [ITEM], "the mod joined under the start menu's frames");
    let mut state = loaded(save);
    let g = game(&mut state);
    assert_eq!(listed(g), [ITEM], "MCM's list after the load");
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 1, "the first visit after a load");

    // (b) A mod that joins only after 1.5 s of the page: longer than the click is held.
    let mut state = new_game(true);
    let g = game(&mut state);
    g.world.set_global(DELAY, 1.5).unwrap();
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert!(page.clicked_at.unwrap() >= 90, "the click waited for the mod: page frame {:?}", page.clicked_at);
    assert_lists(g, &page, 1, "a mod that joins late");
}

/// #3283 and #4722 (fixed by #2946; #3293 and #4739 settled the smoke checks): a save made
/// before MCM and its mod were in the load order had no entry for their start-game-enabled
/// quests, the load took its quest table whole, MCM's quest never ran and the page stayed
/// blank. Here the save is stripped of both quests and loads with MCM running and its mod
/// listed.
#[test]
fn a_save_from_before_mcm_loads_with_mcm_running() {
    let mut first = new_game(true);
    let mut save = game(&mut first).snapshot();
    save.quests.remove(&MCM_QUEST);
    save.quests.remove(&MOD_QUEST);
    let mut state = loaded(save);
    let g = game(&mut state);
    assert!(g.quest_state(MCM_QUEST).running, "MCM's quest starts with the load");
    assert!(g.quest_state(MOD_QUEST).running, "the mod's quest starts with the load");
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 1, "the first visit after loading a save from before MCM");
}

/// #3916 (fixed by #3936 and #4403): MCM opened on the first visit only. The start menu's
/// tree outlived the page, so UIO's include was applied to it again at each pause
/// (`applied (2 applications)`) and the window never showed again; leaving the page for the
/// pause menu's main page kept the start menu loaded with MCM's `_Menu` still 1 (#3936
/// made the page's close unload it before the close event). Here three visits, the first
/// two left for the pause menu's main page and the second also unpaused, each find one MCM
/// in a start menu built anew and open it with the mod listed.
#[test]
fn uio_injects_mcm_once_and_it_opens_on_every_visit() {
    let mut state = played(true);
    let g = game(&mut state);
    for visit in 1..=3 {
        ui_loading::sync(g, true, false);
        let root = g.ui_tree.menu(mods::START_MENU).expect("the start menu");
        let mcms = g.ui_tree.tile(root).children.iter().filter(|&&c| g.ui_tree.is_live(c) && g.ui_tree.tile(c).name.eq_ignore_ascii_case("MCM")).count();
        assert_eq!(mcms, 1, "visit {visit}: UIO injects MCM once");
        assert_eq!(get(g, "_Menu"), Some(0.0), "visit {visit}: a start menu built anew");
        let mut page = ModsPage::default();
        assert!(open_page(g, &mut page), "visit {visit}");
        assert_lists(g, &page, 1, &format!("visit {visit}"));
        // Back to the pause menu's main page: the game stays paused, as in the engine.
        mods::close(g, &mut page);
        assert!(g.ui_tree.menu(mods::START_MENU).is_none(), "visit {visit}: the page's close unloads the start menu");
        ui_loading::sync(g, true, false);
        if visit == 2 {
            ui_loading::sync(g, false, false);
            g.frames(5);
        }
    }
}

/// #3916's second cause, the regression #1232 brought (fixed by #3936): ResetQuest came to
/// stop the quest it reset (#1244), so MCM Extender's `ResetQuest MCM` on the start menu's
/// close stopped MCM's start-game-enabled quest and every later visit was blank (#6455 is
/// the saves it left). Here the close handler resets MCM; the next visits open with the mod
/// listed.
#[test]
fn a_close_handlers_reset_quest_leaves_mcm_running() {
    let mut state = played(true);
    let g = game(&mut state);
    g.run_query(
        "Begin Function { }\nSetOnMenuCloseEventHandler (begin function {int iMenu}\nif eval GetUIFloatAlt \"StartMenu\\visible\" != -999\nreturn\nendif\nResetQuest MCM\nend) 1 1013\nEnd\n",
        Default::default(),
    )
    .unwrap();
    for visit in 1..=3 {
        let mut page = ModsPage::default();
        assert!(open_page(g, &mut page), "visit {visit}");
        assert_lists(g, &page, 1, &format!("visit {visit}"));
        leave(g, &mut page);
        assert!(g.quest_state(MCM_QUEST).running, "visit {visit}: MCM's quest runs after its ResetQuest");
    }
}

/// #5446 (fixed by #5466): the first visit was blank with MCM's list full. The page wrote
/// `1` into the trigger's `_clicked`, which is MCM's own expression over the trigger's
/// input; the next read worked the expression out again and the click was gone. Here the
/// page presses the trigger's input (`clicked`) and MCM's mask lets it through on the first
/// visit.
#[test]
fn the_first_visit_presses_the_triggers_own_input() {
    let mut state = played(true);
    let g = game(&mut state);
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 1, "the first visit");
    let held = page.clicked_at.map(|at| page.frames - at);
    assert!(held.is_some_and(|n| n <= 3), "MCM took the first click within a few frames: held {held:?}");
    assert_eq!(g.ui_tree.get_float(&format!("{}/clicked", mods::MCM_TRIGGER)), Some(0.0), "let go once open");
}

/// #5900 (fixed by #5905): a JSON menu's mod was listed and chosen and its options panel
/// stayed empty. MCM Extender fills those pages from a main-loop callback of menu mode
/// (`SetGameMainLoopCallback … 2`, registered on the start menu's opening), and the page's
/// frames ran none. Here the opening handler lists the JSON menu and registers the
/// callback; choosing it fills its option.
#[test]
fn a_json_menus_page_fills_from_a_menu_mode_main_loop_callback() {
    let mut state = played(true);
    let g = game(&mut state);
    g.run_query(
        "Begin Function { }\nSetOnMenuOpenEventHandler (begin function {int iMenu}\nListAddForm MCMMods McmRegressJsonItem\nSetGameMainLoopCallback McmRegressJsonLoop 1 1 2\nend) 1 1013\nEnd\n",
        Default::default(),
    )
    .unwrap();
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 2, "the mod and the JSON menu");
    assert!(listed(g).contains(&JSON_ITEM));
    // MCM picks the JSON menu (the extender's index 255) and asks for its page.
    assert!(g.ui_tree.set_float("StartMenu/MCM/_ActiveMod", 255.0));
    assert!(g.ui_tree.set_float("StartMenu/MCM/_Reset", 1.0));
    for _ in 0..3 {
        frame(g, &mut page);
    }
    assert_eq!(get(g, "_Reset"), Some(0.0), "the page answered");
    assert_eq!(g.ui_tree.get_string("StartMenu/MCM/MCM_Options/Option1/_title").as_deref(), Some("JSON option"));
    assert_eq!(get(g, "MCM_Options/Option1/_enable"), Some(1.0));
}

/// #6455 (fixed by #6458): saves made while ResetQuest stopped quests (#1232) hold MCM's
/// quest stopped, and loaded with the page blank for good. Here such a save loads with MCM
/// running again (`fnv_game::save_repairs`) and the page lists the mod.
#[test]
fn a_save_holding_mcm_stopped_loads_with_mcm_running() {
    let mut first = played(true);
    let g = game(&mut first);
    assert!(g.stop_quest(MCM_QUEST));
    let save = g.snapshot();
    assert!(!save.quests[&MCM_QUEST].running, "the save holds MCM stopped");
    let mut state = loaded(save);
    let g = game(&mut state);
    assert!(g.quest_state(MCM_QUEST).running, "the load repairs it");
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    assert_lists(g, &page, 1, "the first visit after loading the stuck save");
}

/// The pause menu as the engine draws it over `state`; the column's entries drawn.
fn pause_column_drawn(state: ScriptState) -> usize {
    let mut app = App::new();
    app.init_resource::<Paused>().insert_resource(Page::Main).init_resource::<Settings>();
    app.insert_resource(PauseView::default())
        .init_resource::<LoadList>()
        .init_resource::<PauseStatus>()
        .init_resource::<crate::pad::PadGlyphs>()
        .insert_resource(PauseLook::plain())
        .insert_resource(state);
    app.world_mut().resource_mut::<Paused>().0 = true;
    app.add_systems(Update, draw);
    app.update();
    app.world_mut().query::<&PauseButton>().iter(app.world()).filter(|b| matches!(b, PauseButton::Column(_))).count()
}

/// #6798 (fixed by #6800): with no mods, the pause menu drew none of its entries. #6590
/// hid the column while the start menu's column read `_enabled` 0, taken for a mod's
/// overlay; the original's file leaves it false, so the unmodded menu lost its column.
/// Here the column is drawn both without the overlay (the original's start menu; a modded
/// one before the Mods page made the column ready; after a visit) and, so neither fix
/// undoes the other, hidden only while a mod's overlay has turned the ready column off.
#[test]
fn the_unmodded_pause_menu_draws_its_column() {
    // No mod: the original's start menu, its column's `_enabled` false.
    let mut state = new_game(false);
    let g = game(&mut state);
    ui_loading::sync(g, true, false);
    assert_eq!(g.ui_tree.get_float(&format!("{}/_enabled", mods::COLUMN)), Some(0.0), "as the file leaves it");
    assert!(!mods::pause_overlay_active(&g.ui_tree));
    let unmodded = pause_column_drawn(state);
    assert!(unmodded > 0, "the unmodded pause menu draws its column");

    // MCM installed, the Mods page not visited yet.
    let mut state = played(true);
    let g = game(&mut state);
    ui_loading::sync(g, true, false);
    assert!(!mods::pause_overlay_active(&g.ui_tree));
    assert_eq!(pause_column_drawn(state), unmodded, "a modded pause menu before the Mods page");

    // After a visit: MCM's window open, then the page left.
    let mut state = played(true);
    let g = game(&mut state);
    let mut page = ModsPage::default();
    assert!(open_page(g, &mut page));
    leave(g, &mut page);
    ui_loading::sync(g, true, false);
    assert!(!mods::pause_overlay_active(&g.ui_tree));
    assert_eq!(pause_column_drawn(state), unmodded, "the pause menu after a Mods page visit");

    // The overlay: a mod turned off the column the page made ready.
    let mut state = played(true);
    let g = game(&mut state);
    ui_loading::sync(g, true, false);
    let files = g.ui_files.as_deref().map(|f| f as &dyn fnv_ui::Source);
    assert!(mods::prepare_column(&mut g.ui_tree, files));
    assert!(g.ui_tree.set_float(&format!("{}/_enabled", mods::COLUMN), 0.0));
    g.ui_tree.update_values();
    assert!(mods::pause_overlay_active(&g.ui_tree));
    assert_eq!(pause_column_drawn(state), 0, "a mod's overlay hides the column");
}
