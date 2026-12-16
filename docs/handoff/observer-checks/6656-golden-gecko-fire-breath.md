# Do golden geckos (and the South Vegas fire ant queen) ever use the fire breath they carry?

Priority: P2
Needs: any save with open ground around the player (tgm on); unattended; a short video or screenshots during each fight; the combat log lines if the capture plugin records hits.
Spec: #6656; docs/spec-notes/creature-weapon-list.md §3

NVForever now: a creature fights only with the weapons its weapon list (CREA LNAM) holds, so golden geckos, which carry the fire geckos' breath (`WeapNVFireGeckoYoungFlame` 0x0014F474 on the young one, `WeapNVFireGeckoFlame` 0x00113248 on the adult) but have no list, bite and never breathe fire; the fire ant queen, whose list `EmbeddedWeapons` lacks its `MS04FireAntQueenFlame2HL`, does not breathe fire either [hypothesis, fitted to the data: the DLCs' scripts add their creatures' weapons to `EmbeddedWeapons` one by one, spec §2]. Before #6656 golden geckos breathed fire [observed: player report R-FGQMHEH5, flamer hits by `VERT3CrescentGeckoSmallHunter01REF` near Crescent Canyon].

In the original:

1. `player.placeatme 0014F479 3` (Young Golden Gecko), let them attack for 30 s at 300-600 units and then up close. Any flame from their mouths, any burning (`FlamerFireDamage`) on the player? Then the same with `00118D61` (Golden Gecko).
2. For comparison, `player.placeatme 0014F477 2` (Young Fire Gecko): it should breathe fire.
3. `player.placeatme 0015E909 1` (the fire ant queen, `VCrTier4FireAntQueen`) at 600 units: does it breathe fire or only bite?
4. If the capture can read it: `GetEquippedObject 5` on each spawned creature (`prid` it first), and whether the breath is in its inventory (`inv`).

Report for each creature: breath seen or not, and its equipped weapon. If a golden gecko or the queen breathes fire, the rule of spec §3 is wrong for it: the list does not decide alone.
