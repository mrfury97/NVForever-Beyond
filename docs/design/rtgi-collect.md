# Collecting a room for the bounce-light solver (#3009)

Part 6 of [the solver's plan](rtgi-solver.md): what the solver takes (meshes and textures as plain
data) out of the running game. All of it is home-grown, none of it a claim about the original game.
**Built: the reader**, the arrays of a drawn mesh and the texels of a drawn texture that light rays
read; **the capture** of what a room draws in one frame; **the putting together** of it into the
solver's input on **one worker** (nvforever `rtgi_collect`). **Nothing in the game calls it**: a
developer aid collects each interior once and says one line. Solving it under the loading screen is
slice 7's.

## The files are read again

Meshes and textures leave the main world when they go to the GPU (`RenderAssetUsages::RENDER_WORLD`)
[documented: `nvf-assets` `nif_spawn.rs` `build_mesh_desktop`, `texture.rs` `checked_image_layers`].
[design] A worker reads the same files a second time through the same mounted VFS; nothing is kept
while loading but one `u32` per static or rig entry of a prepared model.

- `ModelCache::sources`: for mesh ids the model's path (the cache key before its first `|`), the
  shape's NIF block and name. [design] A block names a shape where an ordinal would not: a skinned
  shape has a second mesh, a hidden one that a controller shows is the rig's alone, other hidden,
  helper, editor and rejected ones are nowhere, and it is the same in every variant of a file.
- `TextureCache::sources`: for image ids the resolved path, the usage and whether it is the clamped
  copy; the workers' entries too. A cube map is refused.
- [design] An id with two different answers is `None`. No loader makes one.

[design] **Assumption: files do not change while the game runs**; a loose one is opened again by its
name. Compared is that a block is a shape (not of which kind), its name and its positions' box bit for
bit, and a texture's sides, levels and format. What changed and kept all of these is not told apart.

## A model's shapes

`model::geometry::geometry` gives the wanted blocks' positions, normals, first texture coordinates,
colours and indices in the drawn mesh's order, by the loader's own functions (`shape_props`,
`NumericRejections::admit`, `fix_vertex_colors`). It makes no handle, material, tangent or clip, and
counts and logs nothing (but for the game's warning of a panic that is caught).

- [design] It does not ask whether the loader draws the shape: it is asked for drawn meshes.
- A skinned shape is its bind pose, as its static copy is drawn. Vertex morphs are the stored pose:
  those meshes stay on the CPU and the caller takes them from there.
- [design] One shape that is not there, has another name or has nothing to draw is the whole file's
  error, and so is a panic in a broken file: a lost wall lets light through.

## A texture's levels

`texture::levels::read` reads the whole file and decodes only the levels that rays read, as RGBA8:
`nvf_rtgi::levels_read`, the rule of `Sampler::new`, the alpha's level where **any** material with the
texture has a cutoff. BC1 to BC3 that the GPU has as blocks by `texpresso`, all that the loader
decodes as it does; BC7, BC4 and BC5 are not decoded. The colour space and both axes' wrap are the
drawn image's; the app's default sampler and a border are refused, not guessed. A texture that is not
had again says why (`Lost`); what is made of it is the caller's to say, which knows of alpha tests.

## The capture

`Capture::take` (`rtgi_collect/capture.rs`) is **one pass over one frame** on the main thread, a
plain function of the world callable on any frame: in `Last`, after transforms and visibility are
propagated. Nothing is listed over frames before it and nothing of an earlier frame is believed.
[design] What it reads:

- **Shapes**: every entity with a mesh and a NIF material. Out: skinned meshes, anything under an
  actor's rig, effect overlays, solid cores, first-person shapes; what is not in the place's layer
  (an interior's is its current place slot's, B or C after a seamless door, place_layers.rs; a
  window's is slot A's, layer 0) (a room-culled shape is moved to another layer by the view and is
  in); what `InheritedVisibility`
  does not show; what has no reference above it (particles); the full-detail ring's draw-only copies
  and what is under another cell than the interior's (what is under no cell, made by scripts, is
  in); added, multiplied, plainly blended and refracting materials. In: opaque, alpha-tested,
  decals, and blended shapes with a cut that write no depth. [design] A source-over blend with
  authored emission also has a separate capture path for light samples. Rays pass through it.
- **For the RT effects alone** (docs/design/rt-shadows.md "S2"): each shape's entity, whether it is
  a light fixture's (light_shadows.rs `LightFixture`) and what may move it (a door's rig, another
  posed rig, physics, a reference made while the game runs; an item and a DOOR by its record, on the
  worker), kept beside the instances in the scene's order (`Collected::parts`). The records are asked
  and the meshes' boxes found only with the RT shadows' hard arm (`Limits::parts`); else the parts are
  empty. None of it is in the scene, its order or its numbers.
