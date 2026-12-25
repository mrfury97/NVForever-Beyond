# Does the original reload within a VATS sequence when the queued attacks outrun the magazine?

Priority: P2
Needs: a person at the keyboard; a save with a single-shot gun (the .357 revolver or the
9mm pistol), a few rounds loaded and spare rounds of the same ammunition carried, enemies
in sight; video of the sequence
Spec: #6480, [vats-mode.md](../../design/vats-mode.md) §7.2 and §9.1

Ours since #6480, in the Classic style only (Mark and Fire, NVForever's own, still stops at
the rounds loaded: owner 2026-12-15): VATS lets the player queue attacks past the rounds loaded, up to the
spare rounds carried (the AP still deciding first); when a queued shot finds fewer rounds
loaded than it takes, the player reloads and the queue goes on; with nothing to load the
queue ends there. Entering with an empty magazine and spare rounds is allowed, the first
shot reloading first [design]. That the original reloads mid-sequence is [hypothesis];
before #6480 the queue stopped at the rounds loaded.

In the original, with 2 rounds loaded and spare rounds carried:

1. Enter VATS and queue attacks until the game refuses another (by AP or by rounds).
   Write down how many it allowed, the AP bar and the magazine's count on the HUD.
2. Accept. Note whether the player reloads after the 2nd shot (on the video: the reload
   animation, the magazine's count), whether that costs AP, whether the camera stays on
   the player for it, and whether the remaining queued attacks are then fired.
3. Repeat with no spare rounds (only the 2 loaded): how many attacks VATS allows.
4. Enter VATS with an empty magazine and spare rounds: is it refused, does it reload on
   entering, or is the first attack a reload?
5. With an automatic weapon (the 10mm SMG) and fewer rounds loaded than a burst: is the
   burst short, and does the next queued burst reload first?

Report each answer with the save, the weapon's editor ID and the video's time.
