# How do Poison Resistance and Rad Resistance follow Endurance?

Priority: P2
Needs: any save, unattended; a minute of console reads
Spec: #9672, [actor-values.md](../../spec-notes/actor-values.md) §4

NVForever gives (Endurance − 1) × 5 Poison Resistance and (Endurance − 1) × 2 Rad Resistance
[hypothesis: the masters have no setting for either].

1. For Endurance 1 to 10 (`player.SetAV Endurance <n>`): `player.GetAV PoisonResist` and
   `player.GetAV RadResist`, with GetBaseActorValue and GetPermanentActorValue beside each. No
   armour, perk or chem that touches them.
2. Endurance 5 raised to 8 by a chem: do they follow the current value?
3. The same reads on an NPC of known Endurance and on a creature.

Report the table.
