# Does a Freeside resident follow a schedule while the player stays outside the gate?

Priority: P2

Needs: Unattended original Fallout: New Vegas 1.4.0.525, FalloutNV.esm only,
xNVSE 6.4.9 and JIP LN 57.30 in separate staging. Use a fresh character for
each run so the player has never entered Freeside. Script readings suffice.

Spec: [#3052](https://github.com/LootJunkieAzza/NVForever/issues/3052),
[actor-behaviour §5.9](../../design/actor-behaviour.md) and
[actor spec notes](../../spec-notes/actor-behaviour.md).

In #4286, NVForever hands persistent actors in a child worldspace to AI and
buffers that world at Mid-Low while a loaded cell has a door into it [design].
Whether the original uses door proximity as the trigger is [hypothesis].

## Repeat in the original

1. From the main menu use `coc GSDocMitchellHouse`, clear character generation
   and enable controls. Start counting gameplay callbacks at zero. Use
   `SetGameMainLoopCallback` with arguments `1 15 3` after the callback function.
2. At each sample record `GameHour`, menu, player and actor `GetParentCell`,
   and the actor's `GetCurrentPackage`, `GetActorProcessingLevel` and `GetPos`
   on all three axes. Track persistent `VFSFreesideNorthLocal01REF` (`00175BA9`)
   in `FreesideNorthWorld` (`0012D94D`). Leave the actor alone.
3. Set the hour to 3 at callback 2. At 5 move only the player to
   `ExteriorGateToFreesideREF` (`00116420`) with offsets (0, 0, 15).
   Its door leads to `VFSNorthGateREF` (`00116424`). Stay outside.
   At 10 reset the hour to 3 and set `TimeScale` to 1050. Sample through
   callback 90. Report the readings bracketing the end of sleep at 08:00.
4. Repeat with the same clock while staying in Doc Mitchell's house. Compare
   the two runs. Report any missing cell, package change or position change
   separately from a witnessed crossing.

## Partial answer, 2026-12-12 [hypothesis]

The exterior-gate callback run used the setup above. No probe is committed
for these preliminary readings. Hours are decimal game hours. With the player
in `000DABEA`, the resident returned level 3 and cell `00000000` throughout
these samples.

| Hour | Package | X | Y | Z |
| --- | --- | ---: | ---: | ---: |
| 8.1959 | `00175B9B` (sleep) | 2163.9 | 4708.4 | 1032.0 |
| 8.3461 | `00025482` (patrol) | 1379.8 | 3454.8 | 1018.5 |
| 9.2713 | `00025482` (patrol) | 8097.1 | -2365.8 | 1018.5 |

The samples support offscreen activity for this resident. Zero means the cell
reading was unavailable. The samples do not resolve the path or a door crossing.
In the [Nellis destination run](3052-nellis-school-schedule.md), this resident
also changed position far from the gate, from (6514.5, -4302.7, 1018.5) at
16.1530 to (7920.5, -5486.6, 1047.9) at 17.0827, still on `00025482` at level 3.
That run used a different clock. The matched comparison below follows up on this
initial result.

## Matched indoor control, 2026-12-12

[observed] The [schedule probe](../../../tools/capture/freeside_schedule.py)
ran twice per arm in fresh Fallout: New Vegas 1.4.0.525 processes with xNVSE
6.4.9, JIP LN 57.30 and FalloutNV.esm alone. Each disposable copy used
executables copied from a separate vanilla stage, hard-linked staged archives,
master and loose assets, and fresh process-local settings and save overlays.
The probe printed each reading and appended it to one private text trace per
copy. It made no saves. A preliminary launch without the loose assets ended
before sampling and supplied no readings.

Run the generator in an empty directory. Apply just the matching Data overlay
to each staging copy and start at the main menu. All four callbacks followed the
clock and start above. Only the gate callback moved the player at phase 5.
All four recorded phases 0 through 90 with menu 0. From the phase 10 reset to
3.0000 through phase 90 the player stayed in `000DABEA` outside the gate
or `00103DF9` indoors. The resident reported processing level 3 and cell
`00000000` (unavailable) in both arms over that interval.

| Player | Last sample before 08:00 | Last sleep sample | First patrol sample |
| --- | ---: | ---: | ---: |
| Outside gate | 7.9049 | 8.0598 | 8.2147 |
| Inside Doc Mitchell's house | 7.9498 | 8.1093 | 8.2735 |

The first pair requested exit with `con_QuitGame` after phase 90. For the
repeat pair, the generator omitted that command from both the final phase
and the watchdog. The version linked above generates the repeat pair.
After the two phase 90 lines were complete, an external controller matched
the staged executable path to a unique process and called
`CloseMainWindow` on that process alone.

| Repeat | Last sample before 08:00 | Last sleep sample | First patrol sample |
| --- | ---: | ---: | ---: |
| Outside gate | 7.8734 | 8.1971 | 8.3610 |
| Inside Doc Mitchell's house | 7.9274 | 8.0870 | 8.2418 |

All four runs printed these actor readings at phases 42 and 43 respectively.

~~~text
actor 00175BA9 cell 00000000 pkg 00175B9B level 3 xyz 2163.9 4708.4 1032.0
actor 00175BA9 cell 00000000 pkg 00025482 level 3 xyz 1379.8 3454.8 1018.5
~~~

From phase 10 onward, collapsing consecutive duplicates of the actor line
gave the same five readings in the same order in all four runs. The game
hours differed. Both original processes returned 0xC0000005 after the last
sample. Both repeat processes accepted the normal window close request
and also returned 0xC0000005 without timing out or requiring forced
termination. Removing the scripted quit did not eliminate the access
violation. Its cause remains unknown. All four exits were abnormal.

This resident changed package and position even with the player indoors.
The clock readings bound the change only to the intervals between samples.
The trigger, intervening route, door traversal and any general processing
rule remain [hypothesis].
