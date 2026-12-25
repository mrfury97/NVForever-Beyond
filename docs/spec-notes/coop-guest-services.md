# Spec note: services a co-op guest may use

Tags as in `nif.md`: `[documented]` cites a page or file, `[observed]` says what was
looked at, `[hypothesis]` is a reading that nothing has confirmed yet, `[design]` is
NVForever's own rule. Implementation: `crates/fnv-game/src/coop.rs`
(`Game::guest_lines`), `crates/fnv-game/src/coop_services.rs` (the doctors), tests
`crates/fnv-game/tests/coop_guest_services.rs` and `coop_guest_doctor_data.rs`.

Rule [design]: in default co-op a guest may talk to vendors and to generic service NPCs
(casino chip dealers, doctors, repairmen and the like) and uses their services in its
own game, with no quest dialogue; each service has to work for the guest all the way
through. Party mode lifts the quest restriction and is a separate change.

## 1. How the original marks a service

- **A service is a dialogue line, not an NPC flag.** What reaches the player is a line
  whose result script opens the menu or does the work. The vendor service flags of an
  actor's AI data (Repair, Recharge, Training and the categories it sells,
  `docs/spec-notes/vendor-services.md`) describe what a vendor stocks; they do not by
  themselves put a choice in a conversation [observed: `fnvtool esm decode` of a repairman's repair
  line is an ordinary line of its dialogue topic whose result script opens the repair
  services menu. 2026-12-06, FalloutNV.esm alone, probe: the data test
  `a_guest_talking_to_a_masters_doctor_is_offered_only_services_and_goodbye`
  (`crates/fnv-game/tests/coop_guest_doctor_data.rs`) counts the repair, crafting and
  service lines and the guest lines of the whole set].
- **Repair**: what the function does is [documented: GECK wiki ShowRepairMenu]: the
  calling actor's Repair skill is used, and the caps paid go to that actor. Its opcode,
  0x117A, is [observed: FalloutNV.esm's compiled scripts lined up with their shipped
  source, which is how `schemas/script/functions.json` gets its opcodes,
  `docs/spec-notes/script-functions.md`]. Implemented by `functions::misc::show_repair_menu`,
  `crate::repair`.
- **Crafting at a vendor**: the function opens the recipe menu of a category
  [documented: GECK wiki ShowRecipeMenu]; its opcode, 0x1250, is [observed: the same way as
  0x117A].
- **Barter, Caravan** [documented: GECK wiki ShowBarterMenu, ShowCaravanMenu]: already a
  guest's before this note. **Chip exchange**: a line that both removes and adds items,
  one of them a casino chip [observed: `fnvtool dialogue lines --quest vDialogueCasinoCashier` and
  `fnvtool esm decode` of the result scripts of the cashiers' lines, QUST vDialogueCasinoCashier
  0x00144F34, e.g. INFO 0x00145C76 (topic vDialogueCasinoCashiervCashierTheTopsTopic039),
  FalloutNV.esm 1.4.0.525, 2026-12-13; the data test `coop_guest_doctor_data`].
