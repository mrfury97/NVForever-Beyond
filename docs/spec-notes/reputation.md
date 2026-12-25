# Reputation in play: crimes, the title box, the Pip-Boy list

The script functions (AddReputation, GetReputationThreshold, …) and their captured rules
are in scripts.md §7.6 and layer5-captures.md §9.3 a. This note is what play adds
(owner's playtest list 5, item 13).

## 1. Sources

- FalloutNV.esm: `REPU` records (name, Pip-Boy picture `ICON`, scale `DATA`), `FACT WMI1`,
  the settings `sRepTitlePosTwoNegThreeDesc`, `sRepPositiveGain` … `sRepNegativeLoss`, the
  sounds `UIRepGood`, `UIRepBad`.
- The owner's screenshots in `C:\fnv-private\Faction Reputation`: the boxes for
  Goodsprings at fame level 2 and the Powder Gangers at infamy level 3, and the Pip-Boy's
  General page in its reputation mode.

## 2. What the records and the captures say

- **`AddReputationExact` negative delta & `RemoveReputationExact` clamps** [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`, `w6d8_32_reputation_add_remove_exact_clamps_and_pct`: `PROBE|w6d8_32_reputation_add_remove_exact_clamps_and_pct|step2=2.0 negAdd=-8.0 over=30.0 pctOver=1.0 under=0.0 pctF=2.0 pctI=1.0 th=5,0,0`; no DLL, PDB, or third-party source consulted]: on `RepNVPrimm` (scale `30.0`), `AddReputationExact` with `+200.0` clamps to the scale (`30.0`) and `RemoveReputationExact 500.0` clamps to `0.0`, while `AddReputationExact` with `-10.0` from `2.0` is unclamped below zero (`-8.0`).

- [documented: xEdit wbDefinitionsFNV.pas FACT "Reputation"; observed:
  GoodspringsFaction 00104C6E has WMI1 RepNVGoodsprings 00104C22] A faction names the
  reputation its members count towards.
- [observed: layer5-captures.md §9.3 a; the settings' names, §3 "The box"] Fame and infamy
  each have four levels, at fixed fractions of the reputation's scale; together they give
  one of sixteen titles, each with a one-line description.
- [observed: `fnvtool esm inventory`] The load order holds one of the descriptions as a
  setting, `sRepTitlePosTwoNegThreeDesc` (fame level 2 with infamy level 3), in
  FalloutNV.esm; no title and no other description is a setting, in FalloutNV.esm or the
  DLC masters. The original's other words are built in, not in the data, and NVForever
  does not copy them (LEGAL.md, #2982).
- **Amounts.** Killing Kilborn beside the gate raised NCR infamy by 30 [observed:
  disguises.md]; a murder at Cottonwood Cove took Legion infamy from 0 to 60 [observed:
  observer check 203, victim NVCCLegionary4REF]. **The original adds the 30 once for each of
  the victim's factions that names the reputation** [observed: capture jobs
  `p52i3_alexus_three_9672`, `p52i5_legionary4_two_w_9672`,
  `p52i6_fortveteran_one_w_9672`, 2026-12-24, save nvfairport, Legion infamy 0 before, a
  fresh load each, one kill by `Kill player` of a victim that was not fighting, another
  Legion member seeing the player at that moment; the factions from
  FalloutNV.esm's NPC_ and FACT records, by a one-off script and `fnvtool esm decode`]:

  | Victim | Its factions that name RepNVCaesarsLegion | Infamy |
  |---|---|---|
  | FortLegionaryVeteranRangedCM (0x0012953B) | VCaesarsLegionFaction | 30 |
  | NVCCLegionary4REF (0x001364C0) | that and VCaesarsLegionCCoveFaction | 60 (two runs) |
  | NVLegionaryAlexus (0x001300EE) | that, CaesarsLegionTechMineFaction and CaesarsLegionNelsonFaction | 90 |

  It comes 2.0 s after the kill, not with it, in the first reading in which the witness
  fights; ours comes with the kill. (In the 30 run the witness was a Fort veteran
  whose OnStartCombat script moves a Legion quest on, and a later stage of another sets the
  infamy to 9999: no witness for such a check. The 30 was read before that.)
- **Who has to see a kill** [observed: the same jobs, `p52i4_raider_two_9672`,
  `p52i7_legionary4_long_9672` and `p52i8_one_seen_by_two_9672`]: the victim alone does not
  count. With `GetDetected player` 1 for the victim and nobody else near, the infamy was
  still 0 after 44 s; the same three times with a second Legion member near who did not
  detect the player at the kill, though they fought 2.4 s and saw the player 3.8 to 4.7 s later. It
  was a murder all the same (IsPCAMurderer 1). The witness was of
  the Legion each time: whether a stranger's eyes count is not checked.
- The GECK wiki's Reputation page says nothing on infamy for thefts
  or kills.
  A kill while undetected added none [observed: `w6d8p2_34` below, whose seen half was not
  detected either, so it shows no difference]. That a seen theft gives 2, that being seen
  decides for a theft too, and that kills in self-defence count is [hypothesis: observer check
  9672-infamy-for-thefts-and-kills].

## 3. What NVForever does

- **Crimes**: any kill of an actor while someone other than the victim sees the player adds
  30 infamy for each of its factions that names a reputation (WMI1), so 60 with one that
  two of them name [observed: §2; #9873]. Whoever sees it counts, of the victim's factions
  or not, save the player's teammates and those that ignore crime (`Game::crime_witnesses`)
  [hypothesis: §2, not checked]. A theft someone saw adds 2 to every reputation the owner
  counts towards, once however many of its factions name it [hypothesis: thefts were not
  measured]. Each goes up to the reputation's scale (`fnv_game::functions::crime_infamy`,
  `Note::Infamy`, one with the whole change for each reputation). Self-defence counts
  [hypothesis: observer check 9672-infamy-for-thefts-and-kills]: the
  owner's box for infamy level 3 came from killing Powder Gangers. Opening an owned lock,
  trespass and assault change no reputation.
- **Who counts towards what** [design: `functions/reputation.rs` `reputations_of`]: a
  faction that owns the goods counts towards its own reputation. A killed actor is a
  reference: the factions it is in now, run-time changes included. Goods owned by an NPC or
  creature name its base form (XOWN), which has no run-time changes: the factions of its
  record, or of its template's with Use Factions, at rank 0 or above. So a script taking a
  placed Chet out of his faction does not change what stealing Chet's goods counts
  towards. Each reputation comes with how many of the factions name it, for a kill.
- **The box** [observed: the screenshots]: when a reputation's title changes the game's
  message box opens (it stops the game as message boxes do, queued with the others),
  titled with the reputation's name; the text is the new title, then its description
  (the setting `sRepTitlePos<n>Neg<m>Desc` where the load order has it, else NVForever's
  own); a Vault Boy face 100 × 100 at the left (the message menu file's icon place); one
  button, the setting `sOk`. The title is the setting `sRepTitlePos<n>Neg<m>` where the
  load order has it (a localized master holds them), else NVForever's own word in the
  chosen language (`nvf-play` reputation.rs `TITLES`, `DESCRIPTIONS`) [design, #2982].
  The levels' words in those names are `None`, `One`, `Two`, `Three` [observed: the
  translation's `FalloutNV.esm.GMST.json` (Sources below) names all sixteen titles and
  sixteen descriptions so: 31 at FormIDs 000C05 to 000C23, and
  `sRepTitlePosTwoNegThreeDesc` at 16951C, the one FalloutNV.esm itself holds]. The face is
  `glow_message_vaultboy_very_happy` when fame's level is above infamy's and
  `glow_message_vaultboy_sad` when below [observed: fame 2 alone, infamy 3 alone];
  `glow_message_vaultboy_neutral` when equal [hypothesis]. `UIRepGood` plays when fame
  reached a new level, else `UIRepBad` [hypothesis].
- **Pip-Boy, Stats / General, reputation mode** [observed: the screenshots]: the
  reputations the player has fame or infamy with; beside the list the reputation's
  picture, its title and under it its name.
- Saves keep the titles last shown, so loading shows no box for them.
- Log: `reputation: <name> <old title> -> <new title> (fame <f>, infamy <i>)`;
  `crime: infamy with <name> <before> -> <after>`.

## 4. Not built, and open

- Disguises (faction armour resets fame and infamy to Neutral while worn), the
  NCR/Legion/Freeside resets and the reputation effects on factions' behaviour.
- The corner messages `sRepPositiveGain` … ("Fame Gained!") the game may show for a gain
  that does not change the title: not seen on a screenshot.
- Whether killing a hostile faction member counts in the original when nobody else is
  near (here the victim's own detection counts as seeing).

## Wave 6D-8 Live Observations (2026-11-25)

- **Invalid positive reputation axes (`2` / `3`)** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p3_33_reputation_axis_2_and_3`: `PROBE|w6d8p3_33_reputation_axis_2_and_3|get2=2(-99.0) pct2=2(-99.0) th3=2(-99.0) add2=1 addEx2=1 set2=1`]: writers (`AddReputation`, `AddReputationExact`, `SetReputation`) abort on out-of-range positive axis `2` (`add2=1 addEx2=1 set2=1`), while readers (`GetReputation`, `GetReputationPct`, `GetReputationThreshold`) do not abort (`get2=2 pct2=2 th3=2`).
- **Seen vs unseen kill infamy baseline** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `JohnnyGuitarNVSE 528`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p2_34_seen_vs_unseen_kill_infamy`: `PROBE|w6d8p2_34_seen_vs_unseen_kill_infamy|detU=0 dInfU=0.0 detS=0 dInfS=0.0`]: killing an actor while undetected (`detU=0`) adds `0.0` infamy (`dInfU=0.0`).

## Sources

- **The setting names' list** (the levels' words above): `Strings/FalloutNV.esm.GMST.json`
  of a Brazilian Portuguese translation in String Distributor (NVSD) string files. Its
  strings are the Brazilian community translation by TheDoctorDev and DarkVinniK9
  (Nexus Mods, Fallout: New Vegas mod 96075,
  <https://www.nexusmods.com/newvegas/mods/96075>, page dated 2026-01-29), as ported to
  NVSD in mod 100423 (<https://www.nexusmods.com/newvegas/mods/100423>), file version 5,
  downloaded 2026-12-10. Read on 2026-12-12 with Python 3's standard `json` module,
  keeping only each entry's `EDID` and `FORMID`. None of its text is used by NVForever or
  copied here (LEGAL.md).
