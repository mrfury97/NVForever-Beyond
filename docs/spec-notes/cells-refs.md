# Cells and references from the ESM (ESM gap audit, 2026-10-22)

The ESM gap audit's medium group "Cells and references"
([esm-gap-audit-2026-10-21](../handoff/esm-gap-audit-2026-10-21.md)) lists CELL, REFR,
ACTI and TERM fields that were decoded but not acted on. Activate parents (XAPD/XAPR)
were built before (#547, traps.md). Bit meanings: GECK wiki GetFormFlag (record header
flags, adapted from FNVEdit) and GetCellFlag [documented]; layouts from xEdit (schemas
`world.json`, `common.json`, `objects.json`). Counts are from FalloutNV.esm [observed: a
raw read of the master, 2026-10-22]: 30,497 cells and 307,710 placed references.

## 1. Can't Wait (CELL record header bit 19)

Nine interior cells: `Gomorrah00`, `Gomorrah01`, `HooverDamExt`, `HiddenValleyBunker1`,
`ULMembersOnly`, `OVWestSewers03`, `LegateCampTent`, `FreesideAtomicWrangler2`,
`FollowersOutpostInterior`. The Wait menu (and sleeping) refuses in such a cell with the
line a script's ban gives, "You cannot wait here" (`Refusal::Forbidden`, wait-menu.md)
[hypothesis: which line]. It is checked after the script's ban, swimming, falling and
radiation, and before trespass (wait-menu.md §9 order). Logged: `wait menu: refused: …
is flagged Can't Wait`.

## 2. Inaccessible doors (REFR record header bit 8)

85 door references (and 47 others, where bit 8 has other meanings for other record
types) carry it; many have an Activation Prompt such as "Inaccessible Tunnel". Such a
door is shown with its name and the action "Inaccessible", and E does nothing: no
teleport, no opening, no script [hypothesis: the flag's name; GetLockedOut's value 3
"Inaccessible" (JIP) [documented] says such a door is locked out]. Scripts may still
activate it.

