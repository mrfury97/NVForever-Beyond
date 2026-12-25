# The shader that reads a bounce light volume (#3009)

An interior's bounced light is to come from a small 3D texture, a grid of points in the room's
air, in place of a part of the flat ambient light. This note is about the shader that reads such a
texture (the bindings, the read, the light made of it and the surfaces that take part) and about
how a texture gets to it. **Built: the shader and its bindings, and what uploads and binds a
texture. Nothing in the game asks for one**: there is no setting and nothing to see; a developer aid
binds one made by hand. It is home-grown: no vendor's, engine's or library's global illumination is
used. All of it is ours [design], none of it is a claim about the original game.

## The bindings

A view that has bevy_pbr's component `NvfRtgiVolumeBindings` (`engine/vendor/README.md`) has three
bindings more in its mesh view bind group, for the fragment stage: 47, a uniform; 48, a filterable
float 3D texture; 49, a filtering sampler. Its pipelines have the key bit
`MeshPipelineKey::NVF_RTGI_VOLUME` (30), its layouts `MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME`
(20). Both come from that one component, so they agree. No shader def follows from the bit: a
material that reads the bindings pushes `NVF_RTGI_VOLUME` itself.

The uniform is 112 bytes (`rtgi_volume.wesl` `NvfRtgiVolume`):

| Row | xyz | w |
|---|---|---|
| origin | the first point that is not of the shell, in Bevy's world and game units | 1 / spacing |
| dimensions | W, H, D, the points without the shell | how far a read is moved off the surface |
| atlas | 1 / the texture's sides | D + 2, a slab's texels along z |
| fit | pay, least, thin | pull |
| light | b, g, share | F8 view |
| direction | directional spill strength in x | remaining row padding |
| sky | on (0 a room's volume, 1 the exterior window's), strength, 0 | 0 |
| physical | floor, gain (Physical lighting, `nvf_rtgi_physical`), 0 | 0 |

The pronounced look experiment takes `NVF_PLAY_DEBUG_RTGI_DIRECTION` from 0 to 1 (default 0).
[design] After fitting the room, this scales each surface's RGB bounce by its irradiance
relative to the filtered constant RGB moment. At strength 1 the scale is bounded to
0.5–1.5. An isotropic field keeps its irradiance exactly. This display adjustment can
shift the sampled room's mean because the fit precedes it. Both the direct-light expression
and the ambient-removal factor keep their fitted inputs.

## The texture

Four slabs one after another along z, each W x H x D points with one texel of zeros all around, so
(W + 2) x (H + 2) x 4 (D + 2) texels:

| Slab | RGB | Alpha |
|---|---|---|
| 0 | C0, the mean of the light L around the point | m, 1 at a point that counts, else 0 |
| 1 | Cx, 2 x the mean of L w.x | m v, v the luminance of C0 |
| 2 | Cy | 0 |
| 3 | Cz | 0 |

Everything is 0 where m is 0.

## The read

At the place P with the geometric normal G, on the side the camera sees, and the shading normal n:

```text
q = (P + offset G - origin) / spacing          outside -1 < q < dimensions: E = v = 0
t = (q + 1.5 + (0, 0, s (D + 2))) / atlas      of slab s; linear filter
w = 1 / max(m, thin)                           thin = 0.25
E = max(w (C0 + Cx n.x + Cy n.y + Cz n.z), 0)
v = w (m v)
```

`thin` is 0.25, the least support [design]: one point of eight in reach fades out instead of being
taken for the whole. The shader takes it from the uniform (`fit.z`), so whoever fills the uniform
supplies it, for an empty texture too: with 0 a read without support divides by 0.

G is the triangle's, from the world position's derivatives, taken before anything is discarded;
where a triangle is too small to have one, n. The reads are of an explicit level, so they need no
uniform control flow.

## The light

S is the display-value sum (`lights/display_shader.rs`), A the ambient part of it with the ambient
occlusion in it, occ that occlusion: `diffuse_occlusion`, times the ambient occlusion's factor per
colour channel where the view has it. Where the diffuse light was `diffuse colour x S^2.2`, it is
the diffuse colour times:

```text
k     = least + (1 - least) min(pay v, 1)
light = max(S - (1 - b) k A, 0)^2.2 + g E occ
light += pull (Y(light) was / Y(was) - light)     was = max(S, 0)^2.2, where Y(was) > 0
if share < 1:  light = was + share (light - was)
```

Since the display sum is shown by the sRGB curve (lights/display_shader.rs; docs/spec-notes/world.md
§8 "Dark values of the sum"), the line takes `light` back to a sum, `light^(1/2.2)`, and shows
that as the sum is: `to_linear(min(to_display(diffuse colour) x light^(1/2.2), 1))`. With the
volume's change at 0, `light` is `max(S, 0)^2.2` and the line is the one without the volume.

Y is the luminance (0.2126, 0.7152, 0.0722). The occlusion is in A and once on the bounce, in
linear light. The clip to 1 per channel comes after, as before. Emissive light, the highlights, the
reflections and the fog are as before.

[design] Indoors, Softer and Pronounced keep material occlusion on the probe bounce.
The default `NVF_PLAY_DEBUG_RTGI_CONTACT_AO=darker` blends per-channel screen-space
visibility G toward min(G, C), where C comes from the short upward contact rays. Both
estimates use the same diffuse colour and multibounce setting. The blend weight is
matched bilinear coverage times the receiver's side weight. Skipped or mismatched taps
supply zero coverage. A traced miss supplies C = 1. The debug value `replace` blends
toward C with the same weight. `stack` multiplies G by the original raw contact factor.
With screen-space occlusion off, contact alone applies. Flat ambient and the exterior
window retain their existing occlusion.

