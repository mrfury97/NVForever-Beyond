# Spec note: the interface's fonts (`.fnt`)

Tags as in `nif.md`: `[documented]` cites a page or file, `[observed]` says what was
looked at, `[hypothesis]` is a reading that nothing has confirmed yet. Implementation:
`crates/fnv-font`.

## 1. Sources

- **The nine font files** of the base archive `Fallout - Textures2.bsa`
  (`textures\fonts\*.fnt`) and their textures (`textures\fonts\*_0_lod_a.dds`), read
  with `fnvtool bsa extract` and looked at as numbers and as pictures. Nothing of them
  is shipped.
- **`Fallout_default.ini`** in the game folder: the lines `sFontFile_1` to
  `sFontFile_9` name the font file of each font number.
- **The owner's screenshot** of a message box in the original game (2026-10-11, kept
  privately), against which lines set with these numbers were measured
  (`message-menu.md` §3).
- No description of the format was used. Every field meaning below is a reading of the
  numbers, checked as said.

## 2. The file

Every one of the nine files is 14 632 bytes [observed]. Numbers are little-endian.

| Bytes | What | Tag |
|---|---|---|
| 0 to 3 | a float: 31 for `monofonto_large`, 34 for `glow_monofonto_vl_dialogs`, 25 to 52 in the others. The height of one line of text: a one-line button's row in the screenshot is this and the interface file's 20 | [hypothesis, one font checked] |
| 4 to 7 | an integer, 1 in all nine. The number of textures | [hypothesis] |
| 8 to 11 | an integer, 1 in all nine | unknown |
| 12 to 295 | the texture's name, ended by a zero byte, the rest zero: the texture file's name without folder and extension (`Monofonto_Large_0_Lod_A` for `textures\fonts\monofonto_large_0_lod_a.dds`) | [observed] |
| 296 to the end | 256 glyphs of 56 bytes, one per character code | [observed: 256 x 56 is what is left] |

A file whose second number is more than 1 is read as §2.4 says; the parser refuses a size
that fits neither of its layouts.

A glyph is 14 floats [observed]:

| Number | What | Tag |
|---|---|---|
| 0 | zero in every glyph of all nine fonts. Read as the texture the picture is on (§2.4) | [hypothesis] |
| 1 to 8 | four corners of the glyph's picture on the texture, each a pair from 0 to 1 across and down: top left, top right, bottom left, bottom right | [observed: cutting these rectangles out of the texture gives the letters] |
| 9, 10 | the picture's width and height; equal to the rectangle's size in texels | [observed] |
| 11 | room before the picture. Zero in eight fonts; 0 to 3 in `fixedsys_comp_uniform_width` | [hypothesis, not checked on a picture] |
| 12 | room after the picture. The space has no picture and only this number (7 in `monofonto_large`). In the fonts whose letters have a glow around them it is negative (-3 in `glow_monofonto_vl_dialogs`), so the glows of neighbours overlap | [observed, §3] |
| 13 | how far the picture's top is above the line the letters stand on: 24 for a capital, 17 for a small letter without ascender in `monofonto_large`, where "g" is 25 high and so reaches 8 under the line | [observed: letters set by it stand on one line] |

The codes are those of the game's text, Windows-1252 [hypothesis: the letters at the
codes of plain English text are right; the accented ones were not checked]. About 113
codes have no picture in each font.

### 2.1 Localized installs: the code page (#1439)

Most of this section was written before any localized install was looked at; what one
Russian install showed is in "Seen in a Russian install" below.

- **What is assumed.** A localized release keeps the 256-glyph file of §2 and changes
  two things: the code page of the 8-bit text in its plugins (and its menu files, credits
  and terminal word list), and the glyphs its font files and textures carry at those codes
  (Windows-1251 for Russian, Windows-1250 for Polish and Czech). So a Cyrillic letter
  is drawn with the glyph at its 1251 code [hypothesis: no localized `.fnt`, texture
  or plugin looked at].
- **What NVForever does.** The game's encoded text (plugin strings, script strings,
  archive and model names, settings, menu files that are not UTF-8, credits, the
  terminal word list) is read in one code page per run, and a character is set with the
  glyph at its single-byte code (`fnv_util::text`, `fnv_font::code_of`). Typed
  text (console, character name, settings search) takes only characters with a
  single-byte glyph code. With 936 those slots cover ASCII. UTF-8 uses the existing
  Windows-1252 bitmap slots for the original fonts [design]. Archive
  and model names use the same code page as the plugins, so a path in a plugin still
  finds its file [hypothesis: that a localized install's file names use the plugins'
  code page; every vanilla English name is ASCII, the same in all supported code pages].