**Doors without a name** (no FULL, or a blank one) give no prompt at all, as unnamed
activators do, when the reference also has no teleport destination (XTEL) and no Activation
Prompt (XATO): the crosshair passes them by and E does nothing to them. A nameless door that
has either stays offered (a travel door shows its destination; a prompted one its prompt), so
a door a quest sends the player through is never hidden. FalloutNV.esm has 8 nameless DOOR
bases of 320: NVInvisibleDoorNPCOnly, VHDTowerHatchNoUse, OffDoorHidden01 (Mick & Ralph's back
room), CG04SecretDoor, FortArenaGate, REPCONHatch2, and two never placed [observed, #1598].
Which of their placed references have an XTEL or XATO is not yet checked against the data
(#1627) [hypothesis: OffDoorHidden01's has neither, so it stays hidden]. The rule itself is a
hypothesis (that the original's prompt needs a name); scripts may still activate them.

## 3. Activation prompts (XATO)

156 references (doors mostly: "Exit to Mojave Wasteland" 24, "Climb Ladder to Mojave
Wasteland" 11, "Call Elevator" 10 …) and 59 activators ("Play Roulette", "Play Slots",
"Read Note", "Pick Banana Yucca" …) carry one. The JohnnyGuitar function
GetRefActivationPromptOverride names it the reference's "Activation Prompt Override"
[documented]. Under the crosshair the prompt's action line shows the reference's XATO,
else its ACTI base's, in place of the action word ("Open", "Activate"); the second line
(the name, or a door's destination) stays [hypothesis: the override replaces the verb].
It does not replace a lock's or key's line, nor an inaccessible door's.

**A nameless activator with a prompt is offered.** An activator, talking activator or
furniture with no FULL gives no prompt (it is taken for a trigger or marker), unless its
reference or base has an XATO: then the crosshair takes it and shows the prompt alone, with
no name line [hypothesis: that the original shows no second line]. The case that needs it:
VHDMainControlPanel1REF (0x00153FCE, HooverDamIntPowerPlant01b), a reference of the talking
activator VHDControlPanelTalkActivator (0x0015423A, no FULL) with the XATO "Activate"; its
script VHDControlOverrideBoxSCRIPT shows the override-chip message from OnActivate, so
without the prompt the Yes Man and House endings stop there [observed in the records;
owner's playtest 2026-11-11, #2160]. Primitives stay unoffered whatever they carry.

## 4. Nothing to build

- **Off Limits** (CELL header bit 17, "Dangerous / Off limits (Interior cell)"
  [documented: GetFormFlag]): one cell, `ULPenthouse`. The wiki does not say what the
  flag does; ownership and trespass already decide the penthouse. Stored as before.
- **Behave Like Exterior** (CELL DATA bit 7) and **XCCM** (an interior's climate): no
  cell in FalloutNV.esm uses either; the add-ons have one cell each [observed: `fnvtool
  esm fields` over the ten masters, esm-audit-2026-10-25 §4]. Neither is read.
- **Leveled Lock** (XLOC flag bit 2): none of FalloutNV.esm's 426 locked references has
  it, but the add-ons do: Dead Money 22, Old World Blues 3, Honest Hearts 1 [observed:
  docs/handoff/esm-full-audit-2026-10-24.md gap 24]. No source gives the rule; since
  2026-10-24 a leveled lock hardens from a level fixed for its reference, so a door keeps
  its authored level (simulation.md §5; encounter-zones.md) [hypothesis].
- **TERM Leveled** (DNAM flags bit 0): eleven terminals. "If the terminal is leveled, the
  actual lock level may be adjusted" [documented: GECK wiki Lock] gives no rule, and no
  game setting does either; hacking.md §6 keeps the stored difficulty.

## 5. Checks

Unit tests: `crime::tests::cell_flags_from_raw` (Can't Wait), nvf-play `activate::tests`
(an inaccessible door, a reference's and an activator's prompt). Smoke: `wait-cant-wait`
(the Wait menu refused in Gomorrah), `activation-prompt-door` (the prompt of a Goodsprings
door with XATO), `door-behind-wall-face` (below). No smoke for §2: the two flagged doors
tried (the Prospector Saloon's 0x00108BC8, the town hall's interior 0x00131E6B) were never
under the crosshair in ours [observed, 2026-10-22]; whether the original lets the player
target them is a capture question.

**Doors behind a building's face.** Some buildings' collision has a face a few units in
front of their door: the Nipton town hall's mesh (0x0013D7E4) lies 8.5 units before the
slab of its outside door (0x00130CFF), so the crosshair ray stopped on the building and the
door could never be used [observed 2026-11-01, #1339]. When the ray's first hit cannot be
activated, a door within 16 units behind it is the target (`pick::door_behind`) [design:
the reach; the original's picking rule is not known]. Only doors are looked for, so items
behind a wall stay out of reach. And only a door inside the first hit's render box along
the ray: the building encloses its own doorway, while boards nailed across a doorway are a
reference of their own the ray leaves before it reaches the door, so a barricaded door is
not offered through them (#9056, Evergreen Mills under Tale of Two Wastelands) [design;
what the original offers there is [hypothesis], observer check
9056-door-behind-barricade]. A first hit without a render box the ray enters (none drawn,
or the eye inside it) promotes the door as before. This may also be why the 2026-10-22 doors above were never
targeted; not retried.

**Invisible walls do not take the crosshair.** The activation ray passes collision on
layer 27, Invisible Wall, as it passes trigger volumes; what stands behind such a wall is
the target. The Gun Runners' kiosk (`nv_gunrun_kiosk.nif`, one static body on layer 27,
306 vertices) stood between the crosshair and the Vendortron inside it (GunRunnerProtectron,
VendortronRef 0x000F2EAA), so it could not be talked to [observed: fnvtool collide objects,
#1602]. "The player can activate / loot objects through this layer" [documented: GECK
wiki "Collision layer", INVISIBLE WALL]. Shots and the player still stop at it, and
PlaceAtReticle's far ray stops at it. Collision on the see-through layers (Transparent,
Transparent Small, Transparent Small Anim) still takes the crosshair, but a living actor
to talk to just behind it is the target when nothing else is offered (#3233,
docs/spec-notes/simulation.md §5 "Talking through bars").

**Helipad ladder targeting diagnostics (#2528).** [design:
`engine/nvf-play/src/activate.rs::find_target`, `activate/pick.rs::choose`]
Activation considers visible render bounds before the first collision surface as
well as the collision hit. A model without collision can therefore still be picked;
this path does not use the base record's OBND. [design:
`engine/nvforever/src/world.rs::is_marker`, `engine/nvf-assets/src/model.rs`]
There is no blanket exclusion for an `effects` model path, although marker paths,
permanently hidden shapes and helper shapes can be excluded from rendering. These
code paths alone do not establish which geometry a particular model supplies.

[documented: supplied writer brief for #2528, round w2] The upper endpoint is REFR
`00164C63`, base `0016A1CD`, using
`effects\forcefieldfx\forcefieldrightimpact02.nif` at scale 0.15, at
(67939.5, 19439.3, 5028); the lower endpoint is `00164C64` at
(67942.7, 19400.5, 4663.6). The supplied upper-to-lower arrival is near
(68084, 19354, 4806). No model/collision inspection or game run was performed for
this diagnostic addition.

[observed: main-session run supplied in writer brief #2528 round w3,
2026-11-14 22:50, logs `ov15/smoke-2528/*.log`] The bottom crosshair and both direct
activation scenarios passed. The old top crosshair look from (67900,19440,5101)
hit REFR `0012CE4B`, base STAT `0012CE4A` (`NVHooverDamObservationDeck`),
instead of the ladder. This run did not show the reported open/close prompt.

**The lower back-to-back pair.** [documented: supplied writer brief #2528 round w4,
fnvtool ESM decode of FalloutNV.esm] The teleporting lower ladder `00164C64`
(base `VHDExteriorLadder`) is at (67942.66,19400.51,4663.61), z rotation 3.442
radians. A second REFR, **`00164C65`**, is at (67941.33,19400.33,4664.01),
z rotation 0.300 radians. Its base DOOR `00060730`, `UtlHallBgEndSewerExLad01`,
has FULL **Ladder** and the same ladder model as `VHDExteriorLadder`, SNAM
`00077B3E`, ANAM `000205F6`, FNAM 0. The plain reference has **no XTEL, XATO,
XESP or reference flags**. These are two nearly coincident ladders rotated
approximately 180 degrees apart, not two views of the same teleport reference.

[documented: supplied writer brief #2528 round w4] The ladder model's OBND spans
local x **-36..1**. [design: `fnv-world/src/transform.rs::ref_rotation`; inference
from the supplied bounds and rotations] Under `Rz(-z)`, the negative-X side of
`00164C65` points approximately **(-0.955,+0.296)** in world XY (west-northwest);
`00164C64` points **(+0.955,-0.296)** (east-southeast). Thus their bodies extend
mostly onto opposite sides of their origins. [hypothesis, #2528] Treating that
body side as the exposed approach face makes the plain ladder face the northern
landing approach and the teleporting ladder face the opposite approach. OBND
does not prove front-face normals or which side the original offers; check 171
below requests both approaches.

[observed: main-session run supplied in writer brief #2528 round w4,
2026-11-14 23:14, logs `ov15/smoke-2528b/*.log`] All four helipad scenarios passed.
From the deck (spots 1/2), only original sweep looks **11 and 23**, pitch **-60**
degrees and yaw **121 / 54** degrees respectively, selected upper `00164C63`;
other deck looks hit deck STAT reference `0012CE4B` or nothing. This demonstrates
narrow targeting among the sampled deck views, not a measured angular boundary.
At spot 3, settled feet z **4802**, original looks **25-27** instead selected
**`00164C65`** and drew **Open / Ladder**. The reported open/close behavior thus
matches a distinct plain door at the lower ladder, rather than the teleporting
upper endpoint.

[design: `activate.rs::{describe,find_target}`, `activate/pick.rs::choose`,
`reticle.rs::Prompt::of`, `activate/outcome.rs::prompt`,
`crates/fnv-sim/src/world.rs` door activation] The picker selects the nearest
eligible collision/render-bound candidate within its occlusion limit; XTEL gives
no priority over another named DOOR. The supplied sweep establishes that the
landing ray selects the plain member. Its absent XTEL makes `describe` offer
Open/Close rather than Travel, its FULL supplies Ladder, and absent XATO leaves
the action unchanged. Default activation toggles that reference's open state.
[hypothesis, #2528] The opposite body-side placement explains why the plain member
wins from the landing; exact surface ordering cannot be proved from OBND alone.

**A plain door yields to a load door in its place.** [design, #2528:
`activate/pick.rs::{to_load_twin,load_twin}`, `TWIN_REACH`] When the crosshair picks
a door with no XTEL and a door with an XTEL stands in the same cell within 8 units of
its origin (the nearest such), the load door is the target instead, so the landing
offers the teleporting ladder `00164C64` and E takes the player along it. A double
door's leaves stand a leaf's width apart, so they are untouched; the load door must be
activatable now (present, not refused or disabled), else the plain door stays. The
plain door is not removed and a script can still activate it by reference.
[hypothesis] The original offers the teleporting member from the landing (the
player's report on #2528: the original's ladder takes the player down); observer
check 171 asks which member and prompt it shows from each side. Smoke scenario
`helipad-ladder-landing-crosshair` repeats the 2026-11-14 sweep's look 7.
Whether the original offers this plain door or suppresses it is still unknown.

**No documented animation-based exclusion.** [documented: offline GECK wiki,
snapshot 2026-10-28, [Door](https://geckwiki.com/index.php?title=Door),
[Activate](https://geckwiki.com/index.php?title=Activate),
[SetMinimalUse](https://geckwiki.com/index.php?title=SetMinimalUse)] Door describes
animating doors playing their animation and load doors teleporting; Activate
lists opening as a door's default player activation. Door's Minimal Use flag
concerns NPC shortcuts, and SetMinimalUse sets that flag. The snapshot has no
separate Minimal Use page (title lookup followed by full-text search). None of
these pages specifies hiding a prompt or refusing activation when a non-teleport
door's model has no open/close animation. [design, #2528] No engine rule changes
on that basis. [hypothesis, #2528] Retaining the ordinary non-teleport toggle for
this ladder is provisional pending original-game prompt/result evidence in
[observer check 171](../handoff/observer-checks.md#added-2026-11-14-helipad-ladder-pair-2528).

**Transformed envelope.** [documented: supplied writer brief #2528 rounds w2/w3]
The top base OBND is (-1037,-109,0)..(112,-84,445), rotation
(-1.601,0.287,1.562) radians, scale 0.15, position (67939.5,19439.3,5028).
[design: `crates/fnv-world/src/transform.rs::ref_rotation`,
`engine/nvforever/src/world.rs::ref_affine`] Transforming all eight corners with
`world = position + 0.15 * Rx(1.601) * Ry(-0.287) * Rz(-1.562) * local`
gives the world AABB min **(67903.61,19374.57,5009.27)** and max
**(67927.56,19444.40,5183.48)**. Thus the rotated OBND reaches **82.48 units
above** the supplied standing deck surface z5101, although the reference origin
is 73 units below it. OBND is an envelope, not proof that render or collision
vertices occupy its upper corners; activation uses mesh bounds instead.
[documented: supplied w3 brief] The deck base OBND is
(-2038,-1168,-5121)..(1966,4559,777), with its reference at
(66887.1,19683.6,4580), z rotation 0.255. [design: limits of these inputs]
Neither OBND describes holes or triangles. Whether the ladder lies in a deck
opening cannot be established from these supplied facts. The missing evidence is
STAT `0012CE4A`'s collision surface/opening around x67904..67928,
y19375..19444, z5101, and base `0016A1CD`'s actual transformed render bounds;
no game data was inspected for this change.

**Occlusion remains unchanged.** [design: `activate.rs::find_target`,
`activate/pick.rs::{door_behind,choose}`] The first collision limits render-bound
entry distances even when that collision reference is not activatable. Before
bounds selection, a usable DOOR collider within `DOOR_SLACK` (16 units) behind
an unusable first collision can replace it, which also moves the bounds limit
to that collider, provided the door's hit lies inside the first collision
reference's render box along the ray (#9056). Only the first different collision reference behind the face
is considered for that exception. XTEL does not bypass either limit. Therefore
a DOOR with XTEL whose eligible bounds lie wholly behind a floor cannot be
picked through that floor by the bounds fallback. It can still win through the
16-unit door-collider exception. If no such collider qualifies, looking straight
down through the floor cannot select the buried door. The transformed OBND above
does not prove that the actual top ladder geometry is wholly buried.

**Sweep and activation checks.** [design: `tools/smoke/scenarios/`,
`engine/nvf-play/src/test_aid/activation_sweep.rs`, `reticle.rs::draw`]
`helipad-ladder-top-crosshair` uses three configured standing spots and three
headings per spot (the configured heading, plus/minus 30 degrees), at pitch
-60 degrees: **9 looks**, one stable `activation sweep: look=...` line each.
[design, #2528] The prior 65-second scenario budget exceeded this round's
60-second limit, so redundant pitches were removed and the budget reduced to
38 seconds, keeping the prior allowance beyond the one-second look cadence.
The retained original looks 11/23/27 become 3/6/7, preserving the two successful
deck views and a plain-ladder view from the landing. [design:
`test_aid/activation_sweep.rs::sample`]
Each line records actual feet/view, `GetCrosshairRef` and its base/type, selected
activation target and base/type, and the drawn action/name (`prompt=None` when
hidden or absent). Nearby DOOR hits are reported with ref/base/distance if within
400 units of the ladder, for the collision query, selected target, and far query;
`none` explicitly records a miss. This captures unchanged prompts as well as
changes. After every look finishes, the first successful pose is replayed and
AutoActivate presses E on the current target; no explicit-reference activation
is queued. If every look misses, no E press is scheduled. The scenario still
requires ladder targeting and reciprocal teleport/exterior travel/arrival, and
forbids toggling the ladder; individual misses or other prompts are diagnostic.
[design, #2528] Actual feet remain logged rather than assuming z5101;
the supplied run settled spot 3 below the deck, as recorded above.

[design: `activate.rs::find_target`, `fnv-extender/src/nvse_other.rs`]
`GetCrosshairRef` is populated from the first collision candidate before the
16-unit exception and render-bounds choice, so it may differ from the actual
activation target. [documented: offline GECK wiki GetCrosshairRef,
https://geckwiki.com/index.php?title=GetCrosshairRef, snapshot 2026-10-28]
The documented query includes non-activatable references and ignores objects
without collision. [design: `tools/smoke/scenarios/`] The unchanged
`helipad-ladder-top-direct`, `helipad-ladder-bottom-crosshair` and
`helipad-ladder-bottom-direct` scenarios retain their separate E/direct paths;
their console XATO diagnostic is an override, not necessarily the drawn prompt.

## 6. Load doors without their own lock (#2538)

[observed: FalloutNV.esm, fnvtool esm decode / world refs, 2026-11-15;
main session's #2538 investigation] The reported rocket room is the REPCONN **test
site**, cell `RocketLabBasement` 0x0007EA61 (REPCONN Basement). Two references of
`UtlDoorBg01` 0x0003D205 (DOOR, no script) stand 85 units apart:

- 0x000CE1AD, (9812, -2504, 7180), at the tunnel end: XTEL to 0x0008F97C, no XLOC.
- 0x0008F97C, (9760, -2572, 7176), in the rocket room: XTEL to 0x000CE1AD;
  XLOC level 255, key 0 (none), flags 0.

[observed: FalloutNV.esm, fnvtool esm decode / world refs, 2026-11-15]
The tunnel's hatch pair uses `REPCONHatch2` 0x001694DD (DOOR, no name or script):
`REPCONRocketHatch` 0x000CD777 at (7756, -3644, 7316) links to 0x001694E6 at
(8222, -3377, 6615), reciprocally, neither with XLOC. No FalloutNV.esm script names
any of the four references. This change does not alter the hatches or collision [design, #2538].

[observed: capture run15b_a, 2026-11-15; xNVSE 6.4.9, JIP LN 57.30]
After a fresh `coc RocketLabBasement` from a Goodsprings save that never visited the
cell, `GetLocked` / `GetLockLevel` read **1 / 255 on both doors**, including the
lockless 0x000CE1AD; both hatches read **0 / 0**. With the player 130 units in front
of 0x000CE1AD, at (9902, -2414, 7180), `000CE1AD.Activate player` left the player
there without teleporting. The same attempt from inside the room at 0x0008F97C
was refused too. All four lock reads stayed unchanged after each attempt. This
agrees with the 2026-10-17 function probes cited in
`crates/fnv-game/src/functions/objects.rs` [observed: function probes 2026-10-17].

[documented: GECK wiki GetLocked, GetLockLevel, Unlock; offline snapshot 2026-10-28]
Access state and lock difficulty are separate: unlocking gives access regardless of
level. The wiki does not specify the partner rule; the capture above supplies the
read/refusal evidence [design: evidence boundary, #2538].

[design, #2538: `World::lock_source`, `World::lock_of` in `crates/fnv-sim/src/world.rs`]
A DOOR reference with XTEL and no own lock uses the direct partner's lock, including
its runtime state, level and key. All readers use that lookup: activation (hand or
script), HUD prompt, script queries, picking, package doors and quest routes. Read-only
lookup does not materialise either reference. No extra lock is saved: the partner
remains the source. Existing snapshots keep their format.

[hypothesis, #9013] NPC navigation is the exception: path planning, the check at the
door and the "closed by door" log line read each side's own lock only
(`World::own_lock`), so an actor walks out through a load door with no lock of its own
though its partner is locked. Coming in through the locked side stays closed to it, as
before (key, ownership and the configured overrides). Evidence [observed: Fallout3.esm
records, read for #9013]: `MechanistRef` is placed in Forge03, whose only way out,
`ElevatorForge03to01REF` (0x0003D811), has no XLOC; its partner `ElevatorForge01to03REF`
(0x0003D3DF) is locked, level 75, and is unlocked only by a player trigger in Forge01,
the MS02 raid stage and a later package. MS02's battle at the start of the game expects
him to walk out to Canterbury Commons. The partner rule made his battle package
unreachable, the next package disabled him and the battle repeated a line forever.
Whether the original lets actors past that way, or TTW gives the Forge03 side a lock
of its own, is observer check 9013.

[hypothesis, #2538: not tested in capture run15b_a] A key, pick or script `Unlock`
through either side unlocks that one source lock. `Lock` on the lockless side creates
its own lock, as on any door. A package's lock-doors flag locks the source lock
instead, keeping its level and key (#7050). An own lock always wins, even when unlocked or keyless;
two locks on a pair remain independent. Broken-lock and Infiltrator second-try state
also use the source reference. Only one XTEL hop is followed; an empty pair or a
missing partner gives no lock [design, #2538: bounded lookup].

[documented: GECK wiki SetOpenKey, offline snapshot 2026-10-28, revision 27705]
`SetOpenKey` sets the key used to unlock the calling reference. [hypothesis, #2538:
not tested in capture run15b_a] On a lockless load door it changes the applicable
source lock's key, preserving that lock's level and locked/unlocked state. Only
when there is no applicable lock does it create an open level-zero local lock
[hypothesis: existing fallback]. [design, #2538: `World::set_open_key` in
`crates/fnv-sim/src/world.rs`] Each successful key write advances `lock_serial`
so NPC navigation refreshes its door keys; no partner lock is copied locally.

[design: synthetic tests, #2538] `load_door_lock` tests in fnv-sim, fnv-game,
fnv-ai and nvf-play cover refusal without movement, key/pick/script unlock, source
identity, script key replacement without changing access or level, own-lock
precedence, save restoration, prompts and navigation (fnv-ai's
`a_load_door_with_no_lock_of_its_own_lets_actors_out_past_its_partners_lock`, #9013). Smoke
`repconn-load-door-lock` exercises the reported tunnel door; it was written without
running the game.

## 6. Spatial Distance & Cell Space Boundaries (Wave 6D-10)

- `GetDistance`, `GetDistance2D`, and `GetDistance3D` all require both references to share
  the same space (same interior cell or same exterior worldspace), returning `f32::MAX`
  (`340282346638528859811704183484516925440.0`) for cross-interior and interior-vs-exterior
  pairs [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE
  57.30 (5730), 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
  read-only console probe `w6d10_02_distance_same_cell_cross_int_and_ext_sentinels`
  (`tools/capture/nvse/catalogs/wave6d10_world_weather_water_map.json`):
  `PROBE|w6d10_02_distance_same_cell_cross_int_and_ext_sentinels|same(665.1,665.1,665.1)|self(0.0,0.0,0.0)|dres(857.0,851.3,857.0)|xInt(gt=1:340282346638528859811704183484516925440.0,gt2=1:340282346638528859811704183484516925440.0,gt3=1:340282346638528859811704183484516925440.0)|xExt(gt=1:340282346638528859811704183484516925440.0,gt2=1:340282346638528859811704183484516925440.0,gt3=1:340282346638528859811704183484516925440.0)`;
  zero DLL, PDB, or third-party source consulted].

## Wave 6D-9 Live Observations (2026-11-25)

- **ActionRef, `SetLinkedReference`, `GetParentCell`/`GetInSameCell`/`IsInInterior`, and disabled actor `Activate`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probes `w6d9_31_activate_actionref_linkedref_parentcell_and_disabled`: `PROBE|w6d9_31_activate_actionref_linkedref_parentcell_and_disabled|act(0,0,hc=0)|lnk(1->0)|par=0|cell(pc=1,s1=1,s0=0,in=1)|disAct(3,1,3)` and `w6d9p2_31_disabled_actor_activate_ticks`: `PROBE|w6d9p2_31_disabled_actor_activate_ticks|dis=1->0|os(3->3->3)`]: confirms `GetActionRef`/`IsActionRef`/`HasActionRef` return `0` outside activation, `SetLinkedReference` sets and 0-arg clears `GetLinkedRef` (`lnk(1->0)`), `GetParentCell`/`GetInSameCell`/`IsInInterior` match, and once `Disable` takes effect (`dis=1` after ticks) a disabled actor cannot activate a door (`os(3->3->3)`).
