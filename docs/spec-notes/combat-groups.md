# Spec notes: combat groups (alarm reach, whom joiners fight, shared targets)

How the actors of one side of a fight help each other: who hears an alarm, whom an
alarmed actor is sent against, and how long a group goes on fighting a target only some of
its members see. Code: `crates/fnv-game/src/combat_group.rs` (`Game::raise_alarms`,
`Game::first_starter`, `Game::share_sightings`) and `crates/fnv-game/src/awareness.rs`
(`Awareness::settle`). The rest of the combat groups (threat ratios, flight, searches) is
docs/design/combat-ai.md §12; issue #972.

What the original does is from one observer run of the Goodsprings gunfight and one at
Cook-Cook's camp, with the JIP functions [observed: docs/handoff/observer-jip-audit-2026-10-25.md
§3.3, §3.5, §6 item 5]. Combat mechanics are not a parity target (owner: modern design is
allowed); what matters for quests is that townsfolk and animals join a fight on their
town's side.

## 1. Who hears an alarm

- **The original** [observed: §3.5]: in the Goodsprings gunfight an actor's combat allies
  stood a median 1,044 units from it, 4,864 at the 95th percentile and up to 9,026
  (19,752 pairs).
- **How far one fighter's alarm reaches, outdoors** (#8021) [observed: capture jobs
  `p53A_alarm_reach_8021` and `p53B_alarm_pinned_8021`, 2026-12-24, save nvfairport, daylight,
  flat open ground, the player sneaking; one Powder Ganger (0x0016BA69) begins to fight the
  player from 450 units, one comrade of the same base stands alone, turned away, at the distance
  given; 25 s each; in the second job the comrade moves at 5 % of its speed]:

  | Distance from the fighter | Joined |
  |---|---|
  | 2,000 to 3,000 | all 10 trials, 1.7 to 3.3 s after the fight began |
  | 3,200 to 3,600 | 4 of 9: at 2.5, 2.5, 8.2 and 16.3 s |
  | 4,000 | none of 2; two more, free to walk, joined at 9.7 and 19.0 s, by then 3,284 and 3,335 units away |
  | 5,000 to 9,000 | none of 8 (one of 5,000 watched for 60 s; two of 5,000, free to walk, were 3,280 and 3,368 units away when the 25 s ended) |

  - They joined in Combat, the player their target, before they detected the player (in the
    trials nearer than 2,000 units and one at 2,000, left out of the table, they detected the
    player first). With no fighter there, a comrade at 2,000 and at 3,000 units stayed out for
    26 s.
  - The distance counts from the fighter, not from the player: one 4,000 units from the fighter
    and 3,550 from the player stayed out, one 3,600 from the fighter and 4,050 from the player
    joined.
  - So a comrade within 3,000 units always joins, and from about 3,700 none was seen to. Why
    it is not sure in between was not found; no game setting is known for it. The Goodsprings
    allies farther apart than that can have been called by others between them [hypothesis].
- **Indoors it reaches about half as far** (#8021) [observed: capture jobs
  `p53C_indoors_8021_9443` and `p53D_indoor_reach_8021`, 2026-12-24, the Searchlight gold mine
  (0x001555FE), the fighter 130 to 295 units from the sneaking player, one comrade alone, slowed
  to 5 %, 20 to 25 s each; trials in which the fighter never found the player left out]:

  | Distance from the fighter | Joined, not having detected the player |
  |---|---|
  | 988 | not in 20 s (one trial); in the runs of §5 both comrades at about this distance joined, at 2.4 to 7.0 s |
  | 1,370 to 1,390 | all 3: at 1.5, 6.6 and 17.8 s |
  | 1,640 | the one trial, at 8.0 s |
  | 1,750 to 2,020 | none of 5 |
  | 2,100 to 4,110 | none of 4 |

  - So none was seen to join from farther than about 1,640 units, against about 3,560 outdoors.
    Two trials at the same distance differ by 11 s: the time is as uneven as between 3,200 and
    3,600 outdoors. That the reach is halved indoors as the detection distance is
    (`fSneakExteriorDistanceMult`) is a [hypothesis].
