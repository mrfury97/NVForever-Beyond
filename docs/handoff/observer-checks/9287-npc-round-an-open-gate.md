# How does an NPC get past the open leaf of a gate it has opened?

Priority: P3
Needs: a TTW load order for the reported gate, or any wide hinged gate an NPC's package
leads through; video; no particular save
Spec: #9287, [navmesh.md](../../design/navmesh.md) §4 "Round an open leaf"

A player reports NPCs stuck beside a gate they opened and then on its other side at once:
Michael Masters (`MichaelMastersRef` 0x0A01F981) at the gate 0x0A0560A0 (`CLFenceGate01`)
in interior 0x0A016DA1 [observed: player report R-29YR6XBF, NVForever 0.10.0]. Ours since
#9287: an actor stuck near an open leaf walks round it, over its corners and through the
middle of the opening, when its body can walk that way; otherwise it is moved on along its
path as before [design].

Watch an NPC open such a gate and go through, from each side of it. Report:

1. where it stands while the gate swings, and whether it waits for the swing to end;
2. whether the leaf stops at, pushes or passes through the NPC;
3. if the leaf comes to rest across its way: does it walk round the leaf, pass through it,
   or stand against it, and for how long;
4. whether it ever changes place at once.
