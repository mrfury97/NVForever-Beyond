//! A tool's window ([`ToolWindow`]) and dialog ([`ToolModal`], [`modal`]): the backdrop
//! ([`Surface::Soft`] or [`Surface::Framed`]), the title, the tabs, the body and the notice
//! lines, in that order.
//!
//! - **An egui `Area`, not an egui `Window`** [design]: no title bar, resize or collapse to
//!   strip; anchored at the view's top right (70 units from the right on [`Surface::Soft`]
//!   as Photo Mode's panel, 28 on [`Surface::Framed`]; 210 from the top unless the tool asks
//!   for another top) and not movable. It is placed from the width known before it is laid
//!   out: its own width (widened to fit its tabs) or, when its content ran wider in the last
//!   pass, that width; a pass whose content comes out wider or narrower than it was placed
//!   for is laid out again (egui's own anchor places an area from its last pass's size, a
//!   pass late when the width changes [documented: egui 0.36.2 `containers/area.rs`]).
//! - **The sheet is a few blurred rectangles** [design]: drawn behind the content through a
//!   placeholder shape set once the content is laid out, so it fits this frame's content;
//!   no texture to make, upload or free. egui's blur is a straight ramp and at most the
//!   rectangle's smallest side [documented: epaint 0.36.2, `tessellator.rs`], hence a
//!   dialog's least width; one ramp read as a hard edge [observed: the PR pictures,
//!   2026-12-08], so four, stepped outwards, add up to a soft S-shaped edge as Photo
//!   Mode's smoothstep (look.rs, `SHEET_RINGS`).
//! - **The panel keeps its size** [design]: it widens to fit its tabs (as Photo Mode's
//!   does) and keeps the height of its tallest body seen while open, so switching tabs does
//!   not make it jump [observed: photo_mode.rs keeps its longest tab's height]; a body
//!   taller than the view scrolls.
//! - **A body's room** [design]: the view below the window's anchored top, less what came
//!   after that body in the last pass (its buttons and notices, measured). A pass whose
//!   footer came out other than the room was worked out for (the guess on opening, a notice
//!   line come or gone) is laid out again with the measured one, within the frame while
//!   egui allows another pass. The window is not kept on screen
//!   by egui (`constrain` off): egui would judge it by the size of the pass before, which
//!   on an opening frame is the discarded pass's, and move a window that fits up for a
//!   frame [observed: the reopen tests, 2026-12-08]; the kit's own sizing keeps it inside.
//! - **Kept while open** [design]: the tabs' width (measured again every pass), the width
//!   its content overflowed to in the last pass, the tallest body and what follows each
//!   body live in the window's [`Nav`] and are forgotten when the window opens again (it
//!   was not drawn in the egui pass before). On that pass the window asks egui to discard
//!   it and lay out again within the frame (`Context::request_discard`; no repaint is
//!   asked for [documented: egui 0.36.2 `context.rs`]): the next pass is laid out with the
//!   measures, and a third, which the kit allows (`super::theme::prepare`, egui's default
//!   is two), checks the footer they gave, so the first frame shown already has the
//!   measured width and room. bevy_egui runs each frame through `Context::run_ui`, which
//!   honours it [documented: bevy_egui 0.43.1 `lib.rs`, `run_egui_context_pass_loop_system`].
//!   Not so the very first frame of a freshly opened tool panel [hypothesis]: egui reads
//!   the pass count when a frame starts, before the panel's first pass sets three, and that
//!   pass spends the frame's one discard on the scale (`super::theme::keep`), so the window
//!   first appears in the second pass, where egui refuses another discard; that frame may
//!   show nothing (egui's unseen sizing pass of a new area) and the next is settled. The
//!   headless tests set three passes from the start and do not run `keep`, so they do not
//!   see this.

use super::look::*;
use super::rows::{Nav, RowInfo, RowKind, Rows};
use super::theme::bold;
use crate::interface;
use bevy_egui::egui::{self, epaint::RectShape, Align2, Color32, FontId, Frame, Id, Label, Order, Rect, RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui, Vec2};

/// The room left under a tool's body for its buttons and notice lines until the window has
/// been laid out once (then what comes after each body is measured) [design].
const FOOTER_GUESS: f32 = 160.0;
/// A dialog's width: Photo Mode's panel, more than the blur needs [design].
const MODAL_W: f32 = PANEL_W;
/// How dark the screen goes behind a soft dialog [design].
const MODAL_SHADE: u8 = 96;
/// How dark the screen goes behind a framed dialog [design].
const MODAL_FRAMED_SHADE: u8 = 136;

/// How a tool window or dialog sits over the world [design].
///
/// - [`Surface::Soft`]: Photo Mode's borderless, wide-feathered dark sheet and bare-text
///   controls.
/// - [`Surface::Framed`]: a crisp utilitarian panel in the HUD colour (bounded dark backing,
///   hairline border and New Vegas-style corner ticks, header bar, framed inputs and bordered
///   buttons) that leaves the world outside its rectangle un-vignetted for live editing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Soft,
    Framed,
}

/// How tall a tool's rows are: Photo Mode's (a label line with the track under it) or one
/// line each (label, track and value side by side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Roomy,
    Compact,
}

/// A tool's window, before it is shown.
pub struct ToolWindow<'a> {
    id: Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    width: f32,
    top: f32,
    density: Density,
    surface: Surface,
    enabled: bool,
}

/// What a shown window gave back: the tool's own result, its rows as registered this
/// frame (kind, label, rectangle, usable) and its rectangle.
pub struct Shown<R> {
    pub inner: R,
    pub rows: Vec<RowInfo>,
    pub rect: Rect,
}

