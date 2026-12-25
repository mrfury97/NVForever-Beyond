//! The pointer and keys on the menus drawn from tiles (task T8; docs/design/ui-tile-tree.md
//! §4.1 step 1, §5.2): the engine gives a frame's input, [`step`] writes `mouseover`,
//! `clicked` and the keys' clicks into the tree (`fnv_ui::input`) and fires the JIP menu
//! events for scripts.
//!
//! The engine calls it before scripts, only for the menus that take tile input (a menu
//! drawn from its file), so the default game does no new work a frame [design: the
//! maintainer's review of #902].

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_ui::input::{By, Input, Measure, Report};
use fnv_ui::value::menu_class_number;
use fnv_ui::{TileId, Ui, Value};

/// A menu's ID for the events: its `class` [documented: Hardcoded UI Shortcuts, the menu
/// class IDs; SetOnMenuClickEventHandler, "Menu Mode ID - 1002/1009/1075"]; 0 when it has
/// none known.
pub fn menu_id(ui: &Ui, tile: TileId) -> f64 {
    let root = ui.root_of(tile);
    match ui.tile(root).get("class") {
        Some(Value::Sym(name)) => menu_class_number(name).map_or(0.0, f64::from),
        Some(v) => v.num(),
        None => 0.0,
    }
}

/// A tile's `id`, -1 without one [documented: SetOnMenuClickEventHandler, "Only for
/// tiles with a <id> property. Otherwise -1 is passed"].
pub fn tile_id(ui: &Ui, tile: TileId) -> f64 {
    ui.tile(tile).get("id").map_or(-1.0, Value::num)
}

/// One frame of tile input for `menus` (back to front), then the script events:
/// SetOnMouseoverChangeEventHandler's when the highlight moved (with the menu ID of the
/// tile now highlighted, else of the one left), JohnnyGuitar's
/// SetJohnnyOnKeyboardControllerSelectionChangeEventHandler (`SetOnKBCTrlUIDeltaHandler`)
/// when keyboard/controller navigation moved the highlight (`report.over_by_key`), and
/// SetOnMenuClickEventHandler's for each click [documented: their pages, jip-events.md
/// §2, ext-jg8.md §1]. Repeated same-named sibling tiles carry `:<index>` (0-based in
/// child order, `Ui::indexed_name_of` / `Ui::indexed_path_of`) [documented:
/// SetOnMenuClickEventHandler; hypothesis: 0-based among same-named siblings].
pub fn step(g: &mut Game, menus: &[TileId], input: &Input, measure: &Measure<'_>) -> Report {
    let report = g.ui_pointer.step(&mut g.ui_tree, menus, input, measure);
    if let Some((from, to)) = report.over {
        if let Some(t) = to.or(from).filter(|&t| g.ui_tree.is_live(t)) {
            let id = menu_id(&g.ui_tree, t);
            g.jip_event("mouseoverchange", None, vec![XVal::Num(id)]);
            if report.over_by_key {
                (crate::ext_calls::EXTENDER.jg8_keyboard_selection)(g, id);
            }
        }
    }
    for click in &report.clicks {
        if !g.ui_tree.is_live(click.tile) {
            continue;
        }
        let ui = &g.ui_tree;
        let menu = ui.tile(ui.root_of(click.tile)).name.clone();
        let (path, mid, id, name) = (ui.indexed_path_of(click.tile), menu_id(ui, click.tile), tile_id(ui, click.tile), ui.indexed_name_of(click.tile));
        g.jip_menu_click(&menu, &path, mid, id, &name);
    }
    report
}

/// Move tile `mouseover` focus onto `tile` (when keyboard or script list navigation selects a
/// row) and fire `mouseoverchange` (+ `SetOnKBCTrlUIDeltaHandler` when `by_key` is true) so
/// scripts calling `GetActiveUIComponentID` or listening to focus events see keyboard row
/// navigation identically to pointer hover [design].
pub fn focus_tile(g: &mut Game, tile: TileId, by_key: bool) -> bool {
    if !g.ui_pointer.focus_tile(&mut g.ui_tree, tile, by_key) {
        return false;
    }
    if g.ui_tree.is_live(tile) {
        let id = menu_id(&g.ui_tree, tile);
        g.jip_event("mouseoverchange", None, vec![XVal::Num(id)]);
        if by_key {
            (crate::ext_calls::EXTENDER.jg8_keyboard_selection)(g, id);
        }
    }
    true
}

/// Focus `tile` and unconditionally dispatch `mouseoverchange` (+ `SetOnKBCTrlUIDeltaHandler`
/// when `by_key` is true) when `tile` is live, even if `tile` already held focus (for example
/// when a different item slides into the same list row slot after offering or moving an item)
/// [design, #6788].
pub fn notify_focus_tile(g: &mut Game, tile: TileId, by_key: bool) -> bool {
    if !g.ui_tree.is_live(tile) {
        return false;
    }
    let _ = g.ui_pointer.focus_tile(&mut g.ui_tree, tile, by_key);
    let id = menu_id(&g.ui_tree, tile);
    g.jip_event("mouseoverchange", None, vec![XVal::Num(id)]);
    if by_key {
        (crate::ext_calls::EXTENDER.jg8_keyboard_selection)(g, id);
    }
    true
}

