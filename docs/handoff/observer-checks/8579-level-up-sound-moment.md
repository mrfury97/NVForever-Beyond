# When does `UILevelUpText` start: with the filled XP bar or with the LEVEL UP text?

Priority: P2
Needs: a save below the next level by a little (or `player.rewardxp` at the console), a
person at the keyboard, a video with sound (or a capture that logs the sound's start and the
HUD's frames on one clock).
Spec: #8579; docs/spec-notes/experience.md §6 (Sounds), docs/spec-notes/hud.md (XP meter).

What NVForever does now [observed: player report R-LYFN7XAV, "in original they were
appearing together"; design: #8579]: `UILevelUpText` starts on the frame the LEVEL UP word
comes up, 7.2 s after the gain that earns the level, after the meter with "+n XP" has faded;
a later gain puts the meter, the word and the sound back by as much. The level-up menu
opens 2.15 s after the sound (9.35 s after the gain, as observed in x9_level_up_long).
Before #8579 the sound played when the pointer reached the bar's end (4.0 s), while "+n XP"
was still drawn [owner, 2026-10-24].

## Steps in the original

1. With the HUD up and nothing else on screen, earn the next level with one reward
   (`player.rewardxp <n>`, then close the console at once).
2. Record until the level-up menu opens.
3. Earn a level again, then give a second reward 3 s after the first (before LEVEL UP).
4. Report, for each, from the frame the meter first shows: when the pointer reaches the
   end, when `ui_leveluptext.wav` starts to be heard, when LEVEL UP first shows, and when
   the menu opens; and whether the second reward moved LEVEL UP and the sound later.
