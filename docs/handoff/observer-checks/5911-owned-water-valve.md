# What does the original do when the player drinks from an owned water valve?

Priority: P3
Needs: a person at the keyboard with the original game; a save at the pump
Spec: #5911, [activators.md](../../spec-notes/activators.md) §9 (drinking from placeable water), [crime-karma.md](../../spec-notes/crime-karma.md)

The Kings' water valve in Freeside (VFSWaterPumpREF 0x00123C83) is owned by KingsFaction
[observed: report in #5911, `fnvtool esm decode`, FalloutNV.esm]. Its script runs
`activate` on every use [observed: same report]. Whether the original treats a drink from
an owned water activator as a crime, and how the prompt looks, is not in the data.

## What the data says

[observed: `fnvtool esm decode` and `fnvtool script decompile` over FalloutNV.esm,
2026-12-05, upstream `main` dbe5def64; no extender; the output stays outside the repo]

- KingsFaction (0x00111484): flags1 none (not Evil), flags2 Track Crime; its reputation is
  RepNVFreeside (0x00129A7A, "Freeside").
- The valve's script (SCPT 0x00123C8F), OnActivate: when `iPaid >= 1` and `iPumpStatus`
  is not 1, it activates, gives the valve back to KingsFaction (`SetOwnership
  0x00111484`) and sets `iPaid` to 0; otherwise it only activates.
- Tapper's payment line (INFO 0x00123C80; Tapper is base VFSKingWaterPumpGreeter
  0x00123C91): at its start the player loses 10 caps (0x0000000F) and Tapper gets 10; at
  its end it sets the valve's `iPaid` to 1 and calls `SetOwnership 0x0001B2A4`
  (PlayerFaction) on the valve. The player's base is in PlayerFaction
  (docs/spec-notes/factions.md §5).
- Tapper's other lines: the barter line ends in `ShowBarterMenu` (INFO 0x00123C77); the
  bark when the player comes near (INFO 0x00123C7D) and the rest have no result script.

## What NVForever does now

Measured 2026-12-05 on upstream `main` dbe5def64 (release build, `--data` given,
`NVF_REPORTS=0`). Start: `player.moveto 00123C83` from the console, then 90 units south
of the valve, looking north and a little down; two presses of E.
[observed: NVForever log of a local run; the log is not committed]

- The reticle logs `target 0x00123C83 Water Valve (Drink)`: no `, owned` mark, which is
  what turns the prompt red (`activate.rs`, `owned_by_other`).
- Each E runs the script's OnActivate and plays the drinking idle.
- No `crime:` line, no karma or Freeside reputation change (karma 0.00 and `RepNVFreeside`
  0.00 before and after two drinks), no hostile state for Tapper.
- Not run: the hidden drink, a drink after paying Tapper (the payment dialogue is not
  driven in this run), and whether Tapper had the player in sight at the moment of each
  drink (no detection line was logged for him near the drinks).

## What the original does

Two manual runs in the running original game, each by the observer, 2026-12-05. They are
`[observed]` as CONTRIBUTING.md allows for a run in the game (date, versions, start point
and steps below); no probe output backs them.

**Retest, no mods, no xNVSE** [observed: the observer, manual run]. FalloutNV.exe
1.4.0.525 with all official DLC (read from the install on 2026-12-05). Only `FalloutNV.esm`
is in the active plugin list, there is no mod `.esp` in `Data` and no NVSE plugin DLL in
`Data\NVSE\Plugins`. The Vortex mods were purged first. xNVSE was not loaded:
`GetNVSEVersion` answered "command not found". Start: a save already standing at the
pump. That save was made earlier the same day with mods and xNVSE on, reached by
`player.moveto 00123C83` from a save in the game's starting area. Caps had been added
with the console earlier. God mode not used.

| Step | Result |
|---|---|
| Unpaid drink, seen | prompt red; Freeside infamy gained; Tapper shot at the player; karma 0.00 |
| Unpaid drink, hidden (`player.setav sneak 100`) | no infamy, no detection, no shooting; karma 0.00; prompt colour not noted |
| Paid drink (10 caps) | prompt yellow; no infamy; no shooting; karma 0.00; prompt red after that one drink |
| Drink again unpaid | Freeside infamy; Tapper shot at the player; karma 0.00 |

**First run, mods and xNVSE present** [observed: the observer, manual run]. Same game
build. Start: the starting-area save, then `player.moveto 00123C83`. God mode off, game
sound off, karma 0.00 at the pump, Kings reputation not checked; caps added with the
console earlier. The paid drink was asked 10 caps by Tapper. The four rows read the same
as the retest's (the hidden drink: stayed hidden). The extender and the plugins that were
installed then were not checked at the time, so only the retest speaks for the original
without mods.

**The corner box** [observed: the observer's own observation in the original game,
2026-12-05; no screenshot, no game text copied]. Gaining Freeside infamy from
the unpaid drink showed a box in the corner of the screen. Which of the runs above it was
seen in, its wording and how long it stayed were not recorded. NVForever shows no such box
for this drink. `docs/spec-notes/reputation.md` section 4 lists the corner messages for
a reputation gain as not built, so this is most likely that item [hypothesis: whether the
box is that message, and whether this gain changed the title, were not checked]. This
change does not build it.

Not claimed from either run: the corner box's wording and timing; the infamy amount;
how long after a drink the shot comes; what a second unpaid drink adds; the Kings
reputation; the prompt colour for a hidden player; what the payment's dialogue does to the valve's ownership (only the prompt turning
red after one drink was seen); whether the retest's save carried any xNVSE state (it was
made with xNVSE on).

## Still open

- Whether an unseen drink is still counted as a crime against the owner. The hidden run
  saw no infamy, detection or shooting, which an unseen crime counted silently against
  KingsFaction would also give. NVForever's `witnessed()` counts a crime against the
  owner when nobody saw it [hypothesis that the original does the same for a drink].
- Which other owned activators the original shows red (doors, switches, workbenches,
  talking activators), and whether a cell's owner makes its activators red. The water valve
  and beds are red (beds: 2026-12-23, #9607, crime-karma.md §3.8), the rest untested; NVForever marks only a drink's prompt and a bed's until this is answered.
- How many crimes a held drink counts in the original (Activate held on the owned valve
  through several sips, and one that starts paid and goes on unpaid): NVForever counts one
  per hold [hypothesis].
- The Kings reputation before and after each seen drink, and the infamy amounts.
- The prompt colour for the hidden drink.
- Whether the shot comes from Tapper alone or from other Kings' people who see the drink.
