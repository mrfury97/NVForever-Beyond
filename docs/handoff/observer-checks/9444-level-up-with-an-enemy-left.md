# When does the level-up menu open with an enemy of the group still about?

Priority: P2
Needs: a person at the keyboard, video; a save close to a level-up near a small group of
one kind (giant ants, or three Fiends), and one with a companion
Spec: #9444, `engine/nvf-play/src/after_combat.rs` (module notes), #9443 (the group's own
state after a kill)

Ours since #9444 [design]: the menu (and the reputation box) waits until no drawn actor is
in the player's fight and 2 s of play have passed. In the fight: each actor that fights or
searches for the player, and each that would attack the player, stands within the alarms'
reach (9,216 units) and fights or searches for the player's companion, or was called by an
ally. A hostile that the fight never alarmed, or whose alarm ran out, does not hold it.

In the original, earning the level with the kill each time:

1. Two enemies fight the player; kill one. Does the menu open while the other fights?
2. Kill one while the other has not seen the player (log IsInCombat and GetCombatTarget on
   it): does the menu open, and how long after the kill?
3. As 2, but stay hidden until the other gives up its search: when does it open?
4. With a companion: the enemies left fight only the companion. Does the menu open?

Report for each the seconds from the kill to the menu and the other enemy's IsInCombat then.
