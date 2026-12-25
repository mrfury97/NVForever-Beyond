# Does the sneak indicator show [DANGER] for the whole of a fight, from the first shot on?

Priority: P3
Needs: any save outdoors near hostile creatures (the Big MT's Lobotomites, or Mojave
geckos), a person at the keyboard, screenshots or a short video of the sneak indicator.
Spec: #9137; docs/spec-notes/hud.md, "Who counts for `[DANGER]`".

What NVForever does now (`Game::fights_player`, read by the HUD's `sneak_why`):

- While the player sneaks, `[DANGER]` shows while any actor is in Combat with the player
  as its target (ITR's ForceCombatTarget first) and stands in the loaded area: outdoors,
  in the loaded grid cell its position falls in [design, #9137; observed in NVForever
  before the change: player report R-YEQD5W4L, a Lobotomite charging the player read
  `[DETECTED]` the whole fight].
- An actor still in Combat with the player but left in a cell that is not loaded (the
  player ran far off, or fast travelled) does not give `[DANGER]` [design, #8268].

In the original:

1. Sneak in the open and let a hostile creature see you and charge. What does the
   indicator read from the moment it attacks until it dies: `[DANGER]` throughout, or
   `[DETECTED]` at times (for instance while it closes the distance)?
2. Sneak away from a fight until the foe is out of sight, still alive and still in
   combat: when does the word leave `[DANGER]`?

Report the words with screenshots and the time each changed.
