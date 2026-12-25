# Does the player stay where they stood while VATS plays its attacks?

Priority: P2
Needs: a save with a hostile in sight and a ranged weapon (a burst weapon too, if one is at hand); a melee enemy for question 4; a video or screenshots.
Spec: #8919; docs/design/vats-mode.md §11.9; docs/design/vats-classic.md §5; `engine/nvf-play/src/player.rs` (`vats_hold`, `VatsWatch`), `engine/nvf-play/src/vats_mode.rs` (`VatsMode::holds_player`)

NVForever now: while the classic style chooses targets, and while either style plays its attacks, the player stands where they stood unless a movement key is asked for: no glide from the speed VATS was opened at, no push from walking actors, no knockback, no travel from a ranged attack's clip; a melee attack keeps its approach and its swing's carry; a fall goes on [design; hypothesis for the fall]. Before, a player report had the player moving on their own during the attacks [observed: report R-FYJWPM6N].

In the original:

1. Open VATS at a sprint (or a run) and queue attacks: does the player stop dead on opening, or slide on? Is the player in the same place when VATS closes?
2. During the attacks, does an enemy walking or charging into the player push them aside?
3. During the attacks, does a blow that lands on the player (a power attack, an explosion) knock them back, or do they stand?
4. Open VATS in mid-air (at the top of a jump, or off a ledge): does the player hang, fall on, or land before the attacks play?

Report for each: a video or a pair of screenshots (opening and closing) with the player's position (the console's `player.getpos x` / `y`, which reads the game's own state).
