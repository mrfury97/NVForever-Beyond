# Physical fidelity in the shader overlay

[documented] In a Physical PBR game open **O → Post → Tonemapping**. In
**Physical fidelity**, select a cumulative stage. The overlay uses its live
visual preset. Save shader settings only if the change should persist. The
shipped selection is Off. The setting belongs to ShaderSettings.toml, not
an exported colour LUT or tone-only preset.

| Stage | Control | What to inspect |
|---|---|---|
| 0 | Off | The current visual preset without fidelity changes |
| 1 | Light | Sunlit dust, paint colour, shadows against the sky |
| 2 | + Bounce | Roofed exteriors, wheel contact and light in recesses |
| 3 | + Surfaces | Roughness on paint, oxide, hardware, wood and dry soil |

[documented] For Studio, set section `visual_preset`, key `enabled` to true
and key `fidelity_stage` to an integer from 0 through 3. Use
`daylight_tint` from 0 to 1 for the retained share of the base weather
tint under a high sun. Record the previous values before testing. Restore
both stage and preset enable state at the end. The separate A/B bypass
compares against the default tone preset. The shader settings page reset
restores the default fidelity controls too.

## Implementation

- [documented] `engine/nvforever/src/shader_overlay/config.rs` derives a
  temporary tone preset. Direct daylight and sunrise/sunset gains use
  separate soft limits. Day sky gain is compressed more gently. Atmospheric
  sky saturation is scaled separately. The source preset is preserved.
  `imagespace.rs` fades the tint adjustment with sun height before scripted
  colour effects. Interiors and the character creator skip that adjustment.
  The selected tone curve and automatic exposure setting stay in effect.
- [documented] Stage 2 uses the existing ambient-occlusion pass if enabled.
  It enables the albedo-dependent multibounce fit, limits AO strength and
  exponent, and raises the exterior minimum sky floor to at least 0.14.
  `skylighting_sample.wesl` reduces overlapping occlusion where world
  visibility and local screen occlusion describe the same partial shelter.
  This is an approximation. It does not trace secondary rays or replace
  the independently selectable screen-space GI pass.
- [documented] `skylighting.rs` passes the stage in the spare component of
  the existing material uniform. `engine/nvf-assets/src/nif_material.wesl`
  adjusts synthesized roughness and reflectance, with less polish on
  bright ridges, and reduces the metal contribution for probable oxide
  on painted metal. `terrain.wesl` uses the existing filtered relief
  signal for local contrast and reduces ridge gloss. There are no new
  texture reads for these changes. Authored material masks, skin, eyes,
  outfits, glass transmission and hair keep their dedicated paths.

[hypothesis] Warm paint with weak reflection information can be mistaken
for oxidation. Inspect the roughness view and compare stages 2 and 3
before attributing a difference to the material model. Compare a restored
view to the original to separate cloud and foliage motion from shader
changes. Static comparisons cannot establish stability during movement.

## Reading the comparisons

[documented] The third overlay stage controls materials. To isolate
atmospheric depth instead, compare Bounce with the same view at
`aerial.strength_scale = 1.0`, then restore the original value before
switching to Surfaces. This keeps the fog model fixed for the material
comparison.

[observed] In the release Studio pass at 1920 × 1080, with automatic
exposure off, the Goodsprings road patch had 7.86% of pixels with at
least one channel at 254 or higher in Off, 0.03% in Light and 0.09% in
Surfaces. Display luma standard deviation increased from 9.05 to 15.65.
The shaded porch went from 29.89 to 27.77 in Light, 33.62 in Bounce,
33.01 in Surfaces and 29.63 after restoring Off. The combined result
exceeded the audit's three-code tolerance by 0.38. Keep this experimental.
Measurements use the private Studio review/town captures. At 1280 × 720
the road rectangle runs from (451,518) to (620,586) and the porch from
(266,249) to (342,346), excluding the right and bottom edges. Multiply
by 1.5 and round ties to even at 1080p. These are display values.
