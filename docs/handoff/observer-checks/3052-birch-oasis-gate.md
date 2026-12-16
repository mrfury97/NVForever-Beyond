# Does Birch reach the Oasis greeting marker while the player stays outside?

Priority: P2

Needs: Fallout: New Vegas 1.4.0.525 and a separate Tale of Two Wastelands 3.4 profile, xNVSE, JIP LN NVSE and the capture runner. Use a fresh character. Record the actor's cell, worldspace, position, stable package, and processing level.

Spec: [#3052](https://github.com/LootJunkieAzza/NVForever/issues/3052), actor-behaviour §5.9.

PR #4286 proposes handing persistent actors behind child-worldspace doors to AI
[design]. The matching original-game rule remains [hypothesis]. The separate
[unvisited interior check](3052-nellis-school-schedule.md) covers the deferred
package-target proposal.

1. Start outside Oasis. Read `MS10BirchRef` in `Fallout3.esm` before approaching the gate. Record the actor's worldspace, current cell, position and stable package.
2. Move only the player to the Capital Wasteland side of `WastelandDoorToOasis`. Keep the player outside. Observe the actor during the first few frames and then over several game hours. Record the clock, player location and any open menus alongside the actor's state.
3. Report whether and when Birch left Oasis and reached `MS10BirchGreetsMarker`. If the position changes between samples, identify whether the capture resolves any intervening walk or an offscreen placement. Keep Shorty's unloaded-interior case open until tested independently.

## Partial answer, 2026-11-30

[observed] Run the [Birch Oasis gate capture job](../../../tools/capture/jobs/birch_oasis_gate.steps.json) with the original FNV 1.4.0.525 executable and a staged profile using the installed TTW data supplied alongside the 3.4 installer, xNVSE 6.4.9, JIP LN NVSE 57.30, JohnnyGuitar 5.28, TTW NVSE 333 and NVForeverCapture 12. Start a fresh character with `coc GSProspectorSaloonInterior`, sample Birch from the saloon, and move only the player to the Capital Wasteland side of the Oasis gate. Dismiss the message box and wait about 4.68 game hours at TimeScale 600 with the player outside Oasis.

While the player was indoors, Birch (`0602A2C5`) was in Low processing (`process=3`) on greeting package `0602A2CF`. The first sample reported worldspace `0607EA1F`, no cell (`cell=00000000`), and coordinates consistent with the area near the Oasis gate. When the player reached the gate, Birch was in the loaded exterior cell `060012C1`, on the same package and at High processing (`process=0`). He stayed High through the last sample. The `player_marker_distance` field measures the player's distance to the marker. The probe printed the fields and values quoted below. The job’s log prefix was renamed to `BIRCH_OASIS_GATE` after the 2026-11-30 run, and the quoted fields and values remain verbatim from that run.

```text
indoors_pre_gate|hour=12.0454|day=5.5019|birch=0602A2C5|cell=00000000|world=0607EA1F|package=0602A2CF|process=3|xyz=-10630.2,117876.7,17990.9|player_cell=00106185|player_world=00000000|player_in_oasis=0|player_marker_distance=340282346638528859811704183484516925440.0|menu=0
outside_before|hour=12.0460|day=5.5019|birch=0602A2C5|cell=060012C1|world=0607EA1F|package=0602A2CF|process=0|xyz=-10630.2,117876.7,17990.9|player_cell=060012C1|player_world=0607EA1F|player_in_oasis=0|player_marker_distance=824.4|menu=1001
outside_after|hour=16.7256|day=5.6969|birch=0602A2C5|cell=060012C1|world=0607EA1F|package=0602A2CF|process=0|xyz=-10630.2,117876.7,17987.6|player_cell=060012C1|player_world=0607EA1F|player_in_oasis=0|player_marker_distance=824.4|menu=0
```

Birch's exact arrival at the marker was outside the measurement. The time and mechanism of his departure from Oasis, the generalized handover rule, and Shorty's never-loaded interior case remain [hypothesis].
