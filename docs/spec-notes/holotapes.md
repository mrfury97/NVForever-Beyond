# Holotapes: Sound and Voice notes

How NVForever plays the notes (`NOTE`) that are not read but heard: holotapes and audio
logs, from the Pip-Boy's Notes list (DATA page, Misc tab; [pipboy](pipboy.md) §5.3).
ESM gap audit row 14 (docs/handoff/esm-gap-audit-2026-10-21.md). Code:
`crates/fnv-game/src/holotapes.rs` (what a note plays), `engine/nvf-play/src/holotape.rs`
(playing it), `engine/nvf-play/src/pipboy/data.rs` (the list).

## 1. The record

- `DATA` is the note's type: 0 Sound, 1 Text, 2 Image, 3 Voice [documented: xEdit
  wbDefinitionsFNV.pas NOTE, as `schemas/fnv/objects.json` records it; GECK wiki
  GetNoteType]. The GECK's Note window: "Sound: to select a sound file … Voice: to select
  the topic" [documented: GECK wiki Notes].
- `SNAM` is a union by type: a Sound note's sound (SOUN), a Voice note's speaker (an NPC
  or creature) [documented: xEdit; GECK wiki GetNoteSound "the Sound parameter of a
  Sound-type Note", GetNoteSpeaker "the Speaker parameter of a Voice-type Note
  (holotape)"].
- `TNAM` is a union by type too: a Text note's text, a Voice note's topic (DIAL)
  [documented: xEdit; GECK wiki GetNoteTopic].
- `ONAM` is the note's quest. The wiki says a holotape's topic's quest must be among the
  note's quests "for it to play" (SetNoteTopic notes) [documented]; NVForever does not
  test it [design: every master's holotape has the line it names, §2].

## 2. The masters' holotapes [observed: the masters' NOTE records, 2026-10-21]

- FalloutNV.esm: 894 notes, 853 Text, 5 Image, 34 Voice, 2 Sound. Both Sound notes
  (NoteText01, NoteText02) name no sound. Of the 34 Voice notes, 24 are left over from
  Fallout 3 (Lamplight, Keller, Jaime's holotapes …): they name no speaker and their
  topics have no line in the load order, so they have nothing to play. The other 10
  name a speaker and a topic.
- Nine of those topics hold one line, the holotape's, whose responses (2 to 6) are the
  tape read out in order (e.g. VMQ01BeagleJournalNote: PrimmDeputy, topic
  VMQ01BeagleJournal, line 001618B7, six responses, about 32.5 s in MaleAdult11).
- One, JacobstownAudioLog01, names the topic GREETING (5,300 lines) and the speaker
  JacobstownSurvivor; the line meant is the one with the condition
  `GetIsID JacobstownSurvivor == 1` (0013DBBF, quest vDialogueJacobstown).
- The add-ons: Dead Money 5, Old World Blues 3, Lonesome Road 8 Voice notes, each with
  speaker and topic; Honest Hearts and Gun Runners' Arsenal none. No master has a Sound
  note that names a sound.

## 3. What NVForever does

- **Which line.** From the topic's lines in topic order (`GameData::topics`): the first
  whose fixed speaker (ANAM) is the note's speaker or that has `GetIsID <speaker> == 1`
  on the subject; else the first that names no speaker that way; else the first
  [hypothesis: fits every master's holotape, §2; the line's other conditions are not
  tested, as the speaker is not in the world].
- **Its sound.** Each response's voice file as for any line said by the speaker's base
  (`fnv_voice::VoiceBank::file`: `Sound\Voice\<plugin>\<voice type>\<file>.ogg`, the
  voice type from the speaker or its template; [voice](voice.md)), played one after
  another in record order, at full volume, not placed, in the Voice category (the voice
  volume and the "Dialogue voice" switch apply) [hypothesis: the tape plays through the
  Pip-Boy as a conversation's line does]. When the speaker's voice type has no file for
  a response, the line's fixed speaker's (INFO ANAM) is tried
  (`VoiceBank::recording_file`): Dead Money's Dog Command Tape (NOTE 0x0100DFCF) names
  Dog as its speaker while its line (INFO 0x0100DFC7) is God's, "spoken in God's voice",
  and its one file is in God's folder (`nvdlc01creatureuniquegod`) [observed:
  DeadMoney - Main.bsa, #3022; hypothesis: the original plays that file]. A response
  with neither file is skipped and logged.
- **Picking.** Use on a Sound or Voice note's row (click, Enter, Space, the test aid's
  `key=use` or `note=<FormID>`) starts it from its beginning; one holotape plays at a
  time, so another pick stops the one playing (or paused) first; using the one playing
  pauses it, and using it again goes on from there [owner 2026-10-27; the original's
  menu file names the button "Stop Audio" then, map_menu.xml]. A pick made before the
  voice index is built (its thread, at start) waits for it.
- **While it plays** it goes on with the Pip-Boy put away [owner 2026-10-27] and is
  held by the pause menu [hypothesis]. The Pip-Boy radio is left as it is [hypothesis:
  whether the original mutes the radio under a holotape is not known].
- **On the page.** A Sound or Voice note shows the audio meter at the right
  (`MM_DataAudioInfo`, map_menu.xml [documented]): the time remaining right-aligned at
  the top of the data box, the tick meter (`tickmark_horiz.dds`, 32 high) under it and
  an 8 by 32 marker at the share played of the meter's width less 8. The time reads
  minutes, seconds and tenths, "00:30:9 remaining" [observed: a capture of the original
  playing Post-War Audio Log]. The marker starts at the left when the note is used and
  moves right as it plays; a note highlighted that is not the one playing (and every
  note once it is over) shows "00:00:0 remaining" with the marker at the right end
  [observed: the same capture; the menu file's completion is that of the highlighted
  note]. The length is the responses' lengths added up; the clock stands while the
  note is paused or held. The Radio tab's waveform is not shown for a note [documented:
  `MM_WaveformRect` is visible on the Radio tab only].
- **Its result scripts.** A Voice note's line has its begin script run as the tape
  starts and its end script as it ends, on the player as `self`
  (`Game::holotape_script`) [hypothesis: Dead Money's Dog command tape
  (NVDLC01DogCommandNote, line 0x0100DFC7) is the only way its quest has to reach
  NVDLC01MQ01a 40 and to hand Dog to God, so the original runs the line's scripts; on
  whom is not known: the DM tape lines name every reference they touch]. The runner's
  `play_note` runs both at once (scripts.md §8). In play, `nvf-play` holotape.rs runs
  the begin script as the tape starts and the end script when its last response has
  played; a tape stopped before its end runs none [hypothesis] (found by the Dead Money
  walkthrough, crates/fnv-game/walkthrough/dead-money.actions.json).
- **A Sound note** plays its SOUN once at the listener (`crate::sfx::PlaySound`) and
  cannot be stopped [hypothesis; no master note uses it].
- Not built: the subtitles of a holotape's responses (whether the original shows them is
  not known).

## 4. Checks

- `cargo test -p fnv-game holotapes` (the line choice) and the pipboy test aid's parse.
- Smoke `pipboy-holotape`: AddNote VMQ01BeagleJournalNote by the console, the Pip-Boy's
  Notes tab, `note=001618BF`: the log names the line and plays
  `sound\voice\falloutnv.esm\maleadult11\nvprimmdep_vmq01beaglejour_001618b7_1.ogg`, then
  the second response; a second `note=` stops it.

## 5. The extender's note functions (#984)

JIP's GetNoteRead and JohnnyGuitar's note getters and setters, in
`crates/fnv-extender/src/nvse_notes.rs` [documented: each page]:

| Function | NVForever |
|---|---|
| GetNoteType `note` | DATA, 0 Sound, 1 Text, 2 Image, 3 Voice |
| GetNoteSound, GetNoteSpeaker `note` | type-gated SNAM: `GetNoteSound` / `SetNoteSound` act only on Type 0 (Sound) notes and `GetNoteSpeaker` / `SetNoteSpeaker` act only on Type 3 (Voice) notes, returning `0` on mismatched types [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`, `w6d9_18_notes_add_remove_itemcount_read_and_fields`: `PROBE|w6d9_18_notes_add_remove_itemcount_read_and_fields|has(0->1->0,cnt=0)|rd(0->1)|ty(1,3,set2=r1:2,neg=0,hi=0,bad=0)|snam(r=0,eq=0,spkU=0)|n3top=1`; 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`, `w6d9p2_18_note_sound_speaker_types`: `PROBE|w6d9p2_18_note_sound_speaker_types|t0(r=1,snd=1,spk=0)|t3(r=1,spk=1,snd=0)|spkOnT1=0`; no DLL, PDB, or third-party source consulted] |
| GetNoteTopic `note` | a Voice note's TNAM |
| GetNoteImage `note` | XNAM; "" without one |
| GetNoteQuestList `note` | an array of the ONAM quests, in record order [hypothesis: one ONAM per quest] |
| SetNoteType, SetNoteSound, SetNoteSpeaker, SetNoteTopic, SetNoteImage | change the note for the session; 1 for a note, 0 otherwise [hypothesis: "int" on each page]. SetNoteType takes 0-3 in DATA's order [hypothesis: its page lists 1 Image, 2 Text, the reverse of GetNoteType's; not probed]. SetNoteSound and SetNoteSpeaker are type-gated on the shared SNAM field (`SetNoteSound` acts only on Type 0 Sound notes and `SetNoteSpeaker` only on Type 3 Voice notes, returning `0` without mutating `SNAM` on mismatched types; `[observed]` above in `w6d9_18_notes_add_remove_itemcount_read_and_fields` / `w6d9p2_18_note_sound_speaker_types`). A Voice note played afterwards plays the new speaker and topic; a tape playing ends with the end script of the line it began with [hypothesis] |
| AddNoteQuest, RemoveNoteQuest `note quest` | the session's quest list; requires a `NOTE` and a `QUST` (returns `0` otherwise); `AddNoteQuest` appends without deduplication, and `RemoveNoteQuest` removes all matching entries and returns `1` for any valid `(NOTE, QUST)` pair even when absent [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`, `w6d9_19_note_quest_list_add_remove_dedup`: `PROBE|w6d9_19_note_quest_list_add_remove_dedup|n0=0|add1(r=1,n=1)|add2(r=1,n=2)|abad=0|rm1(r=1,n=0)|rm2=1|rbad=0` and `w6d9p3_19_note_quest_nonquest_check`: `PROBE|w6d9p3_19_note_quest_nonquest_check|n0=0|addStim(r=0,n=0)|rmStim(r=0,n=0)`; no DLL, PDB, or third-party source consulted] |
| GetNoteRead `note` | whether the note was read: saved, set when it is picked in the Pip-Boy (DATA, Notes) or the keys or the controller move onto it, not by the pointer over it (pipboy.md §5.3, #9600), again each time it comes up after the player leaves the notes or closes the Pip-Boy [documented: "read in the Pip-Boy"; hypothesis: the flag is the row's grey] |
| SetNoteRead `note isRead [serialize]` | with `serialize` 1 the saved flag, otherwise a change for the session over it [documented: "the change will persist in the save" with 1] |

The setters' edits are not saved [hypothesis: the pages do not say; JohnnyGuitar marks
only SetNoteRead's `serialize` as saving]. The Pip-Boy list does not show the edits yet
(its names and texts come from the records).
