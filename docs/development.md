# Development

Building, running, testing and the layout of the repository. The short project overview is
the [README](../README.md).

## Where things go

NVForever never runs from, or writes into, your Fallout: New Vegas folder, and never
touches `Documents\My Games\FalloutNV`. The game's `Data` folder is read-only input.

| | Location |
|---|---|
| Original game (read-only) | e.g. `F:\SteamLibrary\steamapps\common\Fallout New Vegas` |
| NVForever programs | any folder outside the game, e.g. `C:\Games\NVForever` |
| NVForever home (NVForever.ini, saves, logs, mods) | `Documents\My Games\NVForever` or `NVFOREVER_HOME` (caches: `%LOCALAPPDATA%\NVForever\cache`) |

```
fnvtool setup --game "F:\SteamLibrary\steamapps\common\Fallout New Vegas"
fnvtool paths
```

Details: [design/install-layout.md](design/install-layout.md).

## Build and test

Install Rust from https://rustup.rs (a stock stable toolchain; tested with 1.99) and
Python 3.11+.

### Iterating on the renderer

[documented] Run these from `engine/`. The aliases in [Cargo config](../.cargo/config.toml)
use the same incremental `release-quick` profile and Windows linker. Scope the command
to the code being edited. Cargo still builds separate artifacts for tests and for
different feature sets.

```bash
cargo quick-check --locked -p nvf-atmosphere
cargo quick-test --locked -p nvf-cloud-noise --lib
cargo quick-clippy --locked -p nvf-shader-watch --all-targets -- -D warnings
cargo quick --locked -p nvforever --bin nvforever
```

[documented] For a shader preview, set `NVF_WATCH_SHADERS` to the absolute path of
`engine/` **only for the preview process**. Launch the existing quick executable with
`--data` and a private `NVFOREVER_HOME`. The [watcher](../engine/nvforever/src/shader_watch.rs)
syncs registered local WESL and WGSL sources on startup and after saves. Leave the
preview running while editing. Look for `shader watch: refreshed` or
`shader watch: kept previous` in the log. Syntax checks cannot catch every GPU error.
Rebuild for changes to Rust, shader imports, bindings, generated code or vendored
shaders. Leave the variable unset for automated runs, measurements and deployment.

### Release builds and checks

Use release builds for final verification and distribution.

```bash
cargo build --release -p fnvtool            # the command-line tool: target/release/fnvtool(.exe)
(cd engine && cargo build --release)        # Bevy viewer and game (first build takes a while)
```

