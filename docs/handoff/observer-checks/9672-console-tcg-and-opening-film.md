# What does the console's `tcg` show, and when does the opening film play?

Priority: P3
Needs: the original started from its main menu; a person at the keyboard; two screenshots
Spec: #9672, [physics.md](../../spec-notes/physics.md) §9,
[new-game-start.md](../../spec-notes/new-game-start.md)

The console's `tcg` (ToggleCollisionGeometry) shows the collision shapes in colours [documented:
GECK wiki, Category:Designer Debug Tools]; which colour stands for what is not known, and
NVForever's are its own. NVForever plays the opening film before anything of a new game is
played [hypothesis].

1. Choose New. Does the film run before the first scene with the player in it? Does anything come
   between the menu and the film (a loading screen, a black screen)? Can it be skipped, and with
   which keys?
2. Once in Goodsprings, type `tcg` in the console and close it. Are collision shapes drawn? In
   which colours are the ground, a wall, a loose object and a person? What does the console print?
   Type it again: does it switch off?

Report the answers and a screenshot with the shapes on.
