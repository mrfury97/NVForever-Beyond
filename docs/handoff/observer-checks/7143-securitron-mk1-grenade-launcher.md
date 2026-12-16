# When does a Securitron Mk I fire its grenade launcher?

Priority: P2
Needs: any save near open ground (the `nvfstrip` save works: Strip securitrons); tgm on; unattended; a short video or screenshots during each fight; combat log lines if the capture plugin records hits.
Spec: #7143; the answer goes into docs/design/combat-ai.md (creature weapon choice) and docs/spec-notes/creature-weapon-list.md

NVForever now: a creature with nothing in hand shoots with the first embedded gun it can use, equipped first, then in inventory order (`npc_combat::embedded_gun`); nothing there chooses by range or by combat style [observed: engine/nvforever/src/npc_combat.rs]. The Mk I securitrons carry `WeapNVSecuritronSubmachineGun` 0x0010A709 and `WeapNVSecuritronLauncher` 0x0010A70A, and their weapon list `EmbeddedWeapons` 0x0003A3F1 holds both [observed: FalloutNV.esm, `VSecuritronMk1TEMPLATE` 0x00158646 and `VStreetSecuritron` 0x00112643]. The Mk II template 0x00158647 carries the laser 0x0010A70B and shoulder missiles 0x0010BA90 and no launcher [observed]. The owner reports that in the original only upgraded (Mk II) securitrons launch explosives, and the Mk I does not use the grenade launcher [observed: owner, 2026-12-10, #7143].

In the original:

1. `player.placeatme 00158646 1` (`VSecuritronMk1TEMPLATE`), make it hostile (`prid` it, `startcombat player`), and fight it for 30 s at each of 200, 800 and 2000 units. Which weapon fires at each distance: SMG bursts, grenades or both?
2. The same with `00112643` (`VStreetSecuritron`, combat style `CSSecuritronStreet`) to see whether the combat style changes it (`CSSecuritron` is Ranged Only, `CSSecuritronStreet` has Weapon Restrictions None and range mult 0.2-1.2).
3. For comparison, `player.placeatme 00158647 1` (`VSecuritronMk2TEMPLATE`): laser and missiles, and at which distances?
4. On each one: `GetEquippedObject 5`, and `inv` (does the launcher and its ammo sit in the inventory?).

Report for each record and distance: which weapon fired, and the equipped weapon. If the Mk I never fires the launcher, say whether it has its ammo; if it fires grenades only at some distances, give the distances.

## Answer, 2026-12-11 (partial: no pictures)

[observed: observer campaign `o38_creature_weapons`, save `nvftest`, near Goodsprings where
Violet's dogs roam, the player in god mode standing still; each securitron placed with
PlaceAtMe, moved north of the player by the distance and set on the player with
StartCombat; the fight field set every game loop (60-85 a second) for 30 s, and OnHit /
OnHitWith events. "Attack start" = GetAnimAction entering 2 or 3; the weapon is
`GetEquippedObject 5` in that sample; the hits are OnHitWith on the player, matched to the
OnHit with this securitron as the attacker]

| Record | Placed at | Stood / closed to | Attack starts | Hits on the player |
| --- | --- | --- | --- | --- |
| Mk I `00158646` | 200 | 200 | 83, SMG `0010A709` | 52 SMG |
| Mk I | 800 | 729-776 | 81, SMG | 12 SMG |
| Mk I | 2,000 | 1,010-2,000 | 2 launcher `0010A70A` (at 1,094 and 1,286), 37 SMG (at 1,024) | 21 launcher, 4 SMG |
| Street `00112643` | 200 | 200 | 81, SMG | 50 SMG |
| Street | 800 | 594-782 | 48, SMG | 8 SMG |
| Street | 2,000 | 875-2,000 | 4, SMG (1,005-1,318) | none |
| Mk II `00158647` | 200 | 87-200 | 114, laser `0010A70B` | 113 laser |
| Mk II | 800 | 748-802 | 6 missiles `0010BA90` (748-782), 40 laser (802) | 20 missile, 19 laser |
| Mk II | 2,000 | 1,029-2,000 | 40 laser (1,051-1,218), 2 missiles (1,051) | 13 laser, 4 missile |

- **The Mk I template does fire its grenade launcher, from far off**: placed 2,000 units
  away it had the launcher equipped for 549 of 1,798 samples while closing in, launched at
  1,094 and 1,286 units (21 hits on the player: one grenade's blast hits more than once),
  then switched to the SMG at about 1,024 units and kept to it. From 200 and 800 units it
  used only the SMG. So the launcher is a long-range weapon to it, not never used.
- **The Strip's street securitron** (`CSSecuritronStreet`) had the launcher equipped in
  some samples at 800 and 2,000 units (439 and 379 samples) but never started an attack
  with it and no grenade hit the player: every attack was the SMG.
- The Mk II fired missiles at about 750-1,050 units and the laser at every distance.
- Not answered: `inv` (whether the ammo is in the inventory) and pictures.

So the owner's "the Mk I does not use the grenade launcher" holds for the Strip's
securitrons in these fights, and not for the Mk I template far away. NVForever's first
embedded gun, equipped first, has no range rule: the original's choice depends on the
distance (and perhaps the combat style).
