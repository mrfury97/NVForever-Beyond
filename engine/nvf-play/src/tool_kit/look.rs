//! The kit's look as numbers: the brightnesses, the lengths and the letter sizes every tool
//! window is drawn with, and the HUD colour and scale it is drawn at ([`Look`]).
//!
//! Lengths are interface units, and one egui point is one unit (`super::theme::keep` sets
//! egui's pixels per point so), so the values below are Photo Mode's own constants where it
//! has one (`crate::photo_mode`'s panel) [design]. Colours are the HUD colour
//! ([`crate::interface::hud_rgb`]) at a brightness, worked out as
//! [`crate::interface::tint`] does, never a fixed amber [design].

use crate::interface;
use crate::vector_font;
use bevy_egui::egui::{Color32, Vec2};

/// The title, the chosen tab, a hovered or focused row, the chosen list item: Photo Mode's
/// chosen row [observed: photo_mode.rs, the chosen row at full brightness].
pub const BRIGHT: f32 = 255.0;
/// Section headings and resting slider thumbs on [`super::Surface::Framed`]: brighter than
/// resting rows so structure reads at a glance without competing with the active row
/// [design].
pub const EMPHASIS: f32 = 225.0;
/// Rows at rest and body lines: Photo Mode's usable rows in its list tabs, `DIM + 50`
/// [observed: photo_mode.rs].
pub const NORMAL: f32 = 170.0;
/// The subtitle, help and status lines, inactive tabs, the slider rail and the rules:
/// Photo Mode's `DIM` [observed: photo_mode.rs].
pub const DIM: f32 = 120.0;
/// Rows and buttons that cannot be used: Photo Mode's unusable rows, `DIM - 50`
/// [observed: photo_mode.rs].
pub const DISABLED: f32 = 70.0;

/// How dark the soft sheet behind a window is: the top menus' sheet
/// ([`interface::TOP_MENU_SHADE`]) [documented: interface.rs].
pub const BACKDROP: f32 = interface::TOP_MENU_SHADE;
/// The sheet's soft edge: [`SHEET_RINGS`] blurred rectangles, each fading over this many
/// units, set [`RING_STEP`] apart, so their straight ramps add up to an S-shaped fade some
/// 160 units wide, near Photo Mode's smoothstep over 32 pixels drawn three times larger
/// [design: Photo Mode's `soft_image`; egui's blur alone is a straight ramp, which read as
/// a hard edge in the pictures].
pub const FEATHER: f32 = 64.0;
pub const SHEET_RINGS: usize = 4;
pub const RING_STEP: f32 = 32.0;
/// How far the sheet reaches past the window's content (the middle of its fade)
/// [design: Photo Mode's reaches 110 and 80 units past its panel's edge; the kit's content
/// already sits [`PAD`] inside].
pub const REACH: Vec2 = Vec2::new(90.0, 60.0);
/// The faint bar under a hovered or focused row, as an alpha of the HUD colour [design].
pub const HOVER_ALPHA: f32 = 0.08;
/// A pressed button's fill [design].
pub const PRESS_ALPHA: f32 = 0.16;
/// Selected text in a text field [design].
pub const SELECT_ALPHA: f32 = 0.35;

/// Utilitarian framed surface ([`super::Surface::Framed`]): a crisp dark panel bounded by a
/// 1-unit hairline border and New Vegas-style corner ticks, with no wide feathered haze
/// bleeding into the scene behind it [design].
pub const FRAMED_BACKDROP: f32 = 0.94;
pub const MODAL_FRAMED_BACKDROP: f32 = 0.96;
pub const FRAMED_BORDER_ALPHA: f32 = 0.55;
pub const MODAL_BORDER_ALPHA: f32 = 0.78;
pub const FRAMED_DISABLED_ALPHA: f32 = 0.55;
pub const CORNER_LEN: f32 = 12.0;
pub const CORNER_THICK: f32 = 2.0;
pub const HEADER_FILL_ALPHA: f32 = 0.08;
pub const RULE_ALPHA: f32 = 0.34;
pub const TAB_ACTIVE_ALPHA: f32 = 0.14;
pub const CONTROL_FILL_ALPHA: f32 = 0.72;
pub const CONTROL_BORDER_ALPHA: f32 = 0.44;
pub const BUTTON_FILL_ALPHA: f32 = 0.65;
pub const BUTTON_BORDER_ALPHA: f32 = 0.62;
pub const FRAMED_PAD: f32 = 16.0;
pub const FRAMED_MARKER_W: f32 = 18.0;
pub const FRAMED_PANEL_RIGHT: f32 = 28.0;
pub const FRAMED_TAB_PAD_X: f32 = 10.0;
pub const FRAMED_TAB_GAP: f32 = 6.0;
pub const FRAMED_TITLE_EM: f32 = 28.0;
pub const FRAMED_ENTRY_EM: f32 = 25.0;
pub const FRAMED_SMALL_EM: f32 = 21.0;
pub const ROW_FRAMED: f32 = 34.0;
pub const LIST_FRAMED: f32 = 30.0;
pub const FRAMED_RAIL_H: f32 = 6.0;
pub const FRAMED_TICK: Vec2 = Vec2::new(6.0, 16.0);
pub const FRAMED_VALUE_W: f32 = 68.0;

