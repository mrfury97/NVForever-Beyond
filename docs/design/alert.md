# Detection states: Alert, Combat, Lost

Owner request 2026-10-11: NPCs go on alert when they sense a threat nearby, from
hearing a hostile move or seeing an enemy at a distance without having confirmed it yet,
as the foundation of the combat state of NPCs. Builds on detection (docs/design/
detection.md): the numbers there say how well an actor perceives another; this step
says what the actor does with them. Facts and sources: docs/spec-notes/actor-behaviour.md
§2.2–§2.3 (the GECK wiki Category:Detection page in the owner's export).

Tags as in the spec notes: [documented: source], [observed], [hypothesis], and
[engineering choice] where the original's rule is unknown and parity does not matter
(combat is not a parity target, owner 2026-10-09; only what scripts see must match).

## 1. What is built

| Part | Where | What |
|---|---|---|
| The states | `fnv_game::awareness` | `State` (Normal, Alert, Combat, Lost), each actor's `Awareness` (state, alert list, target list), the transitions (`Awareness::settle`), `Timers` |
| Who is a threat | `Game::would_attack` | an actor's aggression against its factions' reaction to the other (§3); `rest::hostile_to_player` is now this with the player |
| Feeding it | `Game::observe_threat`, `hear_event`, `hurt_by`, `settle_awareness` | called by the engine's detection after each round of measurements |
| Detection events | `Game::queue_detection_event` | CreateDetectionEvent, the impacts of the player's shots |
| Barks | `Game::detection_bark` | the Detection topics on each change and now and then while searching (§4) |
| Script functions | same module | IsInCombat, GetCombatTarget, CreateDetectionEvent, SetAlert, GetIsAlerted (§6) |
| Searching | `fnv_ai::alert` | actors run on their packages (`--npc-packages`) search in Alert and Lost and stand facing their target in Combat; Continue During Combat holds an actor only on the way of a Travel-kind package and on a Guard whose target is outside its radius (§5.2) |
| How it looks | engine `alert.rs` | weapon drawn in a combat state; head turned to the alarm or the target |
| Measuring | engine `detection.rs` | the detector's state enters the formula (alert, busy); events measured; `alert:` log lines and `alert summary` |

## 2. The states

    Normal ──noticed hostile / event heard / hurt──▶ Alert ──hostile detected──▶ Combat
       ▲  ╲______________hostile detected_______________________________________▲  │
       │                                                                           │ every target undetected
       │◀── alarms ran out ── Alert                    Lost ◀──────────────────────┘ for `lost` seconds
       │◀── search party finished (or stalled) ── Lost ──detected──▶ Combat
       │◀── no targets and no alarms ── Combat

[documented: Category:Detection, the transitions in actor-behaviour.md §2.3]. In words:

- A hostile **noticed** (above fSneakNoticedMin −20, at or below 0) puts an **alarm** on
  the actor's alert list at the hostile's position, with the detection value as its
  size. While the hostile stays noticed the alarm follows it and does not run out (the
  documented re-centring). Normal → **Alert**.
- A hostile **detected** (above 0) goes on the target list. From any state → **Combat**.
- **Events** (§4) the actor hears and **hurts** from a hostile are alarms too.
- [design: `Awareness::alarm`] An alarm (noticed, hurt, an ally's call, an event
  heard) runs out `alarm` seconds after refresh. With no alarm left, Alert → Normal.
- [design, #2010; documented: GECK wiki Combat Search] A previously detected target
  stays on the target list while Combat waits to enter **Lost** and while its Lost
  search remains active. After `lost` seconds without detecting any target, the actor
  searches each target's last detected position. Ordinary alarm expiry and the forget
  timer cannot interrupt that search. Lost -> Combat on re-detection, clearing the old
  search count. Lost -> Normal after every member searching that target has completed
  `iCombatTargetLostRemoveSearchCount` shares and the target is hidden (-20 or below).
  A member that finishes early waits for the others. Dead or gone targets still leave
  immediately; Combat -> Normal when both lists are empty.
  [design, #2010: `fnv_ai::alert::Search`, `Ai::alert_step`] Walk/look point progress
  belongs to the selected alarm's owner. Switching owners starts a fresh search even
  when their positions are nearby. Completing the shares replaces that progress with
  a waiting state, preserving the return to the actor's package after Normal.
- **A fighter still knows of the foe it fights for 10 s after it last detected it**
  [design, #9215: `awareness::TARGET_HOLD`, `Awareness::held`]. While it detects none of
  its targets, `Awareness::combat_target` keeps naming that one, at the place it last knew
  it to be; it turns back there (`residents.rs`, `alert.rs`). A foe it detects comes
  first. The states go by detection alone, as before: Lost comes `lost` seconds after the
  last detection. So do sneak attacks (combat-rules.md §4: a hit on a fighter whose back is
  turned is one [owner 2026-10-25]) and the sneak word (`Game::fighting_target_of`). A foe
  that died, was knocked out or is no longer measured (below) is known no longer. Before,
  the band of the latest measurement decided alone, so a fighter that turned towards cover
  forgot a sneaking player 270 units behind it within a quarter of a second, six times in
  76 s [observed: player report R-QQ6LZA5M]. 10 s: most stretches in which the original's
  fighters kept the player as their target with GetDetected 0 were shorter [observed:
  npc-behaviour-compare.md §11]. Whether a hit is then a sneak attack in the
  original: observer check 9215-fighter-that-turns-its-back.
  **In its plain view** (a clear line, within its field of view) it knows where that foe is
  now, follows it there and fires at it (`Awareness::perceives`, `Game::fighter_sees`)
  [design, #9213]. A cloak takes the whole visual term away (fSneakStealthboyMult 0,
  detection.md §2), so a standing cloaked gunman is above 0 only in the round its shot is
  heard: by the formula's defaults a fighter of Perception 5 has it at about -10 at 400
  units outdoors and -21 at 1,636. Its opponents lost it every quarter of a second, their
  reaction time began again, and they never fired back. Of two such foes a fighter keeps
  the one it turned to for `TARGET_COMMIT`, not whichever fired last. A foe that keeps
  quiet under its cloak is lost 10 s after its last shot.
- Both timers count a target as detected while a member of the actor's combat group in
  Combat still detects it (#972, docs/spec-notes/combat-groups.md §3) [hypothesis].
- **A target no longer measured** counts as hidden [design, #3390: `Game::lose_unmeasured`].
  Only a measurement moves a target's band, and only pairs of the loaded area within
  detection reach are measured (detection.md §2), so an enemy left in a cell that has
  unloaded, or out of reach, kept the player as a detected target and stayed in Combat for
  good ([DANGER] on the HUD, companions sent after it). When its pair has left the
  detection table (not measured for 1 s of game time; a round measures every pair within
  reach, so none misses a round by waiting its turn) the target is hidden: Lost and
  Normal follow on the timers below.
  Out of the loaded area the AI carries out no search (`fnv_ai` process.rs), so a Lost
  actor there gives a target up once hidden for `forget_target`, as outside a search. Kept as
  they are: a target a script's StartCombat set and no round has measured since
  (`Awareness::scripted`, saved as `scripted_combat`; in a save from before it, a forced
  pair's target still holding the value StartCombat gave it counts), actors with their AI off, the player as a
  target under `tdetect`, and every fight where nothing is measured (headless runs). What
  the original does with a fighter whose cell unloads: observer check 281.
- A measured StartCombat order survives out-of-range search and temporary knockout
  while both actors are loaded [design, #4990; docs/spec-notes/actor-behaviour.md].
- An event heard while searching puts its owner on the target list, undetected
  [documented].
- Back in Normal the lists are cleared.

[design, #2010: `fnv_game::awareness::Timers::read`] Timer defaults and load-order
settings (seconds of `Game::time`):

| Timer | Game setting | Fallback |
|---|---|---|
| `lost` | `fCombatDetectionLostTime` | 15 s |
| `forget_target` (outside an active Lost search; a Lost actor out of the loaded area has none) | `fCombatTargetLostRemoveTime` | 30 s |
| `search_hidden_remove` (never-detected Alert quick-drop duration) | `fCombatSearchTargetHiddenRemoveTime` | 10 s |
| `search_hidden_max` (initial Alert window during which the quick-drop applies) | `fCombatSearchTargetHiddenMaxTime` | 20 s |

`fDetectionEventExpireTime` (10 in the #2010 capture [observed]) is not read: by its name it is how
long an event itself can be heard [hypothesis: the setting's name], and our events are
heard in the round they are raised. Used as the hearer's alarm length it sent Cook-Cook,
who heard the player's shot and called the camp, back to Normal at 12 s, before the
camp's first shares, and the party searched without him [observed: smoke
`group-search`, NVForever on the #2010 branch, 2026-11-13]; heard-event alarms keep the
`alarm` length [design, #2010].

[observed: issue #2010 capture; npc-behaviour-compare.md sections 15.6, 16.1] All four
settings exist as built-in values in the running original (`15 / 30 / 10 / 20`, not
FalloutNV.esm overrides). `Timers::read` reads them from the load order and keeps them
(`Awarenesses::timers`) until a game setting changes at run time (SetNumericGameSetting,
`setgs`): the next read takes the new values (`World::settings_generation`) [design, #7365;
observed: the original follows a run-time change of fCombatDetectionLostTime,
npc-behaviour-compare.md §15.6]. The combat-group settings (`Tactics::settings`), the
provocation settings and the engine's detection settings are kept the same way. The `lost` / `forget_target` mapping is our design, not a
claim of matching the original's Lost timing. Noticed, hurt, ally and heard-event alarms
otherwise retain our existing 20 s expiry [design: `Awareness::alarm`]. For a never-detected
target noticed directly (`Band::Noticed` via `Awareness::observe`) in Alert, if it becomes
unnoticed (`Band::Hidden`, or unmeasured `[design]`) and stays unnoticed for
`search_hidden_remove` (`fCombatSearchTargetHiddenRemoveTime`, default 10 s) completing
within `search_hidden_max` (`fCombatSearchTargetHiddenMaxTime`, default 20 s) of Alert
starting (`Awareness::since`), that `Cause::Noticed` alarm is dropped early; re-noticing
resets its hidden clock, and post-Combat `Lost` searches as well as heard-event, hurt,
ally, and unmeasured bystander danger-assist alarms stay unaffected [documented: GECK wiki
Combat Search; observed: #5581, `alert_quick_drop_10` (10.36 s) vs `alert_quick_drop_3`
(4.20 s)].
Saves keep the actors in a fight, with their lists, and StartCombat's pairs (#971); the
engine measures again after loading [design: `Awarenesses`].

[design, #2010] `LOST_SEARCH_STALL_SECONDS` is 300 s without a completed share. A
LostTarget alarm uses that safety deadline, renewed by each completed share, instead
of ordinary alarm expiry. Thus unavailable navigation/AI cannot hold a fight forever;
working searches survive the 20/30 s ordinary timers. This is an owner-review choice,
not a measurement of the original.

[observed: npc-behaviour-compare.md sections 15.6, 16.1] A hidden target in the original
was kept 20.7 s at default timers and 64.8 s with four combat timers multiplied by four,
with no search procedure. Only increasing fCombatDetectionLostTime made a large shift
in the second round (about its value plus 5-8 s); the other settings stayed within the
default spread. [observed: issue #2010, 2026-11-10 capture] Two of three fighters instead
remained in COMBAT for the remaining 235 real seconds without walking a search. These
unresolved original behaviors remain observer check 122; our completion rule follows
the stated design and the wiki, rather than those durations [design, #2010].

**"No Combat Alert"** (package flag 27): an actor whose current package has it does not
become Alert; it still goes to Combat [hypothesis: the flag's name; no source describes
it; 192 of FalloutNV.esm's 4,163 packages set it, observed 2026-10-11].

## 3. Who is hostile

`Game::would_attack(actor, other)`: "Enemy actors are attacked on sight by Aggressive and
Very Aggressive actors", "Neutrals will be attacked by Very Aggressive actors", allies and
friends are not [documented: GECK wiki GetFactionCombatReaction], the factions combined as
`GetFactionRelation` does (docs/spec-notes/factions.md §4); Frenzied (`Aggression >= 3`)
attacks anyone else, including members of its own faction, loses Friend/Ally relations
(`hostility` and `reaction_to`), and never forms combat groups or sends/takes ally alarms
[observed: npc-behaviour-compare.md §16.7; documented: GECK wiki AI Data Tab]. Neither
may be dead, disabled, unconscious or restrained; the player's teammates still do not
attack the player (or other teammates) even if Frenzied [design]. Two non-Frenzied actors
with a faction in common, or placed from the same base form, never attack each other
[engineering choice: without it the Very Aggressive creatures of one kind, neutral to each
other, would fight]; since 2026-10-12 not when either's factions name the other's an
enemy, and a shared faction that names no reactions (GeneralIdleFaction) only counts when
one of them has no faction that does (`Game::kin`, combat-ai.md §12.4).

Only hostiles count: a non-hostile actor noticing the player stays Normal. Being hit by
the player (assault, friendly fire) and an ally's fight (Assistance) make an actor
hostile to the attacker through a grudge (`fnv_game::provocation`, combat-ai.md §10);
crimes do since (their witnesses and victims, `fnv_game::crime`,
docs/spec-notes/crime-karma.md); the player's reputation does not.

## 4. Events and barks

- **Detection events** [documented: Category:Detection, GECK wiki CreateDetectionEvent]:
  an owner, a sound level and a type (bullet, beam, explosion, generic). Every actor
  within reach measures it like a target that makes that sound and cannot be seen: the
  owner's Pair (its sneak when it sneaks), the distance to the event, the line of sight
  to it (for the sound's falloff), no visual term [hypothesis: an event is heard]. Above
  −20 an actor that would attack the owner and is not in Combat is alarmed at the
  event's place [documented]. Actors with their AI off (SetActorsAI 0, `tai`) hear none
  (`Game::hear_event` and the engine's hearer loop) [documented: GECK wiki SetActorsAI].
  The owner's sneak is its own: the player's sneak state, an NPC's `Game::sneaks`
  (`Game::event_owner_sneaks`, #7363) [design]. The search about an event detected −20..0
  goes midway between the actor and it, about one above 0 to the event
  (`fnv_ai` alert.rs `search_centre`); while an event alarm above 0 is active, a −20..0
  event of any owner or kind is ignored (`Awareness::alarm`) [documented: GECK wiki Combat
  Search].
- Raised by: CreateDetectionEvent (at the calling reference); every impact, at its IPCT's
  sound level, else the firing weapon's (100 / 50 / 10); every projectile in flight, once
  a measurement where it is, at its PROJ's level; every explosion with a known cause, at
  its EXPL's level, as an Explosion event [hypothesis for all three; detection.md §8].
- **Hurt**: an actor the player hits (and does not kill) that would attack the player is
  alarmed at the player's position [documented: Normal → Alert when a hostile hurts the
  detector]. Only the player fires, so the player owns every impact and hit until actors
  shoot.
- **Barks** [documented: GECK wiki Detection Tab]: on each change the actor says its line
  of the topic `<From>To<To>` (NormalToAlert, AlertToCombat, CombatToLost …), about the
  alarm's owner or its target (the conditions' target); while Alert it says AlertIdle,
  while Lost LostIdle, every 5–15 s (fCombatDetectionDialogueIdleMin/MaxElapsedTime,
  FalloutNV.esm's values) [documented; per actor, not per combat group as the original:
  engineering choice]. Not while it is already speaking, nor while a menu or a
  conversation holds the game. Not said yet: NormalToAlertResponse, StartCombatResponse.
- **Group cooldown** (2026-10-11, owner request: detection and combat lines were said
  "way too frequently … if an enemy in a group says a line … all the others don't shout
  the same line type"): after an actor says a Detection line, neither it nor a member
  of its group within 4,096 units (`BARK_GROUP_RADIUS`) says one of the same kind for
  15 s (`Timers::bark_cooldown`: the longer idle wait,
  fCombatDetectionDialogueIdleMaxElapsedTime) [design for all three]. A group is the
  same actor, the same base form or a faction in common (`Game::bark_mates`, the rule
  that keeps them from fighting each other) [design, written before combat groups were built: combat-ai.md §12]. The
  kinds (`bark_kind`): NormalToCombat, AlertToCombat and LostToCombat are one ("to
  combat"); AlertToNormal, CombatToNormal and LostToNormal one; AlertIdle and LostIdle
  one; NormalToAlert and CombatToLost each their own [design]. A line held back is
  logged at debug level (`alert: <actor> does not say <topic>: <who> said a line of
  that kind <s> s ago (group cooldown)`) and counted in the summary's `held back by the
  group cooldown`.

### 4.1 Under fire with nobody left to fight (#9602)

A fighter in Combat ignores noises [documented, above], so the shots of a second enemy it
has not detected left it no alarm. When its own target died it went back to Normal and
walked off under fire [observed: player report R-LKH8ZT5D, NVForever 0.10.1: Paladin Hoss
and the super mutants of Falls Church]. The rule (`fnv_game::under_fire`) [design; what the
original does: observer check 9602-fired-at-when-the-target-dies]:

- Every NPC's shot notes whom the shooter, in Combat, fights (`Game::note_shot`). The
  player's shots are not noted.
- An actor in Alert, Combat or Lost that detects no target of its own is alarmed, at each
  settle, at the place of every enemy that shot at it in the last 10 s
  (`UNDER_FIRE_SECONDS`) and still fights it. So it does not go back to Normal [documented:
  Combat → Normal needs "nothing in my alert list"]: it goes Lost, searches where the
  shooter stood when it fired, and is in Combat with it once it detects it.
- If its records would leave the shooter alone it holds a grudge, as if hit
  (combat-ai.md §12.4). An ally's or friend's shots are strays.
- An actor with a target it detects keeps to it, and so does one that still knows of a
  living foe it no longer detects (§2, up to 10 s, #9215): it turns to the shooter after
  that. A target that died is dropped at once. One in Normal is left to what it hears.
  The alarm is the fighter's own; how far alarms reach is unchanged (#8021).
- An actor someone in Combat is fighting (`Game::fought_by_someone`) says no ObserveCombat
  line (`fnv_ai::social`).

## 5. What actors do

- **Weapon** (engine `alert.rs`): in a combat state, or after SetAlert 1, the actor draws
  its weapon; back in Normal it holsters it [documented: Alert is "weapon out"].
- **Head**: in Alert and Lost it looks at its latest alarm (chest height), in Combat at its
  target; never over a look something else set (a conversation, a script's Look).
- **Searching** (`fnv_ai::alert`, actors run on their packages): in Alert and Lost the
  actor leaves furniture, walks to its latest alarm, looks about there for 4 s, then
  searches on: at the alarm again if it has moved more than 64 units, else at a random
  point within fCombatSearchInteriorMinRadius (256) or fCombatSearchExteriorMinRadius
  (512) of it [design: `GroupSettings` fallback radii; documented: GECK wiki
  Combat Search, minimum initial radius, medium radius for subsequent searches].
  [design: `fnv_ai::alert`] It walks, looks for 4 s, and counts three points as its share
  of one search. A walk that has not arrived after 30 s ends where it is; an unreachable
  point becomes a look in place. Lost party members wait until all have finished (section 2).
  [design, #3031] If every point of a complete `State::Alert` search had no navmesh path
  from the actor (e.g. a hostile behind a locked door or on another floor noticed through
  walls), the actor abandons that unreachable alarm (`Game::abandon_unreachable_alert`) and
  suppresses re-raising `Cause::Noticed` for that target for `Timers::alarm` seconds so it
  can return to `Normal` and carry out its package; actually detecting the target
  (`Band::Detected`) clears the suppression immediately and enters `Combat`. A `State::Lost`
  actor in `Search::Waiting` stays waiting for its party on the same alarm owner, while a
  `State::Alert` actor whose reachable `Cause::Noticed` alarm is still actively refreshed
  starts a fresh search after finishing one. Moving an actor to another space
  (`Ai::relocate` / `MoveTo`) clears stale alarms from the previous space
  (`Game::clear_stale_space_alarms`).
- **Combat**: it closes in to where it can attack and faces its target; the attacks are
  the combat AI's (docs/design/combat-ai.md). Cover and fleeing were built later (combat-ai.md §12.2, §12.6). A target
  it no longer detects (behind a rise, say) it keeps closing in on, whatever the
  distance, halving the gap each time the way is planned, until it sees it again or
  goes Lost; the combat AI keeps its distance to fight from meanwhile [design: below].
- **Continue During Combat** (package flag 26, owner's request 2026-10-11): as built
  today, an actor whose current package has it carries its package out in every combat
  state as if nothing had happened: no search, no stand. That reading came from the
  flag's name alone and **the original does not behave so** [observed: AI observer
  2026-11-11 and 12, #2155]: §5.2 has what the original does and the rule to build in
  its place. 399 of the 4,163 packages set the flag [observed 2026-10-11]; 251 of them
  are on some actor's list, of 291 NPC bases and 85 creature bases [observed
  2026-11-11]. Its state, weapon and barks are as for any other actor. Not for a
  teammate of the player on a Follow package: every follower's Follow package sets the
  flag, and in the original a melee companion goes after its targets [observed: the
  owner's playtest 2026-11-04, #1534], so such a teammate fights as any other actor
  and follows again after the fight.
- Back in Normal the actor goes back to its package's place, as after a random
  conversation. Actors not run on their packages stand where they are and only turn
  their heads.
  Already inside the package's place (a Sleep package "in cell", a radius it never
  left), it settles there again as on arrival: its bed or chair if free, a sandbox, a
  marker's heading (`Ai::back_to_package`, log `… is back in the place of <package>:
  settles there again`; issue #2013). In the original Easy Pete, fought off his chair,
  had his chair package back at the fight's end and sat again about 5 real seconds
  later [observed: AI observer 2026-11-10]; the bed case is not settled by that capture
  [design]. Smoke: `resident-resettles-after-fight`, `resident-resettles-in-bed`.
  Packages whose goal has no place to stay at (issue #2137) [design, unless tagged]:
  - **Patrol.** A walk to a point cut off by the fight, or a wait at a point cleared by
    the search, a warning or a flight: the patroller walks on to the point it was at or
    going to. Standing at that point, it goes on to the next one. A route walked to its
    end stays done ["Actor moves along patrol route continuously until another package
    evaluates", documented: GECK wiki Patrol Package].
  - **Ambush.** The ambusher walks back to its wait location ["When combat ends, the
    actor will return to the Wait Location", documented: GECK wiki Ambush Package].
    Sprung, it stands there and is not set to lie in wait again; whether the original
    re-arms it is not known.
  - **Escort, Find, Use Item At.** One not finished is taken up afresh at the next update
    (log `… takes up <package> afresh`), as after a search that leaves the loaded area.
    One whose goal was met stays done.

  Which patrol point the original resumes at, and how soon, is not captured. Smoke:
  `patrol-resumes-after-fight` (the issue's Nipton scene).

### Sandbox interruption [design]

A combat state that takes control cancels the sandbox's current choice before
holding, closing, searching, fetching a weapon or going to a combat post. Warnings
that stop a standing actor and spectator flight use the same cancellation. A package
with Continue During Combat keeps its sandbox; a warning still leaves an actor on
furniture alone.

Cancellation releases the abandoned walk, marker heading and furniture intent,
including a reserved chair not yet reached or held pending a script's StopLook.
The engine's existing furniture exit still finishes before physical walking resumes.
The canceled active behaviour and its deadline end too: an actor off its bed must
not remain logically asleep until the old sleep window ends. Repeated combat updates
leave the interrupting behaviour's own movement intact.

On return to the package, the sandbox chooses again from the actor's current place.
This applies both to StopCombat and to the last enemy dying, which can return directly
to Normal without a search. Its day schedule, random sequence and selection history
are retained; interruption neither blacklists the target nor records a pending
choice as completed. Failed-object retry policy, immediate object reuse, furniture
refusal feedback and activity durations are unchanged. This is an internal ownership
invariant, not a measured claim about the original game's resumption timing.

### 5.1 Rendered interruption check

[design] The opt-in resident aid
`NVF_PLAY_TEST_SANDBOX_INTERRUPT=actor:pending|seated:target:stop|control`
accepts placed editor IDs or hexadecimal form IDs, with `player` for the target.
`control` requires `pending`. Use god mode when the target is the player.
The aid waits for a drawn actor with loaded physics and either a real pending
object follower or matching sandbox intent and physical furniture state 3. It calls
the public StartCombat and StopCombat operations; it does not alter the sandbox,
its reservations, movement, or package selection.

The treatment must stay in Combat against that target, using Holding, Closing or
combat-post movement. Search/flee transitions, a package restart or a changed package
invalidate the run. Seated mode requires the furniture exit to finish before
StopCombat. Recovery requires a fresh choice followed by its completed active phase,
without a follower; furniture must physically reach state 3. The uninterrupted
control must finish its original selected object, not a replacement choice. Setup,
combat and recovery have bounded timeouts; only an explicit ordered PASS counts.

Smoke scenarios `sandbox-combat-recovery`, `sandbox-combat-recovery-control` and
`sandbox-combat-seated-recovery` use Chet's noon sandbox in GSGeneralStore at 1280×720.
These test the engine's state handoff, not original-game timing or sandbox parity.

### 5.2 Continue During Combat: the original, and the rule to build (#2155)

**Built** (#2155, `fnv_ai` alert `Ai::package_holds`): the rule below, items 1 to 4
and 6. Until then any actor on a package with the flag (but a teammate on a Follow
package) was kept on its package in every combat state, which was wrong in every case
measured: it was why a melee fighter such as Legate Lanius, on a Travel package to his
marker, never reached the player. Choices where the rule leaves room [design]: a Use
Weapon package with the flag still holds its actor (#2120, #2145); a Guard near a
reference (Remain Near Reference), a Guard whose post is not known and a Follow package
of a non-teammate do not hold; "on the way" is the actor still walking its package's
walk with the fight not yet having taken it up, so an actor that has started fighting
is not sent back by a package choice in the middle of the fight; the post of a "near
current location" Guard with no wander area is where the actor last stood out of a
combat state. Item 5 (the lenient Guard) is not built.

**What the flag does depends on the package type.** [documented: GECK wiki export, page
"Combat Package Flags" (`Combat.xml`); observed: AI observer 2026-11-11 and 12,
observer-checks.md checks 107 to 111, campaigns `cdc_leash` and `cdc_lanius`.]

| Package type | The wiki | Measured in the original |
|---|---|---|
| Travel | The actor goes on to its destination, firing at its target if it can. Once there its packages are evaluated again: a new package with the flag sends it on, one without lets it "resume normal combat behavior" | An actor **already at its destination** fights as any other: a knife trooper ran 500, 1,000 and 2,000 units to its enemy and fought up to 2,043 units from its post; Lanius ran 760 and 1,461 units and fought up to 2,557 units from his marker. No leash. When the fight ended Lanius had his Travel package again at the next sample and stood on the marker 3 to 5 s later. **On the way**: Lanius, made hostile 1,225 units from his marker with the player out of his sight, kept on toward the marker for 10 s before he went for the player (one capture; a search for a target he could not see would look the same) |
| Patrol | Travel behaviour to each patrol point, then on to the next | not measured |
| Find, Ambush, Use Item At | Travel behaviour on the way; at the object or place the actor "will drop out of combat and perform the normal package behavior" | not measured |
| Guard | The actor engages its target but "will not move outside the guard radius in order to pursue" it. Guard radius: package radius × fCombatGuardRadiusMult (1.5) or fCombatGuardRadiusMin (384), whichever is higher | Two packages held their knife trooper so: with the enemy inside that radius of the post (167 of 384; 154 to 502 of 768) it closed in and fought; with the enemy outside (654; 1,001 to 2,000) it stayed in combat, **stood where it was and never attacked**. It does not walk to the edge. Three other Guard packages did not hold theirs at 1.6 to 4.9 times the radius; all three have bit 2 of the Guard type-specific flags set [hypothesis that this is why]. After the fight the guards were back within their radius of the post |
| Follow | The actor fights but "will always try to stay within the follow radius of the leader": package radius × fCombatFollowRadiusMult (3.0) or fCombatFollowRadiusMin (512), whichever is higher | Not measured here. The owner's playtest (#1534): a melee companion goes after its targets. FalloutNV.esm sets fCombatFollowRadiusMult and fCombatTeammateFollowRadiusMult to 3.0 [observed: the GMST records] |
| Accompany, Dialogue, Eat, Escort, Sandbox, Sleep, Wander | "The flags do not work" | not measured |
| Use Weapon | not in the wiki's chart | #2120, #2145 |

Neither the wiki nor the captures tell melee from ranged: a rifle trooper on the same
Travel and Guard packages fired from 892 to 2,040 units and moved about as the trooper
with no package did (check 109). None of the 399 packages pins an actor "because it
is a sniper post".

**The rule to build** [design, following the original where it was measured; combat is
not a parity target, so where the original leaves a fighter useless the engine may be
kinder, item 5]:

1. **When the flag holds an actor.** Only in two cases; in every other the actor fights
   as any other actor does (closes in, its combat style's combat radius the only
   limit), whatever its weapon:
   - *On the way*: its package is a Travel, Patrol, Find, Ambush or Use Item At and it
     has not arrived yet. It keeps walking and attacks what it can from there: a gun
     fires, a melee fighter strikes only what comes within reach. On arrival the
     package choice runs again; when the choice is a package it is already at the place
     of (a stand-at-marker Travel such as Lanius's), it is free to fight.
   - *Guard radius*: its package is a Guard and its target is outside the guard radius.
2. **What the distance is measured from**: the package's place (the marker, the editor
   location, or the spot where "near current location" was resolved when the package
   started), to the **target**, flat. Not from the actor: inside the radius the actor
   may go wherever its target is.
3. **How large**, for a Guard: the package radius × 1.5, at least 384 (the two game
   settings above, read from the load order when a plugin sets them). A Guard whose
   type-specific flags have bit 2 set is not held [hypothesis from three packages; a
   Guard with no type-specific flags, the commonest kind, was not measured beyond 259
   units. Until settled, hold only Guards without bit 2, so no fighter is pinned on a
   guess]. Travel
   and the others: no radius, see item 1.
4. **When it goes back**: when the fight is over (no target left: dead, lost, or
   StopCombat) the package choice runs again and the actor walks back to its place and
   settles there as on arrival (`Ai::back_to_package`, already built). A Guard whose
   target leaves the radius stops pursuing; it stays in combat, stands and faces the
   target (a gun may still fire), and goes back to its post when the fight ends. Our
   choice for that case, since it was not measured: it returns to the post at once
   rather than standing at the edge.
5. **Kinder than the original** [design, for the owner]: a melee Guard whose enemy
   stands outside the radius and shoots it does nothing in the original. The owner's
   lenience fits here and only here: a Guard hit from outside its radius may treat the
   attacker as inside for as long as the hits keep coming. Not needed for Lanius.
6. **A teammate on a Follow package** stays as #1553 built it (fights as any other
   actor, follows again after). The wiki's follow radius (× 3, at least 512) is the
   measure to use if a leash is wanted there.

Smoke scenarios: `cdc-lanius-leaves-marker` (Lanius leaves `VLegateWaitPlayerMarker`
for a hostile player and is back on it after StopCombat) and `cdc-guard-radius` (a melee
actor on a Guard package engages a near player and stands for a far one).

## 6. What scripts see

| Function | Now | Source |
|---|---|---|
| IsInCombat | 1 in Alert, Combat and Lost; for the player, 1 while an actor in a combat state has the player on its target or alert list | [documented: Category:Detection; GECK wiki IsInCombat, "will return 1 if enemies are actively searching for the player"] |
| GetCombatTarget | in Combat and Lost: ITR's ForceCombatTarget, else the detected target with the highest value; while it detects none, the target it fought last, kept while that lives and is on its target or alert list (let go on death, `forget`, StopCombat, a new target, Normal); else none. Conditions run on Combat Target and the extender queries that ask for it read the same (`Game::combat_target_of`) | which of several: [engineering choice]; kept while unseen: [observed: npc-behaviour-compare.md §11, the original kept the player as combat target with GetDetected player 0]; when it lets go: [design, #2121], how long the original keeps it: #2010 |
| GetCurrentAIProcedure / GetCurrentAIPackage | Combat, Lost and Alert read COMBAT 13 / 5 (our Lost searches underneath) | Combat and Lost: [observed: npc-behaviour-compare.md §11, SEARCH and SEARCH_FOR_ATTACKER never appeared, an unseen target kept procedure COMBAT]; Alert: [observed: #7391's capture, a never-detected LvlFiendGun read 5 / 13 throughout, npc-behaviour-compare.md §11] |
| CreateDetectionEvent | queues an event at the calling reference (§4) | [documented] |
| SetAlert / GetIsAlerted | SetAlert's flag is kept on the reference (savebaked); GetIsAlerted is 1 with it or ITR's SetAlertNS, nothing else: not for a combat state (`Game::is_alerted`) | [documented: "purely an animation state"]; not in combat: [observed: GetIsAlerted 0 in every sample, 14,312 of them in combat, npc-behaviour-compare.md §11; owner-decision-captures.md od_15] |

What actors look like still counts the combat states: the weapon drawing and the
creatures' stance read `Game::alert_stance` (alerted or a combat state) [hypothesis: Alert
is "weapon out", Category:Detection], so a fight looks as it did before #2121. The IDLE
tree's own conditions read GetIsAlerted as scripts do: a node gated on `GetIsAlerted == 1`
alone (the mirelurk's and sentry bot's warnings, idles.md §14.1) no longer passes in a
fight; the gecko's combat idles, which also take procedure 13, still do (Lost too).

Furniture's fast getting-up set is chosen under `GetIsAlerted == 1` (furniture.md §2); the
engine's furniture picker answers GetIsAlerted 0 for now (`engine/nvforever/src/furniture.rs`,
`User::alerted`), so it is not reached.

Not yet when this was written: OnStartCombat / OnCombatEnd blocks, IsHostilesNearby,
GetPCDetectionState, combat groups, crimes. Built since: OnStartCombat and OnCombatEnd
(`fnv_game::awareness`), combat groups (combat-ai.md §12), crimes (crime-karma.md).
IsHostilesNearby (JohnnyGuitar) and GetPCDetectionState (JIP) are extender functions, left
to the extender work (extender-compat.md). StartCombat, StopCombat, GetAttacked and allies joining are in
combat-ai.md §6 and §10.

## 7. Line of sight, fixed on the way

Two faults in detection's line of sight showed in the first test (an alerted Fiend
switching between Combat and Lost every second):

- The ray stopped at the first actor's capsule and called the view clear, without
  looking behind it; the detector's own capsule (the ray starts inside it while physics
  moves the actor) made everything behind visible. The ray now goes on past actors.
- Small transparent things blocked sight: a "Transparent Small" fence beside the Fiend's
  path. Sight now passes the transparent layers, invisible walls, clutter, small debris
  and shell casings [hypothesis: by the layers' names].

The log says which: `out of sight (blocked)` or `out of sight (out of view)`.

## 8. Checks

- Unit tests: `fnv_game::awareness` (transitions, timers, events, No Combat Alert);
  `fnv-ai` tests `an_alerted_actor_searches_where_the_alarm_is_and_goes_back_after`,
  `continue_during_combat_keeps_the_package_going`,
  `an_actor_in_combat_stops_and_faces_its_target`.
- In the game, Violet among the Fiends, the player 3,000 units east at noon, standing:
  `nvforever --data <Data> --cell Goodsprings --pos=-43900,64896,7000 --play --hour 12 --no-voice --npc-packages FiendVioletRef --run-seconds 45`
  [observed 2026-10-11]: `alert: 1EFiendViolet 000F570B Normal → Alert: noticed the
  player, value -10.6, 3019 units away`, her NormalToAlert line, `searches for the player`,
  AlertIdle, `Alert → Combat: detects the player` at about 2,650 units, `stops and faces
  the player`, and `alert summary: 1 actors became Alert; changes: Normal → Alert 1,
  Alert → Combat 1; …; 2 Detection topic lines said`.
- The same 3,600 units off, sneaking, firing at her, with `NVF_PLAY_TEST_SCRIPT_MENUS=1
  NVF_PLAY_TEST_EQUIP=000E3778 NVF_PLAY_TEST_GIVE=0008ED03:50
  NVF_PLAY_TEST_CONTROL=0.1:sneak,14:weapon,17:reload,19:aimnpc,20:fire,20.2:fire` and
  `--pos=-43300,64896,7000 --run-seconds 40`: no alert before the shot; then `heard a
  bullet event of the player (level 50 …, 273 units away)`, `Normal → Alert: heard a
  bullet event`, a search at the impact, and `1 detection events, heard 1 times`.

- **Group cooldown** (2026-10-11): Cook-Cook's camp, the player 1,700 units south at
  noon, god mode: `NVF_PLAY_TEST_GOD=1 NVF_PLAY_TEST_SCRIPT_MENUS=1 nvforever --data
  <Data> --cell Goodsprings --pos=-43200,73000,7000 --play --hour 12 --no-voice
  --run-seconds 45`. Before: 12 Detection lines in 45 s (four NormalToCombat within
  29 s, eight CombatToLost from two fiends, one every 2–4 s); after: 4 lines (two "to
  combat", two CombatToLost, 15 s or more apart in the group) and 32 held back. The
  camp's fiends switch between Combat and Lost every few seconds (17 times each way in
  45 s); that flicker is older than this change and not looked into here.
- **The camp's Combat ↔ Lost flicker, fixed** (2026-10-12, playtest list): the fiends
  ran at the player, dropped behind a rise (`out of sight (blocked)`), and the combat AI
  let go of them the moment they did not detect the player: without a distance to fight
  from, the AI had them stand and face the player where they could not see, so after
  `lost` (3 s) they went Lost, searched, saw the player again and went back to Combat.
  Now the combat AI keeps a fighter (and its distance) for as long as it is in Combat,
  fighting the target it detected last, and an actor that does not see its target closes
  in on it. The camp, 45 s [observed 2026-10-12]: `alert summary: … Normal → Combat 4,
  Alert → Combat 1;` and no Combat → Lost at all (before: 17 each way).
- The Violet check above, on main 9ecb1be as on this branch (2026-10-11): she becomes
  Alert and sets off to search, but stays within 200 units of where she stood for the
  whole run (`ai summary … 1 on their way`) and never reaches Combat; reported, not
  looked into.

## 9. Next

- Combat AI on top of Combat: attacking with the actor's weapon, combat styles, cover,
  fleeing; OnStartCombat and the other script hooks; combat groups.
- Crimes and assault making actors hostile; NormalToAlertResponse; explosions as events.
- Tuning the timers and the search against the game (captures of GetDetected and
  IsInCombat over time, actor-behaviour.md §8).
