//! The kit's egui theme: the fonts, an egui [`Style`] made from a [`Look`], and [`keep`],
//! which puts both on a context and keeps them in step with the HUD colour and the view.
//!
//! - **One font, two weights** [design]: the HUD's bundled Roboto Condensed
//!   ([`vector_font::FONT_BYTES`]) is the only font, at its default weight for every egui
//!   family and once more at the menus' bold weight ([`vector_font::BOLD`]) for titles and
//!   headings, set on the variable font's weight axis (egui's `FontTweak::coords`
//!   [documented: epaint 0.36.2, `text/fonts.rs`]). No egui font is shipped.
//! - **No egui grey or blue** [design]: every colour of the style is the HUD colour at a
//!   brightness ([`super::look::shade`]), the HUD colour under an alpha
//!   ([`super::look::faint`]), black under an alpha, or nothing, so tooltips, popups and
//!   any plain egui widget a tool still uses follow the HUD colour too.
//! - **The style on a change only** [design]: [`keep`] sets the style only when the HUD
//!   colour changed (the style uses nothing else). egui's pixels per point is asked for on
//!   every pass, since the desktop scale egui zooms over may arrive late or change; asking
//!   for the value it has is a no-op (a real change rebuilds egui's font atlas once, and
//!   the pass drawn at the old scale is laid out again).

use super::look::*;
use crate::vector_font;
use bevy_egui::egui::{self, epaint::text::VariationCoords, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Margin, Shadow, Stroke, Style, TextStyle, Theme, Visuals};
use std::sync::Arc;

/// The bold family's name: titles and headings.
pub const BOLD: &str = "nvf-bold";

/// The bundled font at the bold weight, at `size` units.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

/// The kit's fonts: the bundled font as egui's proportional and monospace families, and
/// again at the bold weight as the [`BOLD`] family.
pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::empty();
    f.font_data.insert("nvf".into(), Arc::new(FontData::from_static(vector_font::FONT_BYTES)));
    let heavy = FontTweak { coords: VariationCoords::new([(b"wght", f32::from(vector_font::BOLD))]), ..Default::default() };
    f.font_data.insert(BOLD.into(), Arc::new(FontData::from_static(vector_font::FONT_BYTES).tweak(heavy)));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        f.families.insert(family, vec!["nvf".into()]);
    }
    f.families.insert(FontFamily::Name(BOLD.into()), vec![BOLD.into()]);
    f
}

/// Black under an alpha.
fn black(alpha: f32) -> Color32 {
    Color32::from_black_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The egui style for `look` (module notes). Lengths are units: one point is one unit.
pub fn style(look: &Look) -> Style {
    let mut s = Style { visuals: Visuals::dark(), ..Default::default() };
    s.text_styles = [
        (TextStyle::Small, FontId::proportional(SMALL_EM)),
        (TextStyle::Body, FontId::proportional(ENTRY_EM)),
        (TextStyle::Button, FontId::proportional(ENTRY_EM)),
        (TextStyle::Monospace, FontId::monospace(ENTRY_EM)),
        (TextStyle::Heading, bold(TITLE_EM)),
    ]
    .into();
    s.interaction.selectable_labels = false;

    let sp = &mut s.spacing;
    sp.item_spacing = egui::vec2(GAP, 6.0);
    sp.button_padding = egui::vec2(12.0, 4.0);
    sp.interact_size.y = ROW_COMPACT - 8.0;
    sp.window_margin = Margin::same(PAD as i8);
    sp.menu_margin = Margin::same(PAD as i8);
    sp.scroll = egui::style::ScrollStyle { bar_width: 4.0, ..egui::style::ScrollStyle::thin() };
    sp.slider_rail_height = RAIL;
    sp.combo_width = PANEL_W / 2.0;
    sp.text_edit_width = PANEL_W - 2.0 * PAD;
    sp.menu_width = PANEL_W / 2.0;

    let c = |t: Tone| look.color(t);
    let flat = |fg: Tone, fg_w: f32, bg: Color32, weak: Color32, edge: Stroke| egui::style::WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: weak,
        bg_stroke: edge,
        corner_radius: CornerRadius::ZERO,
        fg_stroke: Stroke::new(fg_w, c(fg)),
        expansion: 0.0,
    };
    let v = &mut s.visuals;
    v.override_text_color = None;
    v.weak_text_color = Some(c(Tone::Dim));
    v.widgets.noninteractive = flat(Tone::Normal, 1.0, Color32::TRANSPARENT, Color32::TRANSPARENT, Stroke::new(RULE, c(Tone::Dim)));
    v.widgets.inactive = flat(Tone::Normal, 1.0, c(Tone::Dim), Color32::TRANSPARENT, Stroke::new(1.0, c(Tone::Dim)));
    v.widgets.hovered = flat(Tone::Bright, 1.5, c(Tone::Bright), look.faint(HOVER_ALPHA), Stroke::new(1.0, c(Tone::Bright)));
    v.widgets.active = flat(Tone::Bright, 2.0, c(Tone::Bright), look.faint(PRESS_ALPHA), Stroke::new(1.0, c(Tone::Bright)));
    v.widgets.open = v.widgets.hovered;
    v.selection.bg_fill = look.faint(SELECT_ALPHA);
    v.selection.stroke = Stroke::new(1.0, c(Tone::Bright));
    v.text_cursor.stroke = Stroke::new(2.0, c(Tone::Bright));
    v.ime_composition.active_underline_stroke = Stroke::new(2.0, c(Tone::Bright));
    v.ime_composition.inactive_underline_stroke = Stroke::new(2.0, c(Tone::Dim));
    v.hyperlink_color = c(Tone::Bright);
    v.window_fill = black(BACKDROP);
    v.panel_fill = black(BACKDROP);
    v.window_stroke = Stroke::new(1.0, c(Tone::Dim));
    v.window_shadow = Shadow::NONE;
    v.popup_shadow = Shadow::NONE;
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.extreme_bg_color = black(0.6);
    v.text_edit_bg_color = Some(black(0.6));
    v.code_bg_color = black(0.6);
    v.faint_bg_color = look.faint(0.05);
    v.warn_fg_color = c(Tone::Bright);
    v.error_fg_color = c(Tone::Bright);
    v.slider_trailing_fill = false;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: TICK.x / TICK.y };
    // egui fades a disabled widget by opacity: a row at rest lands at the disabled tone.
    v.disabled_alpha = DISABLED / NORMAL;
    v.striped = false;
    v.button_frame = true;
    s
}

