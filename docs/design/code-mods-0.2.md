# Code Mods 0.2 (`nvforever:api@0.2.0`)

Status: Phase 2.0 foundation design [design]. Builds on [code-mods.md](code-mods.md) (`0.1`)
without breaking any `0.1` ABI, manifest, Wasm binary, or Lua script.

---

## 1. Compatibility Window and Dual ABI [design]

`0.1` and `0.2` run side by side inside the same `fnv-codemod::Host`:

- **Frozen `0.1` WIT & compiled `.wasm` contract.** `schemas/codemod/wit/world.wit`
  (`nvforever:api@0.1.0`) and `crates/nvforever-codemod/wit/world.wit` remain byte-identical
  so compiled `0.1` `.wasm` mods continue working unchanged.
- **Additive `0.2` package root.** `schemas/codemod/wit-v02/world.wit` declares
  `package nvforever:api@0.2.0;` and includes `nvforever:api/code-mod-host@0.1.0` and
  `nvforever:api/code-mod-gameplay-visual@0.1.0` from a byte-checked copy under
  `wit-v02/deps/api-0.1.0/world.wit`. Reused `0.1` records, resources, events, and hooks
  keep their exact `0.1` identity via `wit_bindgen` / `wasmtime::component::bindgen!`
  `with` mappings.
- **Manifest-selected contract.** `Manifest.api` stays `String` for source compatibility;
  `Manifest::api_version()` parses exact `"0.1"` (`ApiVersion::V01`) or `"0.2"`
  (`ApiVersion::V02`) for `runtime = "wasm"`, `runtime = "luau"`, and
  `runtime = "script-host"`. Package `version` is independent of `api`.
  `codemod.api-version()` returns the manifest's spelling (`"0.1"` or `"0.2"`).
- **Separate engines, linkers, and no cross-version fallback.** `Host` keeps raw Wasm
  components on an `Engine` with `wasm_exceptions(false)` and two linkers (`Prepared::V01`
  and `Prepared::V02`), while the bundled Luau script host uses a dedicated `Engine` with
  `wasm_exceptions(true)`. Preflight validates imports, versions, permissions (including
  declared `script-permissions` for Luau packages), and export signatures before
  instantiating or replacing an active guest. The legacy void `storage.remove` shim exists
  strictly on the `V01` Wasm branch. A failed `0.2` load never falls back to `0.1` (or
  vice versa).
- **Unified Luau bundled component (Phase 2.1).** Script packages (`runtime = "luau"` or
  `"script-host"`) run on the single checked-in `wasm32-wasip2` Luau host cached in a
  `OnceLock` cell: `assets/luau_host.wasm` (`.luau`/`.lua`). It serves both `api = "0.1"`
  and `api = "0.2"`, strictly gating `0.2` bindings on `codemod.api-version()` with host
  defense-in-depth in `mod_scope::Host`. `runtime = "js"` and `.js`/`.mjs` scripts are
  rejected at manifest validation and load time (Luau-only per the 2026-12-10 owner ruling).

---

## 2. Capabilities (`crates/fnv-codemod/src/capabilities.rs`) [design]

`CAPABILITIES` is the single version-aware registry used by manifest parsing, preflight
import checks, and per-store guards.

- **Inherited `0.1` tokens (11):** `game.read`, `game.write`, `events`,
  `script.functions`, `hooks`, `save`, `config`, `ui`, `visual.bones`,
  `visual.nif-data`, `visual.world`.
- **Additive `0.2` tokens (12; unstable until a named release freezes `0.2`):**

  | Token | Approval label | Slice / interface |
  | --- | --- | --- |
  | `weather.write` | Change weather and sky | Phase 2A `weather-sky` |
  | `vfx.draw` | Draw lights and effects | Phase 2A `vfx-render` |
  | `audio.play` | Play sounds and music | Phase 2A `audio-3d` |
  | `physics.write` | Change movement and physics | Phase 2B `physics-movement` |
  | `input.bind` | Add controls and camera changes | Phase 2B `input-camera` |
  | `anim.play` | Play animations | Phase 2B `animations` |
  | `ui.overlay` | Draw 2D HUD overlays | Phase 2B.1 `hud-overlay` |
  | `combat.write` | Modify combat damage and spawn projectiles | Phase 2B.1 `combat-pipeline` |
  | `content.define` | Add items, actors and world objects | Phase 2C/2C.1 `content`, `quests-world`, `rpg-economy`, `status-effects` |
  | `ai.control` | Direct actors and companions | Phase 2C `ai-patrols` |
  | `dialogue.write` | Add dialogue | Phase 2C `dialogue-audio` |
  | `vehicles.control` | Spawn and drive vehicles | Phase 2D `vehicles` |

- **Manifest gating.** `0.2`-only tokens are rejected when `api = "0.1"`. Tokens
  with no shipped interface are reserved and rejected even for `api = "0.2"`;
  they become requestable only with the corresponding interface. With phases 2A–2D
  installed, the inherited tokens and the interfaces listed above are requestable.
- **Ungated scope surface.** `nvforever:api/modifier-types@0.2.0` (types only) and
  `nvforever:api/mod-scope@0.2.0` (`clear-layer`, `release-handle`) require no permission
  token because every call can affect only layers or handles already owned by the caller's
  store. Both reject execution inside a hook (`ErrorCode::WrongStage`).
