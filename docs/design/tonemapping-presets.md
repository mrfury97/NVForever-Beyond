# Visual and tonemapping presets (#4690)

Shareable, ENB-style looks for the main view: a preset is one human-readable TOML file
controlling tonemapping, colour grading, bloom/halation, and post effects, picked on the
settings page, reloaded live when edited on disk, toggled A/B against Default with an
optional keybind, and shared as one small file. An optional improvement over the original,
not the original game's behaviour [design, #4690]. Off by default: the built-in **Default**
preset changes nothing, so every rendering mode keeps its shipped look to the bit.

## Where a preset acts

The main view's default tonemapper curve is one of two today (`nvforever` `lights.rs`
`ToneCurve`):

- **Clipped**: the display-value look (the original's lighting), the light clipped at white
  (`GAME_CLIP`; `GAME_HDR` with HDR output, `docs/design/hdr-output.md`).
- **Tony McMapface**: Bevy's linear-light curve, under Physical lighting
  (`graphics-enhanced.md` §3.25) or `NVF_TONEMAP=tony`.

A preset acts on five existing main-view stages:

1. **Tonemapping and colour grading** (`tone_presets.rs`): applied through Bevy's own
   `ColorGrading` on the world camera (`bevy::render::view::ColorGrading`), which runs
   before the curve [documented: `engine/vendor/bevy_core_pipeline/src/tonemapping.wesl`
   `tone_mapping`]. Eye adaptation still applies on top: Bevy's auto exposure adds its
   exposure to the grading's [documented:
   `engine/vendor/bevy_post_process/src/auto_exposure/auto_exposure.wesl`,
   `view.color_grading.exposure += exposure`]. When a preset requests a curve override
   (`agx`, `blender_filmic`, `tony_mc_mapface`), the world camera's `Tonemapping`
   component switches live **only when a linear-light curve is active** (Physical lighting
   or `NVF_TONEMAP=tony`). In display-value mode, the camera keeps the mode's own slot so
   display-encoded scenes are never double-curved and HDR output's unclipped `GAME_HDR`
   headroom is preserved; all grading, bloom, and post values still apply.

   **The sky under a curve override.** What writes display values into the HDR picture
   first runs them through the inverse of the main view's curve (`nvf_assets`
   `tone_input.wesl` `to_tonemap_input`, coded by `lights.rs` `ToneCurve` /
   `active_tone_curve`), so that the curve gives the colour back: the weather's colours on
   the sky meshes' cloud layers and stars (`sky.rs`, `sky.wesl`), and, with `NVF_TONEMAP=tony`
   only, the sky dome and the volumetric clouds (`volumetric_clouds.rs`); under Physical
   lighting the physical dome and volumetric clouds are linear light already and skip it
   [documented: `sky.wesl` header, `volumetric_clouds.rs` `compose_uniform`]. `ToneCurve`
   carries inverse grey-ramp tables for Tony McMapface (`0`), display clip (`1`), AgX (`2`),
   and Blender Filmic (`3`), sampled from Bevy's vendored 3D LUTs (`AgX-default_contrast.ktx2`
   and `Blender_-11_12.ktx2`), so weather cloud layers and display-mode skies stay faithful to
   their `WTHR` colours under any preset curve override [design, #7524]. (The reflection cube
   stays on the mode's own curve.)
2. **Bloom and halation** (`post.rs`): scales the HDR light glow's strength and adds
   optional low-frequency halation (`Bloom::low_frequency_boost`), and scales the enhanced
   bloom's strength and threshold offset on `PostEffects`. Respects the player's own
   graphics switches: if bloom or light glow is off in Graphics settings, a preset never
   forces it on.
3. **Post / lens effects** (`post.rs`, `imagespace.rs`): scales CAS sharpening on
   `PostEffects` (never doubling over FSR's RCAS) and lays optional post-grade warmth,
   vignette, and film grain through `imagespace.wesl`'s `photo_look` pass, composing
   cleanly when Photo Mode is open.
4. **Time-of-day and interior/exterior lighting** (`sky.rs`, `physical_ibl.rs`, `ssao.rs`,
   `lights.rs`): multiplies direct sun/moon (or interior directional) illuminance, sky dome
   & physical IBL intensity, ambient brightness, ambient occlusion strength, and placed
   LIGH point/spot light intensity (`point_lights`) separately for exterior **day**,
   **sunrise/sunset**, **night**, and **interior** scenes, blending smoothly across sun
   elevation (`<= -6°` night, `-6°..+4°` night→sunset, `+4°..+18°` sunset→day, `>= +18°`
   day).
5. **Eye adaptation and atmosphere** (`eye_adapt.rs`, `sky.rs`, `aerial.rs`,
   `physical_aerial.rs`, `haze.rs`, `shafts.rs`, `medium_air_light.rs`, `underwater.rs`,
   `volumetric_clouds.rs`, `water.rs`): adds an optional EV bias and speed multiplier to eye adaptation,
   scales fog density, desert haze density, sky dome saturation (with horizon fog, aerial
   perspective and the clouds aligned; what does not follow: "What the stage 2 values reach"
   below), and light shafts / volumetric light strength while respecting off switches in
   Graphics settings. Like `[lighting]`, `[tonemapping]` (`exposure`), `[bloom]`,
   `[adaptation]`, and `[atmosphere]` accept optional per-period (`exterior.{day,sunset,night}`)
   and `interior` sub-tables inheriting from the base section [design, #7524].

**Default** carries Bevy's default grading, the mode's own curve, neutral (`1.0` / `0.0`)
bloom, sharpening, lighting, adaptation, and atmosphere multipliers, and zero post
effects, so vanilla, Enhanced, Physical lighting, and HDR output are unchanged to the bit.

Other views (the Pip-Boy's menus as drawn into their own image, 3D scopes' lenses, the
character creator studio, minigames) take no visual preset's grading, bloom or post effects
(the lighting and atmosphere values do reach some of them: "What the stage 2 values reach"
below). The Pip-Boy on the arm is not
one of them: the arms rig, the Pip-Boy model and the menus' image on its screen are drawn
in the main view, so they get the active preset's grading, curve, vignette and grain like
the rest of the view [documented: `engine/nvforever/src/main.rs`, the world camera's
`RenderLayers` include `sky::ARMS_LAYER`; `pipboy_arm.rs`].

## Built-in opt-in presets

Beside **Default**, four built-in opt-in presets ship in the `tonemap-preset` list (never
active by default; selecting one is strictly opt-in) [design]:

- **Default**: unchanged mode curve, neutral `ColorGrading::default()`, neutral bloom and
  post effects.
- **AgX Neutral**: `curve = "agx"` with neutral grading: AgX's highlight roll-off for the
  sun and bright light under Physical lighting, with AgX's matching inverse table keeping
  `WTHR` sky colours faithful [design, #7524].
- **Mojave Filmic**: `curve = "agx"` with subtle warm golden highlight roll-off, dusty
  desert shadow warmth, and gentle solar halation.
- **Mojave Clarity**: `curve = "agx"` with a crisper, cooler desert white balance, lighter
  fog and haze, restrained bloom, and subtle sharpening (#7524).
- **Desert Noir**: `curve = "blender_filmic"` with a moody desaturated western palette,
  subtle lens vignette and fine film grain, richer night/interior contrast, and stronger
  light shafts (#7524).

## The values (`format = 1`)

All fields beyond `format` are optional; omitted keys take Default's values.

**Files of 0.9.0 and files for 0.9.0.** The released stage 1 (0.9.0) wrote and read only
`format`, `name` and three flat top-level keys, `exposure`, `contrast` and `highlights`
[documented: `tone_presets.rs` at tag v0.9.0, `from_toml` / `to_toml`]. Such a file loads
here unchanged, with one exception: a file named like an opt-in built-in (`AgX Neutral`,
`Mojave Filmic`, `Mojave Clarity`, or `Desert Noir`, any case), which 0.9.0 accepted, is
now left out because those names became built-ins; its log line says so, and a saved pick
of that name in `NVForever.ini` now gets the built-in. This build writes those three keys at the top level too, and the newer keys in their tables, so
a file made here still gives its exposure, contrast and highlights on 0.9.0; 0.9.0 ignores
the other sections (curve, white balance, `[grade.*]`, `[bloom]`, `[post]`). This build
reads the three keys in either place (`[tonemapping]` wins when both have one).

Keys and tables this build does not read (a typo such as `[grade.shadow]`, `[Bloom]` or
`intesity`, or a newer build's section) are ignored, and the file still loads; each load of
the file logs one warning naming them, an unknown table once by its name, not its contents.

### Metadata (top level)

| Key | Type | Default | What it does |
|---|---|---|---|
| `format` | integer | required (`1`) | Format version; newer versions are refused with a logged reason |
| `name` | string | file stem | Preset display name (built-in names are reserved) |
| `author` | string | none | Optional creator credit for shared presets |
| `description` | string | none | Optional short summary of the preset's look |

### `[tonemapping]` (also read at the top level; `exposure`, `contrast` and `highlights` are written there)

| Value | Range | Default | What it does |
|---|---|---|---|
| `curve` | `default` / `tony_mc_mapface` / `agx` / `blender_filmic` | `default` | Optional tonemapper curve on the world camera (active under Physical lighting / linear tonemapping) |
| `exposure` | -3 … +3 EV | 0 | Exposure compensation, before the curve: `ColorGrading.global.exposure`. Optional per-period sub-tables (`[tonemapping.exterior]`, `[tonemapping.exterior.{day,sunset,night}]`, `[tonemapping.interior]`) may override `exposure`, inheriting the base value when omitted [design, #7524] |
| `contrast` | 0.5 … 1.5 | 1 | Contrast of shadows, midtones and highlights alike (`ColorGradingSection::contrast`, `0.5 + (c - 0.5) * contrast` in linear light [documented: `engine/vendor/bevy_core_pipeline/src/tonemapping.wesl` `sectional_color_grading`] — under Physical lighting, keep near `1.0` or pair with `[grade.shadows] lift` so dark linear shadows do not crush) |
| `highlights` | 0 … 1 | 0 | Highlight roll-off: the highlights' gain lowered by up to half (`highlights.gain *= 1 - 0.5 x`), so bright light reaches the curve's shoulder later |
| `temperature` | -0.5 … +0.5 | 0 | CIE x white balance offset (`ColorGrading.global.temperature`; positive = warmer) |
| `tint` | -0.5 … +0.5 | 0 | CIE y white balance offset (`ColorGrading.global.tint`; positive = magenta, negative = green) |
| `post_saturation` | 0 … 2 | 1 | Saturation applied after the tonemapper curve (`ColorGrading.global.post_saturation`) |

Optional per-section sub-tables (`[grade.shadows]`, `[grade.midtones]`,
`[grade.highlights]`):

| Value | Range | Default | What it does |
|---|---|---|---|
| `saturation` | 0 … 2 | 1 | Pre-tonemap saturation for that luminance section |
| `gamma` | 0.5 … 2 | 1 | ASC CDL gamma (`1 / gamma` exponent: `> 1` lifts that section, `< 1` darkens it) |
| `gain` | 0.25 … 2 | 1 | ASC CDL linear multiplier for that section (multiplied by highlight roll-off on highlights) |
| `lift` | -0.25 … +0.25 | 0 | ASC CDL additive offset for that section |

### `[bloom]` (supports optional per-period and interior overrides)

Base values may be set directly under `[bloom]` (inherited by all four periods), under
`[bloom.exterior]` (inherited by exterior `day`, `sunset`, and `night`), or per period in
`[bloom.exterior.day]`, `[bloom.exterior.sunset]`, `[bloom.exterior.night]`, and
`[bloom.interior]` [design, #7524]:

| Value | Range | Default | What it does |
|---|---|---|---|
| `intensity` | 0 … 3 | 1 | Multiplier on active bloom and HDR light-glow strength (`0` silences glow; `1` unchanged) |
| `threshold` | -0.5 … +1.0 | 0 | Additive offset on the enhanced bloom's threshold (`0` unchanged) |
| `halation` | 0 … 0.7 | 0 | Low-frequency boost added to HDR light glow for wider solar/lamp halation (`0` unchanged) |

### `[post]`

| Value | Range | Default | What it does |
|---|---|---|---|
| `sharpening` | 0 … 2 | 1 | Multiplier on active CAS sharpening strength (`0` off; `1` unchanged; skipped while FSR RCAS runs) |
| `warmth` | -1 … +1 | 0 | Post-grade warmth shift (`-1` cool blue to `+1` warm orange; `0` unchanged) |
| `vignette` | 0 … 1 | 0 | Edge darkening towards the corners (`0` off) |
| `film_grain` | 0 … 1 | 0 | Animated fine film grain (`0` off) |
| `imagespace_tint` | 0 … 1 | 1 | Multiplier on the base `IMGS` image-space colour tint amount before gameplay `IMAD` modifiers compose on top (`1` unchanged; `0` strips base worldspace/weather tint while keeping hit flashes, chems, night vision and script modifiers) |

### `[split_tone]` (optional luminance-preserving shadow/highlight RGB tinting, #7524)

| Value | Range | Default | What it does |
|---|---|---|---|
| `shadows` | `[r, g, b]` (`0..=1`) or `"#RRGGBB"` | `[1, 1, 1]` | Shadow tint colour (centred around its own luminance so neutral grey/white is a no-op; pure black stays black) |
| `shadows_strength` | 0 … 1 | 0 | Shadow tint blend strength (`0` off) |
| `highlights` | `[r, g, b]` (`0..=1`) or `"#RRGGBB"` | `[1, 1, 1]` | Highlight tint colour (centred around its own luminance; pure white stays white; HDR headroom above `1.0` carries the highlight tint factor) |
| `highlights_strength` | 0 … 1 | 0 | Highlight tint blend strength (`0` off) |
| `balance` | -1 … +1 | 0 | Shifts the shadow/highlight split pivot (`0` = `0.5` mid-grey, negative expands highlights deeper, positive expands shadows higher) |

Split-toning runs inside `imagespace.wesl` after `IMGS` grading and before VATS, `IMAD` fades, codemod night vision, and letterbox bars, skipping Pip-Boy screen pixels. Zero GPU work when both strengths are `0`.

### `[lighting]` (time-of-day & interior/exterior)

Base multipliers may be set directly under `[lighting]` (inherited by all four periods),
under `[lighting.exterior]` (inherited by exterior `day`, `sunset`, and `night`), or per
period in `[lighting.exterior.day]`, `[lighting.exterior.sunset]`,
`[lighting.exterior.night]`, and `[lighting.interior]`:

| Value | Range | Default | What it does |
|---|---|---|---|
| `sun` | 0 … 3 | 1 | Direct sun/moon (or interior directional) illuminance multiplier, aligned with the sky's sun disc and glare (`sky.rs`), volumetric clouds' direct sun light (`volumetric_clouds.rs`), and water / underwater caustics (`water.rs`, `underwater_caustics.rs`) [design, #7524] |
| `sky` | 0 … 3 | 1 | Sky dome brightness (including physical sky), aligned horizon fog & aerial perspective, plain cloud layers, volumetric clouds' light from above, water reflected sky (`water.rs`), and exterior physical IBL multiplier *(unused in `[lighting.interior]`, where the dome is hidden and IBL reads `ambient` only; reflection cube stays unscaled; when an authored PBR pack mounts `ReflectionCube`, `sky` still scales the dome while the IBL intensity of the camera carrying the cube stays fixed at the cube's unit, for the sky's diffuse cube as for the reflection cube, which share Bevy's one intensity (`physical_ibl.rs` `view_ibl_intensity`); the rest that does not follow: "What the stage 2 values reach")* |
| `ambient` | 0 … 3 | 1 | Ambient light brightness, volumetric clouds' ground bounce (`volumetric_clouds.rs`), and physical IBL multiplier *(two numbers: the preset's own combined `sky × ambient` multiplier is limited to `4.0` (`physical_ibl.rs` `ibl_preset_scale`), but no view applies more than `1` of it to the image-based light, the effective ceiling, as paired views stay at `1` and the rest are held at `1` (below); the `NVF_PLAY_DEBUG_ENV_LIGHT_LOG` line's "raw sky preset scale" is the first number, the world camera's intensity over `light_unit` the one applied; when an authored PBR pack mounts `ReflectionCube`, the IBL intensity of the camera carrying the cube stays fixed, as under `sky`; on every view without a paired cube, which is every view without a pack, the multiplier only dims: above `1` it is held at `1`, the unit a paired view keeps (`physical_ibl.rs` `UNPAIRED_IBL_SCALE_MAX`), so a bright preset cannot raise the sky's light, the whole fill on every surface under Physical lighting, past what it is with a pack [design; the likely amplifier of the blow-out in #7711's picture under a visual preset, hypothesis]. The hold is on every view without a paired cube, not only in runs without a pack: only the world camera is ever given a cube, and it pairs only with Reflections on authored materials and Authored materials both on, an authored (`_orm`) set in the mount and the reflection pairing installed (`reflection_sky.rs` `decide`), so it also holds for a player with a pack who turns either row off or whose pack has no `_orm` sets, and always for the water reflection camera and a 3D scope's lens camera, which never carry a cube. Before the hold those views took a brightening preset's multiplier up to `4`; the water reflection and the scope's lens beside a paired world camera were then lit brighter than the main view, a mismatch the hold removes [design])* |
| `ao` | 0 … 2 | 1 | Ambient occlusion strength multiplier (respects AO off switch) |
| `point_lights` | 0 … 3 | 1 | Placed LIGH `PointLight` and `SpotLight` intensity multiplier (`lights.rs`, including script-created `PlaceAtMe` LIGH references; scales live without modifying `MovingLight::full` or `ModelDimmerLight::full`, and leaves the player flashlight, creator studio, minigames, and transient VFX lights untouched) [design, #7524] |

### `[adaptation]` (supports optional per-period and interior overrides)

Base values may be set directly under `[adaptation]` (inherited by all four periods), under
`[adaptation.exterior]`, or per period in `[adaptation.exterior.{day,sunset,night}]` and
`[adaptation.interior]` [design, #7524]:

| Value | Range | Default | What it does |
|---|---|---|---|
| `ev_bias` | -2 … +2 EV | 0 | Exposure bias added to eye adaptation's target luminance (respects Eye adaptation off switch) |
| `speed` | 0.1 … 4 | 1 | Multiplier on eye adaptation brighten/darken speed (clamped to `0.25..=40` EV/s; leaves instant `Eye Adapt Speed <= 0` image spaces instant) |

### `[atmosphere]` (supports optional per-period and interior overrides)

Base values may be set directly under `[atmosphere]` (inherited by all four periods), under
`[atmosphere.exterior]`, or per period in `[atmosphere.exterior.{day,sunset,night}]` and
`[atmosphere.interior]` [design, #7524]:

| Value | Range | Default | What it does |
|---|---|---|---|
| `fog_density` | 0 … 3 | 1 | Fog distance/density multiplier (values up to `0.0001` clear the fog; above that fog near/far are scaled by `1 / fog_density`, so `> 1` is nearer and denser, `< 1` farther and thinner). The desert haze is the same at every value: its reach and density stay the weather's own, and only `haze` changes it. Indoors a value below `1` can push the fog past the cell's fog clip distance (see below) |
| `haze` | 0 … 3 | 1 | Desert haze density multiplier, the one value that changes the haze (respects Desert haze off switch) |
| `sky_saturation` | 0 … 2 | 1 | Sky dome saturation multiplier outdoors (`1` unchanged; horizon fog, aerial perspective, the plain cloud layers and the volumetric clouds' light from above follow) |
| `shafts` | 0 … 3 | 1 | Light shafts and volumetric light strength multiplier (respects off switches; volumetric air strength is capped at `2.0`) |

### What the stage 2 values reach

- **Follow `sky` and `sky_saturation`** (outdoors): the dome (weather colours and the
  physical sky), the horizon fog colour and the clear colour, the aerial perspective's
  colours, the plain cloud layers (`sky.wesl`, the layers' own colour before the lightning
  flash is added), the volumetric clouds' light from above (`SkyUpper` and `Horizon`, or
  the physical sky's, `volumetric_clouds.rs` `inputs`), and the water's reflected sky
  (`water.rs` `update_water_sky`) [design, #7524].
- **Follow `sun` and `ambient`** (outdoors): the directional sun/moon light, the sky dome's
  sun disc and glare (`sky.rs`), volumetric clouds' direct sun light (`sun`) and ground
  bounce (`ambient`, `volumetric_clouds.rs`), and water / underwater caustics (`water.rs`,
  `underwater_caustics.rs`) [design, #7524].
- **Do not follow them**: the night sky detail (stars, the moon and its glow, moonlight on
  the clouds), the volumetric clouds' own layer tint (`ambient` colour), the volume's own
  air over the dome, and the reflection cube.
- **The desert haze** follows `haze` only. A `fog_density` other than `1` moves the fog
  uniform's far distance; the haze then takes its reach from the weather's own far, which
  `haze.rs` hands the shader in the fog's directional light alpha (`reach_far_alpha`).
- **Indoors, `fog_density` below `1`** can move the fog's far distance past the cell's Fog
  Clip Distance, where the camera's far plane stays (`sky.rs` `interior_clip`): the room
  can end at a visible hard edge in the fog colour. The No Interior Fog tweak makes the
  same trade and is not capped either, so neither is the preset.
- **Other views**: the note above that the Pip-Boy's menus image, 3D scopes' lenses, the character
  creator studio and minigames take no visual preset holds for the grading, bloom and post
  effects. What stage 2 changes in shared state reaches every view that draws the world with
  it: the sun light and the ambient light are global, the physical IBL intensity is written
  to the 3D scope's lens camera and the water reflection camera as to the main camera
  (`environment_light.rs`; the main camera excepted while it carries a paired reflection cube;
  on the views without one a scale above `1` is held at `1`), and the lens and the reflection camera copy the main camera's fog
  (`scope_view.rs` `sync_lens_fog`, `reflection.rs`). Inside the character creator studio
  every stage 2 value is neutral.

### `[lut]` (optional `.cube` 3D LUT)

| Value | Range | Default | What it does |
|---|---|---|---|
| `file` | relative `.cube` path | none | Adobe `.cube` 3D LUT (`LUT_3D_SIZE`, optional `DOMAIN_MIN`/`DOMAIN_MAX` defaulting to `0..1`, RGB triples ordered R fastest then G then B `[documented: Adobe Cube LUT Specification 1.0]`; this reader's own limits `[design]`: sizes 2…65, the size line before the table, and `LUT_3D_INPUT_RANGE lo hi` taken as one domain for all three channels, a line some grading tools write `[hypothesis]`) inside `<NVForever home>\Tonemapping\`. The path is checked as text, the same on every platform: relative, `/` or `\` as separators, no `:`, no `< > " \| ? *`, no control characters, no empty, `.` or `..` segment, no segment ending in a dot or a space, no Windows device name as a segment (`CON`, `PRN`, `AUX`, `NUL`, `COM1`…, `LPT1`…), ending in `.cube`. The folder and the file must both resolve and the file must lie inside the folder: a link pointing out of it is refused, and so is anything that does not resolve. At most 32 MiB; 1D LUTs, a `DOMAIN` that is not finite or narrower than 1/1024, table lines before the size and more than size³ entries are refused. A path that fails the text check leaves the whole preset out of the list; a path that passes but whose file is missing or refused loads the preset without its LUT, with a log line. For LUT authors: the lookup's input is the finished picture's sRGB-encoded display value (after tonemapping, each channel held to 1), and the LUT's output values are held to 0…1 |
| `strength` | 0 … 1 | 1 | Blend weight between the ungraded picture (`0`) and the 3D LUT (`1`). Applied post-tonemap before `ImageSpaceGrade` so Pip-Boy screen pixels, IMAD fades, VATS, and letterbox bars stay intact; with HDR output a channel above `1.0` is held to 1 for the lookup (the LUT is read at 1 on that axis) and the part above 1 is added back unchanged: a LUT that maps white to off-white tints highlights as well. Continuous at `1.0`; like `ImageSpaceGrade` the LUT works on the picture held to 1 (with SDR output nothing is above 1). Zero GPU work when absent or `0` |

All values and ranges are `[design]`.

Display calibration and hardware quality settings are never part of a preset: HDR output's
paper white and peak brightness (`hdr-output.md`), resolution, and graphics quality tiers
stay local to each player's machine so a shared preset never overrides another screen's
calibration or performance settings.

## The file

One preset per file, in `<NVForever home>\Tonemapping\<name>.toml`
(`docs/design/install-layout.md`; never the game's folders), human-readable and editable by
hand:

```toml
# NVForever visual preset (docs/design/tonemapping-presets.md)
format = 1
name = "Warm dusk"
author = "Example"
description = "Golden sunset highlights with soft halation and subtle vignette."
exposure = 0.3
contrast = 1.1
highlights = 0.2

[tonemapping]
curve = "agx"
temperature = 0.04
post_saturation = 1.04

[grade.shadows]
saturation = 0.96
lift = 0.002

[bloom]
intensity = 1.15
halation = 0.2

[post]
sharpening = 0.9
vignette = 0.1
film_grain = 0.03
```

- `format` is 1; a file of a newer format is listed as unreadable, not guessed at.
- A value out of its range is held to it; a missing value takes Default's.
- A file that does not parse is left out of the list, with a log line naming it and why.
- Built-in names (`Default`, `AgX Neutral`, `Mojave Filmic`, `Mojave Clarity`, `Desert Noir`)
  are reserved; a file using a built-in name is left out with a log line. For opt-in
  built-ins added after 0.9.0, the line says the name is now a built-in's and that the
  built-in is used for it.
- Keys and tables this build does not read are ignored with one warning per load naming
  them (the values, above).

The active preset is the settings row `tonemap-preset` (Graphics › Lighting and Effects),
kept in `NVForever.ini` by its name, so the look comes back after a restart. A name no
longer on disk falls back to Default.

## Live reload and A/B toggle

- **Live file reload**: while a user file preset is active, `tone_presets.rs` checks its
  file metadata every 0.5 s (zero filesystem work on Default or built-in presets). Saving
  an edit applies the new values immediately without a restart and posts a short corner
  notice. If a mid-edit save fails to parse or collides with a reserved name, the previous
  working look stays active on screen and a warning is logged once until the next save. If
  the save cannot be read (the file held by the editor or a virus scanner), the previous
  look stays, one warning is logged, and the file is read again at each check until it
  can be, so the save is not lost.
  (Renaming a preset's `name` inside the file updates the active session immediately; pick
  it again in Settings if the new name should also be saved to `NVForever.ini`.)
- **Instant A/B toggle**: **Toggle Visual Preset** (Controls › Additional Features, unbound
  by default [design]) switches live between the active preset and **Default** for quick
  side-by-side comparison. Picking a preset on the settings page clears bypass. Toggling
  a preset with a curve override switches the camera's `Tonemapping`; with no HDR camera
  the curve is part of the mesh pipelines' key [documented:
  `engine/vendor/bevy_pbr/src/render/mesh.rs`, `TONEMAP_IN_SHADER`], so that
  re-specialises the mesh pipelines and the first toggle each way may hitch [hypothesis].
  (Physical lighting always keeps the view HDR; `NVF_TONEMAP=tony` without light glow, an
  upscaler, volumetric clouds, HDR output and the other rows that need it does not
  [documented: `graphics.rs`, the main view's `Hdr`].)
- **`.cube` reload and cost** [design]: while the active preset names a `.cube`, `lut.rs`
  checks the file's metadata every 0.5 s and loads it again when it changes; a save that
  fails to load keeps the last good LUT on screen and logs once. The loaded LUT and its
  texture stay while the A/B toggle, the creator studio or a preset without a LUT turns the
  pass off, so turning it back on reads nothing and its first frame is graded. Known cost: a
  new load (a preset naming a different `.cube`, or a save on disk) reads and parses the file
  on the main thread (a 65^3 file is 274,625 lines), a short hitch; the first LUT loaded for a
  screen format waits for its pipeline to compile, and frames until then are ungraded.

## Stages

1. **The shareable preset file, live apply, live reload, and A/B toggle**: presets read
   from `<NVForever home>\Tonemapping\`, built-in opt-in looks, tonemapping/grading +
   bloom/halation + post effects applied live, hot-reload on save, and an unbound A/B
   comparison binding.
2. **Time-of-day and interior/exterior lighting & atmosphere** (this page's `[lighting]`,
   `[adaptation]`, and `[atmosphere]` sections): separate exterior day/sunset/night and
   interior multipliers for direct light, sky/ambient bounce, eye adaptation, AO, fog,
   haze, sky saturation, and light shafts / volumetric air.
3. **Optional `.cube` 3D LUTs** (this page's `[lut]` section, `lut.rs` and `lut.wesl`):
   a preset may name a `.cube` file in the Tonemapping folder, applied after tonemapping
   at a set strength and reloaded live when the file changes on disk.
4. **Stage 4 (#7524)**: per-period / interior overrides for `[tonemapping]` (`exposure`),
   `[bloom]`, `[adaptation]`, and `[atmosphere]`, plus placed `point_lights` scaling on
   `[lighting]` (`lights.rs`).

An in-game preset editor (live sliders over the game, duplicate/save/cancel) together with
single-file preset import and export is a later, separate piece, not part of these stages.
The editor now exists (`engine/nvforever/src/preset_editor/`, #5831), drawn with the tool
kit (docs/design/live-tools.md), including an outdoor **Preview Hour** override (#7524)
that temporarily scrubs the sky and time-of-day lighting without mutating the game
simulation clock or rolling weather and restores the saved clock on reset, interior entry,
or close; single-file import and export are still to come.
