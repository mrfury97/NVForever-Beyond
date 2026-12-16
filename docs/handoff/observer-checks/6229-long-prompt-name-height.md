# How tall is the prompt's name when a long name wraps, and where does a loot overlay's weight row stand under it?

Priority: P3
Needs: the window in front (HUD prompts); Doc Mitchell's house (GSDocMitchellHouse) or any
container with a long name; xNVSE and JIP LN for the reads; a second run with the
Just Loot Menu prefab (UIO) loaded, screenshots of both
Spec: #6229, [hud.md](../../spec-notes/hud.md) §14.6, [menu-xml.md](../../spec-notes/menu-xml.md) §3.1.2

Ours since #6229: the prompt's name tile (`HUDMainMenu/Info/*:7`, the third centred copy)
gets the name's measured height at the tile's own `font` and `wrapwidth`, the font's tallest
glyph and a line pitch for each line after the first (42 one line, 80 two lines of font 7)
[observed for text tiles in general: menu-xml.md §3.1.2; hypothesis: that the name tile
wraps at its `wrapwidth` and the code writes that height]. Until #6229 every name without
a line break was written 42 high, so a name the tile wrapped kept a one-line height and what
stands under it by that height met its second line.

Aim at the Sunset Sarsaparilla Crate (0x001062A9, in Doc Mitchell's house), full and
empty, and at a short-named container. Read `Info/*:7`'s `string`, `wrapwidth`, `width`,
`height`, `y` and `font`, `Subtitles`' `y`, and `Info/*:5` (`[EMPTY]`) `y` and `height`;
take a screenshot each time. Then load the Just Loot Menu prefab and read, on the same
crate, its caption's and weight label's `x`, `y`, `width` and `height` (and their panel's
`clips` and `clipwindow`), with a screenshot: do the caption and the label overlap in the
original, and how far apart do their `y` stand?

Report the reads and the screenshots; whether the name wrapped and whether 80 was written
settles the hypothesis above, and the overlay's reads say whether its rows' places in
NVForever (the caption's measured height under a clipping panel) match the original's.
