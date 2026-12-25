# In first person, does an aimed gun without "Don't Use 1st Person IS Animations" and without a sighting node come up to the eye?

Priority: P2

Needs: any save; the player's first-person view; two screenshots per weapon (at the hip and
aimed, the same spot and pitch).

Spec: #8381, `docs/spec-notes/camera.md` §4.1, `docs/spec-notes/item-fields.md`.

Ours [hypothesis]: in first person the weapon's WEAP DNAM flags 1 bit 6, "Don't Use 1st
Person IS Animations" [documented: GECK wiki Weapons], decides whether the aim clip
(`1hpaimis.kf`, `2hraimis.kf`, …) plays; the model's sighting node does not. So the Plasma
Pistol (00004343: flag off, no `##SightingNode`) raises the gun when aimed, and the Laser
Rifle (00004336) and Laser Pistol (00004335) (flag on, no node) keep the hip pose and only
zoom [observed: the owner's screenshots of the Laser Rifle, 2026-10-24]. Before #8381 the
node decided, and NVForever kept the Plasma Pistol in the hip pose; a player reported that
as a fault on the project Discord ("can not ADS only wierd zoom", no mods but textures).

In the original:

1. `player.additem 00004343 1` and some of its ammunition, equip it, first person (the
   field of view untouched). Screenshot at the hip, then holding Aim.
2. The same with the Pulse Gun (`player.additem 00090A6B 1`) and, for comparison, the Plasma
   Defender (00090727: flag off, with a sighting node) and the Laser Pistol (00004335).

Report: for each, whether the gun moves between the two screenshots (raised and centred, as
the 10mm pistol does) or stays in the hip pose with only the view zoomed. If the Plasma
Pistol stays at the hip, the flag is not what decides and #8381 is to be reverted (the node
rule of before, or another field).
