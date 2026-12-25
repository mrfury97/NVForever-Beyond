# Legal notice

NVForever is a free, open-source project: a clean-room reimplementation of the engine
behaviour of *Fallout: New Vegas*, written from scratch in Rust. It is an engine only. To
do anything with it you need the data files of your own lawfully purchased copy of the
game.

This page describes how the project is run. It is not legal advice.

## Independence

NVForever is an independent, non-commercial project made by volunteers. It is not
affiliated with, endorsed by, sponsored by or otherwise connected to Bethesda Softworks,
ZeniMax Media, Microsoft, Obsidian Entertainment, Valve, or any other company involved in
making or publishing *Fallout: New Vegas* or the middleware it uses.

- NVForever contains no code from the original game, from its editor (the G.E.C.K.) or
  from the Gamebryo engine.
- NVForever is not a replacement for buying the game. It does not run without the
  original data files and does not help anyone obtain them.
- NVForever does not circumvent copy protection. The Steam executable's code section is
  encrypted and the project does not unpack it.
- NVForever does not modify the original game. It never writes into the game folder or
  into `Documents\My Games\FalloutNV`; the game's `Data` folder is read-only input
  ([docs/design/install-layout.md](docs/design/install-layout.md)).

## Trademark acknowledgements

*Fallout*, *Fallout: New Vegas* and related names and logos are trademarks or registered
trademarks of Bethesda Softworks LLC, a ZeniMax Media company, in the United States
and/or other countries. *Fallout: New Vegas* was developed by Obsidian Entertainment.

Gamebryo, Havok, SpeedTree, FaceGen, Bink, Steam, Windows and all other product and
company names mentioned in this repository are trademarks of their respective owners.

