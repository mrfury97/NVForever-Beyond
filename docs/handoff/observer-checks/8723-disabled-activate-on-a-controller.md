# Does a script's DisableKey, DisableControl or DisableButton of Activate stop a controller's A?

Priority: P3
Needs: any save near a container, a person with a controller, xNVSE and JIP LN, a console
(or a one-line test script); no screenshots.
Spec: #8723; docs/spec-notes/ext-input.md §3, §3a.

What NVForever does now (`engine/nvf-play/src/bindings.rs` `script_closes_pad`,
`engine/nvf-play/src/script_input.rs` `ScriptBlocked`):

- `DisableControl 5` (Activate) closes the controller's Activate button as well as its key
  [documented: DisableControl; EnableControl, "with JIP they also cover a controller"].
- `DisableButton 4096` (A) closes every control on A [documented: DisableButton].
- `DisableKey 18` (E, Activate's default key) closes the key only; A still activates
  [hypothesis: the DisableKey page names a scancode and says nothing of a controller].
- A press that began while closed does not act even if the block is lifted before the
  release [design, #8723: as a disabled key's press does not act once enabled again].

In the original, with a controller in use, look at a container and for each line run it
from the console, press A, then run the matching Enable line:

1. `DisableKey 18`: does A open the container?
2. `DisableControl 5`: does A open the container?
3. `DisableButton 4096`: does A open the container?
4. Hold A, run `EnableControl 5` from a script while it is held (or with a short delay),
   release A: does the container open on the release?

Report yes or no for each.
