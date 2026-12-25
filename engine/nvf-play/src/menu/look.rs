//! The container and barter menus drawn as the original draws them
//! (docs/spec-notes/barter-menu.md): `menus\container_menu.xml` and
//! `menus\barter_menu.xml` set out, with the game's fonts and pictures read from the
//! owner's archives at run time. Lengths are in the interface's units, 960 to the height
//! of the view, measured from the top left corner of the menus' 1024 × 800 rectangle,
//! which is centred on the screen.
//!
//! - [`layout`] places what moves with the menu's content (the titles' arrows, the caps
//!   arrow, the rows); it is pure and tested without the game's files.
//! - Without the game's files the same layout is drawn with Bevy's font and plain lines.

use super::barter::{self, Flow};
use crate::pipboy::items::{tiles_in, Info};
use super::model::{Category, Command, Folder, FolderRow, MenuModel, Mode, Quantity, Row, Side};
use super::{AmountMeter, CategoryTitle, CmdButton, RowButton};
use crate::interface::{amber, at, plain_font, texture, Face, Picture, Pictures};
use crate::vector_menu::{self, Dir, Drawing, LINE, STUB};
use bevy::ui::{FocusPolicy, RelativeCursorPosition};
use bevy::prelude::*;
use crate::ui_pointer::{Button, PointerState};
use fnv_font::{Font, Line};
use fnv_sim::forms::ItemKind;
use nvf_assets::GameData;

// ---- the interface files' numbers [documented: §2] -------------------------------------

/// The menus' rectangle, centred on the screen.
pub const MAIN: Vec2 = Vec2::new(1024.0, 800.0);
/// The two halves: the player's at the left, the container's or merchant's 560 further.
const LEFT_X: f32 = 20.0;
const RIGHT_X: f32 = 580.0;
const TOP: f32 = 20.0;
const HALF_W: f32 = 464.0;
/// The lists: 15 left of their half, 60 down, 365 high; the player's is 462 wide, the
/// other 464.
const LIST_DX: f32 = -15.0;
const LIST_Y: f32 = 60.0;
const LIST_H: f32 = 365.0;
/// The scroll bar at a list's left, 32 wide, with 16-high arrows at its ends; its marker
/// 6 wide, 12 in.
const BAR_W: f32 = 32.0;
const BAR_ARROW: f32 = 16.0;
/// A list scrolls by half a row [documented: `_scroll_delta` 26].
const SCROLL_STEP: f32 = 26.0;
/// In a row: the mark at 15, 15 (25 square), the name at 40, 20 down, the price's right
/// end at 403.
const MARK_AT: f32 = 15.0;
const MARK: f32 = 25.0;
/// The mark as drawn: three quarters of the file's 25, in the middle of the file's square
/// across, and with its middle on the first line's capitals ([`mark_box`]) [design:
/// "fix the box alignment in selected items make the boxes a bit smaller"; the
/// file's square at 15 down stood over the letters' middle in the sharp font].
const MARK_DRAWN: f32 = MARK * 0.75;
/// The mark as Sharp draws it: about two thirds of [`MARK_DRAWN`], a whole number of the
/// screen's pixels square, its left edge where [`MARK_DRAWN`]'s was ([`mark_box`]) [design:
/// "make the equipped item squares smaller"].
const MARK_SHARP: f32 = MARK_DRAWN * 2.0 / 3.0;
const NAME_X: f32 = 40.0;
const TEXT_Y: f32 = 20.0;
const PRICE_RIGHT: f32 = 403.0;
/// Names wrap at 300 in the barter lists and 370 in the container's.
const WRAP_BARTER: f32 = 300.0;
const WRAP_CONTAINER: f32 = 370.0;
/// Width reserved for a ySI row icon when ySI is active (0 in vanilla).
const YSI_ICON_ADVANCE: f32 = 30.0;
/// The heading: a line at the top with the title 50 in (the barter file 10 above the
/// line, the container file 12.5), the arrows 17.5 × 35 at 30 and after the title, the
/// caps or weight figure right-aligned at 449, 20 down.
const TITLE_X: f32 = 50.0;
const ARROW_X: f32 = 30.0;
const ARROW: Vec2 = Vec2::new(17.5, 35.0);
const FIGURE_RIGHT: f32 = 449.0;
const CORNER: f32 = 40.0;
const FOOTER_Y: f32 = 480.0;
/// The controller's hint under each list, the button that picks it: the files'
/// `*_Items_TitleButton` (LT) 15 in and `*_Container_TitleButton` (RT) 364 in from the
/// half's left, 440 under its top, 85 square, shown only with a controller (`&xbox;`)
/// [documented: container_menu.xml, barter_menu.xml; the hint drawn as text in the square
/// in place of the button's picture: design, #1827]. Across, the text is centred in the
/// square; down, its ink stands in the room between the list's bottom and the footer line,
/// clear of the line, which runs through the square's middle ([`pick_hint_place`]) [design,
/// #8948: a player saw "LT)" and "RT)" drawn on the footer lines].
const PICK_HINT_ITEMS_X: f32 = 15.0;
const PICK_HINT_CONTAINER_X: f32 = 364.0;
const PICK_HINT: f32 = 85.0;
/// The least room between the hint's ink and the footer line or the list's bottom.
const PICK_HINT_GAP: f32 = 4.0;
/// The bottom bracket, 820 down the screen.
const BRACKET_Y: f32 = 740.0;
/// Accept / Take All and Exit: right-aligned at 1034 less the box's 10, 670 down the
/// screen; each box is its text and 15 high.
const BUTTONS_RIGHT: f32 = 1024.0;
const BUTTONS_Y: f32 = 590.0;
const BUTTON_PAD: f32 = 15.0;
/// The item's picture (256 square) and the item's figures (530 × 120 in tiles a third
/// as wide and high).
const ICON_AT: Vec2 = Vec2::new(42.0, 492.0);
const ICON: f32 = 256.0;
const DATA_Y: f32 = 555.0;
const DATA_X_BARTER: f32 = 287.0;
const DATA_X_CONTAINER: f32 = 327.0;
const TILE: Vec2 = Vec2::new(530.0 / 3.0, 40.0);
/// The caps arrow: its rectangle at 449 (20 more when the player is paid), 180 down;
/// the picture 120 × 360 at 10 (less 25), -15; the figure centred at 32.5 (plus 7.5),
/// 50 down; "Caps" 2.5 right of it, 93.5 down.
const FLOW_X: f32 = LEFT_X + 449.0;
const FLOW_Y: f32 = 180.0;
/// The container's item arrow: 64 × 128 at 474 from the player's half, 170 down (6 more
/// pointing left).
const ITEM_ARROW_X: f32 = LEFT_X + 474.0;
const ITEM_ARROW_Y: f32 = 170.0;
/// The note under the container menu, centred, 800 down the screen and half its box.
const NOTE_Y: f32 = 720.0;
/// Every line is 2 thick [documented: menus\globals.xml, on a PC].
const THICK: f32 = 2.0;
/// The highlight box: a line at brightness 200 and a fill of 40 at half brightness.
const HIGHLIGHT_LINE: f32 = 200.0;
const HIGHLIGHT_FILL: f32 = 40.0;
/// A button the player cannot use is drawn at 128 of 255.
const DIM: f32 = 128.0 / 255.0;

// ---- measured on the owner's screenshots [observed, §3] ----------------------------------

/// A row is the body font's 31 and 20 [observed: rows 51 apart at 1024 lines; the
/// message box's button rows, message-menu.md §3].
pub const ROW_H: f32 = 51.0;
/// How far under a text's top its letters stand: the body font and the title font
/// (message-menu.md §3).
const BODY_BASE: f32 = 15.0;
const TITLE_BASE: f32 = 21.5;
/// Lines of a text are 35 apart (message-menu.md §3).
const LINE_PITCH: f32 = 35.0;
/// The key hint stands this far right of its button's text ("Accept A)").
const HINT_GAP: f32 = 16.0;
/// How dark the original's picture behind the menu makes the world: about a third at its edge on
/// the barter screenshot (the world behind is also blurred there; not built).
/// Ours is as dark as a message box's, 0.93 black [design: the owner's wish after the
/// playtest of 2026-10-17, the other menus' 0.75 (`crate::interface::MENU_BACKING`) still
/// let the world show through too much]. Original only; Sharp backs its boxes ([`backings`]).
const SHADE: f32 = 0.93;
/// The caps arrow in vector (Sharp), in units from the picture's top left as it is drawn
/// (120 by 360): pointing left (the player paid), its tip 94 down at the left edge, the head's
/// back 35 in, the shaft's two lines 52 above and below the tip, ending 62 in; pointing right
/// the same turned about 79 [observed: `barter_arrow_sell.dds` and `_buy.dds`, 128 by 256
/// texels: tip at texel 0 (84), 67 down; the head's back at 37 (47); the shaft's lines 30-35
/// and 100-105 down, fading out by 74 (10)].
const CAPS_TIP_Y: f32 = 94.0;
const CAPS_BACK: f32 = 35.0;
const CAPS_SHAFT: f32 = 52.0;
const CAPS_END: f32 = 62.0;
const CAPS_W: f32 = 79.0;

const BODY_FONT: &str = "textures\\fonts\\monofonto_large.fnt";
const TITLE_FONT: &str = "textures\\fonts\\glow_monofonto_vl_dialogs.fnt";
const TICK_TEXTURE: &str = "textures\\interface\\hud\\hud_tick_mark.dds";

/// What the menus are drawn with, read when the first one opens.
pub struct Kit {
    body: Face,
    title: Face,
    pictures: Pictures,
    /// The meters' tick mark (`hud_tick_mark.dds`, not in the atlas).
    tick: Option<Handle<Image>>,
    text_size:f32,
}

impl Kit {
    pub(crate) fn set_text_size(&mut self,size:f32) {self.text_size=size;}

    pub fn load(data: Option<&GameData>, images: &mut Assets<Image>, bc: bool) -> Kit {
        Kit {
            body: crate::interface::screen_face(BODY_FONT, plain_font(31.0, 12.0), data, images, bc),
            title: crate::interface::screen_face(TITLE_FONT, plain_font(34.0, 14.0), data, images, bc),
            pictures: Pictures::load(data),
            text_size:1.0,
            tick: data.and_then(|d| texture(TICK_TEXTURE, d, images, bc)).map(|t| t.0),
        }
    }
}

/// Where a text's letters start for a given anchor.
#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
    Centre,
}

fn first_line(font: &Font, s: &str) -> Line {
    font.lines(s, None).into_iter().next().unwrap_or_default()
}

/// The title of a half: the player's is the category's; the other half's is the
/// container's or merchant's name while it shows everything [hypothesis: its title for
/// other categories is not observed].
pub fn half_title(m: &MenuModel, side: Side) -> String {
    let c = m.category[side as usize];
    // The player's tweak: "Weapons", not "WEAPONS" [design: docs/design/tweaks.md].
    let title = |t: &str| if m.title_case_categories { title_case(t) } else { t.to_string() };
    match side {
        Side::Player => title(c.title()),
        Side::Container if c == Category::All => m.title.clone(),
        Side::Container => title(c.title()),
    }
}

/// Whether taking the container's selected row would put the player over the carry
/// limit (the Weight Warning tweak; only the player's half of a container).
fn over_if_taken(m: &MenuModel, side: Side) -> bool {
    if !m.warn_encumbrance || side != Side::Player || !matches!(m.mode, Mode::Container(_)) {
        return false;
    }
    let Ok(e) = m.encumbrance.as_ref() else { return false };
    let row = m.list(Side::Container).rows.get(m.selected[Side::Container as usize]);
    row.and_then(|r| r.weight.map(|w| w * r.count.max(1) as f32)).is_some_and(|w| e.weight + f64::from(w) > e.capacity)
}

/// `WEAPONS` as `Weapons`: each word's first letter kept, the rest lower case.
fn title_case(t: &str) -> String {
    t.split(' ').map(|w| {
        let mut c = w.chars();
        c.next().map_or_else(String::new, |f| f.to_string() + &c.as_str().to_lowercase())
    }).collect::<Vec<_>>().join(" ")
}

/// A row's text: the name, and the count when there is more than one [observed].
/// ySI folders also show the count when they hold just one row [design]. With `suffix`
/// false (`MenuModel::quantity_suffix`, the Command Extender's ToggleItemQuantitySuffix)
/// the name alone [hypothesis: docs/spec-notes/ext-small.md, #9207].
pub fn row_text(r: &Row, suffix: bool) -> String {
    if suffix && (r.count > 1 || matches!(r.folder, Some(FolderRow::Open(Folder::Ysi(_))))) {
        format!("{} ({})", r.name, r.count)
    } else {
        r.name.clone()
    }
}

/// The caps' word of a half's figure ([`half_figure`]).
pub fn caps_word() -> &'static str {
    crate::pipboy::labels::built_in_label("sInventoryCaps")
}

