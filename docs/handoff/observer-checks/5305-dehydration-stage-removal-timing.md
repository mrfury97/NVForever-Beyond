# Does the original take a dehydration stage's effect away during a conversation?

Priority: P3

Needs: a Hardcore save with dehydration a little above the first stage's threshold (DEHY
Water1, 200; the stage's actor effect `0015FA1C` on the player), raised with `ModAV`,
`DamageAV` or `ForceAV` (not `SetAV`, after which a drink lowers nothing), a Purified
Water, a talking NPC, and the capture runner with the console. No add-on.

Spec: [#5305](https://github.com/LootJunkieAzza/NVForever/issues/5305),
[aid-items.md](../../spec-notes/aid-items.md) (the need stages' bullets).

Answered already (batch o43, 2026-12-13, #7739; aid-items.md): in play and with the
Pip-Boy open, the original takes the effect away at once. Only the conversation case is
left.

What NVForever does now: in a conversation, where the needs tick is held, an instant
drink that lowers dehydration sets the dehydration stage at once, and the corner message
is queued then [design: #5305, PR #5526]. The original's timing there is not known
[hypothesis: at once, as in a menu].

Steps:

1. Start a conversation with any talking NPC. Have a script drink the water during the
   dialogue (`player.EquipItem WaterPurified` from a quest script's `MenuMode 1009`
   block, or the capture runner).
2. Read `player.IsSpellTarget 0015FA1C` and `player.GetAV Dehydration` before Goodbye,
   then again after it.

Report whether the effect was gone while the conversation was still open, or only once
play resumed, and when the corner message showed.