impl<'a> ToolWindow<'a> {
    /// A window under a fixed egui id (a translated title does not move it), Photo Mode's
    /// width, top and soft surface, roomy rows.
    pub fn new(id: impl egui::AsId, title: &'a str) -> Self {
        ToolWindow { id: Id::new(id), title, subtitle: None, width: PANEL_W, top: PANEL_TOP, density: Density::Roomy, surface: Surface::Soft, enabled: true }
    }

    pub fn subtitle(self, s: &'a str) -> Self {
        ToolWindow { subtitle: Some(s), ..self }
    }

    /// The window's width in units, margins included.
    pub fn width(self, units: f32) -> Self {
        ToolWindow { width: units, ..self }
    }

    /// The window's distance from the view's top in units.
    pub fn top(self, units: f32) -> Self {
        ToolWindow { top: units, ..self }
    }

    /// Whether the window answers at all: off while a dialog of the tool is up, so neither a
    /// click in the dialog's first frame (egui hit-tests against the last frame's layers)
    /// nor a key to a focused slider behind it reaches the window, and an open list of
    /// its closes. Drawn as it is, not faded: the dialog's backdrop darkens it [design].
    pub fn enabled(self, on: bool) -> Self {
        ToolWindow { enabled: on, ..self }
    }

    pub fn density(self, d: Density) -> Self {
        ToolWindow { density: d, ..self }
    }

    pub fn surface(self, s: Surface) -> Self {
        ToolWindow { surface: s, ..self }
    }

    /// Draws the window; `add` fills it through the [`Shell`].
    pub fn show<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Shell) -> R) -> Shown<R> {
        let id = self.id;
        let (mut nav, opened) = take_nav(ctx, id);
        if opened {
            // Its kept sizes are gone: measure them in this pass, show the next.
            ctx.request_discard("a tool window opened: its tabs and footer are measured first");
        }
        let (pad, right_margin) = match self.surface {
            Surface::Soft => (PAD, PANEL_RIGHT),
            Surface::Framed => (FRAMED_PAD, FRAMED_PANEL_RIGHT),
        };
        let width = self.width.max(nav.wanted_w);
        // Placed by the width it is drawn at: content that would not fit (a translated
        // button label too long to wrap) ran wider last pass, and the right edge stays at
        // the margin all the same.
        let placed_w = width.max(nav.overflow_w);
        let rgb = interface::hud_rgb();
        let view = ctx.content_rect();
        let shown = egui::Area::new(id)
            .fixed_pos(egui::pos2(view.right() - right_margin - placed_w, view.top() + self.top))
            .movable(false)
            // The kit places and sizes the window inside the view itself; egui's own
            // keeping-on-screen uses the pass before's size and moved it on opening frames.
            .constrain(false)
            .order(Order::Middle)
            .show(ctx, |ui| {
                Frame::NONE
                    .inner_margin(pad as i8)
                    .show(ui, |ui| {
                        let sheet = ui.painter().add(Shape::Noop);
                        if self.surface == Surface::Framed {
                            apply_framed_style(ui);
                        }
                        if !self.enabled {
                            // No interaction, no fade of its own; rows switched off inside
                            // still fade by the theme's amount (one copy of the style).
                            let theme = ui.style().clone();
                            let mut unfaded = (*theme).clone();
                            unfaded.visuals.disabled_alpha = 1.0;
                            ui.set_style(unfaded);
                            ui.disable();
                            ui.set_style(theme);
                        }
                        let inner_w = width - 2.0 * pad;
                        ui.set_width(inner_w);
                        // egui hands an area last frame's size as its room (400 units on the
                        // first, its sizing pass), so a body's scroll area would never grow
                        // past that. The bodies size themselves to the view below the top
                        // ([`Shell::rows`]); the window's own limit is the whole view's height,
                        // so a pass whose body is still too tall (laid out for the guessed
                        // footer) measures its footer in full: past a lower limit the footer
                        // came out shorter, a different height each pass, and the window
                        // took four passes to settle [observed: the reopen tests, 2026-12-08].
                        ui.set_max_height(ui.ctx().content_rect().height());
                        let (title_em, small_em) = match self.surface {
                            Surface::Soft => (TITLE_EM, SMALL_EM),
                            Surface::Framed => (FRAMED_TITLE_EM, FRAMED_SMALL_EM),
                        };
                        ui.add(Label::new(RichText::new(self.title).font(bold(title_em)).color(shade(rgb, BRIGHT))).wrap());
                        if let Some(sub) = self.subtitle {
                            ui.add(Label::new(RichText::new(sub).font(FontId::proportional(small_em)).color(shade(rgb, DIM))).wrap());
                        }
                        let header_bottom = if self.surface == Surface::Framed {
                            ui.add_space(6.0);
                            let y = ui.cursor().top();
                            ui.add_space(6.0);
                            Some(y)
                        } else {
                            None
                        };
                        let content_top = ui.max_rect().top();
                        let (out, bottoms, used) = {
                            let mut shell = Shell { ui, nav: &mut nav, top: self.top, content_top, density: self.density, surface: self.surface, pad, width: inner_w, rgb, bottoms: Vec::new(), used_after: Vec::new(), tab: None };
                            let out = add(&mut shell);
                            (out, std::mem::take(&mut shell.bottoms), std::mem::take(&mut shell.used_after))
                        };
                        // What came after each body this pass: its room in the next. A body
                        // laid out for another footer (the guess on opening, a notice line
                        // come or gone) lays the pass out again with the measured one.
                        let bottom = ui.min_rect().bottom();
                        nav.after = bottoms.iter().map(|b| (bottom - b).max(0.0)).collect();
                        if nav.after.iter().zip(&used).any(|(m, u)| (m - u).abs() > 0.5) {
                            ui.ctx().request_discard("a tool window's footer changed height");
                        }
                        let box_rect = ui.min_rect().expand(pad);
                        let bg = match self.surface {
                            Surface::Soft => sheet_shape(box_rect),
                            Surface::Framed => framed_sheet_shape(box_rect, rgb, FRAMED_BACKDROP, FRAMED_BORDER_ALPHA, header_bottom),
                        };
                        ui.painter().set(sheet, bg);
                        out
                    })
                    .inner
            });
        let drawn = shown.response.rect.width();
        nav.overflow_w = if drawn > width + 0.5 { drawn } else { 0.0 };
        if (drawn - placed_w).abs() > 0.5 {
            // It ran wider or narrower than it was placed for (an overflowing line came or
            // went): lay out again, placed for the width it has now.
            ctx.request_discard("a tool window's content changed width from its placing");
        }
        let rows = nav.rows().to_vec();
        put_nav(ctx, id, nav);
        Shown { inner: shown.inner, rows, rect: shown.response.rect }
    }
}

