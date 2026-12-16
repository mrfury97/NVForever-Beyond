# Luck at the casino games (blackjack, roulette, slots)

How the player's Luck bears on the Strip's casino games (#6600). Rules: `fnv_game::casino`
(`luck_tilt`, `luck_redraws`), `fnv_game::roulette::spin_with_luck`,
`fnv_game::slots::spin_with_luck`, `fnv_game::blackjack::Table::luck_tilt`; the menus read
the player's Luck as they open (nvf-play `roulette.rs`, `slots.rs`, `blackjack.rs`).
The games themselves: [blackjack.md](blackjack.md), [roulette.md](roulette.md),
[slots.md](slots.md).

Sources: FalloutNV.esm and the nine other base masters (the CSNO records, GMSTs, LSCR, MESG,
AVIF and script records, read with `fnvtool esm decode`, `fnvtool esm inventory`,
`fnvtool script decompile` and a plain search of their text), the GECK wiki (owner's
export). Nothing here comes from the executable.

## 1. What the data says

- **Luck influences the games, slightly.** The Luck loading screen (LSCR
  `LuckLoadScreen09` 0x0002B39D) says that Luck raises the skills and the critical chance,
  and that it also has a small effect on how gambling games turn out [observed:
  `fnvtool esm decode --edid LuckLoadScreen09`, FalloutNV.esm LSCR 0x0002B39D, its DESC].
  It is the only text in the ten base masters that ties Luck to gambling [observed: a
  search of their strings for Luck beside gambl/casino/blackjack/roulette/slot/odds]. A
  second loading screen, `CasinoLoadScreen01` (LSCR 0x00166D7B), says the casinos turn
  away players who win too much at the tables [observed: `fnvtool esm decode --edid
  CasinoLoadScreen01`, FalloutNV.esm LSCR 0x00166D7B, its DESC], which is the ban at the
  max winnings (blackjack.md §4), not a rule of play.
- **The Luck description does not mention it.** AVIF `AVLuck` (0x000003EE) describes
  Luck as raising the skills and the critical chance, and nothing more [observed:
  `fnvtool esm decode --edid AVLuck`, FalloutNV.esm AVIF 0x000003EE, its DESC].
- **No game setting.** No GMST of FalloutNV.esm names Luck with the casino games, and none
  names casino, gambling, blackjack, roulette, slots, chips, decks, bets or payouts; the
  only Luck GMSTs are the skill and critical ones (`fAVDCritLuckBase`, …) [observed:
  `fnvtool esm inventory`, the GMST Editor IDs].
- **No field of the casino record.** CSNO DATA holds the shuffle share, the blackjack
  payout, the reel stops, the decks, the max winnings, the chip, the winnings quest and the
  soft-17 flag (blackjack.md §2) [documented: schemas/fnv/objects.json, from xEdit;
  observed: all five casinos decoded]; nothing about Luck. The CHIP records are items; CDCK
  and CCRD are Caravan's decks and cards.
- **No script.** The four scripts of FalloutNV.esm that read or set Luck are not the
  casinos' (`GetActorValue Luck` once, `GetPermanentActorValue Luck` and `ModActorValue
  Luck` once, `SetActorValue Luck` three times) [observed: `fnvtool script decompile`]; the tables' and machines'
  scripts only open the menus (blackjack.md §1, roulette.md §1, slots.md §1).
- **The help messages say nothing of Luck.** `HelpBlackjack`, `HelpRoulette` and
  `HelpSlots` explain the rules; blackjack's says the dealer makes no choices of its own
  and always plays by the rule shown on the table, slots' that each reel stops at random
  [observed: `fnvtool esm decode --formid`, FalloutNV.esm MESG 0x00172094-0x00172096, their
  DESC].
- **The GECK wiki** export has no page on Luck and no casino page mentions it
  [observed: a search of the owner's export, 2026-12-09].

So the data settles **that** Luck counts and that the effect is slight; **how** and **how
much** are not in the data files [hypothesis from here on, until the observer check of §7].

## 2. Before #6600

The games drew from the generator alone: an even shoe, an even wheel, even reels [observed:
code on main at b80afca31]. Luck had no effect, against §1.

## 3. The tilt

- One number per Luck, the **tilt**: (Luck − 5) × the step, Luck held to 1-10 (the range
  the game calculates S.P.E.C.I.A.L. with [documented: GECK wiki GetThresholdedActorValue]).
- **The step is 0 until the observer check answers** (§7): Luck is read and logged as each
  menu opens, and nothing is tilted. The owner's ruling (2026-12-11, PR #7089): how much
  Luck tilts the games is a value for the original to answer, so none is shipped until
  observer check 6600 measures it (`fnv_game::casino::LUCK_TILT_PER_POINT`). The figures in
  §4-§6 are the mechanism's tests, with a step of 0.02 made up for them (Luck 10: +0.10,
  Luck 1: −0.08), not the game's.
- A positive tilt is the chance that an outcome **against** the player is drawn once more;
  a negative tilt the chance that one **for** the player is. The second draw stands, good
  or bad [design].
- Luck 5 plays exactly as before: the generator is not even rolled for the tilt, so every
  seeded test and smoke run at Luck 5 is unchanged [design].
- The current Luck counts (drugs, apparel and perks that raise it too), read as the menu
  opens; the menu stops the game, so it cannot change during play [hypothesis].
- The test aids' forced outcomes (`NVF_PLAY_TEST_*`: stacked cards, a forced pocket, a
  forced line) are never drawn again.

## 4. Roulette

A pocket that loses the player chips over all the bets on the table (net below 0) is spun
once more with a positive tilt's chance; one that wins chips (net above 0) with a negative
tilt's. A spin that breaks even is kept. Red alone (18 in 38, 47.4% straight) wins about
49.9% at Luck 10 and 45.4% at Luck 1 (`fnv_game::roulette` test
`luck_tilts_the_wheel_slightly`, the tests' made-up step) [design].

## 5. Slots

A line that pays nothing is spun once more with a positive tilt's chance, a paying one with
a negative tilt's. With the shipped reels (each symbol 1 in 7) a paying line comes 16.0% of
spins straight, 17.4% at Luck 10, 15.0% at Luck 1 (`fnv_game::slots` test
`luck_tilts_the_reels_slightly`, the tests' made-up step) [design].

## 6. Blackjack

The cards come from the casino's shoe, and a Luck redraw keeps the shoe whole: the card
just drawn goes back among the cards not yet dealt at a random place and the next one is
taken in its stead (`Shoe::draw_again`) [design].

- With a positive tilt, a card that would bust one of the player's hands (a hit, a double,
  a split's second card) is drawn again with the tilt's chance.
- With a negative tilt, a card that would bust the dealer is drawn again with the tilt's
  chance.
- Nothing else changes: the deal, naturals, the dealer's rule and the payout are the
  casino's (blackjack.md §3). Over 60,000 rounds of hit-under-17 the player's return rises
  with Luck by under 6 chips in 100 from Luck 5 to 10 (`fnv_game::blackjack` test
  `luck_tilts_the_shoe_slightly`) [design].
- A shared (co-op) table plays straight: one dealer deals for every seat [design].

## 7. Open

- How the original applies Luck, and how much: observer check
  [6600-luck-at-the-casino-games](../handoff/observer-checks/6600-luck-at-the-casino-games.md)
  measures win rates at Luck 1 and Luck 10 for each game. Until then the step is 0 (§3).
  When it answers, set the step from it and replace §3-§6
  with what it measured, or, if Luck shows no effect there, keep §3-§6 as a design choice
  following the loading screen's words and say so here.
