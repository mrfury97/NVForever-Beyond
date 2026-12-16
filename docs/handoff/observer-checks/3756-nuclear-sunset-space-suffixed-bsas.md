# What makes the original mount Nuclear Sunset's `NS A Content T 00.bsa`, and in what order?

Priority: P3
Needs: the Nuclear Sunset mod list installed for the original game (its own profile, through
Mod Organizer 2 as the list ships it); a person at the keyboard; no particular save
Spec: #3756, [bsa.md](../../spec-notes/bsa.md) "Precedence" item 3

The list ships archives such as `NS A Content T 00.bsa` beside the plugin `NS.esp`, and a
player reports that grey and missing models came back once those archives were mounted
[observed: player-supplied report on #3756, chapter 7]. Ours since #4007: a loaded plugin
also owns `<plugin stem> *.bsa` and `<plugin stem>N *.bsa` (a space after the stem), in name
order, unless a longer loaded plugin stem claims the archive or it is listed explicitly
[hypothesis: that this is how the original gets them mounted; no source states it].

In the list's own profile, without starting the game:

- the profile's `Fallout.ini` and `FalloutPrefs.ini` (MO2 keeps them in the profile folder
  when the profile has its own INIs): copy the `[Archive]` keys `SArchiveList` and
  `SInvalidationFile`, and say whether `NS A Content T 00.bsa` or any `NS …` archive is named;
- the profile's `plugins.txt` and `loadorder.txt`: is there a plugin whose name, less
  `.esp`/`.esm`, is a whole archive name (`NS A Content T 00.esp`, an empty "dummy" plugin),
  or one named `NS A Content.esp`? Give its position beside `NS.esp`;
- MO2's `archives.txt` in the profile, if present, and whether the list's documentation or
  install notes say how the archives are meant to load.

In the original, with that profile: at a place the report names as grey, check that the
models show; then, in a copy of the profile, take `NS A Content T 00.bsa` out of whatever
named it above (the INI line or the dummy plugin) and say whether the models go grey. If two
`NS …` archives hold the same file (MO2's data tab shows conflicts), which one's version is
shown?

Report the INI lines, the plugin names and positions, and the two looks (screenshots of the
same spot). The answer goes into bsa.md "Precedence" item 3 and decides whether ours keeps
the space-suffix rule or reads the list's own file instead.
