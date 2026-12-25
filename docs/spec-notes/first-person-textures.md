# First-person weapon textures

How the weapon in the first-person view gets its detailed textures. Implemented in
`engine/nvf-assets/src/texture.rs` (`first_person_texture`, and `missing_texture_twin` for
§5) and `model.rs`
(`ModelCtx::model_first_person`), used by `engine/nvforever/src/player_body.rs` for the arms
rig's weapon.

## 1. What the data holds

- The laser rifle has one model, `meshes\weapons\2handrifle\laserrifle.nif`, drawn in the
  world, in third person and in first person (WEAP model fields name it; there is no
  separate first-person mesh in `Fallout - Meshes.bsa`) [observed: `fnvtool bsa list`].
- That model names `textures\weapons\2handrifle\LaserRifle01.dds`, `LaserRifle02.dds`,
  their `_n` normal maps and `MicroFusionCell01.dds` [observed: `fnvtool nif decode`].
  `LaserRifle01.dds` is 128x128 DXT1 [observed: `fnvtool dds list`].
- Beside it lie `1stpersonlaserrifle01.dds` and `1stpersonlaserrifle02.dds` (1024x1024
  DXT5), `1stpersonlaserrifle01_n.dds` and `_02_n.dds` (512x512) [observed: `fnvtool dds
  list` of `Fallout - Textures2.bsa`].
- The archives (`Fallout - Textures.bsa`, `Fallout - Textures2.bsa`) hold 455 files whose
  name starts `1stperson`: 444 under `textures\weapons`, the rest under the DLC folders'
  `weapons`. 413 of them have a twin in the same folder without the prefix; the other 42
  (the C4 detonator, the gatling laser's focus optics glow map, …) have none and are named
  directly by first-person-only models [observed: survey of the two listings].
- No model names the `1stperson` twin of a texture it uses [observed for the laser rifle;
  hypothesis for the rest, from the 413 twins being unreachable otherwise].

## 2. What the game shows

- The owner's screenshot of the game (2026-10-20, Goodsprings, laser rifle drawn in first
  person, 1920x1080) shows the small print on the rifle's focus housing ("Focus 625 nm →
  675 nm") legible. NVForever drawing the model's own 128x128 texture shows it as a smudge
  [observed: side-by-side at the same size].

## 3. The rule NVForever follows

[hypothesis, from §1 and §2] When the player's weapon is drawn in first person, each texture
a shape of its model names (diffuse, normal map, glow map) is replaced by the file of the
same folder whose name is `1stperson` followed by the texture's file name, when that file
exists; otherwise the named texture is used. A name already starting with `1stperson` is
kept. The third-person body and the world keep the model's own textures, unless a named
file is missing (§5).

Not known: whether the game applies the rule to other first-person models (the arms, the
Pip-Boy); no `1stperson` textures exist outside the weapons folders, so it makes no
difference with the shipped data.

## 4. The texture swap names them too

- The laser rifle's first-person STAT (the one its WNAM names) carries a MODS list that puts
  `1stpersonlaserrifle01.dds` on six of its shapes and `1stpersonlaserrifle02.dds` on
  `LaserRifle:1` [observed: smoke `first-person-weapon-textures` log, 2026-10-22, the
  `texture swap:` line]. Since texture swaps were read (texture-swaps.md §4), they reach the
  first-person rifle that way, and the §3 rule runs after them and finds nothing left to
  turn (it keeps names already starting `1stperson`). So §1's last point (no model names
  the twin) holds for the NIF files only: for the laser rifle, the records name them.
- The log line `<model>: first person, N texture(s) in their 1stperson form (M by the name
  rule, …)` counts every texture the drawn shapes end up wearing in that form, whichever
  route put it there; M is the §3 rule's share.

## 5. A missing texture falls back to its `1stperson` twin

- The Old World Blues Transportalponder (WEAP `0100E1B0` in `OldWorldBlues.esm`) has the
  world model `NVDLC03\Weapons\1handpistol\NVDLC03HandTeleporter.NIF`, with no texture
  swap; it names `textures\nvdlc03\weapons\1handpistol\nvdlc03handteleporter.dds` and its
  maps [documented: the record; observed: player report R-C8U2JABJ's log, #9133].
- `OldWorldBlues - Main.bsa` holds only the `1stperson` forms of these
  (`1stpersonnvdlc03handteleporter.dds`, `_n`, `em`, `glow`, `spec`); the plain names
  ship in no archive [observed: `fnvtool bsa list`, #9133]. So the §3 rule textures it in
  first person, and before this rule the third-person and world model drew untextured.
- [hypothesis, #9133] The original shows it textured in third person. The rule NVForever
  follows: wherever a model is drawn (world, dropped, third person, first person), a
  texture whose named file exists in no archive or loose folder is read from its
  `1stperson` twin (§3's name) when that exists. A named file that exists is always used;
  when neither exists the name stays and fails to load as before. It runs when a texture
  path is resolved (`texture::resolved_path`), after the PC form of an Xbox path.
- Not known: whether the original falls back like this or reads the same texture set for
  both views by another route; other DLC weapons shipping only `1stperson` textures are
  covered by the same rule. Observer check:
  [9133-transportalponder-third-person-texture](../handoff/observer-checks/9133-transportalponder-third-person-texture.md).
