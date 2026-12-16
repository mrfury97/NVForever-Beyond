//! The overlay's panel: a column of rows, the label left and the value right-aligned, on
//! a faint dark backing with a thin dim bracket on its outer side, in the manner of the
//! HUD's bracket frames [design: issue #1868].
//!
//! The text is the game's font 7 (`baked-in_monofonto_large.fnt`, the HUD's corner
//! messages' font) set as glyphs of its texture as the HUD sets it
//! (`nvf_play::interface::set_line`), at [`TEXT_SCALE`] of the HUD's size and the UI
//! scale, or in the sharp font as the HUD while the Menu Font row says Sharp
//! (`nvf_play::vector_font::screen_face`); without the game's font (no game data) Bevy's
//! own font stands in, in the same layout. Labels are drawn dim and values full in the HUD's colour
//! (`nvf_play::interface::amber`, so the settings' HUD colour holds here too); a row that
//! warns gets its label at full brightness and a `!` mark beside it, never another
//! colour [design: issue #1868].
//!
//! The frame graph row is one image node across the panel's inner width
//! ([`GRAPH_PITCHES`] rows high), tinted in the value's brightness of the HUD's colour;
//! its pixels are `super::graph`'s, as many as the node covers on screen
//! ([`graph_pixels`]), so its line stays one pixel thin.
//!
//! Lengths are the interface's units (960 to the view's height, `nvf_play::interface::u`).

use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use fnv_font::{code_of, Font, Line, Placed};
use nvf_assets::GameData;
use nvf_play::interface::{amber, bc_supported, face, font_units, line_base, plain_font, set_line, u, ui_scale, units_at, Face, FONT_FILES};

use super::readings::Row;

/// Above every menu, the HUD (`nvf_play::interface::TOP_MENU_Z` is 107) and the loading
/// screen (200, `nvf_play::loading`), so a load's frame rate can be read too.
const Z: i32 = 201;

/// The overlay's text against the HUD's font 7, which is drawn for messages that are
/// read once: smaller, so five rows stay in a corner [design].
const TEXT_SCALE: f32 = 0.6;

/// The panel's padding (across, down), the room between the label column and the values,
/// and between a label and its mark, in the text's units [design]. The bracket's side gets
/// [`PAD_BRACKET`] instead, so the values keep clear of its line.
const PAD: (f32, f32) = (14.0, 6.0);
const PAD_BRACKET: f32 = 26.0;
const GAP: f32 = 18.0;
const MARK_GAP: f32 = 6.0;
/// The mark of a row that warns.
pub(super) const MARK: &str = "!";

/// The backing's darkness: faint, so the world shows through [design: issue #1868, 35-40 %].
const BACKING: f32 = 0.38;
/// Brightnesses (0 to 255, as `amber` takes them) of the labels, the values and the
/// bracket [design].
const LABEL: f32 = 185.0;
const VALUE: f32 = 255.0;
const BRACKET: f32 = 170.0;
/// The bracket's line and the short arms it turns in with at the top and the bottom, in
/// the text's units [design].
const BRACKET_LINE: f32 = 2.0;
const BRACKET_ARM: f32 = 14.0;

/// From the view's top and right edge, in the HUD's units at the UI scale
/// [design].
const EDGE: (f32, f32) = (12.0, 16.0);

/// The frame graph row's height, in text rows [design: tall enough for a spike to read,
/// short enough for a corner].
const GRAPH_PITCHES: f32 = 1.6;
/// The graph image's least and greatest size in pixels (a sanity bound for odd views).
const GRAPH_PX: (u32, u32) = (8, 2048);

/// The panel's root, despawned with its rows when the panel is set again.
#[derive(Component)]
pub(super) struct PanelRoot;

