# When does Victor come to the player's fight near Goodsprings, and what does he do there?

Priority: P3
Needs: a save before Victor has talked to the player outside Goodsprings (any early save
with `VES01VictorGSMyBodyguard` running and its `nVictorTalk` 0: `GetQuestRunning
VES01VictorGSMyBodyguard`, `GetQuestVariable VES01VictorGSMyBodyguard nVictorTalk`);
unattended for steps 1-3 (console and JIP LN reads), a person or video for step 4.
Spec: #8456, docs/spec-notes/victor-bodyguard.md §4-§5.

The quest script (SCPT 0x00154150) moves Victor (GSVictorRef 0x001073E8) to the player
when the player is in combat and badly hurt within its range of
`VES01VictorsRescueRangeCenter`; after the fight, once the player is out of combat, it gives
him `VES01VictorGSTalkToPCPackage` [observed: the script; spec note §2]. A player's report (#8456) had him
dead in the radscorpion ground east of Goodsprings with that package.

NVForever now [observed: smoke `victor-bodyguard-summon` and a run of it without its
attacker, 2026-12-19]: with the player standing at (-51713, 7626, 8036) in WastelandNV
cell -13,1, a radscorpion notices the player from about 3,000 units (0x00157B46 after
15 s; 0x0015981C within a second in other runs) and
goes to Alert, and `player.IsInCombat` reads 1 from then on, with no blow struck
[documented: GECK wiki IsInCombat, 1 while enemies search for the player; hypothesis: that
the original's radscorpions notice as far and as soon]. So a player hurt past the script's threshold
is sent Victor at once. Victor runs in, fights what attacks the player, and when his path package
ends walks off towards Goodsprings (`VCG00VictorIdle`) while other radscorpions still come
at the player [hypothesis: the original may keep him in the fight].

In the original (travel with `cow WastelandNV -13 1`, then `player.setpos` to the place;
`tgm` on so the player lives):

1. Stand at (-51713, 7626, 8036) at full health, at noon. Sample for 60 s:
   `player.IsInCombat`, the HUD's CAUTION / DANGER word, and for 0x0015981C its distance
   to the player and `GetDetected player` (or JIP's detection level).
2. `player.DamageActorValue Health <60 % of the health>`; sample for 120 s, a few times
   a second: `player.IsInCombat`, `GSVictorRef.GetDistance player`, `GSVictorRef.GetPos`,
   `GSVictorRef.GetCurrentAIPackage` and `GetCurrentAIProcedure`, `GSVictorRef.IsInCombat`
   and `GetCombatTarget`, `GSVictorRef.GetAV Health`, `GetAV DamageThreshold`,
   `GSVictorRef.GetInFaction VESVictorMyBodyguardFaction`, and the quest's `nVictorAttack`,
   `nVictorArrived`, `nVictorTryTalk`, `nVictorTalk`. Report when (and whether) Victor is
   moved, and where to.
3. If nothing fights the player by itself, `0x00157B46.StartCombat player` (a radscorpion
   3,850 units off) and sample as in step 2 until 60 s after it dies. Report: whether
   Victor joins the fight; what package he has once `VES01VictorGSPathToPCPackage` is
   gone and the player is still in combat (walks home, stands, fights); when the talk
   package comes; whether he reaches the player and greets (INFO 0x00154065).
4. With the talk package on him and radscorpions attacking (the giants 0x00157B45 and
   0x00157B4D set on him with `StartCombat GSVictorRef`): does he fight back or keep
   running at the player, how much health each blow takes, and does he die.

Ours changes the awareness rule or his package choice in a fight if steps 1-3 differ.
