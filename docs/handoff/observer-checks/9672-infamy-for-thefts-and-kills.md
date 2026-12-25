# How much infamy does a theft or a kill give, and must someone see it?

Priority: P2
Needs: a save in Goodsprings with the reputation at 0, unattended; a fresh load for each run
Spec: #9672, [reputation.md](../../spec-notes/reputation.md) §2 and §3

NVForever adds 2 infamy for a theft, with every reputation the owner's factions name, and 30
for a kill, once for each of the victim's factions that names one (#9873), when anyone (for a
kill, anyone but the victim) detects the player at that moment, self-defence included; nothing
else gives infamy. The 30 for a kill is [observed] once
([disguises.md](../../spec-notes/disguises.md), NCR); a murder at Cottonwood Cove gave 60
([observer-checks.md](../observer-checks.md), 203). The rest is [hypothesis].

`GetReputation RepNVGoodsprings 0` (infamy) before and 5 s after each act:

1. Steal one owned item in the general store, detected by its owner (`GetDetected` 1).
2. The same undetected.
3. Two items at once, and one item of high value: is the amount per item, per act or by value?
4. (Answered 2026-12-24 with Legion victims, reputation.md §2: detected by the victim only
   gives nothing, by another member too gives the infamy.) Kill a Goodsprings settler, detected by the victim only, then by another settler too.
5. Kill one undetected (Sneak 100, one silenced shot, everybody's `GetDetected` 0).
6. Let a settler attack first (`StartCombat player`) and kill it, detected.
7. Hit one without killing it; pick an owned lock; trespass; each detected.
8. **Once per faction? Answered 2026-12-24: yes**, 30, 60 and 90 for one, two and three
   factions (reputation.md §2). It asked: two kills, each detected and from a fresh load: a victim with one
   faction that names RepNVCaesarsLegion, and one with two. NVCCAureliusREF has two
   (VCaesarsLegionFaction and VCaesarsLegionCCoveFaction) [observed: FalloutNV.esm]; the victim
   that gave 60 was NVCCLegionary4REF, whose factions are still to be read. `GetReputation RepNVCaesarsLegion 0` before and after each. Is the
   second twice the first? [hypothesis: the amount is added once for every such faction]. Name the victims and their factions.

Report the change for each. Observer check
6091-companions-scripted-fights-and-console-reputation, step 4, asks the same of hostile Powder
Gangers.