- **Catalog rollout.** Local folders, ZIP packages, and `fnvtool codemod check/package`
  support every API version the game takes. So do catalogs, for compiled and script mods: the schema
  (`schemas/codemod/codemods-index.schema.json`), the launcher (`crates/nvf-launcher`) and
  the source template (`templates/codemods-repo`) list the same versions and permissions
  as the game, and tests hold them together. Script mods support API 0.4. Motion-tier permissions
  require a compiled component [documented: crates/fnv-codemod/src/manifest.rs].
  A release with one the launcher doesn't know can't be installed; the rest of its source can. The same holds for an entry with a field
  the launcher doesn't know: it is shown greyed, and none of its releases can be installed.

---

## 3. Layered Modifier Registry (`crates/fnv-codemod/src/modifiers.rs`) [design]

Every `0.2` gameplay, weather, camera, post-process, physics, audio, or animation
override is stored as an owner-scoped named layer rather than a raw overwrite.

- **Ownership identity.** `OwnerScope { session: SessionEpoch, mod_id, generation:
  InstanceGeneration, tier: TierKind }` uniquely identifies a mod instance and store.
  Gameplay and visual stores of the same mod are distinct owners; hot reload increments
  `generation` while preserving the mod's stable resolved `load_ordinal`.
- **Layer names.** `LayerName` accepts 1 to 64 ASCII bytes matching `[A-Za-z0-9_.:-]`.
- **Deterministic fold.** For a target with layers, the host recomputes from the freshly
  sampled game base `x` in ascending `(priority, load_ordinal, mod_id, layer_name)` order.
  Empty targets take a fast path that leaves vanilla code untouched.
- **Blend formulas.** Given accumulator `x`, finite weight `w ∈ [0.0, 1.0]`, and finite
  layer value `v`:
  - `BlendMode::Add`: `x + w * v`
  - `BlendMode::Multiply`: `x * (1.0 + w * (v - 1.0))`
  - `BlendMode::Override`: `x + w * (v - x)`
- **Validation, quotas, and rollback.** Non-finite inputs, out-of-range weights, duplicate
  `(target, name)` rows within one batch, or quota breaches (`per_owner = 256`,
  `global = 4096`, `per_target = 32`, `batch = 64` defaults) reject the entire batch
  before mutating either index. Non-finite intermediate fold results return
  `ModifierError::NonFinite` so callers retain the previous valid value.
- **Removal.** `remove_named(owner, name)` removes that owner's layers across all targets;
  `remove_owner(owner)` removes every layer held by that generation. Both return the
  affected target keys for recomputation.

---

## 4. Owned Handles, Call Transactions, and Retirement [design]

Implemented in `crates/fnv-codemod/src/owned_handles.rs` and
`crates/fnv-codemod/src/runtime/ownership.rs`.

- **Opaque monotonic tokens.** `OwnedHandleRegistry` mints strictly monotonic nonzero
  `HandleToken` (`NonZeroU64`) values with checked exhaustion (`u64::MAX` never wraps or
  reuses). Guests never see raw engine or Bevy entity IDs.
- **Eighteen handle kinds and cleanup domains.** `HandleKind` covers `light`, `beam`,
  `rope`, `particle-emitter`, `decal`, `mesh-instance` (`Render`); `sound` (`Audio`);
  `input-binding` (`Input`); `tether` (`Physics`); `runtime-form`, `world-reference`,
  `leveled-list-injection` (`Content`); `animation`, `attached-prop` (`Animation`);
  `ai-order`, `encounter-spawner` (`Ai`); `dialogue-tree` (`Dialogue`); and `vehicle`
  (`Vehicle`).
- **Scope-local DAG.** Dependency edges (`depends_on`) must reference live handles owned
  by the same `OwnerScope`, are bounded per handle (`16` default), and reject cycles.
  Default quotas are `per_owner = 1024` and `global = 16_384`.
- **Uniform lookup and release.** Every `get` and `release` verifies `owner` (including
  session, generation, and tier) and `kind`. Stale, foreign, zero, or kind-mismatched
  handles all return `ErrorCode::NotFound`. `release` cascades to all dependent handles
  owned by the same scope, tearing down dependents before prerequisites with descending
  token tie-breaks.
- **Call transactions.** Each guest `init`, gameplay callback, or visual tick opens a
  transaction on `ScopeState`. Mutations are visible to subsequent calls within the same
  turn, publish `ScopeEvent`s to the installed `ScopeAdapter` on clean return, and roll
  back completely on trap, error, or unwind.
- **Host-owned retirement.** `retire_owner` rolls back any open transaction, marks the
  `OwnerScope` retired (idempotent; subsequent producer calls return `ScopeError::Retired`),
  removes all layers and handles in reverse-dependency order, and emits
  `ScopeEvent::OwnerRetired`. Every lifecycle exit routes through this path:
  - `Host::unload` / `Host::unload_in_game` (`RetireReason::Unload`),
  - hot reload (`RetireReason::Reload`),
  - gameplay trap (`RetireReason::GameplayTrap` — retires both gameplay and visual scopes),
  - visual fault / epoch timeout (`RetireReason::VisualFault` — visual scope only),
  - memory-driven visual eviction (`RetireReason::VisualEviction` — visual scope only),
  - `Host::shutdown` / `shutdown_in_game` (`RetireReason::Shutdown`),
  - failed initialization (`RetireReason::InitFailed`),
  - save restore (`RetireReason::Restore` — stages full validation before mutating any
    store, then advances `SessionEpoch` and rebinds running stores to fresh owners),
  - `TierScope` drop backstop (`RetireReason::Dropped`) when a host is dropped directly.

