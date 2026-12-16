# Co-op social layer

The things players do with each other in a co-op session, on top of the network core
([coop-net-core](coop-net-core.md)) and world sync. Nothing here runs outside a session,
the emote wheel and pings included: in single player Emote and Ping do nothing (owner
decision 2026-11-28, #4875; `nvf_play::coop_tables::Tables::in_session`). Single player
is unchanged. Duels and trade are accepted as described below (same ruling). Every choice
below is NVForever's own [design] unless a line says otherwise.

The players' actions are reliable items of kind `nvf_coop::action::ACTION` (0x40), after
shared progress's 0x30-0x3F; legacy protocol 141 introduced them.

## Actions: how the games talk

- An **action** is a short message one player's game sends to the others: an invitation, a
  duel's signal, a trade's offer, a ping, the NPC a player is talking to. It rides the
  reliable stream as one item of kind 0x40, `nvf_coop::action::ACTION`. So every action
  arrives once and in order, and needs no new network message.
- Its layout, little-endian:
  - the kind byte;
  - a `game` byte naming the blob's layout;
  - the sender (255 from a guest);
  - a `table` (u32): whom or what the action is for;
  - the blob, at most 1024 bytes.
- **A guest's action** goes to the host. The host's guard checks it first (below), then the
  host stamps the sender's id on it. The host's game takes it and passes it on to every
  other guest (nvforever `coop/social.rs`). The sender byte a guest writes is never read.
- **The host's own actions** go to every guest. Every game gets every action and takes the
  ones for it (`nvf_play::coop_tables::Tables`).

### The host's checks (guard rules)

`nvf_coop::action::Actions` is a guard `Rule` for the item kind `ACTION`. In order, it:

1. parses the item;
2. requires a sender the host knows;
3. requires a `game` this build registered;
4. applies a token bucket per guest and per game;
5. runs the game's own check (nvforever `coop/social.rs`, `host_rules`).

A refused action is dropped and counted (`Session::guard_stats`). A guest's state is checked too: its emote is one of this build's catalog, in a phase there is (`coop/social.rs`, `EmoteBounds`). The game checks:

| game | rate (burst, per second) | check |
| --- | --- | --- |
| 7, the wheel's messages | 24, 12 | The blob reads as a wheel message. Its table is another player's id, not the sender's. An invitation carries the sender's own nonce (its id in the top 4 bits), at most one a second. Every other message names a duel or trade between the sender and that player that the host saw begin (it keeps at most two per inviter, the host's own included, and a new one forgets only that inviter's oldest); a thrown body's names one the sender is in. A duel's countdown is 2 to 7 s, its winner one of its two players or nobody, a thrown body's speed within 1000 units/s on each axis. A trade's items are ones a player can carry, their condition 0 to 1 and their mods in slots the item has; its counts at least 1, its prices 1 to 99,999 caps (0 declines), and a count times its price at most 2,147,483,647. A sale's groups of units add up to its count, each in the same bounds (magazine at most 4096, an owner the host knows). |
| 10, a ping | 4, 1 | The blob reads as a ping, for everyone. Its place is a cell or worldspace of the host's load order. Its point is within 30000 units of where the guest last stood. |
| 40, the NPC talked to | 4, 2 | Table 0, one reference: 0 (none), or a placed actor of the host's load order within 20000 units of where the guest last stood. |

## The interaction wheel (`nvf_play::coop_social`)

- Looking at another player in reach shows **Interact**. E opens a wheel in the weapon
  wheel's style with two slices: **Duel** on the left and **Trade** on the right.
- Picking a slice asks the other player. They answer with Y or N; Enter and Esc work too,
  and on a controller the buttons are Y and X. The prompt names the sender. An invitation
  lapses unanswered, and a busy player declines it without being asked.
- **Duel**:
  - Pistols only, and only with room: outdoors, with an open line around the challenger.
  - Both turn their backs a few steps apart, and a hidden countdown of 2 to 7 s holds both
    still.
  - An orange sweep (VATS mode's look) is the signal to draw. Each game judges its own shot
    against the other's body, and the challenger's game says who landed first.
  - No damage is done: the host drops hits on the opponent while the duel lasts. The loser is
    knocked down and thrown back in its own game; the others see it lying through its ordinary state, not thrown the same.
  - A duel ends when either player goes. There is no stake (that is the minigames' piece).
- **Trade**:
  - Each player browses what the other carries and asks for items, on the barter menu's
    screen.
  - The owner prices each item asked for, and the asker buys for caps.
  - The caps are held until the owner answers, and given back if the owner cannot sell.
  - An item is asked for, priced and bought by its barter-menu row: a weapon or armour at
    one condition, with one set of mods. A damaged weapon and a sound one are two rows. What
    the owner hands over leaves its inventory as it is kept there (condition, mods, the
    magazine a weapon was put away with, the owner) and arrives the same, as a single-player
    transfer between inventories does; the buyer holds what arrives to bounds (a condition 0
    to 1, the weapon's own mod slots). An empty magazine (0 rounds) is a magazine, not no
    data, in the trade's messages and in a drop alike.
  - Each buy carries a deal number the buyer makes once; the owner settles a deal once (a
    resent or replayed buy is ignored, not answered), the buyer takes a sale or a refusal
    only for the deal it names, and the host passes a buy's deal once. A double press is not
    a second buy.
  - The count asked for can go down to 0: nothing moves and nothing is paid. A row asked
    for (not one bought) is withdrawn, and the owner is told with a request of 0 so its
    screen stops showing the ask.
  - The host forgets a session's deals when a session new to it starts under that nonce (a
    guest that left co-op counts its nonces and deals from the start again); it forgets the
    oldest deals first. The owner checks a sale as the host's rule does (groups add up, in
    bounds, mods in the weapon's slots, a known owner) before the units leave, so a sale
    the host would drop is refused, not half done.
  - A player's pickup of another's dropped item is the host's to decide: the game's own
    pickup puts it in the guest's inventory, the guest takes it out again and holds it, and
    the host's answer (`Loose::Granted` to the one that was first, `Loose::Refused` to any
    other) puts it back or drops it, so two players grabbing one item leave it with exactly
    one. The units held go back in when the host does not answer in 30 s or the link goes;
    a refusal for nothing held takes exactly the units it names, none if there are none; a
    pickup in the frame the host's word that it took the item arrives is asked of the host
    like any other. Negotiated games require feature 7761 revision 1 (see coop-net-core.md).

## One conversation per NPC (`nvf_play::coop_talk`)

- Each game tells the others which actor its player is talking to (game 40), again every
  few seconds while the talk lasts.
- An NPC in another player's conversation offers no second one: E says "Wait for <name>"
  (`activate.rs`, `Action::HostOnly`).
- While the talk lasts only the players' hits hurt it (`fnv_game::combat::talk_guard`).
  With the host's setting **Players can kill NPCs in conversation** off, nobody's do.

## Name tags and pings (`nvf_play::world_marks`, `safe_zone`)

- Name tags show the other players' names over their heads, through walls. They fade between
  two distances (settings; both distances are lists of seven).
- A ping (Ping, unbound until the player binds it) marks what is under the crosshair for
  every player:
  - a diamond, the distance and the name;
  - fainter away from the crosshair, and kept at the screen's edge when off screen;
  - heard from its direction.
- Marks stay off the HUD's own pieces (`safe_zone`).
- Outside a co-op session Ping does nothing (owner decision 2026-11-28, #4875).

## Emotes (`nvf_play::emotes`, nvforever `emote_play.rs`)

- Animations of the base game's own idles, played on the player's body for every player to
  see. The player's state carries the emote (`PlayerState::emote`).
- Holding Emote (unbound until the player binds it) opens a wheel of eight slots. The slots
  start as a default eight and are kept, one emote key per slot, in `emote-slots.txt` in
  NVForever's home. A screen to choose them is not part of this piece.
- A DLC's clips play only with that DLC loaded. No mod's clips are read.
- Only in a co-op session (owner decision 2026-11-28, #4875): in single player Emote does
  nothing and the wheel never opens; a session ending closes the wheel and ends the emote
  playing. Smoke: `emote-wheel-hosted` (a hosted lobby) and `emote-wheel-single-player`.

## Explosions (`nvf_coop::repl::Blast`, nvforever `coop/replication.rs`)

- [design] Every player's game shows and sounds a blast the others caused: a projectile's, a
  throw's or a charge's (item kind 0x13, net `VERSION` 150), so a grenade or a missile
  that goes off in one game is seen and heard in all. Damage is not part of it: it already
  reaches the host's world as hits.
- [design] A guest runs none of the host world's scripts, so a script's blast (a
  `PlaceAtMe` of an explosion, which has no cause) exists only in the host's game. The
  host shares it like any other. [observed: FalloutNV.esm] The Boomers' artillery at Nellis is such a
  blast: the field's script (`NellisArtilleryScript`, SCPT 0x000FF29C) places the effect
  activator `FXNellisArtilleryStrike01` (ACTI 0x0016657C), and the script written for that
  activator (`FXNellisArtilleryStrikeScript`, SCPT 0x0016657D) places the explosion record
  `NellisArtilleryExplosion` (EXPL 0x001011C3) with a `PlaceAtMe`, so the blast has no
  cause actor. Read with the project's own tool: `fnvtool esm inventory
  <Data folder>/FalloutNV.esm` for the EditorIDs and FormIDs, then `fnvtool script decompile --schema
  schemas/fnv <Data folder> FalloutNV.esm --form 0x000FF29C` and `--form 0x0016657D` for
  which records each script places (issue #6189). The shell's flight is not part of this item.
- Authority: the host sends every blast its own simulation makes (its player's, its NPCs'
  and its scripts'). A guest sends
  only the blasts its own player caused. The host checks a guest's blast (the position
  finite and within 30000 units of the guest's feet by its last state, an explosion
  record when the host knows its forms), shows it and forwards it to the other guests,
  never back to the guest that sent it. A game that receives a blast only shows it
  (`ExplosionFx.own` false) and does not send it on.
- Limits: a guest's blasts are rate-limited by the host's guard to a burst of 24 and
  12 a second (a volley or a thrown handful, each with a water splash beside it).
- A placed mine goes off in the host's world alone, so its blast is sent like any other. For a guest's stand-in, the host trusts the guest's own clamped Explosives skill and Light Step flag (`Trap::Skills`, `CoopSkills::clamped`) rather than verifying them as a cheat check, since a guest's character is its own [design].
- Known limits: destructibles' stage blasts and gas clouds' blasts stay in their own
  game, as they do outside co-op: each game runs the destructible stages its own shots and
  fires cause (nothing replays them), so sharing a stage blast would show it twice. The missile and Meltdown legs are covered by unit tests only.
- A guest's Meltdown: the guest's stand-in holds no perks, so the guest's state carries
  `more_flag::MELTDOWN` (0x10, net `VERSION` 162) while its player has the perk. For an
  Energy Weapons kill by that guest the host gives off one Meltdown explosion at the killer's
  place and sends it to every game like any other blast.
- Single player is unchanged: `ExplosionFx.shared` only gates sending.
- No smoke scenario: the test guest (`NVF_COOP_TEST_GUEST`) has no window and causes
  nothing, so a hosted lobby can reach only the host's send (`replication: an explosion ...
  goes to N guest(s)`), not a guest's send or either game showing a blast. The pieces are
  unit-tested (the guard's rate, `check_blast`, which blasts are shared).

## Settings

Gameplay > Co-op: `name-tags`, `name-tag-near`, `name-tag-far`. All three are greyed while the
Co-op switch is off. Their entries are in [settings-reference](../settings-reference.md).

## The Lobby menu (pause menu)

With Co-op on, the pause menu has a **Lobby** entry between Co-op and Photo Mode (the same
condition as the Co-op entry: the Co-op switch is on), also for a guest in a lobby. It opens the Lobby
menu (`crate::lobby::Mode::Options`; smoke `coop-lobby-page`, `coop-lobby-settings-page`), one menu
with three tabs; Back closes it to the pause menu. The Co-op screen has no Lobby button. What is on each tab is a row of the table in
`nvf_play::lobby_settings` (one place to add a setting):

- **Gameplay** (the host's): friendly fire (off by default), players can kill NPCs in conversation
  (`kill-in-conversation`), the difficulty lock, asking before players join.
  The difficulty lock (`difficulty-lock`: Off, the five levels, or Custom; Off by default) applies the host's level to every
  player while a session is open: every player's own Difficulty rows, the host's too (the host owns the lock instead), are greyed and the lock's level is handed to the game
  each frame, and the player's own choice returns when the lock is Off or the session ends (single player is never locked). While the lock is Custom, the host's own three Custom rows (shown while its own level is Custom) stay editable: they are the numbers it sends; a guest's stay greyed.
- **Progression**: a guest's own switch, Quest Sync (and its Questlines): whether the host's quest progress
  also counts in the guest's own save (`quest-sync`; a guest in a lobby with a character has it as the Quest
  Sync button, the same answer). It does nothing for the host of an open lobby and is greyed there. The rest
  of Progression is the host's (party mode is on the Social tab, as a host row of its own, which does not need the
  guest's switch).
- **Social**: **Emotes** (the wheel's eight slots, a slot then its emote, each player's own, kept in their
  home: `crate::emotes::EmoteSlots`; the list scrolls with the cursor (Up/Down, Page Up/Down, Home/End,
  the mouse wheel), marks the emote now in the slot "(this slot)" and any other slot that has an emote
  (choosing it swaps the two); one press assigns and returns to the slots, Back/Esc steps out one level),
  and the host's games options (extra co-op games). Future settings go here.

Who changes what: the host edits Gameplay, Progression and Social's games options; they are kept in
`coop-lobby.ini` beside `NVForever.ini` so they stay as they are after a lobby closes, and new lobbies start
from them (`nvf_play::lobby_settings`). A guest sees the host's values there, read-only and greyed with "Set by
the host." (sent in `Effect::Lobby`). A guest changes exactly two things, both saved in its own home the same
way: its progression switch (`coop-lobby.ini`) and its emotes (`emote-slots.txt`). Voice chat and the name
tags stay where they are (the Settings page). The rows that were Settings rows on main (killing in
conversation, asking before joining) start from their old `[Settings]` line, once.
- **Extra co-op games** (`extra-coop-games`, off by default): the host's switch for every game NVForever
  adds that the original does not have (player against player Caravan, arm
  wrestling, drinking; later table and wheel games). The host's choice counts for the party: the host sends it
  (`Effect::Games`, when it changes and when a guest's stream starts), a guest sees it greyed and its
  own game follows it, and it is back to its own row when the session ends. Each added game gates on
  `nvf_play::extra_games::enabled` or `on`: with it off, its wheel entry, table props and prompts do not
  appear, and the host refuses a guest's message for it. The original's games are never gated.
