//! T15c: the parts of a `list_box.xml` list a menu's model has to do itself: rows made from
//! a template and kept by what they stand for, their measured places, the scroll counts and
//! the viewport, the highlight, the scrollbar's pieces and the marker's drag. The menu's
//! rules stay outside it: a menu gives its rows' keys and strings, and is told what was
//! clicked (`super::container_menu`).
//!
//! What the prefab leaves to code [documented: `list_box.xml`, "Set in code"; observed: the
//! container capture, barter-menu.md §8]:
//!
//! - **The rows**: a row's `_y` is the sum of the heights above it; its `height` is its
//!   text's height and the template's `_VerticalSpacing`, unless the template gave one. The
//!   file itself moves a row up by `_current_value` × `_scroll_delta` (`list_box_template.xml`),
//!   so nothing here or in the layout subtracts the scroll again.
//! - **The counts** ([`counts`]): what is left over, in rows of the average height and
//!   rounded up, gives the positions after the first; the scrollbar has one item more and 1
//!   visible, and `_scroll_delta` is what is left over by those positions; a list that fits
//!   has 1 item and keeps the file's `_scroll_delta`.
//! - **The highlight**: `_highlight_y` the selected row's place after the scroll,
//!   `_selected_height` its height; -1 and 0 with none, which the file reads as hidden.
//! - **The scroll**: a menu's own state ([`write_value`]). The prefab's `_current_value`
//!   sums the arrows' and page areas' `clicked` from 0 in this tree (an expression starts
//!   from 0, `fnv_ui`), so the value is written again on every frame after the clicks, and
//!   `_SetInCode` poked [documented: scrollbar_vert.xml], as the wait menu's slider.

use super::menus::Tiled;
use fnv_ui::{TileId, Ui, Value};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// A row key that can be indexed in one pass without changing the row models: most use
/// their [`Hash`] impl; keys carrying a float `Extra` hash its fields explicitly.
pub trait ReconcileKey: PartialEq + Clone {
    fn hash_into<H: Hasher>(&self, state: &mut H);

    fn reconcile_hash(&self) -> u64 {
        let mut state = std::collections::hash_map::DefaultHasher::new();
        self.hash_into(&mut state);
        state.finish()
    }
}

macro_rules! impl_reconcile_key_hash {
    ($($ty:ty),* $(,)?) => {
        $(impl ReconcileKey for $ty {
            fn hash_into<H: Hasher>(&self, state: &mut H) {
                std::hash::Hash::hash(self, state);
            }
        })*
    };
}

impl_reconcile_key_hash!(u8, u32, usize, bool, fnv_sim::FormId, crate::menu::model::RowKey);

impl ReconcileKey for fnv_sim::inventory::Extra {
    fn hash_into<H: Hasher>(&self, state: &mut H) {
        let condition = self.condition.map(|c| if c == 0.0 { 0.0f32.to_bits() } else { c.to_bits() });
        condition.hash(state);
        self.owner.hash(state);
        self.equipped.hash(state);
        self.mods.hash(state);
        self.live.hash(state);
        self.magazine.hash(state);
    }
}

impl<T: ReconcileKey> ReconcileKey for Option<T> {
    fn hash_into<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        if let Some(value) = self {
            value.hash_into(state);
        }
    }
}

impl<A: ReconcileKey, B: ReconcileKey> ReconcileKey for (A, B) {
    fn hash_into<H: Hasher>(&self, state: &mut H) {
        self.0.hash_into(state);
        self.1.hash_into(state);
    }
}

impl<A: ReconcileKey, B: ReconcileKey, C: ReconcileKey> ReconcileKey for (A, B, C) {
    fn hash_into<H: Hasher>(&self, state: &mut H) {
        self.0.hash_into(state);
        self.1.hash_into(state);
        self.2.hash_into(state);
    }
}

/// The scrollbar's and the row's names [documented: list_box.xml, scrollbar_vert.xml].
pub const SCROLLBAR: &str = "lb_scrollbar";
pub const HIGHLIGHT: &str = "lb_highlight_box";
pub const MARKER: &str = "scrollbar_vert_marker";
pub const UP: &str = "scrollbar_vert_up";
pub const DOWN: &str = "scrollbar_vert_down";
pub const PAGE_UP: &str = "scrollbar_vert_page_up";
pub const PAGE_DOWN: &str = "scrollbar_vert_page_down";

pub(super) fn child(ui: &Ui, tile: TileId, name: &str) -> Option<TileId> {
    ui.tile(tile).children.iter().copied().find(|&c| ui.is_live(c) && ui.tile(c).name.eq_ignore_ascii_case(name))
}

fn num(ui: &Ui, tile: TileId, name: &str) -> f64 {
    ui.tile(tile).get(name).map_or(0.0, Value::num)
}

/// Write a numeric trait only when its plain value differs or it is expression-driven,
/// avoiding redundant `Ui::set_trait` bookkeeping across hundreds of unchanged list rows [design].
fn keep_num(ui: &mut Ui, tile: TileId, name: &str, v: f64) {
    let tile_ref = ui.tile(tile);
    if let Some(k) = tile_ref.trait_index(name) {
        let tr = &tile_ref.traits[k];
        if tr.expr.is_none() && tr.value == Value::Num(v) {
            return;
        }
    }
    ui.set_trait(tile, name, Value::Num(v));
}

/// A row the code made: what it stands for, and a height its template gave.
#[derive(Clone, Debug, PartialEq)]
pub struct RowTile<K> {
    pub tile: TileId,
    pub key: K,
    /// The template's own `height`, when not 0 [documented: list_box_template.xml,
    /// `_VerticalSpacing` "only used if `<height>` == 0"].
    pub fixed: Option<f64>,
}

/// What [`reconcile`] needs of a row: what it stands for and its tile's name.
pub struct Wanted<'a, K> {
    pub key: &'a K,
    /// [observed: a row's tile is named after its item, `GetActiveUIComponentName`
    /// reads it in the capture].
    pub name: &'a str,
}

/// Make `rows` the rows `wanted`, in order: a tile already standing for a key stays that
/// key's, so what a click queued earlier meant stays true; a key gone unloads its tile
/// (the click on it is then on a dead tile), a new key gets a tile from `template` under
/// `list`. `listindex` is written [documented: the template's `visible`]. Returns false when
/// a tile could not be made.
pub fn reconcile<K: ReconcileKey>(ui: &mut Ui, list: &str, template: &str, rows: &mut Vec<RowTile<K>>, wanted: &[Wanted<'_, K>]) -> bool {
    reconcile_at(ui, list, template, rows, wanted, 0)
}

pub(super) fn reconcile_at<K: ReconcileKey>(
    ui: &mut Ui, list: &str, template: &str, rows: &mut Vec<RowTile<K>>, wanted: &[Wanted<'_, K>], start: usize,
) -> bool {
    // Steady frame: the same live rows in the same order need no index, allocation or
    // template work, only their list positions kept in step.
    if rows.len() == wanted.len() && rows.iter().zip(wanted).all(|(row, want)| row.key == *want.key && ui.is_live(row.tile)) {
        for (i, row) in rows.iter().enumerate() {
            ui.set_trait(row.tile, "listindex", Value::Num((start + i) as f64));
        }
        return true;
    }
    let mut had: Vec<Option<RowTile<K>>> = std::mem::take(rows).into_iter().filter(|r| ui.is_live(r.tile)).map(Some).collect();
    // Head of each hash's FIFO chain; equal hashes are walked and compared by key, so
    // collisions stay correct and no row allocates its own queue.
    let mut next_same: Vec<Option<usize>> = vec![None; had.len()];
    let mut by_hash: HashMap<u64, usize> = HashMap::with_capacity(had.len());
    for index in (0..had.len()).rev() {
        if let Some(row) = &had[index] {
            let next = by_hash.insert(row.key.reconcile_hash(), index);
            next_same[index] = next;
        }
    }
    let list_id = find_or_resolve(ui, list);
    let mem = fnv_ui::MemSource::default();
    let mut compiled: Option<fnv_ui::CompiledTemplate> = None;
    let mut compile_checked = false;
    let mut ok = true;
    for (i, w) in wanted.iter().enumerate() {
        let hash = w.key.reconcile_hash();
        let mut existing = None;
        let mut previous = None;
        let mut cursor = by_hash.get(&hash).copied();
        while let Some(at) = cursor {
            if had[at].as_ref().is_some_and(|row| row.key == *w.key) {
                let next = next_same[at];
                match (previous, next) {
                    (Some(prev), _) => next_same[prev] = next,
                    (None, Some(next)) => {
                        by_hash.insert(hash, next);
                    }
                    (None, None) => {
                        by_hash.remove(&hash);
                    }
                }
                existing = Some(at);
                break;
            }
            previous = Some(at);
            cursor = next_same[at];
        }
        let row = match existing {
            Some(at) => had[at].take().expect("a queued row index is used once"),
            None => {
                let Some(parent) = list_id else {
                    ok = false;
                    continue;
                };
                // Compile the row template once for this reconcile pass: every new row then
                // clones its parsed traits and tile shape instead of re-walking the XML.
                if !compile_checked {
                    compile_checked = true;
                    compiled = ui.compile_template_under(&mem, parent, template);
                }
                let made = match compiled.as_ref() {
                    Some(compiled) => ui.add_compiled_template_under(parent, compiled, Some(w.name), fnv_ui::Origin::Code),
                    // A template with a deferred include (rare) keeps the direct path, which
                    // can still read its source.
                    None => ui.add_code_tile_from_template_under(&mem, parent, template, Some(w.name)),
                };
                let Some(tile) = made else {
                    ok = false;
                    continue;
                };
                let fixed = Some(num(ui, tile, "height")).filter(|h| *h > 0.0);
                RowTile { tile, key: w.key.clone(), fixed }
            }
        };
        ui.set_trait(row.tile, "listindex", Value::Num((start + i) as f64));
        rows.push(row);
    }
    for r in had.into_iter().flatten() {
        ui.unload_tile(r.tile);
    }
    ok
}

/// [documented: GECK wiki `clipwindow`] In `list_box.xml` + `list_box_template.xml`,
/// `<clips> 1 </clips>` on a list row opts the row into clipping by its parent
/// `<clipwindow>` rather than cropping the row's own children (`ListItemText`,
/// value/modifier text, markers) to the row's box. Because
/// `fnv_ui::input::clips_children` treats `<clips>` as a self-clipper for legacy
/// layouts, mark live direct children of a `<clips>` row under a `<clipwindow>` list
/// with [`fnv_ui::input::OUTSIDE_CLIP`] so their clip is `parent.clip_above` (the
/// list's `<clipwindow>` itself), preserving list-window clipping and pointer hits.
pub fn unclip_row_children(ui: &mut Ui, list: TileId, rows: impl IntoIterator<Item = TileId>) {
    if !ui.is_live(list) || !ui.tile(list).get("clipwindow").is_some_and(Value::truthy) {
        return;
    }
    for row in rows {
        if !ui.is_live(row) || !ui.tile(row).get("clips").is_some_and(Value::truthy) {
            continue;
        }
        let children = ui.tile(row).children.clone();
        for child in children {
            if ui.is_live(child) {
                ui.write_changed(child, fnv_ui::input::OUTSIDE_CLIP, Value::Num(1.0));
            }
        }
    }
}

/// The rows' heights from their text tiles `text` ([`write_text_sizes`] wrote each size, at
/// its final wrap width): the template's height, else the text's and `_VerticalSpacing`. Each
/// row's `height` and `_y` are written. Returns the heights.
///
/// [`write_text_sizes`]: super::menus::write_text_sizes
pub fn measure_rows<K>(ui: &mut Ui, rows: &[RowTile<K>], text: &str) -> Vec<f64> {
    measure_rows_sized(ui,rows,text,1.0,0.0)
}

fn measure_rows_sized<K>(ui:&mut Ui,rows:&[RowTile<K>],text:&str,scale:f32,minimum:f64)->Vec<f64> {
    let mut y = 0.0;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let measured = child(ui, r.tile, text).map_or(0.0, |t| num(ui, t, "height"));
        let spacing=num(ui,r.tile,"_VerticalSpacing")*f64::from(scale);
        let height=if scale==1.0 {r.fixed.unwrap_or(measured+spacing)}
            else {r.fixed.map_or(measured+spacing,|fixed|(fixed*f64::from(scale)).max(measured+spacing).max(fixed)).max(minimum)};
        keep_num(ui, r.tile, "height", height);
        keep_num(ui, r.tile, "_y", y);
        out.push(height);
        y += height;
    }
    out
}

/// The scrollbar's counts and the scroll step of a list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counts {
    pub items: f64,
    pub visible: f64,
    /// Units a value of the scrollbar moves the rows; `None`: the file's own.
    pub delta: Option<f64>,
}

