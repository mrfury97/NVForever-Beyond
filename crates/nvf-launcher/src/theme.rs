//! The launcher's look: a table of themes (docs/design/launcher-themes.md). **Classic** is the
//! site's gold on dark blue; the others bring the feel of the game's menus. The theme in use
//! is read through [`p`] every frame, so a change shows at once.
//!
//! Player-made themes (docs/design/launcher-custom-themes.md) are palettes too: the palette in
//! use is set at run time ([`set_palette`]), with a preview layer above it ([`set_preview`]).
//!
//! **Adding a theme:** add a [`Theme`] to [`THEMES`] with a new `id`, your name as `author`
//! (and the game it is inspired by, if any), then run `cargo test -p nvf-launcher --lib theme`:
//! every theme must pass the contrast test. Colour moods only: no art, fonts or text from
//! the games, and no trademark as a theme's name (LEGAL.md).

#[cfg(feature = "desktop")]
use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};
#[cfg(feature = "desktop")]
use std::cell::Cell;

// (Desktop colour, Android field, RGB) from the site's brand and dark-blue palette: Classic's
// colours. The Android build reads these and has no other theme.
macro_rules! palette {
    ($(($name:ident, $field:literal, $r:literal, $g:literal, $b:literal)),+ $(,)?) => {
        $(
            #[cfg(feature = "desktop")]
            const $name: Color32 = Color32::from_rgb($r, $g, $b);
        )+
        #[cfg(any(feature = "mobile", test))]
        pub fn android() -> serde_json::Value {
            serde_json::json!({ $($field: 0xff00_0000u32 | ($r << 16) | ($g << 8) | $b),+ })
        }
    };
}

palette! {
    (GOLD, "gold", 0xF0, 0xA3, 0x2A),
    (ON_GOLD, "onGold", 0x15, 0x12, 0x0C),
    (BG, "bg", 0x0F, 0x11, 0x15),
    (PANEL, "panel", 0x15, 0x19, 0x22),
    (CARD, "card", 0x1B, 0x20, 0x2B),
    (BUTTON, "button", 0x21, 0x27, 0x34),
    (TEXT, "text", 0xE7, 0xE9, 0xEE),
    (WEAK, "weak", 0x9A, 0xA3, 0xB2),
}

/// One theme's colours and look switches. The colour names are Classic's: `gold` is the
/// theme's accent, whatever its hue.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// The accent: links, the open page, primary buttons, separators.
    pub gold: Color32,
    /// Text on an accent fill.
    pub on_gold: Color32,
    /// Accent-coloured text and links on the normal surfaces (equal to `gold` in the built-in
    /// themes; worked out to stay readable in player-made ones).
    pub accent_text: Color32,
    /// Text on a red (`bad`) fill, such as "Delete them" (equal to `on_gold` in the built-ins).
    pub on_bad: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub button: Color32,
    pub text: Color32,
    pub weak: Color32,
    /// The site's `--accent-hover`.
    pub gold_hover: Color32,
    /// The accent dimmed, for edges and borders only (3:1 or more on every background).
    pub gold_dim: Color32,
    /// Small accent text (the dim headings), 4.5:1 or more on a card.
    pub gold_text: Color32,
    pub button_hover: Color32,
    pub button_active: Color32,
    /// The open page's button and the countdown: the surface with a touch of the accent.
    pub selected: Color32,
    /// Selected text in a text box and a list's chosen item.
    pub selection: Color32,
    /// `--border`.
    pub line: Color32,
    pub bad: Color32,
    pub good: Color32,
    /// A mod that wins a shared loose file: the same as `good`, so a winner reads as safe.
    pub winner: Color32,
    /// A mod that loses a shared loose file: the mod still works, a copy is only shadowed.
    pub loser: Color32,
    /// A separator in the mod list: reads as a heading over the mods under it.
    pub separator: Color32,
    /// Widget corner radius in points (0: square, terminal-like).
    pub corner: u8,
    /// Section headings in capitals.
    pub upper_headings: bool,
    /// A soft glow around the open page and tab.
    pub glow: bool,
    /// Whether the theme offers scanlines (the player's switch decides if they show).
    pub scanlines: bool,
}

#[cfg(feature = "desktop")]
impl Palette {
    /// A hand-drawn shape's corner radius: `n` as the shape always had it, or 0 (square) in a
    /// theme with square corners. Images and the 1 px bars keep their own radius.
    pub fn radius(&self, n: u8) -> u8 {
        if self.corner == 0 { 0 } else { n }
    }
}

/// A theme: its INI id, the name the dropdown shows, and who made it.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// `[Launcher] Theme=` in NVForever.ini.
    pub id: &'static str,
    pub name: &'static str,
    /// The game whose menus inspired it, named only in the tooltip.
    pub inspired_by: Option<&'static str>,
    pub author: &'static str,
    pub palette: Palette,
}

#[cfg(feature = "desktop")]
const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Today's look, unchanged.
#[cfg(feature = "desktop")]
const CLASSIC: Palette = Palette {
    gold: GOLD,
    on_gold: ON_GOLD,
    accent_text: GOLD,
    on_bad: ON_GOLD,
    bg: BG,
    panel: PANEL,
    card: CARD,
    button: BUTTON,
    text: TEXT,
    weak: WEAK,
    gold_hover: rgb(0xFFB84D),
    gold_dim: rgb(0xA8721D),
    gold_text: rgb(0xC08424),
    button_hover: rgb(0x2A3140),
    button_active: rgb(0x333B4D),
    selected: rgb(0x262524),
    selection: rgb(0x5A4318),
    line: rgb(0x2A3140),
    bad: rgb(0xE06A50),
    good: rgb(0x8CC06A),
    winner: rgb(0x8CC06A),
    loser: rgb(0xE09A3C),
    separator: GOLD,
    corner: 4,
    upper_headings: false,
    glow: false,
    scanlines: false,
};

