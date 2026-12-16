//! Drawing the level-up menu from a [`View`]: the numbers of `menus\levelup_menu.xml`
//! [documented, docs/spec-notes/levelup.md §2], in the interface's units from the top
//! left of the menu's 1024 × 800 rectangle, centred on the screen; the pieces are the
//! character-creation menus' (`crate::chargen::draw`).

use super::model::{Page, Part, Row, View, PERK_ROWS, SKILL_ROWS};
use crate::chargen::draw::{Align, Ctx, Which, BODY_BASE, BODY_H, LINE_PITCH, THICK};
use crate::chargen::lists::{marker, MAIN, ROW_H};
use crate::interface::{amber, at};
use bevy::prelude::*;
use crate::ui_pointer::Button;

/// The files' dark picture behind (1144 × 1070, 50 left of and 125 above the rectangle)
/// is replaced by the whole screen darkened ([`crate::interface::top_menu_backing`]; the
/// original also blurs the world behind, not built).
/// The headline: a line 50 long, the title 20 after it and 10 above the line; the lines
/// fading down from its ends 60 long (vertical_fade_line.xml).
const HEAD_LINE: f32 = 50.0;
const TITLE_X: f32 = 70.0;
const TITLE_Y: f32 = -10.0;
const HEAD_CORNER: f32 = 60.0;
/// The skill list: x -15, y 35, 470 wide; the perk list: y 60.
const LIST_X: f32 = -15.0;
const LIST_W: f32 = 470.0;
const SKILL_LIST_Y: f32 = 35.0;
const PERK_LIST_Y: f32 = 60.0;
/// The rows start after the list's scroll bar, 32 wide, and their highlight box ends 5
/// short of the list's right side (list_box.xml) [observed: the box from 403 to 890
/// pixels on the owner's 1920 × 1080 screenshots].
const BAR_W: f32 = 32.0;
const BAR_ARROW: f32 = 16.0;
const BOX_SHORT: f32 = 5.0;
/// A skill row: its name at 15, 20, its value centred at 340, the "−" at 245, −5 and the
/// "+" at 370, −5, each 64 square.
const SKILL_TEXT_X: f32 = 15.0;
const TEXT_Y: f32 = 20.0;
const VALUE_X: f32 = 340.0;
const MINUS_X: f32 = 245.0;
const PLUS_X: f32 = 370.0;
const ARROW_Y: f32 = -5.0;
const ARROW: f32 = 64.0;
/// A perk row: the square at 15, 17.5 (25 square) when taken, its name at 45, 20
/// wrapping at 360.
const MARK: Vec2 = Vec2::new(15.0, 17.5);
const MARK_SIZE: f32 = 25.0;
const PERK_TEXT_X: f32 = 45.0;
const PERK_WRAP: f32 = 360.0;
/// The chosen row's picture: 400 square at 520, 0.
const ICON: [f32; 3] = [520.0, 0.0, 400.0];
/// The info rectangle: 10 right of the list, 385 down, to the rectangle's right side;
/// its second line at 335 (less its thickness); the text 20 down wrapping 40 short of
/// the width; the counter 20 under the second line in the title font.
const INFO_Y: f32 = 385.0;
const INFO_B: f32 = 335.0;
const INFO_TEXT_Y: f32 = 20.0;
/// A text longer than the box shows whole lines only and scrolls by lines, with the
/// list's scroll bar at the box's right end, 6 inside the line fading down there
/// [design: the original's bar beside the description (the trait menu's, 130 high, in
/// chargen::lists) is not documented for this file; a description running out over the
/// counter is not the original's]. See [`text_box`] for where the lines stand.
const TEXT_BAR_GAP: f32 = 6.0;
/// Reset, Continue / Done and Back: right-aligned 10 inside the right side, from 60
/// down, each under the one before; a button is its text and 10 each side.
const BUTTONS: Vec2 = Vec2::new(1014.0, 60.0);
const BUTTON_PAD: f32 = 10.0;
/// A button the player cannot use: brightness 127 of 255 (LUM_ContinueButton
/// `_line_alpha`).
const DIM: f32 = 127.0 / 255.0;

/// A perk that cannot be taken now: its name at about half brightness [observed: 119
/// against 206 at the letters' brightest on the owner's 3840 × 2160 screenshots, over a
/// background near 30].
const DIM_ROW: f32 = 128.0;

