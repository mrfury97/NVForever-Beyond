# Co-op: a guest's quest progression sync, and questlines to sit out

[design] A co-op guest chooses whether the host's quest progress also counts in its own
save, and can sit out whole questlines: for example, share the main story up to Benny and
the Platinum Chip, then keep Mr. House's quests out of its own save. Turning sharing off,
or sitting a line out, while a shared quest is part way through warns first. It builds on
joint progression (`docs/design/coop-shared-progress.md` §3).

Code: `crates/fnv-game/src/coop_questlines.rs` (the lines, the guest's choices, the checks),
`coop_joint.rs` (the host's offers), `engine/nvf-play/src/coop_progress.rs` (the guest's
filter, the choices sent to the host), `engine/nvf-play/src/lobby.rs` (the menus),
`engine/nvf-coop/src/progress.rs` (`Progress::JointChoice` carries the lines sat out),
`engine/nvforever/src/coop.rs` (the lobby's player list).

## 1. What the guest chooses

- **Quest Sync** (On/Off), in the guest's Co-op screen (pause menu › Co-op). It is the
  join question's answer (`coop_progress::CoopProgress::joint_ask`) kept: once a character
  has answered either way, the question is not asked again and the toggle changes it at
  any time, also mid-session. Until the screen that asks the question lands, the toggle
  (or `NVF_COOP_JOINT`) is how a guest answers.
- **Per host [design].** A guest that joined by online code has the host's proven key
  (the one the matchmaking service gave and the host answered with). The choice made with
  that host is kept under that key (`QuestSync::by_host`, hex, at most 64 hosts), and
  joining the same host again restores it without the question; the toggle changes it.
  A host not seen before is asked as above. A join by address has no proven key, so nothing
  is remembered. On joining, a corner line says whether sync is on with this host, and
  whether that was kept from the last visit. No wire change.
- **Questlines**, a sub-menu of the same screen: every line in §2, each "Synced" or
  "Sitting out". The sub-menu stays usable while sync is off (the choices wait for it).
- Both are saved **with the character** (`PlayerState::quest_sync`, carried by
  `coop::Character` like the claim ledger), so they hold across sessions, saves and hosts.
  Lines are saved by key (`"house"`), not by position, so a later table keeps old saves.

## 2. Questlines: how they are grouped and where they split

A line is a short list of **roots**, its split points (editor IDs [observed:
FalloutNV.esm and the DLC masters' QUST records, `fnvtool esm inventory`]), or a DLC
plugin. Everything else comes from the data (`coop_questlines::compute`):

1. **Roots** by editor ID.
2. **Families**: a quest whose editor ID is a root's plus a suffix (the timers, the
   support and fail quests: `VMQHouse` → `VMQHouse1`…`VMQHouse8`, `VMQHouseFail`,
   `VMQHouseLockdown`; `VMS46` → `VMS46Timer`). Where the root ends in a digit the suffix
   may not start with one (`VMS2` must not take `VMS20`). A quest named as another line's
   root is that line's, not a family member (`VMS29a`, Birds of a Feather, is Cass's).
3. **DLC plugins**: every quest of the line's master (`DeadMoney.esm` …).
4. **What they start**: a quest started (`StartQuest`, or `SetStage` to its first stage)
   by a member's quest script, stage result scripts or dialogue lines joins the line,
   to a fixed point. It never takes a quest that is a root, family or plugin member of
   another line, nor a quest that runs from the game's start (start-game enabled: the
   dialogue holders and timers every line touches).

A quest can belong to several lines (it is a root of each). It is **sat out when any of
its lines is**: the guest's own save never takes a stage it chose to keep out of.

The data's prerequisite reading (`coop_prereqs`) links only one base-game quest (VMS51 to
VMS05) [observed: `fnvtool coop prereqs` over the six masters], so it cannot group lines:
hence roots plus the start graph. `fnvtool coop questlines` prints the table for review.

