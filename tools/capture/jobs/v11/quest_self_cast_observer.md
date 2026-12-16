# Quest self-cast timing capture and replay

Both engines run the same authored fixture. Build it into a private staging
directory and place it in a disposable copy of the game's `Data` directory.
The fixture, saves and run output belong outside the checkout.

```sh
cargo run -p fnv-script --example quest_self_cast_probe -- block-order "<staging>/Data/NVFQuestTiming.esp"
```

Use `original` instead of `block-order` to reproduce the first capture. The two
variants differ in the second `GameMode` block. The follow-up records the effect
start count in that block, then writes marker `5` for the effect to read.

## Original Fallout: New Vegas

The reference runs used Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30
and `nvf_capture` 11. Load only `FalloutNV.esm` and the generated
`NVFQuestTiming.esp`. Copy [the capture job](quest_self_cast_timing.steps.json)
into the private capture directory's `jobs` folder. Load a vanilla test save in
Doc Mitchell's house (`00103DF9`), then press End to start the job. Use a fresh
load for each run so the fixture's globals start clean.
[Capture setup](../../README.md#10-nvf_capture--capture_stepspy--in-game-captures-layer-4).

In the resulting JSONL, read `GameInline`, `GameBlock`, `GameCount`,
`GameSaw` and `GameNext` for the quest timing. The job holds the message box
open for 120 capture loops and records `heldMenuCount` and `heldMenuSaw`. It
then dismisses the box and records `afterMenuCount` and `afterMenuSaw`.

## NVForever

From the checkout, replay the same fixture and use the same vanilla save to
position the player. The replay opens an isolated NVForever home in the output
directory, holds the message box for five seconds and records the game globals
before opening, while held and after dismissal.

```sh
python tools/capture/jobs/v11/replay_quest_self_cast.py --exe "<nvforever executable>" --data "<staging>/Data" --save "<private vanilla save.fos>" --output "<private new run directory>"
```

In `values.json`, the `message_held` sample contains the completed
`GameMode` readout and the effects observed while the message box is open.
`dismissed` contains the final menu readout.

The original fixture observes zero starts on the line after the cast and marker
`2` by the next quest tick. The follow-up observes zero starts in the second
`GameMode` block, then one start reading marker `5`, which the next quest tick
also reads. In either variant, the effect count is zero while the box is open.
After dismissal, one effect starts and reads marker `4`.
[Original and NVForever comparison](https://github.com/jojokengly/NVForever/blob/57d30d85b64fe5562c9bd11a07b0894d61ad5470/game-mode-parity-values.json).
