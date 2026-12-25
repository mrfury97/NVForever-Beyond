# Which attack does a fire gecko use, by its distance from the player?

Priority: P2
Needs: a save on open ground (nvfairport), unattended, an add-on; video helps for the
attack drawn.
Spec: #9836; docs/spec-notes/combat-rules.md §10.2, docs/design/combat-ai.md §19.

**Answered** [observed: capture jobs `p53a_fire_gecko_9836`, `p53b_gecko_backing_9836`,
`p53c_lurk_centaur_9836` and `p52g_melee_only_9851`, 2026-12-24, save nvfairport, open
ground, the player not fighting back; distances centre to centre], but for a player backing
away at a walk (the walking trials moved as fast as the running ones):

- **Fire gecko, player standing** (begun at 300, 600, 1,000 and 2,000, two runs each): no
  flame at all. It runs in and strikes with its own attack from about 200 to 245 units.
  Begun at 300 or 600 it gives up the flame weapon within 1.2 s; begun at 1,000 or 2,000
  only on arrival, at 203 to 211 units.
- **Player backing away** (begun at 150 and 500, two runs each): no flame; its own attacks
  begin from up to about 490 units and land at about 180 to 255.
- **Player on a roof:** begun 672 away it tries its own attack, takes the flame weapon up
  again at 4.9 s and breathes fire from 11.6 s, at 627 and later 506 units. Begun 438 away
  it did nothing for 22 s (one run each).
- **Fire ant soldier** (begun at 600 and 150): never gives up its flame weapon; bursts from
  about 430 down to 200 units, standing still for some of them.
- **Lakelurk and centaur, player standing** (one run at each of ten distances, 300 to 2,000):
  begun at 750 or less they never fire and change to their own weapon within 1.4 s. From
  farther they fire on the way in (one to three shots, one to six), nearly all begun beyond
  about 740 units (one lakelurk shot at 573), and change 2.2 to 2.7 s after the last shot, at
  363 to 689 units; a centaur begun at 850 fired nothing. They do not change back while they
  can reach the player. On a roof 686 away both changed to their own weapon at 1.4 s, back at
  4.7 s (centaur) and 5.7 s (lakelurk), then kept firing; 449 away neither attacked in 26 s.

Five more, same set-up [observed: capture job `p53k_roboscorpions_9851`, 2026-12-24]. Shots
counted are a minimum: the last ranged attack before the change of weapon often had none
counted.

| Creature | On the way in | Changes weapon at | Strikes at |
|---|---|---|---|
| `NVDLC03CrRoboScorpionMelee01` (from 1,000 and 2,000, two runs each) | no shot; its other weapon in hand before the fight | never | 69-105 |
| `NVDLC03CrRoboScorpionSuicide01`, from 2,000 (two runs) | four shots, about one a second, without slowing down (about 250 units a second) | 139, 160 | 69-105 |
| the same, from 1,000 (two runs) | one ranged attack, begun at 713 and 739 | 196, 215 | 69-113 |
| `VCrTier3CentaurEvolvedMed`, from 1,000 (one run) | one shot, begun at 822 | 440, 2.7 s after it | 167-175 |
| `NVCrLakelurkKing`, from 1,000 (one run) | two ranged attacks, begun at 932 and 719 | 543, 2.2 s after the second | 54-115 |
| `Gojira`, from 2,000 (one run) | no flame before 319 | never | stands at 317 and only breathes fire (about 26 s) |

Both roboscorpions carry the laser stinger `NVDLC03LaserStingerSmall`, whose ammunition is
0x00020772, and neither takes its inventory from its template. The suicide one has a list of
that ammunition of its own (`AmmoSmallEnergyCell75`); the melee one has none, but both carry
the loot list `NVDLC03DeathItemRoboScorpion100`, which can give some by chance [observed:
OldWorldBlues.esm and FalloutNV.esm, `fnvtool esm decode`]. **That ammunition decides
whether they fire** [observed: capture job `p53n_stinger_ammo_9851`, 2026-12-24, fights begun at
1,500, two each]:

| Creature | Cells at the start of the fight | On the way in |
|---|---|---|
| Melee, as placed | 0 | no shot |
| Melee, as placed | 29 (from the loot list) | two shots counted, at 1,099 and 895; changed weapon at 502 |
| Melee, cells taken away | 0 (one had none, one 30) | no shot |
| Melee, 50 given (both had none) | 50 | two shots counted each, at 1,100 and 897, 1,110 and 915; changed weapon at 491, 504 |
| Suicide, cells taken away (10, 7) | 0 | no shot; changed weapon at 624, 628 |

The melee one took the stinger in hand within about a second of being given the cells, and
kept its speed of about 200 units a second while firing. The cells were not used up: the count
was the same after the fight. So a melee roboscorpion fires when the loot list happened to give
it cells; the four in the table above never fired and had their other weapon in hand from the
start, as those without cells here. Gojira's flame has a
Max Range far above the other geckos' with the same projectile [observed: the WEAP records].

**Known.** Against a player standing still, `VCrTier4FireGeckoMed` used only its own
attack: 105 hits, most from 200 to 240 units, centre to centre [observed: campaign
`creature_blows`, 2026-12-24]. How far away the fights began is not noted there.

**NVForever now.** It closes in as it breathes fire (`WeapNVFireGeckoFlame`), and uses its
own attack once the player is within the distance it strikes from; with the player a
little beyond that distance it takes up the flame again [hypothesis].

**Steps.** One fire gecko at a time, the player standing:

1. Begin the fight at 300, 600, 1,000 and 2,000 units on open ground.
2. The same with the player where it cannot get to (a roof or a rock), at 300 and 600.
3. The same with the player backing away at a walk and at a run.
4. A fire ant soldier (`VCrTier3FireAntSoldierMed`), begun at 600. Its combat style is
   Ranged Only, so NVForever's never uses its own attack.

**Report.** Each attack: the weapon in use, the distance it began from, whether a flame
was drawn; whether the creature ever stands still at a distance to breathe fire.
