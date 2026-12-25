# Timed Health and Endurance settlement (#4345)

[documented] JIP LN [`RemoveNthTempEffect`](https://geckwiki.com/index.php/RemoveNthTempEffect) selects one entry from the temporary-effect list rather than removing a whole source. See [aid-items.md](aid-items.md#3-what-an-effect-does-to-an-actor-value) for the separate Health-only crossing fallback.

## Selective Endurance removal

[hypothesis] When an eligible timed Endurance bonus ends, compare positive stored
Health damage against the post-loss natural Health, permanent Health, and native
temporary Health still held. Strictly above that pool, reduce damage to one below
it; do not increase damage or round fractional damage. The displayed base Health
override still applies to the displayed value but is not part of this comparison.
The [synthetic tests](../../crates/fnv-game/tests/aid/health_endurance.rs) exercise
this model; the model is not a claim about proprietary implementation.

[design] The indexed path is limited to an authored, unconditional, timed,
self-applied ingestible modifier and an eligible living NPC with supported pools.
The authored effect must itself be a positive modifier of the same actor value;
changing an unsupported effect's Recover flag at runtime does not qualify it.
It uses the existing release, without dispatching a separate heal. Indexed
removal does not require common ingestion membership. The normal Health-only rule still
bounds a genuine Health crossing; unrelated actors, effects and writes are unchanged.

## Named removal and ingestion membership

[hypothesis] If a named removal selects supported held Health and Endurance from
one ingestion, account for the Endurance loss while that Health is still held.
Established live, independent contributions remain part of the comparator pool.

[design] Record ingestion membership only when an eligible slot was actually
created by that application. Shared actor/source and matching current timers are
not proof. Extension can retain prior membership but cannot mint it, combine
separate groups, or retroactively promote a direct application. Ambiguity uses
legacy removal. After joint numeric release the old pair is reserved for the
original removal list; Finish can reapply the source without extending already
released IDs. Do not reorder Finish or removal notifications, or replay numerical
writes after a callback. See native checkpoints below for the scope of restored
membership.

## Ordinary expiration and menu Wait

[hypothesis] Order numerical removal by ordinary remaining time for due, eligible
slots. Use a shared comparator only at the same exact remaining time for a proved
pair. For a menu Wait step, use the step's one cutoff for a due proved pair, rather
than ordering the two within that hour. An eligible END bonus can also expire
alone at that cutoff, including when a Health modifier is still held; Health-only
cutoffs do not gain any special settlement. Sleep, travel and generic bulk clock
advancement are not menu Wait.

[design] The existing due test, script Update/Finish traversal, and original ID
list own eligibility and teardown. A proved due pair can use a due Finish witness
only from its own ingestion; an older same-source script or a script without a
Finish block cannot anchor it. A callback can invalidate a numeric prefix by
mutating still-held effects. Each settlement route reserves numerically released
IDs for its original traversal instead of letting nested timed advancement take
them. Explicit removal still works. This is not general callback chronology (#8606),
and a wide ordinary frame need not expose intermediate values in deadline order.
If any unsupported Health or Endurance loss is due in an ordinary pass, that
actor uses legacy traversal for the entire pass, even if the unsupported loss
deadline is strictly later. A wider frame can therefore differ from separate
passes without a binary64 tie. An ambiguous Wait cutoff also keeps the legacy path.

## Native checkpoints

[design] Preserve positive membership in optional `aid_ingestions_v1` on the native
game snapshot, associated with stable effect IDs. Restore matching authored slots,
actor, source and supported modifier/script state only. An already removed
historical anchor is allowed; a surviving effect does not earn proof by matching
someone else's metadata. The field does not store deadlines, an execution plan,
or callback continuations. Committed numeric releases save as due rather than as
future zero-held slots. Older saves, malformed optional metadata, rejected groups,
and original-save imports do not infer membership from the remaining clocks.

[design] When load-order cleanup drops a held temporary Health or Endurance
modifier, withhold all saved aid proof on that actor: surviving groups share the
potentially stale aggregate pools. A loss on another actor or loss of another
actor value does not invalidate an intact group. This is a fail-closed rule for
restored proof, not missing-plugin reconciliation; it does not rewrite orphaned
values, certify arbitrarily edited or previously orphaned saves, or quarantine
future runtime applications. See [native load design](../design/save-load.md#41-loading-into-another-load-order).

## Known precision limit

[design] Ordinary per-effect timer aging and due calculation remain binary64. A
mathematically equal deadline after unequal-age retiming can split under decimal
frame partitioning. The retained synthetic diagnostic
`decimal_partition_with_unequal_ages_preserves_the_mathematical_tie` currently
produces `(16 HP, 84 damage)` in one step and `(76 HP, 24 damage)` in the split
case. The proposed explicit ignore keeps default CI from treating the deferred
issue as a newly failing test; the expectation is unchanged and `--ignored`
reproduces the failure. Accepting this limit and CI disposition requires maintainer
agreement. No timer tolerance, global clock change, or original-game precision
claim is implied.