[documented: `ssao.rs` LIGHTING_STRENGTH = 0.92, `ssao_lighting.rs` EXPONENT = 1,
`rt_shadows/render.rs` contact_word] In the fully closed limit raw GTAO is 0.08.
The multibounce fit gives 0.080 on a black channel and 0.250 on a white one. With
full contact coverage, strength and blockage the darker default retains these values.
For white, the stack factors had been 0.092 (Pronounced) and 0.120 (Softer).
The largest possible bounce increases over stack are 2.71× and 2.09× respectively;
the bound follows from darker retaining at most G and the packed contact minimum
being 94/255 or 122/255. See [the lamp shadow settings](rt-shadows.md#the-settings-rows-2026-11-28).

- **Share** is for a fade: at 0 the light is `was`, at 1 it is the new one, both exactly.
- **No support is not the stock light.** Where the read finds no point that counts, k is `least`, and
  a part of the ambient goes though nothing comes in its place. With b = least = 0.25 a fragment
  that has ambient light alone shows 81.25 % of its display sum there, 63.3 % of its linear light
  (0.8125^2.2) at full share. A uniform with b = 1, g = 0, pull = 0 and share = 0 is the stock light
  whatever the texture holds.

No value of b, g, pay, least, thin, pull or the offset is in this code: all come with the uniform.

## The look (#7082)

[design, decided from stills on 13 Dec 2026] #7082 asks three questions about the look, and all
three are decided below. None of the three rows (Ray-traced bounce light, Bounce light outdoors,
Bounce light look) carries an "(experimental)" mark in its label today (rt_settings.rs,
docs/settings-reference.md); of the RT rows only Ray-traced lamp shadows does. What remains open
on #7082 is only the frame times, on a discrete and on an integrated GPU.

1. **The contrast curve and its amount: today's values, indoors and outdoors.** In a room, k's
   ramp as fitted (`least + (1 - least) min(pay v, 1)`, the knee 1: `pay` as the even fit makes
   it) with each look's fit: Faithful share 0.75, least 0.25, pull 0.7, cap 10 (nvf_rtgi
   `FitConfig::default`); Softer share 0.93, least 0.72, pull 0.25, directional spill 0.16;
   Pronounced share 0.95, least 0.8, pull 0.15, no spill (both cap 20, rt_settings.rs `LOOKS`).
   Outdoors the window as it is: the sky's strength 0.6, the sun's gain 1, the openness 0 / 0.5 / 1
   for Faithful / Softer / Pronounced ("The exterior window", "The exterior window: the sun").
2. **The ambient steps back while the bounce is on.** In a room the kept share of the cell's flat
   ambient, b (`light.x`: what stays where k is 1), is halved after the fit (rt_settings.rs
   `KEPT_SCALE` 0.5, applied by rtgi_volume.rs `scaled` as the uniform takes it), in every look:
   Faithful's 0.25 (1 - share, uncapped) becomes 0.125, Softer's 0.07 0.035, Pronounced's 0.05
   0.025. The bounce (g) and the rest of the fit are as fitted, and the fit is not run again, so
   the room's mean is not kept. The exterior window's constants (b 1) are left alone. The entry's
   line keeps the fit's own b (`fit b .. g ..`); F8's k view shows k, which b is not in. Under
   Physical lighting nothing changes: a Physical room's uniform is the fitted one, bit for bit
   (rtgi_volume.rs `factors`; the physical hook reads no b anyway).
3. **A light split among spread lamps: one light, as today.** The lamps in sight stay summed and
   are then treated as one light: the display source is `lit(a, base + lamps) - lit(a, base)`, the
   sum before the 2.2 power (the kernel and gather.rs). Decided from stills of a room lit by
   several lamps placed apart: the bounce-only view (F8) is even, with no hot patch where the
   lamps' light overlaps. No code changes for it; the lamp-by-lamp source stays unbuilt.

What the halving costs in brightness [design, worked from the formula in "The light"; not
measured]: it takes a further `(b / 2) k A` from the display sum, so with Faithful's b at most
0.125 A where k is 1 and 0.031 A where k is `least`. That bound is met where the bounce adds
little (a lamp-lit surface keeps its lamp's light and loses an eighth of the ambient more). Where
the bounce pays for what is taken (k 1 and the light the stock light, as the fit aims on average),
an ambient-lit surface loses 3.7 % of its linear light (its remnant `(0.25 A)^2.2` becomes
`(0.125 A)^2.2`), 1.7 % of A in display value. A room with strong bounce everywhere therefore
darkens by about that, not by the bound. Softer and Pronounced, whose b is already small, lose
at most 0.035 A and 0.025 A (0.2 % and 0.1 % of linear light at the balance point). Eye adaptation
meters the picture and reads none of the fit; nothing downstream assumes the mean is kept.

## Look development aids

[design, for #7082, which settles the look in pictures] Three developer aids (builds with the
developer aids only, `rt_settings.rs`). Unset, the knee and the bounce scale leave the light as it
is to the bit and the kept scale is the decided 0.5 ("The look"). Display lighting only: under
Physical lighting none of the three is applied or said (the physical hook reads none of the display
fit), and a Physical room's uniform stays as fitted. Each is read once a run.

- `NVF_PLAY_DEBUG_RTGI_FIT_KNEE` (1/16..16): a factor on the fitted `pay` (nvf_rtgi
  `FitConfig::knee`), so the shape of k's ramp: above 1 a dimmer bounce around a surface already
  takes the whole share, below 1 only a strong one does. The mean is kept as with any fit
  (g fitted again). On the look's fit where a look sets one, else on the default (Faithful) fit;
  the entry says it once a run, at the first display room (`rtgi entry: test aid
  NVF_PLAY_DEBUG_RTGI_FIT_KNEE: the fit's pay x ...`).
- `NVF_PLAY_DEBUG_RTGI_BOUNCE_SCALE` (0..4) and `NVF_PLAY_DEBUG_RTGI_KEPT_SCALE` (0..1): after
  the fit, factors on a room's g and on its b (the share of the flat ambient that stays where k
  is 1) as the uniform takes them (`rtgi_volume.rs` `scaled`): the bounce steps back while the
  ambient it was fitted against stays, or the other way round. The room's mean is not kept. The
  exterior window's constants are left alone. The kept scale, where set, replaces the default 0.5
  (1 gives the light as fitted, the look before the decision). A bounce scaled to 0 counts as no
  bounce for the contact rays' gate (`RtgiRequest::shows_bounce`), so they are not traced for it.
  Said once (`rtgi: test aids after the fit: ...`).

With the look's own aids (`NVF_PLAY_DEBUG_RTGI_FIT_SHARE`, `_LEAST`, `_PULL`, read only where a look
sets a fit: the Softer or Pronounced row, or `NVF_PLAY_DEBUG_RTGI_LOOK=pronounced`, whose cap is
20 where the default fit's is 10) and the window's (`NVF_PLAY_DEBUG_RTGI_SKY_STRENGTH`, `_SUN_GAIN`,
`_SUN_OPEN`) they are what a shoot of the look varies. Not built: an exponent on the window's
sky shadowing (`removed` in `nvf_rtgi_sky_light`, a line held word for word by
`nvf-shader-tests` rtgi_sky.rs) and a lamp-by-lamp source (the kernel's and gather.rs's display
source sums the lamps in sight before the 2.2 power, `lit(a, base + lamps) - lit(a, base)`; kept
so by "The look", question 3).

