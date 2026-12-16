# Playing NVForever with mods set up by Vortex

NVForever reads the game's `Data` folder as Vortex leaves it: hard-linked and
symbolic-linked files and folders load like any other file. Two things differ from the
original game:

- **Turn the mods' plugins on in NVForever too.** NVForever keeps its own load order and
  does not read Vortex's. A plugin turned on in Vortex (Tale of Two Wastelands, for one) is
  off in NVForever until you turn it on in the launcher's **Mods** page. Until then its
  archives are not loaded either. At start, NVForever lists the plugins Vortex deployed
  that are off (`vfs: warning: ... are off in NVForever's own load order`).
- **A mod that replaces the game's own archives.** When Vortex deployed a mod's copy of a
  base archive (`Fallout - Meshes.bsa` and the like, for example rewritten by a BSA tool
  installed as a mod), NVForever says so at start and names the archive. If base-game
  models then show as error markers, disable that mod in Vortex and deploy again, or verify
  the game files in Steam.

Known good until #7951 is settled: set the same mods up in Mod Organizer 2
(docs/mod-organizer-2.md); players with TTW have confirmed that loads everything.

Nothing NVForever does writes into the game folder or `Documents\My Games\FalloutNV`.