/// The weight's word of a half's figure ([`half_figure`]).
pub fn weight_word() -> &'static str {
    crate::pipboy::labels::built_in_label("sInventoryWeight")
}

/// The figure at the top right of a half: the caps on either side of a barter, the
/// player's weight in a container's. The words are the settings the menu files' headline
/// cards show (`sInventoryCaps`, `sInventoryWeight`): the load order's text, else
/// NVForever's own label [design, #4495: in place of the words read from the original's
/// screen].
pub fn half_figure(m: &MenuModel, side: Side) -> Option<String> {
    match (m.mode, side, &m.trade) {
        // The player's tweak: the caps after the trade beside those now (our words) [design: docs/design/tweaks.md].
        (Mode::Barter(_), _, Some(t)) if m.barter_caps_change && t.balance != 0 => {
            let now = i64::from(t.purse[side as usize]);
            let after = if side == Side::Player { now + t.paid() } else { now - t.paid() };
            Some(format!("{}  {now} (to {after})", caps_word()))
        }
        (Mode::Barter(_), _, Some(t)) => Some(format!("{}  {}", caps_word(), t.purse[side as usize])),
        (Mode::Container(_), Side::Player, _) => {
            m.encumbrance.as_ref().ok().map(|e| format!("{}  {:.0}/{:.0}", weight_word(), e.weight, e.capacity))
        }
        // A teammate's load against its Carry Weight, worded as the player's (#7358): its
        // inventory's total with its own perks (`model::listing`), the figure the companion
        // wheel's Inventory slice shows [design; what the original shows there: observer
        // check 7358-teammate-container-weight]. Other containers show none.
        (Mode::Container(_), Side::Container, _) => {
            m.teammate_capacity.map(|cap| format!("{}  {:.0}/{cap:.0}", weight_word(), m.list(Side::Container).weight))
        }
        _ => None,
    }
}

/// Where the parts of a heading go, from its half's left end: the left arrow, the title,
/// the right arrow, and the top line after it (start, length).
pub fn heading(title_width: f32) -> (f32, f32, f32, (f32, f32)) {
    let right_arrow = TITLE_X + 10.0 + title_width;
    let line = right_arrow + 20.0;
    (ARROW_X, TITLE_X, right_arrow, (line, (HALF_W - line).max(0.0)))
}

/// The heading's part that takes the wheel for the category, from its half's left end
/// (start, width): from the left arrow to the right arrow's end [design: #1192].
pub fn title_zone(title_width: f32) -> (f32, f32) {
    let (left, _, right, _) = heading(title_width);
    (left, right + ARROW.x - left)
}

/// Where a heading's parts stand while the letters are sharp ([`sharp_heading`]), from its
/// half's left end and the top line's top edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharpHeading {
    /// The arrows' left edges.
    pub left: f32,
    pub right: f32,
    /// Where the title is written from.
    pub text_x: f32,
    /// The top line after the right arrow (start, length).
    pub line: (f32, f32),
    /// The arrows' top.
    pub arrow_top: f32,
    /// The title's top as `Ctx::text` takes it (its baseline [`TITLE_BASE`] under it).
    pub text_top: f32,
}

/// A heading's places for `title` in `face` drawn `scale` times its size, as the recipe menu's
/// list title stands in its line (`crate::crafting`'s `title_place`): the left arrow
/// [`ARROW_X`] in, the title's ink [`vector_menu::ARROW_GAP`] after it and the right arrow as
/// far after the ink, by the letters' ink (`crate::chargen::draw::ink_span`), not the advances,
/// which left more room after the title than before it; the top line cut
/// [`vector_menu::LINE_GAP`] before the left arrow ([`half_frame`]) and after the right one;
/// the arrows' middle and the title's capitals' middle on the line's middle [design:
/// "Arrows in the trading menu are not aligned correctly to the line."; the
/// arrows stood 10 over the line's top, their middle 6 under the line's]. The game's font keeps
/// upstream's places ([`heading`]).
pub fn sharp_heading(face: &Face, title: &str, scale: f32) -> SharpHeading {
    let (l, r) = crate::chargen::draw::ink_span(face, &first_line(&face.font, title));
    let text_x = ARROW_X + ARROW.x + vector_menu::ARROW_GAP - l * scale;
    let right = text_x + r * scale + vector_menu::ARROW_GAP;
    let line_x = right + ARROW.x + vector_menu::LINE_GAP;
    let mid = LINE / 2.0;
    let base = crate::chargen::draw::cap_base(face, mid, scale);
    SharpHeading { left: ARROW_X, right, text_x, line: (line_x, (HALF_W - line_x).max(0.0)), arrow_top: mid - ARROW.y / 2.0, text_top: base - TITLE_BASE * scale }
}

/// Where the caps figure is centred, from the menu's left: the file's "somewhat centred"
/// rule, which moves a figure wider than 70 by its excess (left when the player pays,
/// right when paid).
pub fn flow_figure_x(flow: Flow, figure_width: f32) -> f32 {
    let sell = flow == Flow::Sell;
    let rect = FLOW_X + if sell { 20.0 } else { 0.0 };
    let excess = if figure_width > 70.0 { figure_width - 70.0 } else { 0.0 };
    rect + 32.5 + if sell { 7.5 } else { 0.0 } - excess * if sell { -1.0 } else { 1.0 }
}

/// A row's height for a name of `lines` lines: the text and 20 [documented: the template's
/// `_VerticalSpacing`], a text of n lines being 31 + 35 (n − 1) high (message-menu.md §3).
pub fn row_height(lines: usize) -> f32 {
    ROW_H + LINE_PITCH * lines.saturating_sub(1) as f32
}

/// The first row to draw: the list's own first row, or a later one when rows of two
/// lines above the selection would push it out of the list.
pub fn first_shown(heights: &[f32], first: usize, selected: usize) -> usize {
    // An emptied list with a selection left over has nothing to index (#9597).
    let Some(last) = heights.len().checked_sub(1).map(|n| selected.min(n)) else { return 0 };
    let mut first = first.min(heights.len());
    while first < last && heights[first..=last].iter().sum::<f32>() > LIST_H {
        first += 1;
    }
    first
}

/// The lines of each row of a list as drawn, and the rows' heights.
fn row_lines(m: &MenuModel, side: Side, kit: &Kit) -> (Vec<Vec<Line>>, Vec<f32>) {
    let rows = &m.list(side).rows;
    let icon_advance = if rows.iter().any(|r| r.ysi.is_some()) { YSI_ICON_ADVANCE } else { 0.0 };
    let wrap = (if matches!(m.mode, Mode::Barter(_)) { WRAP_BARTER } else { WRAP_CONTAINER }) - icon_advance;
    let texts: Vec<Vec<Line>> = rows.iter().map(|r| kit.body.font.lines(&row_text(r, m.quantity_suffix), Some(wrap/kit.text_size))).collect();
    let heights = texts.iter().map(|t| (row_height(t.len())*kit.text_size).max(ROW_H)).collect();
    (texts, heights)
}

/// Where a row's mark stands in the row (Sharp): left, top, side. [`MARK_SHARP`] square, as
/// many whole pixels as come nearest at `px` pixels a unit (at least one), so its sides are
/// as many pixels each and its lines as thick; its left edge where the three-quarter mark's
/// was, [`MARK_DRAWN`] in the middle of the file's square across; its middle on the middle of
/// the capitals of the row's first line, which stands on `first_base` in a face drawn `scale`
/// times its size (`crate::chargen::draw::cap_mid`): by the letters' ink, so the game font's
/// glow and the sharp font's taller capitals place it alike.
fn mark_box(face: &Face, first_base: f32, scale: f32, px: f32) -> [f32; 4] {
    let mid = crate::chargen::draw::cap_mid(face, first_base, scale);
    let side = (MARK_SHARP * px).round().max(1.0) / px;
    [MARK_AT + (MARK - MARK_DRAWN) / 2.0, mid - side / 2.0, side, side]
}

/// A row's mark in vector, `w` by `h` ([`mark_box`]): the open square a frame, the filled
/// one a block.
fn mark_drawing(w: f32, h: f32, filled: bool) -> Drawing {
    let d = Drawing::new(w, h);
    if filled { d.block(0.0, 0.0, w, h) } else { d.frame(0.0, 0.0, w, h) }
}

/// The first row drawn from the list's own first row: a selection the pointer made stays
/// where it is (only the wheel and the keys scroll; owner's playtest list 7, item 11), any
/// other is brought into the list ([`first_shown`]).
fn shown_from(m: &MenuModel, side: Side, heights: &[f32], first: usize) -> usize {
    if m.pointer_pick {
        first.min(heights.len())
    } else {
        first_shown(heights, first, m.selected[side as usize])
    }
}

/// The first row each list will draw, for the menu to keep as its scroll position (so a
/// row the pointer picks later does not move the list back to where the model last
/// scrolled it).
pub fn drawn_first(m: &MenuModel, side: Side, kit: &Kit) -> usize {
    let (_, heights) = row_lines(m, side, kit);
    shown_from(m, side, &heights, m.scroll[side as usize])
}

/// The scroll bar's marker: its top and height inside the bar's track, `track` high (the
/// pictures' 16-high arrows or the vector bar's leave different tracks), or `None` when the
/// list fits. Counted in steps of half a row [hypothesis: the steps not shown are the
/// marker's positions].
pub fn marker(rows: usize, first: usize, track: f32) -> Option<(f32, f32)> {
    let shown = (LIST_H / SCROLL_STEP).floor();
    let total = (rows as f32 * ROW_H / SCROLL_STEP).ceil();
    if total <= shown {
        return None;
    }
    let positions = total - shown + 1.0;
    let h = (track / positions).max(32.0).min(track);
    let at = (first as f32 * ROW_H / SCROLL_STEP).min(positions - 1.0);
    Some((at / (positions - 1.0) * (track - h), h))
}

// ---- drawing -------------------------------------------------------------------------------

/// A list of whole rows' scroll bar marker: its top and height inside a track `track`
/// high, or `None` when the `rows` fit `page` at once; one position per first row.
pub fn rows_marker(rows: usize, first: usize, page: usize, track: f32) -> Option<(f32, f32)> {
    if rows <= page || page == 0 {
        return None;
    }
    let positions = (rows - page + 1) as f32;
    let h = (track / positions).max(32.0).min(track);
    let at = (first.min(rows - page) as f32) / (positions - 1.0);
    Some((at * (track - h), h))
}

/// The container menu's scroll bar (arrows at the ends, the marker between) for another
/// menu's list of whole rows: `BAR_W` wide at `x`, `y`, `height` high. Nothing when the
/// list fits.
#[allow(clippy::too_many_arguments)]
pub fn spawn_rows_bar(p: &mut ChildSpawnerCommands, kit: &mut Kit, data: Option<&GameData>, images: &mut Assets<Image>, bc: bool, glyphs: &crate::pad::PadGlyphs, (x, y, height): (f32, f32, f32), rows: usize, first: usize, page: usize) {
    let mut c = Ctx { kit, data, images, bc, glyphs };
    scroll_bar(p, &mut c, (x, y, height), |track| rows_marker(rows, first, page, track));
}

/// A list's scroll bar, `BAR_W` wide at `x`, `y` and `height` high; `marker` gives the
/// marker (top, height) in the track between the arrows, `None` (nothing drawn) when the
/// list fits. Sharp: the kit's bar (`crate::vector_menu::scrollbar`: the titles' arrow
/// turned, a thin marker) [design: "recreate the scrollbar - it should be
/// vector and a bit thinner, make the arrows the same arrows as are before/next to ITEMS"];
/// Original: the atlas's pictures.
fn scroll_bar(p: &mut ChildSpawnerCommands, c: &mut Ctx, (x, y, height): (f32, f32, f32), marker: impl Fn(f32) -> Option<(f32, f32)>) {
    let bright = amber(255.0);
    if vector_menu::on() {
        let arrow = vector_menu::scroll_arrow(BAR_W).1;
        if let Some(m) = marker(height - 2.0 * arrow) {
            c.vector(p, &vector_menu::scrollbar(BAR_W, height, Some(m)), x, y, bright);
        }
        return;
    }
    let Some((my, mh)) = marker(height - 2.0 * BAR_ARROW) else { return };
    c.image(p, "arrow_up.dds", at(x, y, BAR_W, BAR_ARROW), bright);
    c.image(p, "arrow_down.dds", at(x, y + height - BAR_ARROW, BAR_W, BAR_ARROW), bright);
    if c.image(p, "vert_marker.dds", at(x + 12.0, y + BAR_ARROW + my, 6.0, mh), bright).is_none() {
        p.spawn((at(x + 12.0, y + BAR_ARROW + my, 6.0, mh), BackgroundColor(bright)));
    }
}

/// The scroll bar's width.
pub const ROWS_BAR_W: f32 = BAR_W;