## Who reads it

A NIF surface's main-pass pipeline in a view with the bit (`nif_material.rs` `reads_rtgi_volume`),
where the blend is opaque or alpha to coverage and the surface is none of: refracting, first-person
(arms, weapon, Pip-Boy), Pip-Boy screen, added linear light, depth-writing blend (hair), landscape.
So solid decals, actors, faces and the third-person body read. The mesh terrain blend's pipelines
give the def up again. The landscape reads too, for the exterior window ("The exterior window"). Blended, added and multiplied shapes, water, terrain, grass and trees keep
the stock light; so do unlit shapes, which are in no lighting. A blended cut-out reads while FSR or
DLSS has it drawn as a mask and not while it is blended.

## The hook

Since #6219 the hooks are written in the vendored `bevy_pbr/src/render/pbr_functions.wesl`
itself, each under `@if(...)` (engine/vendor/README.md, "Light loop hooks"): the display-value
sum, the sun visibility, the ambient occlusion, this hook (an import and the diffuse line, under
`NVF_LIGHTS_DISPLAY` or `NVF_LIGHTS_PHYSICAL`, then `NVF_RTGI_VOLUME`), the reflection gate.
`lights.rs` sets the run's `NVF_LIGHTS_*` defs on the shader once, at its load, and reports the
hook installed once that is done. When the shader is not WESL the defs are not set and one error
is logged (`HookState::Failed`): then no view may get a volume.

## Under Physical lighting

[design] Under the Physical lighting row the light loop is another text
(`@if(NVF_LIGHTS_PHYSICAL)` in the vendored `pbr_functions.wesl`): there is no display-value sum, and the indirect
diffuse light is the environment cube's (`physical_ibl.rs`, the sky's or the interior's) or,
where the fragment does not read a cube, the loop's flat ambient. The physical hook
(`@if(NVF_LIGHTS_PHYSICAL)`, then `NVF_RTGI_VOLUME`, in the vendored `pbr_functions.wesl`) replaces each line that adds such a stand-in for the room's ambient,
kept word for word without the def, with `nvf_rtgi_physical` (`rtgi_volume.wesl`). It needs no
ambient occlusion's names; the cube's specular line, on which the reflection gate anchors, and
the rest of the reflections (the room fill, the metal gain) are not touched. With cube C (Bevy's,
the diffuse colour in it), its occlusion occ, the diffuse colour a, the view's exposure X and the
read's filtered support s:

```text
stock  = C occ
here   = min(s / thin, 1) share
bounce = gain E occ
light  = mix(stock, floor stock + a bounce / X, here)      (stock exactly where here = 0)
```

E is display-linear light (what the screen shows), so it is divided by the exposure Bevy
multiplies the whole sum by; none of the display fit's constants (b, g, pay, least, pull) are used.
floor and gain come with the uniform's `physical` field, from the Bounce light look row's physical
column (`rt_settings.rs` `LOOKS`) [design]: floor 0.1 in every look; gain 1 for Faithful (the
single bounce as solved), 2 for Softer (about what further bounces would add for surfaces that
reflect 30-50 % of the light: the geometric series 1/(1-a) sums to 1.4-2 there, an estimate, not a
measurement) and 4 for Pronounced (a style choice). Measured in three rooms on 2026-11-28
[observed]: at gain 1 the bounce changes the picture by 0.5-1.1 steps of 255 on average, at 3 by
1.4-3.6, at 8 by 4.1-8.5. The developer aids `NVF_PLAY_DEBUG_RTGI_PHYSICAL_FLOOR` (0..1) and
`NVF_PLAY_DEBUG_RTGI_PHYSICAL_GAIN` (0..8) win where set. The run says the two once at the start
(`rtgi: under Physical lighting the bounce's gain is 4.00 (look Pronounced), floor 0.10`). The
look's display values (fit weights, directional spill, contact rays, the Pip-Boy light's own gain)
do not apply under Physical lighting: the gain already scales the whole bounce, the Pip-Boy
light's with it. F8's bounce view
shows `gain E occ`, its k view `(1 - floor) here`.

The flat ambient's lines go through the same function: their light (the occlusion and the world
view's weight already in it) is passed whole as C with an occlusion of 1, so the stock light is
exactly the line's; the occlusion and the weight ride in a instead, so the bounce on the surface
is the same `a occ gain E / X` as on the cube's line. F8's bounce view shows `gain E` there.

Which line adds a world view's indirect diffuse light (the loop's `nvf_display` branch; the
display-value ambient's alpha marks every world view) [design, from the hooked text,
the vendored `pbr_functions.wesl`]. Since main's #5367 no reflection gate goes into the physical loop: the sky's
diffuse cube stays on every surface, and a run with the reflection cube gets the reflection
pairing (`@if(NVF_LIGHTS_PAIRING)` in the vendored `pbr_functions.wesl`), which edits only the specular line. So one
hook serves every Physical lighting run:

| Fragment's view | Line | Hooked |
|---|---|---|
| cube (`ENVIRONMENT_MAP`) | the cube's diffuse (the sky's) | yes |
| cube defined, none bound (`view_cubemap_index` -1) | the cube's (reads 0), then the cubeless flat ambient | the cube's only |
| no environment map | the flat ambient (`nvf_physical_fallback_ambient`) | yes |

The cubeless line is left as it is (the physical `NVF_RTGI_VOLUME` hooks: the import, the cube's line, the flat
ambient's, F8's views): the cube's line runs in the same fragment before it, and the bounce would
be added twice. Bevy's `ambient_light`, which the loop still calls for its specular part in world
views (the diffuse colour zeroed there) and whole in views with an ambient of their own (the
minigames, which never have a volume), is not hooked. `lights.rs` makes the hook before the
pairing: the made text is the same in either order (the pairing's anchor, the specular line, is
not touched). The branch's earlier gated variant (the flat ambient alone, for #5131's gate, which
gave the flat ambient to every fragment) went with that gate when main merged in (2026-12-08).
The info line is `lights: physical RTGI volume hook installed without the reflection gate (…)`.

The RT lamp shadows' hook and the bounce's contact rays (`nif_material.rs`,
`NVF_RT_BOUNCE_CONTACT`) stay off under Physical lighting.

With the exterior window bound (`sky.x` 1, "The exterior window") the physical hook gives the
cube's light exactly, before anything of the volume is read: the window's volume holds display-value
light and sky moments, not a room's physical bounce (tested: `the_physical_light_leaves_the_window_alone`).

