# Contested rules: the original's behaviour that flipped on a hypothesis

Issue #7902 (the repo audit of 2026-12-13). Some rules for what the original game does were
changed back and forth, each time on a new reading, and the unit test that pins the rule
was rewritten with each change, so the test protected nothing. This register lists those
rules: each version, the evidence it had, what the rule rests on now, and the observer check
that would settle what is still open.

## How the register is kept

- **Markers.** The rule's code and its pinned tests carry a marker line: the word
  `contested-rule:`, the rule's id, then the rule's evidence exactly as its `Evidence:` line
  below has it. The guard `crates/fnv-game/tests/contested_rules.rs` (in fnv-game's
  `integration` test binary) fails when a marker names a rule this file does not list, when
  its evidence differs from the line here, or when it sits in a file the rule does not list
  under `Code:` or `Pinned:`.
- **Pinned tests.** Each `Pinned:` line names a test and the fingerprint of its body (FNV-1a
  of its lines, blank and comment lines left out). A change to the test's asserts changes the
  fingerprint and fails the guard, which prints the new one. **Change a pinned test only with
  newer evidence**: in the same change, add a History line here (the date, the commit or pull
  request, the capture or probe id), update `Evidence:` (and every marker with it), then put
  the new fingerprint on the `Pinned:` line. A refactor that changes no assert gets a History
  line saying so. A rule that is settled for good can leave the register (with its markers).
- **Evidence tags** as everywhere (`[observed: <capture or probe id>]`, `[documented: …]`,
  `[hypothesis: …]`). A rule whose evidence holds a `[hypothesis` names an observer check
  that would settle it (`Check:`: a file in [observer-checks/](observer-checks/) by its name,
  or `oN`, a numbered check in [observer-checks.md](observer-checks.md)), and is listed in
  [observer-checks/7902-rules-on-hypothesis.md](observer-checks/7902-rules-on-hypothesis.md).
  The guard checks both. A check that is settled and deleted fails the guard until the rule's
  evidence here is updated: that is the point.
- **Before merging** a change to a rule marked `[hypothesis]` that other systems rely on
  (quests, saves), its observer check is filed (the guard holds this for the rules below; a
  new contested rule gets an entry here first).
- The commit ids below are from `git log` on main; the dates are the commits'.

## reset-quest-external: ResetQuest on a quest, called from another script

What the quest's running state is after `ResetQuest`, by who calls it and whether the quest
is Start Game Enabled. The stages, objectives and variables going back to their start and
the kept `SetQuestDelay` are not contested ([observed: o41; w6d9_02], scripts.md §5).

