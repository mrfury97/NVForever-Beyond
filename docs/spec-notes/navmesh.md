# Spec notes: navmeshes (NAVM, NAVI)

The navmesh is the area actors can walk on: triangles carrying slope, edge type, cover,
"preferred" and water information [documented: GECK wiki, Category:NavMesh]. It replaced
Oblivion's path grids as the pathfinding data of Fallout 3 and New Vegas [documented:
same page]. Code: `crates/fnv-nav` (reader, graph, paths, following); tools: `fnvtool nav
survey | graph | near | path | walk` (§6); design and engine choices:
docs/design/navmesh.md.

Observations are from the owner's install with the six masters (FalloutNV.esm and the
DLC masters) on 2026-10-09 (`fnvtool nav survey`, `nav graph`) unless tagged otherwise.

## 1. Records

### 1.1 NAVM [documented: xEdit wbDefinitionsFNV.pas NAVM, wbDefinitionsCommon.pas flags]

One record per navmesh, stored in a cell's children group (temporary children in the
masters [observed]). Record header flags: bit 11 "Initially Disabled", bit 26 "AutoGen".

| Subrecord | Layout |
|---|---|
| EDID | Editor ID (none in the masters [observed]) |
| NVER | u32 version |
| DATA | cell FormID, then u32 counts: vertices, triangles, edge links, cover triangles, door links |
| NVVX | vertices, 3 × f32 each (game units, the space's coordinates) |
| NVTR | triangles, 16 bytes each: vertex indices u16 × 3; edges i16 × 3 (0-1, 1-2, 2-0); flags u16; cover u16 |
| NVCA | cover triangles, u16 indices |
| NVDP | door links, 8 bytes each: door reference FormID, triangle u16, 2 unused bytes |
| NVGD | the navmesh's own lookup grid: u32 divisor, f32 max X and max Y distance, bounds min/max (3 × f32 each), then per grid square a u16 count and that many u16 triangle indices |
| NVEX | edge links, 10 bytes each: u32 type, navmesh FormID, triangle u16 |

Triangle flags: bits 0–2 "edge 0-1 / 1-2 / 2-0 link", 3 Deleted, 4 No Large Creatures,
5 Overlapping, 6 Preferred, 9 Water, 10 Door, 11 Found. Edge-link types: 0 portal,
1 ledge up, 2 ledge down, 3 enable/disable portal. The cover field holds per-edge cover
values and flags; xEdit says its own flag names for it are wrong (an enum of 4 bits per
edge plus flags), and NVForever does not use it yet. Cover can only be set on edges on the
outside of a navmesh [documented: GECK wiki, Toolbar, "Edit Cover for Edge"].

**How an edge value is read** [documented: xEdit wbNVTREdgeToStr]: when the edge's link
flag (bits 0–2) is set, the value indexes NVEX (a triangle of another navmesh, or of the
same navmesh for ledges, §3); otherwise it is a triangle of the same navmesh.
−1 means no neighbour [observed: 328,656 edges hold −1 and no other negative value
appears].

### 1.2 NAVI [documented: xEdit NAVI]

One "navmesh info map" record per plugin [observed: 6 records, one in each master].
NVER u32, then repeated:

- **NVMI** (one per navmesh): u32 flags (bit 4 Initially Disabled, bit 5 Is Island),
  navmesh FormID, location FormID (cell or worldspace), grid Y and X (i16 each),
  approximate location (3 × f32); when bit 5 is set, island data (bounds min/max, u16
  vertex count, u16 triangle count, vertices 3 × f32, triangles 3 × u16); then f32
  "preferred %".
- **NVCI** (one per navmesh): navmesh FormID, then three u32-counted FormID arrays:
  standard connections, preferred connections, door references.

NVForever builds its graph from NAVM alone (§4); NAVI is read and checked only.

What NVCI holds in FalloutNV.esm [observed: NAVI 0x00014B92 decoded by hand, 2026-11-23,
#3473]: 4,771 entries; 4,102 list standard connections, 31 preferred ones, 666 neither.
Of the 12,494 standard connections, 12,476 are listed back by the other navmesh. Whether
they add any join the NAVM edge links (NVEX) do not already make was not checked.

**Two navmeshes of one cell that touch without a link** (#3473). SSHQ01, the Sunset
Sarsaparilla HQ: the prize room, Allen Marks' holotape room and their stairs are navmesh
0x0010489C; the rest of the cell is 0x0010AF20. Neither has an edge link to the other,
and neither lists the other in NVCI (0x0010489C lists no connections at all; 0x0010AF20
only five doors) [observed]. Seen from above, the top of the stairs lies along the main
navmesh's open edge: the main navmesh's triangle 314 has a boundary edge from
(-4253, -8101, 6944) to (-4323, -8104, 6944); the stair navmesh's triangles 46 and 48
have boundary edges along y -8085 to -8107 at z 6913 to 6839, 17 to 31 units off the main
edge across the ground and 31 units or more below it [observed: `fnvtool nav near --space
SSHQ01 --at=-4265,-8093,6930`]. So nothing in the records joins them, and the nav graph
(§4) has the two apart: no AI path leads up the stairs. A player walks up them. Whether
the original's actors climb them (it joins such edges by a rule of its own, or its actors
cannot reach the rooms either) is observer check 279; NVForever joins nothing the records
do not join [design: no rule is invented before that answer].

## 2. What the masters hold [observed]

- **6,129 navmeshes** win after load order (4,771 definitions in FalloutNV.esm, 146 in
  DeadMoney, 585 in HonestHearts, 346 in OldWorldBlues, 290 in LonesomeRoad, 1 in
  GunRunnersArsenal); none is deleted or initially disabled; all have NVER 11 and no
  header flags. 621,020 vertices, **826,351 triangles**, 110,137 edge links, 1,364 door
  links, 40,156 cover triangles.
- By space: WastelandNV 4,037 navmeshes and 589,719 triangles; the 645 interior navmeshes
  95,786; NVDLC02ZionCanyon 59,987; NVDLC03BigMT 29,734; 27 other worldspaces the rest.
- **Several navmeshes per cell are common**: 2,240 cells have one, 838 two, 306 three, and
  one cell has ten.
- DATA counts always equal the arrays' lengths; DATA's cell always equals the cell whose
  group holds the record; every NVGD has divisor² squares (divisors 1–12) that together
  list every triangle.
- **Every non-degenerate triangle winds counter-clockwise seen from above** (826,282;
  69 degenerate, 0 clockwise). Paths rely on this: leaving a triangle by edge *e*, its
  first vertex is on the right (`fnv_nav::graph::NavGraph::portal`).
- **Internal edges are consistent**: every same-navmesh neighbour points back, and shares
  the edge's two vertices.
- **Cross-navmesh links**: 109,936 are reciprocal (the other triangle links back to this
  one), 95 are not, and 106 name a triangle beyond the target navmesh's count (left as
  outline edges). Across a seam the two navmeshes' vertices need not coincide: a long edge
  in one navmesh faces several shorter ones in the other, and links to one of them.
- Link types: 105,176 portals, 2,471 ledge-up, 2,472 ledge-down, 18 enable/disable
  portals. 2,560 links (all of them ledges) lead into the same navmesh.
- Triangle flags in use: edge links (bits 0–2), No Large Creatures 253, Preferred 3,712,
  Water 34,374, Door 1,346, Found on every triangle (826,351); Deleted and Overlapping
  never.
- **Door links**: 1,363 of 1,364 NVDP triangles have the Door flag (one names a triangle
  out of range); 752 doors are placed in the navmesh's own cell, 612 in another cell (the
  worldspace's persistent cell). Every Door-flagged triangle is named by an NVDP entry.
- NAVI: 6,139 NVMI entries covering all 6,129 navmeshes, 2,481 of them islands, 6,139
  NVCI entries; every NVMI location is the navmesh's cell or its worldspace.
- **Slopes** (5° bins of the triangle's normal, 826,282 triangles): 37% under 5°, 2.6% at
  45° or more, a thin tail to 85° (stairs and small triangles). There is no sharp cut-off
  that would give the generator's slope limit. The physics character's 45° limit
  [hypothesis, physics.md §6] is stricter than navmesh the game calls walkable: a route
  across the Mojave ran onto 46–49° terrain triangles at (−48,846, 38,662).

## 3. Ledge links [observed; meaning partly hypothesis]

A ledge link joins an edge on top of a drop to a triangle below it (ledge down), and back
up (ledge up). From the edge's middle to the target triangle's centre: ledge down drops
304 units (median; 5th–95th percentile 92–755), ledge up rises the same, horizontally
168 units (median). Portals by comparison: 0 drop (median) and 103 units across. The GECK
wiki calls them drop downs, edges "safe places for NPCs/Creatures to jump down"
[documented: GECK wiki, Navmesh Creation Workflow]. Paths use them only when asked
(`PathParams::ledges`, a package's Allow Falls), and a ledge up only within a jump's reach;
the actor jumps or drops over them (actor-jumps.md §3).

## 4. The nav graph (fnv-nav) [engine design on the facts above]

- The winning definition of each navmesh is placed in the **space** of its cell: a
  worldspace (exterior cells and the persistent cell) or one interior cell.
- All triangles of the load order go into one array (global indices); each edge resolves
  to the triangle beyond it: internal, portal (NVEX type 0 or 3), ledge (types 1 and 2) or
  outline. Building the whole load order's graph takes 0.33 s; 106 links stay unresolved
  (the out-of-range ones in §2).
- **One-way portals** [observed 2026-11-15; repair is engine choice]: 15 portal edges of
  the load order land on an edge of another triangle that does not link back: the edge is
  open, or links to a triangle that has no such edge (a stale link). That edge is linked
  back when both ends match within 1 unit (`NavGraph::join_one_way_portals`, the build
  stats' `portals_joined_back`). Lonesome Road's Ashton silo lift: the far door's
  one-triangle navmesh 0x0100A556 links onto the lift floor (0x0100A555 triangles 12 and
  15), whose edges there link to triangle 16 of 0x0100A554, far off. Without the repair the
  door is an island of one triangle and no path reaches it.
- **Doors join spaces**: each NVDP triangle connects to where the door's teleport (REFR
  XTEL [documented: xEdit]) arrives: the destination door's own NVDP triangle when it is in
  the destination's space, else the triangle under the arrival point. 1,357 doors join;
  3 do not (no teleport, or no triangle at the arrival).
- **Walkable areas** are the triangles joined by internal and portal edges within one
  space. WastelandNV's largest area holds 97.5% of its triangles (575,116 of 589,719, in
  193 areas); Zion 95.7%, Big MT 97.5%.
- **Door locks**: a door reference with XLOC lock data [documented: xEdit REFR XLOC] starts
  locked [hypothesis, as `fnv_sim::world` assumes]. Paths go through a locked door only
  for an actor holding its key (or allowed to open locks). Example: the Freeside gate to
  the Strip (0x00116425) has lock level 255 and key 0x00119875 [observed].
  Whether the original lets an actor through a lock it has no key for is open: Fallout 3's
  `CG04AmataCower` (TTW) sends Amata behind the Overseer's office door, Very Easy, whose
  key she never carries and which no script unlocks; its OnActivate block also activates
  the door for the player only, so our door-script rule (doors.md §5.2) would hold her
  as well. Observer check 6065-amata-at-the-overseers-office-door (#6065).
- **Disabled load doors**: a teleport door that is not in the world (disabled by its own
  "Initially Disabled" flag, by its enable parent, or by a script's Disable, or deleted)
  takes no part in paths, for any actor, keys or not [hypothesis: the original's actors do
  not walk through a disabled door; issue #2566]. The graph starts from the load order's
  state (the flag at the end of the XESP chain, each "opposite" link turning it over
  [documented: xEdit REFR XESP]) and the engine brings it in line as references are
  enabled and disabled (`fnv_ai::Ai::apply_door_presence`, polled on the world's presence
  serial). Example: Nellis's hangar has two pairs of doors on the same spots outdoors,
  0x00104A3E/0x00104A3F into NellisHangar1 and 0x001093DC/0x001093DB into NellisHangar1b
  (the hangar with the B-29), the second pair Initially Disabled with the first as its
  enable parent, opposite; SCPT 0x001093CB swaps them once the B-29 is up [observed].
  Loyal's first package, NellisLoyalB29SandboxAIPackage, is in NellisHangar1b and needs
  GetQuestCompleted VMS15 1, which a failed Volare! also gives (layer5-captures.md §5.3);
  before this the arrival rule put him there through the disabled pair, where the player
  cannot follow.
- "Preferred" triangles are ones actors favour [documented: GECK wiki, Toolbar, "Toggle
  Preferred Pathing"]; by how much is not documented.
- The GECK can cut navmesh round a selected object, with uneven results [documented:
  GECK wiki, Toolbar, "Cut Selected Object"], and navmesh data can also be generated at
  run time [documented: Category:NavMesh]. Consistent with that, the navmesh sometimes
  covers obstacles: a buried canyon rock (NVNRockCanyon12, 0x00106364) at
  (−70,418, 2,885) in Goodsprings lies under walkable triangles that our physics capsule
  cannot climb [observed: `fnvtool nav walk`, `nav near`].
- Non-teleport doors (e.g. `UtlDoor01` 0x0012C97C in OVCentralSewers01) sit across the
  navmesh with no Door flag [observed]: actors are expected to open them on their way
  [hypothesis].
- **Doors that open in place** (DOOR references without XTEL) are found by their base's
  bounds (OBND, placed by the reference's position, rotation and scale) over the
  navmesh's triangles: **1,043** of them stand on navmesh in FalloutNV.esm [observed:
  `fnvtool nav graph`, `stats.in_place_doors`]. Others stand where no navmesh runs (a
  closet door at the navmesh's edge, e.g. 0x0010618E in GSProspectorSaloonInterior)
  [observed: `nav near`]. A closed locked one closes passing triangles to actors without
  its key [design, #2716; endpoint and open-state exceptions below]. Their
  models and animation: docs/spec-notes/doors.md.
- **The triangles a door closes are those its line meets** [design, #6065]: the line runs
  the bounds' whole width through the model's origin on their thin axis (kept within the
  bounds), 1 unit either side (`InPlaceDoor::line_footprint`); a way through the doorway
  crosses it. Only a door whose line meets no triangle stands where its whole bounds do,
  as before (12 of FalloutNV.esm's 1,043, mostly a bounds corner over the navmesh's edge).
  Where the closed leaf stands is not in the records; the origin is taken for it.
  [observed: `fnvtool esm decode`, `world refs`, `nav near`, `nav path`, TTW load order]
  Point Lookout's `DLC04MDoorBig01` (PointLookout.esm DOOR, OBND x -16..111, y -142..123)
  has bounds 111 units deep on one side of its origin and 16 on the other. In
  `DLC04Mansion01` the locked door 0x0E0035CF (x -896) reached over a vertex of the east
  room's floor at (-1004, -2206), so a fan of five large triangles round it was closed:
  the third final wave's tribal 0x0E0102B7, placed there, was shut in 2 triangles after
  `DLC04ManMasterTrigREF`'s script opened its wave's door 0x0E0035B0, and the wave never
  ended (the player's report: tribals stuck behind doors, one killed with the console).
  With the line, it runs to its patrol point (1,738 units); with 0x0E0035B0 still
  locked and closed the room stays shut (69 triangles). In FalloutNV.esm 174 doors meet
  fewer triangles (1,031 to 434 between them); `fnvtool ai reach`'s verdicts are all
  unchanged (54 pairs still "only through a locked door the actor has no key for"), while
  22 doors leave its routes and 5 join them (e.g. Ringo's way from Goodsprings to
  `CCRingoMarker` now goes overland, no longer through the Outer Vegas sewers). Smoke
  `ttw-mansion-wave-door-line`.
- **A wave held by a door its script opens** [observed: game runs, TTW load order,
  2026-12-13]: the mansion's final waves are enabled 2 to 3 s before the master
  trigger's script opens their door with `SetOpenState 1` (never `Unlock`), e.g. the
  boss wave (0x0E00CFC0, 0x0E00CFC2, 0x0E00CFC3, enable parent 0x0E012683) behind the
  front door 0x0E00CFB6 (locked 255). They log "cannot reach … the way is closed by door
  0x0E00CFB6 (locked, level 255)" once and take up their patrol through it as it opens
  (`Ai::apply_doors_opened`, #2405); the line in report R-BVX3FV2C is that moment, not
  the stall.
- **Endpoints beside an in-place door** [design, #2716]: overlap with the door's line
  (#6065; with OBND before) tags a whole triangle (`crates/fnv-nav/src/doors.rs::set_in_place_doors`), but the original path's
  snapped start and goal triangles are exempt from door refusal when their respective
  points lie outside every refusing door's oriented footprint. A point on the footprint's
  boundary is inside. Intermediate triangles retain the refusal; unrelated endpoints of
  teleport legs get no exemption (`path.rs::search_path`, `passable_for_path`).
  [design, #2716] After funneling, shortcuts and door-stop insertion, `search_path`
  rejects any generated segment entering a refusing door's oriented footprint
  (`doors.rs::door_segments_open`). This also guards adjacent exempt endpoints on
  opposite sides of a door and crossings within one exempt triangle.
  [documented: issue #2716, spooknik comment, 2026-11-15, supplied record findings]
  `SecretDoorMarkerREF` (0x0012791D, 3764,592,8872) is 31 units beyond the footprint of
  `MickSecretDoorREF` (0x00121FF2, x 3627..3733), but its triangle 75 in NAVM 0x00115DD6
  overlaps the bounds. The door requires a key (XLOC 255), has no key or owner, and is
  opened by `VFSMickTravelToLinkedPackage` (0x00127920)'s end script after Mick arrives;
  that script sets `VFreeformFreeside.MickHoldoutWeapons` to 4 and evaluates his package.
- **A goal inside a closed door's bounds** [design, #7226]: a door's OBND box takes in
  the space its leaf swings through, so a package's place in front of the closed leaf
  can lie inside it, and no path ends there (the endpoint rule above). The case
  [observed: issue #7226, `fnvtool nav path`, Fallout 3 GOTY's PointLookout.esm]:
  Desmond's marker 0x0100B7F6 for `DLC04MansionDesmondStage02SayTo02` is 97 units in
  front of the locked `DLC04EastWingFirstDoor` (0x0100DE3D, level 255, no key), inside
  its base `DLC04MDoorSmL01`'s bounds (x -8 to 122, y -63 to 78); the closed leaf is 8
  thick. `fnv_ai::Ai::plan` then sends the actor to the door instead: to a point
  `radius + STOP_MARGIN` past one face of the bounds along the door's normal
  (`InPlaceDoor::outside`, the face nearer the goal first, then the other), the first it
  has a path to, and it arrives there; the door must be closed to it
  (`NavGraph::doors_holding`). A goal behind the door, outside its bounds, stays out of
  reach. fnv-nav itself still refuses the goal (`nav path` too): the issue's own fix,
  the closed leaf's bounds from the model's collision as the barrier, is not built.
- **In-place doors not in the world** [hypothesis, #2405]: a door that opens in place
  and is disabled (placed Initially Disabled, or disabled by a script; enable parents
  followed) or deleted bars nothing and gets no door stop, as a disabled load door is no
  way through (#2566). Both are `NavGraph::disabled_doors`, built from the load order's
  enable state and brought in line with the game's (`fnv_ai::Ai::apply_door_presence`).
  The case [observed: `fnvtool esm decode`, `nav path`, `script decompile`, TTW load
  order]: Point Lookout's mansion (`DLC04Mansion01`) has two doors of base
  `DLC04MDoorBig01` in one doorway at (-1408, -1664, 1024), the quest's spawn door
  `DLC04MQ02LDSeq01Spawn01aDoor` (0x0E0035BB, locked 255; `DLC04MQ02LD` stage 10
  `SetOpenState 1`s it) and `DLC04SideDoubleDoor02REF` (0x0E00DE2E, locked 255,
  Initially Disabled; SCPT 0x0E00B786 enables it and disables the spawn door later).
  Before, the disabled one closed `nav path` from Desmond to his
  `DLC04ManDesmondWaitForPlayerREF` even with the spawn door open; now that path is
  1,368 units.
- **Open in-place doors** [hypothesis, #2716]: an open door does not refuse triangles
  to any actor, even while locked or previously refused by its activation script.
  [documented: GECK wiki SetOpenState, offline snapshot 2026-10-28,
  https://geckwiki.com/index.php?title=SetOpenState] `SetOpenState 1` sets the door open;
  the wiki does not establish NPC navigation through an open locked door. [documented:
  issue #2716, supplied record findings] Mick's next package,
  `VFSMickSecretSalesConversationPackage` (0x00127921), goes through that still-locked
  door to `SecretSalesMarkerREF` (0x0016CCA1). [design / file refs] `PathParams::open_doors`
  supplies live state to both triangle refusal and approach stops; `fnv_ai::Ai::path_params`
  includes script-opened and untouched default-open locked doors. [hypothesis, #2716]
  Runtime passage also permits an already-open in-place door despite a cached or fresh
  activation refusal. [hypothesis, #8298 / `fnv_ai::Ai::ask_door`] A door standing open
  is not activated by the actor walking through it (doors.md §5.4); a closed one is, and
  live state after its script decides whether a refusal cancels movement.
  [design, #2716 / `fnv_ai::Ai::ask_door`] A door closed after planning must pass
  its live lock permission check after activation: current inventory key or its own
  ownership, plus configured path permission overrides. Cell ownership does not
  authorize the lock. If permission is absent, the path is cancelled before movement
  or an opening request, even when the door has no activation script. Load-door
  behavior is unchanged. Original-game check:
  `docs/handoff/observer-checks.md` **206**.
- A door's bounds can be wider than its opening: `UtlDoor01`'s span 249 units across
  (−69 to 180), more than the doorway the navmesh runs through at 0x0012C97C [observed];
  the walkable stretch of navmesh along the door's line is taken as the opening instead
  (docs/design/navmesh.md §4).

## 4b. Levels stacked over each other

Navmesh runs over itself wherever a catwalk, a stairway or an upper floor stands over a
lower floor (REPCONN's rocket hall, Hoover Dam's towers and power plants, HELIOS One,
vaults, sewers, two-storey houses). Seen from above, a point there lies on several
triangles at different heights, so nothing in the graph may treat "inside a triangle"
as a 2D test alone.

- **RocketLabMid** (0x00081D1F): the floor at z −128 and the catwalks at −6, 66, 194,
  250, 320, 450 and 506 are joined by flights of 24-unit steps (`UtlCatStairs*`), and
  the navmesh runs up every flight with its triangles linked: A* from the floor at
  (1000, 3400, −120) to Jason Bright's intercom 0x000CD684 finds a 62-triangle corridor
  up the stairs [observed: `fnvtool nav path`]. The navmesh data and the graph build are
  sound there.
- **What went wrong was ours** [observed, fixed 2026-10-23]: the shortcut pass
  (docs/design/navmesh.md §3, step 6) asked `walkable_line` whether the straight line
  from the floor to a catwalk corner could be walked. The line runs across floor
  triangles and was accepted as soon as it came to a triangle containing the corner
  *seen from above*: the floor triangle under the catwalk. The path then went
  (1077, 3758, −128) → (1246, 3888, 448), 576 units up in one segment, and walkers
  stuck on the floor under the catwalk. A straight walk stays on one surface, so where
  it reaches the end point's spot, the end point must be on that surface: within
  `LEVEL_GAP` (40 units) of its height, else the line is not walkable [engine choice].
  Where the line crosses a seam, the triangle beyond is now found at the surface's
  height there rather than the line's (which runs through the air between levels).
- **How far apart levels are** [observed: every usable triangle of FalloutNV.esm, the
  nearest other surface above or below its centre]: 14,788 triangle centres have
  another surface more than 120 units away, 23 between 80 and 120, 4 between 60 and 80,
  4 between 40 and 60, and 31 within 40. Those 31 are overlaps where neighbouring
  navmeshes meet on a slope (WastelandNV seams, e.g. near (74496, 65400)), one surface in
  effect. 40 units is under every gap between distinct levels seen.
- **How common it was** [observed: 40 random paths in each of the 88 interiors with
  stacked levels, before and after the fix]: 148 of 3,297 paths in 47 interiors had a
  segment rising or falling more than 1.5 times its length (more than 40 units)
  before; none after. Among them HiddenValley01 (11), HELIOSOneTower (12),
  NorthVegasHouseTools (9), 1ESteelMill (9), HooverDamIntTower01Interior (8).
- **Walking it** [observed: `fnvtool nav walk`, NPC capsule]: from the floor to
  0x000CD684 the walker now arrives at 86.8 and 340 units/s. At 340 it falls off a
  catwalk turn three times and climbs back (4 replans) until the character step-up of
  physics.md §6.9.1 is in; with it, the walk has no detour or replan.

## 4a. Checked against NPCs recorded in the game [observed]

`fnvtool nav observed` on the AI observer captures of 2026-10-08 (Goodsprings town by day,
the saloon in the evening, meeting Sunny, walking to a settler, the gunfight with the
Powder Gangers; ai-observer.md), 28 actors:

- **Where NPCs stand is on the navmesh**: of 22,625 distinct standing positions (sitting,
  sleeping, dead and disabled samples left out), 96.2% are within 8 units of a navmesh
  triangle of the actor's space, 99.7% within 32 and all within 128; the median is
  0.003 units. The farthest (81 units) are in house interiors.
- **Where NPCs walk is near the planned path**: 85 recorded walks (runs of moving samples
  in one cell whose ends are at least 512 units apart). The planner finds a path for all
  85. Recorded positions are a median 17.6 units from the planned path (61.5% within 32
  units, 78.5% within 128), and recorded walks are a median 1.003 times the planned length.
  The large deviations are wandering animals and sandboxing settlers (Victor, the
  brahmin, the bighorners: 1.2–1.8 times the planned length), not travel from A to B.
  Samples come every 60 game loops, so a recorded path is a coarse polyline.

## 5. Animation used by travelling actors [observed]

The human walk cycles are `characters\_male\locomotion\male\mtforward.kf` and
`...\female\mtforward.kf` (`Fallout - Meshes.bsa`; the top of `locomotion\` holds only
weapon-type forward clips, `mtidle.kf` and the turns). `male\mtforward.kf` is one 1.2 s
sequence, "Forward"; its accumulation root travels **85.3 units/s** at the clip's own
rate, within 2% of the player's measured walking speed (86.8 units/s, physics.md §6.3).
That NPCs walk at that speed is [hypothesis].

## 6. CLI contract

All commands take `<data_dir> <plugins>... --schema <dir>` and print one JSON document.

- `fnvtool nav survey` → `fnv.nav.survey/1`: definitions per plugin, versions, totals,
  navmeshes per space and per cell, triangle flag bits, slopes, winding, link types and
  link geometry percentiles, NVGD divisors, NAVI counts, and `checks`: a tally (count and
  up to three examples) of every consistency check of §2.
- `fnvtool nav graph [--space S]` → `fnv.nav.graph/1`: build timings, `stats` (navmeshes,
  triangles, edges by kind, unresolved links, doors), and per space its triangles, number
  of walkable areas, the largest ones and the largest one's share.
- `fnvtool nav obstacles [--space S]` → `fnv.nav.obstacles/1` (§4c): `covered` and
  `max_spread` (the limits of the rule for obstacles placed enabled), counts (`obstacles` on the
  navmesh, `placed_enabled` (not Initially Disabled), `placed_enabled_cutting`,
  `cutting_at_start`,
  `triangles_cut_at_start` over the whole graph) and `list`: per obstacle its reference
  and Editor ID, base, space, position, `initially_disabled`, `enable_parent`
  (reference, Editor ID, `opposite`), `enabled_at_start` (as the graph learns it),
  `triangles` under it, `cover`, `spread`, `ever_cuts` and `cuts_at_start`.
- `fnvtool nav near --at <ref|x,y,z> [--space S] [--radius R]` → `fnv.nav.near/1`: the
  triangles within R (navmesh, index, corners, flags, each edge's kind, target and whether
  its ends are outline vertices, doors, `in_place_doors`: the doors that open in place
  standing on it).
- `fnvtool nav path --from <ref|x,y,z> --to <ref|x,y,z> [--space S] [--clearance R]
  [--ledges] [--safe-drop H] [--water-cost C] [--max-expanded N] [--no-doors] [--large] [--open-locked] [--keys K,...] [--open-door D]
  [--obstacle R]` → `fnv.nav.path/1`:
  the resolved ends, params, `door_route` (the doors to go through, with the space each
  leads into and its lock, or an error) and its time, and `path` (length, triangles
  expanded, snap distances, legs: space, polyline points, corridor size, navmeshes
  crossed, the door ending the leg, `door_stops`: each door that opens in place on the
  leg and the point where the actor stops to open it) or `error`.
  [design, #2716] `--open-door D` is repeatable; it supplies known open in-place door
  FormIDs without enabling `--open-locked` for other doors.
- `fnvtool nav walk` (the path options, plus `--speed`, `--max-seconds`,
  `--goal-radius`, `--every`, `--max-slope`, `--any-slope`, `--with-actors`,
  `--nif-schema`, `--no-meshes`) → `fnv.nav.walk/1`: an NPC-sized physics character
  (fnv-phys defaults) walks the path in the collision world of the cells along each leg
  (built like `fnvtool phys walk`), steered by `fnv_nav::Follower` with
  `fnv_nav::follow::Unstuck`. `summary`: outcome (`arrived`, `stuck`, `timeout`),
  seconds, steps, end, distance to the goal, walked, replans, detours, doors used,
  `doors_opened` (doors that open in place: door, stop, feet, seconds waited for the Open
  sequence), largest deviation from the path, navmesh checks (and how many found no
  navmesh within 48 units), physics builds and their time, colliders touched. `events`
  (world built, `animated_doors` in the world, `door_opening`, `door_passed` for a door
  with nothing to wait for, detour, replanned, gave up) and an optional `trace`.

- `fnvtool nav observed --samples <jsonl>...` (`--min-walk`) → `fnv.nav.observed/1`:
  per §4a, recorded positions against the navmesh (counts within 8, 32, 128 and 512
  units, median, 99th percentile, the farthest) and recorded walks against planned paths
  (per walk: actor, space, ends, recorded and planned length, deviation mean / 90th
  percentile / max; overall counts, median and 90th percentile deviation, median length
  ratio). FormIDs in captures are in the game's load order and are mapped by plugin name.

## 4c. Obstacles cut the navmesh

The record header's bit 25 "Obstacle" on STAT, MSTT, ACTI, SCOL, CONT and LIGH
[documented: xEdit wbDefinitionsFNV.pas flag lists; schemas/fnv `header_flags`]: "the
object will dynamically cut the navmesh in game preventing actors from walking into it"
[documented: GECK wiki Activator, Flags; the same page: it "only works with NIFs that have
the correct collision layer set"]. FalloutNV.esm places 59,925 references of obstacle
bases: rocks (`NVNRockCanyon12` alone 10,747), cliffs whose bounds run to 2,400 units,
yuccas, Joshua trees with empty bounds; 149 of them can come and go (Initially Disabled
or with an enable parent): sandbags (55), guard rails, toxic barrels, fences, the Hoover
Dam force fields, box cars and car hulks [observed 2026-10-24, private survey script, not
committed].

As built (`fnv_nav::obstacles`): the navmesh, made in the editor, already has holes for
what is always there, so only references that can be enabled or disabled cut it, and
only while enabled [hypothesis]; of those, only the ones the navmesh was made without:

- one placed Initially Disabled [hypothesis];
- not one placed enabled (it has an enable parent and comes and goes with it, whatever
  state the parent starts in), which stood there when the navmesh was made too
  [hypothesis; observed 2026-10-28: the sandbag 0x00168F64, placed enabled under the
  enable parent VMQ03aGrahamRadioREF, has the Hoover Dam deck triangles between Colonel
  Moore's patrol points 0x001377C5 and 0x001377C6 under its bounds; cut, they split the
  deck and she never reached Kimball's podium (smoke `scene-kimball-speech`)],
- unless the navmesh runs unbroken under the middle of its footprint, in triangles
  fine enough to have had a hole for it [engine choice, issue #5341]: at least
  `COVERED` (0.9) of a 4 by 4 grid of points over the middle of its placed bounds seen
  from above (a box a quarter as wide and as deep, same centre) lie on the triangles it
  would cut (`Obstacle::cover`), and those triangles together are at most `MAX_SPREAD`
  (4) times its footprint's area (`ObstacleCut::spread`). A navmesh with no hole where
  the object stands was made for the time it is gone [hypothesis; observed 2026-12-11,
  `fnvtool nav obstacles`: Lonesome Road's exit-barrier car wrecks `CarStack04`
  0x04008914 and `Car01HulkBodyStatic` 0x04003EFE in the Divide, placed enabled under
  the warhead `NVDLC04Road01ExitBarrierWarhead01REF` (0x04008916), whose script
  `NVDLC04WarheadSCRIPT` runs Disable on itself on its 30th hit with the detonator, so
  its children go with it; the road's navmesh runs under their middles (cover 1, spread
  2.4 and 1.1) and the co-op quest pilot's paths ran into them (#5341). The truck
  `truckarmy02Static` 0x04008912 of the same barrier carries no Obstacle flag and cuts
  nothing; the wreck `Car03HulkBodyStatic` 0x04008913 there has the navmesh's edge
  across its middle (cover 0.69) and does not cut either].

Survey [observed 2026-12-11, `fnvtool nav obstacles` over FalloutNV.esm, DeadMoney,
HonestHearts, OldWorldBlues, LonesomeRoad and GunRunnersArsenal]: 122 come-and-go
obstacles stand on the navmesh, 15 Initially Disabled, 107 placed enabled; 17 of these
cut while enabled: 9 Lonesome Road wrecks, 6 Hoover Dam power-station models under
`vHDPowerPlantDisabler` and 2 rocks under `VHDWestRouteGateMarker` (the 8 at Hoover Dam
start disabled, their parents placed Initially Disabled; so do 2 of the wrecks, set
opposite to their enabled parents). The 33 Hoover Dam obstacles placed and
starting enabled (sandbags, guard rails) cut nothing: none has more than 0.44 of its middle
on the navmesh but `SandbagStraight` 0x0013BC20 (spread 7.3). The REPCONN basement's toxic
barrels with their middles on the navmesh lie in triangles 15.7 and 16.3 times their
footprint; one more barrel and Dead Money's two force-field volumes stand upright in their
bounds' frame, so the footprint (the bounds' x and y seen from above) is a line and their
spread has no bound: they cut nothing [engine choice: the footprint is a door's, kept].
At the start 7 obstacles cut, 63 triangles. The graph learns each obstacle enabled as the
game starts it: its own flag, or under an enable parent the chain's root as placed, turned
over by each "opposite of parent" link (`fnv_nav::graph::authored_enabled`, the rule of
`fnv_sim::World::is_enabled` for references no script has touched); the engine's poll keeps
it in line after.

A reference cuts the triangles under its bounds (OBND,
placed, rotated, scaled) seen from above whose heights meet the bounds from 64 under the
base to 32 under the top [engine choice: a floor near the top is on the object]; a cut
triangle takes no part in paths (`NavGraph::usable`). The graph learns the obstacles
when it is built, enabled as placed; the engine brings them in line with the game's
enabled state every frame (`fnv_ai::Ai::apply_obstacles`) and actors whose way crosses a
newly cut triangle plan again, as for a navmesh switched off; a cutting obstacle
disabled lets the packages set aside as out of reach be chosen again at once, as a door
unlocked does (#7051) [hypothesis]. Log lines: `nav: N
obstacles that can be enabled or disabled stand on the navmesh …` at the start, `nav:
obstacles switched […]` on a change. Not done: the collision-layer condition (fnv-nav
reads no models), cutting by the shape rather than the bounds.

**Bounds wider than a cell cut nothing** (issue #2846) [engine choice: `MAX_SIDE`, 4,096
units along the model's x or y, scaled]. Such bounds hold an animated activator's whole
motion, not where it stands [hypothesis]. Survey of the come-and-go obstacles [observed
2026-11-17]: FalloutNV.esm and its add-ons 197, none wider than 1,794; Tale of Two
Wastelands' load order 393, of which only Fallout 3's MQ05 landing vertibirds
(`MQ05VertibirdLandREF` 0x06079FEE, `Mq05VertibirdLandREF02` 0x060AE06E, base
`MQ05VertibirdLandACT`, 12,146 by 12,885) are wider; the next is 4,633 by 2,444 and placed
enabled, so it never cut. Cut, the vertibirds took 7,927 triangles around the Jefferson
Memorial: the Enclave troops they bring had no triangle to start from, nor the player at
the intake pipe's control panel.

**The poll is skipped while nothing it reads changed** (issue #1430) [design:
`fnv_ai::Ai::obstacles_in_line`, crates/fnv-ai/src/carry.rs]. `Game::present` reads the
world's reference states alone (crates/fnv-game/src/game.rs): whether a reference and the
members of its enable-parent chain have a state, their `enabled` flags, the reference's
`deleted` flag, and the placement table, which never changes. After a full poll the AI
keeps the pair (`World::presence_serial`, `NavGraph::obstacles_stamp`); while both are
the same, a poll would switch nothing, so none runs. Debug builds poll anyway and assert
that the graph agrees. Every writer of those inputs moves one of the two numbers
[design; checked by search over `crates/` and `engine/` for writes of `enabled`/`deleted`,
`RefState` literals and changes to the `refs` map]:

| writer | where | presence serial |
|---|---|---|
| a state made on first use (`World::get`) | crates/fnv-sim/src/world.rs | moves unless the state starts as placed (enabled unless Initially Disabled, not deleted), which is what presence read before; the player's state (not placed) moves it |
| items dropped (`World::drop_groups`), references created (`World::place`: PlaceAtMe, disarmed mines) | world.rs | moves |
| respawning containers reset on a cell attach (`World::attach_cell`) | world.rs | moves per state removed |
| `World::set_enabled` (Enable/Disable, script runner, actions, mines, fnvtool) | world.rs | moves when the flag changes |
| `World::set_deleted`: activation pick-ups and mine disarms (`World::activate_as`), ash piles removed (crates/fnv-game/src/ash_piles.rs), console `zap` (functions/console.rs), MarkForDelete (functions/refs.rs), JIP MoveToContainer (nvse_jip3.rs, with `set_enabled`), a projectile gone (nvse_proj.rs) | world.rs, crates/fnv-game/src/ | moves when the flag changes |
| a new or restored world (`World::new`, `World::restore`) | world.rs | starts from a number no other world of the process used (as `lock_serial`), so a swapped, loaded or new world reads as changed |

On the graph side `NavGraph::obstacles` is written only by `set_obstacles` and
`sync_obstacles` (crates/fnv-nav/src/obstacles.rs); each takes a stamp no graph of the
process had (`sync_obstacles` only when it switched something). `enabled` and `deleted`
are private to `fnv_sim::world` (issue #1464): a direct write of either field outside that
module, in `fnv-sim` or any other crate, no longer compiles, so writers go through
`set_enabled`/`set_deleted`. That does not enforce every change of the flags:
`World::get` still hands out `&mut RefState`, so `*world.get(id)? = another_state` compiles
and would replace a whole state, flags included, without moving the serial, and the cache
would leave an obstacle cut or open in release builds. A search found none [design];
whether to close that is a separate question, left open.

## 7. Open questions

- How the original chooses paths (costs, the weight of Preferred and Water, door costs)
  and how actors open doors (from how far; whether they wait for the animation; whether
  doors close behind them: docs/spec-notes/doors.md §3), avoid each other and get unstuck. The GECK's "Test
  Pathfinding" tool shows the path an actor would take between two triangles
  [documented: GECK wiki, Toolbar]: captures of it would give reference paths.
- The actor walking speed and the steepest slope actors climb (§2, §5).
- What the Found flag (every triangle) and the cover enum mean.
- Whether NAVI islands or NVCI connections are used at run time, e.g. for long-range
  routing of actors outside the loaded area.
