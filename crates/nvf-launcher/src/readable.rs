//! Readability of a palette and Simple mode's colours (docs/design/launcher-custom-themes.md,
//! "Readability" and "Simple mode's colours"). All ratios are WCAG contrast ratios [design].

use crate::theme::{contrast, luminance, Field, Palette};
use eframe::egui::Color32;

/// Text and marks a player must be able to read.
pub const TEXT: f32 = 4.5;
/// Dim accents and marks: a warning only.
pub const MARK: f32 = 3.0;
/// The least OKLab distance between `good`, `bad` and the accent: a warning only.
pub const APART: f32 = 0.10;
/// The contrast Simple mode wants for text on the chosen Background before it moves it.
pub const ROOM: f32 = 7.0;

/// A built-in theme's pair that misses its floor, allowed while both colours are exactly
/// these: Classic's dim text on a pressed button (4.41:1).
const EXCEPTIONS: &[(Field, Color32, Field, Color32)] = &[(
    Field::Weak,
    Color32::from_rgb(0x9A, 0xA3, 0xB2),
    Field::ButtonActive,
    Color32::from_rgb(0x33, 0x3B, 0x4D),
)];

/// One pair below its floor.
#[derive(Debug, Clone, PartialEq)]
pub struct Miss {
    pub fg: Field,
    pub bg: Field,
    pub ratio: f32,
    pub floor: f32,
    /// A 4.5:1 pair: the theme fails the table. Otherwise a warning.
    pub hard: bool,
    /// Under the theme's strong scanlines.
    pub scanlines: bool,
}

impl Miss {
    /// The editor's line for it, in our own words.
    pub fn line(&self) -> String {
        if self.floor == APART {
            return format!("{} and {} look too alike", self.fg.label(), self.bg.label().to_lowercase());
        }
        let what = format!("{} on {}", self.fg.label(), self.bg.label().to_lowercase());
        {
            let lines = if self.scanlines { " under scanlines" } else { "" };
            format!("{what}{lines}: {:.1}:1, needs {:.1}:1", self.ratio, self.floor)
        }
    }
}

const SURFACES: [Field; 7] = [
    Field::Bg,
    Field::Panel,
    Field::Card,
    Field::Button,
    Field::ButtonHover,
    Field::ButtonActive,
    Field::Selected,
];
const BACKS: [Field; 3] = [Field::Bg, Field::Panel, Field::Card];
const ACCENT_BACKS: [Field; 5] = [Field::Bg, Field::Panel, Field::Card, Field::Button, Field::Selected];

/// Every (text, background, floor) pair of the table.
fn pairs() -> Vec<(Field, Field, f32)> {
    let mut v = Vec::new();
    for fg in [Field::Text, Field::Weak] {
        v.extend(SURFACES.iter().map(|&bg| (fg, bg, TEXT)));
    }
    v.push((Field::Text, Field::Selection, TEXT));
    v.extend(ACCENT_BACKS.iter().map(|&bg| (Field::AccentText, bg, TEXT)));
    v.extend(BACKS.iter().map(|&bg| (Field::GoldText, bg, TEXT)));
    v.extend([(Field::OnGold, Field::Gold, TEXT), (Field::OnGold, Field::GoldHover, TEXT), (Field::OnBad, Field::Bad, TEXT)]);
    for fg in [Field::Bad, Field::Good, Field::Loser, Field::Separator] {
        v.extend(BACKS.iter().map(|&bg| (fg, bg, TEXT)));
    }
    v.extend(BACKS.iter().map(|&bg| (Field::GoldDim, bg, MARK)));
    v.extend([(Field::Gold, Field::Bg, MARK), (Field::Gold, Field::Panel, MARK)]);
    v
}

fn excepted(p: &Palette, fg: Field, bg: Field) -> bool {
    EXCEPTIONS.iter().any(|&(f, fc, b, bc)| f == fg && b == bg && p.get(f) == fc && p.get(b) == bc)
}

