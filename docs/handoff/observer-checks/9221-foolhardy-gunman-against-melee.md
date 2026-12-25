# Does a gunman step back from a melee attacker, and does its Confidence or kind matter?

Priority: P2
Needs: any save outdoors on open, level ground; god mode; unattended (console reads
sampled every game loop) or a person at the keyboard; a melee weapon
Spec: #9221, [combat-ai.md](../../design/combat-ai.md) §12.6

NVForever [design, owner 2026-10-16]: a gunman whose target is within 256 units walks
backwards from it while it fires, until the target is 320 away. Since #9221 [design] a
Foolhardy one, a robot, or a creature that runs no faster than a person walks stands and
fires when its target is in melee. Whether the original steps back at all is not known
[hypothesis: a Foolhardy protectron does not].

In the original, with a melee weapon drawn, walk up to each of these until you touch it,
stay on it for 15 s, and do not strike:

1. a protectron with its lasers (`VCrTier0CrProtectron` 0x00167ED5, by `PlaceAtMe`; set
   its Aggression to 3 if it does not fight);
2. a person with a rifle, Confidence 4 (`SetAV Confidence 4`);
3. the same person, Confidence 2.

Then repeat 2 and 3 with a gun in your own hands.

Report for each: the distance and the fighter's position over time (does it move away, how
fast, facing you or turned away), the distance at which that starts and ends,
`GetCurrentAIProcedure`, and whether it goes on firing.