struct Ctx<'a> {
    kit: &'a mut Kit,
    data: Option<&'a GameData>,
    images: &'a mut Assets<Image>,
    bc: bool,
    glyphs: &'a crate::pad::PadGlyphs,
}

impl Ctx<'_> {
    fn picture(&mut self, path: &str) -> Option<Picture> {
        self.kit.pictures.picture(path, self.data, self.images, self.bc)
    }

    /// A picture tinted the interface's colour (at `alpha`), stretched over `node`.
    fn image(&mut self, p: &mut ChildSpawnerCommands, path: &str, node: Node, color: Color) -> Option<Entity> {
        self.image_with(p, path, node, color, ())
    }

    /// The same, with more components on the picture (a button).
    fn image_with(&mut self, p: &mut ChildSpawnerCommands, path: &str, node: Node, color: Color, extra: impl Bundle) -> Option<Entity> {
        let (image, rect) = self.picture(path)?;
        Some(p.spawn((node, ImageNode { rect, color, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }, extra)).id())
    }

    /// A straight line, from the atlas's solid piece (or a plain fill).
    fn line(&mut self, p: &mut ChildSpawnerCommands, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if self.image(p, "solid.dds", at(x, y, w, h), color).is_none() {
            p.spawn((at(x, y, w, h), BackgroundColor(color)));
        }
    }

    /// A vector drawing (`crate::vector_menu`) with its top left at `x, y`.
    fn vector(&mut self, p: &mut ChildSpawnerCommands, d: &Drawing, x: f32, y: f32, color: Color) {
        vector_menu::spawn(p, d, x, y, color, self.images);
    }

    /// A line 40 long that fades out downwards (or upwards, `up`), standing at `y`.
    fn fade(&mut self, p: &mut ChildSpawnerCommands, x: f32, y: f32, up: bool, color: Color) {
        let name = if up { "fade_to_top.dds" } else { "fade_to_bottom.dds" };
        self.image(p, name, at(x, y, THICK, CORNER), color);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, p: &mut ChildSpawnerCommands, title: bool, s: &str, x: f32, top: f32, align: Align, color: Color) -> f32 {
        let face = if title { &self.kit.title } else { &self.kit.body };
        let scale=self.kit.text_size;
        let width = crate::pad::hint_width(face, s, self.glyphs)*scale;
        let x = match align {
            Align::Left => x,
            Align::Right => x - width,
            Align::Centre => x - width / 2.0,
        };
        let base = top + if title { TITLE_BASE } else { BODY_BASE }*scale;
        let _units=crate::interface::units_at(crate::interface::unit_scale()*scale);
        crate::pad::set_hint(p, face, s, x/scale, base/scale, color, self.glyphs);
        width
    }
}

/// Spawn the menu under `root`. `note`: the line under the menu.
#[allow(clippy::too_many_arguments)]
pub fn spawn(root: &mut ChildSpawnerCommands, m: &MenuModel, note: Option<&str>, info: Option<&Info>, kit: &mut Kit, data: Option<&GameData>, images: &mut Assets<Image>, bc: bool, glyphs: &crate::pad::PadGlyphs) {
    let mut c = Ctx { kit, data, images, bc, glyphs };
    let bright = amber(255.0);
    let main = Node {
        width: crate::interface::u(MAIN.x),
        height: crate::interface::u(MAIN.y),
        ..default()
    };
    let sharp = vector_menu::on();
    root.spawn(main).with_children(|p| {
        // Original: [documented] the dark picture behind, 40 left of and 105 above the menu.
        // Sharp: the boxes' backing in its place ([`backings`]), each baked with its frame's
        // lines so it ends where they end; the game's font keeps upstream's picture.
        if !sharp {
            let behind = at(-40.0, -105.0, 1144.0, 970.0);
            let shade = Color::srgba(0.0, 0.0, 0.0, SHADE);
            if c.image(p, "interface\\shared\\background\\solid_black.dds", behind.clone(), shade).is_none() {
                p.spawn((behind, BackgroundColor(shade)));
            }
        }
        for side in [Side::Player, Side::Container] {
            half(p, &mut c, m, side);
        }
        // The bottom bracket: a line with a short line fading up at each end (Sharp: square
        // ends, one drawing).
        if sharp {
            // With the area's backing from under the halves' footers ([`backings`]'s third).
            let (bx, by, bw, bh) = backings(true)[2];
            let d = bottom_bracket(bh).fill(0.0, 0.0, bw, bh);
            c.vector(p, &d, bx, by, bright);
        } else {
            c.line(p, LEFT_X, BRACKET_Y, MAIN.x, THICK, bright);
            for x in [LEFT_X, LEFT_X + MAIN.x - THICK] {
                c.fade(p, x, BRACKET_Y - CORNER + 1.0, true, bright);
            }
        }
        match (m.mode, &m.trade) {
            (Mode::Barter(_), Some(t)) => {
                if let Some(flow) = barter::flow(t.balance) {
                    // The player's tweak: the whole total, past the merchant's caps [design: docs/design/tweaks.md].
                    let shown = if m.full_barter_total { t.balance } else { t.paid() };
                    caps_flow(p, &mut c, flow, shown.unsigned_abs(), t.affordable());
                }
            }
            (Mode::Container(_), _) if m.selected_row(m.focus).is_some() => {
                // [documented: the arrow points the way the item would go]
                let (name, dir, dy) = if m.focus == Side::Player { ("right.dds", Dir::Right, 0.0) } else { ("left.dds", Dir::Left, 6.0) };
                if sharp {
                    // [design: "recreate the transfer arrow"]
                    c.vector(p, &vector_menu::transfer_arrow(64.0, 128.0, dir), ITEM_ARROW_X, ITEM_ARROW_Y + dy, bright);
                } else {
                    c.image(p, &format!("interface\\shared\\arrow\\{name}"), at(ITEM_ARROW_X, ITEM_ARROW_Y + dy, 64.0, 128.0), bright);
                }
            }
            _ => {}
        }
        buttons(p, &mut c, m);
        if let Some(r) = m.selected_row(m.focus) {
            item_data(p, &mut c, m, r, info);
        }
        if let Some(n) = note.filter(|n| !n.is_empty()) {
            c.text(p, false, n, MAIN.x / 2.0, NOTE_Y + (31.0 + 20.0) / 2.0 + 20.0, Align::Centre, bright);
        }
    });
}

/// [design: barter-menu.md section 9] Keep the model's own refusal note over the tiled
/// barter view, whose file has no subtitle tile, at the existing hand-built place.
pub fn spawn_note(root: &mut ChildSpawnerCommands, note: &str, kit: &mut Kit, data: Option<&GameData>, images: &mut Assets<Image>, bc: bool, glyphs: &crate::pad::PadGlyphs) {
    let mut c = Ctx { kit, data, images, bc, glyphs };
    root.spawn(Node { width: crate::interface::u(MAIN.x), height: crate::interface::u(MAIN.y), ..default() }).with_children(|p| {
        c.text(p, false, note, MAIN.x / 2.0, NOTE_Y + (31.0 + 20.0) / 2.0 + 20.0, Align::Centre, amber(255.0));
    });
}

/// The backings (x, y, width, height from the menu's top left): each half from its heading
/// line to under its footer line, and the bottom area from there to under the bottom
/// bracket's line, all as wide as their lines; `sharp` lines are [`LINE`] thick, the
/// pictures' [`THICK`]. The original's picture behind the whole menu darkens the world about
/// a third at its edge, soft edged (§3); Sharp's is the boxes' own backing (the Box
/// Background row's darkness, sharp edged, baked with the frames' lines) over these only
/// [design: "the transfer menu still has the old blurred background, make
/// sure that all in-game boxes have the same non-blurred background box"]. The game's font
/// keeps upstream's picture behind ([`SHADE`]).
pub fn backings(sharp: bool) -> [(f32, f32, f32, f32); 3] {
    let thick = if sharp { LINE } else { THICK };
    let foot = TOP + FOOTER_Y + thick;
    [(LEFT_X, TOP, HALF_W, foot - TOP), (RIGHT_X, TOP, HALF_W, foot - TOP), (LEFT_X, foot, MAIN.x, BRACKET_Y + thick - foot)]
}

/// A half's frame in vector, from the half's top left: the heading line up to
/// [`vector_menu::LINE_GAP`] before the left arrow (25) and the rest after the title (`line_x`,
/// `line_len`, [`sharp_heading`]), a [`STUB`] down at each end, and the footer, a bracket open
/// above along [`FOOTER_Y`], one drawing so every corner is joined [design:
/// "the transfer menu has disconnected lines"].
pub fn half_frame(line_x: f32, line_len: f32) -> Drawing {
    let mut d = Drawing::new(HALF_W, FOOTER_Y + LINE).hline(0.0, ARROW_X - vector_menu::LINE_GAP, 0.0).vline(0.0, 0.0, STUB);
    if line_len > 0.0 {
        d = d.hline(line_x, line_x + line_len, 0.0);
    }
    d.vline_left(HALF_W, 0.0, STUB).bracket_up(0.0, HALF_W, FOOTER_Y + LINE)
}

/// The bottom bracket in vector, from its stubs' top: a line along the menu's width with a
/// [`STUB`] up at each end, the line's top on [`BRACKET_Y`] when drawn [`STUB`] less
/// [`LINE`] above it.
pub fn bottom_bracket(h: f32) -> Drawing {
    Drawing::new(MAIN.x, h).bracket_up(0.0, MAIN.x, h)
}

/// A heading's ◀ or ▶ in vector: the kit's triangle in the pictures' 17.5 by 35.
fn title_arrow(dir: Dir) -> Drawing {
    Drawing::new(ARROW.x, ARROW.y).arrow(0.0, 0.0, ARROW.x, ARROW.y, dir)
}

/// The caps arrow in vector (`CAPS_TIP_Y`'s note), pointing left when the player is paid
/// (`Flow::Sell`, the sell picture) and right when the player pays: the head's two sides,
/// its back up and down to the shaft, and the shaft's two lines, all twice [`LINE`] as the
/// transfer arrow's, ending square.
pub fn caps_arrow(flow: Flow) -> Drawing {
    let t = 2.0 * LINE;
    let (back, my, s) = (CAPS_BACK, CAPS_TIP_Y, CAPS_SHAFT);
    let x = |x: f32| if flow == Flow::Sell { x } else { CAPS_W - x };
    let flip = |pts: [(f32, f32); 4]| pts.map(|(px, py)| (x(px), py));
    let block = |d: Drawing, x0: f32, y0: f32, x1: f32, y1: f32| d.block(x(x0).min(x(x1)), y0, x(x0).max(x(x1)), y1);
    let mut d = Drawing::new(CAPS_W, 2.0 * my)
        .poly(&flip([(back - t, 0.0), (back, 0.0), (t, my), (0.0, my)]))
        .poly(&flip([(0.0, my), (t, my), (back, 2.0 * my), (back - t, 2.0 * my)]));
    d = block(d, back - t, 0.0, back, my - s + t);
    d = block(d, back - t, my + s - t, back, 2.0 * my);
    d = block(d, back - t, my - s, CAPS_END, my - s + t);
    block(d, back - t, my + s - t, CAPS_END, my + s)
}

