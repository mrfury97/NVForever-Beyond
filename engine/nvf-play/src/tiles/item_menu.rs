//! Shared container and barter view state [design: `container_menu`, `barter-menu.md` section 8].
//! Paths and click meanings belong to each adapter; row identity, measuring, scroll,
//! guards and alpha marks follow one implementation.

use super::layout::{HOTRECT_FILL, OWN_ALPHA};
use super::list::{self, Drag, ListView, RowTile, Wanted};
use super::menus::{SizesWritten, Tiled};
use crate::menu::look;
use crate::menu::model::{Category, MenuModel, Mode, Row, RowGuard, RowKey, Side};
use crate::pipboy::items::Info;
use bevy::prelude::Resource;
use fnv_ui::{TileId, Ui, Value};

/// [design] File names and paths only; no menu expressions are duplicated here.
pub struct Paths {
    pub menu: &'static str,
    pub lists: [&'static str; 2],
    pub titles: [&'static str; 2],
    pub template: &'static str,
    pub row: &'static str,
    pub row_text: &'static str,
    pub row_mark: &'static str,
    pub targets: &'static [(&'static str, MenuTile)],
}

pub const SIDES: [Side; 2] = [Side::Container, Side::Player];

/// [design] Check the paths and row children each adapter writes or reads.
pub fn built(ui: &Ui, paths: Vec<String>, check_row: impl FnOnce() -> Tiled) -> Tiled {
    for path in &paths {
        if ui.find_tile(path).is_none() {
            return Tiled::No(format!("{path} missing"));
        }
    }
    check_row()
}

/// A row as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct RowShown {
    pub key: RowKey,
    /// [observed: the tile's name, the item's without the count].
    pub name: String,
    pub text: String,
    /// The row carries the equipped mark: a thing worn or held, and the ammo the weapon
    /// loads now ([`Row::loaded`]; #3442: the list drawn from tiles left that out, so the
    /// Ammo tab marked nothing).
    pub equipped: bool,
    /// Ammo the weapon cannot fire: the row's text at half alpha ([`Row::dim`], #3442).
    pub dim: bool,
    /// Resolved ySI tag/icon/template for this row when ySI is active (`None` otherwise).
    pub ysi: Option<fnv_game::ui_ysi::YsiItemDisplay>,
}

/// A list as shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListShown {
    pub rows: Vec<RowShown>,
    pub category: Category,
    /// The row with the highlight: only in the list with the focus.
    pub selected: Option<usize>,
    /// The rows the category leaves out [observed: `_num_filtered` 12 of 15 in AID, 15 of 16 in
    /// AMMO, 0 in ITEMS].
    pub filtered: usize,
}

/// One whole state of the model, as the menu shows it: a frame with the same writes nothing
/// but sizes and scroll. A plain snapshot, so tests need no world.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// By [`Side`].
    pub lists: [ListShown; 2],
    pub titles: [String; 2],
    pub weight: String,
    pub focus: Side,
    /// The model's selection was last moved by the pointer: the lists stay where they are
    /// [owner's playtest list 7, item 11].
    pub pointer_pick: bool,
    /// The "How many?" prompt is open. Nothing here draws it; it is a change of what the menu
    /// shows, so the log reads the lists again once the prompt has closed [design].
    pub asking: bool,
    /// [`MenuModel::navigated`].
    pub navigated: u32,
    /// The selected item's figures ([`look::item_figures`]) when there is one.
    pub card: Option<Info>,
    pub icon: Option<String>,
    /// Take All has something to take.
    pub take_all: bool,
    /// The container adapter's Take All hint.
    pub take_all_hint: String,
    pub note: Option<String>,
    /// Whether `apply_row_icon` should instantiate `ySIImage` row tiles (`yUI.ini`
    /// `[Sorting and Icons] bAddInventoryIcons`, gated by `bSortingIcons`) [design:
    /// `docs/spec-notes/yui-ini.md`].
    pub ysi_icons: bool,
}

/// The rows of a listing with their keys.
/// `suffix`: the "(n)" count after a name ([`look::row_text`]).
pub fn rows_shown(rows: &[Row], suffix: bool) -> Vec<RowShown> {
    let keys = RowKey::all(rows);
    let mut out: Vec<RowShown> = Vec::with_capacity(rows.len());
    for (r, key) in rows.iter().zip(keys) {
        out.push(RowShown { key, name: r.name.clone(), text: look::row_text(r, suffix), equipped: r.equipped || r.loaded, dim: r.dim, ysi: r.ysi.clone() });
    }
    out
}

/// Inputs of a probe that could not produce offsets.
struct FailedRowMeasurement {
    list: TileId,
    ui_instance: u64,
    metrics: super::draw::TextMetricsRevision,
    template: Option<Vec<fnv_ui::xml::Node>>,
    sources: Vec<list::RowMeasurementSource>,
}

impl FailedRowMeasurement {
    fn matches(&self, ui: &Ui, list: TileId, template: &str, metrics: super::draw::TextMetricsRevision) -> bool {
        self.list == list
            && self.ui_instance == ui.instance_id()
            && self.metrics == metrics
            && self.template.as_deref() == list::row_template(ui, list, template)
            && !list::measurement_sources_changed(ui, &self.sources)
    }
}

/// Identity of the currently focused item-menu selection so Barter and Container menus keep
/// `MenuPicks`, `ui_pointer` focus, and `mouseoverchange` script handlers synchronized across
/// side switches, category changes, offers, synthetic `Hover` commands, and empty sides
/// [design, #6788].
pub(super) type FocusSyncKey = (Side, usize, fnv_sim::FormId, bool, Option<fnv_sim::FormId>, TileId, u32);