Optional, for several worktrees or a cold `target/`: [kache](https://github.com/kunobi-ninja/kache)
caches compiled crates (and, where eligible, executables) in one store that every checkout
reuses. It is a machine setup, never in the repository's Cargo config, so builds without it
are unchanged. Keep the store on the same drive as your checkouts, so restores are hard
links instead of copies, and keep a `target/` per worktree:

```powershell
kache config set cache.local_store 'D:\kache'      # same drive as your checkouts: C:\kache, D:\kache, ...
kache config set cache.cache_executables true      # Windows: executables are opt-in
kache init --yes                                   # sets Cargo's rustc-wrapper, starts the daemon
kache doctor                                       # "Link layout" should say hardlink
kache stats --last-build                           # hits after a build; `kache explain` for misses
```

A crate is reused only when its sources, toolchain, features and profile match. On the
owner's machine (2026-12-04) a `cargo clippy -p fnv-phys -p fnv-combat` into an empty
`target/` took 4.8 s from the store instead of 60 s.

The checks, the commands CI runs in its order (`python tools/smoke plan` lists the ones your
changed files call for; the cargo deny ones need `cargo install cargo-deny`). On a pull
request CI runs the cargo test and clippy ones once it is marked ready; a draft gets the
Python suites and cargo deny only (#9641):

```bash
cargo test --workspace --release --locked
cargo clippy --workspace --all-targets --release --locked -- -D warnings
(cd engine && cargo test --release --locked)
(cd engine && cargo test --release --locked -p gilrs --lib)
(cd engine && cargo test --release --locked -p nvforever --lib)
(cd engine && cargo test --release --locked -p nvf-play --lib --features nvf-play/test-support,nvf-play/report-test-support,nvf-play/test-fixtures,nvf-play/dev-aids,nvf-assets/test-support)
(cd engine && cargo clippy --release --locked --all-targets -- -D warnings)
cargo deny check licenses advisories bans sources
cargo deny --manifest-path engine/Cargo.toml check licenses advisories bans sources
python -m unittest discover -s tools/codemod_wasm
python -m unittest discover -s parity-lab/tests
python -m unittest discover -s tools/capture/tests
python -m unittest discover -s tools/smoke/tests
python -m unittest discover -s tools/stress/tests
python -m unittest discover -s tools/profile/tests
python -m unittest discover -s tools/codemods/tests
python -m unittest discover -s tools/release/tests
```

A property test (proptest) that fails writes its shrunk case's seed to a
`*.proptest-regressions` file beside the test (`crates/fnv-esm/tests/synthetic.proptest-regressions`
for `crates/fnv-esm/tests/synthetic.rs`), and every later run replays those seeds first.
Commit that file with the fix, as proptest's own header in it recommends and as
`crates/fnv-inflate/tests/vectors.proptest-regressions` and the other two are: then CI and
every checkout replay the case that once failed (#7916). Never ignore or delete one; the
seeds hold no game data.

With the game installed, two more checks run against your own data:

```bash
# Smoke tests: short game runs described as data in tools/smoke/scenarios/; picks the
# scenarios your branch's changed files call for and prints one line per scenario.
python tools/smoke plan
python tools/smoke run --exe engine/target/release/nvforever.exe --data "$D" --fnvtool target/release/fnvtool.exe
# (up to 3 games at once on the machine, the smoke slots; --slots 1 runs one alone;
# --size 3840x2160 runs every game in that window size, --extra-args "--graphics enhanced"
# adds arguments to every nvforever launch (not fnvtool); plan shows both, the summary and
# summary.json record them; the exe must be a build of your checkout as it is now: the
# commit it records, which its first log line also prints, is HEAD and no uncommitted
# source is newer than it, or the run stops before any launch; --allow-stale runs it
# anyway; the summary line names the commit it was built from, #7894)
# Every scenario against main's head, compared with the last such run (below: "The run on main").
python tools/smoke/main_run.py --worktree ../nvf-main-run --state ../nvf-main-run-state --data "$D"
# Stress tests: long trips, every cell, big fights; crashes, hangs, memory, slow frames
# (design/stress-tests.md).
python tools/stress --help
# The parity lab: every layer against independent readers and in-game captures.
cp parity-lab/lab.local.example.json parity-lab/lab.local.json   # then set your paths
cd parity-lab && python -m fnvlab run                             # summary in runs/latest.md
```

A smoke game starts as a player's fresh install does (#7903): a launch whose scenario names
no home runs in `target/smoke/<launch>.home`, emptied before the launch, holding the
`NVForever.ini` the launcher writes on a first start (`tools/smoke/fixtures/fresh-install.ini`,
kept equal to `fnv_install::Config::to_ini` by a test). The game reads and writes it as a
player's. Every way a smoke launch still differs from a player's start, and why, is listed in
`DIFFERENCES` in `tools/smoke/smoke/player.py`.

The checks every change runs before it is pushed are in [AGENTS.md](../AGENTS.md).
Dependencies and the reasons for each: [design/dependencies.md](design/dependencies.md)
and [adr/](adr/).

### The run on main (#7892)

CI has no game data, so no scenario runs there, and a branch's own run takes only the
scenarios its changed files call for. `tools/smoke/main_run.py` is the run of all of them
on main as a whole, for a machine with the game installed:

```bash
python tools/smoke/main_run.py --worktree ../nvf-main-run --state ../nvf-main-run-state --data "$D"
```

- It owns the `--worktree` checkout (made on the first run): puts it at `origin/main`,
  builds `nvforever` and `fnvtool` there with `--release --locked` and runs that checkout's
  `python tools/smoke run --all`, so the programs judged are the commit it names.
- It compares with the last recorded run (`<state>/runs.jsonl`). A scenario that fails now
  and did not then is new; new failures run once more with one game on the machine, and one
  that passes then is listed as flaky instead.
- `<state>/runs/<commit>/report.md` lists the new failures, main's first-parent commits
  since the compared run and, for each failure, which of them changed a file the scenario's
  `paths` name. Exit code 1 when there is a new failure, 2 when the run could not be made.
- `--area nvse jip …` runs part of the scenarios (recorded apart from the full runs), for a
  shorter check more often. `--report --issue-repo OWNER/NAME` opens an issue for new
  failures and, with `--log-issue N`, comments each run's one-line result on that issue;
  the report names this machine's folders as `<Data>`, `<home>` and so on.
- The state folder holds game logs: keep it outside the repository.

Once a night on Windows (Task Scheduler; the task runs as the signed-in user, since the
games need a desktop):

```
schtasks /Create /TN "NVForever main smoke" /SC DAILY /ST 02:00 /TR "python C:\path\to\NVForever\tools\smoke\main_run.py --worktree C:\path\to\nvf-main-run --state C:\path\to\nvf-main-run-state --data \"C:\path\to\Data\" --report --issue-repo LootJunkieAzza/NVForever"
```

A stable release is cut only from a commit this run passed on (releasing.md).

### Tests that need game data (#7913)

About two dozen Rust test files check the engine against the game's own data (dialogue,
caravan, radio, crippled limbs, quest markers, hit effects, the `coop_*_data` tests, the
voice and head files). They are listed, with the command for each, in
[game-data-tests.md](game-data-tests.md). Without game data each prints
`game-data test skipped: <test>: <reason>` and passes, so the push checks and CI run them
as skips. On a machine with the game, run them all with `NVF_REQUIRE_GAME_DATA=1`, which
lets a skip fail: the commands are in [game-data-tests.md](game-data-tests.md#running-them)
(kept there, out of this page's command blocks, which list only the push checks).

**Nothing runs them on a schedule yet.** A scheduled GitHub Actions job cannot: the hosted
runners have no game data, and the data may not be uploaded to them (the charter). The
route proposed is the owner's machine: the nightly run on main above (`main_run.py`)
gets a step that runs the first command of game-data-tests.md, with `NVF_REQUIRE_GAME_DATA=1`, in its worktree
and reports a failure the way it reports a new smoke failure. A self-hosted runner on a
machine with the game installed would do the same from a workflow; either is the owner's
decision.

## Running

From `engine/`, with `$D` your game's `Data` folder (Windows PowerShell shown):

```powershell
$D = "F:\SteamLibrary\steamapps\common\Fallout New Vegas\Data"
cargo run --release --bin nvforever -- --data $D                               # the main menu (as --play --menu)
cargo run --release --bin nvforever -- --data $D --explore                     # the free-camera explorer
cargo run --release --bin nvforever -- --data $D --play --new-game             # straight into the opening at Doc Mitchell's
cargo run --release --bin nvforever -- --data $D --play --load "Save 3"        # a saved game
cargo run --release --bin nvforever -- --data $D --cell Goodsprings --play     # walk in Goodsprings
cargo run --release --bin nvforever -- --data $D --cell GSDocMitchellHouse --play --no-messages --graphics enhanced
```

`--data` (or `$env:NVFOREVER_DATA`) is for development runs; without it the game folder
comes from `NVForever.ini`, and the first start asks for it in a folder dialog. For
playtests, `tools/play/Play.ps1` starts the game at named places
([tools/play/README.md](../tools/play/README.md)).

- No argument that chooses a world or a mode, or `--play --menu`: the main menu. Continue loads the newest save; New Game plays
  `Video\FNVIntro.bik` and then the opening; Load Game and Settings open the pause menu's
  pages.
- `--play`: you are the player (without it, with `--cell`, `--pos` or `--explore`, the
  camera flies freely: the explorer); NPCs live by their AI
  packages unless `--no-npc-packages` is given.
- `--cell <EditorID or x,y>`: where to start; `--pos x,y,z`, `--heading` and `--hour`
  refine it. `--new-game` (with `--play`) starts the opening instead, `--load <save>` a
  saved game (saves live in `Documents\My Games\NVForever\saves`).
- `--no-messages` (with `--play`): message boxes with only an OK button (or none) are
  answered with OK; a script's never opens, so game time does not stop for it (the
  add-on packs' start-up boxes, at the start and once the player leaves Doc Mitchell's
  house). Their text is still logged; a box with a choice still waits for the player.
  Every `--play` smoke scenario runs with it unless it sets `messages = true`.
- `--graphics enhanced`: the optional modern look
  ([design/graphics-enhanced.md](design/graphics-enhanced.md)). The default, `vanilla`, is
  the original's look and the one every test compares. `--sun-shadows` turns on sun
  shadows (off by default in both looks).
- `--no-voice`, `--no-sound`, `--no-music` silence parts of the audio.

More options: `--world <WRLD>`, `--pitch`, `--weather`, `--fov`, `--size WxH`,
`--msaa 1|2|4|8`, `--no-actors`, `--actor-pose idle|bind`, `--screenshot <png>`,
`--time-scale` with `--timelapse <dir>`, `--run-seconds <s>`, `--plugins <files…>`,
`--actors-pass-through`. `nvforever --help` lists them all.

Keys in `--play` are the game's defaults (W/A/S/D, E use, Tab Pip-Boy, T wait, F5/F9
quicksave/quickload, Esc pause, `` ` `` console, F12 screenshot, saved as
`nvforever-NNN.png` in the home's `screenshots` folder at the first free number); the full list is in
[spec-notes/controls.md](spec-notes/controls.md). In the explorer:
W/A/S/D move, Q/E down/up, Shift faster, right mouse drag look, wheel speed, `[`/`]` hour.

### The script profiler

Where the frames' script time goes on a mod list: set `NVF_SCRIPT_PROFILE` before a
`--play` run. `1` logs a report every 10 s (`NVF_SCRIPT_PROFILE_SECONDS` sets another
interval), lines starting `script profile:`; a path also writes the report there as JSON,
replaced at each report:

```powershell
$env:NVF_SCRIPT_PROFILE = "$PWD\script-profile.json"
cargo run --release --bin nvforever -- --data $D --play --load "Save 3"
python ..\tools\profile\script_profile.py script-profile.json > scripts.md            # the last window
python ..\tools\profile\script_profile.py --compare before.json after.json            # a change's effect
```

The report names, in ms a frame: the scripts by their own time (with statements a frame
and ns a statement, the interpreter's share), the engine functions scripts call by their
own time (the engine's hotpaths, to optimise in Rust), which script calls them, functions
slow per call, scripts with a run of 4 ms or more, scripts run over 50 times a frame, and
the scripts' problems (script errors such as the step budget, skipped calls of functions
not built, failed calls); the summariser adds every plugin's scripts up. Own time leaves
out the runs and functions underneath. Off, it costs one test a run and a call
(`crates/fnv-game/src/script_profile.rs`).

The asset viewer:

```powershell
cargo run --release --bin nvf-viewer -- --data $D --filter "clutter\junk\nv"
cargo run --release --bin nvf-viewer -- --data $D --mesh "meshes\creatures\deathclaw\deathclaw.nif" --anim "meshes\creatures\deathclaw\mtidle.kf"
```

Keys: N/P next/previous mesh, A next animation, Space pause, H show hidden objects,
F frame, F12 screenshot, Esc quit; mouse: left drag orbit, right drag pan, wheel zoom.

## The command-line tool

`fnvtool` prints JSON for the parity lab and for inspection:

```bash
D="/path/to/Fallout New Vegas/Data"
M="FalloutNV.esm DeadMoney.esm HonestHearts.esm OldWorldBlues.esm LonesomeRoad.esm GunRunnersArsenal.esm"
fnvtool esm stats "$D/FalloutNV.esm"
fnvtool esm verify "$D/FalloutNV.esm"          # byte-identical rewrite + checks
fnvtool esm decode "$D/FalloutNV.esm" --schema schemas/fnv --edid GSDocMitchellScript
fnvtool esm loadorder "$D" $M --schema schemas/fnv
fnvtool bsa list "$D/Update.bsa"
fnvtool nif coverage "$D/Fallout - Meshes.bsa" --schema schemas/nif   # every block, exact?
fnvtool world list --schema schemas/fnv "$D" $M
fnvtool sim doors --schema schemas/fnv "$D" $M  # every teleport door and where it leads
fnvtool script decompile --schema schemas/fnv "$D" $M --form 0x00107230   # GSDocMitchellScript
```

Every command and its JSON output: [cli-contract.md](cli-contract.md).

## Checking against the original game

- **Independent readers** (`tools/capture/oracle_*.py`): clean-room Python readers written
  from the spec notes only. Their output is the golden the Rust side must match.
- **In-game captures** (`tools/capture/nvf_capture`, an xNVSE plugin, and
  `capture_run.py`): jobs that run unattended in the original game and record what it
  does as goldens.
- **Reference frames** (`capture_frames.py`): the game's own screenshots at recorded
  cameras, compared with `nvforever` renders of the same camera.
- **AI observer** (`observe.py`): timelines of what NPCs do over game hours.

Private outputs (goldens, screenshots, dumps) stay in a folder outside the repository.
How the lab works: [parity-lab/README.md](../parity-lab/README.md); the capture tools:
[tools/capture/README.md](../tools/capture/README.md).

## Layers

| Layer | Scope | Design |
|---|---|---|
| 0 | Ground truth, parity lab, capture tools, smoke runner | `parity-lab/`, `tools/capture/`, `tools/smoke/` |
| 1 | BSA reader, ESM/ESP parser, load order, schemas | [design/layer1.md](design/layer1.md) |
| 2 | NIF, DDS, KF assets, viewer | [design/layer2.md](design/layer2.md) |
| 3 | World and rendering | [design/layer3.md](design/layer3.md) |
| 4 | Core simulation, collision, physics, play | [design/layer4.md](design/layer4.md) |
| 5 | Scripting | [design/layer5.md](design/layer5.md), [design/script-function-coverage.md](design/script-function-coverage.md) |
| 6 | Gameplay: AI, dialogue, combat, followers, crime, aid, progression | per-system designs in [design/](design/) |
| 7 | Interface, audio, saves | per-system designs in [design/](design/) |

What is done per layer and system: [status.md](status.md). Decisions and questions for the
owner: [owner-review.md](owner-review.md).

## Layout

```
crates/
  fnv-install   separation of NVForever's home from the original game
  fnv-util      Windows-1252 (encoding_rs), SHA-256 (sha2), byte cursor
  fnv-inflate   zlib decoding with trailer diagnostics (flate2) + stored-block encoder
  fnv-bsa       BSA v104 archives
  fnv-esm       plugins: container, load order, schema-driven decoding, coverage
  fnv-nif       NIF/KF: container, schema interpreter, scene graph, geometry, animation
  fnv-dds       DDS: header, formats, mip layout
  fnv-vfs       read-only virtual file system (archives in precedence order + loose files)
  fnv-world     worldspaces, cells, references, landscape, weather and lighting records
  fnv-spt       SpeedTree .spt parameter files and the tree generator
  fnv-actor     actor appearance: skeleton, body, head, hair, FaceGen, worn armour
  fnv-collide   Havok collision blocks as engine-neutral shapes
  fnv-phys      physics: rapier3d world, character controller, swimming, queries
  fnv-sim       core simulation: forms, references, inventories, activation, clock (headless)
  fnv-script    scripts: bytecode to IR, function table, decompiler, interpreter, and the
                compiler from source to the editor's bytes (spec-notes/script-compiler.md)
  fnv-game      game rules: script instances, quests, conditions, events, functions, runner,
                dialogue, detection, combat rules, crime and karma, aid, lockpicking,
                hacking, followers
  fnv-extender  the script extender functions (`nvse*`), over fnv-game: make games with its
                `new_game` and `restore`, which install them. Its unit tests are built and
                run with fnv-game's (`cargo test -p fnv-game --lib nvse_jip2`), its
                integration tests are in crates/fnv-game/tests
  fnv-ai        AI packages carried out: destinations, navmesh travel, sandboxing, alert states
  fnv-nav       navmeshes: nav graph of a load order, paths, path following
  fnv-combat    weapons, ammo, projectiles, explosions, body parts, damage rules
  fnv-voice     dialogue voice files: where a line's sound lives and how long it is
  fnv-font      the interface's bitmap fonts (.fnt)
  fnv-save      NVForever's own save files (design/save-load.md)
  fnvtool       CLI used by the parity lab (JSON on stdout)
engine/         Bevy workspace (its own):
  nvf-assets    archives, NIF meshes, DDS textures, KF playback for Bevy
  nvf-viewer    asset viewer
  nvforever     the game: world streaming, terrain, LOD, sky, water, trees, actors, AI,
                combat, enhanced graphics, crash reports
  nvf-play      --play: player, physics, activation, menus, HUD, dialogue, audio, scripts
schemas/fnv/    record layouts as data (fnv.schema/1)
schemas/nif/    NIF block layouts as data (fnv.nif.schema/1)
schemas/script/ script function catalogue as data
parity-lab/     oracle-vs-candidate differential testing (Python stdlib)
tools/capture/  independent readers, in-game capture plugin and jobs, xEdit export
tools/smoke/    smoke runner: game-run scenarios as data (scenarios/, one file each)
tools/stress/   stress tests: long runs looking for crashes, hangs, leaks, slow frames
tools/play/     playtest launchers (Play.ps1: the game at named places)
tools/release/  launchers and notes packed into the release archives (cutting a release: docs/releasing.md)
docs/
  spec-notes/   clean-room format/behaviour notes (tagged documented/observed/hypothesis)
  design/       per-layer and per-system designs
  status.md     what is complete, partly built and not started, per system
  outstanding.md  everything still to do, ranked for a full playthrough
  owner-review.md the open gameplay decisions for the owner
  handoff/      hand-over notes and audits between sessions (finished ones in handoff/archive/)
  adr/          architecture decision records
  development.md  this file
```

## Rules of the project

- Clean room: behaviour and formats are described in plain language in `docs/spec-notes/`
  and implemented from those notes. No leaked source, no DRM circumvention (the Steam
  executable's code section is encrypted and is not unpacked).
- Every factual claim is tagged `[documented]`, `[observed]` or `[hypothesis]`.
- Goldens and any game-derived dumps stay private (`.gitignore` blocks game files).

The full statement of sources, process and trademarks is in [LEGAL.md](../LEGAL.md).
Record layouts in `schemas/` were derived from the MPL-2.0 xEdit definitions as
documentation; see `schemas/README.md`.