fn half(p: &mut ChildSpawnerCommands, c: &mut Ctx, m: &MenuModel, side: Side) {
    let bright = amber(255.0);
    let sharp = vector_menu::on();
    let x0 = if side == Side::Player { LEFT_X } else { RIGHT_X };
    let title_top = TOP + if matches!(m.mode, Mode::Barter(_)) { -10.0 } else { -12.5 };
    let title = half_title(m, side);
    let title_w = first_line(&c.kit.title.font, &title).width*c.kit.text_size;
    let (left_arrow, title_x, right_arrow, (line_x, line_len)) = heading(title_w);
    // Sharp: the arrows and the title centred on the top line, the line cut as far before and
    // after them ([`sharp_heading`]); the game's font keeps upstream's places (the arrows 10
    // over the line).
    let (left_arrow, title_x, right_arrow, (line_x, line_len), title_top, arrow_top) = if sharp {
        let h = sharp_heading(&c.kit.title, &title, c.kit.text_size);
        (h.left, h.text_x, h.right, h.line, TOP + h.text_top, TOP + h.arrow_top)
    } else {
        (left_arrow, title_x, right_arrow, (line_x, line_len), title_top, TOP - 10.0)
    };
    // The heading (Sharp: the whole frame, footer too, one drawing).
    if sharp {
        c.vector(p, &half_frame(line_x, line_len).fill(0.0, 0.0, HALF_W, FOOTER_Y + LINE), x0, TOP, bright);
    } else {
        c.fade(p, x0, TOP, false, bright);
        c.line(p, x0, TOP, 25.0, THICK, bright);
    }
    c.text(p, true, &title, x0 + title_x, title_top, Align::Left, bright);
    // Over the arrows and the title, where the wheel and horizontal touch swipe step the category.
    // Spawned before the arrows so arrows sit above it in UiStack for direct taps.
    let (zone_x, zone_w) = if sharp { (left_arrow, right_arrow + ARROW.x - left_arrow) } else { title_zone(title_w) };
    p.spawn((at(x0 + zone_x, TOP - 20.0, zone_w, 56.0), FocusPolicy::Pass, PointerState::default(), CategoryTitle(side)));
    for (x, name, dir, by) in [(left_arrow, "main_arrow_left.dds", Dir::Left, -1), (right_arrow, "main_arrow_right.dds", Dir::Right, 1)] {
        // Generous 52x52 hit container centered on the exact 17.5x35 arrow artwork.
        let hit_w = 52.0;
        let hit_h = 52.0;
        let dx = (hit_w - ARROW.x) * 0.5;
        let dy = (hit_h - ARROW.y) * 0.5;
        p.spawn((at(x0 + x - dx, arrow_top - dy, hit_w, hit_h), Button, CmdButton(Command::Category(side, by)))).with_children(|btn| {
            if sharp {
                c.vector(btn, &title_arrow(dir), dx, dy, bright);
            } else {
                c.image(btn, &format!("interface\\main\\{name}"), at(dx, dy, ARROW.x, ARROW.y), bright);
            }
        });
    }
    if !sharp {
        c.line(p, x0 + line_x, TOP, line_len, THICK, bright);
    }
    if let Some(f) = half_figure(m, side) {
        // The player's tweak: the weight in red when taking the container's selected row
        // would put the player over [design: docs/design/tweaks.md].
        let colour = if over_if_taken(m, side) { crate::reticle::crime_colour() } else { bright };
        c.text(p, false, &f, x0 + FIGURE_RIGHT, TOP + 20.0, Align::Right, colour);
    }
    if !sharp {
        c.fade(p, x0 + HALF_W - THICK, TOP, false, bright);
        // The footer.
        c.fade(p, x0, TOP + FOOTER_Y - CORNER, true, bright);
        c.line(p, x0, TOP + FOOTER_Y, HALF_W, THICK, bright);
        c.fade(p, x0 + HALF_W - THICK, TOP + FOOTER_Y - CORNER, true, bright);
    }
    if let Some(hint) = pick_hint(m.mode, side, crate::pad::labels()) {
        let (x, base) = pick_hint_place(&c.kit.body, &hint, side, c.kit.text_size);
        c.text(p, false, &hint, x0 + x, TOP + base - BODY_BASE * c.kit.text_size, Align::Centre, bright);
    }
    list(p, c, m, side, x0);
}

/// The hint under a half with a controller in use (labels `l`): the button that picks
/// that list, "LT)" under the player's and "RT)" under the other ([`PICK_HINT_X`]).
/// None with the keyboard, as the original shows none.
pub fn pick_hint(mode: Mode, side: Side, l: crate::pad::Labels) -> Option<String> {
    let at = match mode {
        Mode::Barter(_) => crate::pad::at_menu(fnv_game::game::menus::BARTER),
        Mode::Container(_) => crate::pad::at_menu(crate::script::MENU_CONTAINER),
        Mode::Inventory => return None,
    };
    if l == crate::pad::Labels::Keys {
        return None;
    }
    let key = if side == Side::Player { KeyCode::ArrowLeft } else { KeyCode::ArrowRight };
    Some(crate::pad::hint_as(&[key], at, l))
}

/// Where the hint under a half stands, from the half's top left at its letters' size times
/// `scale`: the middle of its text across and its baseline. Across, the middle of the file's
/// square: LT's ([`PICK_HINT_ITEMS_X`]) under the player's list at the left, RT's
/// ([`PICK_HINT_CONTAINER_X`]) under the container's at the right. Down, its ink (its
/// letters' pictures, the bracket's tail under the line too) centred between the list's
/// bottom and the footer line, and never nearer the line than [`PICK_HINT_GAP`] when the
/// letters are too big for the room [design, #8948].
pub fn pick_hint_place(face: &Face, hint: &str, side: Side, scale: f32) -> (f32, f32) {
    let square = if side == Side::Player { PICK_HINT_ITEMS_X } else { PICK_HINT_CONTAINER_X };
    let (over, under) = hint_ink(face, hint);
    let (top, bottom) = (LIST_Y + LIST_H, FOOTER_Y);
    let centred = (top + bottom) / 2.0 + (over - under) * scale / 2.0;
    (square + PICK_HINT / 2.0, centred.min(bottom - PICK_HINT_GAP - under * scale))
}

/// How far the ink of `hint`'s letters runs over and under the baseline, in the face's units.
/// A letter with no picture counts as the face's capitals over the line.
fn hint_ink(face: &Face, hint: &str) -> (f32, f32) {
    hint.bytes().fold((0.0f32, 0.0f32), |(over, under), b| {
        let g = face.font.glyph(b);
        if g.height > 0.0 {
            (over.max(g.ascent), under.max(g.height - g.ascent))
        } else {
            (over.max(crate::quick_loot::cap(face)), under)
        }
    })
}

fn list(p: &mut ChildSpawnerCommands, c: &mut Ctx, m: &MenuModel, side: Side, x0: f32) {
    let bright = amber(255.0);
    let width = if side == Side::Player { 462.0 } else { 464.0 };
    let rows = &m.list(side).rows;
    let first = m.scroll[side as usize];
    let barter = matches!(m.mode, Mode::Barter(_));
    let node = Node { overflow: Overflow::clip(), ..at(x0 + LIST_DX, TOP + LIST_Y, width, LIST_H) };
    let sharp = vector_menu::on();
    p.spawn(node).with_children(|l| {
        scroll_bar(l, c, (0.0, 0.0, LIST_H), |track| marker(rows.len(), first, track));
        let row_w = width - BAR_W - 5.0;
        let name_x = NAME_X + if rows.iter().any(|r| r.ysi.is_some()) { YSI_ICON_ADVANCE } else { 0.0 };
        let (texts, heights) = row_lines(m, side, c.kit);
        let first = shown_from(m, side, &heights, first);
        let mut y = 0.0;
        for i in first..rows.len() {
            if y >= LIST_H {
                break;
            }
            let r = &rows[i];
            let row_h = heights[i];
            let row_y = y;
            y += row_h;
            let mut entity=l.spawn((Button, RowButton(side, i), at(BAR_W, row_y, row_w, row_h)));
            if let Some(identity)=super::normal_touch::RenderedRow::of(m,side,i) {entity.insert(identity);}
            entity.with_children(|row| {
                // [documented] The highlight box of the list that has the focus, one
                // unit short of the row.
                if m.focus == side && m.selected[side as usize] == i {
                    let h = row_h - 1.0;
                    let fill = amber(128.0).with_alpha((HIGHLIGHT_FILL / 255.0).powf(2.2));
                    row.spawn((at(0.0, 0.0, row_w, h), BackgroundColor(fill)));
                    if sharp {
                        c.vector(row, &Drawing::new(row_w, h).frame(0.0, 0.0, row_w, h), 0.0, 0.0, amber(HIGHLIGHT_LINE));
                    } else {
                        let line = amber(HIGHLIGHT_LINE);
                        for yy in [0.0, h - THICK] {
                            c.line(row, 0.0, yy, row_w, THICK, line);
                        }
                        for xx in [0.0, row_w - THICK] {
                            c.line(row, xx, THICK, THICK, h - 2.0 * THICK, line);
                        }
                    }
                }
                // [documented] A filled square for an equipped item, an open one for an
                // item put up for the trade (Sharp: a frame and a block of the kit).
                let mark = if r.bartered { Some(("square.dds", false)) } else if r.equipped || r.loaded { Some(("square_filled.dds", true)) } else { None };
                // Sharp: smaller and on the capitals' middle ([`mark_box`]); the game's font
                // keeps upstream's square at 15, 15.
                if let Some((mark, filled)) = mark {
                    if sharp {
                        let first_base = (TEXT_Y + BODY_BASE) * c.kit.text_size;
                        let [x, y, w, h] = mark_box(&c.kit.body, first_base, c.kit.text_size, vector_menu::px_per_unit());
                        c.vector(row, &mark_drawing(w, h, filled), x, y, bright);
                    } else {
                        c.image(row, mark, at(MARK_AT, MARK_AT, MARK, MARK), bright);
                    }
                }
                if let Some(icon) = r.ysi.as_ref().and_then(|d| d.icon.as_deref()) {
                    c.image(row, icon, at(NAME_X, MARK_AT, 24.0, 24.0), bright);
                }
                for (k, line) in texts[i].iter().enumerate() {
                    super::readability::line(row,&c.kit.body,line,
                        Vec2::new(name_x,(TEXT_Y+BODY_BASE+LINE_PITCH*k as f32)*c.kit.text_size),c.kit.text_size,bright);
                }
                if barter {
                    let price = r.price.map_or("--".to_string(), barter::price_text);
                    c.text(row, false, &price, PRICE_RIGHT, TEXT_Y*c.kit.text_size, Align::Right, bright);
                }
            });
        }
    });
}

/// The arrow and the caps figure between the lists, dimmed when the side that pays has
/// too few caps [design: the owner's request; Accept is refused then].
fn caps_flow(p: &mut ChildSpawnerCommands, c: &mut Ctx, flow: Flow, caps: u64, affordable: bool) {
    let bright = amber(255.0).with_alpha(if affordable { 1.0 } else { DIM });
    let sell = flow == Flow::Sell;
    let rect_x = FLOW_X + if sell { 20.0 } else { 0.0 };
    let name = if sell { "barter_arrow_sell.dds" } else { "barter_arrow_buy.dds" };
    let (px, py) = (rect_x + 10.0 - if sell { 25.0 } else { 0.0 }, FLOW_Y - 15.0);
    if vector_menu::on() {
        c.vector(p, &caps_arrow(flow), px, py, bright);
    } else {
        c.image(p, &format!("interface\\barter\\{name}"), at(px, py, 120.0, 360.0), bright);
    }
    let figure = caps.to_string();
    let w = first_line(&c.kit.title.font, &figure).width;
    let x = flow_figure_x(flow, w);
    c.text(p, true, &figure, x, FLOW_Y + 50.0, Align::Centre, bright);
    c.text(p, false, crate::pipboy::labels::word("sInventoryCaps", "Caps"), x + 2.5, FLOW_Y + 93.5, Align::Centre, bright);
}

fn buttons(p: &mut ChildSpawnerCommands, c: &mut Ctx, m: &MenuModel) {
    use crate::pad::{at_menu, hint};
    use crate::pipboy::labels::word;
    use KeyCode::*;
    let (barter, container) = (at_menu(fnv_game::game::menus::BARTER), at_menu(crate::script::MENU_CONTAINER));
    let list: Vec<(&str, String, Command, bool)> = match (m.mode, &m.trade) {
        // A localized install's language plugin names the buttons (`sAccept`, `sExit`,
        // `sTakeAll`) [observed: the GMST records of a Russian install's `FalloutNV_lang.esp`, read with `fnvtool esm decode --edid`, 2026-12-14, #5956];
        // else ours in the language shown.
        (Mode::Barter(_), Some(t)) => vec![(word("sAccept", "Accept"), hint(&[KeyA], barter), Command::Accept, !t.is_empty()), (word("sExit", "Exit"), hint(&[KeyX, Escape], barter), Command::Close, true)],
        _ => vec![(word("sTakeAll", "Take All"), hint(&[KeyR], container), Command::TakeAll, !m.list(Side::Container).rows.is_empty()), (word("sExit", "Exit"), hint(&[KeyE, Escape], container), Command::Close, true)],
    };
    let h = (31.0 + BUTTON_PAD)*c.kit.text_size;
    for (i, (label, hint, cmd, on)) in list.into_iter().enumerate() {
        let color = amber(255.0).with_alpha(if on { 1.0 } else { DIM });
        let y = BUTTONS_Y + i as f32*h - 2.0*(h-(31.0+BUTTON_PAD));
        let w = c.text(p, false, label, BUTTONS_RIGHT, y + BUTTON_PAD, Align::Right, color);
        c.text(p, false, &hint, BUTTONS_RIGHT + HINT_GAP, y + BUTTON_PAD, Align::Left, color);
        p.spawn((Button, CmdButton(cmd), at(BUTTONS_RIGHT - w - 10.0, y, w + 20.0 + HINT_GAP + 30.0, h)));
    }
}