impl Counts {
    /// The highest value of the scrollbar [documented: scrollbar_vert.xml's `_current_value`].
    pub fn most(&self) -> f64 {
        (self.items - self.visible).max(0.0)
    }
}

/// The counts of rows `heights` in a list `page` high [observed: three lists of the container
/// capture, 15 rows 885 high: 10 items, delta 57.78; 16 rows 937 high: 11, 57.20, twice;
/// lists that fit: 1 item; the recipe capture, 41 rows: 37 items, delta 60.75]. The positions
/// after the first are what overflows over the rows' average height, rounded up [hypothesis:
/// it fits all 15 lists read, the test `the_counts_fit_the_lists_read_in_the_original` holds
/// them; counting the rows whole from the top, as this did, fits most of them but is one short
/// on an inventory list with one row of two lines, 8 items read]. A list that fits has no delta of its own here: the capture read the file's 26
/// on a right list with nothing filtered and 57.2 on one with 15 of 16 rows filtered [observed];
/// and the recipe capture's last filter, 7 rows that fit, read the 60.75 of the list before it;
/// that every list keeps its last delta so is [hypothesis] from those two (the caller's
/// `file_delta`, [`write_counts`]).
pub fn counts(heights: &[f64], page: f64) -> Counts {
    counts_from_extent(heights.len(), heights.iter().sum(), page)
}

fn counts_from_extent(rows: usize, total: f64, page: f64) -> Counts {
    if total <= page {
        return Counts { items: 1.0, visible: 1.0, delta: None };
    }
    let over = total - page;
    // A hair under, so an exact number of rows is that number. A first row taller than the list
    // still scrolls.
    let positions = (over * rows as f64 / total - 1e-9).ceil().max(1.0);
    Counts { items: positions + 1.0, visible: 1.0, delta: Some(over / positions) }
}

/// The scroll to show a row whose top is `top` and height `height`, moved as little as keeps
/// it whole: `value` when it already shows whole. A row taller than the list shows its top.
pub fn keep_row_shown(value: f64, top: f64, height: f64, page: f64, delta: f64, most: f64) -> f64 {
    if delta <= 0.0 {
        return 0.0;
    }
    let mut v = value;
    if (top + height) - v * delta > page {
        v = ((top + height - page) / delta - 1e-9).ceil();
    }
    if top - v * delta < 0.0 {
        v = (top / delta + 1e-9).floor();
    }
    v.clamp(0.0, most.max(0.0))
}

/// Write the counts [`counts`] and the file's `_scroll_delta`, which a list that fits gets
/// back from `file_delta` (what the tile had when no code had written it).
pub fn write_counts(ui: &mut Ui, list: TileId, c: &Counts, file_delta: f64) {
    keep_num(ui, list, "_scroll_delta", c.delta.unwrap_or(file_delta));
    if let Some(bar) = child(ui, list, SCROLLBAR) {
        keep_num(ui, bar, "_number_of_items", c.items);
        keep_num(ui, bar, "_number_of_visible_items", c.visible);
    }
}

/// Write the scrollbar's value and poke `_SetInCode` [documented: scrollbar_vert.xml].
pub fn write_value(ui: &mut Ui, list: TileId, value: f64) {
    if let Some(bar) = child(ui, list, SCROLLBAR) {
        write_bar_value(ui, bar, value);
    }
}

/// [`write_value`] on a scrollbar by its own tile: a bar that is no list's `lb_scrollbar`.
pub fn write_bar_value(ui: &mut Ui, bar: TileId, value: f64) {
    ui.set_trait(bar, "_current_value", Value::Num(value));
    ui.set_trait(bar, "_SetInCode", Value::Num(1.0));
}

/// Write the highlight: `selected` the row's top and height before the scroll, none hiding it
/// (`_highlight_y` -1, `_selected_height` 0) [observed: the original's list without a
/// selection and the one with, and -23.11 for a row at 208 with value 4 of delta 57.78].
pub fn write_highlight(ui: &mut Ui, list: TileId, selected: Option<(f64, f64)>, value: f64) {
    let delta = num(ui, list, "_scroll_delta");
    let (y, h) = selected.map_or((-1.0, 0.0), |(top, height)| (top - value * delta, height));
    keep_num(ui, list, "_highlight_y", y);
    keep_num(ui, list, "_selected_height", h);
}

/// The scrollbar's value in the tree, once worked out: what is drawn.
pub fn value_shown(ui: &Ui, list: TileId) -> Option<f64> {
    child(ui, list, SCROLLBAR).and_then(|b| ui.tile(b).get("_current_value")).map(Value::num)
}

/// What a click on a scrollbar's piece does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPiece {
    Up,
    Down,
    PageUp,
    PageDown,
    Marker,
}

/// The scrollbar piece `tile` is, by its name.
pub fn bar_piece(ui: &Ui, tile: TileId) -> Option<BarPiece> {
    let name = ui.tile(tile).name.to_ascii_lowercase();
    Some(match name.as_str() {
        UP => BarPiece::Up,
        DOWN => BarPiece::Down,
        PAGE_UP => BarPiece::PageUp,
        PAGE_DOWN => BarPiece::PageDown,
        MARKER => BarPiece::Marker,
        _ => return None,
    })
}

/// The value a click on a piece leads to from `value`: the file's `_step_size` for the
/// arrows, its `_jump_size` for the page areas [documented: scrollbar_vert.xml, list_box.xml;
/// observed: a page click from 4 to the end at 9, then an arrow to 8, a page to 2]. Whole
/// values, held in the bar's range. The marker drags instead ([`marker_grab`]).
pub fn after_piece(ui: &Ui, list: TileId, piece: BarPiece, value: f64) -> Option<f64> {
    after_piece_on(ui, child(ui, list, SCROLLBAR)?, piece, value)
}

/// [`after_piece`] on a scrollbar by its own tile.
pub fn after_piece_on(ui: &Ui, bar: TileId, piece: BarPiece, value: f64) -> Option<f64> {
    let (step, jump) = (num(ui, bar, "_step_size"), num(ui, bar, "_jump_size"));
    let by = match piece {
        BarPiece::Up => -step,
        BarPiece::Down => step,
        BarPiece::PageUp => -jump,
        BarPiece::PageDown => jump,
        BarPiece::Marker => return None,
    };
    let most = (num(ui, bar, "_number_of_items") - num(ui, bar, "_number_of_visible_items")).max(0.0);
    Some((value + by).clamp(0.0, most))
}

/// What a press on a marker holds while it drags: the menu and list it was made in (for a bar
/// that is no list's, what the menu knows it by), its bar, the bar's top and how far under the
/// marker's top the pointer took it (interface units).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub menu: TileId,
    pub list: TileId,
    pub bar: TileId,
    pub top: f64,
    pub grab: f64,
}

/// Whether a drag goes on: the press held and that very menu still drawn from its tiles and
/// taking input (`now`); a menu closed or built again ends it, on any frame.
pub fn drag_holds(drag: &Drag, now: Option<TileId>, held: bool) -> bool {
    held && now == Some(drag.menu)
}

/// The [`Drag`] of a press on the marker of `list`, in `menu`.
pub fn marker_grab(ui: &Ui, menu: TileId, list: TileId, pointer_y: f64) -> Option<Drag> {
    marker_grab_on(ui, menu, list, child(ui, list, SCROLLBAR)?, pointer_y)
}

/// [`marker_grab`] of a scrollbar by its own tile; `owner` is what [`Drag::list`] holds.
pub fn marker_grab_on(ui: &Ui, menu: TileId, owner: TileId, bar: TileId, pointer_y: f64) -> Option<Drag> {
    let marker = child(ui, bar, MARKER)?;
    let placed = super::layout::tile_box(ui, marker, &|_, _, _| (0.0, 0.0), true)?.rect;
    Some(Drag { menu, list: owner, bar, top: placed.top - num(ui, marker, "y"), grab: pointer_y - placed.top })
}