/// The window's inner margin: Photo Mode's `PAD` [observed: photo_mode.rs].
pub const PAD: f32 = 22.0;
/// The `>` marker's column: Photo Mode puts the label 24 units right of the marker
/// [observed: photo_mode.rs, label at `PAD + 24`].
pub const MARKER_W: f32 = 24.0;
/// The least gap between two tabs: Photo Mode's `TAB_GAP` [observed: photo_mode.rs].
pub const TAB_GAP: f32 = 16.0;
/// Between the parts of a row, and between buttons [design].
pub const GAP: f32 = 8.0;
/// A roomy row (label line, track under it): Photo Mode's `ROW_STEP`
/// [observed: photo_mode.rs].
pub const ROW_STEP: f32 = 62.0;
/// A roomy row's track below its label line: Photo Mode's `TRACK_DROP`
/// [observed: photo_mode.rs].
pub const TRACK_DROP: f32 = 40.0;
/// A compact row (label, track and value on one line) [design: [`ENTRY_EM`] and some air].
pub const ROW_COMPACT: f32 = 40.0;
/// A list item [design].
pub const LIST_STEP: f32 = 36.0;
/// The slider: its rail, the filled part and the tick: Photo Mode's track
/// [observed: photo_mode.rs].
pub const RAIL: f32 = 2.0;
pub const FILL: f32 = 4.0;
pub const TICK: Vec2 = Vec2::new(6.0, 18.0);
/// The bar under the chosen tab and the rule under the tab strip: Photo Mode's
/// [observed: photo_mode.rs].
pub const UNDERLINE: f32 = 3.0;
pub const RULE: f32 = 2.0;
/// The title's em, drawn bold [design: the menus' titles are bold (`vector_font::BOLD`);
/// the size near Photo Mode's title, to be tuned in the pictures].
pub const TITLE_EM: f32 = 36.0;
/// The rows' and the small print's ems: the menus' own [documented: vector_font.rs].
pub const ENTRY_EM: f32 = vector_font::ENTRY_EM;
pub const SMALL_EM: f32 = vector_font::SMALL_EM;
/// Photo Mode's panel: its width, its distance from the view's right edge and from the
/// top [observed: photo_mode.rs].
pub const PANEL_W: f32 = 430.0;
pub const PANEL_RIGHT: f32 = 70.0;
pub const PANEL_TOP: f32 = 210.0;
/// The interface's height in units [documented: interface.rs, `u`].
pub const VIEW_UNITS: f32 = 960.0;
/// A compact row's value column [design].
pub const VALUE_W: f32 = 72.0;
/// A compact row's label column, as a share of the inner width: at least
/// [`LABEL_SHARE`], widened to the window's longest slider label up to
/// [`LABEL_MAX_SHARE`] (the track keeps the rest); a longer label is cut short, and egui
/// shows the whole of it on hover [design].
pub const LABEL_SHARE: f32 = 0.42;
pub const LABEL_MAX_SHARE: f32 = 0.55;
/// A choice's value: at most this share of the row right of the marker, so the label
/// keeps room; a longer value is cut short, all of it on hover [design].
pub const CHOICE_VALUE_SHARE: f32 = 0.55;
/// A text field's label: at most this share of the row right of the marker, so the field
/// keeps room [design].
pub const TEXT_LABEL_SHARE: f32 = 0.45;
/// The most items a choice's list shows before it scrolls [design].
pub const CHOICE_LIST_ITEMS: f32 = 10.0;
/// The least pixels per unit, for a view too small to read anyway [design].
pub const MIN_PPU: f32 = 0.25;