| Line (key) | Roots, the split points | Notes |
|---|---|---|
| Main story: to Benny and the chip (`main`) | VCG02, VCG03, VMQ01, VMQTops | Back in the Saddle, By a Campfire on the Trail, They Went That-a-Way, Ring-a-Ding-Ding! The trunk every branch shares. |
| Mr. House (`house`) | VMQHouse (+family), vfreeformlucky38 | The House Always Wins (all eight and Lockdown/Fail), The Moon Comes Over the Tower. |
| NCR (`ncr`) | VMQ03a, VMQ05, VMQNCRFail, VHDKimballSpeech, VHDAssassinationDialog | You'll Know It When It Happens, For the Republic Part 2. |
| Caesar's Legion (`legion`) | VMQ02, VMQ03b, VMS35, VMQCaesarFail | Render Unto Caesar, Arizona Killer, Et Tumor, Brute? |
| Yes Man / Independent (`yes-man`) | VMQYesMan01 (+01a), 02, 03, Failsafe, Support | Wild Card. |
| (the four above) | vHDBattleController, VHDHouseBattle, VHDLegionBattle, VHDIndependentBattle, VMQ06, VMQEndStates (+family), VLegateShowdown | The Battle of Hoover Dam and the ending: listed under the branch it ends (VHDHouseBattle: House …) and the shared ones (Eureka!, Viva Las Vegas!, end states, the Legate) under all four, so they sync only when no branch is sat out. |
| Dead Money, Honest Hearts, Old World Blues, Lonesome Road, Gun Runners' Arsenal | their master | All of each DLC, main line included. OWB's implant quest stays each player's own (`coop_joint::PER_PLAYER`). |
| Brotherhood of Steel (`bos`) | VMS55 (+a, b) | Still in the Dark, Tend to Your Business, Eyesight to the Blind. |
| Boomers (`boomers`) | VMS23, VMS15, VNellisJack, VNellisInfestation, NellisSunshineBoogie | Things That Go Boom, Volare!, Young Hearts, Ant Misbehavin', Sunshine Boogie. |
| Great Khans (`khans`) | VMS45, VMS46 | Oh My Papa, Aba Daba Honeymoon. |
| The Kings (`kings`) | VMS19, VMS29 | G.I. Blues, Kings' Gambit. |
| Omertas (`omertas`) | VMS21 (+a) | How Little We Know, Bye Bye Love. |
| White Glove Society (`white-glove`) | VMS18 | Beyond the Beef. |
| Powder Gangers (`powder-gangers`) | VMS02 | I Fought the Law. |
| Goodsprings (`goodsprings`) | VMS16 (+b) | Ghost Town Gunfight, Run Goodsprings Run. |
| Companions: Boone, Cass, Arcade, Veronica, Rex, ED-E | VMS53, VCassCompanion + VMS29a, VMS54, VMS49, VMS24, vDialogueEDE | One for My Baby, Heartache by the Number and Birds of a Feather, For Auld Lang Syne, I Could Make You Care, Nothin' But a Hound Dog, ED-E My Love. |

