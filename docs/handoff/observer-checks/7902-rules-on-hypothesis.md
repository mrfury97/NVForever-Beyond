# Which contested rules still rest on a hypothesis?

Priority: P2 (quests rely on one of them)
Needs: see each rule's check below.
Spec: #7902; the register [contested-rules.md](../contested-rules.md).

The rules for the original's behaviour that flipped back and forth, and whose evidence still
holds a `[hypothesis]` (the register's `Evidence:` line). The guard
`crates/fnv-game/tests/contested_rules.rs` keeps this list equal to the register's: a rule
leaves it when its evidence no longer holds a hypothesis. Most are extender (xNVSE, JIP LN)
rules; two are the base game's.

- `reset-quest-external` (ResetQuest, quests): a quest resetting itself, and a mod's Start
  Game Enabled quest such as MCM's. Checks o66 and 3916-external-reset-quest.
- `generic-add-form-index` (xNVSE GenericAddForm and GenericDeleteForm): which entry a
  negative delete takes out; the edges read in one run. Check 7902-generic-form-index-edges.
- `is-in-chargen` (JIP LN IsInCharGen): the new game's own character creation. Check
  7902-is-in-chargen-new-game.
- `interior-fog-power` (interior fog): whether the stored fog power shapes an interior's fog,
  and which way. Check 5330-interior-fog-power.

Not here, as their evidence holds no hypothesis: `say-to-no-target-look` (observed and
documented; check 7902-say-to-listener-look would firm up the target's part),
`angles-between-points-heading` (settled by w6_t1_01_angles_between_points) and
`set-persistent` (settled by o46e_setpersistent_7902 and o46e2_setpersistent_reload_7902:
session only, returns 0; #9128).
