# Fallback glyph contrast for subtitles and quest notices

[design] [NVForever issue #8500, contributor discussion](https://github.com/LootJunkieAzza/NVForever/issues/8500#issuecomment-7795523433): fallback glyphs need additional contrast over a bright world view. The contributor proposed deriving one padded soft halo mask per rasterized fallback glyph, recoloured black and drawn under the glyph. This is a rendering choice in NVForever, not a claim about the original engine.

## Proposed NVForever behavior [design]

- Apply the effect to fallback glyph images in the spoken line, HUD subtitle line, and quest notifications (not location discoveries), whether those lines are drawn by the native or the tile renderer. Leave the speaker name, dialogue choices, Pip-Boy and terminal text alone. Quest notices intentionally shown over those menus by the existing tweak keep the old appearance.
- Derive a symmetric halo from the existing runtime coverage mask, and cache it separately by the same character and raster size. Give it its own padding; do not change the glyph rectangle, advance, baseline, line breaks, or primary text. Keep a one-texel dilated core and a quieter shoulder one texel farther out; blur both over two texels at the same density as the ink.
- The halo uses the ink's current opacity and disappears on dark text, using NVForever's existing dark-ink test. It belongs to the same line and disappears with it; it must not remain on screen during a fade or after a redraw.
- No game content, new settings, or changes to the menu files are required.
