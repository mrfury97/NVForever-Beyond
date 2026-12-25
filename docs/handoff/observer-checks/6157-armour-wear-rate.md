# How much condition does the player's armour lose to a hit, and from which damage?

Priority: P3 (steps 1-5 answered; the frag mine and armour with DR are open)
Needs: any save outside a fight, with the player wearing body armour and a helmet; a
person at the keyboard; the console. No add-on (JIP LN must not set
SetDamageToArmorMaxPercent: check `GetDamageToArmorMaxPercent` reads 1 if JIP is loaded).
Spec: #6157; `docs/spec-notes/combat-rules.md` §17 (Armour wear).

What NVForever did when this check was written (`fnv_combat::condition::armor_wear`;
since 2026-12-13 it follows the answer below):

- A hit that deals damage takes `fDamageToArmorPercentage` (0.35 in FalloutNV.esm
  [observed: `fnvtool esm decode`]) of its damage **before armour** (with the critical
  bonus and ammunition effects, without the body part multiplier) off the armour it lands
  on, as health points; the player's armour only [hypothesis: the setting's role, from its
  name]. What the armour's DT and DR stopped plays no part. A 30-damage hit takes 10.5
  points; a settler's outfit (health 100) is gone after about ten of them. Players report
  armour worn to nothing in one fight (#6157).
- Each piece loses at most JIP's SetDamageToArmorMaxPercent share of its base health to
  one hit, 1 (no cap) until a script sets it [documented: GECK wiki
  SetDamageToArmorMaxPercent; observed: jip-records-7.md §5]. Whether the unmodded engine
  has a lower ceiling of its own is the question in step 4.
- Leads to test, none citable as fact [hypothesis: third-party claims, unverified; found
  2026-12-12]: a Nexus mod page (nexusmods.com/newvegas/mods/97255) says the wear is
  computed from the worn armour's DT and DR rather than from the damage alone; a Nexus
  forum thread ("Armor condition damage formula", forums.nexusmods.com topic 7104301)
  gives a piecewise rule found by testing, with less wear when the hit does not pass the
  DT; another claim is that armour wears only when the attack exceeds its DT.

In the original, with god mode off and the player healed between hits
(`player.restoreav health 1000`):

1. Put on armour that stops little (e.g. a settler's outfit, `player.additem`, equip it)
   and note `player.GetEquippedCurrentHealth 2` (upper body) and `player.GetAV
   DamageThreshold`.
2. Let one NPC with a known weapon (e.g. a 10mm Pistol, `GetWeaponDamage` on the weapon
   form) shoot the player in the torso 10 times (count hits by the Health drop). Read
   `player.GetEquippedCurrentHealth 2` after each hit, or at least before and after, and
   the Health lost to each hit.
3. Repeat 2 with the same NPC and weapon but in armour whose DT stops most of each hit
   (e.g. combat armour or T-45d power armour).
4. One very large hit on the body: health topped up, the armour at full condition, a
   frag mine or `player.PlaceAtMe` of a large explosion beside the player. Read upper
   body and head condition before and after, to see whether one hit can take more than a
   fixed share of base health.
5. A hit on the head only (a helmet and body armour worn, an NPC with a scoped rifle or a
   VATS head shot from a companion): did only the head piece's condition
   (`GetEquippedCurrentHealth 0` or the helmet's slot) drop?
6. Report, for each hit: weapon damage, Health lost, condition before and after, the
   armour's DT and DR. That says whether the loss follows the damage before or after
   armour, what share of it, and whether a default ceiling shows.

## Answered for steps 1-5 (2026-12-13, batch o41, #7739, campaign o41_armor_wear)

[observed: save `nvfairport`, xNVSE 6.4.0 + JIP LN; an NCR trooper with a 10mm Pistol
shooting the mortal player on the airport runway, Health, `GetEquippedCurrentHealth` of
the body (slot 2) and the helmet (slot 10, a Combat Helmet) and `GetAV DamageThreshold`
read every game loop; per-hit table on #7731]

- Each hit takes `fDamageToArmorPercentage` (0.35) × min(D, DT) off the piece it lands on,
  where D is the hit's damage after DT and DR and before the body part multiplier, and DT
  is the player's total DT (every worn piece). A 10mm hit (16.06 before armour) took 1.75
  off a settler's outfit (total DT 5) in 51 hits out of 51, and 1.12 off combat armour
  (total DT 18, D 3.21) in 46. Larger hits on combat armour (5 criticals, one C4 blast)
  took 6.30 = 0.35 × 18.
- Step 5: only the piece hit wears. Head hits took the helmet's condition, the same
  amount as body hits, although their Health damage was doubled, so the head multiplier
  is not in D.
- No ceiling as a share of base health shows; the ceiling is 0.35 × the total DT.
  JIP's `GetDamageToArmorMaxPercent` did not compile in this game, so its value was not
  read; nothing in the run sets it.
- Ours, against this: 0.35 × the damage before armour (16.06 gives 5.62 a hit), 3 times
  the original's wear in the settler's outfit and 5 times in combat armour. The rule is
  built into `condition::armor_wear` since 2026-12-13 (#6157).

Still open: a frag mine's blast took 0.37 off the body (0.35 × 1.06), which the rule
does not explain; and no armour with DR was tried.

## Rerun of the open part (batch o44, 2026-12-13, #7739; figures on #7947)

- Armour with DR (total DT 5, `player.ModAV DamageResist 40`): plain 10mm hits of 6.64
  Health took 1.50 off the body armour (29 of 29) and the helmet alike; a hit of 19.84
  took 2.116. Neither 0.35 × min(D, DT) (1.75) nor 0.35 × D (2.32) gives it; the rule
  was not found.
- Blasts wore the body armour more than the gunshots' ceiling of 0.35 × DT (3.85 off a
  settler's outfit, 10.78 off combat armour) and the helmet not at all, by a rule the
  run does not settle.

Both cases are open and not built (ours takes 0.35 × min(D, DT) for them;
[combat-rules.md](../../spec-notes/combat-rules.md) §17 has the whole table). A new
check that answers them closes this one.