/// The kit's egui options: no Ctrl +/- zoom of egui's own (the kit sets the scale), and up
/// to three passes in a frame, so a frame that opens a window can measure it (its tabs,
/// its footer), lay it out with those measures and still check them (a third pass when a
/// measure moved) before anything is shown [design]. egui's default is two
/// [documented: egui 0.36.2 `memory/mod.rs`, `Options::max_passes`]; the count takes
/// effect from the next frame (egui reads it when a frame starts).
pub fn prepare(ctx: &egui::Context) {
    ctx.options_mut(|o| {
        o.zoom_with_keyboard = false;
        o.max_passes = std::num::NonZeroUsize::new(3).expect("three");
    });
}

/// Keeps the look of now on `ctx` for a view `physical_height` pixels high; call it on
/// every pass.
///
/// - egui's pixels per point is asked for on every pass: egui makes it a zoom over the
///   operating system's scale, and that scale may arrive after the first pass or change
///   with the monitor, so a zoom set once would drift. Asking for the value egui already
///   has changes nothing [documented: egui 0.36.2, `Context::set_pixels_per_point` and
///   `set_zoom_factor` compare first]. A new value takes effect at the next pass, so a pass
///   drawn at another scale asks egui to discard it and lay out again at the new one
///   (`request_discard`: the kit allows three passes in a frame, [`prepare`]; the next pass
///   is at the scale asked for, so it does not ask again).
/// - The style for both of egui's themes and no Ctrl +/- zoom of egui's own are set only
///   when the HUD colour differs from `last`'s (the style uses nothing else of the look).
///   Whether the look changed at all; logs `tool kit: look for HUD colour <r>,<g>,<b> at
///   <ppu> px per unit` when it did.
///
/// Unchanged, it costs a colour load, a multiply and a few compares.
pub fn keep(ctx: &egui::Context, physical_height: f32, last: &mut Option<Look>) -> bool {
    let look = Look::current(physical_height);
    ctx.set_pixels_per_point(look.ppu);
    if (ctx.pixels_per_point() - look.ppu).abs() > 1e-3 {
        ctx.request_discard("the tool kit's scale changed");
    }
    if last.is_some_and(|l| l.same(&look)) {
        return false;
    }
    if last.is_none_or(|l| l.rgb != look.rgb) {
        let style = Arc::new(style(&look));
        ctx.set_style_of(Theme::Dark, style.clone());
        ctx.set_style_of(Theme::Light, style);
        prepare(ctx);
    }
    *last = Some(look);
    let [r, g, b] = look.rgb;
    bevy::log::info!("tool kit: look for HUD colour {r},{g},{b} at {:.3} px per unit", look.ppu);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface;

    fn every_colour(s: &Style) -> Vec<Color32> {
        let v = &s.visuals;
        let mut out = vec![
            v.selection.bg_fill,
            v.selection.stroke.color,
            v.text_cursor.stroke.color,
            v.ime_composition.active_underline_stroke.color,
            v.ime_composition.inactive_underline_stroke.color,
            v.hyperlink_color,
            v.window_fill,
            v.panel_fill,
            v.window_stroke.color,
            v.extreme_bg_color,
            v.code_bg_color,
            v.faint_bg_color,
            v.warn_fg_color,
            v.error_fg_color,
        ];
        out.extend(v.text_edit_bg_color);
        out.extend(v.weak_text_color);
        out.extend(v.override_text_color);
        for w in [&v.widgets.noninteractive, &v.widgets.inactive, &v.widgets.hovered, &v.widgets.active, &v.widgets.open] {
            out.extend([w.bg_fill, w.weak_bg_fill, w.bg_stroke.color, w.fg_stroke.color]);
        }
        out
    }

    #[test]
    fn style_follows_the_hud_colour() {
        let amber = style(&Look { rgb: interface::AMBER_RGB, ppu: 1.0 });
        let _green = interface::colours_at([26, 255, 128], interface::AMBER_RGB);
        let green = style(&Look::current(960.0));
        assert_eq!(amber.visuals.widgets.inactive.fg_stroke.color, shade(interface::AMBER_RGB, NORMAL));
        assert_eq!(green.visuals.widgets.inactive.fg_stroke.color, shade([26, 255, 128], NORMAL));
        assert_ne!(amber.visuals.widgets.inactive.fg_stroke.color, green.visuals.widgets.inactive.fg_stroke.color);
    }

    #[test]
    fn no_egui_grey_or_blue() {
        for (name, rgb) in crate::ui_colour::PRESETS {
            let s = style(&Look { rgb, ppu: 1.0 });
            let shades: Vec<Color32> = [BRIGHT, NORMAL, DIM, DISABLED].map(|b| shade(rgb, b)).into();
            let faints: Vec<Color32> = [HOVER_ALPHA, PRESS_ALPHA, SELECT_ALPHA, 0.05].map(|a| faint(rgb, a)).into();
            for c in every_colour(&s) {
                let blackish = c.r() == 0 && c.g() == 0 && c.b() == 0;
                assert!(c.a() == 0 || blackish || shades.contains(&c) || faints.contains(&c), "{name}: {c:?} is not the HUD colour");
            }
        }
    }

    #[test]
    fn disabled_lands_near_disabled_tone() {
        let s = style(&Look { rgb: interface::AMBER_RGB, ppu: 1.0 });
        assert!((NORMAL * s.visuals.disabled_alpha - DISABLED).abs() < 1.0);
    }

    #[test]
    fn fonts_are_the_bundled_bytes_only() {
        let f = fonts();
        assert_eq!(f.font_data.len(), 2);
        for d in f.font_data.values() {
            assert_eq!(d.font.as_ref(), vector_font::FONT_BYTES);
        }
        assert_eq!(f.font_data["nvf"].tweak.coords, VariationCoords::default());
        assert_eq!(f.font_data[BOLD].tweak.coords, VariationCoords::new([(b"wght", 700.0)]));
        assert_eq!(f.families[&FontFamily::Proportional], vec!["nvf".to_string()]);
        assert_eq!(f.families[&FontFamily::Monospace], vec!["nvf".to_string()]);
        assert_eq!(f.families[&FontFamily::Name(BOLD.into())], vec![BOLD.to_string()]);
    }

    #[test]
    fn keep_applies_once_per_change() {
        let ctx = egui::Context::default();
        let mut last = None;
        let want = 1.125 * interface::unit_scale();
        // A frame as the tool panel draws one: `keep` inside the pass, the operating
        // system's scale as bevy_egui hands it (none yet on the first pass).
        // Returns whether the first pass applied the look and the scale of the frame's last
        // pass (the one egui keeps).
        let frame = |native: Option<f32>, last: &mut Option<Look>| {
            let mut raw = egui::RawInput::default();
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = native;
            let mut applied = Vec::new();
            let mut drawn_at = 0.0;
            let _ = ctx.run_ui(raw, |ui| {
                applied.push(keep(ui.ctx(), 1080.0, last));
                drawn_at = ui.ctx().pixels_per_point();
            });
            (applied[0], drawn_at)
        };
        let (applied, drawn_at) = frame(None, &mut last);
        assert!(applied, "the first pass applies");
        assert!((drawn_at - want).abs() < 1e-4, "and the frame is drawn at the kit's scale: {drawn_at}");
        let (applied, drawn_at) = frame(Some(1.5), &mut last);
        assert!(!applied, "nothing changed: the style is not set again");
        assert!((drawn_at - want).abs() < 1e-4, "a 150 % desktop scale arriving late is undone in the frame it arrives: {drawn_at}");
        let (_, drawn_at) = frame(Some(1.0), &mut last);
        assert!((drawn_at - want).abs() < 1e-4, "and so is a move to a 100 % monitor: {drawn_at}");
        frame(Some(1.0), &mut last);
        assert!(!ctx.has_requested_repaint(), "settled, asking for the same scale every pass asks for no repaint");
        assert!(!ctx.options(|o| o.zoom_with_keyboard));
        assert!(!keep(&ctx, 1080.0, &mut last));
        let _green = interface::colours_at([26, 255, 128], interface::AMBER_RGB);
        assert!(keep(&ctx, 1080.0, &mut last), "a new HUD colour");
        assert_eq!(ctx.style_of(Theme::Dark).visuals.widgets.inactive.fg_stroke.color, shade([26, 255, 128], NORMAL));
        let before = ctx.style_of(Theme::Dark);
        assert!(keep(&ctx, 720.0, &mut last), "a new view height");
        assert!(Arc::ptr_eq(&before, &ctx.style_of(Theme::Dark)), "the style is not rebuilt for a new height");
    }
}
