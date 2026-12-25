# Does a fast pointer sweep over a menu list sound every row, and how loud?

Priority: P3
Needs: the original game at any save, a person at the keyboard and mouse, a recording of
the game's sound (a loopback capture of its output, 44.1 kHz or more) with the screen.
Spec: #8383; docs/spec-notes/audio.md §12.2.

What NVForever does now [design, #8383]: a selection move's sound (`UIMenuFocus` in the
lists, `UIPipBoyScroll` in the Pip-Boy) starts at most once every 70 ms of real time; the
moves in between are silent and their sounds are dropped. A single move sounds at once.

## Steps in the original

1. Open the pause menu's Settings (or a container's list with many rows) and sweep the
   pointer over the rows, top to bottom, as fast as it goes, three times; then once slowly,
   one row at a time.
2. Do the same over the Pip-Boy's ITEMS list (Weapons, a long list).
3. Report, from the recording:
   - on the fast sweeps, how many clicks there are against the number of rows passed, and the
     shortest time between two clicks;
   - whether any click is louder than one on the slow sweep (copies on top of each other),
     and by how much;
   - on the slow sweep, whether each row's click comes at once when the pointer reaches it.
