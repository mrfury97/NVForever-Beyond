//! The interface's bitmap fonts, `.fnt` files (docs/spec-notes/fonts.md).
//!
//! A `.fnt` file is a table of 256 glyphs, one per character code, over the texture that
//! holds their pictures (§2; a font of more textures: [`Paged`], §2.4). [`Font::parse`]
//! reads it; [`Font::lines`] sets a text in lines, wrapping at a width (§3). Lengths are in
//! the interface's units, which are the texture's texels at the font's own size.

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FontError {
    #[error("font file is {found} bytes, which fits no layout of {textures} texture(s): expected {expected:?}")]
    Size { found: usize, textures: u32, expected: Vec<usize> },
    #[error("font names {0} textures; 1 to {MAX_PAGES} are read")]
    Textures(u32),
    #[error("font names {0} textures; Font::parse reads fonts with one (Paged::parse reads more)")]
    Paged(u32),
    #[error("font has no texture name")]
    NoTexture,
    #[error("glyph {code} names texture {raw:#010x}, but the font has {pages}")]
    Page { code: u8, raw: u32, pages: u32 },
}

/// Bytes before the glyph table: the size, two counts and the texture name's room (§2).
const HEADER: usize = 12;
const NAME_ROOM: usize = 284;
const GLYPH: usize = 56;
/// The size of every one-texture font file (§2).
pub const FILE_SIZE: usize = HEADER + NAME_ROOM + 256 * GLYPH;
/// The most textures (pages) a font is read with [design: a sanity bound; every file seen
/// names one, the file of #8612 two].
pub const MAX_PAGES: u32 = 16;

/// Where a font of more than one texture keeps the further names (docs/spec-notes/fonts.md
/// §2.4). Both are [hypothesis]; they give different file sizes for every count from 2 to
/// [`MAX_PAGES`], so the file's size says which one a file is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Layout {
    /// Each texture is the integer at bytes 8 to 11 (1 in the one-texture files) and its
    /// name's 284 bytes: 288 bytes a texture.
    Records,
    /// The integer at bytes 8 to 11 once, then the names, 284 bytes each.
    Names,
}

impl Layout {
    fn name_at(self, page: usize) -> usize {
        match self {
            Layout::Records => HEADER + page * (4 + NAME_ROOM),
            Layout::Names => HEADER + page * NAME_ROOM,
        }
    }

    fn glyphs_at(self, pages: usize) -> usize {
        self.name_at(pages - 1) + NAME_ROOM
    }

    fn size(self, pages: usize) -> usize {
        self.glyphs_at(pages) + 256 * GLYPH
    }
}

/// A texture's path in the game's files, from its name as a font file has it.
pub fn page_dds_path(name: &str) -> String {
    format!("textures\\fonts\\{}.dds", name.to_ascii_lowercase())
}

/// The same picture as a `.tex` file ([`Tex`], fonts.md §2.2).
pub fn page_tex_path(name: &str) -> String {
    format!("textures\\fonts\\{}.tex", name.to_ascii_lowercase())
}

/// A font's picture as a `.tex` file (docs/spec-notes/fonts.md §2.2): the width and the
/// height as little-endian u32, then four bytes a texel, rows from the top, the colour in
/// the first three bytes and the alpha in the fourth [observed: the English and Russian
/// installs' font `.tex` files against their `.dds`].
#[derive(Debug, Clone, PartialEq)]
pub struct Tex {
    pub width: u32,
    pub height: u32,
    /// `width * height` texels, four bytes each: red, green, blue, alpha.
    pub rgba: Vec<u8>,
}

/// Bytes before a `.tex` file's texels.
const TEX_HEADER: usize = 8;

/// The largest side a `.tex` is read with (512 in every file seen; a larger one is a
/// broken header).
pub const TEX_MAX_SIDE: u32 = 8192;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TexError {
    #[error(".tex file is {0} bytes, shorter than its header")]
    Short(usize),
    #[error(".tex size {0}x{1} out of range (1 to {TEX_MAX_SIDE})")]
    Side(u32, u32),
    #[error(".tex file is {found} bytes, expected {expected} for its size")]
    Size { found: usize, expected: usize },
}

impl Tex {
    pub fn parse(bytes: &[u8]) -> Result<Tex, TexError> {
        if bytes.len() < TEX_HEADER {
            return Err(TexError::Short(bytes.len()));
        }
        let (width, height) = (u32_at(bytes, 0), u32_at(bytes, 4));
        if width == 0 || height == 0 || width > TEX_MAX_SIDE || height > TEX_MAX_SIDE {
            return Err(TexError::Side(width, height));
        }
        let expected = TEX_HEADER + width as usize * height as usize * 4;
        if bytes.len() != expected {
            return Err(TexError::Size { found: bytes.len(), expected });
        }
        Ok(Tex { width, height, rgba: bytes[TEX_HEADER..].to_vec() })
    }
}

/// One character's picture and measures (§2).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Glyph {
    /// The picture's corners on the texture, each 0 to 1: left, top, right, bottom.
    pub uv: [f32; 4],
    pub width: f32,
    pub height: f32,
    /// Empty room before and after the picture; the next character starts at
    /// `before + width + after` [observed, §3].
    pub before: f32,
    pub after: f32,
    /// How far the picture's top is above the line the letters stand on.
    pub ascent: f32,
}

impl Glyph {
    pub fn advance(&self) -> f32 {
        self.before + self.width + self.after
    }

    /// Whether there is a picture to draw (a space has none).
    pub fn drawn(&self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    /// The first number of the file: the height of one line of text (§2).
    pub size: f32,
    /// The texture's name as the file has it, without folder or extension.
    pub texture: String,
    /// By character code, 256 of them.
    pub glyphs: Vec<Glyph>,
    /// The characters this run's code page has no code for, by character: a font drawn from a
    /// font file of its own (the menus' sharp letters, nvf-play's `vector_font`) measures them
    /// here, so a language the game's install was not made for still reads (Russian on an
    /// English install); empty for the game's `.fnt` fonts, which draw such a character as `?`.
    pub extra: std::collections::HashMap<char, Glyph>,
}

/// A character set in a line: its code, the character itself (which the code page may have
/// no code for: `code` is then `?`) and where its glyph's room starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub code: u8,
    pub ch: char,
    pub x: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub glyphs: Vec<Placed>,
    /// From the line's start to the end of its last character.
    pub width: f32,
}

