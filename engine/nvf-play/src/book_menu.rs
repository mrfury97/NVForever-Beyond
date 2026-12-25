//! Standalone `BookMenu` (`menus::BOOK`, 1026) viewer opened by `ShowBookMenu`
//! [documented: GECK wiki `MenuMode` (`1026` = `BookMenu`), `ShowBookMenu`].
//!
//! [design: Displays a `BOOK` record's title (`FULL`) and `DESC` text (with basic Gamebryo
//! book HTML/markup tags stripped legibly) across a paginated two-page book spread (or single
//! scroll view). Uses `interface\misc\book_background01.dds` (or `blueprint.dds` for
//! scrolls) when present in the active data files, and falls back to a crisp dark amber
//! NVForever panel on stock installs without restored book textures.]
//!
//! - **Keys & mouse** [design]:
//!   - `ArrowRight` / `KeyD` / `PageDown` / wheel down / Next button: next spread
//!   - `ArrowLeft` / `KeyA` / `PageUp` / wheel up / Prev button: previous spread
//!   - `KeyE` / Take button (when `can_take` is true on a placed world reference):
//!     transfers the book to the player's inventory without re-triggering `OnActivate`
//!     and closes `BookMenu`
//!   - `Escape` / `Tab` / Close button: closes `BookMenu` via `ScriptState::answer`

use crate::chargen::draw::{Align, Ctx, Kit, Which, BODY_BASE, BODY_H, LINE_PITCH, THICK};
use crate::interface::{amber, at, set_line, u};
use crate::script::ScriptState;
use crate::ui_pointer::{Button, PointerState};
use crate::PlaySet;
use bevy::image::CompressedImageFormatSupport;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use fnv_game::game::{menus, OpenBook};
use nvf_assets::GameData;
use std::sync::Arc;

/// Canonical open-book parchment texture path [documented: `menus\book_menu.xml`, `book_background`].
const BOOK_BG: &str = "interface\\misc\\book_background01.dds";
/// Canonical scroll blueprint texture path [documented: `menus\book_menu.xml`, `book_background_scroll`].
const SCROLL_BG: &str = "interface\\misc\\blueprint.dds";

/// Native open-book background dimensions [documented: `menus\book_menu.xml`, `book_background` width and height].
const BOOK_NATIVE_W: f32 = 1152.0;
const BOOK_NATIVE_H: f32 = 856.0;
/// Standalone viewer layout metrics and scaling [design].
const SCROLL_NATIVE_W: f32 = 880.0;
const SCROLL_NATIVE_H: f32 = 840.0;
const BOOK_SCALE: f32 = 0.90;

const PAGE_TOP: f32 = 54.0 * BOOK_SCALE;
const PAGE_HEIGHT: f32 = 640.0 * BOOK_SCALE;
const LEFT_PAGE_X: f32 = 68.0 * BOOK_SCALE;
const RIGHT_PAGE_X: f32 = 614.0 * BOOK_SCALE;
const PAGE_WIDTH: f32 = 470.0 * BOOK_SCALE;
const FOOTER_Y: f32 = 762.0 * BOOK_SCALE;
const BUTTON_H: f32 = 42.0 * BOOK_SCALE;
const BUTTON_PAD_X: f32 = 16.0;
const TITLE_BLOCK_H: f32 = 56.0;

/// Interactive buttons inside `BookMenu`.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookButton {
    Take,
    Previous,
    Next,
    Close,
}

/// Commands accepted by [`BookView::apply`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookCommand {
    Next,
    Previous,
    Take,
    Close,
}

/// Live UI state for `BookMenu`.
#[derive(Resource, Default)]
pub struct BookView {
    /// Zero-based index of the leftmost visible page (`0, 2, 4, ...` for books; `0, 1, 2, ...` for scrolls).
    pub page: usize,
    /// Total paginated pages of the current book (at least 1 when open).
    pub total_pages: usize,
    /// Step per page turn (`2` for two-page books, `1` for scrolls).
    pub page_step: usize,
    /// Currently hovered button.
    pub hover: Option<BookButton>,
    /// Monotonic serial of the book currently tracked by this view (`OpenBook::serial`).
    pub active_serial: Option<u64>,
    /// True when `BookMenu` owned input at the start of the Scripts phase.
    pub(crate) owns_input: bool,
    /// Key consumed by `BookMenu` this frame (`Escape`, `Tab`, or `KeyE`), cleared from
    /// `ButtonInput<KeyCode>` by [`consume_keys`] immediately after [`keys`] so downstream
    /// systems in the same frame cannot act on it.
    pub(crate) consumed_key: Option<KeyCode>,
    /// Last `(BookMenu root tile, book serial, page)` written to `ui_tree` by [`sync_book_tiles`].
    synced_tiles: Option<(fnv_ui::TileId, u64, usize)>,
    kit: Option<Kit>,
}

impl BookView {
    /// Step size for turning pages (`2` for books, `1` for scrolls).
    fn step(&self) -> usize {
        self.page_step.max(1)
    }

    /// Maximum valid leftmost page index for `total_pages` with `step`.
    pub fn max_page_for(total_pages: usize, step: usize) -> usize {
        let step = step.max(1);
        if total_pages <= step {
            0
        } else {
            ((total_pages - 1) / step) * step
        }
    }

    /// Apply a navigation or action command. Returns `Some(BookCommand::Take | BookCommand::Close)`
    /// when the caller should transfer/close the menu.
    pub fn apply(&mut self, command: BookCommand) -> Option<BookCommand> {
        let step = self.step();
        let max_page = Self::max_page_for(self.total_pages.max(1), step);
        self.page = self.page.min(max_page);
        match command {
            BookCommand::Next => {
                let next = (self.page + step).min(max_page);
                if next != self.page {
                    self.page = next;
                }
                None
            }
            BookCommand::Previous => {
                let prev = self.page.saturating_sub(step);
                if prev != self.page {
                    self.page = prev;
                }
                None
            }
            BookCommand::Take | BookCommand::Close => Some(command),
        }
    }

    /// Whether turning to a previous page is possible.
    pub fn can_prev(&self) -> bool {
        self.page > 0
    }