The solve under Physical lighting is in the physical source mode (rtgi-solver.md "The physical
source"): each lamp and the interior's directional light a surface as the physical light loop draws
them, per unit albedo, without an ambient and without a clip, so that E is in the loop's own scale and
the gain is 1 by construction (the look's gain on top of it is a choice of style). The entry's fit makes no constants then (b 1, g 1; none of them is read
here) and refuses a room only for no lit surface met, nothing bounced, or a limit; live updates (lamps
switched, the Pip-Boy light) solve in the same mode. The visit says so in one line (`rtgi entry: ...
solved in physical mode`).

Still missing [design]: window panes and emissive surfaces are no sources at their physical strength
(an unlit surface sends the display mode's share of its own colour, the daylight through a window
nothing); the directional is not traced (it lights every surface that faces it); the loop's Oren-Nayar
roughness and dielectric coupling are taken as a / pi; and behind the reflection gate (authored
reflections on) a NIF surface that is not an authored material gets no indirect light in a view with
the reflection cube, so no bounce either (the gap above).

## The owner

The main world's `RtgiRequest` says what the player's view is to have: for which place, the number
of the result (its revision), and a solved volume with its constants and its share, or the empty
texture. It is not there by default. A place is a visit: the interior, the travels so far and the
running game, so a travel into the same cell or a load is another one. The empty texture is one
point that does not count, with the stock light's uniform (b 1, g 0, pull 0, share 0, thin 0.25).

Each extraction makes a plan of it (`rtgi_volume/plan.rs`, a pure function) and carries it out
(`gpu.rs`), before anything is specialised:

- **First bind** of a visit: only under the loading screen of a start or a travel, until it first
  settles, and only with a world camera whose view is drawn in that frame (the component changes the
  view's layout key and every mesh pipeline key it draws, so a first binding in play would specialise
  them again in front of the player; the entry's late admission binds its empty texture under the
  screen for that, rtgi-entry.md). The screen waits for
  pipelines that were asked for, so those of what is loaded, in range and not culled are asked for
  while it is up. A request that comes later waits for the next visit, in the stock light; except
  one of a visit that was bound once already under its screen and let go since (the exterior
  window's request taken away and asked for again after its pause, #8341): the first binding's keys
  are the same, so it is bound at any time [hypothesis: the pipelines made under the screen stay in
  the cache for the visit]. What comes into view later asks for its pipeline then and is skipped until it
  is ready, as any other.
- **Another texture of the same visit** (empty to solved, a newer result): at any time, as it changes
  no key and no pipeline. An older result than what is bound is dropped, whatever it is.
- **Unbind**: in the extraction that sees another place, the outdoors or no request. Every world
  camera's view has it, a replaced camera's new one in the same extraction; the mirror, the scope's
  lens and the menus never.
- **Stock to the end of the visit**: the hook failed, the device refused (a solved texture too, where
  the empty one was granted), the request was late, or a pipeline whose fragment has the def failed
  for good (looked for once a frame while something is bound; the component goes in the next
  extraction). A reader whose stock twin is broken too counts as well, as it is told by the def. The
  log has one line a visit for it, beside one for what was unbound and the pipeline cache's own.
- **Late at a start**: a run begins without a game, so the visit is another one when the scripts have
  made it. If that is the frame in which the screen settles, the request is late: the stock light for
  that visit. Known, how often is not measured; left to the part that has the job and the fade.

A texture that is not used any more is let go; the GPU has it until it is done with it. A run
counts what it makes, sends, binds and dispatches, and bevy_pbr's patch counts the view bind groups
and those with the bindings; with the developer aids the log's `rtgi:` line at the exit has all six.

## Admission

Asked before anything is made (`rtgi_volume/admit.rs`), and again whenever the answer may be
another: for other sides, or when the cloud shadows' light volume joins or leaves the view's layout.
RTGI's extraction runs after the sun visibility's, which decides that in the same frame. Refused
when:

- the fragment stage of the fullest pipeline has more sampled textures, samplers or uniform buffers
  than the device allows. That pipeline is the view's fullest layout (`fullest_view_key`, with the
  tonemapping's table, the contact shadows' uniform and the three bindings, without the light
  volume's arrays while they are off, and without the RT effects' bindings, which their own
  admission adds: rt_shadows/admit.rs), 2 textures, 2 samplers and 4 uniform buffers of the mesh, and
  the most that a material drawn in that view has. Binding arrays count against other limits;
- rgba16float cannot be filtered, sampled or written;
- a side is larger than the device allows, or the texture than 32 MiB. An old and a new one may then
  be there side by side: 128 MiB of payload for one replacement, the staging copy and the main
  world's counted; revisions that follow each other faster than the GPU lets go add to it.

While bevy_pbr's layouts or the hook are not there yet it is asked again in the next frame. What it
cannot promise: an allocation may still fail, which ends the game as any other.

The entry ([rtgi-entry](rtgi-entry.md)) asks a first stage of it once a device, before any room is
read (`stage_one`: the fullest layout with the light volume's arrays, the format, and the kernels' ray
queries and limits); a bind still asks the above of its texture. Its volume comes as an ordinary
solved request, carrying the atlas's charge on the entry's budget, which the texture's holder lets go
after the last submission that can use it. The first bind's latch stays open through its wait, as the
screen does not settle while it waits; a travel under the start's screen no longer closes it before
the start settles, and another destination under the same screen opens it again.

## The check on the GPU

`NVF_PLAY_DEBUG_RTGI_MADE=1` (builds with the developer aids): in every interior the empty texture
under the screen and, after it, a volume of 3 x 2 x 4 points made by hand around the camera: a texture
of 5 x 4 x 24, every point with values of its own, three that do not count and a black one. Once, a
compute pass (`rtgi_readback.wesl`) makes 96 reads of it through the view's own buffer, texture and
sampler with `nvf_rtgi_read`, and the log says how far they are from `nvf_rtgi::Reader`'s:

- at texel centres that the normalised coordinates hold exactly on every axis and in every slab (x 1
  and z 0 or 3 here), and outside: within A = 1e-4 + 1/2048 of the value, as nothing is filtered;
- at the other centres, between the points, with thin support and in the shell: within a bound worked
  out for each read. With e = 1/256 + 1e-4 texels of filter error on an axis a filtered channel is
  off by at most e (Rx + Ry + Rz), R the largest difference of two texels next to each other along an
  axis in all the cells that e reaches (on both sides of a centre); with N the numerator's error, D the
  support's and d = max(m, thin), E is off by at most (N + |E| D) / (d - D), and v the same. A on top.

The log says `readback passed` or `readback FAILED`, of the numbers as they are, and the largest
difference over its bound of each kind. That e is a threshold for the machines the smoke test runs on
(`rtgi-made-volume`), 8 fractional bits rounded or cut. It is no claim about a GPU's precision, and
a miss alone does not tell coarse filtering from a wrong slab, place or uniform; right exact centres
with wrong fractions point at the filter. The light's formula and the surfaces that read are not
checked there: the tests have them. The job belongs to the visit and the revision it was made for: its
buffers are made when that is bound and go with it, and one answer ends it. One of another length is
a failure.

**Run** [observed, in our own runs on 2026-11-25, NVIDIA RTX 5070 Ti, Vulkan]: both smoke scenarios
pass; the readback passed at 96 of 96 reads (the largest difference was 0.000 of its bound at the exact
centres and 0.33 of it between points) with 4x MSAA, TAA, FSR and DLSS; the runs with the made volume
while turning and walking made no validation error and no failed pipeline. Off against main at eight
views: equal up to what two runs of one build differ by. What the smoke test sees is that
pipelines with the def were made and that bind groups had the entries, not which camera drew with them.
Other GPUs and Android are not run.

## The exterior window

[design, #3009 exterior S3] Outdoors one volume follows the camera, the window, its points on world
multiples of the spacing. It uses the texture's layout as it is; in it the alphas of slabs 2 and 3
hold the sky moments of each point, m S0 and m S_up: S0 the share of the point's rays (even over the
whole sphere) that met nothing, S_up = 2 sum(miss d.y) / N, Bevy's world Y up. Open flat ground has
1/2 and 1/2, open air 1 and 0, a point under a roof 0 and 0. A point that does not count is all zeros.

**The visit.** Outdoors the place is the worldspace's FormID (no cell has it), the travels and the
running game (`exterior_place`): walking from cell to cell is one visit, a door's travel, a load or
another worldspace another. The extraction binds for the place the player is in, indoors or out
(`here`); `place`, the interiors', is as it was for everything else that asks for it. The first
binding of an exterior visit comes under its screen as an interior's does, so the window's driver
asks for `RtgiRequest::window_empty` there and a window (`RtgiRequest::window`, a newer revision
each time) at any time after it.

**The read.** The same four filtered reads; the filtered support m and the two alphas are kept aside
(a room's light never reads them, so a room's result is the same to the bit). With the sky row on:

```text
V(n)    = clamp((S0 + S_up n.y) / max(0.5 + 0.5 n.y, 0.25), 0, 1)     S0 = (m S0) / m, S_up likewise
removed = (1 - V) strength
q       = 1 - removed
base    = max(P(S) - P(A) + P(q A), 0)                                 P(x) = max(x, 0)^2.2 per channel
bounce  = g gain mix(1 - V, 1, open) E occ
here    = min(m / thin, 1) share edge(p)                               thin = 0.25 (nvf_rtgi::THIN)
light   = was + here (base + bounce - was)                             was = P(S)
edge(p) = clamp(min over x, y, z of min(u, dims - 1 - u) / 6, 0, 1)   u = (p - origin) / spacing
```

[design] Sky shadowing removes only the ambient's own linear light, `P(A) - P(q A)`.
The display diffuse line's `NVF_RTGI_VOLUME` hook in the vendored `pbr_functions.wesl` passes the same weighted, occluded ambient A
that enters the display sum S. A lamp's stock increment is therefore `P(S) - P(A)`. Under a
roof the wall keeps that increment over its shaded ambient, and an unlit wall gets `P(q A)`.
The shader keeps the base within black and stock per channel through rounding.

V is 1 on open ground for every normal from the side to up, so there, under the Faithful look
(open 0), the light is `was` exactly (and where m is 0, and on the window's faces); in the light's
twin that is exact wherever V comes to 1 exactly, within rounding elsewhere. The support is taken
as all there is from the thin support up, as a room's read and the physical read take it, so the
ground under cover (its points below ground count 0) shows no bands with its height. The whole
window term fades out over the last six spacings to the faces of the points' box (`edge`, 0 on a
face), so the window's edge is no line that jumps 512 units at each recentre [design]. None of a room's fit is applied: the window's uniform has b 1, pay 0, least 0, pull 0 (no
row of them is read), g 1 (the bounce as solved: since the sun's slice the window's colours hold the
sun's and the lamps' bounce, "The exterior window: the sun"; the sky row's third part, the sun's
gain, multiplies it too), direction 0. The strength is `NVF_PLAY_DEBUG_RTGI_SKY_STRENGTH`, 0..1,
clamped, 0.6 by default. F8's views: 1 the bounce (g E occ times the sun's gain: the sun's bounce
alone where no lamp is near), 2 the removed share as a grey, and 3 V as a grey (white with a room's
volume).

