# Does a SetPersistent change outlive a save and load, and what does it return?

Priority: P2 (saves: mods that make a placed reference persistent to reach it later rely on it)
Needs: any save with a placed, non-persistent reference near the player (a crate) and a
persistent one (a named NPC); JIP LN NVSE 57.30; a person at the keyboard; the console.
Spec: #7902 (register rule `set-persistent`, [contested-rules.md](../contested-rules.md));
[nvse-stubs-persistent-fall-spread-unique.md](../../spec-notes/nvse-stubs-persistent-fall-spread-unique.md)
§1; #3705.

What NVForever does (`crates/fnv-extender/src/nvse_gaps.rs` `setpersistent`, the save's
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

## Answer, 2026-12-19 (capture jobs o46e_setpersistent_7902 on save nvfdoc, o46e2_setpersistent_reload_7902 on save o46persist) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, 10 official base masters, in
`GSDocMitchellHouse`. The crate is `SSCrateContainer` ref `0x1062A9` (placed, not
persistent); the NPC is Doc Mitchell, ref `0x104C0F`. Each reading is `IsPersistent` from a
function script.

| Step | Crate | Doc Mitchell |
|---|---|---|
| 1. Start | 0 | 1 |
| `let r := rCrate.SetPersistent 1` returned `r = 0` | 1 | 1 |
| `SetPersistent 1` on the crate again, as a statement | 1 | 1 |
| 2. `SetPersistent 0` on Doc Mitchell | 1 | 0 |
| `save o46persist`, read right after | 1 | 0 |
| 4. Cold load of `o46persist` (a new game process), 240 frames | **0** | **1** |
| The same, 540 frames | 0 | 1 |

- The change holds for the session, both ways (set on a placed reference, cleared on a
  persistent NPC), and the call returns 0.
- **It does not outlive a save and cold load**: both references read their authored values
  again. So the original keeps no SetPersistent change in the save; it is session only.
- Not run: step 3 (quit to the main menu and load in the same process) and step 5 (the
  cell reset). A load in the same process may differ if the change stays on the live form;
  step 3 settles that if a mod ever relies on it.

For NVForever, this is the rule as of 2026-11-24 (428e43f27, session only), not the one
of #3705 (saved as an explicit override). Since #9128 NVForever is session only again: the
save keeps no override, and the register's `set-persistent` evidence is these captures.
