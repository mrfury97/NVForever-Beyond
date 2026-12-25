# Does IsInCharGen read 1 during the new game's own character creation?

Priority: P3
Needs: a new game from the main menu (Doc Mitchell's house); JIP LN NVSE 57.30; a person at
the keyboard (or a script printing each frame); the console.
Spec: #7902 (register rule `is-in-chargen`, [contested-rules.md](../contested-rules.md));
[jip-is-in-chargen.md](../../spec-notes/jip-is-in-chargen.md).

What NVForever does (`Game::is_in_chargen`, `crates/fnv-extender/src/nvse_jip2.rs`): 1 while
the TagSkills (1048), LoveTester (1074) or Traits (1084) menu is open, 0 otherwise, whatever
`SetInCharGen` says [observed: w4c_a02_set_in_chargen_menus, w4c_a02_chargen_all_menus,
w4c_a02b_set_in_chargen_xp, w4d_01_tagskills_chargen]. Every one of those probes opened the
menus from the console after the opening; that the new game's own character creation reads
the same is a [hypothesis]. Mods that gate on IsInCharGen during the opening (to hold off a
start-up message or a perk) rely on it.

Steps, in the original, from a new game:

1. Before the name menu, while it is open, and after it closes: `IsInCharGen` (a quest
   script printing `GetActiveMenuMode` and `IsInCharGen` each frame is best).
2. The same around the face menu (1036), the Vigor Tester (1074), the questionnaire's
   end (the Tag Skills menu, 1048) and the Traits menu (1084) at the exit.
3. Between these menus, while walking in the house (no menu open): 0 or 1?

Report each reading with the menu open (its code) and the frame or time.