    /// Whether turning to a next page is possible.
    pub fn can_next(&self) -> bool {
        self.page + self.step() < self.total_pages
    }
}

/// Convert raw Gamebryo `BOOK` `DESC` text into legible plain text:
/// - normalizes CRLF / CR line endings to LF,
/// - converts `<br>` / `<br/>` to single line breaks and `<p>` / `</p>` to paragraph breaks,
/// - converts `<div>` / `</div>` to line breaks without dropping content,
/// - strips formatting/image tags (`<font ...>`, `</font>`, `<img ...>`, `<b>`, `<i>`, `<center>`, etc.),
/// - decodes common HTML entities (`&nbsp;`, `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#39;`),
/// - collapses runs of more than two consecutive newlines while preserving intentional line breaks.
pub fn parse_book_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut stripped = String::with_capacity(normalized.len());
    let mut rest = normalized.as_str();
    while let Some(open) = rest.find('<') {
        stripped.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('>') else {
            stripped.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let raw_tag = after_open[..close].trim();
        let is_closing = raw_tag.starts_with('/');
        let name = raw_tag
            .trim_start_matches('/')
            .trim_end_matches('/')
            .split(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let recognized = matches!(
            name.as_str(),
            "br" | "p" | "div" | "font" | "img" | "b" | "i" | "u" | "center" | "span" | "hr"
                | "h1" | "h2" | "h3" | "h4" | "strong" | "em" | "small" | "big" | "blockquote"
        );
        if recognized {
            match name.as_str() {
                "br" => stripped.push('\n'),
                "p" | "hr" => {
                    if !stripped.ends_with("\n\n") {
                        if stripped.ends_with('\n') {
                            stripped.push('\n');
                        } else if !stripped.is_empty() {
                            stripped.push_str("\n\n");
                        }
                    }
                }
                "div" | "center" | "h1" | "h2" | "h3" | "h4" | "blockquote" => {
                    if !stripped.is_empty() && !stripped.ends_with('\n') {
                        stripped.push('\n');
                    }
                    if is_closing && !stripped.ends_with("\n\n") && !stripped.is_empty() {
                        stripped.push('\n');
                    }
                }
                _ => {}
            }
        } else {
            // Preserve literal `<...>` text that is not an HTML/Gamebryo tag.
            stripped.push('<');
            stripped.push_str(&after_open[..close]);
            stripped.push('>');
        }
        rest = &after_open[close + 1..];
    }
    stripped.push_str(rest);

    let decoded = decode_entities(&stripped);

    let mut out = Vec::new();
    let mut blank_run = 0usize;
    for raw_line in decoded.split('\n') {
        let line = raw_line.trim_end();
        if line.trim().is_empty() {
            if !out.is_empty() && blank_run == 0 {
                out.push(String::new());
                blank_run = 1;
            }
        } else {
            out.push(line.to_string());
            blank_run = 0;
        }
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// Decode standard XML/HTML character entities in a single left-to-right pass so
/// double-encoded text such as `&amp;lt;` decodes to `&lt;` rather than `<`.
fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let mut decoded = false;
        if let Some(semi) = after.find(';') {
            if semi <= 12 {
                let name = &after[..semi];
                let replacement = match name {
                    "nbsp" => Some(' '),
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if name.starts_with('#') => parse_numeric_entity(&name[1..]),
                    _ => None,
                };
                if let Some(ch) = replacement {
                    out.push(ch);
                    rest = &after[semi + 1..];
                    decoded = true;
                }
            }
        }
        if !decoded {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn parse_numeric_entity(spec: &str) -> Option<char> {
    let code = if let Some(hex) = spec.strip_prefix('x').or_else(|| spec.strip_prefix('X')) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        spec.parse::<u32>().ok()?
    };
    if code == 0 {
        return None;
    }
    char::from_u32(code)
}

/// Paginate wrapped lines into pages. Page 0 holds up to `first_page_cap` lines (leaving
/// space for the title header), and subsequent pages hold up to `other_page_cap` lines.
/// Leading blank lines at the top of a new page are dropped. Always returns at least 1 page.
pub fn paginate_lines<T: Clone>(
    lines: &[T],
    is_blank: impl Fn(&T) -> bool,
    first_page_cap: usize,
    other_page_cap: usize,
) -> Vec<Vec<T>> {
    let first_cap = first_page_cap.max(1);
    let other_cap = other_page_cap.max(1);
    let mut pages: Vec<Vec<T>> = Vec::new();
    let mut current: Vec<T> = Vec::new();
    let mut cap = first_cap;

    for line in lines {
        if current.is_empty() && is_blank(line) {
            continue;
        }
        current.push(line.clone());
        if current.len() >= cap {
            pages.push(std::mem::take(&mut current));
            cap = other_cap;
        }
    }
    if !current.is_empty() || pages.is_empty() {
        pages.push(current);
    }
    pages
}

#[derive(Component)]
struct BookMenuRoot;

#[derive(Default, PartialEq)]
struct Shown {
    serial: Option<u64>,
    page: usize,
    hover: Option<BookButton>,
    screen: (i32, i32),
}

pub struct BookMenuPlugin;

impl Plugin for BookMenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BookView>()
            .add_systems(Update, draw.in_set(PlaySet::Ui));
    }
}

/// Sync open-book traits onto `BookMenu`'s tile tree when `menus\book_menu.xml` is loaded
/// so NVSE UI getters observe live book state.
///
/// Trait names and roles [documented: `menus\book_menu.xml`]:
/// - `BookMenu/user0`: boolean distinguishing book layout (`1`) from scroll layout (`0`)
/// - `BookMenu/user2`: raw body text of the open book or scroll
/// - `BookMenu/user3`: boolean indicating whether the book can be taken
/// - `BookMenu/book_background/_pagenum`: zero-based page index of the left page
///
/// (`BookMenu/user8` holds the page-turn click sound referenced in `docs/spec-notes/audio.md`
/// and is left as authored.)
/// [design: NVForever updates `user0`/`user2`/`user3` only when a book opens or the
/// `BookMenu` tile root is rebuilt, and updates `_pagenum` only on open or page turn,
/// avoiding per-frame string clones.]
fn sync_book_tiles(
    game: &mut fnv_game::Game<'_>,
    open: &OpenBook,
    page: usize,
    synced: &mut Option<(fnv_ui::TileId, u64, usize)>,
) {
    let Some(root) = game.ui_tree.menu("BookMenu") else {
        *synced = None;
        return;
    };
    if *synced == Some((root, open.serial, page)) {
        return;
    }
    let book_or_root_changed = synced.is_none_or(|(r, s, _)| r != root || s != open.serial);
    if book_or_root_changed {
        let on = |b: bool| fnv_ui::Value::Num(f64::from(u8::from(b)));
        game.ui_tree.set_trait(root, "user0", on(!open.is_scroll));
        game.ui_tree.set_trait_str(root, "user2", &open.text);
        game.ui_tree.set_trait(root, "user3", on(open.can_take));
    }
    if let Some(bg) = game.ui_tree.find_tile("BookMenu/book_background") {
        game.ui_tree.set_trait(bg, "_pagenum", fnv_ui::Value::Num(page as f64));
    }
    *synced = Some((root, open.serial, page));
}

/// Clear `just_pressed` on any key consumed by [`keys`] (`Escape`, `Tab`, or `KeyE`) so no
/// downstream system in the same frame (world activation, Pip-Boy, or underlying menus)
/// observes the closing/taking keypress.
pub fn consume_keys(view: Option<ResMut<BookView>>, mut keys: ResMut<ButtonInput<KeyCode>>) {
    if let Some(key) = view.and_then(|mut v| v.consumed_key.take()) {
        keys.clear_just_pressed(key);
    }
}

/// Keyboard, mouse wheel, and button input for `BookMenu` (`menus::BOOK`, 1026).
/// Runs in `PlaySet::Scripts` before `run_scripts` alongside `tutorial_menu::keys`.
pub fn keys(
    keys: crate::pad::ActionButtons<KeyCode>,
    mut wheel: MessageReader<MouseWheel>,
    clicks: Query<(&PointerState, &BookButton), Changed<PointerState>>,
    view: Option<ResMut<BookView>>,
    mut script: ResMut<ScriptState>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    (menu_hold, keys_taken): (
        Option<ResMut<crate::flashlight::MenuKeyHold>>,
        Option<ResMut<crate::pipboy::KeysTaken>>,
    ),
) {
    let Some(mut view) = view else {
        wheel.clear();
        return;
    };
    view.consumed_key = None;
    let keys = keys.snapshot();
    let is_top = script
        .rt
        .as_ref()
        .is_some_and(|rt| rt.game.top_menu() == Some(menus::BOOK));
    view.owns_input = is_top;
    let active: Option<Arc<OpenBook>> = script
        .rt
        .as_ref()
        .filter(|rt| rt.game.menu == Some(menus::BOOK))
        .and_then(|rt| rt.game.open_book.as_ref().map(Arc::clone));
    let Some(open) = active else {
        wheel.clear();
        if view.active_serial.is_some()
            || view.page != 0
            || view.hover.is_some()
            || view.synced_tiles.is_some()
        {
            view.active_serial = None;
            view.page = 0;
            view.total_pages = 0;
            view.hover = None;
            view.synced_tiles = None;
        }
        // Defensive recovery [design]: if a legacy save or external state ever left
        // `menu == Some(menus::BOOK)` without `open_book`, close it cleanly so input is
        // never stranded.
        if is_top {
            let close_key = if keys.just_pressed(KeyCode::Escape) {
                Some(KeyCode::Escape)
            } else if keys.just_pressed(KeyCode::Tab) {
                Some(KeyCode::Tab)
            } else {
                None
            };
            view.consumed_key = close_key;
            if script.answer(None, "empty") {
                info!("book menu: closed stale BookMenu without open_book");
            }
        }
        return;
    };

    if view.active_serial != Some(open.serial) {
        view.active_serial = Some(open.serial);
        view.page = 0;
        view.page_step = if open.is_scroll { 1 } else { 2 };
        view.hover = None;
        view.synced_tiles = None;
    }

    if !is_top {
        wheel.clear();
        return;
    }

    // Hold Pip-Boy keys and cancel any MenuMode (Tab) hold for this entire frame so neither
    // Tab-close nor KeyE-Take can leak to the Pip-Boy, flashlight, or underlying menus.
    if let Some(mut hold) = menu_hold {
        hold.consume();
    }
    if let Some(mut taken) = keys_taken {
        taken.hold_for_message();
    }

    let mut hover = None;
    let mut clicked = None;
    for (state, button) in &clicks {
        match state {
            PointerState::Pressed => clicked = Some(*button),
            PointerState::Hovered => hover = Some(Some(*button)),
            PointerState::None if view.hover == Some(*button) => hover = hover.or(Some(None)),
            PointerState::None => {}
        }
    }
    if let Some(h) = hover.filter(|h| *h != view.hover) {
        view.hover = h;
    }

    use KeyCode::*;
    let mut wheel_step = 0i32;
    for w in wheel.read() {
        let dir = match w.unit {
            MouseScrollUnit::Line => w.y,
            MouseScrollUnit::Pixel => w.y / 40.0,
        };
        if dir < 0.0 {
            wheel_step += 1;
        } else if dir > 0.0 {
            wheel_step -= 1;
        }
    }

    let close_key = if keys.just_pressed(Escape) {
        Some(Escape)
    } else if keys.just_pressed(Tab) {
        Some(Tab)
    } else {
        None
    };
    let take_key = (open.can_take && keys.just_pressed(KeyE)).then_some(KeyE);

    let command = if close_key.is_some() || clicked == Some(BookButton::Close) {
        view.consumed_key = close_key;
        Some((BookCommand::Close, if clicked.is_some() { "click" } else { "key" }))
    } else if take_key.is_some() || (open.can_take && clicked == Some(BookButton::Take)) {
        view.consumed_key = take_key;
        Some((BookCommand::Take, if clicked.is_some() { "click" } else { "key" }))
    } else if keys.any_just_pressed([ArrowRight, KeyD, PageDown])
        || clicked == Some(BookButton::Next)
        || wheel_step > 0
    {
        Some((BookCommand::Next, if clicked.is_some() { "click" } else { "key" }))
    } else if keys.any_just_pressed([ArrowLeft, KeyA, PageUp])
        || clicked == Some(BookButton::Previous)
        || wheel_step < 0
    {
        Some((BookCommand::Previous, if clicked.is_some() { "click" } else { "key" }))
    } else {
        None
    };

    if let Some((cmd, how)) = command {
        let before = view.page;
        match view.apply(cmd) {
            Some(BookCommand::Close) => {
                if script.answer(None, how) {
                    info!("book menu: closed ({how}) {:?} ({})", open.title, open.book);
                }
            }
            Some(BookCommand::Take) => {
                if let Some(rt) = script.rt.as_mut() {
                    let result = match sim.as_deref_mut() {
                        Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.take_open_book_result()),
                        None => rt.game.take_open_book_result(),
                    };
                    match result {
                        Ok(fnv_game::game::TakeOpenBook::Taken) => {
                            info!(
                                "book menu: took {:?} ({}, ref {:?}) ({how})",
                                open.title, open.book, open.reference
                            );
                        }
                        Ok(fnv_game::game::TakeOpenBook::Vetoed) => {}
                        Ok(fnv_game::game::TakeOpenBook::Refused) => {
                            if script.answer(None, how) {
                                info!("book menu: closed ({how}) {:?} ({})", open.title, open.book);
                            }
                        }
                        Err(e) => {
                            warn!("book menu: take failed for {:?}: {e}", open.title);
                            if script.answer(None, how) {
                                info!("book menu: closed ({how}) {:?} ({})", open.title, open.book);
                            }
                        }
                    }
                }
            }
            None => {
                if view.page != before {
                    info!(
                        "book menu: page {}/{} {:?} ({})",
                        view.page + 1,
                        view.total_pages.max(1),
                        open.title,
                        open.book
                    );
                }
            }
            Some(BookCommand::Next | BookCommand::Previous) => {}
        }
    }

    if let Some(rt) = script.rt.as_mut().filter(|rt| rt.game.menu == Some(menus::BOOK)) {
        let page = view.page;
        sync_book_tiles(&mut rt.game, &open, page, &mut view.synced_tiles);
    } else {
        view.synced_tiles = None;
    }
}