/// Warm amber on near-black. The accent is the engine's own in-game amber
/// (`engine/nvf-play/src/interface.rs` `AMBER_RGB`).
#[cfg(feature = "desktop")]
const MOJAVE: Palette = Palette {
    gold: rgb(0xFFB642),
    on_gold: rgb(0x140E04),
    accent_text: rgb(0xFFB642),
    on_bad: rgb(0x140E04),
    bg: rgb(0x0B0A07),
    panel: rgb(0x14110B),
    card: rgb(0x1C170F),
    button: rgb(0x251E13),
    text: rgb(0xF5D7A1),
    weak: rgb(0xC0A270),
    gold_hover: rgb(0xFFC766),
    gold_dim: rgb(0x9A6A22),
    gold_text: rgb(0xD99A3A),
    button_hover: rgb(0x31281A),
    button_active: rgb(0x3D3220),
    selected: rgb(0x2A2112),
    selection: rgb(0x5E4214),
    line: rgb(0x4A3A20),
    bad: rgb(0xE8664A),
    good: rgb(0xA8C56A),
    winner: rgb(0xA8C56A),
    loser: rgb(0xE8833C),
    separator: rgb(0xFFB642),
    corner: 0,
    upper_headings: true,
    glow: true,
    scanlines: true,
};

/// Green phosphor on near-black. The accent is the engine's in-game "Green" UI preset
/// (`ui_colour.rs`).
#[cfg(feature = "desktop")]
const PHOSPHOR: Palette = Palette {
    gold: rgb(0x1AFF80),
    on_gold: rgb(0x03140A),
    accent_text: rgb(0x1AFF80),
    on_bad: rgb(0x03140A),
    bg: rgb(0x050A07),
    panel: rgb(0x0A120D),
    card: rgb(0x0F1A13),
    button: rgb(0x142219),
    text: rgb(0xB8F5C8),
    weak: rgb(0x76B58A),
    gold_hover: rgb(0x5CFFA3),
    gold_dim: rgb(0x13924C),
    gold_text: rgb(0x2FD775),
    button_hover: rgb(0x1B2E22),
    button_active: rgb(0x223A2B),
    selected: rgb(0x10261A),
    selection: rgb(0x0F5530),
    line: rgb(0x1E4A30),
    bad: rgb(0xFF7A5A),
    good: rgb(0x7FE0D0),
    winner: rgb(0x7FE0D0),
    loser: rgb(0xE8C85A),
    separator: rgb(0x1AFF80),
    corner: 0,
    upper_headings: true,
    glow: true,
    scanlines: true,
};

/// Every theme, Classic first (the default).
#[cfg(feature = "desktop")]
pub const THEMES: &[Theme] = &[
    Theme { id: "classic", name: "Classic", inspired_by: None, author: "NVForever", palette: CLASSIC },
    Theme { id: "mojave", name: "Mojave amber", inspired_by: Some("Fallout: New Vegas"), author: "Original None (Discord)", palette: MOJAVE },
    Theme { id: "phosphor", name: "Phosphor green", inspired_by: Some("Fallout 3"), author: "Original None (Discord)", palette: PHOSPHOR },
];

/// A palette colour by name: the keys of `theme.json` and the labels of the theme editor
/// (docs/design/launcher-custom-themes.md).
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Gold,
    OnGold,
    AccentText,
    OnBad,
    Bg,
    Panel,
    Card,
    Button,
    Text,
    Weak,
    GoldHover,
    GoldDim,
    GoldText,
    ButtonHover,
    ButtonActive,
    Selected,
    Selection,
    Line,
    Bad,
    Good,
    Winner,
    Loser,
    Separator,
}

#[cfg(feature = "desktop")]
impl Field {
    /// Every colour, in the editor's order.
    pub const ALL: [Field; 23] = [
        Field::Bg,
        Field::Panel,
        Field::Card,
        Field::Button,
        Field::ButtonHover,
        Field::ButtonActive,
        Field::Selected,
        Field::Line,
        Field::Text,
        Field::Weak,
        Field::Gold,
        Field::GoldHover,
        Field::GoldDim,
        Field::GoldText,
        Field::AccentText,
        Field::OnGold,
        Field::OnBad,
        Field::Selection,
        Field::Bad,
        Field::Good,
        Field::Winner,
        Field::Loser,
        Field::Separator,
    ];

    /// The `theme.json` key (the `Palette` field's name).
    pub fn key(self) -> &'static str {
        match self {
            Field::Gold => "gold",
            Field::OnGold => "on_gold",
            Field::AccentText => "accent_text",
            Field::OnBad => "on_bad",
            Field::Bg => "bg",
            Field::Panel => "panel",
            Field::Card => "card",
            Field::Button => "button",
            Field::Text => "text",
            Field::Weak => "weak",
            Field::GoldHover => "gold_hover",
            Field::GoldDim => "gold_dim",
            Field::GoldText => "gold_text",
            Field::ButtonHover => "button_hover",
            Field::ButtonActive => "button_active",
            Field::Selected => "selected",
            Field::Selection => "selection",
            Field::Line => "line",
            Field::Bad => "bad",
            Field::Good => "good",
            Field::Winner => "winner",
            Field::Loser => "loser",
            Field::Separator => "separator",
        }
    }

    pub fn from_key(k: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == k)
    }

    /// The editor's label, in our own words.
    pub fn label(self) -> &'static str {
        match self {
            Field::Gold => "Accent",
            Field::OnGold => "Text on accent buttons",
            Field::AccentText => "Accent text and links",
            Field::OnBad => "Text on red buttons",
            Field::Bg => "Background",
            Field::Panel => "Bars and panels",
            Field::Card => "Cards",
            Field::Button => "Buttons",
            Field::Text => "Text",
            Field::Weak => "Dim text",
            Field::GoldHover => "Accent under the pointer",
            Field::GoldDim => "Dim accent (edges)",
            Field::GoldText => "Dim headings",
            Field::ButtonHover => "Buttons under the pointer",
            Field::ButtonActive => "Pressed buttons",
            Field::Selected => "The open page",
            Field::Selection => "Selected text",
            Field::Line => "Borders",
            Field::Bad => "Warnings and errors",
            Field::Good => "Success",
            Field::Winner => "Winning mod",
            Field::Loser => "Losing mod",
            Field::Separator => "Mod list separators",
        }
    }
}

