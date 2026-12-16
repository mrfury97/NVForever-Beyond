# The drinking contest (NVForever's own bar game)

The original game has no drinking contest. It is NVForever's own game [design], so almost
everything here is a design choice, tagged so. Tags: `[design]` a choice made here,
`[observed: <source>]` something read from the game's records or seen in game, `[hypothesis]`
a guess that play should confirm. Numbers live in the code and are tuned by play; this page
records the rules and what they stand on. It adds no game data.

It is one of the Extra co-op games [design]: with the host's row off, the prop is not made
(a prop that was made is disabled), the bottle offers nothing, no stake page opens, no contest
starts, a game ignores every message of it, and the host drops a guest's. Turning the row on
or off is followed while the game runs.

## Rules (`crates/fnv-game/src/drink_contest.rs`, `drink_table.rs`)

- **Where.** A whiskey bottle on a $100 NCR bill on the Prospector Saloon's bar counter, at the
  end by the side wall [observed: the ALCH and MISC records behind the two items; the spot is a
  design choice]. Both are references the game creates under fixed numbers, so the bottle a
  player uses is the same reference on every screen; their collision is fixed where they stand.
  Activating the bottle opens the stake page [design].
- **The circles.** Each drinker keeps a small circle inside a larger target circle. Every few
  seconds (8 s at Endurance 5) the drinker takes a drink and the target shrinks to 0.85 of what
  it was, to at least 0.30 of the first target. A drinker whose circle is not wholly inside the
  new target when the drink comes passes out, as does one whose circle is outside the target for
  2.5 s running, or who gets up [design].
- **Pushes.** Random kicks of the circle, stronger and closer together with each drink, and a slow
  sway that grows; steered against with the mouse, a stick or WASD at up to 0.9 of the first
  target's radius a second [design].
- **Endurance.** One factor, 1.25 - 0.05 x Endurance (clamped to 1 to 10): push strength and sway
  times it, the time between pushes and between drinks divided by it. Endurance 10 against 1:
  pushes 37 % weaker, 60 % further apart, drinks 60 % slower [design].
- **Whom.** Alone, the two nearest people who may drink (not a creature, a child, a dead,
  knocked-out or fighting one); in co-op, the players who join [design].
- **The end.** The last one conscious wins the pot (the stake times the players; an NPC puts nothing in); two falling on
  the same tick is a draw and the stakes go back. The winner dances in a fixed, lit win shot; the
  others lie where they fell until it ends [design].
- **Deterministic.** Everything that happens to a slot comes from the contest's seed, the slot,
  its Endurance and the tick, never another slot's input, so every game runs the same contest
  and agrees with the deciding one [design].

## The stake and the invitation (`engine/nvf-play/src/drink_coop.rs`)

- **The stake** starts at 0 [design: nobody has to bet]; W raises it by a tenth of the player's
  caps, S lowers it. Each game takes its own player's stake when the contest starts and pays its
  own player: the winner the pot, a draw the stake back.
- **The invitation** is a few messages on the players' action bus [design]: `Invite` (the bottle
  and the stake), `Answer` (yes with caps and Endurance, or no), `Start` (the drinkers in slot
  order, the seed, the stake), `Cancel`, and during the contest `Steer`, `Leave`, `Snap` and
  `Over`. The player who started it decides the contest; the others' screens follow it. Nobody
  joined: the lone player's contest against the NPCs.
- **The host's checks** on a guest's message: a nonce under the guest's own id, a bottle the game
  made, a stake in range, answers only to the inviter and only a yes that covers the stake, a
  start only from the inviter naming only players who said yes, steering and getting up only
  from a drinker of a running contest (the tick not running back), snaps and the end only from
  the inviter, naming a drinker; a rate for every kind; and, with the Extra co-op games off, none
  at all.

## Where it is [design]

A contest's body animations (the drink itself) wait for a consume animation this tree does not
have; the message that asks for it is sent and nothing reads it yet.