---

## 5. Two-Way Parity: Rust SDK and Luau [design]

Every `0.2` capability ships across both front ends over the same host path and is
verified by identical domain traces (`Rust` ≡ `Luau`).

- **Rust SDK (`crates/nvforever-codemod`).** Root exports (`API_VERSION = "0.1"`,
  `CodeMod`, `export_codemod!`, `wit/`, hook codecs) remain untouched. `nvforever_codemod::v02`
  binds `wit-v02` (`rust-sdk-v02`), exposes `v02::API_VERSION = "0.2"`, `CodeModV02`,
  `export_codemod_v02!`, `BlendMode`, `HandleKind`, `LayerSpec`, `OwnedHandle`,
  `clear_layer`, and `release_handle`.
- **Luau Script Host (`crates/fnv-codemod/luau-host/` -> `assets/luau_host.wasm`).**
  Standalone workspace crate built on `mlua 0.12.3` (vendored Luau) and
  `wit-bindgen = 0.64.0` targeting `wasm32-wasip2` with `wasi-sdk 34.0` and standard Wasm
  exception handling (`try_table`, enabled only on the dedicated script-host Wasmtime
  engine via `config.wasm_exceptions(true)`).
  - Runs with `lua.sandbox(true)`, deterministic `math.random` routed through host
    `random`, and wall-clock/OS/I/O globals removed.
  - Exposes all `0.1` globals/modules and callbacks (`on_init`, `on_event`, `on_call`,
    `on_hook`, `on_config_changed`), plus `mod_scope.{clear_layer, release_handle, handle,
    token, kind}` strictly when `codemod.api-version() == "0.2"`.
  - Handles are opaque `mlua::UserData` values; host errors return
    `nil, { code = "<wit-kebab-code>", message = "..." }`.
  - Ships `crates/fnv-codemod/assets/nvforever.d.luau` for `luau-lsp` typechecking.

---

## 6. `runtime_forms_v1` Save Envelope (Reserved for Phase 2C) [design]

Phase 2.0 keeps `.nvfsave` binary and JSON codecs unchanged (`crates/fnv-save`). Phase 2C
(`content.define`) will introduce an optional, bounded `runtime_forms_v1` section in the
save body:

- **Namespace keying.** Entries are keyed by `(mod_id, local_key)` with
  `{ kind, logical_id, definition_revision, optional_fallback }` plus scoped reference
  mappings needed to resolve saved world/inventory references back to runtime FormIDs.
- **Separation of identity and definition.** Durable logical identity is persisted
  separately from live definitions and transient overlays. Engine-local runtime FormIDs
  stay disjoint from `FormId::FIRST_DYNAMIC` (`0xFF00_0000`) and clone ranges, are
  restored deterministically before world/inventory/resident deserialization, and are
  never recycled while unresolved references exist.
- **Uninstalled or unapproved mods.** Records whose owning package is absent or
  unapproved resolve to inert tombstones rather than failing the load or colliding with
  another mod's forms.
- **Zero-overhead omission.** Saves with no runtime-defined forms omit `runtime_forms_v1`
  entirely. Transient layers, host `HandleToken`s, and live Bevy/engine handles are never
  serialized.

---

## 7. Phase 2A Contracts: `weather-sky`, `vfx-render`, and `audio-3d` [design]

Phase 2A adds three capability-gated interfaces to `nvforever:api@0.2.0` (`weather-sky`,
`vfx-render`, `audio-3d`), exposed identically across the Rust SDK (`nvforever_codemod::v02`)
and Luau (`weather`, `vfx`, `audio`) strictly when `api = "0.2"`:

