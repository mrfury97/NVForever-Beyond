# Do MenuMode blocks run under the original's Esc pause menu, and which code do they see?

Priority: P2
Needs: a save anywhere in the world (Goodsprings is fine); xNVSE; a small test plugin or a
script run from the console (below); a person at the keyboard; the console output or
`nvse.log` lines.
Spec: issue #7915; docs/spec-notes/scripts.md §7.7 "Menus, message boxes and dialogue
lines".

**What NVForever does now.** No script runs while the Esc pause menu is up: no GameMode
and no MenuMode block, no quest script, and an extender event queued before it waits
until the game resumes (`nvf_play::script::run_scripts`) [decision: no MenuMode code of
the original's pause menu is known, so script time stops there]. The one exception is the
pause menu's Mods page, under which the start menu's MenuMode 1013 blocks run each frame
so a mod's script fills in its page (`crate::tiles::mods`) [design]. A mod written for the
original that polls `MenuMode 1013` (or plain `MenuMode`) from a quest or an object script
to notice the pause menu sees nothing here.

**In the original.**

1. With xNVSE, add a quest script (Start Game Enabled, delay 0.1) or run a script whose
   body is:

   ```
   Begin MenuMode
     PrintC "menumode %g start %g code %g" (MenuMode) (MenuMode 1013) (GetActiveMenuMode)
   End
   Begin GameMode
     PrintC "gamemode"
   End
   ```

2. In the world, press Esc and stay on the pause menu's first page for about five seconds.
   Report whether any `menumode` lines are printed while it is up, how many a second, and
   the three numbers (`MenuMode`, `MenuMode 1013`, `GetActiveMenuMode`).
3. Open the pause menu's Settings and then its Save page in turn: report the same for each
   page.
4. Report whether `gamemode` lines stop while the pause menu is up.
5. If the quest has a timer (`fQuestDelayTime` set to 1 and a counter in MenuMode):
   report whether game time (`GameDaysPassed`) moves while the pause menu is up.

The answer decides whether NVForever runs the start menu's MenuMode blocks (code 1013)
under the whole pause menu, not only its Mods page, and what code they read.
