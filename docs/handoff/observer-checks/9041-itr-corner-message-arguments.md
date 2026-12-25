# What does ITR:OnCornerMessage send, and when?

Priority: P3
Needs: any save; unattended; ITR NVSE 2.3.0 installed (xNVSE 6.4.9).
Spec: #9041, docs/spec-notes/ext-itr.md "ITR:OnCornerMessage".

NVForever sends six arguments on the frame after a corner message is queued: the text, a
type of 0, the icon path (`""` for none), a sound path of `""`, the seconds, and a meta
value of 0, with no calling reference [hypothesis; the shape is from ELMO 1.2.0's handler,
observed]. MessageExAlt's messages are not sent [hypothesis].

In the original, register a handler that prints all six arguments
(`Begin Function {string_var text, int type, string_var icon, string_var sound, float seconds, int meta}`)
and the frame number, then:

1. `MessageEx "probe"`; `MessageExAlt 5 "alt probe"`; a `ShowMessage` of a message record
   with an icon and a display time; pick up an item; complete a quest objective.
2. Report, for each, whether the handler ran, in which frame relative to the call, and the
   six values (in particular what `type` and `meta` hold, whether an empty icon or sound
   is `""` or something else, and whether a sound is ever passed).
3. Whether a duplicate `MessageEx "probe"` run twice in a row is sent twice.

## Answer in part, 2026-12-20 (capture job o48a_itr_corner_and_version_9040_9041) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, the 10 official masters, the owner's ITR NVSE DLL (it registers `itr-nvse` 20203, check 9040), save nvftest.
A handler `SetEventHandler "ITR:OnCornerMessage" (Begin Function {} …)` that counts its
calls, then each call below from the console, with the count read in the same frame, 1, 2
and 62 frames later:

| Call | Count after it | When |
|---|---|---|
| `MessageEx "probe"` | +1 | already in the same frame |
| `MessageExAlt 5 "alt probe"` | +1 | same frame |
| `MessageEx "dup probe"` | +1 | same frame |
| the same again | +1 | same frame |
| `player.AddItem f 7` | +1 | same frame |
| `SetStage VMS22 90` | +1, the challenge line, not the quest notice (below) | same frame |

- ITR sends OnCornerMessage **in the frame the message is queued**, before the call returns
  to the script, not on the next frame as NVForever does.
- **MessageExAlt's message is sent too**: NVForever's "MessageExAlt's messages are not
  sent" differs.
- A duplicate `MessageEx` run twice in a row is sent twice. AddItem's notice is sent.
- Not read here: the six argument values (read in the next batch, below).

## Answer, 2026-12-21/22 (capture job o49e_quest_or_challenge_9041) [observed]

The same install, ShowOff xNVSE 184; ITR's and ShowOff's handlers registered together, one
small handler per argument. This corrects the answer above, which first said that a quest's
"completed" notice is sent.

| Call | Both handlers | Text length | Type | Icon path | Sound | Seconds | Meta (ITR) |
|---|---|---|---|---|---|---|---|
| `MessageEx "probe"` | ran | 5 | 0 | none | none | 2 | 0 |
| `player.AddItem f 7` | ran | 21 | 0 | 54 characters | 15 characters | 2 | 0 |
| `MessageExAlt 5 "probe alt"` | ran | 9 | 0 | none | none | 5 | 0 |
| `StartQuest VMS22` | not run | | | | | | |
| `SetObjectiveDisplayed VMS22 10 1` ("Quest added" on screen) | **not run** | | | | | | |
| `FailQuest VMS22` ("Quest FAILED" on screen) | **not run** | | | | | | |
| `CompleteQuest VMS16` | ran once | 36 | 0 | none | none | 2 | 0 |

- **Quest notices are not sent**: they are not corner messages. The one event on a
  completion is the challenge line it also puts in the corner (36 characters, the length of
  "Questin' Mark   2/5", a line break and "Complete Quests.").
- "None" is an empty string (length 0) for ITR and `"<void>"` for ShowOff.
- **A sound is passed** for an item's notice. Only its length was read; the icon path's 54
  is the length of the gift box's, `Interface\Icons\Message Icons\glow_message_giftbox.dds`.
- `MessageEx` passes no icon path although the message draws the default Vault Boy.
- ShowOff's handler runs in the same frame as the call as well, and hears MessageExAlt.
- Not seen: a type or meta other than 0, and a `ShowMessage` of a record with an icon.
