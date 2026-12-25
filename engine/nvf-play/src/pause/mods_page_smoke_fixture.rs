//! The mod the Mods page's smoke scenarios play with (`tools/smoke/fixtures/mods-page-home`,
//! issue #7901), run headless as those scenarios run it: the same plugin texts, menu file and
//! UIO list, the same clicks at the same places, and the log lines the scenarios wait for.
//! A scenario needs the game's data; this needs none, so a change that breaks the mod or a
//! line shows here first.
//!
//! The smoke runner builds the plugins from their texts in Python (`tools/smoke/smoke/esp.py`);
//! this builds them again with the helpers of `mods_page_regressions`, and [`FINGERPRINTS`]
//! holds both builds to the same bytes (`tools/smoke/tests/test_esp.py` has the same four).

use super::mods_page_regressions::{game, qust, record, scpt, sim, sub, top, z};
use super::*;
use crate::mod_log::mcm_list_line;
use crate::script::{with_world, ScriptState};
use crate::tiles::mods::{self as mods, ModsPage};
use fnv_game::game::GameSnapshot;
use fnv_game::ui_loading;
use fnv_ui::input::{hit_candidates_by_locus, no_measure, Input};
use fnv_ui::MemSource;

const MCM: &str = "NVFModsPage.esp";
const MOD: &str = "NVFModsPageMod.esp";
const LATE: &str = "NVFModsPageLate.esp";
const EXT: &str = "NVFModsPageExt.esp";

/// `esp.fingerprint` of each built plugin.
const FINGERPRINTS: [(&str, &str); 4] =
    [(MCM, "2533 5e30fa9cf64d8826"), (MOD, "1645 c70519cb2f2e2290"), (LATE, "1655 8149811b93737a52"), (EXT, "1914 2f0321c2185aa2a8")];

/// The places the scenarios click, in interface units: MCM's first and second mod rows and
/// the first option.
const ROW_1: (f64, f64) = (340.0, 218.0);
const ROW_2: (f64, f64) = (340.0, 258.0);
const OPTION_1: (f64, f64) = (640.0, 218.0);

fn text(path: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/smoke/fixtures/mods-page-home/mods/NVFModsPage").join(path);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n")
}

/// A plugin's bytes from its text, as `tools/smoke/smoke/esp.py` builds them.
fn build(name: &str) -> Vec<u8> {
    let doc: toml::Table = text(&format!("{name}.toml")).parse().unwrap();
    let forms = doc["form"].as_array().unwrap();
    let masters: Vec<&str> = doc.get("masters").map_or(Vec::new(), |m| m.as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect());
    let own = u32::try_from(masters.len()).unwrap() << 24;
    let mut groups: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for f in forms {
        let s = |k: &str| f[k].as_str().unwrap();
        let n = |k: &str| own | u32::try_from(f[k].as_integer().unwrap()).unwrap();
        let sig: [u8; 4] = s("type").as_bytes().try_into().unwrap();
        let bytes = match &sig {
            b"FLST" => record(b"FLST", n("id"), &[sub(b"EDID", z(s("edid")))]),
            b"MISC" => record(b"MISC", n("id"), &[sub(b"EDID", z(s("edid"))), sub(b"FULL", z(s("name")))]),
            b"SCPT" => {
                let source = format!("{}\n", s("source").trim());
                let vars: Vec<(&str, u8)> = source
                    .lines()
                    .filter_map(|l| {
                        let mut words = l.split_whitespace();
                        let (kind, name) = (words.next()?, words.next()?);
                        let int = match kind {
                            "short" | "int" | "long" => 1,
                            "float" | "ref" | "reference" => 0,
                            _ => return None,
                        };
                        words.next().is_none().then_some((name, int))
                    })
                    .collect();
                let vars: Vec<(u32, &str, u8)> = (1..).zip(vars).map(|(i, (name, int))| (i, name, int)).collect();
                let quest = f.get("quest").is_some_and(|q| q.as_bool().unwrap());
                scpt(n("id"), s("edid"), u16::from(quest), &vars, &source)
            }
            b"QUST" => qust(n("id"), s("edid"), n("script")),
            other => panic!("{name}: {other:?}"),
        };
        match groups.iter_mut().find(|g| g.0 == sig) {
            Some(g) => g.1.extend(bytes),
            None => groups.push((sig, bytes)),
        }
    }
    let count = i32::try_from(forms.len() + groups.len()).unwrap();
    let hedr = [1.34f32.to_le_bytes(), count.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let mut head = vec![sub(b"HEDR", hedr)];
    head.extend(masters.iter().flat_map(|m| [sub(b"MAST", z(m)), sub(b"DATA", vec![0; 8])]));
    let mut out = record(b"TES4", 0, &head);
    for (sig, body) in &groups {
        out.extend(top(sig, body));
    }
    out
}

/// `esp.fingerprint`: the length and FNV-1a (64 bit).
fn fingerprint(data: &[u8]) -> String {
    let h = data.iter().fold(0xCBF2_9CE4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3));
    format!("{} {h:016x}", data.len())
}