/// The tile menu's state: what input and the writer share.
#[derive(Resource)]
pub struct MenuTiles {
    /// The menu while it is drawn from tiles (the adapter's decision this frame).
    pub menu: Option<TileId>,
    pub(super) rows: [Vec<RowTile<RowKey>>; 2],
    windows: [Option<list::RowWindow>; 2],
    virtualize: bool,
    row_offsets: [Option<list::RowOffsets>; 2],
    failed_measurements: [Option<FailedRowMeasurement>; 2],
    pub(super) last_key_focus: Option<FocusSyncKey>,
    paths: &'static Paths,
    views: [ListView<RowKey>; 2],
    shown: Option<Snapshot>,
    written_in: Option<TileId>,
    pub sizes: SizesWritten,
    text_scale:f32,
    /// A press on a marker, held.
    pub drag: Option<Drag>,
    /// The scroll last logged as drawn.
    drawn: [Option<f64>; 2],
    written_rows: [(bool, Vec<RowShown>); 2],
    written_titles: [Option<String>; 2],
    written_filtered: [Option<usize>; 2],
    /// [design] The fallback's reason is warned once per session.
    pub warned: bool,
}

/// The heading the pointer is over, for the hand-built wheel (`crate::menu::menu_mouse`), which
/// steps its category there [design: owner request #1192].
#[derive(Resource, Default)]
pub struct TileWheelTitle(pub Option<Side>);

/// What a click on the menu's tiles stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTile {
    Row(Side, usize),
    Arrow(Side, i32),
    Title(Side),
    /// [documented: barter_menu.xml] A hotrect over the list without focus.
    Focus(Side),
    TakeAll,
    Accept,
    Exit,
    Bar(Side, list::BarPiece),
    /// Another tile of the menu: nothing to do.
    Other,
}


impl Default for MenuTiles {
    fn default() -> Self { Self::new(&super::container_menu::PATHS) }
}

impl MenuTiles {
    pub(super) fn set_virtualization(&mut self, enabled: bool) -> bool {
        if self.virtualize == enabled {
            return false;
        }
        self.virtualize = enabled;
        self.written_in = None;
        self.row_offsets = Default::default();
        self.failed_measurements = Default::default();
        self.written_rows = Default::default();
        self.written_titles = Default::default();
        self.written_filtered = Default::default();
        self.sizes.clear();
        true
    }

    pub fn name(&self) -> &'static str { self.paths.menu }

    pub fn new(paths: &'static Paths) -> Self {
        Self { paths, menu: None, rows: Default::default(), windows: Default::default(), virtualize: false, row_offsets: Default::default(), failed_measurements: Default::default(), last_key_focus: None, views: Default::default(), shown: None,
            written_in: None, sizes: Default::default(), text_scale:1.0, drag: None, drawn: [None; 2],
            written_rows: [(false, Vec::new()), (false, Vec::new())], written_titles: [None, None],
            written_filtered: [None, None], warned: false }
    }

    /// Synchronize active `MenuPicks` and tile `mouseover` focus for `BarterMenu` and
    /// `ContainerMenu` so pointer hover, keyboard navigation, synthetic `Command::Hover`, side
    /// switches, staged offers, and empty-side transitions agree on the selected row without
    /// pulling unchanged pointer hover away from empty space or non-row controls (`Exit`,
    /// `Accept`, `Take All`) [design, #6788].
    pub(super) fn sync_focus(&mut self, m: &MenuModel, card: &str, game: &mut fnv_game::Game<'_>) {
        if m.quantity.is_some() {
            return;
        }
        crate::menu::publish_active_menu_picks(m, game);
        let Some(selected) = m.selected_row(m.focus) else {
            if let Some(prev) = self.last_key_focus.take() {
                let active = game.ui_pointer.active(&game.ui_tree);
                // Only clear focus if it still points at the stale row; never steal hover
                // away from a non-row button (`Exit`, `Accept`, `Take All`).
                if active.is_none_or(|t| t == prev.5) {
                    fnv_game::ui_input::clear_focus(game);
                }
            }
            // Clear any stale optional `AddictionInfo` banner when switching onto an empty list
            // so handlers that return early on `GetSelectedItemRef == 0` leave none behind
            // [design, #6788].
            if let Some(addiction) = game.ui_tree.find_tile(&format!("{card}/AddictionInfo")) {
                game.ui_tree.write_changed(addiction, "visible", Value::Num(0.0));
                game.ui_tree.update();
            }
            return;
        };
        let sel = m.selected[m.focus as usize];
        let Some(row) = self.row_tile(m.focus, sel) else {
            return;
        };
        let target = row.tile;
        let key: FocusSyncKey = (m.focus, sel, selected.item, selected.bartered, selected.reference, target, m.navigated);
        if self.last_key_focus == Some(key) {
            // Model selection and row contents are unchanged: never pull hardware pointer hover
            // back off empty space or non-row controls (`Exit`, `Accept`, `Take All`) [design, #6788].
            return;
        }
        let active = game.ui_pointer.active(&game.ui_tree);
        let genuine_pointer_hover = !game.ui_pointer.is_keyed() && active == Some(target);
        let hovering_non_row_control = !game.ui_pointer.is_keyed()
            && active
                .and_then(|t| self.clicked(&game.ui_tree, t))
                .is_some_and(|what| !matches!(what, MenuTile::Row(..) | MenuTile::Focus(_)));
        let prev = self.last_key_focus;
        // A key/pad move of the selection on the same list must put the highlight on the
        // new row even with the pointer parked on a non-row control [design, #6788, #6969]:
        // `MenuModel::apply` counts Up/Down/Page/Scroll moves in `navigated` (and only those),
        // and a selection-only move leaves the previous row in place in the same list. A
        // category/list change under the pointer (filter arrow, heading, offer) has neither
        // signal, so its hover is preserved [design, #6918].
        let key_move = prev.is_some_and(|prev| {
            prev.6 != m.navigated
                || prev.0 != m.focus
                || (prev.1 != sel
                    && m.lists[m.focus as usize].rows.get(prev.1).is_some_and(|r| {
                        r.item == prev.2 && r.bartered == prev.3 && r.reference == prev.4
                    }))
        });
        if hovering_non_row_control && !key_move {
            // Hardware pointer is hovering a non-row control (heading, filter arrow, scrollbar,
            // `Exit`, `Accept`, `Take All`, etc.) and the change did not come from a key move:
            // keep `mouseover` and `TileWheelTitle` on that control even when category or row
            // selection changes underneath it [design, #6918].
        } else if m.pointer_pick && genuine_pointer_hover {
            // Real hardware pointer already moved `mouseover` onto `target` in `tiles::input::feed`.
            // Only re-notify if a different item slid into that same row slot (for example after offering).
            let replaced_under_cursor = self.last_key_focus.is_some_and(|prev| prev.5 == target);
            if replaced_under_cursor {
                fnv_game::ui_input::notify_focus_tile(game, target, false);
            }
        } else {
            fnv_game::ui_input::notify_focus_tile(game, target, !m.pointer_pick);
        }
        self.last_key_focus = Some(key);
    }
}