impl Line {
    /// The line's characters (the spaces it was broken at are not in it), as they were given,
    /// also those this run's code page has no code for.
    pub fn text(&self) -> String {
        self.glyphs.iter().map(|g| g.ch).collect()
    }

    /// The line's characters, its codes read back in a given code page.
    pub fn text_in(&self, page: fnv_util::text::CodePage) -> String {
        self.glyphs.iter().map(|g| page.char_of(g.code)).collect()
    }

    /// [`Line::text`] with the spaces between its words put back: the line holds the words'
    /// characters only, so gaps wider than the implicit spacing are the spaces that stood
    /// there, as many as the space's advance goes into them (at least one). The room before
    /// the first character is the text's leading spaces, put back the
    /// same way (MCM's suffix " seconds" stood against its value). For a stand-in drawing of
    /// the line that sets its own letters (issue #2298: MCM's texts ran together where a
    /// font's picture was not read).
    pub fn text_spaced(&self, font: &Font) -> String {
        let space = font.glyph(b' ').advance();
        let caps_only = self.glyphs.iter().any(|g| g.ch.is_lowercase()) && font.caps_only();
        let mut out = String::new();
        let mut end = 0.0;
        let mut previous = None;
        for g in &self.glyphs {
            let gap = g.x - end;
            let implicit = font.mixed_script_gap(previous, g.ch);
            if gap > 0.5 && gap > implicit * 1.5 {
                let n = if space > 0.0 { (gap / space).round().max(1.0) as usize } else { 1 };
                out.extend(std::iter::repeat_n(' ', n));
            }
            out.push(g.ch);
            end = g.x + font.glyph_of_in(caps_only, g.ch).advance();
            previous = Some(g.ch);
        }
        out
    }
}

/// A font file as it is, with any number of textures (pages, docs/spec-notes/fonts.md
/// §2.4): its glyphs' corners are on their own page, `page_of` says which.
#[derive(Debug, Clone, PartialEq)]
pub struct Paged {
    /// `texture` is the first page's name; the corners of `glyphs` are on their own page.
    pub font: Font,
    /// The pages' names as the file has them, without folder or extension.
    pub pages: Vec<String>,
    /// By character code, the page each glyph's picture is on.
    pub page_of: Vec<u8>,
}

