# Does a script's MoveTo of the player within the same interior show a loading screen?

Priority: P2
Needs: Fallout 3 content (Tale of Two Wastelands) for the Dunwich Building, or any interior
with a scripted `player.MoveTo` to a marker of the same cell; a person at the keyboard;
video
Spec: #9289, [loading-screens.md](../../spec-notes/loading-screens.md) §4a

Ours since #9289: a script's `player.MoveTo` to a marker in the interior the player is
already in puts the player there at once, facing the marker, with no loading screen and no
autosave, however far within the cell [hypothesis]. Another cell or worldspace, and a far
move outdoors, is a travel behind the loading screen [design].

In the original, on the Dunwich Building's second level (interior 0x0A017F51 under TTW),
walk into the trigger 0x0A0585EB whose script moves the player to 0x0A0585ED and, a second
later, back to 0x0A0585EE. Record on video:

- whether a loading screen (or a black screen) shows on either move, and for how long;
- whether the player faces the marker's heading after each move;
- whether an autosave is made (the save list afterwards).

If another same-cell MoveTo is at hand (a vanilla interior), the same three answers there,
with the distance moved, settle whether distance matters.