pub(super) fn set(ui: &mut Ui, path: &str, name: &str, v: Value) {
    if let Some(t) = ui.find_tile(path) {
        ui.set_trait(t, name, v);
    }
}

pub(super) fn on(b: bool) -> Value {
    Value::Num(f64::from(u8::from(b)))
}

/// Reuse full-list distances when the model only moves its selection.
pub(super) fn measure_list_rows(
    ui: &mut Ui, s: &Snapshot, st: &mut MenuTiles, fonts: &mut dyn super::stats_menu::PageFonts,
) {
    if !st.virtualize || st.text_scale != 1.0 {
        return;
    }
    ui.update();
    for side in SIDES {
        let i = side as usize;
        st.row_offsets[i] = None;
        st.failed_measurements[i] = None;
        if let Some(tile) = st.clipped_list(ui, s, side) {
            if list::fixed_template_height(ui, tile, st.paths.template).is_none() {
                measure_list(ui, s, st, fonts, side, tile);
            }
        }
    }
}

fn measure_list(
    ui: &mut Ui, s: &Snapshot, st: &mut MenuTiles, fonts: &mut dyn super::stats_menu::PageFonts,
    side: Side, tile: TileId,
) {
    let i = side as usize;
    let rows = &s.lists[i].rows;
    let labels = rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>();
    let ysi_flags: Option<Vec<bool>> = s.ysi_icons.then(|| {
        rows.iter().map(|row| row.ysi.as_ref().is_some_and(|y| y.icon.is_some() || y.tag.is_some())).collect()
    });
    match list::template_offsets_with_ysi(ui, tile, st.paths.template, st.paths.row_text, &labels, ysi_flags.as_deref(), fonts) {
        Ok(offsets) => {
            st.row_offsets[i] = Some(offsets);
            st.failed_measurements[i] = None;
        }
        Err(sources) => {
            st.row_offsets[i] = None;
            st.failed_measurements[i] = Some(FailedRowMeasurement {
                list: tile,
                ui_instance: ui.instance_id(),
                metrics: fonts.text_metrics(),
                template: list::row_template(ui, tile, st.paths.template).map(<[_]>::to_vec),
                sources,
            });
        }
    }
}

/// [design] Reconcile row identity and write the common list content.
pub fn write_lists(ui: &mut Ui, s: &Snapshot, st: &mut MenuTiles) {
    if st.virtualize && s.lists.iter().any(|list| list.rows.len() >= list::MIN_VIRTUALIZED_ROWS) && st.windows.iter().all(Option::is_none) {
        ui.update();
    }
    refresh_rows(ui, s, st);
    for side in SIDES {
        let i = side as usize;
        if !st.virtualize || st.written_titles[i].as_deref() != Some(s.titles[i].as_str()) {
            set(ui, st.paths.titles[i], "string", Value::Str(s.titles[i].clone()));
            if st.virtualize {
                st.written_titles[i] = Some(s.titles[i].clone());
            }
        }
        if !st.virtualize || st.written_filtered[i] != Some(s.lists[i].filtered) {
            set(ui, st.paths.lists[i], "_num_filtered", Value::Num(s.lists[i].filtered as f64));
            if st.virtualize {
                st.written_filtered[i] = Some(s.lists[i].filtered);
            }
        }
    }
}

