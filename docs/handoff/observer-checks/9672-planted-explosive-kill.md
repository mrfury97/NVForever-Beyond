# A kill by a planted explosive: which weapon gets the credit, and does an unseen one cost anything?

Priority: P3
Needs: a Goodsprings save; the player at Sneak 100 with Frag Grenades; part can run unattended
Spec: #9672, [pickpocket.md](../../spec-notes/pickpocket.md) §5; it goes with check 98 of
[observer-checks.md](../observer-checks.md), which asks who dies, who panics and who sees

NVForever counts the kill for the weapon the player holds at the blast, and a player hidden from
the plant to the blast makes nobody hostile and gains no infamy, but loses the karma of a murder
[hypothesis, all of it].

Plant a Frag Grenade on a settler, each run from a fresh load:

1. Stay undetected until after the blast (`GetDetected` 0 from every NPC near). Read
   `GetReputation RepNVGoodsprings 0`, `player.GetAV Karma` and IsPCAMurderer before and 5 s
   after; does anyone turn hostile?
2. Be detected by one other NPC when planting, hidden at the blast.
3. Hold a 10mm Pistol at the blast, then a melee weapon, then nothing: which weapon type's
   challenge on the Pip-Boy goes up, or is it Explosives each time?
4. Shoot the victim once first, then plant and hold a melee weapon: which one counts?

Report the numbers and the challenge that moved.