/// The arrows' pictures, and lit under the pointer [documented: LUM_Template_LeftArrow
/// and RightArrow, `_Filename_1` and `_Filename_2` by `mouseover`].
const MINUS_PIC: [&str; 2] = ["interface\\shared\\arrow\\adjust_decrease.dds", "interface\\shared\\arrow\\adjust_decrease_over.dds"];
const PLUS_PIC: [&str; 2] = ["interface\\shared\\arrow\\adjust_increase.dds", "interface\\shared\\arrow\\adjust_increase_over.dds"];

/// Spawn the menu under `root` (a full-screen node). How many lines the description
/// reaches past its box (0 when it fits).
pub fn spawn(root: &mut ChildSpawnerCommands, v: &View, c: &mut Ctx) -> usize {
    let bright = amber(255.0);
    let mut most = 0;
    root.spawn(Node { width: crate::interface::u(MAIN.x), height: crate::interface::u(MAIN.y), ..default() }).with_children(|p| {
        // Sharp: the headline as one drawing (`Ctx::headline`); the game's font keeps
        // upstream's pieces.
        if c.sharp() {
            let w = c.text(p, Which::Title, &v.title, TITLE_X, TITLE_Y, Align::Left, bright);
            let h2 = TITLE_X + w + 20.0;
            c.headline(p, 0.0, 0.0, MAIN.x, (HEAD_LINE, h2), HEAD_CORNER, bright);
        } else {
            c.line(p, 0.0, 0.0, HEAD_LINE, THICK, bright);
            c.fade(p, 0.0, 0.0, HEAD_CORNER, false, bright);
            let w = c.text(p, Which::Title, &v.title, TITLE_X, TITLE_Y, Align::Left, bright);
            let h2 = TITLE_X + w + 20.0;
            c.line(p, h2, 0.0, MAIN.x - h2, THICK, bright);
            c.fade(p, MAIN.x - THICK, 0.0, HEAD_CORNER, false, bright);
        }
        list(p, c, v);
        if let Some(icon) = v.icon.as_deref() {
            let [x, y, size] = ICON;
            c.image(p, icon, at(x, y, size, size), bright, ());
        }
        most = info(p, c, v);
        buttons(p, c, v);
        c.bottom_bracket(p, 0.0, MAIN.y, MAIN.x, bright);
    });
    most
}

/// How far a body text's letters reach from a line's top: (above it, negative when the
/// letters rise over it; below it), from the font's printable ASCII pictures (a picture's
/// top stands `ascent` over the baseline, `BODY_BASE` under the line's top:
/// `crate::interface::set_glyph`). A font without pictures: the line's own box.
pub fn ink(font: &fnv_font::Font) -> (f32, f32) {
    let (mut up, mut down) = (f32::MIN, f32::MIN);
    for code in 33u8..=126 {
        let g = font.glyph(code);
        if g.drawn() {
            up = up.max(g.ascent);
            down = down.max(g.height - g.ascent);
        }
    }
    if up == f32::MIN {
        return (0.0, BODY_H);
    }
    (BODY_BASE - up, BODY_BASE + down)
}

/// Where the description's lines stand in the info rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextBox {
    /// The first line's top (what `Ctx::wrapped` takes).
    pub top: f32,
    /// Whole lines shown.
    pub shown: usize,
    /// The clip: from halfway between the line above's letters and the first line's, to
    /// halfway between the last shown line's and the next one's, so a scrolled text shows
    /// no part of a line at either end.
    pub clip_top: f32,
    pub clip_h: f32,
}

/// [design] The letters' room from the first line to the
/// top of the rectangle stays what it was (the text 20 down), and the room from the last
/// shown line's letters to the second line is the same: as many lines as come closest to
/// that, centred between the two lines. `ink` is [`ink`]'s.
pub fn text_box(ink: (f32, f32)) -> TextBox {
    let (above, below) = ink;
    let inside = INFO_Y + THICK;
    let b = INFO_Y + INFO_B - THICK;
    let space = b - inside;
    let pad = (INFO_Y + INFO_TEXT_Y + above - inside).max(0.0);
    let ink_h = below - above;
    let block = |n: usize| (n as f32 - 1.0) * LINE_PITCH + ink_h;
    let mut shown = 1;
    let mut best = f32::MAX;
    let mut n = 1;
    while block(n) <= space {
        let off = ((space - block(n)) / 2.0 - pad).abs();
        if off < best - 0.01 {
            (best, shown) = (off, n);
        }
        n += 1;
    }
    let gap = ((space - block(shown)) / 2.0).max(0.0);
    let top = inside + gap - above;
    let between = (LINE_PITCH - ink_h).max(0.0) / 2.0;
    let clip_top = (top + above - between).max(inside);
    let clip_h = (top + above - between + shown as f32 * LINE_PITCH).min(b) - clip_top;
    TextBox { top, shown, clip_top, clip_h }
}