fn refresh_rows(ui: &mut Ui, s: &Snapshot, st: &mut MenuTiles) -> bool {
    let mem = fnv_ui::MemSource::default();
    let mut changed = false;
    for side in SIDES {
        let i = side as usize;
        let shown = &s.lists[i];
        let mut window = None;
        if !st.virtualize && st.windows[i].is_some() {
            for row in st.rows[i].drain(..) {
                ui.unload_tile(row.tile);
            }
        }
        if let Some(tile) = st.list_tile(ui, side).filter(|_| st.virtualize) {
            let layout = list::RowLayout { selected: shown.selected, group: shown.category as u32, pointer_pick: s.pointer_pick,
                navigated: s.navigated, text_scale: st.text_scale, minimum_height: 51.0 };
            window = list::RowWindow::prepare(ui, tile, (st.paths.template, st.row_offsets[i].as_ref()), shown.rows.len(), &mut st.views[i],
                layout, shown.selected.and_then(|index| shown.rows.get(index)).map(|row| row.key));
        }
        let range = window.as_ref().map_or(0..shown.rows.len(), |window| window.range.clone());
        let start = range.start;
        let next_rows = &shown.rows[range];
        let rows_live = st.virtualize && st.rows[i].len() == next_rows.len() && st.rows[i].iter().all(|r| ui.is_live(r.tile));
        let same_rows = rows_live && st.written_rows[i].0 == s.ysi_icons && st.written_rows[i].1 == next_rows && st.row_start(side) == start;
        if !same_rows {
            let prev_ysi = st.written_rows[i].0;
            let prev_by_tile: std::collections::HashMap<TileId, usize> = if st.virtualize {
                st.rows[i].iter().enumerate().filter(|(_, r)| ui.is_live(r.tile)).map(|(idx, r)| (r.tile, idx)).collect()
            } else {
                Default::default()
            };
            let wanted: Vec<Wanted<'_, RowKey>> = next_rows.iter().map(|r| Wanted { key: &r.key, name: &r.name }).collect();
            list::reconcile_at(ui, st.paths.lists[i], st.paths.template, &mut st.rows[i], &wanted, start);
            for (row, shown) in st.rows[i].iter().zip(next_rows) {
                // Assign built-in tile ID 29 to `InventoryMenu` list rows when the XML template omits
                // `<id>` so `GetActiveUIComponentID` and `"InventoryMenu#29"` selectors match
                // [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE
                // 57.30 + JohnnyGuitarNVSE 528, 2026-12-08, GSDocMitchellHouse, FalloutNV.esm only,
                // isolated staging copy, read-only,
                // tools/capture/nvse/catalogs/wave4_inventory_row_id29.json:
                // IM_InventoryListTemplateRect:0 and :1 report id=29.0].
                if st.paths.menu == super::inventory_menu::INVENTORY_MENU && ui.tile(row.tile).get("id").is_none() {
                    ui.set_trait(row.tile, "id", Value::Num(29.0));
                }
                let prev_row = prev_by_tile.get(&row.tile).and_then(|&idx| st.written_rows[i].1.get(idx));
                if st.virtualize && prev_ysi == s.ysi_icons && prev_row == Some(shown) {
                    continue;
                }
                if let Some(t) = list::child(ui, row.tile, st.paths.row_text) {
                    ui.set_trait(t, "string", Value::Str(shown.text.clone()));
                    ui.set_trait(t, "alpha", Value::Num(if shown.dim { 128.0 } else { 255.0 }));
                }
                if let Some(t) = list::child(ui, row.tile, st.paths.row_mark) {
                    ui.set_trait(t, "visible", on(shown.equipped));
                }
                if s.ysi_icons {
                    fnv_game::ui_ysi::apply_row_icon(ui, &mem, row.tile, shown.ysi.as_ref());
                } else {
                    fnv_game::ui_ysi::remove_row_icon(ui, row.tile);
                }
            }
            if st.virtualize {
                st.written_rows[i] = (s.ysi_icons, next_rows.to_vec());
            }
            changed = true;
        }
        if let Some(window) = &window {
            window.place(ui, &st.rows[i]);
        }
        st.windows[i] = window;
    }
    changed
}

pub(super) fn refresh_shown_windows(
    ui: &mut Ui, st: &mut MenuTiles, fonts: &mut dyn super::stats_menu::PageFonts,
) -> bool {
    let Some(shown) = st.shown.as_ref().filter(|_| st.virtualize) else { return false };
    let had_window = st.windows.iter().any(Option::is_some);
    let long_list = |side: Side| shown.lists[side as usize].rows.len() >= list::MIN_VIRTUALIZED_ROWS;
    if !had_window && (st.text_scale != 1.0 || !SIDES.into_iter().any(long_list)) {
        return false;
    }

    // Clipping can change through a trait expression even when the model is unchanged.
    ui.update();
    let shown = st.shown.take().unwrap();
    let mut has_window_geometry = false;
    for side in SIDES {
        let i = side as usize;
        let metrics = fonts.text_metrics();
        let stale = st.row_offsets[i].as_ref().is_some_and(|offsets| offsets.stale(ui, metrics));
        let Some(tile) = st.clipped_list(ui, &shown, side) else {
            st.failed_measurements[i] = None;
            if stale {
                st.row_offsets[i] = None;
            }
            continue;
        };
        if st.row_offsets[i].as_ref().is_some_and(|offsets| !stale && offsets.covers(shown.lists[i].rows.len())) {
            has_window_geometry = true;
        } else if !st.failed_measurements[i].as_ref().is_some_and(|failure| failure.matches(ui, tile, st.paths.template, metrics)) {
            if list::fixed_template_height(ui, tile, st.paths.template).is_some() {
                has_window_geometry = true;
            } else {
                measure_list(ui, &shown, st, fonts, side, tile);
                has_window_geometry |= st.row_offsets[i].is_some();
            }
        }
    }
    let changed = (had_window || has_window_geometry) && refresh_rows(ui, &shown, st);
    st.shown = Some(shown);
    changed
}

