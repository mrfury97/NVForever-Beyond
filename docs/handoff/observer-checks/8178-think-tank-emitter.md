# Where does the Think Tank's Sonic Emitter hand-over break in NVForever?

Priority: P1 (Old World Blues: without the emitter X-8's Advanced test, the Sonic Emitter
Upgrade and every force field in Big MT are out of reach)
Needs: OldWorldBlues.esm (the owner's install, read-only) and `fnvtool`; for step 4 the
original, a new Old World Blues game at the Think Tank's first talk, a person at the
keyboard.
Spec: #8178 (player report R-7Z7TEHEQ); [dialogue.md](../../spec-notes/dialogue.md) §1.2
(shared lines), §3.4 (follow-ups), §4 (priority).

The path, from the issue's decode of OldWorldBlues.esm [documented: #8178, fnvtool script
decompile / esm decode]: agreeing to help (Topic031, INFO 0x0101355E) → its follow-up
0x0101131D (Topic000/001/008) → through 0x01014330 the closing choices (0x01014328 and
0x01014323), which have no line of
their own and share [0x0101356E, 0x010153F9, 0x01013559] → 0x010153F9 (Say Once, another
member through ANAM) opens the scene → its last line 0x010153FC offers 0x010153E8,
0x010153E6, 0x010153E7 → the 15-line follow-up chain 0x010153FD … 0x0101540B, whose last
line's (0x0101540B) end script gives the player the Sonic Emitter and its ammunition.