/// What the panel is drawn with: font 7 (or its stand-in), in the sharp font while the Menu
/// Font row says Sharp (`nvf_play::vector_font::screen_face`).
pub(super) struct Kit {
    face: Face,
    /// Whether there was game data to read the font from; a kit made without it is made
    /// again once the data is there.
    pub(super) had_data: bool,
    /// The letters it was made in (`nvf_play::vector_font::letters`): made again on a change.
    pub(super) letters: u32,
    mark_width: f32,
    /// Where the rows' letters stand under their tops: font 7's, in either letters, so the
    /// sharp ones stand on the game's line.
    base: f32,
}

impl Kit {
    pub(super) fn load(data: Option<&GameData>, images: &mut Assets<Image>, formats: Option<&CompressedImageFormatSupport>) -> Kit {
        // Font 7 [documented: Fallout_default.ini `sFontFile_7`]; the stand-in as the
        // corner messages' (`nvf_play::corner_messages`).
        let letters = nvf_play::vector_font::letters();
        let raster = face(FONT_FILES[6], plain_font(36.0, 17.0), data, images, bc_supported(formats));
        let base = line_base(&raster);
        let face = nvf_play::vector_font::screen_face(raster, FONT_FILES[6], images);
        let mark_width = face.font.width(MARK);
        Kit { had_data: data.is_some(), letters, face, mark_width, base }
    }

    /// Whether lines are set in the face (the game's glyphs or the sharp font), not Bevy's
    /// stand-in font.
    fn set(&self) -> bool {
        self.face.image.is_some() || self.face.vector.is_some()
    }
}

/// The rows' values set with even-width figures, and the label column: the widest label
/// shown, then room for the mark.
pub(super) struct Measured {
    values: Vec<Line>,
    label_column: f32,
}

/// Measure `rows` and grow `width`, the widest the panel was in this showing (the text's
/// units), to them: it never shrinks, so the backing does not jump as the numbers change.
pub(super) fn measure(kit: &Kit, rows: &[Row], width: &mut f32) -> Measured {
    let font = &kit.face.font;
    // Sharp: each value as the sharp letters draw it ([`sharp_value`]); the game's font sets
    // them with even-width figures ([`tabular`]).
    let values: Vec<_> = rows.iter().map(|r| match &kit.face.vector { Some(v) => sharp_value(font, v.shift, &r.value), None => tabular(font, &r.value) }).collect();
    let widest = values.iter().map(|l| l.width).fold(0.0, f32::max);
    let label_width = rows.iter().map(|r| font.width(r.label)).fold(0.0, f32::max);
    let label_column = label_width + MARK_GAP + kit.mark_width;
    if !rows.is_empty() {
        *width = width.max(label_column + GAP + widest + PAD.0 + PAD_BRACKET);
    }
    Measured { values, label_column }
}

/// The frame graph's size in pixels on a view `view_height` pixels high, for a panel
/// `width` text units wide: the panel's inner width by [`GRAPH_PITCHES`] rows.
pub(super) fn graph_pixels(kit: &Kit, width: f32, view_height: u32) -> (u32, u32) {
    // `u`: a unit is 1/960 of the view's height times the scale.
    let px = view_height as f32 / 960.0 * ui_scale() * TEXT_SCALE;
    let side = |units: f32| ((units * px).round().max(0.0) as u32).clamp(GRAPH_PX.0, GRAPH_PX.1);
    (side(width - PAD.0 - PAD_BRACKET), side(kit.face.font.size * GRAPH_PITCHES))
}

/// Minimum pixel gap kept between the overlay panel rectangle and any visible touch
/// HUD control [design, #7982].
const PANEL_OBSTACLE_MARGIN_PX: f32 = 6.0;

/// Default top-right panel offset in viewport-height percent (`Val::Vh`) for `ui_scale`.
pub(crate) fn default_offset_vh(scale: f32) -> (f32, f32) {
    (EDGE.0 * scale / 9.6, EDGE.1 * scale / 9.6)
}

