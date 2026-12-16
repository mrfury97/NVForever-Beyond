# Is Trudy in the Prospector Saloon before Sunny Smiles's tutorial ends, and where is she at night?

Priority: P2
Needs: a new game (or a save just after leaving Doc Mitchell's house); a person at the keyboard; the console.
Spec: #7257; `docs/spec-notes/dialogue.md` §5.1 (Joe Cobb and Trudy).

What NVForever does [observed: FalloutNV.esm, `fnvtool esm decode`, `fnvtool script decompile`,
`fnvtool dialogue lines`, `fnvtool ai day`/`ai show`]:

- `TrudyRef` (0x00104C6D), `GSJoeCobbRef` (0x00104C68) and Joe Cobb's trigger
  `GSJoeCobbTriggerRef` (0x0010521E) are placed Initially Disabled (record flags 0x0C00).
- Only two things enable them. (1) The end script of Sunny's line 0x0015F8B6
  (VCG02LastObjective, "do me a favor. Trudy …"), which every way out of Back in the Saddle
  and By a Campfire on the Trail reaches through follow-ups: the player declining the geckos
  (0x0010A1E2), the wells (0x0010A1E3) or the campfire (0x0015D980), all to 0x0015D97C, then
  0x0015F8B6; the campfire finished (0x0015D9BE). (2) Three trigger scripts
  (GSSaloonExitTriggerScript, GSSaloonTriggerScript, SunnySmilesTriggerSCRIPT) when the player
  walks in after `VFreeformGoodsprings.bAllowEnableTrudy` is 1, which only Sunny's OnDeath
  (GSSunnySmilesScript) sets.
- So a player who never talks to Sunny, or who takes the campfire part and never brings her
  the Xander root and broc flower, finds no Trudy and no Joe Cobb, and Ghost Town Gunfight
  (started by Trudy's line 0x00104C54, VMS16 5) never starts.
- Once `VFreeformGoodsprings.TrudyToBar` is 1 (her lines or Joe Cobb's package 0x0010663E)
  she keeps the bar from 8 to 20 and is in GSHouseInterior01 from 20 to 8 (evening sandbox,
  sleep); before it she has no valid package and stays where she is placed, behind the bar.

In the original:

1. Leave Doc Mitchell's house and go straight into the Prospector Saloon without talking to
   Sunny (walk around her if she greets you, or leave her conversation). Is Trudy there?
   `prid 104C6D`, then `GetDisabled`. Same for Joe Cobb (`prid 104C68`).
2. Talk to Sunny, take the shooting lesson, then say yes to the campfire and do not bring the
   ingredients. Back at the saloon: is Trudy there (`GetDisabled`)?
3. Decline Sunny at the first choice after the bottles (response 0x0010A1E2). Does she go on to the
   "do me a favor. Trudy …" line, and is Trudy enabled in the saloon straight after?
4. With Trudy enabled, enter the saloon at 23:00 (`set GameHour to 23`, then wait an hour).
   Where is she (`prid 104C6D`, `GetPos x`/`y`, the cell she is in)?