/// A dialog over everything, centred, the screen darkened behind it; its content as rows.
/// Defaults to [`Surface::Soft`] so [`modal`] keeps Photo Mode's look; utilitarian tools
/// pick [`Surface::Framed`] and an optional title bar [design].
pub struct ToolModal<'a> {
    id: Id,
    title: Option<&'a str>,
    width: f32,
    surface: Surface,
}

impl<'a> ToolModal<'a> {
    pub fn new(id: impl egui::AsId) -> Self {
        ToolModal { id: Id::new(id), title: None, width: MODAL_W, surface: Surface::Soft }
    }

    pub fn title(self, title: &'a str) -> Self {
        ToolModal { title: Some(title), ..self }
    }

    pub fn width(self, units: f32) -> Self {
        ToolModal { width: units, ..self }
    }

    pub fn surface(self, s: Surface) -> Self {
        ToolModal { surface: s, ..self }
    }

    pub fn show<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Rows) -> R) -> Shown<R> {
        let id = self.id;
        let (mut nav, opened) = take_nav(ctx, id);
        if opened {
            // egui shows a new area first in an unseen sizing pass: lay out again, so the
            // dialog shows in the frame it opens.
            ctx.request_discard("a tool dialog opened");
        }
        let (pad, shade_alpha) = match self.surface {
            Surface::Soft => (PAD, MODAL_SHADE),
            Surface::Framed => (FRAMED_PAD, MODAL_FRAMED_SHADE),
        };
        let rgb = interface::hud_rgb();
        let shown = egui::Modal::new(id).frame(Frame::NONE.inner_margin(pad as i8)).backdrop_color(Color32::from_black_alpha(shade_alpha)).show(ctx, |ui| {
            let sheet = ui.painter().add(Shape::Noop);
            if self.surface == Surface::Framed {
                apply_framed_style(ui);
            }
            let inner_w = self.width - 2.0 * pad;
            ui.set_width(inner_w);
            let header_bottom = if let Some(title) = self.title {
                let em = match self.surface {
                    Surface::Soft => TITLE_EM,
                    Surface::Framed => FRAMED_TITLE_EM,
                };
                ui.add(Label::new(RichText::new(title).font(bold(em)).color(shade(rgb, BRIGHT))).wrap());
                if self.surface == Surface::Framed {
                    ui.add_space(6.0);
                    let y = ui.cursor().top();
                    ui.add_space(8.0);
                    Some(y)
                } else {
                    ui.add_space(GAP);
                    None
                }
            } else {
                None
            };
            let out = {
                let mut rows = Rows::new(ui, &mut nav, Density::Compact, self.surface, inner_w, rgb);
                add(&mut rows)
            };
            let box_rect = ui.min_rect().expand(pad);
            let bg = match self.surface {
                Surface::Soft => sheet_shape(box_rect),
                Surface::Framed => framed_sheet_shape(box_rect, rgb, MODAL_FRAMED_BACKDROP, MODAL_BORDER_ALPHA, header_bottom),
            };
            ui.painter().set(sheet, bg);
            out
        });
        let rows = nav.rows().to_vec();
        put_nav(ctx, id, nav);
        Shown { inner: shown.inner, rows, rect: shown.response.rect }
    }
}

/// A dialog over everything, centred, the screen darkened behind it: the soft sheet, its
/// content as rows. Its rows are kept apart from any window's.
pub fn modal<R>(ctx: &egui::Context, id: impl egui::AsId, add: impl FnOnce(&mut Rows) -> R) -> Shown<R> {
    ToolModal::new(id).show(ctx, add)
}

/// Applies the tighter utilitarian typography and control sizing to a framed panel or dialog
/// without changing the context's shared [`Surface::Soft`] theme [design].
fn apply_framed_style(ui: &mut Ui) {
    let mut s = (**ui.style()).clone();
    s.text_styles.insert(TextStyle::Small, FontId::proportional(FRAMED_SMALL_EM));
    s.text_styles.insert(TextStyle::Body, FontId::proportional(FRAMED_ENTRY_EM));
    s.text_styles.insert(TextStyle::Button, FontId::proportional(FRAMED_ENTRY_EM));
    s.text_styles.insert(TextStyle::Monospace, FontId::monospace(FRAMED_ENTRY_EM));
    s.text_styles.insert(TextStyle::Heading, bold(FRAMED_TITLE_EM));
    s.spacing.interact_size.y = ROW_FRAMED - 8.0;
    s.spacing.button_padding = egui::vec2(10.0, 3.0);
    s.visuals.disabled_alpha = FRAMED_DISABLED_ALPHA;
    ui.set_style(s);
}