/// A new game over a stand-in base and `plugins`, with the fixture's loose files.
fn new_game(plugins: &[&str]) -> ScriptState {
    let base = record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]);
    let mut all = vec![fnv_esm::Plugin::parse(&base, "Base.esm".into()).unwrap()];
    all.extend(plugins.iter().map(|p| fnv_esm::Plugin::parse(&build(p), (*p).into()).unwrap()));
    let mut state = ScriptState::over_plugins(&all);
    let g = game(&mut state);
    g.cfg.frame_seconds = 1.0 / 60.0;
    g.new_game();
    load_files(g);
    state
}

fn load_files(g: &mut fnv_game::Game<'_>) {
    let mut src = MemSource::default();
    for p in ["menus/options/start_menu.xml", "menus/prefabs/NVFModsPage/MCM.xml", "uio/public/nvf_mods_page.txt"] {
        let path = if p.starts_with("menus") { p.replace('/', "\\") } else { p.to_string() };
        src = src.with_loose(&path, &text(p));
    }
    let paths = src.files.keys().cloned().collect::<Vec<_>>();
    ui_loading::load(g, Box::new(src), paths);
}

/// The start of a run: the start menu's frames, then play, or the save read over it.
fn begin(plugins: &[&str], save: Option<GameSnapshot>) -> ScriptState {
    let mut state = new_game(plugins);
    let mut sim = sim(&state);
    let rt = state.rt.as_mut().unwrap();
    with_world(rt, &mut sim, crate::script::start_menu_frames);
    if let Some(save) = save {
        rt.restore_save(&mut sim, save).unwrap();
        rt.game.cfg.frame_seconds = 1.0 / 60.0;
        load_files(&mut rt.game);
    }
    rt.game.frames(5);
    state
}

/// A frame under the Mods page with the pointer at `at`, pressed or not: the menu files'
/// sync, the pointer's step (`crate::tiles::input`), the page's frame.
fn frame(g: &mut fnv_game::Game<'_>, page: &mut ModsPage, at: Option<(f64, f64)>, press: bool) {
    ui_loading::sync(g, true, false);
    crate::tiles::write_has_controller(&mut g.ui_tree, false);
    let menu = g.ui_tree.menu(mods::START_MENU).expect("the start menu");
    g.ui_pointer.click_steps = 2;
    // Matched against the places the Mods page draws by, as the game does: the ordinary
    // placement let clicks through that missed in the game (a box without `locus`).
    let resolved = Some(hit_candidates_by_locus(&g.ui_tree, menu, &no_measure));
    g.ui_pointer.step(&mut g.ui_tree, &[menu], &Input { at, press, resolved, ..Default::default() }, &no_measure);
    mods::tick(g, page);
}

/// The page open and MCM's window with it, as every scenario first waits for; whether MCM's
/// list was still empty when the page opened.
fn open(g: &mut fnv_game::Game<'_>, when: &str) -> (ModsPage, bool) {
    let mut page = ModsPage::default();
    let mcm_mods = g.data.by_edid(mods::MCM_MODS).unwrap();
    let empty = fnv_game::functions::list_members(g, mcm_mods).is_empty();
    for _ in 0..mods::WAIT_FOR {
        frame(g, &mut page, None, false);
        if page.mcm_open {
            // The rows are filled in the frame after.
            frame(g, &mut page, None, false);
            return (page, empty);
        }
    }
    panic!("{when}: MCM's window did not open: {}", mods::mcm_open_failure_details(g));
}

/// A click at `at` and the frames the scripts take for it.
fn click(g: &mut fnv_game::Game<'_>, page: &mut ModsPage, at: (f64, f64)) {
    frame(g, page, Some(at), false);
    frame(g, page, Some(at), true);
    for _ in 0..5 {
        frame(g, page, Some(at), false);
    }
}

/// The test aid's line of MCM's list holds `want`, the words the scenarios wait for.
fn assert_line(g: &fnv_game::Game<'_>, want: &[&str]) {
    let line = mcm_list_line(&g.ui_tree).expect("MCM's list in the tree");
    for w in want {
        assert!(line.contains(w), "{w:?} is not in {line:?}");
    }
}

fn leave(g: &mut fnv_game::Game<'_>, page: &mut ModsPage) {
    mods::close(g, page);
    ui_loading::sync(g, false, false);
    g.frames(5);
}

const SMOKE_MOD_ROW: &str = "rows on: Mod1 \"Smoke Mod\" y 40";

#[test]
fn both_builders_write_the_same_plugins() {
    for (name, want) in FINGERPRINTS {
        assert_eq!(fingerprint(&build(name)), want, "{name}: its text changed? Run tools/smoke/tests/test_esp.py too");
    }
}

