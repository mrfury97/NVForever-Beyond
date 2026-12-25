# Is a One111 weapon stat vector a multiplier, and does it replace the condition's own effect?

Priority: P3
Needs: any save with the 1111 NVSE plugin installed, the console or a test script; a person
at the keyboard; the Pip-Boy, a merchant, a target with no armour
Spec: #9203, [ext-one111.md](../../spec-notes/ext-one111.md) §3.1

`SetWeapAdditionalVectorValue weapon type health value` sets a value per weapon health for
damage (0), value (1), min spread (2), after-armour damage (3), DT (4), DR (5) and
projectile speed (6) [documented: GetWeapAdditionalVectorValue]. Ours: damage, value and
projectile speed read the vector at the weapon's condition as a multiplier on the
record's figure, in place of the condition's own effect (the damage's condition penalty,
the value's condition formula); the Pip-Boy's VAL, which shows the record's value without
a vector, shows the value times the vector [hypothesis: from the page's example pairs
(0.9; 1), (0.5; 0.2) for damage]. After-armour damage, DT and DR are not applied.

In the original: with a pistol of known damage and value, at about 50 % condition, run
`SetWeapAdditionalVectorValue <pistol> 0 0 2` and `... 1 0 2` (2 at every health).

Report: the Pip-Boy's DAM and VAL before and after; its price at a merchant before and
after; the Health a shot takes off an unarmoured target (JIP GetHitHealthDamage) before
and after; whether the change is ×2 of the record's figure, ×2 of the figure at its
condition, or the figure becomes 2. Then the same with type 6 (a slow projectile, a
launcher's) and with type 3, 4 or 5 against an armoured target.
