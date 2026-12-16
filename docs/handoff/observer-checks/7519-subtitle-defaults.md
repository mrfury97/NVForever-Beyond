# What are the original's defaults for dialogue and general subtitles, and does a forced subtitle show with them off?

Priority: P3
Needs: a fresh install's FalloutPrefs.ini (or the launcher's Default button), unattended;
for the second part a save near an actor a script makes speak with Say's ForceSubtitles,
screenshots.
Spec: #7519; `engine/nvf-play/src/voice.rs` (module notes, the two subtitle switches) and
docs/settings-reference.md (`dialogue-subtitles`, `general-subtitles`).

NVForever now: Talk subtitles (`dialogue-subtitles`) and Overheard subtitles
(`general-subtitles`) both on by default [design: owner decision 2026-12-13, #7527], the second until this check is
answered whole. A line a script forces (Say's
ForceSubtitles, AlwaysShowActorSubtitles) is drawn with Overheard subtitles off
[hypothesis: what the flags' names say].

Steps in the original:

1. Report `bDialogueSubtitles` and `bGeneralSubtitles` under [Interface] in the
   FalloutPrefs.ini the launcher writes on a fresh install (or after its Default button).
2. With general subtitles off in the game's settings, run a script that calls
   `Say <topic> 1` on an actor in view; report whether the subtitle shows. The same with
   `AlwaysShowActorSubtitles 1` on the actor and a plain `Say`.

## Answer, 2026-12-12: step 1, the shipped defaults

[observed: batch o41, #7739, reported on PR #7527] The default INI the game ships
in its folder, `Fallout_default.ini` (Steam install, read only), holds `bGeneralSubtitles=0`
and `bDialogueSubtitles=1` under [Interface]: general subtitles off, dialogue subtitles on.
Not read: a FalloutPrefs.ini the launcher writes on a fresh install; that the launcher takes
these two lines from this file is [hypothesis].

Step 2 (a forced subtitle with general subtitles off) is still open: it needs screenshots.