**Who reads it outdoors.** What reads a room's volume, and the landscape: its NIF materials (the base
where the layers are not folded, opaque, and the layers drawn over it, blended with straight alpha:
`reads_rtgi_ground`) and the folded quadrants (`TerrainLayers`, `rtgi_ground_opt_in`, main pass only,
not the mesh terrain blend's bake). The folded landscape keeps no face of its own, so its reads are
moved off along the shading normal. A room never meets the landscape: interiors have none
(docs/spec-notes/physics.md). Still the stock light outdoors: the mesh terrain blend's pipelines (a
rock's foot blended into the ground keeps it while the ground beside it may darken: a seam where the
blend fades), grass, trees (leaves, bark, billboards: their own materials), water, distant LOD and
everything blended that is no landscape layer. Under a porch these keep the full ambient while the
ground and the walls lose a share of it.

**The check.** `NVF_PLAY_DEBUG_RTGI_MADE=sky`: outdoors the empty texture under the screen, then a
window of 48 x 24 x 48 points made by hand about the camera (spacing 64, 512 units below it): no
light in its colours, the openness o in bands of four points along x (1, 3/4, 1/2, 1/4, 0, 1/4,
1/2, 3/4; S0 = S_up = o / 2, so V is o for normals that do not face down past -1/2) and a strip of
four points every 32 along z that does not count (the stock light). Another window, the next
revision, is made when the camera leaves the middle half. `NVF_PLAY_DEBUG_RTGI_SKY_VIEW=0..3`
picks F8's view for it. No readback (a room's reader refuses the sky's alphas; `window_check`
checks a window instead). Smoke scenario `rtgi-made-sky`.

## The exterior window: driver

