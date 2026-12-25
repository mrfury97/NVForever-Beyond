# Does a trap's GetSecondsPassed countdown from 1 ever land on exactly 0?

Priority: P3
Needs: any save that can reach the mailbox bomb `TrapMailboxBomb01` (0x000FF606, near
(-40187, 95824, 4336) in the Mojave, the one placed proximity trap with this script in
FalloutNV.esm); unattended or a person at the keyboard; the console; the game at its usual
frame rate (about 60, and once uncapped or at 144 if possible)
Spec: #9145, [layer5-captures.md](../../spec-notes/layer5-captures.md) §5.4

Three proximity-trap scripts in FalloutNV.esm count down the same way, with no test
for zero:

```
OnTriggerEnter player: set timer to 1
GameMode:              if timer > 0: set timer to timer - GetSecondsPassed
                       elseif timer < 0: beep, set timer to 3, ...
```

They are TrapBabyCarriageSCRIPT (0x00029279), TrapCorpseSCRIPT (0x0004693B) and
TrapMailboxSCRIPT (0x000AFC1A), and their TTW and YUP copies. The baby carriages of the
Capital Wasteland run them (#9145).

Ours, before #9325: GetSecondsPassed came in steps of 1/64 s (a clock tick read from
§5.4's captures; #9325 removed the rounding, so it is now the unrounded game time). 1.0 is 64 steps, so the countdown usually lands on exactly 0.0, which
is neither `> 0` nor `< 0`, and the trap stays armed for ever. It moves on only when the
last frame happens to be a 2-step one from 1/64 [observed 2026-12-20: of two traced runs at
carriage 0x0A07670D, one beeped 1.0 s after the trigger and one never did, with
`trapTriggered = 1, timer = 0` in `sv`].

§5.4 itself is not settled on the steps. Its 0.5 s drops came as 0.4921875 and 0.5078125
(63/128 and 65/128), which are not multiples of 1/64. Players report that the traps
explode in the original.

In the original: walk into the mailbox's trigger. Note whether it beeps after about 1 s
and explodes 3 s later, ten times (reload between tries). Then, on one try, stand at the
mailbox with the console and `prid 000FF606`, and run `sv` a few times about 0.5 s and
2 s after the first chirp; report `timer` and `trapTriggered`. A `timer` other than
0 at the stall, or a trap that always explodes, says GetSecondsPassed's values are not
exactly on the 1/64 grid (or something else keeps them off zero). Several stalls with
`timer = 0` would mean the original stalls too.

## Answer, 2026-12-20 (capture jobs o48c_mailbox_trap_try1_9145 … try4) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, the 10 official masters, save
nvftest, four separate game launches (each from the save, so a fresh trap). Each try:
`cow WastelandNV -10 23`, the player set to 5,000 Health and moved 600 units from the
mailbox (0x000FF606), 300 frames' wait, then `player.MoveTo` the mailbox (45 units off),
and the mailbox read every 6 frames (`GetDestroyed`).

- **The trap went off every time, 4 of 4**: `GetDestroyed` read 0 at 174 frames after the
  player walked in and 1 at 180 frames, in all four tries. It never stalled armed.
- The script's own variables could not be read from outside (`GetRefVariable` returned
  nothing), so `timer` at the beep was not seen, and the frames are capture-plugin frames,
  not timed seconds.

So in the original the countdown did not get stuck on exactly 0 in any try, where
NVForever's traced carriage stalled in one of two runs. Either the original's
GetSecondsPassed values are not exactly on the 1/64 s grid, or something else keeps the
countdown off zero. This
supports changing NVForever (#9145) so that such a countdown always ends.
