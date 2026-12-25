# Design: code mods (WebAssembly plugins inside the engine)

**Status: approved by the owner 2026-11-02 (#1398), with every §17 recommendation taken;
revised the same day after the review on #1399 (fuel limits, bone overrides, authoring
tools, script host).** §17 records the rulings (item 8 ruled 2026-12-10: Luau is the
script-host language). Implementation follows in phases
(§16), each on its own issue and branch.

## 1. Goal

Let users run their own code inside NVForever without changing the engine. A **code mod**
is a WebAssembly component plus a manifest. The engine loads it into a sandbox and gives
it a fixed, versioned API. Through that API it can:

- add script functions that ESP scripts, the console and other code mods call;
- react to game events;
- read and change game state through the same verbs the script functions use;
- keep its own data in the save;
- drive visual-only effects, such as bone physics for capes, hair and straps.

The API decides what a code mod can do. Mods gain new abilities when the API grows, not by
reaching into the engine.

### 1.1 Terms

"Plugin" already means an ESM/ESP in this project (plugins.txt, load order). These are
called **code mods**, and their API the **code mod API**. "Extender" keeps meaning the
xNVSE / JIP LN / JohnnyGuitar function libraries (extender-compat.md).

### 1.2 Non-goals

- Loading NVSE plugin DLLs, or any native code (extender-compat.md §2). A native-DLL
  tier could be designed later on top of the same API (§17 item 7). It is not part of
  this design.
- Access to engine memory, Rust types or Bevy's internal data (the ECS world, the render
  graph).
- Replacing whole engine systems (physics, renderer, pathfinding). Code mods use the
  hook points the API offers (§8.7).
- New asset types. Meshes, textures and records still come from ESPs, BSAs and loose
  files.

## 2. Charter fit

- **Clean room:** the API is NVForever's own design. Nothing comes from NVSE's plugin
  interface. The game behaviour that code mods reach is the behaviour already specified
  in the spec notes.
- **Game folder:** code mods are read from NVForever's home (§4.1). The engine never
  writes into the game folder.
- **Licence:** wasmtime is Apache-2.0 WITH LLVM-exception [documented: its repository's
  LICENSE], which is compatible with GPL-3.0-or-later. Whether code mods themselves must
  be GPL is an owner decision (§17 item 1).
- **Determinism:** gameplay traces are compared bit for bit (rapier is pinned for that,
  dependencies.md). Gameplay code mods run at a fixed point, in a fixed order, with
  seeded randomness and canonical NaNs (§6.4). Visual code mods cannot change simulation
  state at all (§7).

## 3. Architecture

```
 ESP scripts ─┐                          ┌─ code mod A (own Store, own memory)
 console ─────┤                          ├─ code mod B
 extenders ───┼─ function registry ──────┤   ...
              │  (by name, §10)          │
              └─ event dispatcher ───────┘
                  (extender-compat §5.5)
                         │
                    &mut Game  (gameplay tier, PlaySet::Scripts)
                    bone poses (visual tier, after animation)
```

| Piece | Where | Contents |
|---|---|---|
| API definition | `schemas/codemod/wit/*.wit` | The WIT package `nvforever:api` (§8), the single source for host and guest bindings |
| Host core | `crates/fnv-codemod` (new) | Manifest, discovery, wasmtime engine and Stores, limits, gameplay-tier interfaces over `fnv-game`'s `Game`, the save section. Headless, so `fnvtool` and tests run it without Bevy |
| Engine binding | `engine/nvf-play` (`codemods.rs`, new) | Bevy systems that drive the host at fixed points (§9), the visual and UI tiers, notices, console command |
| Guest SDK | `sdk/rust/nvforever-codemod` (new, outside both workspaces) | Generated bindings plus a small hand-written layer (`export!` macro, typed events) |
| Examples | `examples/codemods/{hello,bounty,cape}` | §14 |
| Tools | `fnvtool codemod check/list` | §13 |

## 4. Package format

### 4.1 Where code mods are found

1. `<home>\codemods\<id>\`. The home is `Documents\My Games\NVForever` (install-layout.md).
2. `Data\NVForever\CodeMods\<id>\` (§17 item 2), read through the virtual file
   system, so Mod Organizer 2 can install and order code mods like any other mod
   (mod-organizer-2.md). This is read-only; nothing is written there.

If the same `id` is found in both places, the home copy wins and a log line says so.

### 4.2 Folder contents

```
codemods/cape-physics/
  codemod.toml        manifest (required)
  mod.wasm            the component (required, name set in the manifest)
  config.toml         default settings (optional, §11)
  ui/                 menu XML for the tile tree (optional, §8.10)
  assets/             the mod's own models, textures and sounds (optional, §4.2.1)
  README.md, LICENSE  (recommended)
```

### 4.2.1 `assets/`

A mod's own models, textures and sounds live under `assets/` and are read back
relative to the mod's folder. Both packagers (`fnvtool codemod package` and the
source template's `generate_index.py`) include everything under `assets/`
except hidden files and folders, OS clutter (`Thumbs.db`, `ehthumbs.db`,
`desktop.ini`) and working files (`.blend`, `.blend1`, `.psd`, `.bak`); the
packager reports what it left out. The existing size and file limits and path
rules apply to the whole package, and an over-limit package stops with the
largest files named.

[design, #8191, #8661] `fnvtool codemod package` also makes no ZIP when a packed
file has the content (size, then SHA-256) of a file in an official game or add-on
archive, of one of those archives whole (a renamed `Update.bsa`), or of one of the
game's own loose files, and lists every such file. The loose files are a fixed set
looked for in the install: the official masters by name, `Video\FNVIntro.bik`,
`Shaders\*.sdp` and the `.mp3` files under `Music\` and `Sound\songs\`
[observed: docs/spec-notes/layer0-install.md, bink-films.md]; nothing else in
`Data` is compared, so most loose mods never cause a refusal (an `.mp3` a modder
added under those two music folders is compared too). Files under 128 bytes are
not compared, so a short file of the mod's own cannot match by chance; there is no
override. `codemod check --game-files` does the same over a folder, and the
source template passes it at release time. Without a game it reports that game
files were not checked. The launcher does not check downloads.

### 4.3 Manifest (`codemod.toml`)

```toml
id          = "cape-physics"          # [a-z0-9-]{3,40}, unique
name        = "Cape Physics"
version     = "1.2.0"                 # semver of the mod
api         = "0.1"                   # code mod API it was built against (§12)
component   = "mod.wasm"
authors     = ["..."]
license     = "MIT"
description = "Bone-chain physics for capes and coats."

# What the mod may use. Interfaces it imports but was not granted fail at load (§7).
permissions = ["visual.bones", "visual.nif-data", "events", "config"]

# Script functions it defines must start with this prefix (§10.1).
function-prefix = "CapeSim_"

[load]
after    = ["some-other-mod"]          # soft ordering hints
requires = [{ id = "core-lib", version = ">=1.0" }]
plugins  = ["MyCapes.esp"]             # ESPs it expects; a warning if not loaded

