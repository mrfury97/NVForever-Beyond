# Does a grimy window's reflection follow its normal map's bumps?

Priority: P3
Needs: any save that can reach Vault 22 (or `coc Vault22b` from the console); a person at
the keyboard (interior captures fail in the capture setup); screenshots at the same spot
as NVForever's frame
Spec: #8729 (docs/spec-notes/nif.md §6 "Window glass and environment maps", the normal;
`engine/nvf-assets/src/env_map.rs` `EnvAids::normal_window`)

Vault 22 - Oxygen Recycling (`Vault22b`, 0x000E608F) has a window onto the plant room:
reference 0x000EB4CF, base `VRmWallWindowR01` at (1440, 960, 8048), turned a quarter, so its
pane lies at x 1312, y 877 to 1043, facing east [observed: `fnvtool world refs`]. The pane is
the shape `window` of `dungeons\vaultruined\room\vrmwallwindowr01.nif`: blended (0x10ED),
shader flags 0x82200080 (Environment_Mapping, Window_Environment_Mapping), the diffuse
`VGlassR01.dds` (brown grime, alpha mean 0.32), the normal map `VGlassR01_n.dds` (bumpy: half
its texels tilt the normal more than 7.7 degrees, one in a hundred more than 31.6) and the cube
`textures\effects\ShinyDull_e.dds`, no mask [observed: `fnvtool nif decode`, the textures].

Until #8729 NVForever reflected the cube about the normal-mapped normal on window shapes, and
this pane drew as pale, hard-edged blotches (player report R-VTCKUKA4). Since #8729 window
shapes, like the others since #4392, reflect about the interpolated vertex normal, so the pane
shows a smooth sheen over its grime [hypothesis: #4392 saw the original's camper body reflect
in broad areas that do not follow its normal map's dents; no window was captured].

In the original, stand at (1349, 1020, 8049) by the terminal desk, face west at the pane and
screenshot it; step a little to each side and screenshot again. NVForever's frame from that
spot: smoke `glass-vault22-oxygen` (`glass_vault22_oxygen.png`). Report:

- whether the pane's sheen is smooth or broken up along the grime's bumps (pale specks or
  blotches that move as you step aside);
- how bright the sheen is next to the grime and the plant room behind it, head-on and where
  the pane is seen at a slant.
