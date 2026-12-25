# kNVSE's AnimGroupOverride folders (#1461)

kNVSE replaces actors' and weapons' animations with files a mod puts in a folder, with no
plugin and no script. NVForever reads the folders in `crates/fnv-extender/src/nvse_anim_folders.rs`
and plays what they give through the override layer of the kNVSE functions
(docs/design/knvse-anim.md §2).

Sources: the GECK wiki export's CopyAnimationsToForm page, the one page that mentions the
folder [documented: "Copies the kNVSE AnimGroupOverride animations, including conditions
and other attributes"]; the kNVSE Animation Plugin Nexus Mods page (mod 71336) for
`_1stPerson`, `_male`, and `Mod1`–`Mod3` weapon-mod subfolder conventions [documented];
GECK wiki `GetEquippedWeaponModFlags` for weapon-mod bitmask bits `1`, `2`, and `4`
[documented]; and the file trees of the 25 mods installed in the owner's two Mod
Organizer folders that have one (8,837 files, 299 JSON files, 778 entries; survey of
2026-11-03) [observed]. No kNVSE DLL or source code was consulted. What the files show is
the layout mods use; details not explicitly stated by public documentation are tagged
`[hypothesis]` or `[design]`.

## 1. Layout [observed]

- `meshes\AnimGroupOverride\` holds JSON files directly (`RNC_AMAKFlamethrower.json`) and
  one folder per set of animations (`RNC_AMAKFlamethrower\`). Folder names are the mods'
  own; nothing in the name says which form they are for.
- In a set's folder, `_male\` holds the third-person files and `_1stPerson\` the
  first-person ones (3,974 and 4,441 files; any case: `_Male`, `_1stperson`). No `_female`
  folder was seen. Under them the files sit flat or in subfolders mirroring the game's
  (`_male\Locomotion\mtidle.kf`, `_male\human\2haaim.kf`) or with any name
  (`_male\New folder\2haEquip.kf`).
- A set's folder can hold further sets, named by their path (`Rock_ServiceRifle\JamLow\`
  with its own `_1stPerson\`); entries name them as `"folder": "Rock_ServiceRifle\\JamLow"`
  (14 entries).
- Files are `.kf` (8,517), with `.bak` copies, a `chances.txt` beside some jam files and
  `_male.mohidden` folders (Mod Organizer's hidden files). File names need not be the
  group's (`1hpReloadL v2.14.kf`, `2haJamF_a.kf`).
- `_1stPerson\Mod1\` … `Mod3\` folders (and `_male\Mod1\` … `Mod3\`) sit beside the
  plain files of a weapon (`Ani_DesertEagle\_1stPerson\Mod1\1hpReloadL v2.14.kf`)
  [documented: kNVSE Animation Plugin Nexus page (mod 71336), Mod1/Mod2/Mod3 folders
  apply only when the corresponding weapon mod slot is installed; hypothesis: combined
  bitmask subfolders `Mod12`, `Mod13`, `Mod23`, `Mod123` apply when all named slots are
  installed].
- Some override folders place `.kf` files directly inside the folder or in named
  non-view subfolders (without a `_male\` or `_1stPerson\` directory prefix).

### 1.1 Folders by plugin and form (#7670)

- kNVSE's own page gives a second layout, with no JSON file: a folder named after a
  plugin, holding a folder named after a form ID in hex without the plugin's index, with
  the form's `_male` and `_1stperson` folders in it (its example:
  `Data\Meshes\AnimGroupOverride\FalloutNV.esm\8ED0B\_1stperson\Mod1`) [documented:
  kNVSE Animation Plugin Nexus page (mod 71336), read through a web search's copy of the
  page on 2026-12-14, the page itself not reachable from the session]. The kNVSE README
  names the forms such files can be for: "a weapon, an actor, a race, a mod's forms or
  every actor" [documented: kNVSE README on GitHub, 2026-12-14]. §1's survey records
  only set folders with the mods' own names; whether any of its 25 mods used this layout
  was not noted [observed].

## 2. The JSON files [observed]

A file is a list of entries, or one entry; 59 files are empty. An entry's keys:

| Key | Seen | Value |
|---|---|---|
| `folder` | 778 | the set's folder, under `AnimGroupOverride` |
| `mod` | 710 | a plugin's file name (`FalloutNV.esm`, `mil.esp`, `Fallout3.esm` for TTW) |
| `form` | 708 | an ID in that plugin, hex without `0x`: one (`"7E56B"`) or a list (254) |
| `condition` | 422 | a script condition (below) |
| `priority` | 84 | a whole number: 1, 2, 10 |
| `pollCondition` | 12 | `true` |
| `comment` | 10 | text |

- The forms are weapons (`FalloutNV.esm` `"432C"` with the folders `Rock_FatMan…`, and
  the mods' own guns) and the player (`"form": "14"`, PlayerREF's ID); 68 entries have no `mod`/`form` and are for every actor whose condition
  holds (`GetCreatureType == -1 && GetIsSex Female …`). [hypothesis: base actors, races and
  creatures work as forms too; none was seen.]
- Conditions are script expressions as an `if` takes them: `GetCurrentAmmoRounds == 0`,
  `GetPCIsSex Female == 1 && GetWeaponHealthPerc >= 85`, `(Goo1.AuxVarGetFlt "*_BnBEqSocket")
  == 1`, `GetINIFloat "Perk:b357MagnumrevolverCowboy" "RevolverAimAnimations.ini"`,
  `IsIdlePlayingEx ProtectronTurnedOff == 1`. `this` names the actor (`this != Player &&
  IsSwimming`), and functions without a reference run on it.
- A form-wide set comes first and its special cases after, with a condition and often a
  priority (the Fat Man: the plain set, then `_empty` on `GetCurrentAmmoRounds == 0`, then
  jam sets by `GetWeaponHealthPerc`). Files are named to sort first or last
  (`1Another_Millenia_base.json`, `zzz_heavy_fatman.json`).
- 20 entries name a folder that is not there.

## 3. What NVForever does

- **Reading:** once, when the game's Data folder is known: the JSON files directly under
  `meshes\AnimGroupOverride` in every read root (NVForever's layer first; Mod Organizer's
  virtual Data is one root), read in name order without regard to case. An entry is kept
  when its plugin is loaded and its folder has animation files; its `form` IDs become the
  plugin's load-order IDs. A file that is empty is skipped; one that is not JSON, an entry
  without a folder, and one whose folder is missing or empty are logged and skipped
  (the broken-files rule). An entry naming a plugin and no form is for that plugin's
  forms (below, #8613). The start-up line `AnimGroupOverride: N entries from M files`
  says what was read. Only loose files are read [hypothesis: mods ship them loose; none
  was seen in an archive]. The read runs on a thread of its own from when the scripts are
  ready and the Data folder's roots are set, under the loading screen
  (`Game::prefetch_anim_folders`); the first use takes it, or reads the folders itself
  when the roots changed since [design: read at the first use, the first play frame's
  RefreshAnimData, it took 0.61-0.74 s of that frame with a 250-plugin list, #9440].
- **Folders by plugin and form (§1.1, #7670):** after the JSON files are parsed, each
  folder directly under `AnimGroupOverride` named as a loaded plugin (`.esm`, `.esp`,
  `.esl`, any case) is listed, and each folder in it whose name is one to eight hex
  digits becomes an entry for that form (the plugin's load-order ID, as a JSON entry's
  `mod`/`form`), with no condition and priority 0, read before the JSON entries so theirs
  win at the same priority [hypothesis]. A folder a JSON entry names is that entry's
  alone, so its condition and priority hold [design]. Other names, and folders of
  plugins not loaded, are left out. Its files are read as any set's (below).
- **The forms an entry can name:** the actor's reference, its base, its race now
  (`Game::actor_race`: a script's change and the character creator's choice included)
  and its equipped weapon [documented: kNVSE README, "a weapon, an actor, a race";
  hypothesis: the race now, not the record's].
- **A mod's forms (#8613):** an entry naming a plugin and no form holds for an actor
  when its reference, base, race now or equipped weapon comes from that plugin (the form
  ID's load-order index), and its condition holds [documented: kNVSE README, "replace an anim group's animation
  for a weapon, an actor, a race, a mod's forms or every actor" (the README says no more
  of how a set names the scope; its documentation site was not reachable from the
  session, 2026-12-19); observed: NVAO Melee's `Rock_Fists.json` has the entry
  `{"mod": "FalloutNV.esm", "folder": "Rock_Fists", "condition": "!(GetEquippedObject 5)"}`
  for bare-handed actors, which no weapon form can name (the owner's lists, the 0.10.0 log
  audit); hypothesis: which of the actor's forms count]. For `FalloutNV.esm` that is
  every vanilla actor (and every actor of a vanilla race); it is not an entry for every
  actor, which names no plugin. Observer check 8613-knvse-plugin-wide-entry.
- **A set's files:** every `.kf` under its `_male` (third person) and `_1stPerson` (first
  person) folders at any depth, plus direct `.kf` files placed in the set's folder or in
  named non-view subfolders when no `_male`/`_1stPerson` prefix is present (applied to
  both views, ordered before explicit `_male`/`_1stPerson` files so explicit view files
  override direct files of the same clip name) [hypothesis; design]. Nested child sets
  (subfolders containing `_male`/`_1stPerson` below the top level, or subfolders named as
  their own `folder` by another JSON entry) and Mod Organizer `*.mohidden` directories
  are excluded so child sets never leak into a parent set [design].
- **Weapon-mod subfolders (`Mod1`–`Mod3`, combined `Mod12`/`Mod13`/`Mod23`/`Mod123`):**
  `.kf` files under a `Mod1`, `Mod2`, or `Mod3` directory (any ASCII case) are stored in
  weapon-mod-gated buckets keyed by the 3-bit weapon-mod bitmask (`1` = Mod 1, `2` = Mod 2,
  `4` = Mod 3) [documented: kNVSE Animation Plugin Nexus page (mod 71336); GECK wiki
  `GetEquippedWeaponModFlags`]. Combined bitmask directory names (`Mod12`, `Mod13`,
  `Mod23`, `Mod123`) and nested `Mod*` directories combine their bits [hypothesis]. A
  folder whose only `.kf` files live inside `Mod*` subfolders is kept rather than dropped
  as empty. During evaluation, matching buckets (`(equipped_mods & mask) == mask`) are
  appended after base files ordered by `(mask.count_ones(), mask)` so more specific mod
  combinations override single-mod and base animations [design]. Unmodded weapons
  (`equipped_mods == 0`) fall back to the base files only.
- **`chances.txt` weighted random selection:** when a directory containing `.kf` files
  also contains a `chances.txt`, NVForever parses `<file> = <weight>`,
  `<file>: <weight>%`, or `<file> <weight>` lines (ignoring blank lines, `;`/`#`/`//`
  comments, malformed lines, negative weights, and non-finite weights fail-closed)
  [hypothesis; design]. Matched `.kf` files (matched by lowercase filename or bare stem)
  with weight `0` are excluded; positive-weighted matched files form weighted pools
  (split by underscore-delimited base stem when multiple distinct multi-file variant
  families exist in the same directory, otherwise one pool for the directory) and select
  one path per pool deterministically via `AnimFolders`'s own dedicated `ChaCha8Rng`
  (separate from `Game::rng`, so animation packs never perturb unrelated gameplay rolls)
  [design]. Each actor's picks are cached per pool and stay stable across periodic polls
  until the actor's equipped weapon, weapon-mod mask, or matching entry set changes
  [design]. Unmatched `.kf` files (and directories whose `chances.txt` contains only
  author notes such as `Short: 20%` with no matching `.kf` filenames) remain
  unconditional and do not draw from either RNG [design].
