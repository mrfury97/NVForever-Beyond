# Indoors, do foes a script enables give [DANGER] while they fight and [CAUTION] while they search?

Priority: P3
Needs: a save just before an interior whose foes a quest script enables (Tale of Two
Wastelands' Museum of Technology West Wing, the super mutant boss and his henchman, or
any interior ambush in New Vegas that enables initially disabled enemies), a person at
the keyboard, screenshots or a short video of the sneak indicator.
Spec: #9285; docs/spec-notes/hud.md, "Who counts for `[DANGER]`".

What NVForever does now (`Game::fights_player`, `Game::searches_for_player`, read by the
HUD's `sneak_why`):

- An actor with no game-side cell that fights the player indoors gives `[DANGER]` when its
  own placement is the player's interior and it stands within `CELLESS_FIGHT_REACH`
  (8,192 units) of the player; one that searches for the player gives `[CAUTION]`
  [hypothesis, #9285; observed in NVForever before the change: player report
  R-F2K2KYA3, the word read `[HIDDEN]` while one super mutant fought the player and the
  other searched].
- A cell-less actor of another cell, or far off, does not give `[DANGER]` [design, #8268].

In the original:

1. Sneak into the interior and let the enabled foes see you. While one is in combat with
   you and you break line of sight, what does the indicator read: `[DANGER]`, or
   `[HIDDEN]` / `[CAUTION]`?
2. Stay hidden until the foes give up the fight and search (their "lost you" lines):
   does the indicator read `[CAUTION]` while they search?

Report the words with screenshots and the time each changed.