/// Exact panel footprint `(width_px, height_px)` in logical window pixels.
pub(super) fn panel_footprint_px(
    kit: &Kit,
    rows: &[Row],
    width: f32,
    scale: f32,
    view_size: Vec2,
) -> Vec2 {
    if rows.is_empty() || view_size.y <= 0.0 {
        return Vec2::ZERO;
    }
    let pitch = kit.face.font.size;
    let height_units = 2.0 * PAD.1
        + rows
            .iter()
            .map(|r| if r.graph { pitch * GRAPH_PITCHES } else { pitch })
            .sum::<f32>();
    // `u()` converts both `min_width` and row heights via `Val::Vh` against `view_size.y`.
    let px_per_text_unit = (view_size.y / 960.0) * scale * TEXT_SCALE;
    Vec2::new(width * px_per_text_unit, height_units * px_per_text_unit)
}

fn rect_from_min_size(min: Vec2, size: Vec2) -> Rect {
    Rect::from_corners(min, min + size)
}

/// Compute the exact panel footprint `(width_px, height_px)` via production font metrics,
/// row formatting, and `measure` for tests [#7982].
#[cfg(test)]
pub(crate) fn measured_panel_footprint_px(
    readings: &super::readings::Readings,
    row_flags: super::readings::Rows,
    scale: f32,
    view_size: Vec2,
) -> Vec2 {
    let mut images = Assets::<Image>::default();
    let kit = Kit::load(None, &mut images, None);
    let rows = super::readings::rows(readings, &row_flags);
    let mut width = 0.0_f32;
    let _ = measure(&kit, &rows, &mut width);
    panel_footprint_px(&kit, &rows, width, scale, view_size)
}

/// Bounding rectangle of the overlay panel in logical window pixels when anchored at
/// `(top_vh, right_vh)`.
pub(crate) fn panel_rect_from_offset_vh(
    top_vh: f32,
    right_vh: f32,
    panel_size_px: Vec2,
    view_size: Vec2,
) -> Rect {
    let top = top_vh * 0.01 * view_size.y;
    let right = right_vh * 0.01 * view_size.y;
    let left = (view_size.x - right - panel_size_px.x).max(0.0);
    rect_from_min_size(Vec2::new(left, top), panel_size_px)
}

fn rect_overlaps_any(candidate: Rect, obstacles: &[Rect]) -> bool {
    obstacles.iter().any(|o| !candidate.intersect(*o).is_empty())
}

fn overlap_area_sum(candidate: Rect, obstacles: &[Rect]) -> f32 {
    obstacles
        .iter()
        .map(|o| {
            let i = candidate.intersect(*o);
            if i.is_empty() { 0.0 } else { i.width() * i.height() }
        })
        .sum()
}

fn offset_vh_from_left_top(
    left: f32,
    top: f32,
    panel_size_px: Vec2,
    view_size: Vec2,
) -> (f32, f32) {
    let top_vh = (top / view_size.y) * 100.0;
    let right_px = (view_size.x - left - panel_size_px.x).max(0.0);
    let right_vh = (right_px / view_size.y) * 100.0;
    (top_vh, right_vh)
}