/// Crop the `1152 x 856` open-book artwork out of power-of-two `2048 x 1024` (or scaled
/// 2:1 HD) `book_background*.dds` textures so transparent right/bottom padding is excluded
/// [documented: `menus\book_menu.xml`, `book_background` width and height; design: 2:1 HD scaling].
fn parchment_crop_rect(size: Vec2) -> Option<Rect> {
    if size.x >= 2048.0 && size.y >= 1024.0 && (size.x - size.y * 2.0).abs() <= 1.0 {
        Some(Rect::new(
            0.0,
            0.0,
            size.x * (BOOK_NATIVE_W / 2048.0),
            size.y * (BOOK_NATIVE_H / 1024.0),
        ))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    script: Res<ScriptState>,
    view: ResMut<BookView>,
    roots: Query<Entity, With<BookMenuRoot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    glyphs: Res<crate::pad::PadGlyphs>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    mut shown: Local<Shown>,
) {
    let open: Option<&Arc<OpenBook>> = script
        .rt
        .as_ref()
        .filter(|rt| rt.game.menu == Some(menus::BOOK))
        .and_then(|rt| rt.game.open_book.as_ref());

    let screen = windows.single().map_or(Vec2::new(1280.0, 960.0), |w| {
        Vec2::new(960.0 * w.width() / w.height().max(1.0), 960.0)
    });
    let screen_i = (screen.x.round() as i32, screen.y.round() as i32);

    let now = Shown {
        serial: open.map(|b| b.serial),
        page: view.page,
        hover: view.hover,
        screen: screen_i,
    };
    if now == *shown {
        return;
    }
    let book_changed = now.serial != shown.serial;
    let page_changed = now.page != shown.page;
    *shown = now;

    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some(book) = open else { return };

    let bc = crate::interface::bc_supported(formats.as_deref());
    let view = view.into_inner();
    let kit = view.kit.get_or_insert_with(|| Kit::load(data.as_deref(), &mut images, bc));
    let mut c = Ctx { kit, data: data.as_deref(), images: &mut images, bc, glyphs: &glyphs };

    let is_scroll = book.is_scroll;
    let (panel_w, panel_h) = if is_scroll {
        (SCROLL_NATIVE_W * BOOK_SCALE, SCROLL_NATIVE_H * BOOK_SCALE)
    } else {
        (BOOK_NATIVE_W * BOOK_SCALE, BOOK_NATIVE_H * BOOK_SCALE)
    };
    let text_col_w = if is_scroll { panel_w - 130.0 } else { PAGE_WIDTH };

    let cleaned = parse_book_text(&book.text);
    let body = if cleaned.is_empty() { book.title.clone() } else { cleaned };

    let wrapped = c.face(Which::Body).font.lines(&body, Some(text_col_w));
    let other_cap = ((PAGE_HEIGHT - 12.0) / LINE_PITCH).floor().max(1.0) as usize;
    let first_cap = ((PAGE_HEIGHT - TITLE_BLOCK_H - 12.0) / LINE_PITCH).floor().max(1.0) as usize;
    let pages = paginate_lines(&wrapped, |l| l.glyphs.is_empty(), first_cap, other_cap);

    let step = if is_scroll { 1 } else { 2 };
    if book_changed {
        view.active_serial = Some(book.serial);
        view.page = 0;
        view.hover = None;
        shown.page = 0;
        shown.hover = None;
    }
    view.page_step = step;
    view.total_pages = pages.len().max(1);
    let max_page = BookView::max_page_for(view.total_pages, step);
    if view.page > max_page {
        view.page = max_page;
        shown.page = max_page;
    }

    if book_changed {
        info!(
            "book menu: opened {:?} ({}, pages={}, can_take={})",
            book.title, book.book, view.total_pages, book.can_take
        );
    } else if page_changed {
        info!(
            "book menu: showing page {}/{} {:?} ({})",
            view.page + 1,
            view.total_pages,
            book.title,
            book.book
        );
    }

    let bg_path = if is_scroll { SCROLL_BG } else { BOOK_BG };
    let has_parchment = c.picture(bg_path).is_some();

    let (text_color, title_color, dim_color, rule_color, hover_bg) = if has_parchment && !is_scroll {
        (
            Color::srgba(0.11, 0.08, 0.06, 0.94),
            Color::srgba(0.06, 0.04, 0.03, 0.98),
            Color::srgba(0.28, 0.22, 0.17, 0.55),
            Color::srgba(0.22, 0.16, 0.11, 0.45),
            Color::srgba(0.20, 0.14, 0.09, 0.18),
        )
    } else if has_parchment && is_scroll {
        (
            Color::srgba(0.76, 0.82, 0.90, 0.96),
            Color::srgba(0.92, 0.96, 1.0, 0.98),
            Color::srgba(0.76, 0.82, 0.90, 0.45),
            Color::srgba(0.76, 0.82, 0.90, 0.40),
            Color::srgba(0.76, 0.82, 0.90, 0.18),
        )
    } else {
        (
            amber(255.0),
            amber(255.0),
            amber(255.0).with_alpha(0.45),
            amber(180.0),
            amber(255.0).with_alpha(0.18),
        )
    };

    let page_idx = view.page;
    let total_pages = view.total_pages;
    let can_prev = page_idx > 0;
    let can_next = page_idx + step < total_pages;
    let hover = view.hover;

    let root = Node {
        position_type: PositionType::Absolute,
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    };

    commands
        .spawn((
            root,
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.45)),
            GlobalZIndex(crate::tiles::draw::BOOK_Z),
            BookMenuRoot,
        ))
        .with_children(|r| {
            r.spawn(crate::tiles::menus::modal_sheet());
            r.spawn(Node { width: u(panel_w), height: u(panel_h), ..default() })
                .with_children(|b| {
                    if has_parchment {
                        if let Some((image, existing_rect)) = c.picture(bg_path) {
                            let crop = existing_rect.or_else(|| {
                                (!is_scroll)
                                    .then(|| c.images.get(&image).map(|img| img.size_f32()))
                                    .flatten()
                                    .and_then(parchment_crop_rect)
                            });
                            b.spawn((
                                at(0.0, 0.0, panel_w, panel_h),
                                ImageNode {
                                    rect: crop,
                                    color: Color::WHITE,
                                    image_mode: NodeImageMode::Stretch,
                                    ..ImageNode::new(image)
                                },
                            ));
                        }
                    } else {
                        let backing = Color::srgba(0.03, 0.025, 0.015, 0.92);
                        b.spawn((at(0.0, 0.0, panel_w, panel_h), BackgroundColor(backing)));
                        // Crisp amber outer border + center spine divider for two-page spread.
                        c.line(b, 0.0, 0.0, panel_w, THICK, amber(255.0));
                        c.line(b, 0.0, panel_h - THICK, panel_w, THICK, amber(255.0));
                        c.line(b, 0.0, 0.0, THICK, panel_h, amber(255.0));
                        c.line(b, panel_w - THICK, 0.0, THICK, panel_h, amber(255.0));
                        if !is_scroll {
                            c.line(b, panel_w * 0.5 - 1.5, 28.0, 3.0, panel_h - 96.0, rule_color);
                        }
                    }

                    // Render left (or scroll) page.
                    let left_x = if is_scroll { 65.0 } else { LEFT_PAGE_X };
                    spawn_page_column(
                        b,
                        &mut c,
                        left_x,
                        PAGE_TOP,
                        text_col_w,
                        PAGE_HEIGHT,
                        (page_idx == 0).then_some(book.title.as_str()),
                        pages.get(page_idx).map(Vec::as_slice).unwrap_or(&[]),
                        title_color,
                        text_color,
                        rule_color,
                    );

                    // Render right page for books.
                    if !is_scroll {
                        if let Some(right_lines) = pages.get(page_idx + 1) {
                            spawn_page_column(
                                b,
                                &mut c,
                                RIGHT_PAGE_X,
                                PAGE_TOP,
                                PAGE_WIDTH,
                                PAGE_HEIGHT,
                                None,
                                right_lines,
                                title_color,
                                text_color,
                                rule_color,
                            );
                        }
                    }

                    // Page number labels.
                    if is_scroll {
                        let label = format!("{} / {}", page_idx + 1, total_pages);
                        c.text(b, Which::Body, &label, panel_w * 0.5, FOOTER_Y + 8.0, Align::Centre, text_color);
                    } else {
                        let left_num = format!("{} / {}", page_idx + 1, total_pages);
                        c.text(b, Which::Body, &left_num, LEFT_PAGE_X + PAGE_WIDTH * 0.5, FOOTER_Y + 8.0, Align::Centre, text_color);
                        if page_idx + 1 < total_pages {
                            let right_num = format!("{} / {}", page_idx + 2, total_pages);
                            c.text(b, Which::Body, &right_num, RIGHT_PAGE_X + PAGE_WIDTH * 0.5, FOOTER_Y + 8.0, Align::Centre, text_color);
                        }
                    }

                    // Footer buttons and key-hint labels [design]: Take (when allowed), Prev, Next, Close.
                    if book.can_take {
                        spawn_button(
                            b,
                            &mut c,
                            BookButton::Take,
                            "Take [E]",
                            left_x,
                            FOOTER_Y,
                            true,
                            hover == Some(BookButton::Take),
                            text_color,
                            dim_color,
                            hover_bg,
                        );
                    }

                    let prev_label = "< Prev [A]";
                    let prev_w = c.width(Which::Body, prev_label) + BUTTON_PAD_X * 2.0;
                    let prev_x = if is_scroll {
                        panel_w * 0.5 - 70.0 - prev_w
                    } else {
                        LEFT_PAGE_X + PAGE_WIDTH - prev_w
                    };
                    if total_pages > step {
                        spawn_button(
                            b,
                            &mut c,
                            BookButton::Previous,
                            prev_label,
                            prev_x,
                            FOOTER_Y,
                            can_prev,
                            hover == Some(BookButton::Previous),
                            text_color,
                            dim_color,
                            hover_bg,
                        );

                        let next_x = if is_scroll { panel_w * 0.5 + 70.0 } else { RIGHT_PAGE_X };
                        spawn_button(
                            b,
                            &mut c,
                            BookButton::Next,
                            "Next [D] >",
                            next_x,
                            FOOTER_Y,
                            can_next,
                            hover == Some(BookButton::Next),
                            text_color,
                            dim_color,
                            hover_bg,
                        );
                    }

                    let close_label = "Close [Esc]";
                    let close_w = c.width(Which::Body, close_label) + BUTTON_PAD_X * 2.0;
                    let close_x = if is_scroll {
                        panel_w - 65.0 - close_w
                    } else {
                        RIGHT_PAGE_X + PAGE_WIDTH - close_w
                    };
                    spawn_button(
                        b,
                        &mut c,
                        BookButton::Close,
                        close_label,
                        close_x,
                        FOOTER_Y,
                        true,
                        hover == Some(BookButton::Close),
                        text_color,
                        dim_color,
                        hover_bg,
                    );
                });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_page_column(
    b: &mut ChildSpawnerCommands,
    c: &mut Ctx,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: Option<&str>,
    lines: &[fnv_font::Line],
    title_color: Color,
    text_color: Color,
    rule_color: Color,
) {
    b.spawn(Node { overflow: Overflow::clip(), ..at(x, y, w, h) }).with_children(|col| {
        let mut start_y = 6.0;
        if let Some(title) = title {
            let trimmed = title.trim();
            if !trimmed.is_empty() {
                c.text(col, Which::Body, trimmed, w * 0.5, 6.0, Align::Centre, title_color);
                c.line(col, 16.0, BODY_H + 14.0, (w - 32.0).max(0.0), 2.0, rule_color);
                start_y = TITLE_BLOCK_H;
            }
        }
        let face = c.face(Which::Body);
        for (i, line) in lines.iter().enumerate() {
            set_line(col, face, line, 0.0, start_y + BODY_BASE + LINE_PITCH * i as f32, text_color);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_button(
    b: &mut ChildSpawnerCommands,
    c: &mut Ctx,
    which: BookButton,
    label: &str,
    x: f32,
    y: f32,
    enabled: bool,
    hovered: bool,
    text_color: Color,
    dim_color: Color,
    hover_bg: Color,
) {
    let bw = c.width(Which::Body, label) + BUTTON_PAD_X * 2.0;
    if hovered && enabled {
        b.spawn((at(x, y, bw, BUTTON_H), BackgroundColor(hover_bg)));
    }
    let color = if enabled { text_color } else { dim_color };
    c.text(b, Which::Body, label, x + bw * 0.5, y + (BUTTON_H - BODY_H) * 0.5, Align::Centre, color);
    if enabled {
        b.spawn((Button, which, at(x, y, bw, BUTTON_H)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_input_finishes_answer_only_for_non_veto() {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        use fnv_sim::FormId;
        fn sub(sig: &[u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
            Subrecord { sig: *sig, data: data.into(), extended: false }
        }
        fn record(sig: &[u8; 4], id: u32, flags: u32, subs: &[Subrecord]) -> Vec<u8> {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        }
        fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
            [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), sig, &[0; 4], &[0; 8], body].concat()
        }
        fn finish(mut script: ResMut<ScriptState>) {
            script.rt.as_mut().unwrap().finish_answer();
        }
        let header = [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat();
        let book_data = [vec![0, 255], 10i32.to_le_bytes().to_vec(), 1f32.to_le_bytes().to_vec()].concat();
        let bytes = [
            record(b"TES4", 0, 1, &[sub(b"HEDR", header)]),
            top(b"NPC_", &record(b"NPC_", 7, 0, &[sub(b"EDID", b"Player\0")])),
            top(b"BOOK", &record(b"BOOK", 0x800, 0, &[sub(b"EDID", b"TestBook\0"), sub(b"FULL", b"Book\0"), sub(b"DESC", b"Text\0"), sub(b"DATA", book_data)])),
        ].concat();
        for case in ["veto", "success", "refusal", "close"] {
            let plugin = fnv_esm::Plugin::parse(&bytes, "BookTest.esm".into()).unwrap();
            let mut state = ScriptState::over_plugins(&[plugin]);
            let game = &mut state.rt.as_mut().unwrap().game;
            let book = FormId(0x800);
            let reference = FormId(0xff00_0201);
            game.world.place_as(reference, book, None, [0.0; 3], [0.0; 3]).unwrap();
            game.menu = Some(menus::BOOK);
            game.open_book = Some(Arc::new(OpenBook {
                serial: 1, book, reference: (case != "refusal").then_some(reference),
                can_take: true, is_scroll: false, title: "Book".into(), text: "Text".into(),
            }));
            if case == "veto" {
                game.run_source(r#"SetEventHandler "ITR:OnPrePickUp" (Begin Function {}
SetFunctionValue 0
End)"#, Default::default()).unwrap();
            }
            let mut app = App::new();
            app.init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<BookView>()
                .insert_resource(state)
                .add_message::<MouseWheel>()
                .add_systems(Update, (keys, finish).chain());
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(
                if case == "close" { KeyCode::Escape } else { KeyCode::KeyE }
            );
            app.update();
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            assert_eq!(game.menu, (case == "veto").then_some(menus::BOOK), "{case}");
            assert_eq!(game.open_book.as_ref().and_then(|b| b.reference), (case == "veto").then_some(reference), "{case}");
            assert_eq!(game.world.item_count(FormId::PLAYER_REF, book).unwrap(), i32::from(case == "success"), "{case}");
            assert_eq!(game.world.get(reference).unwrap().deleted(), case == "success", "{case}");
        }
    }

    #[test]
    fn parse_book_text_strips_gamebryo_markup_and_keeps_breaks() {
        let raw = "<font face=\"1\"><div align=\"center\"><b>Chapter I</b></div><br>First line.<br/>Second line.<p>Next paragraph with &amp; &quot;quotes&quot; &lt;ok&gt; &nbsp;and <img src=\"Book/img.dds\" width=64 height=64>image stripped.</p></font>";
        let parsed = parse_book_text(raw);
        assert!(!parsed.contains("<font"));
        assert!(!parsed.contains("<div"));
        assert!(!parsed.contains("<br"));
        assert!(!parsed.contains("<img"));
        assert!(!parsed.contains("</font>"));
        assert!(parsed.contains("Chapter I"));
        assert!(parsed.contains("First line.\nSecond line."));
        assert!(parsed.contains("Next paragraph with & \"quotes\" <ok>  and image stripped."));
    }

    #[test]
    fn parse_book_text_handles_unclosed_angle_brackets_and_crlf() {
        let raw = "Line 1\r\n\r\n\r\nLine 2 with x < 5 and <unclosed";
        let parsed = parse_book_text(raw);
        assert_eq!(parsed, "Line 1\n\nLine 2 with x < 5 and <unclosed");
    }

    #[test]
    fn paginate_lines_splits_first_and_subsequent_pages_cleanly() {
        let lines: Vec<String> = (1..=10).map(|i| format!("Line {i}")).collect();
        let pages = paginate_lines(&lines, |s| s.is_empty(), 3, 4);
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0], ["Line 1", "Line 2", "Line 3"]);
        assert_eq!(pages[1], ["Line 4", "Line 5", "Line 6", "Line 7"]);
        assert_eq!(pages[2], ["Line 8", "Line 9", "Line 10"]);
    }

    #[test]
    fn book_view_navigation_bounds_and_commands() {
        let mut v = BookView {
            page: 0,
            total_pages: 5,
            page_step: 2,
            ..Default::default()
        };
        assert!(!v.can_prev());
        assert!(v.can_next());
        assert_eq!(v.apply(BookCommand::Previous), None);
        assert_eq!(v.page, 0);
        assert_eq!(v.apply(BookCommand::Next), None);
        assert_eq!(v.page, 2);
        assert!(v.can_prev());
        assert!(v.can_next());
        assert_eq!(v.apply(BookCommand::Next), None);
        assert_eq!(v.page, 4);
        assert!(!v.can_next());
        assert_eq!(v.apply(BookCommand::Next), None);
        assert_eq!(v.page, 4);
        assert_eq!(v.apply(BookCommand::Previous), None);
        assert_eq!(v.page, 2);
        assert_eq!(v.apply(BookCommand::Close), Some(BookCommand::Close));
        assert_eq!(v.apply(BookCommand::Take), Some(BookCommand::Take));
    }

    fn one_key_frame(from: usize, total_pages: usize, can_take: bool, key: Option<KeyCode>, button: Option<BookButton>) -> (usize, bool) {
        let mut state = ScriptState::over_no_plugins();
        let game = &mut state.rt.as_mut().unwrap().game;
        game.menu = Some(menus::BOOK);
        game.open_book = Some(Arc::new(OpenBook {
            serial: 1,
            book: fnv_sim::FormId(0x800),
            reference: None,
            can_take,
            is_scroll: false,
            title: "Test Book".into(),
            text: "Body text".into(),
        }));
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<BookView>()
            .insert_resource(state)
            .add_message::<MouseWheel>()
            .add_systems(Update, (keys, consume_keys).chain());
        {
            let mut view = app.world_mut().resource_mut::<BookView>();
            view.active_serial = Some(1);
            view.page = from;
            view.total_pages = total_pages;
            view.page_step = 2;
        }
        if let Some(key) = key {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        }
        if let Some(button) = button {
            app.world_mut().spawn((button, PointerState::Pressed));
        }
        app.update();
        let view = app.world().resource::<BookView>();
        let answered = app.world().resource::<ScriptState>().answered();
        (view.page, answered)
    }

    #[test]
    fn decode_entities_single_pass_prevents_double_decoding() {
        assert_eq!(decode_entities("&amp;lt;"), "&lt;");
        assert_eq!(decode_entities("&amp;amp;"), "&amp;");
        assert_eq!(decode_entities("&amp;#39;"), "&#39;");
        assert_eq!(decode_entities("It&#39;s &#x27;ok&#x27; &amp; &#65; & B; C"), "It's 'ok' & A & B; C");
        assert_eq!(parse_book_text("Escaped &amp;lt;tag&amp;gt; stays literal."), "Escaped &lt;tag&gt; stays literal.");
    }

    #[test]
    fn tab_close_and_key_e_take_consume_input_with_zero_same_frame_leak() {
        #[derive(Resource, Default)]
        struct Probe {
            saw_tab: bool,
            saw_e: bool,
            pipboy_held: bool,
        }
        fn probe(
            keys: Res<ButtonInput<KeyCode>>,
            taken: Res<crate::pipboy::KeysTaken>,
            mut out: ResMut<Probe>,
        ) {
            out.saw_tab = keys.just_pressed(KeyCode::Tab);
            out.saw_e = keys.just_pressed(KeyCode::KeyE);
            out.pipboy_held = taken.held_for_message();
        }

        // Case 1: Tab closes BookMenu without leaking Tab or triggering MenuKeyHold OpenInventory.
        let mut state = ScriptState::over_no_plugins();
        let game = &mut state.rt.as_mut().unwrap().game;
        game.menu = Some(menus::BOOK);
        game.open_book = Some(Arc::new(OpenBook {
            serial: 1,
            book: fnv_sim::FormId(0x800),
            reference: None,
            can_take: false,
            is_scroll: false,
            title: "Test Book".into(),
            text: "Body".into(),
        }));
        let mut hold = crate::flashlight::MenuKeyHold::default();
        // Simulate Tab held from an earlier playing frame to verify consume() clears it.
        assert_eq!(hold.step(true, true, 0.05, true), crate::flashlight::KeyOutcome::Nothing);

        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<BookView>()
            .init_resource::<crate::pipboy::KeysTaken>()
            .init_resource::<Probe>()
            .insert_resource(hold)
            .insert_resource(state)
            .add_message::<MouseWheel>()
            .add_systems(Update, (keys, consume_keys, probe).chain());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        app.update();

        assert!(app.world().resource::<ScriptState>().answered());
        let p = app.world().resource::<Probe>();
        assert!(!p.saw_tab, "Tab must be consumed before downstream systems run");
        assert!(p.pipboy_held, "Pip-Boy KeysTaken must be held for the frame");
        let release = app
            .world_mut()
            .resource_mut::<crate::flashlight::MenuKeyHold>()
            .step(false, false, 0.05, true);
        assert_eq!(
            release,
            crate::flashlight::KeyOutcome::Nothing,
            "Releasing Tab after closing BookMenu must not open Pip-Boy or toggle flashlight"
        );

        // Case 2: KeyE Take consumes KeyE before downstream systems (e.g. world activation / menus).
        let mut state = ScriptState::over_no_plugins();
        let game = &mut state.rt.as_mut().unwrap().game;
        game.menu = Some(menus::BOOK);
        game.open_book = Some(Arc::new(OpenBook {
            serial: 2,
            book: fnv_sim::FormId(0x800),
            reference: None,
            can_take: true,
            is_scroll: false,
            title: "Test Book".into(),
            text: "Body".into(),
        }));
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<BookView>()
            .init_resource::<crate::pipboy::KeysTaken>()
            .init_resource::<crate::flashlight::MenuKeyHold>()
            .init_resource::<Probe>()
            .insert_resource(state)
            .add_message::<MouseWheel>()
            .add_systems(Update, (keys, consume_keys, probe).chain());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
        app.update();

        let p = app.world().resource::<Probe>();
        assert!(!p.saw_e, "KeyE must be consumed before downstream systems run");
        assert!(p.pipboy_held, "Pip-Boy KeysTaken must be held for the frame");
        assert!(app.world().resource::<BookView>().owns_input);
    }

    #[test]
    fn sync_book_tiles_writes_user2_only_on_open_and_updates_pagenum_on_turn() {
        struct MemSource(&'static str);
        impl fnv_ui::Source for MemSource {
            fn read(&self, path: &str) -> Option<Vec<u8>> {
                path.eq_ignore_ascii_case("menus\\book_menu.xml").then(|| self.0.as_bytes().to_vec())
            }
        }
        let mut state = ScriptState::over_no_plugins();
        let game = &mut state.rt.as_mut().unwrap().game;
        let xml = r#"<menu name="BookMenu"><user0>0</user0><user2></user2><user3>0</user3><image name="book_background"><_pagenum>0</_pagenum></image></menu>"#;
        let root = game.ui_tree.load_menu(&MemSource(xml), "menus\\book_menu.xml").expect("valid BookMenu XML");
        let open = OpenBook {
            serial: 7,
            book: fnv_sim::FormId(0x800),
            reference: Some(fnv_sim::FormId(0x1000)),
            can_take: true,
            is_scroll: false,
            title: "Chronicle".into(),
            text: "Full book text".into(),
        };
        let mut synced = None;
        sync_book_tiles(game, &open, 0, &mut synced);
        assert_eq!(synced, Some((root, 7, 0)));
        assert_eq!(game.ui_tree.get_float("BookMenu/user0"), Some(1.0));
        assert_eq!(game.ui_tree.get_string("BookMenu/user2").as_deref(), Some("Full book text"));
        assert_eq!(game.ui_tree.get_float("BookMenu/user3"), Some(1.0));
        assert_eq!(game.ui_tree.get_float("BookMenu/book_background/_pagenum"), Some(0.0));

        // Idle frame performs zero trait writes.
        let (writes_after_open, _) = game.ui_tree.trait_write_counts();
        sync_book_tiles(game, &open, 0, &mut synced);
        assert_eq!(game.ui_tree.trait_write_counts().0, writes_after_open);

        // Page turn updates only `_pagenum` and does NOT rewrite `user2`.
        game.ui_tree.set_trait_str(root, "user2", "sentinel");
        let (writes_before_turn, _) = game.ui_tree.trait_write_counts();
        sync_book_tiles(game, &open, 2, &mut synced);
        assert_eq!(game.ui_tree.trait_write_counts().0, writes_before_turn + 1);
        assert_eq!(game.ui_tree.get_string("BookMenu/user2").as_deref(), Some("sentinel"));
        assert_eq!(game.ui_tree.get_float("BookMenu/book_background/_pagenum"), Some(2.0));

        // Opening a new book (different serial) rewrites user2 once.
        let open2 = OpenBook { serial: 8, text: "Second book".into(), ..open };
        sync_book_tiles(game, &open2, 0, &mut synced);
        assert_eq!(game.ui_tree.get_string("BookMenu/user2").as_deref(), Some("Second book"));
    }

    #[test]
    fn keys_handles_page_turn_buttons_and_escape_close() {
        assert_eq!(one_key_frame(0, 6, false, Some(KeyCode::ArrowRight), None), (2, false));
        assert_eq!(one_key_frame(0, 6, false, Some(KeyCode::KeyD), None), (2, false));
        assert_eq!(one_key_frame(0, 6, false, None, Some(BookButton::Next)), (2, false));
        assert_eq!(one_key_frame(2, 6, false, Some(KeyCode::ArrowLeft), None), (0, false));
        assert_eq!(one_key_frame(2, 6, false, Some(KeyCode::KeyA), None), (0, false));
        assert_eq!(one_key_frame(2, 6, false, None, Some(BookButton::Previous)), (0, false));
        assert_eq!(one_key_frame(0, 6, false, Some(KeyCode::Escape), None), (0, true));
        assert_eq!(one_key_frame(0, 6, false, Some(KeyCode::Tab), None), (0, true));
        assert_eq!(one_key_frame(0, 6, false, None, Some(BookButton::Close)), (0, true));
        // KeyE does nothing when can_take is false.
        assert_eq!(one_key_frame(0, 6, false, Some(KeyCode::KeyE), None), (0, false));
    }

    #[test]
    fn parchment_crop_rect_extracts_book_artwork_from_2048x1024_dds() {
        assert_eq!(
            parchment_crop_rect(Vec2::new(2048.0, 1024.0)),
            Some(Rect::new(0.0, 0.0, 1152.0, 856.0))
        );
        assert_eq!(
            parchment_crop_rect(Vec2::new(4096.0, 2048.0)),
            Some(Rect::new(0.0, 0.0, 2304.0, 1712.0))
        );
        assert_eq!(parchment_crop_rect(Vec2::new(1152.0, 856.0)), None);
    }
}
