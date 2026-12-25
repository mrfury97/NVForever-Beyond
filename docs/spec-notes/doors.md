# Spec notes: doors that open in place

Clean-room description in plain language. Tags: **[documented]** cites a public source,
**[observed]** was measured on the owner's install (FNV 1.4.0.525), **[hypothesis]**
needs verification. Counts come from `fnvtool sim door-models` (fnv.sim.door_models/1)
over FalloutNV.esm and the five DLC masters (DeadMoney, HonestHearts, OldWorldBlues,
LonesomeRoad, GunRunnersArsenal), models read from the default archive order.

Design: docs/design/navmesh.md §6.1 (doors and actors following paths). Code:
`fnv_collide::anim` (sequences, node poses, `DoorMotion`), `fnv_phys::PhysWorld::pose_ref_object`,
`nvf_play::doors`, nvforever `doors.rs`, `fnv_nav` (doors on paths).

## 1. What the data holds

- **DOOR record** [documented: xEdit wbDefinitionsFNV.pas DOOR, schemas/fnv/objects.json]:
  MODL model, SNAM open sound, ANAM close sound, BNAM looping sound (all SOUN), FNAM
  flags (bit 1 Automatic Door, 2 Hidden, 3 Minimal Use, 4 Sliding Door). Read by
  `fnv_world::placed::door_record`.
- **FNAM** over the 474 DOOR bases: 0x00 on 364, Sliding Door alone on 93, Minimal Use on
  13, Hidden on 2, Minimal Use + Sliding on 1, Hidden + Minimal Use + Sliding on 1
  [observed]. `UtlDoor01` (0x0003940E), a hinged-looking utility door, has Sliding Door
  set [observed]; what the flag changes in the game is not known.
- **REFR**: XTEL makes a door a teleport door (it leads elsewhere); without it the door
  opens in place. ONAM "Open by Default"; XLOC lock data [documented: xEdit REFR].
  `fnv_world::Placement::teleport` and `open_by_default` read them.
- **Models**: of the 474 bases (2 name a model missing from the archives:
  `PrisonMarker`, `CaveDoor`) [observed]:

  | Sequences in the model | Bases | Placed refs | Of them without XTEL |
  |---|---|---|---|
  | Open, Close | 263 | 2,347 | 1,844 |
  | none | 175 | 1,015 | 202 |
  | Backward, Forward, Left, Right (force-field effects: `NVMonorailDoor`, `VFSVegasGate`, …) | 29 | 64 | 2 |
  | Backward, Close, Forward, Open (`NVDLC03ForceFieldDoor*`) | 3 | 28 | 28 |
  | Backward, Forward (`ElevatorControl01`, `NVDLC01Gala02ElevatorControl`) | 2 | 3 | 3 |

  The models without sequences that stand in cells are frames and static doors
  (`OffDoorWoodFrameStatic`, `HotelDoor01`, `BlackDoor`, ladders) [observed]; they
  cannot be animated and are drawn as before.
- **Sequences** are NiControllerSequences in the model (no separate `.kf`). Each has
  NiTextKeyExtraData keys `start` and `end` and usually one or more sound keys
  [observed]. In all 658 door sequences with an `end` key it is at the stop time
  [observed]. Sound keys read `sound: <SOUN editor ID>` or `Sound: <editor ID> <node>`
  (586 keys; e.g. `sound: DRSMetalUtilitySmallOpen`, `Sound: DRSVaultGearOpenSteam01
  SoundNodeSteam`) [observed]; the trailing name looks like the node the sound comes
  from [hypothesis]. NVForever plays them as the door passes them (audio.md §10).
- **Lengths**: "Open" is most often 1.00 s (102 models) or 1.67 s (80), "Close" 0.97 s
  (101) or 1.67 s (74); the range is 0.03–25 s (vault doors are long) [observed].
  `UtlDoor01`: both 1.67 s, 47 tracks [observed].
- **Cycle type** clamp (2) on 265 "Open" and 257 "Close", loop (0) on 1 and 9
  [observed]. NVForever plays door sequences once and holds the end whatever the cycle
  type [engine choice].