/// The value for the pointer at `pointer_y` with the marker held: the marker's place over the
/// file's `_step_height`, whole values [documented: scrollbar_vert.xml's `_drag_value`; design:
/// the marker's own drag traits are not built, as the wait menu's slider].
pub fn value_under(ui: &Ui, drag: Drag, pointer_y: f64) -> Option<f64> {
    let bar = drag.bar;
    if !ui.is_live(bar) {
        return None;
    }
    let marker = child(ui, bar, MARKER)?;
    let step = num(ui, marker, "_step_height");
    if step <= 0.0 {
        return None;
    }
    let most = (num(ui, bar, "_number_of_items") - num(ui, bar, "_number_of_visible_items")).max(0.0);
    // A hair over, so a marker held where it stands gives its own value back.
    Some(((pointer_y - drag.grab - drag.top) / step + 1e-9).floor().clamp(0.0, most))
}

/// A list's view: where it is scrolled, and what the last frame worked out. `K` is what a
/// row stands for ([`RowTile::key`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ListView<K> {
    /// The scrollbar's value, whole.
    pub(super) value: f64,
    pub(super) counts: Counts,
    /// The highlighted row's top and height before the scroll.
    selected: Option<(f64, f64)>,
    /// The highlighted row the scroll last followed.
    watched: Option<K>,
    /// Its top and height, the list's height, the scroll's scale and its highest value then.
    geometry: Option<(f64, f64, f64, f64, f64)>,
    /// The caller's count of the keys' moves then ([`settle_list`]'s `navigated`).
    navigated: u32,
    /// The `_scroll_delta` a list that fits keeps: its last overflowing one, the file's before
    /// that (26) [observed once: 15 of 16 rows filtered read 57.2; hypothesis: that every list
    /// keeps it so].
    kept_delta: Option<f64>,
    /// The caller's filter of the rows then (a category): a new one starts at the top.
    group: u32,
    /// The file's `_scroll_delta` before any code wrote it, for a list that fits.
    file_delta: Option<f64>,
}

impl<K> Default for ListView<K> {
    fn default() -> Self {
        ListView { value: 0.0, counts: Counts { items: 1.0, visible: 1.0, delta: None }, selected: None, watched: None, geometry: None, navigated: 0, kept_delta: None, group: 0, file_delta: None }
    }
}

impl<K> ListView<K> {
    /// Set the scroll, held in the bar's range (the bar's pieces, the marker's drag): the
    /// view's own, no command of a model's. Returns whether it moved.
    pub(super) fn scroll_to(&mut self, value: f64) -> bool {
        let value = value.clamp(0.0, self.counts.most());
        let moved = value != self.value;
        self.value = value;
        moved
    }

    /// Start the list again at its top, following nothing: the model put its selection back to the
    /// first row while the list was not shown (a page's toggle between two lists), so where it was
    /// scrolled no longer holds.
    pub(super) fn restart(&mut self) {
        self.value = 0.0;
        self.watched = None;
        self.geometry = None;
    }

    /// The scroll and the highlight written from the view: after [`settle_list`]'s places, and
    /// after the input's step and its clicks.
    pub(super) fn rewrite(&self, ui: &mut Ui, list: TileId) {
        write_value(ui, list, self.value);
        write_highlight(ui, list, self.selected, self.value);
    }
}

/// One list's part of a tiled frame, its texts measured and the tree worked out: the rows
/// placed, the counts written, the scroll held in range. `selected` is the row with the
/// highlight, `group` the list's filter (a new one starts at the top), `pointer_pick` that the
/// pointer last moved the selection, `navigated` a count of the keys' moves. The caller then
/// writes the view ([`ListView::rewrite`]) and works the tree out again.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle_list<K: PartialEq + Clone>(ui: &mut Ui, list_tile: TileId, rows: &[RowTile<K>], row_text: &str, view: &mut ListView<K>, selected: Option<usize>, group: u32, pointer_pick: bool, navigated: u32) {
    settle_list_sized(ui,list_tile,rows,row_text,view,RowLayout {selected,group,pointer_pick,navigated,text_scale:1.0,minimum_height:0.0});
}

/// Selection and typography for the existing fixed list viewport.
#[derive(Clone, Copy)]
pub(super) struct RowLayout {
    pub selected:Option<usize>,pub group:u32,pub pointer_pick:bool,pub navigated:u32,pub text_scale:f32,pub minimum_height:f64,
}
pub(super) fn settle_list_sized<K:PartialEq+Clone>(ui:&mut Ui,list_tile:TileId,rows:&[RowTile<K>],
    row_text:&str,view:&mut ListView<K>,layout:RowLayout) {
    let RowLayout {selected,group,pointer_pick,navigated,text_scale,minimum_height}=layout;
    let heights = measure_rows_sized(ui, rows, row_text,text_scale,minimum_height);
    let page = ui.tile(list_tile).get("height").map_or(0.0, Value::num);
    let counts = counts(&heights, page);
    let picked = selected.filter(|&k| k < heights.len());
    let selection = picked.map(|k| (rows[k].key.clone(), heights[..k].iter().sum(), heights[k]));
    view.settle(ui, list_tile, page, counts, selection, RowLayout { selected, group, pointer_pick, navigated, text_scale, minimum_height });
}

impl<K: PartialEq> ListView<K> {
    fn settle(
        &mut self, ui: &mut Ui, list: TileId, page: f64, counts: Counts, selection: Option<(K, f64, f64)>, layout: RowLayout,
    ) {
        let file_delta = *self.file_delta.get_or_insert_with(|| ui.tile(list).get("_scroll_delta").map_or(26.0, Value::num));
        self.kept_delta = counts.delta.or(self.kept_delta);
        write_counts(ui, list, &counts, self.kept_delta.unwrap_or(file_delta));
        self.counts = counts;
        if self.group != layout.group {
            self.group = layout.group;
            self.value = 0.0;
        }
        self.selected = selection.as_ref().map(|(_, top, height)| (*top, *height));
        let key = selection.map(|(key, _, _)| key);
        let scale = counts.delta.unwrap_or(file_delta);
        let geometry = self.selected.map(|(top, height)| (top, height, page, scale, counts.most()));
        // Only navigation or geometry changes can move the view to the selection.
        // The scrollbar otherwise moves independently of the selected row.
        let moved = self.watched != key || self.navigated != layout.navigated || self.geometry != geometry;
        if let (true, true, Some((top, height))) = (!layout.pointer_pick, moved, self.selected) {
            self.value = keep_row_shown(self.value, top, height, page, scale, counts.most());
        }
        self.watched = key;
        self.geometry = geometry;
        self.navigated = layout.navigated;
        self.value = self.value.clamp(0.0, counts.most());
    }
}

/// Absolute model range and full-list geometry for a clipped list.
pub(super) struct RowWindow {
    pub range: std::ops::Range<usize>,
    geometry: RowGeometry,
}

pub(super) const MIN_VIRTUALIZED_ROWS: usize = 32;
pub(super) type RowOffsets = std::sync::Arc<MeasuredRows>;

pub(super) struct MeasuredRows {
    edges: Vec<f64>,
    sources: Vec<RowMeasurementSource>,
    font_revision: super::draw::TextMetricsRevision,
}

pub(super) enum RowMeasurementSource {
    Value(TileId, String, Option<Value>),
    Missing(TileId, fnv_ui::expr::Src),
    MissingName(TileId, String),
}

pub(super) fn measurement_sources_changed(ui: &Ui, sources: &[RowMeasurementSource]) -> bool {
    sources.iter().any(|source| match source {
        RowMeasurementSource::Value(tile, name, value) => {
            !ui.is_live(*tile) || ui.tile(*tile).get(name) != value.as_ref()
        }
        RowMeasurementSource::Missing(tile, src) => !ui.is_live(*tile) || ui.resolve(*tile, src).is_some(),
        RowMeasurementSource::MissingName(root, name) => {
            !ui.is_live(*root) || super::stats_menu::find_named(ui, *root, name).is_some() || ui.menu(name).is_some()
        }
    })
}

fn remember_missing_source(
    ui: &Ui, row: TileId, from: TileId, src: &fnv_ui::expr::Src, sources: &mut Vec<RowMeasurementSource>,
) {
    use fnv_ui::expr::Src;
    if !super::stats_menu::inside(ui, from, row) {
        sources.push(RowMeasurementSource::Missing(from, src.clone()));
        return;
    }
    // Probe tiles are temporary. Keep a live origin for lookups that can
    // start resolving after the probe is removed.
    let root = ui.root_of(row);
    let mut relative = src;
    let bare;
    match src {
        Src::Named(name) => {
            bare = Src::parse(&format!("{name}()"));
            if matches!(bare, Src::Parent | Src::Grandparent | Src::Child(None) | Src::Sibling(None)) {
                // These bare names can fall back to a relative lookup. Check
                // the name separately so the menu root's relatives cannot
                // satisfy a reference from inside the deleted probe.
                sources.push(RowMeasurementSource::MissingName(root, name.clone()));
                relative = &bare;
            } else {
                sources.push(RowMeasurementSource::Missing(root, src.clone()));
                return;
            }
        }
        Src::Screen | Src::Globals | Src::Strings => {
            sources.push(RowMeasurementSource::Missing(root, src.clone()));
            return;
        }
        _ => {}
    }
    if let Src::Sibling(name) = relative {
        if let Some(list) = ui.tile(row).parent.filter(|_| from == row) {
            sources.push(RowMeasurementSource::Missing(list, Src::Child(name.clone())));
        }
    }
}

impl MeasuredRows {
    pub(super) fn covers(&self, rows: usize) -> bool {
        self.edges.len() == rows + 1
    }

    pub(super) fn stale(&self, ui: &Ui, metrics: super::draw::TextMetricsRevision) -> bool {
        self.font_revision != metrics || measurement_sources_changed(ui, &self.sources)
    }

    #[cfg(test)]
    pub(super) fn edges(&self) -> &[f64] {
        &self.edges
    }

    pub(super) fn heights(&self) -> Vec<f64> {
        self.edges.windows(2).map(|w| w[1] - w[0]).collect()
    }
}

