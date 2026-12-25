# How does an actor get onto a work spot with no clip, and who chooses one?

Priority: P2
Needs: a save in Gomorrah's casino floor during bar hours (the bartenders behind the bar,
BarKeep 0x00122BC4 and 0x00122BC7), and one near a workbench, stove or terminal work spot
that a sandboxing actor (not a bartender) is near; the AI observer unattended for the
samples, a person at the keyboard with a video for the steps on and off
Spec: #5550, [furniture.md](../../spec-notes/furniture.md) §3 and §7 (Work spots),
[npc-behaviour-compare.md](../../spec-notes/npc-behaviour-compare.md) §15.8

Ours (since #5550): an actor sent to a work spot (marker ID 22) that the IDLE tree gives
no getting-on clip walks the last steps to the entry point, turns to its heading and is on
at once, in its standing pose; with only a loop (The Pitt's `DLCPittSlaveDynamicIdle`) the
loop gets it on; getting off has no clip and it is off at once at the entry point
[design]. Scripts read `GetSitting` 4 and `GetCurrentAIProcedure` 21 while it is on, 2
while it gets on [observed for the 4 and 21: §15.8; hypothesis for the 2]. Sandboxers
choose a work spot by themselves only when its base sets MNAM bit 30 ("sit", 7 of 30
bases) [hypothesis].

In the original:

- A bartender's package beginning (wait in the Wait menu to the start of bar hours, or
  enter the casino as it begins): sample `GetSitting`, `GetFurnitureMarkerID` and
  `GetCurrentAIProcedure` every 0.25 s from 10 s before the bartender reaches the bar to
  10 s after. Report each value's first time, and whether `GetSitting` reads 2 at any
  time, and for how long, before it reads 4.
- On the video: whether the bartender stops at the spot and is there at once, slides or
  turns into place, or plays a clip of its own before the barkeeping lean starts.
- At the end of bar hours: the same samples while it leaves; whether `GetSitting` goes
  from 4 to 0 at once, and whether any clip plays.
- At a work spot whose base has no bit 30 (a workbench or a stove that no package names):
  over an hour of game time, whether any sandboxing actor nearby reads
  `GetFurnitureMarkerID` 22 at that spot (`IsCurrentFurnitureRef`).
- While a bartender is on the spot: whether `IsIdlePlaying` reads 1, and whether any
  other idle than the lean plays in 3 minutes (a fidget between loops).

If `GetSitting` reads 2 for longer than a frame, or a clip plays, write which into §7 and
the clip's path; if non-bit-30 spots are chosen by sandboxers, `fnv_ai::sandbox` needs the
models' marker IDs (`AssetFacts::marker_ids`) to offer them.
