# Does loading the dining destination bring the Nellis teacher out of an unvisited school?

Priority: P2

Needs: Unattended original Fallout: New Vegas 1.4.0.525, FalloutNV.esm only,
xNVSE 6.4.9 and JIP LN 57.30 in separate staging. Start a fresh character
per run to control player visits. Script readings suffice.

Spec: [#3052](https://github.com/LootJunkieAzza/NVForever/issues/3052),
[actor-behaviour §5.9](../../design/actor-behaviour.md) and
[actor spec notes](../../spec-notes/actor-behaviour.md).

NVForever checks active packages when their destination cell first loads
[design, #5452]. The earlier #4286 proposal also admitted persistent actors
when a target was already loaded. That extension is deferred. Whether the
original admits actors from never-loaded interiors this way is [hypothesis].

## Repeat in the original

1. From the main menu use `coc GSDocMitchellHouse`, clear character generation
   and enable controls. Count gameplay callbacks from zero using
   `SetGameMainLoopCallback` with arguments `1 15 3` after the callback function.
2. Track `NellisBoomerTeacherREF` (`0015B8B6`) without moving the actor or
   changing packages. Record decimal `GameHour`, menu, player and actor
   `GetParentCell`, actor `GetCurrentPackage`, `GetActorProcessingLevel`
   and `GetPos` X/Y/Z. Watch the 17:00 change from work (`0015B8B8`) to
   the scheduled meal (`0015B8B9`) targeting `NellisHangar2` (`00105238`).
3. Set hour 15 at callback 2. In the first run go directly to the hangar
   with `coc NellisHangar2` at 5. At 10 reset hour 15 and set `TimeScale`
   to 600. Stay there through callback 74.
4. In two fresh runs repeat with hangar entry at 15 and clock reset at 20.
   In one stay in the house until entry. In the other use `coc NellisSchool`
   at 4 before going to the hangar. Sample through 74. Report the last work
   reading, any replacement package, and whether the actor's cell or position
   changes. Check for arrival independently of a package change.

## Partial answer, 2026-12-12 [hypothesis]

These are preliminary callback readings without a committed probe. The player
was in the target hangar across 17:00 in all three runs.

- **Direct and delayed entry without a school visit.** In each run all 75
  samples returned school `001055C5`, work `0015B8B8`, level 3 and
  (-184.0, 145.0, 31.0). The final hours were 20.8743 and 20.0392,
  respectively. Neither run showed a departure.
- **Prior school visit.** At 15.0095 the teacher was at level 0 in school.
  At 15.0535 the player was in the hangar and the teacher at level 1 in
  school. At 17.0547 the package was still `0015B8B8`. At 17.1458 it was
  `FF00109E`, an unidentified runtime ID. The teacher remained at level 1
  in school at (-186.2, 150.5, 0.9) through 19.9973. No arrival was recorded.

Only player visit history is known. Internal cell loading was not measured.
The control shows a change in processing and package without establishing
successful travel. These accelerated runs give no support for admitting
every persistent actor solely because a package targets a loaded cell.
They leave the broader rule and Shorty's separate case open.