/// Place the full `panel_size_px` overlay cleanly without colliding with any visible touch
/// `obstacles`, preserving the exact `(EDGE.0, EDGE.1)` desktop anchor whenever possible.
pub(crate) fn resolve_panel_offset(
    panel_size_px: Vec2,
    scale: f32,
    view_size: Vec2,
    obstacles: &[Rect],
) -> (f32, f32) {
    let default_vh = default_offset_vh(scale);
    if obstacles.is_empty()
        || view_size.x <= 0.0
        || view_size.y <= 0.0
        || panel_size_px.x <= 0.0
        || panel_size_px.y <= 0.0
    {
        return default_vh;
    }

    let default_rect = panel_rect_from_offset_vh(default_vh.0, default_vh.1, panel_size_px, view_size);
    if !rect_overlaps_any(default_rect, obstacles) {
        return default_vh;
    }

    let top0 = default_rect.min.y;
    let left0 = default_rect.min.x;
    let max_left = (view_size.x - panel_size_px.x).max(0.0);
    let max_top = (view_size.y - panel_size_px.y).max(0.0);
    let edge_pad = 4.0_f32.min(max_left).min(max_top);

    // 1. Keep right alignment below obstructing top-right touch controls as long as the full
    //    panel stays in the upper quadrant above mid-screen action/look controls.
    let upper_limit = (view_size.y * 0.48).min(max_top + panel_size_px.y - edge_pad);
    let mut below_tops: Vec<f32> = obstacles
        .iter()
        .filter(|o| o.max.x > left0 && o.min.x < default_rect.max.x)
        .map(|o| o.max.y + PANEL_OBSTACLE_MARGIN_PX)
        .filter(|&top| top >= top0 && top + panel_size_px.y <= upper_limit)
        .collect();
    below_tops.sort_by(f32::total_cmp);
    for top in below_tops {
        let cand = rect_from_min_size(Vec2::new(left0, top), panel_size_px);
        if !rect_overlaps_any(cand, obstacles) {
            return offset_vh_from_left_top(left0, top, panel_size_px, view_size);
        }
    }

    // 2. Shift horizontally along the top edge into the open band left of V.A.T.S. (e.g., for
    //    presets like claw/controller or tall panels where below-top hits Aim/Reload).
    let mut top_lefts: Vec<f32> = obstacles
        .iter()
        .filter(|o| o.min.y < top0 + panel_size_px.y && o.max.y > top0)
        .flat_map(|o| [o.min.x - PANEL_OBSTACLE_MARGIN_PX - panel_size_px.x, o.max.x + PANEL_OBSTACLE_MARGIN_PX])
        .chain(std::iter::once((view_size.x - panel_size_px.x) * 0.5))
        .filter(|&left| left >= edge_pad && left <= max_left - edge_pad)
        .collect();
    // Prefer the rightmost collision-free spot along the top edge.
    top_lefts.sort_by(|a, b| b.total_cmp(a));
    for left in top_lefts {
        let cand = rect_from_min_size(Vec2::new(left, top0), panel_size_px);
        if !rect_overlaps_any(cand, obstacles) {
            return offset_vh_from_left_top(left, top0, panel_size_px, view_size);
        }
    }

    // 3. General 2D obstacle-boundary search for crowded custom layouts.
    let mut xs = vec![left0.clamp(0.0, max_left), ((view_size.x - panel_size_px.x) * 0.5).clamp(0.0, max_left), edge_pad, max_left - edge_pad];
    let mut ys = vec![top0.clamp(0.0, max_top), edge_pad, max_top - edge_pad];
    for o in obstacles {
        xs.push((o.min.x - PANEL_OBSTACLE_MARGIN_PX - panel_size_px.x).clamp(0.0, max_left));
        xs.push((o.max.x + PANEL_OBSTACLE_MARGIN_PX).clamp(0.0, max_left));
        ys.push((o.max.y + PANEL_OBSTACLE_MARGIN_PX).clamp(0.0, max_top));
        ys.push((o.min.y - PANEL_OBSTACLE_MARGIN_PX - panel_size_px.y).clamp(0.0, max_top));
    }

    let mut best_clear: Option<(f32, f32, f32)> = None;
    let mut best_fallback: Option<(f32, f32, f32)> = None;
    for &y in &ys {
        for &x in &xs {
            let cand = rect_from_min_size(Vec2::new(x, y), panel_size_px);
            let dist = (y - top0).abs() + 0.25 * (left0 - x).abs();
            if !rect_overlaps_any(cand, obstacles) {
                if best_clear.is_none_or(|(best_d, _, _)| dist < best_d) {
                    best_clear = Some((dist, x, y));
                }
            } else {
                let area = overlap_area_sum(cand, obstacles);
                if best_fallback.is_none_or(|(best_a, _, _)| area < best_a) {
                    best_fallback = Some((area, x, y));
                }
            }
        }
    }
    let (left, top) = best_clear
        .map(|(_, x, y)| (x, y))
        .or_else(|| best_fallback.map(|(_, x, y)| (x, y)))
        .unwrap_or((left0, top0));
    offset_vh_from_left_top(left, top, panel_size_px, view_size)
}

