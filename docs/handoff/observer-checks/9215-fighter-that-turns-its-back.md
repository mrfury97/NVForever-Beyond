# Does a fighter that turns its back on a sneaking player still detect it, and is a hit on it then a sneak attack?

Priority: P1
Needs: a person at the keyboard, a save with a low Sneak (about 10) near a gunman that
survives several hits, xNVSE and JIP LN for `GetDetectionValue`; video of the HUD
Spec: #9215, #9213, [alert.md](../../design/alert.md) §2,
[combat-rules.md](../../spec-notes/combat-rules.md) §4

**NVForever now.** The detection value is measured as before, so a fighter that turns away
from a sneaking player 250-300 units behind it reads about -8, noticed and not detected
[observed: player report R-QQ6LZA5M]. For 10 s after it last detected the player it still
knows of it and turns back to where it last knew the player to be [design]. The sneak word
goes by detection, so it is not `[DANGER]` meanwhile, and a hit from a sneaking player is a
sneak attack critical [owner 2026-10-25: "all unseen hits from a sneaking player are
criticals"]. The fighter also goes on firing in that time at a foe in its plain view that
it does not detect (a Stealth Boy, the dark) [design].

**Steps in the original.**

1. Sneak, let one gunman detect the player and fire at 250-300 units, then stop firing and
   get behind it as it moves to cover, or walk around it. As its back is turned, write down
   every half second `GetDetected player`, `GetDetectionValue player`, `GetCombatTarget`
   and the sneak word.
2. The same, and hit it once from behind about 1 s, 4 s and 12 s after its last shot (each
   from a fresh load): is the hit a sneak attack critical (its damage, the message)?
3. In a fight at 300 and at 1,500 units, use a Stealth Boy in its plain view and stand
   still without firing: does it go on firing at the player, and for how long?

Report the readings with their times, and for 3 the time of its last shot.