/// mods-page-first-visit (#5446), mods-page-value-save and -load (#2298, #2944): the window
/// opens on the first click, the mod's row chooses it, a click on its option sets the value
/// once, and a load keeps the mod in the list and the value.
#[test]
fn a_value_set_with_the_pointer_is_kept_through_a_load() {
    let mut state = begin(&[MCM, MOD], None);
    let g = game(&mut state);
    let (mut page, empty) = open(g, "a new game");
    assert!(!empty, "the mod joined under the start menu's frames");
    assert_eq!(page.clicked_at, Some(3), "clicked as soon as the trigger stands");
    assert_line(g, &[SMOKE_MOD_ROW, "_ActiveMod 0,", "_AltInput 0;", "0 rows on"]);
    click(g, &mut page, ROW_1);
    assert_line(g, &["_ActiveMod 2,", "2 rows on: Option1 \"Smoke option\" x 0 y 40 visible 1 title y 4 _type 5 _value 0 shown \"0\"; Option2 \"Second option\" x 0 y 80 visible 1 title y 6"]);
    click(g, &mut page, OPTION_1);
    assert_line(g, &["Option1 \"Smoke option\" x 0 y 40 visible 1 title y 4 _type 5 _value 1 shown \"1\""]);
    leave(g, &mut page);

    let mut state = begin(&[MCM, MOD], Some(g.snapshot()));
    let g = game(&mut state);
    let (mut page, empty) = open(g, "after the load");
    assert!(!empty, "the mod is in MCM's list as the page opens after the load");
    click(g, &mut page, ROW_1);
    assert_line(g, &[SMOKE_MOD_ROW, "_value 1 shown \"1\""]);
}

/// mods-page-late-mod (#2944): the list is empty as the page opens and the click waits.
#[test]
fn a_mod_that_joins_under_the_page_is_waited_for() {
    let mut state = begin(&[MCM, LATE], None);
    let g = game(&mut state);
    let (page, empty) = open(g, "a late mod");
    assert!(empty, "it joins later than the start menu's frames");
    assert!(page.clicked_at.is_some_and(|f| f > 3), "{page:?}");
    assert_line(g, &["rows on: Mod1 \"Smoke Late Mod\" y 40"]);
}

/// mods-page-three-visits (#3916) and mods-page-extender-visits (its ResetQuest half): every
/// visit opens MCM, whether or not an extender resets its quest as the menu closes.
#[test]
fn every_visit_opens_mcm() {
    for plugins in [&[MCM, MOD][..], &[MCM, MOD, EXT]] {
        let mut state = begin(plugins, None);
        let g = game(&mut state);
        for visit in 1..=3 {
            let (mut page, _) = open(g, &format!("{plugins:?}, visit {visit}"));
            assert_line(g, &[SMOKE_MOD_ROW]);
            leave(g, &mut page);
        }
    }
}

/// mods-page-extender-json (#5900): the clone the extender adds is the list's second row, its
/// mod index is 255, and the main-loop callback fills its page.
#[test]
fn the_extenders_json_menu_fills_its_page() {
    let mut state = begin(&[MCM, MOD, EXT], None);
    let g = game(&mut state);
    let (mut page, _) = open(g, "with the extender");
    assert_line(g, &["Mod2 \"Smoke JSON Menu\" y 80"]);
    click(g, &mut page, ROW_2);
    assert_line(g, &["_ActiveMod 255,", "1 rows on: Option1 \"JSON option\"", "_Reset 0,"]);
}

/// mods-page-added-save and -load (#3283, #4722), mods-page-stopped-save and -load (#6455).
#[test]
fn saves_from_before_mcm_and_with_mcm_stopped_open_it() {
    let mut before = begin(&[], None);
    let mut stopped = begin(&[MCM, MOD], None);
    let quest = game(&mut stopped).data.by_edid("MCM").unwrap();
    assert!(game(&mut stopped).stop_quest(quest));
    for (when, save) in [("a save from before MCM", game(&mut before).snapshot()), ("MCM saved stopped", game(&mut stopped).snapshot())] {
        let mut state = begin(&[MCM, MOD], Some(save));
        let g = game(&mut state);
        assert!(g.quest_state(quest).running, "{when}");
        open(g, when);
        assert_line(g, &[SMOKE_MOD_ROW]);
    }
}

/// mods-page-added-save and mods-page-unmodded (#6798) start without the plugin: UIO leaves
/// the window out, so the pause menu has no Mods entry.
#[test]
fn without_the_plugin_the_start_menu_is_unmodded() {
    let mut state = begin(&[], None);
    let g = game(&mut state);
    ui_loading::sync(g, true, false);
    assert!(g.ui_tree.menu(mods::START_MENU).is_some());
    assert!(g.ui_tree.find_tile(mods::MCM).is_none());
    assert!(!mods::pause_overlay_active(&g.ui_tree));
}

#[test]
fn the_columns_line_names_what_is_drawn() {
    assert_eq!(column_line(&["Continue", "Mods", "Quit"]), "pause menu: the column draws Continue, Mods, Quit");
    assert_eq!(column_line(&[]), "pause menu: the column draws no entry");
}