fn list(p: &mut ChildSpawnerCommands, c: &mut Ctx, v: &View) {
    let bright = amber(255.0);
    let (y, shown) = match v.page {
        Page::Skills => (SKILL_LIST_Y, SKILL_ROWS),
        Page::Perks => (PERK_LIST_Y, PERK_ROWS),
    };
    let h = shown as f32 * ROW_H;
    let bar = marker(v.rows.len(), shown, v.scroll, h);
    // Sharp: the menus' scroll bar; its ends still take the clicks.
    let sharp = c.sharp();
    if sharp && bar.is_some() {
        c.sharp_scrollbar(p, LIST_X, y, BAR_W, h, bar, bright);
    }
    p.spawn(at(LIST_X, y, LIST_W, h)).with_children(|l| {
        if let Some((my, mh)) = bar {
            if sharp {
                l.spawn((at(0.0, 0.0, BAR_W, BAR_ARROW), Button, Part::ScrollUp));
                l.spawn((at(0.0, h - BAR_ARROW, BAR_W, BAR_ARROW), Button, Part::ScrollDown));
            } else {
                c.image(l, "arrow_up.dds", at(0.0, 0.0, BAR_W, BAR_ARROW), bright, (Button, Part::ScrollUp));
                c.image(l, "arrow_down.dds", at(0.0, h - BAR_ARROW, BAR_W, BAR_ARROW), bright, (Button, Part::ScrollDown));
                if c.image(l, "vert_marker.dds", at(12.0, my, 6.0, mh), bright, ()).is_none() {
                    l.spawn((at(12.0, my, 6.0, mh), BackgroundColor(bright)));
                }
            }
        }
        let row_w = LIST_W - BAR_W - BOX_SHORT;
        for (k, i) in (v.scroll..v.rows.len()).take(shown).enumerate() {
            let r = &v.rows[i];
            l.spawn((Button, Row(i), at(BAR_W, k as f32 * ROW_H, row_w, ROW_H))).with_children(|row| {
                if i == v.selected {
                    c.highlight(row, 0.0, 0.0, row_w, ROW_H - 1.0, 1.0);
                }
                match v.page {
                    Page::Skills => {
                        c.text(row, Which::Body, &r.text, SKILL_TEXT_X, TEXT_Y, Align::Left, bright);
                        if let Some(val) = &r.value {
                            c.text(row, Which::Body, val, VALUE_X, TEXT_Y, Align::Centre, bright);
                        }
                        // The chosen row's "+" is drawn lit [observed: the owner's
                        // screenshots, the chosen row's "+" filled, the others hollow]; an
                        // arrow under the pointer too.
                        if r.minus {
                            let lit = v.hover == Some(Part::Minus(i));
                            if sharp {
                                sharp_arrow(row, c, (lit, false), MINUS_X, Part::Minus(i));
                            } else {
                                arrow(row, c, MINUS_PIC[usize::from(lit)], MINUS_X, "-", Part::Minus(i));
                            }
                        }
                        if r.plus {
                            let lit = v.hover == Some(Part::Plus(i)) || (i == v.selected && v.hover != Some(Part::Minus(i)));
                            if sharp {
                                sharp_arrow(row, c, (lit, true), PLUS_X, Part::Plus(i));
                            } else {
                                arrow(row, c, PLUS_PIC[usize::from(lit)], PLUS_X, "+", Part::Plus(i));
                            }
                        }
                    }
                    Page::Perks => {
                        let color = if r.dim { amber(DIM_ROW) } else { bright };
                        if r.marked {
                            if sharp {
                                // Sharp: the picture's square in vector (`crate::vector_menu::marker`).
                                c.drawing(row, &crate::vector_menu::marker(MARK_SIZE), MARK.x, MARK.y, color);
                            } else {
                                c.image(row, "square_filled.dds", at(MARK.x, MARK.y, MARK_SIZE, MARK_SIZE), color, ());
                            }
                        }
                        c.wrapped(row, &r.text, PERK_TEXT_X, TEXT_Y, PERK_WRAP, color);
                    }
                }
            });
        }
    });
}

