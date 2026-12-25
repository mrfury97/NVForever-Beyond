# RT lamp shadows (#3009, the RT look)

Ray-traced shadows of placed lamps in interiors, an opt-in look of NVForever's own [design]: the
original casts no shadow from placed lights (light_shadows.rs, "ALC"). The faithful look stays
the default. Until 2026-11-28 every slice was behind the developer aid `NVF_PLAY_DEBUG_RT_SHADOWS`
alone, not to be offered before doors, moved objects and actors are in the traced scene [design:
the user's decision of 2026-11-27]; since then the Graphics row **Ray-traced lamp shadows
(experimental)** (`rt-lamp-shadows`, off in every preset, read at the start, needs Ray-traced
bounce light) is the hard arm, its note saying that actors cast none yet [design: the user's
go-ahead of 2026-11-28, "The settings rows" below].

Slices, in order: **S1a** plumbing, **S1b** hard visibility, **S2** an effects structure with
movables (all three below), S3 actors, S4 soft shadows, S5 the settings row. Code: `engine/nvforever/src/rt_shadows*`.

## S1a: what is built

Nothing traces a lamp yet. The aid's arms:

- `NVF_PLAY_DEBUG_RT_SHADOWS=1` (or `plumb`): the plumbing. Needs the bounce light's kept room
  (`NVF_PLAY_DEBUG_RTGI_ENTRY=1`, live updates on); without it one line says so and nothing is
  added. The world camera's view gets bevy_pbr's mesh view bindings 58 (the room's top level
  structure) and 59 (a uniform of the view's lamp slots), fragment stage only; no shader reads
  them in this arm (the "on without a trace" arm of the cost comparison).
- `NVF_PLAY_DEBUG_RT_SHADOWS=spike`: the pipeline-cache spike. Binding 58 holds a structure of one
  triangle (z = 1 around the z axis), and the NIF main-pass pipelines of the world view, made
  through Bevy's own pipeline cache, get the shader def `NVF_RT_SPIKE` (nvf-assets
  nif_material.rs `rt_defs`): `enable wgpu_ray_query;`, the structure's declaration and the trace
  compile only under it. Each fragment traces from the origin along +z (meets the triangle) or -z
  (does not) by 64-pixel squares of the screen and draws green for a hit, magenta for a miss in
  place of the surface. Three seconds after the loading screen goes down, with the view's
  bindings on, a screenshot is judged against that checkerboard (squares scaled where the main
  pass is drawn smaller, by the frame's main-pass and output sizes as the render world prepared
  them, where the upscaler's override lives; 3 px at each square's edge not judged): `rt shadows: spike: <h> hit
  pixels (green) and <m> miss pixels (magenta) in their squares, <w> in the other's, of <n>
  judged (...): PASS` where each colour in its own squares is at least 2 % of the pixels judged
  and at most 5 % of the coloured ones sit in the other's (asked up to three times, then `FAIL`).
- `NVF_PLAY_DEBUG_RT_SHADOWS_REFUSE=rays|limit|room` (test aid): the capability refused as if the
  device had no ray queries, a limit were short, or the room were refused.

Without the aid nothing of this exists: no system, resource, binding, def, recipe, pass or buffer
(`rt_shadows::add` returns at once), and the NIF shader composes to the text it composed to before
the spike was written (nvf-shader-tests `rt_spike`, which strips the spike's lines and compares the
composed WGSL).

**The room.** The live updates' render world (rtgi_volume/entry/live/render.rs) publishes the
visit's room in `RoomShare` as a weak handle, so the room still goes with its owner
(`Kept::retire`). It publishes after extraction, so extraction takes it, a refusal of it and a
failed binding of it only where they are of the visit the main world is in at that extraction
(`render.rs` `pick_room`): a travel never binds the last visit's structure to the new view, and
a reason never outlives its visit. Without a single world camera nothing is bound or probed, and
the spike's check waits (its flag follows the view that got the structure). The lines that bind
name both the room's visit and the view's (`... (the view in <cell> visit <n>)`). Bevy's own
specialization across a travel with RT pipelines still compiling, and the auxiliary, prepass and
shadow views beside it, are covered by the smoke scenario `rt-shadows-travel`, not by a unit test:
driving Bevy's specialization systems needs a device with ray queries, which the tests' no-op
device has not. `nvf_rtgi_live::Room::view` reads its structure (shared through an `Arc`, so a
view's bind group may hold it one frame after the room is given up) and its four tables. Once a
binding, a compute pass of the render world binds the structure and the tables in the effects'
group (probe.wgsl, made on the device as the bounce kernel is, never through Bevy's cache) and
traces one ray from the eye along the view, every candidate taken as solid; the answer is read back
without waiting. The binding is made at extraction, before the view is given its structure, so
the view and the pass agree in a frame: a refused room (or the room aid) binds and dispatches
nothing, and a binding that fails is latched for the visit (one line, no try again). Lines: `rt shadows: <cell> visit <n>: the room bound for the effects (...)`, then
`... the probe ray met a surface at <t> units (...)` or `... met nothing within ...`.

**Lamp slots** [design]. Up to K = 4 lamps a view (`choose.rs`), chosen in the main world each
frame from the interior's lamps as the bounce light sees them (rtgi_collect `Lighting::seen`: the
Pip-Boy light, photo lights, muzzle flashes and lights on actors are none; the flashlight keeps its
own map) whose light sphere meets the view's frustum, by brightness x reach / (distance + reach/4).
A lamp keeps its slot, by index, while it is a candidate, and against a candidate not 1.25 times
better (ALC's `KEEP`); free slots take the best first. The lamps go through extraction as
render-world entities and are resolved against **this frame's** clustered-light `entity_to_index`
(bevy_pbr light.rs) into the view's uniform: four indices (`u32::MAX` none), the number resolved,
K. Clustered flags are global, so the slots are per view, not bits in them. Line, once a visit
whether the indices changed in that frame or not:
`rt shadows: <cell> visit <n>: first lamp slots resolved against this frame's clustered lights`.

**Admission** (`admit.rs`). Every forward pipeline drawn in a view with the bindings shares its
layout, so each pipeline that can be drawn there is counted as it can exist: the view's layout
under the bounce volume's fullest view key with bindings 58-61, the fullest of bevy_pbr's own mesh
layouts as this device made them (the skin's and morph targets' buffers are seen by the vertex
stage alone and are not charged to the fragment stage), and one of the world's materials, named.
Each must fit its fragment stage's storage buffers, acceleration structures, uniforms and the
combined buffers and structures limit (wgpu-core counts uniforms, storage buffers and structures
together); maxima of different materials are never summed. The effects' compute stage is held to
the bounce kernel's limits (`nvf_rtgi_live::supported`).

**Capability fallback.** No ray queries, a limit short, or the room refused (or none: outdoors,
the stock light): the view gets no bindings and one line a change says why,
`rt shadows: off for the world view: <why>; the ALC shadows and the reflection cube act as chosen`;
`rt shadows: on for the world view: ...` when it has them. The device's answer is said once:
`rt shadows: the device admits the RT bindings: ...` or `... refuses ...`.

**The lamp part has no loop.** [observed] On a Radeon 780M (Windows, Vulkan, AMD's own driver
26.8.1 (LLPC), file 32.0.31041.1004) the game crashed natively in amdvlk64.dll when the visibility
pass ran (the lamp shadows; a look's contact rays, plain bounce light unaffected); in 24 runs of
variant kernels it crashed with no candidate read, cull mask 0xff, no terminate flag and wgpu's
ray-query tracking off, and ran 3 of 3 with the loop over the four lamp slots replaced by slot 0's
body alone. Later variants on the same laptop (drivers 26.8.1 and 26.11.2, both LLPC; 30 s runs)
changed only the lamp loop's shape: it crashed in every loop form tried (the unchanged `for` 7 of
7, `loop`/`continuing` 3 of 3, the `for` with its exits folded into one condition 1 of 3); the
diagnostic variant `unrolled` (a start-up rewrite of the kernel text behind a debug switch on a
local branch: no loop, the folded body written once a slot in its own block) ran 18 of 18 (two
rooms, the lamp shadows, the Pronounced look's contact rays, both together). What was varied is
the lamp loop alone (its `ray_query` declared in the loop's body, the slot index in the cull mask
and in `vis[k]`); the contact kernel (half_contact.wgsl) has its own `for` around ray queries (two
pairs with the Pronounced look's values, rt_settings.rs `LOOKS`) and ran in those runs without a
crash. [hypothesis] the driver's shader compiler (LLPC) fails on something in the lamp loop's
shape; which part is not known. The kernel is therefore written without the lamp loop (pass.wgsl's
lamp block, written once a slot by pass.rs `shader_text`: the same code lines as `unrolled`).
[observed] This kernel's own text (no debug rewrite) then ran 14 of 14 runs of 30 s on that device
(driver 26.11.2) with no crash and no device loss, the pass tracing in each: the Prospector Saloon
with the lamp shadows row 6, the saloon with the Pronounced look 3, Doc Mitchell's house with the
lamp shadows row 3, the saloon with both rows 2. On an NVIDIA RTX 5070 Ti, stills with the loop
kernel and this one were identical pixel for pixel in four views (the lamp shadows and the
Pronounced look, two rooms). For a time during this work the RT effects were refused on AMD's own
Vulkan driver; the refusal was removed once this kernel ran there. A `for` or `loop` must not come
back in the lamp part without a run on that driver. Not known: how it does on other AMD GPUs, on other versions of
that driver (this kernel did not run on 26.8.1, the driver of the first crash) and on AMD's other
Vulkan drivers (AMDGPU-PRO, AMDVLK): only one AMD device (a Radeon 780M) was run.

**Persisted pipeline recipes.** A recipe with an acceleration structure in a layout, or a stage def
beginning `NVF_RT_` (bevy_render `RAY_QUERY_DEF_PREFIX`), needs ray queries
(`Recipe::needs_ray_queries`). The pipeline list holds such recipes at load (`pipeline list: <n>
of them trace rays and are held back until the RT effects are admitted ...`) and builds them ahead
only once the device admitted the RT effects as above (`PipelineManifest::admit_ray_queries`,
told by render.rs: `pipeline list: the RT effects admitted: <n> held recipes ... handed on`);
without that, kept in the file and never replayed. The cap of recipes built ahead (768) applies
after they are parted: the ordinary ones built ahead are exactly those a list without any that
trace rays would build, and these take only the room left, never displacing one. Once the file
is read (it may be read after the admission) and every recipe handed on has an outcome, counting
only those handed on: `pipeline list: of the <n> recipes that trace rays handed on after the RT
admission, <r> replayed, <f> failed, <c> built by the game's own task, <d> given up waiting for
their shaders`, whole, never a partial line. Replay makes a recipe's bind
group layouts before its validation scope, so without the filter a saved layout with a structure
would be an error of the frame on a device without the feature.

**Vendored bevy_pbr** (engine/vendor/README.md "NVForever RT effects"): the view component
`NvfRtEffectsBindings`, the layout key bit 24, the mesh key bit 34, bindings 58-61 (by the slot table of #6214: after the ALCS far maps at 50, skin colour at 51-52, Physical lighting's aerial table at 53-55 and the bent normal at 56; 57, key bit 33 and layout bit 23 are held for #5963); one component
drives the key, the layout and the bind group in the same frame, inserted or removed at extraction
alone. The run's last lines say `rt effects: view bind groups with RT entries <n>`.

## S1b: hard visibility

The aid's arm `NVF_PLAY_DEBUG_RT_SHADOWS=hard` (with the bounce light's kept room) [design]:

- **The visibility pass** (`rt_shadows/pass.rs`, `pass.wgsl`): a compute pass of the world view
  after its depth prepass and before its main pass (where the ambient occlusion's lighting pass is),
  at half the main pass's resolution (its own size where an upscaler draws it smaller). It unprojects
  with the projection the prepass drew with: jittered as Bevy jitters it (TAA, DLSS, FSR) by the main
  pass's viewport, whose origin it also takes for the depth loads. Per texel: the prepass's depth at
  the texel's first pixel (sample 0 where it is multisampled), the world position from it, a normal
  from the neighbour on each axis whose view distance is nearer the texel's (its own surface across a
  silhouette), the origin lifted along it
  (0.5 unit plus 0.002 a unit of view distance); for each slotted lamp that reaches it, is not
  clearly behind it (conservative: a lamp only turned away by more than a quarter is left lit, the
  depth's normal not being the shading normal) and holds it in its cone (one block a slot, written
  four times by pass.rs `shader_text`, no loop over the slots: "The lamp part has no loop"), one
  ray toward the lamp,
  ended 8 units short of it (half its length at most) so that the lamp's own fixture does not
  shadow it. Hard: the first accepted hit ends the ray; candidates of the alpha-tested geometry are
  held against their material's cutoff from the room's own alpha (vertex alpha times the colour
  level's alpha, bilinear; the bounce kernel's rule in plain floats). Writes each slot's visibility
  (RGBA8, 1 lit) and the texel's view distance (R32F) to its own textures (bindings 60, 61).
- **The lamp loop** (`NVF_LIGHTS_RT_SHADOWS` then `NVF_RT_SHADOWS` in the vendored `pbr_functions.wesl`, #6219; `rt_shadows.wesl`), only NIF surfaces' main passes
  (`NVF_RT_SHADOWS`, nif_material.rs `rt_defs`): the visibility read once a fragment, upsampled from
  the four texels around it (texel i holds pixel 2i, centre 2i + 0.5: the fragment at r reads at
  (r - 0.5) / 2), weighted bilinearly, only those whose own distance agrees with the fragment's (2 %
  or 2 units); fully lit where none agrees (an edge, a shape the pass did not see) and in any frame
  whose pass did not dispatch: prepare writes the view's uniform each frame without a size, and only
  this frame's dispatch (its textures of the frame's half size, the drawn rectangle within the
  prepass's depth, its pipeline ready, the room bound, the frame's F6 mode read once) puts the size
  in. A slotted lamp's shadow on a receiver within its reach and facing is the visibility;
  other lamps are as before. Other materials (terrain, Bevy's standard) take none.
- **No double darkening**: the ambient occlusion's factors on lamps (ssao_lighting `nvf_ao_lamps`
  for lamps without a shadow, `nvf_ao_shadowed` and `nvf_ao_spec_shadowed` for shadowed ones,
  mixed by the ALC shadow's fade since upstream's rewrite of 2026-11-24) treat a slotted lamp on a
  receiver as a shadowed lamp whose shadow has faded in fully, in the diffuse line and the
  highlight's. [design] On the indoor Softer and Pronounced bounce, the default blends screen-space AO
  toward the darker estimate by contact coverage and receiver side weight. Flat ambient keeps its AO.
- **ALC**: a lamp in the view's slots draws no ALC map while the pass is available (it dispatched in
  the last 30 frames, F6 not off, its pipeline not failed; `RtActive`), decided before ALC chooses
  its lamps; a pass that stops or fails gives them back (they fade in as any light newly chosen);
  other lamps keep the ALC choice. The lamp loop's hook counts as installed only once the patched
  shader is stored.
- **F6** (a developer's key, the hard arm alone): hard, the slots' debug view (slots 0-2 as red,
  green and blue, slot 3 as brightness; white where lit or out of reach), off, at once, through the
  view's uniform (no pipeline made anew). Off is the faithful look (no pass, the main pass takes
  nothing, ALC as chosen). The bounce light's top-left debug line adds `RT F6: <mode> | <n>/4 slots |
  <M> rays/f, <k> alpha/f`.
- **Counts**: one sample a visit and size: the counts cleared at its first dispatch, read back after
  120 dispatched frames without waiting, said with the visit and size it was taken in:
  `rt shadows: <visit>: hard: <r> rays and <c> alpha candidates a frame over 120 frames (...)`.
- **F6 lines** (the render world's, the frame's mode): `rt shadows: F6 off: the visibility pass stops
  (RT main-pass pipelines: <n> ready, set <ids>)`, `... F6 hard: ... resumes (...; the same set as
  when it stopped: yes)`, then `the visibility pass dispatched again after F6 resumed it`. Lines a state change: `rt shadows: the visibility textures made for WxH
  ...`, `rt shadows: the visibility pass runs: ...` / `... waits ...`.
- **Travel**: from a travel until the new visit's view has its structure, the RT pipelines queued or
  being made in Bevy's cache (failed ones apart) are watched; then `rt shadows: <visit>: the view's
  structure given after a travel with up to <n> RT pipelines queued or compiling from the travel to
  60 frames after it (<m> RT main-pass pipelines ready, <f> failed, <p> RT prepass or shadow
  pipelines)` (the last two must be 0): the watch goes on 60 frames past the binding, since the RT
  pipelines are asked for only once a view has the bindings (the loading screen's prewarm makes the
  rest); a watch cut short by the next travel says so. The smoke runs it on the hard arm. The probe's line names the view's visit too. Bevy's own specialization across a travel with RT
  pipelines still compiling, and the auxiliary, prepass and shadow views beside it, are covered by
  the smoke scenario `rt-shadows-travel`, not by a unit test (driving Bevy's specialization needs a
  device with ray queries).
- **Pipeline list** (test aids from the S1a review): an RT recipe is released only while idle, has
  exactly one outcome, and the file's reading and the releases are read together; up to 32 RT
  recipes are built ahead beyond the 768 cap (displacing no ordinary one), so a warm restart always
  replays some.

Review round 3 (the last bounded pass) [design]:

- The frame whose visibility textures are made anew (a resize, an upscaler's change) stays fully lit:
  no dispatch, no size in the uniform; the next frame's pass writes them first.
- ALC availability is the visit's own and aged in prepare: a dispatch of this very visit within the
  last 30 frames of prepare, F6 not off, the pipeline of the depth kind in use not failed; a failure of
  the other kind (multisampled against plain) does not take it away.
- A partial sample of the counts is dropped on any change of visit or size (never reported under
  another), and one is begun only for a visit and size not yet sampled.
- The travel's line also gives the RT pipelines queued or compiling at the crossing itself and
  whether the visit's cell is the interior the travel asked for (nvf_play `Travel`); the console's
  travel line names the interior's FormID beside its label. A missing shader or import Bevy queues
  again is counted as queued, not failed.
- F6's lines carry the node's own dispatch count: the stop says how many so far, the resume how many
  while off (the smoke wants 0).

Left open after round 3, by design or for the main session: the smoke asserts RT pipelines queued or
compiling from the travel to 60 frames after it, not at the crossing frame alone (the loading
screen's prewarm makes the rest before it; the crossing count is said, not required); no auxiliary
view is observed in a run (the extraction's filter is unit-tested); the destination cells are held
against the travel's own request, not against FormIDs written in the scenario (none are known
without the data).

Not measured or looked at yet [design, to be checked]: no wall leaks and no acne in stills of Doc
Mitchell's house and the Prospector Saloon (the main session takes them; a look agent judges them
first); the cost.

## S2: the effects' own structure, movables and fixtures

Still the aid's `hard` arm alone [design; plan Revision 1, R1.2.4]. The bounce light's structure,
tables and its kernel's three ray masks (all 0xff) are not touched: the effects trace a top level
structure of their own (`rt_shadows/effects.rs`), and the room is taken apart for it on the entry's
worker (`rt_shadows/split.rs`).

- **Which shapes may move** (rtgi_collect `Moves`, read in the capture and the assembly; nothing of
  the bounce light's scene changes by it): a shape under a door's rig (doors.rs `DoorRig`: a DOOR
  reference without XTEL whose model has "Open" and "Close" sequences, posed when its state changes,
  and a container or terminal posed the same way [documented: doors.rs, world.rs]); under another rig
  whose nodes are posed while the game runs (an activator's sequences, a swing trap, a wreck's loose
  parts, a group a script plays, an idle: activators.rs, swing_traps.rs, wrecks.rs, object_anims.rs,
  nvf_assets `Playing`); a reference whose collision is one dynamic body (nvf_play phys.rs
  `placed_dynamic`, a dropped item's `created` with a dynamic body [documented: phys.rs, its header]);
  a reference made while the game runs (FormID from `fnv_sim::FormId::FIRST_DYNAMIC`, nvf_play
  dropped.rs: no placement record, may be taken, with or without a body); a reference whose base is a
  record a reference can pick up (world.rs `is_item`: WEAP ARMO AMMO MISC ALCH BOOK KEYM NOTE IMOD CHIP
  CMNY CCRD); and **later**, any reference repositioned after the capture (nvf_play moved.rs re-bakes
  its drawn root, `Baked`, for a script's or the console's move or physics): the structure is made
  again with its shapes placed on their own (`rt shadows: <visit>: references repositioned since the
  capture (...): the effects' structure made again ... once the GPU is done with the last one`; it is
  built in a later frame, once the queue is past the last structure and its bytes left the budget,
  so the two are never counted at once and a refusal is not latched for the visit, #8341; its lamps
  go back to ALC in between). A shape marked as a light fixture
  (light_shadows.rs `LightFixture`) that does not move is a fixture's; a small unmarked shape whose box
  lies within 16 units of a lamp of the room (ALC's per-lamp rule, `fixture_gap`) is a **housing**. The
  records (items, DOOR) are asked and the meshes' boxes found only with the aid's hard arm
  (`Limits::parts`).
- **The parts.** A scene instance's triangles are numbered together in the instances' order (nvf-rtgi
  `PreparedScene::instance_firsts`, a count kept beside the scene, read by nothing that traces), and
  the bounce light's tables keep the scene's order within each of their two kinds, so a shape is one
  run of each kind at the most. `split` keeps each shape's runs with what was seen of it; `classes`
  places them: the **static copy**, the **fixtures**, the **housings** and **each shape that may move**
  (at most 4,096: past it the structure is refused and the lamps go back to ALC; a fixture past it
  stays among the fixtures, never in the static copy). One line on the worker: `rt shadows: <visit>:
  the room taken apart for the effects in <t> ms: <n> shapes placed on their own, <h> housings beside
  a lamp, <f> fixture primitives, <s> static primitives`.
- **The structure**, made at extraction in a submit of its own, over the room's shared corner table
  (nothing uploaded again): a bottom level structure of the static copy (its runs as geometries), one
  of the fixtures, one of each housing (every primitive a candidate), one of each movable; instances:
  the static copy 0x01, the fixtures 0x02, the housings 0x10, each movable at `now x then^-1` (its
  entity's world transform now against the captured one; none while it is taken, not shown, or its
  transform is singular, as a scale animated to zero: it comes back with the scale), clutter and
  items 0x04, doors 0x08, a movable fixture 0x02. Shadow rays use 0x1D: no fixture shadows any lamp,
  and a housing is passed by the rays toward a lamp within 16 units of its box alone (the housing table,
  binding 10: its world-to-local rows, centre, scale and scaled half sides; ALC's box arithmetic in the
  shader), any other lamp's rays meet it. The 8-unit end gap stays. A candidate's primitive is its
  structure's geometry's first (the geometry table, binding 9, from the instance's custom data; a
  housing's with bit 23 and its number first) plus its number in the geometry. **Without the effects'
  structure** (refused, the parts not taken apart, a limit short) nothing is traced: the pass waits and
  the slotted lamps go back to ALC. Only the comparison's arm (`..._SCENE=room`) traces the bounce
  light's structure (its table `[0, opaque]`, mask 0xff). Binding 58 of the main pass keeps the bounce
  light's structure (the main pass traces nothing).
- **Moves.** Each frame at extraction every movable's place is read from the main world; an instance
  that moved by more than a ten-thousandth (of itself past 1) is written, and the top level structure
  is built again (never refitted) in the frame's encoder before the pass, only then.
- **Budget, the bounce light first.** The kept room is published to the effects only once the live
  updates made their buffers (their reservations come first). The effects' structure is made only
  where 64 MiB of the bounce light's 512 MiB budget stays free beside all of it; it reserves 256 bytes
  a primitive, 64 KiB a bottom level structure's allocation, 64 bytes an instance and 64 KiB for the top
  level, the geometry and housing tables (kept), the top level builds' scratch (kept for its builds
  again) and the bottom level builds' scratch (let go once the first build is done) [hypothesis: the
  entry's own per-triangle estimate, gpu.rs `structures`; the allowances ours; safe wgpu gives no driver
  sizes]. Where the driver gives a structure's sizes (S6, rtgi_volume/budget.rs `driver_sizes`) they replace the
  per-primitive and per-structure allowances, rounded up to 4 KiB, with 16 KiB a structure beside them
  (`DRIVER_SLACK_BYTES`) [hypothesis: the memory the backend binds to a structure's buffer beyond its
  size; not measured], which the charge line says apart (`of the bytes kept <n> the slack of 16384 a
  structure the driver sized`) for a later calibration.
- **Lines.** `rt shadows: <visit>: the effects' structure built: a static copy of <s> primitives in
  <g> geometries, <f> fixture primitives in <fg> geometries (skipped by shadow rays), <h> housings
  beside a lamp (...), <m> shapes placed on their own (<d> doors, <r> rigs, <p> moved by physics, <i>
  items, <q> repositioned since the capture; <mp> primitives), <n> instances in <k> slots (<j> of
  movables); first build <ms> ms on the CPU in one submit; <MiB> MiB reserved on the bounce light's
  budget (<held> MiB held, 64 MiB kept free for it); build times on the GPU: timestamps | no timestamps
  inside encoders on this device`; after 300 frames of the pass: `... over 300 frames of the pass: <c>
  instance changes of movables, built again <b> times (<mean> ms mean, <most> ms most on the CPU with
  the instance writes; <g> ms mean on the GPU over <t> timed builds, diagnostic; <n> instances in <k>
  slots)`. The GPU time is a timestamp pair around one build at a time, read back without waiting.
- **Aids** (with the hard arm): `NVF_PLAY_DEBUG_RT_SHADOWS_SCENE=room` traces the bounce light's
  structure as S1b did (the comparison's arm; the room is not taken apart);
  `NVF_PLAY_DEBUG_RT_SHADOWS_INSTANCES=N` exactly N movables' slots (the first N, or copies in turn past
  their number; 0 none) and `NVF_PLAY_DEBUG_RT_SHADOWS_TLAS=every` the top level built again every
  frame, for the build's cost at 0/50/200 instances; `NVF_PLAY_DEBUG_RT_SHADOWS_OPEN_DOORS=S` the door
  check below.
- **The door check** (a test aid's). Probed: each shape of a DOOR record placed on its own as a door
  that is a plate (its thinnest local side under half the others), at most 4: a ray through its
  captured box's centre along that side, 2 units past each face, under the shadow rays' own mask 0x1D.
  Once the structure is built: `door check: before: <a> of <k> rays met their own leaf (shadow rays'
  mask 0x1d); <j> leaves already off their captured place, by up to <x> units`. S seconds after the
  structure is built the aid opens every closed drawn door of a DOOR record that opens in place
  (containers' and terminals' rigs left alone) and tells the check; the leaves' places then are taken,
  and once those that left their opening (their probe's centre moved by more than half the probe) held
  still for 60 frames (at most 1,200 frames after the opening): per leaf a ray through the old opening,
  which must meet nothing at all (no closed copy anywhere in the structure), and one through the leaf
  where its instance is now, which must meet it: `door check: <n> DOOR leaves left their opening (of
  <k> probed); before, <a> of <n> rays met their own leaf; after they came to rest, the old opening
  clear for <c> of <n> and the leaf met where it is now for <d> of <n>: PASS` where n > 0 and a = c = d
  = n.
- **The first run's FAIL** (2026-11-27, the Saloon) [observed: its smoke log]: the verdict came 2.3 s
  *before* the aid opened the doors. The check took "moved" as "off the captured transform" and did not
  wait for the opening: all three probed shapes were already slightly off their captured place right
  after the structure was built and held still, so the after phase ran on closed doors (2 of 3 rays
  met their leaf, as before). The probes also took every shape under a door's rig, containers' and
  terminals' among them, and the doors' mask alone, blind to a closed copy in the static copy. Now the
  check probes DOOR leaves alone with the shadow rays' mask, waits for the aid's opening, and judges
  displacement from the leaves' places at the opening; the before line says how far the leaves were
  already off their captured place (why they were is not known yet [hypothesis: a pose put on the
  door's nodes after the capture]).

**Review round 2** (2026-11-27; where it differs from the bullets above, this holds) [design]:

- **Repositioned references kept for the visit.** Every reference moved.rs re-bakes in a visit is kept
  from the visit's first frame, and every build takes them, the first one too: a reference moved once
  between the capture and the first build is placed on its own, not left in the static copy.
- **Refusal goes back to ALC at once.** With no structure of the effects' (refused, not taken apart,
  or still being taken apart), the hard arm's pass is unavailable in that very frame (no waiting for a
  missing dispatch to age), and the view's uniform names no slotted lamp: ALC has those lamps back and
  their ambient occlusion is not held off as if they were RT-shadowed.
- **Housings.** A housing found at the capture is no instance of its own: its runs are geometries of
  the static copy's structure, after its own, every primitive a candidate, and the static copy's
  segment of the geometry table holds its geometries' count, their firsts and each geometry's housing
  (so the top level's slots are the static copy's, the fixtures' and the movables' alone). A **movable**
  (a promoted shape among them) is judged by ALC's size and 16-unit box tests at its pose and the
  slotted lamps' now, when either moved (`Scene::house`): a housing of slot k's lamp carries the other
  slots' bits alone (`MASK_SLOT << j`, 0x10 to 0x80) and a ray toward slot k uses the shadow mask 0x05
  with its own slot's bit, so slot k's lamp passes it and the others meet it. The static housings are
  judged in the shader against the slotted lamps where they are now. **Left**: a static shape that is
  no housing at the capture (no room lamp within 16 units) does not become one for a lamp moved or
  enabled beside it later.
- **The 4,096 cap** counts every shape that may move past it, a fixture's too (which stays classed
  among the fixtures): the refusal no longer depends on the shapes' order.
- **The bounce light pays nothing.** Without the hard arm the capture reads no rig or physics and the
  worker copies no lamp; with it, the room is taken apart (the housing scan with it) on a thread of its
  own after the entry's result is handed on (its inputs copied first); until it is done nothing is
  traced and the lamps are ALC's.
- **Budget under one lock.** The three reservations are made together only where 64 MiB stays free
  beside them (`Budget::reserve_leaving`): no trial reservation, nothing charged for the room left.
- **The comparison's arm** binds a 16-byte stand-in of the housing table (an array of vec4 binds one
  at least; the 8-byte geometry table broke the run with a validation error [observed: the smoke run of
  2afcaa756]).
- **Door check.** The aid tells the check the doors it opened (their references); the after rays are
  made from the leaves' poses at their dispatch and the verdict judges those; every probed leaf of an
  opened door must have left its opening; no PASS without rest (the 1,200-frame wait running out fails).
  The check's rays use everything a shadow ray of any slot meets (0xF5). Lines: `door check: <k> door
  shapes probed through their captured leaves` and `... <k> DOOR leaves probed ...`; `before: <a> of <k>
  rays met their own door's instance, their own leaf (the check's mask 0xf5); ...`; `door check: <n>
  door shapes moved (<n> DOOR leaves left their opening, of <o> probed of the <d> doors opened, <k>
  probed in all); before, ...; after they came to rest, the old opening clear for <c> of <o> and the
  leaf met where it is now for <m> of <o>: PASS`. The first run probed one leaf of the Saloon's two
  opened DOOR records [observed: the smoke run of 2afcaa756].
- **Lines.** The structure's line keeps `<n> instances in <k> slots[ (test aid ...)]` and adds `; <m>
  slots of movables, <h> housings in the static copy's structure`; the 300-frame line keeps its words
  (`... on the CPU to record; <n> instances in <k> slots)`) and a second line follows: `the effects'
  structure's builds over 300 frames: the CPU's time with the instance writes; <GPU time>; <m> slots of
  movables, <j> movables a housing of a slotted lamp now, <h> housings in the static copy's structure`.

**Review round 3** (2026-11-27; where it differs from the bullets above, this holds) [design]:

- **Static housings at any lamp.** Every small unmarked static shape (ALC's size test alone,
  `split::is_small`) is a housing: geometry-table entries and housing-table rows only, no top-level
  slot. The 16-unit test is the shader's, against each slotted lamp where it is then, so a lamp moved
  or enabled beside such a shape later passes it too. The cost: these shapes' primitives are all
  candidates (a few dot products each where a ray meets one) [to be measured: the VM A/B].
- **The bounce light's deadline untouched.** The entry's worker attaches the effects' inputs to the
  kept room by moving them (the scene's instance offsets taken out of it, the parts; no copy, no
  thread); the render world starts the taking apart on a thread of its own when it takes the kept room,
  after the entry's result was handed on, sharing the kept room's per-triangle map (an `Arc`). The work
  is given up when its room is let go (a visit left), and its result was that room's alone. No lamp
  position is copied any more (the housings need none).
- **Rigs read only with the parts.** The climb above a shape reads the rigs through a query of their
  own, used only when the parts are asked for; the bounce light's climbs (the capture without the aid,
  its lamps' reads) never touch it.
- **Door check.** One leaf of each DOOR record first, then more of them, up to 8 leaves (16 rays);
  every door the aid opened must be covered by a probed leaf whose rays all held (`<c> of <d> opened
  doors covered`, the uncovered ones named after a FAIL); rest is looked at again at the dispatch (a leaf
  that moved since waits anew). In the Saloon one of the two opened doors had no probed DOOR leaf in the
  run of 2afcaa756 [observed]: the check now says so and fails there unless its leaf is found.

**Review round 4** (2026-11-27) [design]: the meshes' boxes for the parts are found once a mesh (a
file's block's is its drawn box, which its read arrays match bit for bit: no scan; a copied mesh's by
one scan), not once an instance; the render world moves the effects' inputs to their worker (let go
when it is done; the per-triangle map stays shared with the bounce light); the door check samples the
leaves while its after phase waits for the dispatch (rest is judged on fresh counts there); the pass
counts the housings' candidates apart from the alpha-tested ones (`... alpha candidates a frame, <h>
housing candidates a frame, over ...`); the leaf counts' smoke ranges follow the design's 8.

Tests (unit): the parts (every primitive once, the movables out of the static copy, fixtures apart,
the most refusing the structure with fixtures kept as fixtures, housings by ALC's rule, a repositioned
reference promoted), the geometry and housing tables (a housing passed by its own lamp alone, ALC's
gap and the shader's constants), the masks, the instance list and the aid's copies, a movable's
transform and a singular one left out until it recovers, the door probe following its leaf and the
check's verdict, the device's limits, the bytes, the assembly's parts following their instances with
the bounce light's scene unchanged and no record asked without the aid, a reference made while the
game runs taken as moving, `instance_firsts`, and the bounce kernel's three masks still 0xff.

Not measured or looked at yet [design, to be checked]: the structure's build time, memory and the
frame's cost (VM, 0/50/200 instances); stills of the Saloon's bar clutter and a door; housings in
Doc's house and the Saloon (counted in the structure's line).

## What the main session measures (S1a, S1b)

- Smoke: `rt-shadows-off`, `rt-shadows-plumb`, `rt-shadows-spike`, `rt-shadows-refused-rays`,
  `rt-shadows-refused-limit`, `rt-shadows-refused-room`, `rt-shadows-travel` (tools/smoke/scenarios/).
- Warm restart with the pipeline list on (`NVF_PIPELINE_MANIFEST=1`): a spike run, then a spike
  run again (the complete summary of its RT recipes after the admission: at least one replayed,
  none failed or given up; no failure in the list; no validation error), then a run without the aid (the `held back` line, no
  validation error).
- VM 4080 SUPER A/B, 3+3 with spare rounds: aid off against `plumb` (frame period about 0 apart),
  pipeline count and compile time warm and cold.
- S1b smoke: `rt-shadows-hard`, `rt-shadows-hard-saloon`, `rt-shadows-hard-cycle`. Stills at
  1280x720, Doc Mitchell's house and the Prospector Saloon, `hard` against F6 off and the debug
  view. VM arms at 1440p in Doc, the Saloon and Vault 21: aid off, `plumb`, `hard` (the rays and
  alpha candidates a frame from the visit's line).

## What the main session measures (S2)

- Smoke: `rt-shadows-movables`, `rt-shadows-movables-saloon`, `rt-shadows-doors`, `rt-shadows-tlas-200`,
  `rt-shadows-movables-bounce` (the bounce light's live checks pass with the effects' structure on),
  `rt-shadows-scene-room`; the S1a and S1b scenarios as before.
- VM 4080 SUPER A/B, 3+3: `hard` with `NVF_PLAY_DEBUG_RT_SHADOWS_SCENE=room` (S1b) against `hard` (S2);
  the build with `NVF_PLAY_DEBUG_RT_SHADOWS_TLAS=every` at `NVF_PLAY_DEBUG_RT_SHADOWS_INSTANCES=0`, `50`
  and `200` (the structure's lines give the CPU's time; the frame's comparison the GPU's).
- Stills at 1280x720: the Saloon's bar (bottles and glasses) hard against off and the slots' debug view;
  a door before and after `NVF_PLAY_DEBUG_RT_SHADOWS_OPEN_DOORS`.

## The settings rows (2026-11-28)

[design] `engine/nvforever/src/rt_settings.rs` holds the player's rows; the aid still wins where it
is set (`rt_shadows.rs` `arm`), so every scenario with it runs as before. Without the aid:

- **Ray-traced lamp shadows** on: the hard arm, its mode hard from the start (as the aid's).
- **Bounce light look** Softer or Pronounced, lamp shadows off: the hard arm too, its mode **off**
  from the start (`start_mode`). The contact rays read the visibility pass's second channel at
  half resolution (`NVF_RT_HALF_CONTACT`), so they need the effects' structure and the pass, not
  the lamp shadows: with the mode off the pass still dispatches while the visit's bounce light is
  shown (`rt_shadow_pass`: `frame_mode == Off && !half_visible` is the only early way out), with
  an empty lamp list, so no direct ray is traced (render.rs `direct_lamps`); the view's uniform
  carries mode 0, so `nvf_rt_slot_of` gives no slot and the lamp loop and the ambient occlusion's
  lamp factors read as without the hook (the `NVF_RT_SHADOWS` hooks in the vendored `pbr_functions.wesl`, the `nvf_rt_slot < 4u` terms); the
  pass is not available to the slots (`available`), so ALC keeps every lamp. What it costs over
  the faithful look is the structure's build and upkeep and the contact pass; the patched lamp
  loop's visibility read stays.
- [design] For indoor probe bounce, `NVF_PLAY_DEBUG_RTGI_CONTACT_AO` defaults to `darker`.
  G is screen-space visibility and C is contact visibility. Both take the same per-channel
  multibounce fit with the receiver's diffuse colour when enabled. Material occlusion multiplies
  both. The weight w is the sum of matching, traced bilinear tap weights times the receiver's
  side weight (contact strength divided by the configured strength). The default blends G
  toward min(G, C) by w. An open overhead ray therefore preserves screen-space creases.
  `replace` blends G toward C by w. An untraced tap, a depth mismatch or a horizontal receiver
  supplies zero weight. `stack` keeps the previous product of G and raw contact visibility.
  With screen-space occlusion off, contact alone attenuates the material-occluded bounce.
- [documented: `rt_settings.rs` LOOKS, `ssao.rs` LIGHTING_STRENGTH, `ssao_lighting.wesl`
  nvf_ao_multibounce_linear] At full coverage, full side weight and full blockage, the packed contact
  visibilities are 94/255 (Pronounced) and 122/255 (Softer). Relative to stack, darker can
  increase the probe term by at most 255/94 (2.71×) or 255/122 (2.09×), since it never exceeds
  G. At raw G = 0.45, a white channel with multibounce gives G = 0.865. Pronounced then
  goes from 0.319 to 0.791 and Softer from 0.414 to 0.865. For a black channel the corresponding
  pairs are 0.166 to 0.369 and 0.215 to 0.450. These are linear bounce multipliers before other light.
- Both: the hard arm in mode hard, with the contact rays.
- F6 (and F7, F8, the debug line) exist only in a build with the aids.

The device's refusal of the RT bindings greys the lamp shadows row for the run (no ray queries, a
limit short, or the bounce light's known-crash rule, #8069: AMD integrated graphics on Windows,
asked after the ray queries and before anything of the effects is made, unless the player's INI key
`rt-ignore-known-crash` admits the adapter anyway, rtgi-entry.md "The device"); the look's row greys
only with the bounce light's refusal (its fit still acts without the contact rays). A refusal greys
a row only while it is off (a look: Faithful, `rt_settings::refused_status`): a greyed row takes no
edit, so a row stored on would stay on, refused at every start, with no way to turn it off in the
game. While on it stays live and its note says the refusal (`refused_note`, "No ray tracing on this
GPU, so this does nothing. It can be turned off, not on again."); once off it greys. Under Physical
lighting the lamp loop's hook is not installed, so the lamp shadows row is greyed there
(`nvf_settings_layout::NEEDS_CHOICE`), and its value, kept On while greyed, does not start the hard
arm either (`effects_wanted`, the same rule): no device check, no per-frame systems, no structure
for a hook that is not made. The look's row stays live: under Physical lighting it sets the physical
bounce's gain alone (rt_settings.rs `LOOKS`' physical column, rtgi-volume.md "Under Physical
lighting"), and its contact rays are not asked for (`rt_settings::tuning` gives no display values
there), so Softer or Pronounced alone does not start the hard arm (`effects_wanted`) and nothing of
the effects is built for them.

## Not yet

Actors (S3); softness and history (S4); the housing rule for shapes that move
(a moving shape beside a lamp is an ordinary movable).