/// The crisp utilitarian backdrop for [`Surface::Framed`]: a sharp dark panel bounded by a
/// 1-unit HUD-colour hairline border, four New Vegas-style corner ticks, and an optional
/// tinted title header strip with a bottom rule [design].
fn framed_sheet_shape(content: Rect, rgb: [u8; 3], backdrop: f32, border_alpha: f32, header_bottom: Option<f32>) -> Shape {
    let fill = Color32::from_black_alpha((backdrop.clamp(0.0, 1.0) * 255.0).round() as u8);
    let border = Stroke::new(1.0, faint(rgb, border_alpha));
    let mut shapes = Vec::with_capacity(12);
    shapes.push(Shape::Rect(RectShape::filled(content, 0.0, fill)));
    if let Some(y) = header_bottom {
        let header = Rect::from_min_max(content.min, egui::pos2(content.right(), y));
        shapes.push(Shape::rect_filled(header, 0.0, faint(rgb, HEADER_FILL_ALPHA)));
        shapes.push(Shape::line_segment([egui::pos2(content.left(), y), egui::pos2(content.right(), y)], Stroke::new(1.0, faint(rgb, RULE_ALPHA))));
    }
    shapes.push(Shape::Rect(RectShape::stroke(content, 0.0, border, StrokeKind::Inside)));
    // Four 2-unit-thick corner brackets inside the panel edges, like the HUD's corner ticks.
    let tick = shade(rgb, BRIGHT);
    let l = CORNER_LEN.min(content.width() * 0.25).min(content.height() * 0.25);
    let t = CORNER_THICK;
    let (x0, y0, x1, y1) = (content.left(), content.top(), content.right(), content.bottom());
    let rects = [
        Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x0 + l, y0 + t)),
        Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x0 + t, y0 + l)),
        Rect::from_min_max(egui::pos2(x1 - l, y0), egui::pos2(x1, y0 + t)),
        Rect::from_min_max(egui::pos2(x1 - t, y0), egui::pos2(x1, y0 + l)),
        Rect::from_min_max(egui::pos2(x0, y1 - t), egui::pos2(x0 + l, y1)),
        Rect::from_min_max(egui::pos2(x0, y1 - l), egui::pos2(x0 + t, y1)),
        Rect::from_min_max(egui::pos2(x1 - l, y1 - t), egui::pos2(x1, y1)),
        Rect::from_min_max(egui::pos2(x1 - t, y1 - l), egui::pos2(x1, y1)),
    ];
    for r in rects {
        shapes.push(Shape::rect_filled(r, 0.0, tick));
    }
    Shape::Vec(shapes)
}

/// The soft sheet behind `content` (its margins included).
/// [`SHEET_RINGS`] blurred rectangles, stepped outwards around [`REACH`]; each is dark
/// enough that where all of them lie the sheet is [`BACKDROP`] dark, and their fades add up
/// to a soft S-shaped edge (look.rs).
fn sheet_shape(content: Rect) -> Shape {
    let each = 1.0 - (1.0 - BACKDROP).powf(1.0 / SHEET_RINGS as f32);
    let fill = Color32::from_black_alpha((each * 255.0).round() as u8);
    let mid = (SHEET_RINGS as f32 - 1.0) / 2.0;
    Shape::Vec(
        (0..SHEET_RINGS)
            .map(|k| {
                let out = REACH + Vec2::splat((k as f32 - mid) * RING_STEP);
                Shape::Rect(RectShape::filled(content.expand2(out.max(Vec2::ZERO)), 0.0, fill).with_blur_width(FEATHER))
            })
            .collect(),
    )
}

/// The window's focus state from egui's memory, its rows cleared for this frame.
fn take_nav(ctx: &egui::Context, id: Id) -> (Nav, bool) {
    let mut nav = ctx.data_mut(|d| d.remove_temp::<Nav>(id)).unwrap_or_default();
    let opened = nav.start(ctx.cumulative_pass_nr());
    (nav, opened)
}

fn put_nav(ctx: &egui::Context, id: Id, nav: Nav) {
    ctx.data_mut(|d| d.insert_temp(id, nav));
}

/// What a tool fills its window through, top to bottom.
pub struct Shell<'a> {
    ui: &'a mut Ui,
    nav: &'a mut Nav,
    /// The window's distance from the view's top, as anchored, and where its content
    /// starts on the screen now: a body's room is worked out from these, not from where
    /// egui's keeping the window on screen may have moved it.
    top: f32,
    content_top: f32,
    density: Density,
    surface: Surface,
    pad: f32,
    width: f32,
    rgb: [u8; 3],
    /// The bottom of each body laid out so far this frame: each keeps its own scroll and
    /// height.
    bottoms: Vec<f32>,
    /// The footer height each body's room was worked out with this pass.
    used_after: Vec<f32>,
    /// The chosen tab, once the tabs are drawn: each tab's bodies scroll on their own.
    tab: Option<usize>,
}