- **A bare-handed player's attacker calls its comrades all the same** (#8021) [observed: capture
  job `p53G_unarmed_open_8021`, 2026-12-24, save nvfairport, open ground, the player sneaking, the
  fighter at 450 units, one comrade 2,500 units from it, slowed to 5 %, 15 s each]:

  | Player | Joined, not having detected the player |
  |---|---|
  | no weapon at all, the save's outfit and other items kept | 3 of 3, at 1.5, 1.5 and 2.8 s |
  | the .22 pistol, otherwise the same | 3 of 3, at 2.0, 1.5 and 2.0 s |
  | then the whole inventory emptied: bare hands / the pistol given back | 0 of 3 / 0 of 3 |
  | then the outfit put on again, with the pistol | 0 of 2 |

  - So the weapon makes no difference here: a player without one is not too weak to be worth
    a call.
  - Why nobody was called after `RemoveAllItems` is not known, and dressing again did not undo
    it. An earlier run (`p53F_unarmed_alarm_8021`, comrades behind the goods wagon) emptied the
    inventory before every trial and saw the same: none joined in 6, with the pistol, bare hands
    or an anti-materiel rifle. The trials after the emptying were also the last of their run, so the order
    is not ruled out; `p53A` and `p53B` had 16 and more in a row with no such change.
  - Behind the wagon, with outfit and pistol, both joined in one trial (1.4 and 1.6 s) and
    neither in the other (21 s): as uneven as in §5.
