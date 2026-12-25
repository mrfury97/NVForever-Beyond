# What are MCM 1.5's exact StartMenu/MCM child slots and Option/Item capacities?

Priority: P3
Needs: a save with The Mod Configuration Menu 1.5 installed (no extender DLL source);
unattended or a person at the keyboard; console or UI-tree dump script reading
`StartMenu/MCM`
Spec: #8809, [mcm.md](../../spec-notes/mcm.md) (§7.1)

NVForever's opt-in virtual `StartMenu/MCM` tree (`fnv_ui::mcm_virtual`) matches the
documented positional slots `*:1` (`MCM_Options`), `*:2` (`MCM_Scale`), `*:3` (`MCM_List`),
`*:4` (`MCM_Trigger`), `*:5` (`MCM_ModList`), and `*:9` (`MCM_Info`), plus `Mod1..23` and
`SubMenu1..10` (`docs/spec-notes/mcm.md` §1, §2.2, §2.5). The remaining child spellings,
positions, and two capacities are currently `[hypothesis]`:

- `*:6` `MCM_BG`, `*:7` `MCM_Bracket`, `*:8` `MCM_ModTitle` (with children `ModTitle1` /
  `ModTitle2`), `*:10` `MCM_Back`, `*:11` `MCM_Defaults`, `*:12` `MCM_PressControl`,
  `*:13` `MCM_Highlight`, `*:14` `MCM_Font`, `*:15` `MCM_Input`, `*:16` `MCM_Return`,
  `*:17` `MCM_Images`, `*:18` `MCM_RGB`, `*:19` `MCM_Version`;
- `Option1..36` under `MCM_Options` (`OPTION_SLOTS = 36`);
- `Item1..20` under `MCM_List` (`LIST_SLOTS = 20`);
- `_ShowMultiScale` handshake trait on `StartMenu/MCM`.

In the original game with MCM 1.5 installed (and pause menu open so `StartMenu/MCM` is
live), inspect the ordered direct children of `StartMenu/MCM` (`*:1` through the last
child), the child names of `*:8`, the `Option*` children of `MCM_Options`, and the
`Item*` children of `MCM_List`. Confirm whether `_ShowMultiScale` exists on
`StartMenu/MCM`.

Report: the exact ordered child names and 1-based positions under `StartMenu/MCM`, the
child names under `*:8`, the highest `Option<N>` and `Item<N>` indices, and whether
`_ShowMultiScale` is present (and its initial value).
