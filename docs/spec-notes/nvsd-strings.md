# NVSD string files (`Data/Strings/<plugin>.<TYPE>.json`)

NVForever reads the string files made for String Distributor (NVSD) natively, without
NVSD itself (`crates/fnv-esm/src/nvsd.rs`, wired in
`engine/nvforever/src/main.rs` `apply_nvsd_strings`). Their main use is translations: a
translation mod ships the text of every shown string of a load order in another language.

**Provenance.** Every `[observed]` fact below comes from read-only inspection of one
installed translation, compared with the records of the owner's `FalloutNV.esm` through
`fnvtool esm decode`:

- **NVSD** (String Distributor), the mod whose file layout this follows: Nexus Mods,
  Fallout: New Vegas mod 95753, <https://www.nexusmods.com/newvegas/mods/95753>, whose
  main file is "NVSD - String Distributor (ESP Version)", version 1.8 (uploaded
  2026-01-23). NVSD itself was not downloaded, opened or run, and was not used to make or
  install the translation: only the layout its translation files show is described here.
- **The translation**: the Brazilian community translation of Fallout: New Vegas by
  TheDoctorDev and DarkVinniK9 (Nexus Mods mod 96075,
  <https://www.nexusmods.com/newvegas/mods/96075>, page dated 2026-01-29), ported to NVSD
  string files in mod 100423 (<https://www.nexusmods.com/newvegas/mods/100423>), file
  version 5, downloaded 2026-12-10. It covers the base game, its add-ons and Tale of Two
  Wastelands: 474 files.
- **How it was read**: Python 3's standard `json` module (structure, keys, editor IDs and
  FormIDs) and NVForever's own reader (`crates/fnv-esm/src/nvsd.rs`), last re-checked on
  2026-12-12. No translation text is committed; the tests use made-up records and
  strings.

What NVSD does at run time beyond what the files show is not known here; NVForever's
own choices are tagged `[design]`.

## 1. Files

- `[observed]` One file per plugin and record type: `Strings/<plugin>.<TYPE>.json`, e.g.
  `Strings/FalloutNV.esm.WEAP.json`, `Strings/DeadMoney.esm.INFO.json`. The mod's folder
  stands for `Data` (it carries an MO2 `meta.ini`).
- `[observed]` UTF-8 JSON: an object whose one key is the record type, holding an array
  of entries. One file of the translation (`FalloutNV.esp.GMST.json`) is not valid UTF-8
  (its accented letters are single Windows-1252 bytes). What NVSD does with such a
  file (reads it as Windows-1252, skips it, or shows broken letters) is not known: the
  mod was not run or opened.
- `[design]` NVForever finds the files through the VFS (loose layers and archives),
  `strings\<name>.(esm|esp|esl).<4 letters>.json`, only for plugins in the load order;
  they are read in sorted path order, and a later file's text for the same field wins. A
  file that is not UTF-8 or not JSON is skipped with a warning line.

## 2. Entries

- `[observed]` `FORM`: `@<plugin>:<6 hex digits>`, the plugin that defines the record and
  its object ID. `FORMID` repeats the hex digits; `EDID` the editor ID. Both are
  informational. GMST entries carry no `FORM`: their plugin is the file name's.
- `[design]` An entry's record is found by (defining plugin, object ID) in every plugin of
  the load order, through each plugin's master list, and every copy (the definition and
  each override) is rewritten, so the winning copy shows the text whatever overrides it.
  Only a record of the type the file lists is changed.

## 3. Fields

Each field names the subrecord whose text it replaces `[observed: each compared with the
same record in FalloutNV.esm]`:

| Field | Replaces |
|---|---|
| `FULL`, `DESC`, `XATO`, `ONAM`, `QNAM`, `TNAM`, `RNAM` (a string) | the record's first subrecord of that name |
| `DATA` (GMST) | the setting's string value |
| `RESP` (INFO, array) | the response texts (`NAM1`), in order: INFO 179155's two |
| `ITXT` (MESG, array) | the buttons' texts, in order: MESG 03887D |
| `MENU.ITXT`, `MENU.RNAM` (TERM, arrays) | the menu items' texts and result texts, in order |
| `XMRK` (REFR) | the map marker's name: the `FULL` after `XMRK` (REFR 0CDF2A) |
| `RXATO` (REFR) | the placed reference's activation text `XATO` (REFR 13BB0D) |
| `NNAM` (QUST, object) | each objective's text, keyed by the objective's index (`QOBJ`): VMS01's 20 objectives |

- `[observed]` Arrays leave out the texts that are empty in the record: TERM 0EDB31 has
  four `RNAM`, three empty, and its file lists one; TERM 1645E2's first `RNAM` is empty and
  the file's one text is the second's. So the n-th text replaces the n-th non-empty
  subrecord.
- `[documented: schemas/fnv/objects.json NOTE DATA]` A NOTE's `TNAM` is text only for a
  text note (DATA 1); `[design]` for other notes it is left alone.
- `[design]` A field whose record has no such subrecord is left out (counted in the log
  line); nothing is added to a record.
- `[observed]` Most GMST entries name settings the English `FalloutNV.esm` holds no record
  for: object IDs under 0x800, such as `sInventoryApparel` (000990) and `sLocalMapTabText`
  (000A89), the game's built-in settings (1,435 of the translation's 1,577). A localized
  master holds them as records [observed: docs/spec-notes/pipboy.md §4].
  `[design]` A string setting (EDID starting with `s`) that no plugin holds is added to the
  plugin the entry names, as a GMST record with that object ID (EDID, DATA) in its top GMST
  group, so every reader of the load order's settings finds it as it finds a localized
  master's. Any other entry without a record is left out and counted.

## 4. Text

- `[design]` The text is written in the run's code page (`fnv_util::text`), chosen before
  the files are applied, zero-terminated; a letter the code page has no code for becomes
  `?` and is counted. Portuguese, Spanish, French, Italian and German letters are all in
  Windows-1252.
- `[design]` The rewritten record is stored uncompressed in memory; the plugin files are
  never written.
- `[hypothesis]` Whether the game's fonts draw every accented letter is a question of the
  fonts, not of these files; translation pages ask for a font fix for accents.

## 5. Log

One line at the start: `NVSD strings: <files> files (<n> skipped), <records> records,
<fields> fields replaced, <n> built-in settings added, <n> not in their record, <n> with no
record, <n> entries unread, <n> with letters
the code page lacks (<seconds> s)`.
