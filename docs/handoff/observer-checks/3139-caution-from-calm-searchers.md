# Does the sneak word say CAUTION for an actor searching for the player that would not attack it?

Priority: P2
Needs: a person at the keyboard, screenshots; a save near Unaggressive creatures (the
ravens by the Mojave Pit Stop, `VCrTier0Raven`), and one near a hostile that has just
lost the player
Spec: #3139, [hud.md](../../spec-notes/hud.md) §9 (the sneak word),
[dead-on-spawn.md](../../spec-notes/dead-on-spawn.md) §4.1

Ours since #3139 [design]: `[CAUTION]` (and the level-up menu's wait) counts only actors
in Alert or Lost with the player among their threats or alarms that are alive, enabled,
have their AI running (not SetActorsAI 0 or `tai`), are no fixture or combat-disabled
actor, and would attack the player at their last settle (`Game::searches_for_player`). The
player's log on #3139 showed two Unaggressive ravens in Lost with the player as their
target, carried over in the save, holding `[CAUTION]` and the level-up menu [observed:
the issue's log, dead-on-spawn.md §4.1].

In the original, sneaking each time:

1. Shoot near (not at) a raven so that it flees or searches, then stand hidden at a
   distance: write down the word while it is alarmed and whether the level-up menu (with
   enough experience) opens.
2. Hit a raven once (it then has a reason to be hostile), break line of sight: the word
   while it searches.
3. With a hostile that has just lost the player (CombatToLost), use `tai` in the console:
   does the word go from `[CAUTION]` to `[HIDDEN]` at once?
4. Same, with `prid <that actor>` then `disable`: does the word change at once?

Report the word at each step (screenshots), and the time it took to change.