/// `ink` drawn at 80% over `fill`, as the big buttons draw their second line.
pub fn faded(ink: Color32, fill: Color32) -> Color32 {
    let mix = |i: u8, f: u8| ((i as f32 * 0.8 + f as f32 * 0.2).round()) as u8;
    Color32::from_rgb(mix(ink.r(), fill.r()), mix(ink.g(), fill.g()), mix(ink.b(), fill.b()))
}

/// The big buttons' second line: `ink` at 80% where that stays readable on `fill`, else the
/// full `ink`, so a player's theme never loses the line.
pub fn sub_line(ink: Color32, fill: Color32) -> Color32 {
    let soft = ink.gamma_multiply(0.8);
    if contrast(faded(ink, fill), fill) >= TEXT { soft } else { ink }
}

/// Every pair of `p` below its floor, the 4.5:1 ones first.
pub fn misses(p: &Palette) -> Vec<Miss> {
    let mut out = Vec::new();
    for (fg, bg, floor) in pairs() {
        let ratio = contrast(p.get(fg), p.get(bg));
        if ratio < floor && !excepted(p, fg, bg) {
            out.push(Miss { fg, bg, ratio, floor, hard: floor >= TEXT, scanlines: false });
        }
    }
    if p.scanlines {
        let a = crate::theme::Scanlines::Strong.alpha();
        for (fg, bg, floor) in pairs().into_iter().filter(|&(_, b, f)| f >= TEXT && BACKS.contains(&b)) {
            let ratio = scanlined(p.get(fg), p.get(bg), a);
            if ratio < floor && !excepted(p, fg, bg) {
                out.push(Miss { fg, bg, ratio, floor, hard: true, scanlines: true });
            }
        }
    }
    let status = [Field::Good, Field::Bad, Field::Gold];
    for (i, &x) in status.iter().enumerate() {
        for &y in &status[i + 1..] {
            let d = distance(p.get(x), p.get(y));
            if d < APART {
                out.push(Miss { fg: x, bg: y, ratio: d, floor: APART, hard: false, scanlines: false });
            }
        }
    }
    out.sort_by_key(|m| !m.hard);
    out
}

/// Whether `p` fails the table (a 4.5:1 pair below its floor).
pub fn fails(p: &Palette) -> bool {
    misses(p).iter().any(|m| m.hard)
}

/// The contrast the eye sees under scanlines of darkness `a`: one darkened row in three, the
/// way `scanlines_keep_text_readable` measures the built-ins.
pub fn scanlined(fg: Color32, bg: Color32, a: u8) -> f32 {
    let dark = |c: Color32| {
        let k = 1.0 - a as f32 / 255.0;
        Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8)
    };
    let seen = |c: Color32| (2.0 * luminance(c) + luminance(dark(c))) / 3.0;
    let (x, y) = (seen(fg), seen(bg));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

// ---- The panels over a background picture (phase 2) ----

/// The least opacity of the see-through panels over a background picture, from the palette
/// alone (docs/design/launcher-custom-themes.md, "Background") [design].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Floor {
    /// The least alpha (0-255) the `bg` and `panel` fills may be drawn at over a picture.
    pub alpha: u8,
    /// A 4.5:1 pair on `bg` or `panel` fails even fully opaque: the picture is not drawn.
    pub unreadable: bool,
}

/// `surface` drawn at `alpha` over the opaque `back`, as egui blends: premultiplied bytes
/// in gamma space (`Color32::blend`; egui_glow 0.37 draws with sRGB framebuffers off).
pub fn over(back: Color32, surface: Color32, alpha: u8) -> Color32 {
    back.blend(panel_fill(surface, alpha))
}

/// A panel's fill at `alpha`, as drawn over the picture and as [`over`] blends it: one helper,
/// so the floor and the window agree.
pub fn panel_fill(surface: Color32, alpha: u8) -> Color32 {
    opaque(surface).gamma_multiply_u8(alpha)
}