/// A tiled frame's sizes and places, after what changed was written (see the module notes):
/// the tree worked out, the texts measured until no wrap or size moves [design: three rounds,
/// a title's width to a card's value's wrap], the rows placed, the counts, scroll and highlight
/// written, the tree worked out again. `write_sizes` is one measuring round, each on the tree
/// just worked out, so it finds and loads a font computed from what the model wrote.
pub fn settle(ui: &mut Ui, s: &Snapshot, st: &mut MenuTiles, write_sizes: &mut dyn FnMut(&mut Ui, &mut SizesWritten) -> usize) {
    ui.update();
    for _ in 0..3 {
        if write_sizes(ui, &mut st.sizes) == 0 {
            break;
        }
        ui.update();
    }
    if s.ysi_icons {
        let mut moved = false;
        for side in SIDES {
            for row in &st.rows[side as usize] {
                moved |= fnv_game::ui_ysi::sync_row_icon_x(ui, row.tile);
            }
        }
        if moved {
            ui.update();
        }
    }
    for side in SIDES {
        let i = side as usize;
        if st.windows[i].is_some() {
            continue;
        }
        let Some(list_tile) = st.list_tile(ui, side) else { continue };
        let shown = &s.lists[i];
        list::settle_list_sized(ui,list_tile,&st.rows[i],st.paths.row_text,&mut st.views[i],
            list::RowLayout {selected:shown.selected,group:shown.category as u32,pointer_pick:s.pointer_pick,navigated:s.navigated,text_scale:st.text_scale,minimum_height:51.0});
    }
    st.rewrite(ui);
    ui.update();
}

impl MenuTiles {
    pub(crate) fn text_scale(&self)->f32 {self.text_scale}
    pub(crate) fn set_text_scale(&mut self,scale:f32) {
        if self.text_scale!=scale {self.text_scale=scale;self.sizes.clear();self.written_in=None;self.drag=None;}
    }

    /// [`settle`] with the snapshot written last, on every frame the menu is drawn.
    pub fn settle_shown(&mut self, ui: &mut Ui, write_sizes: &mut dyn FnMut(&mut Ui, &mut SizesWritten) -> usize) {
        if let Some(s) = self.shown.take() {
            settle(ui, &s, self, write_sizes);
            self.shown = Some(s);
        }
    }

    /// The scroll and the highlight written from the view: after [`settle`]'s places, and
    /// after the input's step and its clicks ([`super::input::feed`]).
    pub fn rewrite(&self, ui: &mut Ui) {
        for side in SIDES {
            let i = side as usize;
            let Some(list_tile) = self.list_tile(ui, side) else { continue };
            self.views[i].rewrite(ui, list_tile);
        }
    }

    /// The tile a click on `tile` stands for, while the menu is drawn from its tiles
    /// ([`Self::menu`]). None otherwise: off or in the fallback a script's queued click on the
    /// file's tile acts on nothing.
    pub fn clicked(&self, ui: &Ui, tile: TileId) -> Option<MenuTile> {
        let menu = self.menu?;
        if !ui.is_live(tile) || ui.root_of(tile) != menu {
            return None;
        }
        Some(self.stands_for(ui, tile))
    }

    fn stands_for(&self, ui: &Ui, tile: TileId) -> MenuTile {
        let lists = SIDES.map(|side| (self.paths.lists[side as usize].rsplit('/').next().unwrap_or_default(), self.rows[side as usize].as_slice()));
        match list::hit(ui, tile, &lists, self.paths.targets) {
            list::Hit::Row(at, index) => MenuTile::Row(SIDES[at], self.row_start(SIDES[at]) + index),
            list::Hit::Bar(at, piece) => MenuTile::Bar(SIDES[at], piece),
            list::Hit::Target(what) => what,
            list::Hit::Other => MenuTile::Other,
        }
    }

    /// The index of `side`'s row at `index` when the row the tree shows is still the model's
    /// row there; a tile whose row moved or left the list acts on nothing.
    pub fn row_at(&self, m: &MenuModel, side: Side, index: usize) -> Option<usize> {
        let tile_key = self.row_tile(side, index)?.key;
        (RowKey::at(&m.list(side).rows, index)? == tile_key).then_some(index)
    }

    /// [`Self::row_at`] over the rows `now`.
    #[cfg(test)]
    pub(super) fn row_in(&self, side: Side, index: usize, now: &[RowShown]) -> Option<usize> {
        let tile_key = self.row_tile(side, index)?.key;
        (now.get(index)?.key == tile_key).then_some(index)
    }

    /// The guard for commands on `side`'s row `index`: what its tile stands for, in the menu
    /// `mode`. `selected`: they act on it as the selected row.
    pub fn guard(&self, mode: Mode, side: Side, index: usize, selected: bool, then: u8) -> Option<RowGuard> {
        let key = match self.row_tile(side, index) {
            Some(row) => row.key,
            None if selected => self.shown.as_ref()?.lists[side as usize].rows.get(index)?.key,
            None => return None,
        };
        Some(RowGuard { mode, side, index, key, selected, then })
    }

    pub(super) fn windowed(&self, side: Side) -> bool {
        self.windows[side as usize].is_some()
    }

