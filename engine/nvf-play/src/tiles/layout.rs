//! [design] Pure tile layout; drawing interpretations are listed in
//! docs/spec-notes/menu-xml.md §3.1.1. No textures, fonts or Bevy state are loaded here.

use fnv_ui::{Tile, TileId, Ui, Value};

/// The private trait of a tile that takes no `alpha` from the tiles above it. `tutorial_menu.xml`
/// nests all its content under its background picture [documented: the file]; under that
/// picture at alpha 193.8 the text and lines read full strength (255, 182, 66) at 1280 x 720
/// [observed: shot 091 of hud_menus]. [observed] In the original's container menu the
/// `StrengthReqInfo` card reads `alpha` 0 and its top line and side line still show at full
/// strength (launchtest shot, 1280 x 720; barter-menu.md §8), the scrollbar image reads `alpha` 0
/// with its arrows shown, and the text buttons, an image and a rect at `alpha` 0, show their
/// words. Whether pictures pass alpha on elsewhere, or this holds outside these two menus, is
/// not known (observer check 83; barter-menu.md §8) [hypothesis]. It drops every alpha from
/// above, an ancestor's fade too. [design] An engine-written mark, in no game file, written by
/// a menu's model so nothing else changes: an ordinary trait to the tree, so generic trait dumps
/// list it and a file naming it would be read too.
pub const OWN_ALPHA: &str = "_NVFOwnAlpha";

/// The private trait of a hotrect that draws its own box filled at its `alpha` and
/// `brightness` (the list highlight's faint fill, [documented: `list_box.xml`'s `_fill_alpha`
/// 40 through `box.xml`]; hotrects draw nothing otherwise). [design] Written by a menu's
/// model, so the other T15 menus' hotrects stay as they are.
pub const HOTRECT_FILL: &str = "_NVFHotrectFill";

/// The private trait of a text tile whose zoom scales its glyphs and its written box.
/// [design] An engine-written mark, in no game file, mirroring CLIP_WINDOW_BY_CLIPS
/// (fnv_ui::input, PR 7020): an ordinary trait to the tree, so generic trait dumps list
/// it and a file naming it would be read too. Only mark_zoom_scaled_texts writes it, and
/// only under a ConditionInfo carrying the mod-only ConditionLabel runs, so no stock
/// file, whose zoom the original does not apply (menu-xml.md T12e), can trigger scaling.
pub const ZOOM_SCALE_TEXT: &str = "_NVFZoomScaleText";

/// Whether text_scale may scale this tile: it carries the engine mark above.
fn zoom_scaled_text(tile: &Tile) -> bool {
    tile.get(ZOOM_SCALE_TEXT).is_some_and(Value::truthy)
}

/// [design] Rectangle in the tree's screen units, without viewport scaling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn intersect(self, other: Self) -> Self {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        Self {
            left,
            top,
            width: ((self.left + self.width).min(other.left + other.width) - left).max(0.0),
            height: ((self.top + self.height).min(other.top + other.height) - top).max(0.0),
        }
    }
}

/// [design] Unmapped local colour inputs; named system colours retain their names
/// because their numbers are unknown (docs/spec-notes/menu-xml.md §2.3).
#[derive(Clone, Debug, PartialEq)]
pub struct Colour {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub brightness: f64,
    pub systemcolor: Option<f64>,
    pub systemcolor_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub filename: String,
    pub zoom: f64,
    pub tile: Option<f64>,
    pub cropx: Option<f64>,
    pub cropy: Option<f64>,
    /// [design] Retained for the renderer's atlas lookup; no atlas IO during layout.
    pub texatlas: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub string: String,
    /// The `zoom` trait as read, a fraction (1 without one): not applied to the text's
    /// box or glyphs [hypothesis: menu-xml.md §3.1.3, the Hardcore words' zoom 75 left
    /// them as tall and their tiles as wide as at 100 on the original, T12e].
    pub zoom: f64,
    pub font: f64,
    /// [design] Numeric view retained unchanged; named constants also set alignment.
    pub justify: f64,
    pub alignment: Alignment,
    pub wrapwidth: Option<f64>,
}

/// A `nif` tile's model and the sequence it plays [documented: hud_main_menu.xml's
/// `BreathMeter`, `filename` and `animation`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Nif {
    pub filename: String,
    /// The sequence's name; `None` without one or with an empty one.
    pub animation: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Rect,
    Image(Image),
    Text(Text),
    Hotrect,
    Nif(Nif),
    Radial,
    Window,
    Menu,
}

/// How a tile is turned on the screen: its `rotateangle` about the point its `rotateaxisx`
/// and `rotateaxisy` name (docs/spec-notes/menu-xml.md §3.1.4).
///
/// - `angle`: radians [documented: GECK wiki "Rotation UI directives", `Rotateangle` "sets
///   the rotation degree of an element, in radians", its example 1.570796 "Pi/2
///   rotation"]; a positive angle turns the tile counter-clockwise on the screen (with y
///   running down) [observed: FalloutNV.exe 1.4.0.525, 2026-12-08, menu-xml.md §3.1.4;
///   pipboy.md §5.3 (`PathLineTemplate` `rotateangle` +0.377 for a target up and to the
///   right)].
/// - `pivot`: the point turned about, in interface units from the tile's own box's top
///   left: `rotateaxisx` "relative to X coordinate of an element", `rotateaxisy` the same
///   for Y [documented: the wiki page, its example `width` / 2 "the X center of the
///   element"; `map_menu.xml`'s comments "Rotate arrow about its center" over `width` / 2
///   and `height` / 2, and "leftmost-center point" over 0 and `height` / 2]. Without the
///   traits the box's top left (0, 0) [hypothesis: no file turns a tile without them].
///
/// [documented: the wiki page, "Those traits won't work if element has children"] A tile
/// with live children is not turned, and a turn is never passed to children. [design] The
/// tile is turned as drawn only: clips above it still cut it on the screen, unturned, and
/// the pointer is tested against its unturned box (`fnv_ui::input::hit`; no tile the
/// files turn takes the pointer: the arrows and the dotted path lines have no `target`
/// [documented: `map_menu.xml`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub angle: f64,
    pub pivot: (f64, f64),
}

impl Turn {
    /// Where the point `at` (interface units, as `rect`) of a tile whose unturned box is
    /// `rect` stands once turned (counter-clockwise on screen for positive `angle`).
    pub fn point(self, rect: Rect, at: (f64, f64)) -> (f64, f64) {
        let (ox, oy) = (rect.left + self.pivot.0, rect.top + self.pivot.1);
        let (dx, dy) = (at.0 - ox, at.1 - oy);
        let (sin, cos) = (-self.angle).sin_cos();
        (ox + dx * cos - dy * sin, oy + dx * sin + dy * cos)
    }

    /// The turned box's corners: top left, top right, bottom right, bottom left.
    pub fn corners(self, rect: Rect) -> [(f64, f64); 4] {
        let (l, t, r, b) = (rect.left, rect.top, rect.left + rect.width, rect.top + rect.height);
        [(l, t), (r, t), (r, b), (l, b)].map(|c| self.point(rect, c))
    }

    /// How far a node turned about its own box's middle (as Bevy turns a UI node, by
    /// `-self.angle`) must be moved so that it stands turned about [`Turn::pivot`] instead:
    /// `(I - R)(pivot - middle)` for a box `width` by `height`, in interface units.
    pub fn shift(self, width: f64, height: f64) -> (f64, f64) {
        let (px, py) = (self.pivot.0 - width / 2.0, self.pivot.1 - height / 2.0);
        let (sin, cos) = (-self.angle).sin_cos();
        (px - (px * cos - py * sin), py - (px * sin + py * cos))
    }
}