[design, #3009 exterior S4] The Graphics rows Ray-traced bounce light and Bounce light outdoors
(`rt-bounce-light` with `rt-bounce-light-outdoors`, off in every preset, read at the start:
engine/nvforever/src/rt_settings.rs), or in builds with the developer aids
`NVF_PLAY_DEBUG_RTGI_WINDOW=1`, which wins where it is set (engine/nvforever/src/rtgi_window/:
driver.rs, jobs.rs, link.rs, render.rs, schedule.rs). The outdoors row is opt-in: turning the
bounce light on leaves it off until the player turns it on, so the bounce light alone acts indoors
only [design: owner decision 2026-12-11 on #4992: outdoor bounce light is opt-in]. Off, no
resource, system, thread or request exists and nothing changes. A refusal of the device greys the
outdoors row for the run while it is off (an On row stays switchable off, rt_settings.rs `refused_status`). Not beside `NVF_PLAY_DEBUG_RTGI_MADE`.
The entry's known-crash rule (#8069, rtgi-entry.md "The device": AMD integrated graphics on AMD's
Windows driver) refuses the window too, after the ray queries and before the rest of its answer
(render.rs `answer`), and the player's INI key `rt-ignore-known-crash` admits it there too.
Under Physical lighting the rows do not make the window (`rtgi_window.rs` `wanted_of`) and the
outdoors row is greyed (`nvf_settings_layout::NEEDS_CHOICE`): the physical hook gives the cube's
light exactly wherever the window is bound ("Under Physical lighting"), so the window would cost
its kernel, readbacks and draws on the shared budget for the same picture. One line says so
(`rtgi window: not under Physical lighting yet ...`). The aid still makes it there, for development.

**The visit.** An exterior visit is `exterior_place` (the worldspace, the travels, the game). Once the
render world has admitted the device (the entry's stage one: ray queries, the kernels' limits, the
lighting hook installed, the fullest view's layout; and the live updates' stores to the format), the
driver asks for the empty texture (`RtgiRequest::window_empty`, revision 1) whenever none of the
visit's is there, as the made window does, so that under the visit's screen its readers are made
(plan.rs). The window's kernel (`Target::Texture`) is made on a thread of its own; a kernel that
could not be made ends the window as a refused device does. Another visit (a door's travel, a load,
another worldspace, an interior) ends the window: its workers' jobs dropped (a job let go is asked
to stop, and what it gives after that is dropped on its own thread, a scene's room under the
device's gate, so no finished scene keeps its allowances on the shared budget), its scene, room,
points and texture let go (their allowances once the GPU is done with them), the request removed.
Every write of the request is a command that looks at the resource as it is applied, under one rule
(driver.rs `writes`): in where there is none, or over an older one of the same visit; never over
another visit's (the interior entry's), so the two never hold one for the same view, nor the empty
texture over a solved one. What the driver keeps of the request (its revision, its window, the
points handed on with it) changes only in the command that wrote it. A write refused, or the
visit's request taken away after one was written, pauses the window for 10 s and it starts again
(revisions count on across the visit): exterior visits last long. A visit whose light the render
world ended (plan.rs `Why::ends_visit`, to the end of the visit) does no more work. A window that
starts again after its request was taken away is bound again (plan.rs `Now::bound_before`, #8341):
in the pause nothing is written (points that come in are kept for after it) and the render world
has no visit; after it the visit is the render world's again. Its render world decides on the
points handed on and takes them under one lock of the link (#8341). The last points' buffers are
let go before new ones are admitted, their bytes leaving the budget once the queue is past them: a
refusal then is tried again after 3 frames, not 60, and the schedule, the texture's overlap copy
and what is written move on only once the new points are admitted and built.

**The scene.** A scene is due on entry, when the camera moves 2,048 units from its centre,
or when a translucent source's membership or geometry warrants a rebuild. Once the grid squares
under the window's box grown by 2,048 are settled, none of them spawning or fading in:
`collect::take` on the main thread in `Last` (its milliseconds are logged: a measured risk), then on
a worker `collect::build`, the kernel's tables (256 rays a point, `NVF_PLAY_DEBUG_RTGI_WINDOW_RAYS`)
and the room on the device as the entry builds it: the structures and the tables reserved on the
run's one budget (shared with the entry, `rtgi_volume::shared_budget`), the scratch checked, the
tables' upload submitted alone and waited for, then the scratch reserved and the build submitted and
waited for. Before reserving, the last scene's room is let go and waited for (the render world stops
solving with it at its next frame; the texture keeps its values), so the most held is one scene.
Each scene is made in a frame of its own [design]: Bevy's world less the camera's place at the take
(a whole multiple of the spacing), taken off the instances' translations and the lamps' positions
before `prepare` (the directionals are directions), and off every place of the window's points and
off `low` (`jobs::window_points`: a point at (place - origin) x spacing, exact, its texel
place - low + 1 as in Bevy's world, so the texture is addressed as the shader reads it). Far from
the world's origin (Jacobstown, game y about 98,000) the shapes' and the landscape's corners in
Bevy's world pass the kernel's tables' bound (1e5: an f32's step is 0.008 there) and every scene
was refused; in its own frame a scene's corners are within its box's size of 0. Line:
`rtgi window: <worldspace> visit <n>: scene <gen> around (...): <S1 summary>; take .. ms on the main
thread, build .. ms, tables .. ms, ..., structures .. ms, points .. ms; charged ..`.

**The window.** 64 x 24 x 64 points 64 apart (`WindowShape`), from `low_point(camera)`. The camera's
anchor is the middle across and 8 points above the bottom; when the camera strays more than 8
spacings from it across (x or z) or 4 up or down, the window moves by whole steps of 8 spacings on
each axis strayed on, to the nearest (schedule.rs `recentre`). A moved window is a new revision: its
points (`Points::window`, on a worker, the places in their numbers' order, x fastest) and a cleared
texture (every texel 0: m = 0, the stock light), charged as "window atlas" before anything is
made; the cleared volume is its frame alone (`RtgiRequest::window_cleared`, no bytes made, zeroed
or checked on the main thread) and its texture is made with no upload (gpu.rs `make_texture`: wgpu
zero-initialises a texture before its first use, a binding or a copy that covers part of it). The
render world takes
them on in the frame that binds the new texture: first, in the frame's encoder, the overlap of the
last window's texture copied into it, one `copy_texture_to_texture` a slab (both atlases are
[66, 26, 264], the offset the shift in points, schedule.rs `overlap`, `slab_copies`), so nothing
pops; the rest stays 0 until solved. Line: `rtgi window: recentred to [x, y, z] (spacing 64),
revision r: k of n points kept ...`. A scene swap hands new points for the same window and texture.

**Solving.** In the render world, at the beginning of the render graph, before the cameras: a fixed
budget of points a frame (512, `NVF_PLAY_DEBUG_RTGI_WINDOW_POINTS`; batches within the kernel's
dispatch caps) through `Live::texture` with `Config { window: true }` into the bound texture. The
order (schedule.rs `Schedule`): passes, each taking every point once; a pass takes the points never
solved first, then the stale ones, then the rest, each group nearest to the camera first (to a
quarter of a spacing: a counting sort over the state and the distance, one look at each point);
while points not solved in this scene are left and the camera has moved 4 spacings, the order is
made again from where it stands (`Live::set_order`). A pass that ends with the order by distance
alone (made while every point was in one state) and the camera within 4 spacings of where it was
made keeps it: nothing made or written while the player stands. The pass counts points, not
batches, so a batch size that changes in the middle of it (a relight with another number of
directionals) repeats a few points and skips none; a frame's batches count as solved only once their
order is on the device (with its write refused, none are encoded). A moved window keeps the states of the places it
keeps; after a scene swap every solved point is stale (solved again, its old values kept until
then). Every ~5 s: `rtgi window: N points solved in .. s, sweep X % (pass p), M valid, K inside,
U not held; never .., stale .., fresh .. of ..; GPU .. ms per frame`: the kernel's words of the
points (`Live::out`: 0 written, 1 not held, 2 inside) copied in the frame's encoder and read back
without waiting, counted over the points solved by then; the GPU's milliseconds from two timestamps
around the frame's batches. Smoke scenarios `rtgi-window-goodsprings`, `rtgi-window-moving` (the
go-to aid moves the player: a recentre), `rtgi-window-far` (Jacobstown: a scene in its own frame)
and `rtgi-window-off-goodsprings` (the row off: nothing of it exists).