    pub(super) fn row_start(&self, side: Side) -> usize {
        self.windows[side as usize].as_ref().map_or(0, |window| window.range.start)
    }

    pub(super) fn row_tile(&self, side: Side, index: usize) -> Option<&RowTile<RowKey>> {
        self.rows[side as usize].get(index.checked_sub(self.row_start(side))?)
    }

    /// The list tile of `side`.
    fn clipped_list(&self, ui: &Ui, shown: &Snapshot, side: Side) -> Option<TileId> {
        if self.text_scale != 1.0 || shown.lists[side as usize].rows.len() < list::MIN_VIRTUALIZED_ROWS {
            return None;
        }
        self.list_tile(ui, side).filter(|&tile| {
            ui.tile(tile).get("clipwindow").is_some_and(Value::truthy)
        })
    }

    pub fn list_tile(&self, ui: &Ui, side: Side) -> Option<TileId> {
        list::find_or_resolve(ui, self.paths.lists[side as usize])
    }

    /// A list's scroll now.
    pub fn value(&self, side: Side) -> f64 {
        self.views[side as usize].value
    }
    /// Current list value, upper bound and page extent, independent of selection.
    pub fn scroll_extent(&self, side: Side) -> (f64, f64, f64) {
        let view = &self.views[side as usize];
        (view.value, view.counts.most(), view.counts.visible)
    }

    /// Set a list's scroll, held in its bar's range (the bar's pieces, the marker's drag): the
    /// view's own, no command of the model's. Returns whether it moved.
    pub fn scroll_to(&mut self, side: Side, value: f64) -> bool {
        self.views[side as usize].scroll_to(value)
    }

    /// Whether what `s` shows differs from what was written in `menu`, and if so that it is now.
    pub fn is_new(&mut self, menu: TileId, s: &Snapshot) -> bool {
        if self.written_in != Some(menu) {
            self.written_in = Some(menu);
            self.shown = None;
        }
        if self.shown.as_ref() == Some(s) {
            return false;
        }
        for side in SIDES {
            let i = side as usize;
            if self.shown.as_ref().is_none_or(|old| {
                old.ysi_icons != s.ysi_icons || old.lists[i].rows != s.lists[i].rows
            }) {
                self.row_offsets[i] = None;
                self.failed_measurements[i] = None;
            }
        }
        self.shown = Some(s.clone());
        true
    }

    /// The snapshot written last.
    pub fn shown(&self) -> Option<&Snapshot> {
        self.shown.as_ref()
    }

    /// Whether a new snapshot is needed whatever changed in the model: none yet in `menu`.
    pub fn needs_snapshot(&self, menu: TileId) -> bool {
        self.written_in != Some(menu) || self.shown.is_none()
    }

    /// The menu closed: nothing of it stays for the next (the warning does).
    pub fn close(&mut self) {
        *self = MenuTiles { warned: self.warned, ..Self::new(self.paths) };
    }

    /// Logged when the scroll drawn changes, and when it is not the value written (smoke reads
    /// both): the view's value must outlast a click's pulse, as the wait menu's slider.
    pub fn check_drawn(&mut self, ui: &Ui, log: &mut dyn FnMut(String)) {
        for side in SIDES {
            let i = side as usize;
            let Some(list_tile) = self.list_tile(ui, side) else { continue };
            let Some(v) = list::value_shown(ui, list_tile) else { continue };
            let n = |x: f64| Value::Num(x).text();
            let name = side_name(side);
            let menu = self.paths.menu;
            if self.drawn[i] != Some(v) {
                log(format!("tiles: {menu} {name} list scrolled to {} of {}", n(v), n(self.views[i].counts.most())));
                self.drawn[i] = Some(v);
            }
            if v != self.views[i].value {
                log(format!("tiles: {menu} {name} list drawn at {}, not the {} written", n(v), n(self.views[i].value)));
            }
        }
    }
}

pub(super) fn side_name(side: Side) -> &'static str {
    match side {
        Side::Container => "container",
        Side::Player => "player",
    }
}

/// The mark and clip writes that follow what is in the tree, after the scripts and before
/// the drawing: a tile injected or a window enabled at any time is covered from that frame on.
/// A walk of the menu's tiles, writing only what is not there yet.
pub fn mark_tiles(ui: &mut Ui, paths: &Paths) {
    mark_menu(ui, paths.menu, &paths.lists);
}

/// [`mark_tiles`] by the menu's name and its lists' paths: for an adapter without [`Paths`].
pub(super) fn mark_menu(ui: &mut Ui, menu_name: &str, lists: &[&str]) {
    let Some(menu) = ui.menu(menu_name) else { return };
    fnv_ui::input::mark_clip_windows(ui, menu);
    let mut stack = vec![menu];
    while let Some(t) = stack.pop() {
        if !ui.is_live(t) {
            continue;
        }
        let tile = ui.tile(t);
        stack.extend(tile.children.iter().copied());
        if !tile.get(OWN_ALPHA).is_some_and(Value::truthy) {
            ui.set_trait(t, OWN_ALPHA, Value::Num(1.0));
        }
    }
    for list_path in lists {
        if let Some(list_id) = list::find_or_resolve(ui, list_path) {
            if let Some(hl) = ui
                .tile(list_id)
                .children
                .iter()
                .copied()
                .find(|&c| ui.is_live(c) && ui.tile(c).name.eq_ignore_ascii_case(list::HIGHLIGHT))
            {
                ui.set_trait(hl, HOTRECT_FILL, Value::Num(1.0));
            }
            let rows: Vec<TileId> = ui
                .tile(list_id)
                .children
                .iter()
                .copied()
                .filter(|&c| ui.is_live(c) && ui.tile(c).get("listindex").is_some())
                .collect();
            list::unclip_row_children(ui, list_id, rows);
        }
    }
}