/// `c` moved one colour level toward `text` on every channel (the dithering margin).
fn nearer(c: Color32, text: Color32) -> Color32 {
    let step = |x: u8, t: u8| match x.cmp(&t) {
        std::cmp::Ordering::Less => x + 1,
        std::cmp::Ordering::Greater => x - 1,
        std::cmp::Ordering::Equal => x,
    };
    Color32::from_rgb(step(c.r(), text.r()), step(c.g(), text.g()), step(c.b(), text.b()))
}

/// Whether `text` keeps `floor` on `back` (and under strong scanlines when `scan`), and stays
/// on the same side of `back`'s luminance as it is of `surface`'s.
fn holds(text: Color32, surface: Color32, back: Color32, floor: f32, scan: bool) -> bool {
    let side = luminance(text) > luminance(surface);
    (luminance(text) > luminance(back)) == side && reads(text, back, floor, scan)
}

/// The text pairs drawn straight on the see-through panels: every 4.5:1 pair of the table
/// whose background is `bg` or `panel`.
fn panel_pairs() -> Vec<(Field, Field)> {
    pairs().into_iter().filter(|&(_, b, f)| f >= TEXT && matches!(b, Field::Bg | Field::Panel)).map(|(f, b, _)| (f, b)).collect()
}

/// The least alpha at which the `bg` and `panel` fills keep every 4.5:1 pair drawn on them
/// over any picture: the panel over pure black and over pure white (the worst cases, since
/// luminance rises with each channel) keeps the pair, on the same side of the text's
/// luminance. Under 255 the pair must also hold with the result one colour level nearer the
/// text (egui's dithering); at 255 nothing is blended, so a pair holds there exactly when it
/// holds opaque. One step is added to what the search finds (the GPU blends in floats).
/// Exceptions of the table stay exceptions. With scanlines offered, the strong ones count.
#[cfg(test)]
pub fn min_panel_alpha(p: &Palette) -> Floor {
    min_panel_alpha_over(p, Color32::BLACK, Color32::WHITE)
}

/// [`min_panel_alpha`] over one picture: the panel over the darkest and the brightest colour the
/// picture can show (`dark`, `light`, from its own pixels) in place of pure black and white.
/// Every colour the picture shows lies channel by channel between the two, and the blend and
/// luminance rise with each channel, so the two bound every text pair as black and white do;
/// a picture of a narrow range of colours gets a lower floor.
pub fn min_panel_alpha_over(p: &Palette, dark: Color32, light: Color32) -> Floor {
    let pairs: Vec<(Color32, Color32)> =
        panel_pairs().into_iter().filter(|&(f, b)| !excepted(p, f, b)).map(|(f, b)| (opaque(p.get(f)), opaque(p.get(b)))).collect();
    let ok = |a: u8| {
        pairs.iter().all(|&(text, surface)| {
            [dark, light].into_iter().all(|back| {
                let c = over(back, surface, a);
                holds(text, surface, c, TEXT, p.scanlines) && (a == 255 || holds(text, surface, nearer(c, text), TEXT, p.scanlines))
            })
        })
    };
    match (0..=255u8).find(|&a| ok(a)) {
        Some(a) => Floor { alpha: a.saturating_add(1), unreadable: false },
        None => Floor { alpha: 255, unreadable: true },
    }
}

/// The least whole percent the opacity slider offers: its alpha is never under `floor`.
pub fn least_percent(floor: u8) -> u8 {
    (floor as u32 * 100).div_ceil(255) as u8
}

/// The alpha a whole percent is drawn at.
pub fn alpha_of(percent: u8) -> u8 {
    ((percent.min(100) as u32 * 255 + 50) / 100) as u8
}

/// The percent drawn for the player's `request` (any integer, as theme.json holds it) over
/// `floor`: the request, raised to the floor, clamped to 0-100.
pub fn effective_percent(request: i64, floor: u8) -> u8 {
    (request.clamp(0, 100) as u8).max(least_percent(floor))
}

// ---- OKLab (Björn Ottosson's published matrices) ----

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