- Evidence: [observed: o41, w6d9_02_quest_reset_stages_objs_delay_and_vars, w6d_reset_quest_sge_external, o36e_reset_stopped_3916] [hypothesis: a self-reset; a mod's Start Game Enabled quest (MCM)]
- Check: 3916-external-reset-quest, o66
- Code: crates/fnv-game/src/functions/quest.rs
- Pinned: crates/fnv-game/tests/synthetic.rs reset_quest_runs_start_enabled_quests_and_keeps_a_self_reset_running d77240648aaf1734

History (each version rewrote the same test):

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| before 10-31 | | the running state is left alone | [hypothesis] |
| 2026-10-31 | 51b399600 (#1232) | stopped unless the reset comes from the quest's own script or stage result; test `reset_quest_stops_the_quest_unless_its_own_script` | [observed: o41, VMQ03aTimer, a quest that is **not** Start Game Enabled, reset from a job script]; generalised to every quest [hypothesis]; the self-reset part from the Emergency Radio's script [hypothesis, o66] |
| 2026-11-24 | ad1d18df4 (#3916) | a Start Game Enabled quest always runs after it; others as before | NVForever's MCM stopped for good after one Pause → Mods visit (its OnPauseMenuClose resets MCM); nothing from the original [hypothesis] |
| 2026-11-30 | 26737901b | (spec and capture job only) | [observed: w6d_reset_quest_sge_external: running VDeadSea and VFreeformGoodsprings stay running, VMQ03aTimer stops] |
| 2026-11-30 | 2d7ea913c | a Start Game Enabled quest keeps the running state it had; test renamed `…_preserves_existing_running_state…` | the running case observed; the stopped case [hypothesis] |
| 2026-12-06 | ba08730bb (#6261) | back to: a Start Game Enabled quest runs after an external reset, stopped before or not; test renamed `reset_quest_runs_start_enabled_quests_and_keeps_a_self_reset_running` | [observed: o36e_reset_stopped_3916: StopQuest, then ResetQuest from a job script, read 1 at once and 362 loops later] |
| 2026-12-14 | #7902 | unchanged; registered and pinned | as above |

Open: does a quest's ResetQuest on **itself** stop it (o66, the Emergency Radio)? Does a
mod's Start Game Enabled quest (MCM, with the add-on installed) behave as the base game's
two (3916-external-reset-quest)?

## say-to-no-target-look: SayTo with noTargetLookFlag 1

Who turns while a `SayTo` line with its fourth argument 1 is said (dialogue-play.md §9.2).

- Evidence: [observed: o31_218_sayto_flag, o31_218b_sayto_flag] [documented: GECK wiki SayTo, the target not made to look]
- Check: 7902-say-to-listener-look
- Code: crates/fnv-game/src/functions/misc.rs
- Pinned: crates/fnv-game/tests/dialogue.rs say_to_with_no_target_look_turns_the_speaker_alone 76d3740de679a67f

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| 2026-10-11 | 5a43f7058 | the speaker turns to the target; with the flag the target is not made to look back | [owner decision 2026-10-11] for the speaker; [documented: GECK wiki SayTo] for the flag |
| 2026-11-16 | 8e8a8a508 (#2796) | with the flag **nobody** turns (`LineLook::Nobody`); test `say_to_with_no_target_look_turns_nobody` | the flag's name and Curtis's radio call in the McCarran tower, said with his back to the player [hypothesis, check 218] |
| 2026-11-25 | ff30fabdf (#3989) | with the flag the speaker turns, the target does not (`LineLook::Speaker`); test renamed `say_to_with_no_target_look_turns_the_speaker_alone` | [observed: check 218, o31_218_sayto_flag, o31_218b_sayto_flag: a standing Ringo turned his body to the player with flag 1 as with flag 0, 3 of 3 and 2 of 2 runs] |
| 2026-12-14 | #7902 | unchanged; registered and pinned | as above |

Open: what the original's **target** does (looks back without the flag, not with it?) is
the wiki's word only, and why Curtis keeps his back turned (his package or idle) is not
captured (7902-say-to-listener-look).

## generic-add-form-index: GenericAddForm's index at the list's edge

What `GenericAddForm` does with index `-2`, `len` and past the end, on an empty and a
non-empty list; with it the negative indices of GenericDeleteForm and GenericReplaceForm
(ext-console-generic.md).

- Evidence: [observed: core_13_generic_add_form_split, w4d_04_generic_form_neg_idx, w6t2p3_25_generic_form_real_flst] [hypothesis: which entry a negative GenericDeleteForm takes out]
- Check: 7902-generic-form-index-edges
- Code: crates/fnv-extender/src/nvse_lists.rs
- Pinned: crates/fnv-game/tests/synthetic.rs generic_form_lists_validate_target_type_and_past_end_index 5c7e3d51789b74cd

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| 2026-10-26 | dc19c50e2 | `-2`, and any index outside `0..=len`, appends; returns 0 | [documented: GenericAddForm "-2 will add to the end"]; the rest [hypothesis] |
| 2026-11-23 | 08822bf0b | past-end indices (`> len`) and negatives other than `-2` return -1; target types checked | [observed: core_13_generic_add_form_split] |
| 2026-11-24 | d6d76f4e1 | `-2` on an **empty** list returns -1 and adds nothing | w4d_04_generic_form_neg_idx as first written [observed]; the probe was then expanded (#3802, PR #3803) and its new output said otherwise |
| 2026-11-24 | 56eb8a5c0 | `-2` on an empty list appends and returns 0 | the expanded w4d_04_generic_form_neg_idx (#3802, PR #3803): `emp(…a=-1/0:1/…)` [observed] |
| 2026-11-24 | 272563445 | index `== len` on a non-empty list returns -1; `0` on an empty list inserts | [observed: w6t2p3_25_generic_form_real_flst: `add(0,-1,-1,n=1,past=-1)`] |
| 2026-12-14 | #7902 | unchanged; registered and pinned | as above |

Open: the two flips on 11-24 came from two versions of one probe and a third probe; the
edges were never read in one run on lists of each size. Which entry a negative GenericDeleteForm takes out
(the head is a [hypothesis]: w4d_04 counts entries, not positions). Both in
7902-generic-form-index-edges.

## is-in-chargen: JIP LN's IsInCharGen

When `IsInCharGen` reads 1 (jip-is-in-chargen.md).

- Evidence: [observed: w4c_a02_set_in_chargen_menus, w4c_a02_chargen_all_menus, w4c_a02b_set_in_chargen_xp, w4d_01_tagskills_chargen] [hypothesis: the new game's own character creation]
- Check: 7902-is-in-chargen-new-game
- Code: crates/fnv-extender/src/nvse_jip2.rs
- Pinned: crates/fnv-game/tests/nvse_stubs_batch1.rs is_in_chargen_tracks_set_in_chargen_and_chargen_menus df953f7315113489

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| 2026-11-21 | 061570480 | 1 while `SetInCharGen 1` is on or a character-creation menu is open | [documented: GECK wiki IsInCharGen, "in character generation"]; which menus [hypothesis] |
| 2026-11-21 | c6377b49e | (scope of the pull request only; the rule as above) | as above |
| 2026-11-23 | b3a476cf7 (#3711) | 1 only while the LoveTester (1074) or Traits (1084) menu is open; `SetInCharGen 1` alone gives 0 | [observed: w4c_a02_set_in_chargen_menus, w4c_a02_chargen_all_menus, w4c_a02b_set_in_chargen_xp] |
| 2026-11-24 | 544957111 | the TagSkills menu (1048) too | [observed: w4d_01_tagskills_chargen] |
| 2026-12-14 | #7902 | unchanged; registered and pinned | as above |

Open: every observation opened the menus from the console outside the new game. In the new
game's own character creation at Doc Mitchell's (the name, the face, between the menus)
the reading is not captured (7902-is-in-chargen-new-game).

## set-persistent: JIP LN's SetPersistent

What `SetPersistent 0/1` changes, on whom, and whether the change outlives a save and load
(nvse-stubs-persistent-fall-spread-unique.md §1).

- Evidence: [observed: w4d_06_player_setpersistent_0, o46e_setpersistent_7902, o46e2_setpersistent_reload_7902]
- Check: 7902-set-persistent-across-save
- Code: crates/fnv-extender/src/nvse_gaps.rs
- Pinned: crates/fnv-game/tests/nvse_stubs_batch2.rs player_set_persistent_zero_preserves_all_consumers f3f74083c254fa1d
- Pinned: crates/fnv-game/tests/nvse_stubs_batch2/setpersistent_save.rs explicit_set_and_clear_last_the_session_only 2764c45630b1bffa

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| 2026-11-21 | f19224b62 | toggles the record flag 0x400 for the session, returns 0; the player left out | [documented: GECK wiki SetPersistent]; the rest [hypothesis] |
| 2026-11-21 | 36f5a7331 | the override kept apart from other flag writes | [design] |
| 2026-11-23 | 0a49f380e | the override is saved and read back on load | the `persistence_matrix` catalog's expected tiers (`SAVED`); the catalog was later removed (tools/capture/README.md §10), so no committed observation |
| 2026-11-24 | fc269c703 | the player can be made non-persistent | [observed: w4d_06_player_setpersistent_0: `p0=1,after0=0,after1=1`] |
| 2026-11-24 | 428e43f27 | the save part reverted: session only again | the catalog behind it was gone [hypothesis] |
| 2026-12-03 | df73b5856 (#3705) | saved with the game again, as an explicit override | [design, #3705]; the original not captured |
| 2026-12-14 | #7902 | unchanged; registered and pinned | as above |
| 2026-12-20 | #9128 | session only: the save keeps no override (an older save's is read and not applied), for SetPersistent and the other writers of the bit; returns 0 | [observed: o46e_setpersistent_7902 (returns 0, the session change), o46e2_setpersistent_reload_7902 (a cold load reads a set crate 0 and a cleared Doc Mitchell 1 again)] |
| 2026-12-23 | #9648 | unchanged; the rule's code moved to `fnv-extender`, and the test makes its game with `fnv_extender::new_game` and `restore`: no assert changed | as above |

Answered 2026-12-19 [observed: o46e_setpersistent_7902, o46e2_setpersistent_reload_7902]:
the call returns 0; the change holds for the session and a cold load of the save reads the
authored values again (session only). The code and the pinned tests follow it since #9128.
Not captured, and taken to follow the same rule: the player across a save, a load in the
same process (the check's step 3) and a cell reset (step 5).

## interior-fog-power: the curve an interior's stored fog power gives

What share of the fog colour an interior draws at a distance, for the fog power its XCLL (or
lighting template) stores (world.md §6 "Fog power", "Interior fog power"). The near, far,
colour and the unset-range rule are not contested.

- Evidence: [observed: #5330, NVForever's Calvert Mansion against a tester's account of the original] [hypothesis: a straight line indoors; the power curve was fitted outdoors only]
- Check: 5330-interior-fog-power
- Code: engine/nvforever/src/fog.rs
- Pinned: engine/nvforever/src/fog.rs interior_fog_is_a_straight_line_whatever_the_stored_power bb6f5d33116f23ab

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| before 10-23 | | a straight line from near to far; the power stored only | [hypothesis] (Bevy's linear fog) |
| 2026-10-23 | `claude/dm-fog` | ((d − near) / (far − near))^power indoors and outdoors, blended in linear light indoors | the power curve fitted on Dead Money's Villa and the Mojave's frames (exteriors); indoors the saloon and Doc Mitchell's bedroom scored as before or better [observed: lab frame scenarios]; no interior with a power other than 1 compared |
| 2026-12-14 | #5330 | indoors a straight line again, whatever the stored power; outdoors unchanged | Calvert Mansion (DLC04Mansion01, 0..3,000, power 0.5) drew a third of its fog 300 units away, "unlike the original" [observed: NVForever; the original by a tester's account] |

Open: does the original's interior fog follow the stored power at all, and which way (a power
under 1 thicker near, as outdoors, or thinner)? A comparison capture of the same spot settles
it (5330-interior-fog-power).

## angles-between-points-heading: JIP LN's GetAnglesBetweenPoints signs

The signs and range of the pitch and heading `GetAnglesBetweenPoints` writes
(jip-angles-ex.md §1). Settled by a committed probe; kept here because it flipped once and
the smoke scenario `jip-raycast-points` (tools/smoke/scenarios/16230-jip-raycast-points.toml)
expects its value (`nvf between 0 -90`): a change to that expectation needs newer evidence
here as well.

- Evidence: [observed: w6_t1_01_angles_between_points]
- Check: none
- Code: crates/fnv-extender/src/nvse_jip3.rs
- Pinned: crates/fnv-extender/src/nvse_jip3.rs angles_between_points_matches_observed_jip_vectors eb49f2d4191fda4c
- Pinned: crates/fnv-game/tests/jip9.rs get_angles_between_points_and_get_angle_ex_match_observed_jip 39f4c811c1ca8036

| Date | Commit | Rule | Evidence it had |
|---|---|---|---|
| 2026-10-27 | 6a951eb61 | pitch positive down; heading clockwise from north in 0..360 (east 90) | [documented: GetAnglesBetweenPoints; hypothesis: the signs and the range] |
| 2026-11-24 | a303f13d3 | pitch positive up; heading counter-clockwise from north in (-180, 180] (east -90); smoke expectation `0 90` → `0 -90` | [observed: w6_t1_01_angles_between_points, 14 directions, committed in tools/capture/nvse/catalogs/wave6_t1_jip_angles.json] |
| 2026-12-14 | #7902 | unchanged; registered and pinned | as above |