impl Shell<'_> {
    /// A strip of tabs, spread by their widths with even gaps of at least [`TAB_GAP`]; the
    /// chosen one bright and underlined, a rule under the strip. On [`Surface::Framed`],
    /// crisp bordered tab cells with a tinted active cell and full-width rule. The tab
    /// clicked, if it is not the chosen one. The window widens to fit them in the same frame:
    /// a pass that finds them wider than the window is laid out again at their width.
    pub fn tabs(&mut self, labels: &[&str], chosen: usize) -> Option<usize> {
        let framed = self.surface == Surface::Framed;
        let font = FontId::proportional(if framed { FRAMED_ENTRY_EM } else { ENTRY_EM });
        let widths: Vec<f32> = labels.iter().map(|l| self.ui.painter().layout_no_wrap((*l).to_string(), font.clone(), Color32::PLACEHOLDER).size().x).collect();
        let pad_x = if framed { FRAMED_TAB_PAD_X } else { 0.0 };
        let min_gap = if framed { FRAMED_TAB_GAP } else { TAB_GAP };
        let cell_min: Vec<f32> = widths.iter().map(|w| w + 2.0 * pad_x).collect();
        let total: f32 = cell_min.iter().sum();
        let gaps = labels.len().saturating_sub(1) as f32;
        let wanted = total + gaps * min_gap + 2.0 * self.pad;
        // The widest strip of this pass, should a tool draw more than one.
        self.nav.wanted_now = self.nav.wanted_now.max(wanted);
        if wanted > self.width + 2.0 * self.pad + 0.5 {
            // The tabs want a wider window than this pass has (new or longer labels): lay
            // out again at that width rather than show tabs running past the edge.
            self.ui.ctx().request_discard("a tool window's tabs widened it");
        }
        let enabled = self.ui.is_enabled();
        let (i, _) = self.nav.begin(RowKind::Tabs, &labels.join(" "), enabled);
        let strip_h = if framed { LIST_FRAMED + UNDERLINE + 4.0 } else { LIST_STEP + UNDERLINE + RULE + 4.0 };
        if framed {
            self.ui.add_space(4.0);
        }
        let (strip, _) = self.ui.allocate_exact_size(egui::vec2(self.width, strip_h), Sense::hover());
        self.tab = Some(chosen);
        let mut out = None;
        let mut parts = Vec::with_capacity(labels.len());
        if framed {
            let n = labels.len().max(1) as f32;
            let extra = (self.width - total - gaps * min_gap).max(0.0) / n;
            let mut x = strip.left();
            let base_y = strip.bottom() - 1.0;
            // Draw the baseline rule before the active tab so its bright accent bar sits cleanly on top.
            self.ui.painter().hline(strip.x_range(), base_y, Stroke::new(1.0, faint(self.rgb, FRAMED_BORDER_ALPHA)));
            for (k, (label, min_w)) in labels.iter().zip(&cell_min).enumerate() {
                let cw = min_w + extra;
                let rect = Rect::from_min_max(egui::pos2(x, strip.top()), egui::pos2(x + cw, base_y));
                let resp = self.ui.interact(rect, self.ui.id().with(("nvf-tab", k)), Sense::click());
                let active = k == chosen;
                let hovered = resp.hovered();
                if active {
                    self.ui.painter().rect_filled(rect, 0.0, faint(self.rgb, TAB_ACTIVE_ALPHA));
                    let edge = Stroke::new(1.0, faint(self.rgb, FRAMED_BORDER_ALPHA));
                    self.ui.painter().line_segment([rect.left_bottom(), rect.left_top()], edge);
                    self.ui.painter().line_segment([rect.left_top(), rect.right_top()], edge);
                    self.ui.painter().line_segment([rect.right_top(), rect.right_bottom()], edge);
                    let bar = Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - UNDERLINE + 0.5), egui::pos2(rect.right(), rect.bottom() + 0.5));
                    self.ui.painter().rect_filled(bar, 0.0, shade(self.rgb, BRIGHT));
                } else if hovered {
                    self.ui.painter().rect_filled(rect, 0.0, faint(self.rgb, HOVER_ALPHA));
                }
                let c = shade(self.rgb, if active || hovered { BRIGHT } else { NORMAL });
                self.ui.painter().text(rect.center(), Align2::CENTER_CENTER, *label, font.clone(), c);
                if resp.clicked() && !active {
                    out = Some(k);
                }
                parts.push(rect);
                x += cw + min_gap;
            }
            self.ui.add_space(4.0);
        } else {
            let gap = if gaps > 0.0 { ((self.width - total) / gaps).max(TAB_GAP) } else { 0.0 };
            let mut x = strip.left();
            for (k, (label, w)) in labels.iter().zip(&widths).enumerate() {
                let rect = Rect::from_min_max(egui::pos2(x, strip.top()), egui::pos2(x + w, strip.bottom() - RULE));
                let resp = self.ui.interact(rect, self.ui.id().with(("nvf-tab", k)), Sense::click());
                let lit = k == chosen || resp.hovered();
                let c = shade(self.rgb, if lit { BRIGHT } else { DIM });
                self.ui.painter().text(egui::pos2(x, strip.top() + LIST_STEP / 2.0), Align2::LEFT_CENTER, *label, font.clone(), c);
                if k == chosen {
                    let bar = Rect::from_min_max(egui::pos2(x, rect.bottom() - UNDERLINE - 2.0), egui::pos2(x + w, rect.bottom() - 2.0));
                    self.ui.painter().rect_filled(bar, 0.0, c);
                }
                if resp.clicked() && k != chosen {
                    out = Some(k);
                }
                parts.push(rect);
                x += w + gap;
            }
            self.ui.painter().hline(strip.x_range(), strip.bottom() - RULE / 2.0, Stroke::new(RULE, shade(self.rgb, DIM)));
        }
        self.nav.end(i, strip, parts, false);
        out
    }

    /// A thin horizontal divider between sections of the shell (for example, above a footer
    /// button bar) [design].
    pub fn rule(&mut self) {
        let h = if self.surface == Surface::Framed { GAP + 2.0 } else { RULE + 2.0 * GAP };
        let (r, _) = self.ui.allocate_exact_size(egui::vec2(self.width, h), Sense::hover());
        let stroke = match self.surface {
            Surface::Soft => Stroke::new(RULE, shade(self.rgb, DIM)),
            Surface::Framed => Stroke::new(1.0, faint(self.rgb, RULE_ALPHA)),
        };
        self.ui.painter().hline(r.x_range(), r.center().y, stroke);
    }

    /// A body of rows. It scrolls when it would run past the view (room left for what
    /// came after it in the last frame: the buttons, the notices) and keeps the height of
    /// the tallest body it has had since the window opened, so switching tabs does not
    /// make the window jump (as Photo Mode keeps its longest tab's height) [design]; a
    /// window opened again starts from its first tab's own height.
    pub fn rows<R>(&mut self, add: impl FnOnce(&mut Rows) -> R) -> R {
        let block = self.bottoms.len();
        let tallest = self.nav.tallest.get(block).copied().unwrap_or(0.0);
        let after = self.nav.after.get(block).copied().unwrap_or(FOOTER_GUESS);
        self.used_after.push(after);
        let above = self.ui.cursor().top() - self.content_top;
        let view_h = self.ui.ctx().content_rect().height();
        let min_h = 2.0 * if self.surface == Surface::Framed { LIST_FRAMED } else { LIST_STEP };
        let room = (view_h - self.top - self.pad - above - after - self.pad).max(min_h);
        let (density, surface, width, rgb) = (self.density, self.surface, self.width, self.rgb);
        let nav = &mut *self.nav;
        let (out, height) = egui::ScrollArea::vertical()
            .id_salt(("nvf-tool-body", block, self.tab))
            .max_height(room)
            .auto_shrink([false, true])
            .show(self.ui, |ui| {
                ui.set_min_height(tallest.min(room));
                // The rows take the width the scroll area gives its content: less the scroll
                // bar's room when it shows, so the bar never widens the window.
                let width = ui.available_width().min(width);
                let out = add(&mut Rows::new(ui, nav, density, surface, width, rgb));
                (out, ui.min_rect().height())
            })
            .inner;
        if self.nav.tallest.len() <= block {
            self.nav.tallest.resize(block + 1, 0.0);
        }
        self.nav.tallest[block] = height.max(tallest);
        self.bottoms.push(self.ui.min_rect().bottom());
        out
    }

    /// A notice line (saved, refused, unsaved changes) in the small print, wrapped.
    pub fn status(&mut self, line: &str, tone: Tone) {
        let em = if self.surface == Surface::Framed { FRAMED_SMALL_EM } else { SMALL_EM };
        self.ui.add(Label::new(RichText::new(line).font(FontId::proportional(em)).color(shade(self.rgb, tone.brightness()))).wrap());
    }

    /// The help lines, dim, last in the window.
    pub fn help(&mut self, lines: &[&str]) {
        self.ui.add_space(GAP);
        for line in lines {
            self.status(line, Tone::Dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_kit::headless::Headless;

    #[test]
    fn tabs_widen_the_panel_for_long_labels() {
        let h = Headless::new();
        let short = ["One", "Two"];
        let long = ["A rather long first tab", "And a second tab, longer", "Third"];
        let show = |labels: &[&str]| {
            h.settle(|ctx| {
                ToolWindow::new(("t", labels.len()), "Tool").show(ctx, |s| {
                    s.tabs(labels, 0);
                })
            })
        };
        let narrow = show(&short);
        assert!((narrow.rect.width() - PANEL_W).abs() < 1.0, "{:?}", narrow.rect);
        let wide = show(&long);
        assert!(wide.rect.width() > PANEL_W + 50.0, "{:?}", wide.rect);
        let tabs = &wide.rows[0];
        assert_eq!(tabs.kind, RowKind::Tabs);
        for w in tabs.parts.windows(2) {
            assert!(w[1].left() - w[0].right() >= TAB_GAP - 0.5, "the tabs never run together");
        }
        assert!(wide.rect.right() <= 1280.0 - PANEL_RIGHT + 0.5, "anchored at the right");
    }

    #[test]
    fn a_tall_body_scrolls_and_the_window_stays_put() {
        let h = Headless::new();
        let mut v = 0.5;
        // A footer much taller than the first frame's guess: the body makes room for it.
        let draw = |ctx: &egui::Context, v: &mut f32| {
            ToolWindow::new("tall", "Tool").density(Density::Compact).show(ctx, |s| {
                s.rows(|r| {
                    for k in 0..40 {
                        r.slider(&format!("Row {k}"), v, 0.0..=1.0);
                    }
                });
                s.rows(|r| r.buttons(&[("One", true), ("Two", true)]));
                for _ in 0..8 {
                    s.status("A notice line under the body.", Tone::Dim);
                }
            })
        };
        let a = h.settle(|ctx| draw(ctx, &mut v));
        let b = h.pass(Vec::new(), |ctx| draw(ctx, &mut v));
        assert_eq!(a.rect, b.rect, "settled");
        assert!((a.rect.top() - PANEL_TOP).abs() < 0.5, "not pushed up: {:?}", a.rect);
        assert!(a.rect.bottom() <= crate::tool_kit::headless::VIEW.y + 1.0, "{:?}", a.rect);
        assert!(a.rect.bottom() > crate::tool_kit::headless::VIEW.y - 2.0, "the body takes the room it has, not egui's 400-unit first guess: {:?}", a.rect);
        assert!(a.rows.len() == 40 + 1 && a.rows[39].rect.bottom() > a.rect.bottom(), "the body scrolls");
    }

    #[test]
    fn a_reopened_window_forgets_its_tallest_body() {
        let h = Headless::new();
        let mut v = 0.5;
        let draw = |ctx: &egui::Context, v: &mut f32, n: usize| {
            ToolWindow::new("reopen", "Tool").density(Density::Compact).show(ctx, |s| {
                s.rows(|r| {
                    for k in 0..n {
                        r.slider(&format!("Row {k}"), v, 0.0..=1.0);
                    }
                });
            })
        };
        let tall = h.settle(|ctx| draw(ctx, &mut v, 12));
        let kept = h.settle(|ctx| draw(ctx, &mut v, 2));
        assert!((kept.rect.height() - tall.rect.height()).abs() < 0.5, "while open, a shorter tab keeps the tallest height: {:?} {:?}", kept.rect, tall.rect);
        // Closed for a pass, then opened on the short body.
        h.pass(Vec::new(), |_| ());
        let short = h.settle(|ctx| draw(ctx, &mut v, 2));
        assert!(short.rect.height() < tall.rect.height() - 300.0, "reopened, the window hugs its body: {:?} after {:?}", short.rect, tall.rect);
    }

    #[test]
    fn the_first_frame_after_a_reopen_is_already_settled() {
        // Short tabs (no discard of their own) over a body that scrolls under a footer
        // taller than the first-frame guess: only the reopen's own pass settles it.
        let h = Headless::new();
        let mut v = 0.5;
        let settled = h.settle(|ctx| tall_with_footer(ctx, "reopen", &mut v));
        // Closed for a frame, then the first frame shown (egui's kept pass) of the reopen.
        h.pass(Vec::new(), |_| ());
        let first = h.pass(Vec::new(), |ctx| tall_with_footer(ctx, "reopen", &mut v));
        assert_eq!(first.rect, settled.rect, "no frame with the guessed footer room or out of place");
    }

    #[test]
    fn the_first_frame_after_a_reopen_has_the_tabs_width() {
        let h = Headless::new();
        let long = ["A rather long first tab", "And a second tab, longer", "Third"];
        let draw = |ctx: &egui::Context| {
            ToolWindow::new("reopen-tabs", "Tool").show(ctx, |s| {
                s.tabs(&long, 0);
            })
        };
        let settled = h.settle(draw);
        assert!(settled.rect.width() > PANEL_W + 50.0);
        // Closed for a frame, then the first frame shown (egui's kept pass) of the reopen.
        h.pass(Vec::new(), |_| ());
        let first = h.pass(Vec::new(), draw);
        assert_eq!(first.rect, settled.rect, "no frame at the narrow width or out of place");
    }

    #[test]
    fn a_fresh_contexts_first_window_is_settled() {
        // Headless::new has run one empty pass, as the tool panel's font pass does: the
        // window's first pass is not the context's first.
        let h = Headless::new();
        let mut v = 0.5;
        let first = h.pass(Vec::new(), |ctx| tall_with_footer(ctx, "fresh", &mut v));
        let settled = h.settle(|ctx| tall_with_footer(ctx, "fresh", &mut v));
        assert_eq!(first.rect, settled.rect, "the first frame shown is already the settled one");
    }

    /// Two short tabs, a 40-row body and eight notice lines under it.
    fn tall_with_footer(ctx: &egui::Context, id: &str, v: &mut f32) -> Shown<()> {
        ToolWindow::new(id, "Tool").density(Density::Compact).show(ctx, |s| {
            s.tabs(&["One", "Two"], 0);
            s.rows(|r| {
                for k in 0..40 {
                    r.slider(&format!("Row {k}"), v, 0.0..=1.0);
                }
            });
            for _ in 0..8 {
                s.status("A notice line under the body.", Tone::Dim);
            }
        })
    }

    #[test]
    fn a_switched_off_window_takes_no_keys() {
        let h = Headless::new();
        let mut v = 0.5;
        let draw = |ctx: &egui::Context, v: &mut f32, on: bool| {
            ToolWindow::new("keys", "Tool").density(Density::Compact).enabled(on).show(ctx, |s| {
                s.rows(|r| {
                    r.slider("Value", v, 0.0..=1.0);
                })
            })
        };
        h.settle(|ctx| draw(ctx, &mut v, true));
        let key = |key: egui::Key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        h.pass(vec![key(egui::Key::Tab)], |ctx| draw(ctx, &mut v, true));
        h.pass(Vec::new(), |ctx| draw(ctx, &mut v, true));
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "Tab gave the slider the keys");
        // A dialog comes up: the window is switched off, its widget lets go of the keys and
        // an arrow moves nothing.
        h.pass(Vec::new(), |ctx| draw(ctx, &mut v, false));
        assert_eq!(h.ctx.memory(|m| m.focused()), None, "the focus is let go");
        h.pass(vec![key(egui::Key::ArrowRight)], |ctx| draw(ctx, &mut v, false));
        assert_eq!(v, 0.5);
    }

    #[test]
    fn tabs_widening_while_open_never_overshoot_the_right_edge() {
        let h = Headless::new();
        let draw = |ctx: &egui::Context, labels: &[&str]| {
            ToolWindow::new("widen", "Tool").show(ctx, |s| {
                s.tabs(labels, 0);
            })
        };
        let narrow = h.settle(|ctx| draw(ctx, &["One", "Two"]));
        let long = ["A rather long first tab", "And a second tab, longer", "Third"];
        let first = h.pass(Vec::new(), |ctx| draw(ctx, &long));
        let right = crate::tool_kit::headless::VIEW.x - PANEL_RIGHT;
        // egui rounds an area's left edge to whole pixels, so the right edge may be off by
        // half a unit at one pixel per unit [documented: egui 0.36.2 `containers/area.rs`,
        // `round_area_position`].
        assert!((narrow.rect.right() - right).abs() <= 0.5 + 1e-3);
        assert!((first.rect.right() - right).abs() <= 0.5 + 1e-3, "the first wide frame keeps the right edge: {:?}", first.rect);
        assert!(first.rect.width() > PANEL_W + 50.0, "and is already wide: {:?}", first.rect);
        let tabs = &first.rows[0];
        assert!(tabs.parts.iter().all(|p| p.right() <= first.rect.right() - PAD + 0.5), "no tab past the edge: {:?}", tabs.parts);
        assert_eq!(h.settle(|ctx| draw(ctx, &long)).rect, first.rect, "and nothing moves after");
    }

    #[test]
    fn content_wider_than_the_window_keeps_the_right_margin() {
        let h = Headless::new();
        let right = crate::tool_kit::headless::VIEW.x - PANEL_RIGHT;
        // A label that will not wrap, wider than the window's inner width.
        let draw = |ctx: &egui::Context| {
            ToolWindow::new("overflow", "Tool").show(ctx, |s| {
                s.ui.add(Label::new("An unwrappable line of text that runs well past the window's width").extend());
            })
        };
        let first = h.pass(Vec::new(), draw);
        assert!(first.rect.width() > PANEL_W + 10.0, "the content runs wider: {:?}", first.rect);
        assert!((first.rect.right() - right).abs() <= 0.5 + 1e-3, "the right edge stays at the margin: {:?}", first.rect);
        assert_eq!(h.settle(draw).rect, first.rect, "and nothing moves after");
        // The long line goes (a tab switch): the first frame without it is already back at
        // the window's own width with the right edge at the margin.
        let short = |ctx: &egui::Context| {
            ToolWindow::new("overflow", "Tool").show(ctx, |s| {
                s.ui.add(Label::new("Short"));
            })
        };
        let back = h.pass(Vec::new(), short);
        assert!(back.rect.width() < first.rect.width() - 10.0, "narrow again at once: {:?}", back.rect);
        assert!((back.rect.right() - right).abs() <= 0.5 + 1e-3, "the right edge stays at the margin: {:?}", back.rect);
        assert_eq!(h.settle(short).rect, back.rect, "and nothing moves after");
    }

    #[test]
    fn tab_click_returns_the_other_tab_only() {
        let h = Headless::new();
        let draw = |ctx: &egui::Context| ToolWindow::new("tabs", "Tool").show(ctx, |s| s.tabs(&["One", "Two"], 0));
        let shown = h.settle(draw);
        let parts = shown.rows[0].parts.clone();
        assert_eq!(h.click(parts[1].center(), draw).inner, Some(1));
        h.settle(draw);
        assert_eq!(h.click(parts[0].center(), draw).inner, None, "the chosen tab");
    }

    #[test]
    fn framed_window_anchors_at_its_own_margin_and_widens_for_long_tabs() {
        let h = Headless::new();
        let right = crate::tool_kit::headless::VIEW.x - FRAMED_PANEL_RIGHT;
        let short = h.settle(|ctx| {
            ToolWindow::new("framed-short", "Tool").surface(Surface::Framed).density(Density::Compact).width(460.0).show(ctx, |s| {
                s.tabs(&["Tone", "Grading", "Bloom", "Post"], 0);
                s.rule();
                s.rows(|r| r.buttons(&[("Save", false), ("Close", true)]));
            })
        });
        assert!((short.rect.width() - 460.0).abs() < 1.0, "{:?}", short.rect);
        assert!((short.rect.right() - right).abs() <= 0.5 + 1e-3, "framed margin: {:?}", short.rect);
        let long = ["A rather long first tab", "And a second tab, longer", "Third"];
        let wide = h.settle(|ctx| ToolWindow::new("framed-wide", "Tool").surface(Surface::Framed).width(460.0).show(ctx, |s| s.tabs(&long, 0)));
        assert!(wide.rect.width() > 460.0 + 40.0, "{:?}", wide.rect);
        assert!((wide.rect.right() - right).abs() <= 0.5 + 1e-3, "keeps framed right edge: {:?}", wide.rect);
        let parts = &wide.rows[0].parts;
        for w in parts.windows(2) {
            assert!(w[1].left() - w[0].right() >= FRAMED_TAB_GAP - 0.5, "framed tabs never collide");
        }
    }

    #[test]
    fn framed_modal_settles_on_its_first_frame() {
        let h = Headless::new();
        let mut name = String::from("Look");
        let draw = |ctx: &egui::Context, name: &mut String| {
            ToolModal::new("framed-modal").title("Duplicate").surface(Surface::Framed).show(ctx, |r| {
                r.text_field("Name", name);
                r.buttons(&[("Save", true), ("Cancel", true)])
            })
        };
        let first = h.pass(Vec::new(), |ctx| draw(ctx, &mut name));
        let settled = h.settle(|ctx| draw(ctx, &mut name));
        assert_eq!(first.rect, settled.rect);
        assert_eq!(first.rows.len(), 2);
        assert_eq!(h.click(settled.rows[1].parts[0].center(), |ctx| draw(ctx, &mut name)).inner, Some(0));
    }
}
