# Do the top-left quest and XP messages show over the dialogue screen, or wait until it closes?

Priority: P2
Needs: a person at the keyboard or the observer's timed keys, video at 60 fps; a new game
(Doc Mitchell's house) and the `nvfstrip` save
Spec: #5556, [hud.md](../../spec-notes/hud.md) §10 "In dialogue",
[quest-messages.md](../../spec-notes/quest-messages.md)

A player reports the original shows quest, experience and other top-left messages while the
dialogue screen is up [reported: player report R-ZF76WZFN, 0.9.0, not captured]. Ours: in
a conversation the other HUD elements are hidden (owner, playtest list 5 item 74); quest
lines (`quest_messages.rs`) now stay visible during plain dialogue
[observed: quest-messages.md §4, the "Quest added" screenshot] and advance on
`Time<Real>` [design: hud.md §10], while corner messages (`corner_messages.rs`) and XP
lines (`xp_meter.rs`) still wait with their time held and show once the conversation ends
[hypothesis: hud.md §10, never checked].

Record each case from the frame the line is picked to a few seconds after the conversation
closes:

1. **Quest added in dialogue.** In a new game, talk to Doc Mitchell through to the end of
   the character creation, so that "Ain't That a Kick in the Head" is added. Does "Quest
   added" (and its objective line) appear while his dialogue screen is still up, or only
   after it closes? *(Already answered for the `"Quest added"` line itself by
   [quest-messages.md](../../spec-notes/quest-messages.md) §4, whose `"Quest added"`
   screenshot is taken in the dialogue view; still open to capture: whether and when the
   objective line appears during dialogue, and whether its display clock runs while the
   dialogue screen is up.)*
2. **XP from a passed speech check.** From `nvfstrip`, pass a [SPEECH] or skill check in
   any conversation that has one, so that XP is given. Does the "+N XP" line show over
   the dialogue screen?
3. **Item messages.** Any line that gives or takes an item ("X added", "X removed"),
   for example buying a drink from Trudy in Goodsprings. Do the corner messages show over
   the dialogue screen?

For each case, report:

- whether the message shows during the conversation;
- if it does, where (top left as usual, or moved), whether the rest of the HUD (compass,
  health, crosshair) shows with it or stays hidden, and whether its time runs while the
  dialogue screen is up;
- if it waits, when it shows after the conversation closes.
