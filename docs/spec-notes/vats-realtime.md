# Real Time V.A.T.S.

[design] Real Time lets the player move and aim at normal speed. It highlights
one body part near the crosshair and shows the chance to hit. The trigger fires
on the weapon's normal cycle. V enters or exits Real Time. Controller B exits it.
Attacks happen as the player makes them, with no queue.
[Design and controls](../design/vats-mode.md#22-real-time-2026-12-10-the-owners-answers-2026-12-11).

[design] Other co-op players are excluded from aim assist. Assisted rounds and
blows use the displayed chance. A gun miss aims wide. A blow with the target
out of reach or blocked falls back to an ordinary swing.
[Targeting](../../engine/nvf-play/src/vats_mode/realtime.rs),
[melee and gunfire](../../engine/nvf-play/src/combat.rs).

[design] An accepted wind-up keeps its aim and roll if the trigger is released.
Canceling the wind-up discards them. An assisted burst stops at the round that
jams or breaks the gun, and only rounds that fired spend AP.
[Wind-up and AP accounting](../../engine/nvf-play/src/vats_mode/realtime.rs),
[burst interruption](../../engine/nvf-play/src/combat.rs).

[design] The attack's AP cost is split among its rounds or blows. While Real Time
is on, AP drains at two points per second and does not regenerate. The style
ends when there is too little AP for another round or blow.
[AP rules](../design/vats-mode.md#22-real-time-2026-12-10-the-owners-answers-2026-12-11),
[AP regeneration](../../engine/nvf-play/src/vats_mode.rs).
