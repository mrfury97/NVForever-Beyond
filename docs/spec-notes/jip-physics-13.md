# JIP LN NVSE, batch 13: physics and movement (2026-11-09, #1006)

The collision objects' velocities, layers and surface and mass properties, contacts, the
ground under an actor, phantoms, materials, grabbing, collision on and off, the local
gravity, pushes, script-forced travel, moves to a node, the reticle and after a fade,
PlaceAtCell, rotations, turning, and the reticle's node and position, in
`crates/fnv-extender/src/nvse_jip13.rs`. Sources: the GECK wiki export, each function's page
[documented: the page named]. The probe set `jip13` (`tools/capture/jip_probes.py`, lab
`L5.ext.jip13`) asks the original what the [hypothesis] values below leave open.

39 functions; JIP 102 → 63 on main, 29 left once batch 12 (#1929) is
merged too [observed: the extender_census test, 2026-11-09].

## 0. How the physics is reached

The engine's physics answers through a view of the references the scripts asked about:
a reference's first ask watches it and finds nothing; from the next frame the engine
tells its bodies, contacts, whether the player could grab it and an actor's ground
(`nvf_play::jip_physics`) [hypothesis: as the node functions' scene mirror, a frame
late]. What the scripts change is a request the engine does the same frame
(`Game::take_phys_requests`). The bodies come from `fnv_phys::script`: each body by the
node its collision object hangs on (`CollisionObject::node`, now kept per body),
velocities, layer, friction, restitution, damping, inertia and mass.

Units: linear velocity in JIP's "0.1 Meter/sec, or 7 game units/sec", angular in "2π
rad/s", that is revolutions a second [documented: GetLinearVelocityAlt,
GetAngularVelocity]; mass in kilograms [documented: GetCollisionObjProperty].

## 1. Velocities, layers, properties

| Function | NVForever |
|---|---|
| GetAngularVelocity, SetAngularVelocity `node axis [v]` | the node's moving body, world axes [hypothesis: the page names no axes for these] |
| GetAngularVelocityAlt, SetAngularVelocityEx `node x y z [global]` | local axes unless the flag [documented]; returns 0 and leaves the output variables unchanged without a moving body or on a missing node [documented; observed: 2026-11-24, FNV 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, `GSDocMitchellHouse` (`0x00103DF9`), `DocMitchellRef` (`0x00104C0F`), committed probe `w6_t1_05_velocities_jip` (`tools/capture/nvse/catalogs/wave6_t1_jip_velocities.json`): `ang=0(111.0,222.0,333.0)\|angM=0(111,222,333)`] |
| GetLinearVelocityAlt, SetLinearVelocity `node x y z [local]` | world axes unless the flag; returns 0 and leaves output variables unchanged without a moving body or on a missing node [documented; observed: same `w6_t1_05_velocities_jip` probe: `lin=0(111.0,222.0,333.0)\|linM=0(111,222,333)`] |
| GetObjectVelocity `[axis]` | game units a second on the axis, or the speed (the page's "product" read as the vector's length [hypothesis]); a moving body's, else the velocity GetActorVelocity reads (`Game::actor_velocity`: a character's own physics velocity, else the movement followed from the first call) [design] |
| SetActorVelocity `axis v` | sets the actor's velocity on the axis, and "The change applies only to the current frame" [documented: GECK wiki SetActorVelocity]. NVForever: a per-axis override of the character's velocity for its next physics step (the next frame with at least one step), then gone: X and Y replace the step's own velocity on that axis rather than adding to the movement keys, Z sets the vertical speed (upward lifts the character off the ground; for a swimmer it replaces the stroke's vertical speed for that frame, what the original does in water not being established) [design]; not the console's SetVel push (#8370). Values that are not finite are refused, the rest clamped to ±5000 units a second (`fnv_phys::MAX_CHAR_SPEED`) [design]. Asked for the player in a frame that is not `Playing` (a menu, a conversation, a loading screen), or for an actor while the world stands, it is dropped with one log line per reference and menu; pending overrides are also dropped on frames that do not step (a menu, waiting for the cell underfoot), so none fires when the menu closes or the cell arrives [design]. While VATS holds the player where they stand (docs/design/vats-mode.md §11.9), X and Y on the player are dropped and Z applies [design]. A reference with no character: its moving bodies take the speed on the axis [design] |
| GetRigidBodyMass | 0 for an actor [documented]; the heaviest moving (dynamic) body's mass up to 100, and 0 for static (non-dynamic) bodies or references without collision [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `w4c_b4_06_jip13_physics_queries` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679): `velP=0.00\|mass(P=0.0,D=0.0,Dr=0.0,Dyn=0.00)\|gmat(P=5,Dr=-1)\|grab(P=0,D=0,Dr=0,Dyn=0)` — static door `0x103E61` returned `0.0`; no DLL or source consulted] |
| Get/SetCollisionObjLayerType `node [layer]` | the body's layer, 1-42, "*" every body [documented]; a set layer changes what queries and layer filters see [hypothesis: the solver's contacts stay] |
| Get/SetCollisionObjProperty `node id [v]` | 0 friction, 1 restitution, 2 linear and 3 angular damping, 4-6 inertia, 7 mass [documented]; the inertia is read but not set [decision: rapier derives it from the shapes and the mass] |