Not in it yet: trees, the Physical lighting loop, settings rows, toroidal addressing (a moved
window is a new texture).

## Translucent sources in the exterior window

[design] A translucent neon or glow card contributes sampled area, position, normal and
radiance to the gather. Rays pass through the card. Lamps use a separate spatial grid in
`PackedLight`. For a settled material, visibility or clip switch on a known shape, the
driver captures the source materials, transforms and asset identities. A durable clip
selection retains its latest lit phase across flashes. A worker samples the
sources in the installed scene's coordinate frame. Between frames the render world writes
the 64 existing-format source lanes (2,816 bytes) in one upload and starts a fresh sweep on
the same texture. Spare lanes have zero area. The geometry, BVH and device acceleration
structures survive the switch. The visit and scene generation guard publication and upload.
A frame whose bound scene lacks matching lamp light skips its solve and logs once per scene.

[design] Discovery of an emitting shape, its removal, or a change to its mesh or placement
requests a regular scene take and build. Hiding a known card or switching its radiance to
zero changes its light. A full take also establishes the watch, including dark cards. Up to
1,024 shapes are polled by entity. Additional emitters retain their captured phase until the
next take and participate in the same sample allocation. Periodic discovery walks the loaded
cells' child lists with a saved parent and child index. Direct entity reads confirm presence
because streaming can change a child list between frames.

[hypothesis] Poll every 0.5 s and follow a change after 1.5 s in the new phase. Ignore
intra-clip UV scrolling, translations of at most 0.5 game units per axis and changes to each
linear transform coefficient within 1% of its magnitude (with a magnitude floor of 0.01).
Start a discovery walk 30 s after the last completes. Spend at most 512 child visits or
backtracking steps per frame, including when a cell has thousands of direct children.

[hypothesis] Five phase transitions within 60 s, ending in a previously seen phase, classify
that shape as cycling. The four completed intervals between those transitions give the time
weights. A dark or absent phase contributes zero for its share of the interval. For a shared
pose, combine sampled linear RGB after texture lookup, alpha and clamping at each surface
point. Distinct poses keep their own positions and normals. Log the classification once and
hold the mean while the same clips and poses recur. A new emitting clip or pose releases
the mean, as does 60 s in one steady phase. Source-triggered scene takes share a six-take
budget per exterior visit. The first is eligible immediately. Subsequent takes wait at least
10, 20, 40, 80 and 160 s respectively. After the sixth, further geometry changes wait for an
ordinary scene replacement. Camera travel and recovery can still replace the scene.

[design] The five-minute decision tests alternate phases every 3 s. A stationary on/off
or two-clip sign requests zero rebuilds and five relights, including installation of the
mean. A shape alternating between two positions requests two rebuilds and one relight.
The Freeside smoke scenario checks the gate's full-size emitting area after its night clip
and a completed 98,304-point sweep.

## The exterior window: the sun

[design, #3009 exterior, the sun] Outdoors the sun is the light that bounces most, and there the
solver's rays can trace it: an exterior has no ceiling over every point (the reason the directional
is never traced indoors, rtgi-solver.md "The physical source"). In window mode (`Config::window`) the
kernel bounces the directionals (the sun by day; by night the same slot carries the moon, sky.rs
`aim_sun`):

- at each lit surface a ray hits, a shadow ray towards each directional that faces it (N.L > 0 of the
  shading normal), from where the lamps' shadow rays leave (the hit lifted off its face on the side
  met), to no end (`FAR`, past every corner of the scene), stopped by the first solid surface of
  either side beyond half the lift of its start as a lamp's is (#7336, rtgi-solver.md; kernel.wgsl
  `clear_towards_from_lift`) (the alpha test of a cut-out, the landscape and the shapes alike);
- the directionals it finds free join the lamps' side of the difference, and the base is the ambient
  alone (the directional taken out of it: bounced, it is not ambient):

```text
display source:  L = max(lit(a, A + lamps in sight + sum_d free_d D_d max(0, N.L_d)) - lit(a, A), 0)
physical source: L = a (lamps in sight + sum_d free_d D_d max(0, N.L_d))
lit(a, S) = min(a max(S, 0)^2.2, 1)
```

