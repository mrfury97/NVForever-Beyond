# Far terrain shadows: a second, coarser shadow-height map over the vista

An addition to the row Terrain shadows (experimental) (`terrain-shadows`, Graphics › Shadows,
off by default and in every preset; [terrain-shadows.md](terrain-shadows.md),
[sun-visibility.md](sun-visibility.md)). Not a parity item: an engineering choice for the
enhanced look, like everything in [graphics-enhanced.md](graphics-enhanced.md). No new row:
the far map is part of what the row does; a developer aid switches it off for comparisons.

**What it is for.** At a low sun every far mesa, cliff and large building in a vista of 1 to
3 km (70,000 to 210,000 units at 70 units a metre [observed: combat-ai.md, gravity fits 9.81
m/s² at 70 units a metre]) should cast a long shadow on the ground and on
other rocks. Today nothing past about 45,000 to 82,000 units casts or receives a terrain
shadow (below).

Stages: F0 this note; F1 the far map from LAND and the Level-4 object LOD blocks, both
lighting modes; F2 placed statics as casters, in the near map (§9).

## 1. What exists today [documented: the code as of ca22c0a419]

- **The sun's cascades** end at the Shadow distance (`--shadow-distance`, 8,000 units), or
  12,000 units with Longer sun shadows (`graphics.rs` `FINE_SHADOW_REACH`, `sky.rs`
  `shadow_cascade_layout`).