The names and editor IDs are [observed] (the masters' FULL and EDID). Which quest belongs to
which faction or companion is [hypothesis], to check
with `fnvtool coop questlines`; editing a row of `coop_questlines::LINES` is the whole change.
Raul and Lily have no quest record of their own named in the masters (their quests live in
`VDialogueRaul` / `vDialogueLily`, dialogue holders), so they have no line yet. Quests in
no line follow the main toggle only.

**An example.** Main story synced, Mr. House sat out: Ring-a-Ding-Ding! (Benny,
the Platinum Chip) is `main` and keeps syncing; the first House quest is a `house` root, so
from The Moon Comes Over the Tower / The House Always Wins, I on nothing is taken.

**The base-game main story is shareable.** Joint progression alone keeps it host only
(`coop_joint::MAIN_STORY`). With the questlines it is offered like any other quest, so two
players can play the main story together and keep the same decisions in their own saves;
a guest that wants it host only sits out `main` and the four branches.

## 3. What a sat-out line (or sync off) means

For a quest whose lines are sat out (while sync is on), or every quest while sync is off,
the guest:

- claims no stage (the host leaves it out of the offer, and the guest turns down any that
  still comes: `StageResult` not taken), so its own save keeps its own stage and objectives,
  and takes no hand-outs (`Progress::Gift`, including plain hand-outs that name no quest
  when sync is off);
- with **sync off**, still takes the host's quest completion XP, caps, loose script XP
  (`Progress::Reward`), and the "Quest completed" line (`Progress::QuestEnded`, completed
  only — not "Quest failed"), each exactly once when the host gets them (`Game::coop_takes_quest_reward`);
  for a **sat-out line** (sync on), takes none of it (no quest XP, caps, hand-outs, or
  "Quest completed / failed" line);
- keeps the quest in its Pip-Boy list as the host's world shows it (it plays that world);
  a quest of a sat-out line (sync on) has "Sitting out: not shared with your own save"
  under its objectives instead of the shared line.

**Change from before:** turning sync off keeps the guest's own save free of the host's
stages, objectives and hand-outs while still giving the guest the host's quest completion
XP, caps, loose script XP and "Quest completed" line, each exactly once as the host gets
them. Sitting a line out while sync is on still skips all of it (stages, hand-outs, XP,
caps and completed/failed lines). Kill XP and hit credit are not quest progress and still
come.

Stages already claimed before the choice stay in the ledger and replay at the next load
of the guest's own save: they happened while it shared.

## 4. The warning

Turning sync off, or sitting out a line, while one of the guest's shared quests is part
way through opens a confirm box. "Part way" ([`coop_questlines::in_progress`]): the
character's ledger has a claimed stage of the quest (waiting or replayed), and the quest
is not completed or failed in its own game nor ended in the host's. The box names those
quests (in the line, for a line) and says they stay at their current stage in the guest's
own save and stop following the host; turning sync back on later only picks a quest up
again if no stage was missed (`coop_joint::check` continuity). Confirm or Cancel.

## 5. What the host sees

`Progress::JointChoice` carries the lines sat out (a bit per row of `LINES`; all players run
the same build). It is sent at join and again whenever the guest changes either choice.
The host's lobby list shows each guest's state: "(sharing quests)", "(sharing quests,
sitting out Mr. House, NCR +2)" (two by name, so six players fit the screen), or "(not
sharing quests)". The host's offers skip a guest for a
quest it sits out, and no presence is recorded for it.

## 6. Shared world state: what the guest sees

The host is authoritative over the world the guest plays in, so a sat-out line does not
change what the guest sees there:

- **In the host's world** the guest sees the host's choices as they are: NPCs the host's
  path killed are dead, factions are as hostile or friendly as the host's world has them,
  dialogue follows the host's quest stages. A guest that sat out House still meets a
  Lucky 38 that is open to the host. Nothing hides or alters this: there is one world.
- **In the guest's own save** nothing of a sat-out line arrives: no stages, so no stage
  scripts run on replay (the scripts are what kill, move, or set factions in the original:
  `SetStage` results), no rewards. Its NPCs are alive and its factions as the guest left
  them. Reputation already follows this (`coop_joint` §3.6): the host's reputation stays in
  the host's world, and the guest's own acts' reputation is kept for its own save only while
  a claimed quest is open, which a sat-out quest never is.
- **The guest's own acts in a sat-out quest** (it kills an NPC the host's quest wants dead):
  the kill happens in the host's world (world state), XP from the kill comes as kill credit,
  and its own save does not get the stage that kill sets. [design: the most reasonable
  reading of "sit it out"; the alternative, rolling a sat-out quest's world effects back in
  the host's world, would break the host's game.]
- **Picking a line back up**: claims resume only where continuity holds, so a guest that sat
  out House for three stages is told the host went on without it and the quest stays its
  own (the existing "unshared" notice).

## 7. The quest lines on a guest