/// Whether the menu takes the pointer and keys this frame: drawn from its tiles and no prompt
/// over it, hand-built or from tiles (no click goes past the prompt [documented:
/// quantity_menu.xml, `&no_click_past;`]).
pub fn takes_input(menu: Option<TileId>, prompt: bool) -> Option<TileId> {
    menu.filter(|_| !prompt)
}

/// Whether the pointer's coming onto a row selects it: it moved there this frame, the wheel
/// does not hold the selection (`crate::menu::WheelHold`) and it is not selected already: so a
/// list moved under a resting pointer leaves the choice alone [owner 2026-10-22].
pub fn hover_selects(moved: bool, wheel_holds: bool, already: bool) -> bool {
    moved && !wheel_holds && !already
}

/// The commands a pointer click on a row sends, as the hand-built menu's (`menu_mouse`): the
/// row selected and shift, the stack; another row, it selected and acted on; the row selected,
/// its action.
pub fn row_commands(side: Side, index: usize, on_it: bool, shift: bool) -> Vec<crate::menu::model::Command> {
    row_commands_with(side, index, on_it, shift, false)
}

/// [`row_commands`] with optional Shift/Ctrl quantity-select shortcut routing
/// (`quantity-select-short-keys`, #3799) [design: Shift takes precedence over Ctrl when both
/// are held].
pub fn row_commands_with(side: Side, index: usize, on_it: bool, shift: bool, ctrl_single: bool) -> Vec<crate::menu::model::Command> {
    use crate::menu::model::Command;
    match (on_it, shift, ctrl_single) {
        (true, true, _) => vec![Command::Stack],
        (true, false, true) => vec![Command::OneSingle],
        (false, _, _) => vec![Command::Hover(side, index), if shift { Command::Stack } else if ctrl_single { Command::OneSingle } else { Command::One }],
        (true, false, false) => vec![Command::Select(side, index)],
    }
}

