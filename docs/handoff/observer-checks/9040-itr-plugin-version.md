# What do IsPluginInstalled and GetPluginVersion answer for "itr-nvse" with ITR NVSE 2.3.0?

Priority: P3
Needs: any save; unattended; ITR NVSE 2.3.0 installed (xNVSE 6.4.9).
Spec: #9040, docs/spec-notes/ext-version.md §5 (the `"itr-nvse"` row), §6.

NVForever reports `IsPluginInstalled "itr-nvse"` 1 and `GetPluginVersion "itr-nvse"`
20300 (`fnv_script::vm::jip::PLUGINS`) [observed, operator report: ext-itr.md records the
2026-12-04 `itr230` run as "`itr-nvse` 20300 (2.3.0)"; the raw rows of the steps
`itr230.meta.installed` and `itr230.meta.version` are not in the repository].

Run the first steps of `tools/capture/jip-probes/itr230.steps.json` (`itr230.meta.*`) and
report the two values. If you can, also report the answers for `"ITR NVSE"` and `"ITR"`
(another registered name would be 0 / -1), and the line ITR writes to `nvse.log` when it
loads (its registered name and version). If Trooper Uncut's `TrooperITRMessage` check
script is on hand, report the function, the name and the number it compares.

## Answer, 2026-12-20 (capture job o48a_itr_corner_and_version_9040_9041) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, the ITR NVSE DLL in the owner's
install (`Data/NVSE/Plugins/itr-nvse.dll`, dated 2026-11-10; the file carries no version
resource), save nvftest:

| Name asked | `IsPluginInstalled` | `GetPluginVersion` |
|---|---|---|
| `"itr-nvse"` | 1 | **20203** |
| `"ITR-NVSE"` | 1 | 20203 |
| `"ITR NVSE"` | 0 | -1 |
| `"ITR"` | 0 | -1 |
| `"itr"` | 0 | -1 |

`nvse.log` of the same game: `plugin …\itr-nvse.dll (itr-nvse; version 20203; infoVersion 1)
loaded correctly`.

- The registered name is `itr-nvse`, matched without regard to case; other names are not
  installed.
- The version is **20203**, not the 20300 NVForever reports
  (`fnv_script::vm::jip::PLUGINS`). Either this DLL is not 2.3.0, or 2.3.0 registers
  20203. The 2026-12-04 operator report's 20300 has no raw row behind it. What a mod
  compares against is the number the DLL registers; with this install that is 20203.
