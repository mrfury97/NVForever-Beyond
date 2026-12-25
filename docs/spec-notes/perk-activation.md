# Spec notes: perks' activate choices — Cannibal and Mister Sandman

Clean-room description in plain language. Tags as in the other notes: **[documented]**
(public source cited), **[observed]** (read from the owner's masters with `fnvtool esm
decode` and `fnvtool script decompile`; nothing quoted beyond names, labels and FormIDs),
**[hypothesis]**, **[design]**. Sources: the GECK wiki's Entry Point page (the owner's
export, `Misc.xml`), the function catalogue (StartCannibal, GetCannibal, HasBeenEaten,
GetSandman), xEdit's PERK definition.

Code: `fnv_game::activate_choices` (the choices, the acts), `fnv_game::data::EntryPointDef`
(EPF2, EPF3, the entry's script unit), `fnv_game::crime::player_cannibalized`; the engine's
`script.rs` (`Runtime::by_hand` opens the list, `Runtime::pick_activate_choice`),
`script_hud.rs` (`activate_panel`), `activate.rs` (the default action activated again).
Tests: `crates/fnv-game/tests/perk_talk.rs`, nvf-play `activate/tests/perk_choice_tests.rs`.
Smoke: `perk-cannibal-devour`, `perk-robot-deactivate`, `perk-sandman-refused-awake`. Capture jobs: `tools/capture/probes/actor_changes.toml` ac4, ac5 (run
2026-10-18; ac5 and ac5b crashed the game on an awake and an unconscious victim; ac5c, on
a sleeping one, did not).

## 1. The records [observed]

Seven PERK entries in the ten masters carry a button label (EPF2): Cannibal "Devour",
Ghastly Scavenger "Devour", Dine and Dash "Dine and Dash", Mister Sandman "Murder",
Robotics Expert "Deactivate" (FalloutNV.esm), Honest Hearts' Devour and Old World Blues'
Robot Compliance "Deactivate" (0x0100C88F, the same entry as Robotics Expert's). All seven:

- PRKE type Entry Point, DATA `1B 09 02`: entry point code 27, function 9, and a third
  byte 2 [observed]. The wiki's entry point list starts with "Activate: run when the
  player activates something; presents a choice list to the player that can trigger a
  script" [documented]; code 27 is that one and function 9 "Add Activate Choice"
  [hypothesis by elimination: no other entry carries a button or a script]. The third
  byte is taken as the number of condition tabs [hypothesis].
- EPFT 4 (a script), EPF2 the label, EPF3 Run Immediately off, then SCHR/SCDA/SCRO: the
  entry's script [documented: xEdit PERK].
- Conditions: PRKC 0 on the perk owner (IsSneaking 1, IsChild 0, Mister Sandman's tab 0
  only IsSneaking), PRKC 1 on the activated thing (Cannibal: HasBeenEaten 0, GetDead 1,
  GetIsCreature 0 or GetIsID of one creature; Ghastly Scavenger: creature types 4 or 5;
  Mister Sandman: not a child, not essential, alive, conscious, not in
  MisterSandmanFaction, not a creature, GetSleeping not 0; Robotics Expert and Robot
  Compliance: tab 0 only IsSneaking, tab 1 alive, not essential, GetUnconscious 0,
  GetIsCreatureType 6 (Robot), GetDetected PlayerRef 0, and GetIsID not one of twelve
  robots) [observed].
- Scripts [observed]: Cannibal `StartCannibal Player`, `Player.RestoreAV Health 25`,
  `Hunger 25`, `DamageAV RadiationRads 2`, `RewardKarma -1`, `ModPCMiscStat "Corpses
  Eaten" 1`, and Meat of Champions' effect when the player has that perk; Ghastly
  Scavenger 50/50/5; Dine and Dash gives `NVCannibalFood` (Human Remains); Mister Sandman
  `StartMisterSandman Player`, `RewardXP 50`, `ModPCMiscStat "Sandman Kills" 1`; Robotics
  Expert and Robot Compliance `SetUnconscious 1`, `player.RewardXP 10`, `ModPCMiscStat
  "Robots Disabled" 1`.
- Idles [observed]: `StartCannibal` (`3rdP_Cannibal.kf`, condition GetCannibal 1);
  `SandMan` and `SandManFloor`, folders conditioned on GetSandman 1, with children
  SandManBedLeft / BedRight / FlrLeft / FlrRight conditioned on GetFurnitureMarkerID
  1 / 2 / 3 / 4. Sounds: `NPCHumanPerkCannibal`, `NPCHumanPerkMrSandman`.

## 2. The choice list (NVForever's rule)

- When the player activates something by hand (E, or a test aid's activation), the
  entries of the perks the player owns (the rank rule of `crate::perks`) whose tab 0
  conditions pass on the player and tab 1 conditions on the target are offered
  [hypothesis: tab 1 is the target]. Offered: a box titled with the target's name listing
  the labels in the entries' priority order, then the default action — Search on a
  corpse, else Talk [design: the wiki's "choice list"]. The original's list on a corpse with
  Cannibal is a box in the middle of the screen (MenuMode 1001): a question for a title,
  "Devour" first and "Search" under it, no more; the crosshair's prompt before it stays
  the corpse's plain Search [observed: `p52c_cannibal_9523`, 2026-12-24]. The box
  is a message box menu (MenuMode 1001); 1–9, a click or Enter picks.
- A picked choice runs its script with the target as the calling reference and the
  player as the action reference [observed: the fragments name no reference for
  StartCannibal / StartMisterSandman, so the act starts on the target]. The default
  action activates the target again as E does, without the list.
- Run Immediately is read but changes nothing: every shipped entry has it off.
- **On an actor E otherwise does nothing to** (hostile to the player, or a creature with
  nothing to say: combat-ai.md §13.3) E opens the list too when the perks offer a choice on
  it at that moment, and does nothing when they offer none [documented: Robotics Expert's
  DESC, "sneaking up on a hostile robot undetected and activating it will put that robot
  into a permanent shutdown state"; #3479]. There is no default action then: the last
  button, Cancel, closes the list, so E never talks to a hostile actor or picks its pocket
  [design]. The conditions are run on the key press only and the crosshair is as without
  the perk (nothing over a hostile actor, #2536; the name over the other) [hypothesis: what
  the original's crosshair and list show is
  observer check 3479-robotics-expert-deactivate].
- Known limit: a list opened on an actor that was talkable keeps its default action (Talk)
  though the actor turns hostile while the list is open; picking it activates the actor as
  when the list opened.
- **The X-13 robot test** (OldWorldBlues.esm, SCPT 0x01006DA6) watches `GetDetected Player`
  on its three robots until all three read GetUnconscious 1 or one detects the player, the
  ones already shut down included [observed: SCTX of OldWorldBlues.esm SCPT
  0x01006DA6]. An unconscious actor
  (SetUnconscious) therefore detects no one, its pairs held in the Hidden band from the
  call on (`Game::forget_detected_by`, `Game::detect`) and measured as usual once it is
  awake [documented: GECK wiki SetUnconscious, unconscious actors "will not use
  AI behavior"; hypothesis: detecting is part of it,
  observer check 3479-robotics-expert-deactivate].

## 3. The acts

- **StartCannibal eater** on a victim: GetCannibal 1 on the eater at once and for the
  next 8.5 s [documented: "while in the cannibalism animation"; observed: `p52m`, below;
  capture ac4, 1 at once and still 1 after 600 frames, the player not at the corpse], 0.8 s
  past the clip's 7.667 s (`3rdP_Cannibal.kf`), or until the eater dies [design];
  HasBeenEaten 1 from the start of the act, saved [observed: 1 already 0.2 s after the
  choice, below; ac4, away from the corpse, still 0 after 600 frames: not copied]; the eater plays the StartCannibal
  idle and its sound [hypothesis by name]. "A crime against nature" when seen [documented:
  Cannibal's DESC]: every witness turns on the player as for an assault [hypothesis].
  The catalogue says the eater "regains some health" [documented], but StartCannibal
  itself changed neither health nor karma [observed: ac4]: both come from the perk
  scripts' RestoreAV and RewardKarma [observed].
- **NVForever's player in the act** (#9523; `idles.rs` `hold_activate_idle`): third person
  from the choice to the act's end, then the view as it was; the weapon is put away and
  stays away; moving, activating and the view key are turned down [observed, below], and so
  are the Pip-Boy, V.A.T.S., drawing, weapon swaps and crouching or standing up, as for a
  drink (idles.md §16) [design]. Looking about stays free [design: not captured]. A death,
  a load or a knockdown ends the hold: the view is the player's own again (after a load the
  save's, after a knockdown once they are up) [design]. A save made during the act keeps the
  player's own view [design]. Mister Sandman's act has a third-person clip too and does not
  switch the view: not captured.
- **What the player sees of the Cannibal act in the original** [observed: capture job
  `p52l_cannibal_ai_on_9523` (three corpses, a pistol drawn) and
  `p52m_cannibal_view_key_9523` (four corpses), 2026-12-24, save nvfairport, sneaking,
  "Devour" clicked in the list; #9523]:
  - Chosen in **first person, the view goes to third person** within 0.2 s, IsPC1stPerson 0,
    the camera close behind the player at first and then at its usual distance: the player
    crouches over the corpse and eats, no weapon in the hands. There is no first-person act.
  - It ends by itself (GetCannibal 0), and **the view is back in first person** at that same
    sample. Chosen in third person the view stays there.
  - From the click on "Devour" to the end it takes **8.5 s whether the weapon was out or
    not** (`p52m`: holstered before 8.49 and 8.48 s, a pistol drawn 8.51 s, each to about
    0.15 s; `p52l`, drawn, 8.4 to 8.6 s). So putting the weapon away does not take the
    0.8 s over the clip's 7.667 s; what does is not known.
  - A drawn pistol is away (IsWeaponOut 0) 0.31 s after the click, and is not drawn again
    by itself after the act.
  - **The view key is not taken during the act**: pressed 3.1 s in, the view stayed in
    third person, and was first person after the act as without the key. Pressed after the
    act it changed the view at once (one trial).
  - **The player is held**: forward pressed from about 5.5 s in until just before the end
    moved nothing; the same press after the act moved the player 450 units (one trial).
  - The sneak word stays on the screen, and the karma message comes at the start.
  - HasBeenEaten was 1 from 0.2 s on, not at the end.
  - With the AI switched off (`tai`) the act does not end (`p52c_cannibal_9523`: GetCannibal
    still 1 after 50 s).
- **StartMisterSandman killer** needs a victim asleep in a bed (GetSleeping 3). On Ringo,
  asleep in his bed at 23:00 (GetSleeping 3, the player MoveTo'd beside him), it worked:
  GetSandman 1 at once and after 60 and 180 frames, 0 after 420; Ringo alive (GetDead 0)
  at once and after 60 and 180 frames, dead after 420 [observed: capture ac5c,
  2026-10-18, nvftest]. So the victim dies, silently [documented: "the silent
  sleeping-NPC kill"], when the act ends, which NVForever puts at the SandMan clips'
  5.967 s [observed: the four `SandMan*.kf`; hypothesis: the end is the clip's, the
  capture bounds it between 3 and 7 s]; the kill is the killer's, so karma and murder are
  judged as for any kill by the player (who the original records as the killer is not
  captured: the GetKiller step did not compile). Called by a script on an awake actor,
  and on one a script made unconscious, it crashed the original [observed: captures ac5
  and ac5b, once each, on Joe Cobb]: NVForever refuses it on any victim not asleep in a
  bed, and nothing happens (the call fails in the trace) [design: the crash is not
  copied]. The killer plays the SandMan child idle whose GetFurnitureMarkerID condition holds on the
  victim, else the first [hypothesis], and the sound.