What NVForever does with that shape [observed: the synthetic copy in
`crates/fnv-game/tests/dialogue/sonic_emitter_scene.rs`, #8178]: the closing choice says
the Say Once scene line (the gate line is past once NVDLC03MQ02 is 10), the scene offers
its three choices, each of them walks all 15 chain lines with alternating fixed speakers
said through Dr. Klein (GetIsID), and the last end script runs. So the break is in a detail
of the data the issue does not quote, or in how the player got there. Each rule below would
turn the path off (the same file pins NVForever's behaviour for 1 and for a Goodbye scene
line); check them against the data first (no game run needed):

1. **Is 0x010153F9 the follow-up (TCFU) of any line?** `fnvtool dialogue lines --all`
   and search the follow-ups. If it is, `Game::select_choice_line` passes it over while
   another line of the topic can be said (the Topic001 rule, observer check 37,
   dialogue.md §3.4), so the closing choices always say the fallback 0x01013559 and the
   scene never plays. Same question for 0x0101356E.
2. **The owning quests' priorities** of 0x0101356E, 0x010153F9 and 0x01013559
   (`fnvtool dialogue lines --topic <closing topic>`): `GameData::lines_tried` sorts shared
   lines by their own quest's priority (dialogue.md §1.2), so a fallback of a higher
   priority quest comes first. Also the INFX indices of the three pairs and their QSTI.
3. **Every line from 0x010153F9 to 0x0101540B**: the Goodbye flag (a Goodbye line ends the
   talk before its follow-ups, `Game::finish_line`), Say Once, its conditions (and its
   quest's) for Dr. Klein as speaker and the player as target (a line with a fixed speaker
   and no GetIsID / group condition of its own or of its quest is refused for Klein,
   `Game::fixed_speaker_refuses`), choices next to follow-ups (§3.4). `fnvtool dialogue
   talk` with Dr. Klein after Topic031 shows which line each step takes.
4. **In the original**: after agreeing to help (Topic031), pick Topic000 (or 001/008) until the closing
   choices; pick the first of them (topic 0x01014328); note each speaker; when the talk
   ends, `player.GetItemCount NVDLC03WeapSonicGunRevelation` (expect 1) and
   `GetStage NVDLC03SonicEmitterQuest` once 0x010153E3/0x010153E4 have been asked (expect
   10). Then, in a second run, leave the talk with Tab where it allows (at 0x0101131D's
   choices or the closing choices) and talk to Dr. Klein again: is the scene still
   reachable, and from which choice?

## What the data answered (2026-12-19)

Read with `fnvtool dialogue lines --all`, `dialogue topics --topic`, `esm decode` and
`script run` over FalloutNV.esm + OldWorldBlues.esm (the FormIDs above are in that load
order) [observed]:

1. **Yes: 0x010153F9 is a follow-up.** INFO 0x010153DD (topic 0x010153D7, a question
   about the radar fence) names it as its only follow-up. 0x0101356E is one too (of
   0x01013570, under its own topic). So `Game::select_choice_line` passed 0x010153F9
   over on every closing topic and said 0x01013559: the scene never played. This was
   the break. A headless run and a game run of a build from before the fix picked the
   closing topic 0x01014328 and got 0x01013559, with no emitter; with the fix (a shared
   line, and a follow-up of another topic's line, is no longer passed over:
   dialogue.md §3.4) the same runs get 0x010153F9, the scene, and after the chain's
   last line one NVDLC03WeapSonicGunRevelation and 150 AmmoSmallEnergyCell
   (`crates/fnv-game/walkthrough/old-world-blues-emitter-handover.actions.json`, smoke
   `mq-old-world-blues-emitter-handover` and `owb-think-tank-emitter-handover`).
2. **Priorities and indices do not come into it.** Every line on the path belongs to
   NVDLC03DialogueKlein (0x01003256, priority 55), the only QSTI of the closing topics.
   Ten topics share the scene line: 0x01014323, 0x01014324, 0x01014326, 0x01014327,
   0x01014328, 0x01014329, 0x010153D7, 0x010153DC, 0x010153DF, 0x010153E0. Their pairs
   put 0x0101356E, then 0x010153F9, then 0x01013559 (0x01014328: indices 1, 2, 3, and
   0x0101432F at 6; 0x01014324 lists 0x01013559 first, so it never opens the scene).
3. **No flag or condition is in the way.** 0x010153F9 is Say Once and not Goodbye; no
   line from it to 0x0101540B has the Goodbye flag. Each line's only condition is
   GetIsID NVDLC03DoctorKleinLVL (0x0100D628) on the subject, with fixed speakers Dr. O,
   Klein, Borous, 8 and Dala. The scene is 0x010153F9 → 0x01012D13 → 0x01012D14 →
   0x010153FA → 0x010153FB → 0x010153FC (choices 0x010153E8, 0x010153E6, 0x010153E7),
   then 0x010153FD … 0x0101540B. The last line offers four topics; two of them
   (0x010153E3, 0x010153E4) share 0x010153F2, whose chain ends in 0x010153F8 (Sonic
   Emitter Upgrade 10).
- **The technologies question.** Topic 0x01013544 stores the chain 0x01013555 …
  0x01014330 first and 0x01013559 last. Its first line is the follow-up of another
  topic's line, so the question is answered with the
  chain, whose last line offers three topics that lead on to the closing topics; after
  the scene a closing topic says 0x01013559, which offers the way to the Sink's chip
  (the walkthrough `old-world-blues-sink.actions.json` now goes that way).
- **Leaving early.** From agreeing to help to the first closing choice every line ends
  on choices or a follow-up, and a player cannot leave a list of choices, so the scene
  cannot be skipped by leaving. A game already past the first talk with no emitter
  (made before the fix) does not get the scene back: later greetings do not lead to a
  closing topic. What is left there is the emitter in X-8's dig spot container
  NVDLC03X8CaveMoundSonicGun (0x0100AD02) [documented: #8178].
- **Sound data found later.** The Sink jukebox's script only swaps an emitter the
  player holds for another model (SCPT 0x0100D36B [documented: #8178]); its line for a
  player with none (INFO 0x01014AA9) has no result script. No sound data pick-up gives
  an emitter, in the data as in the report.

Step 4 (the original, a person at the keyboard) is still open: it would confirm that the
original says 0x010153F9 on the closing choice (observer check 37).
