# Does SetWeaponDegradationMult win over a weapon's own Damage to Weapon Mult?

Priority: P3
Needs: ppNVSE installed; any save; the console; a weapon whose record sets the override
(the Incinerator, 0.005) and one that does not (the 10mm Pistol); ammunition with a
Weapon Condition effect (a hand load or a "+P" round)
Spec: #9157, [ext-pp.md](../../spec-notes/ext-pp.md) §2,
[combat-rules.md](../../spec-notes/combat-rules.md) §17

The GECK wiki's page says the script's multiplier "overrides the fDamageToWeaponValue
when calculating the per shot degradation", and its example's 0.5 "will degrade 0.5 per
shot" [documented]. It does not name the record's own Damage to Weapon Mult, nor the
ammunition's Weapon Condition effects. Ours: the script's value takes the place of both
the setting and the record's override, and the ammunition's effects still scale it
(`fnv_combat::condition::weapon_wear_with`) [hypothesis]. An NPC's weapon still wears
only when its record sets the override [hypothesis: the script's value changes how much,
not whether].

In the original: give the player a 10mm Pistol at full condition, run
`SetWeaponDegradationMult 0.5 WeapNV10mmPistol` (or `WeapNV10mmPistol 0.5`, as the
page's example), fire ten standard rounds and read its health (`player.GetWeaponHealthPerc`
or the Pip-Boy's CND bar; 80 − 5 = 75 health, 93.75 %, expected). The same with the
Incinerator at full condition and 0.5 (200 − 5 = 195, 97.5 %, if the script's value wins;
almost no wear if the record's does). Then the pistol again with ammunition that carries a
Weapon Condition effect, to see whether it scales the 0.5. Last, give an NPC a 10mm Pistol
after setting 0.5 and let it fire ten rounds: did its condition move?

Report the health or condition after each ten rounds.
