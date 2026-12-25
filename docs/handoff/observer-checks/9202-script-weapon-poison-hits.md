# How many hits does a poison put on with ApplyWeaponPoison last, and does an NPC's hit give it?

Priority: P3
Needs: a save with xNVSE and JohnnyGuitar NVSE, the console; a person at the keyboard
Spec: #9202, [ext-jg10.md](../../spec-notes/ext-jg10.md) §1 (ApplyWeaponPoison)

JohnnyGuitar's ApplyWeaponPoison puts a poison on an actor's equipped weapon
[documented: GECK wiki]; no page says whether that actor's hits then give it, or for how
many hits. Ours: any actor's landed hit with that weapon gives the poison, for 5 hits (the
count NVForever uses for the player's own poisons, observer check 189), then it comes off
and GetEquippedWeaponPoison answers none; clearing it (no argument) stops it at once
(`fnv_game::weapon_poison`, `Game::take_hit_poison`) [hypothesis].

In the original: give an NPC a knife it holds (`AddItem`, `EquipItem`), then
`<npc>.ApplyWeaponPoison BleakVenom` and make it hostile to a second NPC or to the player
(god mode on). Count the landed hits whose poison effect shows on the struck actor
(Health, or the Pip-Boy's Effects when it hits the player), and read
`<npc>.GetEquippedWeaponPoison` after each hit.

Report the number of poisoned hits, the hit after which GetEquippedWeaponPoison reads 0
(or that it never does), and whether the same holds for the player's weapon poisoned by
the console.