/// `rgb` at a brightness (0 to 255): the same sums as [`interface::tint`], in sRGB bytes.
pub fn shade(rgb: [u8; 3], brightness: f32) -> Color32 {
    let c = |v: u8| (f32::from(v) * brightness / 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(c(rgb[0]), c(rgb[1]), c(rgb[2]))
}

/// The HUD colour at full brightness under an alpha (unmultiplied): the hover, press and
/// selection fills.
pub fn faint(rgb: [u8; 3], alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Pixels per unit (= per egui point) for a view `physical_height` pixels high at a UI
/// scale: the interface's 960 units fill the view's height, times the scale.
pub fn pixels_per_unit(physical_height: f32, scale: f32) -> f32 {
    (physical_height / VIEW_UNITS * scale).max(MIN_PPU)
}

/// How bright a part is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Bright,
    Normal,
    Dim,
    Disabled,
}

impl Tone {
    pub fn brightness(self) -> f32 {
        match self {
            Tone::Bright => BRIGHT,
            Tone::Normal => NORMAL,
            Tone::Dim => DIM,
            Tone::Disabled => DISABLED,
        }
    }
}

/// What the kit draws with now: the HUD colour and the pixels per unit.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub rgb: [u8; 3],
    pub ppu: f32,
}

impl Look {
    /// The HUD colour and the scale the menus draw at ([`interface::unit_scale`] outside a
    /// scope, the menu scale: what Photo Mode draws at too) for a view `physical_height`
    /// pixels high [design: the tools are menus].
    pub fn current(physical_height: f32) -> Self {
        Look { rgb: interface::hud_rgb(), ppu: pixels_per_unit(physical_height, interface::unit_scale()) }
    }

    /// The same look, but for float noise in the scale.
    pub fn same(&self, other: &Look) -> bool {
        self.rgb == other.rgb && (self.ppu - other.ppu).abs() <= 1e-3
    }

    pub fn color(&self, tone: Tone) -> Color32 {
        shade(self.rgb, tone.brightness())
    }

    pub fn faint(&self, alpha: f32) -> Color32 {
        faint(self.rgb, alpha)
    }
}

/// The contrast ratio of two opaque colours, as WCAG works it out from their relative
/// luminance [documented: WCAG 2.x, "contrast ratio"]. For the tests' check that the
/// tones stay apart.
#[cfg(test)]
fn contrast(a: Color32, b: Color32) -> f32 {
    let lum = |c: Color32| {
        let lin = bevy_egui::egui::ecolor::linear_f32_from_gamma_u8;
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_colour::PRESETS;

    #[test]
    fn shade_matches_interface_tint() {
        for (_, rgb) in PRESETS.iter().chain(&[("odd", [1u8, 128, 254])]) {
            for b in [0.0, 70.0, 120.0, 170.0, 255.0] {
                let want = interface::tint(*rgb, b).to_srgba();
                let to8 = |v: f32| (v * 255.0).round() as u8;
                assert_eq!(shade(*rgb, b), Color32::from_rgb(to8(want.red), to8(want.green), to8(want.blue)), "{rgb:?} at {b}");
            }
        }
    }

    #[test]
    fn tones_are_ordered_and_apart() {
        let tones = [Tone::Bright, Tone::Normal, Tone::Dim, Tone::Disabled];
        for w in tones.windows(2) {
            assert!(w[0].brightness() > w[1].brightness());
        }
        // A colour failing here means the tokens change, not the threshold.
        for (name, rgb) in PRESETS {
            let look = Look { rgb, ppu: 1.0 };
            for w in tones.windows(2) {
                let c = contrast(look.color(w[0]), look.color(w[1]));
                assert!(c >= 1.4, "{name}: {:?} against {:?} is {c:.2}", w[0], w[1]);
            }
        }
    }

    #[test]
    fn scale_maths() {
        assert!((pixels_per_unit(720.0, 1.0) - 0.75).abs() < 1e-6);
        assert!((pixels_per_unit(1080.0, 1.0) - 1.125).abs() < 1e-6);
        assert!((pixels_per_unit(2160.0, 1.0) - 2.25).abs() < 1e-6);
        assert!((pixels_per_unit(1080.0, 0.5) - 0.5625).abs() < 1e-6);
        assert_eq!(pixels_per_unit(0.0, 1.0), MIN_PPU);
        let a = Look { rgb: [1, 2, 3], ppu: 1.0 };
        assert!(a.same(&Look { ppu: 1.0005, ..a }) && !a.same(&Look { ppu: 1.01, ..a }) && !a.same(&Look { rgb: [1, 2, 4], ..a }));
    }

    #[test]
    fn look_follows_hud_colour() {
        let _green = interface::colours_at([26, 255, 128], interface::AMBER_RGB);
        let look = Look::current(1080.0);
        assert_eq!(look.rgb, [26, 255, 128]);
        assert_eq!(look.color(Tone::Bright), Color32::from_rgb(26, 255, 128));
    }
}