NVForever's logo (the "NVF" gear and padlock: `engine/nvforever/assets/icon.png`,
`nvforever.ico` and `crates/nvf-launcher/assets/`) is the project's own, made by the owner
with Google Gemini (owner, 2026-11-18, #3006). It uses no Fallout or Bethesda mark, art or
game asset.

The Classic dialogue frame (`engine/nvf-play/assets/dialogue/classic.png`) is a picture a
contributor made with ChatGPT's image generation and contributed under the project's
licence; it is not extracted or derived from any game file or mod
([its README](engine/nvf-play/assets/dialogue/README.md)). The maintainer accepted it on
2026-12-22 (#9668).

These names are used only to say what NVForever is compatible with and which file formats
and behaviours it describes. Their use does not imply any affiliation or endorsement, and
the project claims no rights in them. The name "NVForever" refers to this project only.

## No game files distributed

This repository and its releases contain no content from the game:

- no plugins or archives (`.esm`, `.esp`, `.bsa`);
- no meshes, textures or animations (`.nif`, `.dds`, `.kf`, FaceGen `.egm`/`.egt`/`.tri`);
- no audio, voice or lip-sync files (`.ogg`, `.wav`, `.mp3`, `.lip`);
- no saves, no executables, no screenshots or frames rendered from game data.
- no copied game text or values: no script source, dialogue, message, book or
  quest-objective text and no record field values. Code, tests and notes name a record by
  its FormID or EditorID and describe what it does in our own words (#6538).

The engine also adds no game content of its own. What NVForever adds that the game does
not have (a perk, an item, a minigame) is shipped as a code mod that registers it, not
hard-coded in the engine (#6538).

`.gitignore` blocks these file types so they cannot be committed by accident.

Testing does need material derived from the game: reference outputs ("goldens"), dumps,
captures from the running game and reference screenshots. These are produced by each
developer from their own copy and stay private, in a folder outside the repository. They
are never committed or published.

The probes that ask the running game a question are committed, in the catalogs of
`tools/capture`, and a probe may state beside its script the short result it expects or
that the original printed. That is the evidence an `[observed]` claim names
([CONTRIBUTING.md](CONTRIBUTING.md)), not a golden (maintainer's decision, 2026-12-22,
#9668).

What the repository does contain is our own description of the game's file formats and
behaviour (`docs/spec-notes/`, `schemas/`) and the tools that read your copy of the data.
Those descriptions name records, fields, Editor IDs and file paths where that is needed to
explain a format or cite an observation. Quotations from documentation are kept short and
cite their source; descriptions of scripting functions are written in our own words.

The engine itself shows a handful of short on-screen phrases that are not in the data
files and so cannot be read from your copy, such as a terminal's prompts or the sneak
words. These are kept to short functional words and are tagged where they are defined
(for the terminals, [docs/spec-notes/hacking.md](docs/spec-notes/hacking.md) §8). Where
the load order defines the text as a game setting, that setting wins. Otherwise a label
may be:

- a name or term that the data files' own shown text already uses, such as
  "S.P.E.C.I.A.L.", which FalloutNV.esm writes in perk descriptions and messages; it is
  spelled as the data spells it and the record is cited where the label is defined;
- a word or short phrase seen on the original's screen in the running game, tagged
  `[observed: …]` with where it was seen (a screenshot or capture of the running original,
  kept privately) and checked in game (maintainer's decision, 2026-12-03, #5560);
- otherwise the project's own wording.

Where the original's wording names a brand from the game's fiction, NVForever uses its own
wording instead.

What is never used is text read out of the program itself: string tables or text pulled
from `FalloutNV.exe` or any other game binary with a strings tool, hex editor,
disassembler, debugger or memory dump, and bulk dumps of the built-in game-setting
values. A built-in value that the engine needs may be taken one setting at a time from the
G.E.C.K. wiki, the page cited beside it, or read one setting at a time in the running game
(maintainer's decision, 2026-12-22, #9668;
[docs/spec-notes/builtin-gmst-defaults.md](docs/spec-notes/builtin-gmst-defaults.md)).
The game's own dialogue, quest text, messages, names, notes and menu layouts are read at run
time from your game's files and are not in this repository.

## How we learnt the game's behaviour and recreated it

NVForever follows a clean-room process, in the spirit of OpenMW.

**Sources we use**

1. *Public documentation.* Community and vendor documentation of the file formats and
   the scripting language: the UESP format pages, the G.E.C.K. wiki, Microsoft's DDS
   documentation, the xEdit project's record definitions (Mozilla Public License 2.0) and
   the niftools `nif.xml` description of NIF blocks. xEdit's definitions and `nif.xml`
   are read as documentation and re-expressed in this project's own data format
   (`schemas/`); no code from either is included and no code is generated from them
   ([schemas/README.md](schemas/README.md)). One data file is extracted from xEdit's
   definitions by script: `tools/capture/script_functions.py --xedit` reads the script
   functions' condition indices and parameter types from `wbDefinitionsFNV.pas` into
   `schemas/script/functions.json` (names, numbers and types only, cited as `xedit_index`
   or `xedit_param_types`), which the compiler's parameter table reads. That is the
   definitions used as documentation, in data, not their code (owner decision 2026-11-18,
   #3006). Mod Organizer 2's source code (GPL-3.0, the same licence as NVForever) may also
   be read as documentation for how MO2 lays out its instance and profile files; no code
   from it is copied, and any claim taken from it cites the MO2 file or function
   (maintainer decision 2026-12-10, #7251).
2. *The data files of a lawfully purchased copy.* We read the game's own archives and
   plugins and record what is in them: counts, layouts that decode with nothing left
   over, files that can be rewritten byte for byte.
3. *The running original game.* We observe what the unmodified game does from the
   outside: `nvf_capture`, a plugin for the xNVSE script extender, runs unattended jobs
   and records results such as item counts, quest stages, positions over time and
   screenshots. It works only through xNVSE's public plugin interface and the game's own
   script language; it uses no game memory addresses and no game data structures
   ([docs/spec-notes/xnvse-capture.md](docs/spec-notes/xnvse-capture.md)).

**Sources we do not use**

- No leaked source code or debug symbols, from any platform.
- No decompiled or disassembled game or editor code. Of the game's executable, only
  unencrypted data was read (version resource, import table, plain strings and the type
  names they include), to identify the game build and the third-party components it uses
  ([docs/spec-notes/layer0-install.md](docs/spec-notes/layer0-install.md)).
- No code or notes from other projects whose provenance does not meet these rules; such
  projects are not opened. Before this rule was tightened (2026-10-30), one such project,
  nv-rs, whose own policy admits leaked debug symbols and translated decompiled code, was
  used once, to cross-check NIF animation layouts already taken from `nif.xml` and the
  data. No code or layout was taken from it, and that cross-check has since been
  replaced by the data alone: every animation file in the game and its add-ons decodes
  exactly and re-encodes byte for byte ([docs/design/layer2.md](docs/design/layer2.md)).
- No source code of a script extender or of another plugin. For xNVSE only its public
  plugin header is read, as interface documentation for `nvf_capture`. A sweep of
  2026-12-22 (#9668) found that two of xNVSE's implementation files had also been read
  for the capture plugin's event handlers, and one implementation file of xEdit for a
  note on its exports. Nothing was copied. The citations were withdrawn, and the four
  xNVSE statements stand as `[hypothesis]` until a capture or public documentation holds
  them ([docs/spec-notes/xnvse-capture.md](docs/spec-notes/xnvse-capture.md) §1). The
  same sweep found three notes that cited game-setting names to the executable's strings,
  past the use described above; those citations were removed too.
- Fan wikis (the Fallout Wiki on Fandom, fallout.wiki and the like) are not a source: their
  formulas often have no stated origin. Facts that once cited one now have a source from
  the list above (the data, the G.E.C.K. wiki or a capture) or are tagged `[hypothesis]`
  until a capture answers them (maintainer's decision, 2026-12-22, #9668; #9672).

**From notes to code**

- Every format and behaviour is first written down in plain language in
  [docs/spec-notes/](docs/spec-notes/). Each factual claim is tagged `[documented]` (with
  the source cited), `[observed]` (measured on a real install or in the running game) or
  `[hypothesis]` (not yet verified). Offsets, opcodes and field meanings are never
  invented.
- The implementation is written from those notes, not from the original program.
- Each layer is checked twice: against independent readers written from the same notes
  (`tools/capture/oracle_*.py`), and against captures from the original game, by the
  parity lab ([parity-lab/README.md](parity-lab/README.md)).

Contributions are accepted on the same terms: by contributing you confirm that your work
follows these rules and that you have the right to submit it, and each commit is signed
off under the [Developer Certificate of Origin](https://developercertificate.org/)
([CONTRIBUTING.md](CONTRIBUTING.md#licence)).

## Mods we reimplement, with permission

NVForever plays three minigames from other authors' mods, all by
[Luke2172](https://www.nexusmods.com/newvegas/users/523258) ([Ko-fi](https://ko-fi.com/luke2172)):

| Mod | Version | Nexus Mods page |
|---|---|---|
| Pool Tables Of The Mojave | 4 | <https://www.nexusmods.com/newvegas/mods/100097> |
| Dart Boards Of The Mojave | 3 | <https://www.nexusmods.com/newvegas/mods/100118> |
| Five Finger Fillet | 2 | <https://www.nexusmods.com/newvegas/mods/100243> |

**Permission.** Each mod's Nexus description says "Everything in this mod is free to use"
(read 2026-11-24). Luke2172 also wrote to the contributor on 2026-11-24: "Please use my
resources however you want just give credit as appropriate."

**How.** Our code for each game is a clean-room reimplementation written from the mod's
public files (its scripts, menus, plugin and meshes), described first in plain language in
`docs/spec-notes/pool.md`, `darts.md` and `fillet.md`. No script text is copied, and no file
of the mods is shipped: the player installs the mods from Nexus Mods, and the game plays
with their records, models and sounds. The credit is in those notes.

**Other mods' public files.** To run a mod as the original game with its extenders would,
NVForever may describe and follow what the mod's own shipped files show: the layout of a
menu file (the Mod Configuration Menu's tile tree, `crates/fnv-ui/src/mcm_virtual.rs`) or
the keys and comments of an INI file, quoted briefly with the mod and version cited. No
DLL or source of the mod is read and no file of the mod is shipped (maintainer's
decision, 2026-12-22, #9668).

## Licence

NVForever is free software, licensed under the **GNU General Public License, version 3 or
(at your option) any later version** (`GPL-3.0-or-later`). The full text is in
[LICENSE](LICENSE). Copyright belongs to the NVForever contributors.

The program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY;
without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.

This licence covers NVForever's own code, schemas and documentation. It does not cover,
and grants no rights in, *Fallout: New Vegas* or its data files, which remain the property
of their owners and subject to the terms under which you bought the game.

Third-party Rust crates that NVForever depends on keep their own licences (MIT,
Apache-2.0 and similar permissive licences, and a few MPL-2.0 crates). The allowed set is
enforced by `cargo deny` ([deny.toml](deny.toml),
[docs/design/dependencies.md](docs/design/dependencies.md)). Every release archive
carries `THIRD-PARTY-LICENSES.txt`: each package the programs are built from, its
licence and where its source is, and the licence texts the packages ship.

The launcher (`nvforever-launcher`) carries egui's fallback fonts (`epaint_default_fonts`:
Hack, Ubuntu-Light, Noto Emoji and two icon fonts), unmodified, under their own licences,
among them the SIL Open Font Licence 1.1 and the Ubuntu Font Licence 1.0. They are font data shipped beside the program,
not part of NVForever's code, and keep their own licences; the owner allowed them on
2026-11-15 (the exception in [deny.toml](deny.toml)). Their texts are in
`THIRD-PARTY-LICENSES.txt`.

`crates/nvf-dlss-files/src/nvngx_dlss.license.txt` is NVIDIA's licence text for
its DLSS files, copied unchanged from NVIDIA's Streamline 2.14.16 release archive. It is
NVIDIA's text, not under NVForever's licence, and is included only so that a player can read
and accept it in the game or the launcher before choosing to download NVIDIA's files from NVIDIA's own
release (Download DLSS…, [docs/dlss.md](docs/dlss.md)). NVForever ships no NVIDIA binary:
the files come from NVIDIA's release on the player's request, and nothing of them is hosted,
mirrored or bundled by the project.

The Windows launcher offers two AMD FidelityFX SDK 2.4.0 Vulkan upscaling DLLs on the
player's explicit acceptance ([owner decision 2026-12-01, #5046](https://github.com/LootJunkieAzza/NVForever/pull/5046)). AMD lists both signed files under the MIT
exception in its [v2.4.0 licence](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/v2.4.0/docs/license.md).
The launcher shows AMD's applicable text verbatim from
`crates/nvf-dlss-files/src/ffx/amd-fidelityfx.license.txt`. The files come from AMD's
own release repository on the player's request. NVForever ships no AMD DLLs.

The capture plugin `nvf_capture` is a separate program that runs inside the original
game. It is under the same licence with an additional permission under GPLv3 section 7
to be combined with the game and the xNVSE script extender
([tools/capture/nvf_capture/LICENSE-EXCEPTION.txt](tools/capture/nvf_capture/LICENSE-EXCEPTION.txt)).
