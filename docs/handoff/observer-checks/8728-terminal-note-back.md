# How does the player leave a terminal note for the list, and what does the screen say about it?

Priority: P3
Needs: a person at the keyboard (and a controller for the second part); screenshots; any
save beside an unlocked terminal with a note entry (McCarranFieldTerminal01 at the
McCarran terminal building is the one in the report)
Spec: #8728, [hacking.md](../../spec-notes/hacking.md) §7 (keys, "The way back from a note")

A player left three notes by closing the terminal (the power button twice, Esc once) and
opening it again, not knowing a way back [observed: report R-8CKMCBF6, 0.10.0]. Ours: Tab or
Backspace go from a note back to the list, B with a controller (#8304); Esc and the power
button leave the whole terminal; since #8728 the note names its way back at the right of
the bottom line ("[Tab] Back", "[B] Back") in our own words [design]. Which PC keys beyond
Tab the original takes is not captured [hypothesis].

In the original, open a terminal note and, one at a time, reopening the note each time:

1. press Tab, Backspace, Esc, and click the monitor's power button; for each, write down
   whether it went back to the list or closed the terminal;
2. with a controller, press B and write down the same;
3. take a screenshot of an open note (keyboard and mouse, then the controller): is there
   any prompt or button picture that says how to go back, and where on the screen? Write
   any words exactly as shown, tagged `[observed: …]` with where they were seen.

Report the keys' effects and the screenshots; if the original shows its own words, the
hint's words follow them (CLAUDE.md's string rule).