#[cfg(feature = "desktop")]
impl Palette {
    pub fn get(&self, f: Field) -> Color32 {
        match f {
            Field::Gold => self.gold,
            Field::OnGold => self.on_gold,
            Field::AccentText => self.accent_text,
            Field::OnBad => self.on_bad,
            Field::Bg => self.bg,
            Field::Panel => self.panel,
            Field::Card => self.card,
            Field::Button => self.button,
            Field::Text => self.text,
            Field::Weak => self.weak,
            Field::GoldHover => self.gold_hover,
            Field::GoldDim => self.gold_dim,
            Field::GoldText => self.gold_text,
            Field::ButtonHover => self.button_hover,
            Field::ButtonActive => self.button_active,
            Field::Selected => self.selected,
            Field::Selection => self.selection,
            Field::Line => self.line,
            Field::Bad => self.bad,
            Field::Good => self.good,
            Field::Winner => self.winner,
            Field::Loser => self.loser,
            Field::Separator => self.separator,
        }
    }

    pub fn set(&mut self, f: Field, c: Color32) {
        let slot = match f {
            Field::Gold => &mut self.gold,
            Field::OnGold => &mut self.on_gold,
            Field::AccentText => &mut self.accent_text,
            Field::OnBad => &mut self.on_bad,
            Field::Bg => &mut self.bg,
            Field::Panel => &mut self.panel,
            Field::Card => &mut self.card,
            Field::Button => &mut self.button,
            Field::Text => &mut self.text,
            Field::Weak => &mut self.weak,
            Field::GoldHover => &mut self.gold_hover,
            Field::GoldDim => &mut self.gold_dim,
            Field::GoldText => &mut self.gold_text,
            Field::ButtonHover => &mut self.button_hover,
            Field::ButtonActive => &mut self.button_active,
            Field::Selected => &mut self.selected,
            Field::Selection => &mut self.selection,
            Field::Line => &mut self.line,
            Field::Bad => &mut self.bad,
            Field::Good => &mut self.good,
            Field::Winner => &mut self.winner,
            Field::Loser => &mut self.loser,
            Field::Separator => &mut self.separator,
        };
        *slot = c;
    }
}

/// The built-in theme with this id; an unknown id (the INI's spelling is exact) means Classic.
#[cfg(feature = "desktop")]
pub fn builtin(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

#[cfg(feature = "desktop")]
thread_local! {
    /// The palette in use (the UI thread's; no other thread draws).
    static ACTIVE: Cell<Palette> = const { Cell::new(CLASSIC) };
    /// The theme editor's Show: drawn above the palette in use until it is cleared.
    static PREVIEW: Cell<Option<Palette>> = const { Cell::new(None) };
    /// [`scoped`]'s palette: drawn above the others while it runs.
    static SCOPED: Cell<Option<Palette>> = const { Cell::new(None) };
    /// Goes up whenever what [`p`] returns changes, so egui's style is set again.
    static REVISION: Cell<u64> = const { Cell::new(0) };
    /// The see-through panels' alpha this frame: 255 (opaque) unless a background picture is
    /// drawn under them.
    static PANEL_ALPHA: Cell<u8> = const { Cell::new(255) };
}

/// Sets the see-through panels' alpha for this frame ([`see_through`]).
#[cfg(feature = "desktop")]
pub fn set_panel_alpha(alpha: u8) {
    PANEL_ALPHA.with(|a| a.set(alpha));
}

/// A backing's fill over this frame's background picture: `fill` at the frame's alpha, blended
/// as the readability floor works it out (`readable::over`). Opaque when no picture is drawn.
#[cfg(feature = "desktop")]
pub fn see_through(fill: Color32) -> Color32 {
    match PANEL_ALPHA.with(Cell::get) {
        255 => fill,
        a => crate::readable::panel_fill(fill, a),
    }
}

/// A see-through panel's own fill (the window's background, the top, side and bottom bars):
/// `fill`, or clear while a background picture is drawn, so the picture shows at full strength
/// wherever the panel draws nothing; what it draws gets a backing ([`backed`]).
#[cfg(feature = "desktop")]
pub fn clear(fill: Color32) -> Color32 {
    match PANEL_ALPHA.with(Cell::get) {
        255 => fill,
        _ => Color32::TRANSPARENT,
    }
}

/// Runs `add` in a see-through panel and, while a background picture is drawn, puts a backing
/// of `fill` at the frame's alpha ([`see_through`]) behind every shape it drew: text, widgets,
/// lines, cards, whatever a page adds later. The readability floor holds over each backing;
/// the picture shows untouched between them.
#[cfg(feature = "desktop")]
pub fn backed<R>(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if PANEL_ALPHA.with(Cell::get) == 255 {
        return add(ui);
    }
    let (layer, clip) = (ui.layer_id(), ui.clip_rect());
    let slot = ui.painter().add(egui::Shape::Noop);
    let r = add(ui);
    let rects: Vec<egui::Rect> = ui.ctx().graphics(|g| {
        g.get(layer).map_or_else(Vec::new, |list| {
            list.all_entries()
                .skip(slot.0 + 1)
                .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect).intersect(clip))
                .filter(|r| r.is_positive() && r.is_finite())
                .collect()
        })
    });
    let (fill, radius) = (see_through(fill), p().radius(4));
    let shapes = backings(rects, BACKING_PAD).into_iter().map(|r| egui::Shape::rect_filled(r, radius, fill)).collect();
    ui.ctx().graphics_mut(|g| g.entry(layer).set(slot, clip, egui::Shape::Vec(shapes)));
    r
}