impl Paged {
    pub fn parse(bytes: &[u8]) -> Result<Paged, FontError> {
        if bytes.len() < HEADER {
            return Err(FontError::Size { found: bytes.len(), textures: 0, expected: vec![FILE_SIZE] });
        }
        let count = u32_at(bytes, 4);
        if count == 0 || count > MAX_PAGES {
            return Err(FontError::Textures(count));
        }
        let n = count as usize;
        let layout = [Layout::Records, Layout::Names]
            .into_iter()
            .find(|l| l.size(n) == bytes.len())
            .ok_or_else(|| {
                let mut expected = vec![Layout::Records.size(n), Layout::Names.size(n)];
                expected.dedup();
                FontError::Size { found: bytes.len(), textures: count, expected }
            })?;
        let pages = (0..n)
            .map(|p| {
                let name = &bytes[layout.name_at(p)..layout.name_at(p) + NAME_ROOM];
                let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
                if end == 0 {
                    return Err(FontError::NoTexture);
                }
                Ok(name[..end].iter().map(|&b| b as char).collect::<String>())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let start = layout.glyphs_at(n);
        let mut page_of = Vec::with_capacity(256);
        let glyphs = (0..256)
            .map(|code| {
                let at = start + code * GLYPH;
                let f = |k: usize| f32_at(bytes, at + 4 * k);
                // Numbers 1 to 8 are the four corners; the top left and bottom right say it all.
                let glyph = Glyph { uv: [f(1), f(2), f(7), f(8)], width: f(9), height: f(10), before: f(11), after: f(12), ascent: f(13) };
                let raw = u32_at(bytes, at);
                // One texture: every glyph is on it, whatever its number 0 holds (the nine
                // vanilla fonts write 0 there; a modded or tool-made one-texture file that
                // writes something else is still drawn, as before #8612).
                let page = if count == 1 {
                    0
                } else {
                    page_number(raw, count).or_else(|| (!glyph.drawn()).then_some(0)).ok_or(FontError::Page { code: code as u8, raw, pages: count })?
                };
                page_of.push(page);
                Ok(glyph)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let font = Font { size: f32_at(bytes, 0), texture: pages[0].clone(), glyphs, extra: Default::default() };
        Ok(Paged { font, pages, page_of })
    }

    /// The font drawn from its pages stacked top to bottom in one picture, each at the left,
    /// as [`stack_pages`] stacks them; `sizes` are the pages' sizes in texels, in order. The
    /// glyphs' corners are moved onto that picture; a one-page font's are unchanged. None
    /// when `sizes` does not give every page a size.
    pub fn stack(&self, sizes: &[(u32, u32)]) -> Option<Font> {
        if sizes.len() != self.pages.len() || sizes.iter().any(|&(w, h)| w == 0 || h == 0) {
            return None;
        }
        let mut font = self.font.clone();
        if sizes.len() == 1 {
            return Some(font);
        }
        let width = sizes.iter().map(|s| s.0).max()? as f32;
        let height = sizes.iter().map(|s| s.1 as f32).sum::<f32>();
        let tops: Vec<f32> = sizes.iter().scan(0.0, |top, s| Some(std::mem::replace(top, *top + s.1 as f32))).collect();
        for (glyph, &page) in font.glyphs.iter_mut().zip(&self.page_of) {
            let (w, h) = (sizes[page as usize].0 as f32, sizes[page as usize].1 as f32);
            let top = tops[page as usize];
            let [l, t, r, b] = glyph.uv;
            glyph.uv = [l * w / width, (top + t * h) / height, r * w / width, (top + b * h) / height];
        }
        Some(font)
    }
}

/// A glyph's page from its number 0 (§2.4) [hypothesis: zero in every glyph of the nine
/// one-texture fonts, so the page by its place; whether a file writes it as a float or as an
/// integer is not known, so a whole float below the count is read first, then an integer
/// below the count]. None for any other value.
fn page_number(raw: u32, pages: u32) -> Option<u8> {
    let float = f32::from_bits(raw);
    if float.is_finite() && float >= 0.0 && float.fract() == 0.0 && float < pages as f32 {
        return Some(float as u8);
    }
    (raw < pages).then_some(raw as u8)
}

/// Pages' pictures (width, height, four bytes a texel) stacked top to bottom in one, each at
/// the left, the room right of a narrower page clear: the picture [`Paged::stack`] moves the
/// glyphs onto. None when the stacked picture's size overflows, or a page's `rgba` holds
/// fewer than `width * height` texels.
pub fn stack_pages(pages: &[Tex]) -> Option<Tex> {
    let width = pages.iter().map(|p| p.width).max().unwrap_or(0);
    let height = pages.iter().try_fold(0u32, |sum, p| sum.checked_add(p.height))?;
    // Every page's texels there before the picture is made.
    for p in pages {
        if p.rgba.len() < (p.width as usize).checked_mul(p.height as usize)?.checked_mul(4)? {
            return None;
        }
    }
    let bytes = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let mut rgba = vec![0u8; bytes];
    let mut top = 0usize;
    for p in pages {
        let row = p.width as usize * 4;
        for y in 0..p.height as usize {
            let to = ((top + y) * width as usize) * 4;
            rgba[to..to + row].copy_from_slice(&p.rgba[y * row..(y + 1) * row]);
        }
        top += p.height as usize;
    }
    Some(Tex { width, height, rgba })
}

fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The code of a character in the game's text, in this run's code page
/// (`fnv_util::text::code_page`, Windows-1252 unless set otherwise); `?` for one it lacks.
pub fn code_of(c: char) -> u8 {
    code_in(c, fnv_util::text::code_page())
}

/// The code of a character in a given code page; `?` for one it lacks.
pub fn code_in(c: char, page: fnv_util::text::CodePage) -> u8 {
    page.code_of(c).unwrap_or(b'?')
}

/// CJK scripts and their punctuation, symbols and width variants (Unicode 17.0).
pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11ff
            | 0x2e80..=0x2fdf
            | 0x3000..=0x9fff
            | 0xa960..=0xa97f
            | 0xac00..=0xd7ff
            | 0xf900..=0xfaff
            | 0xfe10..=0xfe1f
            | 0xfe30..=0xfe4f
            | 0xff00..=0xffef
            | 0x1aff0..=0x1b16f
            | 0x20000..=0x2ee5f
            | 0x2f800..=0x2fa1f
            | 0x30000..=0x3347f
    )
}

fn is_hangul(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11ff | 0x3131..=0x318e | 0xa960..=0xa97c
            | 0xac00..=0xd7a3 | 0xd7b0..=0xd7c6 | 0xd7cb..=0xd7fb | 0xffa0..=0xffdc
    )
}

/// Break at a CJK boundary, keeping opening marks with the next character and closing
/// marks with the previous one (fonts.md §3).
fn cjk_break(left: char, right: char) -> bool {
    const OPENING: &str = "([{‘“〈《「『【〔〖〘〚（［｛｟｢";
    const CLOSING: &str = ")]},.!?;:’”、。〉》」』】〕〗〙〛）］｝｠｣，．！？；：％…";
    (is_cjk(left) || is_cjk(right))
        && !OPENING.contains(left)
        && !CLOSING.contains(right)
        && !joins_hangul(left, right)
}

/// Unicode line-break rule LB26 for Hangul syllable blocks.
fn joins_hangul(left: char, right: char) -> bool {
    enum Hangul {
        Leading,
        Vowel,
        Trailing,
        Lv,
        Lvt,
        Other,
    }
    use Hangul::*;
    let class = |ch: char| match ch as u32 {
        0x1100..=0x115f | 0xa960..=0xa97c => Leading,
        0x1160..=0x11a7 | 0xd7b0..=0xd7c6 => Vowel,
        0x11a8..=0x11ff | 0xd7cb..=0xd7fb => Trailing,
        n @ 0xac00..=0xd7a3 if (n - 0xac00).is_multiple_of(28) => Lv,
        0xac00..=0xd7a3 => Lvt,
        _ => Other,
    };
    matches!(
        (class(left), class(right)),
        (Leading, Leading | Vowel | Lv | Lvt)
            | (Vowel | Lv, Vowel | Trailing)
            | (Trailing | Lvt, Trailing)
    )
}

/// Runs that can move to the next line as a unit. There is no extra scanning for ASCII
/// words, or when setting a line without a wrap width.
fn word_runs(word: &str, wrap: bool) -> impl Iterator<Item = &str> {
    let split = wrap && !word.is_ascii();
    let mut chars = word.char_indices().peekable();
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == word.len() {
            return None;
        }
        let end = if split {
            let mut end = word.len();
            while let Some((_, left)) = chars.next() {
                if let Some(&(i, _)) = chars.peek().filter(|&&(_, right)| cjk_break(left, right)) {
                    end = i;
                    break;
                }
            }
            end
        } else {
            word.len()
        };
        let run = &word[start..end];
        start = end;
        Some(run)
    })
}

/// The engine provides the live CJK gate and the runtime metrics. Standalone layout
/// keeps legacy wrapping and measures unsupported characters as a question mark.
struct CjkProvider {
    enabled: fn() -> bool,
    metrics: fn(char, f32) -> Option<Glyph>,
}

static CJK_PROVIDER: std::sync::OnceLock<CjkProvider> = std::sync::OnceLock::new();

pub fn set_cjk_provider(enabled: fn() -> bool, metrics: fn(char, f32) -> Option<Glyph>) {
    let _ = CJK_PROVIDER.set(CjkProvider { enabled, metrics });
}

pub fn cjk_enabled() -> bool {
    CJK_PROVIDER.get().is_some_and(|provider| (provider.enabled)())
}

impl Font {
    /// A font file of one texture (§2); one naming more is refused with
    /// [`FontError::Paged`] (read it with [`Paged::parse`] and draw it from its pages
    /// stacked, [`Paged::stack`]).
    pub fn parse(bytes: &[u8]) -> Result<Font, FontError> {
        let paged = Paged::parse(bytes)?;
        match paged.pages.len() {
            1 => Ok(paged.font),
            n => Err(FontError::Paged(n as u32)),
        }
    }

    /// The texture's path in the game's files.
    pub fn texture_path(&self) -> String {
        page_dds_path(&self.texture)
    }

    /// The same picture as a `.tex` file ([`Tex`], fonts.md §2.2): the one whose letters
    /// the glyph table describes, where a localized install left the English `.dds` beside it.
    pub fn tex_path(&self) -> String {
        page_tex_path(&self.texture)
    }

    pub fn glyph(&self, code: u8) -> &Glyph {
        &self.glyphs[code as usize]
    }