/// Resolve a list path, falling back to a descendant search inside its owning menu when a
/// mod wraps the list tile inside an extra container rect [design].
pub(super) fn find_or_resolve(ui: &Ui, path: &str) -> Option<TileId> {
    if let Some(id) = ui.find_tile(path) {
        return Some(id);
    }
    let (menu_name, rest) = path.split_once('/')?;
    let leaf = rest.rsplit('/').next()?;
    let menu = ui.menu(menu_name)?;
    let mut stack = vec![menu];
    while let Some(id) = stack.pop() {
        let tile = ui.tile(id);
        if !tile.live {
            continue;
        }
        if tile.name.eq_ignore_ascii_case(leaf) {
            return Some(id);
        }
        stack.extend(tile.children.iter().rev().copied());
    }
    None
}

enum RowGeometry {
    Uniform(f64),
    Measured(RowOffsets),
}

impl RowGeometry {
    fn top(&self, index: usize) -> f64 {
        match self {
            Self::Uniform(height) => index as f64 * height,
            Self::Measured(offsets) => offsets.edges[index],
        }
    }

    fn row_height(&self, index: usize) -> f64 {
        match self {
            Self::Uniform(height) => *height,
            Self::Measured(offsets) => offsets.edges[index + 1] - offsets.edges[index],
        }
    }

    fn viewport(&self, top: f64, bottom: f64) -> (usize, usize) {
        match self {
            Self::Uniform(height) => ((top / height).floor() as usize, (bottom / height).ceil() as usize),
            Self::Measured(offsets) => (
                offsets.edges.partition_point(|&edge| edge <= top).saturating_sub(1),
                offsets.edges.partition_point(|&edge| edge < bottom),
            ),
        }
    }
}

/// A positive literal height overrides the text's measured height in the existing
/// list layout. Evaluate no new tiles when the template already gives that answer.
pub(super) fn row_template<'a>(ui: &'a Ui, list: TileId, name: &str) -> Option<&'a [fnv_ui::xml::Node]> {
    let mut ancestor = Some(list);
    while let Some(tile) = ancestor {
        let tile = ui.tile(tile);
        if let Some(template) = tile.templates.iter().find(|entry| entry.name.eq_ignore_ascii_case(name)) {
            return Some(&template.body);
        }
        ancestor = tile.parent;
    }
    None
}

pub(super) fn fixed_template_height(ui: &Ui, list: TileId, name: &str) -> Option<f64> {
    use fnv_ui::xml::Node;
    let row = row_template(ui, list, name)?.iter().find_map(|node| match node {
        Node::Element(row) => Some(row),
        _ => None,
    })?;
    let height = row.elements().find(|entry| entry.is("height"))?;
    let [Node::Text(text)] = height.children.as_slice() else { return None };
    text.trim().parse::<f64>().ok().filter(|height| height.is_finite() && *height > 0.0)
}

/// Measure model labels against a single template row when its typography is
/// independent of row content and position. No offscreen row tiles are needed.
pub(super) fn template_offsets(
    ui: &mut Ui, path: &str, template: &str, text_name: &str, labels: &[&str],
    fonts: &mut dyn super::stats_menu::PageFonts,
) -> Option<RowOffsets> {
    let list = find_or_resolve(ui, path)?;
    ui.update();
    template_offsets_with_ysi(ui, list, template, text_name, labels, None, fonts).ok()
}

/// [`template_offsets`] with optional per-row ySI icon tagging so templates whose
/// `ListItemText/wrapwidth` shrinks when `apply_row_icon` shifts `ListItemText/x` still
/// virtualize with exact wrapped row heights [design].
pub(super) fn template_offsets_with_ysi(
    ui: &mut Ui, list: TileId, template: &str, text_name: &str, labels: &[&str],
    ysi_rows: Option<&[bool]>,
    fonts: &mut dyn super::stats_menu::PageFonts,
) -> Result<RowOffsets, Vec<RowMeasurementSource>> {
    let mut sources = Vec::new();
    match probe_row_offsets(ui, list, (template, text_name), labels, ysi_rows, fonts, &mut sources) {
        Some(edges) => Ok(MeasuredRows { edges, sources, font_revision: fonts.text_metrics() }.into()),
        None => Err(sources),
    }
}

fn probe_row_offsets(
    ui: &mut Ui, list: TileId, (template, text_name): (&str, &str), labels: &[&str],
    ysi_rows: Option<&[bool]>, fonts: &mut dyn super::stats_menu::PageFonts, sources: &mut Vec<RowMeasurementSource>,
) -> Option<Vec<f64>> {
    if labels.len() < MIN_VIRTUALIZED_ROWS
        || !ui.tile(list).get("clipwindow").is_some_and(Value::truthy)
        || fixed_template_height(ui, list, template).is_some()
    {
        return None;
    }
    let probe = ui.add_code_tile_from_template_under(&fnv_ui::MemSource::default(), list, template, Some("__nvf_row_measure"))?;
    ui.update();
    let style = (|| {
        let text = child(ui, probe, text_name)?;
        let mut stable = |tile, name| size_dep_is_stable(ui, probe, tile, name, sources, &mut 256);
        if ui.tile(text).trait_index("height").is_some_and(|i| ui.tile(text).traits[i].expr.is_some())
            || !stable(probe, "_VerticalSpacing")
            || !["font", "wrapwidth"].into_iter().all(|name| stable(text, name))
        {
            return None;
        }
        let scale = 1.0;
        let font = num(ui, text, "font");
        let wrap_plain = num(ui, text, "wrapwidth");
        let keep_empty = false;
        let spacing = num(ui, probe, "_VerticalSpacing");
        Some((font, (wrap_plain > 0.0).then_some(wrap_plain / scale), scale, spacing, keep_empty))
    })();
    let ysi_wrap = if let (Some((_, _, scale, _, _)), Some(_)) = (style, ysi_rows) {
        if fnv_game::ui_ysi::menu_has_ysi(ui, list) {
            let dummy = fnv_game::ui_ysi::YsiItemDisplay {
                tag: Some(String::from("tag")),
                icon: Some(String::from("interface\\icons\\dummy.dds")),
                template: fnv_game::ui_ysi::YSI_DEFAULT_TEMPLATE.to_string(),
            };
            fnv_game::ui_ysi::apply_row_icon(ui, &fnv_ui::MemSource::default(), probe, Some(&dummy));
            ui.update();
            let w_ysi = child(ui, probe, text_name).map_or(0.0, |t| num(ui, t, "wrapwidth"));
            // Also probe untagged row with ySI active (when `_ySIBlanks != 0`, untagged rows shift too).
            fnv_game::ui_ysi::apply_row_icon(ui, &fnv_ui::MemSource::default(), probe, None);
            ui.update();
            let w_untagged = child(ui, probe, text_name).map_or(0.0, |t| num(ui, t, "wrapwidth"));
            Some((
                (w_ysi > 0.0).then_some(w_ysi / scale),
                (w_untagged > 0.0).then_some(w_untagged / scale),
            ))
        } else {
            None
        }
    } else {
        None
    };
    ui.unload_tile(probe);
    let (font, wrap_plain, scale, spacing, keep_empty) = style?;
    let heights = match (ysi_rows, ysi_wrap) {
        (Some(tagged), Some((wrap_tagged, wrap_untagged))) if wrap_tagged != wrap_untagged => {
            let mut out = vec![0.0; labels.len()];
            let mut tagged_idx = Vec::new();
            let mut tagged_labels = Vec::new();
            let mut untagged_idx = Vec::new();
            let mut untagged_labels = Vec::new();
            for (idx, (&label, &is_tagged)) in labels.iter().zip(tagged).enumerate() {
                if is_tagged {
                    tagged_idx.push(idx);
                    tagged_labels.push(label);
                } else {
                    untagged_idx.push(idx);
                    untagged_labels.push(label);
                }
            }
            if !tagged_labels.is_empty() {
                let hs = fonts.row_text_heights(font, wrap_tagged, &tagged_labels, keep_empty)?;
                for (idx, h) in tagged_idx.into_iter().zip(hs) {
                    out[idx] = h;
                }
            }
            if !untagged_labels.is_empty() {
                let hs = fonts.row_text_heights(font, wrap_untagged, &untagged_labels, keep_empty)?;
                for (idx, h) in untagged_idx.into_iter().zip(hs) {
                    out[idx] = h;
                }
            }
            out
        }
        (Some(_), Some((wrap_same, _))) => fonts.row_text_heights(font, wrap_same, labels, keep_empty)?,
        _ => fonts.row_text_heights(font, wrap_plain, labels, keep_empty)?,
    };
    let mut offset = 0.0;
    let mut offsets = Vec::with_capacity(heights.len() + 1);
    offsets.push(offset);
    for measured in heights {
        let height = measured * scale + spacing;
        if !height.is_finite() || height <= 0.0 {
            return None;
        }
        offset += height;
        offsets.push(offset);
    }
    Some(offsets)
}