/// How far a backing reaches past what it backs: lines of text a row apart share one backing,
/// cards a gap apart keep the picture between them.
#[cfg(feature = "desktop")]
const BACKING_PAD: f32 = 4.0;

/// Past this many shapes a panel gets one backing round them all (the merge is quadratic).
#[cfg(feature = "desktop")]
const BACKING_MAX: usize = 1500;

/// The backings for shapes at `rects`: each grown by `pad`, those that then touch merged into
/// their bounding box until none touch.
#[cfg(feature = "desktop")]
fn backings(rects: Vec<egui::Rect>, pad: f32) -> Vec<egui::Rect> {
    let mut out: Vec<egui::Rect> = rects.into_iter().map(|r| r.expand(pad)).collect();
    if out.len() > BACKING_MAX {
        let all = out.iter().fold(egui::Rect::NOTHING, |a, r| a.union(*r));
        return vec![all];
    }
    loop {
        let mut merged = false;
        let mut i = 0;
        while i < out.len() {
            let mut j = i + 1;
            while j < out.len() {
                if out[i].intersects(out[j]) {
                    let r = out.swap_remove(j);
                    out[i] = out[i].union(r);
                    merged = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
        if !merged {
            return out;
        }
    }
}

/// The colours to draw with: [`scoped`]'s inside it, else the preview's while the theme editor
/// shows one, else the palette in use.
#[cfg(feature = "desktop")]
pub fn p() -> Palette {
    SCOPED.with(Cell::get).unwrap_or_else(shown)
}

/// The colours the launcher shows outside [`scoped`]: the preview's, else the palette in use.
#[cfg(feature = "desktop")]
pub fn shown() -> Palette {
    PREVIEW.with(Cell::get).unwrap_or_else(|| ACTIVE.with(Cell::get))
}

/// The palette in use, without the preview.
#[cfg(all(test, feature = "desktop"))]
pub fn active() -> Palette {
    ACTIVE.with(Cell::get)
}

/// Uses `palette` from now on.
#[cfg(feature = "desktop")]
pub fn set_palette(palette: Palette) {
    if ACTIVE.with(|a| a.replace(palette)) != palette {
        bump();
    }
}

/// Shows `palette` above the one in use (the theme editor's Show), or stops showing it.
#[cfg(feature = "desktop")]
pub fn set_preview(palette: Option<Palette>) {
    if PREVIEW.with(|a| a.replace(palette)) != palette {
        bump();
    }
}

#[cfg(feature = "desktop")]
fn bump() {
    REVISION.with(|r| r.set(r.get().wrapping_add(1)));
}

/// Changes whenever [`p`]'s answer does.
#[cfg(feature = "desktop")]
pub fn revision() -> u64 {
    REVISION.with(Cell::get)
}

/// Runs `f` with `palette` as both [`p`] and egui's style, then puts both back, also when `f`
/// panics: the theme editor and the way back draw in a built-in theme's colours whatever the
/// player's theme makes of the rest (docs/design/launcher-custom-themes.md). The palette sits
/// in a layer of its own, so a theme switched or previewed inside `f` stays switched.
#[cfg(feature = "desktop")]
pub fn scoped<R>(ctx: &egui::Context, palette: Palette, f: impl FnOnce() -> R) -> R {
    struct Restore<'a> {
        ctx: &'a egui::Context,
        scoped: Option<Palette>,
        style: std::sync::Arc<egui::Style>,
    }
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            SCOPED.with(|a| a.set(self.scoped));
            self.ctx.set_global_style(self.style.clone());
        }
    }
    let _restore = Restore { ctx, scoped: SCOPED.with(Cell::get), style: ctx.global_style() };
    SCOPED.with(|a| a.set(Some(palette)));
    ctx.set_global_style(style_for(&ctx.global_style(), &palette));
    f()
}

/// The dropdown entry's tooltip: where it comes from and who made it.
#[cfg(feature = "desktop")]
pub fn tooltip(t: &Theme) -> String {
    match t.inspired_by {
        Some(game) => format!("Inspired by {game}. Theme by {}", t.author),
        None => format!("Theme by {}", t.author),
    }
}

/// A heading's text as the theme shows it (capitals in the terminal themes).
#[cfg(feature = "desktop")]
pub fn heading_text(s: &str) -> String {
    if p().upper_headings {
        s.to_uppercase()
    } else {
        s.to_string()
    }
}

/// The WCAG contrast ratio of two colours (1 to 21).
#[cfg(feature = "desktop")]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    fn lum(c: Color32) -> f32 {
        let ch = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.039_28 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The theme's soft glow around `rect`: widening strokes of the accent at falling alpha.
#[cfg(feature = "desktop")]
pub fn glow(painter: &egui::Painter, rect: egui::Rect) {
    let p = p();
    if !p.glow {
        return;
    }
    for (grow, alpha) in [(1.0, 70u8), (2.5, 40), (4.0, 18)] {
        let c = Color32::from_rgba_unmultiplied(p.gold.r(), p.gold.g(), p.gold.b(), alpha);
        painter.rect_stroke(rect.expand(grow), CornerRadius::same(p.corner), Stroke::new(1.0, c), egui::StrokeKind::Outside);
    }
}

/// How strong the scanlines are: `[Launcher] Scanlines=0|1|2`.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scanlines {
    Off,
    Subtle,
    Strong,
}

#[cfg(feature = "desktop")]
impl Scanlines {
    pub const ALL: [Scanlines; 3] = [Scanlines::Off, Scanlines::Subtle, Scanlines::Strong];

    /// The INI's value; missing or unknown means Strong.
    pub fn from_ini(v: Option<&str>) -> Scanlines {
        match v.map(str::trim) {
            Some("0") => Scanlines::Off,
            Some("1") => Scanlines::Subtle,
            _ => Scanlines::Strong,
        }
    }