- **Which hold:** four times a second (`REFRESH_FRAMES = 15`), for the player and each
  actor the engine draws: the entries for the actor's reference, its base or its equipped
  weapon, and those for every actor, whose condition holds on the actor (EvaluateString's
  compiler, including two-argument `HasKeyWord (this.GBO) "..."` [documented: GECK wiki
  HasKeyword; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30,
  2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
  `w4d_05_haskeyword_1arg_ref` (`tools/capture/nvse/catalogs/wave4d_extenders.json`,
  #3679): `op(kw=10555,kwc=10558)|kw1(cmp=0,ret=-9)|kw2(cmp=1,ret=0)|kwc1(cmp=0,ret=-9)|kwc2(cmp=0,ret=-9)`
  — original JIP LN 57.30 compiles only 2-arg `HasKeyword form "keyword"` and refuses
  1-arg `ref.HasKeyword "keyword"`; no DLL or source consulted] and one-argument
  `this.HasKeyWord "..."` strictly inside kNVSE JSON condition evaluation (`AnimFolders::evaluating_condition`; regular scripts still require the 2-arg form) [design: kNVSE JSON condition compatibility extension]; a
  condition that fails to compile or run counts as false and is logged once).
  - Each drawn actor has a frame of its own among the 15 (`refresh_slot`): the player the
    first, the others by their reference's form ID. An actor's refreshes stay 15 frames
    apart; only the frame they fall on differs between actors, and with it the order in
    which different actors' conditions run [design: all on one frame, the conditions of a
    crowd took 7 to 8 ms of it, measured on the Strip with 209 animation pack files].
  - Prior recorded [decision: the original checks a condition when the animation starts,
    or continually with `pollCondition` (hypothesis); a quarter second covers both closely
    enough, so `pollCondition` is read but changes nothing.]
  - Proposed [design; **pending owner agreement to overturn the prior decision above**]:
    entries with `"pollCondition": true` (and a non-empty `condition`) re-evaluate every
    frame on intermediate ticks, while all non-polled entries remain strictly on the
    15-frame (`REFRESH_FRAMES`) cadence and reuse their cached matches between full
    refreshes.
