# Do sandboxing actors stay off references flagged Ignored By Sandbox (XIBS)?

Priority: P2
Needs: a save near Nipton with VNipton running; unattended (`set timescale to 600` and a
watch for a game hour) or a person at the keyboard; screenshots of where the decanus sits
Spec: #7351, [packages.md](../../spec-notes/packages.md) §7.7 (XIBS)

The GECK wiki's Reference page says the flag "appears not to work" in New Vegas
[documented: GECK wiki Reference]. Ours honours it: a sandbox never picks a flagged
reference (`PlacedRef::ignored_by_sandbox`, `Sandbox::objects`) [design: owner decision
2026-12-13 on #7461, while this check stays open].

In the original, at the Legion camp north of Nipton (exterior cell 0x000DEBBE, about
(6400, -72850, 9226)) with VNipton running: kill or disable `vNiptonSurvivorCaptive01REF`
(0x00164755) first, to free the restraint marker 0x001547C0. Then watch
`NVNiptonLegionaryDecanusREF` (0x001547C1, package DefaultSandboxCurrentLocation256) for a
game hour.

A lead: in observer check 86 ([observer-checks.md](../observer-checks.md)) the Nipton
mongrels never used the free cross 0x00139FD6, which carries XIBS, but that may be the
creatures and not the flag [observed: 2026-11-04 and 05, under 10 minutes].

Report whether he ever uses either of the captives' restraint markers, 0x001547C0 or
0x001547BF (both XIBS), while it is free, and what he uses instead. If he uses one, the
flag does nothing in the original and ours should drop it, unless the owner keeps it as a
fix.

## Answer in part, 2026-12-20 (capture job o47d_ignored_by_sandbox_7351) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, the 10 official masters, save
nvftest (VNipton running). The player was put about 1,000 units south of the camp, the
captive `vNiptonSurvivorCaptive01REF` (0x00164755) disabled, then the decanus
(0x001547C1, on `DefaultSandboxCurrentLocation256` 0x0002FA29 throughout) read every
5 seconds for 200 seconds, from 9:23 to 11:04 game time (1.7 game hours).

- He never went to either freed restraint marker: his distance to 0x001547C0 stayed 227 to
  1,031 units (227 only before the captive was gone), to 0x001547BF 550 to 1,345, and
  `GetSitting` read 0 at every reading. He moved between a few spots north and east of the
  marker (up to about 800 units away), standing.
- That fits a working flag but does not prove it: in 1.7 game hours a sandboxer may simply
  not have picked the marker. What he used instead was not identified (no furniture or
  idle marker readings were taken).

So the GECK wiki's "appears not to work" is not borne out here, and NVForever's choice
(honour it) is not contradicted. A longer watch (several game hours) or a reading of the
idle marker he uses would settle it.
