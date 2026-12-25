# How do reload, draw and holster times follow Agility?

Priority: P1
Needs: any save, unattended; a per-frame log of GetAnimAction, or video at 60 frames a second;
first person
Spec: #9672, [combat-rules.md](../../spec-notes/combat-rules.md) §2 "Reload speed",
[player-body.md](../../design/player-body.md) (draws and holsters)

NVForever plays the player's reload, draw and holster clips at 0.5 + 0.1 × Agility of their
own speed, Agility read within 1 to 10, times the perks' Reload Speed or Equip Speed
[hypothesis: no setting of the masters names it]. NPCs use the clips' own speed [hypothesis].

With Weap10mmPistol (0x0000434F, one clip) and a weapon that loads round by round
(WeapNVHuntingShotgun), at full condition, god mode off, for each of Agility 1, 3, 5, 8 and 10
(`player.SetAV Agility <n>`), three times each:

1. Empty the weapon by a few rounds and reload. Time from the first to the last frame of the
   reload.
2. Holster, then draw. Time both.
3. At Agility 5 and 10 the same with the perk Rapid Reload, then with QuickDraw.
4. At Agility 5 raised to 8 by a chem: does the time follow the current value? And with
   `SetAV Agility 14`: is it as at 10?
5. An NPC with the 10mm Pistol, `SetAV Agility 1` and then `10`: does its reload change?

Report the seconds for each. Ours: against Agility 5, a reload, draw or holster takes 1.67
times as long at 1 and 0.67 times at 10. Say too whether draws follow the same rule as reloads
or do not change at all.