- **Never `ViewVisibility`**: under the loading screen every mesh is drawn unculled
  (`pipeline_prewarm` puts `NoFrustumCulling` on it), and the room is the whole cell whatever the
  camera sees.
- **Meshes** by handle: one that stays in the main world (its usage has `MAIN_WORLD`: a morph, a
  private copy) is copied as it is in the frame, its size looked at before anything is copied, at
  most 2 MiB a visit. Any other is had from its file and block (`ModelCache::sources`) with its
  drawn box, even while its arrays can still be read before the renderer takes them, so that the
  same wall is had the same way in every frame; else none, for the worker to judge.
- **Materials** by handle, their numbers as the solver takes them (the shader's two alpha tests as
  one cutoff); **textures** by handle, their file (`TextureCache::sources`) and what is drawn of
  them (`Drawn::of`), or why not.
- **Lamps** that shine (shown, in the camera's layers), in display values (lights/display_shader.rs:
  colour x intensity x exposure / 4 pi^2), a flickering or pulsing one at the middle of its motion
  (`LightMotion::mean`); directionals that are shown and in the camera's layers (a terminal's or a
  menu's own key and fill lights are on a layer of their own); the ambient, which must carry the
  display sum's mark; the interior's rooms.
- **Lights that follow the player or live a moment are no part of the room**, and are counted: the
  Pip-Boy's (flashlight.rs `PlayerFlashlight`), muzzle flashes and explosions (shot_fx.rs, their
  `ShadowSource` says transient), the arms' shade light (player_body.rs `ArmsShade`, a
  thousandth of the sun while first-person arms are drawn), photo mode's (`PhotoLightSource`) and a
  light a script attached to the player or an actor (nif_mirror.rs marks it `OnActor` when it
  attaches it, as the player's rigs hang under the world's root; one under an actor's rig is left
  out too). One a
  script attached to a placed object of the room, and fixtures that flicker or pulse (at their
  mean), are in.
- **Ancestry** is climbed once for all that share it, each answer kept with how many entities are
  above it: a shape or lamp with more than 64 above it refuses the visit, the same whichever was
  climbed first.