- **Doctors** [observed: `fnvtool esm decode` of the doctors' INFO, QUST and SCPT records, e.g. QUST
  VDoctors 0x000CE959, INFO 0x000CE87F and 0x000CE882, SCPT 0x0013A7F6; the same facts as the header of
  `coop_services.rs`]: a doctor's rad removal line sets a stage of a doctor quest and takes
  the caps; its result at that stage restores the player's radiation. A heal or addiction
  cure line sets the doctor's own Variable01 (1 heal, 2 cure) and takes the caps, and the
  doctor's object script then holds the player's controls, fades the screen and, after a
  few seconds, sets the quest's stage that heals or cures. The doctor quests have no
  objectives and their stages only see to the player.
  A doctor's script counts as a doctor's when its GameMode blocks (the procedure a guest's game runs)
  name only doctor quests; a quest named in its other blocks (the first town's doctor, base
  0x00104C0C, has a story quest of his own there) does not take it out [design].
- **A clinic's doctor keeps her services under her own talk quest** [observed: `fnvtool dialogue
  lines --quest vDialogueMedicalClinic`, `fnvtool script decompile --form` of the lines' INFO records
  and of SCPT 0x001649E1 and 0x00176ACA, `fnvtool esm decode` of NPC_ 0x000EC7A3 and QUST 0x001474CB,
  0x00176ACB; FalloutNV.esm alone, 2026-12-09]: Doctor Usanagi's (NPC_ 0x000EC7A3) greeting
  INFO 0x0014B056 offers her topics, all held by her talk quest vDialogueMedicalClinic
  (QUST 0x001474CB). Her heal topic's lines (INFO 0x0014CCCB, 0x0014CCCC, 0x0014CCCD, one per health
  band) run no script and offer the paid heal lines (INFO 0x0014CCC0, 0x0014CCBB, 0x0014CCB9). Those
  hold the player's controls, start the timer quest ImplantTimerQuest (QUST 0x00176ACB), set her
  Variable01 to 1, take the caps and move the clock on. Her object script (SCPT 0x001649E1) then heals
  through VDoctors' stage 10, as the generic doctors' scripts do. Her implant lines (INFO 0x0014C128 and
  the others of that kind) give the player the implant's perk, take the caps, count the implant
  in her talk quest's variables, hold the controls and start the same timer quest. The talk quest
  has no stages and no objectives, and its script holds only variables. The timer quest has none either;
  its script waits, fades the screen, gives the controls back and stops its own quest.

## 2. What a guest is offered [design]

`Game::guest_lines` is the set of dialogue lines a guest may choose:

1. lines whose begin or end script opens the barter, Caravan, repair or recipe menu, or
   exchanges chips;
2. the doctor service lines (`Services::lines`), decided by what the line does and not by
   the quest that holds it: its scripts only take the payment, set a stage of a doctor
   quest or (said by a doctor) set the speaker's actor value or give the player a perk (an
   implant), hold the player's controls, start a procedure's timer quest
   (`Services::procedures`: no stages, no objectives, a script that only waits, fades and
   gives the controls back, and stops itself) and write the variables of a talk-state quest
   (`Services::talk_state`: no stages, no objectives, a script of variables only). Any other
   quest it names or starts makes it the host's;
3. a casino's weapon check, decided by what the line does in the same way: its scripts only
   activate a checkpoint (`Services::checkpoints`: an object script that puts the player's
   items of a type into a container and gives them back from it, and writes no quest but a
   talk-state quest), turn the speaker to its next package, hold the controls a moment, start
   the casino's watch (`Services::watches`: no stages, no objectives, a script that only
   watches the player's weapon and sends a trespass alarm) and write only a talk-state quest
   [observed: `fnvtool script decompile --form` of the Tops greeter's INFO 0x00128585,
   0x0012857F and 0x0016230D, the frisking triggers' SCPT 0x001287E2 and 0x001287E3 and
   QUST 0x001292AC; pair run n95l2, where a guest was told the greeter had nothing for it].
   Even when the host is elsewhere, the guest's typed hand-over stores its weapons
   locally under the locker reference (`Game::coop_check_in`). At the Tops, exit door
   0x0012858F (SCPT 0x001287E4) activates trigger 0x001287E8 as the player on the
   normal route. Its SCPT 0x001287E2 uses RemoveAllItems to return locker 0x00127D84.
   This restores only the guest's recorded items once (`Game::coop_check_out`).
   The host's lockers and companions keep their inventories [`fnvtool script decompile
   --form`, FalloutNV.esm, pair run n95o2].
4. until nothing more is added, lines whose choices (TCLT) offer a topic holding such a
   line, or whose topic links ("add topics", NAME) add one. The second matters for shops:
   a keeper's first line reaches the barter line only by adding a topic that adds the
   barter topic, with no choice between them [observed: `fnvtool esm decode`, the Novac gift
   shop's keeper: INFO 0x0008D08E adds the topic of INFO 0x00090A73, which adds the topic
   whose begin script (INFO 0x0008D08B) opens the barter; the data test asserts the three
   lines are guest lines]. Before, such a keeper offered a guest only Goodbye, so the
   guest was given no Talk prompt at all. A line is followed through the topics it adds
   only if its own scripts call nothing or only open a trade menu, as a farewell is
   accepted only when its scripts call nothing: a quest's reward that sets a stage and
   also adds the shop's topic stays the host's, so no story script of it runs in the
   guest's game. The data test asserts that no guest line outside the menu and doctor
   service lines sets a stage of a quest but the doctors'.

Everything else a speaker has is the host's: a guest's choices are cut to this set plus
Goodbye (`Game::guest_choices`). Lines that call `ResetHealth` by themselves are not in
the set: a quest's reward heal is the story's.

## 3. Who it acts on [design]

The guest's game runs the chosen line's scripts itself (`Game::run_info_result`), where
the player is the guest's character: caps leave the guest's inventory, rads and health
change on the guest, and the repair menu lists and mends the guest's own items and takes
the guest's caps. The doctor's object script that a guest's line sets going runs in the
guest's game for a while (`Game::guest_own_refs`); the host's doctor is never told and
the host's player is never touched. The doctor is a placed actor, whose scripts the
guest's game otherwise leaves to the host's world (`Game::host_runs_script_of`); a doctor
a guest's line has set going is the exception for its GameMode block only, the procedure
(it runs once the conversation is over, as the game is held while it goes on), for 30 s
or until the doctor dies. Its other blocks (OnHit, OnDeath, MenuMode) are the host's
world's and its story's, and never run in the guest's game. What these scripts change of
the guest's items and spells is the guest's own, not the host's story
(`Game::guest_service`).

If the guest leaves the co-op game or the doctor is killed while the procedure runs, the
procedure is dropped and nothing of it goes on (tests
`a_guest_that_leaves_mid_procedure_drops_the_doctors_script`,
`a_guests_doctor_runs_its_procedure_and_not_its_story_blocks`). A dead vendor cannot be
talked to (`a_guest_cannot_talk_to_a_dead_vendor`); a hostile vendor and a guest that
disconnects with the barter menu open have no code path of their own to test: the guest's
game is the one that ends.

## 4. Not covered here

- Services that change the player's face or name (barber, plastic surgeon, name menu)
  [hypothesis: they act on the guest's own character the same way, but the new
  appearance is not yet shared with the other players, so they stay the host's].
- Quest dialogue with service NPCs (a doctor's own story lines): Party mode.
- **The vendor's stock and caps are not host-authoritative** [design: known gap, inherited
  from the barter this note builds on]. Barter and repair run on the guest's own copy of
  the vendor, so the host and a guest who buy the same unique item at the same moment
  both get it, and the vendor's caps differ between the games. Tracked in
  https://github.com/LootJunkieAzza/NVForever/issues/6396 (#6396).
- **Party mode** (#5994) lifts the quest restriction; it must not take a service away. Once
  both are merged its `party_host_only` set (which hides the services that would run on the
  host's screen) has to leave out every line of `Game::guest_lines`, which a guest runs on
  its own game.