/// Spawn the panel of `rows` at `(offset_vh.0, offset_vh.1)` from top and right, `width`
/// wide ([`measure`]); the graph row shows `graph`.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn(
    commands: &mut Commands,
    kit: &Kit,
    rows: &[Row],
    measured: &Measured,
    width: f32,
    graph: Option<Handle<Image>>,
    offset_vh: (f32, f32),
    images: &mut Assets<Image>,
) {
    if rows.is_empty() {
        return;
    }
    let _text = units_at(ui_scale() * TEXT_SCALE);
    let font = &kit.face.font;
    let Measured { values, label_column } = measured;
    let label_column = *label_column;
    let pitch = font.size;
    let base = kit.base;
    let node = Node {
        position_type: PositionType::Absolute,
        top: Val::Vh(offset_vh.0),
        flex_direction: FlexDirection::Column,
        padding: UiRect { left: u(PAD.0), right: u(PAD_BRACKET), top: u(PAD.1), bottom: u(PAD.1) },
        right: Val::Vh(offset_vh.1),
        min_width: u(width),
        ..default()
    };
    // Sharp: the bracket in vector with the dark glow and the backing baked on its pixels, at
    // the panel's own faint darkness ([`sharp_bracket`]) [design:
    // "check all box UIs and make sure they have their Sharp font version"]. The game's font
    // keeps upstream's fill and lines.
    let sharp = nvf_play::vector_menu::on();
    let backing = if sharp { Color::NONE } else { Color::BLACK.with_alpha(BACKING) };
    commands.spawn((PanelRoot, node, BackgroundColor(backing), GlobalZIndex(Z), Pickable::IGNORE)).with_children(|panel| {
        if sharp {
            // In the HUD's units, so its line is the HUD's (`nvf_play::vector_hud::LINE`).
            let _hud = units_at(ui_scale());
            let (w, h) = (width * TEXT_SCALE, panel_height(rows, pitch) * TEXT_SCALE);
            nvf_play::vector_menu::spawn_shaded(panel, &sharp_bracket(w, h), 0.0, 0.0, amber(BRACKET), Color::BLACK.with_alpha(BACKING), images);
        } else {
            bracket(panel);
        }
        for (row, value) in rows.iter().zip(values) {
            if row.graph {
                // Across the inner width, given outright: a percentage of the panel, whose
                // width comes from its content, resolved against the whole view and
                // stretched the panel across the screen [design].
                let node = Node { width: u(width - PAD.0 - PAD_BRACKET), height: u(pitch * GRAPH_PITCHES), ..default() };
                match &graph {
                    Some(image) => panel.spawn((node, ImageNode { color: amber(VALUE), image_mode: NodeImageMode::Stretch, ..ImageNode::new(image.clone()) })),
                    None => panel.spawn(node),
                };
                continue;
            }
            let line = Node { flex_direction: FlexDirection::Row, justify_content: JustifyContent::SpaceBetween, column_gap: u(GAP), height: u(pitch), ..default() };
            panel.spawn(line).with_children(|line| {
                let label = if row.warn { amber(VALUE) } else { amber(LABEL) };
                line.spawn(Node { width: u(label_column), height: u(pitch), ..default() }).with_children(|cell| {
                    text(cell, kit, row.label, 0.0, base, label);
                    if row.warn {
                        text(cell, kit, MARK, label_column - kit.mark_width, base, amber(VALUE));
                    }
                });
                line.spawn(Node { width: u(value.width), height: u(pitch), ..default() }).with_children(|cell| {
                    if kit.set() {
                        set_line(cell, &kit.face, value, 0.0, base, amber(VALUE));
                    } else {
                        stand_in(cell, kit, &row.value, 0.0, base, amber(VALUE));
                    }
                });
            });
        }
    });
}