    fn native_glyph(&self, c: char) -> Option<&Glyph> {
        match fnv_util::text::code_page().code_of(c) {
            Some(code) => Some(self.glyph(code)),
            None => self.extra.get(&c),
        }
    }

    /// Whether the face needs the runtime outline fallback for this character.
    pub fn needs_cjk_fallback(&self, c: char) -> bool {
        // CJK text also uses punctuation and symbols outside the CJK blocks.
        // Keep any glyph already supplied by the primary face.
        (is_cjk(c) || matches!(c, '‘' | '’' | '“' | '”' | '…' | '—' | '–' | '·' | '★' | '☆'))
            && self.native_glyph(c).is_none()
    }

    pub fn cjk_glyph(&self, c: char) -> Option<Glyph> {
        let provider = CJK_PROVIDER.get()?;
        if !self.needs_cjk_fallback(c) || !(provider.enabled)() {
            return None;
        }
        (provider.metrics)(c, self.size)
    }

    /// Whether ASCII capitals `A..=Z` have pictures while lowercase `a..=z` are all empty
    /// (as in `Glow_Futura_Caps_Large.fnt`, font 8).
    fn caps_only(&self) -> bool {
        (b'A'..=b'Z').all(|b| self.glyph(b).drawn()) && !(b'a'..=b'z').any(|b| self.glyph(b).drawn())
    }

    /// Fold an unpopulated lowercase letter to an uppercase bitmap glyph representable in the
    /// active code page so `glyph_of`, `width`, and `Placed.code` / `bitmap_glyph` always agree.
    fn resolve_display_char(&self, caps_only: bool, c: char) -> char {
        if !caps_only || !c.is_lowercase() {
            return c;
        }
        let page = fnv_util::text::code_page();
        if self.extra.get(&c).is_some_and(Glyph::drawn) || page.code_of(c).is_some_and(|code| self.glyph(code).drawn()) {
            return c;
        }
        let mut upper = c.to_uppercase();
        if let (Some(up), None) = (upper.next(), upper.next()) {
            if up != c && page.code_of(up).is_some_and(|code| self.glyph(code).drawn()) {
                return up;
            }
        }
        c
    }

    fn glyph_of_in(&self, caps_only: bool, c: char) -> Glyph {
        let resolved = self.resolve_display_char(caps_only, c);
        self.native_glyph(resolved)
            .copied()
            .or_else(|| self.cjk_glyph(c))
            .unwrap_or(*self.glyph(b'?'))
    }

    /// The primary glyph, a runtime CJK glyph, or `?`.
    pub fn glyph_of(&self, c: char) -> Glyph {
        self.glyph_of_in(c.is_lowercase() && self.caps_only(), c)
    }

    /// The bitmap slot drawn for a placed character, or its runtime CJK glyph.
    pub fn bitmap_glyph(&self, placed: &Placed) -> Glyph {
        self.cjk_glyph(placed.ch)
            .unwrap_or(*self.glyph(placed.code))
    }

    /// Give adjacent Hangul and a number or bracket some room without inserting a space.
    fn mixed_script_gap(&self, left: Option<char>, right: char) -> f32 {
        let Some(left) = left else { return 0.0 };
        let marker = |c: char| c.is_ascii_digit() || ('０'..='９').contains(&c) || "()[]{}（）［］｛｝〈〉《》「」『』【】〔〕".contains(c);
        if (is_hangul(left) && marker(right)) || (is_hangul(right) && marker(left)) {
            (self.size * 0.08).min((self.glyph(b' ').advance() * 0.5).max(0.0))
        } else {
            0.0
        }
    }

    /// Where `line`'s letters are drawn, from its start: the left edge of its first picture
    /// and the right edge of its last ([`Line::width`] counts the empty room before the first
    /// and after the last too); `None` for an empty line. Centring words in a box by these
    /// puts the letters themselves in its middle.
    pub fn ink(&self, line: &Line) -> Option<(f32, f32)> {
        let (first, last) = (line.glyphs.first()?, line.glyphs.last()?);
        let (g0, g1) = (self.bitmap_glyph(first), self.bitmap_glyph(last));
        Some((first.x + g0.before, last.x + g1.before + g1.width))
    }

    /// The width of a text set in one line.
    pub fn width(&self, text: &str) -> f32 {
        let caps_only = text.chars().any(char::is_lowercase) && self.caps_only();
        if text.is_ascii() {
            return text.chars().map(|c| self.glyph_of_in(caps_only, c).advance()).sum();
        }
        let mut previous = None;
        let mut width = 0.0;
        for c in text.chars() {
            width += self.mixed_script_gap(previous, c);
            width += self.glyph_of_in(caps_only, c).advance();
            previous = Some(c);
        }
        width
    }

    /// Set a text in lines (§3): a line ends at a line break, or before a word or CJK
    /// character that would reach past `wrap` (with CJK enabled). The spaces a line is
    /// broken at are not set. A run with no break wider than `wrap` gets a line of its own.
    pub fn lines(&self, text: &str, wrap: Option<f32>) -> Vec<Line> {
        self.lines_with_cjk_wrap(text, wrap, wrap.is_some() && cjk_enabled())
    }