/// A row's "+" or "−" with Sharp on: the picture's shape as the menus' triangle in the
/// picture's box (`crate::vector_menu::adjust_arrow`), filled when `lit` (the `_over` picture)
/// and an outline otherwise, the "+" when `increase`; above the rows around it as [`arrow`].
fn sharp_arrow(row: &mut ChildSpawnerCommands, c: &mut Ctx, (lit, increase): (bool, bool), x: f32, part: Part) {
    row.spawn((at(x, ARROW_Y, ARROW, ARROW), Button, part, GlobalZIndex(crate::interface::TOP_MENU_Z + 1))).with_children(|a| {
        c.drawing(a, &crate::vector_menu::adjust_arrow(ARROW, increase, lit), 0.0, 0.0, amber(255.0));
    });
}

/// A row's "+" or "−": its picture (a sign in the body font without the game's
/// pictures), above the rows around it so the parts that reach over them stay
/// clickable.
fn arrow(row: &mut ChildSpawnerCommands, c: &mut Ctx, picture: &str, x: f32, sign: &str, part: Part) {
    let node = at(x, ARROW_Y, ARROW, ARROW);
    if c.image(row, picture, node.clone(), amber(255.0), (Button, part, GlobalZIndex(crate::interface::TOP_MENU_Z + 1))).is_none() {
        row.spawn((node, Button, part, GlobalZIndex(crate::interface::TOP_MENU_Z + 1))).with_children(|a| {
            c.text(a, Which::Body, sign, ARROW / 2.0, ARROW / 2.0 - BODY_H / 2.0, Align::Centre, amber(255.0));
        });
    }
}

/// The description's first line shown: the scroll asked, no further than the text reaches
/// past its box (`most`).
pub fn first_line(text_scroll: usize, most: usize) -> usize {
    text_scroll.min(most)
}

/// The info rectangle; how many lines its text reaches past the box.
fn info(p: &mut ChildSpawnerCommands, c: &mut Ctx, v: &View) -> usize {
    let bright = amber(255.0);
    let x = LIST_X + LIST_W + 10.0;
    let w = MAIN.x - x;
    let b = INFO_Y + INFO_B - THICK;
    if c.sharp() {
        c.corner_lines(p, x, INFO_Y, w, &[0.0, INFO_B - crate::vector_menu::LINE], HEAD_CORNER, bright);
    } else {
        let len = w - 3.0;
        for y in [INFO_Y, b] {
            c.line(p, x, y, len, THICK, bright);
            c.fade(p, x + w - THICK, y, HEAD_CORNER, false, bright);
        }
    }
    // Whole lines, wrapping where they always did, the same room above the first and
    // below the last ([`text_box`]); what does not fit is scrolled to, not drawn over
    // the counter.
    let tb = text_box(ink(&c.kit.body.font));
    let wrap = w - 40.0;
    let text_w = w - BAR_W - TEXT_BAR_GAP;
    let total = c.kit.body.font.lines(&v.info, Some(wrap)).len();
    let most = total.saturating_sub(tb.shown);
    let first = first_line(v.text_scroll, most);
    let (ct, ch) = (tb.clip_top, tb.clip_h);
    p.spawn(Node { overflow: Overflow::clip(), ..at(x, ct, text_w, ch) }).with_children(|t| {
        c.wrapped(t, &v.info, 0.0, tb.top - ct - first as f32 * LINE_PITCH, wrap, bright);
    });
    // The box takes the pointer so the wheel over it scrolls the text.
    p.spawn((Button, Part::Text, at(x, ct, text_w, ch)));
    if let Some((my, mh)) = marker(total, tb.shown, first, ch) {
        let bx = x + text_w;
        c.image(p, "arrow_up.dds", at(bx, ct, BAR_W, BAR_ARROW), bright, (Button, Part::TextUp));
        c.image(p, "arrow_down.dds", at(bx, ct + ch - BAR_ARROW, BAR_W, BAR_ARROW), bright, (Button, Part::TextDown));
        if c.image(p, "vert_marker.dds", at(bx + 12.0, ct + my, 6.0, mh), bright, ()).is_none() {
            p.spawn((at(bx + 12.0, ct + my, 6.0, mh), BackgroundColor(bright)));
        }
    }
    if !v.counter.is_empty() {
        c.text(p, Which::Title, &v.counter, x, b + 20.0, Align::Left, bright);
    }
    most
}