where a room's display source is `lit(a, A + D max(0, N.L) + lamps) - lit(a, A + D max(0, N.L))`
and its physical source sums every directional unshadowed. The physical form is the window's for
consistency only: the physical hook leaves the window alone (above). The CPU's reference is
nvf-rtgi `window_gathered` (gather.rs `window_probe`, `sunlit`), in the kernel's order of roundings;
the sun's shadow rays are counted with the lamps' (`Probe::shadow_rays`). A room (window off) is the
same to the bit: every step of it is behind the window word, no Params word was added. `rtgi-live-
check --sky` holds six fixtures against the CPU (an open plane in the sun, a sunlit wall beside the
point, the same under a roof, at night, the physical source, a room's solve).

**The light.** The window's scene takes the light of the frame it is taken in
(`Lighting::seen_window`): the ambient and the directionals as the display loop draws them (display
values: the directional's colour x illuminance x exposure / pi, as a room's capture reads it), and
the lamps of the window's loaded exterior cells whose sphere meets the shapes' box (not a script's
lamp under no cell, nor one of another cell); the scene's light is made of them as a room's
(`assemble`, `light_of`). The sun moves and the weather changes while one scene lasts: each frame the
driver reads the ambient and the directionals again (`Lighting::sky`: one resource, the camera and
the directionals' entities; nothing else on the main thread) and hands them to the render world
when they moved past a step (schedule.rs `sky_moved`, 1e-3 of each part over 1 + its size: about
every second for the sun at the game's speed, at once for a lightning flash). Twice a second the
driver also reads the fixtures under the currently loaded exterior cells that reach the installed
scene's gathering box. That scan uses the same display values and held flicker means as the scene
capture. A changed set of canonical lamp rows goes to a worker, which packs its grid in the scene's
coordinate frame. While a job runs, the driver keeps the newest sample waiting. Each result
belongs to that visit and scene generation.

The render world combines the latest fixture grid for its scene and the current sky between
frames. `PackedLight::relit` copies the words with the new ambient and directional rows using the
existing lamp grid. The result is written to the light buffer (`Live::update_light`) or rebound
when the buffer or batch size changes. A refusal keeps the installed light, and the last accepted
fixture grid carries over when the window recentres within the same scene. Each point uses the new
light the next time the regular sweep visits it.

**The gain.** `NVF_PLAY_DEBUG_RTGI_SUN_GAIN` (developer aid, 0..4 clamped, default 1, read once)
multiplies the window's bounce irradiance E in `nvf_rtgi_sky_light`, carried in the sky row's third
part (sky = (on, strength, gain, open)); a room's light never reads it.

**The look's openness** [design, the project lead's call of 2026-11-28]. With the sun bounced the
window added light in the open too (the street's light on the walls), which changes the whole
outdoor look, while the row's note promises only that sheltered spots get less sky light. The
bounce's weight is mix(1 - V, 1, open), V the sky the surface sees: Faithful 0 (the bounce only
gives back what the sky's shadowing took, so open ground and open walls keep the stock light
exactly), Softer 0.5, Pronounced 1 (rt_settings.rs `SUN_OPEN`, `Look::sun_open`; the sky row's
fourth part). `NVF_PLAY_DEBUG_RTGI_SUN_OPEN` (0..1, read once) wins; with
`NVF_PLAY_DEBUG_RTGI_LOOK` set the look it asks for (pronounced, else faithful) decides it, else the
Bounce light look row (driver.rs `sun_open`). The scene's light line ends `sun gain <g>, open <o>`. The landscape reads the window
through the same function, so it takes the gain too. F8's view 1 (`NVF_PLAY_DEBUG_RTGI_SKY_VIEW=1`)
shows the bounce alone, the gain in it; no other view was added.

**Lines.** Once a scene: `rtgi window: <worldspace> visit <n>: scene <gen>'s light: the sun bounced
with shadow rays, towards (x, y, z) display (r, g, b); ambient (r, g, b); <k> lamps of the window's
cells; sun gain <g>, open <o>` (at night without a directional: `no directional (nothing of a sun bounced)`).
With each ~5 s line: `rtgi window: the light solved in: sun towards (...) display (...), ambient
(...); <k> lamps; the exterior's light put in <j> times in <s> s`. A fixture revision gets its own
line when applied, including the scene generation, lamp counts and the sum of their peak display
channels before and after. Smoke scenario `rtgi-window-sun`.

**Cost** [hypothesis, not measured]: one more ray a lit hit that faces the sun (by day about every
hit of the ground and of the walls that face it, about half of all rays), any-hit and stopped at the
first surface, against the primary ray's closest hit and its short second query: about a third to a
half more per point, so the window's 0.07 ms a frame (512 points, RTX 5070 Ti) to about 0.09-0.11
ms; at night the moon is the same slot and costs the same; lamps add their shadow rays as indoors.
The main thread reads the sky each frame and caps the periodic fixture scan at 16,384 light
entities. Lamp grid construction runs on the worker after a change. The render thread copies
the light's words when it applies an update.

**Risks** [hypothesis]: any surface stops a shadow ray, either side, so a single one-sided sheet of
roof does shade what is under it; what lets the sun through is a gap between a roof's shapes, a part
left out of the scene (clutter below 50 units, trees, the full-detail ring, actors), a cut-out's
holes, and the points themselves: 64 units apart, a point under the edge of a porch sees the sunlit
street beside it, and the filtered read spreads each point's bounce over the 64 units around it, so
the bounce reaches a little way in under thin roofs and overhangs. Sun shadow rays that graze the landscape at a low sun start 0.01 off the face (more far
from the origin, `lift`) and may meet the next triangle of a bumpy cell or pass a seam between two
cells' meshes: at hour 9 or 17 the sunlit share of the ground can flicker between neighbouring
points. The landscape is the stored LAND heights, up to 8 units off the drawn surface: a ray can
find the drawn ground lit where the scene's is in shade, or the other way.

## What nothing bound means

- No view's layout has an entry at 47-49, no pipeline has the def, and every composed shader
  declares what it declares without this [tested without a GPU, `rtgi_volume/tests.rs`: bevy_pbr's
  own layouts and view key systems on wgpu's no-op device, and the shaders composed and validated
  with and without the hook, over the shader defs listed there].
- With no request the plugin makes, sends and binds nothing in an interior, over a travel and
  outdoors [tested without a GPU, in a world that has no device to do it with]. The smoke scenario
  `rtgi-off-interior` checks the same of a run, with bevy_pbr's own count.

What a run without a volume does differ in:

- The numbers of mesh pipeline keys: the packed fields above the new bit (samples, blend,
  tonemapping, shadow filter, projection, transmission, target format) are one bit higher. They are
  only in memory; the disk caches of pipelines hold none.
- One shader asset more (`rtgi_volume.wesl`), the edits in the text of `pbr_functions` and
  `nif_material.wesl`, and one log line ("RTGI volume hook installed").
- The cache of composed shaders is keyed by its sources' text, so the entries of shaders that use
  those two are composed once more after an update that brings this. How long that takes is not
  measured here.
- Two systems of the render world, which return at once, their empty state, and bevy_pbr's two
  counters. With the developer aids the log's `rtgi:` line at the exit.

What the lighting costs with a volume bound is not measured here.
