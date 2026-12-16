# Does a SetPersistent change outlive a save and load, and what does it return?

Priority: P2 (saves: mods that make a placed reference persistent to reach it later rely on it)
Needs: any save with a placed, non-persistent reference near the player (a crate) and a
persistent one (a named NPC); JIP LN NVSE 57.30; a person at the keyboard; the console.
Spec: #7902 (register rule `set-persistent`, [contested-rules.md](../contested-rules.md));
[nvse-stubs-persistent-fall-spread-unique.md](../../spec-notes/nvse-stubs-persistent-fall-spread-unique.md)
§1; #3705.

What NVForever does (`crates/fnv-game/src/nvse_gaps.rs` `setpersistent`, the save's
`persistent_overrides`): `SetPersistent 1/0` sets or clears the reference's persistent flag,
the player's too [observed: w4d_06_player_setpersistent_0, `p0=1,after0=0,after1=1`], and
the change is saved with the game and read back on load [design, #3705; the original not
captured]; the call returns 0 [hypothesis, from the pre-catalog gaps6 entry]. The rule
flipped three times (session only, saved, session only, saved) with no capture of the
original's save behind any of it.

Steps, in the original:

1. On the crate: `IsPersistent` (expect 0), `SetPersistent 1`, `IsPersistent`. In a
   script: `let r := <crate>.SetPersistent 1` and print `r`.
2. On the NPC: `IsPersistent` (1), `SetPersistent 0`, `IsPersistent`.
3. Save, quit to the main menu, load: `IsPersistent` on both.
4. Repeat 3 after quitting the game and starting it again (a cold load).
5. Leave the crate's cell and wait until it resets (the cell reset time), come back: is the
   crate's persistence, and its contents, as after 1?

Report each reading. A note in the spec answers it; then the register's evidence changes.
