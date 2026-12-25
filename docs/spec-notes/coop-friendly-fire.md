# Co-op friendly fire

[design] The host's lobby rule defaults to off. A player attack then passes through
other player bodies and companions. A companion attack passes through player bodies.
Use the host's teammate and companion leader state, including active Follow and
Accompany packages targeting players. The shooter can still strike the world or an
unprotected actor behind them. No actor impact, hit sound, injury or hit reaction
comes from the skipped contact.

[design] The host rejects protected guest hits after resolving stand-in references.
Guests use the host's companion roster and lobby rule for presentation. Blasts,
weapon area effects and lingering fire or radiation skip protected recipients
when the engine has an attacking actor. The blast itself still plays.
Friendly fire on and solo play use the existing hit paths.

[design] The host sends protected companions as EFFECTS tag 13. A zero reference
starts a roster, and a last flag commits it on the guest, including an empty roster.
A reliable stream restart sends the whole roster again. Declared as required wire
feature 8119 revision 1 in `engine/nvf-coop/features/friendly-fire-effects.wire`, so
builds with and without tag 13 refuse each other cleanly at join.

## In-game check

Use a host and two guests. Shoot each way between players, shoot companions led by
the host and by a guest, and put a second target behind a protected body. Check both
screens for blood, impact sound, stagger and health changes. Repeat with a player
grenade and a companion shot that crosses another player's path. Change the rule
while connected, then dismiss a companion and rejoin to check the roster refresh.
