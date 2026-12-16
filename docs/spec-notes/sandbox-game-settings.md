# Sandbox duration, energy and rescans

- [documented] The GECK lists the sandbox setting names and defaults. Duration
  base is 10 seconds and range is 0.25. Eating, furniture, idle marker and
  wandering duration multipliers are 0.75, 3, 1.5 and 0.5. The rescan bounds are 3 and 6 seconds.
  [Sandbox Package](https://geckwiki.com/index.php?title=Sandbox_Package)
  [Complete List of GameSettings](https://geckwiki.com/index.php?title=Complete_List_of_GameSettings)
  [Unused Game Settings](https://geckwiki.com/index.php?title=Unused_Game_Settings)
- [documented] Scheduled meal duration is rolled between the configured
  `fSandboxMealDurationMin` and `fSandboxMealDurationMax` in game hours.
  The GECK lists casual eating among the other activities, outside meal
  windows. [Sandbox Package](https://geckwiki.com/index.php?title=Sandbox_Package)
- [observed] Raising `fSandboxDurationBase` from 10 to 50 coincided with
  longer sit and wander spans and fewer state transitions in the measured
  saloon sessions. One actor, differing observation windows and right
  censoring limit the inference. [NPC behaviour comparison, §15.7](npc-behaviour-compare.md#157-sandbox-durations-q9_saloon_sandbox_default-q5_saloon_sandbox_x5-suggestive)
- [hypothesis] Scale each baseline duration by `(base / 10) *
  (activity multiplier / default activity multiplier) *
  max(0, 1 + (2u - 1) * range)`, where `u` is a uniform sample in [0, 1)
  and the three settings are floored at zero. Baselines are 8 seconds for
  wandering, `45 + 120 * (1 - energy)` seconds for furniture (energy as
  below, with `fAIEnergyLevelBase`),
  and the existing 15–90 second marker-timer rule. Timed stays at a spot
  have a one-second minimum from arrival. No exact vanilla combination
  was isolated by the observations.
- [design] Keep rolled meal windows at their scheduled duration. The
  casual-eating duration multiplier is reserved for casual eating, which
  this scheduler has yet to implement.
- [design] With no activity available, choose a whole-second delay uniformly
  between the live rescan settings, inclusive. Each bound is at least one
  second, and inverted bounds are sorted. Equal bounds require no random
  draw. The 60-second sole-object rule
  and the Guard package's 4–12 second pauses continue to apply.
- [design] Use the engine's existing game-setting precedence: a runtime
  override, then a loaded record, then the built-in default. The defaults
  let runtime scripts change these settings even when no plugin defines them.

## Energy (#5552)

- [documented] Defaults, as the GECK's Complete List of GameSettings gives them
  (cited in #5552; none is on Unused Game Settings): `fAIEnergyLevelBase` 0,
  `fSandboxEnergyMult` 0.05, `fSandboxEnergyMultEating` -0.05,
  `fSandboxEnergyMultFurniture` -0.10, `fSandboxEnergyMultIdleMarker` 0.05,
  `fSandboxEnergyMultWandering` 0.20. The list gives no description of them.
  [Complete List of GameSettings](https://geckwiki.com/index.php?title=Complete_List_of_GameSettings)
- [documented] Low-energy actors spend more time sitting and eating, high-energy
  ones wandering and idling; the formulas are "various gamesettings and formulas"
  with no numbers. [Sandbox Package](https://geckwiki.com/index.php?title=Sandbox_Package)
- [documented] The actor's energy level is its AI data's energy field, 0 to 100
  (GECK wiki, Sandbox Package, as `fnv_game::data::ActorDef::energy` cites it).
- [hypothesis] The per-activity multipliers are how strongly energy leans the
  choice of activity towards each kind: the signs of the defaults (negative for
  eating and furniture, positive for idle markers and wandering) match the
  documented direction. `fSandboxEnergyMult` scales them all. Whether, instead
  or as well, the actor's energy drifts as activities run, by these amounts, is
  not known; no observation isolates it.
- [hypothesis] `fAIEnergyLevelBase` is added to every actor's energy level, in
  the same 0–100 units. Its default of 0 keeps the actor's Energy as it is.
- [design] Each kind's selection weight is multiplied by
  `max(0, 1 + s * (e - 0.5) * (fSandboxEnergyMult / 0.05) * (kind mult / kind default))`,
  `s` being -1 for furniture and +1 for idle markers and wandering, and
  `e = clamp((Energy + fAIEnergyLevelBase) / 100, 0, 1)`, Energy being the
  actor's as GetAV reads it (`Game::energy_level`, #7378: AI data, templates,
  spawns, SetAV/ModAV; 50 when nothing gives one). At the defaults
  this is the lean NVForever had before (`1.5 - e`, `0.5 + e`, `0.5 + e`); a
  setting of the other sign turns the lean round, and 0 removes it. Both are read
  live at each choice, so script and console changes apply at the next one; the
  save keeps that Energy, not the sum.
- [design] `fSandboxEnergyMultEating` is read by nothing yet: meals are timed
  windows, and casual eating (the activity it would weigh) is not built, like
  `fSandboxDurationMultEating`.
- [design] Precedence as for the duration settings: a run-time change, then the
  load order's record, then the built-in default.