    fn lines_with_cjk_wrap(&self, text: &str, wrap: Option<f32>, cjk_wrap: bool) -> Vec<Line> {
        let caps_only = text.chars().any(char::is_lowercase) && self.caps_only();
        let mut out = Vec::new();
        for para in text.replace("\r\n", "\n").split('\n') {
            let mut line = Line::default();
            // Spaces met since the line's last word; set only if a word follows them.
            let mut gap = 0.0;
            for (i, word) in para.split(' ').enumerate() {
                if i > 0 {
                    gap += self.glyph(b' ').advance();
                }
                let mut previous = None;
                for run in word_runs(word, cjk_wrap) {
                    if wrap.is_some_and(|max| {
                        let join = run.chars().next().map_or(0.0, |c| self.mixed_script_gap(previous, c));
                        !line.glyphs.is_empty() && line.width + gap + join + self.width(run) > max
                    }) {
                        out.push(std::mem::take(&mut line));
                        gap = 0.0;
                        previous = None;
                    }
                    let mut x = line.width + gap;
                    for c in run.chars() {
                        x += self.mixed_script_gap(previous, c);
                        let code = code_of(self.resolve_display_char(caps_only, c));
                        line.glyphs.push(Placed { code, ch: c, x });
                        x += self.glyph_of_in(caps_only, c).advance();
                        previous = Some(c);
                    }
                    line.width = x;
                    gap = 0.0;
                }
            }
            out.push(line);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font file where every letter is 10 wide with 1 after it and a space is 5.
    fn file() -> Vec<u8> {
        let mut b = vec![0u8; FILE_SIZE];
        b[0..4].copy_from_slice(&31.0f32.to_le_bytes());
        b[4..8].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&1u32.to_le_bytes());
        b[12..20].copy_from_slice(b"Test_Lod");
        for code in 0..256usize {
            let at = HEADER + NAME_ROOM + code * GLYPH;
            let mut put = |k: usize, v: f32| b[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
            if code == b' ' as usize {
                put(12, 5.0);
            } else if code > 32 && code < 127 {
                for (k, v) in [(1, 0.25), (2, 0.5), (3, 0.3), (4, 0.5), (5, 0.25), (6, 0.6), (7, 0.3), (8, 0.6), (9, 10.0), (10, 26.0), (12, 1.0), (13, 24.0)] {
                    put(k, v);
                }
            }
        }
        b
    }

    #[test]
    fn a_file_is_read() {
        let f = Font::parse(&file()).unwrap();
        assert_eq!(f.size, 31.0);
        assert_eq!(f.texture, "Test_Lod");
        assert_eq!(f.texture_path(), "textures\\fonts\\test_lod.dds");
        assert_eq!(f.tex_path(), "textures\\fonts\\test_lod.tex");
        let a = f.glyph(b'A');
        assert_eq!(a.uv, [0.25, 0.5, 0.3, 0.6]);
        assert_eq!((a.width, a.height, a.after, a.ascent), (10.0, 26.0, 1.0, 24.0));
        assert_eq!(a.advance(), 11.0);
        assert!(a.drawn() && !f.glyph(b' ').drawn());
        assert_eq!(f.glyph(b' ').advance(), 5.0);
    }

    #[test]
    fn characters_beyond_the_code_page_keep_their_own_glyphs() {
        assert_eq!(fnv_util::text::code_page(), fnv_util::text::CodePage::Windows1252, "Ж has no code here");
        let mut f = Font::parse(&file()).unwrap();
        // The game's font draws Ж as `?` and measures it so; the line still holds Ж.
        assert_eq!(f.width("Ж"), f.glyph(b'?').advance());
        let line = &f.lines("Жa", None)[0];
        assert_eq!((line.glyphs[0].code, line.text()), (b'?', "Жa".to_string()));
        // A font with a glyph of its own for it (the menus' sharp letters) measures that.
        f.extra.insert('Ж', Glyph { width: 20.0, ..Glyph::default() });
        assert_eq!(f.width("Жa"), 31.0);
        let line = &f.lines("Ж a", None)[0];
        assert_eq!((line.glyphs[1].x, line.text_spaced(&f)), (25.0, "Ж a".to_string()));
        assert_eq!(f.bitmap_glyph(&line.glyphs[0]), *f.glyph(b'?'));
    }

    #[test]
    fn a_stand_in_line_keeps_its_spaces() {
        let f = Font::parse(&file()).unwrap();
        let lines = f.lines("Extra HUD  on", None);
        assert_eq!(lines[0].text(), "ExtraHUDon", "the line holds the words' characters only");
        assert_eq!(lines[0].text_spaced(&f), "Extra HUD  on");
        // A leading space is set as room before the first letter and drawn back as a space.
        let lead = f.lines(" seconds", None);
        assert_eq!(lead[0].glyphs[0].x, 5.0);
        assert_eq!(lead[0].text_spaced(&f), " seconds");
        let wrapped = f.lines("ab cd", Some(25.0));
        assert_eq!(wrapped.iter().map(|l| l.text_spaced(&f)).collect::<Vec<_>>(), ["ab", "cd"]);
    }

    #[test]
    fn cjk_fallback_keeps_the_primary_glyphs() {
        let mut f = Font::parse(&file()).unwrap();
        for c in ['中', '。', '！', '★', '☆'] {
            assert!(f.needs_cjk_fallback(c));
            assert_eq!(&f.glyph_of(c), f.glyph(b'?'));
        }
        for c in ['a', 'é', 'Ж', '“', '”', '…', '—', '·'] {
            assert!(!f.needs_cjk_fallback(c));
        }
        f.extra.insert(
            '中',
            Glyph {
                width: 14.0,
                ..Glyph::default()
            },
        );
        assert!(!f.needs_cjk_fallback('中'));
        assert_eq!(f.width("a中"), 25.0);
        let line = &f.lines("a\u{30000}a", Some(12.0))[0];
        assert_eq!((line.text().as_str(), line.width, line.glyphs[2].x), ("a\u{30000}a", 33.0, 22.0));
        assert_eq!(f.bitmap_glyph(&line.glyphs[1]), *f.glyph(b'?'));
    }

    #[test]
    fn a_wrong_file_is_refused() {
        assert_eq!(Font::parse(&[0; 4]), Err(FontError::Size { found: 4, textures: 0, expected: vec![FILE_SIZE] }));
        let mut b = vec![0; 100];
        b[4] = 1;
        assert_eq!(Font::parse(&b), Err(FontError::Size { found: 100, textures: 1, expected: vec![FILE_SIZE] }));
        let mut b = file();
        b[4] = 2;
        assert_eq!(Font::parse(&b), Err(FontError::Size { found: FILE_SIZE, textures: 2, expected: vec![FILE_SIZE + 288, FILE_SIZE + 284] }));
        b[4] = 0;
        assert_eq!(Font::parse(&b), Err(FontError::Textures(0)));
        b[4] = 17;
        assert_eq!(Font::parse(&b), Err(FontError::Textures(17)));
        let mut b = file();
        b[12] = 0;
        assert_eq!(Font::parse(&b), Err(FontError::NoTexture));
    }

    /// A synthetic font of two textures in one of the two candidate layouts (§2.4): `A` on
    /// the first page, `B` on the second (number 0 written as `page`), the rest as [`file`].
    fn two_pages(layout: Layout, page: impl Fn(u32) -> [u8; 4]) -> Vec<u8> {
        let one = file();
        let mut b = vec![0u8; layout.size(2)];
        b[..12].copy_from_slice(&one[..12]);
        b[4..8].copy_from_slice(&2u32.to_le_bytes());
        for (p, name) in [&b"Two_0_Lod_A"[..], &b"Two_1_Lod_A"[..]].into_iter().enumerate() {
            let at = layout.name_at(p);
            if layout == Layout::Records {
                b[at - 4..at].copy_from_slice(&1u32.to_le_bytes());
            }
            b[at..at + name.len()].copy_from_slice(name);
        }
        let start = layout.glyphs_at(2);
        b[start..].copy_from_slice(&one[HEADER + NAME_ROOM..]);
        let at = start + usize::from(b'B') * GLYPH;
        b[at..at + 4].copy_from_slice(&page(1));
        b
    }

    #[test]
    fn a_font_of_two_textures_is_read_in_either_layout() {
        for (layout, page) in [(Layout::Records, (|p: u32| (p as f32).to_le_bytes()) as fn(u32) -> [u8; 4]), (Layout::Names, |p: u32| p.to_le_bytes())] {
            let b = two_pages(layout, page);
            assert_eq!(Font::parse(&b), Err(FontError::Paged(2)));
            let p = Paged::parse(&b).unwrap();
            assert_eq!(p.pages, ["Two_0_Lod_A", "Two_1_Lod_A"]);
            assert_eq!(p.font.texture, "Two_0_Lod_A");
            assert_eq!((p.page_of[usize::from(b'A')], p.page_of[usize::from(b'B')]), (0, 1), "{layout:?}");
            assert_eq!(p.font.size, 31.0);
            assert_eq!(p.font.glyph(b'B').uv, [0.25, 0.5, 0.3, 0.6]);
            assert_eq!(p.font.glyph(b'B').advance(), 11.0);
            assert_eq!(page_dds_path(&p.pages[1]), "textures\\fonts\\two_1_lod_a.dds");
            assert_eq!(page_tex_path(&p.pages[1]), "textures\\fonts\\two_1_lod_a.tex");
        }
    }

    #[test]
    fn a_one_texture_font_reads_the_same_either_way() {
        let p = Paged::parse(&file()).unwrap();
        assert_eq!(p.pages, ["Test_Lod"]);
        assert!(p.page_of.iter().all(|&g| g == 0));
        assert_eq!(Some(Font::parse(&file()).unwrap()), p.stack(&[(256, 256)]));
        // With one texture every glyph is on it, whatever its number 0 holds (the owner's
        // hotfix-sweep note on #8935): a drawn glyph writing 3 or 0.5 there is not refused.
        let mut b = file();
        let at = HEADER + NAME_ROOM + usize::from(b'A') * GLYPH;
        assert!(Font::parse(&b).unwrap().glyph(b'A').drawn());
        for raw in [3u32.to_le_bytes(), 0.5f32.to_le_bytes()] {
            b[at..at + 4].copy_from_slice(&raw);
            let p = Paged::parse(&b).unwrap();
            assert!(p.page_of.iter().all(|&g| g == 0));
        }
    }

    #[test]
    fn a_glyph_on_a_page_the_font_lacks_is_refused() {
        let b = two_pages(Layout::Names, |_| 2u32.to_le_bytes());
        assert_eq!(Paged::parse(&b), Err(FontError::Page { code: b'B', raw: 2, pages: 2 }));
        let b = two_pages(Layout::Names, |_| 0.5f32.to_le_bytes());
        assert!(matches!(Paged::parse(&b), Err(FontError::Page { code: b'B', .. })));
        // A glyph without a picture keeps any number and is put on the first page.
        let mut b = two_pages(Layout::Names, |p| p.to_le_bytes());
        let at = Layout::Names.glyphs_at(2) + usize::from(b' ') * GLYPH;
        b[at..at + 4].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(Paged::parse(&b).unwrap().page_of[usize::from(b' ')], 0);
    }

    #[test]
    fn stacked_pages_move_each_glyph_onto_its_page() {
        let p = Paged::parse(&two_pages(Layout::Records, |p| (p as f32).to_le_bytes())).unwrap();
        assert_eq!(p.stack(&[(256, 256)]), None);
        assert_eq!(p.stack(&[(256, 256), (0, 256)]), None);
        // A 256 x 256 page over a 128 x 64 one: a 256 x 320 picture.
        let f = p.stack(&[(256, 256), (128, 64)]).unwrap();
        let a = f.glyph(b'A').uv;
        let expect_a = [0.25, 0.5 * 256.0 / 320.0, 0.3, 0.6 * 256.0 / 320.0];
        let b = f.glyph(b'B').uv;
        let expect_b = [0.25 * 0.5, (256.0 + 0.5 * 64.0) / 320.0, 0.3 * 0.5, (256.0 + 0.6 * 64.0) / 320.0];
        for (got, want) in a.iter().chain(&b).zip(expect_a.iter().chain(&expect_b)) {
            assert!((got - want).abs() < 1e-6, "{a:?} {b:?}");
        }
        // Measures do not change.
        assert_eq!(f.glyph(b'B').advance(), p.font.glyph(b'B').advance());
        assert_eq!(f.width("AB"), p.font.width("AB"));
    }

    #[test]
    fn pages_stack_top_to_bottom_at_the_left() {
        let page = |w: u32, h: u32, v: u8| Tex { width: w, height: h, rgba: vec![v; (w * h * 4) as usize] };
        let t = stack_pages(&[page(2, 1, 9), page(1, 2, 5)]).unwrap();
        assert_eq!((t.width, t.height), (2, 3));
        let px = |x: usize, y: usize| t.rgba[(y * 2 + x) * 4];
        assert_eq!([px(0, 0), px(1, 0), px(0, 1), px(1, 1), px(0, 2), px(1, 2)], [9, 9, 5, 0, 5, 0]);
    }

    #[test]
    fn pages_too_big_or_short_of_texels_do_not_stack() {
        // Peer review on #8935: no overflow and no out-of-range slice on a bad caller's pages.
        let empty = |w: u32, h: u32| Tex { width: w, height: h, rgba: Vec::new() };
        assert_eq!(stack_pages(&[empty(1, u32::MAX), empty(1, 1)]), None, "the heights overflow");
        assert_eq!(stack_pages(&[Tex { width: 2, height: 2, rgba: vec![0; 15] }]), None, "too few texels");
        assert_eq!(stack_pages(&[]).map(|t| (t.width, t.height)), Some((0, 0)));
    }

    #[test]
    fn a_tex_file_is_read() {
        let mut b = Vec::new();
        b.extend(2u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend([255, 255, 255, 200, 0, 0, 0, 7]);
        let t = Tex::parse(&b).unwrap();
        assert_eq!((t.width, t.height), (2, 1));
        assert_eq!(t.rgba, [255, 255, 255, 200, 0, 0, 0, 7]);
        assert_eq!(Tex::parse(&b[..5]), Err(TexError::Short(5)));
        assert_eq!(Tex::parse(&b[..12]), Err(TexError::Size { found: 12, expected: 16 }));
        b[0..4].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(Tex::parse(&b), Err(TexError::Side(0, 1)));
        b[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Tex::parse(&b), Err(TexError::Side(u32::MAX, 1)));
    }

    #[test]
    fn lines_wrap_at_words() {
        let f = Font::parse(&file()).unwrap();
        assert_eq!(f.width("ab cd"), 49.0);
        let texts = |wrap: Option<f32>, s: &str| -> Vec<(String, f32)> {
            f.lines(s, wrap).iter().map(|l| (l.glyphs.iter().map(|g| g.code as char).collect(), l.width)).collect()
        };
        assert_eq!(texts(None, "ab cd"), vec![("abcd".to_string(), 49.0)]);
        // "ab cd" is 49 wide: it fits in 49 and not in 48.
        assert_eq!(texts(Some(49.0), "ab cd ef"), vec![("abcd".to_string(), 49.0), ("ef".to_string(), 22.0)]);
        assert_eq!(texts(Some(48.0), "ab cd"), vec![("ab".to_string(), 22.0), ("cd".to_string(), 22.0)]);
        // Line breaks are kept, an empty line too; a word too wide is not cut.
        assert_eq!(texts(Some(30.0), "ab\n\nabcdef g"), vec![("ab".to_string(), 22.0), (String::new(), 0.0), ("abcdef".to_string(), 66.0), ("g".to_string(), 11.0)]);
        // The second word of a line starts after the space.
        assert_eq!(f.lines("ab cd", None)[0].glyphs[2], Placed { code: b'c', ch: 'c', x: 27.0 });
    }

    #[test]
    fn ink_spans_the_pictures_not_their_room() {
        let f = Font::parse(&file()).unwrap();
        let line = &f.lines("ab cd", None)[0];
        let (a, d) = (f.glyph(b'a'), f.glyph(b'd'));
        let last = line.glyphs[3].x;
        assert_eq!(f.ink(line), Some((a.before, last + d.before + d.width)));
        assert!(f.ink(line).unwrap().1 <= line.width);
        assert_eq!(f.ink(&Line::default()), None);
    }

    #[test]
    fn cjk_wrap_uses_glyph_advances_and_keeps_punctuation_attached() {
        let mut f = Font::parse(&file()).unwrap();
        let glyph = Glyph {
            width: 15.0,
            after: 1.0,
            ..Glyph::default()
        };
        for c in "甲乙丙丁（），。𠀀".chars() {
            f.extra.insert(c, glyph);
        }
        let lines = f.lines_with_cjk_wrap("甲乙，丙（丁）𠀀。", Some(48.0), true);
        assert_eq!(
            lines.iter().map(Line::text).collect::<Vec<_>>(),
            ["甲乙，", "丙", "（丁）", "𠀀。"]
        );
        assert!(lines
            .iter()
            .all(|l| l.width == f.width(&l.text()) && l.width <= 48.0));
        assert_eq!(
            lines[0].glyphs.iter().map(|g| g.x).collect::<Vec<_>>(),
            [0.0, 16.0, 32.0]
        );
    }

    #[test]
    fn korean_wrap_keeps_jamo_syllable_blocks_and_punctuation_together() {
        let mut font = Font::parse(&file()).unwrap();
        let glyph = Glyph {
            width: 16.0,
            ..Glyph::default()
        };
        for ch in "한글ㄱ。".chars() {
            assert!(font.needs_cjk_fallback(ch));
            font.extra.insert(ch, glyph);
        }
        let lines = font.lines_with_cjk_wrap("Map 12 한글。ㄱ", Some(64.0), true);
        assert_eq!(
            lines.iter().map(|line| line.text_spaced(&font)).collect::<Vec<_>>(),
            ["Map 12", "한", "글。", "ㄱ"]
        );
        assert_eq!(lines[2].width, 64.0);
        assert_eq!(lines[2].width, font.width("글。"));
    }

    #[test]
    fn hangul_number_and_bracket_gaps_are_measured_and_preserve_explicit_spaces() {
        let mut font = Font::parse(&file()).unwrap();
        font.size = 25.0;
        for ch in "한글".chars() {
            font.extra.insert(ch, Glyph { width: 16.0, ..Glyph::default() });
        }
        let text = "한1글(한)";
        let line = &font.lines(text, None)[0];
        assert_eq!(line.glyphs.iter().map(|g| g.x).collect::<Vec<_>>(), [0.0, 18.0, 31.0, 49.0, 62.0, 80.0]);
        assert_eq!((line.width, font.width(text)), (91.0, 91.0));
        assert_eq!(line.text_spaced(&font), text);
        let spaced = &font.lines("한 1", None)[0];
        assert_eq!(spaced.glyphs[1].x, 21.0);
        assert_eq!(spaced.text_spaced(&font), "한 1");
        assert_eq!(font.width("A(12)"), 55.0);
    }

    #[test]
    fn a_wrap_counts_the_hangul_gap_but_drops_it_at_the_start_of_the_next_line() {
        let mut font = Font::parse(&file()).unwrap();
        font.size = 25.0;
        for ch in "한글".chars() {
            font.extra.insert(ch, Glyph { width: 16.0, ..Glyph::default() });
        }
        let wrapped = |n| font.lines_with_cjk_wrap("한1글", Some(n), true);
        let at_limit = wrapped(29.0);
        assert_eq!(at_limit.iter().map(Line::text).collect::<Vec<_>>(), ["한1", "글"]);
        let narrower = wrapped(28.0);
        assert_eq!(narrower.iter().map(Line::text).collect::<Vec<_>>(), ["한", "1", "글"]);
        assert!(narrower.iter().all(|line| line.glyphs[0].x == 0.0));
    }

    #[test]
    fn mixed_scripts_keep_words_spaces_and_explicit_newlines() {
        let mut f = Font::parse(&file()).unwrap();
        let glyph = Glyph {
            width: 16.0,
            ..Glyph::default()
        };
        for c in "甲乙丙丁".chars() {
            f.extra.insert(c, glyph);
        }
        let spaced = |text, wrap| {
            f.lines_with_cjk_wrap(text, wrap, wrap.is_some())
                .iter()
                .map(|l| l.text_spaced(&f))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            spaced("甲 abcdef乙\r\n\n丙 丁", Some(38.0)),
            ["甲", "abcdef", "乙", "", "丙 丁"]
        );
        assert_eq!(spaced("甲abc乙", Some(33.0)), ["甲", "abc", "乙"]);
        assert_eq!(spaced("甲abc乙", None), ["甲abc乙"]);
        let legacy = *f.glyph(b'A');
        f.glyphs[0xe9] = legacy;
        f.extra.insert('Ж', legacy);
        let lines = f.lines("éé ЖЖ ЖЖЖЖ", Some(49.0));
        assert_eq!(
            lines.iter().map(|l| l.text_spaced(&f)).collect::<Vec<_>>(),
            ["éé ЖЖ", "ЖЖЖЖ"]
        );
        assert_eq!((lines[0].width, lines[1].width), (49.0, 44.0));
    }

    #[test]
    fn characters_have_codes() {
        assert_eq!(code_of('A'), 0x41);
        assert_eq!(code_of('é'), 0xE9);
        assert_eq!(code_of('\u{2019}'), 0x92);
        assert_eq!(code_of('\u{4E2D}'), b'?');
    }

    #[test]
    fn codes_follow_the_code_page() {
        use fnv_util::text::CodePage::*;
        for page in [Windows1252, Windows1251, Windows1250] {
            for b in 0u8..=255 {
                assert_eq!(code_in(page.char_of(b), page), b, "{page} {b:#04x}");
            }
        }
        assert_eq!(code_in('Ж', Windows1251), 0xC6);
        assert_eq!(code_in('Ж', Windows1252), b'?');
        assert_eq!(code_in('ż', Windows1250), 0xBF);
        assert_eq!(code_in('é', Windows1252), 0xE9);
        assert_eq!(code_in('\u{2019}', Windows1251), 0x92);
        assert_eq!(code_in('A', Windows936), b'A');
        assert_eq!(code_in('中', Windows936), b'?');
    }

    #[test]
    fn a_line_reads_back_in_its_code_page() {
        use fnv_util::text::CodePage::*;
        let line = |s: &str, page| Line { glyphs: s.chars().map(|c| Placed { code: code_in(c, page), ch: c, x: 0.0 }).collect(), width: 0.0 };
        assert_eq!(line("Привет", Windows1251).text_in(Windows1251), "Привет");
        assert_eq!(line("Łódź", Windows1250).text_in(Windows1250), "Łódź");
        assert_eq!(line("café", Windows1252).text_in(Windows1252), "café");
        // Read as Latin-1 the same codes were other letters (the old stand-in text).
        assert_ne!(line("Привет", Windows1251).text_in(Windows1252), "Привет");
    }

    #[test]
    fn caps_only_bitmap_font_folds_missing_lowercase_to_uppercase_glyphs() {
        let mut bytes = file();
        // Clear lowercase ASCII glyphs `a..=z` to 0x0 with after=2.0 (matching Glow_Futura_Caps_Large).
        for code in b'a'..=b'z' {
            let at = HEADER + NAME_ROOM + usize::from(code) * GLYPH;
            for k in 0..14 {
                let v = if k == 12 { 2.0f32 } else { 0.0f32 };
                bytes[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let font = Font::parse(&bytes).unwrap();
        // Raw table preserves empty lowercase glyphs (needed by interface::x_height caps-only detection).
        assert!(!font.glyph(b'o').drawn());
        assert!(font.glyph(b'O').drawn());
        // Shaping, width, bitmap lookup, and placed codes fold to the uppercase glyphs.
        assert_eq!(font.glyph_of('o'), *font.glyph(b'O'));
        assert_eq!(font.width("Sample Speaker"), font.width("SAMPLE SPEAKER"));
        let line = &font.lines("Sample Speaker", None)[0];
        let drawn_codes: Vec<u8> = line.glyphs.iter().map(|g| g.code).collect();
        assert_eq!(drawn_codes, b"SAMPLESPEAKER");
        assert_eq!(line.text_spaced(&font), "Sample Speaker");
        assert!(line.glyphs.iter().all(|g| font.bitmap_glyph(g).drawn()));
        // Uppercase ink bounds apply to trailing folded lowercase letters too.
        let last = line.glyphs.last().unwrap();
        let r_glyph = font.glyph(b'R');
        assert_eq!(font.ink(line).map(|(_, end)| end), Some(last.x + r_glyph.before + r_glyph.width));
    }

    #[test]
    fn caps_only_bitmap_folding_agrees_with_bitmap_glyph_for_non_ascii() {
        assert_eq!(fnv_util::text::code_page(), fnv_util::text::CodePage::Windows1252);
        let mut bytes = file();
        for code in b'a'..=b'z' {
            let at = HEADER + NAME_ROOM + usize::from(code) * GLYPH;
            for k in 0..14 {
                let v = if k == 12 { 2.0f32 } else { 0.0f32 };
                bytes[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        // Populate Windows-1252 uppercase `'É'` (0xC9) while leaving lowercase `'é'` (0xE9) empty.
        let cap_at = HEADER + NAME_ROOM + 0xC9usize * GLYPH;
        for (k, v) in [(9, 12.0f32), (10, 26.0), (12, 2.0), (13, 24.0)] {
            bytes[cap_at + 4 * k..cap_at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut font = Font::parse(&bytes).unwrap();
        // Add an extended uppercase `'Č'` (not in Windows-1252) only in `extra`.
        font.extra.insert('Č', Glyph { width: 15.0, height: 26.0, ascent: 24.0, ..Glyph::default() });

        // Code-page accented `'é'` folds to `0xC9` cleanly across glyph_of and bitmap_glyph.
        let line_latin1 = &font.lines("é", None)[0];
        assert_eq!(line_latin1.glyphs[0].code, 0xC9);
        assert_eq!(font.glyph_of('é'), *font.glyph(0xC9));
        assert_eq!(font.bitmap_glyph(&line_latin1.glyphs[0]), font.glyph_of('é'));

        // Unrepresentable extended `'č'` -> `'Č'` in `extra` is NOT folded into `glyph_of`
        // or `Placed.code`, so shaping and bitmap placement both use `?`.
        let line_ext = &font.lines("č", None)[0];
        assert_eq!(line_ext.glyphs[0].code, b'?');
        assert_eq!(font.glyph_of('č'), *font.glyph(b'?'));
        assert_eq!(font.bitmap_glyph(&line_ext.glyphs[0]), font.glyph_of('č'));
    }
}
