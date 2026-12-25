# Does an enemy searching for the player (Alert) still search, or come for the player, after the player waits an hour?

Priority: P2

Needs: a save outdoors near enemies that can be alerted without being in combat (the fire
ants at Grayditch, or a Powder Ganger camp); a person at the keyboard; screenshots of the
console.

Spec: #8958, `docs/spec-notes/wait-menu.md` §7 (the people, before step 2).

Ours [hypothesis]: when an hour passes in the Wait menu, every actor's detection ages by
the seconds of play the hour stands for (3600 over TimeScale) before the actors walk the
hour, nothing measured meanwhile: an Alert whose alarm is older than 20 s ends (Normal), a
fighter that no longer detects its target goes Lost and gives the search up, and the actor
goes on with its package. Nobody walks a search to where the player waits. Before #8958 the
alarms did not age in the menu: searchers walked the hour to the player's spot and fought
as soon as the menu closed [observed in NVForever: a player's log at Grayditch, 0.10.0].

In the original:

1. Get an enemy 3,000-5,000 units off into Alert without it seeing the player (fire a shot
   near it, or let it see an ally fight, then crouch out of sight). Click it in the console
   and read `GetCombatTarget`, `IsInCombat` and `GetDetected player` once a second until
   it is searching (it walks toward where the noise was, the sneak word reads `[CAUTION]`).
2. At once, from where the player stands, wait one hour (if the menu refuses, note the
   message and move further off).
3. Right after the menu closes: `GetPos x`, `GetPos y` of the enemy (`prid` it), the
   player's position, and `GetDetected player`, `IsInCombat`, the sneak word.
4. Repeat with an enemy in Combat that lost sight of the player (`[DANGER]` turned to
   `[CAUTION]`) just before the wait.

Report: the distance from the enemy to the player before and after the hour, whether it is
still searching (`[CAUTION]`) or fighting right after, and whether it went back to where it
stood before the alert.