/// The selected item's picture and figures: weight and value, and the condition of a
/// weapon or armour as a bar [documented: the tiles of `item_stats_display.xml`; the
/// damage, resistance, strength, ammunition, effects and mods tiles are not built].
/// The selected item's picture and figures: the Pip-Boy's ITEMS page's ([`Info`],
/// `crate::pipboy::items::tiles_in`: damage or DT, DPS, STR, condition, ammunition or
/// armour class, effects) in this menu's figures' rectangle, with the weight and value of
/// one unit, its value at its condition and before the trade's multiplier [owner's
/// playtest list 7 item 25; documented: the same `item_stats_display.xml`, §2].
fn item_data(p: &mut ChildSpawnerCommands, c: &mut Ctx, m: &MenuModel, r: &Row, info: Option<&Info>) {
    let bright = amber(255.0);
    if let Some(icon) = r.icon.as_deref() {
        c.image(p, icon, at(ICON_AT.x, ICON_AT.y, ICON, ICON), bright);
    }
    let x0 = if matches!(m.mode, Mode::Barter(_)) { DATA_X_BARTER } else { DATA_X_CONTAINER };
    let i = item_figures(m, r, info);
    let tiles = tiles_in(&i, Vec2::new(3.0 * TILE.x, 3.0 * TILE.y));
    let shown: Vec<String> = tiles.iter().map(|t| if t.value.is_empty() { t.title.clone() } else { format!("{} {}", t.title, t.value) }).collect();
    info!("menu: figures of {}: {}", r.name, shown.join(", "));
    // Sharp: the cards set by the sharp letters' measures ([`sharp_cards`]).
    if vector_menu::on() {
        sharp_cards(p, c, x0, tiles);
        return;
    }
    for t in tiles {
        let (x, y, w) = (x0 + t.rect.min.x, DATA_Y + t.rect.min.y, t.rect.width());
        card(p, c, x, y, w, &t.title, &t.value);
        if let Some(fill) = t.meter {
            // [documented: meter.xml placed 62 in, 15 down, 20 high, 72 short of the tile],
            // past a title wider than that (#6099).
            let (inset, mw) = crate::pipboy::frame::meter_span(&c.kit.body.font, &t.title, w);
            let (mx, my) = (x + inset, y + 15.0);
            let title_end = crate::pipboy::frame::CARD_TEXT_X + c.kit.body.font.width(&t.title);
            let clear = if inset >= title_end { "clear of" } else { "over" };
            info!("menu: meter of {} {} at {inset:.0} in, {mw:.0} wide: {clear} its title, which ends {title_end:.0} in (#6099)", r.name, t.title);
            p.spawn((at(mx, my, mw, 20.0), BackgroundColor(amber(255.0).with_alpha(0.15))));
            p.spawn((at(mx, my, mw * fill, 20.0), BackgroundColor(bright)));
        }
    }
}

/// The figures' cards while the letters are sharp, from `x0` across: each card's words as
/// [`sharp_card_words`] fits them, the weight's word "Weight" ([`sharp_card_title`]); the
/// condition meter where [`sharp_meter`] puts it, and the cards under it a row ([`TILE`])
/// lower when it takes a row of its own. The game's font keeps upstream's cards
/// ([`item_data`]).
fn sharp_cards(p: &mut ChildSpawnerCommands, c: &mut Ctx, x0: f32, tiles: Vec<crate::pipboy::items::Tile>) {
    let bright = amber(255.0);
    let scale = c.kit.text_size;
    // The meter's place in its card and the top of its card's row.
    let meter = tiles.iter().find(|t| t.meter.is_some()).map(|t| {
        let (title, _) = sharp_card_words(&c.kit.body.font, &sharp_card_title(&t.title), t.rect.width(), &t.value, scale);
        (t.rect.min.y, sharp_meter(&c.kit.body, &title, t.rect.width(), scale))
    });
    for t in tiles {
        let lower = meter.filter(|(row, m)| m.own_row && t.rect.min.y > row + 1.0).map_or(0.0, |_| TILE.y);
        let (x, y, w) = (x0 + t.rect.min.x, DATA_Y + t.rect.min.y + lower, t.rect.width());
        sharp_card(p, c, x, y, w, &sharp_card_title(&t.title), &t.value);
        if let (Some(fill), Some((_, m))) = (t.meter, meter) {
            let (mx, my, mw) = (x + m.left, y + m.top, m.width);
            p.spawn((at(mx, my, mw, METER_H), BackgroundColor(amber(255.0).with_alpha(0.15))));
            p.spawn((at(mx, my, mw * fill, METER_H), BackgroundColor(bright)));
        }
    }
}

/// A figures card's text while the letters are sharp: the title at [`CARD_TEXT_X`], the
/// value's right end [`CARD_VALUE_IN`] short of the card, [`CARD_GAP`] between them at least.
const CARD_TEXT_X: f32 = 5.0;
const CARD_VALUE_IN: f32 = 10.0;
const CARD_GAP: f32 = 10.0;
/// The condition meter [documented: meter.xml placed 62 in, 15 down, 20 high, 72 short of the
/// tile, so its right end 10 short of it]; while the letters are sharp it starts [`METER_GAP`]
/// after its title's ink, or takes a row of its own where that leaves it shorter than
/// [`METER_LEAST`] ([`sharp_meter`]).
const METER_TOP: f32 = 15.0;
const METER_H: f32 = 20.0;
const METER_RIGHT: f32 = 10.0;
const METER_GAP: f32 = 10.0;
const METER_LEAST: f32 = 40.0;

/// Where the condition meter stands in its card ([`sharp_meter`]), from the card's top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterPlace {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    /// On a row of its own under the title: the cards under it a row lower.
    pub own_row: bool,
}

/// The condition meter in a card `w` wide whose title `title` is drawn in `face` `scale`
/// times its size, while the letters are sharp: from [`METER_GAP`] after the title's ink
/// (`crate::chargen::draw::ink_span`) to where the file ends it ([`METER_RIGHT`] short of the
/// card), on the title's line; where that leaves it shorter than [`METER_LEAST`] (a long
/// title, the larger letters of the menus' readability size), on a row of its own under the
/// title, from the title's ink to the same end, as far down that row as on the title's
/// [design: "condition does not fit transfer menu"; the file's
/// place 62 in stood over the sharp "Condition" from its fifth letter]. The game's font keeps
/// the file's place ([`item_data`]).
pub fn sharp_meter(face: &Face, title: &str, w: f32, scale: f32) -> MeterPlace {
    let (l, r) = crate::chargen::draw::ink_span(face, &first_line(&face.font, title));
    let right = w - METER_RIGHT;
    let left = CARD_TEXT_X + r * scale + METER_GAP;
    if right - left >= METER_LEAST {
        return MeterPlace { left, top: METER_TOP, width: right - left, own_row: false };
    }
    let left = CARD_TEXT_X + l * scale;
    MeterPlace { left, top: TILE.y + METER_TOP, width: (right - left).max(0.0), own_row: true }
}

/// A figures card's title and value lines while the letters are sharp, drawn `scale` times
/// their size in a card `w` wide, measured by `font`: the value broken into lines as upstream
/// breaks it (`crate::pipboy::frame::card_value_lines`, [`CARD_GAP`] beside the title) but for
/// the letters' drawn size, and the title cut ("...", `crate::pause::fit_text`) where it would
/// run past the card or come closer than a line's width ([`LINE`]) to the value's widest part,
/// so no title runs into its value or out of its card (the ammunition's card with a long name,
/// the readability sizes; "Strength Req." beside a 10 stays whole, 3.6 apart) [design:
/// "condition does not fit transfer menu", the other cards checked alike].
pub fn sharp_card_words(font: &Font, title: &str, w: f32, value: &str, scale: f32) -> (String, Vec<String>) {
    let scale = scale.max(0.1);
    // The room from the title's start to the value's end, in the font's own units.
    let room = (w - CARD_TEXT_X - CARD_VALUE_IN) / scale;
    let widest = value.split(", ").map(|part| font.width(part)).fold(0.0, f32::max);
    let title_room = if value.is_empty() { room } else { room - LINE / scale - widest };
    let title = crate::pause::fit_text(|t| font.width(t), title, title_room.max(0.0));
    // `card_value_lines` leaves the room `width - 25 - title`: a width whose room is the
    // drawn room's.
    let width = room - CARD_GAP / scale + CARD_TEXT_X + CARD_VALUE_IN + CARD_GAP;
    let lines = crate::pipboy::frame::card_value_lines(font, &title, width, value);
    (title, lines)
}

/// The figures of the selected row in these menus: the Pip-Boy's ([`Info`]), with the weight
/// and value of one unit, the value at its condition and before the trade's multiplier
/// [owner's playtest list 7 item 25]. The hand-built drawing and the tiles
/// (`crate::tiles::item_card`) both read these.
pub fn item_figures(m: &MenuModel, r: &Row, info: Option<&Info>) -> Info {
    // A trade's weapon with One111's value vector is worth the vector at its condition
    // (`Trade::worth`, ext-one111.md §3.1).
    let value = m.trade.as_ref().map_or_else(|| r.worth(&Default::default()), |t| t.worth(r)).map(|v| v.round() as i64);
    let condition = r.condition.filter(|_| matches!(r.kind, Some(ItemKind::Weapon | ItemKind::Armor)));
    let mut i = info.cloned().unwrap_or_else(|| Info { condition, ..Info::default() });
    i.weight = r.weight.filter(|w| *w > 0.0).map(|w| format!("{w:.2}"));
    i.value = value.filter(|v| *v > 0).map(|v| v.to_string());
    i
}

/// A tile of figures `w` wide: a line along its top and one fading down its right side,
/// the title at the left and the value at the right.
fn card(p: &mut ChildSpawnerCommands, c: &mut Ctx, x: f32, y: f32, w: f32, title: &str, value: &str) {
    let bright = amber(255.0);
    c.line(p, x, y, w, THICK, bright);
    c.fade(p, x + w - THICK, y, false, bright);
    c.text(p, false, title, x + 5.0, y + 20.0, Align::Left, bright);
    // A value too long for the room beside the title goes on in lines under it, as on the
    // Pip-Boy's cards (#2537).
    let pitch = c.kit.body.font.size;
    for (i, l) in crate::pipboy::frame::card_value_lines(&c.kit.body.font, title, w, value).iter().enumerate() {
        c.text(p, false, l, x + w - 10.0, y + 20.0 + pitch * i as f32, Align::Right, bright);
    }
}

/// [`card`] while the letters are sharp: its top line and right side one drawing, the corner
/// joined, the side [`STUB`] long and square ([`card_corner`]); the title and the value's
/// lines as [`sharp_card_words`] fits them, the lines as far apart as the letters are drawn.
fn sharp_card(p: &mut ChildSpawnerCommands, c: &mut Ctx, x: f32, y: f32, w: f32, title: &str, value: &str) {
    let bright = amber(255.0);
    c.vector(p, &card_corner(w), x, y, bright);
    let (title, lines) = sharp_card_words(&c.kit.body.font, title, w, value, c.kit.text_size);
    c.text(p, false, &title, x + CARD_TEXT_X, y + 20.0, Align::Left, bright);
    let pitch = c.kit.body.font.size * c.kit.text_size;
    for (i, l) in lines.iter().enumerate() {
        c.text(p, false, l, x + w - CARD_VALUE_IN, y + 20.0 + pitch * i as f32, Align::Right, bright);
    }
}

/// A figures tile's top line and right side in vector, `w` wide (the recipe menu's weight
/// and value cards too, `crate::crafting`).
pub(crate) fn card_corner(w: f32) -> Drawing {
    Drawing::new(w, STUB).hline(0.0, w, 0.0).vline_left(w, 0.0, STUB)
}

/// `word` with its first letter a capital and the rest small: "WEIGHT" as "Weight", as the
/// crosshair's prompt writes it (`crate::reticle`'s own).
fn first_capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect())
}

/// A figures card's title while the letters are sharp: the weight's word
/// (`sInventoryWeightUpper`) with only its first letter a capital ([`first_capital`]), as the
/// value's word beside it and the crosshair's prompt write theirs; any other title as it is.
/// The game's font keeps the card's "WEIGHT" [design: "WEIGHT in
/// trading menu to Weight also"].
pub fn sharp_card_title(title: &str) -> String {
    if title == crate::pipboy::labels::built_in_label("sInventoryWeightUpper") {
        first_capital(title)
    } else {
        title.to_string()
    }
}

// ---- the "How many?" prompt -----------------------------------------------------------
//
// `menus\quantity_menu.xml` [documented; docs/spec-notes/barter-menu.md §7]: a 740 × 370
// box centred on the screen; inside it, 22 in and 42 down, a 690-wide frame of a top
// bracket and a bottom bracket 290 lower (lines with 50-long fading ends); "How many?" in
// font 2 centred at 345, 50 down; the meter 149.5 in, 115 down, 391 × 24, with its
// arrows (17.5 × 35) at 130 and 549; the amount in font 6 centred at 345, 170 down; Ok
// and Cancel right-aligned at 665, 155 and 200 down. The meter is the interface's meter
// (`meter.xml`): a ground at a quarter of the colour and over it tick marks as far as the
// amount is a part of the stack. The owner's screenshots agree [observed: the frame 775 ×
// 327 pixels at 1080 lines, 690 × 291 units; ticks 8 units apart].