[design] A guest shows "Quest added" and the objective-shown / objective-done lines for **every**
quest of the host's story, as the host's own game shows them, not only for the host's active
quest. The guest compares each quest entry of the story pages (`StoryEntry::Quest`) with the one it
had: the first shown objective gives "Quest added" and its objective, later changes give the
objective lines. Quest completed / failed keep their own message (`Progress::QuestEnded`, sat-out
lines excepted, §3). The quests heard before the story's first quest entry has come back unchanged twice (from its first return to its second is one full round of the host's pages, however long; the first may be a changed entry the host sent ahead of its round) are the host's old log and say nothing (`Shared::hear`); a host with no quest settles on its first entry coming back twice; the host's active quest keeps its own faster path (`QuestView`) and a memory of the lines shown (`story::untold`) keeps the two paths from
telling one line twice. Code: `engine/nvforever/src/coop/story.rs`.
A quest that ends or starts over (earlier stage, objectives gone) has its told lines forgotten, so
a restart is told again. When a quest's last objective and its end come in one page, a quest that
is not the host's active one shows only "Quest completed" [design].

[design] DATA > Quests labels shared host quests as completed or failed. The host's
active quest still drives tracking. Story pages carry the host's evaluated target
slots with reference cells and positions, and clear slots that go away. The compass
and both Pip-Boy maps route from the guest's location. Completed objectives lose
their markers. Story entry tag 4 is declared as required wire feature 8120 revision 1
in `engine/nvf-coop/features/quest-log-gaps.wire`, so builds with and without it refuse
each other cleanly at join. In a two-game check,
move a target through a load door and complete its objective. Check the compass,
both maps and journal, including completed and failed quests on a late join.

## 8. Party mode: everyone is a party, not guests of the host

[design] The host's lobby choice "Party mode" (a row on the Social tab of the Lobby menu, `lobby_settings.rs`; off by default; "Everyone plays as
equals: any player can talk to anyone and move the shared quests on.").
Off, everything above and the guest's limits are as they were.

**What limits a guest today** [observed in the code]:

- A guest talks only to trade, to play Caravan and to change casino chips: `Game::guest_lines`
  (`crates/fnv-game/src/coop.rs`), applied where its prompt is chosen
  (`engine/nvf-play/src/activate.rs`, `actor_action_in`: the NPC is only named otherwise), where
  its conversation opens (`Game::open_dialogue`: no force greet, no greeting line, a list of those
  lines only) and where its choices are built (`Game::build_choices`, `guest_choices`).
- Its own game runs that conversation, with its own quests, so its conditions and result scripts
  are not the host's world's: the host's quests are read through `HostStory` for placed
  references only (`coop.rs`, `host_story`).
- Its own quest changes are not the host's: a guest's game holds back the world's scripts
  (`world_logic_off`, `script_trigger.rs`), and its `SetStage` of its own save is never sent to
  the host; stages reach it only as the host's offers (`Progress::Stage`, `coop_joint`).
- A conversation is one NPC to one player (`coop_talk`, `Game::in_another_players_talk`).
- No script of its own starts a conversation with it: a StartConversation (force greet) on a
  guest is refused, because the host's game runs the same script with the host's player and
  holds that talk. For `fnv_game::coop::HOST_TALK_HOLD` (60) game seconds after such a refusal, E on that actor
  says "Wait for the host" instead of an empty prompt that does nothing (`Game::host_holds_talk`,
  #7518: Old World Blues' Think Tank opening left a guest with Doctor Klein named and nothing
  more) [design].

**With it on**, for every guest:

1. **The host runs the conversation** (`fnv_game::coop_party`, `nvf_play::coop_party`). The guest's
   game asks (`Open`, `Pick`, `Leave`, action game 41, `nvf_play::coop_tables::game::PARTY`); the
   host opens the greeting for it, picks its choices and answers with the lines said and the choices
   or the end. The host's world's topics, conditions and quest stages decide what is offered; the
   result scripts run in the host's world, so a `SetStage` or `CompleteQuest` moves the quest for
   every player through the quest sync above, as the host's own would. The guest's game says the
   lines (voice, subtitles, its own camera) and shows the host's choices; it runs no result script
   of them. A line the guest's own game always ran (trade, Caravan, chips) still runs there and
   brings the same choices back.
   A script's force greet of the guest's player (StartConversation, the way a story opens a
   talk: Old World Blues' Think Tank, #7518) is asked of the host the same way, with the topic
   the script named (`Request::Open`'s `topic`, wire message `T_GREET`, declared as the
   required wire feature 7518 in `engine/nvf-coop/features/party-force-greet.wire`, so builds
   that differ on it do not join); the host runs that topic, not the greeting
   (`Game::party_open_topic`). The host's refusal of it (busy: the host
   or another player already talks to that NPC) is logged and not put on the guest's screen,
   since the player asked for nothing; the script asks again as it would alone [design].
   A guest's activation of a world story object whose script shows a `MessageBox` in
   `OnActivate` and reads `GetButtonPressed` in `GameMode` (#8122, `fnv_game::coop_party_menu`)
   runs on the host the same way: the guest sends `Activate` (`T_ACTIVATE = 6`), receives
   `MenuReply` (`T_MENU_REPLY = 17`), displays the relayed box (`HOST_BOX`), and sends the
   chosen button (`Button`, `T_BUTTON = 7`), which the host passes straight to the object's
   `GameMode` block under `party_swap`. Declared as required wire feature `8122` revision `1`
   in `engine/nvf-coop/features/party-guest-menu.wire`, so builds that differ on it do not
   join [design].
2. **Items are the guest's.** For one request the host's game seats the guest's items in the
   player's place: a condition on the player's items is asked of what that guest carries, a script's
   RemoveItem and AddItem change the guest's items, and the change goes back to the guest in the
   answer. The host's items never move. So the player holding a key item is the one who delivers it,
   and a player without it is not offered the line. Rewards (items, caps) are the guest's alone,
   not a hand-out for the party; XP and quest completion go to everyone as quest sync gives them.
3. **The host checks every request** (`Game::party_open`, `party_pick`): the NPC is within 400 units
   of that guest's actor (a running talk may stretch to 1000: the guest's game ends its own talk
   when the two walk 600 apart), nobody else (the host, another guest) is in a conversation with it
   (the `coop_talk` rule), the choice is one the guest was offered and can still be said with the
   guest's items now. A refusal says why on the guest's screen (busy, too far, nothing to say).
   The host's Pip-Boy holds no guest: while one of its pages is open (inventory, stats, data,
   repair, weapon mods) the host's game sets it aside for the length of the guest's request and
   puts it back, sending no menu event, so the guest's lines are said through
   (`Game::party_held`, `party_swap`). When the guest's run leaves another menu open on the host
   (a campfire's recipe menu, #8569), that menu replaces the Pip-Boy as a second menu does and
   the Pip-Boy is closed for the host with its close event, so the arm lowers and the new menu
   takes input; a message box, tutorial or book waits over it as it does outside Party mode
   [design, #9274: closing is simpler than holding the guest's menu until the host leaves the
   Pip-Boy, and the host can always leave the new menu]. Any other host menu (a container, barter, wait, message
   box) or a loading screen holds the request: the host answers `HostBusy` (refusal code 8,
   declared as the required wire feature 8167 in `engine/nvf-coop/features/party-host-busy.wire`),
   which the guest shows as "The host is busy. Try again in a moment." and may ask again; a pick
   held this way keeps the guest's talk and its choices. "Someone else is talking to them." is
   only for an NPC that is in another player's conversation. Before #8167 every host menu was
   refused as that, so a host reading its Pip-Boy after a talk left the guest refused by an NPC
   nobody was talking to [observed: player reports R-LXEATMBF and R-ZTLSEJES, the refusals came
   exactly while the host's Pip-Boy was open; the host's own talk had ended and was not held].
4. **Quest sync is not required.** The host's world advances whoever moves a quest; what a guest's
   own save keeps of it follows that guest's Quest sync choice, as today (a guest with it off talks
   to anyone and moves the host's quests, and its own save takes none of the stages).

**Where the player is, in a guest's talk** [design, #8918]: a line's condition on the player's
place (GetInCell, GetInSameCell, GetDistance, GetInWorldspace, IsInInterior, GetInZone, with the
player as the reference run on or as the parameter) reads the guest's actor in the host's world
while the host runs that guest's request (`Game::party_place_of`, `PartyState::acting_at`): the
player of that talk is the guest, who stands beside the NPC; the host may be anywhere. In the
original there is one player, who is always where its conversation is. A result script's own
call (`player.GetDistance` in a script) still reads the host's player. When the host answers a
guest `NothingToSay`, it logs why, one line: what the opening said (the NPC not there, out cold),
else each greeting written for that NPC with the conditions that held it back
(`Game::why_nothing_to_say`, the editor's dialogue debugger `editor why` judged as the guest's
talk was). [observed: player report R-7NG75J5N, 0.10.0: a guest beside Trudy at objective 20 of
Ghost Town Gunfight was answered `NothingToSay`; which of her conditions refused it is not known
yet: the next report's log names it.]

**What stays the host's** [design, a first step]: what is not an item, a stage, the character values
a guest tells (below) or the player's place in a condition (above). Conditions on the player's level, equipment, health and factions, and result
scripts on them, read and change the host's character. A story NPC's talk is not held for the other players to come near
(`story_gate`), and the NPC does not turn to the guest. The result script of a line runs when the
line is picked, not when it has been said.

**Service lines are left out for a guest** [design, a first step]: a doctor's heal and cure and the
repair, recipe, casino, barber and surgeon menus act on, or open on, the screen of the game that runs
the line, and the host runs a guest's lines. So they are not offered to a guest in Party mode
(`Game::party_host_only`), and a pick of one is refused; Trade, Caravan and chips stay the guest's own.
Running them on the guest's game is a follow-up.

**Karma, reputations and perks a result script changes** [design] (#8660) are changed on the stand-in character;
the host's own come back with the swap and the change goes to the guest (`Msg::Traits`, after the reply), whose game
makes it (`Game::party_apply_traits`). With Shared faction standing on, a reputation change is made on the host's
standing instead. A companion perk goes to the host (`coop-shared-progress.md` §4.1). A perk counts as the host's story
and is taken back when the guest leaves, unless its claimed stages keep it.

**Never twice** [design]: karma and perks from a quest stage's script, or from the line that set a stage, are sent
with that source (`coop_joint::Source`). The guest marks them in its claim ledger (`ClaimLedger::live`, saved with the
character), and the replay of that source in its own world leaves them out, once. An award that arrives after the replay
gave it is dropped, once (`ClaimLedger::paid`). Karma and perks with no source are never left out. Reputation needs no
mark: a guest's own save takes none of it live, only from the replay. Karma changed as an actor value (not `RewardKarma`)
is sent without a source.

**Known gap** [design, a first step]: the host checks a key item against the item list the guest sends
(`Msg::Items`), which it cannot verify, so a guest that lies about its items can be offered a line it should not
be. This fits the trust model of the rest of co-op (a guest's save and its own state are its own); a check against
what the host last saw the guest carry is a follow-up.

Unit tests: `crates/fnv-game/tests/coop_party.rs`, `engine/nvf-play/src/coop_party.rs`, `lobby.rs`.
Needs a two-player run to prove: see the pull request.

Skill, S.P.E.C.I.A.L., karma, perk and fame and infamy conditions in a guest's talk read the guest, not the host: the guest tells its values (`Msg::Stats`) before each request and the host seats them for the player while it runs the guest's line (`Game::party_set_traits`, `party.stats`). The host keeps the values within the game's ranges and the perks the data knows; it cannot see the guest's save, so the guest's word stands within them. Fame and infamy (per reputation, within 0 to 100000) are told with them.

The guest's perks stand for the player's only as conditions read them: while a guest's line runs (`party_swap`, and a companion leader's turn, `coop_with_leader`) the player's perk abilities and perk weights are not brought up to date (`Game::guest_acting`), so the host's own trait abilities stay on and no guest trait's ability is cast on the host's player (#8166). [documented: #6142] Old World Blues' Skilled's ability runs `player.ModActorValue` +5 on every skill in its ScriptEffectStart and never takes it back, so before this each guest open or pick that swapped left the host another +5 on every skill [observed: report R-ZTLSEJES, `perks: 0x00000014: NVDLC03TraitSkilled's ability NVDLC03TraitSkilledAE on` around a guest's `party mode: … asks to talk`]. Tests: `coop_party_perk_tests.rs`.
