# Seamless doors (#5771)

With the NVF Features row Seamless doors on, no load door shows a loading screen. The far
side of the door the player stands at is loaded ahead; E on that door then cuts straight
to it, and E on a door whose far side is not in yet turns the screen black until it is.
Doors whose far side cannot be loaded ahead (worldspace gates, teleports within a
worldspace) and doors a script activates travel as before, behind plain black instead of
the loading screen. The NVF Features row Door transition (§5) can put a short fade under
every such crossing, and in its third value open the door a little first; its default
keeps the cut as it was. [design, #8227]

Nothing here describes the original game, which shows a loading screen at its doors
[observed by playing: docs/spec-notes/loading-screens.md §4a]. Every rule below is
NVForever's own design and is tagged `[design, #5771]`; counts from the masters' data are
`[observed: fnvtool sim seamless-doors]`.

## 1. Owner decisions

- NVForever only, no stock-game plugin. Settings row `seamless-doors`, NVF Features ›
  World Interaction, off by default; off, every load door shows its loading screen as
  before the row. Co-op sessions keep the loading screens. [owner 2026-12-04; the row and
  its tab confirmed, owner 2026-12-06, #6118]
- The doors that opened onto the live room beyond (the door swinging, the room drawn
  through the doorway, walking, shooting and seeing through it) are dropped: too many
  bugs. Using a door takes the player to the other side with no loading screen instead:
  at once under Instant when the far side is loaded, else after a short black held until
  it is (or a short fade under Fade/Fade, door opens a little, §5), then the black
  clears. No walk-through and no view through the doorway. A small cosmetic
  opening of the door itself is allowed as the Door transition row's third value (§5).
  [owner 2026-12-05; narrowed by the 2026-12-15 decision below, #8227]
- Video comments asked for a short fade instead of the immediate snap, and for the door
  opening a little before going through. The owner asked for both on 2026-12-15: "the
  door doesn't need to fully open, just a little". The Door transition row's Fade and
  Fade, door opens a little values are that cosmetic opening; it is never the live room
  beyond, and never touches the door's open state, collision or simulation (§5).
  [owner 2026-12-15, #8227]
- Every door: exterior↔interior, interior↔interior, worldspace gates, teleports within a
  worldspace, and a script's Activate of a door. Fast travel, a script's MoveTo and save
  loads keep their loading screens. A door whose far side is not ready holds plain black
  until it is, with no time cap and no fall back to the loading screen; a watchdog only
  logs what the black waits for. Gates and teleports within a worldspace cannot be loaded
  ahead as a second exterior: they fade to black, load the destination under it and fade
  in, the loading screen's work behind black. [owner 2026-12-05]

## 2. Places

- At most two places are live: the **current** place (the player's) and one **staged**
  place, the far side of the door the player stands at. [design, #5771]
- The resources that mean "the current place" keep that meaning: `nvf_play::Location`,
  `nvf_play::phys::PhysState`, `nvforever::world::Streamer`, the sky's interior state. A
  crossing swaps their contents with the staged ones (`PlaceSwap`, one exclusive system),
  sends no `Travel`, shows no loading screen and despawns nothing. The simulation's player
  is put at the door's arrival in the cell entered, and the game enters that cell as
  through a door (`Game::complete_door_crossing`, `Game::player_entered`): `fnv_game::Game`'s
  loaded cells are the current place's alone, the staged place's never loaded for the
  scripts before it is entered (no OnLoad, no cell reset ahead). [design, #5771]
- The staged place lives in `nvf_play::seamless::Staged`, `nvf_play::phys::StagedPhys` (a
  second rapier world), `nvforever::world::StagedStreamer`, and its render entities under a
  second world root. [design, #5771]
- After a crossing the place left becomes the staged place, ready: the arrival door's
  partner is the door just used, so E on the door arrived at cuts straight back. [design,
  #5771]
- Saves never hold staged state; a load starts with nothing staged. [design, #5771]

## 3. Which doors load ahead

`stage::stage_rule` decides, from the door's link (`fnv_sim::refs::RefTable::door_link`):
[design, #5771]

- **Ahead**: a link with an interior on one side (exterior to interior, interior to
  exterior, interior to interior) whose partner leads back to it (after a crossing the
  place left is staged behind that partner), not into the place the player is in, and
  outdoors only into the worldspace drawn (nvforever draws one exterior at a time; inside
  an interior, the worldspace last walked in).
- **Behind black**: a worldspace gate, a teleport within a worldspace, a partner leading
  elsewhere, a teleport within the place, an exterior of another worldspace than the one
  drawn. Two exteriors are never live at once.

The masters' load doors [observed: fnvtool sim seamless-doors, the ten masters]:

| | count |
|---|---|
| ExteriorInterior / InteriorExterior | 488 / 488 |
| InteriorInterior | 274 |
| WorldGate / SameWorld | 106 / 22 |
| ahead / behind black | 1248 / 130 |

The two links with an interior that go behind black are doors whose partner's own
teleport leads to a third door: REPCONMainDoor 0x00087A6B and 0x000CAEB5. [observed]

## 4. Staging

- Five times a second (`SELECT_PERIOD`), with the row on, no loading screen up, the
  renderer settled around the player, the game being played and no crossing under way,
  the load doors of the current place (`compass::doors_of`) are weighed. A door is a
  candidate when it loads ahead (§3), both doors are in the world (enabled, not deleted),
  the player can open it (no lock against them, `World::locked_against`: a door that wants
  a key they lack, or that only picking opens, is staged once it is unlocked) and the eye
  stands in front of its opening: frame-local `n` in (0, `STAGE_NEAR`],
  `|u| <= n + half width`, with nothing more than `RAY_SLACK` before the opening on the ray
  from the eye to its centre (the door itself, actors and moving bodies left out).
  [design, #5771; observed 2026-12-06: the Goodsprings gas station's door, "This lock
  requires a key.", staged at a cost of 17 ms of the main thread]
- A door's opening (`fnv_world::doorway::door_frame`) comes from its DOOR record's bounds
  (OBND) and its placement: the thin horizontal axis is the normal, turned to face the
  door's arrival marker (the partner's XTEL); no opening when its up axis leans past
  `UPRIGHT_MIN` or it has no bounds, and then one at the door facing its marker (a hatch, a
  ladder). [design, #5771]
- The nearest candidate is staged; one `NEARER` of the staged door's distance or less for
  `DWELL` seconds takes its place. The staged place goes once the eye has been past
  `STAGE_FAR` of its door for `RELEASE_AFTER` seconds. Another door into the place staged
  (a building's second door) keeps what is loaded and waits only for the cells around its
  own arrival; E on it cuts at once when the staging holds that arrival already (an
  interior, staged whole, or outdoors an arrival in the staged arrival's cell, the staged
  physics ready around it): the staging passes to it (`Staged::pass_to`). [design, #5771]
- The staged place is ready once nvforever reports its cells drawn for this destination
  (`StagedRender`), its residents' arrival (below) is over (`StagedArrivals`) and its
  physics world has every cell around the arrival (`phys::staged_ready`, the cells door
  travel loads before it puts the player down). [design, #5771]
- Released at once, but not while a crossing is under way (it finishes first): the row
  turned off, a co-op session, either door disabled or deleted. Released whatever, a
  crossing with it: any travel, behind a loading screen or behind black. A place nvforever
  does not draw ahead (an exterior of another worldspace than the one drawn, which §3 never
  stages) is reported back (`StagedRender::declined`): it is released, never staged again
  in the run, its doors go behind black, and a crossing already holding black for it
  travels behind black (`stage::declined`) rather than waiting for ever. [design, #5771]
- Render isolation: fixed layer slots (place, water, decal layer: A 0/1/12, B 5/6/24, C
  27/32/33). The exterior is always slot A; interiors take B or C, whichever the other live
  place does not hold. Cameras and lights marked `SlotAware` see their place's slot; room
  culling resets at every crossing. The staged place is never on screen: its residents are
  drawn at their navmesh feet under its root, its particles and add-on sounds stay silent.
  [design, #5771]
- Nothing of the staged place takes part in the current place's play, as nothing of an
  unloaded place does: detection, NPC fights and weapon uses, the alarms allies pass on,
  actors' footsteps and creature sounds, doors' and objects' animation sounds and the lamp
  shadows' budget leave its actors, lights and objects out (`world::in_staged_place`). Its
  coordinates can be the current place's: the Bison Steve hotel's two floors share theirs,
  and before this its Powder Gangers were measured against the player on the other floor
  and called by a fight there [observed 2026-12-06, smoke `seamless-door-interior`].
  Likewise a crossing leaves the place left's shots, hits on their way and blasts behind,
  as a door travel does (#1986), in the swap's frame before they step again, and the
  interior safety net forgets where the player stood there (`player.rs` `interior_net`).
  [design, #5771]
- When it has loaded, it gets a loading screen's arrival (`residents::Core::arrive_staged`,
  the rules of `Core::arrive`): its residents and those of the interiors behind its doors
  that the player did not see in the last game hour are put at their package's place, on
  their furniture. Nobody sees it: the place is never on screen, and a walk that would end
  in the place the player is in is walked instead of skipped (`fnv_ai::Ai::arrive_unseen`).
  A place staged anew gets it, and so does the place left at a crossing, kept staged (the
  interiors behind its doors); the crossing itself moves nobody. It runs in play, so each
  frame places for about 2 ms (`STAGED_ARRIVAL_BUDGET`) and the rest wait for the next:
  Novac's 16 residents took 8.6 ms in one frame [observed 2026-12-06, smoke
  `seamless-door-arrival`]. [design, #5771]
- Its residents are in the AI's high process (packages, walks, sandboxes) on its navmesh,
  with no physics character, so a cut finds them where they went; conversations and hellos
  want the player in their place (fnv-ai `social.rs`), so none starts there. An NPC whose
  walk takes it through a door between the two places, or that a crossing brings along, is
  drawn anew under the other root (`residents.rs`). [design, #5771]
- Physics: the staged place has its own `PhysState` (own world, loader, cells, doors,
  NPCs); it streams on the loader thread only and steps only while something in it moves.
  [design, #5771]

## 5. Activation

Set `NVF_DOOR_PREWARM=0` before launch to keep the original door pipeline behaviour
[design, #8317]. This leaves the Seamless doors setting alone. The game makes this
choice once when building the schedules. Restart after changing it.
On macOS, iOS and iPadOS (`apple_metal`), the game keeps the original path even with
`NVF_DOOR_PREWARM=1` because Metal can block the render thread while creating pipelines.
Other platforms enable the optimization by default in play mode.

E on a load door, with the row on and no co-op session, goes one of three ways [design,
#5771]. Cut and Held still say whether the far side was ready at E (`SwapMode`); the
Door transition row below decides whether either fades [design, #8227]:

- **Cut**: the door's far side is staged and ready, and it is a place drawn as the current
  place before in this run (`Staged::seen`), so its meshes' pipelines are made. Its teleport
  is deferred (the simulation does not move the player); the swap goes out in the next
  frame's physics pass, before that frame is drawn: the first frame drawn after the press
  shows the place entered, with no fade under Instant (the default) [design, #5771;
  #8227]. The camera moves with the player, and every
  temporal history (TAA, upscalers, motion) is cut (`SwapCount`). The player stands at the
  door's XTEL with its heading, the pitch kept; the game then completes the arrival
  (`Game::complete_door_crossing`: the door's arrival, the cell entered, teammates and
  followers brought along, and pursuing fighters noted to follow after a delay, #5580).
- **Held**: the door loads ahead (§3) but its far side is not ready (nothing staged,
  another door staged, or still loading), or it is a place never drawn in this run. Its
  teleport is deferred too; its far side is staged at once, replacing anything else staged.
  The screen goes black over `FADE_OUT` and stays black until the far side is ready,
  however long that takes; the swap goes out at full black. While it waits, the staged place
  streams with the frame's whole spawn budget.
- **Behind black**: the door does not load ahead (§3). The activation goes as without the
  row (the simulation moves the player) and its travel goes through the loading screen's
  machinery with plain black instead of the screen (`Loading::black_next`): no picture,
  tip or emblem; the black is full at once, as the screen it stands for (a fade up before
  the travel made Freeside's east gate 0.17 s slower than its loading screen [observed
  2026-12-06: 1,640 ms against 1,460 ms with the row off]), the game is held while the
  destination loads, and the black clears over `FADE_IN`.

The **Door transition** row (`seamless-door-transition`, label "Door transition", NVF
Features › World Interaction, right after Seamless doors) chooses how a Cut or Held
crossing is shown; it does not change Behind black travel, co-op (which keeps its
loading screens) or fast travel. It is greyed, not hidden, while Seamless doors is
off. Three values, a list; the first, Instant, is the default, so nothing changes unless
the player picks another; the seamless-door scenarios keep their meaning [owner
2026-12-15, #8234: the row allowed on NVF Features, default Instant]:

- **Instant**: exactly as above. A cut swaps in the next frame with no black; a held
  black uses `FADE_OUT`/`FADE_IN` as today. [design, #8227]
- **Fade**: every crossing, a ready Cut too, fades, and the black is up and gone in the
  time the crossing needs, no longer [owner 2026-12-20: the fade covers the loading only,
  and a ready door's is quick, not a set time]. Before the swap the screen takes the
  blacker of two straight lines (`fade::faded_black`): one from 0 at E to full over
  `FADE_OUT` (0.18 s), as a held black's, and one from the moment the far side is ready
  (`Crossing.ready_at`: at E for a door staged ahead) to full over `FADE_QUICK`
  (0.10 s). The swap goes out at the first frame with the screen full black
  (`fade::earliest_swap`: `FADE_QUICK` after the far side is ready at the latest, and
  never later than `FADE_OUT` after E) and the far side ready: a door staged ahead in
  0.10 s, a Held crossing when its far side is in. The black stays full from the swap
  until the place entered is drawn (below), then clears over `fade::clear_secs`: the
  time the place took to be drawn after the swap, at least `FADE_QUICK` and at most
  `FADE_IN` (0.25 s). A place drawn at once clears in 0.10 s; one that compiled shaders
  for seconds, in 0.25 s. [design, #8227]
- **Fade, door opens a little**: as Fade, and the door used stands ajar first. The door
  opens over `AJAR_SECS` (0.45 s, smoothstep: `fade::ajar_progress`) with the screen
  still clear, and the black starts no earlier than `AJAR_FADE_FROM` (0.35 s), so the
  door is seen opening before the screen goes dark [owner 2026-12-15: the fade came
  before the door could be seen to open]. From there the screen rises over
  `AJAR_FADE_SECS` (0.30 s) while the far side is not ready; ready, it is full
  `FADE_QUICK` after `AJAR_FADE_FROM` at the latest, at 0.45 s, as the door is open its
  little way. The swap goes out then at the earliest and the far side ready; then as
  Fade. [design, #8227]

The ajar pose is cosmetic only [design, #8227]: every load door with bounds swings as
one piece about the vertical edge of its opening (`Crossing.link.near`), outward, toward
the side the player stands on, by `LEAF_ANGLE` (0.07 rad, about 4°) at full progress; at
progress p, p × `LEAF_ANGLE` (nvforever `doors.rs`, `AjarLeaf`). It does not depend on
the model: a door with or without an "Open" sequence moves the same way, and no node of
it is posed. Outward because the far side is not drawn: an inward crack showed black
through the gap and the leaf clipping its frame [owner 2026-12-15]. It never touches
the door's open state, its collision bodies, the simulation, `nvf_play::doors::Doors`,
its locks or its sounds, and the door is closed again from the swap on. The hinge is the
frame edge away from the door's handle, found in its model as the slice across its width
where it is thickest (a knob or lever stands out of the leaf: nvf-assets
`PreparedModel::handle`); a model with no clear handle hinges on the edge nearest its
origin (an animated door's origin is at its hinge) [design, #8227; the owner, 2026-12-15:
doors opened from their handle side].

While a black holds (from E, or from a cut found not drawn, until the black starts to
clear: `Crossing::holds_world`) the game is held as behind a loading screen: its clock
stands still (`pause::freeze_picture`), the scripts and the AI wait (`Game::loading`), no
conversation or greeting starts and nobody fights (`seamless::world_runs`, nvforever's
`npc_combat::fight` and `use_weapon::shoot`). The crossing's own clock (the fades, the
hold, the staging) is real time, as the loading screen's, so it goes on. [owner
2026-12-06, #5771: hostiles shot the player during the fade] A faded crossing holds
the game the same way, like a held black, from E until the black starts to clear
(`Crossing::black()`/`holds_world()` under Fade/FadeAjar), and the player's controls
are held as today. [design, #8227]

While an unseen interior is staged, `door_prewarm.rs` requests the material, depth and
shadow pipelines its meshes will need [design, #8317]. It uses the player's view with
the indoor layout and gives late uploads up to eight attempts once the place is ready.
It draws nothing and leaves `seen` and the wait below alone. With prewarming disabled
the game installs no request system.

After the swap the place entered must be drawn before it is seen [design, #5771; the owner,
2026-12-05: "sometimes when loading inside a building or walking out, everything is still
grey"]. A place never drawn in this run can still need pipelines as it first shows,
and until then the view keeps the clear colour [observed 2026-12-05: 47 pipelines asked as
the Prospector Saloon first showed after a cut, the view a flat grey for over a second; 86
out of the General Store, the ground missing for 2.5 s]. Drawn means what a loading screen
waits for (`seamless::RenderWait`, from nvforever's `world::loading_gate`): no pipeline
compiling (`pipeline_gate::PipelineGate`) and no cell around the arrival left to draw
(`world::Streamer::settled`), counted by the render world at least `COUNT_LAG` frames after
the swap, its counts being a few frames old. A held black stays full until then, however
long, and clears over `FADE_IN`; outdoors the cells around the arrival not drawn ahead load
whole under it, and every mesh is drawn unculled meanwhile, as under a loading screen
(`pipeline_prewarm.rs`), so turning round later asks for nothing. A cut whose place turns
out not drawn after all (`LATE_BLACK_FROM` pipelines or more compiling, or cells to draw)
puts the black up at once, full, and clears it the same way. Fewer pipelines are a few
meshes' variants and the cut ends with them [observed 2026-12-05: a cut back into Primm,
drawn before, asked for 2 blended variants while its frames were drawn whole]. An Instant
cut drawn at once ends there (a faded crossing's black stays full until the place is
drawn, then clears over `FADE_IN`); outdoors the cells beyond those drawn ahead stream in
at once after it, budgeted and fading in, as around the player walking. [design, #8227]

A door a script activates (its own OnActivate block's `Activate`, a script's `Activate`
on a door with the player as the actor) has already moved the player in the simulation and
run the arrival. When its far side is the place staged and ready (behind it, or behind
another of its doors holding its arrival, as `Staged::pass_to`), the crossing moves the
engine's player as by hand, a cut or a held black, with no travel and the staging kept
(`Staged::cross_scripted`): Doc Mitchell's front door, the first door of every new game,
sets a quest variable and activates itself [observed: fnvtool script decompile of
GSDocMitchellDoor's script 0x00107231], and travelled behind black for 1.2-1.3 s with the
exterior staged and drawn. Otherwise its travel goes behind black. [design, #5771]

While a crossing is under way, a second Activate is ignored, and movement, looking, the
Pip-Boy and the prompt are locked; fighting, view mode and sneaking are not (locking them
would holster the weapon, switch the view or stand the player up). What those locks turn
down meanwhile is logged as the crossing's (`a seamless door is moving the player`), not a
script's, and not counted as a script's (`fade::lock_holder`). A menu opened during the
black is drawn over it, the black kept under the menu (`MENU_FADE_Z`), so the place not
drawn yet never shows behind a menu. A save asked for by hand is refused, its note shown at
once ahead of the corner messages waiting (`CornerMessages::show_now`), and withdrawn when
the player's next save is written. A crossing counts as travel for the autosave after
travel, which waits until it is over. [design, #5771]

A conversation goes on across a crossing only with its speaker: one whose speaker stays in
the place left ends at the swap (`swap::speaker_left_behind`). An actor standing in the
staged place (one a script starts a conversation with after the crossing) is not drawn for
the conversation: it does not turn to the player (nvforever `dialogue_look::turn_speaker`),
the view neither turns to it (`dialogue_look::face_speaker`: nowhere to be found here,
`Staged::holds_actor`) nor zooms across the places, its position being the other place's.
[owner 2026-12-06, #5771: the view turned 52,000 units to Sunny Smiles in the saloon left
and showed a rock face]

## 6. Constants

| Constant | Value | Where |
|---|---|---|
| `UPRIGHT_MIN` | 0.98 | fnv-world doorway.rs |
| `SELECT_PERIOD` | 0.2 s | seamless::stage |
| `STAGE_NEAR` / `STAGE_FAR` / `RELEASE_AFTER` | 800 / 1200 / 3 s | seamless::stage |
| `NEARER` / `DWELL` | 0.75 / 0.5 s | seamless::stage |
| `RAY_SLACK` | 64 | seamless::stage |
| `FADE_OUT` / `FADE_IN` | 0.18 s / 0.25 s | seamless::fade |
| `FADE_QUICK` | 0.10 s | seamless::fade |
| `AJAR_SECS` | 0.45 s | seamless::fade |
| `AJAR_FADE_FROM` / `AJAR_FADE_SECS` | 0.35 s / 0.30 s | seamless::fade |
| `LEAF_ANGLE` | 0.07 rad (about 4°) | nvforever doors.rs |
| `WATCH_SECS` | 15 s | seamless::fade |
| `COUNT_LAG` | 3 render frames | seamless::fade |
| `LATE_BLACK_FROM` | 8 pipelines | seamless::fade |
| `FADE_Z` | 199 (under the loading screen's 200) | seamless::fade |
| `MENU_FADE_Z` | 99 (under every menu, over the HUD) | seamless::fade |

All [design, #5771]; `AJAR_SECS`, `AJAR_FADE_FROM`, `AJAR_FADE_SECS` and `LEAF_ANGLE` are
[design, #8227], and `FADE_QUICK` is [design, #8227; owner 2026-12-20].

## 7. Log

- `seamless: staging <dest> for door 0x…` (`, loaded already behind door 0x…` for another
  door into the place staged); `seamless: staged <dest> ready in <ms> ms`;
  `seamless: released <dest>: <why>`; `seamless: door 0x… takes over <dest>, staged and
  ready behind door 0x…`; `seamless: <dest> is not drawn ahead by the renderer: its doors
  travel behind black from now on`.
- `seamless: door 0x… cuts to <dest>`; `seamless: door 0x… holds black into <dest>
  (<why>)`, why one of `nothing staged`, `another door staged`, `its far side still
  loading`, `not drawn before this run: its pipelines to make`; `seamless: still black for
  door 0x… after <s> s, waiting for <what>`; `seamless: crossed 0x… into <dest> (<Cut|Held>,
  <n> frames and <s> s from E)`; `seamless: the cut through 0x… shows <dest> not drawn yet:
  black until it is (…)`.
- `seamless: door 0x… opens a little` (nvforever, once per crossing as the door starts
  to open under Fade, door opens a little). The `cuts to`, `holds black into` and
  `crossed … (<Cut|Held>, …)` lines keep their text under every Door transition value:
  Cut/Held still says whether the far side was ready at E. [design, #8227]
- One line as each crossing's place is drawn: `seamless: 0x… into <dest>: cut, drawn at
  once (<n> frames after E)` (`… drawn at once but for pipelines <p> compiling …` with a few
  left), `…: cut, then black <ms> ms for pipelines <p> compiling, cells
  <c> streaming`, or `…: faded (<why>), black <ms> ms: <ms> ms to the swap, then <ms> ms for
  pipelines <p> compiling, cells <c> streaming` (the most of each waited for; `with nothing
  to wait for` when none). Any crossing that faded uses the faded form, so a faded cut
  logs `…: faded (staged, ready and drawn before), black <ms> ms: <ms> ms to the swap,
  then …`; under Fade and Fade, door opens a little the line goes on `, the black up over
  <ms> ms and down over <ms> ms`: how long the black took by the rule
  (`fade::earliest_swap`, `fade::clear_secs`), not by the clock. [design, #8227; owner
  2026-12-20]
- `seamless: door 0x… travels behind black (<why>)`; `seamless: door 0x…, activated by a
  script, crosses into <dest> (<Cut|Held>, <why>)`; `seamless: door 0x…, activated by a
  script, travels behind black`; `seamless: behind black for <destination>`;
  `seamless: behind black: still waiting for <what> after <s> s`; `seamless: behind black
  for <s> s`. A loading screen logs `loading screen up: …` and none of these.
- `menu pause: the picture stands still (a seamless door's black)` and `menu pause: the
  picture runs again` around a held black.
- `seamless: the conversation with <name> ends: its speaker stays in the place left`.
- `combat: a seamless crossing drops <n> shot(s) and blast(s) of the space left`.

## 8. Known limits

- The first time in a run a place is entered through a door it is behind a black while its
  pipelines are made (§5); later crossings into it cut. A cut whose place needs pipelines
  all the same (a view setting changed since it was drawn) shows a frame or two of it before
  the black. [design, #5771]
- One place is staged at a time: a second door into another place right after a crossing
  holds black while it stages [observed 2026-12-06: 226-444 ms]. [design, #5771]
- Staging happens in play, so what a loading screen hides is spread over frames instead.
  Walking down Goodsprings' street with the row on costs the main thread about 0.7-1.1 ms
  a frame (one pair of runs: 0.4 ms less), Primm's about 0.2-0.7 ms, and each staging is
  ready in 43-256 ms. In the second after a staging the slowest frame is 11-23 ms, against
  8-17 ms at the same moment of the walk without the row; where it is slower (26 and 42 ms)
  the run without the row is as slow at that moment (22 and 42 ms). Single stalls of 51-373
  ms came in both rows (106 and 128 ms without it), never at the same moment in another
  run, with the main thread idle for half of their second: waiting, not working
  [hypothesis: the machine's other load, a file indexer and a file-system service taking
  1-2 cores]. [observed 2026-12-06: release build of the merged tree, the machine to the
  walk alone (`--exclusive`), 6 runs each way of per-second and 0.1 s frame lines, 3 runs
  with a 60 Hz lock left out] The 38 ms frame seen before in the second the Prospector
  Saloon was staged was Sunny Smiles' three kNVSE replacement clips, read on the main
  thread as her body was first drawn there (25 ms of it); they are read off it now
  (docs/design/knvse-anim.md §2), and that second's slowest frame is 11-16 ms. [design,
  #5771]
- The staged place's residents go on in the high process while it is staged, where an
  unloaded place's would be in the low process (§4; kept until the original is checked):
  Ringo, who left the gas station 11 s before the player, has run 3,882 units on into
  Goodsprings; behind a loading screen he waits at the door until the low process moves
  him, every 120 s [observed 2026-12-06, smoke `seamless-door-npc-schedule` and its run
  with the row off]. What the original shows: observer check
  5771-npc-followed-through-a-door. [design, #5771]
- Outdoors, the arrival reaches only the cells drawn ahead (one cell around the far door's
  arrival, `STAGED_RADIUS`) and the interiors behind their doors. A loading screen's
  arrival reaches the whole loaded area, so residents farther out are put at their
  package's place there. Here they come in with the cells loaded after the crossing, where
  the low process had them, as when the player walks into those cells. Entering Novac from
  Boone's room, 18 residents were put at their package's place behind the loading screen
  and 16 when the place was staged; the other two stood 7,200 and 8,800 units from the
  door's arrival [observed 2026-12-06, smoke `seamless-door-arrival` and its run with the
  row off]. [design, #5771]
- Two exteriors are never live at once, and only one place is staged at a time. [owner
  2026-12-04]
- Co-op sessions keep the loading screens. [owner 2026-12-04]
- A load door without bounds (a DOOR record with no OBND whose model has none) gets
  the fade with no door motion under Fade, door opens a little. [design, #8227]
- A door whose model shows no clear handle (no slice clearly thicker than the leaf)
  and whose origin is at the leaf's middle can hinge on the wrong edge: the crack then
  opens at the handle side. [design, #8227]
- Doors already drawn when the Door transition row is switched to Fade, door opens a
  little swing once their cell streams again; until then they stand as drawn.
  [design, #8227]
- Fade adds `FADE_QUICK` (0.10 s) before the swap and `FADE_QUICK` to `FADE_IN` after
  the place is drawn of every ready crossing; Fade, door opens a little 0.45 s before the
  swap (its door opening) and the same after. That is the least a fade can be, no longer
  a set 0.18 s and 0.25 s. Instant keeps the zero. [owner 2026-12-20; design, #8227]
- The smoke scenarios `seamless-door-*` and `seamless-gate-*` check it in game, from the
  log and from frames of the black and the cuts. They bound a held black by the rule (the
  swap no sooner than `FADE_OUT`), a faded crossing by the rule's times in its line (the
  black up over `FADE_QUICK` for a far side ready at E, the swap no sooner) and each by
  what it logs it waited for, not by wall time, which other games running beside them
  stretch (`tools/smoke/scenarios/`). [design, #5771, #8227]