const Q_BOX: Vec2 = Vec2::new(740.0, 370.0);
const Q_IN: Vec2 = Vec2::new(22.0, 42.0);
const Q_W: f32 = 690.0;
const Q_BOTTOM: f32 = 290.0;
const Q_FADE: f32 = 50.0;
const Q_CENTRE: f32 = 345.0;
const Q_PROMPT_Y: f32 = 50.0;
const Q_METER: Rect = Rect { min: Vec2::new(149.5, 115.0), max: Vec2::new(540.5, 139.0) };
const Q_ARROWS: [f32; 2] = [130.0, 549.0];
const Q_AMOUNT_Y: f32 = 170.0;
/// The tweaks' weight or price line, under the amount [design: docs/design/tweaks.md].
const Q_EXTRA_Y: f32 = 215.0;

/// The line the quantity tweaks add under the amount: in a barter what `amount` units
/// fetch, in a container what they weigh (our words) [design: docs/design/tweaks.md].
pub fn quantity_line(price: Option<f32>, weight: Option<f32>, amount: i32) -> Option<String> {
    match (price, weight) {
        (Some(p), _) => Some(format!("Price: {:.0} caps", p * amount as f32)),
        (None, Some(w)) => Some(format!("Weight: {}", format!("{:.1}", w * amount as f32).trim_end_matches(".0"))),
        _ => None,
    }
}
const Q_BUTTONS_RIGHT: f32 = 665.0;
const Q_BUTTONS_Y: [f32; 2] = [155.0, 200.0];
/// A tick of the meter: 8 apart [observed], the picture's top 8 × 20 texels stretched to
/// the meter's height (as the HUD's bars, `crate::hud`).
const Q_TICK: f32 = 8.0;

/// The prompt's frame in vector, from its top left: the bracket open below on top and the
/// one open above [`Q_BOTTOM`] lower, their sides [`Q_FADE`] long and square.
fn quantity_frame() -> Drawing {
    let foot = Q_BOTTOM + LINE;
    Drawing::new(Q_W, foot)
        .hline(0.0, Q_W, 0.0)
        .vline(0.0, 0.0, Q_FADE)
        .vline_left(Q_W, 0.0, Q_FADE)
        .hline_up(0.0, Q_W, foot)
        .vline(0.0, foot - Q_FADE, foot)
        .vline_left(Q_W, foot - Q_FADE, foot)
}

/// A tick's block in the tick's picture: its first 6 of 8 texels across, the rest the gap
/// [observed: `hud_tick_mark.dds`, as the HUD's bars draw it (`crate::hud`'s `TICK_BLOCK`)].
const Q_TICK_BLOCK: f32 = 6.0;

/// The meter's first `count` ticks in vector (Sharp), from the meter's top left: the kit's
/// blocks (`crate::vector_menu::Drawing::block`), each [`Q_TICK_BLOCK`] wide and the meter's
/// height, [`Q_TICK`] apart as the picture's, the last cut at the meter's end, square and with
/// the letters' dark glow like the menus' other lines [design: "make the lines
/// end sharply instead of the gradual opacity change", "same dark glow behind all elements"; a
/// test in play showed the game's tick pictures under the sharp letters].
fn quantity_ticks_drawing(count: usize) -> Drawing {
    let (w, h) = (Q_METER.width(), Q_METER.height());
    (0..count).map(|i| i as f32 * Q_TICK).filter(|&x| x < w).fold(Drawing::new(w, h), |d, x| d.block(x, 0.0, (x + Q_TICK_BLOCK).min(w), h))
}

/// How many ticks of the meter show for a part of the stack (a tick partly in shows,
/// cut).
pub fn quantity_ticks(part: f32) -> usize {
    let w = Q_METER.width() * part.clamp(0.0, 1.0);
    (w / Q_TICK).ceil() as usize
}

/// Spawn the prompt under `root` (a node centring its children on the screen). A sheet
/// behind it takes the pointer, so nothing under the prompt does.
/// The settings naming the "How many?" prompt's two buttons (quantity_menu.xml's sOK and
/// sCancel), read through `fnv_game::ui_loading::game_string`: the load order's GMST,
/// else NVForever's own label (`fnv_ui::strings::BUILT_IN`; LEGAL.md) [design, #1183].
pub const QUANTITY_BUTTONS: [&str; 2] = ["sOK", "sCancel"];

