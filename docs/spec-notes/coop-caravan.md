# Caravan between two players (co-op)

NVForever's own addition to the co-op interaction wheel (`engine/nvf-play/src/coop_social.rs`):
Play Caravan, the card game of `docs/spec-notes/caravan.md` against another player in the
session instead of a character. The original game has no such mode, so everything below is
design unless it says otherwise; the rules of the game itself are the single-player ones.

## 1. Asking

- The wheel (E on another player in reach) has a third slice, Play Caravan, after Duel and
  Trade [design]. Duel is at the top, Trade lower right, Play Caravan lower left; keys 1 to
  3 pick.
- The slice stays on the wheel, greyed with a short reason, while the player owns fewer
  than the minimum deck (30 cards: `fnv_game::caravan::MIN_DECK`, the same rule that makes
  the single-player menu refuse) [design; the 30-card floor is [documented] in
  `caravan.md` §4].
- The other player gets the wheel's Y/N prompt ("would like to play Caravan"). A player
  with too few cards declines by itself and sees the single-player refusal line [design].
  A player already in a duel, a trade or a game declines by itself, as for the other
  invitations [design].

## 2. The stake

- Both games open the Caravan menu at its bet screen [design].
- Every stake starts at 0 caps, and Accept at 0 plays an unbetted game with no pot
  [design: bets for player games start at 0, in case nobody wants one].
- The inviter proposes a stake. The other player matches it (Auto Match, then Accept),
  raises it (a new offer the inviter then matches), or leaves [design]. The most is what
  the poorer of the two holds in caps, Raise steps by a tenth of that (as the single-player
  bet steps by a tenth of the bid) and nothing is accepted before both players' caps have
  been told [design]. Only caps are staked: notes and Legion coins are not [design].
- The inviter alone decides: the stake is agreed when its last offer and the other's are
  equal, and it tells the other game the value, so both games take the same figure even
  when offers cross on the wire [design].
- Each game moves only its own player's caps. A stake is taken from the player when its
  deck is sent to the other (Play Caravan on the deck screen); on a win the game pays its
  own player its stake back and the other's, so both inventories agree. Leaving or
  forfeiting after that loses the stake; leaving before the other's deck came gives the
  stake back [design].
- The inviter's announcement of the agreed stake is taken only if it is a stake this player
  itself offered and both can pay; any other is just an offer. A win pays the winner's own
  held stake and the loser's, never more than this game held nor the caps the other said it
  had. All sums saturate; none wraps or goes negative [design].
- Both giving up at once (each game's Quit crossing the other's, or both leaving the deck
  screen with stakes held) is a draw: each takes its own stake back [design].

## 3. The game

- Each game sends its deck (card forms) to the other when it is built; the game is dealt
  when both are in. Both deal from a seed made of the session's nonce, the inviter's deck as
  side 0; the other game turns the sides round so each sees itself as the player, and the
  player who was asked moves first, as the character does in the single-player game
  (`caravan.md` §5) [design; the character's first move is [observed]].
- Each game sends its own moves, in the sender's frame, and the receiver turns the sides
  round before it plays them where the opponent's thinking would be. A move the rules refuse
  is refused and logged, never played [design].
- The end rules are the single-player ones: two of the three caravans sold, a side out of
  cards, or giving up. A tie in the sold range (21 to 26) sells neither caravan
  [documented: `caravan.md` §5].
  Both games reach the same result from the same moves; the test of the engine plays
  scripted games from both sides to prove it [design].
- The deal is tried every frame, so it happens whichever came last: this player's Play
  Caravan or the other's deck. A move heard before the deal is kept (at most four) and
  played right after it [design].
- Leaving, forfeiting (Cancel twice), the other player leaving the session, or a lost link
  tells the other game, which wins. A link lost looks the same from both ends, so the one
  whose own session dropped (a guest that lost the host for ten seconds, or a game out of
  the co-op session) is the one who forfeits [design: as the duel's].

## 4. The wire

Messages ride the social action table (`coop_social::wire`, under 1024 bytes each):
a deck in pages of at most 200 cards (4 bytes a card), a move (kind, card, side, track, and
the card it goes on), the caps and the offered stake with the inviter's agreed flag, and
the existing Quit for leaving [design]. A message that does not parse is dropped.

## 5. Not done

- Records against a player are kept for the sitting only; they do not enter the saved
  per-opponent records or the Caravan statistics [design].
- A game against more than one other player is not made (the stake logic is for two).

A lost link also sends the forfeit (harmless when the link is dead), and the host ends the
game when its mate's link has stayed lost for the same ten seconds [design]. The host's
check of a move places no bound on the caravan position (the rules have no longest caravan),
and only the inviter may announce an agreed stake [design].

## Hardening notes (2026-12-02)

- A deck whose cards this load order has no record of, or that holds fewer than a deck needs, is
  treated as that player giving up [design]. The two games deal from the same seed and have each
  other's decks, so either client can work out the other's hand and draw order; that is how a
  lockstep game of this kind works and the host does not hide it [design].
- A player whose caps fell below the agreed stake between the bet screen and Play Caravan cannot
  send the deck until they hold it again; the stake is held in full or not at all [design].
- When the host's link is lost during a game between two guests, neither can tell which of them
  lost it, so both forfeit and both stakes are lost [design]. Refunding both would let a player
  drop the link on a losing game and keep the stake while the other wins, so the loss is kept.
- A leave of the other more than five seconds after this player's own is not a crossing one: the
  stake of the one who gave up first stays lost [design].

## The wheel's picture

The Caravan slice of the interaction wheel shows `Interface\Icons\PipboyImages\Items\item_caravan_deck.dds`
[observed: `Fallout - Textures2.bsa` file listing, FNV 1.4.0.525, 2026-12-03: the file is there, beside
`item_caravan_lunch.dds`]. It is not read from an item record at run time; nothing is drawn when the load
order has no such file.
