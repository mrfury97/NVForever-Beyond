# V.A.T.S.: how much of a hit does the player take while the attacks play, and what does a special attack cost?

Priority: P2
Needs: any outdoor save, unattended for step 1; a person at the keyboard, or scripted input,
for the rest
Spec: #9672, [vats-classic.md](../../design/vats-classic.md) §1, §7 and §9

NVForever's classic style stops the world while targets are chosen, multiplies a hit on the
player by `fVATSPlayerDamageMult` while the queued attacks play, taking 0.75 when the load
order has no such setting, and charges a melee special attack its record's AP as the whole
cost [hypothesis, all three; that the setting multiplies the damage the player takes in V.A.T.S.
is documented: GECK wiki, "VATS Settings"].

1. In the console or a probe, read this one setting: `GetNumericGameSetting
   fVATSPlayerDamageMult`.
2. An NPC with an automatic weapon fires at the player, who has no armour and much Health, at
   one distance. Log the Health lost per hit (a) with no V.A.T.S., (b) while the queued attacks
   play (queue the most the AP allow, at a target with much Health). Is (b) the setting's share
   of (a)?
3. While targets are chosen, with the same NPC firing: does the player lose any Health? Do the
   NPC, a thrown object and GetSecondsPassed or GameHour stand still for 5 s, or only slow
   down?
4. With WeapBaseballBat and then WeapNVMachete (000CE569) and Melee Weapons 100, note ActionPoints
   before and after queueing the plain attack, and before and after queueing the special attack.
   Is the special attack's cost its record's AP alone, or that added to the plain attack's?

Report the numbers of each step.
