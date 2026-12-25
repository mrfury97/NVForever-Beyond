# Is a door behind a barricade offered at all, and is the Evergreen Mills door open?

Priority: P3
Needs: Tale of Two Wastelands installed (the report's load order: Fallout3.esm,
TaleOfTwoWastelands.esm, YUPTTW.esm, TaleOfTwoLandscapes.esm and patches), a save near
Evergreen Mills, a person at the keyboard, screenshots.
Spec: #9056; docs/spec-notes/cells-refs.md, "Doors behind a building's face".

**What NVForever does now.** A door within 16 units behind the ray's first collision hit
is the target when the first hit cannot be activated, but only when the door lies inside
that hit's render box along the ray (a building whose face stands before its own doorway,
#1339); boards nailed before a door are a box of their own the ray leaves first, so the
door behind them is not offered [design, `pick::door_behind`]. Before #9056 the door was
offered through the boards: player report R-T6ZA625J, `target 0x0A0687CF Puerta (Cerrar)
by Collision at 149` (an `IndDoorSmAnim01DC` ref of Fallout3.esm) [observed]. Both that
door and the fence gate `EvergreenMillsFenceGate02REF` (0x0A0687EC, picked by Bounds at
145) were open in our game though neither carries ONAM in Fallout3.esm,
TaleOfTwoWastelands.esm or YUPTTW.esm [observed: the issue's `fnvtool esm decode`];
TaleOfTwoLandscapes.esm and the patches were not checked, nor scripts or the save.

**In the original.**
1. At Evergreen Mills, find the barricaded doorway near (-74136, -25600, 13488). Is the
   door behind the boards shut or open on a new arrival? Screenshot.
2. Aim through the boards at the door at arm's length. Is any prompt shown? Which name?
3. The fence gate near (-72600, -26368, 13376): open or shut on arrival, and its prompt.
4. If either is open, which plugin's record (`fnvtool esm decode` over the TTL plugins
   and patches) or script opens it.

Report: shut or open for each, the prompts seen, and the plugin or script that sets an
open state.