Refused: no world camera, an ambient without the mark, a transform that is no number (an
interior's; the exterior window leaves such a solid shape out and counts it, as where it is cannot
be told, so neither can whether it is in its box, #8341), a shape too
deep, more than 40,000 shapes, 2 MiB of copied arrays, 4,096 lamps and directionals or 1,024
rooms. Its time is measured (a target of
4 ms, not a gate) and said by the aid.

## The worker

`rtgi_collect/worker.rs`: one thread at a time with a cancel flag, keyed by the visit (cell,
travels, game: rtgi_volume.rs `Place`), looked at once a frame with `is_finished`, **never joined on
a frame**. Another visit cancels it; what it gives after that is dropped, then the current visit is
looked at. No queue: slice 7's job coalesces requests. A panic in the work is its result. On it run
the navmeshes' winners (`fnv_nav::NavRecords::read`, of the whole load order), the floor (`walked`)
and the putting together. It gives back counts; what it made is dropped there, but where a dump
is asked for, which is written only once the visit has taken the result.

## The developer aid

`NVF_PLAY_DEBUG_RTGI_COLLECT=1`, in builds with the aids: each interior once, when nothing of it has
been spawning for 2 s (a cell still spawning, the interior not in); still spawning 6 s into the
visit refuses it, as a wall that is not there cannot be missed later. Actors still waiting for their
parts do not count: they are left out anyway. Under a start's screen the visit's game is none until
the scripts are made and a save is put back, so nothing is taken before. It solves nothing and binds
no volume. One line, `rtgi collect: <cell> visit <n>: ...`: instances (and those left out as actors
by record), the shapes and why they were left out, meshes (files, copied), materials, textures
(grey, white), lamps, directionals, rooms, floor triangles, seeds, triangles, MiB; the capture's
milliseconds in its one pass and the worker's. Or `refused, <why>`.
The line also counts the transient lights left out. `NVF_PLAY_DEBUG_RTGI_COLLECT_DUMP=<folder>`
writes the solver's input in the private lab's scene dump format for comparisons off the game, on a
thread of its own once the visit has taken the result: `scene.bin` and `scene.json` are written
into a staging folder beside the destination that the writer makes itself (one that is there is an
error, never reused or removed), every path asked of `fnv_install::guard_write` at the time, and
one rename makes it `<folder>/<CELL>-visit-<travels>-game-<game>/`, or the next number where that
name is taken, also by a writer that renamed first. What fails removes only its own stage and
leaves no part of a pair. Game
data: never committed, never into the game's folders. Without the aid the plugin is not added. Smoke: `rtgi-collect`.

## Putting it together

`assemble` takes what a room was seen to draw in one frame (instances with their reference, mesh,
material and place; where each mesh is had from; materials; base colour textures; lamps in display
values; directionals; the ambient; rooms) and the floor's triangles, and gives the solver's input:
`SceneInput`, `LightState`, the floor and its `Seeds`. It reads through a `Files` trait (the VFS in
the game, made files in the tests) and is pure otherwise. [design] All of it:

- **Actors first**: an instance whose reference's base is an NPC or a creature is left out by its
  record. Only then is a surface that has neither a file nor arrays on the CPU the visit's refusal.
- **Meshes**: of files by path and block, one file open at a time and every block once; every
  mesh of one block must give it the same name and drawn box, else the visit is refused. Those
  copied in the frame (a morph, a private copy) by their content. A file that is not had, or one
  whose shape is not the drawn one (6a's checks), refuses the visit: a lost wall leaks light.
- **Textures**: the levels read where **any** drawn material with the texture tests its alpha. One
  that is not had, or not from the caches, where nothing tests it: one texel, grey for BC7, BC4 and
  BC5 (no decoder here) and white else, counted. Where a surface tests its alpha: refused, since neither solid
  nor empty is what is drawn. No texture bound: the material's colour alone, no fault.
- **One order**, whatever order things were seen in: meshes by path and block, the copied ones after
  them by content (lengths, then bits); textures by path, usage, colour space, both wrap axes and
  levels; materials by texture and every number; instances by reference, mesh, the transform's bits
  and material; lamps, directionals and rooms by all that the solver sees of them. Floats compare as
  `total_cmp` does. Equal meshes, textures and materials fall together; **equal instances all
  stay**. The numbers are the sorted order itself.
- **The floor** (`walked`): the winning NAVM of every FormID over the whole load order
  (`fnv_nav::NavRecords`, deleted winners left out), those whose own DATA names the cell wherever
  they are stored, but those initially disabled, in FormID and record order as stored
  [documented: docs/spec-notes/navmesh.md §2]; `Floor::new` sorts its own copy.

## Limits

[design] The translucent sampler integrates 32 equal-area strata per shape, at most 256 shapes,
256K triangles and 64 output samples per room. It retains up to 12 MiB of file mesh arrays and
8 MiB of decoded texture levels. Capture allows 2 MiB of live arrays for blends. NIF blocks
and texture views are requested by path. A room can hold up to 20 MiB of shared input files
from the ordinary pass for reuse. A shared file that cannot be held is omitted from sampling.
The NIF file length is checked against the remaining mesh budget before geometry decoding and
the extracted arrays are charged by actual size. The drawn mip dimensions give the combined
RGBA8 size of the selected colour and alpha levels before decoding.

[design] When some normal octants of a retained shape have no lane, all its strata are compacted
together in descending octant flux order. Each equal-flux interval keeps its midpoint stratum's
position, normal and sidedness. Its summed area and area-weighted RGB preserve the shape's
integrated emission. Equal refinement bids share a round or stop together. The log counts whole
shapes omitted, folded octants and zero-area output samples separately. It gives the maximum
distance at which a folded sample could hit the solver's per-probe half-sphere cap.

[hypothesis] Budget one eighth of the time left after assembling the floor and ordinary scene
for this optional pass, reserving the other seven eighths for preparing and solving the room.
[design] The worker checks the sampler clock between reads and during triangle traversal. If it
expires, the worker logs zero samples and the full omitted shape count and continues the solve.
Discarding partial samples keeps file timing from choosing which fixtures light the room. The
visit's cancel flag and give-up deadline take precedence.

[design] Ours, each looked at before the work it bounds.

- `Vfs::read_at_most`, by the caller's numbers: an archived file's stored size before its buffer is
  made and the size its block declares before it is inflated; a loose file by the opened file's
  length, and not read on past it. A refusal names the path and the number. Other reads count in
  `fnv_vfs::read_stats`.
- A texture file 64 MiB, stored and decoded; a level that is decoded 2,048 texels a side. A model
  file read again by the aid's worker: 64 MiB stored, 8 MiB decoded.
- Put together: 20,000 instances, 4,096 model files, 4,096 textures, 4,096 lamps and directionals,
  1,024 rooms, 1,000,000 triangles of all instances, 64 MiB of arrays and texels.

What a decoded NIF takes beside its bytes, and the time and memory of a room, are not measured.