- **Collision**: door models carry 652 keyframed rigid bodies (644 on layer 2
  AnimStatic, 8 on layer 28) and 288 static ones (frames, mostly layer 1) [observed].
  For the 610 keyframed bodies on Open/Close models, posing the model with "Open" at its
  end moves every one of them, and "Close" at its end equals the stored (bind) pose for
  606; the 4 bodies of `Lucky38ExtDoorDUPLICATE000` differ [observed]. So the stored
  pose is the closed door, and keyframed collision is meant to follow the animated nodes
  [hypothesis from the motion type, consistent with these poses]. NVForever draws and
  collides a closed door at rest in its stored pose, not at the end of "Close" (#1541).
- **The Lucky 38's outer door** (`Lucky38EntranceDoorActor` 0x00118E76, base
  `Lucky38ExtDoorDUPLICATE000`, `architecture\strip\Lucky38ExtDoor.NIF`, nameless): four
  panels `DoorE01`–`DoorE04` whose pivots are the model's origin, the tower's centre,
  about 1,700 units away; in the stored pose they close the entrance as one curved wall
  some 500 units before the casino's own door 0x0013BB17 (a teleport door, glass
  `Lucky38Door.NIF`). "Open" (13.27 s) turns them 0 → ±0.17 and ±0.349 radians about z,
  sliding them aside round the façade; "Close" (0.03 s) holds ±0.17/±0.349, the open
  pose [observed: FalloutNV.esm, the model]. Its script (`Lucky38EntranceScript`) is all
  comment; Victor's dialogue and quest scripts open it with `SetOpenState 1` (INFO
  0x00117B13, 0x0016510E, 0x00157259, SCPT 0x00165E64, 0x001629AA) [observed]. Held at
  "Close"'s end, it stood open from the start and the player walked in without Victor
  (owner playtest 2026-11-04, #1541).
- **Locks**: 244 placed doors without XTEL carry XLOC (241 on Open/Close models); 203
  carry ONAM [observed].

## 2. Behaviour implemented, and its status

- A door without XTEL whose model has Open and Close that move its nodes is drawn with
  its node hierarchy and posed from its state; teleport doors stay static.
- Activating it (E) toggles it when it is not locked or the actor carries the key; a
  locked door says so [observed for containers, simulation.md; doors per the GECK wiki,
  as fnv-sim already did]. Lock data means locked at the start [hypothesis, fnv-sim].
  The door's clock follows the simulation's open flag, so a script's `SetOpenState` or
  `Activate` moves it too (the Novac motel bathroom door 0x000CD3F1 has an OnActivate
  script, SCPT 0x001777EC, whose `Activate` toggles it [observed in NVForever's runtime]).
- **A door flagged Open by Default starts open** in the simulation and is drawn and
  collides open [hypothesis from the flag's name; a gate so flagged let the player drop
  through it, physics.md §4]. The shared collision rule `fnv_phys::ref_collision` still
  leaves such a door's moving parts out (no animation there); the game poses them instead
  (`RefCollisionOptions::posed_doors`).
- A door told to close while opening (or the reverse) turns back from the same fraction
  of the other sequence [engine choice; not observed].
- A load stands every door at rest as the save has it, open or closed, with no animation
  and no sound; a door that a load script or anything later changes moves as any other
  change does [design: `Doors::rest_as_restored`, called by `script::run_scripts` before
  the load's scripts; engine choice, what the original shows for a door saved open is not
  captured; smoke `save-door-write`, `save-door-load`].
- While a door swings (opening or closing), its moving parts are not solid: the leaf
  passes through actors instead of hitting or pushing them, and rays miss it; at rest,
  open or closed, it is solid again [engine choice, owner request 2026-10-09; whether
  the original game's swinging doors push actors is not known]. The frame and other
  static parts stay solid throughout.
- A sequence counts as finished at its `end` text key [engine choice from §1].
- Sounds: NVForever has no sound playback; the sound keys are logged when passed.
- Actors on paths: they stop in front of the door, open it and wait until the Open
  sequence has ended, then walk through square to the door (docs/design/navmesh.md §4,
  §6.1) [owner decision for the waiting; the rest engine choices].
- A door a script enables at run time (directly or through its enable parent) is drawn
  by `nvf_play::script_draw` and posed as render streaming's doors are (a `DoorRig`,
  `nvforever::doors::script_drawn`) [design, #2420: Ranger Station Charlie's
  OffDoorSmR02a 0x000CD068, enabled with CharlieEnableParentREF, stayed drawn shut while
  it opened and its collision swung away].
- `GetOpenState` still reports only 1 (open) and 3 (closed); the GECK wiki's opening
  and closing codes are not produced yet.

## 3. Open questions (not answered by the data)

1. Do doors close by themselves (behind an actor, after a time)?
2. How close must an NPC be to open a door: does it have to touch it, or does it open it
   from a distance as it approaches?
3. What "Sliding Door" changes, given that hinged-looking doors carry it.
4. Whether NPCs wait for the open animation to finish in the original game (NVForever's
   followers do, by owner decision 2026-10-09).

## 4. Later: solid again only once the space is clear (not built; to test)

A swinging door's moving parts are not solid (§2), and they become solid again the
moment the sequence ends. An actor standing where the leaf comes to rest (in the doorway
when it closes, in the leaf's open position when it opens) is then inside a solid body:
the character controller may stick or be pushed out. NPCs following a path wait clear of
the door (docs/design/navmesh.md §6.1), so this concerns the player and NPCs that stand
in a doorway for other reasons.

Proposed logic (owner request 2026-10-09, for later testing): when a sequence ends, keep
the moving parts non-solid while any character overlaps them at their rest pose (an
overlap query per keyframed collider against character capsules, each frame); make them
solid once none does. The door looks closed (or open) meanwhile. Tests to write: a
character standing in the doorway while the door closes is not pushed or stuck, and the
door blocks once the character has stepped out; the same for a character standing where
the open leaf lands; a door with nobody near is solid on the first frame at rest. Open
question for captures: what the original game does when a door closes on an actor (stops,
reopens, pushes, passes through).

## 5. NPCs at scripted doors (built 2026-10-25, `fnv_game::npc_doors`)

### 5.1 What the doors' scripts do for an NPC [observed: survey of the ten masters]

The survey decompiled the script of every DOOR base that has one (`fnvtool script
decompile` over the ten masters; base forms and placements read from the plugins) and
followed each OnActivate block with the action reference an NPC: tests that it is the
player taken as false, every other condition as either.

| Doors (of 214 with a script) | What an NPC gets |
|---|---|
| 15 | no OnActivate block (HVLevel1To2Door, vCCHQDoor among them) |
| 12 | `Begin OnActivate player`: the block is not for it (IndDoorSmAnim01, REPCONN's basement doors and ladder) |
| 111 | the block activates the door for it (`if IsActionRef player … else activate`, the GECK wiki's own pattern) |
| 34 | depends on the game's state (a quest stage, a variable, the actor's faction) |
| 42 | never activated for it: 11 in FalloutNV.esm (VStripGate, GomorraElevatorDoor, V22ElevatorDoor, V22BathroomScareDoor, SVComputerRoomDoor02, NVMonorailDoor, NVCCBarge, NVCCInvisibleFortGate, NVCCRadTruckDoor, VHDExteriorLadder and its fake), 31 in the add-ons (most of them the doors back to the Mojave) |

Some blocks look after NPCs themselves: VHDExteriorLadder moves an NPC to the ladder's
linked marker (`MoveToMarkerWithFade`), GomorraElevatorDoor moves the player's teammates
to the player.

### 5.2 The rule

- The original fires the activation event for NPCs walking through doors, in unloaded
  cells too [observed: xNVSE OnActivate events, script-function-coverage.md §3.3].
- A block runs instead of the default activation; the door opens only when the block
  calls `Activate` [documented: GECK wiki Activate, IsActionRef]. Applied to an NPC's walk
  through the door as to the player's hand [hypothesis: no capture saw an NPC held].
- NVForever: as an actor the AI walks comes within its step and 96 units of the next door
  of its way, the door's OnActivate block runs with the actor as the action reference
  (GetActionRef, IsActionRef). A block that calls `Activate` for it lets it through: the
  AI moves it and opens the door as for a door without a script, and the door's activate
  children go off. A block that does not, on a load door (XTEL), lets it through all the
  same: about 420 actor/package pairs of FalloutNV.esm walk through the Strip gates and 15
  through Gomorrah's elevator doors, whose blocks activate for the player only [observed:
  `fnvtool ai reach` `routes_through_door`; hypothesis: the original moves them]. On a door
  that opens in place, a block that does not closes the door to that actor's paths for 120
  game seconds (an hour at TimeScale 30) and its package is taken up afresh: another way,
  or the package set aside as out of reach as for a locked door. A door asked and passed
  is not asked again by that actor for 10 s. A `Begin OnActivate player` block does not
  run for an NPC and does not hold it [hypothesis].
- The Strip's packages "through" the gates (observer check 21, 2026-11-01, o19_strip on
  nvfstrip) [observed]: the gate doors pair across walls of the one Strip worldspace at
  x about 0 (0016A14D/14E at y 5284/4656, 0016A14F/150 at y -836/-1615). With the player
  moved to the Embassy's patrol start (south of both gates) for 1.5 game hours, the NCR
  MP B (VStripNCRMPBREF, placed north at y 8547) kept package 00151E3E, did not move and
  was never in a loaded cell; he never took VStripMPBPatrolEmb nor came south. With the
  player moved north he took VStripMPABPatrol38 and patrolled the north section, no gate
  crossed. VStreetBot03REF stood north already (no crossing to see). The quest variable
  that picks those patrols (VStreetFluffNPC iPlayerInArea) could not be read: the
  observer's runtime compiler does not take a quest's Editor ID. So the original moved no
  MP through a gate in these runs; whether ours would route him through depends on the
  same variable (open in observer-checks.md item 21).
- The extender's OnActivate event (first the door, second the actor) is dispatched as the
  actor is asked, before the block runs, at every door it is asked at (not one that opens
  in place and stands open, §5.4): without a script or block,
  destroyed, refusing it, or with a block for the player only (#2123). The event "Runs
  BEFORE the OnActivate block occurs. Runs even if activation will be prevented"
  [documented: GECK wiki NVSE Event Handling, OnActivate row]; HVLevel1To2Door and
  vCCHQDoor, where the original's events named NPCs (script-function-coverage.md §3.3),
  have no OnActivate block (§5.1) [observed]. Once per crossing: the AI asks the
  door on every step as the actor comes up to it, and the event goes out the first
  time; the crossing is over on the step that goes through the door (a load door used,
  a door that opens in place opened: the path follower records it, so an arrival on that
  same step that plans the way straight back through the door starts a new crossing), or
  when it is called off (the way cleared or planned without that door next, the walk
  ended, another package taken up; not when a shorter frame leaves it just outside the
  asking distance), and the next walk through it is dispatched again, whether the door's answer is kept or
  not. A crossing never closed counts as a new one 10 s after it was dispatched. Not
  handled: one update long enough to carry the actor through two doors that open in place
  (an actor updated rarely, out of the high process) asks only the first, so the second
  fires no event; its block is not run either, as before #2123 (the AI asks the door
  ahead once per update) [design: crates/fnv-ai/src/carry.rs ask_door]. The
  record is kept apart from the answers (which are as before: 10 s, 120 s for a refusal,
  none for a door without a block) and expired entries are dropped. A block's
  `Activate` of the door for that actor is the same activation and is not dispatched
  again [design]. An extender handler is no
  part of the block: its own `Activate` of the door, even one set off from inside the
  block, is an activation of its own (dispatched, not taken as the block's). The
  passage rules above are unchanged. Not known: whether the original fires it at doors
  with no script at all, and whether its OnActivate block's reference (`Begin OnActivate
  player`) is honoured at all: the GECK wiki's OnActivate page (Bugs) says the reference
  "will be ignored entirely", which this section's player-only rule does not follow
  [documented: GECK wiki OnActivate; left as it is, observer check 117].
- Not saved: after a load the doors are asked again.
- A script's direct `door.Activate npc`, outside an AI door request, places the NPC at
  XTEL's destination and finishes the move through `Game::note_relocated`, shared with
  MoveTo and followers brought along [design: `crates/fnv-game/src/ai.rs`,
  `functions/refs.rs`, `followers.rs`, `game.rs`]. Scripted references enter the saved
  `moved` set, so GameMode and OnLoad selection follows their current cell, including
  after restoring a save. OnLoad selection already filters by current cell; this move
  adds the registration needed when the destination has no authored entry for the NPC
  [design: `game.rs` `scripted_refs_in`, `snapshot`, `restore`]. Placement itself is no
  cell load and does not fire OnLoad. Non-player references enter `teleported` for the
  walker/resident to restart there; one `Moved` event records the destination. Non-actor
  moves also request redraw. Player cell entry and follower handling keep their own
  path; `brought_along` remains follower-specific [design: the same files].
  An AI-requested door's `Activate` still only grants permission: the walker makes the
  transition, without a second teleport or relocation notification [design:
  `crates/fnv-game/src/npc_doors.rs` `npc_door_activated`]. Tests:
  `crates/fnv-game/tests/synthetic.rs`, `crates/fnv-ai/tests/carry.rs`; smoke:
  `scripted-npc-door-relocation`. Whether any particular NPC previously snapped back
  depends on which walker write-back path ran [hypothesis; design: `fnv-ai/src/social.rs`
  and `engine/nvforever/src/residents.rs` write walker placement].
- Open, for a capture: whether the original's NPCs wait at a refusing door, take another
  way or never plan through it; whether a refusal is remembered.

### 5.3 Locked doors whose block lets an actor through by name (#8055)

- The case [documented: FalloutNV.esm SCPT 0x00172536 `VMcCarranSilusDoorSCRIPT`,
  `fnvtool script decompile`; issue #8055]: both doors of the interrogation room in
  McCarran are locked (level 255, no key) and their OnActivate block calls `Activate` when
  the action reference is `LieutenantBoydREF`, the player or `CorporalHornsbyREF` (Silus
  once `VFreeformMcCarran2.bSilusCanExit` is set). The quest moves Boyd in and then has
  her walk out [observed: player report R-RY2SXZAT, the log of NVForever 0.9.2]; before
  this rule her path planning took the lock as shut and she stayed in the room.
- The rule [hypothesis: the quest is written for Boyd to leave through a door its script
  admits her through, and no key exists]: a locked door is open to an actor's paths, as
  a door it owns is, when the door's own OnActivate block, read without running it,
  reaches a call of `Activate` for the action reference (`Activate` or `Activate
  <actor>`, no run-on-activate flag) under conditions that
  - are not false for that actor: `IsActionRef`, `GetActionRef` compared with `==`/`!=`
    and `Begin OnActivate <ref or form list>` are decided for it; variables (globals, the
    door's own, `Quest.var`) are read as they stand; numbers, references, comparisons,
    `&&`, `||` and `If`/`ElseIf`/`Else` are followed in three values (true, false, not
    known); any other function, arithmetic or extended expression is not known; a
    `Return` the actor takes ends the walk;
  - and name it: one of those action-reference tests came out true for it.
- At the door the block runs as in §5.2; a block that activates the door for the actor
  lets it through the lock as well (the lock is kept), and only for a door the rule above
  admits it to. A block that does not refuses it as in §5.2: so a condition the read
  could not know (Silus's variable is known; a function such as `GetDead` is not) is
  settled by the block when the actor gets there.
- Not counted [design: the narrowest rule]: a block that lets everyone but the player
  through without naming anyone (`if IsActionRef player == 0 … Activate`, §5.1's 111
  doors): its locked doors keep NPCs out as before. Whether the original lets an NPC
  through such a locked door is open.
- Code: `fnv_game::Game::door_script_admits` (`crates/fnv-game/src/npc_doors.rs`),
  `fnv_ai` `path_params` and `ask_door` (`crates/fnv-ai/src/carry.rs`). Tests (synthetic
  data): `crates/fnv-ai/tests/carry.rs`
  `a_locked_door_whose_script_admits_an_actor_by_name_lets_only_that_actor_through`,
  `door_script_admits_reads_the_guards_of_activate`.

### 5.4 A door standing open is not activated (#8298)

- The case [documented: Zeta.esm (Tale of Two Wastelands' copy) SCPT 0x006B22
  `DLC05MZDoorSmFieldSCRIPT` on DOOR `DLC05MZDoorSmFieldDown` 0x006D9A and
  `DLC05MZDoorSmFieldSide` 0x006B21, `fnvtool esm decode`; issue #8298]: the force-field
  doors of Mothership Zeta open in place and their OnActivate block never calls
  `Activate`. It reads `GetOpenState` and calls `SetOpenState`: an open field is closed,
  a closed one opened. In the holding cells (CELL `DLC05HoldingCells` 0x00096F) the
  player's cell has such a door (`DLC05PlayCellDoorREF` 0x006DEC), an activate child
  (XAPR) of the release mechanism `DLC05PlayerHoldingCellActivatorREF` 0x003310. The
  quest script (SCPT 0x00096D; TaleOfTwoWastelands.esm's override of it has the same
  steps) activates the mechanism once guard
  `DLC05MZ1AlienGuardRef1` 0x0040A3 is within 50 units of its linked marker and has said
  its line; the mechanism's default activation sets off the field door, whose block opens
  it; the two guards, made aggressive by the same script step, come in.
- What went wrong [observed: NVForever run of 2026-12-18 on that data, log lines `door
  0x0F006DEC opening`, `npc doors: DLC05SomahREF at door 0x0F006DEC
  (DLC05MZDoorSmFieldDown): Refused`, `door 0x0F006DEC closing`]: §5.2 ran the block for
  every actor that came up to the door, open or not. The first actor through the open
  field closed it behind the quest's back: one guard was inside, the other was refused
  and stood at the field, and the cell stayed shut (`GetOpenState` 3): the quest opens
  it only that once.
- The rule [hypothesis: an actor activates a door on its way in order to open it, so one
  that stands open is walked through without an activation; no capture of the original
  shows an activation event at an open door or the lack of one]: a door that opens in
  place and stands open (the reference's open flag, set as soon as it starts to open) is
  not asked. Its OnActivate block does not run for the actor, the extender's OnActivate
  event is not dispatched, and no answer is kept. A closed one is asked as in §5.2; a
  block that opens it itself with `SetOpenState` lets the actor through (the state is read
  again after the block; navmesh.md "Open in-place doors"). Load doors are asked as before.
- Open: whether the original fires the extender's OnActivate event for an actor walking
  through an open door.
- Code: `fnv_ai` `ask_door` (`crates/fnv-ai/src/carry.rs`). Test (synthetic data, the
  test's own script): `crates/fnv-ai/tests/carry.rs`
  `an_open_in_place_door_is_not_activated_by_an_actor_walking_through`.

### 5.5 Locked doors a trigger opens for an actor by name (#8291)

- The case [documented: Tale of Two Wastelands' PointLookout.esm, cell `DLC04Lab01`,
  read with `fnvtool esm decode`, `world refs` and `script decompile`; the FormIDs are
  those of a load order with PointLookout.esm at index 0x0A]. The corridor to the Brain
  has two doors of base `UtlDoor01` on one line (y -1344):
  - `DLC04MQ05BrainDoor` (REFR 0x0A00B854) at x 2106: no lock, Open by Default.
  - `DLC04MQ05BrainDoor02` (REFR 0x0A00CC89) at x 1344: lock level 255, no key, no
    script, no enable parent.

  A box trigger stands in each doorway (half extents 72 x 7 x 96, turned to lie across
  the corridor): `DLC04MQ05DoorTrigger01REF` (REFR 0x0A00B851, SCPT 0x0A00B853) in the
  first, REFR 0x0A008328 (base `DLC04MQ05DoorTrigger02`, SCPT 0x0A00832A) in the second.
  - Trigger 1's `Begin OnTriggerEnter` block (no parameter): while Desmond is alive it
    sets a quest variable and, only when the action reference is Desmond and its own
    once-flag is 0, has him speak, sets door 0x0A00CC89 open and unlocks it. With Desmond
    alive the player's entering opens nothing; with Desmond dead the player's does.
    TaleOfTwoWastelands.esm overrides the script with the same statements.
  - Trigger 2's block, for Desmond alone: closes and locks the first door behind him
    and sets `DLC04MQ05a` stage 75 (or the like for `DLC04MQ05b`).
  - No stage of `DLC04MQ05a` or `DLC04MQ05b` touches door 0x0A00CC89; stages 200 and 201
    unlock the first door again.
  - Desmond's package at that point, `DLC04MQ05aDesmondRunToBrainST50` (PACK
    0x0A008327): Escort, the player as target, escort distance 400, place "near
    reference" 0x0A006BEC (a heading marker at x 1203, behind the second door), radius
    0; flags Always Run, Weapon Drawn, Defensive Combat, Skip Fallout Behavior, no lock or
    unlock flag; conditions: his Variable04 is 30 and `DLC04MQ05a` is at stage 50.

  So the data has Desmond walk towards a place behind a door that only his own walk
  opens: the trigger that unlocks it lies 760 units before it on his way.
- What went wrong [observed: owner's run of 2026-12-14, issue #8291]: path planning took
  the lock as shut, the package's place was out of reach, and Desmond never set out; the
  player walked through trigger 1 five times, which opens nothing while Desmond lives.
- The rule [hypothesis: the scene is written for the actor to set out towards the locked
  door; what the original's path planning makes of a locked door in general is not
  known]: a locked door is open to an actor's path planning when a scripted reference
  of the door's cell that is in the world has an OnTriggerEnter block that reaches
  `<door>.Unlock` or `<door>.SetOpenState <not 0>` under conditions that are not false
  for the actor and that name it, read without running it as §5.3 reads a door's own
  block (`IsActionRef`, `GetActionRef` compared, the block's parameter; variables as
  they stand, so a trigger whose once-flag is set promises nothing; other functions not
  known).
- The lock is not touched by the planning. The block opens the door when the actor walks
  into the trigger (script triggers fire for every actor, level-design.md §11.2). An
  actor that comes to the door and finds it still locked (the trigger was not on its way,
  or the block's conditions failed when it ran) is turned back, and the door is closed to
  its paths for 120 game seconds as after a script's refusal (§5.2): its package is then
  out of reach as before [design].
- Not looked at [design: the narrowest rule that lets the scene start]: where the
  trigger stands (it need not lie on the way); triggers of other cells; blocks that open
  the door for anyone without naming the actor; quest stages and other scripts that
  unlock a door.
- Code: `fnv_game::Game::trigger_opens_door_for`, `npc_door_kept_shut`
  (`crates/fnv-game/src/npc_doors.rs`), `fnv_ai` `path_params` and `ask_door`
  (`crates/fnv-ai/src/carry.rs`). Tests (synthetic data): `crates/fnv-ai/tests/carry.rs`
  `a_locked_door_a_trigger_opens_for_an_actor_by_name_is_planned_through`,
  `a_promised_door_no_trigger_opened_turns_the_actor_back_once`,
  `trigger_opens_door_for_reads_the_guards_of_unlock`.

## 6. A scripted load door and a player a script disabled (#2617)

- **The Power Plant 01 elevator.** VHDODeckElevREF (REFR 0x0013151C, in
  HooverDamIntODeck) is a load door (XTEL to VHDPowerPlantElev01REF 0x00130DE1 in
  HooverDamIntPowerPlant01); its base VHDODeckElevatorDoor (DOOR 0x001465A5) carries
  SCPT 0x0014659A, whose OnActivate sets `activatingActor` to GetActionRef, enables six
  references and sets VHDLegionBattle's two respawners once when
  vHDBattleController.iBattleState is 2, and ends in a bare `Activate` for anyone
  [observed: `fnvtool script decompile --form 0014659A`, `esm decode`].
- **Activate's rules.** With no arguments inside OnActivate, `Activate` runs the default
  action for the action reference; "Disabled actors cannot be forced to activate objects
  via Activate" [documented: GECK wiki Activate; Disable, Notes]. Neither page says
  anything about disabling the player.
- **What disabled the player.** VHDIntakeTowerLegionaryDespawnScript (SCPT 0x0013CA2C) on
  VHDIntakeTowerLegionaryDespawnTriggerREF (REFR 0x0013CA72, a box of half extents
  58 x 59 x 122 in an intake tower interior) runs on OnTriggerEnter; in the branch for
  VHDLegionBattle.IntakeTowerStrategy 2 it calls `enteringactor.Disable 1` with no
  GetIsID test, so anyone who walks in is disabled, the player too [observed: decompile,
  `esm decode --formid 0013CA72`]. IntakeTowerStrategy is set to 2 by the result script
  of INFO 0x0013CA26 [observed: decompile].
- **The tester's run (2026-11-15).** After the load the player's reference was not
  present (`reference 0x00000014 gone`); eleven presses of the elevator each ran its
  OnActivate and played the door's sound, and none made an activation event or a travel
  [observed: run log `nvforever-20261115-001123-20144.log`]. Smoke
  `dam-elevator-disabled-player` on main gives the same lines: the trigger disables the
  player (`0x00000014 disabled (fading out)`), and the elevator runs its block and stays.
- **Ours now.** Disable (and DisableAlt) of the player does nothing and logs `Disable of
  the player ignored`; a save that holds the player disabled loads with the player
  enabled [hypothesis: the original's Legion route through the intake tower reaches the
  Power Plant, which the wiki's Activate rule could not allow if the trigger disabled
  the player; whether the original ignores Disable on the player, or its trigger never
  fires for the player, is observer check 172; the load rule is design]. The owner's
  ruling: owner-review item 80.
- **Related (#2621, not changed here).** The same tester's soft lock in General Oliver's
  room after a `coc` started from this state: a disabled player [hypothesis: not checked
  against that run's log, which is not in hand]. A save from before this fix loads with
  the player enabled again.

## 7. A door a trigger's OnLoad destroys: the Bison Steve elevator (#6249)

- **The data.** The two elevator doors of the Bison Steve Hotel are plain load doors with
  no lock and no script (base HotelElevatorDoor01, DOOR 0x00061907): BisonLowerElevator
  (REFR 0x000D702E, in BisonSteve01 0x000D6FAF) and BisonUpperElevator (REFR 0x000D702F,
  in BisonSteve02 0x000D6FA8). Each floor holds a trigger with GenericDestroyOnLoad
  (SCPT 0x000D7B47): UpperDestroyTrigger (REFR 0x000D7B4B, linked to 0x000D702F) and
  LowerDestroyTrigger (REFR 0x000D7BA7, linked to 0x000D702E). Its OnLoad, once
  (`onceonly`) and only while `GetDisabled` reads 0, calls `linkedref.SetDestroyed 1`.
  The Elevator Button activators (BisonSteveElevatorButton, SCPT 0x000E3E90;
  BSUpperButton 0x000E3E9C, BSLowerButton 0x000E3EB0) show BisonElevatorMessage
  (MESG 0x000E3EB9); its Repair button (a Repair >= 35 condition) runs `Disable 1` on
  both triggers, `SetDestroyed 0` on both doors, `SetDestroyed 1` on both buttons
  [observed: `fnvtool esm decode`, `script decompile`, FalloutNV.esm; #6249].
- **The trap.** `Disable 1` keeps the trigger enabled for the fade hold
  (`functions::refs::FADE_OUT_HOLD`, 2 s). The far floor's cell has not loaded yet; a
  player who repairs and rides at once loads it inside the hold, so its trigger's
  OnLoad reads GetDisabled 0 with `onceonly` 0 and destroys the repaired door again, for
  good [observed: headless `fnvtool script run`, #6249].
- **Ours now.** A `Disable 1` hold of a reference whose cell was not loaded ends as its
  cell loads, before that cell's OnReset and OnLoad blocks (`Game::set_loaded`)
  [hypothesis: the original fades only what it draws, so a reference in a cell not
  loaded has no fade to wait for; whether the original's trigger reads GetDisabled 1
  there is observer check `docs/handoff/observer-checks/6249-bison-steve-elevator.md`].
  Smoke `bison-steve-elevator-repair` repairs and rides down and up at once.

## 8. A door's script that takes the controls and nobody gives them back (#9468)

Gomorrah's street doors (`GomorrahHotelDoorScript`, 0x00127959) run
`DisablePlayerControls` as the player goes in, unless the entrance guard is dead or his
faction the player's enemy; his greeting (INFO 0x0012793D) gives the controls back. The
Tops' (`TopsExteriorDoorSCRIPT`, 0x00129016) does the same for its greeter [observed:
SCTX]. Neither asks whether the greeter can greet: a guard in a fight with the player
shoots instead, and the controls stay off [observed: smoke `softlock-gomorrah-guard-fights`
before the fix].

- The player who reported it says the original locks up the same way [hypothesis: not
  checked]. Ending the hold is NVForever's own [design]: 10 s of a fight with no
  conversation, or 30 s with no conversation, line, menu or quest stage.
- Only while every hold on the movement controls is a load door's own script. Doors take
  the controls for scenes too (16 door scripts in the masters and TTW, Hoover Dam's and
  the add-ons' endings among them [observed: survey of SCPT and DOOR]), hence what starts
  the wait again. Any other script's hold is only reported
  (`fnv_game::softlock::DoorWatch`).

## Wave 6D-9 Live Observation (2026-11-25)

- **Load door teleport getters & `SetDoorTeleport` degrees / omitted coords** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probe `w6d9_28_load_door_teleport_coords_cell_and_setteleport`: `PROBE|w6d9_28_load_door_teleport_coords_cell_and_setteleport|ext(is=1,lk=1,c=0,r=72.8)|int(is=1,lk=1,c=1)|set(0->1,lk=1,c=1,xyz=100.5:200.2:300.0)|r=90.00|om(lk=1,x=2430.0)`]: confirms `GetTeleportCell` returns null (`0`) on an exterior-bound load door (`0x00103E61`) and the interior cell (`1`) on an interior-to-interior load door (`0x000840AC`), confirms `GetDoorTeleportRot` returns **degrees** (`r=90.00` after `SetDoorTeleport ... 90.0`), and confirms omitted coordinates default to the target reference's position (`om(lk=1,x=2430.0)`).

## 8. A load door posed ajar for a seamless crossing (#8227)

- NVForever's own design, not the original's behaviour [design, #8227]: under the
  Seamless doors Door transition row's third value (Fade, door opens a little;
  docs/design/seamless-doors.md §5), the door used is drawn a little open before the
  crossing: it swings as one piece about the vertical edge of its opening, outward
  (toward the side the player stands on), by 0.07 rad (`LEAF_ANGLE`, about 4°) at full
  progress, easing in over 0.45 s (`AJAR_SECS`, `fade::ajar_progress`), before the black
  rises (0.35 s to 0.65 s). It is closed again from the swap on.
- It needs only the door's bounds (the DOOR record's OBND, else the model's), so every
  load door moves, with or without "Open"/"Close" sequences: a static door's shapes go
  under a holder of their own that swings, a rigged one's root swings. [owner
  2026-12-15: the town houses' doors did not move when only models with the sequences
  and a rig were asked]
- The hinge is the frame edge away from the handle, which the model shows as the
  thickest slice across its width (`nvgoodspringshomeextdoor.nif`: a knob 7.1 units out
  of one face, the leaf centred on its origin); with no clear handle, the edge nearest
  the model's origin (the animated house doors' origin is at their hinge). [design,
  #8227]
- The swing touches nothing else: not the door's open state, its collision bodies, the
  simulation (`nvf_play::doors::Doors`), its locks or its sounds. §2's rule that
  teleport doors stay static is otherwise unchanged; this pose is the one exception,
  and it is never walked through. [design, #8227]
