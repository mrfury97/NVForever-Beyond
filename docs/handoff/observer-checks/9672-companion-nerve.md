# Does the player's Charisma raise a companion's damage and armour, and by how much?

Priority: P1
Needs: `nvftest` or any save outdoors, unattended (console and observer); Boone
(CraigBooneREF) made a teammate
Spec: #9672, [combat-rules.md](../../spec-notes/combat-rules.md) §2 steps 3 and 7,
[actor-values.md](../../spec-notes/actor-values.md) §4

NVForever multiplies a teammate's damage, and its DT and DR, by 1 + 0.05 × the player's
Charisma, read within 1 to 10, after the damage perks and before the ammunition's effects
on armour [hypothesis: no setting of the masters names it]. The player's Charisma does not
change a teammate's DamageThreshold or DamageResist actor values [observed:
`w6d6p2_10_armor_rating_condition_and_nerve`], so only real hits can show it.

Companion perks and difficulty stay the same in every run. For each of Charisma 1, 5 and 10
(`player.SetAV Charisma <n>`):

1. **Damage dealt.** Boone, his weapon at full condition, shoots a spawned target with no
   armour and much Health (`SetAV Health 5000`), at least 10 hits. Log the target's Health
   before and after each hit and GetHitLocation; compare hits on the torso only and leave out
   criticals and sneak attacks.
2. **Damage taken.** One NPC with a 10mm Pistol (Weap10mmPistol 0x0000434F) shoots Boone, at
   least 10 torso hits: once with armour that has DT, once with none and `SetAV DamageResist
   40`. Log his Health the same way.
3. **Permanent or current.** Step 1 at Charisma 5 with a chem or a hat that raises it by some
   points: does the loss follow the raised value? Then `SetAV Charisma 14`: is it capped?
4. **Not a teammate.** Step 1 at Charisma 1 and 10 with an NPC that is not a teammate.

Report the mean loss per torso hit for each run. Ours gives 1.05, 1.25 and 1.5 times the plain
hit in step 1, no change in step 4.
