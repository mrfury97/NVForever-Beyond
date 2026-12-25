# Where does a `.fnt` of two textures keep its second name, and how does a glyph say which texture it is on?

Priority: P3
Needs: the font file from an install that has one (the Polish install of #8450 logged
`glow_monofonto_medium.fnt` with 2 textures), its textures beside it, and a person who can
read it with `fnvtool`; no game run, no save
Spec: #8612, [fonts.md](../../spec-notes/fonts.md) §2 and §2.4

What NVForever does now [hypothesis, §2.4]: it takes the file's size to choose between two
layouts (each texture an integer and a 284-byte name, 288 bytes a texture, or the integer
once and the names one after another, 284 bytes each: 14 920 or 14 916 bytes for two
textures), reads the texture a glyph is on from its number 0 (zero in every glyph of the
nine English one-texture files), stacks the textures in one picture and draws each glyph
from its own. A file of any other size is refused and drawn in the stand-in font, the log
naming the sizes it expected.

Look at the file and report, with the evidence tag `[observed]`:

- its size in bytes and bytes 0 to 11 as numbers (a float, then two integers);
- where each texture name stands (byte offset) and what it says, and the bytes between the
  two names;
- for a handful of glyphs (a Latin letter, and a Polish letter such as `ł` 0xB3 or `ą` 0xB9
  in Windows-1250), the 4 bytes of number 0 as hex, and whether the letter's rectangle
  (numbers 1 to 8) cut out of the first or the second texture shows that letter;
- the size and format of each texture file (`.dds`, `.tex` or both).

Where the install's log says (0.10.x or later), also report whether NVForever loaded the
font or the warning it gave instead (`interface: …glow_monofonto_medium.fnt: …`).
