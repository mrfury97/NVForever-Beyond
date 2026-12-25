# What are MCMVersion's FormID and StartMenu/MCM/_MCM value in MCM 1.5?

Priority: P3
Needs: a save with The Mod Configuration Menu 1.5 installed; the console (or a
read-only quest script); no extender DLL source
Spec: #8809, [mcm.md](../../spec-notes/mcm.md) (§7.1)

NVForever's opt-in Native MCM shim (`fnv_game::mcm_shim`) and virtual tree
(`fnv_ui::mcm_virtual`) currently treat these values as `[hypothesis]`:

- `MCMVersion` `GLOB` local FormID `0x0B0D` (`2829` decimal) in
  `The Mod Configuration Menu.esp`;
- `MCMVersion` numeric value `1.5`;
- `StartMenu/MCM/_MCM` numeric trait value `1.5`.

In the original game with MCM 1.5 installed, run read-only console checks while the pause
menu is open:

- Resolve `MCMVersion` via `GetFormFromMod "The Mod Configuration Menu.esp" "0B0D"` (or
  `BuildRef <mcm_index> 2829`) and read its type and value (`GetGlobalValue`).
- Read `GetUIFloat "StartMenu/MCM/_MCM"`.

Report: the MCM 1.5 plugin version, whether local ID `0x0B0D` resolves to a `GLOB` named
`MCMVersion` (or the actual FormID if different), its numeric value, and the exact value
of `StartMenu/MCM/_MCM`.