[limits]                               # requests, capped by the engine (§6.2)
memory-mb = 32
motion-workers = 1                     # API 0.4 motion instances (code-mods-0.4-animation.md §19)
```

## 5. Discovery, load order, enabling

- `NVForever.ini`, section `[CodeMods]`, still supplies the master switch `Enabled=1`
  (default 1). An installed package is off until the player enables it and accepts the
  permissions prompt. [design, M3b] The Settings tab writes `[CodeMods]` and
  `[CodeModPermissions]` in `<home>\codemods.ini`. The first stores `<id>=0|1`, the
  second the accepted permission list. An installed package needs both an enabled
  entry and approval of its current permissions in `codemods.ini`. A missing or
  unreadable file leaves installed packages off. The launcher reads the same file and
  writes it: on and off with the mods needed (#8187, launcher.md, **Code Mods**), off when it
  installs or removes a mod, and kept as it was over an update or rollback unless the new
  version asks for more or needs a mod that is not on. The explicit developer
  `--codemod` override still applies.
- [design, M3b] On/off choices apply when the next game session starts through Load or
  New Game. Editing an enabled mod's config in an existing session updates the running
  guest immediately.
- The load order is a topological sort over `requires` and `after`. Among dependency-ready
  mods, saved positions in `codemods.txt` take precedence. Unranked mods follow in
  ID order. Edits to `codemods.txt` therefore reorder eligible mods while respecting
  their dependencies. A cycle or a missing `requires` turns the mods involved off
  with a message.
- The load order decides the order of `init`, of event delivery and of hook chains
  (§9.3).
- Command line: `--no-codemods`, and `--codemod <path>` to load one folder for
  development.

## 6. Runtime

### 6.1 Engine

- wasmtime (owner ruling 2026-11-02, §17 item 5) with the Component Model and the
  Cranelift compiler, pinned to an exact version for determinism, the same rule as rapier.
- Compiled code is cached under `<cache>\codemods\`, keyed by the component's hash,
  the Wasmtime version and engine configuration, so a later start skips Cranelift
  compilation (#6194). Each entry carries an HMAC under a dedicated 32-byte key. The game
  keeps that key in `<home>\keys\codemod-cache.key`, outside the cache, made from the
  system RNG on first use (`CacheTrust::persistent`, which refuses a key folder inside the
  cache folder and a key file that is linked, has more than one hard link or is not
  exactly 32 bytes; the game then runs without the cache). `CacheTrust::ephemeral` keeps
  an opaque process-generated key for hits within one process, and an unsafe API takes a
  key the caller keeps in independently trusted storage. The host checks the opened
  entry handle and authenticates the exact bytes before deserialization. Linked cache
  paths and entries with more than one hard link are rejected. The host rebuilds from
  WebAssembly when a verified entry is unavailable. `fnvtool` uses no cache.
- One wasmtime `Engine` serves the process. Code mods share no memory. A mod's
  gameplay and visual instances have separate memory and random streams. Both
  stores are charged against the same linear-memory allowance.
- Wasm features: SIMD on. Threads, shared memory and relaxed SIMD off: relaxed SIMD's
  results can differ between CPUs [documented: the relaxed-simd proposal].

**M1 accepted differences from the original design (maintainer decision 2026-12-06, #5945):**

1. **Second instance per visual mod (`init` runs twice):** A visual-enabled mod runs separate
   gameplay and visual `Store`/instances, invoking `init` on both. This is now the design
   (the bullets above and §6.2: separate memory and random streams, one shared memory
   allowance, `init` fuel per store); [#6194](https://github.com/LootJunkieAzza/NVForever/issues/6194)
   left it as it is. A single store per mod would need an issue of its own.
2. **Load-order tie-break:** Saved positions in `codemods.txt` override the ID tie-break
   among dependency-ready mods (unranked mods still fall back to ID order).

### 6.2 Limits

| Limit | Default | Notes |
|---|---|---|
| Linear memory | 32 MiB | Manifest requests are clamped to 1–256 MiB total across both stores. Gameplay can reclaim the visual store to retain its full allowance. A `ResourceLimiter` charges both stores against one atomic budget. |
| Work per gameplay call (event, function, hook) | 10 M fuel | **Fuel**, not time: wasmtime counts executed work, about one unit per wasm instruction [documented: wasmtime `Config::consume_fuel`], so the cutoff falls at the same point on every machine (§6.4) |
| Work per gameplay frame, per mod | 20 M fuel | All of a mod's gameplay calls in one frame together. Running out stops the mod (§6.3), the same on every machine |
| `init` | 200 M fuel per store | Gameplay initializes first. A visual-enabled mod then initializes its separate instance. |
| Time per visual tick | 1 ms target per mod; stopped past 8 ms | Cooperative **epoch interruption**. One shared thread advances the engine epoch every 0.5 ms during active ticks. The frame's visual budget starts a mod's tick only with the 1 ms target left; a tick is stopped (and the visual tier retired) only past 16 epochs, as wall time includes time the OS gives other work, and a busy machine made fixed, small ticks miss 1 ms (#8093). The thread shuts down and joins when its last host lease ends. |
| Visual scheduling budget per frame | 2 ms, `[CodeMods] VisualBudgetMs` in `NVForever.ini` | Start a tick when its full slot fits. Rotate the starting mod each frame. |
| Motion budget per frame (API 0.4) | 4 ms, Settings › Code Mods › Motion budget › Frame time (`codemod-motion-frame-ms`) | Both motion stages and all motion mods together (code-mods-0.4-animation.md §5.2) |
| Motion instances per mod (API 0.4) | 2, Motion instances (`codemod-motion-instances`, 1–4) | Only for a mod that asks with `motion-workers`; calls are split between them (code-mods-0.4-animation.md §19) |
| Motion cache per mod (API 0.4) | 512 MiB, Cache per mod (`codemod-motion-cache-mb`) | `anim-assets` cache files; each file at most 64 MiB (code-mods-0.4-animation.md §17) |
| Script-function call depth across mods | 8 | §9.2 |
| Save data | 1 MB per mod | §10.3 |
| Native resources | 64 instances, memories and tables per store, 100,000 elements per table | WASI has 1,024 resource handles per store and an 8,192-byte random request cap. |
| File reads | 65,536 bytes per manifest, 33,554,432 bytes per component, 134,217,728 bytes per cache entry including its MAC | Reject oversized loose components before reading their contents. Walk VFS members without following links from the opened physical package, then verify the regular-file handle before reading. |
| Gameplay host-call transfer | 2,097,152 host-call fuel per canonical transfer | Bounds guest argument lifting before host validation and accommodates a full storage write. |
| Gameplay bulk results | First 1,024 inventory stacks or storage keys | Form ID order for inventory and lexical order for keys. Single-item and key lookups remain available. |
| Script function registration | 64 functions per mod, 16 parameters per function, 64 bytes per function or parameter name | The host checks these limits during init. |
| Code-mod save section | 256 mod records, 1,024 bytes per version, 4,096 keys per mod, 4,096 bytes per key, 1,000,000 combined key and value bytes per mod | The host bounds deserialization and validates unloaded records before restoring any state. |
| Visual host-call transfer | 16,384 host-call fuel per canonical lift | Wasmtime charges each encoded string byte before validation or copying. The limit applies during visual init and ticks. |
| Visual output | 16 writes and 8,192 payload bytes per visual init or tick | API log messages and WASI stdout and stderr share the quota. Writes beyond it are dropped. |

The visual deadline is cooperative. Wasmtime checks epochs at guest execution
checkpoints. OS scheduling, canonical ABI transfers and synchronous host work
can extend a call past its slot. The host bounds guest log delivery and checks
elapsed time before starting another tick. Wasmtime 51 charges a string's encoded
byte length during canonical lifting before validation, decoding, or allocation of
the host string. The visual store sets this separate host-call budget to 16,384
units per lift. A larger encoded string traps at the transfer boundary. The independent
16-write and 8,192-byte delivery quota still applies after lifting. Gameplay
execution uses fuel and retains its full memory allowance regardless of visual state.

All the numbers are [hypothesis] starting values. M1 measures fuel's overhead and how
many fuel units a millisecond is on the owner's machine, then sets them. Gameplay time is
measured but **never enforced**: each mod's real time per frame (gameplay and visual) goes
into the existing frame telemetry (frame-telemetry.md), and a mod averaging over 1 ms of
gameplay time gets a log warning. Real time decides nothing in the gameplay tier.

**M1 calibration (Windows x86-64, Rust 1.100.1, Wasmtime 51.0.1, opt level 0).**
`measure_fuel_and_host_call_cost` ran a median of nine samples over five million iterations
of a synthetic component loop (65,000,002 fuel metered), plus five visual epoch-interrupt
trials (two 0.5 ms epochs; gameplay instance remained active after every timeout) and three
gameplay fuel-exhaustion runs (stopping at exactly 10,000,000 fuel each time):

| Run | Unmetered (ms) | Metered (ms) | Fuel overhead | Fuel rate (M/ms) | Scalar host call (µs) | Visual timeout range (ms) |
|---|---|---|---|---|---|---|
| M1 | 9.627 | 9.830 | +2.11% | 6.61 | 1.36 | 1.127–1.188 |
| R2 | 10.118 | 10.087 | −0.31% | 6.44 | 1.31 | 1.166–1.356 |
| R3 | 9.546 | 9.786 | +2.51% | 6.64 | 1.44 | 1.087–1.155 |

At ~6.6 M fuel/ms, the 10 M per-call, 20 M per-frame, and 200 M `init` defaults correspond
to ~1.5 ms, ~3.0 ms, and ~30 ms in this loop and remain the starting budgets [hypothesis]
pending measurements with gameplay workloads. The visual scheduler begins a tick only when
the remaining frame budget can fit its full slot and rotates the starting index each frame.

Why not time for gameplay too: a mod close to a time limit would be stopped on a slow
machine and not on a fast one, and the traces would then differ (review on #1399).

### 6.3 Failure

A gameplay trap stops the mod. Traps include a guest panic, fuel or memory
exhaustion, or a fatal host error. Then:

1. The call is abandoned. Script functions return `0` (the same as an unhandled function
   today). A hook keeps the value it had before this mod.
2. The mod is **turned off for the rest of the session**. Its later events are not sent,
   and its script functions become `Stub("code mod <id> stopped")`, so they keep showing
   in the trace.
3. The log gets the mod id, the reason and the wasm backtrace (with function names when
   the component carries a name section). The player sees a notice once (HUD message:
   "Code mod Cape Physics stopped. See the log.").
4. The game carries on. Its saved data stays as it was (§10.3).

A visual initialization failure, ticker startup failure, guest trap, memory
exhaustion or epoch timeout stops only the visual tier for the session. The
gameplay instance, random stream and frame fuel remain available.

### 6.4 Determinism rules (gameplay tier)

- NaN canonicalisation on [documented: wasmtime `Config::cranelift_nan_canonicalization`].
- No wall clock. `game-time` gives game time and the frame number. WASI's clocks are given
  a fixed source for gameplay mods: monotonic time counts frames, and wall time is the
  game's start time.
- Randomness: WASI `random` and `api.random` are a per-mod `rand_chacha` stream, seeded
  from the save's seed and the mod id (dependencies.md already chose `rand_chacha` for
  the simulation). This stream is saved.
- Calls run in load order at fixed points (§9). Nothing runs on other threads.
- Limits are counted in fuel, never in time (§6.2). Running out of fuel or memory happens
  at the same point on every machine.

Visual-tier mods may read the real clock. They cannot touch the simulation, so they
cannot break a trace.

## 7. Permissions and tiers

Not every interface in §8 belongs to a permission: the always-available interfaces
(`types`, `log`, `game-time`, `random`, `codemod`, and the 0.2-only `modifier-types`
and `mod-scope`) are ungated. For a gated interface in a raw Wasm component, preflight
checks each callable member against the manifest permission mapped to that member, and
an ungranted callable import **fails the load** with a message naming the interface and
permission. A non-empty import instance of a gated interface that contains only types
is type-only and needs no permission; an empty or otherwise unclassified gated import
instance still receives the conservative interface check. Runtime checks are retained
for every path: per-call permission and stage checks in the mod's store still deny or
trap disallowed calls at execution (for Luau, `error.denied`), in addition to the
load-time checks in the next paragraph. The settings page shows the permissions in words.

For the bundled Luau script host (§12.1), the shared host component imports the
superset of supported APIs for all script mods, so its component imports are not
per-package declarations and the host does not scan arbitrary Lua source. Instead, a
Luau package declares its needed capability tokens in `codemod.toml` via
`script-permissions = [...]`. When preparing `check`, `load`, or `reload` (before
`init` or retiring an existing guest), any declared capability not granted in
`permissions` (and, for installed mods, approved in `codemods.ini`) **fails the
load** with a message naming the permission. Because undeclared dynamic API calls in
Lua are not preflightable from `script-permissions`, per-call permission checks in the
mod's store remain active at runtime (`error.denied`); this does not claim equivalence
to Wasm link-time import completeness.

| Permission | Tier | Interfaces | Shown as |
|---|---|---|---|
| (always) | all | `types`, `log`, `game-time`, `random`, `codemod` | — |
| `game.read` | gameplay | `forms`, `refs`/`actors`/`inventory`/`quests`/`globals` (read functions) | "Reads the game world" |
| `game.write` | gameplay | the same interfaces' write functions, `script.call` | "Changes the game world" |
| `events` | gameplay | `events` | "Reacts to game events" |
| `script.functions` | gameplay | `script.register` | "Adds script functions" |
| `hooks` | gameplay | `hooks` (§9.3) | "Changes game rules" |
| `save` | gameplay | `storage` | "Keeps data in your saves" |
| `config` | all | `config` | "Has settings" |
| `ui` | ui | `ui` | "Changes menus and the HUD" |
| `visual.bones` | visual | `visual-bones`, `visual-tick` | "Moves character bones (looks only)" |
| `visual.nif-data` | visual | `nif-data` | "Reads model data" |
| `visual.world` | visual | `world-query` (read-only raycasts) | "Looks at the world around actors" |

**Visual tier rule:** the visual interfaces have no write access to anything that is
saved or traced. A mod may hold both visual and gameplay permissions, but each interface
can only be called from its own stage (§9). Calling `actors.set-av` from the visual tick
returns `error.wrong-stage`.

**WASI:** components built for `wasm32-wasip2` import WASI interfaces (stdout, clocks,
random, environment). The host provides them through `wasmtime-wasi` with nothing
granted: no preopened directories, no sockets, an empty environment, stdout and stderr
sent to the log with the mod's id, clocks and random as in §6.4. Code mods get no file
system and no network.

## 8. The API, version 0.1 (`nvforever:api@0.1.0`)

What follows is the shape of the API. The `.wit` files written in phase M1 become the
reference. Every gameplay verb should be a thin wrapper over an existing
`crates/fnv-game/src/functions` implementation, so ESP scripts, the console, extender
functions and code mods share one code path, its spec note and its tests.

### 8.1 `types`

```wit
interface types {
  type form-id = u32;        // load-order form ID, as scripts see it
  type ref-id  = form-id;    // a placed or created reference

