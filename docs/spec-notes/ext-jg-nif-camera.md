# JohnnyGuitar NVSE: the NIF, particle and camera functions (2026-11-09, #1007)

21 JohnnyGuitar functions, a slice the coordinator gave this builder beside the
JohnnyGuitar batches (GetNiLODLevel, SetNiLODLevel, SetCameraShake, the viewmodel clip
distance and StopVATSCam were built already in batch 7; GetPlayerCamFOV is batch 9's, #1930). Code:
`crates/fnv-extender/src/nvse_jg_nif.rs`, the scene mirror's node info and particle edits in
`crates/fnv-game/src/nif_blocks.rs`, the camera's state in
`crates/fnv-game/src/functions/camera.rs`; the engine's side in
`engine/nvforever/src/nif_mirror.rs` (bounds, particle systems, alpha and stencil
properties), `engine/nvforever/src/particles.rs` (the live systems' values),
`engine/nvf-play/src/script_camera.rs` (the camera's overrides and place) and
`engine/nvf-play/src/combat.rs` (the hit points). Tests: `crates/fnv-game/tests/jg_nif.rs`
and the unit test of `nvse_jg_nif.rs`.

Source: the GECK wiki export [documented: the page named], in our own words. Five pages
are templates with nothing filled in (Get/SetAlphaPropertyValue,
Get/SetStencilPropertyValue, IsNiSequenceActive, UpdateScenegraph): their arguments are
the pages' and their meaning a [hypothesis]. Not probed yet: set `jgnif` of
`tools/capture/jip_probes.py` (lab `L5.ext.jgnif`), questions in §4.

## 1. Nodes and particles

| Function | NVForever |
|---|---|
| Get3DDistanceBetweenNiNodes `ref1 ref2 node1 node2` | the distance between the two nodes in the world, the references' places and the nodes above included (`nif_blocks::node_world`, as GetNifBlockTranslationAlt's world place) [documented]; returns `0.0` for self, missing node names, or null ref [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`, `w6d3_08_ni_distances_and_hit_distance_edges`: `to(h=96.5,cl=98.3,m=0.0)\|btw(self=0.0,hp=43.4,m1=0.0,m2=0.0,null=0.0)\|hit=0.0,0.0,0.0`, no DLL or source consulted] |
| Get3DDistanceToNiNode `node x y z` | from the node to the point [documented]; returns `0.0` for missing node name [observed: `w6d3_08_ni_distances_and_hit_distance_edges`: `to(h=96.5,cl=98.3,m=0.0)`] |
| Get3DDistanceFromHitToNiNode `node` | from where the last hit on the calling reference struck: the engine tells each shot's and blow's point (`Game::note_hit_point`) [documented: in OnHit or the hit's event]; returns `0.0` before any hit [observed: `w6d3_08_ni_distances_and_hit_distance_edges`: `hit=0.0,0.0,0.0`] |
| GetNiBound `[block] [pc]` | [x, y, z, radius] in the world, the root's without a block [documented]: the sphere round the boxes of the shapes under the node, the node's own place with radius 0 when it has none [hypothesis: the engine's boxes for the file's bounds]. A missing block name returns the exact 4-element zero bound `[0.0, 0.0, 0.0, 0.0]` (not the root's bound) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-24 and 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `w4c_b3_11b_jgnif_nodes_bounds` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679: `dHead=636.6,dRef=665.1\|bndRoot=4(r=72.1),bndMiss=4(r=0.0)\|grp(0,-1,-1)\|sq=0`), `w4d_35_jg_camera_overlay_nif_bound` (`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679: `head(n=4,x=2284.2,r=12.04)\|miss(n=4,0.0,0.0,0.0,r=0.00)\|camRef(preIS=FF001314,preUI=FF001318)`), `w6t2_23_jg_dds_texture_format_and_bounds` (`tools/capture/nvse/catalogs/wave6_t2_observed_matches.json`: `PROBE\|w6t2_23_jg_dds_texture_format_and_bounds\|dds(w=64,h=64,m=0,fmt=5,miss=0)\|bndMiss(sz=4,0.0,0.0,0.0,0.0)`), and `w6d3p2_11_jg_nif_bounds_and_1p_alpha` (`tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`: `p=4(70.9)\|h=4(12.1)\|miss=4\|dr=4(100.7)\|unld=4(0.0)\|al1p=0`), no DLL or source consulted; hypothesis: empty array before the engine told the tree]. On an unloaded exterior reference (`0xCDF51`), original FNV returned a 4-element zero bound (`unld=4(0.0)`) [observed: `w6d3p2_11_jg_nif_bounds_and_1p_alpha`], whereas NVForever currently returns an empty array `[]` before the engine supplies the 3D tree [design / follow-up] |
| GetNiPSysModifierValue, SetNiPSysModifierValue `block id [value] [pc]` | the particle system of that name, or emitting from a node of that name, of a placed model: its values by the page's IDs 0-19 [documented: the table], returning `0.0` for OOB id `20` and non-`NiParticleSystem` block (`NiPSysCylinderEmitter:0`); 0 order (not kept), 1 active, 16 the particles' base scale, and `GetNiPSysModifierValue` returning `0.0` on a missing block [hypothesis]; the setter changes the engine's live system while it lives and returns `0` even on success (and `0` on non-`NiParticleSystem` or missing blocks) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_set_psys_modifier_return_zero.json`, `w6d3_05_psys_modifier_and_emitter_spawn_rate`: `p(1.0,0.2,1.0,o20=0.0)\|e(0.0,0.0,0.0)\|sr(p=0.0,e=0.0)\|set(p=0:7.5,e=0:0.0)\|srSet(p=1:42.0,e=0:0.0)\|miss=0/0`, no DLL or source consulted] |
| GetParticleEmitterSpawnRate, SetParticleEmitterSpawnRate `block [value] [pc]` | the system's birth rate per second; setter returns `1` when it mutates a live particle emitter and `0` on missing/non-particle blocks [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_set_psys_modifier_return_zero.json`, `w6d3_05_psys_modifier_and_emitter_spawn_rate`: `srSet(p=1:42.0,e=0:0.0)\|miss=0/0`, no DLL or source consulted; see `GetNiPSysModifierValue` row above]; set, it replaces any keyed rate [hypothesis] |
| Get/SetAlphaPropertyValue `block item [value] [pc]` | the shape's `NiAlphaProperty` unpacked into 6 items `0..=5`: `0` blend enable (`flags & 1`), `1` src blend (`(flags >> 1) & 0xF`), `2` dst blend (`(flags >> 5) & 0xF`), `3` alpha test enable (`(flags >> 9) & 1`), `4` alpha test mode (`(flags >> 10) & 7`), `5` threshold (`u8`), with `item >= 6` or missing block/property returning `0` on both get and set, and probed writes for items `0` (`4845->1`), `1` (`64->0`), `3` (`0->0`), and `5` (`77->77`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_alpha_property_item_ids.json`: `w6d3_03_alpha_property_live_nif_items` (`get=0,6,7,0\|noProp=0,miss=0\|set1=1->0,set0=1->1\|sMiss=0,sBad=0`), `w6d3p2_03b_alpha_property_all_items` (`get=0,6,7,1,4,140,0,0,0\|s3=1->0\|s5=1->77\|s6=0->0`), `w6d3p3_03c_alpha_item6_nosorter` (`before=0\|set1=0\|after=0`), no DLL or source consulted]; writes to unprobed items `2` and `4` and unprobed overflow bitfield masking/wrapping (`& 0xFF` vs clamping on item `5`, overflow on item `3`, negative inputs) are [hypothesis] / [design]; set for the session's reads and queued via `SceneEdit::AlphaProperty` so `nvforever::nif_mirror` updates the drawn shape's private `NifMaterial::base.alpha_mode` live (`nvf_assets::nif_spawn::alpha_mode`) [design] |
| Get/SetStencilPropertyValue `block item [value] [pc]` | the shape's `NiStencilProperty` unpacked into 8 items `0..=7`: reads of `1` draw mode (`(flags >> 10) & 3`), `2` stencil ref (`u32`), `3` stencil mask (`u32`), `6` pass action (`(flags >> 7) & 7`), `7` test func (`(flags >> 12) & 0xF`), getter `item == 8` / `-1` or missing block returning `0`, and probed writes for item `1` (`7->3`, 2-bit mask), item `2` (`7->7`), item `7` (`2->2`), and missing-block setter returning `0` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_stencil_property_item_ids.json`: `w6d3_04_stencil_property_live_nif_items` (`st=0,3,0,4.29497e+09,0\|miss=0\|al=1,6\|set1=1->3,sMiss=0`), `w6d3p2_04b_stencil_property_all_items` (`get=0,3,0,4.29497e+09,0,0,3,4,0\|s2=1->7\|s7=1->2`), no DLL or source consulted]; exact bit positions of `0` enable (`flags & 1`), `4` fail action (`(flags >> 1) & 7`), and `5` z-fail action (`(flags >> 4) & 7`) (all read `0` on `BrightGlowRight:0`, never written) are [documented: nif.xml `NiStencilProperty` flags; hypothesis], and `SetStencilPropertyValue` returning `0` on `item >= 8` plus write bitmask widths for items `0`, `3`, `4`, `5`, `6`, `7` (and unprobed overflow/negative handling on item `2`) are [hypothesis] / [design]; set for the session's reads and queued via `SceneEdit::StencilProperty` so `nvforever::nif_mirror` updates the drawn shape's private `NifMaterial` `double_sided`/`cull_mode` when item `1` (`drawMode`, flags bits 10–11) changes via `nvf_assets::nif_spawn::stencil_cull` / `stencil_draw_mode_cull` (shared with load-time `NiStencilProperty` material creation so spawn and live updates produce identical face culling for draw modes `0..=3`) [documented: nif.xml `StencilDrawMode`; design: hardware stencil enable/ref/mask/action/func state is not exposed by Bevy's `StandardMaterial`, so items `0` and `2..=7` remain mirrored only] |
| SetSwitchNodeIndex `block index [pc]` | the node's child of that index shown alone, the others hidden through the NIF block flags [documented: "Sets the active index"]; an index past them hides all [hypothesis]; `GetSwitchNodeIndex` and `SetSwitchNodeIndex` return `0` on non-switch (`"Door:0"`, including indices `-1`/`99`, and `"Bip01 Head"`), missing (`"W6D3_NoSwitch"`), and 1P (`"Scene Root"`) nodes [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`, `w6d3_06_switch_node_index_get_set_edges`: `get=0,0,0,pc1p=0\|set=0,0,0,0,miss=0,pc1p=0`, no DLL or source consulted] |
| IsNiSequenceActive `sequence [block] [pc]` | 1 when the reference plays a sequence of that name: its body's clip or one a script played (by file name), or its movement group [hypothesis: the page is a template]; returns `0` when inactive or missing [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`, `w6d3_09_ni_sequence_active_and_anim_group_slots`: `sq=0,0,0,0,0,0\|p=0,-1,-1,-1,-1,-1,-1,-1\|oob=-1,-1\|d=1,-1`, no DLL or source consulted] |
| GetSequenceAnimGroup `slot` | the anim group code in that slot, 0 idle … 7 special idle [documented]: Idle (0) in slot 0 standing, `-1` in slots `1..=7` and OOB slots (`-1`, `8`), and `1` in slot `0` on seated Doc Mitchell [observed: §4; `w6d3_09_ni_sequence_active_and_anim_group_slots`: `p=0,-1,-1,-1,-1,-1,-1,-1\|oob=-1,-1\|d=1,-1`]; the body's other movement groups in slot 1 [hypothesis: the engine tells the movement group alone, and an actor it told nothing of stands]; slot 4 (weapon/hand action) reads `24` (`Equip`) when a weapon is drawn or equipping and `200` (`JamA`, offset by `DNAM/reload_animation` `0..=22` [hypothesis], with `201 = JamB` [documented: `encodings.json`]) during `AnimAction::Jam`, `25` (`Unequip`) / `223` (`Stagger`) [hypothesis], and `-1` standing holstered [observed: §4; observed 2026-11-24: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging copy, committed probe `w6t2_14_jip_on_reload_and_seq_anim_group` (`tools/capture/nvse/catalogs/wave6c_jip_on_reload_and_seq_group.json`): `PROBE\|w6t2_14_jip_on_reload_and_seq_anim_group\|fj=1,relHit=1,s0=0,s4(pre=24,t0=200,t1=200,cb=200)`; no DLL or source consulted] |
| UpdateScenegraph `type [time] [controllers] [block] [pc]` | nothing to do [decision: the engine updates every drawn node each frame]; returns `1` for types `0`, `1`, `2` on a reference and bare `UpdateScenegraph 0`, and `0` for `type == -1` on a reference [observed: §4 refresh; Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_update3d_scenegraph_returns.json`, `w6d3_07_update3d_alt_and_scenegraph_flags`: `u3d=0,1,1,1,1,dr=1,bare=1\|sg=1,1,1,0,dr=1,bare=1`, no DLL or source consulted]; generalizing to unprobed `type > 2` returning `1` and bare `UpdateScenegraph < 0` returning `0` is [hypothesis] |
| Update3DAlt `flags` | 1 model, 2 skin, 4 head, 8 face: the actor drawn again through the appearance changes (`crate::appearance`); 16 scale, 32 lights, 64 position need no request, the engine takes them each frame [documented: the flag table; decision]; returns `0` when `flags == 0` on a reference and `1` for probed non-zero `flags` (`16`, `32`, `64`, `-1` on a reference and bare `Update3DAlt 32`) [observed: §4 refresh; Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_update3d_scenegraph_returns.json`, `w6d3_07_update3d_alt_and_scenegraph_flags`: `u3d=0,1,1,1,1,dr=1,bare=1\|sg=1,1,1,0,dr=1,bare=1`, no DLL or source consulted; see `UpdateScenegraph` row above]; bare `Update3DAlt 0` returning `0` and other unprobed non-zero `flags` returning `1` are [hypothesis] |