- **How it is chosen.** `NVF_CODE_PAGE`, else `[Text] CodePage=` in NVForever's own
  `NVForever.ini` (1252, 1251, 1250, 936 or UTF-8), else read from the plugins' text, else
  Windows-1252 (the English install's, the release this engine targets) [hypothesis].
  No setting of the install names it: a Russian install's `Fallout_default.ini` says
  `sLanguage=ENGLISH` [observed: the owner's Russian install, 2026-11-08]. So the text
  of the plugins loaded is sampled (their names and dialogue lines, `FULL` and `NAM1`,
  `fnv_esm::text_guess`, #1443): a plugin whose letters are mostly bytes 0xC0 to 0xFF
  is Cyrillic in Windows-1251, where those bytes are the Cyrillic letters [documented:
  WHATWG windows-1251 index], and Western European text has only its few accented
  letters there; 1251 is chosen when such plugins hold more of those bytes than the
  others [design; hypothesis: one Russian install looked at]. The UTF-8 check below
  runs first, followed by the simplified Chinese check when its plugins hold most
  of the sampled non-ASCII text [design]. Windows-1250 (#8450) is chosen after these
  when plugins holding most of the sampled non-ASCII bytes are Polish by their marks: a
  byte right after a letter that 1250 reads as a letter and 1252 as a symbol (ł ą ż Ł Ą Ż
  are ³ ¹ ¿ £ ¥ ¯ there) or as æ Ÿ Æ (ć ź Ć), at least a quarter of the plugin's
  non-ASCII bytes and 30 or more [documented: WHATWG windows-1250/1252 indexes; design;
  hypothesis: the strings of one Polish player report, no Polish plugin looked at].
  Czech and Hungarian text has too few such bytes; their page comes from Steam's
  language (`fnv_util::words::for_steam_language`) or the setting. The start's log says when the
  plugins chose it. The game's language plugins (`<master>_lang.esp`) are turned on in
  NVForever's plugin list when it first lists them (`fnv_install::plugins`).
  NVForever's own words (`lang/`) follow: a run whose code page is Windows-1251 starts
  in Russian when `lang/ru.toml` is there and NVForever.ini keeps no `language=`
  (`fnv_util::words::follow_code_page`, #1948) [design; hypothesis: 1251 means
  Russian, the one Cyrillic release; 1250, 1252 and 936 name no language].
- **Each Windows-125x code page maps all 256 bytes** to a character (the WHATWG tables in
  `encoding_rs`; an undefined slot becomes the C1 control of the same value), so text read
  and written again keeps its bytes [documented: WHATWG Encoding Standard, the
  windows-1250/1251/1252 indexes].

**Simplified Chinese.** Microsoft assigns 936 to its simplified Chinese code page and
54936 to GB18030 [documented: [Microsoft code page identifiers](https://learn.microsoft.com/en-us/windows/win32/intl/code-page-identifiers)].
Some Simplified Chinese translation plugins use GBK for their text [hypothesis].
NVForever accepts `936`, `gbk` and `gb18030` for one setting. It uses the GB18030
codec for ASCII, GBK double-byte characters and GB18030 four-byte characters. Invalid
sequences decode with a replacement character [design].
The GBK and GB18030 decoders share the same rules
[documented: [WHATWG Encoding Standard §10](https://encoding.spec.whatwg.org/#legacy-multi-byte-chinese-(simplified)-encodings)].

For automatic selection, a plugin needs at least 50 valid double-byte pairs and at
least 90% of its non-ASCII sample bytes must be in fields that decode without errors.
At least half of its decoded double-byte characters must be Han, and at least one in
five pairs must contain a byte that Windows-1251 uses for a Cyrillic letter outside
the Russian alphabet. Ordinary Russian text can otherwise be valid GBK and even
decode to Han. Those bytes are identified using the
[WHATWG Windows-1251 index](https://encoding.spec.whatwg.org/index-windows-1251.txt)
[documented]. These thresholds are an engine heuristic [design; hypothesis: checked
with authored Chinese and Russian samples]. Set `CodePage=936` if the sample is
short, ambiguous, or mostly four-byte characters. Also set it for plugins with GBK
or GB18030 master filenames containing non-ASCII characters. The loader reads master
names from plugin headers before it can guess the code page [design].

**UTF-8.** Microsoft assigns 65001 to UTF-8 [documented: [code-page
identifiers](https://learn.microsoft.com/en-us/windows/win32/intl/code-page-identifiers)].
[design] Select UTF-8 explicitly with `65001` or `utf-8`, or let the existing
plugin sampler choose it when no environment/INI override is set. UTF-8 is checked
before the legacy guesses. A plugin needs at least 50 three/four-byte Unicode
characters spread over at least three complete `FULL`/`NAM1` fields. At least 90%
of its sampled non-ASCII bytes must belong to fields that are strictly valid UTF-8.
Valid non-ASCII bytes of those qualifying plugins must outweigh all remaining
sampled non-ASCII bytes in the load order; a tie does not select UTF-8.

[design] ASCII alone is not evidence, and two-byte-only text is left to the legacy
checks: GBK text can also be valid two-byte UTF-8. The sampler keeps its existing
64 KiB per-plugin budget and skips a partial final field for UTF-8 evidence, rather
than interpreting a cut through a code point as malformed text. It does not join
fields or treat invalid sequences as detection evidence. These thresholds are an
engine heuristic checked with authored samples, not a guarantee for every encoding
mixture. Short, ambiguous, mostly compressed, or two-byte-only UTF-8 text still
needs an explicit override. Use one also for non-ASCII master filenames, which
are decoded before sampling the plugins.

[design] After UTF-8 is selected, the game text reader decodes the
valid UTF-8 portions of a string as Unicode and any invalid bytes as Windows-1252.
This lets legacy text in the same load order display without a second setting.
A legacy byte sequence that is also valid UTF-8 is ambiguous and reads as UTF-8.
Strict decoding rejects malformed UTF-8. New text writes as UTF-8, record sizes
and length prefixes count bytes, and unmodified raw plugin bytes stay intact.
This is a decoding policy after selection, not per-plugin encoding
detection. Re-encoding a legacy field in this mode changes its bytes to UTF-8;
it does not guarantee a byte-for-byte round trip for legacy text [design].
UTF-8 selects no UI language automatically and does not enable a CJK font in
this change. Font rendering is a separate concern [design].

**Seen in a Russian install** [observed: the owner's Russian install, 2026-11-08, read
with `fnvtool` and looked at as pictures; one install, not a Steam download]:

- `FalloutNV.esm` and the add-ons' masters carry the English text; the Russian text is in
  one more plugin per master, `<master>_lang.esp` (master: that `.esm` alone), whose
  records replace the masters' names and lines. Its strings read as Russian in
  Windows-1251 and as accented Latin letters in Windows-1252.
- Its fonts are loose files in `Data\Textures\fonts`, under the English files' names
  (`Fallout_default.ini` names the English files). Each `.fnt` is 14 632 bytes and
  differs from the English one; its texture name is the English one.
- Next to each font's `.dds` is a `.tex` of the same name (§2.2). The `.dds` is
  byte-identical to the English archive's: Latin and Western European letters only. The
  `.tex` holds Cyrillic letters, and they are where the `.fnt` glyph table says. So the
  letters to draw are in the `.tex`.

Still to check: whether file names in its archives use high bytes; which setting names
the language.

The texture of `monofonto_large` is 256 x 256, 16 bits a texel with 4 of them alpha
[observed]; the letters are in the alpha, the colour is a light grey.

All eight font textures of `Fallout - Textures2.bsa` are A4R4G4B4 with one level, no
smaller ones: 256 x 256 for `monofonto_large`, `glow_monofonto_medium` and
`fixedsys_comp_uniform_width`, 512 x 512 for the other five [observed: `fnvtool dds
list`, 2026-11-05]. NVForever draws a font from its texture's largest level only, so a
texture that brings smaller levels (a localized or modded one) cannot blend a glyph with
its neighbours [design, #1439].

**Which files.** Font n is read from the file `sFontFile_n` of `[Fonts]` names in the
install's `Fallout_default.ini` (in the game's folder; the per-user copy in `My
Games\FalloutNV` is never read, install-layout.md), else from the English install's
file for n [documented: Fallout_default.ini `[Fonts]`; hypothesis: a localized install
names its own files there, not checked]. The start's log names each font read from a
file of its own.

**Without the font.** When a font file or its texture cannot be read, the text is drawn
with Bevy's font, its characters read back from their codes in the run's code page
(`fnv_font::Line::text`), not as Latin-1 [design, #1439].

### 2.2 The `.tex` picture

Every font of `Fallout - Textures2.bsa` has a `textures\fonts\<texture name>.tex` beside
its `.dds` (font 9 has only the `.tex`) [observed: archive listing, 2026-11-08].

| Bytes | What | Tag |
|---|---|---|
| 0 to 3 | an integer, the width: 512 in the files read | [observed] |
| 4 to 7 | an integer, the height: 512 | [observed] |
| 8 to the end | width x height texels of 4 bytes, rows from the top: the colour in bytes 0 to 2 (equal to each other in every texel read, so their order is not known) and the alpha in byte 3 | [observed] |

How it was checked: the English `glow_monofonto_large` and `glow_futura_caps_large`
`.tex` against their A4R4G4B4 `.dds`. Every texel's four values, rounded to 4 bits, are
within one step of the `.dds` texel at the same place, with bytes 0 to 2 against red,
green and blue and byte 3 against alpha. So in an English install the two are the same
picture, the `.tex` with 8 bits a channel. The files are 1 048 584 bytes, 8 more than
512 x 512 x 4.

**What NVForever draws** [design, #1439]: a font's `.tex` first (with or without a
sibling `.dds`), else the `.dds` (`interface::font_tex`). This draws a Russian
install's letters (§2.1), lets modded `.fnt` + `.tex` fonts without a `.dds` load, and
an English install's fonts change only in getting 8 bits of alpha instead of 4. Which
file the original reads is not known [hypothesis: the `.tex`, since a localized release
changed only it and modded font packs ship `.tex` alone]. Font 9 (`NVFont_Test`,
`FONT_FILES[8]`) is kept unloaded as the stand-in inside the shared `interface::face`
loader (covering `tiles::draw::FontKit`, `credits::start`, `loading_look::fit_tip`, and
all other face callers), matching the original game's unloaded font 9 (§3.1;
`nvse_sup6::LOADED_FONTS = 8`, `GetFontFile 9` returning `""`). A `.tex` that does not
parse (wrong size for its header) is skipped with a warning, and the `.dds` is drawn when
present.

### 2.3 Missing CJK characters

[documented] Swash reads OpenType fonts and collections and renders outline glyphs
as masks ([Swash scaling documentation](https://docs.rs/swash/0.2.10/swash/scale/)).
[documented] Microsoft lists Microsoft YaHei (`msyh.ttc`), SimHei (`simhei.ttf`) and
SimSun (`simsun.ttc`) among its [Windows fonts](https://learn.microsoft.com/en-us/typography/fonts/windows_11_font_list).
Apple lists PingFang and Hiragino in its [macOS font list](https://support.apple.com/en-us/127491).

[design] NVForever enables CJK fallback and wrapping when the game's text uses
code page 936 or UTF-8, the current interface language is `ko` or `zh`, or `[Interface] CjkFontPath`
in `NVForever.ini` names a font. Otherwise the interface uses its original fonts
and wrapping. The Original menu font can use this fallback when the language name
contains CJK characters. Sharp remains the fallback for names with letters outside
both the raster code page and the active CJK fallback.

`CjkFontPath` can name a TrueType or OpenType font or collection. A relative path
is resolved next to the INI. When fallback is enabled without that setting,
NVForever tries the Windows fonts above (and Malgun Gothic) on Windows, Noto Sans
CJK or WenQuanYi on Linux, and PingFang or Hiragino on macOS. The first missing CJK character queues a read and
parse on the engine's read pool. Layout and drawing use `?` while waiting and
when no font provides the character. When the font is ready, visible text is measured
and redrawn. The same cached glyph supplies the advance and image on the primary
face's baseline, preserving line spacing.

[design] Text drawn by Bevy rather than laid out from a font table can take the same
fallback (`FallbackText`; the report form does, #9748): the sharp font first, then the
fonts read so far, the next file queued when a CJK letter has none. Its own missing-letter
mark shows while waiting. Of a collection, the face preferred is the raster fallback's.

[design] The same outline fallback can supply U+2605 BLACK STAR and U+2606 WHITE
STAR when the original font has no slot for these item-name symbols.

### 2.4 Fonts of more than one texture (#8612)

[observed: one player's log, 0.10.0 log audit, the Polish install of #8450] An install's
`glow_monofonto_medium.fnt` gives 2 as its second number (bytes 4 to 7). Its numbers and
textures were not seen: what follows is read from the nine one-texture files alone, and
observer check 8612-two-texture-font asks for the real file.

- **Where the further names stand** [hypothesis, two readings]. In the one-texture
  files, the integer at bytes 8 to 11 (1) and the name's 284 bytes are 288 bytes. Either
  every texture is such a pair (*records*: name n at 12 + 288 n, the glyphs at 8 + 288 x
  the count), or the integer is there once and the names follow one another (*names*:
  name n at 12 + 284 n, the glyphs at 12 + 284 x the count). With 256 glyphs of 56 bytes
  after them, the two give file sizes that differ for every count from 2 to 16 (14 920
  and 14 916 bytes for two textures), so NVForever takes the one the file's size fits and
  refuses a size that fits neither, naming both [design]. Counts above 16 are refused
  [design: a bound, no file seen has more than 2].
- **Which texture a glyph is on** [hypothesis]: its number 0, zero in every glyph of the
  nine one-texture files, as the texture's place in the list. Whether a file writes it
  as a float or an integer is not known; a whole float below the count is read first,
  then an integer below the count [design]. A glyph with a picture and any other value
  makes the file refused (its code and value in the log); a glyph without one is put on
  the first texture. If the real file keeps the number 0 at zero, every glyph reads as on
  the first texture and the further textures are read but unused. A one-texture file's
  number 0 is not read at all: every glyph is on its one texture, whatever the number
  holds, so a modded or tool-made file with another value there is drawn as before [design].
- **The `_0_lod_a` names** [hypothesis]: the `0` may be the texture's place, so a second
  texture would be `<name>_1_lod_a`. NVForever does not rely on it: each texture is looked
  up by the name the file gives it.
- **How NVForever draws one** [design, `fnv_font::Paged`, `nvf_play::interface::
  font_picture`]: each texture is read as a one-texture font's is (its `.tex` first,
  else its `.dds`'s largest level, §2.2), the pictures are stacked top to bottom in one,
  each at the left, and every glyph's corners are moved onto its own texture's place in
  the stack. The text drawers keep one picture a font. When a texture cannot be read the
  font is drawn with the stand-in, and the log names the texture. A one-texture font is
  read and drawn as before.

## 3. Setting text

- A character takes its room before, its width and its room after; the next starts
  there [observed: the screenshot's widest line, "under some suitcases in the trunk of
  his car during", is 620 units by this sum, which is exactly the interface file's wrap
  width for that text, and its measured width agrees with the box's to 1%; the three
  lines above it agree as well].
- A line is broken between words, before the word that would end beyond the wrap width;
  a line exactly as wide as the wrap width is not broken [observed: the same line].
  The space at the break is not set [design]. What the game does with a word wider
  than the wrap width is not known; NVForever leaves it whole on its own line.
- [design] With CJK fallback enabled (§2.3), NVForever also wraps at character
  boundaries in unspaced CJK text. It keeps opening punctuation with the following
  character and closing punctuation with the preceding character. Spaces and line breaks retain
  their existing behavior. Conjoining Hangul jamo stay together when wrapping.
  [Unicode Standard Annex #14, LB26](https://www.unicode.org/reports/tr14/#LB26) [documented]
- [design] Adjacent Hangul and digits or brackets get a small extra gap in the shared
  layout. It is included in measurement and wrapping and disappears at a line break.
  An authored space already separates the pair.
- How far apart the lines are, and where a text's first line stands under its top, is
  with the menu that was measured (`message-menu.md` §3). The interface files' text
  tiles: menu-xml.md §3.1.2, hud.md §14.10 (a line per font, #979).
- [observed: hud_textbase capture 2026-10-31] A one-line text tile's `height`, read in
  the original, is its font's tallest glyph picture: 36 for font 1, 42 for font 7, 64 for
  font 8, the largest number 10 of their files (menu-xml.md §3.1.2); every font, and
  more lines: §3.1.
- [observed: the textures of fonts 1, 7 and 8, 2026-10-31, decoded and measured row by
  row in alpha] Where the ink of a capital or a digit stands against the line (a
  picture set with its top number 13 over it): font 7 (`baked-in_monofonto_large`, a
  capital 30 over, 36 high) from 29 over to 5 under at alpha 16, 25 over to 1 under at
  128, 23 over to 1 over at 192; font 8 (`glow_futura_caps_large`, a capital 47 over,
  58 high) 44 over to 8 under at 16, 39 over to 3 under at 128, 37 over to 1 under at
  240; font 1 (`glow_monofonto_large`, a capital 25 over, 30 high) 24 over to 4 under
  at 16, 22 over to 2 under at 128, 21 over to 1 under at 192. The glow fades as far
  under the letters as over them, so the middle of the ink is the same at every alpha:
  12 over the line in font 7, 18 in font 8 (17.5 for its digits), 10 in font 1.
- For comparison [observed: the files]: the size less the deepest glyph's reach under
  the line (number 10 less number 13) is 21, 24 and 37 for fonts 1, 7 and 8 (31 - 10,
  36 - 12, 52 - 15); the tallest reach over it 29, 34, 50.

### 3.1 Every font's line, pitch and height (hud_menus capture, 2026-10-31)

[observed: hud_menus capture 2026-10-31, private and not shipped: text tiles of fonts 1-9
injected into `HUDMainMenu`, one line and two (a line break in the string), some wrapped
to three; their `width` and `height` read back through xNVSE/JIP at 1280x720, 1920x1080
and 1280x1024 (the same at all three); the ink of four capitals measured on the shots as
for fonts 1, 7 and 8 above (the ink's middle against the glyph pictures' middle on the
texture, texture middles decoded from each font's `.dds`)]

| font | file size (number 0) | tallest glyph = one-line `height` | two-line `height` | pitch | line under the top, measured | on NVForever's convention | `text_base` | `line_pitch` |
|---|---|---|---|---|---|---|---|---|
| 1 | 31 | 36 | 67 | 31 | 20.3 | 19.8 | 20 | 31 |
| 2 | 31 | 32 | 67 | 35 | 16.5 | 16.0 | 16 | 35 |
| 3 | 26 | 31 | 63 | 32 | 16.5 | 16.0 | 16 | 32 |
| 4 | 36 | 37 | 73 (three lines 109) | 36 | 16.5 | 16.0 | 16 | 36 |
| 5 | 25 | 28 | 53 | 25 | 16.5 | 16.0 | 16 | 25 |
| 6 | 34 | 38 | 76 | 38 | 22.4 | 21.9 | 22 | 38 |
| 7 | 36 | 42 | 80 (three lines 118) | 38 | 24.5 | 24 (anchor) | 24 | 38 |
| 8 | 52 | 64 | 116 (three lines 168) | 52 | 30.5 | 30.0 | 30 | 52 |
| 9 | - | no `width`, no `height` | - | - | nothing drawn | - | 24 [design] | file size [hypothesis] |

- [observed] A text tile's `height` is its font's tallest glyph picture plus one pitch
  for each line after the first, in all eight drawn fonts at one to three lines. The
  pitch is a whole number per font, and the ink's line-to-line distance agrees with it
  (within one pixel row). For fonts 2, 3, 6 and 7 it is not the file's size (+4, +6, +4,
  +2); no number of the files gives all eight (the size, the tallest glyph, the deepest
  reach over plus under the line fit two fonts at most); where it comes from is not
  known.
- [observed] Fonts 2-5 stand their first line about 16.5 under the tile's top, font 6
  22.4; in a real message box the font-2 message text and its button's label agree
  (16.1-16.7). Precision ±0.7 unit at 1280x720 (a pixel row is 1.33 units), ±0.5 at
  1280x1024.
- [design: NVForever's convention] `tiles::draw::text_base` anchors font 7 at 24 (the
  earlier captures, menu-xml.md §3.1.2; this capture reads it 24.5, hud_textbase 24.9)
  and stands every other font as far from it as this capture shows, rounded to the
  nearest half unit. Font 8 was 29.5 from hud_textbase (5.6 under its font 7); this
  capture measures it 6.0 under its font 7. Both read font 8 itself at 30.5, so the two
  differ in font 7 only; their mean distance, 5.8, is nearer 30, and 30 keeps every font
  on one capture's font-7 reading.
- [design] `tiles::draw::line_pitch` is the pitch above for fonts 1-8 and the file's
  size for any other font; `tiles::draw::measure` gives a text the observed `height`
  (`tallest_glyph`; the file's size for a font without pictures, the stand-in).
  NVForever reads the default font files (§4), so the numbers go by font number; when
  it reads the player's INI fonts, a replaced file's pitch is not known [hypothesis: its
  size].
- [observed: the archives] Font 9 (`NVFont_Test`) has its `.fnt` and a `.tex` but no
  `.dds`; in the original its tiles get no `width` or `height` and draw nothing.
  NVForever draws a font-9 text in Bevy's stand-in font (`interface::face` keeps font 9
  unloaded), on font 7's line, and a font-9 tile among the texts whose widths the tile HUD
  writes stops those writes (`FontKit::game_fonts`) [design: not yet the original's
  nothing].
- Not determined: an empty string's measure. The message box's empty title read 14 x 38
  in font 6, one space wide and one line high; NVForever's `measure` gives 0 wide and
  one line high.

### 3.2 Drawing the glyph pictures

- [observed: issue #1221, original and NVForever message-box captures at 1280x720,
  2026-10-31] In the original, the x-height letters in "NVF box without buttons"
  share their top and bottom ink rows. In NVForever, even the two occurrences of
  `u` differ: one is 12 rows high and the other 10. This is a drawing error after
  the font's measurements have been read, not a different ascent for each occurrence.
- [documented: Bevy 0.20.1, `bevy_ui_render/src/lib.rs`, `NodeImageMode::Auto`
  extraction; `bevy_ui/src/layout/mod.rs`, `ui_layout_system`] The default image
  mode fits a texture rectangle inside its node while preserving its aspect ratio.
  Layout rounding can give equal glyphs at different x positions different box
  widths; the fit then changes both their width and height. `Stretch` fills the
  specified box, and `LayoutConfig { use_rounding: false }` retains its fractional
  dimensions and position.
- [observed: issue #1221 temporary Bevy probe, 2026-10-31] The raw font-2 file and
  texture, at 1280×720, were drawn at physical x 532 with a rounded shared baseline
  plus each of 0, 0.125, 0.25, 0.375, 0.5, 0.625 and 0.75 pixels. Ink rows at red > 80
  and green > 30 were: at 0, capitals 17, x-height letters 12 and 11, `t` 14; at
  0.125, capitals 17, all x-height letters 11, `t` 14; at 0.25, capitals 16, all
  x-height letters 11, `t` 14; and at 0.375 through 0.75, capitals 17, all x-height
  letters 12, `t` 15. The 0.25 result is the original capture's row count.
- [design: #1221] Snap one zero-sized line anchor to physical pixels, then draw
  its glyphs without layout rounding, at their fractional horizontal positions and
  their file ascent above the anchor. Give the rounded anchor a fixed quarter-pixel
  sampling phase. The game uses a 1:1 logical-to-physical pixel scale [documented:
  `engine/nvforever/src/main.rs`, `WindowResolution::with_scale_factor_override(1.0)`],
  so the offset is expressed in Bevy's `Px`. Stretch each texture rectangle into its
  measured box. This retains a common baseline, including after resizing, without
  changing the per-font baseline offsets measured in #979. The terminal's coloured
  characters and the character creator's scaled text use the same rule. Stand-in
  text without a game font texture keeps its existing Bevy text path.
- [design, #2247: `engine/nvf-play/src/interface.rs::set_marked`,
  `main_menu.rs::show_entries`] A line's coloured bitmap glyphs are children of its
  baseline anchor; fallback text also sits inside a positioning node. Post-spawn
  recolouring must reach those descendants, or query a marker placed on the ink
  by `set_marked`, rather than recolouring only the label container's direct
  children. The main menu traverses every entry's descendants: Continue and Load
  Game use the existing `start_menu::color(Shade::Dim)` with zero saves and
  `Shade::Bright` with saves; all other entries stay Bright. Its headless tests
  exercise both bitmap and fallback paths through zero, one and zero saves.
  Smoke `main-menu-disabled-glyphs` checks nonempty glyph counts and assigned
  RGBA colours logged by `show_entries`, alongside the zero-save menu-open log.

## 4. Font numbers

[documented: `Fallout_default.ini`] 1 `Glow_Monofonto_Large`, 2 `Monofonto_Large`,
3 `Glow_Monofonto_Medium`, 4 `Monofonto_VeryLarge02_Dialogs2`,
5 `Fixedsys_Comp_uniform_width`, 6 `Glow_Monofonto_VL_dialogs`,
7 `Baked-in_Monofonto_Large`, 8 `Glow_Futura_Caps_Large`, 9 `NVFont_Test`.
NVForever uses these defaults; it does not read the player's own INI for them yet.

### 4.1 Extended font slots (`xfonts`) and out-of-range XML font IDs

- **Extender format and public documentation** [documented: **JIP LN NVSE Plugin**
  by jazzisparis (`https://www.nexusmods.com/newvegas/mods/58277`, introduced in version
  `50.80`, current `57.30`), official Nexus Mods article *"Installing extra UI fonts
  using JIP LN NVSE"* (under Nexus mod `#58277`) and GECK Wiki `SetFontFile`
  (`https://geckwiki.com/index.php?title=SetFontFile`, already cited in
  `docs/spec-notes/jip-ui-9.md`); no third-party DLL or source code was consulted]:
  - Verbatim excerpts from JIP LN NVSE's *"Installing extra UI fonts using JIP LN
    NVSE"* article:
    - *"A new feature was added in update 50.80, expanding the total number of font-types
      that can be used in the game's UI, adding 22 extra font-type slots to the existing
      8 (as defined in Fallout.ini)."*
    - *"Method 1 (recommended): Adding a plain text file (`MyModName.txt`) to
      `\data\NVSE\plugins\xfonts`. The fonts are to be listed in the file and formatted
      as follows: `<Font Number>=<Path to FNT file>`"*
    - *"The font number may range from 10 to 31. The file path should be relative to the
      data folder. Multiple fonts may be listed in a single file. When building the XML
      file, these font numbers can be used in the `<font></font>` property."*
  - Later JIP LN versions document `SetFontFile` extra slots up to `89` (`10..=89`,
    `docs/spec-notes/jip-ui-9.md`). Neither the `50.80` article (`10..=31`) nor
    `SetFontFile` (`10..=89`) documents slots `90..=255`; accepting `10..=255` below is
    strictly NVForever's own `[design]` choice, not a documented plugin rule.
- **Observed mod assets** [observed: **MAPMO - Main and Pause Menus Overhaul** by Nehred
  (`https://www.nexusmods.com/newvegas/mods/74365`, Nexus version `6.4` / preset
  `MAPMOVER=611`) public `Data\NVSE\Plugins\xfonts\MAPMO.txt`,
  `textures\fonts\mapmo_hud_caps_font{,2}.{fnt,Tex}`, and
  `menus\prefabs\mapmo\{globals,caps_counter}.xml`; **lStewieAl's Tweaks and Engine
  Fixes** (`https://www.nexusmods.com/newvegas/mods/66347`, version `9.70`) public
  `menus\stew_menu.xml`; **Just Assorted Mods**
  (`https://www.nexusmods.com/newvegas/mods/66666`) and **Vanilla UI Plus** (ModDB
  `vanilla-ui-plus`, also referenced in `docs/spec-notes/mcm.md`) public HUD XML files;
  no third-party DLL or source code was consulted]:
  - `Data\NVSE\Plugins\xfonts\MAPMO.txt` (verbatim contents):
    `21=textures\fonts\mapmo_hud_caps_font.fnt` and
    `22=textures\fonts\mapmo_hud_caps_font2.fnt`. Both `.fnt` files are standard
    14 632-byte `.fnt` files (`line_h = 76.7`, `ntex = 1`) paired with RGBA8 `.Tex`
    atlases without sibling `.dds` files (§2.2).
  - Mod XML files also author `<font>0</font>` (for example MAPMO's initial
    `<font><copy src="globals()" trait="_MAPMOHUDCapsFont"/></font>` before scripts
    assign slot `21` or `22`, and JAM/VUI+ text tiles) and extended IDs such as
    `<font>42</font>` (`menus\stew_menu.xml`) even when no `xfonts` file registers
    that slot.
- **Discovery and slot table** [design — NVForever's own choices beyond what the cited
  JIP LN docs specify]: `interface::load_xfonts` scans `nvse\plugins\xfonts\*.txt`
  through the VFS in case-insensitive sorted path order so loose `Data`, MO2 layered
  profiles, and archives behave identically. `interface::parse_xfonts` ignores blank lines
  and `;`, `#`, `//` comments, accepts extended `u8` slots `10..=255` (NVForever's own
  `[design]` bound covering all publicly documented `10..=31` / `10..=89` slots without
  overriding vanilla INI slots `1..=9` or the unloaded vanilla font `9` rule), and
  normalizes paths to lowercase backslashes (trimming quotes and any leading `\` or
  `data\`). Discovery is active automatically whenever a mod ships
  `NVSE\Plugins\xfonts\*.txt` (not behind an opt-in switch); when no `xfonts\*.txt`
  files are present, the map is empty and unmodded vanilla font loading is unchanged.
- **XML font ID resolution and fallback** [design; hypothesis: exact original-game
  fallback when an extended font ID is unregistered or `0` is not directly captured]:
  `tiles::draw::resolve_font_number` keeps vanilla `1..=9` as written (preserving
  unloaded font `9` as the stand-in), selects `10..=255` when registered in the loaded
  `xfonts` map, and maps `0`, negative/non-finite values, and unregistered extended IDs
  (such as `<font>42</font>` when no `xfonts` entry registers `42`) to font `1` without
  panicking or routing to unloaded font `9`. Both tile rendering/measurement (`FontKit`,
  `pieces_with_fonts`, `whole_pieces`) and `GetStringUIDimensions`
  (`MenuFiles::install_measure` -> `string_measure_with_fonts`) share this resolver.
- **Baseline and line pitch for extended slots** [design]: `tiles::draw::text_base_for`
  retains `text_base(1..=9)` unchanged for vanilla fonts and computes an ascent-based
  baseline (`max(max_ascent_0x20_0x7e, font.size * 0.75)`, matching `interface::line_base`)
  for slots `>= 10` so taller extended fonts (such as MAPMO's 76.7-unit fonts) do not
  clip above their tile top. `line_pitch` uses `font.size` for slots `>= 10`.

### 4.2 Caps-only bitmap fonts (`Glow_Futura_Caps_Large`, font 8)

- [observed: `quest-messages.md §4` for font 8 having no small letters; direct
  inspection of vanilla `Textures\Fonts\Glow_Futura_Caps_Large.fnt`] Font `8`
  (`Glow_Futura_Caps_Large.fnt`) populates ASCII uppercase `A..=Z` (`65..=90`) and
  upper-range uppercase slots above `0xC0`, while leaving ASCII lowercase `a..=z`
  (`97..=122`) at `0 x 0` picture dimensions (`after = 2.0`).
- [observed: MAPMO - Main and Pause Menus Overhaul (Nexus `#74365`, preset `MAPMOVER=621`),
  `Main And Pause Menus Overhaul.ini` (`bFontDialogMenuNPCName=1`), and
  `MAPMOCallbackMenuModeSCRIPT`] Mod setups can switch mixed-case tile `<string>` values
  (such as `DialogMenu`'s `DM_SpeakerNameLabel`) to `<font>8</font>`; reading unpopulated
  `a..=z` slots draws only the uppercase initials.
- [design: `fnv_font::Font::caps_only` / `resolve_display_char`; hypothesis: whether the
  original bitmap font renderer folds mixed-case strings globally on every caps-only `.fnt`
  has not been captured directly] Globally across all bitmap `Font` instances whose
  `A..=Z` glyphs have pictures and none of `a..=z` are drawn (including unmodded vanilla
  UI if lowercase text reaches such a font), `glyph_of`, `width`, and `lines` fold
  unpopulated lowercase characters to their uppercase glyph only when that uppercase
  character maps to a drawn slot in the active code page (`Placed.code` /
  `bitmap_glyph`), while leaving raw `Font::glyphs` untouched so
  `nvf_play::interface::x_height` continues to detect caps-only fonts from `0x61..=0x7A`.
