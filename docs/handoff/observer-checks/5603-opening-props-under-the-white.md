# Do Doc Mitchell and the opening's props arrive in sight as the white lifts?

Priority: P3
Needs: a new game in the base game (no pack add-ons, so no pack box holds VCG00's timer),
a person at the keyboard to skip the intro film with Esc, video of every frame from the
skip until VCG01FadeInFromBlackISFX has finished (about 10 s), and the console's
`GetPos` on DocMitchellREF at the first frame the room shows.
Spec: issue #5603; image-modifiers.md §6 ("After the intro film").

## What NVForever does now

- After the film, VCG00 stage 90's 3 s timer runs with WhiteISFX and MQ08AllBlackedOutISFX
  on: the screen is white [observed in the original: layer5-captures.md §10.2]. Then VCG00
  stage 100 and VCG01 stage 0 swap them for VCG01FadeInFromBlackISFX, whose fade colour is
  also white, and the room comes out of the white.
- In the player report's log (issue #5603, report R-PQJGWXBP, kept private), 2 s into the
  timer a script set the clock to 23:00, Doc was put at his package's place and the
  opening's props were enabled with a 2 s fade-in. That fade was still running when the
  fade-in began 1 s later, so a prop or Doc may be seen arriving as the white lifts
  [hypothesis: the player's "Doc Mitchell popping in"].
- A film played out and one skipped leave the opening in the same state here: the intro
  plays from the main menu before the opening's scripts start
  (code: `engine/nvf-play/src/intro.rs`).

## Steps in the original

1. New game; press Esc as soon as the intro film starts.
2. Record every frame until the room is clear and Doc's first line has begun.
3. At the first frame anything of the room shows through the white, note where Doc stands
   (`GetPos x/y/z` on DocMitchellREF in the console right after, or from the video) and
   whether any of the props the opening enables is still fading in.
4. The same with the film played to its end.

## Report

- Whether the screen is plain white for the whole timer after a skip (expected: yes).
- Whether Doc moves, appears or fades in while the room is visible, and whether any prop is
  still fading in then; the same for a film played out.
- Whether skipping changes anything at all against playing the film out.