/// Measure full-list row offsets for `StatsMenu` using a single probe tile, supporting both
/// explicit/constant row template heights and text-driven rows with `fallback_spacing` when
/// `_VerticalSpacing <= 0` [design].
pub(super) fn template_offsets_stats(
    ui: &mut Ui, list: TileId, template: &str, text_name: &str, labels: &[&str],
    fallback_spacing: f64,
    fonts: &mut dyn super::stats_menu::PageFonts,
) -> Option<RowOffsets> {
    if labels.len() < MIN_VIRTUALIZED_ROWS {
        return None;
    }
    ui.update();
    if let Some(fixed) = fixed_template_height(ui, list, template) {
        let mut edges = Vec::with_capacity(labels.len() + 1);
        for i in 0..=labels.len() {
            edges.push(i as f64 * fixed);
        }
        return Some(MeasuredRows { edges, sources: Vec::new(), font_revision: fonts.text_metrics() }.into());
    }
    let probe = ui.add_code_tile_from_template_under(&fnv_ui::MemSource::default(), list, template, Some("__nvf_stats_measure"))?;
    ui.update();
    let mut sources = Vec::new();
    enum ProbeStyle {
        Uniform(f64),
        Text { font: f64, wrap: Option<f64>, scale: f64, spacing: f64, keep_empty: bool },
    }
    let style = (|| {
        let text = child(ui, probe, text_name)?;
        let row_tile = ui.tile(probe);
        let computed_h = row_tile.trait_index("height").is_some_and(|k| row_tile.traits[k].expr.is_some());
        let h_val = num(ui, probe, "height");
        if computed_h || h_val > 0.0 {
            // Explicit height: safe to virtualize as uniform if its expression (if any) does
            // not depend on per-row traits (like row string or listindex).
            let stable_h = if computed_h {
                row_tile.trait_index("height")
                    .and_then(|i| row_tile.traits[i].expr.as_deref())
                    .is_none_or(|ops| {
                        let mut budget = 256;
                        ops.iter().all(|op| {
                            op.kind != fnv_ui::expr::OpKind::Rand
                                && match &op.arg {
                                    fnv_ui::expr::Arg::Ref { src, name } => ui.resolve(probe, src)
                                        .is_some_and(|s| size_dep_is_stable(ui, probe, s, name, &mut sources, &mut budget)),
                                    fnv_ui::expr::Arg::None | fnv_ui::expr::Arg::Const(_) => true,
                                    fnv_ui::expr::Arg::Seq(_) => false,
                                }
                        })
                    })
            } else {
                true
            };
            if stable_h && h_val.is_finite() && h_val > 0.0 {
                return Some(ProbeStyle::Uniform(h_val));
            }
            return None;
        }
        let mut stable = |tile, name| size_dep_is_stable(ui, probe, tile, name, &mut sources, &mut 256);
        if ui.tile(text).trait_index("height").is_some_and(|i| ui.tile(text).traits[i].expr.is_some())
            || !stable(probe, "_VerticalSpacing")
            || !["font", "wrapwidth"].into_iter().all(|name| stable(text, name))
        {
            return None;
        }
        let scale = 1.0;
        let font = num(ui, text, "font");
        let wrap = num(ui, text, "wrapwidth");
        let keep_empty = false;
        let raw_spacing = num(ui, probe, "_VerticalSpacing");
        let spacing = if raw_spacing > 0.0 { raw_spacing } else { fallback_spacing };
        Some(ProbeStyle::Text { font, wrap: (wrap > 0.0).then_some(wrap / scale), scale, spacing, keep_empty })
    })();
    ui.unload_tile(probe);
    let edges = match style? {
        ProbeStyle::Uniform(h) => (0..=labels.len()).map(|i| i as f64 * h).collect(),
        ProbeStyle::Text { font, wrap, scale, spacing, keep_empty } => {
            let heights = fonts.row_text_heights(font, wrap, labels, keep_empty)?;
            let mut offset = 0.0;
            let mut offsets = Vec::with_capacity(heights.len() + 1);
            offsets.push(offset);
            for measured in heights {
                let height = measured * scale + spacing;
                if !height.is_finite() || height <= 0.0 {
                    return None;
                }
                offset += height;
                offsets.push(offset);
            }
            offsets
        }
    };
    Some(MeasuredRows { edges, sources, font_revision: fonts.text_metrics() }.into())
}

fn size_dep_is_stable(
    ui: &Ui, row: TileId, tile: TileId, name: &str, sources: &mut Vec<RowMeasurementSource>, budget: &mut usize,
) -> bool {
    use fnv_ui::expr::{Arg, Op, OpKind};
    fn stable_ops(
        ui: &Ui, row: TileId, tile: TileId, ops: &[Op], sources: &mut Vec<RowMeasurementSource>, budget: &mut usize,
    ) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        ops.iter().all(|op| op.kind != OpKind::Rand && match &op.arg {
            Arg::Ref { src, name } => {
                let Some(source) = ui.resolve(tile, src) else {
                    remember_missing_source(ui, row, tile, src, sources);
                    return false;
                };
                size_dep_is_stable(ui, row, source, name, sources, budget)
            },
            Arg::Seq(ops) => stable_ops(ui, row, tile, ops, sources, budget),
            Arg::None | Arg::Const(_) => true,
        })
    }
    if *budget == 0 || name.eq_ignore_ascii_case("childcount") {
        return false;
    }
    *budget -= 1;
    let entry = ui.tile(tile);
    if super::stats_menu::inside(ui, tile, row) {
        // [design] Only the row root's `y`/`_y`/`height` are scroll- or row-position
        // dependent. Child tiles inside a row template (e.g. Vanilla UI Plus's
        // `IM_Template_ItemMarker` referencing its own `y`/`_y` via `VUI+\square.xml`)
        // have constant local geometry unless their expression recurses back onto the row
        // root's per-row traits, which recursion below still catches safely.
        const PER_ROW_ROOT: &[&str] = &["string", "listindex", "_y", "y", "id", "user0", "user1", "_selected", "_TextAlpha", "visible", "target", "height"];
        const PER_ROW_CHILD: &[&str] = &["string", "listindex", "id", "user0", "user1", "_selected", "_TextAlpha", "visible", "target"];
        let blocked = if tile == row { PER_ROW_ROOT } else { PER_ROW_CHILD };
        if blocked.iter().any(|n| n.eq_ignore_ascii_case(name))
            || (entry.kind == "text" && ["width", "height"].iter().any(|n| n.eq_ignore_ascii_case(name)))
        {
            return false;
        }
    } else if !sources.iter().any(|source| {
        matches!(source, RowMeasurementSource::Value(id, trait_name, _) if *id == tile && trait_name.eq_ignore_ascii_case(name))
    }) {
        sources.push(RowMeasurementSource::Value(tile, name.to_string(), entry.get(name).cloned()));
    }
    entry.trait_index(name).and_then(|index| entry.traits[index].expr.as_deref())
        .is_none_or(|ops| stable_ops(ui, row, tile, ops, sources, budget))
}

impl RowWindow {
    /// [design] Keep eight rows of overscan. The view and scrollbar use the full
    /// extent and absolute selection even when the selected tile is outside the window.
    pub(super) fn prepare<K: PartialEq>(
        ui: &mut Ui, list: TileId, (template, offsets): (&str, Option<&RowOffsets>),
        len: usize, view: &mut ListView<K>, layout: RowLayout, selected: Option<K>,
    ) -> Option<Self> {
        const OVERSCAN: usize = 8;
        if len < MIN_VIRTUALIZED_ROWS || layout.text_scale != 1.0 {
            return None;
        }
        let tile = ui.tile(list);
        if !tile.get("clipwindow").is_some_and(Value::truthy) {
            return None;
        }
        let page = tile.get("height").map_or(0.0, Value::num);
        if !page.is_finite() || page <= 0.0 {
            return None;
        }
        let geometry = if let Some(height) = fixed_template_height(ui, list, template) {
            RowGeometry::Uniform(height)
        } else {
            RowGeometry::Measured(offsets.filter(|offsets| offsets.covers(len))?.clone())
        };
        let counts = counts_from_extent(len, geometry.top(len), page);
        let selection = layout.selected.zip(selected).map(|(index, key)| (key, geometry.top(index), geometry.row_height(index)));
        view.settle(ui, list, page, counts, selection, layout);
        let offset = view.value * counts.delta.unwrap_or(0.0);
        let (first, end) = geometry.viewport(offset, offset + page);
        Some(Self { range: first.saturating_sub(OVERSCAN)..end.saturating_add(OVERSCAN).min(len), geometry })
    }

    pub(super) fn first_height(&self) -> f64 {
        self.geometry.row_height(0)
    }

    pub(super) fn place<K>(&self, ui: &mut Ui, rows: &[RowTile<K>]) {
        for (index, row) in self.range.clone().zip(rows) {
            keep_num(ui, row.tile, "height", self.geometry.row_height(index));
            keep_num(ui, row.tile, "_y", self.geometry.top(index));
        }
    }
}

/// What a tile is, for a click or the pointer: the walk up from it finds a row, a scrollbar's
/// piece of a list, or a named target first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit<T> {
    /// The list's place in `lists`, the row's in the list.
    Row(usize, usize),
    /// The list's place in `lists`, the piece.
    Bar(usize, BarPiece),
    Target(T),
    Other,
}

/// What `tile` stands for: `lists` are each list's tile name and its rows, `targets` the tiles
/// with a meaning of their own, by name. A row or a target holds for what is inside it too.
pub(super) fn hit<K, T: Copy>(ui: &Ui, tile: TileId, lists: &[(&str, &[RowTile<K>])], targets: &[(&str, T)]) -> Hit<T> {
    let mut piece = None;
    let mut at = Some(tile);
    while let Some(t) = at {
        for (list, (_, rows)) in lists.iter().enumerate() {
            if let Some(index) = rows.iter().position(|r| r.tile == t) {
                return Hit::Row(list, index);
            }
        }
        if piece.is_none() {
            piece = bar_piece(ui, t);
        }
        if let Some((_, what)) = targets.iter().find(|(name, _)| ui.tile(t).name.eq_ignore_ascii_case(name)) {
            return Hit::Target(*what);
        }
        for (list, (name, _)) in lists.iter().enumerate() {
            // A one-sided menu's other list has no name; an unnamed tile is not that list.
            if !name.is_empty() && ui.tile(t).name.eq_ignore_ascii_case(name) {
                return piece.map_or(Hit::Other, |p| Hit::Bar(list, p));
            }
        }
        at = ui.tile(t).parent;
    }
    Hit::Other
}

/// Whether the menu's `template` has the row `row` with `children`, each (kind, name): what an
/// adapter checks before it makes rows from it.
pub(super) fn template_has(ui: &Ui, menu: &str, template: &str, row: &str, children: &[(&str, &str)]) -> Tiled {
    let row_element = match template_row(ui, menu, template, row) {
        Ok(element) => element,
        Err(missing) => return missing,
    };
    for &(kind, name) in children {
        if !row_element.elements().any(|e| e.is(kind) && e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(name))) {
            return Tiled::No(format!("{template}/{row}/{name} missing"));
        }
    }
    Tiled::Yes
}

/// Match the writer's first direct live tile child of each name.
pub(super) fn template_has_first_kinds(ui: &Ui, menu: &str, template: &str, row: &str, children: &[(&[&str], &str)]) -> Tiled {
    let row_element = match template_row(ui, menu, template, row) {
        Ok(element) => element,
        Err(missing) => return missing,
    };
    for &(kinds, name) in children {
        let child = row_element.elements()
            .filter(|e| fnv_ui::tree::TILE_KINDS.iter().any(|kind| e.is(kind)))
            .find(|e| e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(name)));
        if !child.is_some_and(|e| kinds.iter().any(|kind| e.is(kind))) {
            return Tiled::No(format!("{template}/{row}/{name} missing"));
        }
    }
    Tiled::Yes
}