/// `s` set with even-width figures: each digit, and each space (the values are padded
/// with spaces to their usual width), takes the room of the font's widest digit, its glyph
/// centred in it. Font 7's digits are not all as wide (its `1` is narrower), so a value
/// set as the font sets it would shift as its digits change [design: issue #1868].
fn tabular(font: &Font, s: &str) -> Line {
    let cell = (b'0'..=b'9').map(|c| font.glyph(c).advance()).fold(0.0, f32::max);
    let mut line = Line::default();
    for c in s.chars() {
        let code = code_of(c);
        let advance = font.glyph(code).advance();
        if c.is_ascii_digit() || c == ' ' {
            line.glyphs.push(Placed { code, ch: c, x: line.width + (cell - advance) / 2.0 });
            line.width += cell;
        } else {
            line.glyphs.push(Placed { code, ch: c, x: line.width });
            line.width += advance;
        }
    }
    line
}

/// `s` as the sharp letters draw it, measured in their face (`font`, the sharp font's table,
/// `nvf_play::vector_font::screen_face`): a sharp line is drawn as its words and spaces
/// (`fnv_font::Line::text_spaced`), not glyph by glyph at its places, so the value is set as
/// that text, and its width is the text's and `shift` more, as far right of its place as a
/// sharp line is drawn (`nvf_play::interface::VectorFace::shift`). [`tabular`]'s even-width
/// cells measured the value narrower than it was drawn: each padding space, a figure wide
/// there, came out as up to three of the face's spaces, and the shift was not counted, so the
/// frame rate row ran past the panel's right edge and its bracket [design:
/// "the Framerate monitor box/text does not fit correctly"]. Now the value ends
/// [`PAD_BRACKET`] before the panel's right edge, as the label starts [`PAD`] and the same
/// shift after its left edge.
fn sharp_value(font: &Font, shift: f32, s: &str) -> Line {
    let mut line = font.lines(s, None).into_iter().next().unwrap_or_default();
    line.width += shift;
    line
}

/// A line of text in a cell: the game's glyphs, or the stand-in's text.
fn text(cell: &mut ChildSpawnerCommands, kit: &Kit, s: &str, x: f32, base: f32, color: Color) {
    if kit.set() {
        let line = kit.face.font.lines(s, None).into_iter().next().unwrap_or_default();
        set_line(cell, &kit.face, &line, x, base, color);
    } else {
        stand_in(cell, kit, s, x, base, color);
    }
}

/// Bevy's font in place of the game's, its spaces kept (`nvf_play::interface::set_line`'s
/// own stand-in drops them, and the values are padded with spaces).
fn stand_in(cell: &mut ChildSpawnerCommands, kit: &Kit, s: &str, x: f32, base: f32, color: Color) {
    let size = kit.face.font.size * 0.75;
    cell.spawn(Node { position_type: PositionType::Absolute, left: u(x), top: u(base - size), ..default() }).with_children(|n| {
        n.spawn((Text::new(s), TextFont { font_size: font_units(size), ..default() }, TextLayout::no_wrap(), TextColor(color)));
    });
}

/// The panel's height in the text's units: its padding and its rows, `pitch` each, the
/// frame graph's [`GRAPH_PITCHES`] of them.
fn panel_height(rows: &[Row], pitch: f32) -> f32 {
    2.0 * PAD.1 + rows.iter().map(|r| if r.graph { pitch * GRAPH_PITCHES } else { pitch }).sum::<f32>()
}

