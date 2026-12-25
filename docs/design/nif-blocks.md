# JIP's NIF block functions in NVForever (N6)

JIP's functions that read and change a reference's model nodes by name (GetChildBlocks,
GetNifBlockTranslation/Rotation/Scale/Flag and their setters, RenameNifBlock,
RemoveNifBlock, InsertNode, AttachModel, ModelHasBlock). Facts are from their pages
`[documented]` and the peer's nif-blocks set in the original game `[observed]`. Nodes
are known by name only; no memory layout of the original is used (extender-compat.md
§5.8).

## The split

- **Game side (`fnv_game::nif_blocks`):** a mirror of the node tree of every reference
  a script asked about (`SceneMirror`), filled by the engine each frame, and the scripts'
  changes queued for the engine. A change shows in the mirror at once [observed: a set
  reads back in the same frame]. Until the engine has told a tree, the getters give
  ar_Null or 0, as the original does before a placed actor's 3D exists [observed: 5
  frames after PlaceAtMe].
- **Engine side (`nvforever` nif_mirror.rs):** a reference's root is its actor rig (the
  player's: the third-person body), else the topmost entity drawing it. An actor's tree
  starts at its skeleton's root node, `Scene Root` [observed: GetNifBlockParentNodes of
  `Bip01 Head` ends there, #2132]; actors' skeleton node names come from the rig (their
  entities carry no `Name`), their parts' shapes are named as their models spell them.
  When the load order's scripts use these functions, the player's tree and those of
  references scripts created (actors placed with PlaceAtMe, dropped items) are told every
  frame from the game's first frame, watched or not and before any script has called
  one, so a first read finds them [observed: the original reads the player's tree, Doc's
  copy and a pistol placed six frames before at once]. Whether they do is decided from
  the load order when the game is made (`GameData::scripts_use_nif_blocks`, kept in
  `SceneMirror::tells_created_trees`): every compiled unit (object, quest and effect
  scripts, user-defined functions, result scripts, the lambdas inside them) is searched
  for a call of one of `nif_blocks::NIF_BLOCK_FUNCTIONS`, the functions here and the
  others that read or change a tree by node name (AttachLight, RemoveLight,
  SynchronizePosition, MoveToNode,
  FireWeaponEx, PlaySound3DNode, AttachFormModel and the runtime-node functions, SUP's
  NifBlockInterpolate… and vertex reads, JohnnyGuitar's NiNode distances, bounds,
  particle, alpha and stencil property and switch-node functions); a unit compiled while
  the game runs (a Script Runner file, CompileScript, the console) that calls one counts
  from then on [design: #5247]: such a unit is compiled when it first runs, so its own
  first read of a created reference in that frame still answers as if the tree were
  absent, and it is told from the frame after. A load order with none walks no created reference's tree
  [design: #5247]; the player's tree is still told from the start (`SceneMirror::watch`,
  for a new game's first question). FireWeapon, which reads its shooter's
  `ProjectileNode`, does not count [design]: shipped scripts call it [documented: 15
  scripts, the use counts in `schemas/script/functions.json`], and it asks only of its own
  shooter, read from its next shot (fighting.rs `fire_weapon`). An actor a script creates in view is drawn the frame after, its
  parts read then rather than by the read-ahead (residents.rs `at_once`, #2133). Any
  other reference is told from the frame after a script first asks about it: a first
  read of it gives ar_Null or 0 [hypothesis: the original's reads it at once]. A form
  with a JIP++ runtime node list is watched too (ext-jippp.md §1), so a load order can
  watch thousands of forms that are not drawn: for those the walk does one lookup each
  and forgets nothing it does not hold, and the log counts them in one line per frame
  that finds new ones rather than a line each [design]. A created item drawn
  as flat shapes (a weapon on the ground) has no node entities: its tree is its model
  file's (names, parents, local transforms; rotation from the stored rows taken as
  columns [observed: the pistol's ProjectileNode reads 90 0 90]), with the scripts' set
  transforms over it. Each frame the queued changes are applied; a set
  translation, rotation or scale is held over the animation, frame after frame [observed:
  set-then-read stays exact on an animated bone]; the trees of the watched references are
  told back, depth first, a repeated name shown as `name:0`, `name:1` … [observed:
  `Object`, `Object:0`].
- **ModelHasBlock:** the base form's model file is read through the host's reader
  (`fnv_game::mod_files::read_data`) and its header string table searched for the exact
  name [observed: case-sensitive].

## Conventions

- Rotation: degrees, X Y Z extrinsic (glam `EulerRot::ZYX` read backwards); the getter's
  "intrinsic" form (whichRotation 2) is not yet told apart. The angles are those of the
  transpose of the rotation the node is drawn with, for drawn nodes as for a model file's
  (`fnv_game::nif_blocks::drawn`; the engine's mirror writes and reads the inverse)
  [observed: the 10mm pistol's ProjectileNode reads 90 0 90, its file matrix's rows taken
  as columns; hypothesis: angles a script sets are drawn the same way, as B42 True
  Leaning's lean steps right while turning its nodes -18° about Y, a roll right only so;
  [observer check 250](../handoff/observer-checks.md)]. The world places (`node_place`)
  go through the drawn rotations, the reference's own among them: `drawn` of its angles is
  `fnv_world::transform::ref_rotation` (#9109; the first version turned the reference the
  other way). Accepted by the maintainer on 2026-11-21 (#3138).
- A player rig's root (`Scene Root`) is told in the player's own frame, its position and
  angles in the simulation, from the pose the rig was given before the first-person lens
  holds it at the eye (`PlayerBody::posed_root`), so a node's world place is where it is
  drawn [observed: a first-person node's world place was the player's feet before].
- GetNifBlockTranslation / Rotation with an axis letter give that number; with a number
  or nothing, the three as an array [observed: JIP 57.3 returns an array].
- Name lookups: exact first, then without regard to case [observed: InsertNode took a
  lower-case target].

## Not built yet

What the nif-blocks set still finds different on the engine (#2132, 49 of 60 rows): the head's
FaceGen nodes are named by the original in its own way (HeadAnims:0, BSFaceGenNiNodeBiped,
FaceGenMouth …, names the data files do not hold [observed]), where NVForever gives the
head models' shape names; the player's skeleton lists 90 nodes under Bip01 against the
original's 108 (Bip01 Looking, Translate, Rotate …); GetNifBlockFlag's flag 2, and
RenameNifBlock, InsertNode and RemoveNifBlock on the head as the set chains them.
A set that sets and reads a drawn node's rotation in the original would confirm the
transpose (Conventions) beyond the two cases it rests on.

AttachModel's reference consumer is described in
[nif-attachments](../spec-notes/nif-attachments.md); its base-form-wide replay and
particle simulation remain separate. GetBlockTextureSet;
the world-space translation (`getWorld`). JIP player-model selection has a provisional
implementation with separate rig identities. Focused core controls pass; renderer,
asset and native acceptance remain incomplete:
[contract and limitations](../spec-notes/nif-player-model-selection.md).