fn to_linear(v: u8) -> f32 {
    let s = v as f32 / 255.0;
    if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

pub fn lab(c: Color32) -> Lab {
    let (r, g, b) = (to_linear(c.r()), to_linear(c.g()), to_linear(c.b()));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    Lab {
        l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    }
}

pub fn rgb(c: Lab) -> Color32 {
    let l = (c.l + 0.396_337_78 * c.a + 0.215_803_76 * c.b).powi(3);
    let m = (c.l - 0.105_561_346 * c.a - 0.063_854_17 * c.b).powi(3);
    let s = (c.l - 0.089_484_18 * c.a - 1.291_485_5 * c.b).powi(3);
    Color32::from_rgb(
        to_srgb(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        to_srgb(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        to_srgb(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
    )
}

/// The OKLab distance of two colours.
pub fn distance(x: Color32, y: Color32) -> f32 {
    let (x, y) = (lab(x), lab(y));
    ((x.l - y.l).powi(2) + (x.a - y.a).powi(2) + (x.b - y.b).powi(2)).sqrt()
}

/// `c` moved by `(to - from)` in OKLab, scaled by `k`.
fn offset(c: Color32, from: Color32, to: Color32, k: f32) -> Color32 {
    let (c, f, t) = (lab(c), lab(from), lab(to));
    rgb(Lab { l: c.l + (t.l - f.l) * k, a: c.a + (t.a - f.a) * k, b: c.b + (t.b - f.b) * k })
}

/// The colour between `c` (at 0) and `end` (at 1) in OKLab.
fn toward(c: Color32, end: Color32, t: f32) -> Color32 {
    let (c, e) = (lab(c), lab(end));
    rgb(Lab { l: c.l + (e.l - c.l) * t, a: c.a + (e.a - c.a) * t, b: c.b + (e.b - c.b) * t })
}

/// Whether `fg` reaches `floor` on `bg`, also under strong scanlines when `scan`.
fn reads(fg: Color32, bg: Color32, floor: f32, scan: bool) -> bool {
    contrast(fg, bg) >= floor && (!scan || scanlined(fg, bg, crate::theme::Scanlines::Strong.alpha()) >= floor)
}

/// The colour nearest `c` on the way to `end` that reaches `floor` on every one of `backs`
/// (`end` itself when nothing nearer does).
fn reach(c: Color32, end: Color32, backs: &[Color32], floor: f32, scan: bool) -> Color32 {
    let ok = |x: Color32| backs.iter().all(|&b| reads(x, b, floor, scan));
    (0..=40).map(|i| toward(c, end, i as f32 / 40.0)).find(|&x| ok(x)).unwrap_or(end)
}

/// Black or white, whichever reads better on the worst of `fills`.
fn best_ink(fills: &[Color32]) -> Color32 {
    let worst = |ink: Color32| fills.iter().map(|&f| contrast(ink, f)).fold(f32::MAX, f32::min);
    if worst(Color32::BLACK) >= worst(Color32::WHITE) { Color32::BLACK } else { Color32::WHITE }
}

/// Simple mode: the palette for Background `b` and Accent `a`, made from `base` (a built-in
/// theme's palette), and the Background it used (moved only when text could not reach 7:1 on
/// it). The look switches are `base`'s; the caller keeps the theme's own, and says with
/// `scan` whether it offers scanlines (text must then read under them too).
pub fn derive(base: &Palette, b: Color32, a: Color32, scan: bool) -> (Palette, Color32) {
    let (b, a) = (opaque(b), opaque(a));
    if b == base.bg && a == base.gold && scan == base.scanlines {
        return (*base, b);
    }
    // 1. The text side: white on a dark Background, black on a light one.
    let end = if contrast(Color32::WHITE, b) >= contrast(Color32::BLACK, b) { Color32::WHITE } else { Color32::BLACK };
    let light_text = end == Color32::WHITE;
    // 6. The nudge: the Background moves away from the text until text can reach 7:1.
    let away = if light_text { Color32::BLACK } else { Color32::WHITE };
    let b = (0..=40).map(|i| toward(b, away, i as f32 / 40.0)).find(|&x| reads(end, x, ROOM, scan)).unwrap_or(away);
    let mut p = *base;
    p.bg = b;
    // A step from the base's `bg`, its lightness turned toward this theme's text side.
    let step = |field: Color32, k: f32| {
        let (f, g, c) = (lab(field), lab(base.bg), lab(b));
        let dl = (f.l - g.l).abs() * if light_text { 1.0 } else { -1.0 };
        rgb(Lab { l: c.l + dl * k, a: c.a + (f.a - g.a) * k, b: c.b + (f.b - g.b) * k })
    };
    let surfaces = [Field::Panel, Field::Card, Field::Button, Field::ButtonHover, Field::ButtonActive, Field::Selected, Field::Line];
    // 2. Surfaces, and 1. text: the steps shrink until text and dim text fit on all of them.
    for i in (0..=10).rev() {
        let k = i as f32 / 10.0;
        let mut q = p;
        for f in surfaces {
            q.set(f, step(base.get(f), k));
        }
        let backs: Vec<Color32> = SURFACES.iter().map(|&f| q.get(f)).collect();
        let text = text_like(base.text, base.bg, end);
        let weak = text_like(base.weak, base.bg, end);
        q.text = reach(text, end, &backs, TEXT, scan);
        q.weak = reach(weak, end, &backs, TEXT, scan);
        // Dim text stays dimmer than text where any step lets it.
        let fit = backs.iter().all(|&s| reads(q.text, s, TEXT, scan) && reads(q.weak, s, TEXT, scan));
        if (fit && q.weak != q.text) || i == 0 {
            p = q;
            break;
        }
    }
    // 4. Selection: the base's tint, scaled down until text reads on it.
    p.selection = (0..=10)
        .rev()
        .map(|i| step(base.selection, i as f32 / 10.0))
        .find(|&s| reads(p.text, s, TEXT, scan))
        .unwrap_or(b);
    // 3. The accent: kept exactly; what is drawn from it follows.
    p.gold = a;
    let backs = |fs: &[Field], p: &Palette| fs.iter().map(|&f| p.get(f)).collect::<Vec<_>>();
    p.accent_text = reach(a, end, &backs(&ACCENT_BACKS, &p), TEXT, scan);
    p.gold_text = reach(offset(a, base.gold, base.gold_text, 1.0), end, &backs(&BACKS, &p), TEXT, scan);
    p.gold_dim = reach(offset(a, base.gold, base.gold_dim, 1.0), end, &backs(&BACKS, &p), MARK, scan);
    // The hover's step shrinks until one ink reads on both accent fills.
    for i in (0..=10).rev() {
        p.gold_hover = offset(a, base.gold, base.gold_hover, i as f32 / 10.0);
        let fills = [p.gold, p.gold_hover];
        p.on_gold = if fills.iter().all(|&f| contrast(base.on_gold, f) >= TEXT) { base.on_gold } else { best_ink(&fills) };
        if fills.iter().all(|&f| contrast(p.on_gold, f) >= TEXT) {
            break;
        }
    }
    // 5. Status colours: the base's hue, lightness moved until they read; then turned in hue
    // until good, bad and the accent are apart.
    let status_backs = backs(&BACKS, &p);
    let fit = |c: Color32| reach(c, end, &status_backs, TEXT, scan);
    p.loser = fit(base.loser);
    p.separator = fit(base.separator);
    p.bad = apart(fit(base.bad), &[a], &fit);
    p.good = apart(fit(base.good), &[a, p.bad], &fit);
    p.winner = p.good;
    p.on_bad = if contrast(base.on_bad, p.bad) >= TEXT { base.on_bad } else { best_ink(&[p.bad]) };
    (p, b)
}

/// The base's text colour placed for this Background: its lightness gap from the base's text
/// end kept from `end`, with its own tint.
fn text_like(c: Color32, base_bg: Color32, end: Color32) -> Color32 {
    let base_end = if contrast(Color32::WHITE, base_bg) >= contrast(Color32::BLACK, base_bg) { Color32::WHITE } else { Color32::BLACK };
    let gap = (lab(base_end).l - lab(c).l).abs();
    let e = lab(end);
    let l = if end == Color32::WHITE { e.l - gap } else { e.l + gap };
    let t = lab(c);
    rgb(Lab { l, a: t.a, b: t.b })
}

/// `c` turned in OKLab hue, in steps both ways, until it is `APART` from all of `others`
/// (fitted again with `fit` at every step); `c` itself when no turn gets there.
fn apart(c: Color32, others: &[Color32], fit: &impl Fn(Color32) -> Color32) -> Color32 {
    let ok = |x: Color32| others.iter().all(|&o| distance(x, o) >= APART);
    if ok(c) {
        return c;
    }
    let base = lab(c);
    let chroma = (base.a * base.a + base.b * base.b).sqrt().max(0.08);
    let hue = base.b.atan2(base.a);
    for step in 1..=18 {
        for sign in [1.0, -1.0] {
            let h = hue + sign * step as f32 * 10f32.to_radians();
            let x = fit(rgb(Lab { l: base.l, a: chroma * h.cos(), b: chroma * h.sin() }));
            if ok(x) {
                return x;
            }
        }
    }
    c
}

fn opaque(c: Color32) -> Color32 {
    Color32::from_rgb(c.r(), c.g(), c.b())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEMES;

    #[test]
    fn built_ins_pass_the_table() {
        for t in THEMES {
            let m = misses(&t.palette);
            assert!(!m.iter().any(|m| m.hard), "{}: {:?}", t.id, m);
        }
    }

    #[test]
    fn classic_exception_is_exact() {
        let mut p = THEMES[0].palette;
        assert!(!fails(&p));
        p.button_active = Color32::from_rgb(0x34, 0x3B, 0x4D);
        // Another colour: the exception no longer holds, and the pair is judged.
        let still = contrast(p.weak, p.button_active) >= TEXT;
        assert_eq!(fails(&p), !still);
    }

    #[test]
    fn built_ins_keep_the_sub_line_soft() {
        for t in THEMES {
            let p = &t.palette;
            for (ink, fill) in [(p.on_gold, p.gold), (p.on_gold, p.gold_hover), (p.text, p.button), (p.text, p.button_hover)] {
                assert_eq!(sub_line(ink, fill), ink.gamma_multiply(0.8), "{}", t.id);
            }
        }
    }

    #[test]
    fn oklab_round_trip() {
        for c in [Color32::BLACK, Color32::WHITE, Color32::from_rgb(0xFF, 0x69, 0xB4), Color32::from_rgb(0x0F, 0x11, 0x15), Color32::from_rgb(0x1A, 0xFF, 0x80)] {
            let back = rgb(lab(c));
            for (x, y) in [(c.r(), back.r()), (c.g(), back.g()), (c.b(), back.b())] {
                assert!(x.abs_diff(y) <= 1, "{c:?} {back:?}");
            }
        }
    }

    #[test]
    fn unchanged_inputs_give_the_base() {
        for t in THEMES {
            let (p, b) = derive(&t.palette, t.palette.bg, t.palette.gold, t.palette.scanlines);
            assert_eq!(p, t.palette, "{}", t.id);
            assert_eq!(b, t.palette.bg);
        }
    }

    /// A small fixed-seed generator: the same colours every run.
    fn colours(n: usize) -> Vec<Color32> {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                Color32::from_rgb(x as u8, (x >> 8) as u8, (x >> 16) as u8)
            })
            .collect()
    }

    #[test]
    fn simple_mode_always_readable() {
        let mut picks = colours(400);
        picks.extend([
            Color32::from_rgb(0xFF, 0x69, 0xB4),
            Color32::from_rgb(0x7A, 0x1F, 0xA2),
            Color32::WHITE,
            Color32::BLACK,
            Color32::from_rgb(0x77, 0x77, 0x77),
            Color32::from_rgb(0x76, 0x76, 0x76),
        ]);
        for t in THEMES {
            for pair in picks.chunks(2) {
                let (b, a) = (pair[0], pair[pair.len() - 1]);
                let (mut p, _) = derive(&t.palette, b, a, t.palette.scanlines);
                p.scanlines = t.palette.scanlines;
                let hard: Vec<_> = misses(&p).into_iter().filter(|m| m.hard).collect();
                assert!(hard.is_empty(), "{} b={b:?} a={a:?}: {hard:?}", t.id);
                assert_eq!(p.gold, a);
                assert_eq!(p.winner, p.good);
            }
        }
    }

    /// The floor keeps every 4.5:1 pair on `bg` and `panel` readable over black and white.
    fn floor_holds(p: &Palette, alpha: u8) -> bool {
        panel_pairs().into_iter().filter(|&(f, b)| !excepted(p, f, b)).all(|(f, b)| {
            [Color32::BLACK, Color32::WHITE].into_iter().all(|back| reads(p.get(f), over(back, p.get(b), alpha), TEXT, p.scanlines))
        })
    }

    #[test]
    fn over_is_egui_blend() {
        let s = Color32::from_rgb(0x20, 0x40, 0x80);
        assert_eq!(over(Color32::WHITE, s, 255), s);
        assert_eq!(over(Color32::BLACK, s, 0), Color32::BLACK);
        // Halfway, byte for byte as Color32::blend gives it (the oracle the fills share).
        let half = Color32::WHITE.blend(Color32::from_rgb(0x20, 0x40, 0x80).gamma_multiply_u8(128));
        assert_eq!(over(Color32::WHITE, s, 128), half);
    }

    #[test]
    fn built_ins_have_a_floor_that_holds() {
        for t in THEMES {
            let f = min_panel_alpha(&t.palette);
            assert!(!f.unreadable, "{}", t.id);
            assert!(floor_holds(&t.palette, f.alpha), "{}: {}", t.id, f.alpha);
            // Every alpha above the floor holds too.
            for a in f.alpha..=255 {
                assert!(floor_holds(&t.palette, a), "{} at {a}", t.id);
            }
        }
    }

    #[test]
    fn simple_mode_floors_hold() {
        let picks = colours(200);
        for t in THEMES {
            for pair in picks.chunks(2) {
                let (mut p, _) = derive(&t.palette, pair[0], pair[1], t.palette.scanlines);
                p.scanlines = t.palette.scanlines;
                let f = min_panel_alpha(&p);
                // A palette that passes the table never has its picture hidden for it.
                assert!(!f.unreadable, "{} {pair:?}", t.id);
                assert!(floor_holds(&p, f.alpha), "{} {pair:?}: {}", t.id, f.alpha);
            }
        }
    }

    #[test]
    fn opaque_outcome_is_the_picture_outcome() {
        // With a picture the panels' pairs keep their floor at the computed alpha, and a pair
        // that fails opaque makes the picture unreadable: `fails` needs no picture.
        let picks = colours(300);
        for c in picks.chunks(3) {
            let mut p = THEMES[0].palette;
            (p.text, p.bg, p.panel) = (c[0], c[1], c[2]);
            let opaque_ok = panel_pairs().into_iter().filter(|&(f, b)| !excepted(&p, f, b)).all(|(f, b)| reads(p.get(f), p.get(b), TEXT, p.scanlines));
            assert_eq!(!min_panel_alpha(&p).unreadable, opaque_ok, "{c:?}");
        }
    }

    #[test]
    fn a_one_to_one_theme_is_unreadable() {
        let mut p = THEMES[0].palette;
        p.text = p.bg;
        assert_eq!(min_panel_alpha(&p), Floor { alpha: 255, unreadable: true });
    }

    #[test]
    fn a_marginal_pair_still_shows_at_full_opacity() {
        // A pair just over 4.5:1 opaque: the dithering margin applies only under 255.
        let mut p = THEMES[0].palette;
        let bg = Color32::from_rgb(0x0F, 0x11, 0x15);
        let text = (0..=255u8).map(|v| Color32::from_rgb(v, v, v)).find(|&t| contrast(t, bg) >= TEXT).unwrap();
        p.bg = bg;
        p.panel = bg;
        for f in [Field::Text, Field::Weak, Field::AccentText, Field::GoldText, Field::Bad, Field::Good, Field::Loser, Field::Separator] {
            p.set(f, text);
        }
        p.scanlines = false;
        assert!(!min_panel_alpha(&p).unreadable);
    }

    #[test]
    fn scanlines_raise_or_keep_the_floor() {
        for t in THEMES {
            let mut p = t.palette;
            p.scanlines = false;
            let off = min_panel_alpha(&p).alpha;
            p.scanlines = true;
            let on = min_panel_alpha(&p);
            assert!(on.unreadable || on.alpha >= off, "{}", t.id);
        }
    }

    #[test]
    fn percent_never_draws_under_the_floor() {
        for floor in 0..=255u8 {
            let pct = least_percent(floor);
            assert!(pct <= 100);
            assert!(alpha_of(pct) >= floor, "floor {floor}: {pct}% is {}", alpha_of(pct));
            assert_eq!(effective_percent(-5, floor), pct);
            assert_eq!(effective_percent(150, floor), 100);
        }
        assert_eq!(alpha_of(100), 255);
        assert_eq!(alpha_of(0), 0);
        assert_eq!(effective_percent(85, 0), 85);
    }

    #[test]
    fn hot_pink_turns_text_dark() {
        let (p, b) = derive(&THEMES[0].palette, Color32::from_rgb(0xFF, 0x69, 0xB4), Color32::from_rgb(0x7A, 0x1F, 0xA2), false);
        assert!(crate::theme::dark_text(&p));
        assert!(contrast(p.text, b) >= ROOM);
        assert!(!fails(&p));
    }

    #[test]
    fn floors_of_the_built_ins() {
        // Reported in the pull request (phase 2 plan, "Expect high floors").
        for t in crate::theme::THEMES {
            let f = min_panel_alpha(&t.palette);
            eprintln!("floor {}: alpha {} = {} % (unreadable {})", t.id, f.alpha, least_percent(f.alpha), f.unreadable);
            assert!(!f.unreadable, "{}", t.id);
        }
    }


    #[test]
    fn a_pictures_own_colours_lower_the_floor() {
        let p = crate::theme::THEMES[0].palette;
        let whole = min_panel_alpha(&p);
        assert_eq!(min_panel_alpha_over(&p, Color32::BLACK, Color32::WHITE), whole);
        // A picture of one dark colour near the panel's own: a much lower floor.
        let near = opaque(p.bg);
        let low = min_panel_alpha_over(&p, near, near);
        assert!(low.alpha < whole.alpha, "{low:?} vs {whole:?}");
        // At that floor every pair holds over any colour between the two bounds.
        let (dark, light) = (Color32::from_rgb(40, 50, 60), Color32::from_rgb(120, 110, 100));
        let f = min_panel_alpha_over(&p, dark, light);
        for &(fg, bg) in panel_pairs().iter().filter(|&&(fg, bg)| !excepted(&p, fg, bg)) {
            let (text, surface) = (opaque(p.get(fg)), opaque(p.get(bg)));
            for r in (40..=120).step_by(20) {
                for g in (50..=110).step_by(20) {
                    for b in (60..=100).step_by(20) {
                        let c = over(Color32::from_rgb(r, g, b), surface, f.alpha);
                        assert!(holds(text, surface, c, TEXT, p.scanlines), "{fg:?} on {bg:?} over {r},{g},{b}");
                    }
                }
            }
        }
        // Never higher than the palette's own floor.
        assert!(f.alpha <= whole.alpha);
    }

}