/// The prompt's button words from the running game's strings, or NVForever's labels
/// alone without one.
pub fn quantity_words(game: Option<&fnv_game::Game<'_>>) -> [String; 2] {
    QUANTITY_BUTTONS.map(|name| match game {
        Some(g) => fnv_game::ui_loading::game_string(g, name),
        None => fnv_ui::strings::built_in(name).unwrap_or_default().to_owned(),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_quantity(root: &mut ChildSpawnerCommands, q: &Quantity, words: &[String; 2], kit: &mut Kit, data: Option<&GameData>, images: &mut Assets<Image>, bc: bool, glyphs: &crate::pad::PadGlyphs, extra: Option<&str>) {
    spawn_quantity_reusing(root,q,words,(kit,data,images,bc,glyphs,extra),(None,None));
}
/// Marks the full-screen modal backdrop behind the hand-built quantity prompt so
/// touch taps outside the dialog card cancel the prompt cleanly.
#[derive(Component)]
pub(crate) struct QuantityBackdrop;

pub(super) type QuantitySources<'a>=(&'a mut Kit,Option<&'a GameData>,&'a mut Assets<Image>,bool,&'a crate::pad::PadGlyphs,Option<&'a str>);
pub(super) fn spawn_quantity_reusing(root:&mut ChildSpawnerCommands,q:&Quantity,words:&[String;2],
    (kit,data,images,bc,glyphs,extra):QuantitySources,
    (retained,paint):(Option<Entity>,Option<super::PhysicalMeterPaint>)) {
    let mut c = Ctx { kit, data, images, bc, glyphs };
    let bright = amber(255.0);
    let sheet = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    root.spawn((sheet, QuantityBackdrop, FocusPolicy::Block, PointerState::default()));
    let boxed = Node { width: crate::interface::u(Q_BOX.x), height: crate::interface::u(Q_BOX.y), ..default() };
    let sharp = vector_menu::on();
    root.spawn((boxed, FocusPolicy::Block)).with_children(|b| {
        // Original: the dark picture over the whole box, as upstream's. Sharp: the frame's
        // backing baked with its lines (the fill below) in its place.
        if !sharp {
            let shade = Color::srgba(0.0, 0.0, 0.0, SHADE);
            if c.image(b, "interface\\shared\\background\\solid_black.dds", at(0.0, 0.0, Q_BOX.x, Q_BOX.y), shade).is_none() {
                b.spawn((at(0.0, 0.0, Q_BOX.x, Q_BOX.y), BackgroundColor(shade)));
            }
        }
        b.spawn(at(Q_IN.x, Q_IN.y, Q_W, Q_BOTTOM + THICK)).with_children(|p| {
            if sharp {
                // At least as dark as the game's prompt sheet ([`SHADE`]): over a menu, the
                // list behind must not read through the prompt [design: the smoke tour of
                // 2026-12-01, the list behind read through at the Box Background's 70%].
                let shade = vector_menu::shade_at_least(SHADE);
                vector_menu::spawn_shaded(p, &quantity_frame().fill(0.0, 0.0, Q_W, Q_BOTTOM + LINE), 0.0, 0.0, bright, shade, c.images);
            } else {
                for (y, up) in [(0.0, false), (Q_BOTTOM, true)] {
                    c.line(p, 0.0, y, Q_W, THICK, bright);
                    let (name, top) = if up { ("fade_to_top.dds", y - Q_FADE + 1.0) } else { ("fade_to_bottom.dds", y) };
                    for x in [0.0, Q_W - THICK] {
                        if c.image(p, name, at(x, top, THICK, Q_FADE), bright).is_none() {
                            p.spawn((at(x, top, THICK, Q_FADE), BackgroundColor(bright.with_alpha(0.5))));
                        }
                    }
                }
            }
            c.text(p, false, q.label.unwrap_or("How many?"), Q_CENTRE, Q_PROMPT_Y, Align::Centre, bright);
            // The meter: its ground, the ticks as far as the amount, and over them what
            // takes the pointer.
            let (mx, my, mw, mh) = (Q_METER.min.x, Q_METER.min.y, Q_METER.width(), Q_METER.height());
            // Sharp: the ground a plain fill and the ticks the kit's blocks with the letters'
            // dark glow ([`quantity_ticks_drawing`]), not the game's pictures.
            if sharp {
                p.spawn((at(mx, my, mw, mh), BackgroundColor(bright.with_alpha(0.25)), Pickable::IGNORE));
                c.vector(p, &quantity_ticks_drawing(quantity_ticks(q.part())), mx, my, bright);
            } else {
            c.line(p, mx, my, mw, mh, bright.with_alpha(0.25));
            let tick = c.kit.tick.clone();
            for i in 0..quantity_ticks(q.part()) {
                let x = mx + i as f32 * Q_TICK;
                let w = Q_TICK.min(mx + mw - x);
                match &tick {
                    Some(image) => p.spawn((at(x, my, w, mh), ImageNode { rect: Some(Rect::new(0.0, 0.0, w, 20.0)), color: bright, ..ImageNode::new(image.clone()) })),
                    None => p.spawn((at(x, my, (w - 3.0).max(1.0), mh), BackgroundColor(bright))),
                };
            }
            }
            let node=at(mx,my-6.0,mw,mh+12.0);
            let mut paint=paint;
            if let Some(paint)=paint.as_mut(){paint.style=Some(node.clone());}
            if let Some(e)=retained {
                let parent=p.target_entity();
                let mut commands=p.commands();
                let mut leaf=commands.entity(e);
                leaf.insert((node,ChildOf(parent)));
                if let Some(paint)=paint {leaf.insert(paint);}
            } else {
                let mut leaf=p.spawn((AmountMeter,Button,RelativeCursorPosition::default(),node));
                if let Some(paint)=paint {leaf.insert(paint);}
            }
            for (x, name, dir, step) in [(Q_ARROWS[0], "main_arrow_left.dds", Dir::Left, -1), (Q_ARROWS[1], "main_arrow_right.dds", Dir::Right, 1)] {
                let hit_w = 48.0;
                let hit_h = 48.0;
                // Expand away from AmountMeter so the generous 48x48 target never overlaps the meter track.
                let pad_x = hit_w - ARROW.x;
                let (box_x, img_x) = if step < 0 { (x - pad_x, pad_x) } else { (x, 0.0) };
                let dy = (hit_h - ARROW.y) * 0.5;
                p.spawn((at(box_x, my - 5.5 - dy, hit_w, hit_h), Button, CmdButton(Command::AmountStep(step)))).with_children(|btn| {
                    let node = at(img_x, dy, ARROW.x, ARROW.y);
                    if sharp {
                        c.vector(btn, &title_arrow(dir), img_x, dy, bright);
                    } else if c.image(btn, &format!("interface\\main\\{name}"), node.clone(), bright).is_none() {
                        btn.spawn((node, BackgroundColor(bright.with_alpha(0.5))));
                    }
                });
            }
            c.text(p, true, &q.amount.to_string(), Q_CENTRE, Q_AMOUNT_Y, Align::Centre, bright);
            // The player's tweaks: what the amount weighs or costs, under it [design: docs/design/tweaks.md].
            if let Some(line) = extra {
                c.text(p, false, line, Q_CENTRE, Q_EXTRA_Y, Align::Centre, bright);
            }
            let h = (31.0 + BUTTON_PAD)*c.kit.text_size;
            // The prompt's own keys over any menu: A (Enter) and B (Esc) on a controller.
            let any = crate::pad::MenuAt::default();
            let (ok, cancel) = (crate::pad::hint(&[KeyCode::KeyA, KeyCode::Enter], any), crate::pad::hint(&[KeyCode::KeyE, KeyCode::Escape], any));
            for (i,((label,hint,cmd),old_y)) in [(words[0].as_str(),ok,Command::AmountOk),(words[1].as_str(),cancel,Command::AmountCancel)].into_iter().zip(Q_BUTTONS_Y).enumerate() {
                let y=old_y - (2-i) as f32*(h-(31.0+BUTTON_PAD));
                let w = c.text(p, false, label, Q_BUTTONS_RIGHT, y + BUTTON_PAD, Align::Right, bright);
                c.text(p, false, &hint, Q_BUTTONS_RIGHT + HINT_GAP, y + BUTTON_PAD, Align::Left, bright);
                p.spawn((Button, CmdButton(cmd), at(Q_BUTTONS_RIGHT - w - 10.0, y, w + 20.0 + HINT_GAP + 30.0, h)));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_the_caps_figure() {
        // The barter screenshot's "ITEMS" (title font) at 50; the line resumes 20 after
        // the right arrow.
        let (l, t, r, (x, len)) = heading(80.0);
        assert_eq!((l, t, r, x, len), (30.0, 50.0, 140.0, 160.0, 304.0));
        assert_eq!(heading(500.0).3, (580.0, 0.0));
        // The wheel's zone runs from the left arrow to the right arrow's end.
        assert_eq!(title_zone(80.0), (30.0, 140.0 + 17.5 - 30.0));
        // "9492" in the title font is about 70 wide: centred 509 from the menu's left
        // when the player is paid, as the screenshot shows.
        assert_eq!(flow_figure_x(Flow::Sell, 70.0), 20.0 + 449.0 + 20.0 + 32.5 + 7.5);
        assert_eq!(flow_figure_x(Flow::Buy, 90.0), 20.0 + 449.0 + 32.5 - 20.0);
        assert_eq!(flow_figure_x(Flow::Sell, 90.0), 20.0 + 449.0 + 20.0 + 40.0 + 20.0);
    }

    /// A face whose `H` is a picture `ascent` over the line and `height` high.
    fn face_with_h(ascent: f32, height: f32) -> Face {
        let mut font = plain_font(31.0, 12.0);
        font.glyphs[usize::from(b'H')] = fnv_font::Glyph { uv: [0.0, 0.0, 1.0, 1.0], width: 14.0, height, before: 0.0, after: 0.0, ascent };
        Face { font, image: None, vector: None }
    }

    /// [design] "make the equipped item squares smaller": about two thirds of
    /// the three-quarter mark, a whole number of pixels square at every view, its left edge
    /// where it was, its middle on the capitals' middle.
    #[test]
    fn the_mark_is_smaller_and_on_the_capitals_middle() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        // The game's font 2: H's picture 24 over the line and 26 high (2 of glow over its 22
        // of ink); a sharp face's table: H as high as its capitals, 22.
        for px in [1.125, 2.25, 0.75, 0.5625, 1.0] {
            for face in [face_with_h(24.0, 26.0), face_with_h(22.0, 22.0)] {
                let [x, y, w, h] = mark_box(&face, 35.0, 1.0, px);
                assert_eq!(w, h, "square");
                assert!(near(w * px, (w * px).round()), "{px}: {w} units is whole pixels");
                assert!((w - MARK_DRAWN * 2.0 / 3.0).abs() <= 0.5 / px + 1e-3, "{px}: {w}");
                // Across: its left edge where the three-quarter mark's was.
                assert_eq!(x, MARK_AT + (MARK - MARK_DRAWN) / 2.0);
                // Down: its middle on the capitals' middle, 11 over the line.
                assert!(near(y + h / 2.0, 35.0 - 11.0), "{px}: {y} {h}");
            }
        }
        // At 4K with the menus at 50% (1.125 pixels a unit): 14 pixels, the three-quarter mark
        // 21.
        assert!(near(mark_box(&face_with_h(22.0, 22.0), 35.0, 1.0, 1.125)[2] * 1.125, 14.0));
        assert_eq!((MARK_DRAWN * 1.125).round(), 21.0);
        // Larger letters (the readability size) move it with their middle.
        let [_, y, _, h] = mark_box(&face_with_h(22.0, 22.0), 52.5, 1.5, 1.125);
        assert!(near(y + h / 2.0, 52.5 - 16.5));
    }

    /// The sharp face of the menus' body text at `em` (`crate::vector_font::face`).
    fn sharp_body(em: f32) -> Option<Face> {
        let m = crate::vector_font::metrics()?;
        Some(crate::vector_font::face(m, Handle::default(), em, crate::vector_font::REGULAR, 31.0))
    }

    /// [design] "condition does not fit transfer menu": with the sharp
    /// letters the condition meter starts 10 after its title's ink and ends where the file ends
    /// it; where that leaves less than 40, it takes a row of its own under the title.
    #[test]
    fn the_sharp_condition_meter_stands_after_its_title() {
        let condition = crate::pipboy::labels::built_in_label("sInventoryCondition");
        let card_w = TILE.x;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let mut seen = (false, false);
        // The built-in "CND" [observed: o40f_pip.017.items_row0] and the long word a load
        // order's setting may give ("Condition"), so that both places are tried.
        for em in [20.0, 25.0, 31.0] {
            let Some(face) = sharp_body(em) else { return };
            for (condition, scale) in [condition, "Condition"].into_iter().flat_map(|c| [0.5, 1.0, 1.25, 1.5, 2.0].map(|s| (c, s))) {
                let (title, _) = sharp_card_words(&face.font, condition, card_w, "", scale);
                let m = sharp_meter(&face, &title, card_w, scale);
                let (l, r) = crate::chargen::draw::ink_span(&face, &first_line(&face.font, &title));
                // Its right end where the file's (62 in, 72 short of the card) ends.
                assert!(near(m.left + m.width, 62.0 + card_w - 72.0), "{em} {scale}: {m:?}");
                if m.own_row {
                    seen.1 = true;
                    // Under the title, from its ink, as far down its row as on the title's.
                    assert!(near(m.left, CARD_TEXT_X + l * scale) && near(m.top, TILE.y + 15.0), "{em} {scale}: {m:?}");
                    assert!(card_w - METER_RIGHT - (CARD_TEXT_X + r * scale + METER_GAP) < METER_LEAST, "{em} {scale}");
                } else {
                    seen.0 = true;
                    // On the title's line, 10 after its ink, at least 40 long.
                    assert!(near(m.left, CARD_TEXT_X + r * scale + METER_GAP) && near(m.top, 15.0), "{em} {scale}: {m:?}");
                    assert!(m.width >= METER_LEAST, "{em} {scale}: {m:?}");
                }
            }
            for condition in [condition, "Condition"] {
                let (title, _) = sharp_card_words(&face.font, condition, card_w, "", 1.0);
                assert_eq!(title, condition, "{em}: the title whole");
            }
            // The built-in word is short enough to keep the meter on its line at every size.
            for scale in [0.5, 1.0, 1.25, 1.5, 2.0] {
                let (title, _) = sharp_card_words(&face.font, condition, card_w, "", scale);
                assert!(!sharp_meter(&face, &title, card_w, scale).own_row, "{em} {scale}: {condition}");
            }
        }
        assert_eq!(seen, (true, true), "both places tried");
        // The menus' body font (monofonto_large, its capitals 24 over the line [observed:
        // docs/spec-notes/fonts.md]) is sharp at em 25 (`crate::vector_font::sharp_size`): at the
        // letters' own size "Condition" is 94.8 wide and the meter runs from 109.8 to the file's
        // end, 56.9 long, on its line; the file's 62 stood after "Condi".
        let Some(face) = sharp_body(25.0) else { return };
        let condition = "Condition";
        let m = sharp_meter(&face, condition, card_w, 1.0);
        assert!(!m.own_row && (m.left - 109.76).abs() < 0.05 && (m.width - 56.90).abs() < 0.05, "{m:?}");
        assert!((face.font.width("Condi") + CARD_TEXT_X - 62.0).abs() < 0.1);
        // At the readability sizes from 1.25 it takes its own row.
        assert!(sharp_meter(&face, condition, card_w, 1.25).own_row);
    }

    /// The other cards with the sharp letters: no title runs into its value or out of its card,
    /// at the letters' own size and the readability sizes; at their own size the usual cards
    /// stand as upstream's measures put them.
    #[test]
    fn the_sharp_cards_words_fit_their_cards() {
        use crate::pipboy::labels::built_in_label;
        let Some(face) = sharp_body(25.0) else { return };
        let f = &face.font;
        let one = TILE.x;
        let cards = [
            (built_in_label("sInventoryDamagePerSecond"), one, "37"),
            (built_in_label("sInventoryDamage"), one, "16"),
            (built_in_label("sInventoryStrReq"), one, "10"),
            (built_in_label("sInventoryValue"), one, "12345"),
            ("Weight", one, "1.50"),
            ("Electron Charge Pack, Overcharged (1000/1000)", 2.0 * one + 10.0, ""),
            ("9mm (13/32)", 2.0 * one + 10.0, ""),
            (built_in_label("sInventoryEffects"), 3.0 * one + 20.0, "HP +5, Rads -3, FOD +41, STR -1, Damage resist +10, Weapon wear x0.50"),
        ];
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (title, w, value) in cards {
                let (t, lines) = sharp_card_words(f, title, w, value, scale);
                // The title within the card, its end a line's width clear of the value's first
                // line (less the comma a broken line ends with).
                let title_end = CARD_TEXT_X + f.width(&t) * scale;
                assert!(title_end <= w - CARD_VALUE_IN + 1e-3, "{scale} {title}: {t}");
                if let Some(first) = lines.first() {
                    let value_start = w - CARD_VALUE_IN - f.width(first) * scale;
                    assert!(value_start - title_end >= LINE - f.width(",") * scale - 1e-3, "{scale} {title}: {t} / {first}");
                }
                // A title left whole: the value's lines as upstream's at the letters' own size.
                if scale == 1.0 && t == title {
                    assert_eq!(lines, crate::pipboy::frame::card_value_lines(f, title, w, value), "{title}: as upstream's");
                }
            }
        }
        // At the letters' own size the usual cards keep their titles whole: "Strength Req."
        // beside a 10 too (133.4 + 3.6 + 24.7 of the 161.7 between the title's start and the
        // value's end).
        for (title, w, value) in cards.iter().take(5).chain(cards.iter().skip(6)) {
            assert_eq!(sharp_card_words(f, title, *w, value, 1.0).0, *title);
        }
        // The long ammunition name is cut in its card.
        let (cut, _) = sharp_card_words(f, cards[5].0, cards[5].1, "", 1.0);
        assert!(cut.ends_with("...") && cut.len() < cards[5].0.len(), "{cut}");
    }

    /// The prompt's meter with the sharp letters: its ticks the kit's blocks, as many and as far
    /// apart as the picture's, within the meter.
    #[test]
    fn the_sharp_quantity_ticks_are_blocks_in_the_meter() {
        assert!(quantity_ticks_drawing(0).parts.is_empty());
        let full = quantity_ticks(1.0);
        let r = rects(&quantity_ticks_drawing(full));
        assert_eq!(r.len(), full);
        for (i, q) in r.iter().enumerate() {
            assert_eq!(q[0], i as f32 * Q_TICK, "{i}");
            assert_eq!((q[1], q[3]), (0.0, Q_METER.height()));
            assert!(q[2] - q[0] <= Q_TICK_BLOCK && q[2] <= Q_METER.width(), "{q:?}");
        }
        assert_eq!(rects(&quantity_ticks_drawing(quantity_ticks(0.5))).len(), 25);
    }

    /// With the sharp letters a heading's arrows and title stand
    /// centred on the top line, the title's ink as far from each arrow, and the line cut as far
    /// before the left arrow as after the right one; in the game's font's measures and a sharp
    /// face's alike, at the readability size too.
    #[test]
    fn a_sharp_headings_arrows_and_title_are_centred_on_the_line_with_even_gaps() {
        use vector_menu::{ARROW_GAP, LINE_GAP};
        let face = |vector: Option<f32>| {
            let mut f = face_with_h(24.0, 26.0);
            let h = &mut f.font.glyphs[usize::from(b'H')];
            (h.before, h.after) = (2.0, 4.0);
            f.vector = vector.map(|shift| crate::interface::VectorFace { font: Handle::default(), em: 31.0, weight: 400, base: 24.0, caps: false, shift });
            f
        };
        for (f, scale) in [(face(None), 1.0), (face(None), 1.5), (face(Some(3.0)), 1.0), (face(Some(3.0)), 1.25)] {
            let h = sharp_heading(&f, "HHH", scale);
            let (l, r) = crate::chargen::draw::ink_span(&f, &first_line(&f.font, "HHH"));
            let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
            assert_eq!(h.left, ARROW_X, "the left arrow stays");
            assert!(near(h.text_x + l * scale - (h.left + ARROW.x), ARROW_GAP), "{h:?}");
            assert!(near(h.right - (h.text_x + r * scale), ARROW_GAP), "{h:?}");
            // The line's cut: LINE_GAP before the left arrow (the frame's first line) and after
            // the right one, the rest of the line to the half's end.
            let frame = rects(&half_frame(h.line.0, h.line.1));
            assert!(near(h.left - frame[0][2], LINE_GAP) && near(h.line.0 - (h.right + ARROW.x), LINE_GAP), "{h:?}");
            assert!(near(frame[2][0], h.line.0) && near(frame[2][2], HALF_W), "{frame:?}");
            // The arrows' middle and the capitals' middle on the line's middle.
            assert!(near(h.arrow_top + ARROW.y / 2.0, LINE / 2.0), "{h:?}");
            let mid = crate::chargen::draw::cap_mid(&f, h.text_top + TITLE_BASE * scale, scale);
            assert!(near(mid, LINE / 2.0), "{mid}");
        }
    }

    /// With the sharp letters the weight's card reads "Weight", as
    /// the value's beside it; other cards' titles stay.
    #[test]
    fn the_sharp_weight_card_has_one_capital() {
        use crate::pipboy::labels::built_in_label;
        assert_eq!(first_capital("WEIGHT"), "Weight");
        assert_eq!(first_capital(""), "");
        let weight = built_in_label("sInventoryWeightUpper");
        assert_eq!(sharp_card_title(weight), first_capital(weight));
        for other in [built_in_label("sInventoryValue"), built_in_label("sInventoryDamagePerSecond"), "DAM"] {
            assert_eq!(sharp_card_title(other), other);
        }
    }

    /// Issue #1827: with a controller each list names the trigger that picks it, as the
    /// files' title buttons; with the keyboard none, as the original.
    #[test]
    fn the_lists_name_the_trigger_that_picks_them() {
        use crate::pad::Labels;
        use fnv_sim::FormId;
        for mode in [Mode::Container(FormId(0x105658)), Mode::Barter(FormId(0x104C0C))] {
            assert_eq!(pick_hint(mode, Side::Player, Labels::Xbox).as_deref(), Some("LT)"));
            assert_eq!(pick_hint(mode, Side::Container, Labels::Xbox).as_deref(), Some("RT)"));
            assert_eq!(pick_hint(mode, Side::Player, Labels::PlayStation).as_deref(), Some("L2)"));
            assert_eq!(pick_hint(mode, Side::Player, Labels::Keys), None);
        }
        assert_eq!(pick_hint(Mode::Inventory, Side::Player, Labels::Xbox), None);
    }

    /// #7358: a teammate's half shows its load against its Carry Weight, worded as the
    /// player's figure; any other container's half shows none.
    #[test]
    fn a_teammates_half_shows_its_load_and_capacity() {
        use fnv_sim::FormId;
        let mut m = MenuModel::test_empty(Mode::Container(FormId(0x1732D1)));
        m.lists[Side::Container as usize].weight = 95.25;
        assert_eq!(half_figure(&m, Side::Container), None);
        m.teammate_capacity = Some(200.0);
        assert_eq!(half_figure(&m, Side::Container), Some(format!("{}  95/200", weight_word())));
        let mut b = MenuModel::test_empty(Mode::Barter(FormId(0x1732D1)));
        b.teammate_capacity = Some(200.0);
        assert!(half_figure(&b, Side::Container).is_none_or(|f| !f.starts_with(weight_word())));
    }

    /// Issue #8948: with a controller "LT)" stands under the player's list at the left end of
    /// its half and "RT)" under the container's at the right end of its half, in the files'
    /// squares, and their ink is clear of the footer line (and its corners), below the list's
    /// bottom, at every letter size and in the original's drawing and Sharp's alike.
    #[test]
    fn the_trigger_hints_stand_clear_of_the_footer_lines() {
        // A face with the game's font's shapes: capitals 24 over the line and 26 high (their
        // glow), ")" 26 over and 8 under.
        let mut f = face_with_h(24.0, 26.0);
        for b in *b"LTR2" {
            f.font.glyphs[usize::from(b)] = f.font.glyphs[usize::from(b'H')];
        }
        f.font.glyphs[usize::from(b')')] = fnv_font::Glyph { uv: [0.0, 0.0, 1.0, 1.0], width: 8.0, height: 34.0, before: 0.0, after: 0.0, ascent: 26.0 };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (side, hint) in [(Side::Player, "LT)"), (Side::Container, "RT)"), (Side::Player, "L2)")] {
                let (x, base) = pick_hint_place(&f, hint, side, scale);
                let w = crate::pad::hint_width_font(&f.font, hint, &crate::pad::PadGlyphs::default()) * scale;
                let (left, right) = (x - w / 2.0, x + w / 2.0);
                // Across: in its own end of the half, inside the file's square, clear of the
                // footer's corners at the half's ends.
                let square = if side == Side::Player { PICK_HINT_ITEMS_X } else { PICK_HINT_CONTAINER_X };
                assert!(left >= square && right <= square + PICK_HINT, "{scale} {hint}: {left}..{right}");
                assert!(left > LINE.max(THICK) && right < HALF_W - LINE.max(THICK), "{scale} {hint}");
                if side == Side::Player {
                    assert!(right < HALF_W / 2.0, "LT at the left end of the player's half");
                } else {
                    assert!(left > HALF_W / 2.0, "RT at the right end of the container's half");
                }
                // Down: the ink, the ")" tail too, above the footer line, Sharp's (LINE thick)
                // and the original's (THICK) both start at FOOTER_Y.
                let (over, under) = hint_ink(&f, hint);
                let (top, bottom) = (base - over * scale, base + under * scale);
                assert!(bottom <= FOOTER_Y - PICK_HINT_GAP + 1e-3, "{scale} {hint}: ink to {bottom}");
                // At the usual sizes it is under the list too, centred in the room.
                if scale <= 1.25 {
                    assert!(top >= LIST_Y + LIST_H + PICK_HINT_GAP, "{scale} {hint}: ink from {top}");
                    assert!(((top + bottom) / 2.0 - (LIST_Y + LIST_H + FOOTER_Y) / 2.0).abs() < 1e-3);
                }
            }
        }
    }

    #[test]
    fn the_quantity_meter_fills_by_the_amount() {
        // 391 long, ticks 8 apart: a full stack shows 49 ticks (the last cut), half 25.
        assert_eq!(quantity_ticks(1.0), 49);
        assert_eq!(quantity_ticks(0.5), 25);
        assert_eq!(quantity_ticks(0.0), 0);
        assert_eq!(quantity_ticks(2.0), 49);
    }

    #[test]
    fn two_line_names_make_taller_rows() {
        assert_eq!((row_height(1), row_height(2)), (51.0, 86.0));
        // Seven rows of one line fit; two-line rows above the selection push the first
        // drawn row down until the selection fits.
        assert_eq!(first_shown(&[51.0; 10], 0, 6), 0);
        // A list that emptied under its selection (#9597), or is shorter than it.
        assert_eq!((first_shown(&[], 0, 6), first_shown(&[], 3, 0)), (0, 0));
        assert_eq!(first_shown(&[51.0; 2], 0, 6), 0);
        let mut h = vec![51.0; 10];
        h[1] = 86.0;
        h[2] = 86.0;
        assert_eq!(first_shown(&h, 0, 6), 2);
        assert_eq!(first_shown(&h, 0, 2), 0);
    }

    #[test]
    fn the_rows_marker_runs_the_track_by_first_row() {
        assert_eq!(rows_marker(7, 0, 7, 300.0), None);
        let (top, h) = rows_marker(17, 0, 7, 300.0).unwrap();
        assert_eq!((top, h), (0.0, 32.0), "11 positions in 300: the marker's least height");
        let (end, _) = rows_marker(17, 10, 7, 300.0).unwrap();
        assert!((end - (300.0 - h)).abs() < 1e-3);
        // A first row past the end draws as the end.
        assert_eq!(rows_marker(17, 40, 7, 300.0).unwrap().0, end);
    }

    /// The rectangles of a drawing's parts (min x, min y, max x, max y).
    fn rects(d: &Drawing) -> Vec<[f32; 4]> {
        d.parts.iter().filter_map(|p| match &p.form {
            crate::vector_hud::Form::Rect(r) => Some([r.min.x, r.min.y, r.max.x, r.max.y]),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_halfs_frame_is_one_drawing_with_joined_corners() {
        let (_, _, _, (line_x, line_len)) = heading(80.0);
        let d = half_frame(line_x, line_len);
        let r = rects(&d);
        assert_eq!(r.len(), 7, "two heading lines, two stubs down, the footer and its two stubs");
        // Top left: the 25 before the title and the stub down start on the same corner.
        assert_eq!(r[0], [0.0, 0.0, 25.0, LINE]);
        assert_eq!(r[1], [0.0, 0.0, LINE, STUB]);
        // Top right: the line after the title ends on the stub's right edge, both at the top.
        assert_eq!(r[2], [line_x, 0.0, HALF_W, LINE]);
        assert_eq!(r[3], [HALF_W - LINE, 0.0, HALF_W, STUB]);
        // The footer: its line under FOOTER_Y as the picture's, the stubs up ending on its
        // bottom edge at both of its ends.
        let foot = FOOTER_Y + LINE;
        assert_eq!(r[4], [0.0, FOOTER_Y, HALF_W, foot]);
        assert_eq!(r[5], [0.0, foot - STUB, LINE, foot]);
        assert_eq!(r[6], [HALF_W - LINE, foot - STUB, HALF_W, foot]);
        assert_eq!(d.size, Vec2::new(HALF_W, foot));
        // A title too wide for the line after it: no line, the stub still there.
        assert_eq!(rects(&half_frame(580.0, 0.0)).len(), 6);
    }

    #[test]
    fn the_backings_cover_the_frames_and_meet() {
        for sharp in [false, true] {
            let thick = if sharp { LINE } else { THICK };
            let [l, r, bottom] = backings(sharp);
            assert_eq!((l.0, l.1, l.2), (LEFT_X, TOP, HALF_W));
            assert_eq!((r.0, r.2, r.3), (RIGHT_X, HALF_W, l.3));
            // From the heading line to under the footer line.
            assert_eq!(l.1 + l.3, TOP + FOOTER_Y + thick);
            // The bottom area starts where the halves end and ends under the bracket's line,
            // as wide as the bracket.
            assert_eq!((bottom.0, bottom.1, bottom.2), (LEFT_X, l.1 + l.3, MAIN.x));
            assert_eq!(bottom.1 + bottom.3, BRACKET_Y + thick);
        }
        // The bracket drawn STUB less LINE above BRACKET_Y has its line's top on BRACKET_Y.
        let b = rects(&bottom_bracket(STUB));
        assert_eq!(b[0], [0.0, STUB - LINE, MAIN.x, STUB]);
        assert_eq!((b[1][1], b[1][3], b[2][2]), (0.0, STUB, MAIN.x));
    }

    #[test]
    fn the_caps_arrows_are_mirrors_and_their_shaft_meets_the_head() {
        let shape = |d: &Drawing| crate::vector_hud::Shape { glow: false, ..crate::vector_hud::Shape::new(d.size, d.parts.clone()) };
        let (sell, buy) = (caps_arrow(Flow::Sell), caps_arrow(Flow::Buy));
        let (ms, mb) = (crate::vector_hud::ink(&shape(&sell), 2.0), crate::vector_hud::ink(&shape(&buy), 2.0));
        for y in 0..ms.height {
            for x in 0..ms.width {
                assert!((ms.at(x, y) - mb.at(ms.width - 1 - x, y)).abs() < 0.2, "{x} {y}");
            }
        }
        // Pointing left: the shaft's lines start on the head's back and the back's lines
        // reach into them.
        let r = rects(&sell);
        let t = 2.0 * LINE;
        assert!(r.iter().all(|q| q[0] == CAPS_BACK - t), "{r:?}");
        assert_eq!((r[0][3], r[2][1]), (CAPS_TIP_Y - CAPS_SHAFT + t, CAPS_TIP_Y - CAPS_SHAFT));
        assert_eq!((r[1][1], r[3][3]), (CAPS_TIP_Y + CAPS_SHAFT - t, CAPS_TIP_Y + CAPS_SHAFT));
        // Pointing right: the tip at the far side.
        assert!(rects(&buy).iter().all(|q| q[2] == CAPS_W - (CAPS_BACK - t)));
    }

    #[test]
    fn the_marks_and_card_corner() {
        assert_eq!(rects(&mark_drawing(18.75, 18.75, true)), vec![[0.0, 0.0, 18.75, 18.75]]);
        assert_eq!(rects(&mark_drawing(18.75, 18.75, false)).len(), 4);
        let c = rects(&card_corner(176.0));
        assert_eq!(c, vec![[0.0, 0.0, 176.0, LINE], [176.0 - LINE, 0.0, 176.0, STUB]]);
        let q = rects(&quantity_frame());
        assert_eq!(q[3], [0.0, Q_BOTTOM, Q_W, Q_BOTTOM + LINE]);
        assert_eq!(q[5][2], Q_W);
    }

    #[test]
    fn the_scroll_marker() {
        let track = LIST_H - 2.0 * BAR_ARROW;
        // Seven rows fit (14 half-rows of 26 in 365).
        assert_eq!(marker(7, 0, track), None);
        let (y, h) = marker(20, 0, track).unwrap();
        assert_eq!(y, 0.0);
        assert!(h >= 32.0);
        // Further down, further down the track, never past its end.
        let (mid, _) = marker(20, 6, track).unwrap();
        let (end, _) = marker(20, 13, track).unwrap();
        assert!(0.0 < mid && mid < end && end + h <= track + 1e-3);
    }
}
