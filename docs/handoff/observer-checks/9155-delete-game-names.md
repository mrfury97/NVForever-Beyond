# Which names do xNVSE's DeleteGame and RenameGame events pass, and when?

Priority: P4
Needs: a person at the keyboard with xNVSE and a small test plugin; no particular save
Spec: #9155, [ext-events.md](../../spec-notes/ext-events.md) §2.2

The extender's event list says DeleteGame passes the deleted save's "full file name" and
its length, DeleteGameName its "relative file name" and its length [documented: NVSE
Event Handling]. For a rename, RenameGame and RenameGameName pass the old name in the same
two forms, RenameNewGame and RenameNewGameName the new one [documented: the same page]. It
does not say whether the full name is an absolute path, whether the relative one keeps the
`.fos` extension or a `Saves\` prefix, whether the length counts the terminating
character, in which order the events run, or whether the handlers run before or after the
file is gone or renamed. NVForever passes the absolute path, the name inside the saves
folder with its extension, the length in characters, and fires after the delete or the
rename; for a rename in the order RenameGame, RenameGameName, RenameNewGame,
RenameNewGameName [design].

The original's load menu has no rename that we know of, so what makes the original send
the rename events is open too [hypothesis: the game renames a save file itself, such as
when the quick or auto save's old file is kept as a backup].

1. A plugin with a quest script that, in `GameMode` once, registers two handlers:
   `SetEventHandler "DeleteGame" (begin function {string_var s, int n} ... end)` and the
   same for `DeleteGameName`, each printing `s`, `n` and `FileExists`-style evidence of
   whether the file still exists (any extender function that checks a path), with
   `PrintC` to the console. Register the same for `RenameGame`, `RenameGameName`,
   `RenameNewGame` and `RenameNewGameName`, each printing its event's name too.
2. Make a manual save named `Delete Me`, then delete it from the load menu.
3. Open the console and read the printed lines.
4. Quick save twice, and go through a door that autosaves twice. After each, read the
   console for lines from the four rename handlers.

Report:
- the exact strings DeleteGame and DeleteGameName passed, and the two numbers;
- which of the two ran first;
- whether the file still existed when the handlers ran;
- whether a quick save or an autosave fired any rename event; if so, the exact strings and
  numbers of all four, their order, and which of the two files existed when each ran;
- anything else that fired them.

This settles the [design] choices in ext-events.md §2.2 (the DeleteGame and RenameGame
paragraphs).