- **Which wins:** the holding entries in order of priority (none is 0), then of reading;
  within each entry, base files precede matching `Mod*` buckets in specificity order;
  their files are given in that order, and of two files of the same group the later wins
  (as the engine applies SetActorAnimationPath's paths) [hypothesis: the higher priority
  wins, and at the same priority the later entry]. SetActorAnimationPath's paths come
  after the folders' [hypothesis: a script's call wins over what a mod installed]
  (`Game::anim_overrides`).
- **CopyAnimationsToForm** adds the target form to every entry of the source, conditions
  and priorities with them [documented].
- **The engine** plays the third-person files whose name is a standing locomotion group
  (`mtidle.kf`, `mtforward.kf` …) on drawn actors, as it plays SetActorAnimationPath's
  (`engine/nvforever/src/anim_paths.rs`), and applies player first- and third-person
  overrides through `engine/nvforever/src/player_body.rs` (`apply_anim_overrides`). An
  NPC's idles take a replacement of the idle's file name (`idles.rs`, `clip_path_for`), and
  its attack, reload, block and aim-form clips one of the clip's file name
  (`attack_anims.rs`, #1461), the later of two [hypothesis: as the locomotion files]. A
  file's group is read from its name, not its sequence [hypothesis, as knvse-anim.md §2;
  the mods' `1hpReloadL v2.14.kf` shows names can differ].

## 4. Not built (follow-ups)

- "A mod's forms" (§3, #8613) is built on a hypothesis: which of an actor's forms
  count (reference, base, race, weapon) is not written anywhere reachable; observer check
  8613-knvse-plugin-wide-entry.
- A plugin's folder with `_male` or `_1stperson` directly in it
  (`AnimGroupOverride\FalloutNV.esm\_male\…`, no form folder between) is not read:
  whether kNVSE takes it as a set for the plugin's forms is not written anywhere
  reachable, and for `FalloutNV.esm` it would reach every vanilla actor with no condition
  (owner decision 2026-12-19, #8613; observer check 8613-knvse-plugin-wide-entry, step 5).
- Worn armour as an entry's form: no source reachable says kNVSE matches it, so it is
  not matched.

- An NPC's draw, holster and level aim clips (`weapons.rs`'s stances, loaded once per
  skeleton and weapon type and shared by every actor) take no replacement yet; its
  attack, reload, block and aim-form clips do (`attack_anims.rs`, #1461: the actor's
  files from `anim_paths::ActorAnimFiles`, by file name). Weapon sets (including
  `Mod1`–`Mod3`, direct `.kf` folders, and `chances.txt` weighted picks) are read and
  resolved game-side into `Game::anim_overrides` / `Game::anim_overrides_now`.
- The group of a file from its sequence name instead of its file name, and engine-side
  variant-stem mapping when a selected file name carries a variant suffix (`2haJamF_a.kf`)
  for a base group (`2haJamF.kf`).
- An observer check in the original: which of two holding entries wins at equal and at
  different priorities, whether a script's SetActorAnimationPath beats a folder, and exact
  tie-breaking across simultaneous `Mod1`/`Mod2`/`Mod3` subfolders.

### Candidate lookup

[design] Periodic full refresh and immediate refresh share a lazy index keyed by
reference, base and equipped weapon, a second keyed by the plugin (load-order index)
those forms come from for the entries of a mod's forms (#8613), and a separate global
list. Candidates are
deduplicated and visited in authored order. Conditions and weighted picks keep
their existing evaluation rules. Mutating the entry list or copying new form
memberships invalidates the index. New and restored games build from their own
folder entries on demand.