  variant value {
    none, int(s32), number(f64), form(form-id), text(string),
    // array(array-id) added with extender Phase 2 arrays
  }

  enum error-code {
    not-found, wrong-type, not-loaded, invalid-arg, denied, wrong-stage, failed,
  }
  record error { code: error-code, message: string }

  record vec3 { x: f32, y: f32, z: f32 }
  record quat { x: f32, y: f32, z: f32, w: f32 }
  record transform { translation: vec3, rotation: quat, scale: f32 }
}
```

- Form IDs are load-order IDs. A mod that needs a form from a plugin looks it up with
  `forms.resolve("MyCapes.esp", 0x000123)`, so the plugin's position does not matter.
- Units are game units and radians (fnv-phys converts internally).
- Text is UTF-8. Game strings are converted from Windows-1252 at the boundary.

### 8.2 `log`, `game-time`, `random`, `codemod`

```wit
interface log { enum level { trace, debug, info, warn, error }  write: func(l: level, msg: string); }
interface game-time {
  frame: func() -> u64;                 // simulation frame number
  game-days-passed: func() -> f64;      // GameDaysPassed
  game-hour: func() -> f32;
  time-scale: func() -> f32;
  in-menu-mode: func() -> bool;
}
interface random { next-u32: func() -> u32; next-f32: func() -> f32; }   // §6.4
interface codemod {
  self-id: func() -> string;
  is-loaded: func(id: string) -> option<string>;   // version if loaded
  api-version: func() -> string;
}
```

### 8.3 `forms` (`game.read`)

```wit
interface forms {
  use types.{form-id, error};
  resolve: func(plugin: string, local-id: u32) -> result<form-id, error>;
  by-editor-id: func(edid: string) -> option<form-id>;
  form-type: func(f: form-id) -> result<string, error>;   // "WEAP", "ARMO", ...
  editor-id: func(f: form-id) -> option<string>;
  name: func(f: form-id) -> option<string>;
  value: func(f: form-id) -> option<s32>;
  weight: func(f: form-id) -> option<f32>;
  model-path: func(f: form-id) -> option<string>;
  keywords-or-flags: func(f: form-id) -> list<string>;     // named flags only, never raw bits
}
```

Writing to base forms (weapon damage and the like) waits for the extender form family
(extender-compat §7 Phase 3), and is exposed through `script.call` until then.

### 8.4 `refs`, `actors`, `inventory`, `quests`, `globals`

Read-only reference queries inspect live state or authored placement. An inventory that
has yet to be generated reads as empty. Actor value queries inspect current state
without synchronizing effects or rolling inventory.

`script.call` can invoke gameplay handlers and registered code-mod functions.
The host denies save, load, exit, session control and console administration commands,
including aliases. Numeric arguments must fit the receiving handler's representation.

```wit
interface refs {
  use types.{ref-id, form-id, vec3, error};
  base: func(r: ref-id) -> result<form-id, error>;
  position: func(r: ref-id) -> result<vec3, error>;
  angle: func(r: ref-id) -> result<vec3, error>;
  cell: func(r: ref-id) -> result<form-id, error>;
  is-disabled: func(r: ref-id) -> bool;
  is-3d-loaded: func(r: ref-id) -> bool;
  distance: func(a: ref-id, b: ref-id) -> result<f32, error>;
  // game.write:
  move-to: func(r: ref-id, target: ref-id, offset: vec3) -> result<_, error>;
  set-position: func(r: ref-id, p: vec3) -> result<_, error>;
  enable: func(r: ref-id, fade: bool) -> result<_, error>;
  disable: func(r: ref-id, fade: bool) -> result<_, error>;
  place-at: func(base: form-id, at: ref-id, count: s32) -> result<ref-id, error>;
  player: func() -> ref-id;                                 // 0x14
}
interface actors {
  use types.{ref-id, form-id, error};
  get-av: func(a: ref-id, av: string) -> result<f64, error>;      // by name, AV_NAMES
  get-base-av: func(a: ref-id, av: string) -> result<f64, error>;
  is-dead: func(a: ref-id) -> bool;
  level: func(a: ref-id) -> result<u16, error>;
  race: func(a: ref-id) -> result<form-id, error>;
  is-female: func(a: ref-id) -> result<bool, error>;
  faction-rank: func(a: ref-id, f: form-id) -> option<s8>;
  equipped: func(a: ref-id) -> list<form-id>;
  in-combat: func(a: ref-id) -> bool;
  combat-target: func(a: ref-id) -> option<ref-id>;
  // game.write:
  set-av: func(a: ref-id, av: string, v: f64) -> result<_, error>;
  mod-av: func(a: ref-id, av: string, delta: f64) -> result<_, error>;
  damage-av: func(a: ref-id, av: string, amount: f64) -> result<_, error>;
  restore-av: func(a: ref-id, av: string, amount: f64) -> result<_, error>;
  equip: func(a: ref-id, item: form-id, silent: bool) -> result<_, error>;
  unequip: func(a: ref-id, item: form-id, silent: bool) -> result<_, error>;
  kill: func(a: ref-id, killer: option<ref-id>) -> result<_, error>;
  start-combat: func(a: ref-id, target: ref-id) -> result<_, error>;
}
interface inventory {
  use types.{ref-id, form-id, error};
  record stack { item: form-id, count: s32 }
  count: func(holder: ref-id, item: form-id) -> s32;
  items: func(holder: ref-id) -> list<stack>;
  // game.write:
  add: func(holder: ref-id, item: form-id, count: s32, silent: bool) -> result<_, error>;
  remove: func(holder: ref-id, item: form-id, count: s32, silent: bool) -> result<_, error>;
}
interface quests {
  use types.{form-id, value, error};
  stage: func(q: form-id) -> result<u16, error>;
  is-stage-done: func(q: form-id, stage: u16) -> bool;
  is-running: func(q: form-id) -> bool;
  variable: func(q: form-id, name: string) -> result<value, error>;
  // game.write:
  set-stage: func(q: form-id, stage: u16) -> result<_, error>;
  set-variable: func(q: form-id, name: string, v: value) -> result<_, error>;
  start: func(q: form-id) -> result<_, error>;
  stop: func(q: form-id) -> result<_, error>;
}
interface globals {
  use types.{form-id, error};
  get: func(g: form-id) -> result<f32, error>;
  set: func(g: form-id, v: f32) -> result<_, error>;        // game.write
}
```

### 8.5 `script`: calling and adding script functions

```wit
interface script {
  use types.{ref-id, value, error};
  enum param-type { int, number, form, ref, text, actor-value, any }
  record param { name: string, kind: param-type, optional: bool }
  record call-ctx { calling-ref: option<ref-id>, self-ref: option<ref-id>, unit: string }

