# Arm wrestling (NVForever's own bar game)

The original game has no arm wrestling. It is NVForever's own game [design], one of the
Extra co-op games (`engine/nvf-play/src/extra_games.rs`: off by default, the host's choice for
the whole party), so almost everything here is a design choice, tagged so. Tags: `[design]`
a choice made here, `[observed: <source>]` something read from the game's records or seen in
game, `[hypothesis]` a guess that play should confirm. Numbers live in the code and are tuned
by play; this page records the rules and what they stand on. It adds no game data.

## 1. The rules (`crates/fnv-game/src/armwrestle.rs`)

- **The bout.** A meter from -1 to +1 starts at 0. A countdown of 3 s in which taps do
  nothing, then at most 30 s of pulling; the meter reaching an end, or the time running out
  with the meter leaning one way, decides it (dead centre: more taps, then the side that sat
  first) [design].
- **Taps.** Each tap of the tap key (Jump's) pushes the meter 0.04 its way, times the tapper's
  Strength factor [design]. Two sides tapping at one rate hold it still; the faster one wins
  ground at the difference of the rates [design].
- **Strength is the smaller part.** The factor is 1.0 at Strength 5 and moves 0.15 for every
  5 points (0.88 at 1, 1.15 at 10), the Strength clamped to 1 to 10. Tapping 15 % faster beats
  any Strength gap of 4 or less [design: a game of hands, not of a stat].
- **The opponent's taps.** An NPC taps at 6 a second at Strength 5 and a quarter more or less
  for each point, its gaps uneven by 30 % from a seed, so a player tapping steadily at 7 or
  more beats an average one [design].

## 2. The table (`crates/fnv-game/src/armwrestle_table.rs`)

- **Where.** A plank workbench with two chairs, one either side across its narrow end, in the
  Prospector Saloon's back hall, made when the cell loads and only while the Extra co-op games
  are on [design]. The workbench is the Fort's plank workbench record, the chairs the game's
  diner chairs (the base forms are named in the file) [observed: `fnvtool esm decode --edid` on the STAT and FURN
  records]. The spot, heading and scale are chosen so a seated body's thighs clear the battens
  under the top and the top clears the ledge of the wall behind it [design, with the collision
  read observed: `fnvtool phys cell`]. The chairs stand nearer the table than the game sets
  its own (35 from its centre) so that the wrestlers' arms meet over it [design].
- **The gate.** With the games off the table is not made; one a save kept is disabled (not
  drawn, not solid, not offered). Turned on, it is enabled again, or made. A player seated when
  they go off is stood up; a host drops every message of the game from a guest; no view is sent
  [design].
- **The opponent.** The Goodsprings Settler, who sits at the bar all day and sleeps from 22:00
  for eight hours [observed: `fnvtool esm decode --edid GSSettlerCM` (NPC_), `--edid GoodspringsSettlerSaloonPackage` and `--edid GSSettler04SleepPackage22x8` (PACK)]. He has no quest of his own, so a
  minute at the table takes nothing from the game [design]. A player who sits on a chair with
  nobody across is joined by him when he is about; he walks to the chair on the navmesh and
  sits through his AI (`RefExtra::seat_override`, read by `fnv_ai`), stays where he stands up
  for 9 s, then walks on with his own package [design].

## 3. The screen (`engine/nvf-play/src/armwrestle.rs`)

- Sitting down opens a card that waits for the opponent. The tap key starts the bout once he
  sits; any movement key but Jump gets the player up (a game played from the seat has the
  keys, `PlayerSeat::game`) [design]. The game stays in play under it so the world goes on.
- A score panel with taps and Strength, one centred prompt and a meter under it; a win shows
  the Strength highlight, then a leaderboard; the player gets up a moment after [design].
- The view goes to third person over the shoulder and the player's own body wrestles
  (`engine/nvforever/src/armwrestle_arm.rs`, `armwrestle_free_arm.rs`, `armwrestle_view.rs`):
  elbows planted on the top, hands clasped, the forearms turning with the meter, the loser's
  hand going down on the win [design]. No clip the game or a mod has is arm wrestling, so the
  arms are posed by code over the seated pose.
- After the bout (`engine/nvforever/src/armwrestle_end.rs`) the winner cheers and the loser
  looks beaten, the camera stands in front of the pair, then the screen fades through black
  back to the player's view [design]. The cheer and the beaten clip are the game's own idles
  [observed: `fnvtool esm decode --edid` on the IDLE records]; which idle reads as "beaten" is a choice, the base
  game has none named for losing [design].

## 4. Co-op (`engine/nvf-play/src/armwrestle_coop.rs`, `engine/nvforever/src/coop/arm.rs`)

- **The host decides.** The host's game keeps the one match and sends it to every guest as a
  view on the players' actions (game byte 15): at once, up to ten a second, while it changes
  and about once a second while it does not. A guest sends only its seat, its running count
  of taps and its leaving, and asks for the opponent once it sits alone [design].
- **The host's checks** on every guest message: the games are on; the message reads; the table
  is the saloon's key; a chair is 0 or 1 and not one another guest holds; taps, a call for the
  opponent and a leave only from a guest the host saw sit (and not silent for 10 s); a running
  count of taps no larger than a hand taps in a whole match (16 a second); the match itself
  is never a guest's to send; 14 messages a second at the most [design]. Beyond that the host
  counts a guest's taps no faster than a hand taps (16 a second, a burst of 8) [design].
- **Everyone sees the same arms.** The wrestlers' bodies are seated on each game's own chair of
  their side, and the others in the saloon see the match's meter at the top of the screen
  [design].
- **Two players** on the two chairs wrestle each other; a player alone asks for the Settler.
  Getting up loses a match under way; sitting again after a match asks for another [design].
