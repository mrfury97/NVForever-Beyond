# HDR output

Optional, off by default. With **HDR output** on (Display page; `NVF_HDR=1` for a run),
the game draws to an HDR screen through Windows' scRGB swapchain. Below paper white the
picture is the SDR picture, exactly, unless the player asks for highlight expansion. Light
that the SDR picture cuts off at white (the sun, fire, explosions, neon, lamps) is shown
brighter than paper white, up to the screen's peak, and never cut.

## Requirements

Test aid `NVF_PLAY_TEST_SDR_SURFACE=1`: the window's surface counts as offering no
`Rgba16Float`, so a run with HDR asked for stays SDR on any machine (smoke scenario
`hdr-sdr-fallback`). Test aid `NVF_PLAY_TEST_NO_SCRGB=1`: the surface counts as offering
`Rgba16Float` in plain sRGB only, the case #6256 is about (smoke `hdr-fp16-no-scrgb`).
`NVF_PLAY_TEST_SDR_SURFACE=12:1,20:0` switches the first aid during the run (seconds from the
start; 1 no `Rgba16Float`, 0 what the screen offers), as a move to another screen and back
does (smoke `hdr-monitor-move`, on a machine with an HDR screen).

- Windows HDR on for the screen (Settings, Display, Use HDR).
- On Linux, a Wayland window on a compositor with HDR on. An X11 window (an X11 desktop,
  or XWayland, which a game started under Steam may get) offers only 8-bit sRGB formats
  [observed: a player's log, #6667]; the corner text then names the X11 window, not Windows
  HDR, and the start log says `window: the game window is …` [design, #6667]. Whether a
  Wayland window's surface offers `Rgba16Float` on a Linux HDR screen, and what starting
  from Steam needs for one, is not checked yet [hypothesis; #6667, #6256].
- A Vulkan surface that offers `Rgba16Float` with the extended linear sRGB colour space
  [observed 2026-11-21: an NVIDIA laptop offers it only in its discrete GPU mode; in hybrid
  mode the surface offers 8-bit sRGB only]. Without `Rgba16Float` the game logs
  `hdr: this surface offers no Rgba16Float; staying SDR`; with `Rgba16Float` in other
  colour spaces only (plain sRGB, PQ), `hdr: this surface offers Rgba16Float only in …, not
  extended linear sRGB (scRGB); staying SDR` (#6256). Either way it draws the SDR picture and
  the corner text says the screen offers no HDR. With HDR asked for, the start log lists
  what the surface offers (`hdr: surface offers [format and colour spaces …]`) and what it
  was configured with (`hdr: window surface configured as <format> in colour space <…>`).
- The HDR surface is configured with `SurfaceColorSpace::ExtendedSrgbLinear` by name, never
  `Auto`: for `Rgba16Float`, `Auto` picks extended linear sRGB when the surface offers it
  and plain sRGB otherwise [documented: wgpu-core 30.0.1 `src/device/surface_config.rs`
  `resolve_auto_color_space`], and an sRGB surface clips everything above 1.0. Before #6256
  the game counted any `Rgba16Float` as HDR and could report HDR on while every highlight
  clipped to white [hypothesis: the reported all-white peak picture, #6256].
- No restart: turning HDR on or off reconfigures the window's surface on the next frame
  (vendored bevy_render `view/window/mod.rs`, `nvf_surface_formats`) and swaps the tonemapping
  clip (`lights.rs` `patch_clip`). A corner message says what the screen now shows: `HDR on:
  scRGB, peak N nits, paper white M nits`, `HDR off: SDR output`, or HDR asked for on a
  screen that offers none.

## Another screen

What the window's surface offers is its screen's: moved from an HDR screen to one without HDR,
a surface that offered `Rgba16Float` lists 8-bit and 10-bit formats only [observed: a player's
log, Windows, RTX 3070 Laptop GPU, #9326]. The format was chosen once, at the start, so every
configure after the move asked for a format not offered, and the game stopped after 20
validation errors (#9326). Now [design, #9326]:

- Each time the surface is configured again its formats are read again
  (`nvf_surface_formats`): fp16 scRGB where HDR is asked for and offered, else the SDR format in
  use, or the one a start would pick where that is not offered. The surface's colour space, view
  format and `NVF_HDR_SURFACE_ACTIVE` change with it, which the blit, the tonemapping clip, the
  materials, the stand-ins of deferred present and frame generation follow, as for the HDR row.
- An outdated surface whose format has to change gets no image that frame and is configured
  again on the next (`prepare_windows`).
- When the window's monitor changes with HDR asked for (`hdr.rs` `follow_monitor`), and when the
  HDR row changes, the formats are read again even if the window's size stays, so HDR comes
  back on an HDR screen. The surface is configured again only if the format changes; with DLSS
  Frame Generation on it is also configured again, after a frame presented with it off.
- Windows HDR switched on for the screen the window stays on is seen when the surface is next
  configured again (a resize, an outdated surface) or the HDR row is switched off and on.

Not tried on real screens yet: the move between an HDR and an SDR monitor by the Monitor row
and by dragging, also with deferred present and with frame generation on.

## Signal path

scRGB is linear light with Rec.709 primaries, 1.0 = 80 nits on Windows [documented:
Microsoft, "High dynamic range and wide color gamut", scRGB]; the surface asks for it as
wgpu's `SurfaceColorSpace::ExtendedSrgbLinear` (Vulkan `EXTENDED_SRGB_LINEAR_EXT`, DXGI
`RGB_FULL_G10_NONE_P709`) [documented: wgpu-types 30.0.1 `surface.rs`]. On Linux what 1.0
means is the compositor's: see "Linux" below. The game's own values are display values, 1.0 the brightest
an SDR screen shows (world.md §8). The path, in order:

1. **Tonemapping pass** (lights.rs `GAME_HDR`): the SDR build holds each channel to 1 (the
   original's clip, `GAME_CLIP`). With an fp16 surface the clip is left out, so light above
   1 reaches the grade. The choice waits until the window's surface is made
   (`NVF_HDR_SURFACE_DECIDED`): on an SDR surface the clip stays.
2. **Hot light** (nif_material.wesl `hot_light`, shader def `NVF_HDR`): below white the
   SDR result; above white the light the shape emits, with its emissive multiplier (a
   lantern's glass x 10, a neon tube x 25), so a neon tube ends brighter than a lantern.
   Held to 1 per channel the two are the same.
3. **Image-space grade** (imagespace.wesl): the grade works on the picture held to 1, as in
   SDR. The light above 1 is graded apart (saturation, tint, brightness, VATS, fade) and
   added back. With SDR output this part is zero.
4. **HDR pass** (hdr_expand.wesl, after post-processing, before the HUD):
   1. Highlight expansion: above the knee (0.6, brightest channel) the SDR picture is
      stretched so its white lands at paper white plus the expansion's share of 60 % of
      the room to the peak. The stretch grows with the square of the distance from the
      knee, so the slope at the knee is unchanged. Colour ratios are kept. At 0 % the
      picture is the SDR picture.
   2. Light sources: the light above SDR white, times the source gain, rises from there
      towards the peak on a Reinhard shoulder of its brightest channel (slope 1 at the
      start); the other channels are scaled by the same factor, so the light's colour
      stays. No value passes the peak, none is cut.
   3. Hue restore: a changed pixel's hue is turned towards the SDR picture's hue in Oklab
      [documented: Björn Ottosson, "A perceptual color space for image processing", 2020],
      keeping its lightness and chroma. At 100 % bright light keeps the colour the
      original's per-channel clip gives it (a lantern's wall burns yellow-white, as in the
      original's frames). The same idea as RenoDX's hue correction [documented:
      clshortfuse/renodx wiki, "Hue Correction"].
5. **Window blit** (vendored bevy_core_pipeline `blit.wesl`): the 0..1 range is decoded
   with gamma 2.2 (always: no row sets it), then everything is scaled so
   the HUD's white is the HUD brightness in nits. The HUD is drawn in the same pass at the
   same scale.

Gamma 2.2: an SDR screen decodes with a 2.2 power curve; decoding the game's sRGB-encoded
values with the piecewise sRGB curve instead lifts the shadows [documented: the sRGB curve's
linear segment below 0.04045]. Values above 1 are left as they are.

## Settings (Display page)

One row, **HDR output**: Off, On, Calibrate... [design: PR #3348 review, "a lot of
settings"]. Calibrate... keeps no state of its own: it opens the calibration below. The INI
keeps the row as `On;peak=1000;paper=200` (`peak=0`: the screen's own).

| Value | Range | Default | Set by |
| --- | --- | --- | --- |
| Peak brightness | Auto, 400 to 4000 nits | Auto | calibration step 1 |
| Brightness (paper white, the HUD with it) | 80 to 400 nits | 200 | calibration step 2 |

No row sets the rest, which keep these values: the 0..1 range decoded with gamma 2.2,
highlight colour 100 %, highlight expansion 50 %, light source brightness x6.

## Calibration

Two full-screen pictures over the settings page (`hdr_calibrate.rs`), as most games calibrate
HDR. Left and Right move the value, Enter goes on, Backspace back, Esc puts both values back.

1. **Peak brightness**: a white field at the peak being set, the NVForever logo (the word
   "NVForever") on it at
   10,000 nits. Raised until the logo just disappears, the field is as bright as the screen
   goes.
2. **Brightness**: a black field, the logo in dark grey (3 % of paper white). Raised until
   the logo can just be seen. It sets paper white and the HUD's white together.

The pictures are interface nodes in scRGB; the window blit scales them by the HUD's white,
so a value v shows at v x paper white. Without an HDR surface a corner message says so and
nothing opens.

Every default and range is a design choice [design]. Paper white 200 nits is near ITU-R
BT.2408's reference white (203 nits) [documented: ITU-R BT.2408].

**Auto peak** reads the screen's peak from Windows: `IDXGIOutput6::GetDesc1`,
`MaxLuminance` of the output in HDR mode (PQ, BT.2020) [documented: DXGI_OUTPUT_DESC1]. The
figure comes from the screen's EDID, or from the Windows HDR Calibration app's profile once
it has run. It follows the screen the window is on: winit names a monitor by the same
device name DXGI reports (`\\.\DISPLAY1`) [hypothesis: both come from `GetMonitorInfo`'s
`szDevice`]. Without a match, the brightest HDR output's figure; without any, 600 nits
[design]. Environment overrides for a run: `NVF_HDR_PAPER_WHITE`, `NVF_HDR_PEAK`,
`NVF_HDR_HEATMAP=1` (the heatmap has no row now).

## Heatmap

The heatmap (`NVF_HDR_HEATMAP=1`) shows each pixel's output: grey (its SDR luminance) up to paper
white, then by the share of the room to the peak cyan (to 25 %), green (50 %), yellow (75 %),
orange, and red from 98 %. It is meant for calibration and for checking that nothing is
cut: a red area is at the peak, not past it.

[observed 2026-11-22, Goodsprings at 13:00 and 19:00, expansion 0, laptop screen 616 nits]:
no pixel was above paper white. The game's light is authored in display values, so in a
plain daylight view only the sun, fire, emitters and stacked effects pass white. With the
expansion at 50 % the brightest clouds rose 25 to 50 % into the room.

## Frame generation and the HUD

- DLSS-G reads a HUD-less copy of each frame (`frame_gen.rs` `capture_hudless`) and marks as
  UI every pixel that differs from the finished frame. The HDR expansion ran in no fixed order
  with that copy; taken first, the copy differed everywhere, the UI alpha was 1 on every
  pixel and no frame was generated over the picture (PR #3348 review). `hdr_expand` now runs
  before the copy.
- The window blit's HUD scale is a uniform (`BlitPipeline::nvf_hdr_scale`), written when it
  changes: moving the brightness rebuilds no pipeline (it was a shader constant, one
  pipeline per step).

## Screenshots

- A capture of the window (`Screenshot::primary_window()`) comes in the window's own format:
  with HDR output on, fp16 scRGB. The report form, photo mode and the Screenshot key read it
  through `nvf_play::window_shot` (#8616): divided by the window blit's HUD scale (the
  picture's white back at 1.0), 0..1 encoded back with gamma 1/2.2 (sRGB's curve with gamma
  2.2 off), light above white clipped and negatives to black: the SDR picture, as an SDR screen
  shows the game. Before it the form went without a screenshot, photo mode saved no photo, and
  the key (Bevy's `save_to_disk`) clipped at scRGB's 80 nits, a washed-out picture.
- `Rgb10a2Unorm` is read too, as sRGB-encoded (every surface but fp16 is configured in sRGB)
  [hypothesis: no HDR10 surface is asked for today].
- The test aids' and time-lapse captures still use Bevy's `save_to_disk` (not changed here).

## Linux

The HDR path was built and checked on Windows only (#3346); on Linux it is untested on an
HDR screen. What is known and what is not:

- **The colour space is checked** (#6256): HDR is on only when the window's surface offers
  `Rgba16Float` in extended linear sRGB and is configured with it by name (Requirements).
  An X11 window offers no fp16 at all [observed: a player's log, #6667].
- **1.0 = 80 nits is Windows' rule** [documented: Microsoft, scRGB]. The Vulkan colour space
  `VK_COLOR_SPACE_EXTENDED_SRGB_LINEAR_EXT` says the values are linear extended sRGB, not
  which brightness 1.0 is shown at [hypothesis: not checked against the Vulkan
  specification's text here]. A Wayland compositor may show 1.0 at its own SDR reference
  white (the desktop's SDR brightness setting) rather than at 80 nits [hypothesis; not
  checked against KWin's or gamescope's documentation]. If so, paper white in nits as the
  game sets it is not the screen's: with the compositor's reference white at R nits, the
  game's paper white P shows at about P x R / 80 [hypothesis, follows from the above], and
  a 400-4000 nit peak field may land above the panel's peak, where the field and the logo
  clip or are tone-mapped together. **Needs checking** on a real KDE Plasma Wayland and a
  gamescope screen (RADV): that the peak picture shows the logo against the field and that
  the logo disappears at the screen's peak, and whether paper white matches the desktop's
  SDR white.
- **No peak from the screen** [observed: code]: `hdr.rs` `display_peak` reads DXGI and is
  `None` outside Windows, so Auto peak there is always the 600-nit fallback. wgpu 30's
  `DisplayHdrInfo` reports nits on Windows only, `None` for Vulkan elsewhere [documented:
  wgpu-types 30.0.1 `surface.rs` `DisplayHdrInfo::luminance`]; the peak calibration is the
  way to set it on Linux.
- **No HDR10 (PQ) path.** Mesa and gamescope may offer `HDR10_ST2084_EXT` (wgpu `Bt2100Pq`)
  more widely than extended linear sRGB [hypothesis, #6256]. The game does not ask for it:
  a PQ surface needs the window blit to convert Rec.709 to BT.2020 and encode absolute nits
  with the ST 2084 curve, for the picture, the HUD and the calibration pictures alike, and
  its result could not be checked on any screen here, so it was left for a session with a
  Linux HDR screen [design, #6256]. Such a surface stays SDR and the log names its colour
  spaces.

## Not done

- Wide gamut: the output stays within Rec.709 primaries (the game's content is sRGB).
- An HDR10 (PQ) swapchain: scRGB only; Windows converts for the screen. On Linux a surface
  offering fp16 only in PQ stays SDR ("Linux").
- Exclusive full screen: not tested with HDR.