## 2. Contacts, ground, materials

| Function | NVForever |
|---|---|
| GetContactRefs, GetHasContact `ref/list`, GetHasContactBase `base/list`, GetHasContactType `type` | the references the reference's colliders touch (contact distance 0.5 or less) [documented]; type codes GetType's [documented: Form Type IDs] |
| GetHasPhantom | 0 [observed: Doc Mitchell, against the page's "always return 1 when called on an actor"; in isolated clean-room staging Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only probe `w6d2p4_48_jip13_physics_layers_props_and_moves` (`tools/capture/nvse/catalogs/wave6d2_jip_lutana_observed.json`): `PROBE\|w6d2p4_48_jip13_physics_layers_props_and_moves\|ov=0.00\|col=0/0.0\|ph=1,1\|ufZ=0\|rcm=0\|pac=1,mtnBad=0\|ch=0` returned `1` for `Player` and `DocMitchellRef`; zero DLL, PDB, or third-party source consulted; decision for objects: NVForever keeps no phantom shapes but water's] |
| GetGroundMaterial | -1 for a non-actor or in the air [documented]; else a ray 24 units down from the feet: its material in the page's table, 0 stone to 9 hollow metal, by the impact material the collision code stands for (`fnv_combat::fx::impact_material`) [hypothesis]; the terrain dirt [design] |
| GetObjectUnderFeet | what that ray meets, none for the terrain [documented] |
| GetRayCastMaterial `[flag] [node]` | a ray from the reference (64 above an actor's feet) along its facing; -1 for no hit [documented]; the flag and node are not used [decision: NVForever's casts meet everything but the player] |
| IsGrabbable | a moving body of 100 kg or less, not an actor [hypothesis: the grab's walking limit, `nvf_play::grab`] |
| ToggleObjectCollision `on` | every collider of the reference off or back on [documented] |
| SetLocalGravityVector `x y z` | the moving bodies' gravity, game units a second squared [documented]; for the exteriors, or for the interior the player is in until the player leaves it [documented: "reset once the cell is reloaded"]; the characters keep their own fall [decision] |

## 3. Pushes and travel

| Function | NVForever |
|---|---|
| PushActorAwayAlt `force [x y z]` | knocked down and thrown away from (negative: toward) the actor's place moved by the offsets [documented]; not the dead [documented]; PushActorAway's speed for the force, 30 units a second per point [hypothesis] |
| PushActorNoRagdoll `force angle [ref]` | shoved along the Z angle, or away from the reference, without a fall [documented]; the same speed, slowing to rest over SetVel's 0.5 s [hypothesis] |
| TravelToRef `ref [flags]` | a Travel package to near the reference, made for the script and run as its script package [documented: "as in a Travel AI package"]; 1 run, 2 sneak [documented] |
| MoveAwayFrom `ref distance [flags]` | the same to an XMarker made the distance away, straight away from the reference [hypothesis: the page says "a valid position within the specified distance"] |

## 4. Moves and rotations

| Function | NVForever |
|---|---|
| MoveToNode `ref node [x y z]` | to the node's place in the target's 3D plus the offsets [documented]; 0 while the target's tree is not known yet (its first ask) [hypothesis]; the place is where the engine draws the node: the target turned by `Rx(-x)·Ry(-y)·Rz(-z)` of its angles ([world.md](world.md) §4 [observed]), as for every node function (#9109) |
| MoveToReticle `[range] [x y z]` | to the reticle's point within the range, `10,000` by default, plus the offsets [documented: [GECK wiki MoveToReticle, rev. 31518](https://geckwiki.com/index.php?title=MoveToReticle&oldid=31518)]; the omitted-range probe hit the wall ahead and returned `1`; an explicit range of `0` places the reference at the camera/reticle ray origin plus offsets and returns `1` (does not default to `10,000`); a negative finite range (`-100`) raycasts backward along `-dir` up to `|range|` units and places at the hit point plus offsets, returning `1` [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30` (`5730`), `2026-12-08`, `GSDocMitchellHouse`, pure stock `FalloutNV.esm` only, isolated clean-room staging copy, aiming `-X` with `player_pos=(2351.982, 1603.601, 7360.351)` and camera origin `(2355.723, 1603.601, 7478.351)`, committed probe `w4_p6852_move_to_reticle` in `tools/capture/nvse/catalogs/wave4_move_to_reticle.json`: `omitted_ret=1 pos=924.167908,1603.602417,7478.351074`, `zero_ret=1 pos=2355.722900,1603.601074,7478.351074`, `zero_off50_ret=1 pos=2405.722900,1603.601074,7478.351074`, `neg100_ret=1 pos=2424.500244,1603.600952,7478.351074`; no DLL, PDB, or third-party source consulted]; `0` when a positive or negative range hits nothing within `|range|` [hypothesis], and `0` for non-finite `NaN`/infinite range [design] |
| MoveToFadeDelay `marker seconds` | MoveToMarkerWithFade after the delay [documented] |
| PlaceAtCell `base count cellOrWorld x y z` | `count` references at the position: a worldspace's cell at that grid square, or the cell given [documented]; the last made |
| RotateAroundPoint `x y z ax ay az` | the place and angles both turned about the point by the angles [documented]; the angles taken as the references keep theirs, so a positive Z turns both clockwise from above ((100, 0) by 90 about the origin goes to (0, -100)) and the reference keeps its side to the point [hypothesis: the wiki names no sense; probe `w4c_b4_07_jip13_move_rotate` (`tools/capture/nvse/catalogs/wave4c_extenders.json`) asks it, and no answer is recorded] |
| SetAngleEx `x y z [method]` | 0 global angles, 1 local, 2 turn by local, 3 by global, 4 face the point given [documented]; 2 turns about the axes the reference is drawn with, 3 about the world's, the angles taken as the references keep theirs [hypothesis]; whether 1 has the sign GetAngleEx's local angles have (`jip-angles-ex.md` §2) is open |
| FaceObject `ref`, Turn `degrees` | the actor turns on the spot to face the object or by the degrees, right positive, playing its turn clip [documented] (`nvforever::locomotion::script_turns`) |
| SynchronizePosition `[ref] [rot] [z] [node]` | the reference kept frame after frame at the target's node (its root without one), its angles too (those that draw it as the node is drawn), raised by the offset; without a target it is let go [hypothesis: the page says only "moves the calling reference to a specified node"] |

## 5. The reticle

| Function | NVForever |
|---|---|
| GetReticleNode `[range]` | the node of the collision object the crosshair's ray meets within the range [documented]; empty for none |
| GetReticlePosAlt `x y z` | 1 and the point, else 0 [documented] |

The output-variable getters have no probe rows: the original's runtime compiler refused
GetLinearVelocityAlt and GetReticlePosAlt both in a `let` and as statements [observed: the
jip13 runs, 2026-11-09], as with SUP's output-variable getters [hypothesis: the same cause];
GetAngularVelocityAlt is left out with them [hypothesis: it is refused the same
way].
Five rows answer from the engine only (ground.player, underfeet, raycast, reticlenode,
contacts), so the lab's candidate, which runs no engine, differs there [observed: 12 of 17
rows match at 4f1fce74f].

## 6. Follow-ups

- FaceObject and Turn: the game's angle follows the drawn turn (the AI may face the actor
  back while it turns).
- Phantom shapes besides water, for GetHasPhantom.
- GetRayCastMaterial's collision flag and node; GetCollisionObjProperty's inertia setter.
- A layer change's effect on the solver's contacts.
