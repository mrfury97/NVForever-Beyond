# A Script effect hit again while it runs: new instance, kept time, or restarted time?

Priority: P3
Needs: a save in Fallout 3 content (TTW) with the Repellent Stick (`MS03Repellent`) and a
mole rat nearby, or any weapon with a Script-effect enchantment; a person at the keyboard;
video.
Spec: #9071, docs/spec-notes/hit-effects.md §2 "A Script effect keeps its time".

NVForever now: a hit with an item whose Script effect is still active on the target does
nothing to that effect; it finishes its duration after the hit that started it, and only a
hit after that starts a new one [hypothesis]. Before #9071 every hit restarted its time,
so the Repellent Stick's head explosion (in ScriptEffectFinish) waited until the player
stopped hitting for 5 s [observed: player report R-59YUGU4F].

In the original:

1. Hit a mole rat once with the Repellent Stick and time how long until its head explodes.
2. On a second mole rat, hit about once a second for 8 s and time the explosion from the
   first hit. About 5 s means the first effect keeps its time (or a new instance starts
   per hit); about 5 s after the last hit means each hit restarts it.
3. If the console is available: `GetActiveEffects`-style listing (or the Pip-Boy effects
   page for a player-targeted effect) after two quick hits; one entry or two tells
   kept time from a new instance per hit.

Report the times, and the number of entries where seen.