- **The near terrain map** (terrain-shadows.md T0-T2): a world-aligned height map of 32 × 32
  cells (131,072 units) placed around the camera's cell and moved by whole cells when the
  camera is more than 4 cells (`RECENTRE_CELLS`) from its centre, so its edge is 45,056 units
  away at the least and about 82,000 at the most (a corner). Display lighting: 512 × 512
  texels of 256 units, LAND only. Physical lighting: 1,024 × 1,024 texels of 128 units, LAND
  raised by the Level-4 object LOD blocks rasterised to a per-texel maximum (triangles steeper
  than about 82° or under 32 square units in plan skipped), a cache of 128 squares; in the
  cells the cascades reach the objects are cut out again (#6482, `ObjectCut`). A max-mip march
  (Tevs et al., below) of at most 384 iterations per texel ends at the map's edge; T fades to 1
  over the last 4 texels; `Vsolid = min(C, T)`, `V = K · Vsolid` on the sun's direct light.
- **So**: a receiver beyond the near window gets T = 1 (far land and far rocks never shaded),
  and nothing beyond the window casts into it.

## 2. The data the far map can use

| Source | What | Reach today | Used here |
|---|---|---|---|
| LAND records | 33 × 33 heights per cell, 128 units apart [documented: `fnv_world::land`] | every cell of the worldspace, read on demand from the load order by the near map's loader (not tied to the loaded cells) | yes, every cell of the far window |
| LOD terrain chunks | levels 4, 8, 16, 32 of the game's distant terrain [observed: lod.rs module notes] | drawn to `terrain_far` 250,000 units (`LodSettings::terrain_reach`) | no: LAND is the source the LOD land was made from and is finer [hypothesis: the LOD chunks are a simplification of LAND, lod.rs] |
| Level-4 object LOD blocks | one file per 4 × 4-cell square, `...\blocks\<world>.level4.x<X>.y<Y>.nif`, the "visible when distant" objects [observed: lod.rs] | drawn over squares nearer than `far`, `fBlockLoadDistance`, 125,000 units by default (`lod::DEFAULT_FAR`) | yes, rasterised as the near map does, kept within that reach |
| Distant objects (#3014), full-detail ring (#2701) | full or `_lod` models of placed statics beyond the loaded cells, 8 or 12 cells; 7 × 7 or 9 × 9 cells [documented: distant_objects.rs, full_detail.rs] | rows off by default | the ring's band through the records (§9); the distant objects' band no |
| Loaded placed references | the 5 × 5 loaded cells' statics | always | through the records (§9), cut out where the cascades reach |

Object blocks exist at level 4 only, for the whole worldspace (WastelandNV's LOD grid starts
at (−64, −64)) [observed: lod.rs]. A block file is parsed once per square and window.

## 3. The options weighed

**(a) A second, coarser map as a clipmap level around the near one** — chosen.
A second heightfield and shadow-height map with the same number of texels as the near map
and texels four times as wide, around the camera, marched by the same compute shader with the
same max-mip pyramid, scheduled by the same producer. It reuses T0's grid, loader, block
rasteriser, cut and pyramid code, T1's shader and cadence rule, and T2's hook and binding.
Cost and memory grow by one map of the near's size.

**(b) Enlarging the one map.** To cover 3 km in every direction at the near's 128 units a texel
needs about 4,096 × 4,096 texels: 256 MiB per `Rgba32Float` target, two targets, and a march
per texel over four times the side. At the near's texel count it would mean 512-unit texels
everywhere, which coarsens the shadows near the camera that are right today. Rejected.

**(c) A per-texel horizon angle toward the sun** [documented: N. Max, "Horizon mapping:
shadows for bump-mapped surfaces", The Visual Computer 4(2), 1988]: one read per pixel, no
march per pixel. It stores the horizon at ground level, so a receiver above the ground (a
roof, the top of a rock, a leaf) is not served by it; terrain-shadows.md already chose the
shadow height S for that reason. It must be recomputed when the sun's azimuth moves, which is
a march per texel all the same (or a set of azimuth slices, more memory). It saves nothing in
the producer and loses the receiver-height independence. Rejected.

**Why (a)** [design]: it is the one that reuses the existing pyramid, producer scheduling and
shader hook, keeps the near map's behaviour bit for bit inside its window, and its cost is
bounded by the same fixed iteration cap and texel count as the near map's.

## 4. The design

**Layout** [design]. The far map has the near map's side and four times its texel
(`FAR_TEXEL_RATIO` = 4):

| Lighting | Near map | Far map | Far span |
|---|---|---|---|
| Display value | 512 × 512 × 256 units | 512 × 512 × 1,024 units (4 texels a cell) | 524,288 units, 128 cells |
| Physical | 1,024 × 1,024 × 128 units | 1,024 × 1,024 × 512 units (8 texels a cell) | 524,288 units, 128 cells |

The same side and a fixed ratio let the receivers find the far map from the near map's
uniform alone (below). The window is placed and moved by whole cells as the near map's is,
64 cells west and south of the camera's cell and 63 east and north, and moved when the camera
is more than `FAR_RECENTRE_CELLS` = 8 cells from its centre [design], so the camera stays at
least 55 cells (225,280 units, about 3.2 km) from the far map's edge on every side (63
cells east and north of the centre cell, less 8). Texel
edges are world-aligned (a texel divides a cell), so the map does not swim when it moves.

**Heights** [design: the near map's rules]. Each far texel is the highest LAND vertex on its
closed square (`downsample_max` with 4 or 8 LAND steps a texel), raised by the Level-4 object
LOD blocks rasterised at the far texel (in both lighting modes: the far map is new, so it
changes nothing that was there). A publication keeps the object occluders only in the cells
within `⌈fBlockLoadDistance / 4,096⌉` = 31 cells (Chebyshev) of the camera's cell, the
object blocks' drawn reach (`lod::DEFAULT_FAR`; a changed `--lod-distance` is not followed)
[design: no shadow without its caster], and leaves them out of the cells the cascades reach,
exactly as the near map does (#6482's `ObjectCut`, the same rings). Cells kept as LAND alone
beside the merged tile, as in the near grid. Cells with no LAND are invalid.

**Building it off the main thread** [design: the near map's loader]. A loader thread of its
own at the lowest priority, nearest cells first, with its own block cache sized for the far
window (`FAR_LOD_BLOCK_CACHE_SQUARES` = 1,200 ≥ 33 × 33 = 1,089 squares, at most 1.2 MiB at
1,024 units and 4.7 MiB at 512). The main thread takes at most 64 cells with heights a frame
(answers without heights and refused ones beside them, up to 4,096 looked at a frame; a
worldspace change drops the answers not taken yet) and
publishes at most every 0.5 s while cells arrive (`PUBLISH_INTERVAL_SECS`), at once when the
last cell is in. One log line once per build (the window placed or moved, every cell in):
`sun heightfield (far): built: span <units> (<cells> cells), texel <units>, side <texels>,
valid <percent>, <ms> since placed`.

**The march** [design: the same compute shader, `terrain_shadows.wesl`]. The far heights
carry the same max-height mip chain [documented: A. Tevs, I. Ihrke, H.-P. Seidel, "Maximum
mipmaps for fast, accurate, and scalable dynamic height field rendering", I3D 2008]; the walk
is the near map's, at most 384 iterations a texel, ending at the far map's edge. For every far
texel it writes

- R: S_out, the shadow height from the casters **outside the near window**, G its caster's
  distance; B the ground's relief (the receivers' bias); A: S_all, the shadow height from
  **every** caster on the far map.

For a texel whose centre is outside the near window S_out = S_all (one march). For one inside
it, S_out starts where the ray leaves the near window (the exclusion rectangle in far texels,
sent with the job): casters inside the near window are left to the near map, which sees them
at its finer texel. Strictly inside the near window (more than 2 far texels from every edge),
receivers never read S_all (`inner >= 1`), so A repeats S_out; only the 2-far-texel border
ring that feeds the near edge blend computes S_all, marching only the short segment before
`box_exit` seeded with S_out so nothing beyond the near window is walked twice.

**Where the two results meet** [design]. In the receivers (sun_visibility.wesl, its reads in
sun_visibility_lookup.wesl `nvf_terrain_map_near` and `nvf_terrain_map_far`):

`T = mix(T_all, min(T_near, T_out), w)`,

with `T_near` the near map's filtered comparisons (unfaded), `T_out` and `T_all` the far map's
from its four texels around P against S_out and S_all, and `w` the near map's own edge weight
at P (1 inside the near window, falling to 0 over its last 4 texels, the existing edge fade).
Inside the near window (w = 1) T is the darker of the near map and the far map's casters beyond
it, so a near ridge is not shaded a second time by its own coarse copy; past the near window
(w = 0) the far map's every-caster term alone shades; across the edge band the near term fades
toward the far map's every-caster term, never toward 1, so a shadow both maps know stays dark
through the band (test `a_shadow_in_both_maps_has_no_lit_stripe`; an earlier version, the min
of a near term faded to 1 and a far term mixed from S_all to S_out, left a half-lit stripe in
the band's middle: review of the far map, finding 1). `min` never darkens twice where both see a
caster [design: the near map's own rule, terrain-shadows.md "Only terrain-scale shadows; the
darker of the two"]. Without a far map published, T is the near term faded to 1 exactly as
before (the far bit is clear and the far reads are skipped).

**Getting it to the receivers without a new binding** [design]. The producer's two targets
are made `side × 2·side` while the far map is wanted: rows `0..side` the near map exactly as
today (the light in the air reads those, unchanged), rows `side..2·side` the far map. Binding
41 keeps its type and the mesh view layout, the material pipelines' keys and the number of
sampled textures do not change. The uniform's two unused words (`terrain.xy`) carry the far
map's uv offset; its uv scale is the near's divided by `FAR_TEXEL_RATIO`, its texel the near's
times it, its side the near's. Mask bit 64 says a far map is published and on the GPU in rows
of that height.

**Updates** [design: the near map's cadence rule, a slower floor]. The far half is marched
again when (a) the far heights' version changed (a load, a cut moved with the camera's cell),
(b) the near window moved (the exclusion rectangle would be stale; this one is not held to the
floor), or (c) the predicted shadow-edge movement for the far map's relief exceeds half a far
texel (512 or 256 units; `edge_displacement`), never sooner than `FAR_MIN_INTERVAL_SECS` =
0.5 s after the last far march was asked for. A job whose far half is not due copies the far
rows from the published target (a GPU copy of `side²` texels); a job whose near half is not
due copies the near rows (`0..side`) from the published target while the existing near map is
still current, avoiding a redundant near march. One job in flight at a time, as today. Each far march logs one line at most a second:
`terrain shadows (far): marched v<n> ...`.

## 5. Memory and cost [derived from the formats; GPU time not measured]

| | Display value | Physical |
|---|---|---|
| Far heights image with mips (`Rg32Float`, persistent) | 2.7 MiB | 10.7 MiB |
| Far CPU grid (heights, LAND, validity; no duplicate snapshot) | 2.3 MiB | 9.4 MiB |
| T1 targets (two, `Rgba32Float`) | 2 × 8 MiB (today 2 × 4) | 2 × 32 MiB (today 2 × 16) |
| Far block cache | ≤ 1.2 MiB | ≤ 4.7 MiB |
| Added in all | about 20 MiB | about 52 MiB |

Producer: one more dispatch of `side²` invocations per far march, each walking at most 384
iterations; the ~6 % of texels inside the near window start at `box_exit`, and only the ~0.2 %
in the 2-far-texel border ring also march the short segment before `box_exit` for S_all. The far
cadence is at least 0.5 s and half a far texel (four times the near's tolerance), so it runs
less often than the near pass [hypothesis: unmeasured]. Upload: both heightfields keep a
persistent `Rg32Float` GPU texture (`TEXTURE_BINDING | STORAGE_BINDING | COPY_DST`); initial
placement and window recentring upload mip 0 (2.0 or 8.0 MiB), while incremental cell arrivals
and cell-crossing rule updates upload only the changed cell sub-rectangles via
`queue.write_texture`, and `sun_heightfield_mips.wesl` rebuilds the max-height mip chain on the
GPU before `produce_terrain_shadows` runs (`FarSunHeightfield` keeps no CPU `heights`/`valid`
snapshot, and `SunHeightfield` keeps one only when `NVF_PLAY_DEBUG_TERRAIN_SHADOW_DUMP` is set).
The far map still holds a due publication back for a frame when the near map published in that
frame so full mip-0 uploads never land in one frame [design; review of the far map, finding 6]. Loading: every cell of a 128 × 128-cell window once per
worldspace (most of them outside WastelandNV answer at once, no cell record), about 355 object
block files parsed once [observed: lod.rs notes the 355 blocks of WastelandNV]. Receivers:
four more 16-byte loads and four to eight more smoothsteps per lit fragment, only with the row
on and a far map published.

With the row off nothing of this exists: no far heightfield, no loader, no image, the targets
of the light in the air (which can run the producer with the row off) stay `side × side`, no
far march, the far bit is never set; the shaders' new statements are inside the terrain
variant or behind `params.far`, which only the far march sets.

## 6. Failure cases

- **Thin tall rocks at coarse texels.** A far texel is 512 (Physical) or 1,024 units
  (display) wide. The texel keeps its highest point and the rasteriser stamps each vertex's own
  texel, so a spire is not lost, but it casts as a column one texel wide: a narrow rock casts a
  wide shadow, and a row of narrow pillars casts one wall [hypothesis]. Inside the near window
  the near map's finer texels take over (S_out leaves near casters out).
- **Light leaking under overhangs, and solid arches.** A height field has one height per
  texel: an arch or overhang casts as solid rock to the ground, and nothing passes under it
  [documented: the representation]. Overhangs facing the sun look darker than they are.
- **Popping when the map recentres.** The far map's texels are world-aligned, so a move does
  not shift shadows; it adds new casters at the far edge (≥ 225,280 units away) and drops
  ones behind. The exclusion rectangle follows the near window's moves: the far half is
  marched again in the job after the near window moved; until it is published the old far
  half stays (at most one job's delay) [design].
- **Popping when the cut or the object reach moves.** Objects 31 cells away (out of the drawn
  reach) and the cells around the camera (the cascades' reach) change with the camera's cell:
  their coarse shadows appear and disappear in whole cells, at the far edge of the object
  blocks' reach where the blocks themselves appear and disappear [design].
- **A LOD level change.** The far map does not follow the LOD terrain's levels: it reads LAND,
  so the drawn distant terrain (simplified LOD chunks) can stand above or below the heights
  that shade it, by up to the chunks' simplification error [hypothesis]. The bias (2 × relief
  + 16) at a far texel is larger and hides most of it; a chunk lower than LAND can show a lit
  ridge in a shadow's place.
- **A low sun's very long marches.** At 5° a 3,000-unit mesa's shadow is 34,000 units long; at
  1° (just above the cut-off) about 170,000. The far walk skips empty and low cells by the max
  mips and stops at the reach `(max − min) / tan e` and the map's edge; the 384-iteration cap
  can end a walk over long rough ground early, which can only leave it lighter [hypothesis, as
  for the near map]. The cadence's floor (0.5 s) bounds how often it runs; near the horizon
  the edge-movement rule asks for a new far map at nearly every floor.
- **The seam at the near window's edge.** The blend band is the near map's 4-texel edge fade
  (512 or 1,024 units). The far term's G (penumbra) is S_out's caster distance, also used for
  S_all's comparison, which weighs only in the edge band and past the near window. Outside the
  near window S_out is S_all (one march), so G is right there; in the band, over a far texel
  whose centre is inside the window, S_all's band is the floor (a quarter texel) where S_out
  has no caster (G = 0), narrower than its own caster's distance would give, and wider where
  S_out's caster is farther than S_all's [design]. Near-only details the far map does not hold
  (statics, features under a far texel) fade out across the band.
- **The far map's own edge** fades T to 1 over its last 4 texels (2,048 or 4,096 units), at
  least 3.2 km away.

## 7. Out of scope

- Placed statics in the far map, and those of the Distant objects row's band (§9).
- Separate object and terrain terms; any change to the cascades, the near map's texel, its
  window or its arithmetic; screen-space sun shadows (#5963), grass shadows (#4193) and
  interiors' shadow maps (#7734).
- Following `--lod-distance` for the object reach; the LOD terrain's own heights as casters.
- Calibrating the far penumbra and bias from pictures.

## 8. Developer aid

`NVF_PLAY_DEBUG_TERRAIN_SHADOWS_FAR=off` (dev-aids builds only, `crate::dev_aids::var`): the
row works as before this note, with no far map (no far heightfield, no far half, the targets
`side × side`). For before/after stills of the same build.

## 9. Placed statics as casters (stage F2)

**What exists per distance band** [documented: world.rs, full_detail.rs, distant_objects.rs,
lod.rs]: the loaded 5 × 5 cells draw every reference; the full-detail ring (off, 7 × 7 or 9 × 9:
3 or 4 rings) draws the statics' full models; the Distant objects row (off, 8 or 12 rings) draws
statics by size, from their `_lod` model or their full model; beyond, only the Level-4 object
LOD blocks, which hold the "visible when distant" references' LOD stand-ins. All of them are
placed references in the records: a cell's references and the persistent ones standing in it.

**The source chosen** [design]: the records themselves, on the near map's loader threads, the
same for every band, never the drawn entities (no ECS reads, nothing on the main thread). For
each cell, its references and those of its eight neighbours (a static standing in the next cell
reaches into this one) that pass the filters below are placed in game space (world.rs
`ref_affine`: position, rotation, scale) and their full model's triangles are rasterised by the
block rasteriser (`rasterize_triangle_max`: per-texel maximum, nearly vertical and tiny
triangles skipped, each vertex's own texel stamped), at the near map's texel (128 or 256 units).
No oriented boxes are used: every caster is a mesh.

**Two kinds, two reaches** [design: no shadow without its caster]:
- "Visible when distant" statics (their own flag or their base's): drawn at every distance (as
  their LOD stand-in beyond the loaded cells), so they cast wherever the object occluders do. In
  Physical lighting their block stand-in is in the map too; the maximum of the two heights counts
  the higher once (`statics_and_blocks_do_not_double`), never twice: the max of heights is what
  makes the overlap harmless, and the design relies on it.
- The others: surely drawn only within `max(2, ring)` rings of the camera's cell, the loaded
  cells and the full-detail ring (`statics_drawn_rings`, read from the settings at every
  publication), so they cast only there. The Distant objects row's band (8 or 12 rings) is left
  out: that row draws a static by its size against its distance, a triangle budget and its
  block's answer (distant_objects.rs `choose`, `fit_budget`), which a tile made once per cell
  cannot follow (review of the far map, finding 5).
  The grid keeps, per cell, the heights without them beside the full ones (`Layer::Objects`).

Both kinds are cut out of the cells the cascades reach exactly as the blocks are (#6482's
`ObjectCut`): the cascades shade them there, and `min(C, T)` would shade them again coarsely.
With the default reach (sun shadows' 8,000 units: 2 rings) and the full-detail ring off, the
loaded cells are all inside the cut, so near-only statics then cast nowhere.

**Excluded** [design]: everything that is not a STAT or SCOL record (actors, creatures, items,
doors, activators, moveable statics, havok clutter, containers, lights, grass, trees: the
vista's Joshua trees are TREE records and their shadows stay the cascades' near the camera; at
128- to 1,024-unit texels they would be one-texel columns); SpeedTree models; deleted,
imposter and primitive references (`drawn_with_cell`); references not enabled at the start of a
game (`world::enabled`); markers (`is_drawn_marker`); models under `meshes\effects\`
[hypothesis: the effect meshes live there]; within a model (`nif_triangles_with`), shapes under
an `EditorMarker…` node [documented: nif.xml BSXFlags bit 5; nvf_assets `is_editor_marker`], under
a `NiBillboardNode` [documented: nif.xml, a camera-facing card], or with a `NiAlphaProperty`
whose blending is on [documented: nif.xml AlphaFlags bit 0: glass, smoke, mist, beams, glows;
an alpha-tested cut-out is kept]; particle systems are no triangle shapes and never cast;
no upper size bound (an opaque static as large as a town block is a true caster); statics less than 256 units tall or less than 256
units wide on both horizontal axes (`STATICS_MIN_HEIGHT`, `STATICS_MIN_WIDTH`: poles, posts,
signs, fences, clutter). No "casts no shadow" flag of a reference or base is read: none is known
to the code.

**Which maps** [design, a scope choice]: the near map only, in both lighting modes. The far
map's object casters stay the Level-4 blocks: they hold every "visible when distant" static,
and at the far map's 512- or 1,024-unit texels a block stand-in and its full model give the same
heights. Near-only statics (drawn within 4 rings at most) lie inside the near window (at least
11 rings each way), so the far map adds nothing for receivers inside it; what is lost is the
part of such a static's shadow that runs out past the near window's edge (it fades out over the
edge band). In display-value lighting the near map gains the statics but still reads no blocks:
the statics' full models stand for the blocks' stand-ins there.

**Building it** [design]: per cell, its caster list (placements read once, kept for at most
`STATICS_LIST_CELLS` = 2,048 cells), the bases' models (kept), the models' triangles (parsed
once, at most `STATICS_MODEL_CACHE_TRIS` = 1,000,000 triangles, 36 MiB, before the cache starts
over). All on the near map's loader threads at the lowest priority, nearest cells first, taken
by the main thread at the near map's rate (64 cells a frame, a publication at most every 0.5 s).
One line once per build: `sun heightfield: statics: <n> references rasterised (<m> visible when
distant) from <k> models in <ms> ms of the loader threads, <ms> ms since the footprint was
placed; near-only statics within <r> cells`.

**Memory and cost** [derived]: the model cache is the only long-lived holder of a mesh (the
caster lists keep each caster's model path, placement and bounds, about 100 bytes, never its
mesh), so its bound is the memory's: at most `STATICS_MODEL_CACHE_TRIS` = 1,000,000 triangles
(36 MiB) and `STATICS_MODELS` = 16,384 models, plus one model larger than the cap stored alone,
plus, per loader thread, the meshes of the casters reaching the one cell it rasterises; two
threads parsing the same model at once keep and count the first. The lists: at most
`STATICS_LIST_CELLS` = 2,048 cells, 6,900 to 7,900 casters at Primm and Goodsprings in the
main session's runs (under 1 MiB) [observed: the build line, 2026-12-14]. The bases' answers:
at most `STATICS_BASES` = 65,536 (about 6.5 MiB at the worst), started over with the lists when
a script's SetInternalMarker changes the markers. A third height layer of the near grid only
once a cell has near-only statics (4 MiB Physical, 1 MiB display value); the near map's texture,
its targets and every pass unchanged in size. Loading time: 2.2 to 3.2 s of the loader threads
for a near window [observed: the build line, 2026-12-14]. The receivers and the producer are
unchanged.

**Switching**: only with the Terrain shadows row (never the light in the air alone);
`NVF_PLAY_DEBUG_TERRAIN_SHADOWS_STATICS=off` (dev-aids builds) leaves them out. Switching
them on or off starts the near map over (`sun heightfield: placed statics on, starting over`).

**Failure cases**: a static's mesh is its drawn full model, so a rock with an overhang casts as
solid to the ground (§6); a building's walls are vertical and skipped, its roof and corners cast;
a static only enabled by a script later in a game casts nothing; a reference moved or destroyed
in play keeps its placed shadow until the cell is loaded again [design: the records, not the
simulation].