- **NVForever** [design]: an actor that starts fighting or notices a hostile alarms
  comrades within `ALARM_RADIUS`, **9,216 units** (the farthest observed pair rounded up
  to a quarter cell; 2,048 until playtest list 5 item 31, 4,096 until #972).
- Hearers are the actors measured in that detection round (drawn, in the high process)
  **and** the other actors of the loaded cells, at the position the world keeps for them
  [design: the original's allies reached past the actors near the player; our engine
  measures only drawn actors]. Who among them answers is unchanged (combat-ai.md §12.3:
  its own kind unless Unaggressive and Helps Nobody (#5018), or an ally or friend whose
  Assistance helps the sender; never against its own ally or friend; a coward stays out).
- **No cross-faction creature assist bridge** [design, #3459]: narrowed to the HELIOS One
  topology (`CrDogNCRAggressive` -> `CrDogNCRFollow` -> `HeliosExtLvlNCRTrooperGun`), a
  creature (`CREA`) that only fights a foe through an assist grudge for another creature
  (`Why::Assist { victim: orig }` with `orig != PLAYER_REF`, including when the foe is the
  player's teammate and the grudge is against the player) does not relay that alarm
  (`Game::raise_alarms`) or recruit via `Game::call_allies` to a third-party receiver that
  is not a comrade of `orig` (`!Game::comrades(receiver, orig)`). This stops a shared-faction
  creature bridge (`CrDogNCRFollow`, in both `DogFaction` and
  `ArmorNCRFactionNV`/`VNCRSnifferFaction`) from turning a neutral faction (NCR troopers)
  hostile when `CrDogNCRAggressive` attacks the player, while leaving normal NPC assist
  relays, same-pack creature relays (where `receiver` is a comrade of `orig`), one-hop
  direct assistance (such as Gibson's dogs helping mole rats, §4), and direct assaults
  (`Why::Assault`) unchanged.

- **Absent or disabled combatants** [design, #5181]: Only present actors can
  recruit assistance from a combat state (both for their own allies and when
  counted as attackers of the player). Teammates and escorts ignore absent or
  disabled attackers even while their combat targets are still recorded prior to
  awareness settlement. The reported NVForever reproduction is
  [issue #5181](https://github.com/LootJunkieAzza/NVForever/issues/5181).

## 2. Joiners fight the first of the foes to start

- **The original** [observed: §3.5]: the first OnStartCombat events were Gangers 3, 6, 2
  and 5 against Sunny; every townsperson's own OnStartCombat then named **GSPG03Ref**, the
  first Ganger to start, whichever Ganger the sender was fighting.
- **NVForever**:
  - Each fighter's first move to Combat in a fight is remembered (`Tactics::started`,
    forgotten when it calms) [design].
  - The first starter of a foe's side is the member of the foe's combat group (its
    comrades in a combat state with a foe in common) that went to Combat earliest, ties by
    FormID; the foe itself when none of them is fighting (the player, for one)
    [design on the observation]. A member dead or out cold (knocked out, or set
    unconscious) is passed over: the next to start is named [design].
  - An alarm names that first starter, at its position when it was measured (or where
    the world has it in the loaded cells), instead of the sender's own foe, unless the
    starter is the hearer or the hearer's ally or friend (then the sender's foe, as
    before) [design].
  - A hearer that would not attack them otherwise (a neutral helping by its Assistance)
    holds an Assist grudge against both the sender's own foe and the starter, so it can
    still fight the foe in front of it once the starter is gone [design].
  - An actor alarmed by an ally (`Cause::Ally`) that is not fighting anyone yet takes the
    alarm's owner as its target once it detects it, and holds it for the target
    commitment (alert.md, `TARGET_COMMIT`), even when it detects another foe better
    [design: so its fight is against the starter, as the townsfolk's was]. Until it
    detects the starter it fights whatever it detects best, as before.

## 3. A group keeps a target while a member detects it

- **The original** [observed: §3.3]: at Cook-Cook's camp five Fiends stayed in combat with
  the hidden player for the whole half hour, kept it as their combat target and closed
  from 1,466 to about 110 units, though only 0 to 5 of them (often 1 or 2) detected it at
  any moment.
- **The reading built here** [hypothesis, not yet captured: observer-jip-audit §6 item 5
  says the "some member detects" reading is unconfirmed; observer-checks.md has the
  question]: a fighter neither loses nor forgets a target while a member of its combat
  group still detects it.
- **NVForever**:
  - Before each round's settling, every fighter in Combat learns, for each target it does
    not detect now, the latest time a comrade in Combat with the same target detected it
    and where (`Awareness::shared`; the target's last known place moves there, so the
    fighter closes in on it) [design].
  - The Lost timer (10 s) runs from the later of its own last detection and the group's;
    the forget timer (15 s) keeps a hidden target on its list while the group detected it
    within that time [design on the hypothesis].
  - It does not count as seeing the target: it fires only at what it detects itself
    [design].
  - When nobody in the group detects the target any more, every member goes Lost the Lost
    timer after the group's last sighting, together.

## 4. A faction Friend that Helps Friends and Allies joins a fight against the player

Issue #2927: a player fought mole rats beside Gibson's scrap yard and the companion then
killed Gibson's dogs.

- **The records** [observed: FalloutNV.esm, `fnvtool actor factions`]: GibsonDog01-06 and
  Rey (template CrDog) are Aggressive and Helps Friends and Allies; one of their factions,
  VCrVoidCritterFaction, names MoleRatFaction a Friend. To the player they are Neutral.
- **The original** [observed, base game, three runs of one observer job, 2026-11-17]: the
  player (god mode, never attacking) stands 665 to 1,640 units from four of the dogs
  (0x0008E447, 0x0008E44C, 0x0008E44D, 0x000CD22B) outside the yard; nothing happens for
  300 frames. Three mole rats (base 0x0001CF9F) are placed 300 units from the player and
  attack it.
  - Runs 2 and 3: within 60 to 180 frames the dogs are in combat with the player as their
    combat target, three of four in run 2 (the fourth, 1,300 to 1,400 units off, never)
    and all four in run 3, before any mole rat is harmed. `GetShouldAttack player` reads
    0 on every dog throughout: it is the mole rats' fight they take up, not their own
    aggression.
  - The mole rats are then killed one by one (`Kill player`). The dogs stay in combat with
    the player, 80 to 200 units from it, to the end of the run (about 1,400 frames after
    the last mole rat died).
  - Run 1: no dog joined in 12 samples; the player's own combat ended after the fifth, so
    the mole rats lost the player early (the run did not count them). Whether a dog joins
    follows from whether it notices the fight.
- **NVForever**: the same, by two paths: a dog that detects a mole rat fighting the player
  takes an Assist grudge against the player (`Game::call_allies`), and a mole rat that
  starts fighting alarms the dogs in reach (§1). The grudge outlasts the mole rats, as the
  original's combat does. A companion then fights the dogs because they attack the player
  [documented: GECK wiki, SetPlayerTeammate]. Nothing was changed for #2927; the test
  `a_faction_friend_that_helps_friends_joins_a_fight_against_the_player` holds the rule.
- Not measured: how far the original's dogs hear it (the one dog that stayed out was the
  farthest, past 1,300 units, in run 2, and joined from 1,335 in run 3), and when their
  combat with the player ends.

## 5. When the others join, and a first fighter killed early (#9443, #9882)

- **The original** [observed: 2026-12-24, three Powder Gangers in the open, the player
  sneaking, one run each; the full notes: docs/design/combat-ai.md §12.3 and hud.md §9 once
  #9854 is merged]:
  - The first one's fight begins at once (`[DANGER]` within about 0.6 s). The others join
    1 to 2 s after that (1.1 and 1.5 s in one run), once they detect the player as well.
  - The first shot dead before they join (after 0.4 s and 1.4 s): they do not take the fight
    up, although they detect the player at that moment. The word is `[DETECTED]`, then
    `[HIDDEN]` if they lose the player. They attacked about 20 s later, close up, in one
    run, one of them after about 60 s in another, and not within 40 s in the third.
  - Shot dead after they joined (after 1.8 s and 5.8 s): they fight on to the end of the
    run, 40 s or more, under `[DANGER]`.
  - A death alone starts no fight, and `[CAUTION]` never came after a kill.
- **The original, the comrades behind a wall** [observed: capture job
  `p53e_comrades_no_view_9443`, 2026-12-24, open ground, the first at 450 units in sight of the
  player, the other two at 1,007 units behind a goods wagon, no line to the player, one run each;
  times from the first one's fight beginning]:

  | Run | The first one | The two behind the wall |
  |---|---|---|
  | player sneaking | left alive | both in combat with the player at 2.2 and 2.4 s, without detecting the player, and coming on; they detected the player only at 14.7 and 18.2 s |
  | player sneaking | dead at 0.7 s | did not join; both went off, to 3,500 units and more; one attacked at 59 s, once it detected the player itself, the other 3 s later without detecting them |
  | player sneaking | dead at 5.9 s | had not joined by then and did not after; the same, attacks at 62 and 64 s |
  | player standing | dead at 1.5 s | did not join; one attacked at 39.2 s, the other 0.2 s later |
  | player standing, all three in the open (815 units) | dead at 1.5 s | in combat in the same reading as the first (0.0 s), before they detected the player (0.4 s), and fought on |

  - So a comrade without a view joins the fight itself (Combat, the player its target); it does
    not search first. The state read *caution* only in the first 0.2 to 0.5 s of a fight, never
    after a kill: with the first one dead it was *hidden* until one detected the player.
  - The delay is not one number: 2.2 s in one run, more than 5.9 s in another of the same
    set-up. What it depends on was not found.
  - A standing player in the open gets no delay.
- **The original, indoors** [observed: capture job `p53C_indoors_8021_9443`, 2026-12-24, the
  Searchlight gold mine (0x001555FE), the first about 295 units from the player, the other two
  1,122 (B) and 881 (C) units from the player; B had no line to them, C had one at the start but,
  with the player sneaking, had not detected them; one run each]:

  | Run | The first one | The other two |
  |---|---|---|
  | player sneaking | left alive | in combat with the player, B at 2.7 s and C at 7.0 s, without detecting the player |
  | player sneaking | dead at 1.4 s | did not join, and did not attack in 47 s |
  | player sneaking | dead at 6.3 s | both joined at 2.4 s, undetected, and fought on after the death |
  | player standing | dead at 0.8 s | C had come to detect the player and fought at once (0.0 s); B, detecting the player at 0.8 s, joined at 3.1 s |

  The same rule as outdoors, then: they join the fight without having detected the
  player, B without a line to them too, after about 2 s or more, and stay out when the first is dead by then.
- **NVForever** (`fnv_game::joining`) [design, the simplest rule that fits those runs]: a
  hostile in Normal that is called (§1) to a comrade's fight with a player, or that
  half-notices the player or detects it sneaking while that fight is young, waits: no
  search, no fight. For `JOIN_DELAY`, 1.5 s, with a view of the player, and
  `JOIN_DELAY_UNSEEN`, 2 s, without.
  - The comrade still fights after the delay: it joins. What it detects it fights; one that
    detects nothing goes into Combat all the same, with the player as its target where the
    comrade has it (`Awareness::join`). §3 keeps it there while a comrade detects the player.
    A comrade that only searches by then has it search.
  - The comrade is dead, down or calm by then: nobody called it. It leaves the player be
    until it has lost it, or for 20 s (`Timers::alarm`) [design: a bound].
  - It detects the player standing, hears it fire or is hurt by it: the wait is over at once.
  - 1.5 s lies between the latest kill that left the others out (1.4 s) and the earliest
    that did not (1.8 s); 2 s between the 1.5 s kill and the 2.2 s join behind the wagon. No
    game setting is known for either.
  - Once in Combat the others keep their own target and timers: the caller's death takes
    nothing from them. (They go Lost, `[CAUTION]`, only 15 s after none of them detects the
    player. The word goes by detection alone, alert.md §2: it leaves `[DANGER]` in any
    moment none of the fighters detects the player [design, #9215]; in the original's runs
    it never did, with the player in open view.)
- Before #9443 all that detected the player fought in the same round and the rest were
  alarmed in it, and until #9882 those without a view searched, so an early kill left
  `[DANGER]` or `[CAUTION]` behind.
- **Left as they were, not tried in the original**: targets other than a player (their
  foes' comrades are called at once and search), and one that had noticed the player for
  itself (Alert) before the first fight began. Indoors the rule is the same, as in
  the original [observed: capture job `p53C_indoors_8021_9443`, 2026-12-24, #9892: called
  without having detected the player they joined after about 2 s or more, and stayed out when
  the first was dead by then].
- **Not as observed yet**: a call reaches everyone within §1's radius, so comrades much
  farther off than the original's (about 3,000 units, #8021) join as those near do; #8067 is
  about that. One that joined and never detected the player searches after the fight as any
  Lost fighter does, up to 5 minutes [hypothesis].