- **`weather-sky` (`weather.write`):**
  - `set-weather-layer(spec, patch)`, `clear-weather-layer(name)`, `get-weather-state()`,
    `trigger-lightning(pos, intensity, color)`.
  - Layers fold deterministically onto `SkyState` after `weather_region` + the play sky chain
    (main.rs `add_play_sky_chain`: `fade_cadence -> sync_weather_fog -> sync_weather_visuals ->
    script_weather -> script_sky -> sky_follows_game`) and before `update_sky`,
    `update_clouds`, `FogWriters`, and `reflection_sky` (`rtgi_tint` and
    `rtgi_bounce_multiplier` are folded onto `SkyState::codemod_override` for RTGI
    consumers).
  - `get-weather-state()` and the layers' fold base read the game's weather fade (sky.rs
    `SkyState::prev`, `fade`), the record's length, never the drawn one, which the volumetric
    clouds lengthen by 90 s: a mod sees the same transition, outgoing weather, fog and wind with
    every graphics setting [design, #5492: a graphics setting does not change what scripts see,
    the maintainer's decision of 15 Dec 2026].
  - Empty-layer fast path leaves vanilla sky, fog, clouds, wind, precipitation, and weather
    RNG untouched. Interior and underwater fog ownership are preserved.
  - `trigger-lightning` injects a bounded flash + optional dynamic light without perturbing
    vanilla weather RNG.
- **`vfx-render` (`vfx.draw`):**
  - Per-frame auto-expiring `draw-beam` (capped at `256` beams per mod per frame) and
    retained handles via `set-rope`, `spawn-dynamic-light` / `update-light`,
    `spawn-particle-emitter` / `update-particle-emitter` / `burst-particles`, `spawn-decal`
    (with per-mod cached normalized PNG/DDS textures up to `2048×2048`),
    `spawn-mesh-instance` / `update-mesh-instance`, plus layered `set-post-process-layer` /
    `clear-post-process-layer`.
  - Phase 2A.1 extends `light-spec` and `particle-emitter-spec` with `anchor: vfx-anchor`
    (`world(vec3)` or `bone(ref-id, bone-name, local-offset)` updated jitter-free right
    after `TransformSystems::Propagate`), adds `additive: bool` (`AlphaMode::Add`) and
    `emit-radius: f32` (`0..=1e4` sphere volume emission) on particles, and adds
    `update-particle-emitter` for flicker-free live modulation.
  - Strict host validation enforces finite floats, RGB bounds `[0, 100]`, alpha `[0, 1]`,
    `segments` `1..=64`, `burst-count` `1..=256`, explicit upper bounds (`precipitation`
    density/speed `<= 10.0`, `wind-vector` magnitude `<= 5000.0`, `wind-turbulence <= 10.0`,
    particle velocity `<= 1e5` / gravity `[-1e4, 1e4]` / rate `<= 1000.0` / lifetime `<= 600.0` /
    sizes `<= 1e5` / `emit-radius <= 1e4`, light radius `<= 1e5` / intensity `<= 1e6` / angles
    `<= pi/2` / flicker Hz `<= 120.0` / amplitude `<= 10.0`, beam width & `|sag|` `<= 1e5`,
    mesh scale `(0, 100]`, decal size `<= 1e5` / lifetime `<= 600.0`, audio distances `<= 1e5` /
    fade `<= 600.0`), and package-confined asset paths (`assets/...` with `.dds`/`.png` textures
    and `.glb`/`.gltf` meshes).
  - Phase 2A.1 `spawn-mesh-instance` supports `procedural:box|sphere|cylinder|plane` and
    sandboxed package-local `.glb` / `.gltf` meshes (`engine/nvforever/src/codemod_gltf.rs`;
    see [blender-glb-workflow.md](../codemods/blender-glb-workflow.md) for Blender export,
    `.fbx -> .glb` conversion, and budgets).
  - Post-process layers fold in `post.rs` / `imagespace.rs` with an empty-layer fast path.
- **`audio-3d` (`audio.play`):**
  - `play-sound-2d`, `play-sound-3d`, `attach-sound-to-ref`, `update-sound` (click-free
    live volume, pitch, and optional 3D position modulation across both active sinks and
    pending-decode sounds), `stop-sound`, `set-music-layer`, `clear-music-layer`.
  - Sources accept either vanilla `SOUN` FormIDs or package-confined `.ogg` (Ogg Vorbis) /
    `.wav` files under `assets/...` opened via `Package::read_asset` (`AnchoredDir`).
  - Finished one-shot sound handles (and expired timed decals) report back from the engine
    bridge each frame so `OwnedHandleRegistry` automatically releases them without
    exhausting the `1024`-handle per-mod quota.
  - Music layers arbitrate at `music.rs` cue selection, auto-fading back to live vanilla
    music when cleared and honoring radio ducking.
- **Atomicity and Lifecycle:**
  - All Phase 2A commands and scope clear/release events stage in one chronologically
    ordered stream inside the calling store's transaction, so `mod-scope.clear-layer`
    followed by `set-*-layer` in the same callback applies in exact call order; traps roll
    back both `ScopeState` and all staged actions.
  - `on-shutdown` guards reject new layer upserts and handle allocations with
    `ErrorCode::WrongStage`. `api = "0.1"` Luau guests never expose `script.call`
    or invoke `on-shutdown`.
  - Disabling, reloading (`codemod reload <id>`), trapping, or exiting a session drains
    every active Phase 2A layer, light, beam/rope, particle emitter, decal, cached texture
    or decoded PCM asset, mesh instance, sound, and music layer cleanly.

---

## 8. Phase 2B Contracts: `physics-movement`, `input-camera`, `animations`, `spatial-query`, and `events-v02` [design]

Phase 2B adds five capability-gated interfaces to `nvforever:api@0.2.0`, exposed identically
across the Rust SDK (`nvforever_codemod::v02`) and Luau (`physics`, `input`, `camera`, `anim`,
`spatial`, `events_v02` + `on_event_v02`) strictly when `api = "0.2"`:

- **`physics-movement` (`physics.write`):**
  - Authoritative velocity & impulses (`get-velocity`, `set-velocity`, `add-impulse`) clamped
    in `f64` to `MAX_CHAR_SPEED = 5000.0` u/s so repeated finite impulses never overflow to
    `Inf`/`NaN` in Rapier.
  - Scoped layered movement/physics modifiers (`set-gravity-scale`, `set-air-control`,
    `set-speed-multiplier`, `set-friction-scale`, `set-air-drag`, `set-time-scale` clamped to
    `0.05..=4.0`) with empty-layer fast paths leaving vanilla movement and `sgtm`/Turbo/VATS
    untouched.
  - Bounded spatial probes (`sweep-capsule` radius `<= 500`, height `<= 2000`, length
    `<= 1e5`; `find-ledge` max-height/reach `<= 1000`) and gated `ground-info`.
  - Owned `tether` handles (`attach-tether` in `spring` or `pendulum` mode, `update-tether`,
    `detach-tether`), `apply-radial-impulse` (`linear`/`quadratic` falloff), guarded
    `set-ragdoll` (requires a loaded live NPC body in `PhysState::npcs`), and owned `grab`
    handles (`grab-ref`, `update-grab`, `release-grab`) coordinated with vanilla Grab so they
    never fight over the same body.
- **`input-camera` (`input.bind`):**
  - Dynamic namespaced action registry (`register-action`, `is-pressed`, `just-pressed`,
    `just-released`, `axis`) sitting beside vanilla `Bindings` without stealing vanilla binds,
    preserving user rebind overrides across reload, and emitting synthetic `Released` edges on
    pause/menu/focus loss or owner retirement.
  - Per-frame vanilla control intercept (`consume-control`) cleared after `PlaySet::Activation`
    before `PlaySet::Scripts` and on `OnExit(PlayState::Playing)`.
  - Scoped layered camera modifiers (`set-camera-layer`, `clear-camera-layer`) covering orbit
    distance, pitch clamps, collision-aware local/world offsets, full pose takeover
    (`override-pos`, `look-at`, `lock-player-movement`), cosmetic roll (`±45°`), decaying
    trauma shake, and FOV offset/multiplier with `PreUpdate` base restoration.
- **`animations` (`anim.play`):**
  - Owned `.kf` clip playback (`play-anim`, `stop-anim`) publishing via
    `BlendPlayer::script_layers` in `BoneOverrideSystems::BeforeRecord` using `Arc::ptr_eq`
    identity tracking so vanilla `ActivateAnim` layers are preserved.
  - Owned bone-attached props (`attach-prop-to-bone`) with rig-swap rebinding and owner
    auto-despawn.
  - **Bone-attached prop meshes come from the mod's own package, never the game's
    archives** (#7980). The guest accepts only `assets/....nif` (or a `procedural:` shape;
    `fnv-codemod` `phase2b.rs`, `validate_asset_path`), and the engine
    (`engine/nvforever/src/codemod_anim.rs`, `prop_model`) reads that path from the
    mod's registered package root through `Phase2aBridge::read_mod_asset`, the same
    confinement as `audio-3d` sounds and `.glb` content: the `.nif` extension only, at
    most `MAX_MOD_ASSET_BYTES` (16 MiB), no `..` or other way out of the folder
    (`AnchoredDir`). The bytes are parsed and prepared as a model of the game's archives
    is (`ModelCtx::model_from_bytes`); the textures the mesh names are still looked up in
    the game's data, as a loose mod mesh's are. A model with an animated rig plays its
    idle clip; a static one is spawned as its node tree. Game-archive meshes stay
    refused: a prop is the mod's content, and letting `attach-prop-to-bone` name any game
    mesh would open a second, unconfined read path a mod does not need (a mod can ship
    the mesh it wants). Each (owner, path) is read and prepared once: a missing or broken
    file is warned about once and drawn as a bare node that still follows the bone, and
    is not read again until the mod reloads (a new owner); retiring the owner drops its
    cached meshes.
- **`spatial-query` (`game.read`):**
  - Deterministic batch queries (`actors-in-radius`, `refs-in-radius` up to `256` results
    sorted by `(distance, FormId)`), `find-navmesh-path` (`NavGraph::find_path`),
    `sample-terrain-height` (`Surface::height_at`), `get-biome` (`region_at` + `RegionDef`),
    and gameplay-tier `raycast`.
- **`events-v02` (`events`):**
  - Subscription-gated delivery via optional export `on-event-v02(e: event-v02)` for the 11
    gameplay hooks (`weapon-fire`, `projectile-hit`, `jump`, `reload`, `footstep`, `craft`,
    `lockpick`, `hack`, `crosshair-target`, `weather-tick`, `movement-tick`) plus
    `input-action`, with zero overhead when unsubscribed.
- **Atomicity and Retirement:**
  - Phase 2B commands share the single chronologically ordered `ScopeState` transaction stream
    with Phase 2A commands and `ScopeEvent`s. Traps roll back staged mutations; unload,
    reload, shutdown, save-load, and cell travel retire all owned handles, layers, tethers,
    grabs, animations, props, dynamic actions, and event subscriptions cleanly.

---

## 9. Phase 2B.1 Contracts: `hud-overlay` and `combat-pipeline` [design]

Phase 2B.1 adds two capability-gated interfaces to `nvforever:api@0.2.0` (`hud-overlay` under
`ui.overlay`, and `combat-pipeline` under `combat.write`), plus `radial-select` in `events-v02`,
exposed identically across Rust SDK (`nvforever_codemod::v02`) and Luau (`hud_overlay`/`combat`
and `nvf.hud_overlay`/`nvf.combat`):

- **`hud-overlay` (`ui.overlay`):**
  - Renders a Bevy 2D UI overlay canvas in normalized `0.0..=1.0` screen coordinates (top-left
    origin `(0, 0)` -> bottom-right `(1, 1)`), scaling cleanly across `1280×720`, `1080p`, and
    ultrawide viewports while honoring `HudView.shown` (pause/menus/screenshots).
  - `world-to-screen(pos)` projects Fallout Z-up world coordinates via the live main gameplay
    camera's view-projection snapshot updated after `TransformSystems::Propagate`.
  - Retained/TTL primitives (`draw-rect`/`update-rect`, `draw-bar`/`update-bar`,
    `draw-text`/`update-text`, `draw-icon` for confined `assets/...` `.png`/`.dds` up to
    `2048×2048` with a 64 MiB decoded cache budget, and `draw-radial-menu` for `2..=12`
    interactive wedges firing `events-v02::radial-select`) are bounded at `128` active handles
    per mod and retired automatically on TTL expiry, failed icon decode, `release-handle`,
    reload, or unload.
- **`combat-pipeline` (`combat.write`):**
  - `on-pre-damage(event) -> damage-decision` runs at the authoritative pre-HP-subtraction
    boundary (`engine/nvf-play/src/combat.rs` `hit_actor`) with a zero-overhead fast path when
    unsubscribed. Decisions (`scale` in `[0, 10]`, `flat-delta` in `[-10000, 10000]`, `cancel`,
    `reflect-to-attacker` in `[0, 10000]`) fold deterministically in ascending mod load order.
    Reflected damage executes with `allow_pre_damage = false` so reflection never loops.
  - `spawn-projectile(spec)` spawns up to `64` active projectiles per mod using vanilla `PROJ`
    FormIDs or confined `.glb`/`.gltf`/`procedural:*` meshes, stepped against `PhysWorld`
    ray sweeps with gravity, bounce reflection (`max-bounces <= 16`), homing steering, impact
    damage + radial splash (honoring `on-pre-damage`), brief impact VFX flash, and handle
    reclamation on hit, expiry, or unload.
    A `form(id)` visual is drawn with that `PROJ`'s own model (`MODL`), its +y along the
    flight; a form that is no loaded `PROJ`, a `PROJ` without a model or a model that does
    not load is drawn as the tinted default orb, as is an asset that is neither
    `procedural:*` nor a loadable glTF (`engine/nvforever/src/codemod_projectiles.rs`
    `select_visual`, #7551) [design].

---

## 10. Phase 2C Contracts: `content`, `ai-patrols`, and `dialogue-audio` [design]

Phase 2C adds three capability-gated interfaces to `nvforever:api@0.2.0` (`content` under
`content.define`, `ai-patrols` under `ai.control`, and `dialogue-audio` under
`dialogue.write`), plus `custom-activate` in `events-v02`, `HandleKind::ActivatorPrompt`,
and optional export `on-dialogue-choice(event) -> dialogue-response`, exposed identically
across Rust SDK (`nvforever_codemod::v02`) and Luau (`content`, `ai_patrols`/`ai`,
`dialogue_audio`/`dialogue` + `on_dialogue_choice`) strictly when `api = "0.2"`:

- **`content` (`content.define`):**
  - Durable `(mod_id, content_key)` runtime identities mapped to collision-checked
    engine-local FormIDs in `[0xFE7F_8000, 0xFE80_0000)` (`CODEMOD_RUNTIME_FORM_BASE..CODEMOD_RUNTIME_FORM_END`),
    disjoint from plugin slots `0x00..=0xFD`, `CLONE_BASE`, `COMPILED_BASE`, `TEMP_REF_BASE`,
    `BULLET_SNAP_SOUND_BASE`, `CAMERA_OVERLAY_BASE`, `LAMBDA_BASE`, and `FormId::FIRST_DYNAMIC`.
  - Persisted in `.nvfsave`'s optional `runtime_forms_v1` section (`crates/fnv-save/src/lib.rs`,
    `engine/nvf-play/src/save.rs`, `script.rs`) and restored BEFORE `World::restore` so
    saved references and inventory items rebind deterministically across load-order changes;
    missing/uninstalled mods become inert tombstones (skipping missing refs/items cleanly
    with zero crash or corruption).
  - Zero-overhead interior-mutable runtime overlays (`AtomicBool` fast path) on
    `fnv_sim::FormStore`, `fnv_game::GameData`, and `fnv_combat::CombatForms` supporting
    `define-weapon`, `define-ammo`, `define-armor`, `define-consumable`, `define-misc`,
    `define-perk`, `define-faction`, `define-npc`, `define-world-object` (`.nif`, `.glb`,
    `.gltf`, or `procedural:*`), `spawn-world-ref`, additive `inject-leveled-item` /
    `inject-leveled-actor`, and non-destructive layered `patch-form-layer` / `clear-form-layer`,
    including Base-Object-Swapper-style `.glb`/`.gltf` model swaps (`engine/nvforever/src/codemod_content.rs`).
  - `define-perk` registers a PERK the engine treats as a plugin's (#6540, step 1): the
    game's data holds it (`GameData::perk`, `perk_ids`), so the level-up list offers it
    when it is playable and its least level is 1 or more, the Pip-Boy lists it once
    taken, the perk functions read it, and a script or the console finds it under its
    key where no plugin has that Editor ID. With `clone-from` naming a perk it starts
    from that perk's picture, requirements and effects; without, it has none of the
    three. It leaves the game's data when its mod is retired, and a save loaded with the
    mod off drops the ranks taken (`rebind_runtime_forms_json`). Still open under #6540:
    a picture and requirements of the perk's own, "only in co-op", text in the chosen
    language, effects (entry points) of its own, and ids that agree between co-op
    players.
- **`ai-patrols` (`ai.control`):**
  - Session-owned directive layer (`fnv_ai::Ai::codemod_directives`) arbitrated ahead of
    authored `PACK` resolution while preserving `Agent::package` / `Agent::goal` progress:
    `order-follow`, `order-patrol`, `order-guard`, `order-move-to`, `order-sandbox`,
    `order-attack`, `clear-orders`, `set-companion` (wired into `Companions::mod_companions`
    and `companion_wheel` for mod NPCs without authored topics), layered `set-aggression` /
    `set-confidence`, and bounded `register-encounter-spawner`.
- **`dialogue-audio` (`dialogue.write`):**
  - Programmatic conversation source wired into `DialogueMenu` (`register-dialogue-root`,
    `open-dialogue`, `on-dialogue-choice`) with native `[Speech 50/50]` / `[Science 65]` /
    `[Caps 200]` check badges and red-frame failure styling evaluated authoritatively against
    live player stats/caps.
  - Custom `[E]` world activator prompts (`register-activator-prompt`) wired into
    `activate.rs` firing `events-v02::custom-activate`, plus `say-line` wired into Bevy
    voice playback, subtitles, and 30 Hz PCM amplitude envelope jaw-motion fallback in
    `engine/nvforever/src/lips.rs`.

---

## 11. Phase 2C.1 Contracts: `quests-world`, `rpg-economy`, and `status-effects` [design]

Phase 2C.1 adds three `content.define`-gated interfaces to `nvforever:api@0.2.0`,
plus `terminal-choice`, `effect-tick`, and `effect-end` in `events-v02` and seven
new `HandleKind` variants (`quest`, `map-marker`, `recipe`, `vendor`, `note`,
`terminal`, `status-effect`), exposed identically across Rust SDK (`nvforever_codemod::v02`),
and Luau (`quests_world`, `rpg_economy`, `status_effects`) strictly when `api = "0.2"`:

- **`quests-world` (`content.define`):**
  - `register-quest`, `set-quest-stage`, `set-quest-objective`, and `register-map-marker`
    allocate synthetic engine-local FormIDs in `[0xFE7F_0000, 0xFE7F_4000)` (disjoint from
    plugin slots and `CODEMOD_RUNTIME_FORM_BASE`), wired directly into Pip-Boy
    `DATA -> Quests`, `DATA -> World Map`, live fast-travel, and HUD compass objective/landmark
    pips, with bidirectional bridge-ref resolution via `Phase2cBridge`.
- **`rpg-economy` (`content.define`):**
  - `define-recipe` merges Workbench / Campfire / Reloading Bench recipes additively into
    `GameData`'s interior-mutable runtime overlay (`crafting.rs`) with automatic removal on unload.
  - `register-vendor` & `open-barter` configure custom stock, caps, and timed restocking on
    vanilla or runtime NPCs (reverting services and closing active barter cleanly on unload).
  - `define-note` registers readable text / sandboxed `.wav`/`.ogg` holotape notes in Pip-Boy
    `DATA -> Misc -> Notes`.
  - `open-terminal` & `close-terminal` render a multi-page interactive CRT terminal UI ordered
    explicitly `.after(terminal::draw)` (skipped when a vanilla `TerminalScreen` is open),
    dispatching `events-v02::terminal-choice` and closing cleanly on `close-terminal`,
    `release-handle`, or `OwnerRetired`.
- **`status-effects` (`content.define`):**
  - `define-effect`, `apply-effect`, and `clear-effect` display active timed buffs/debuffs in
    Pip-Boy `STAT -> EFF`, fold non-destructive temporary actor-value deltas without compounding
    (reverting cleanly on expiry/clear/retire), and tick in simulation time to fire
    `events-v02::effect-tick` and `events-v02::effect-end` (`expired | cleared | retired`).
- **`.nvfsave` `codemod_world_v1` Persistence:**
  - Bounded, versioned optional section in `SaveBody` (`crates/fnv-save/src/lib.rs`) persisting
    quest stages/objectives, discovered map markers, and active timed effects; entries for
    uninstalled mods stay as inert tombstones without affecting Pip-Boy, compass, or actor AVs.

---

## 12. Phase 2D Contracts: Unified Rigid-Body `vehicles` (`vehicles.control`) [design]

Phase 2D adds the `vehicles.control`-gated `vehicles` interface to `nvforever:api@0.2.0` and
`vehicle-impact` to `events-v02`, exposed identically across Rust SDK (`nvforever_codemod::v02`)
and Luau (`vehicles`) strictly when `api = "0.2"`:

- **Unified Rapier `0.36.1` Vehicle Physics (`crates/fnv-phys/src/vehicles.rs`):**
  - Runs ONCE per fixed substep inside `PhysWorld::step` (across regular, seated, and noclip
    player branches — zero double-stepping) with dynamic CCD-enabled chassis bodies in the
    synthetic ID range `[0xFE7F_6000, 0xFE7F_7000)`.
  - Supports all four `drive-kind` modes: `wheeled` (`0..=8` wheel raycast suspension,
    combined-traction tire solver, handbrake, anti-roll), `bike` (2-wheel suspension +
    speed-dependent lean-banking gyro), `hover-boat` (4-corner water buoyancy / hover cushion +
    thrust/rudder), and `vtol-aircraft` (collective lift, cyclic pitch/roll/yaw, aerodynamic drag).
  - Bounded `apply-force` / `apply-torque` (converted via `PhysParams::units_per_metre`) and
    per-frame collision impulse draining into `events-v02::vehicle-impact`.
- **Reciprocal Seat Occupancy & Articulated `.glb` Rendering:**
  - `mount-actor` / `dismount-actor` suspend player walking/fall/inertia bookkeeping via
    `PlayerSeat` (`hold` + `game = true`), lock actors to authoritative seat poses, and dismount
    via deterministic `character_spot` clearance candidates (auto-dismounting cleanly on
    handle release, `OwnerRetired`, or reload).
  - Named child nodes inside sandboxed `.glb`/`.gltf` vehicle models are tracked per vehicle
    so `set-part-transform` animates spinning wheels, steering wheels, rotors, and turrets in
    real time atop upright `view_rotation` chassis poses.
- **Persistent Vehicle Trunk & Bounded `.nvfsave` Persistence:**
  - Vehicles declaring `trunk-capacity` allocate a persistent container in `[0xFE7F_7000, 0xFE7F_8000)`
    opened via `open-vehicle-trunk` (closing cleanly on unload) and persisted with vehicle pose
    and trunk item stacks in `.nvfsave` (`codemod_vehicles_v1`, streaming-bounded serde with
    inert tombstones when a mod is uninstalled).

---

## 13. Phase 2D.1 Contracts: AI Vehicle Driving & Rapier Hitch / Tow-Chain / Winch Joints [design]

Phase 2D.1 completes the `0.2` platform by extending `vehicles` (`vehicles.control`), adding
`HandleKind::VehicleJoint` (`vehicle-joint`), and adding `vehicle-ai-arrived` and
`vehicle-joint-broken` to `events-v02`, exposed identically across Rust SDK and Luau
strictly when `api = "0.2"`:

- **Autonomous Vehicle Driving (`ai-drive-to`, `clear-ai-drive`):**
  - Accepts `1..=64` finite world waypoints, `max-speed` in **km/h** (consistent with
    `vehicle-state.speed-kmh`), `loop-route`, `arrival-radius` (game units), and optional
    `cruise-altitude` (for `vtol-aircraft`).
  - Stepped cleanly once per fixed substep inside `PhysWorld::drive_vehicles` (zero
    double-stepping): wheeled/bike/hover-boat vehicles steer proportionally toward the current
    waypoint, modulate throttle/braking for turns and final approach, and emit
    `events-v02::vehicle-ai-arrived` on each waypoint transition (`completed: true` on the final
    non-looping waypoint, then smooth brake hold); `vtol-aircraft` tracks target altitude via
    collective PD lift, yaw-aligns nose toward the waypoint, damps lateral drift, and hovers
    cleanly on arrival.
  - Calling `set-controls` manually clears active AI driving; handle release or `OwnerRetired`
    clears autopilot state cleanly.
- **Rapier Hitch / Tow-Chain / Winch Joints (`attach-vehicle-joint`, `detach-vehicle-joint`, `set-winch-length`):**
  - Strictly isolated via `HandleKind::VehicleJoint` (`VehicleJoint` handles are rejected by
    vehicle-only calls; `Vehicle` handles are rejected by `detach-vehicle-joint` and
    `set-winch-length`).
  - Synchronous validation rejects self-attachment (`vehicle-a == vehicle-b`), zero `world-ref`,
    non-finite values, invalid `rest-length`, and negative `break-force` / `winch-speed`.
  - **`hitch`:** Real Rapier `SphericalJointBuilder` (`contacts_enabled(false)`) connecting
    local anchors converted via `units_per_metre`, snapping when tension exceeds `break-force`
    (`> 0`).
  - **`tow-chain` & `winch`:** Bounded taut-distance spring-damper constraint (pulls only when
    `dist > rest-length`, never pushes when slack; `winch` smoothly reels `rest-length` toward
    the target length at `winch-speed`, clamped `>= 0.0`).
  - Supports both `vehicle <-> vehicle` and `vehicle <-> dynamic world-ref` (resolving
    `Phase2cBridge::resolve_world_ref`); if a target `world-ref` has no dynamic rigid body, either
    coupled endpoint despawns/retires, or `break-force` is exceeded, the Rapier joint is removed
    immediately, `events-v02::vehicle-joint-broken` is emitted, and the joint handle is reclaimed
    via `finished_handles`.