fn template_row<'a>(ui: &'a Ui, menu: &str, template: &str, row: &str) -> Result<&'a fnv_ui::xml::Element, Tiled> {
    let Some(menu_tile) = ui.find_tile(menu) else { return Err(Tiled::No(format!("{menu} missing"))) };
    let Some(found) = ui.tile(menu_tile).templates.iter().find(|t| t.name.eq_ignore_ascii_case(template)) else {
        return Err(Tiled::No(format!("{template} missing")));
    };
    found.body.iter().find_map(|n| match n {
        fnv_ui::xml::Node::Element(e) if e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(row)) => Some(e),
        _ => None,
    }).ok_or_else(|| Tiled::No(format!("{template}/{row} missing")))
}

/// Text heights by a list's rows' strings, for a test: as many lines as `|` splits.
#[cfg(test)]
pub(super) fn lines_size(_: f64, text: &str, wrap: Option<f64>) -> (f64, f64) {
    let n = text.split('|').count();
    (wrap.unwrap_or(100.0).min(100.0), 30.0 * n as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_ui::MemSource;

    const LIST: &str = "M/R/L";
    /// The `_scroll_delta` the layout holds until code writes it.
    const OWN_DELTA: f64 = 15.0;
    /// The marker's `_step_height` in the layout.
    const STEP: f64 = 25.0;
    /// The scrollbar's top on the screen: the panel's 20 and its own 8.
    const BAR_TOP: f64 = 28.0;
    /// The `_jump_size` in the layout.
    const JUMP: f64 = 3.0;

    /// [design] A small list written for these tests, with its own structure, numbers and
    /// expressions; it does not come from the game's files and says nothing about them. It keeps
    /// the tile and trait names this module looks up, which are the engine's interface, and only
    /// the dependencies the tests exercise: a row stands at its `_y` less the list's `_offset`, a
    /// marker at its value's step, and `_current_value` follows the down arrow's `clicked` so that
    /// the model's writes have something to beat. The real layout's numbers are checked by the
    /// smoke scenario `tiles-container`.
    const XML: &str = r#"<menu name="M"><rect name="R"><x>40</x><y>20</y>
      <hotrect name="L"><width>240</width><height>300</height><_scroll_delta>15</_scroll_delta>
        <_offset><copy src="child(lb_scrollbar)" trait="_current_value"/><mul src="me()" trait="_scroll_delta"/></_offset>
        <image name="lb_scrollbar"><y>8</y><_step_size>1</_step_size><_jump_size>3</_jump_size>
          <_current_value><copy src="child(scrollbar_vert_down)" trait="clicked"/></_current_value>
          <image name="scrollbar_vert_down"/>
          <image name="scrollbar_vert_marker"><width>6</width><height>20</height><_step_height>25</_step_height>
            <y><copy src="me()" trait="_step_height"/><mul src="parent()" trait="_current_value"/></y></image>
        </image></hotrect></rect>
      <template name="T"><hotrect name="Row"><_y>0</_y><_VerticalSpacing>10</_VerticalSpacing>
        <y><copy src="me()" trait="_y"/><sub src="parent()" trait="_offset"/></y>
        <text name="ListItemText"/></hotrect></template>
    </menu>"#;

    fn menu() -> (Ui, TileId) {
        let mut ui = Ui::new();
        ui.load_menu(&MemSource::default().with("m.xml", XML), "m.xml").unwrap();
        ui.update();
        let list = ui.find_tile(LIST).unwrap();
        (ui, list)
    }

    fn wanted(keys: &[u32]) -> Vec<(u32, String)> {
        keys.iter().map(|k| (*k, format!("Item {k}"))).collect()
    }

    fn sync(ui: &mut Ui, rows: &mut Vec<RowTile<u32>>, keys: &[u32]) {
        let names = wanted(keys);
        let w: Vec<Wanted<'_, u32>> = names.iter().map(|(key, name)| Wanted { key, name }).collect();
        assert!(reconcile(ui, LIST, "T", rows, &w));
    }

    #[test]
    fn a_tile_stands_for_its_row_its_bar_or_its_target() {
        let (mut ui, list) = menu();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 2]);
        ui.update();
        let none: Vec<RowTile<u32>> = Vec::new();
        let lists = [("Other", none.as_slice()), ("L", rows.as_slice())];
        let targets = [("R", 7)];
        let text = child(&ui, rows[1].tile, "ListItemText").unwrap();
        assert_eq!(hit(&ui, text, &lists, &[("Absent", 7)]), Hit::Row(1, 1), "what is inside a row");
        let bar = child(&ui, list, SCROLLBAR).unwrap();
        let down = child(&ui, bar, DOWN).unwrap();
        assert_eq!(hit(&ui, down, &lists, &targets), Hit::Bar(1, BarPiece::Down));
        assert_eq!(hit(&ui, list, &lists, &targets), Hit::Other, "the list's own tile: no piece");
        let outer = ui.find_tile("M/R").unwrap();
        assert_eq!(hit(&ui, outer, &lists, &targets), Hit::Target(7));
        assert_eq!(hit(&ui, outer, &lists, &[("Absent", 7)]), Hit::Other);
    }

    #[test]
    fn the_template_check_names_what_is_missing() {
        let (ui, _) = menu();
        assert_eq!(template_has(&ui, "M", "T", "Row", &[("text", "ListItemText")]), Tiled::Yes);
        assert_eq!(template_has(&ui, "Gone", "T", "Row", &[]), Tiled::No("Gone missing".into()));
        assert_eq!(template_has(&ui, "M", "Gone", "Row", &[]), Tiled::No("Gone missing".into()));
        assert_eq!(template_has(&ui, "M", "T", "Gone", &[]), Tiled::No("T/Gone missing".into()));
        assert_eq!(template_has(&ui, "M", "T", "Row", &[("image", "ListItemText")]), Tiled::No("T/Row/ListItemText missing".into()));
    }

    #[test]
    fn settling_a_list_starts_a_new_group_at_the_top() {
        let (mut ui, list) = menu();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        ui.update();
        let mut view = ListView::default();
        // Each row 10 high (no text size here), the list 300: make the rows taller so it scrolls.
        for r in &rows {
            let t = child(&ui, r.tile, "ListItemText").unwrap();
            ui.set_trait(t, "height", Value::Num(60.0));
        }
        settle_list(&mut ui, list, &rows, "ListItemText", &mut view, None, 0, false, 0);
        assert!(view.counts.most() > 0.0);
        assert!(view.scroll_to(1.0));
        assert!(!view.scroll_to(1.0), "no move");
        settle_list(&mut ui, list, &rows, "ListItemText", &mut view, None, 0, false, 0);
        assert_eq!(view.value, 1.0, "the bar's scroll is kept");
        settle_list(&mut ui, list, &rows, "ListItemText", &mut view, None, 3, false, 0);
        assert_eq!(view.value, 0.0, "another filter: the top");
        // The key's pick brings its row in, the pointer's leaves the list where it is.
        settle_list(&mut ui, list, &rows, "ListItemText", &mut view, Some(9), 3, true, 0);
        assert_eq!(view.value, 0.0);
        settle_list(&mut ui, list, &rows, "ListItemText", &mut view, Some(9), 3, false, 1);
        assert!(view.value > 0.0);
    }

    #[test]
    fn rows_keep_identity_across_refresh() {
        let (mut ui, list) = menu();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 2, 3]);
        let (a, b, c) = (rows[0].tile, rows[1].tile, rows[2].tile);
        assert_eq!(ui.tile(a).name, "Item 1", "named after its item");
        // Row 1 goes, 4 comes in front: 2 and 3 keep their tiles, at new places.
        sync(&mut ui, &mut rows, &[4, 2, 3]);
        assert_eq!((rows[1].tile, rows[2].tile), (b, c));
        assert_eq!(ui.tile(b).get("listindex").map(Value::num), Some(1.0));
        assert!(!ui.is_live(a), "the tile of an item gone is unloaded");
        assert_ne!(rows[0].tile, a);
        ui.update();
        assert_eq!(ui.tile(list).children.iter().filter(|&&c| ui.tile(c).get("listindex").is_some()).count(), 3);
    }

    #[test]
    fn reconcile_reuses_duplicate_keys_in_fifo_order_and_unloads_removed_rows() {
        let (mut ui, _) = menu();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 1, 2]);
        let (first, second, third) = (rows[0].tile, rows[1].tile, rows[2].tile);
        assert_ne!(first, second, "each duplicate key gets its own row tile");
        sync(&mut ui, &mut rows, &[2, 1]);
        assert_eq!((rows[0].tile, rows[1].tile), (third, first), "first matching row of a duplicate key is reused");
        assert!(!ui.is_live(second), "the unused duplicate row is unloaded");
        sync(&mut ui, &mut rows, &[1, 1, 2]);
        assert_eq!(rows[0].tile, first);
        assert_eq!(rows[2].tile, third);
        assert_ne!(rows[1].tile, first);
        assert_ne!(rows[1].tile, third);
        assert_eq!(ui.tile(rows[1].tile).name, "Item 1");
        assert_eq!(rows.iter().map(|r| ui.tile(r.tile).get("listindex").map(Value::num)).collect::<Vec<_>>(), [Some(0.0), Some(1.0), Some(2.0)]);
    }

    #[test]
    fn compiled_row_template_keeps_expression_traits_on_every_row() {
        let xml = XML.replace(
            r#"<text name="ListItemText"/>"#,
            r#"<text name="ListItemText"><x><copy src="me()" trait="_y"/><add>7</add></x></text>"#,
        );
        let mut ui = Ui::new();
        ui.load_menu(&MemSource::default().with("m.xml", &xml), "m.xml").unwrap();
        ui.update();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 2]);
        ui.update();
        for row in &rows {
            assert_eq!(child(&ui, row.tile, "ListItemText").and_then(|text| ui.tile(text).get("x")).map(Value::num), Some(7.0));
        }
    }

    #[test]
    fn removed_row_click_is_ignored() {
        // A queued click holds a row's tile: when its item is gone the tile is not live, even
        // when a later row takes its slot.
        let (mut ui, _) = menu();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 2]);
        let clicked = rows[1].tile;
        sync(&mut ui, &mut rows, &[1]);
        sync(&mut ui, &mut rows, &[1, 9]);
        assert!(!ui.is_live(clicked));
        assert!(rows.iter().all(|r| r.tile != clicked));
    }

    #[test]
    fn wrapped_rows_define_scroll_extent() {
        // [observed: the container capture, barter-menu.md §8] The original's left list: 15 rows,
        // three of two lines... 885 high, value 4 at -231.11, and a right list of 16.
        let h: Vec<f64> = [52, 52, 52, 52, 87, 52, 52, 52, 52, 52, 52, 87, 87, 52, 52].iter().map(|&x| f64::from(x)).collect();
        let c = counts(&h, 365.0);
        assert_eq!((c.items, c.visible), (10.0, 1.0));
        assert!((c.delta.unwrap() - 57.777).abs() < 0.01);
        let r: Vec<f64> = [52, 52, 52, 87, 52, 52, 52, 52, 52, 52, 52, 52, 52, 52, 52, 122].iter().map(|&x| f64::from(x)).collect();
        let c = counts(&r, 365.0);
        assert_eq!(c.items, 11.0);
        assert!((c.delta.unwrap() - 57.2).abs() < 1e-9);
        // The rows' places follow the measure.
        let (mut ui, list) = menu();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1, 2, 3]);
        for (r, s) in rows.iter().zip(["one", "two|lines", "three"]) {
            let t = child(&ui, r.tile, "ListItemText").unwrap();
            ui.set_trait(t, "string", Value::Str(s.into()));
            ui.set_trait(t, "height", Value::Num(lines_size(2.0, s, None).1));
        }
        let heights = measure_rows(&mut ui, &rows, "ListItemText");
        assert_eq!(heights, [40.0, 70.0, 40.0]);
        ui.update();
        assert_eq!(ui.tile(rows[2].tile).get("_y").map(Value::num), Some(110.0));
        // A list 100 high: 50 over rows of 50 on average, one position after the first.
        let c = counts(&heights, 100.0);
        assert_eq!((c.items, c.delta), (2.0, Some(50.0)));
        write_counts(&mut ui, list, &c, OWN_DELTA);
        // Nothing here moves a row: what is drawn follows the value and the delta written.
        let shown = |ui: &Ui, row: TileId| ui.tile(row).get("y").map(Value::num);
        write_value(&mut ui, list, 1.0);
        ui.update();
        assert_eq!(shown(&ui, rows[0].tile), Some(-50.0));
        assert_eq!(shown(&ui, rows[2].tile), Some(60.0));
    }

    /// [observed: the numbers read from the original at 1280 x 720, in the private jobs named]
    /// The rows are 52 high, 87 with two lines; where the two-line rows were not read one by
    /// one (the recipe's filters) their number is worked back from the delta read [hypothesis].
    /// No list here comes from a menu file's expressions, only what the running game read.
    #[test]
    fn the_counts_fit_the_lists_read_in_the_original() {
        // The job, the rows, how many have two lines, the list's height, items, delta.
        let lists: [(&str, usize, usize, f64, f64, f64); 15] = [
            ("container capture, left", 15, 3, 365.0, 10.0, 57.78),
            ("container capture, right", 16, 3, 365.0, 11.0, 57.20),
            ("run07_recipe, no filter", 41, 12, 365.0, 37.0, 60.75),
            ("run07_recipe, filter 1", 7, 1, 365.0, 2.0, 34.0),
            ("run07_recipe, filter 2", 19, 11, 365.0, 15.0, 72.0),
            ("run07_recipe, filter 3", 8, 0, 365.0, 2.0, 51.0),
            ("run07_inventory, Weapons", 15, 1, 468.0, 8.0, 49.57),
            ("run07_inventory_pipboy, Weapons", 13, 1, 468.0, 6.0, 48.60),
            ("run07_repair_menu, Weapons", 12, 1, 468.0, 5.0, 47.75),
            ("run07_inventory, Apparel", 8, 2, 468.0, 2.0, 18.0),
            ("run07c_inventory, Weapons", 12, 0, 468.0, 4.0, 52.0),
            ("run07_repair_services", 16, 0, 580.0, 6.0, 50.40),
            ("run07b_stats, Skills", 13, 0, 468.0, 5.0, 52.0),
            ("run07b_stats, Perks", 14, 0, 468.0, 6.0, 52.0),
            ("run07b_stats, General", 43, 0, 542.0, 34.0, 51.33),
        ];
        for (job, rows, two_lines, page, items, delta) in lists {
            let heights: Vec<f64> = (0..rows).map(|i| if i < two_lines { 87.0 } else { 52.0 }).collect();
            let c = counts(&heights, page);
            assert_eq!((c.items, c.visible), (items, 1.0), "{job}");
            assert!((c.delta.unwrap() - delta).abs() < 0.005, "{job}: {:?}", c.delta);
        }
        // Lists that fit: 1 item, and no delta of their own (run07c_recipe, the last filter).
        assert_eq!(counts(&[52.0; 7], 365.0), Counts { items: 1.0, visible: 1.0, delta: None });
    }

    #[test]
    fn a_tall_row_counts_through_the_average_height() {
        // 35 over rows of 13 on average: three positions, where the rows whole from the top
        // would leave two. The last value still shows the list's end.
        let c = counts(&[10.0, 10.0, 10.0, 10.0, 25.0], 30.0);
        assert_eq!(c.items, 4.0);
        assert!((c.delta.unwrap() * c.most() - 35.0).abs() < 1e-9);
        // An exact number of rows is that number, and a row taller than the list scrolls.
        assert_eq!(counts(&[20.0; 5], 60.0).items, 3.0);
        assert_eq!(counts(&[200.0], 100.0), Counts { items: 2.0, visible: 1.0, delta: Some(100.0) });
    }

    #[test]
    fn a_template_height_is_kept() {
        let xml = XML.replace("<_y>0</_y>", "<height>40</height><_y>0</_y>");
        let mut ui = Ui::new();
        ui.load_menu(&MemSource::default().with("m.xml", &xml), "m.xml").unwrap();
        ui.update();
        let mut rows = Vec::new();
        sync(&mut ui, &mut rows, &[1]);
        assert_eq!(rows[0].fixed, Some(40.0));
        assert_eq!(measure_rows(&mut ui, &rows, "ListItemText"), [40.0]);
    }

    #[test]
    fn hover_does_not_scroll() {
        // Selected by the pointer, a partial bottom row stays where it is: the view moves only
        // through this call, which the model's pointer pick does not make; called for a key's
        // pick it shows the row whole.
        let v = keep_row_shown(0.0, 280.0, 40.0, 300.0, 30.0, 9.0);
        assert_eq!(v, 1.0, "a key's pick: moved as little as shows it whole");
        assert_eq!(keep_row_shown(4.0, 0.0, 40.0, 300.0, 30.0, 9.0), 0.0, "up to a row above");
        assert_eq!(keep_row_shown(2.0, 160.0, 70.0, 300.0, 30.0, 9.0), 2.0, "already whole: no move");
        assert_eq!(keep_row_shown(0.0, 10.0, 900.0, 300.0, 10.0, 90.0), 1.0, "too tall: its top");
    }

    #[test]
    fn scroll_survives_pulse_release() {
        // A value written after the click's pulse and on its end stays the model's, though the
        // layout's `_current_value` follows the arrow's `clicked`.
        let (mut ui, list) = menu();
        write_counts(&mut ui, list, &Counts { items: 10.0, visible: 1.0, delta: Some(57.0) }, OWN_DELTA);
        write_value(&mut ui, list, 5.0);
        ui.update();
        assert_eq!(value_shown(&ui, list), Some(5.0), "read back");
        assert_eq!(ui.get_float(&format!("{LIST}/lb_scrollbar/_SetInCode")), Some(1.0), "poked");
        let down = ui.find_tile(&format!("{LIST}/lb_scrollbar/scrollbar_vert_down")).unwrap();
        ui.set_trait(down, "clicked", Value::Num(1.0));
        write_value(&mut ui, list, 6.0);
        ui.update();
        assert_eq!(value_shown(&ui, list), Some(6.0), "the click's frame");
        ui.set_trait(down, "clicked", Value::Num(0.0));
        write_value(&mut ui, list, 6.0);
        ui.update();
        assert_eq!(value_shown(&ui, list), Some(6.0), "the pulse's end");
        ui.update();
        assert_eq!(value_shown(&ui, list), Some(6.0), "a frame later");
        // What the writes beat: with no write the layout's own expression takes the value.
        ui.set_trait(down, "clicked", Value::Num(1.0));
        ui.update();
        assert_eq!(value_shown(&ui, list), Some(1.0), "the layout's own, no model write");
    }

    #[test]
    fn drag_clamps_at_both_ends() {
        let (mut ui, list) = menu();
        write_counts(&mut ui, list, &Counts { items: 11.0, visible: 1.0, delta: Some(57.0) }, OWN_DELTA);
        write_value(&mut ui, list, 0.0);
        ui.update();
        let menu = ui.menu("M").unwrap();
        // The marker at the bar's top; a press 5 under it.
        let press = BAR_TOP + 5.0;
        let drag = marker_grab(&ui, menu, list, press).unwrap();
        assert_eq!((drag.top, drag.grab), (BAR_TOP, 5.0));
        assert_eq!(value_under(&ui, drag, press), Some(0.0), "where it stands");
        assert_eq!(value_under(&ui, drag, press + 3.0 * STEP), Some(3.0));
        assert_eq!(value_under(&ui, drag, press + 2.9 * STEP), Some(2.0), "whole values, floored");
        assert_eq!(value_under(&ui, drag, -500.0), Some(0.0));
        assert_eq!(value_under(&ui, drag, 5000.0), Some(10.0));
        // A menu closed or built again ends it.
        assert!(drag_holds(&drag, Some(menu), true));
        assert!(!drag_holds(&drag, None, true));
        assert!(!drag_holds(&drag, Some(menu), false));
    }

    #[test]
    fn a_press_on_a_moved_marker_keeps_its_grab_and_reads_the_step_height() {
        let (mut ui, list) = menu();
        write_counts(&mut ui, list, &Counts { items: 11.0, visible: 1.0, delta: Some(57.0) }, OWN_DELTA);
        write_value(&mut ui, list, 4.0);
        ui.update();
        let menu = ui.menu("M").unwrap();
        // The marker four steps down, a press 7 under its top: the bar's top is still the top.
        let press = BAR_TOP + 4.0 * STEP + 7.0;
        let drag = marker_grab(&ui, menu, list, press).unwrap();
        assert_eq!((drag.top, drag.grab), (BAR_TOP, 7.0));
        assert_eq!(value_under(&ui, drag, press), Some(4.0), "where it stands");
        assert_eq!(value_under(&ui, drag, press + STEP), Some(5.0));
        // The step height is read from the marker, whatever it holds.
        let marker = ui.find_tile(&format!("{LIST}/lb_scrollbar/scrollbar_vert_marker")).unwrap();
        ui.set_trait(marker, "_step_height", Value::Num(10.0));
        assert_eq!(value_under(&ui, drag, BAR_TOP + 7.0 + 30.0), Some(3.0));
        ui.set_trait(marker, "_step_height", Value::Num(0.0));
        assert_eq!(value_under(&ui, drag, press), None, "no step, no value");
    }

    #[test]
    fn a_bar_by_its_own_tile_acts_as_a_lists() {
        // The test list's bar reached by its handle: the wrappers' results.
        let (mut ui, list) = menu();
        write_counts(&mut ui, list, &Counts { items: 10.0, visible: 1.0, delta: Some(30.0) }, OWN_DELTA);
        ui.update();
        let bar = child(&ui, list, SCROLLBAR).unwrap();
        write_bar_value(&mut ui, bar, 2.0);
        ui.update();
        assert_eq!(value_shown(&ui, list), Some(2.0));
        assert_eq!(after_piece_on(&ui, bar, BarPiece::PageDown, 2.0), after_piece(&ui, list, BarPiece::PageDown, 2.0));
        let menu = ui.menu("M").unwrap();
        let by_handle = marker_grab_on(&ui, menu, list, bar, 100.0).unwrap();
        assert_eq!(Some(by_handle), marker_grab(&ui, menu, list, 100.0));
        assert_eq!(value_under(&ui, by_handle, 100.0), Some(2.0));
    }

    #[test]
    fn empty_and_filtered_lists_clamp() {
        let c = counts(&[], 300.0);
        assert_eq!((c.items, c.most(), c.delta), (1.0, 0.0, None));
        let (mut ui, list) = menu();
        write_counts(&mut ui, list, &c, OWN_DELTA);
        assert_eq!(ui.tile(list).get("_scroll_delta").map(Value::num), Some(OWN_DELTA), "the layout's own again");
        assert_eq!(keep_row_shown(9.0, 0.0, 40.0, 300.0, OWN_DELTA, c.most()), 0.0);
        write_highlight(&mut ui, list, None, 0.0);
        ui.update();
        assert_eq!(ui.tile(list).get("_highlight_y").map(Value::num), Some(-1.0));
        assert_eq!(ui.tile(list).get("_selected_height").map(Value::num), Some(0.0));
        // Pieces hold the value in the range.
        write_counts(&mut ui, list, &Counts { items: 10.0, visible: 1.0, delta: Some(58.0) }, OWN_DELTA);
        ui.update();
        assert_eq!(after_piece(&ui, list, BarPiece::PageDown, 4.0), Some(4.0 + JUMP), "a page");
        assert_eq!(after_piece(&ui, list, BarPiece::PageDown, 8.0), Some(9.0), "a page, held at the end");
        assert_eq!(after_piece(&ui, list, BarPiece::Up, 9.0), Some(8.0));
        assert_eq!(after_piece(&ui, list, BarPiece::Down, 9.0), Some(9.0), "an arrow, held at the end");
        assert_eq!(after_piece(&ui, list, BarPiece::PageUp, 8.0), Some(8.0 - JUMP));
        assert_eq!(after_piece(&ui, list, BarPiece::PageUp, 1.0), Some(0.0), "a page, held at the start");
        assert_eq!(after_piece(&ui, list, BarPiece::Marker, 8.0), None);
        // The page's size is read from the bar, whatever it holds.
        let bar = child(&ui, list, SCROLLBAR).unwrap();
        ui.set_trait(bar, "_jump_size", Value::Num(2.0));
        assert_eq!(after_piece(&ui, list, BarPiece::PageDown, 4.0), Some(6.0));
        // The highlight follows the scroll.
        write_highlight(&mut ui, list, Some((200.0, 70.0)), 4.0);
        assert_eq!(ui.tile(list).get("_highlight_y").map(Value::num), Some(200.0 - 232.0));
    }

    #[test]
    fn unclip_row_children_marks_only_clips_rows_under_clipwindow_lists() {
        let src = fnv_ui::MemSource::default().with(
            "m.xml",
            r#"<menu name="M">
              <hotrect name="Window"><clipwindow>1</clipwindow>
                <hotrect name="ClippedRow"><clips>1</clips><text name="Label"/></hotrect>
                <hotrect name="PlainRow"><clips>0</clips><text name="Label"/></hotrect>
              </hotrect>
              <hotrect name="Open"><clipwindow>0</clipwindow>
                <hotrect name="ClippedRow"><clips>1</clips><text name="Label"/></hotrect>
              </hotrect>
            </menu>"#,
        );
        let mut ui = Ui::new();
        ui.load_menu(&src, "m.xml").unwrap();
        ui.update();
        let window = ui.find_tile("M/Window").unwrap();
        let clipped_row = ui.find_tile("M/Window/ClippedRow").unwrap();
        let plain_row = ui.find_tile("M/Window/PlainRow").unwrap();
        let open = ui.find_tile("M/Open").unwrap();
        let open_row = ui.find_tile("M/Open/ClippedRow").unwrap();
        unclip_row_children(&mut ui, window, [clipped_row, plain_row]);
        unclip_row_children(&mut ui, open, [open_row]);
        let has_mark = |path: &str| ui.tile(ui.find_tile(path).unwrap()).get(fnv_ui::input::OUTSIDE_CLIP).is_some_and(Value::truthy);
        assert!(has_mark("M/Window/ClippedRow/Label"), "clips row under clipwindow list opts child out of row self-clip");
        assert!(!has_mark("M/Window/PlainRow/Label"), "non-clips row leaves children untouched");
        assert!(!has_mark("M/Open/ClippedRow/Label"), "list without clipwindow leaves children untouched");
    }

    /// [design] VUI+-shaped `InventoryMenu` row template where a child marker tile
    /// (`IM_Template_ItemMarker`) computes its `x` from its own `y`/`_y` (`VUI+\square.xml`)
    /// and `ListItemText/wrapwidth` subtracts `ListItemText/x`: `template_offsets` must
    /// accept child-local `y`/`_y` expressions and `RowWindow` must pool ~24–32 visible row
    /// tiles for 200 items with exact scroll extent, selection, and scrollbar thumb.
    #[test]
    fn vui_inventory_template_virtualizes_to_viewport_pool() {
        use super::super::stats_menu::PageFonts;
        struct FixedFonts;
        impl PageFonts for FixedFonts {
            fn write_sizes(&mut self, _: &mut Ui, _: &[TileId], _: &mut super::super::menus::SizesWritten) -> usize { 0 }
            fn set_out(&mut self, _: &Ui, _: TileId) -> Vec<super::super::draw::Piece> { Vec::new() }
            fn row_text_heights(&mut self, _: f64, wrap: Option<f64>, labels: &[&str], _: bool) -> Option<Vec<f64>> {
                let w = wrap.unwrap_or(400.0);
                Some(labels.iter().map(|s| if (s.len() as f64) * 10.0 > w { 44.0 } else { 22.0 }).collect())
            }
        }
        let src = fnv_ui::MemSource::default().with(
            "inventory_menu.xml",
            r#"<menu name="InventoryMenu">
              <hotrect name="IM_ItemList">
                <clipwindow>1</clipwindow>
                <width>500</width>
                <height>320</height>
                <_scroll_delta>32</_scroll_delta>
                <hotrect name="lb_scrollbar">
                  <hotrect name="scrollbar_vert_marker"/>
                </hotrect>
                <template name="IM_ItemListTemplate">
                  <hotrect name="item_row">
                    <_VerticalSpacing>10</_VerticalSpacing>
                    <width><copy src="parent()" trait="width"/></width>
                    <height>0</height>
                    <_item_min_height>32</_item_min_height>
                    <image name="IM_Template_ItemMarker">
                      <_y>4</_y>
                      <y><copy src="me()" trait="_y"/></y>
                      <x><copy src="me()" trait="y"/></x>
                      <width>16</width>
                    </image>
                    <text name="ListItemText">
                      <font>2</font>
                      <x><copy src="sibling(IM_Template_ItemMarker)" trait="x"/><add>24</add></x>
                      <wrapwidth><copy src="parent()" trait="width"/><sub src="me()" trait="x"/></wrapwidth>
                    </text>
                  </hotrect>
                </template>
              </hotrect>
            </menu>"#,
        );
        let mut ui = Ui::new();
        ui.load_menu(&src, "inventory_menu.xml").unwrap();
        ui.update();
        let names: Vec<String> = (0..200).map(|i| format!("Item {i:03}")).collect();
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        let offsets = template_offsets(&mut ui, "InventoryMenu/IM_ItemList", "IM_ItemListTemplate", "ListItemText", &labels, &mut FixedFonts)
            .expect("VUI+-shaped child y/_y expression must still virtualize");
        assert_eq!(offsets.edges().len(), 201);
        let list_id = find_or_resolve(&ui, "InventoryMenu/IM_ItemList").unwrap();
        let mut view: ListView<usize> = ListView::default();
        let layout = RowLayout { selected: Some(0), group: 0, pointer_pick: false, navigated: 0, text_scale: 1.0, minimum_height: 32.0 };
        let win0 = RowWindow::prepare(&mut ui, list_id, ("IM_ItemListTemplate", Some(&offsets)), 200, &mut view, layout, Some(0)).unwrap();
        // 320px viewport / 32px row = 10 visible rows + 8 overscan below = 18 pooled rows (<< 200).
        assert!(win0.range.len() <= 32, "pooled window should be small, got {:?}", win0.range);
        assert_eq!(win0.range.start, 0);
        assert!(view.counts.most() > 150.0, "scrollbar extent must reflect all 200 rows: {}", view.counts.most());
        // Jumping selection to row 120 moves scroll & pooled window around row 120.
        let layout_mid = RowLayout { selected: Some(120), group: 0, pointer_pick: false, navigated: 1, text_scale: 1.0, minimum_height: 32.0 };
        let win_mid = RowWindow::prepare(&mut ui, list_id, ("IM_ItemListTemplate", Some(&offsets)), 200, &mut view, layout_mid, Some(120)).unwrap();
        assert!(win_mid.range.contains(&120));
        assert!(win_mid.range.len() <= 32, "mid-list pooled window should stay <= 32, got {:?}", win_mid.range);
        assert!(view.value > 100.0);
    }
}