/// Clear `mouseover` focus when no item is selected and fire `mouseoverchange` with `-1` so
/// handlers clear stale item-card widgets [design, #6788].
pub fn clear_focus(g: &mut Game) -> bool {
    if !g.ui_pointer.clear_focus(&mut g.ui_tree) {
        return false;
    }
    g.jip_event("mouseoverchange", None, vec![XVal::Num(-1.0)]);
    true
}

/// A frame with no menu taking tile input. A highlight left from the last menu that took
/// it goes (mouseover back to 0, its event fired), and the clicks left over (`clicked`
/// pulses, the scripts' ClickMenuButton and ClickMenuTile) end and fire their events, so a
/// script's `clicked` lasts one frame there too and nothing waits for a menu to take
/// input [design: the maintainer's review of #957]. With neither, no tree work: `None`.
pub fn idle(g: &mut Game) -> Option<Report> {
    if g.ui_pointer.over.is_none() && !g.ui_pointer.pending() {
        return None;
    }
    let report = step(g, &[], &Input::default(), &fnv_ui::input::no_measure);
    for click in &report.clicks {
        if matches!(click.by, By::Script) {
            g.take_consumed_script_filter_click(click.tile);
        }
    }
    Some(report)
}

/// One line for the log about a click.
pub fn click_line(ui: &Ui, c: &fnv_ui::input::Click) -> String {
    let by = match &c.by {
        By::Pointer => "the pointer".to_string(),
        By::Key(k) => format!("key {k}"),
        By::Script => "a script".to_string(),
    };
    let id = c.id.map_or_else(|| "no id".to_string(), |n| format!("id {}", Value::Num(n).text()));
    format!("clicked {} ({id}) by {by}", ui.path_of(c.tile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::GameData;
    use crate::game::{GameConfig, RunCtx};
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    fn empty_game() -> (GameData, FormStore, RefTable) {
        let plugins: &[fnv_esm::Plugin] = &[];
        let lo = LoadOrder::new(plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        (data, forms, refs)
    }

    #[test]
    fn focus_tile_fires_mouseoverchange_and_keyboard_selection_when_by_key() {
        let (data, forms, refs) = empty_game();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let src = fnv_ui::tree::MemSource::default().with(
            "menus\\focus_sync.xml",
            r#"<menu name="InventoryMenu">
            <class>&InventoryMenu;</class>
            <_overs>0</_overs>
            <_kb>0</_kb>
            <_kbMenu>0</_kbMenu>
            <rect name="RowA"><id>21</id><target>1</target><string>Row A</string></rect>
            <rect name="RowB"><id>22</id><target>1</target><string>Row B</string></rect>
        </menu>"#,
        );
        g.ui_tree.load_menu(&src, "menus\\focus_sync.xml").unwrap();
        g.ui_tree.update();
        let row_a = g.ui_tree.find_tile("InventoryMenu/RowA").unwrap();
        let row_b = g.ui_tree.find_tile("InventoryMenu/RowB").unwrap();

        g.run_query(
            r#"Begin Function { }
SetOnMouseoverChangeEventHandler (Begin Function {int m}
ModUIFloat "InventoryMenu/_overs" 1
End) 1 1002
SetOnKBCTrlUIDeltaHandler 1 (Begin Function {int m}
ModUIFloat "InventoryMenu/_kb" 1
SetUIFloat "InventoryMenu/_kbMenu" m
End) 0 1002
End
"#,
            RunCtx::default(),
        )
        .unwrap();

        let ui_num = |g: &Game, name: &str| {
            let root = g.ui_tree.find_tile("InventoryMenu").unwrap();
            g.ui_tree.tile(root).get(name).map(Value::num).unwrap_or(0.0)
        };

        // Non-key focus fires mouseoverchange only.
        assert!(focus_tile(&mut g, row_a, false));
        assert_eq!(ui_num(&g, "_overs"), 1.0);
        assert_eq!(ui_num(&g, "_kb"), 0.0);

        // Repeating focus on the active tile is a no-op and fires neither handler.
        assert!(!focus_tile(&mut g, row_a, true));
        assert_eq!(ui_num(&g, "_overs"), 1.0);
        assert_eq!(ui_num(&g, "_kb"), 0.0);

        // Keyboard focus fires both mouseoverchange and SetOnKBCTrlUIDeltaHandler.
        assert!(focus_tile(&mut g, row_b, true));
        assert_eq!(ui_num(&g, "_overs"), 2.0);
        assert_eq!(ui_num(&g, "_kb"), 1.0);
        assert_eq!(ui_num(&g, "_kbMenu"), 1002.0);
        assert_eq!(g.ui_pointer.active(&g.ui_tree), Some(row_b));
    }
}