  // script.functions; only during init:
  register: func(name: string, params: list<param>, returns: param-type) -> result<u32, error>;

  // game.write:
  call: func(name: string, on: option<ref-id>, args: list<value>) -> result<value, error>;
}
```

`script.call` gives a code mod the whole function library at once: vanilla, the
extenders as they are built, and other code mods' functions. The typed interfaces above
are the fast and convenient path for the common verbs. `call` is the complete one.

### 8.6 `events`

```wit
interface events {
  use types.{ref-id, form-id};
  enum kind {
    game-loaded, new-game, before-save, cell-attached, cell-detached,
    load-3d, unload-3d,                 // an actor's or object's 3D was built or dropped
    equip, unequip, item-added, item-removed,
    hit, death, activate, combat-start, combat-end,
    quest-stage, menu-open, menu-close,
    message-box-answer,                 // the player answered a mod's ui.show-message-box
    tick,                               // once per simulation frame
  }
  record filter { kind: kind, subject: option<ref-id>, form: option<form-id> }
  subscribe: func(f: filter);
  unsubscribe: func(f: filter);
  // Payloads are delivered through the guest export `on-event` (§8.12).
  variant event {
    game-loaded, new-game, before-save,
    cell(tuple<kind, form-id>),
    load-3d(ref-id), unload-3d(ref-id),
    equip(equip-info), unequip(equip-info),
    item(item-info),
    hit(hit-info), death(death-info), activate(activate-info),
    combat(tuple<kind, ref-id, option<ref-id>>),
    quest-stage(tuple<form-id, u16>),
    menu(tuple<kind, string>),
    message-box-answer(tuple<u32, u32>), // (box id from show-message-box, button index)
    tick(f32),                           // simulated seconds this frame
  }
  record equip-info    { actor: ref-id, item: form-id }
  record item-info     { holder: ref-id, item: form-id, count: s32, from: option<ref-id> }
  record hit-info      { target: ref-id, attacker: option<ref-id>, weapon: option<form-id>,
                         projectile: option<ref-id>, damage: f32, body-part: option<string>,
                         critical: bool, sneak: bool }
  record death-info    { actor: ref-id, killer: option<ref-id> }
  record activate-info { target: ref-id, by: ref-id }
}
```

The firing points are the ones the extender dispatcher defines (extender-compat §5.5). A
code mod event fires in the same frame and order as the matching `Begin` blocktype or
extender event: vanilla blocks first, then extender handlers, then code mods
[hypothesis: our choice of order, §9.1]. Subscriptions are filtered on the host, so a mod
listening for one actor's hits is not called for everyone's.

### 8.7 `hooks`: changing a result (`hooks`)

Hooks let a mod change a value the engine is about to use, not just observe it. Version
0.1 has a short, chosen list. Each hook is a pure function of its input record.

```wit
interface hooks {
  enum hook { damage, hit-chance, barter-price, xp-reward, loot-roll, fall-damage }
  register: func(h: hook);              // init only
}
// Guest export: on-hook(h, input) -> output, with a record per hook, for example
//   damage: { target, attacker, weapon, base: f32, ... } -> { damage: f32 }
```

**Chain rule:** each registered mod gets the previous mod's output, in load order. The
last one's result is used. A mod that traps is skipped (§6.3).
[design, M3b] Live VATS sends the final percent after perks and visibility, for previews,
queued marks and shots. Projectile marks use target ID zero. Live landing damage sends
the health points after the existing landing rules and actor and power-armor multipliers.
The original calculation supplies the exact value when the chain leaves it unchanged.
Each hook's firing point
and inputs are written into the spec note of the system it belongs to (combat.md and so
on) before it is added. The list only grows through issues.

### 8.8 `storage` (`save`)

```wit
interface storage {
  get: func(key: string) -> option<list<u8>>;
  set: func(key: string, data: list<u8>) -> result<_, error>;   // §6.2 size limit
  remove: func(key: string) -> result<_, error>;
  keys: func() -> list<string>;
}
```

The data lives in the mod's in-memory map. It is written into the save (§10.3) and
restored before `game-loaded` fires.
Components built against M2a's result-less `remove` import still link. The legacy
import traps if access is denied. The current signature returns the error to the guest.

### 8.9 `config` (`config`)

```wit
interface config {
  get-float: func(key: string) -> option<f64>;
  get-int: func(key: string) -> option<s64>;
  get-bool: func(key: string) -> option<bool>;
  get-text: func(key: string) -> option<string>;
}
```

Defaults come from the mod's `config.toml`. The player's values are in
`<home>\codemods.ini`, section `[<id>]`, and set on the settings page, which lists each
mod's keys with their types and descriptions from `config.toml`. Changes are delivered as
an `on-config-changed` export call.

### 8.10 `ui` (`ui`)

```wit
interface ui {
  show-message: func(text: string);                       // HUD corner message
  show-message-box: func(text: string, buttons: list<string>) -> u32;  // box id; answer: §8.6 message-box-answer
  set-float: func(path: string, v: f32) -> result<_, error>;   // tile tree paths
  get-float: func(path: string) -> result<f32, error>;
  set-text: func(path: string, v: string) -> result<_, error>;
}
```

`show-message-box` returns at once with a box id. The answer comes later as the
`message-box-answer` event, which is sent only to the mod that opened the box (no
subscription needed). A mod cannot wait for it inside the call: that would block the
frame.

The paths are the tile tree's (ui-tile-tree.md, extender-compat §5.6, owner chose option
A). A mod's `ui/` folder is injected through the same menu loader as extender menu
XML. [design, M3b] A fragment's filename names its target menu root, for example
`ui/HUDMainMenu.xml`. The file contains children and traits to add beneath that root.
Only enabled packages with `ui` permission contribute fragments. The loader reads them
in package load order and reapplies them when a menu is rebuilt. An include inside a
fragment names another XML file in the same package's `ui/` folder. Each included
file must have passed the same no-follow read as its parent fragment.

### 8.11 Visual tier: `visual-bones`, `nif-data`, `world-query`

```wit
interface visual-bones {
  use types.{ref-id, transform, error};
  resource skeleton {
    bone: func(name: string) -> option<u32>;               // index, by NIF node name
    bone-names: func() -> list<string>;
    world-transform: func(bone: u32) -> transform;         // after animation, this frame
    local-transform: func(bone: u32) -> transform;
    parent: func(bone: u32) -> option<u32>;
    set-local-override: func(bone: u32, t: transform);     // applied before skinning
    clear-override: func(bone: u32);
  }
  skeleton-of: func(r: ref-id) -> result<skeleton, error>; // 3D must be loaded
  velocity: func(r: ref-id) -> types.vec3;
  is-first-person: func(r: ref-id) -> bool;
  camera-distance: func(r: ref-id) -> f32;
  is-ragdolled: func(r: ref-id) -> bool;
}
interface nif-data {
  use types.{ref-id, form-id};
  // NiStringExtraData / NiFloatExtraData / NiIntegerExtraData by name, on the
  // model of a worn item or a reference.
  string-data: func(model-of: form-id, node: option<string>, name: string) -> option<string>;
  float-data:  func(model-of: form-id, node: option<string>, name: string) -> option<f32>;
  int-data:    func(model-of: form-id, node: option<string>, name: string) -> option<s32>;
}
interface world-query {
  use types.{vec3};
  record hit { point: vec3, normal: vec3, distance: f32 }
  raycast: func(from: vec3, to: vec3) -> option<hit>;     // static world only
  wind: func() -> vec3;
  water-height-at: func(p: vec3) -> option<f32>;
}
```

Overrides belong to the mod that set them. They are cleared when the actor's 3D unloads
or the mod stops.

**Overrides and animation (prerequisite for M4).** Animation does not rewrite every bone
every frame. It starts from the bone's *current* transform, writes only the channels its
track has (translation, rotation, scale), writes through `set_if_neq`, and leaves out
tracks that never move (engine/nvf-assets/src/anim_play.rs `step`; model.rs `moves`)
[observed: code, 2026-11-02]. If an override were written straight into the bone's
`Transform`, three things would go wrong:
- a channel the clip does not animate would keep the override;
- a bone in a still track would never return after `clear-override`;
- extra cape bones (below) have no track at all, so nothing would ever reset them.

So overrides are not written into the animated pose. The host keeps, for each
overridden bone, its **base pose**: the pose animation produced this frame, or the bind
pose for a bone no clip drives. Each frame, after animation, it records the base pose,
then writes the override (all channels) and marks the transform changed. On
`clear-override`, or when the mod stops, it writes the base pose back. `local-transform`
and `world-transform` return the base pose, never the override, so a simulation does not
read its own last output as input. If two mods override the same bone, the later one in load order wins,
and a log line names both.

**Extra bones:** a worn armor's NIF may contain bones that are not in the skeleton (cape
chains). When the armor is attached, the engine adds them under their parent bone by name,
so the mesh can skin to them. Whether `engine/nvf-assets/src/actor.rs` already does this
is unchecked [hypothesis: probably not]. It is a prerequisite of the visual tier (phase M4).

**The held weapon's nodes [design] (#8910).** The weapon in the player's hand is a model of
its own, hung under the rig's `Weapon` bone; its clips move its nodes by name (`##Slide`,
`##Clip`, `##Hammer`, `##Crank`: the Animator's extra nodes, animation.md §9.8). Each
player rig's skeleton carries them too, the way worn parts' extra bones are carried:
`bone-names` lists them after the skeleton's own bones and any worn part's, `bone` finds
them by name (a name the skeleton already has still means the skeleton's bone), and
`parent` leads from the model's top node to an unnamed holder bone (it stands for the
model's root, whose own transform is left out, #9461) and from there to `Weapon`, so `world-transform` and `local-transform`
read them like any bone. The model's unnamed nodes are there too, to keep the chain
whole, but are found only through `parent`. `set-local-override` and `clear-override`
work on them as on any bone: the clips still write the node each frame and the override
is laid over that pose. When the weapon changes, the old model's nodes leave the
skeleton, their indices are retired (a mod holding one gets nothing back, as for a
removed outfit's bones, and its override goes), and the new model's nodes take new
indices: look them up by name again after a weapon change. No WIT changed for this, so
every API line (`0.1` on) sees it. `skeleton-of(PLAYER)` reads the third-person rig in
both views (§8.11 is unchanged there); the first-person rig's skeleton carries its own
weapon's nodes in the same way, for when a mod is given that rig. The `0.4` motion tier
reads the same skeleton, so its skeleton of the player lists them too, its skeleton id
changes with the weapon, and an upper-body or whole claim covers them as it covers any
other name.

### 8.12 The guest world

```wit
world code-mod {
  import types; import log; import game-time; import random; import codemod;
  import forms; import refs; import actors; import inventory; import quests; import globals;
  import script; import events; import hooks; import storage; import config; import ui;
  import visual-bones; import nif-data; import world-query;

  export init: func() -> result<_, string>;
  export on-event: func(e: events.event);
  export call-function: func(id: u32, args: list<types.value>, ctx: script.call-ctx)
                        -> result<types.value, string>;
  export on-hook: func(h: hooks.hook, input: list<u8>) -> list<u8>;   // typed in the SDK
  export on-visual-tick: func(dt: f32);
  export on-config-changed: func(key: string);
  export on-shutdown: func();
}
```

A component imports only what it uses, so only those imports need permissions (§7).
Exports a mod does not need are filled in with no-ops by the SDK.

## 9. Calling model

### 9.1 Where code mods run in a frame

| Stage | Bevy placement | What runs |
|---|---|---|
| Init | Once, after plugins and the save are loaded, before the first `PlaySet::Scripts` | `init` in load order: subscriptions, registrations, hooks |
| Gameplay | `PlaySet::Scripts`, after the script VM's frame (engine/nvf-play/src/lib.rs `PlaySet`) | The queued events of this frame, in the order they happened. Each event goes to its subscribers in load order. Then `tick` |
| Inline | Wherever the engine calls them | Script functions (when a script calls them) and hooks (when the system computes the value) |
| Visual | `PostUpdate`, after animation is applied, before `TransformSystems::Propagate` and skinning [hypothesis: exact placement to check against the engine's animation systems] | `on-visual-tick` for mods with `visual.bones`, then the host applies overrides over the recorded base poses (§8.11) |

For a visual-enabled mod, the host calls the same `init` export a second time
on its visual instance after gameplay initialization succeeds. That call has
its own 200 M fuel allowance, fresh instance state and a separate RNG stream.
Its linear memory counts toward the shared per-mod cap in §6.2. An init failure
in the visual instance leaves gameplay initialized.

During gameplay calls the host holds `&mut Game`, so writes take effect at once, as a
script function's do.

### 9.2 Re-entry

- Events fired *during* a code mod call (for example `actors.kill` causes `death`) are
  queued and delivered later in the same gameplay stage. They are never delivered inside
  the call that caused them.
- A script function call can go script → mod A → `script.call` → mod B. The depth is
  capped at 8. A mod that is already on the call stack cannot be entered again: the call
  returns `error.denied`. That keeps one component instance from being re-entered, which the
  Component Model forbids anyway [documented: its reentrance rule; a re-entry traps].
- Hooks compute a value. Game writes, script calls, storage mutations and UI mutations
  return `error.wrong-stage`. The native and WASI random imports trap with wrong-stage.

### 9.3 Performance notes

- A host call costs on the order of tens of nanoseconds. Copying strings and lists
  across the boundary costs more [hypothesis: to measure in M1]. The API passes ids and
  small records, and leaves bulk data with the host.
- Per-mod time is recorded in the existing frame telemetry (frame-telemetry.md) and shown
  by the console command `codemods` (§13). Real time is only measured, never enforced, in
  the gameplay tier (§6.2).

## 10. Integration with the engine

### 10.1 Function registry

- Today's registry is a static slice keyed by opcode
  (`crates/fnv-game/src/functions/mod.rs`, `registry()`, `Kind::{Impl, Stub, NoOp}`).
  Extender-compat §5.1 already plans a second key by name. Code mods need that table to
  be extendable at runtime: `Registry { by_opcode, by_name }`, built from the static slice
  plus the extender crates plus code mod registrations.
- A new entry kind, `Kind::CodeMod { mod_index, fn_id, sig }`. The VM converts its
  arguments into `value`s and calls `call-function`.
- Names must start with the manifest's `function-prefix`. A name that clashes with any
  existing function is refused at `register`.
- **ESP scripts reach code mod functions by name, so they need the script compiler**
  (extender-compat Phase 1, route 2). Compiled `SCDA` bytes carry opcodes only, and a code
  mod function has no opcode the GECK knows. Until the compiler exists, code mod
  functions are reachable from the console, from other code mods and from extender UDF
  calls by name. This dependency matters most for when M2 is useful.
- Coverage tooling: code mod functions are counted apart from game functions and never
  appear in `script-stubs` totals.

### 10.2 Event dispatcher

There is one dispatcher in `fnv-game` (extender-compat §5.5), and code mods are one more
kind of subscriber. Building the firing points for the extenders gives code mods the
same events at no extra cost. Building `load-3d`/`unload-3d` and `equip`/`unequip` first
also serves the visual tier.

### 10.3 Saves

- A new `codemods` field in `SaveBody` (save-load.md §4), `#[serde(default)]`, so older
  saves load:
  `{ "<id>": { "version": "1.2.0", "storage": { key: bytes }, "rng": state } }`.
- On load, a mod's data is restored before `game-loaded`. Data of a mod that is not
  loaded is **kept unchanged** and written back on the next save, so turning a mod off
  for one session loses nothing.
- The save header lists the code mods and their versions, so the load menu can warn of
  missing or older mods. This mirrors the plugin-list check (save-load.md §4).

### 10.4 Console and settings

- Console: `codemods` (list with state and time used), `codemod reload <id>` (dev only:
  drop the instance and load it again; storage survives, in-memory state does not).
- The settings page gets a Code mods tab: on/off per mod, permissions, `config.toml` keys.

[design, M2] A component can export the optional `on-game-loaded` and `on-tick`
callbacks from the `code-mod-with-lifecycle` world. The first sees the restored
save after every eligible mod has initialized. The second runs in load order
after the script VM's frame. M3's `code-mod-gameplay` world provides typed
events and hooks, config access, and the UI bridge.

[design, M2] The dev folder augments the installed set and takes precedence for
its own ID. Only that dev package may be reloaded. A rejected component keeps the
previous instance live if preparation failed. If its new instance fails to
initialize, the mod becomes faulted with its saved storage and RNG available for
another reload. The console lists time from the last completed script frame.

## 11. Versioning

- **ZeroVer [design]** (owner decision 2026-12-11, #7401; https://0ver.org/). The API
  stays on `0.x`; no `1.0` is planned. Each `0.n` line is its own API, picked by the
  manifest's `api = "0.n"`, and a new line may change or remove anything. Inside a frozen line,
  releases (`0.n.m`, the WIT package's patch number) only add or fix: they never break a
  mod built for that line. The engine lists the lines it still loads
  (`fnv_codemod::API_VERSIONS`); a line is dropped only after the release notes of the
  release before say so. A mod's own `version` is its author's business (semver is
  suggested, §4.3).
- **A needed mod's version rule, in words [design]** (#8692). The launcher's Code Mods page
  never shows a rule such as `^0.2` or `>=1.0` to players; it names the `0.n` line the rule
  stays inside: `^0.2` is "any 0.2 release", `^0.2.3` "0.2.3 or a later 0.2 release",
  `^0.0.3` "exactly 0.0.3", `>=0.2` "0.2 or later", `*` shows no version. A rule on a version
  above 0 names the whole major it allows (`^1.2` is "1.2 or a later 1.x release"). A rule with
  no plain form (`<0.3`, a pre-release, several joined by commas) is shown as written; in
  a mod's details the rule itself is the tooltip. `crates/nvf-launcher/src/codemods/version.rs` `in_words`.
- **Deliberate `0.1` + `0.2` compatibility window [design].** The host accepts both
  `api = "0.1"` and `api = "0.2"` for `runtime = "wasm"`, `runtime = "luau"`, and
  `runtime = "script-host"`.
  `0.1` WIT and compiled `.wasm` compatibility stays frozen byte for byte
  (`schemas/codemod/wit/world.wit` and the SDK's `wit/`) and keeps its own linker,
  preflight policy and legacy `storage.remove` shim. `0.2` is a separate package root
  (`schemas/codemod/wit-v02/`) that includes the `0.1` worlds unchanged, with its own linker.
  Both `0.1` and `0.2` script mods run on the unified bundled `wasm32-wasip2` Luau
  script host (`assets/luau_host.wasm` for `.luau`/`.lua`),
  strictly gating `0.2` APIs on `codemod.api-version()`. Neither version falls back to the
  other at load. See [code-mods-0.2.md](code-mods-0.2.md) for the `0.2` contract,
  capabilities, layered modifiers, owned handles and the `runtime_forms_v1` save envelope.
- `variant` and `enum` additions break older guests' bindings in the Component Model, so
  events and hooks are delivered only to mods whose API version knows them. The host keeps
  one binding per supported minor version [hypothesis: to confirm how wasmtime's bindgen
  handles linking older worlds; M1 checks it].
- **API stability [design]:** APIs `0.2` and `0.3` are unstable until a named
  release freezes them. Mods built against them may need changes between
  releases; only `0.1` carries the frozen compatibility window above.
- Deprecations stay for one `0.n` line and log once per mod.

## 12. SDK and authoring

- Target: `wasm32-wasip2`, which builds a component directly with stable Rust
  [documented: the Rust target's platform-support page]. No `cargo component` needed.
- `nvforever-codemod` crate: the `wit-bindgen` output plus:
  - `export_codemod!(MyMod)` and a `CodeMod` trait with default no-op methods;
  - typed `Event` and hook input/output types;
  - `Value` conversions, and `FormId` helpers for `forms.resolve`.
- Other languages: anything with a Component Model toolchain (C/C++ with
  `wit-bindgen c`, Go, JavaScript through `jco`). Only Rust is supported and tested by
  this project at first.
- A template: `fnvtool codemod new` creates a project with a copy of the SDK (§13).
- A **GitHub template repository** whose Actions workflow builds the `.wasm`, runs
  `fnvtool codemod check` and attaches the packaged zip to every tag. Authors who never
  want a local toolchain can use it.

### 12.1 Script host (an authoring route with no compiler)

Most Fallout: New Vegas modders come from GECK and xNVSE script, not Rust (review on
#1399). NVForever ships one prebuilt code mod, the **script host**. It embeds an
interpreter and runs the script files in an author's code mod folder.

- **Manifest:** the author's mod names a script runtime (`runtime = "luau"` or
  `runtime = "script-host"`, both selecting the bundled Luau host), its
  script files, and any declared `script-permissions` capability tokens. Each script
  mod is its own instance of the host component, with its own id, permissions,
  storage and limits.
- **Permissions:** the engine links the trusted bundled interpreter's shared imports on
  its dedicated Wasmtime engine, and checks each script package's declared
  `script-permissions` against `permissions` at `check`, `load`, and `reload` (before
  `init` or retiring an existing guest), failing with a message naming any ungranted
  permission. Undeclared dynamic Lua calls cannot be preflighted without scanning
  arbitrary scripts, so each instance also enforces its granted manifest permissions
  per call at runtime (`error.denied`). `fnvtool codemod check` validates the manifest
  (including `script-permissions`), rejects ungranted declared capabilities, and
  compiles script syntax.
- **Files:** the engine hands the host the mod's script files at `init`, as read-only
  bytes. No file-reading call is added, so the "no file system" rule of §7 stays as it is.
- **Determinism:** the interpreter and its maths library are compiled into the
  component, so its results are the same on every machine. The §6.2 fuel limits count
  the interpreter's work.
- **Scope:** events, hooks, quests, UI and config, the bulk of gameplay mods. Heavy
  per-frame work (cape physics) stays in Rust.
- **Language:** NVForever ships one sandboxed, deterministic `wasm32-wasip2`
  script host: **Luau** (`assets/luau_host.wasm`, built on `mlua` + vendored Luau
  for `.luau`/`.lua`). It serves `api = "0.1"` and `api = "0.2"` manifests with
  strict API-version gating and ships the IDE declaration file
  (`nvforever.d.luau`). See
  [Script Host authoring](../codemods/script-host.md) for the supported features and
  author workflow.
- **Phase:** M5, after the API has settled, so the host's bindings are written once.
  Example: `hello` again in the chosen script language.

## 13. Tooling and diagnostics

- `fnvtool codemod check <folder>`: reads the manifest, compiles the component, lists its
  imports and exports, compares them (or a Luau package's declared
  `script-permissions`) with the granted `permissions` and the API version, and
  checks the function prefix. For the Script Host it also reads the declared Luau
  files and compiles their syntax inside the bundled component before `init` (while
  retaining per-call checks at runtime for undeclared dynamic Lua calls). Function
  names are checked against the prefix when a mod registers them.
- `fnvtool codemod list`: what would load, in which order, and why each mod is off.
- Authoring commands, so making a mod does not start with learning Cargo (review on
  #1399):
  - `doctor`: checks for rustup and the `wasm32-wasip2` target; prints the install
    commands, or runs them when asked.
  - `new <id>`: a working project from the template.
  - `build`: compiles, then runs `check`.
  - `watch`: rebuilds on save and reloads the mod in a running game (`--codemod` and the
    console's `codemod reload`).
  - `package`: a zip laid out as `NVForever\CodeMods\<id>\`, ready for Mod Organizer 2
    or a mod site.
- Log lines are prefixed `codemod[<id>]:` so smoke expectations can match them.

## 14. Examples (shipped with the SDK, also the tests)

1. **hello**: logs on `game-loaded`, registers `Hello_Add <a> <b>`, keeps a counter in
   `storage`. Covers loading, registration, the console call and the save round trip.
2. **bounty**: on `hit` by the player with damage above a `config` threshold, adds caps.
   Registers a `damage` hook that scales damage by a setting. Covers events, `game.write`,
   hooks and config.
3. **hello-script**: a Lua version of hello with an addition function, a game-load
   greeting, and a saved counter. It uses the bundled script host.
4. **cape**: bone-chain cloth. On `load-3d` and `equip` it reads a cape's `NiFloatExtraData`
   settings (stiffness, damping, gravity) and finds bones `Cape1..CapeN`. Each visual
   tick it runs a Verlet chain with distance constraints and body capsules, then writes
   bone overrides. Turned off in first person and beyond a camera distance. Covers the
   whole visual tier. Needs a test cape NIF of our own (never game data) with extra bones.

## 15. Testing

- **Host unit tests** (`crates/fnv-codemod`): small components built from the examples in
  a build step and checked in as test inputs. They are our own code, so committing their
  binaries is fine; or they are built in CI with the `wasm32-wasip2` target added to the
  toolchain. They cover: permission refusal at link time, memory and fuel limits (a
  looping gameplay guest is stopped at the same instruction count on every run), the
  visual time limit (a looping visual tick loses only the visual tier), traps that turn a mod off, load order
  and cycles, storage round trips, and re-entry refusal.
- **Determinism test:** the same scenario run twice with the `bounty` example gives the
  same trace bit for bit.
- **Smoke scenarios** (`tools/smoke/scenarios/`): `codemod-hello` (load, call from
  the console, save and load, counter kept) and `codemod-cape` (the cape test NIF on the
  player, bones move, no `stopped` line). Each lists the `codemod:` log lines it expects.
- No lab goldens: code mods are not behaviour of the original game.

## 16. Phases

| Phase | Contents | Exit test |
|---|---|---|
| **M0** | Owner rulings on §17 (done 2026-11-02) | Doc approved |
| **M1** Host core | wasmtime added, with its licence expression in `deny.toml`; `fnv-codemod`: manifest, discovery, load order, wasmtime engine and cache, limits, failure handling, `log`/`game-time`/`random`/`codemod`, `fnvtool codemod check/list/doctor/new/build`, `hello` without registration | Host unit tests; a looping gameplay guest is stopped by fuel at the same count on every run, a looping visual guest within 1 ms ± one epoch; fuel's overhead, fuel units per ms and host-call cost measured and written down, and the §6.2 numbers set from them |
| **M2** Gameplay API | Registry by name (shared with extender Phase 1/2 work), `Kind::CodeMod`, `forms`/`refs`/`actors`/`inventory`/`quests`/`globals`/`script`, `storage` and the save section, console commands, `fnvtool codemod watch/package` | `codemod-hello` smoke passes; save round trip; determinism test |
| **M3** Events, hooks, config, UI | The `events` interface over the extender dispatcher (as many firing points as exist), the hook list of §8.7 with spec-note entries, `config` and the settings tab, `ui` over the tile tree | `bounty` works in play; hook chain order test |
| **M4** Visual tier | Extra-bone attachment for worn armor, bone overrides over recorded base poses in `PostUpdate` (§8.11), `nif-data`, `world-query`, `visual-tick` | `codemod-cape` smoke passes; the cape example in the release |
| **M5** SDK release | The SDK crate published with docs, examples and the GitHub template repository; the script host (§12.1); the linking exception text (§17 item 1); API frozen as `0.1` | On a clean Windows machine with no Rust installed, an outside author goes from the shipped tools to a working mod in the game, following only the docs, by both routes: Rust through `doctor`/`new`/`build`, and the script host with no install at all |

M1 does not depend on the extender work. M2 shares the registry-by-name change with
extender Phase 1/2, so whichever comes first builds it. M3's events are as complete as
the dispatcher's firing points are at the time.

## 17. Owner decisions (items 1-7 ruled 2026-11-02, item 8 ruled 2026-12-10)

The owner took the recommendation on items 1-7. Item 3 had no recommendation, so the
list the spec already proposed (§8.7) stands.

1. **Licence of code mods: a linking exception.** Code mods that use only the code mod API
   may use any licence. The SDK and the WIT files are MIT OR Apache-2.0. Not yet done:
   - The exception text goes into `LICENSE`/`LEGAL.md` before the SDK release (M5).
   - Under GPL-3.0 §7, only copyright holders can grant an additional permission for
     their own code. The history has another major author, so the exception needs their
     agreement, or it must be limited to code they did not write. The owner settles that
     before M5.
   - The wording is the owner's to approve; sessions do not draft legal terms on their
     own.
2. **Where code mods live: both.** `<home>\codemods\` and, read-only through the VFS,
   `Data\NVForever\CodeMods\` for Mod Organizer 2 (§4.1). The home copy wins.
3. **Hooks in 0.1: the six in §8.7** (damage, hit chance, barter price, XP reward, loot
   roll, fall damage). Each gets its spec-note entry before it is built (M3). Later
   hooks come through issues.
4. **New code mods are off** until the player turns them on, and see the permissions
   prompt first (§5).
5. **Runtime: wasmtime.** It compiles to native code, which the per-frame visual tier
   needs, and it has the most complete Component Model support. Its cost is several MB
   in the executable and a longer build. The interpreter `wasmi` was the alternative and
   is not used. `deny.toml` does not yet allow wasmtime's licence expression
   `Apache-2.0 WITH LLVM-exception`. Phase M1 adds it, with the crate list that
   `cargo deny` reports.
6. **Order: M1 now.** M1 is independent of the extender work. M2 goes together with the
   registry-by-name change that extender Phase 1/2 also needs; whichever starts first
   builds it.
7. **No native-DLL tier is planned.** Revisit only when a real mod cannot be done in
   WebAssembly.
8. **Script host language** (§12.1). *Ruled 2026-12-10 (owner).*
   - **Luau is the script-host language.** The bundled Luau host serves both
     `runtime = "luau"` and the `runtime = "script-host"` alias for `.lua`/`.luau`
     scripts. It was the language proposed in the review on #1399: small, widely
     known, easy to embed and to compile to WebAssembly.
   - The GECK/xNVSE-style script option (built from NVForever's own compiler,
     extender-compat Phase 1) was not taken; it depends on the compiler being
     finished. A JavaScript/QuickJS host was also built and has been removed;
     JavaScript is not a supported script-host language.

   A related option: expose hooks to ESP scripts the way extender event handlers are,
   which serves the same modders without a host. Not needed before M5.