The first-person model (pc) is not read: the mirror has the drawn model only, as for the
JIP block functions.

## 2. The camera

| Function | NVForever |
|---|---|
| GetCameraTranslation `x y z worldOrLocal` | the VM writes the three: the camera's place in the world (`0`), or its local translation (`1`): `(0, 0, 0)` in first person [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE 6.4.9 + JIP LN NVSE 57.30 + JohnnyGuitarNVSE 528, 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probe; zero writes to game install or Saves), `GSDocMitchellHouse` (`0x00103DF9`), committed probe `w6_t1_10a_jg_cam_trans` (`tools/capture/nvse/catalogs/wave6_t1_jg_camera_w2s.json`): `PROBE\|w6_t1_10a_jg_cam_trans\|N_w=(0.0,-3.7,118.0)\|N_l=(0.0,0.0,0.0)\|E_w=(-3.7,0.0,118.0)\|E_l=(0.0,0.0,0.0)`; no DLL, PDB, or third-party source consulted], and relative to the player in third person (`lz=0.0` in both first-person and third-person views, with world camera Z `dz=118.0` in 1st person and `dz=107.7` in 3rd person; `ToggleFirstPerson` transitions POV on the next frame while `DisablePlayerControls 0 0 0 1 0 0 0` restores 1st person) [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated staging copy, read-only, `w6d13_25_pov_togglefirstperson_dpc_force1st_and_camera_local_frame` (`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`): `pov(p0=1,same=1,p3=0,dpc=1)\|1p(dz=118.0,lz=0.0,fov=55.0)\|3p(dz=107.7,lz=0.0,fov=75.0)`; no DLL or source consulted; hypothesis: third-person local X/Y frame]; 0 0 0 without an engine |
| SetCameraTranslate `override x y z` | the third-person camera put at that place, or the override cleared [documented]; the place is a world position [hypothesis: Darts Minigame (Nexus mod 100118, version 3, `NVSE\user_defined_functions\Minigames\Darts\Camera.txt`) gives the same three values, `aDarts["cameraX"]` and the like, to SetTFCPosEx (line 22) and to SetCameraTranslate (lines 38 and 54), and Pool Tables Of The Mojave (Luke2172, version 4, Nexus mod 100097, `NVSE\user_defined_functions\Minigames\Pool\Camera.txt`) gives its `fBallQuatWorldX/Y/Z` to both (lines 45, 49 and 68); each then checks with JGLegacyWorldToScreen where its board or table falls on the screen (Darts lines 62 to 69, Pool lines 90 to 96). SetTFCPosEx takes a world position, so the same values given to SetCameraTranslate are read as one; a player-relative reading puts that camera beside the player. The first-person zero reads below are unaffected. The earlier reading, relative to the player, rested on GetCameraTranslation 1 being a local translation and was never observed with a non-zero override]; returns `0` on both enable and clear without perturbing 1P local translation [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`, `w6d3p2_01_camera_translate_override_and_clear`: `ret=0/0\|sameL=0.0,0.0,0.0\|t3dW=0.0,0.0,0.0\|t3L=0.0,0.0,0.0`, no DLL or source consulted]; the engine applies it after placing the camera (`nvf_play::script_camera`), not to the fly camera |
| SetCameraRotate `override axis angle [ref]` | the third-person camera's angle about 1 X (down positive, as the game's angles), 2 Y, 3 Z in degrees, or cleared; with a reference it keeps looking at it [documented]; returns `0` on valid and invalid axes and on clear [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`, `w6d3p2_02_camera_rotate_axes_and_track_clear`: `bad=0,0\|set=0,0,0\|clr=0,0,0\|loc=0.0,0.0,0.0`, no DLL or source consulted]; clearing an axis clears the tracking [hypothesis]; axis `-1` with override on takes the rotation the camera is drawn with now (the fly camera's while it flies) as a base the axis angles are added to and an unset axis holds, and with override off lets the base go; override off with an axis of 0 or past 3 clears every axis, the tracking and the base [hypothesis: the comment `; Mode -1 captured the rendered parent rotation. Zero Z rotation holds it.` at line 66 of Pool Tables Of The Mojave's `NVSE\user_defined_functions\Minigames\Pool\Camera.txt`, read 2026-12-02 from the installed mod (Pool Tables Of The Mojave by Luke2172, version 4, `https://www.nexusmods.com/newvegas/mods/100097`, installed under the folder name Pool Table Minigame; its meta.ini records no Nexus id or version, so the title, author, version and page are as the person who installed it gave them; the file carries the same date, 2026-10-26, as the rest of the mod's files), and the same call order in Darts Minigame (Nexus mod 100118, version 3, `https://www.nexusmods.com/newvegas/mods/100118`, `NVSE\user_defined_functions\Minigames\Darts\Camera.txt` lines 30 and 37) and Five Finger Fillet (Nexus mod 100243, version 2, `https://www.nexusmods.com/newvegas/mods/100243`, `NVSE\user_defined_functions\Minigames\FFF\Camera.txt` lines 76 and 83): `SetCameraRotate 1 -1 0`, two frames later `1 3 0`, and `SetCameraRotate 0 0 0` in each `Close.txt`; only the Pool Table file carries the comment. The function's own wiki page could not be read, so the meaning is inferred from those mod scripts and is not confirmed; no JohnnyGuitar source or DLL was consulted] A second capture while a base is held keeps the first [design]. |
| WorldToScreen `xOut yOut zOut x y z handleType [ref]` | the VM writes X and Y (`0..1`, left to right, top to bottom) and D3D9 NDC depth `(far / (far - near)) * (1 - near / z)` (`< 1` in front of the camera, `> 1` behind it, matching `near = 5.0`, `far = 5000.0` to 5 decimal places across `d = 50, 100, 200, 1000, -100, -200`); returns `1` when on screen, `0` otherwise; off screen, handle type `0` clamps to the square edge, `1` to the circle, `2` leaves the unclamped projection (behind-camera points negate depth magnitude so right/up remain right/up); with a reference the point is an offset from its place [documented: the table; observed: 2026-11-24, same FNV 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528 staging run, `GSDocMitchellHouse` (`0x00103DF9`), committed probes `w6_t1_10b_jg_w2s_paren` and `w6_t1_10d_jg_w2s_depth` (`tools/capture/nvse/catalogs/wave6_t1_jg_camera_w2s.json`): `PROBE\|w6_t1_10b_jg_w2s_paren\|ah0=1(0.500,0.500,0.9760)\|r0=0(1.000,0.500,0.9760)\|r1=0(1.000,0.500,0.9760)\|r2=0(1.722,0.500,0.9760)\|b0=0(0.000,0.000,1.0260)\|b2=0(0.500,0.500,1.0260)\|ref=1(0.500,0.534,0.9764)` and `PROBE\|w6_t1_10d_jg_w2s_depth\|z=(0.90090,0.95095,0.97598,0.99600,1.05105,1.02603)\|od0=0(0.781,0.000)\|od1=0(0.745,0.064)\|od2=0(1.233,-0.803)\|ba0=0(1.000,0.056)\|ba1=0(0.874,0.168)\|ba2=0(0.744,0.283)`; no DLL, PDB, or third-party source consulted; observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated staging copy, read-only, `w6d13_34_world_to_screen_ref_offset_legacy_and_scope_ui_model` (`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`): `w2s(on=0/0,diff=0.000,z=0.9)\|leg=10\|scope(1,0,0)` confirming `WorldToScreen ... 0 0 100 2 rDoc` equals world coordinates `(Doc.X, Doc.Y, Doc.Z + 100)` (`diff=0.000`); no DLL or source consulted; hypothesis: exterior cells with larger far planes use the camera's far plane] |

**Legacy WorldToScreen into variables (#5151).** `JGLegacyWorldToScreen xVar yVar zVar x y z mode`
has no wiki page. Darts Minigame 3's `Camera.txt` calls it as
`JGLegacyWorldToScreen "fDartsScreenX" "fDartsScreenY" "fDartsScreenDepth" fDartsWorldX fDartsWorldY fDartsWorldZ 2`
and reads the locals afterwards; the issue names the same shape for Pool Table and Five
Finger Fillet [observed: Darts Minigame 3, Nexus mod 100118, `Camera.txt`, read 2026-12-01].
NVForever uses WorldToScreen's projection with `mode` as its handle type, writes the three
results into those locals, and answers `1` when the point is on screen [hypothesis: the
projection, the mode mapping and the return value]. The 2026-11-25 `w6d13_34` probe
called it with values rather than names and saw `leg=10`, so the original answered `0`
there [observed:
`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`].

The engine tells the camera each frame (`CameraRequests::view`): place, heading, pitch,
roll, vertical field of view and the width over the height (GetPlayerCamFOV, JohnnyGuitar batch 9, may read it).

**Camera overlay references (`JG_CameraOverlayRef_PreIS`, `JG_CameraOverlayRef_PreUI`).**
JohnnyGuitar NVSE 5.26 introduced a 3D camera overlay system rendering overlays at
various render stages [documented: JohnnyGuitar NVSE 5.26 release notes,
`https://github.com/carxt/JohnnyGuitarNVSE/releases/tag/5.26`, "Add camera overlay
system; allows for 3D overlays at various render stages"; 5.28 release notes,
`https://github.com/carxt/JohnnyGuitarNVSE/releases/tag/5.28`, "Fix saving issues
related to overlay references" / "Don't render camera overlays during loading screen"].
Those release notes do not print the literal EditorID strings; the two EditorIDs
`JG_CameraOverlayRef_PreIS` (before image-space, selected when `bImageSpaceEffects` is
enabled) and `JG_CameraOverlayRef_PreUI` (before UI), looked up via `EditorIDToFormID`
and passed to `IsFormValid`, `ModelHasBlock`, `AttachModel`, `SetNifTrans`,
`SetMatrPropVal`, and `RemoveNifBlock`, are observed in an installed mod script
[observed: Radiation Visuals - ESPless (`https://www.nexusmods.com/newvegas/mods/84917`,
`MCM/RadiationVisuals.json` `minModVersion: 1.00`, requiring `JohnnyGuitarNVSE` 528),
`NVSE/user_defined_functions/RadiationVisuals/AttachCamera.gek`; JohnnyGuitar NVSE's
DLL/source code was not consulted]. NVForever exposes both EditorIDs as engine-owned
runtime references at `0xFE7F_0001` and `0xFE7F_0002` inside a dedicated
`[CAMERA_OVERLAY_BASE, LAMBDA_BASE)` (`0xFE7F_0000..0xFE80_0000`) window carved out
between `TEMP_REF_BASE` (`0xFE40_0000..0xFE7F_0000`, enforced in `Game::temp_ref` and
`Game::temp_item`) and `LAMBDA_BASE` (`0xFE80_0000..0xFF00_0000`), disjoint from
`CLONE_BASE` (`0xFE00_0000..0xFE20_0000`), `COMPILED_BASE` (`0xFE20_0000..0xFE40_0000`),
`FormId::FIRST_DYNAMIC` (`0xFF00_0000..`), and plugin indices `0x00..=0xFD` [design]:
`EditorIDToFormID`, `GetEditorID`, and `Host::form_sig` all let an explicit `SetEditorID`
or a loaded plugin record at the same FormID win first, falling back to `REFR` for the
built-in overlay references so `IsFormValid` and `IsReference` report `1` and
NIF/particle script calls (including `ModelHasBlock`) accept them without raising
`NoReference`. In original JohnnyGuitarNVSE 528, `EditorIDToFormID` resolves both
`JG_CameraOverlayRef_PreIS` and `JG_CameraOverlayRef_PreUI` as live runtime `0xFF`
references [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528,
2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
`w4d_35_jg_camera_overlay_nif_bound`
(`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679):
`camRef(preIS=FF001314,preUI=FF001318)`, and `w6d3_10_camera_overlay_refs_props_and_nif` (Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_johnnyguitar_observed.json`: `is=[JG_CameraOverlayRef_PreIS](v=1,r=1,t=58)|ui=[JG_CameraOverlayRef_PreUI](v=1,r=1,t=58)|bnd=4(r=0.00)|al=0,sg=1`), confirming `IsFormValid == 1`, `IsReference == 1`, `GetType == 58` (`REFR`), `GetNiBound` size `4` (`r=0.00`), `GetAlphaPropertyValue == 0`, and `UpdateScenegraph == 1`; no DLL or source consulted]; NVForever's fixed
`0xFE7F_0001`/`0xFE7F_0002` window is `[design]` and renderer-side overlay pass behavior
remains `[hypothesis]`.

**Renderer-side 3D camera overlay consumer (`engine/nvforever/src/camera_overlay.rs`).**
`camera_overlay::sync` runs in `PostUpdate` ahead of `nif_attachments::produce` and
`nif_mirror::mirror` with an O(1) vanilla empty fast-path (`SceneMirror::is_watched`):
when neither overlay reference is watched, zero overlay roots, cameras, render targets,
or UI nodes are spawned [design]. Once watched, each stage spawns a `RefVisual` holder
rotated by `world::game_to_bevy()` (so NIF `+Y` projects ahead along Bevy `-Z`, `+X`
right, `+Z` up) with a `"Scene Root"` child so `AttachModel`, `InsertNode`,
`SetNifBlockTranslation`/`Rotation`/`Scale`, `SetNifBlockFlag`, `RemoveNifBlock`,
`SetMaterialPropertyValue`, `SetAlphaPropertyValue`, `SetStencilPropertyValue`, and
attached `NiParticleSystem` overrides work through the existing attachment and mirror
pipelines [design; hypothesis: overlay camera-local axes follow game-space NIF conventions]:
- `JG_CameraOverlayRef_PreIS` spawns under the main `WorldCamera` on dedicated
  `OVERLAY_PRE_IS_LAYER` (18), rendered by the main camera before `ImageSpaceGrade` and
  excluded from sun shadows, water reflection, scope lens, and extra PiP cameras [design].
- `JG_CameraOverlayRef_PreUI` spawns under a lazily created offscreen `Camera3d` (`order: -5`,
  transparent clear, `near: 0.1`, `far: 10_000.0`, FOV/aspect synced from the main camera)
  on dedicated `OVERLAY_PRE_UI_LAYER` (19), composited full-screen via `ImageNode` at
  `GlobalZIndex(-2)` (after `ImageSpaceGrade`, strictly beneath HUD/UI tiles and loading
  screens); the offscreen camera remains inactive until geometry or particles are attached
  and resizes its target texture in-place on window resize [design].
- Both stages hide their roots (and deactivate the `PreUI` offscreen camera and composite
  node) while `Loading::active()` is true [documented: JohnnyGuitar NVSE 5.28 release
  notes, "Don't render camera overlays during loading screen"], and tear down cleanly on
  session reset [design].
- Attached NIF models with `PreparedModel::particles` spawn a per-instance
  `ModelEmitter::attached` (using the overlay holder as `space_root` and its render layer
  for camera overlays), isolated from the host reference's placed particle systems via
  `particles::instance_systems` so `Get/SetNiPSysModifierValue` and
  `Get/SetParticleEmitterSpawnRate` read and mutate only that attached instance [design].
No JohnnyGuitar NVSE or third-party mod DLL or C++ source code was consulted.

## 3. Engine follow-ups

The first-person model's nodes (pc); the other sequence slots of GetSequenceAnimGroup;
hardware stencil enable/ref/mask/action/func state for `SetStencilPropertyValue` items `0` and `2..=7` (Bevy
`StandardMaterial` exposes face culling only); original-game probe verification of exact
camera-overlay near-plane / depth-clear behavior under JohnnyGuitar NVSE 5.28.

## 4. Probe answers (set jgnif, run 2026-11-09)

On the player at Doc Mitchell's, in the original game with the extenders [observed], and
what NVForever does with each:

| Probe | Original | NVForever |
|---|---|---|
| `between`: head to pelvis above 0, a node to itself | `1 0` | the engine's node places; the records-only lab candidate has no 3D and gives `0 0` |
| `tonode`: the head 80-160 from the player's place, a missing block | `1 0` | as `between` |
| `fromhit`: no hit yet | `0` | `0` |
| `bound`: the root's size and radius above 0, a missing block's size | `4 1 4` | a missing block gives a 4-element zero-radius bound `[0, 0, 0, 0]` (`w4c_b3_11b_jgnif_nodes_bounds`: `bndRoot=4(r=72.1),bndMiss=4(r=0.0)`); in the records-only candidate empty |
| `missing`: a missing block's particle and property values | `0 0 0 0` | `0 0 0 0` |
| `camera`: the camera within 200 of the player, the local place's height above 50 | `1 0` | the engine's camera; the candidate has none |
| `screen`: WorldToScreen into variables | did not compile | not asked any more |
| `sequences`: slot 0, slot 4, `mtidle` standing | `0 -1 0` | Idle (0) in slot 0 of an actor standing or told nothing of, as here |
| `refresh`: UpdateScenegraph 0, Update3DAlt 32 | `1 1` | both 1, as here |

The local camera height not above 50 leaves the local frame open: the place may be the
camera's against the player's eyes, not the feet [hypothesis].
