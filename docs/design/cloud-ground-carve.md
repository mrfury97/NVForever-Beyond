# Carved ground shadows under the archetype clouds

A follow-up to #7861 (the cloud rework) and #8079 (weather fades under the volumetric clouds).
Physical lighting with Volumetric clouds on only; both are off by default, and nothing here runs
otherwise, except that the CPU copies the carved map reads (2.8 MiB: Cost and cadence) are built
and kept whenever the archetype maps are baked, which Cloud shadows alone also asks for. The
description of the ground map this builds on is in
[graphics-enhanced.md](graphics-enhanced.md) (*Ground shadows*, under the archetype clouds).

## The problem

[observed in code, 2026-12-15] The archetype march (cloud_archetype_march.wesl
`arch_density_cells`) cuts the fair and broken cumulus out of the 2D percentile maps and then
carves them with the 3D shape volume (cloud_noise.rs, Worley cells of 8,192, 4,096 and 2,048 units
over a 32,768-unit repeat): `c_s = carve.x * carve_k * n_s` against the height profile `d_prof`.
The ground map (cloud_archetypes.rs `compose_shadow_map_lab`) is built from the 2D maps alone: an
optical depth `cov * (0.35 + 0.65 top)` per texel of a 512x512 map over the maps' 280,000-unit
repeat (547 units a texel), `T = exp(-tau opt)`, `tau = 3.55 - 0.90 overcast`. So it is the
low-pass envelope of the drawn clouds: it shades the gaps between the heaps the noise leaves, and a
drawn cumulus has no compact patch of its own. [observed, by the lead in stills: a 3 km vista's
ground 8 % darker in the median at strength 0.6, 14 % at 1.0, no patches.]

[design, the project's user's decision] Each drawn cloud drops its own soft-edged patch: the
ground map takes the same 3D carving the march uses.

## The column the ground sees

[design] For a ground point the sun's ray crosses the cloud slab. The map stores, for each point
`q` of the receivers' plane (the published `plane_height`, the slab's floor), the transmittance of
the straight line through `(q, plane)` along the light, which every receiver that projects to `q`
lies on (sun_visibility.wesl `nvf_cloud_weather` projects along `L` to the plane): `pos(t) = (q,
plane) + t L`, from `t0` where it enters the march's bent shell (`arch_above` 0) to `t1` where it
leaves it (`arch_above` = `H`), `t_i = t0 + (i + 0.5)(t1 - t0) / N`,
`tau_c = sum sigma(pos(t_i)) (t1 - t0) / N` (midpoint rule), with `H` the slab's height
(`domain.y`) and `L.y` held to at least 0.10
as the shadow field holds it, its bearing kept (receivers fade the cloud shadow out under a sine of
0.10 anyway: sun_visibility.rs `CLOUD_FADE_TO`; none is composed at or under 0.02,
`CLOUD_FADE_FROM`, where they show none). `arch_above` along the line is a quadratic in `t`; the
crossings are its rising root (cloud_ground_carve.rs `shell_crossing`), so with no bend `t =
(floor + a - plane) / L.y` and the column is the first cut's flat one for `L.y` at or over 0.10;
under it (between the fade's 0.02 and 0.10) the first cut's tilt was `L.xz / 0.10`, this a unit
vector's on the same bearing (`column_dir`), a reach shorter by under 0.5 %. Sampled along the light, not straight
up, so a tall or leaning heap casts where its body is, displaced down-sun by its height, as the
march's light taps step a straight ray through the same shell. [round 3, the review of 15 Dec
2026: the first cut put each sample at its height over the bent shell but moved it along the light
by its height over the flat plane, off the ray by the shell's drop times the tilt: about 190 units
70,000 units from the camera at noon, 1,000 at a sine of 0.5, 5,800 at 0.10 [estimate, shell radius
4.2e6]. What remains: the midpoint rule over `N` steps; the bend about the camera the composition
started with, where the march bends about each frame's (the drop differs by about `r x c / R`
for a camera moved `c` since: tens of units at 70,000 for a walk's 1,000 units); the march's
uniform of the frame before the job starts.]

`sigma` is the march's own density function in the form its far and light taps use
(`detailed = false`), mirrored on the CPU line for line (cloud_ground_carve.rs `cell_sigma`) and
read from **the march's own uniform** (`CloudArchetypeUniform`, the frame before), so every term
the march has the ground map has, with the same values:

| March term | Mirrored | Note |
|---|---|---|
| the shell's bend (`arch_above`) | yes, the column follows the straight ray through it | 580 units at 70,000 from the camera [estimate] |
| the lean of the tops, the bulge (curl map level 2, `bend`) | yes | the curl map's level 2 kept on the CPU (16 KiB) |
| P, V and the regime (maps' R, G, B, bilinear, level 0) | yes | the regime channel B kept on the CPU (0.5 MiB); the march reads level 0 within 220,000 units of the camera |
| varsize, tufts, varflat (`arch_cloud_form`) | yes | |
| fragments (`arch_frag_cap`) | level 0 instead of the march's level 1 | [approximation: the ring is small and thin] |
| varheight (`arch_cloud_raise`), `top_c` | yes | |
| the height LUT rows 4..7 (the profile's narrowing, softness, wisp) | yes | the 128x8 LUT kept on the CPU, read as the clamp sampler reads it |
| shape noise, its boil (`sun_color.w`), `yshape`, shapewarp, shapemix (second read), carvevar, varcarve | yes | the shape volume kept on the CPU (2.3 MiB with its levels), level 0 (the march's level within about 80,000 units) |
| the carve, the ramp floor, vapour | yes | |
| detail noise, curl on the detail, fringe | no: the detail at its measured mean, as the march's far and light taps take it | the detail's features (4,096 units and less, wisps) are near or under the map's texel; their mean is what a 273-unit texel sees |
| edge ramp (`edge`, `edgetop`/`edgebot`), feather, toe, `core_mod`, the base's ramp, vardens, thinfade | yes | |
| the cells' share beside the deck: `arch_cells_gain` (`(1 - w_deck)` eased to 0 over 0.88..0.95), `cell_base_blend`, no cells from a deck share of 0.95 or where the share is at most 1e-4 | yes | since #8203 (below) |
| the overcast and storm deck's density | no: the deck keeps the envelope's own part (below) | |

Tests pin the mirror: hand-worked values on synthetic inputs, the shader's lines read from its
source (the project's pattern, as for `cell_extinction_share`), and the steps 3 to 5 against
`cell_extinction_share` itself.

### The land's brightness: the column's own transmittance, the mean reported

[design, round 2] The carved column enters the envelope's law as its own transmittance:
`opt = opt_deck + depth x tau_c / tau`, `T = clamp(exp(-tau clamp(opt, 0, 1.25)) inv_ref, 0, 1)`, so
with no deck and no overcast lift `T = exp(-depth tau_c)`, at `depth` 1 exactly what the drawn
column lets through, held at the envelope's floor `exp(-tau 1.25)` (0.012 in fair weather). The
deck's part, `tau` and the lift are the envelope's. The region's mean is reported, not held.

Why not held [observed, round 2, the lead's runs at Primm, noon, NVWastelandClear (amount 0.29)]:
the first cut solved a gain on `tau_c` to hold the envelope's mean; it ran to its cap (1,000) and
still fell short, `mean transmittance 0.820 against the envelope's 0.758` (in play 0.745 against
0.734). At that gain every column with any carved depth is at the floor, so the region's mean is
`1 - 0.988 x` the carved footprint: the footprint was about 0.18 of the ground (0.26 in play),
while the envelope's deficit, 0.242, needs at least 0.245 even when black. The march's clouds
cover less ground than the envelope shades: the noise takes more of the cut than `K_LOSS` assumes
(it records 18 to 62 % for that removal; the cut is made with 1.18 for the fair layer)
[hypothesis that this is the whole cause; the footprint is inferred from the logged mean at the cap]. No gain can hold that
mean; one that ran to the cap made every wisp black. So the ground takes the physics:

- One column by hand, shipped fair look, noon (sine 0.95), slab 26,000, 8 samples 3,250 units
  apart (path 3,420 each) [estimate]: the density scale is in the march's `ground_bounce.w`
  (0.0019 a unit at `dens` 1, the march's own); a cumulus whose top is 0.6 of the slab has five
  samples under its top; through its middle `s3` about 0.6 on average, `2^(-4.8 x 0.4)` = 0.26,
  `sigma` about 5e-4 a unit, `tau_c` about 5 x 5e-4 x 3,420 = 8.6: `T` at the floor (0.012). At
  its rim one or two samples at `s3` about 0.2: `tau_c` 0.5 to 1, `T` 0.37 to 0.6. So a heap's
  shadow is a dark core with a soft rim as wide as its translucent margin, `depth` 1 the scale that
  means "what the cloud lets through" (the units: extinction a world unit times world units of
  path; checked against the hand-worked synthetic column in the tests).
- The land's mean brightness rises where the clouds' footprint is under the envelope's shaded
  area: in the logged fair sky the region's mean transmittance from about 0.76 to about 0.82 or a
  little more (the rims are lighter than the floor), so the land's mean `K` at strength 0.6 from
  0.855 to about 0.89 to 0.90: about 4 to 6 % brighter on average, with the gaps fully lit and the
  patches as dark as before or darker [estimate from the logged means]. In play (0.745 against
  0.734) about 1 %. Each composition's log line gives both means; the light in the air's
  reference (`texel_mean`) follows the image's mean as it always has.
- [observed, round 3: Primm, noon, NVWastelandClear, frozen clock, the lead's run of 15 Dec 2026]
  The first carved map: `mean transmittance 0.903 against the envelope's 0.769`; in the stills at
  strength 0.6 the ground's median brightness rose from 94 to 103 of 255 at noon and from 100 to
  106 at 16:00, and the envelope's one broad shaded region became separate patches with lit ground
  between. [design: chosen by the contributor on 15 Dec 2026 from stills at 0.6, 0.8 and 1.0]
  The brighter land under fair skies is accepted as accurate (the ground sees what the drawn clouds
  let through): a known and intended change, not a regression.
- The aid `NVF_PLAY_DEBUG_CLOUD_GROUND_DEPTH` (0.25 to 4, dev-aids builds) scales `tau_c` for a
  ladder (thicker patches with harder rims, or thinner); the shipped value is 1.

### Strength

[design: chosen by the contributor on 15 Dec 2026 from stills at 0.6, 0.8 and 1.0] The archetype
ground map ships at strength **0.8** (his eye preferred 1.0; 0.8 chosen to be safe):
cloud_ground_carve.rs `ARCHETYPE_STRENGTH`, read through `archetype_strength()` by
cloud_shadows.rs `override_archetype_cloud_shadows`, which no longer takes the producer's
strength. The flat cloud layers keep their 0.6 (cloud_shadows.rs `STRENGTH`).

- One strength for the whole published map: the carved region, the envelope beyond it and the
  envelope alone (before the first carved map lands, after a snap, under a deck alone, or with
  `NVF_PLAY_DEBUG_CLOUD_GROUND=envelope`). The published output has one strength, so the blend
  band cannot step in strength, and when the carved map lands after a load a player sees the
  envelope at 0.8 turn into the patches at 0.8 (a change of pattern, a few percent brighter on
  average in fair weather, no change of strength).
- So the overcast and storm decks drawn by the archetype march shade the ground at 0.8 too (a deck
  whose transmittance is 0.05 takes `K` 0.24 where it had 0.43) [design consequence, not seen in
  stills yet: one overcast still at 0.6 against 0.8 is owed]. If that reads too dark the
  alternative is a strength that follows the cells' weight, `0.6 + 0.2 x (w_fair + w_broken)`,
  smooth through a fade and still one strength a frame.
- Where the archetype march hands the slot back to the flat layers (the amount at the march's cut)
  the archetype strength has faded to 0 with `drawn_share` already; at the other handovers
  (indoors, the row off) the strength steps from 0.8 to 0.6 with the map, as the map itself does.
- The aid `NVF_PLAY_DEBUG_CLOUD_GROUND_STRENGTH` still overrides it in dev-aids builds.

### Worked numbers of the first cut, fair weather at amount 0.25 [estimate by hand, kept for the record; superseded by the section above: the mean is no longer held]

- The cut: `t = 1 - 0.25 x 1.18 = 0.705`, window 0.30; the envelope covers 0.295 of the map, its
  `cov` about evenly 0..0.98 over it, its top factor `0.35 + 0.65 top` about 0.71 on average.
- Envelope: the darkest texel `opt = 0.983 x (0.35 + 0.65 x 0.92) = 0.932`, `T = exp(-3.55 x 0.932)
  = 0.037`, so `K = 1 - 0.6 (1 - T) = 0.42` at the flat layers' strength 0.6 (0.04 at 1.0); mean
  `T` over the map about 0.83, so the land's mean `K` about 0.90 (10 % darker; the lead measured
  8 % in the median).
- Carved: the same mean deficit (0.17) on about 0.25 of the map: a patch's mean `1 - T` about
  0.68 (`T` 0.32, `K` 0.59 at 0.6), its core at the clamp, `T = exp(-3.55 x 1.25) = 0.012`,
  `K = 0.41` at 0.6 (0.21 at the aid's 0.8, 0.01 at 1.0), and the ground between the patches at
  `K = 1` where the envelope had it grey. So at 0.6 a core is no darker than the envelope's
  darkest point (the strength caps it at 0.4); much more of each patch reaches it, and the gaps
  open. Whether 0.6 reads strongly enough is the user's call: the strength aid below makes the
  ladder.

## The map

[design] One image, the same mapping every reader already has: `uv = hit.xz / 280,000 + drift`,
repeating (`uv_scale`, `uv_offset`, `plane_height` exactly as the envelope's). So no reader
changes: the surfaces (sun_visibility.wesl `nvf_cloud_weather`, which the water, the grass and
every lit surface import), the light in the air (medium_air_grid.wesl `air_cloud_weather`,
medium_air_local.wesl `sample_cloud_haze`, and the grid's mean `texel_mean`) all read the image
they are given. The cloud IBL and the shadow field read the archetype maps, not this image.

- 1024 x 1024 R8 over the maps' repeat: 273 units a texel, half the envelope's 547 [design: the
  smallest lobe, 2,048 units, is 7.5 texels; 2048 texels a side would be 4 MiB an upload].
- A region of 512 x 512 texels (140,000 units) about the anchor (below) is carved; the rest of the image is
  the envelope (the 512 map, bilinearly to 1024), so far land keeps exactly today's shadows; a band
  of 32 texels (8,750 units) at the region's edge blends from carved to envelope. The two means
  are not the same (the mean is reported, not held: "The land's brightness" above): in fair
  weather the carved region is lighter, so across the band the land's mean brightness falls as the
  pattern turns soft, from the carved region's to the envelope's (the logged 0.903 against 0.769:
  `K` about 0.92 against 0.82 at strength 0.8), over 8,750 units at least 43,750 units from the
  camera [estimate from the logged means; not seen in stills, hypothesis that aerial perspective
  hides it there].
- **The anchor** (`region_anchor`): the point of the plane the ground around the camera reads, the
  camera's position projected along the light to the published plane, `cam.xz + L.xz (plane -
  cam.y) / L.y` (the receivers' own expression, sun_visibility.wesl `nvf_cloud_weather`), the
  light's sine held at 0.10 as the column holds it (`LY_MIN`, `column_dir`), the camera's own x, z
  when it is at or above the plane. The map's texels are points of the plane (a receiver at `P`
  reads `P.xz + L.xz (plane - P.y) / L.y`), not of the ground, so the ground at the camera reads the
  map `(plane - ground) cot(e)` toward the sun from the camera's x, z: 23,500 units over the ground
  (fair weather) is 87,700 units at 15 degrees, beyond the region's full-weight half-width, and a
  raised plane multiplies it (Highest by 3.6). [observed in the code, 15 Dec 2026, from a review;
  not seen in a still] Until then the region was centred on the camera's own x, z.
- Recentred, in whole texels of the map's own lattice, when the anchor's map position is more than
  64 texels (17,500 units) from the region's centre: the carve is fully there at least 160 texels
  (43,750 units) from the anchor in every direction, about 61,000 typically; around the camera
  that holds for what the ground near it reads (a receiver `dy` under the camera reads `dy cot(e)`
  from the anchor, toward the sun). The texels sit on the
  clouds' own lattice (map coordinates), so moving the region resamples nothing: nothing swims.
- Glued under the clouds between compositions by the drift alone (`uv_offset`, as before): the
  2D maps move by exactly it; the noise moves with `wind`, which differs from the maps' drift only
  by `daylayout`'s own 13,500 units a game day (about 4.7 units a second at timescale 30).
- Beyond the region the envelope (not a constant). [known limit, hypothesis that it is not
  readable] The image repeats every 280,000 units, so the carved region's copy lies one repeat
  away, under clouds of the same map but other noise.
- Under a deck alone (the fair and broken weights at or under 0.05, a deck share of 0.95 or more,
  where the march evaluates no cells since #8203) the carved map is not made and the envelope image
  is published exactly as before.

## Cost and cadence

[estimate, not measured] A column takes `N` samples, 8 at a high sun and up to 16 at a low one
(`N = clamp(ceil(H cot(e) / 4,096), 8, 16)`: at most 4,096 units between samples along the ground,
half the largest lobe, so a heap's shadow is not cut into copies, while 16 samples are enough:
`H cot(e) / 16`, so for a slab of 26,000 units above an elevation of about 21.6 degrees; under it
the spacing grows to about 16,200 units at the least sine of 0.10, twice the largest lobe, where a
heap's shadow can show in pieces [the 16 cap is a cost bound; hypothesis that the low sun's long,
faint shadows hide it]); clear-sky samples stop after the
2D maps' read (about 40 ns), cloud samples read the LUT, the lattices and the shape volume once or
twice (about 0.3 to 0.5 us). At amount 0.25 to 0.5, about 2 us a column: 262,144 columns, about
0.5 s of one thread, on 4 worker threads (half the machine's, at most 4) about 0.13 s, plus 10 ms
for the 1M-texel upsample.

[observed 15 Dec 2026, an RTX 5070 Ti machine with three games running at once] At 07:00 (16
samples a column) one carved composition took 301 ms on 99d3bf0a48 (the region's anchor; 334 ms on
the head before it); at 12:00 114 to 176 ms.

- Off the main thread always: the carved map is a second job on the compute pool, one at a time.
  The first map after a load or a snap is the envelope, composed at once as before; the carved one
  follows as soon as its job lands (about 0.15 s later).
- A snap (ForceWeather, a wait or sleep, a fast travel, an interior exit, a load), the march
  stopping, the cloud shadows switched off or nothing published, an interior: the carved map is
  forgotten (`CarveSchedule::reset`, a new epoch) and the envelope published until a new one lands.
  A composition in flight then is not dropped: it is one synchronous block on the compute pool
  (with its own row threads) that dropping its task cannot stop, so it runs to its end, nothing
  else starts meanwhile, and it is discarded when it lands (its epoch is gone). Nothing starts on
  the frame of the snap either: the march's uniform is set in `PostUpdate`, so the one read that
  frame in `Update` is still the old weather's, place's or clock's; the first starts the frame
  after. [design, the review of 15 Dec 2026: the first cut dropped the task, so repeated snaps ran
  several at once, and started at once with the pre-snap uniform.]
- A composition that panics (its row workers' among them) stops unwinding at a `catch_unwind` on
  the compute pool: it does not come back on the main thread, the game goes on with the envelope
  alone for the rest of the run, and the override logs one warning (`cloud shadows: a carved ground
  map composition failed; ...`). However the finished job is taken, by the carve's own poll or by a
  forget (a snap, the carve off, the sun under the fade, the march stopped), its result is looked at
  in one place (cloud_shadows.rs `CarvedGround::poll`, `finished`): a failure ends the carve either
  way, a good map taken by a forget is discarded. [design, an outside review of 15 Dec 2026: the
  forget had discarded a finished job unseen, so a failed one consumed there let the carve be tried
  again.] It is not silent: the process's panic hook (crash.rs `set_hook`)
  runs before the unwind is stopped, twice (for the row worker's panic, then for
  `std::thread::scope`'s re-panic on the pool thread), and each time writes a crash report (or keeps
  the one already written under the same name), logs `error!("panic on thread ...")` and prints
  `thread ... panicked` to the console, which fails a smoke run; the session's report ends as
  `panic` (reports/mod.rs `finish_earlier`: a crash report makes it one even when the game went on).
  [design, later option, not done: a guard the hook honours around the composition, as
  `nvf_assets::guard` does for a broken file, so a caught carve panic logs a warning only.]
- Under a frozen scroll clock (`NVF_PLAY_DEBUG_CLOUD_PHASE`, the still scripts) the atmosphere
  snaps on every frame (`CloudAtmosphereState::step`), so in round 1, forgotten on every snap, no
  carved map ever landed (`carved 0 composed`). It is forgotten on a snap for a change only
  (`CloudAtmosphereState::snapped_by_change`: the first step, an interior exit, a clock jump, an
  instant weather change), the same as every snap with the clock running; under the frozen clock
  the clouds stand still and the carved map composes and stays as in play [observed bug, round 2;
  fixed in code, not yet run].
- After a load the first carved composition starts the frame after the last snap, once the
  envelope, the march's uniform and the camera are all there, and lands one composition later
  (about 0.13 s); the lead saw it about 2 s after the envelope, which the load's own snaps explain
  (each discarded the job in flight) [hypothesis].
- Composed again every 2.0 s (`CARVE_SECS`) [design: the march's carve changes in the clouds' own
  frame by the boil (`0.72` units a second of the cloud clock plus the weather's drift x 7,560),
  the bulge field sliding through the clouds at 0.67 x the wind (about 140 units a second: the
  shapewarp moves a heap's lobes by up to 6,000 units as it passes) and the sun (at 30 degrees the
  in-slab offsets move by about 110 units a second at timescale 30); 2 s keeps each within about a
  texel], at most 1.0 s after a new envelope lands (a weight or the cover moved 1/64) or the region
  recentres, and never sooner than `GROUND_RECOMPOSE_SECS` after the last start. A region with
  nothing to carve waits the 2 s too. Not composed again when every input is the last
  composition's (the envelope, the region, the march's uniform and the column's geometry: a frozen
  scroll clock with the camera and the sun still), nor with the sun at or under the receivers'
  fade (a sine of 0.02), where the carved map is also forgotten, so the one composed at sunset
  (with that hour's envelope in it) is not left published; the envelope until the first carve
  after the sun is up again. A forget also takes a composition that has finished but was not
  polled (the carve off, the march stopped) and discards it, so its buffers are not held (one that
  failed still ends the carve, above). The
  carved shape lags the march by at most 2 s plus a composition. Upload:
  1 MiB every 2 s (the envelope's 256 KiB as before).
- Memory: 2.8 MiB of CPU copies (the shape volume, the regime, the LUT and the curl map's level),
  built and kept with the archetype maps' bake whenever it runs (Volumetric clouds or Cloud
  shadows on, Physical lighting or not), used only by the carved map; the 1 MiB image on both
  sides; about 4 MiB of job buffers while one runs (the 1 MiB map and the region's 512 x 512
  texels of three floats, 3 MiB).
- Logged: the first envelope and the first carved composition of a run with their times
  (`cloud shadows: first ground map composed in <ms> ms (the envelope, 512x512)`, `cloud shadows:
  first carved ground map composed in <ms> ms on <w> workers (1024x1024, region 512x512, <n> samples a column,
  depth scale <d>, mean transmittance <m> against the envelope's <e>)`), the switch of the published map
  (`cloud shadows: the ground map carved by the clouds' shape noise near the camera ...` and back,
  `... is the envelope of the archetype maps alone`), and at exit one line counting both kinds:
  count, mean and worst, and the carved maps' rate a minute of the run's real time, then the carved
  compositions that found nothing to carve (`cloud shadows: ground map summary: envelope <n>
  composed, mean <ms> ms, worst <ms> ms; carved <n> composed (<r> a minute over <s> s), mean <ms>
  ms, worst <ms> ms; <n> with nothing to carve, mean <ms> ms`; cloud_ground_carve.rs
  `report_ground_compose`, in `Last`) [the maintainer's review of #7861 asked for the compose time].

## Aids (dev-aids builds only, through `crate::dev_aids::var`)

- `NVF_PLAY_DEBUG_CLOUD_GROUND=envelope`: the old map, never the carved one (before/after
  stills). Any other value, or none: carved.
- `NVF_PLAY_DEBUG_CLOUD_GROUND_DEPTH=<0.25..4>`: the scale on the carved columns' optical depth
  (1: the march's own), for a ladder of patch thickness.
- `NVF_PLAY_DEBUG_CLOUD_GROUND_STRENGTH=<0..1>`: the archetype ground map's strength (both maps),
  in place of its shipped 0.8 (`ARCHETYPE_STRENGTH`; the flat layers' 0.6 stays theirs); for a
  ladder.

## Readers

| Reader | Gets |
|---|---|
| Surfaces (sun_visibility.wesl `nvf_cloud_weather`; water, grass and lit surfaces through it) | the carved image, same mapping, unchanged code |
| Light in the air, grid (medium_air_grid.wesl `air_cloud_weather`) | the same image and mapping |
| Light in the air, local lights (medium_air_local.wesl `sample_cloud_haze`) | the same image (`AirState::cloud_view`) |
| The air's reference mean (medium_air_grid.rs `texel_mean`, `cloud_mode.y`) | the image's mean (the region's a few percent above the envelope's in fair weather; logged) |
| Shadow field, cloud IBL, sky mirror | not this image (the archetype maps), unchanged |
| Flat layers' ground map (no archetype march) | unchanged, never carved |

## Tests and smoke

- cloud_ground_carve.rs: `the_cell_density_matches_a_column_worked_by_hand` (every step of the
  density on flat synthetic inputs, worked in its comment, and steps 3 to 5 against
  `cell_extinction_share`), `a_column_integrates_along_the_light`,
  `a_cloud_shades_the_ground_away_from_the_sun` (a strip of cloud under a slanting sun: the side
  away from the sun shaded, the sun's side not), `the_column_crosses_the_bent_shell_on_its_ray`,
  `the_mirror_follows_the_marchs_lines` (the march's lines read from its source),
  `a_texel_takes_the_columns_own_transmittance`, `the_region_recentres_with_hysteresis`,
  `the_carved_schedule_follows_its_cadence`, `nothing_starts_on_the_frame_of_a_snap`,
  `a_composition_of_an_epoch_gone_by_is_discarded`, `nothing_is_composed_again_for_nothing`,
  `the_column_samples_on_its_ray_under_a_bend` (a thin layer in one strip under a shell of radius
  1e6: shaded where the ray meets the dropped layer, not where the first cut put it),
  `the_carve_follows_the_cloud_height_row` (the raised plane, below: "Cloud height (#8151) merged
  in"),
  `the_region_follows_where_the_ground_reads_the_map` and
  `the_ground_under_the_camera_reads_the_full_carve`, `the_columns_are_traced_about_a_distant_anchor`,
  `the_column_finds_the_bent_slab_far_from_the_camera` (the region's anchor, below),
  cloud_shadows.rs `the_carved_map_is_held_on_a_snaps_frame_in_source_order`,
  `a_failed_carve_taken_by_a_forget_still_ends_the_carve`,
  `the_aids_parse` (cloud_archetypes.rs: `a_frozen_clock_snaps_every_frame_but_only_a_change_counts`),
  and
  `the_carved_map_has_harder_patches_and_the_envelope_beyond` (the baked maps and noise, fair
  weather at 0.25, a 192-texel region: more edge per unit of shade than the envelope's over the
  same texels, the envelope outside). The measure is the mean absolute step between neighbouring
  texels over the mean shade `1 - mean T` (1/texel, the inverse of the shade's length scale: a disc
  of even shade D texels across gives 4/D), which does not follow the mean: the drawn heaps' own
  compact patches with lit ground between against the envelope's broad soft shade. [design, round
  2] It replaced a larger variance than the envelope's, written while the gain held the region's
  mean: with the mean reported, not held, the carved region is lighter than the envelope in fair
  weather, and a field in `lo..1` with mean `m` has a variance of at most `(1 - m)(m - lo)`
  (Bhatia-Davis), so a carved mean over about 0.86 (its floor 3/255) could not reach the
  envelope's 0.118 there however hard its edges [observed: the old check failed, 0.074 against
  0.118].
- Smoke `cloud-ground-carved` (Goodsprings at noon, NVWastelandClear, `physical-pbr,
  volumetric-clouds,cloud-shadows`): the envelope's first composition, then the carved one, the
  switch, the exit summary; `cloud-ground-carved-frozen`, the same under a frozen scroll clock.
- Stills [to take]: fair weather from a height with the sky and the ground in one frame, the
  envelope (`NVF_PLAY_DEBUG_CLOUD_GROUND=envelope`) against the carved map at the same view and
  clock (`NVF_PLAY_DEBUG_CLOUD_PHASE`), and a strength ladder
  (`NVF_PLAY_DEBUG_CLOUD_GROUND_STRENGTH` 0.6, 0.8, 1.0).

## #8203 merged in

Upstream #8203 ("Clouds: cut heavy-overcast and transition GPU/CPU cost") was merged into this
branch at its head 7b67929397 (15 Dec 2026). What it asked of the carve, done:

- **The mirror follows the march's cell cutoff** (cloud_ground_carve.rs). `CELLS_OFF_AT` is the
  march's `ARCH_CELLS_CUT`, 0.95 (was 0.995), with `CELLS_FULL` 0.88 (`ARCH_CELLS_FULL`; both now in cloud_archetypes.rs beside `cells_ease`);
  `cells_share` is `arch_cells_gain` times the base's blend, `(1 - w_deck)(1 - smoothstep(0.88,
  0.95, w_deck))`, still 1 at or under the deck cut; and `cell_sigma` returns 0 where that share is
  at most 1e-4 (`CELLS_SKIP`, the march's `cell_w > 1e-4`: the march then skips the cells, so their
  density is 0, not the share times it, as the draft of this note had it). The carve's gate,
  `CELLS_CUT = 1 - CELLS_OFF_AT`, is now 0.05 of the fair and broken weights: nothing is carved from
  a deck share of 0.95, where the march draws no cells. `the_mirror_follows_the_marchs_lines` pins
  the march's new lines; `the_archetype_map_ships_at_its_own_strength` checks the share at 0.9
  (0.080175 at 5,000 units up, was 0.1) and none from 0.95.
- **The ground map's loop** (cloud_archetypes.rs): #8203's structure (`par_rows` over the rows,
  the hoisted terms, `smooth_field_xy`, the histogram after the loop, its one-worker path) under
  this branch's `compose_ground_envelope`, `compose_shadow_map_lab` its wrapper. A texel of the
  pass is `[transmittance, opt - cells_opt]`, split after it (the deck's depth kept only with a deck
  layer in play); `par_rows` stays `pub(crate)`. The bytes are those of either side.
- **The picture changes under a heavy deck, as #8203 meant**: the drawn cells, and with them the
  carved columns, thin to none over a deck share of 0.88 to 0.95 (at 0.9 to 80 % of their share
  before); from 0.95 the ground map is the envelope alone. Fair weather (a deck share under 0.88)
  is unchanged; no number measured in this note was taken under a deck that heavy (all in fair
  weather, amount 0.25 to 0.29), so none was measured before #8203 in a way the cutoff moves.
- **The envelope's cells take the same ease** [design, after the review of the merge]: the
  envelope's 2D cell term (`compose_ground_envelope`, with and without the lab) is scaled by
  `cells_ease(w_deck) = 1 - smoothstep(0.88, 0.95, w_deck)` (cloud_archetypes.rs, the one
  definition the carve's `cells_share` takes too) and not computed from 0.95. Without it the
  envelope was the one reader of the cells that ignored the cutoff: the shadow field
  (cloud_shadow_field.wesl) and the cloud light (cloud_ibl.wesl) scale the cells' density by that
  ease, the march draws none from 0.95, and the ground map kept 2D cells of weight `w_fair +
  w_broken` under a sky that showed none. Worked out by the review: at the cutoff the carve turned
  off and the envelope's cells (weight 0.05) came back in one frame, up to about 13 % less light
  where they cover, once per crossing, with the carved region (cells thinning from 0.88) parting
  from the envelope beyond it over the band. **This changes the envelope's bytes for a deck share
  over 0.88 only**: the ground between the deck's own shade is lighter there, none of the cells'
  shade from 0.95; up to 0.88 the bytes are bit for bit those before (the ease is exactly 1).
  Tests: cloud_archetypes.rs `the_ground_maps_cells_ease_out_under_a_heavy_deck` (the bytes against
  the map as it was at deck shares 0.5 and 0.88, the cell term scaled at 0.92, gone at 0.95 and
  0.97), cloud_ground_carve.rs `the_ground_map_is_continuous_across_the_cell_cutoff` (just under
  0.95 the carve lands empty and the envelope shown agrees with the one at 0.95 within 0.02 at
  every texel of the region, 2D cells included).
- **The deck's depth the carve takes** is tested on its own: `the_decks_depth_gives_the_maps_bytes`
  (cloud_archetypes.rs; a deck alone with the relief on, every byte from `deck_opt` at the same
  texel, the relief making a transposition show), and `the_mirror_follows_the_marchs_lines` pins
  `arch_deck_share`'s body and the deck cut (`if w_deck <= ARCH_DECK_CUT {`).
- **The envelope's threads**: #8203 composes its rows on up to 8 threads when a lab term is on
  (one without). Composed off the main thread on the compute pool (cloud_shadows.rs, the
  `Start` path) it now takes the carve's cap instead (`carve_workers`, half the machine's, one to
  four), so the two jobs beside the game's own threads keep to it; on the main thread
  (`ENVELOPE_WORKERS`, 8) as #8203 has it. The bytes do not depend on the count
  (`the_ground_map_does_not_depend_on_its_worker_count`).
- **The carve's gate reads the drawn uniform's weights** (cloud_shadows.rs
  `override_archetype_cloud_shadows`), the ones `cell_sigma` reads, not the atmosphere's (a frame
  ahead of them), so the carve is on exactly while the march it mirrors has cells to draw.
- Not followed, as before #8203 too: the envelope takes not the march's deck scale between 0.95
  and 0.995 (`mix(w_deck, 1, smoothstep(0.95, 0.995, w_deck))`); its deck is the shaders'
  `arch_deck_gain` share (`ground_deck_weights`).

**The timing commit on that head** (fde7681c5e, "Clouds: log the archetype ground map's compose
time", on a base before #8079's off-thread schedule): it times the composition and the write to
the image on the main thread (`ArchetypeComposeTimes`, a first line and a summary when the map
leaves the slot and at exit). This branch times the envelope and the carved map on and off the
thread (`GroundComposeStats`, `report_ground_compose`). Kept both, the envelope is counted twice
under two names. When both meet: one resource, this branch's (it covers both maps and the compute
pool), taking from that commit the write time and the summary when the map leaves the slot.

## Cloud height (#8151) merged in

Upstream #8151 (the Cloud height row, head c21bba6895) came in through `cloud-transitions-5492-fix`
(#8079), merged into this branch on 15 Dec 2026. The row raises the archetype slab's base by
`raise = (factor - 1) x 20,000` over the weather's lift (cloud_archetypes.rs `archetype_plane`; 0 at
Default, where every value below is the one of before bit for bit). The carve's heights after the
merge, each the march's:

- **The plane the columns are traced from** (`ColumnGeom.plane_y`) and **the published plane** are
  one value, `archetype_shadow_plane(base_plane, total_lift, raise)` (cloud_shadows.rs
  `override_archetype_cloud_shadows`; it was `base_plane + total_lift`, the un-raised plane, which
  would have put the carved map, the envelope and the receivers' plane under clouds standing higher).
- **The slab's floor** (`domain.x`) and **the bend's radius** (`domain.z`, from the whole height over
  the reference) come from the drawn uniform (`drawn_uniform()`), which `update_cloud_archetype_uniform`
  fills from `archetype_plane` with the raise, as the march reads them; the mirror's `above`
  (`cell_sigma`) and `shell_crossing` read those two, so they follow by themselves.
- **The slab's thickness** (`domain.y`, `slab_height`) and the column's samples (`steps_for` of it):
  the row does not move them.
- **The lift**: the atmosphere's `total_lift` for the plane, the same value the uniform's lift is.
- **The envelope** has no height of its own (map space); it is placed at the published plane.

`the_carve_follows_the_cloud_height_row` (cloud_ground_carve.rs) pins it: with High's raise the plane
traced from equals the slab's floor at the camera, the column in the plane's coordinates is the one at
Default (within 1 %), the receiver that projects onto a point through the raised plane reads the
march's own ray from it, the place the un-raised plane would have shaded is clear under the raised
clouds, the job's inputs change with the raise, and the override hands the raised plane to the carve
and publishes it.

**During the row's ease** (1.5 real seconds, the raise moving every frame) nothing is recomposed for
the height as such: the override publishes the new plane each frame it moves (a plane change
publishes), so the envelope and the carved map shown are re-placed on it at once. That is right
to first order because the plane and the slab rise together: in the plane's coordinates a column
meets the same cells but for the bend, whose radius changes with the height. With the region about
the anchor (`h cot(e)` from the camera, "The region's anchor") the bend's drop `d^2 / 2R` there is
large: at Highest's radius (about 1.06e6) 9,800 units at 30 degrees and 46,000 at 15, against 2,800
and 13,000 with Default's radius at the same distances, so a map composed mid-ease is off by
thousands of units there until the next one lands. On the ground the shadow moves away from the sun by the raise times the light's
cotangent, as the raised clouds' does. The job's inputs (the uniform and `ColumnGeom`) change with the
raise, so the next carved composition comes at the usual cadence (`CARVE_SECS`; under a running clock
the drift changes them every frame anyway). A height change is not counted as a snap [design]: a snap
forgets the carved map and shows the envelope until the next one lands, a visible change for a map
that stays right. Known limits [hypothesis, read from the code, not looked at]: the drawn uniform read
in `Update` is the frame before's, so a composition started during the ease traces from this frame's
plane through the frame before's slab, one frame's step of the ease apart (at most about 1,000 units
from Default to Highest at 60 fps, the shadow about 750 units off at a sun of 53 degrees, until the
next composition; the weather's lift has the same one-frame gap, smaller); and the region follows the
point of the raised plane the ground around the camera reads ("The region's anchor", below), which
the ease sweeps: from Default to Highest by `60,000 cot(e)`, about 34,600 units at 60 degrees (within
the full-weight margin), 104,000 at 30 and 224,000 at 15 in 1.5 s. The region follows it by
recentres at most one a second (`CARVE_FOLLOW_SECS`), so at a low sun it lags and the player's
ground reads the envelope from about 0.4 s into the ease (at 15 degrees; 0.7 s at 30) until up to
about a second after it ends (the follow, plus a composition of 0.1 to 0.3 s). The schedule is not
changed for it.

## The region's anchor

A review read from the code (15 Dec 2026) that the region was centred on the camera's own x, z
while the receivers read the map where their ray toward the sun crosses the plane; the code agrees
(the map's mapping is of the plane, `ColumnGeom`'s `q` is a point of the plane, and the region's
centre was `camera_texel(cam_xz)`). With the anchor ("The map") the ground under the camera reads a
texel the carve covers at full weight with 64 texels to spare at 15, 30 and 60 degrees of sun, at
Default and at Highest (`the_ground_under_the_camera_reads_the_full_carve`; before, it left the
full-weight region under a sun of about 28 degrees at Default and about 62 at Highest).
`the_region_follows_where_the_ground_reads_the_map` pins the anchor (a low sun, a raised plane, the
held sine, a camera over the plane). The columns are traced from the texels' own points about the
anchor (`CarveJob.anchor`; the repeat of the map nearest it, so an offset past the map's 280,000
units wraps as the receivers' lookup does); the bend stays about the camera, as the march's.

[estimate] The anchor moves with the sun: `(plane - cam.y) de / sin^2(e)` with `de` at most 2 pi a
game day (0.0022 radians a real second at timescale 30). Over fair weather's 23,350 units at
Default: about 70 units a second at 60 degrees, 200 at 30, 760 at 15 and 5,100 at the held sine (5.7
degrees, under which it stops); at Highest (83,350) 240, 730, 2,700 and 18,000. A recentre (the
anchor 17,500 units off the centre) then comes every 4 minutes to 23 s at Default between 60 and 15
degrees, every 70 to 6.5 s at Highest, and down to about once a second at Highest near the held
sine; the camera's own height moves it too (`cot(e)` units a unit). Each is followed at the usual
`CARVE_FOLLOW_SECS` (1 s) after the last start, so the compositions stay at most one a second, as
for a camera that moves; between the recentre and the new map landing the anchor goes on at most
about 18,000 units more, inside the 61,000-unit full-weight half-width. The light and the plane are
already in the job's inputs ("unchanged"), so the anchor needs no key of its own: a camera that only
rises moves the region only by a recentre, and the texels' points do not depend on the anchor
otherwise. Under the receivers' fade (a sine of 0.02) nothing is composed, as before.

A camera at or above the plane (a free or photo camera) takes the height from the worldspace's
ground reference (the plane's base less its height over it, `base_plane - plane_above_ground()`), so
the region follows the ground under it, not its own x, z (`region_anchor`'s `ground_y`; tested in
`the_region_follows_where_the_ground_reads_the_map`). `the_columns_are_traced_about_a_distant_anchor`
pins the columns' base: with the anchor a repeat (280,000 units) from the camera, every full-weight
texel holds `column(q)` for its point of the plane nearest the anchor (the bend about the camera
taken there), and the point nearest the camera would give another map.

**Far from the camera the column still finds the slab** [worked out 15 Dec 2026; pinned by
`the_column_finds_the_bent_slab_far_from_the_camera`]. A receiver on the ground reference under the
camera has its ray meet the bent floor where `d tan(e) = H - d^2 / 2R`; with `R = 420,000^2 / 2H`
(`archetype_plane`) that is `d = 420,000 (sqrt(T^2 + 4 H^2) - T) / 2H`, `T = 420,000 tan(e)`. Fair
weather, Default (H 23,500): 13,540, 40,330 and 84,180 units out at 60, 30 and 15 degrees; Highest
(H 83,500): 47,590, 130,640 and 223,430. The flat plane's crossing, where `q` and the anchor lie,
is farther (Default 13,570, 40,700, 87,700; Highest 48,210, 144,630, 311,630), so the floor has
dropped under the plane at `q` (by `d^2 / 2R`, 45,970 at Highest and 15 degrees, more than the
26,000-unit slab: the whole segment then lies behind `q`), and `shell_crossing` finds the entry
behind `q` (`t0 < 0`), on the receiver's own ray. The floor meets the reference's horizontal at
420,000 units, so every rising ray from the ground meets it: there is no distance at which the carve
loses the slab. The column is the receiver's own ray through the march's density, so it meets the
cells the drawn clouds have there. Two differences remain [read from the code, not measured]: the
carve reads the maps' and the shape noise's first level where the march, beyond 220,000 and about
80,000 units from the camera, reads coarser ones (the same cells, less detail); and the envelope
beyond the region places a cloud straight over its point of the flat plane, while with the bend the
ray meets it up to 88,000 units nearer the camera (Highest, 15 degrees), so across the band the
carve and the envelope disagree about where the far clouds are. Not changed.

Known limit, under the held sine [read from the code and worked out, 15 Dec 2026; not seen in a
still]: the anchor holds the light's sine at 0.10 (`LY_MIN`, the column's floor) but the receivers
do not (sun_visibility.wesl `nvf_cloud_weather`), and their fade, `smoothstep(0.02, 0.10, sine)`,
keeps most of the shadow under it (0.84 at a sine of 0.08, 0.96 at 0.09, half at 0.06). So the
ground at the camera reads the map `(cot_raw - cot_held) h` beyond the anchor (`cot_held` = 9.95).
At Default (`h` about 23,350) that passes the 43,750 units the carve guarantees at a sine of about
0.084 and leaves the region (70,000 units) at about 0.077; at Highest (about 83,350) it leaves the
guaranteed full weight under about 0.095. The sine falls at most 0.0022 a real second at timescale
30 (less at the Mojave's latitude), so at each dawn and dusk the player's ground shows the envelope
for at least about 11 s (Default) to 16 s (Highest) to where the fade has half the shadow, and 29 to
34 s to the fade's end: roughly 10 to 35 real seconds. Not changed for it.