    pub fn ini(self) -> &'static str {
        match self {
            Scanlines::Off => "0",
            Scanlines::Subtle => "1",
            Scanlines::Strong => "2",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Scanlines::Off => "Off",
            Scanlines::Subtle => "Subtle",
            Scanlines::Strong => "Strong",
        }
    }

    /// The darkness of each line (0-255). A line darkens text and background alike, so the
    /// contrast between them barely moves (the `scanlines_keep_text_readable` test).
    pub fn alpha(self) -> u8 {
        match self {
            Scanlines::Off => 0,
            Scanlines::Subtle => 46,
            Scanlines::Strong => 84,
        }
    }
}

/// Scanlines over the whole window: a dark line every 3 points, painted on top and never
/// taking input.
#[cfg(feature = "desktop")]
pub fn scanlines(ctx: &egui::Context, level: Scanlines) {
    if level == Scanlines::Off {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::NULL.with("scanlines")));
    let r = ctx.content_rect();
    let line = Stroke::new(1.0, Color32::from_black_alpha(level.alpha()));
    let mut y = r.top() + 1.5;
    while y < r.bottom() {
        painter.hline(r.x_range(), y, line);
        y += 3.0;
    }
}

/// Sets egui's style from [`p`]; runs again whenever [`revision`] changes.
#[cfg(feature = "desktop")]
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_global_style(style_for(&ctx.global_style(), &p()));
}

/// Whether the palette's text is the dark one (a light theme).
#[cfg(feature = "desktop")]
pub fn dark_text(p: &Palette) -> bool {
    luminance(p.text) < luminance(p.bg)
}

/// WCAG relative luminance (0 to 1).
#[cfg(feature = "desktop")]
pub fn luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.039_28 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

/// Whether `p` draws egui's frame in its own colours and corners: every palette but Classic's
/// (a player's theme too, unless it is an unedited copy of Classic). Classic keeps egui's own
/// window and menu frame, hover and press greys, as it always had.
#[cfg(feature = "desktop")]
pub fn own_frame(p: &Palette) -> bool {
    *p != CLASSIC
}