/// The bracket with Sharp on, for a panel `w` by `h` in the HUD's units: the line down its
/// right side the whole height and the arms turning in at the top and the bottom
/// ([`BRACKET_ARM`] long, at the HUD's size), [`nvf_play::vector_menu::LINE`] thick and
/// joined in the corners, over the panel's backing on the lines' pixels.
fn sharp_bracket(w: f32, h: f32) -> nvf_play::vector_menu::Drawing {
    let arm = BRACKET_ARM * TEXT_SCALE;
    nvf_play::vector_menu::Drawing::new(w, h).vline_left(w, 0.0, h).hline(w - arm, w, 0.0).hline_up(w - arm, w, h).fill(0.0, 0.0, w, h)
}

/// The bracket on the panel's outer side: a line down its whole height, turning in at the
/// top and the bottom. Its line is a whole number of pixels (`nvf_play::interface::line`):
/// at the panel's 0.6 of the HUD's size [`BRACKET_LINE`] is 1.35 pixels at 1080 lines, and a
/// node that thin came out 1 or 2 pixels by where it stood [design: the scaling
/// review].
fn bracket(panel: &mut ChildSpawnerCommands) {
    let color = BackgroundColor(amber(BRACKET));
    let edge = |n: Node| Node { right: Val::Px(0.0), ..n };
    let thick = nvf_play::interface::line(BRACKET_LINE);
    let down = Node { position_type: PositionType::Absolute, top: Val::Px(0.0), bottom: Val::Px(0.0), width: thick, ..default() };
    let arm = Node { position_type: PositionType::Absolute, width: u(BRACKET_ARM), height: thick, ..default() };
    panel.spawn((edge(down), color));
    panel.spawn((edge(Node { top: Val::Px(0.0), ..arm.clone() }), color));
    panel.spawn((edge(Node { bottom: Val::Px(0.0), ..arm }), color));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font whose `1` is narrower than its other digits, as font 7's.
    fn uneven() -> Font {
        let mut glyphs = vec![fnv_font::Glyph::default(); 256];
        for c in b'0'..=b'9' {
            glyphs[c as usize] = fnv_font::Glyph { width: 10.0, height: 12.0, before: 1.0, after: 1.0, ..Default::default() };
        }
        glyphs[b'1' as usize].width = 4.0;
        glyphs[b' ' as usize].after = 5.0;
        glyphs[b'.' as usize] = fnv_font::Glyph { width: 3.0, height: 3.0, before: 1.0, after: 1.0, ..Default::default() };
        glyphs[b'm' as usize] = fnv_font::Glyph { width: 11.0, height: 8.0, before: 1.0, after: 1.0, ..Default::default() };
        Font { size: 20.0, texture: String::new(), glyphs, extra: Default::default() }
    }

    /// With Sharp the bracket is the kit's lines on the panel's
    /// right edge, joined in its corners, over the backing to their pixels.
    #[test]
    fn the_sharp_bracket_closes_the_panels_right_side() {
        use nvf_play::vector_menu::LINE;
        let row = |graph: bool| Row { label: "FPS", value: String::new(), warn: false, graph };
        let h = panel_height(&[row(false), row(false), row(true)], 20.0);
        assert_eq!(h, 2.0 * PAD.1 + 40.0 + 20.0 * GRAPH_PITCHES);
        let d = sharp_bracket(300.0, h);
        let r: Vec<Rect> = d
            .parts
            .iter()
            .map(|p| match &p.form {
                nvf_play::vector_hud::Form::Rect(r) => *r,
                _ => panic!("a line is a rectangle"),
            })
            .collect();
        let arm = BRACKET_ARM * TEXT_SCALE;
        assert_eq!(r[0], Rect::new(300.0 - LINE, 0.0, 300.0, h), "down the right side");
        assert_eq!(r[1], Rect::new(300.0 - arm, 0.0, 300.0, LINE), "the top arm into its corner");
        assert_eq!(r[2], Rect::new(300.0 - arm, h - LINE, 300.0, h), "the bottom arm into its corner");
        assert_eq!(d.fills, vec![Rect::new(0.0, 0.0, 300.0, h)]);
    }

    #[test]
    fn values_of_one_pattern_are_as_wide_whatever_their_digits() {
        let f = uneven();
        let a = tabular(&f, " 90  11.1 ms");
        let b = tabular(&f, " 88  20.4 ms");
        assert_eq!(a.width, b.width);
        // The decimal point and the unit stand at the same place in both.
        for (ga, gb) in a.glyphs.iter().zip(&b.glyphs).filter(|(g, _)| g.code == b'.' || g.code == b'm') {
            assert_eq!(ga.x, gb.x);
        }
    }

    /// In the sharp letters a value is measured as it is drawn,
    /// its text with the spaces as written and the line's shift; set in even-width cells the
    /// same value is drawn wider than the cells measure, past the panel's edge.
    #[test]
    fn a_sharp_value_is_as_wide_as_it_is_drawn() {
        let f = uneven();
        let s = " 90  11.1 ms";
        let line = sharp_value(&f, 3.0, s);
        assert_eq!(line.text_spaced(&f), s, "drawn as written");
        assert_eq!(line.width, f.width(s) + 3.0, "the text's width and the shift");
        let cells = tabular(&f, s);
        assert!(f.width(&cells.text_spaced(&f)) > cells.width, "the cells' padding spaces drawn wider than measured");
    }

    #[test]
    fn a_narrow_digit_is_centred_in_its_cell() {
        let f = uneven();
        let line = tabular(&f, "71");
        // Cells of 12: the 1 (advance 6) starts 3 into the second cell.
        assert_eq!(line.width, 24.0);
        assert_eq!(line.glyphs[1].x, 12.0 + 3.0);
    }

    #[test]
    fn resolve_panel_offset_preserves_desktop_and_dodges_full_footprint_obstacles() {
        let view = Vec2::new(924.0, 424.0);
        let full_panel = Vec2::new(260.0, 80.0);
        assert_eq!(resolve_panel_offset(full_panel, 1.0, view, &[]), default_offset_vh(1.0));

        // Top-right button cluster only: places below top buttons while keeping right edge.
        let top_cluster = vec![
            Rect::from_center_size(Vec2::new(864.0, 38.0), Vec2::splat(52.0)),
            Rect::from_center_size(Vec2::new(753.0, 38.0), Vec2::splat(52.0)),
            Rect::from_center_size(Vec2::new(642.0, 38.0), Vec2::splat(52.0)),
        ];
        let (top_vh, right_vh) = resolve_panel_offset(full_panel, 1.0, view, &top_cluster);
        assert!((right_vh - default_offset_vh(1.0).1).abs() < 0.01);
        let placed = panel_rect_from_offset_vh(top_vh, right_vh, full_panel, view);
        assert!(top_cluster.iter().all(|o| placed.intersect(*o).is_empty()));

        // Adding a mid-right Aim button (y=106) and Reload button (y=212) blocks below-top
        // placement and shifts the full panel cleanly left of V.A.T.S. into open top-center.
        let mut with_claw_cluster = top_cluster;
        with_claw_cluster.push(Rect::from_center_size(Vec2::new(840.0, 106.0), Vec2::splat(56.0)));
        with_claw_cluster.push(Rect::from_center_size(Vec2::new(868.0, 212.0), Vec2::splat(52.0)));
        let (top2, right2) = resolve_panel_offset(full_panel, 1.0, view, &with_claw_cluster);
        let placed2 = panel_rect_from_offset_vh(top2, right2, full_panel, view);
        assert!(with_claw_cluster.iter().all(|o| placed2.intersect(*o).is_empty()));
        assert!(placed2.max.x < with_claw_cluster[2].min.x);

        // Mirrored southpaw Gyro at (0.925, 0.48) leaves top-right default untouched.
        let gyro_southpaw = vec![Rect::from_center_size(Vec2::new(view.x * 0.925, view.y * 0.48), Vec2::splat(52.0))];
        assert_eq!(resolve_panel_offset(full_panel, 1.0, view, &gyro_southpaw), default_offset_vh(1.0));
    }
}