#[cfg(test)]
#[path = "item_menu_ysi_tests.rs"]
mod item_menu_ysi_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_sim::FormId;

    #[test]
    fn an_unchanged_list_rebuilds_its_window_when_clipping_returns() {
        check_clipping_toggle(false);
    }

    #[test]
    fn a_variable_height_list_remeasures_when_clipping_returns() {
        check_clipping_toggle(true);
    }

    #[derive(Default)]
    struct TestFonts {
        revision: usize,
        attempts: usize,
        unavailable: bool,
    }

    impl super::super::stats_menu::PageFonts for TestFonts {
        fn text_metrics(&self) -> super::super::draw::TextMetricsRevision {
            super::super::draw::TextMetricsRevision::for_test(self.revision)
        }

        fn row_text_heights(&mut self, _: f64, _: Option<f64>, labels: &[&str], _: bool) -> Option<Vec<f64>> {
            self.attempts += 1;
            (!self.unavailable).then(|| {
                labels.iter().map(|label| 10.0 + label.len() as f64 + self.revision as f64).collect()
            })
        }

        fn write_sizes(&mut self, _: &mut Ui, _: &[TileId], _: &mut SizesWritten) -> usize { 0 }
        fn set_out(&mut self, _: &Ui, _: TileId) -> Vec<super::super::draw::Piece> { Vec::new() }
    }

    fn clipping_fixture(variable_height: bool, wrap_source: &str) -> (Ui, MenuTiles, Snapshot) {
        static PATHS: Paths = Paths {
            menu: "Items",
            lists: ["Items/Other", "Items/List"],
            titles: ["Items/OtherTitle", "Items/Title"],
            template: "RowTemplate",
            row: "Row",
            row_text: "Label",
            row_mark: "Mark",
            targets: &[],
        };
        let xml = r#"
            <menu name="Items"><user1>120</user1>
                <rect name="List"><height>80</height><user0>1</user0>
                    <clipwindow><copy src="me()" trait="user0"/></clipwindow>
                </rect>
                <template name="RowTemplate">
                    <rect name="Row"><height>20</height><text name="Label"/></rect>
                </template>
            </menu>
        "#;
        let xml = if variable_height {
            xml.replace("<height>20</height>", "<_VerticalSpacing>4</_VerticalSpacing>")
                .replace(r#"<text name="Label"/>"#, &format!(r#"<text name="Label"><wrapwidth><copy src="{wrap_source}" trait="user1"/></wrapwidth></text>"#))
        } else {
            xml.to_owned()
        };
        let source = fnv_ui::MemSource::default().with("items.xml", &xml);
        let mut ui = Ui::new();
        let root = ui.load_menu(&source, "items.xml").unwrap();
        let side = Side::Player;
        let mut model = Snapshot {
            lists: Default::default(),
            titles: Default::default(),
            weight: String::new(),
            focus: side,
            pointer_pick: false,
            asking: false,
            navigated: 0,
            card: None,
            icon: None,
            take_all: false,
            take_all_hint: String::new(),
            note: None,
            ysi_icons: false,
        };
        model.lists[side as usize].rows = (1..=64).map(|id| RowShown {
            key: RowKey { units: (FormId(id), None, 0), reference: None, nth: 0 },
            name: format!("Item{id}"),
            text: format!("Item {id}"),
            equipped: false,
            dim: false,
            ysi: None,
        }).collect();

        let mut tiles = MenuTiles::new(&PATHS);
        tiles.set_virtualization(true);
        assert!(tiles.is_new(root, &model));
        (ui, tiles, model)
    }

    #[test]
    fn an_unmeasurable_list_retries_only_when_inputs_change() {
        let (mut ui, mut tiles, model) = clipping_fixture(true, "Items");
        let side = Side::Player;
        let i = side as usize;
        let mut fonts = TestFonts { unavailable: true, ..Default::default() };
        measure_list_rows(&mut ui, &model, &mut tiles, &mut fonts);
        write_lists(&mut ui, &model, &mut tiles);
        assert_eq!(fonts.attempts, 1);
        assert!(tiles.row_offsets[i].is_none());
        assert_eq!(tiles.rows[i].len(), 64);

        let shape = ui.shape();
        assert!(!refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 1);
        assert_eq!(ui.shape(), shape, "an unchanged frame should create no probe tile");

        fonts.revision += 1;
        assert!(!refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 2);
        assert!(!refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 2);

        assert!(ui.set_float("Items/user1", 180.0));
        assert!(!refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 3);

        assert!(ui.set_float("Items/List/user0", 0.0));
        assert!(!refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 3);
        assert!(ui.set_float("Items/List/user0", 1.0));
        fonts.unavailable = false;
        assert!(refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 4);
        assert!(tiles.row_offsets[i].as_ref().unwrap().covers(64));
        assert!(tiles.windowed(side));
        assert!(tiles.rows[i].len() < 64);
    }

    #[test]
    fn a_late_wrap_width_source_retries_a_failed_probe() {
        let (mut ui, mut tiles, model) = clipping_fixture(true, "LateWidth");
        let side = Side::Player;
        let i = side as usize;
        let mut fonts = TestFonts::default();
        measure_list_rows(&mut ui, &model, &mut tiles, &mut fonts);
        write_lists(&mut ui, &model, &mut tiles);
        assert!(tiles.failed_measurements[i].is_some());
        assert_eq!(fonts.attempts, 0);
        assert_eq!(tiles.rows[i].len(), 64);

        let shape = ui.shape();
        assert!(!refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(ui.shape(), shape, "an unchanged frame should create no probe tile");

        assert!(ui.inject_text(&fnv_ui::MemSource::default(), "Items",
            r#"<rect name="LateWidth"><user1>180</user1></rect>"#));
        assert!(refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert_eq!(fonts.attempts, 1);
        assert!(tiles.failed_measurements[i].is_none());
        assert!(tiles.row_offsets[i].as_ref().unwrap().covers(64));
        assert!(tiles.windowed(side));
        assert!(tiles.rows[i].len() < 64);
    }

    fn check_clipping_toggle(variable_height: bool) {
        let (mut ui, mut tiles, model) = clipping_fixture(variable_height, "Items");
        let side = Side::Player;
        let mut fonts = TestFonts::default();
        measure_list_rows(&mut ui, &model, &mut tiles, &mut fonts);
        let original_offsets = tiles.row_offsets[side as usize].clone();
        assert_eq!(original_offsets.is_some(), variable_height);
        write_lists(&mut ui, &model, &mut tiles);
        let count = tiles.rows[side as usize].len();
        assert!(tiles.windowed(side));
        assert!(count < 64);
        assert!(ui.find_tile("Items/List/Item64").is_none());

        assert!(ui.set_float("Items/List/user0", 0.0));
        ui.update();
        fonts.revision += 1;
        assert!(refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert!(tiles.row_offsets[side as usize].is_none());
        assert!(!tiles.windowed(side));
        assert_eq!(tiles.rows[side as usize].len(), 64);
        assert!(ui.find_tile("Items/List/Item64").is_some());

        assert!(ui.set_float("Items/List/user0", 1.0));
        assert!(refresh_shown_windows(&mut ui, &mut tiles, &mut fonts));
        assert!(tiles.windowed(side));
        if let Some(before) = original_offsets {
            let offsets = tiles.row_offsets[side as usize].as_ref().unwrap();
            assert!(offsets.covers(64));
            assert!(offsets.edges()[64] > before.edges()[64]);
            assert!(tiles.rows[side as usize].len() < 64);
        } else {
            assert_eq!(tiles.rows[side as usize].len(), count);
        }
        assert!(ui.find_tile("Items/List/Item64").is_none());
        assert_eq!(tiles.shown(), Some(&model));
    }

    /// #3442: the ammo the weapon loads now carries the equipped mark in the list drawn
    /// from tiles, as in the hand-built one.
    #[test]
    fn the_loaded_ammo_s_row_carries_the_equipped_mark() {
        let row = |item: u32, equipped: bool, loaded: bool| Row {
            item: FormId(item),
            at: None,
            name: format!("Item {item}"),
            count: 12,
            weight: None,
            value: None,
            kind: None,
            equipped,
            quest: false,
            condition: None,
            icon: None,
            price: None,
            bartered: false,
            loaded,
            dim: false,
            mods: 0,
            mods_value: 0,
            folder: None,
            reference: None,
            live: false,
            source: None,
            ysi: None,
        };
        let shown = rows_shown(&[row(1, false, false), row(2, false, true), row(3, true, false)], true);
        assert_eq!(shown.iter().map(|r| r.equipped).collect::<Vec<_>>(), [false, true, true]);
    }
}