fn buttons(p: &mut ChildSpawnerCommands, c: &mut Ctx, v: &View) {
    let bh = BODY_H + 2.0 * BUTTON_PAD;
    // [observed: "Reset R)", "Done A)"; hypothesis: "Continue A)", "Back E)", the words
    // the menu file names (sContinue, sBack, sPCMenuHintE) not being in the masters]
    let h = |k: KeyCode| crate::pad::hint_as(&[k], crate::pad::at_menu(fnv_game::game::menus::LEVEL_UP), v.labels);
    let mut list = vec![(Part::Reset, "Reset", h(KeyCode::KeyR), true), (Part::Continue, v.next, h(KeyCode::KeyA), v.next_on)];
    if v.back {
        list.push((Part::Back, "Back", h(KeyCode::KeyE), true));
    }
    for (k, (part, label, hint, on)) in list.into_iter().enumerate() {
        let color = amber(255.0).with_alpha(if on { 1.0 } else { DIM });
        let y = BUTTONS.y + k as f32 * bh;
        let bw = c.width(Which::Body, label) + 2.0 * BUTTON_PAD;
        if v.hover == Some(part) && on {
            c.outline(p, BUTTONS.x - bw, y, bw, bh, amber(200.0));
        }
        c.text(p, Which::Body, label, BUTTONS.x - BUTTON_PAD, y + BUTTON_PAD, Align::Right, color);
        c.text(p, Which::Body, &hint, BUTTONS.x, y + BUTTON_PAD, Align::Left, color);
        p.spawn((Button, part, at(BUTTONS.x - bw, y, bw + 40.0, bh)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The letters' room above the first line and below the last shown one.
    fn pads(tb: TextBox, ink: (f32, f32)) -> (f32, f32) {
        let top = tb.top + ink.0 - (INFO_Y + THICK);
        let last = tb.top + (tb.shown as f32 - 1.0) * LINE_PITCH + ink.1;
        (top, INFO_Y + INFO_B - THICK - last)
    }

    #[test]
    fn the_room_above_and_below_the_lines_is_the_same() {
        // Letters reaching 7 over a line's top and 23 under it: the menu font's ink as
        // NVForever draws it, measured at about 1.5 pixels to the unit.
        let ink = (-7.0, 23.0);
        let tb = text_box(ink);
        assert_eq!(tb.shown, 9, "Lucky Number's eleven lines: two to scroll");
        let (above, below) = pads(tb, ink);
        assert!((above - below).abs() < 0.01, "{above} vs {below}");
        assert!((above - 11.0).abs() < 1.0, "the first line stays about where it was: {above}");
        // The clip's ends fall between lines: the line above's letters and the next
        // line's stay out, the shown lines' stay in.
        assert!(tb.clip_top <= tb.top + ink.0 && tb.clip_top >= tb.top - LINE_PITCH + ink.1);
        let end = tb.clip_top + tb.clip_h;
        let last = tb.top + (tb.shown as f32 - 1.0) * LINE_PITCH;
        assert!(end >= last + ink.1 && end <= last + LINE_PITCH + ink.0, "{end}");
        assert!(tb.clip_top >= INFO_Y + THICK && end <= INFO_Y + INFO_B - THICK);
    }

    #[test]
    fn a_font_without_pictures_still_lays_out() {
        let ink = ink(&crate::interface::plain_font(31.0, 12.0));
        assert_eq!(ink, (0.0, BODY_H));
        let tb = text_box(ink);
        assert!(tb.shown >= 8);
        let (above, below) = pads(tb, ink);
        assert!((above - below).abs() < 0.01);
    }

    #[test]
    fn the_text_and_its_bar_stay_inside_the_box() {
        let x = LIST_X + LIST_W + 10.0;
        let w = MAIN.x - x;
        let text_w = w - BAR_W - TEXT_BAR_GAP;
        assert!(w - 40.0 <= text_w, "the wrap is unchanged and inside the clip");
        assert!(x + text_w + BAR_W < MAIN.x - THICK, "the bar clears the fading line");
    }
}