/// `base` with the launcher's fonts, spacing and `p`'s colours. For a player's theme egui's own
/// parts (widget text, check and radio marks, combo arrows, slider and scrollbar handles, the
/// text cursor) take the palette too, and a theme with dark text starts from egui's light
/// visuals; the built-in themes keep egui's dark marks, so they look as they always did.
#[cfg(feature = "desktop")]
pub fn style_for(base: &egui::Style, p: &Palette) -> egui::Style {
    let mut style = base.clone();
    style.text_styles = [
        (TextStyle::Heading, crate::fonts::title(26.0)),
        (TextStyle::Body, FontId::proportional(15.0)),
        (TextStyle::Button, FontId::proportional(15.0)),
        (TextStyle::Small, FontId::proportional(13.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    // Text is not selectable: a drag over a list (the Mods page) painted rows of gold
    // selection. Text boxes keep their own selection.
    style.interaction.selectable_labels = false;
    let v = &mut style.visuals;
    *v = if dark_text(p) { egui::Visuals::light() } else { egui::Visuals::dark() };
    // egui's dark theme thickens every glyph's edges (2c - c^2, about gamma 0.5), which suits
    // light text on dark but leaves the dark text on the gold buttons jagged and heavy. One
    // glyph atlas serves both, so a middle gamma: dark-on-gold edges smooth, light text still
    // full (compared side by side at 4x).
    v.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Gamma(0.75);
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.card;
    v.code_bg_color = p.button;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent_text;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.text);
    let own = !THEMES.iter().any(|t| t.palette == *p);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(p.corner);
    }
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
        if own {
            w.fg_stroke.color = p.text;
        }
    }
    v.widgets.inactive.weak_bg_fill = p.button;
    v.widgets.inactive.bg_fill = p.button;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.hovered.weak_bg_fill = p.button_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.gold_dim);
    v.widgets.active.weak_bg_fill = p.button_active;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.gold);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    if own_frame(p) {
        // Windows and menus square when the theme is, otherwise as round as its widgets and
        // never less than egui's own 6.
        let frame = if p.corner == 0 { 0 } else { p.corner.max(6) };
        v.window_corner_radius = CornerRadius::same(frame);
        v.menu_corner_radius = CornerRadius::same(frame);
        v.window_stroke = Stroke::new(1.0, p.line);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(p.corner);
        v.widgets.hovered.bg_fill = p.button_hover;
        v.widgets.active.bg_fill = p.button_active;
        v.widgets.open.weak_bg_fill = p.button_active;
        v.widgets.open.bg_stroke = Stroke::new(1.0, p.gold_dim);
    }
    if own {
        v.text_cursor.stroke = Stroke::new(2.0, p.text);
        v.widgets.open.bg_fill = p.button_active;
        v.widgets.noninteractive.weak_bg_fill = p.card;
        v.widgets.noninteractive.bg_fill = p.card;
    }
    style
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;

    #[test]
    fn classic_matches_old_constants() {
        let c = &THEMES[0];
        assert_eq!(c.id, "classic");
        assert_eq!(c.palette.gold, Color32::from_rgb(0xF0, 0xA3, 0x2A));
        assert_eq!(c.palette.bg, Color32::from_rgb(0x0F, 0x11, 0x15));
        assert_eq!(c.palette.weak, Color32::from_rgb(0x9A, 0xA3, 0xB2));
        assert_eq!(c.palette.gold_dim, Color32::from_rgb(0xA8, 0x72, 0x1D));
        assert_eq!(c.palette.selection, Color32::from_rgb(0x5A, 0x43, 0x18));
        assert_eq!(c.palette.corner, 4);
        assert!(!c.palette.scanlines && !c.palette.glow && !c.palette.upper_headings);
    }

    #[test]
    fn ids_unique_and_authored() {
        for (i, t) in THEMES.iter().enumerate() {
            assert!(!t.author.is_empty() && !t.name.is_empty(), "{}", t.id);
            assert!(THEMES[i + 1..].iter().all(|o| o.id != t.id), "{}", t.id);
        }
        assert_eq!(tooltip(&THEMES[1]), "Inspired by Fallout: New Vegas. Theme by Original None (Discord)");
        assert_eq!(tooltip(&THEMES[0]), "Theme by NVForever");
    }

    /// Classic's visuals are main's: egui's dark visuals plus the assignments main's `apply` made
    /// (upstream main before #6752, crates/nvf-launcher/src/theme.rs lines 87-113), nothing more.
    #[test]
    fn classic_style_is_mains() {
        let c = CLASSIC;
        let mut want = egui::Visuals::dark();
        want.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Gamma(0.75);
        want.panel_fill = c.panel;
        want.window_fill = c.panel;
        want.extreme_bg_color = c.bg;
        want.faint_bg_color = c.card;
        want.code_bg_color = c.button;
        want.override_text_color = Some(c.text);
        want.hyperlink_color = c.accent_text;
        want.selection.bg_fill = c.selection;
        want.selection.stroke = Stroke::new(1.0, c.text);
        for w in [&mut want.widgets.inactive, &mut want.widgets.hovered, &mut want.widgets.active, &mut want.widgets.open] {
            w.corner_radius = CornerRadius::same(4);
        }
        want.widgets.inactive.weak_bg_fill = c.button;
        want.widgets.inactive.bg_fill = c.button;
        want.widgets.inactive.bg_stroke = Stroke::new(1.0, c.line);
        want.widgets.hovered.weak_bg_fill = c.button_hover;
        want.widgets.hovered.bg_stroke = Stroke::new(1.0, c.gold_dim);
        want.widgets.active.weak_bg_fill = c.button_active;
        want.widgets.active.bg_stroke = Stroke::new(1.0, c.gold);
        want.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.line);
        assert!(!own_frame(&CLASSIC));
        assert!(style_for(&egui::Style::default(), &CLASSIC).visuals == want);
    }

    /// Every other palette draws egui's frame in its own colours and corners.
    #[test]
    fn other_palettes_own_the_frame() {
        let check = |p: &Palette, frame: u8| {
            assert!(own_frame(p));
            let v = style_for(&egui::Style::default(), p).visuals;
            assert_eq!((v.window_corner_radius, v.menu_corner_radius), (CornerRadius::same(frame), CornerRadius::same(frame)));
            assert_eq!(v.window_stroke, Stroke::new(1.0, p.line));
            assert_eq!((v.widgets.hovered.bg_fill, v.widgets.active.bg_fill, v.widgets.open.weak_bg_fill), (p.button_hover, p.button_active, p.button_active));
            assert_eq!(v.widgets.open.bg_stroke, Stroke::new(1.0, p.gold_dim));
            for w in [&v.widgets.inactive, &v.widgets.hovered, &v.widgets.active, &v.widgets.open, &v.widgets.noninteractive] {
                assert_eq!(w.corner_radius, CornerRadius::same(p.corner));
            }
        };
        check(&MOJAVE, 0);
        check(&PHOSPHOR, 0);
        let mut one_colour = CLASSIC;
        one_colour.bg = Color32::from_rgb(0x20, 0x08, 0x18);
        check(&one_colour, 6);
        let mut scanlines_only = CLASSIC;
        scanlines_only.scanlines = true;
        check(&scanlines_only, 6);
        let mut light = CLASSIC;
        light.bg = Color32::WHITE;
        light.text = Color32::BLACK;
        check(&light, 6);
        assert!(!style_for(&egui::Style::default(), &light).visuals.dark_mode);
        for (corner, frame) in [(0, 0), (4, 6), (16, 16)] {
            let mut p = one_colour;
            p.corner = corner;
            check(&p, frame);
        }
    }

    #[test]
    fn hand_drawn_radius() {
        for n in [4, 6, 11, 17] {
            assert_eq!(CLASSIC.radius(n), n);
            assert_eq!(MOJAVE.radius(n), 0);
            assert_eq!(PHOSPHOR.radius(n), 0);
        }
    }

    #[test]
    fn unknown_is_classic() {
        for (id, want) in [("phosphor", "phosphor"), ("Mojave", "classic"), ("x", "classic"), ("", "classic"), ("mojave", "mojave")] {
            assert_eq!(builtin(id).id, want, "{id}");
        }
    }

    #[test]
    fn new_colours_match_the_old_ones_in_built_ins() {
        for t in THEMES {
            assert_eq!(t.palette.accent_text, t.palette.gold, "{}", t.id);
            assert_eq!(t.palette.on_bad, t.palette.on_gold, "{}", t.id);
        }
    }

    #[test]
    fn fields_round_trip() {
        let mut p = CLASSIC;
        for (i, f) in Field::ALL.into_iter().enumerate() {
            assert_eq!(Field::from_key(f.key()), Some(f));
            p.set(f, Color32::from_rgb(i as u8, 1, 2));
            assert_eq!(p.get(f), Color32::from_rgb(i as u8, 1, 2));
        }
        let keys: std::collections::BTreeSet<_> = Field::ALL.iter().map(|f| f.key()).collect();
        assert_eq!(keys.len(), Field::ALL.len());
    }

    #[test]
    fn preview_sits_above_the_palette() {
        set_palette(CLASSIC);
        let r = revision();
        set_palette(MOJAVE);
        assert!(revision() != r);
        assert_eq!(p(), MOJAVE);
        set_preview(Some(PHOSPHOR));
        assert_eq!(p(), PHOSPHOR);
        assert_eq!(active(), MOJAVE);
        set_palette(CLASSIC);
        assert_eq!(p(), PHOSPHOR);
        set_preview(None);
        assert_eq!(p(), CLASSIC);
        let r = revision();
        set_palette(CLASSIC);
        assert_eq!(revision(), r, "the same palette again changes nothing");
    }

    #[test]
    fn scoped_restores_after_a_panic() {
        let ctx = egui::Context::default();
        let mut unreadable = CLASSIC;
        unreadable.text = unreadable.bg;
        set_palette(unreadable);
        apply(&ctx);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scoped(&ctx, CLASSIC, || {
                assert_eq!(p(), CLASSIC);
                assert_eq!(ctx.global_style().visuals.override_text_color, Some(CLASSIC.text));
                panic!("drawing failed");
            })
        }));
        assert!(caught.is_err());
        assert_eq!(p(), unreadable);
        assert_eq!(ctx.global_style().visuals.override_text_color, Some(unreadable.text));
        // A switch or a preview made inside stays once it ends.
        scoped(&ctx, CLASSIC, || {
            set_palette(MOJAVE);
            set_preview(Some(PHOSPHOR));
            assert_eq!(p(), CLASSIC);
            assert_eq!(shown(), PHOSPHOR);
        });
        assert_eq!((p(), active()), (PHOSPHOR, MOJAVE));
        set_preview(None);
        set_palette(CLASSIC);
    }

    #[test]
    fn style_takes_every_colour_from_the_palette() {
        let check = |p: &Palette, own: bool| {
            let s = style_for(&egui::Style::default(), p);
            let v = &s.visuals;
            assert_eq!(v.dark_mode, !dark_text(p));
            assert_eq!((v.panel_fill, v.window_fill, v.extreme_bg_color, v.faint_bg_color, v.code_bg_color), (p.panel, p.panel, p.bg, p.card, p.button));
            assert_eq!((v.override_text_color, v.hyperlink_color), (Some(p.text), p.accent_text));
            assert_eq!(v.selection.bg_fill, p.selection);
            assert_eq!(v.widgets.inactive.bg_fill, p.button);
            // The frame: the palette's own, except Classic's, which stays egui's.
            let base = if dark_text(p) { egui::Visuals::light() } else { egui::Visuals::dark() };
            let frame = |v: &egui::Visuals| (v.window_stroke, v.widgets.hovered.bg_fill, v.widgets.active.bg_fill, v.widgets.open.weak_bg_fill);
            if own_frame(p) {
                assert_eq!(frame(v), (Stroke::new(1.0, p.line), p.button_hover, p.button_active, p.button_active));
            } else {
                assert_eq!(frame(v), frame(&base));
            }
            assert_eq!((v.widgets.hovered.bg_stroke.color, v.widgets.active.bg_stroke.color), (p.gold_dim, p.gold));
            for w in [&v.widgets.inactive, &v.widgets.hovered, &v.widgets.active, &v.widgets.open, &v.widgets.noninteractive] {
                assert_eq!(w.fg_stroke.color == p.text, own || egui::Visuals::dark().widgets.inactive.fg_stroke.color == p.text);
            }
            if own {
                assert_eq!((v.text_cursor.stroke.color, v.widgets.open.bg_fill, v.widgets.noninteractive.bg_fill), (p.text, p.button_active, p.card));
            } else {
                let d = egui::Visuals::dark();
                assert_eq!((v.text_cursor.stroke, v.widgets.noninteractive.bg_fill), (d.text_cursor.stroke, d.widgets.noninteractive.bg_fill));
            }
        };
        for t in THEMES {
            check(&t.palette, false);
        }
        let mut light = CLASSIC;
        light.bg = Color32::WHITE;
        light.text = Color32::BLACK;
        check(&light, true);
        let mut pink = MOJAVE;
        pink.gold = Color32::from_rgb(0xFF, 0x69, 0xB4);
        check(&pink, true);
    }

    #[test]
    fn every_theme_readable() {
        for t in THEMES {
            let p = &t.palette;
            for bg in [p.bg, p.panel, p.card] {
                assert!(contrast(p.text, bg) >= 4.5, "{} text {}", t.id, contrast(p.text, bg));
                assert!(contrast(p.weak, bg) >= 4.5, "{} weak {}", t.id, contrast(p.weak, bg));
                assert!(contrast(p.gold_dim, bg) >= 3.0, "{} gold_dim {}", t.id, contrast(p.gold_dim, bg));
            }
            assert!(contrast(p.gold_text, p.card) >= 4.5, "{} gold_text {}", t.id, contrast(p.gold_text, p.card));
            assert!(contrast(p.on_gold, p.gold) >= 4.5, "{} on_gold {}", t.id, contrast(p.on_gold, p.gold));
            assert!(contrast(p.text, p.selection) >= 4.5, "{} selection {}", t.id, contrast(p.text, p.selection));
            assert!(p.good != p.bad && p.good != p.gold && p.bad != p.gold, "{}", t.id);
        }
    }

    #[test]
    fn scanlines_keep_text_readable() {
        fn lum(c: Color32) -> f32 {
            let ch = |v: u8| {
                let s = v as f32 / 255.0;
                if s <= 0.039_28 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        }
        let dark = |c: Color32, a: u8| {
            let k = 1.0 - a as f32 / 255.0;
            Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8)
        };
        // At a 3-point pitch the eye averages one darkened row with two plain ones.
        let seen = |c: Color32, a: u8| (2.0 * lum(c) + lum(dark(c, a))) / 3.0;
        let ratio = |x: f32, y: f32| (x.max(y) + 0.05) / (x.min(y) + 0.05);
        let a = Scanlines::Strong.alpha();
        for t in THEMES.iter().filter(|t| t.palette.scanlines) {
            let p = &t.palette;
            for bg in [p.bg, p.panel, p.card] {
                assert!(contrast(dark(p.text, a), dark(bg, a)) >= 4.5, "{} text on a line", t.id);
                for (name, c) in [("text", p.text), ("weak", p.weak), ("gold_text", p.gold_text)] {
                    let r = ratio(seen(c, a), seen(bg, a));
                    assert!(r >= 4.5, "{} {name} under Strong scanlines {r}", t.id);
                }
            }
        }
    }

    #[test]
    fn scanlines_ini() {
        for (v, want) in [(Some("0"), Scanlines::Off), (Some("1"), Scanlines::Subtle), (Some("2"), Scanlines::Strong), (None, Scanlines::Strong), (Some("x"), Scanlines::Strong)] {
            assert_eq!(Scanlines::from_ini(v), want, "{v:?}");
        }
        for l in Scanlines::ALL {
            assert_eq!(Scanlines::from_ini(Some(l.ini())), l);
        }
        assert!(Scanlines::Subtle.alpha() < Scanlines::Strong.alpha());
    }

    #[test]
    fn android_unchanged() {
        let a = android();
        assert_eq!(a["gold"], 0xFFF0_A32Au32);
        assert_eq!(a["weak"], 0xFF9A_A3B2u32);
        assert_eq!(a.as_object().map(|o| o.len()), Some(8));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn backings_merge_what_touches_and_keep_gaps() {
        use egui::{pos2, Rect};
        let line = |y: f32| Rect::from_min_max(pos2(10.0, y), pos2(200.0, y + 14.0));
        // Two lines of text 4 px apart share one backing; a card 30 px below keeps its own.
        let card = Rect::from_min_max(pos2(10.0, 70.0), pos2(400.0, 160.0));
        let b = backings(vec![line(10.0), line(28.0), card], 4.0);
        assert_eq!(b.len(), 2, "{b:?}");
        assert!(b.contains(&Rect::from_min_max(pos2(6.0, 6.0), pos2(204.0, 46.0))), "{b:?}");
        assert!(b.contains(&card.expand(4.0)));
        // A chain merges in any order.
        let b = backings(vec![line(100.0), line(10.0), line(46.0), line(28.0), line(64.0), line(82.0)], 4.0);
        assert_eq!(b, vec![Rect::from_min_max(pos2(6.0, 6.0), pos2(204.0, 118.0))]);
        // Every backing covers what it backs.
        let rects: Vec<Rect> = (0..40).map(|i| Rect::from_min_size(pos2((i * 37 % 300) as f32, (i * 53 % 400) as f32), egui::vec2(20.0, 10.0))).collect();
        let b = backings(rects.clone(), 4.0);
        for r in &rects {
            assert!(b.iter().any(|k| k.contains_rect(r.expand(4.0))), "{r:?}");
        }
        for (i, x) in b.iter().enumerate() {
            for y in &b[i + 1..] {
                assert!(!x.intersects(*y), "{x:?} {y:?}");
            }
        }
        assert!(backings(Vec::new(), 4.0).is_empty());
    }

    /// One headless frame of a panel drawing a label, at panel alpha `alpha`: the panel's own
    /// fill, every filled rectangle drawn and where the label's words were drawn.
    #[cfg(feature = "desktop")]
    fn panel_frame(alpha: u8) -> (Color32, Vec<(egui::Rect, Color32)>, egui::Rect) {
        let ctx = egui::Context::default();
        set_panel_alpha(alpha);
        let fill = clear(CLASSIC.bg);
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
                backed(ui, CLASSIC.bg, |ui| {
                    ui.label("Readable over the picture");
                });
            });
        });
        set_panel_alpha(255);
        fn rects(s: &egui::Shape, out: &mut Vec<(egui::Rect, Color32)>, text: &mut egui::Rect) {
            match s {
                egui::Shape::Rect(r) => out.push((r.rect, r.fill)),
                egui::Shape::Text(_) => *text = text.union(s.visual_bounding_rect()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out, text)),
                _ => {}
            }
        }
        let (mut found, mut text) = (Vec::new(), egui::Rect::NOTHING);
        for c in &out.shapes {
            rects(&c.shape, &mut found, &mut text);
        }
        out.textures_delta.clear();
        (fill, found, text)
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_panel_backs_what_it_draws_only_over_a_picture() {
        // No picture: the panel is opaque and nothing is added.
        let (fill, rects, _) = panel_frame(255);
        assert_eq!(fill, CLASSIC.bg);
        assert!(rects.iter().all(|(_, c)| *c == CLASSIC.bg), "{rects:?}");
        // A picture: the panel is clear and its label sits on a backing at the frame's alpha.
        let (fill, rects, label) = panel_frame(200);
        assert_eq!(fill, Color32::TRANSPARENT);
        let backing = crate::readable::panel_fill(CLASSIC.bg, 200);
        assert!(rects.iter().any(|(r, c)| *c == backing && r.contains_rect(label.expand(BACKING_PAD - 0.5))), "{rects:?} {label:?}");
        // Only behind what is drawn: the panel's empty lower half stays clear.
        assert!(rects.iter().filter(|(_, c)| *c == backing).all(|(r, _)| r.bottom() < 150.0), "{rects:?}");
    }

    /// The merge's cost at the cap, both apart and in one chain. Measured well under 1 ms on a
    /// desktop; the bound is loose (a frame is ~16 ms) so a busy shared CI runner never trips it,
    /// while a merge gone quadratic-per-pass (seconds at the cap) still fails.
    #[cfg(feature = "desktop")]
    #[test]
    fn backings_at_the_cap_are_quick() {
        use egui::{pos2, vec2, Rect};
        let apart: Vec<Rect> = (0..BACKING_MAX).map(|i| Rect::from_min_size(pos2((i % 40) as f32 * 30.0, (i / 40) as f32 * 30.0), vec2(10.0, 10.0))).collect();
        let chain: Vec<Rect> = (0..BACKING_MAX).rev().map(|i| Rect::from_min_size(pos2(0.0, i as f32 * 12.0), vec2(100.0, 10.0))).collect();
        for rects in [apart, chain] {
            let t = std::time::Instant::now();
            let b = backings(rects, 4.0);
            let took = t.elapsed();
            assert!(!b.is_empty());
            assert!(took < std::time::Duration::from_millis(250), "{took:?}");
        }
    }

}
