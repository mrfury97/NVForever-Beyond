# Does a corpse limb need to reach zero condition before it can be lost?

Priority: P2

Needs: Original Fallout: New Vegas with no gameplay mods, xNVSE and JIP LN NVSE for readbacks, a staged test character, and an isolated playable cell. Use a weapon with ordinary dismemberment behavior and a fresh target with an intact head or limb. Remove Bloody Mess for the baseline.

Spec: [#4800](https://github.com/LootJunkieAzza/NVForever/issues/4800), dismemberment §4.2.

PR #4862 tracks condition wear only. Its earlier proposal to require zero condition before selection remains unconfirmed `[hypothesis]`. Compare matched intact and already-zero controls and count verified impacts to first loss. Record trials without loss separately.

1. On a living target, verify that one directed hit reports the intended body part. Record the limb actor value and limb-gone status before and after the shot.
2. With a fresh target, cause death without a weapon hit and confirm the target limb is intact. Record the same fields after each subsequent directed hit against the corpse. Capture JIP hit location and limb damage where available, and mark misses separately. Use `IsLimbGone` as the loss readback.
3. Repeat across fresh bodies. A limb that is lost while its pre-hit condition exceeds the measured damage of the hit is a counterexample to the proposed depletion gate. Count body losses only after verifying the hit. Record any corpse cripple HUD feedback separately.

## Partial answer, 2026-11-30

Generate the full- and low-condition jobs with [the corpse limb probe](../../../tools/capture/jobs/make_corpse_limb_wear.py), using `--low-condition` for the second job.

`[observed]` The `t108_corpse_limb` and `t108_corpse_limb_low` jobs used original FNV 1.4.0.525, xNVSE 6.4.9, JIP LN NVSE 57.30, NVForeverCapture 12, and only `FalloutNV.esm`. The jobs started at `coc TestDance`, spawned a Wastelander, killed it without a weapon hit, and fired the stock 9mm pistol without Bloody Mess. The full-condition right-leg hit (`hit_location=10`) printed `hit_limb_damage=10.2400` and a right-leg value of `89.7600` from a baseline of `100.0000`. The low-condition job used `DamageAV` to start all six at `5.0000`. Its right-leg hit with the same reported damage produced `0.0000` and `cripple=1`. All gone-state readbacks stayed at zero. The sampled wear and cripple transition are observed. The gating rule still needs a dismemberment observation.
