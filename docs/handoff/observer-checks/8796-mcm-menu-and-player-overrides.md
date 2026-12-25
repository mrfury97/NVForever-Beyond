# What does MCM do inside the pause menu, and do kNVSE's overrides and the scales reach the player in third person?

Priority: P1
Needs: the save `nvfairport` (as the other probe sets), unattended. For `mcm-menu` a
load order of its own: the usual eleven plugins, then `The Mod Configuration Menu.esp` and
`JustAssortedMods.esp` in `plugins.txt` (as observer check 73 had). For `knvse-player` the
usual load order; no mod needed.
Spec: #8796 (#7901, #7670); docs/spec-notes/mcm.md, menu-xml.md §10, ext-knvse.md.

What NVForever does now: MCM's pages are built from the guide and from MCM's own files and
scripts (mcm.md §2: most rows "ok (by the files)", none checked against a recorded run of
the original past the mod list) [design; hypothesis where mcm.md says so]. On the player,
first-person kNVSE overrides apply; third-person overrides, scale and proportions were
reported not to (#7670) [observed: players' reports]. The two sets below ask the original
row by row; the lab then compares the running engine with the answers
(`L5.ext.engine.mcm.menu`, `L5.ext.engine.knvse.player`), and since #8794 a single row that
goes wrong later is a regression.

## The sets (tools/capture/menu_anim_probes.py)

`mcm-menu`, 195 rows (`tools/capture/jip-probes/mcm_menu.steps.json`):

| Rows | Ask |
|---|---|
| `mm.loaded.*`, `mm.menumode.before` | both plugins loaded; no pause menu yet |
| `mm.open`, `mm.menumode`, `mm.activemenu`, `mm.column.*`, `mm.mcm.*`, `mm.trigger.*` | Escape tapped from the job; is the pause menu up, the column's code traits, MCM's rect and trigger |
| `mm.click`, `mm.click.release`, `mm.click.opened` | the trigger's `_clicked` at 1 for one frame; did MCM's window open |
| `mm.click.native*` | only if it did not: the trigger's `clicked` for two frames; the row's value says whether this was needed |
| `mm.requests.*` | `_Menu _Reset _NewValue _ActiveMod _ActiveOption` in one text, at each stage |
| `mm.list.*`, `mm.mod1.*`, `mm.mod2.enable` | the mod list: count, the first row's mod index (as a comparison with GetModIndex, so the golden holds no load index), value, text, width |
| `mm.pick*` | the row's `clicked` held for two frames; `mm.pick.chosen` says whether MCM took it; `mm.pick.direct` writes `_ActiveMod`, `_ActiveMenu`, `_Reset` only if not, and says so |
| `mm.page.*`, `mm.option1..12.{enable,type,value}`, `mm.option1.{star,named,title,valuetext}`, `mm.option3.star`, `mm.pointer.option` | the mod's page as filled in: columns, how many rows are shown, each row by the shorthand, by `*:N` and by name |
| `mm.toggle.*` | the first on/off row (`_type` 4-6, `_enable` 1) found and kept; `_ActiveOption`, `_Value`, `_NewValue` 1 set as MCM sets them after a click; the requests in the next two frames; whether the row's `_value` changed; the same back |
| `mm.cleanup`, `mm.close*`, `mm.menumode.after` | the kept values erased; Escape closes MCM's window, a second the pause menu |

`knvse-player`, 354 rows, most of them frames passing
(`tools/capture/jip-probes/knvse_player.steps.json`). The group `first / idle / mtidle /
h2h / bygroup` (IsPC1stPerson, IsAnimPlayingAlt Idle, IsAnimSequencePlaying of the stock
idle and of the override, GetAnimationsByAnimGroup Idle) is asked seven times:

| Group | When |
|---|---|
| `kp.third.plain` | third person, nothing set |
| `kp.third.set` | 30 frames after `SetActorAnimationPath 0 1` (third-person body) |
| `kp.first.thirdset` | in first person with only that override |
| `kp.third.again` | back in third person (the body's Idle started again) |
| `kp.first.set` | in first person, 30 frames after `SetActorAnimationPath 1 1` |
| `kp.third.both` | third person with both |
| `kp.off.after` | both switched off |

Then `kp.scale.*` (SetScale 1.1 read in third and in first person, put back) and
`kp.bone.*` (SetNifBlockScale of `Bip01 Head` to 1.5 read in third person, in first person
and back in third; put back), and the view put back.

## What is a guess until the run [hypothesis]

- TapKey 1 from a job opens (and closes) the pause menu. If `mm.menumode` reads 0 the rest
  of `mcm-menu` means nothing: say so, and the set gets a `manual` step instead (the owner
  presses Escape, as for job mcm976).
- A list row's `clicked` written by SetUIFloat is read by MCM as a pointer click.
- A mod's MenuMode block answers a request the job writes as it answers MCM's.
- The Idle group restarts on a view change, so the override shows without a new animation
  being asked for.

Known before [observed 2026-11-12, menu-xml.md §10.1]: queries run with the pause menu
open; `_clicked` 1 on the trigger opened MCM's window; Mod1 was Just Assorted Mods' line.

## Steps in the original

1. `mcm-menu` (with the load order above):
   ```
   python tools/capture/capture_run.py --game "<FNV>" --save nvfairport tools/capture/jip-probes/mcm_menu.steps.json -o C:/fnv-private/capture/mcm_menu.run.json
   python tools/capture/jip_probes.py collect <the job's .jsonl the report names> --set mcm-menu -o C:/fnv-private/goldens/jip/mcm-menu.json
   ```
2. `knvse-player` (the usual load order): the same two commands with `knvse_player.steps.json`,
   `--set knvse-player` and `jip/knvse-player.json`.
3. Each a second time, to see which rows are steady (a row that differs between two runs of
   the original is reported, not compared).
4. `python -m fnvlab run --scenario L5.ext.engine.mcm.menu --scenario L5.ext.engine.knvse.player` and the
   summary.
5. Report: the rows named under "a guess" above; any row with an error; whether the mod's
   setting ended as it began (`mm.toggle.back.same` 1); what the screen showed if anything
   looked wrong (the player's head scaled for a few seconds is expected).