/// A tile's [`Turn`]: none at angle 0 (an unturned tile behaves as before: no turn, no transform),
/// for an angle that is not a number, or for a tile with live children ([`Turn`]).
fn turn(ui: &Ui, tile: &Tile) -> Option<Turn> {
    let angle = number(tile, "rotateangle", 0.0);
    if angle == 0.0 || !angle.is_finite() || tile.children.iter().any(|&c| ui.tile(c).live) {
        return None;
    }
    let axis = |name| Some(number(tile, name, 0.0)).filter(|v| v.is_finite()).unwrap_or(0.0);
    Some(Turn { angle, pivot: (axis("rotateaxisx"), axis("rotateaxisy")) })
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawItem {
    pub tile: TileId,
    pub kind: Kind,
    pub rect: Rect,
    pub depth: f64,
    /// [hypothesis] Parent fraction products, kept unrounded in the range 0..=255.
    pub alpha: f64,
    pub visible: bool,
    pub clip: Option<Rect>,
    pub colour: Colour,
    /// Its own turn ([`Turn`]); never one of a tile above.
    pub turn: Option<Turn>,
}

/// [design] Font number, string and optional wrap width in; measured screen units out.
pub type Measure<'a> = dyn Fn(f64, &str, Option<f64>) -> (f64, f64) + 'a;

#[derive(Clone, Copy)]
enum Locus {
    Additive,
    Full,
    ExplicitFalse,
}

#[derive(Clone, Copy)]
struct Context {
    rect: Rect,
    depth: f64,
    alpha: f64,
    visible: bool,
    clip: Option<Rect>,
    /// The crop without the parent's own window, for a tile marked outside it.
    clip_above: Option<Rect>,
    /// The box of the nearest active ancestor `<clipwindow>` for `<clips>` descendants.
    window: Option<Rect>,
    t15: bool,
    locus: Locus,
}

impl Default for Context {
    fn default() -> Self {
        Self { rect: Rect::default(), depth: 0.0, alpha: 255.0, visible: true, clip: None, clip_above: None, window: None, t15: false, locus: Locus::Additive }
    }
}

fn number(tile: &Tile, name: &str, default: f64) -> f64 {
    tile.get(name).map_or(default, Value::num)
}

fn optional(tile: &Tile, name: &str) -> Option<f64> {
    tile.get(name).map(Value::num)
}

fn symbol(tile: &Tile, name: &str) -> Option<String> {
    match tile.get(name) {
        Some(Value::Sym(name)) => Some(name.clone()),
        _ => None,
    }
}

fn is_condition_run(tile: &Tile) -> bool {
    ["ConditionLabel", "ConditionLabelDiv", "ConditionLabelMax"]
        .iter()
        .any(|name| tile.name.eq_ignore_ascii_case(name))
}

/// Stamp [`ZOOM_SCALE_TEXT`] on each of `texts` standing under a `ConditionInfo` that
/// carries a live mod-only `ConditionLabel` run ([design]: the engine identifies the
/// mod's subtree by those names the way `modern_minimap::mark_window` finds its window,
/// then writes its own mark; written once, guarded like that mark).
/// `menus::write_text_sizes_of` calls this every frame before reading [`text_scale`], so
/// the drawing reads the mark already written, as `clips_window_by_clips` does.
pub(super) fn mark_zoom_scaled_texts(ui: &mut Ui, texts: &[TileId]) {
    for &t in texts {
        if zoom_scaled_text(ui.tile(t)) {
            continue;
        }
        let mut ancestor = ui.tile(t).parent;
        while let Some(id) = ancestor {
            let tile = ui.tile(id);
            if tile.name.eq_ignore_ascii_case("ConditionInfo")
                && tile.children.iter().map(|&c| ui.tile(c)).any(|c| c.live && is_condition_run(c))
            {
                ui.set_trait(t, ZOOM_SCALE_TEXT, Value::Num(1.0));
                break;
            }
            ancestor = tile.parent;
        }
    }
}

/// Resolve a marked text tile's scale from its zoom trait (100 = 1.0, non-positive or
/// omitted = 1.0). Unmarked tiles return 1.0 whatever their zoom: stock text ignores
/// zoom in the original (menu-xml.md T12e: the Hardcore HUD words at zoom 75 draw full
/// size), and only the engine mark above, which no stock file triggers, opts a mod tile
/// in. For TrueCondition's three side-by-side runs inside ConditionInfo, also clamp the
/// group uniformly to the ConditionMeter backing width so the last glyph stays inside
/// the meter [design].
pub(super) fn text_scale(ui: &Ui, id: TileId, measure: &Measure<'_>) -> f64 {
    let tile = ui.tile(id);
    if !zoom_scaled_text(tile) {
        return 1.0;
    }
    let zoom = text_zoom(tile);
    let Some(parent) = tile.parent.map(|parent| ui.tile(parent)).filter(|parent| is_condition_run(tile) && parent.name.eq_ignore_ascii_case("ConditionInfo")) else {
        return zoom;
    };
    let Some(meter) = parent.children.iter().map(|&child| ui.tile(child)).find(|child| child.live && child.name.eq_ignore_ascii_case("ConditionMeter")) else {
        return zoom;
    };
    let authored = zoom.clamp(0.01, 1.0);
    // Reserve room for the authored inset and a small trailing margin inside the backing.
    let available = number(meter, "width", 0.0) - 8.0;
    if available <= 0.0 {
        return authored;
    }
    let width: f64 = parent
        .children
        .iter()
        .map(|&child| ui.tile(child))
        .filter(|run| run.live && is_condition_run(run))
        .map(|run| {
            let text = run.get("string").map(Value::text).unwrap_or_default();
            let (width, _) = measure(number(run, "font", 0.0), &text, None);
            width * text_zoom(run).clamp(0.01, 1.0)
        })
        .sum();
    if width > available { authored * available / width } else { authored }
}

fn text_zoom(tile: &Tile) -> f64 {
    let zoom = number(tile, "zoom", 100.0);
    if zoom > 0.0 && zoom.is_finite() { zoom / 100.0 } else { 1.0 }
}

fn kind(tile: &Tile) -> Kind {
    match tile.kind.as_str() {
        "image" => Kind::Image(Image {
            // [design] Strip surrounding double quotes that menu XML or script trait
            // writes sometimes include around `<filename>` paths.
            filename: tile.get("filename").map(Value::text).map(|s| s.trim_matches('"').to_string()).unwrap_or_default(),
            zoom: number(tile, "zoom", 100.0),
            tile: optional(tile, "tile"),
            cropx: optional(tile, "cropx"),
            cropy: optional(tile, "cropy"),
            texatlas: tile.get("texatlas").cloned(),
        }),
        "text" => Kind::Text(Text {
            string: tile.get("string").map(Value::text).unwrap_or_default(),
            zoom: text_zoom(tile),
            font: number(tile, "font", 0.0),
            justify: number(tile, "justify", 0.0),
            alignment: match symbol(tile, "justify").as_deref() {
                Some("center") => Alignment::Center,
                Some("right") => Alignment::Right,
                _ => Alignment::Left,
            },
            wrapwidth: optional(tile, "wrapwidth"),
        }),
        "hotrect" => Kind::Hotrect,
        "nif" => Kind::Nif(Nif {
            filename: tile.get("filename").map(Value::text).map(|s| s.trim_matches('"').to_string()).unwrap_or_default(),
            animation: tile.get("animation").map(|v| v.text().trim().to_string()).filter(|a| !a.is_empty()),
        }),
        "radial" => Kind::Radial,
        "window" => Kind::Window,
        "menu" => Kind::Menu,
        _ => Kind::Rect,
    }
}

fn place(tile: &Tile, kind: &Kind, parent: Context, measure: &Measure<'_>) -> Context {
    let mut rect = Rect {
        left: parent.rect.left + number(tile, "x", 0.0),
        top: parent.rect.top + number(tile, "y", 0.0),
        width: number(tile, "width", 0.0),
        height: number(tile, "height", 0.0),
    };
    if let Kind::Text(text) = kind {
        if tile.get("width").is_none() || tile.get("height").is_none() {
            let (w, h) = measure(text.font, &text.string, text.wrapwidth);
            rect.width = number(tile, "width", w);
            rect.height = number(tile, "height", h);
        }
        rect.left -= match text.alignment {
            Alignment::Left => 0.0,
            Alignment::Center => rect.width / 2.0,
            Alignment::Right => rect.width,
        };
    }
    Context {
        rect,
        depth: parent.depth + number(tile, "depth", 0.0),
        alpha: match kind {
            // A hotrect's own `alpha` is not passed to its children [hypothesis: every
            // vanilla text button is a hotrect of alpha 0 (text_box.xml) whose text sets
            // its own alpha, 128 or 255 by `target`, and the original shows those texts
            // (the message box's OK, the prompt's Ok and Cancel, the HUD prompt's verb on
            // the owner's screenshots); the list rows (list_box_template.xml) and the
            // list itself are alpha-0 hotrects over shown texts; the highlight box, alpha
            // 40, draws its lines at full strength (message-menu.md §2); T15a,
            // menu-xml.md §3.1.1].
            // [design] Gate this hypothesis with `tiles::interface_screen`: default
            // play, including mod HUD tiles, retains its pre-T15 alpha products.
            // Applying it unconditionally is a candidate for a separate PR.
            _ if tile.get(OWN_ALPHA).is_some_and(Value::truthy) => number(tile, "alpha", 255.0).clamp(0.0, 255.0),
            Kind::Hotrect if parent.t15 => parent.alpha,
            _ => parent.alpha * number(tile, "alpha", 255.0).clamp(0.0, 255.0) / 255.0,
        },
        visible: parent.visible && tile.get("visible").is_none_or(Value::truthy),
        clip: fnv_ui::input::window_clip(
            tile,
            if tile.get(fnv_ui::input::OUTSIDE_CLIP).is_some_and(Value::truthy) { parent.clip_above } else { parent.clip },
            parent.window,
            Rect::intersect,
        ),
        clip_above: parent.clip_above,
        window: parent.window,
        t15: parent.t15,
        locus: parent.locus,
    }
}

/// What a tile's children stand in: `context` is the tile's own, `above` its parent's.
fn children_context(tile: &Tile, is_rect: bool, mut context: Context, above: Context) -> Context {
    // [observed: FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla
    // FalloutNV.esm + BSAs, xNVSE 6.4.9, JIP LN 57.30, JohnnyGuitar 528, 1280x720
    // windowed, isolated staging copy] A `<rect>`'s own `alpha` is not passed to its
    // children regardless of `locus` or color traits (menu-xml.md §3.1.1).
    // [design] Apply this `<rect>` non-propagation in `layout_hud_overlay`
    // (`Locus::ExplicitFalse`, fixing HUD overlays such as Loot Menu for FNV, Nexus
    // `#61723`, `menus\prefabs\lootmenu\text_box.xml`, no DLL or source consulted) here
    // rather than in `place`, so a colored `<rect>`'s own `DrawItem.alpha` keeps its own
    // alpha (an `alpha=0` colored `<rect>` does not paint a solid box) while its children
    // inherit `above.alpha`. Standard `layout()` (`Locus::Additive`) and
    // `layout_by_locus()` (`Locus::Full`) vanilla menus remain unchanged.
    if is_rect && matches!(context.locus, Locus::ExplicitFalse) {
        context.alpha = above.alpha;
    }
    context.clip_above = context.clip;
    // Under `Locus::Full` (StartMenu / Mods pages), match `fnv_ui::input` (`by_locus`):
    // any `<clipwindow> 1` activates `context.window` so descendant `<clips> 1` tiles
    // opt into the ancestor clipwindow (applied in `place` via `window_clip`) rather
    // than self-clipping their own children to a collapsed self-rect. Standard
    // `Locus::Additive` menus and `Locus::ExplicitFalse` HUD overlays only activate
    // `context.window` when marked `CLIP_WINDOW_BY_CLIPS` (`clips_window_by_clips`).
    let by_locus = matches!(context.locus, Locus::Full);
    let sets_window = if by_locus { tile.get("clipwindow").is_some_and(Value::truthy) } else { fnv_ui::input::clips_window_by_clips(tile) };
    if sets_window {
        context.window = Some(context.clip.map_or(context.rect, |clip| clip.intersect(context.rect)));
    }
    // `clips`, or a `clipwindow` its menu turned on: the same rule as under the pointer.
    let clip_window_on = tile.get("clipwindow").is_some_and(Value::truthy) && tile.get(fnv_ui::input::CLIP_WINDOW_ON).is_some_and(Value::truthy);
    let clips_self = if by_locus && above.window.is_some() { clip_window_on } else { fnv_ui::input::clips_children(tile) };
    if clips_self {
        context.clip = Some(context.clip.map_or(context.rect, |clip| clip.intersect(context.rect)));
    }
    // A mark only a menu's model writes (`fnv_ui::input::NO_ORIGIN`), the same under the pointer.
    let no_locus = match context.locus {
        Locus::Additive => false,
        Locus::Full => !tile.get("locus").is_some_and(Value::truthy),
        Locus::ExplicitFalse => tile.get("locus").is_some_and(|value| !value.truthy()),
    };
    if no_locus || tile.get(fnv_ui::input::NO_ORIGIN).is_some_and(Value::truthy) {
        context.rect.left = above.rect.left;
        context.rect.top = above.rect.top;
    }
    context
}

/// [design] Lay out a live subtree in parent-first order, siblings stably sorted by
/// local depth. Ancestors outside root still contribute place, alpha, depth and clips.
/// Hidden items retain visible=false; menu/hotrect containers emit no item. A turned tile
/// keeps its unturned box in `rect` and its turn in `turn` ([`Turn`]).
/// `t15` is `tiles::interface_screen`'s switch gate for the hotrect-alpha hypothesis.
pub fn layout(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Vec<DrawItem> {
    layout_in(ui, root, measure, Context { t15, ..Default::default() }, false)
}

/// [`layout`] pruning hidden subtrees (`visible == false`) before measuring hidden text
/// or walking hidden descendants [design: `visible` is strictly monotonic downward].
pub fn layout_visible(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Vec<DrawItem> {
    layout_in(ui, root, measure, Context { t15, ..Default::default() }, true)
}

/// [`layout`] with the `locus` rule: a tile's `x` and `y` count from the nearest tile
/// above it whose `locus` is on (the menu's root has it), not from its parent's place
/// [documented: GetUIFloatInherited, "all parent tiles with an active locus" make up a
/// tile's place; observed: MCM's window, its `MCM` rect without `locus` and its background
/// copying that rect's `x` and `y`, stood at the rect's place in the original, the owner's
/// screenshots 2026-11-12, menu-xml.md §10.1]. Used for the start menu's Mods page only
/// (`super::mods`). The HUD mod overlay uses [`layout_hud_overlay`]. Other tile menus
/// keep [`layout`]'s rule until they are checked against it [design].
pub fn layout_by_locus(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Vec<DrawItem> {
    layout_in(ui, root, measure, Context { t15, locus: Locus::Full, ..Default::default() }, false)
}

/// [`layout_by_locus`] pruning hidden subtrees (`visible == false`) [design].
pub fn layout_by_locus_visible(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Vec<DrawItem> {
    layout_in(ui, root, measure, Context { t15, locus: Locus::Full, ..Default::default() }, true)
}

/// [design] The HUD mod overlay keeps additive placement unless a tile explicitly
/// turns off its locus. Its children then use the same origin as that tile.
pub(super) fn layout_hud_overlay(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Vec<DrawItem> {
    layout_in(ui, root, measure, Context { t15, locus: Locus::ExplicitFalse, ..Default::default() }, true)
}

/// [design] Lay out an isolated live subtree rooted at `root` without inheriting ancestor
/// offsets, clips, alpha, or hidden flags from tiles above `root` (used by projected-UI
/// painting so a subtree kept hidden in the main HUD can render into an off-screen target).
pub fn layout_isolated(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Vec<DrawItem> {
    if !ui.is_live(root) {
        return Vec::new();
    }
    walk_subtree(ui, root, Context { t15, ..Default::default() }, measure, true)
}

/// [design] A single tile's laid-out rectangle, inherited clip window and visibility,
/// including container tiles such as `<hotrect>` that [`layout`] skips emitting as
/// drawable items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileBox {
    pub rect: Rect,
    pub clip: Option<Rect>,
    pub visible: bool,
}

/// [design] Lay out one live tile (including `<hotrect>` containers) using the exact
/// ancestor walk of [`layout`]; returns `None` when the tile or any ancestor is not live.
pub fn tile_box(ui: &Ui, root: TileId, measure: &Measure<'_>, t15: bool) -> Option<TileBox> {
    tile_box_in(ui, root, measure, Context { t15, ..Default::default() })
}

/// [design] [`tile_box`] as [`layout_hud_overlay`] places a HUD mod tile (a tile's
/// `<locus> &false;` kept): where the drawing puts it.
pub(super) fn hud_overlay_box(ui: &Ui, root: TileId, measure: &Measure<'_>) -> Option<TileBox> {
    tile_box_in(ui, root, measure, Context { locus: Locus::ExplicitFalse, ..Default::default() })
}

fn tile_box_in(ui: &Ui, root: TileId, measure: &Measure<'_>, start: Context) -> Option<TileBox> {
    let tile = ui.tile(root);
    if !tile.live {
        return None;
    }
    let parent = ancestor_context(ui, root, measure, start)?;
    let context = place(tile, &kind(tile), parent, measure);
    Some(TileBox { rect: context.rect, clip: context.clip, visible: context.visible })
}

fn ancestor_context(ui: &Ui, root: TileId, measure: &Measure<'_>, start: Context) -> Option<Context> {
    let mut ancestors = Vec::new();
    let mut at = ui.tile(root).parent;
    while let Some(id) = at {
        ancestors.push(id);
        at = ui.tile(id).parent;
    }
    let mut context = start;
    for id in ancestors.into_iter().rev() {
        let tile = ui.tile(id);
        if !tile.live {
            return None;
        }
        let tile_kind = kind(tile);
        context = children_context(tile, matches!(tile_kind, Kind::Rect), place(tile, &tile_kind, context, measure), context);
    }
    Some(context)
}

fn layout_in(ui: &Ui, root: TileId, measure: &Measure<'_>, start: Context, visible_only: bool) -> Vec<DrawItem> {
    let Some(context) = ancestor_context(ui, root, measure, start) else {
        return Vec::new();
    };
    if visible_only && !context.visible {
        return Vec::new();
    }
    walk_subtree(ui, root, context, measure, visible_only)
}

fn walk_subtree(ui: &Ui, root: TileId, context: Context, measure: &Measure<'_>, visible_only: bool) -> Vec<DrawItem> {
    let mut out = Vec::new();
    let mut stack = vec![(root, context)];
    while let Some((id, parent)) = stack.pop() {
        let tile = ui.tile(id);
        if !tile.live {
            continue;
        }
        if visible_only && (!parent.visible || tile.get("visible").is_some_and(|v| !v.truthy())) {
            continue;
        }
        let kind = kind(tile);
        let is_rect = matches!(kind, Kind::Rect);
        let context = place(tile, &kind, parent, measure);
        // Leaf non-target `<hotrect>` tiles with explicit `<alpha>`, no `<filename>`, and either
        // their own `<systemcolor>`, explicit `<red>`/`<green>`/`<blue>`, or dark
        // `<brightness>0</brightness>` paint as filled boxes while ordinary unmarked highlight
        // hotrects keep drawing nothing until `HOTRECT_FILL`
        // [observed: FalloutNV.exe 1.4.0.525, 2026-12-08, menu-xml.md; design, #6785].
        let explicit_fill = matches!(kind, Kind::Hotrect)
            && tile.get("alpha").is_some()
            && tile.get("filename").is_none()
            && !tile.get("target").is_some_and(Value::truthy)
            && !tile.children.iter().any(|&c| ui.tile(c).live)
            && (tile.get("systemcolor").is_some()
                || tile.get("red").is_some()
                || tile.get("green").is_some()
                || tile.get("blue").is_some()
                || number(tile, "brightness", 255.0) == 0.0);
        let fill = matches!(kind, Kind::Hotrect) && (tile.get(HOTRECT_FILL).is_some_and(Value::truthy) || explicit_fill);
        if fill || !matches!(kind, Kind::Menu | Kind::Hotrect) {
            let alpha = if explicit_fill && !tile.get(OWN_ALPHA).is_some_and(Value::truthy) {
                parent.alpha * number(tile, "alpha", 255.0).clamp(0.0, 255.0) / 255.0
            } else {
                context.alpha
            };
            out.push(DrawItem {
                tile: id,
                kind,
                rect: context.rect,
                depth: context.depth,
                alpha,
                visible: context.visible,
                clip: context.clip,
                colour: Colour {
                    red: number(tile, "red", 255.0).clamp(0.0, 255.0),
                    green: number(tile, "green", 255.0).clamp(0.0, 255.0),
                    blue: number(tile, "blue", 255.0).clamp(0.0, 255.0),
                    brightness: number(tile, "brightness", 255.0),
                    systemcolor: optional(tile, "systemcolor"),
                    systemcolor_name: symbol(tile, "systemcolor"),
                },
                turn: turn(ui, tile),
            });
        }
        let parent = children_context(tile, is_rect, context, parent);
        let mut children = tile.children.clone();
        children.sort_by(|&a, &b| number(ui.tile(a), "depth", 0.0).total_cmp(&number(ui.tile(b), "depth", 0.0)));
        stack.extend(children.into_iter().rev().map(|id| (id, parent)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_ui::MemSource;

    fn tree(xml: &str) -> (Ui, TileId) {
        let src = MemSource::default().with("test.xml", xml);
        let mut ui = Ui::new();
        let root = ui.load_menu(&src, "test.xml").unwrap();
        ui.update();
        (ui, root)
    }

    fn unmeasured(_: f64, _: &str, _: Option<f64>) -> (f64, f64) {
        panic!("this tree needs no text measurement")
    }

    #[test]
    fn a_tile_outside_its_window_stays_inside_the_ones_above() {
        // [design] A window in a window: the mark skips the nearest only.
        let (mut ui, root) = tree(
            r#"<menu name="M"><rect name="Outer"><width>100</width><height>100</height><clips>&true;</clips>
              <rect name="Inner"><width>50</width><height>50</height><clips>&true;</clips>
                <image name="Beside"><x>50</x><width>20</width><height>20</height></image>
                <image name="In"><width>20</width><height>20</height></image>
              </rect></rect></menu>"#,
        );
        let beside = ui.find_tile("M/Outer/Inner/Beside").unwrap();
        let clip = |ui: &Ui, t: TileId| layout(ui, root, &unmeasured, true).into_iter().find(|i| i.tile == t).unwrap().clip.unwrap();
        assert_eq!(clip(&ui, beside).width, 50.0, "both windows");
        ui.set_trait(beside, fnv_ui::input::OUTSIDE_CLIP, Value::Num(1.0));
        ui.update();
        assert_eq!(clip(&ui, beside).width, 100.0, "the outer window still crops it");
        let inside = ui.find_tile("M/Outer/Inner/In").unwrap();
        assert_eq!(clip(&ui, inside).width, 50.0, "its neighbour keeps both");
    }

    #[test]
    fn text_scale_ignores_unmarked_zoom_and_defaults_non_positive_to_one() {
        let (ui, root) = tree(
            r#"
            <menu name="M">
                <text name="Plain"><string>25</string></text>
                <text name="Zero"><string>25</string><zoom>0</zoom></text>
                <text name="Scaled"><string>22 (+4)</string><zoom>75</zoom></text>
                <text name="Hidden"><string>25</string><zoom>0.1</zoom></text>
            </menu>"#,
        );
        let measure = |_: f64, s: &str, _: Option<f64>| (s.len() as f64 * 10.0, 20.0);
        let tile = |name: &str| ui.find_tile(&format!("M/{name}")).unwrap();
        assert_eq!(text_scale(&ui, tile("Plain"), &measure), 1.0);
        assert_eq!(text_scale(&ui, tile("Zero"), &measure), 1.0);
        assert_eq!(text_scale(&ui, tile("Scaled"), &measure), 1.0, "stock zoom 75, unmarked");
        assert_eq!(text_scale(&ui, tile("Hidden"), &measure), 1.0, "stock zoom 0.1, unmarked");
        let items = layout(&ui, root, &measure, true);
        let scaled = items.iter().find(|i| ui.tile(i.tile).name == "Scaled").unwrap();
        assert!((scaled.rect.width - 70.0).abs() < 1e-6);
        assert!((scaled.rect.height - 20.0).abs() < 1e-6);
    }

    #[test]
    fn text_scale_honors_zoom_only_on_engine_marked_condition_text() {
        let (mut ui, _root) = tree(
            r#"<menu name="InventoryMenu"><rect name="ConditionInfo"><rect name="ConditionMeter"><width>120</width><height>16</height></rect><text name="ConditionLabel"><string>45</string><zoom>80</zoom></text><text name="CI_TitleText"><string>CND</string><zoom>80</zoom></text></rect><text name="Stock"><string>H2O</string><zoom>75</zoom></text></menu>"#,
        );
        let measure = |_: f64, s: &str, _: Option<f64>| (s.len() as f64 * 10.0, 20.0);
        let label = ui.find_tile("InventoryMenu/ConditionInfo/ConditionLabel").unwrap();
        let title = ui.find_tile("InventoryMenu/ConditionInfo/CI_TitleText").unwrap();
        let stock = ui.find_tile("InventoryMenu/Stock").unwrap();
        assert_eq!(text_scale(&ui, label, &measure), 1.0, "unmarked until the engine stamps it");
        mark_zoom_scaled_texts(&mut ui, &[label, title, stock]);
        assert!(zoom_scaled_text(ui.tile(label)) && zoom_scaled_text(ui.tile(title)));
        assert!(!zoom_scaled_text(ui.tile(stock)));
        assert!((text_scale(&ui, label, &measure) - 0.8).abs() < 1e-9);
        assert!((text_scale(&ui, title, &measure) - 0.8).abs() < 1e-9);
        assert_eq!(text_scale(&ui, stock, &measure), 1.0, "stock zoom 75 stays full size");
        // A stock ConditionInfo (no mod-only ConditionLabel run) never earns the mark.
        let (mut ui, _root) = tree(
            r#"<menu name="InventoryMenu"><rect name="ConditionInfo"><rect name="ConditionMeter"><width>120</width></rect><text name="CI_TitleText"><string>CND</string><zoom>80</zoom></text></rect></menu>"#,
        );
        let title = ui.find_tile("InventoryMenu/ConditionInfo/CI_TitleText").unwrap();
        mark_zoom_scaled_texts(&mut ui, &[title]);
        assert!(!zoom_scaled_text(ui.tile(title)));
        assert_eq!(text_scale(&ui, title, &measure), 1.0);
    }

    #[test]
    fn a_hotrects_alpha_is_not_passed_to_its_children() {
        // [design] A text button's shape (text_box.xml): an alpha-0 hotrect over its text,
        // under a rect at half strength.
        let (ui, root) = tree(
            r#"<menu name="M"><rect name="R"><alpha>128</alpha>
          <hotrect name="H"><alpha>0</alpha><text name="T"><string>OK</string><width>20</width><height>10</height><alpha>255</alpha></text></hotrect>
          </rect></menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, true);
        let text = items.iter().find(|i| matches!(i.kind, Kind::Text(_))).unwrap();
        assert_eq!(text.alpha, 128.0);
        // [design] With T15 off, the same alpha-0 ancestor still hides the text.
        assert_eq!(layout(&ui, root, &unmeasured, false)[1].alpha, 0.0);
        let child = ui.find_tile("M/R/H/T").unwrap();
        assert_eq!(layout(&ui, child, &unmeasured, false)[0].alpha, 0.0);
        assert_eq!(layout(&ui, child, &unmeasured, true)[0].alpha, 128.0);
        // An alpha-0 hotrect alone over its text: the text drawn at full strength, shown.
        let (ui, root) = tree(
            r#"<menu name="M"><hotrect name="H"><alpha>0</alpha><text name="T"><string>OK</string><width>20</width><height>10</height></text></hotrect></menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, true);
        assert_eq!(items.len(), 1, "the hotrect itself draws nothing");
        assert_eq!((items[0].alpha, items[0].visible), (255.0, true));
    }

    #[test]
    fn tile_box_lays_out_hotrects_with_inherited_clip_and_visibility() {
        let (mut ui, _) = tree(
            r#"<menu name="M"><rect name="W"><x>10</x><y>20</y><width>200</width><height>120</height><clips>&true;</clips>
              <hotrect name="Bar"><x>5</x><y>6</y><width>18</width><height>90</height>
                <hotrect name="Marker"><y>12</y><width>18</width><height>24</height><visible>&false;</visible></hotrect>
              </hotrect>
            </rect></menu>"#,
        );
        let bar = ui.find_tile("M/W/Bar").unwrap();
        let marker = ui.find_tile("M/W/Bar/Marker").unwrap();
        assert!(layout(&ui, bar, &unmeasured, true).is_empty(), "hotrect emits no draw item");
        let bar_box = tile_box(&ui, bar, &unmeasured, true).expect("hotrect still lays out");
        assert_eq!(bar_box.rect, Rect { left: 15.0, top: 26.0, width: 18.0, height: 90.0 });
        assert_eq!(bar_box.clip, Some(Rect { left: 10.0, top: 20.0, width: 200.0, height: 120.0 }));
        assert!(bar_box.visible);
        let marker_box = tile_box(&ui, marker, &unmeasured, true).unwrap();
        assert_eq!(marker_box.rect, Rect { left: 15.0, top: 38.0, width: 18.0, height: 24.0 });
        assert!(!marker_box.visible);
        ui.unload_tile(marker);
        assert_eq!(tile_box(&ui, marker, &unmeasured, true), None, "dead tile is not laid out");
    }

    #[test]
    fn places_and_depth_add_through_containers_and_subtree_roots() {
        let (ui, root) = tree(
            r#"<menu name="M"><x>10</x><y>20</y><depth>-50</depth>
          <hotrect name="H"><x>3</x><y>4</y><depth>2</depth>
            <rect name="R"><x>5</x><y>6</y><width>30</width><height>40</height><depth>1</depth></rect>
          </hotrect></menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, false);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Rect);
        assert_eq!(items[0].rect, Rect { left: 18.0, top: 30.0, width: 30.0, height: 40.0 });
        assert_eq!(items[0].depth, -47.0);
        assert_eq!(layout(&ui, items[0].tile, &unmeasured, false), items);
    }

    #[test]
    fn parents_precede_children_and_sibling_depth_ties_keep_file_order() {
        let (ui, root) = tree(
            r#"<menu name="M">
          <rect name="Later"><depth>2</depth></rect>
          <rect name="First"><depth>-1</depth><rect name="Child"><depth>100</depth></rect></rect>
          <rect name="Tie1"/><rect name="Tie2"/>
        </menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, false);
        let names: Vec<_> = items.iter().map(|i| ui.tile(i.tile).name.as_str()).collect();
        assert_eq!(names, ["First", "Child", "Tie1", "Tie2", "Later"]);
        assert_eq!(items[1].depth, 99.0);
    }

    #[test]
    fn alpha_products_stay_unrounded_and_visibility_hides_descendants() {
        let (ui, root) = tree(
            r#"<menu name="M"><alpha>128</alpha><visible>&false;</visible>
          <rect name="R"><alpha>128</alpha><visible>&true;</visible>
            <image name="I"><alpha>128</alpha></image>
          </rect></menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, false);
        assert!((items[0].alpha - 128.0 * 128.0 / 255.0).abs() < 1e-10);
        assert!((items[1].alpha - 128.0_f64.powi(3) / 255.0_f64.powi(2)).abs() < 1e-10);
        assert!(items.iter().all(|i| !i.visible));
        assert_eq!(layout(&ui, items[1].tile, &unmeasured, false), items[1..]);
    }

    #[test]
    fn clips_apply_to_children_and_intersect_through_nested_clippers() {
        let (ui, root) = tree(
            r#"<menu name="M"><x>10</x><y>20</y><width>100</width><height>80</height><clips>&true;</clips>
          <rect name="R"><x>50</x><y>-10</y><width>80</width><height>40</height><clips>&true;</clips>
            <image name="I"><width>200</width><height>200</height></image>
          </rect>
          <rect name="Outside"><x>200</x><width>10</width><height>10</height><clips>1</clips><rect name="Empty"/></rect>
        </menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, false);
        assert_eq!(items[0].clip, Some(Rect { left: 10.0, top: 20.0, width: 100.0, height: 80.0 }));
        assert_eq!(items[1].clip, Some(Rect { left: 60.0, top: 20.0, width: 50.0, height: 30.0 }));
        assert_eq!(items[1].rect.width, 200.0);
        assert_eq!(items[3].clip.unwrap().width, 0.0);
        assert_eq!(layout(&ui, items[1].tile, &unmeasured, false), items[1..2]);
    }

    #[test]
    fn a_marked_tile_takes_no_alpha_from_above() {
        let xml = r#"<menu name="M"><image name="B"><alpha>51</alpha><width>9</width><height>9</height>
            <rect name="R"><image name="I"><alpha>127.5</alpha></image></rect></image></menu>"#;
        let (mut ui, root) = tree(xml);
        let alpha = |ui: &Ui, name: &str| layout(ui, root, &unmeasured, false).into_iter().find(|i| ui.tile(i.tile).name == name).unwrap().alpha;
        assert_eq!(alpha(&ui, "I"), 25.5, "unmarked, the product through the picture, 0 to 255");
        let r = ui.find_tile("M/B/R").unwrap();
        ui.set_trait(r, OWN_ALPHA, Value::Num(1.0));
        assert_eq!(alpha(&ui, "B"), 51.0, "the picture keeps its own");
        assert_eq!(alpha(&ui, "R"), 255.0, "the mark starts again at full strength");
        assert_eq!(alpha(&ui, "I"), 127.5, "under the mark, only what is below it");
    }

    /// A marked tile keeps its own place, and its children stand from where it stands.
    #[test]
    fn a_tile_marked_no_origin_gives_its_children_no_place() {
        let src = MemSource::default().with("n.xml", r#"<menu name="N"><rect name="Line"><x>11</x><y>23</y><hotrect name="Tab"><x>101</x><y>53</y><image name="Inner"><x>101</x><y>53</y></image></hotrect></rect></menu>"#);
        let mut ui = Ui::new();
        let menu = ui.load_menu(&src, "n.xml").unwrap();
        ui.update();
        let inner = ui.find_tile("N/Line/Tab/Inner").unwrap();
        let place = |ui: &Ui| layout(ui, menu, &|_, _, _| (0.0, 0.0), true).into_iter().find(|i| i.tile == inner).map(|i| (i.rect.left, i.rect.top));
        assert_eq!(place(&ui), Some((213.0, 129.0)), "unmarked, twice over");
        let tab = ui.find_tile("N/Line/Tab").unwrap();
        ui.set_trait(tab, fnv_ui::input::NO_ORIGIN, Value::Num(1.0));
        assert_eq!(place(&ui), Some((112.0, 76.0)));
        // From a subtree too: what stands above it counts the same.
        let from_tab = layout(&ui, tab, &|_, _, _| (0.0, 0.0), true);
        assert_eq!(from_tab.iter().find(|i| i.tile == inner).map(|i| (i.rect.left, i.rect.top)), Some((112.0, 76.0)));
    }

    #[test]
    fn scrollbar_children_are_visible() {
        // [design] A scrollbar as an image at alpha 0 over its pieces, the marker's alpha copied.
        let xml = r#"<menu name="M"><hotrect name="L"><alpha>0</alpha>
            <image name="lb_scrollbar"><alpha>0</alpha><_marker_alpha>255</_marker_alpha>
              <image name="scrollbar_vert_marker"><filename>m.dds</filename><alpha><copy src="parent()" trait="_marker_alpha"/></alpha></image>
            </image></hotrect></menu>"#;
        let (mut ui, root) = tree(xml);
        let marker = ui.find_tile("M/L/lb_scrollbar/scrollbar_vert_marker").unwrap();
        let alpha = |ui: &Ui| layout(ui, root, &unmeasured, true).into_iter().find(|i| i.tile == marker).unwrap().alpha;
        assert_eq!(alpha(&ui), 0.0, "unmarked, the image's alpha hides it");
        ui.set_trait(marker, OWN_ALPHA, Value::Num(1.0));
        assert_eq!(alpha(&ui), 255.0, "on the 0-255 scale, what `draw::pieces` divides by 255");
    }

    #[test]
    fn a_hotrect_draws_its_fill_only_when_marked() {
        let (mut ui, root) = tree(r#"<menu name="M"><hotrect name="H"><alpha>40</alpha><width>9</width><height>9</height><image name="I"/></hotrect></menu>"#);
        let h = ui.find_tile("M/H").unwrap();
        assert!(layout(&ui, root, &unmeasured, true).iter().all(|i| i.tile != h), "a hotrect draws nothing");
        ui.set_trait(h, HOTRECT_FILL, Value::Num(1.0));
        ui.set_trait(h, OWN_ALPHA, Value::Num(1.0));
        let items = layout(&ui, root, &unmeasured, true);
        let item = items.iter().find(|i| i.tile == h).unwrap();
        assert_eq!((item.alpha, &item.kind), (40.0, &Kind::Hotrect));
    }

    #[test]
    fn clipwindow_clips_hotrect_descendants() {
        let (mut ui, root) = tree(
            r#"<menu name="M"><hotrect name="W"><x>10</x><y>20</y><width>100</width><height>80</height><clipwindow>&true;</clipwindow>
            <text name="T"><string>t</string><y>-30</y><width>90</width><height>400</height></text>
          </hotrect></menu>"#,
        );
        // Not turned on: nothing is cropped, as in every menu that did not ask for it.
        let t = ui.find_tile("M/W/T").unwrap();
        let of = |ui: &Ui| layout(ui, root, &unmeasured, true).into_iter().find(|i| i.tile == t).unwrap();
        assert_eq!(of(&ui).clip, None);
        fnv_ui::input::mark_clip_windows(&mut ui, root);
        let item = of(&ui);
        assert_eq!(item.clip, Some(Rect { left: 10.0, top: 20.0, width: 100.0, height: 80.0 }));
        // The crop moves nothing: the text stands where its own `y` puts it.
        assert_eq!((item.rect.top, item.rect.height), (-10.0, 400.0));
    }

    #[test]
    fn clipwindow_intersects_clips_and_survives_subtree_layout() {
        let (mut ui, root) = tree(
            r#"<menu name="M"><rect name="C"><x>10</x><y>10</y><width>50</width><height>50</height><clips>&true;</clips>
            <hotrect name="W"><x>20</x><y>20</y><width>100</width><height>100</height><clipwindow>1</clipwindow>
              <image name="I"><width>500</width><height>500</height></image>
            </hotrect>
            <hotrect name="Off"><clipwindow>0</clipwindow><image name="J"><width>5</width><height>5</height></image></hotrect>
            <hotrect name="Apart"><x>500</x><width>9</width><height>9</height><clipwindow>1</clipwindow><image name="K"/></hotrect>
          </rect></menu>"#,
        );
        fnv_ui::input::mark_clip_windows(&mut ui, root);
        let items = layout(&ui, root, &unmeasured, true);
        let at = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name).unwrap();
        // The window's box less what the outer clip leaves of it.
        let both = Some(Rect { left: 30.0, top: 30.0, width: 30.0, height: 30.0 });
        assert_eq!(at("I").clip, both);
        // A false `clipwindow` adds nothing to the clip above it.
        assert_eq!(at("J").clip, Some(Rect { left: 10.0, top: 10.0, width: 50.0, height: 50.0 }));
        // A window outside the clip leaves nothing.
        assert_eq!(at("K").clip.unwrap().width, 0.0);
        // Laid out alone, the image still has both ancestors' crop.
        let i = at("I").tile;
        assert_eq!(layout(&ui, i, &unmeasured, true)[0].clip, both);
    }

    #[test]
    fn defaults_and_kind_inputs_are_preserved_without_loading_assets() {
        let (ui, root) = tree(
            r#"<menu name="M">
          <image name="Default"/>
          <image name="Set"><filename>pic.dds</filename><zoom>75</zoom><tile>2</tile><cropx>3</cropx><cropy>4</cropy>
            <texatlas>atlas.tai</texatlas><red>-1</red><green>128</green><blue>300</blue><brightness>160</brightness><systemcolor>7</systemcolor></image>
          <nif name="N"/><radial name="R"/><window name="W"><systemcolor>&hudmain;</systemcolor></window>
        </menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, false);
        let item = &items[0];
        assert_eq!(item.rect, Rect::default());
        assert_eq!((item.depth, item.alpha, item.visible, item.clip), (0.0, 255.0, true, None));
        assert_eq!(item.colour, Colour { red: 255.0, green: 255.0, blue: 255.0, brightness: 255.0, systemcolor: None, systemcolor_name: None });
        assert_eq!(item.kind, Kind::Image(Image { filename: String::new(), zoom: 100.0, tile: None, cropx: None, cropy: None, texatlas: None }));
        assert_eq!(
            items[1].kind,
            Kind::Image(Image { filename: "pic.dds".into(), zoom: 75.0, tile: Some(2.0), cropx: Some(3.0), cropy: Some(4.0), texatlas: Some(Value::Str("atlas.tai".into())) })
        );
        assert_eq!(items[1].colour, Colour { red: 0.0, green: 128.0, blue: 255.0, brightness: 160.0, systemcolor: Some(7.0), systemcolor_name: None });
        assert_eq!(items[2].kind, Kind::Nif(Nif::default()));
        assert_eq!(items[3].kind, Kind::Radial);
        assert_eq!(items[4].kind, Kind::Window);
        assert_eq!(items[4].colour.systemcolor_name.as_deref(), Some("hudmain"));
    }

    #[test]
    fn text_measures_missing_dimensions_and_anchors_named_justification() {
        let (ui, root) = tree(
            r#"<menu name="M"><x>100</x><y>20</y>
          <text name="Left"><string>abc</string><font>3</font><wrapwidth>60</wrapwidth><justify>&left;</justify></text>
          <text name="Center"><string>abc</string><width>40</width><justify>&center;</justify></text>
          <text name="Right"><string>abc</string><height>12</height><justify>&right;</justify></text>
          <text name="Explicit"><string>abc</string><width>0</width><height>0</height><justify>17</justify></text>
        </menu>"#,
        );
        let calls = std::cell::RefCell::new(Vec::new());
        let measure = |font, text: &str, wrap| {
            calls.borrow_mut().push((font, text.to_string(), wrap));
            (30.0, 10.0)
        };
        let items = layout(&ui, root, &measure, false);
        assert_eq!(*calls.borrow(), [(3.0, "abc".into(), Some(60.0)), (0.0, "abc".into(), None), (0.0, "abc".into(), None)]);
        assert_eq!(items[0].rect, Rect { left: 100.0, top: 20.0, width: 30.0, height: 10.0 });
        assert_eq!(items[1].rect, Rect { left: 80.0, top: 20.0, width: 40.0, height: 10.0 });
        assert_eq!(items[2].rect, Rect { left: 70.0, top: 20.0, width: 30.0, height: 12.0 });
        assert_eq!(items[3].rect, Rect { left: 100.0, top: 20.0, width: 0.0, height: 0.0 });
        let Kind::Text(text) = &items[3].kind else { panic!("expected text") };
        assert_eq!((text.justify, text.alignment), (17.0, Alignment::Left));
    }

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn an_unturned_tile_lays_out_as_one_without_the_traits() {
        // [design] Angle 0 with the axis traits, and no traits at all: the same items.
        let plain = r#"<menu name="M"><rect name="W"><x>5</x><y>7</y><width>60</width><height>40</height><clips>&true;</clips>
            <image name="A"><filename>a.dds</filename><x>3</x><y>4</y><width>20</width><height>10</height></image></rect></menu>"#;
        let zero = r#"<menu name="M"><rect name="W"><x>5</x><y>7</y><width>60</width><height>40</height><clips>&true;</clips>
            <image name="A"><filename>a.dds</filename><x>3</x><y>4</y><width>20</width><height>10</height>
              <rotateangle>0</rotateangle><rotateaxisx>10</rotateaxisx><rotateaxisy>5</rotateaxisy></image></rect></menu>"#;
        let (a, ra) = tree(plain);
        let (b, rb) = tree(zero);
        let (items_a, mut items_b) = (layout(&a, ra, &unmeasured, true), layout(&b, rb, &unmeasured, true));
        // Two trees: their tile ids differ, everything else is compared.
        assert_eq!(items_a.len(), items_b.len());
        for (x, y) in items_a.iter().zip(items_b.iter_mut()) {
            assert_eq!(a.tile(x.tile).name, b.tile(y.tile).name);
            y.tile = x.tile;
        }
        assert_eq!(items_a, items_b);
        assert!(items_b.iter().all(|i| i.turn.is_none()));
    }

    #[test]
    fn a_quarter_turn_about_a_corner_and_about_the_middle() {
        // [design, #6770] A 40 x 10 picture at (10, 20), turned a quarter (+pi / 2) counter-clockwise.
        let (mut ui, root) = tree(
            r#"<menu name="M"><image name="P"><filename>p.dds</filename><x>10</x><y>20</y><width>40</width><height>10</height>
              <rotateangle>1.5707963267948966</rotateangle></image></menu>"#,
        );
        let item = |ui: &Ui| layout(ui, root, &unmeasured, true).remove(0);
        let it = item(&ui);
        assert_eq!(it.rect, Rect { left: 10.0, top: 20.0, width: 40.0, height: 10.0 }, "the box is the unturned one");
        let turn = it.turn.expect("turned");
        assert_eq!(turn.pivot, (0.0, 0.0), "no axis traits: the top left");
        // About its top left (+pi/2 CCW): the right end swings up, the bottom edge swings right.
        let c = turn.corners(it.rect);
        assert!(close(c[0], (10.0, 20.0)) && close(c[1], (10.0, -20.0)) && close(c[2], (20.0, -20.0)) && close(c[3], (20.0, 20.0)), "{c:?}");
        assert!(close(turn.shift(40.0, 10.0), (-15.0, -25.0)), "a node turned about its middle is moved back onto the corner");
        // About its middle (the axis traits half its size, as the arrows'): the middle stays.
        let p = ui.find_tile("M/P").unwrap();
        ui.set_trait(p, "rotateaxisx", Value::Num(20.0));
        ui.set_trait(p, "rotateaxisy", Value::Num(5.0));
        ui.update();
        let it = item(&ui);
        let turn = it.turn.unwrap();
        assert!(close(turn.point(it.rect, (30.0, 25.0)), (30.0, 25.0)));
        let c = turn.corners(it.rect);
        assert!(close(c[0], (25.0, 45.0)) && close(c[2], (35.0, 5.0)), "{c:?}");
        assert!(close(turn.shift(40.0, 10.0), (0.0, 0.0)), "Bevy's own pivot, nothing to move");
        // About its left middle (the dotted lines'): that point stays, +pi/2 points up.
        ui.set_trait(p, "rotateaxisx", Value::Num(0.0));
        ui.update();
        let it = item(&ui);
        let turn = it.turn.unwrap();
        assert!(close(turn.point(it.rect, (10.0, 25.0)), (10.0, 25.0)));
        assert!(close(turn.point(it.rect, (50.0, 25.0)), (10.0, -15.0)));
    }

    #[test]
    fn a_turned_tile_keeps_the_unturned_clips_above_it_and_turns_nothing_else() {
        // [design] A turned picture under a clipping rect: the crop is the rect's own box;
        // the rect's turn (it has a child) and the picture's never reach other tiles.
        let (ui, root) = tree(
            r#"<menu name="M"><rect name="W"><x>100</x><y>50</y><width>80</width><height>60</height><clips>&true;</clips><rotateangle>1</rotateangle>
              <image name="P"><filename>p.dds</filename><x>-20</x><width>200</width><height>8</height><rotateangle>-0.5</rotateangle><rotateaxisy>4</rotateaxisy></image>
              <image name="Q"><filename>q.dds</filename><width>8</width><height>8</height></image></rect></menu>"#,
        );
        let items = layout(&ui, root, &unmeasured, true);
        let at = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name).unwrap();
        assert_eq!(at("W").turn, None, "a tile with children is not turned");
        assert_eq!(at("P").turn, Some(Turn { angle: -0.5, pivot: (0.0, 4.0) }));
        assert_eq!(at("P").clip, Some(Rect { left: 100.0, top: 50.0, width: 80.0, height: 60.0 }));
        assert_eq!(at("P").rect, Rect { left: 80.0, top: 50.0, width: 200.0, height: 8.0 });
        assert_eq!(at("Q").turn, None, "a sibling is not turned");
        // Laid out alone, the same turn.
        assert_eq!(layout(&ui, at("P").tile, &unmeasured, true)[0].turn, at("P").turn);
    }

    #[test]
    fn unloaded_subtrees_emit_nothing() {
        let (mut ui, root) = tree(r#"<menu name="M"><rect name="R"><image name="I"/></rect></menu>"#);
        let rect = ui.find_tile("M/R").unwrap();
        ui.unload_tile(rect);
        assert!(layout(&ui, root, &unmeasured, false).is_empty());
        assert!(layout(&ui, rect, &unmeasured, false).is_empty());
    }

    #[test]
    fn locus_full_clips_descendant_inside_clipwindow_clips_to_ancestor_without_self_clipping_children() {
        // An ancestor `<clipwindow> 1` container with a descendant `<clips> 1` row
        // (0-width, 36-tall) holding a text title and a dropdown list at y=36.
        let (ui, root) = tree(
            r#"<menu name="M">
              <hotrect name="ScrollWindow">
                <x>10</x><y>20</y><width>300</width><height>400</height><locus>1</locus><clipwindow>1</clipwindow>
                <rect name="ListContainer">
                  <locus>1</locus>
                  <hotrect name="ListRow">
                    <x>10</x><y>0</y><width>0</width><height>36</height><alpha>0</alpha><locus>1</locus><clips>1</clips>
                    <text name="RowTitle"><x>25</x><y>4</y><string>Entry Header</string></text>
                    <rect name="DropdownList">
                      <x>0</x><y>36</y><locus>1</locus>
                      <text name="DropdownItem"><x>25</x><y>0</y><string>Sub Entry</string></text>
                    </rect>
                  </hotrect>
                </rect>
              </hotrect>
            </menu>"#,
        );
        let measure = |_: f64, s: &str, _: Option<f64>| (s.len() as f64 * 10.0, 20.0);
        let items = layout_by_locus_visible(&ui, root, &measure, true);
        let expected_window = Some(Rect { left: 10.0, top: 20.0, width: 300.0, height: 400.0 });
        let at = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name).unwrap();
        assert_eq!(at("RowTitle").clip, expected_window, "RowTitle must inherit ancestor ScrollWindow clipwindow, not 0-width ListRow self-rect");
        assert_eq!(at("DropdownItem").clip, expected_window, "DropdownItem at y=36 must inherit ancestor ScrollWindow clipwindow, not be clipped by ListRow height=36");
        assert_eq!(at("RowTitle").rect.width, 120.0);
        assert_eq!(at("DropdownItem").rect.top, 56.0);
    }

    #[test]
    fn additive_and_hud_overlay_layouts_leave_unmarked_clipwindow_and_clips_unchanged() {
        let (ui, root) = tree(
            r#"<menu name="M">
              <hotrect name="ScrollWindow">
                <x>10</x><y>20</y><width>300</width><height>400</height><locus>1</locus><clipwindow>1</clipwindow>
                <rect name="ListContainer">
                  <locus>1</locus>
                  <hotrect name="ListRow">
                    <x>10</x><y>0</y><width>0</width><height>36</height><locus>1</locus><clips>1</clips>
                    <text name="RowTitle"><x>25</x><y>4</y><string>Entry Header</string></text>
                  </hotrect>
                  <text name="DirectClips"><x>5</x><y>5</y><clips>1</clips><string>Direct</string></text>
                </rect>
              </hotrect>
            </menu>"#,
        );
        let measure = |_: f64, s: &str, _: Option<f64>| (s.len() as f64 * 10.0, 20.0);
        let self_row_clip = Some(Rect { left: 20.0, top: 20.0, width: 0.0, height: 36.0 });

        for items in [layout(&ui, root, &measure, true), layout_hud_overlay(&ui, root, &measure, false)] {
            let at = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name).unwrap();
            // Unmarked `<clipwindow> 1` does NOT activate `context.window` outside `Locus::Full`,
            // so `<clips> 1` keeps self-clipping its children and DirectClips gets no ancestor window clip.
            assert_eq!(at("RowTitle").clip, self_row_clip);
            assert_eq!(at("DirectClips").clip, None);
        }
    }

    #[test]
    fn image_and_nif_filenames_trim_surrounding_double_quotes() {
        let (ui, root) = tree(
            r#"<menu name="M">
              <image name="QuotedImg"><filename>"Interface\Icons\PipboyImages\sample.dds"</filename></image>
              <image name="PlainImg"><filename>Interface\Icons\PipboyImages\plain.dds</filename></image>
              <nif name="QuotedNif"><filename>"Meshes\Interface\sample.nif"</filename></nif>
              <nif name="PlainNif"><filename>Meshes\Interface\plain.nif</filename></nif>
            </menu>"#,
        );
        let measure = |_: f64, _: &str, _: Option<f64>| (0.0, 0.0);
        let items = layout(&ui, root, &measure, true);
        let at = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name).unwrap();

        assert!(matches!(&at("QuotedImg").kind, Kind::Image(img) if img.filename == r"Interface\Icons\PipboyImages\sample.dds"));
        assert!(matches!(&at("PlainImg").kind, Kind::Image(img) if img.filename == r"Interface\Icons\PipboyImages\plain.dds"));
        assert!(matches!(&at("QuotedNif").kind, Kind::Nif(nif) if nif.filename == r"Meshes\Interface\sample.nif"));
        assert!(matches!(&at("PlainNif").kind, Kind::Nif(nif) if nif.filename == r"Meshes\Interface\plain.nif"));
    }

    #[test]
    fn leaf_non_target_hotrect_with_explicit_alpha_emits_fill_while_interactive_and_vanilla_hotrects_do_not() {
        let (ui, root) = tree(
            r#"<menu name="BarterMenu">
              <rect name="PanelBackground">
                <hotrect name="DarkBackground"><x>10</x><y>20</y><width>300</width><height>200</height><alpha>127.5</alpha><brightness>0</brightness></hotrect>
                <hotrect name="TintedBackground"><x>10</x><y>20</y><width>300</width><height>200</height><alpha>127.5</alpha><systemcolor>&hudmain;</systemcolor></hotrect>
                <hotrect name="RgbProbeLeaf"><x>10</x><y>20</y><width>120</width><height>40</height><red>255</red><green>0</green><blue>255</blue><alpha>255</alpha></hotrect>
                <hotrect name="VanillaHighlight"><x>10</x><y>20</y><width>300</width><height>200</height><alpha>255</alpha></hotrect>
                <hotrect name="Focus"><x>10</x><y>20</y><width>300</width><height>200</height><alpha>255</alpha><brightness>0</brightness><target>1</target></hotrect>
                <hotrect name="Row"><x>10</x><y>20</y><width>300</width><height>30</height><alpha>255</alpha><brightness>0</brightness>
                  <text name="Label"><string>Row</string></text>
                </hotrect>
                <hotrect name="OmittedAlpha"><x>10</x><y>20</y><width>300</width><height>200</height><brightness>0</brightness></hotrect>
              </rect>
            </menu>"#,
        );
        let measure = |_: f64, _: &str, _: Option<f64>| (20.0, 20.0);
        let items = layout(&ui, root, &measure, true);
        let names: Vec<&str> = items.iter().map(|i| ui.tile(i.tile).name.as_str()).collect();
        assert!(names.contains(&"DarkBackground"), "dark explicit-alpha leaf hotrect must paint: {names:?}");
        assert!(names.contains(&"TintedBackground"), "systemcolor explicit-alpha leaf hotrect must paint: {names:?}");
        assert!(names.contains(&"RgbProbeLeaf"), "explicit-RGB explicit-alpha leaf hotrect must paint: {names:?}");
        assert!(!names.contains(&"VanillaHighlight"), "unmarked vanilla highlight hotrect must not paint: {names:?}");
        assert!(!names.contains(&"Focus"), "target hotrect must not paint: {names:?}");
        assert!(!names.contains(&"Row"), "parent hotrect must not paint: {names:?}");
        assert!(!names.contains(&"OmittedAlpha"), "omitted-alpha hotrect must not paint: {names:?}");
    }

    #[test]
    fn hud_overlay_rect_alpha_does_not_propagate_to_children() {
        let (ui, root) = tree(
            r#"<menu name="M">
              <rect name="UncoloredLocusOn">
                <locus>1</locus><alpha>0</alpha>
                <text name="UncoloredText"><string>Label</string></text>
                <image name="UncoloredImg"><filename>icon.dds</filename></image>
              </rect>
              <rect name="ColoredLocusOn">
                <locus>1</locus><red>255</red><green>0</green><blue>0</blue><alpha>0</alpha>
                <text name="ColoredText"><string>Label</string></text>
                <image name="ColoredImg"><filename>icon.dds</filename></image>
              </rect>
              <rect name="LocusOff">
                <locus>0</locus><alpha>0</alpha>
                <text name="LocusOffText"><string>Label</string></text>
                <image name="LocusOffImg"><filename>icon.dds</filename></image>
              </rect>
              <rect name="ChildOwnAlpha">
                <locus>1</locus><alpha>0</alpha>
                <text name="HalfText"><alpha>128</alpha><string>Half</string></text>
                <image name="ZeroImg"><alpha>0</alpha><filename>icon.dds</filename></image>
              </rect>
              <rect name="HiddenRect">
                <locus>1</locus><alpha>0</alpha><visible>0</visible>
                <text name="HiddenText"><string>Hidden</string></text>
                <image name="HiddenImg"><filename>icon.dds</filename></image>
              </rect>
            </menu>"#,
        );
        let measure = |_: f64, _: &str, _: Option<f64>| (40.0, 20.0);
        let items = layout_hud_overlay(&ui, root, &measure, false);
        let find = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name);
        let at = |name: &str| find(name).unwrap_or_else(|| panic!("missing {name}"));

        // Uncolored rect (locus=1, alpha=0) preserves children at 255.
        assert_eq!(at("UncoloredText").alpha, 255.0);
        assert_eq!(at("UncoloredImg").alpha, 255.0);

        // Colored rect (alpha=0) keeps its own alpha=0 (so it does not paint a solid box)
        // while still preserving its children at 255.
        assert_eq!(at("ColoredLocusOn").alpha, 0.0);
        assert_eq!(at("ColoredText").alpha, 255.0);
        assert_eq!(at("ColoredImg").alpha, 255.0);

        // locus=0 rect (alpha=0) also preserves children at 255.
        assert_eq!(at("LocusOffText").alpha, 255.0);
        assert_eq!(at("LocusOffImg").alpha, 255.0);

        // Child's own alpha still applies.
        assert_eq!(at("HalfText").alpha, 128.0);
        assert_eq!(at("ZeroImg").alpha, 0.0);

        // visible=0 on the rect still hides its children.
        assert!(find("HiddenRect").is_none());
        assert!(find("HiddenText").is_none());
        assert!(find("HiddenImg").is_none());

        // Ancestor rect above the layout root also does not propagate alpha=0.
        let child_root = ui.find_tile("M/UncoloredLocusOn/UncoloredText").unwrap();
        let sub_items = layout_hud_overlay(&ui, child_root, &measure, false);
        assert_eq!(sub_items.len(), 1);
        assert_eq!(sub_items[0].alpha, 255.0);
    }

    #[test]
    fn additive_and_full_locus_layouts_keep_rect_alpha_propagation_unchanged() {
        let (ui, root) = tree(
            r#"<menu name="M">
              <rect name="Box">
                <locus>1</locus><alpha>0</alpha>
                <text name="ChildText"><string>Label</string></text>
                <image name="ChildImg"><filename>icon.dds</filename></image>
              </rect>
            </menu>"#,
        );
        let measure = |_: f64, _: &str, _: Option<f64>| (40.0, 20.0);
        for items in [layout(&ui, root, &measure, false), layout(&ui, root, &measure, true), layout_by_locus(&ui, root, &measure, false), layout_by_locus(&ui, root, &measure, true)] {
            let at = |name: &str| items.iter().find(|i| ui.tile(i.tile).name == name).unwrap();
            assert_eq!(at("ChildText").alpha, 0.0);
            assert_eq!(at("ChildImg").alpha, 0.0);
        }
    }
}
