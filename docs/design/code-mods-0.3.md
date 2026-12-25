# NVForever Code Mods 0.3 — Architecture & Pillar 1 (`coop-net`)

## 1. Overview & Versioning Policy

Code Mods `0.3` (`api = "0.3"`) extends NVForever's sandboxed WebAssembly Component Model platform (`0.1` + `0.2`) into multiplayer synchronization, custom rendering, worldbuilding, and developer tooling while keeping **100% binary and behavioral backward compatibility** with `0.1` and `0.2` mods.

- **Versioning & Stability:**
  - `schemas/codemod/wit/world.wit` (`nvforever:api@0.1.0`) is **frozen** (0 bytes changed).
  - `schemas/codemod/wit-v02/world.wit` (`nvforever:api@0.2.0`) and `schemas/codemod/wit-v03/world.wit` (`nvforever:api@0.3.0`) remain **unstable** until a release the maintainer names and may grow without a version bump until then.
  - `schemas/codemod/wit-v03/world.wit` (`nvforever:api@0.3.0`) includes `nvforever:api/code-mod-host-v02@0.2.0` / `code-mod-v02@0.2.0` and adds `0.3` interfaces cleanly. Its SDK mirror `crates/nvforever-codemod/wit-v03/world.wit` stays byte-identical.
- **Strict API Gating (Defense in Depth):**
  - Compiled `.wasm` components targeting `api = "0.1"` or `api = "0.2"` link against their dedicated linkers (`linker` / `linker_v02`) and cannot import `0.3` interfaces.
  - The bundled Luau script host (`luau_host.wasm`) targets `code-mod-v03` and exposes `0.2` modules only when `api >= "0.2"` and `0.3` modules (`coop_net` / `events_v03` / `world_builder` / `render_fx` / `mod_interop` / `anim_ik` / `ui_menus` / `world_sim`) for API 0.3 or newer.
  - Every `0.3` host function re-checks `self.api >= ApiVersion::V03`, manifest capability approval, gameplay tier, and `!in_hook && !in_shutdown`.

## 2. Pillar 1 (`3A`): Co-op & Multiplayer Mod Sync (`coop-net` over `nvf-coop`)

### Capability & Manifest Digest
- **Permission token:** `net.sync` (requires `api = "0.3"`).
  - Approval label: `"Sync code-mod messages and state in co-op"`.
  - Unlocks `nvforever:api/coop-net@0.3.0` when the local engine has installed the co-op bridge.
- **Events:** `nvforever:api/events-v03@0.3.0` is gated by the existing `events` capability (requires `api = "0.3"`).
- **Deterministic Package Digest:** `Package::package_digest()` computes a SHA-256 over `codemod.toml` and the sorted component/script payload bytes. Peers exchange `(mod_id, version, api, sha256)` in `ManifestHandshake` on lobby join and publish `ModSyncStatus` (`matching`, `missing`, `version-mismatch`) via `get-lobby-status()`.

### WIT `0.3.0` Surface (`coop-net` & `events-v03`)
- **Lobby & Channels:**
  - `get-lobby-status() -> lobby-status`
  - `send-to-peer(peer-id, channel, payload, reliable) -> result<_, error>`
  - `send-to-host(channel, payload, reliable) -> result<_, error>`
  - `broadcast(channel, payload, reliable) -> result<_, error>`
- **Host-Authoritative Replicated KV State:**
  - `set-replicated-state(table-key, entry-key, value) -> result<_, error>` *(host-authoritative; returns `denied` on non-host peers)*
  - `delete-replicated-state(table-key, entry-key) -> result<_, error>` *(host-authoritative)*
  - `get-replicated-state(table-key, entry-key) -> option<list<u8>>`
  - `list-replicated-keys(table-key) -> list<string>`
- **Host-Authoritative Replicated Entities:**
  - `register-replicated-entity(spec) -> result<owned-handle, error>` *(host-authoritative; tracked in `OwnedHandleRegistry` as `HandleKind::ReplicatedEntity`)*
  - `update-replicated-entity(handle, pos, rot, vel, meta) -> result<_, error>`
  - `remove-replicated-entity(handle) -> result<_, error>`
  - `get-replicated-entity(entity-key) -> option<replicated-entity-state>` *(authoritative on host, smoothly `lerp`/`slerp`-interpolated with bounded velocity extrapolation on clients)*
  - `list-replicated-entities() -> list<replicated-entity-state>`
- **Events (`events-v03`):**
  - `net-message`, `replicated-state-changed`, `replicated-entity-updated`, `peer-joined`, `peer-left`.
  - Mod-scoped events (`net-message`, `replicated-state-changed`, `replicated-entity-updated`) are strictly routed only to the matching `mod_id`.

### Security, DoS Budgets & Transport Integration (`nvf-coop`)
- **Wire framing (`engine/nvf-coop/src/codemod_net.rs`):**
  - Reliable items use reserved kind `CODEMOD_REL = 0x60` with bounded chunking/reassembly (`ChunkReassembler`, max 8 concurrent partial streams and 64 KiB buffered per peer) to carry messages up to `8192` bytes over `rel::ITEM_MAX` (1100 bytes).
  - Unreliable datagrams use `Msg::CodemodUnreliable` (wire tag `45`, max `1350` bytes) with dedicated `Guard` rate limiting (`Kind::CodemodUnreliable`).
  - When no `net.sync` mods are loaded, the bridge sends no Code Mod packets.
    All lobbies require negotiated feature 6661 revision 1 for reliable kind 0x60 and unreliable tag 45. A missing or mismatched declaration rejects the join before gameplay.
- **Anti-spoofing & Host Authority:**
  - The host transport always stamps authoritative `sender_peer` from the authenticated peer ID, ignoring any guest-supplied sender field.
  - Guests cannot mutate replicated state or entities; both guest API calls (`denied`) and forged wire packets (`StateSet`/`StateDelete`/`EntityUpdate`/`EntityRemove`/`ModRetired` from non-host peers) are rejected.
- **Budgets & Cleanup:**
  - Reliable payload `<= 8192` B, unreliable `<= 1200` B, keys `<= 64` printable non-whitespace ASCII bytes, replicated state `<= 256` entries/mod (`<= 4096` B/value), replicated entities `<= 128`/mod (`meta <= 2048` B).
  - Per-mod token-bucket rate limiter (`<= 64` msgs/s, `<= 65_536` bytes/s) rejects floods cleanly without disconnecting vanilla co-op.
  - All mutations stage in `ScopeState` (rolling back on guest trap) and cleanly retire on `OwnerRetired` / reload / disconnect (broadcasting `ModRetired` so peers remove retired state and entities).

## 3. Pillar 2 (`3B`): World Builder (`world-builder`)

### Capability & Synthetic FormID Ranges
- **Permission token:** `world.build` (requires `api = "0.3"`).
  - Approval label: `"Build interior cells, door portals, navmesh regions, and terrain sculpts"`.
  - Unlocks `nvforever:api/world-builder@0.3.0`.
- **Events:** extends `nvforever:api/events-v03@0.3.0` with `portal-traversed(portal-handle, actor, dst-cell)` (gated by `events` + `api = "0.3"`).
- **Collision-free synthetic FormID windows** (all strictly below `LAMBDA_BASE = 0xFE80_0000`, disjoint from Phase 2C `CODEMOD_RUNTIME_FORM` `0xFE7F_8000..0xFE7F_B000` with compile-time assertions):
  - Zero-ESP interior cells: `0xFE7F_B000..0xFE7F_C000`
  - Zero-ESP door portals: `0xFE7F_C000..0xFE7F_D000`
  - Runtime navmesh regions: `0xFE7F_D000..0xFE7F_E000`
  - Terrain sculpt static ground colliders: `0xFE7F_E000..0xFE7F_F000`

### WIT `0.3.0` Surface (`world-builder`)
- **Zero-ESP Interior Cells (`HandleKind::InteriorCell`, `<= 16`/mod):**
  - `define-interior-cell(spec) -> result<owned-handle, error>`: defines a synthetic interior cell with bounds, ambient color/intensity, fog color/near/far, optional ambient audio (`&[".wav", ".ogg"]`), default spawn, optional `.glb`/`.gltf` shell (`&[".glb", ".gltf"]`), and fast-travel flag.
  - Entering a Zero-ESP interior loads its `.glb` shell via the sandboxed `codemod_gltf` loader, installs a static Rapier floor collider before `arrive_player`, and applies its custom `CellLighting` + fog to `SkyState`.
  - **Safe player return:** if a mod unloads or reloads (`OwnerRetired`) while the player is inside one of its Zero-ESP interior cells, `Phase3bBridge` immediately emits a `Travel` returning the player to their saved exterior position on valid ground.
- **`[E]` Door Portals (`HandleKind::DoorPortal`, `<= 64`/mod):**
  - `register-door-portal(spec) -> result<owned-handle, error>`: wires into `activate.rs` so targeting or approaching the portal (or its `src-ref`) shows `[E] <prompt-text>`, transitions cleanly between exterior and Zero-ESP interiors (or between interior cells), and emits `events-v03::portal-traversed`.
  - `teleport-to-interior(cell-key, pos, yaw)` and `exit-interior()` provide scripted/test transitions.
- **Runtime Local Navmesh Baking (`HandleKind::NavmeshRegion`, `<= 16`/mod, `<= 4096` tris/region):**
  - `bake-navmesh-region(spec) -> result<owned-handle, error>` & `clear-navmesh-region(handle)`: combines explicit walkable `navmesh-quad` surfaces with automatic upward-facing walkable triangle extraction (`normal.z >= 0.65`) from `.glb` interior shells in bounds, builds shared-edge adjacency + same-space seam portals via `NavGraph::upsert_runtime_region`, and removes cleanly via `NavGraph::remove_runtime_region` without shifting vanilla triangle indices.
- **Scoped Layered Terrain Sculpting (`<= 32` layers/mod):**
  - `set-terrain-sculpt-layer(layer, spec)` (`raise | lower | flatten | smooth`, radius clamped `16..=2048`, delta clamped `-512..=512`, falloff `0..=1`, optional `splat-color`) & `clear-terrain-sculpt-layer(layer)`.
  - Folds deterministically in ascending `(mod_id, layer)` order into `spatial.sample-terrain-height`, renders a conforming sculpted ground pad + static Rapier trimesh collider patch in exterior cells, and 100% auto-reverts on clear or `OwnerRetired` with zero permanent terrain/save corruption.

## 4. Pillar 3 (`3C`): Render FX (`render-fx`)

### Capability & Handle Isolation
- **Permission tokens [design]:** `render.rtt` for RTT cameras and bindings;
  `render.material` for material overrides (both require at least `api = "0.3"`).
- [design, #7469] `render.shader` requires `api = "0.3.1"` and explicit consent.
  Neither camera nor material access implies it. The WIT ABI stays at 0.3.0.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::Render`):**
  - `HandleKind::RenderCamera` (`<= 4`/mod, `<= 6` global)
  - `HandleKind::HudRtt` (`<= 4`/mod; registered with a dependency on its parent `RenderCamera` so `destroy-render-camera` cascades HUD cleanup automatically)
  - Cross-subkind and cross-owner handle misuse is rejected deterministically; engine-side failures reclaim handles via `report_finished_handle` -> `drain_finished_handles()`.

### WIT `0.3.0` Surface (`render-fx`)
- [design, #7469] Register a fragment function `mod_post(uv: vec2f, scene: vec4f, u: ModPostUniforms) -> vec4f`.
  See `examples/codemods/depth-visor` for the Luau API, depth and view-ray helpers.
  Registration checks both depth variants and returns an error before reserving a key or handle
  if either fails. Only Naga writer output reaches the main camera. Update up to 32 finite
  parameters or disable the pass by handle; remove it to release the slot (four globally).
- [design] Use literal integer loops like `for (var i=0u; i<16u; i++)`. Calls and loops
  multiply cost; each depth helper counts as two texture operations. Settings → Code Mods →
  Shader budget controls new admissions (defaults: 64 trips, 64 texture operations, 1024
  statements, 2048 expressions). Structural limits and permissions do not scale.
  Bounded loops and adjustable ranges require owner approval. Under the
  [2026-12-11 owner decision in #7284](https://github.com/LootJunkieAzza/NVForever/pull/7284#issuecomment-7629697594),
  any change to shader admission limits requires a new owner decision.
- **Secondary Render-to-Texture (RTT) Cameras:**
  - `create-render-camera(spec)` (`camera-key`, `pos`, `rot`, `fov-deg` `15..=120`, `width`/`height` `64..=512`, `update-hz` `1..=60`), `update-render-camera(...)`, `bind-render-camera-to-hud(cam, rect)`, `bind-render-camera-to-mesh(cam, mesh-handle, part-name)`, `destroy-render-camera(handle)`.
  - Spawns a real Bevy `Camera3d` targeting an `Rgba8UnormSrgb` `Image` (`RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC`), throttled at `update-hz`, wired live to both 2D PiP HUD frames (`CodemodHudRttRoot`) and `.glb`/`procedural:*` mesh materials (restoring original materials on unbind/destroy/retire).
- **Layered PBR Material Overrides (`<= 32` layers/mod):**
  - `set-material-override-layer(layer, spec)` (`target: world-ref | mesh-handle | form | global-wetness`, `roughness-scale`, `metallic-override`, `wetness`, `snow-amount`, `emissive-color`, `emissive-pulse-hz`, `hologram-dissolve`) & `clear-material-override-layer(layer)`.
  - Prefix-scoped under `"render_fx.material"` in `ScopeState` so clearing never touches same-named layers in other subsystems.
  - Snapshots original `StandardMaterial` fields on first override and folds active sorted layers from the unpatched baseline (never compounding across frames/re-folds), restoring exact original materials on clear or `OwnerRetired`.

## 5. Pillar 4 (`3D`): Mod-to-Mod Public Interop & Framework Ecosystem (`mod-interop`)

### Capabilities & Semantic-Versioned Dependencies
- **Permission tokens (strictly `api = "0.3"`):**
  - `interop.export` — `"Export functions and publish interop topics for other code mods"` (`export-function`, `unexport-function`, `publish-topic`).
  - `interop.call` — `"Call exported functions and subscribe to topics from other code mods"` (`subscribe-topic`, `unsubscribe-topic`, `call-mod`, `list-mod-exports`, `list-loaded-mods`).
- **Manifest `[dependencies]`:**
  - Supports string shorthand (`economy-core = "^1.0"`) and detailed tables (`economy-core = { version = "^1.0", optional = true }`), validated for valid mod IDs, no self-dependencies, and semver requirements (`^`, `~`, `>=`, `<=`, `>`, `<`, `=`, `*`, comma-separated AND bounds).
  - Resolved via Kahn's algorithm with deterministic lexicographical `mod_id` tie-breaking: required and satisfied optional dependencies load and run `on-init` strictly before dependents.
  - Missing/mismatched required dependencies cleanly disable the dependent (and transitively its dependents); cycles (including cycles through satisfied optional deps) are cleanly rejected without panicking or blocking unrelated healthy mods.
  - Offline graph validation is exposed via `fnvtool codemod check-graph`.

### WIT `0.3.0` Surface (`mod-interop`, `events-v03`, `on-interop-call`)
- **Public Function Registry & Synchronous RPC:**
  - `export-function(fn-name, schema-hint)` (`<= 64` B ASCII key, `<= 256` B hint, `<= 32` exports/mod; idempotent update does not double-count quota), `unexport-function(fn-name)`, `list-mod-exports(target-mod-id)`, `list-loaded-mods()`.
  - `call-mod(target-mod-id, fn-name, payload)` (`<= 8192` B request & return; `<= 128` calls/s & `<= 262_144` B/s per caller) invokes the callee's `on-interop-call` export synchronously across language boundaries (`Rust <-> Luau`) through `Bridge::request` with zero `unsafe`.
- **Pub-Sub Topic Bus:**
  - `publish-topic(topic, payload)` (`<= 64` B key, `<= 8192` B payload, `<= 64` msgs/s & `<= 65_536` B/s per publisher; bounded pending queue `<= 1024`), `subscribe-topic(publisher-mod-id, topic)` (`<= 64` subscriptions/mod, idempotent), `unsubscribe-topic(publisher-mod-id, topic)`.
  - Delivered via `events-v03::interop-topic` strictly to subscribed API `0.3` mods holding `events` + `interop.call` (never leaked to unsubscribed mods).

### Re-Entrancy, Fuel Carving & Isolation Guarantees
- **Call-stack cycle & depth enforcement:** rejects self-calls (`A -> A`), mutual recursion (`A -> B -> A`), and chains exceeding `MAX_INTEROP_CALL_DEPTH = 8`, as well as calls during `in_hook` or `in_shutdown`.
- **Fuel carving:** `call-mod` carves remaining fuel from the caller's `Store` into the callee's `Store` (capped at `CALL_FUEL`) and returns unused fuel after the callee finishes, preventing turn-fuel amplification across nested chains.
- **Transactional rollback & trap containment:** callee `Err` or oversized return rolls back only the callee's staged `ScopeState` mutations while keeping the callee alive; callee traps/OOFs retire only the callee and return `Err` to the caller without crashing the caller or engine.
- **Full `OwnerRetired` cleanup:** unloading, reloading, or trapping a mod removes all its exported functions, topic subscriptions, queued deliveries, and rate-limiter buckets.

## 6. Pillar 5 (`3E`): Skinned glTF Rigs, Procedural IK & Active Ragdolls (`anim-ik`)

### Capability & Handle Isolation
- **Permission token:** `anim.rig` (requires `api = "0.3"`).
  - Approval label: `"Load skinned glTF rigs, procedural IK targets, and active physics ragdoll blends"`.
  - Unlocks `nvforever:api/anim-ik@0.3.0`.
- **Owned handle kind (`OwnedHandleRegistry`, `CleanupDomain::Animation`):**
  - `HandleKind::SkinnedRig` (`<= 16`/mod, `<= 64` global).
  - Engine-side `.glb`/`.gltf` load failures reclaim handles via `Phase3eBridge::report_finished_handle` -> `drain_finished_handles()`.
  - `0.1` and `0.2` WIT contracts remain untouched; `anim_ik` never leaks to `api = "0.1"` or `api = "0.2"` guests.

### Skinned & Animated `.glb`/`.gltf` Rigs (`codemod_gltf.rs` + `codemod_anim_ik.rs`)
- Extends the sandboxed glTF 2.0 loader with strict budgets (`MAX_GLTF_SKINS = 16`, `MAX_GLTF_JOINTS = 128`/skin, `MAX_GLTF_ANIMATIONS = 32`, `MAX_GLTF_ANIM_CHANNELS = 256`, `MAX_GLTF_KEYFRAMES = 16_384`), parsing `skins` (`joints`, `inverseBindMatrices` `MAT4`/`f32`, `skeleton`), bounds-checked `JOINTS_0` (`u8`/`u16`), re-normalized `WEIGHTS_0`, and `animations` (`STEP`, `LINEAR`, `CUBICSPLINE` with monotonic non-decreasing timestamps).
- Spawns real Bevy `SkinnedMesh` + `SkinnedMeshInverseBindposes` + `DynamicSkinnedMeshBounds` hierarchies upright in NVForever's `+Z`-up world space via conjugated root transforms.
- **WIT surface:** `spawn-skinned-rig`, `set-rig-transform`, `play-rig-clip` (multi-clip blend trees up to `4` simultaneous active layers per rig with smooth weight ramps and shortest-arc quaternion slerp), `stop-rig-clip`, `set-rig-joint-override`, `clear-rig-joint-override`, `destroy-skinned-rig`.

### Procedural 2-Bone & FABRIK IK + Active Physics-Blended Ragdolls
- **Procedural IK (`<= 32` layers/mod, prefix-scoped `"anim_ik.ik"` in `ScopeState`):**
  - `set-ik-target`, `clear-ik-target`, `clear-all-ik-targets` supporting both `ik-subject::actor(world-ref)` (resolved via `Phase2cBridge::resolve_world_ref` so vanilla & Zero-ESP actors work) and `ik-subject::rig(owned-handle)`.
  - Analytical law-of-cosines `solve_two_bone_ik` and iterative segment-length-preserving `solve_fabrik_ik` (zero-NaN guards on degenerate/unreachable targets), layered cleanly through `BoneOverrides` (`BoneOverrideSystems::BeforeRecord` / `Visual`) on living actor `Bip01` skeletons and applied in-frame after clip evaluation on `.glb` rigs.
- **Active Physics-Blended Ragdolls (`<= 32` layers/mod, prefix-scoped `"anim_ik.ragdoll"` in `ScopeState`):**
  - `set-active-ragdoll`, `impulse-active-ragdoll`, `clear-active-ragdoll` driving per-actor, per-bone-group (`upper-body`, `head`, `left-arm`, `right-arm`, `torso`, `full-body`) substepped semi-implicit Euler spring-damper deflections excited by both explicit impulses and combat `ActorPush` hits, blended via `BoneOverrides` without disturbing vanilla death `ragdoll.rs` (`Without<Corpse>`).
  - Full `OwnerRetired` / `RetireReason::Restore` cleanup reverts all rigs, IK layers, and active ragdoll overrides with zero residual drift.
- **Showcase:** `examples/codemods/automaton-rig-showcase/` (`assets/automaton.glb`, 9-joint skinned & animated robot blending `idle_sway` + `arm_wave`, live 2-bone IK right arm reaching toward a glowing beacon, active ragdoll spring-damper, and 2D HUD telemetry).

## 7. Pillar 6 (`3F`): Full Interactive UI Framework (`ui-menus`)

### Capability & Handle Isolation
- **Permission token:** `ui.menus` (requires `api = "0.3"`).
  - Approval label: `"Open interactive custom UI panels, controls, inventory grids, and 3D model previews"`.
  - Unlocks `nvforever:api/ui-menus@0.3.0`.
- **Owned handle kind (`OwnedHandleRegistry`, `CleanupDomain::Ui`):**
  - `HandleKind::UiPanel` (`<= 8`/mod, `<= 16` global), with `<= 128` retained widgets/panel (idempotent `upsert-widget` updates never double-count) and `<= 2` `preview-3d` viewports/panel (`<= 4` global).
  - Frozen `0.1` and `0.2` WIT contracts remain untouched; `ui_menus` / `nvforever.uiMenus` never leak to `api = "0.1"` or `api = "0.2"` guests.

### WIT `0.3.0` Surface (`ui-menus` & `events-v03::ui-menu`)
- **Panel & Widget Lifecycle:** `create-panel`, `set-panel-visible`, `upsert-widget`, `remove-widget`, `set-widget-value`, `destroy-panel`.
- **Retained Widget Set:** `label`, `tabs` (automatically filtering child widgets carrying `parent-tab: Some(i)`), `button`, `slider`, `toggle`, `text-input` (keyboard editing with `max-len` clamp), `scroll-list` (mouse wheel & keyboard scrollable), `inventory-grid` (mouse click-drag-drop and gamepad pick/move/drop), and `preview-3d` (sandboxed `.glb`/`.gltf` turntable viewport).
- **Events (`events-v03::ui-menu`):** delivers `clicked`, `tab-changed`, `slider-changed`, `toggle-changed`, `text-changed`, `text-submitted`, `list-selected`, `grid-dropped`, and `panel-closed` strictly to the owning `mod_id` (gated by `events` + `ui.menus` + API 0.3 or 0.3.1 + `events_v03_mask`).

### Engine Renderer, Modal Input Capture & Isolated 3D Previews (`codemod_ui_menus.rs`)
- **Pure Bevy UI Flex/Grid Renderer:** renders responsive `FlexColumn`, `FlexRow`, and `Grid` panels on `GlobalZIndex(260)` with mouse, keyboard (`Tab`/`Arrow`/`Enter`/`Space`/`Escape`), and gamepad (`D-Pad`/`South`/`East`/`LB`/`RB`) navigation and focus outlines.
- **Safe Modal Cursor & Input Capture:** `CodemodUiMenusState::has_modal_open()` syncs lock-free into `Phase3fBridge::has_modal_open()`, unlocking cursor grab and blocking gameplay movement/look in `player.rs` while a modal panel is visible, and 100% restoring cursor grab and controls on close, hide, destroy, or `OwnerRetired`.
- **Isolated `preview-3d` Viewports:** each active 3D preview allocates a dedicated unused `RenderLayers` layer (`5`, `6`, `24`, `27`) with off-world turntable stage, bounding-box auto-framing, dedicated preview studio lights, and an `Rgba8UnormSrgb` `ImageRenderTarget` displayed via `ImageNode` (full entity/camera/light/image cleanup on remove/destroy/`OwnerRetired`).
- **Showcase:** `examples/codemods/cyberware-loadout-ui/` (`assets/cyberware_core.glb` metallic titanium/cyan/amber neuro-core turntable, `Loadout | Implants | Diagnostics` tabs, live slider, toggle, text input, scrollable implant list, and `4x2` drag-and-drop inventory grid).

## 8. Pillar 8 (`3H`): Off-Screen World Simulation (`A-Life`) & Spatial Acoustic Reverb (`world-sim`)

### Capability & Handle Isolation
- **Permission token:** `world.sim` (requires `api = "0.3"`).
  - Approval label: `"Run off-screen A-Life simulation agents and spatial audio reverb/occlusion zones"`.
  - Unlocks `nvforever:api/world-sim@0.3.0`.
- **Owned handle kind (`OwnedHandleRegistry`, `CleanupDomain::Gameplay`):**
  - `HandleKind::SimAgent` (`<= 64`/mod, `<= 256` global), strict owner isolation, unique ASCII `agent-key` per mod (same-tick unregister + re-register safe), `drain_finished_handles()`, trap rollback, and full `OwnerRetired` / `RetireReason::Restore` cleanup.
- **Prefix-scoped Reverb Zones (`REVERB_LAYER_TARGET_PREFIX = "world_sim.reverb"`):**
  - `<= 32` zones/mod, `<= 64` global (idempotent layer updates do not double-count), staged in `ScopeState` with trap rollback and automatic vanilla restoration on clear or `OwnerRetired`.
- Frozen `0.1` and `0.2` WIT contracts remain untouched; `world_sim` / `nvforever.worldSim` never leak to `api = "0.1"` or `api = "0.2"` guests.

### Off-Screen A-Life Simulation Scheduler (`codemod_p3h.rs` + `codemod_world_sim.rs`)
- **WIT surface:** `register-sim-agent`, `update-sim-agent`, `get-sim-agent`, `list-sim-agents`, `unregister-sim-agent` (`caravan | squad | creature | vehicle | economy-node`; `virtual-offscreen | materialized-online`).
- **Deterministic Off-Screen Stepping:** advances agents along waypoint routes (`<= 32` finite `vec3`s, `speed` `0..=2000`, `dt.min(0.25)` clamped) even in unloaded exterior cells miles from the player, emitting `events-v03::sim-agent-tick` on `tick-interval-secs` (`0.1..=60.0`) under per-mod (`<= 16`/frame) and global (`<= 64`/frame) event budgets.
- **Streaming Hysteresis:** requires `stream-out-radius >= stream-in-radius + 128.0`. Entering `stream-in-radius` in the matching worldspace transitions `virtual-offscreen -> materialized-online`, spawns a grounded in-world visual entity, and emits `events-v03::sim-agent-materialized`; leaving `stream-out-radius` (or entering an interior) cleanly despawns the visual entity, preserves exact position/waypoint/payload state, and emits `events-v03::sim-agent-dematerialized`.
- **Events (`events-v03`):** `sim-agent-tick`, `sim-agent-materialized`, `sim-agent-dematerialized` are routed strictly to the owning `mod_id` when API 0.3 or 0.3.1 + `events` + `world.sim` + `events_v03_mask` bit set.

### Spatial Acoustic Reverb & Occlusion Zones (`reverb.rs` + `sound_cover.rs`)
- **WIT surface:** `set-reverb-zone`, `clear-reverb-zone`, `clear-all-reverb-zones`, `get-active-reverb-zone` (`box | sphere`; 13 I3DL2 presets mapped directly onto `nvf_play::reverb::PRESETS`).
- **Real Engine Audio Integration:** evaluates listener eye position each frame across box/sphere zones with smooth `fade-distance` (`0..=1024`) blending and deterministic `(priority DESC, mod_id ASC, layer ASC)` tie-breaking, applying the winning I3DL2 `Preset` + `wet_scale * blend_factor` gain scaling to `RoomReverb` / `Sfx` (in both interiors and exteriors) and blending `occlusion_boost * blend_factor` into `SoundCover`.
- **Exact Vanilla Restoration:** leaving all zones, clearing zones, or retiring the owning mod restores the exact vanilla `XCAS` `RoomReverb` preset, `room_reverb_wet_scale = 1.0`, and `SoundCover::mod_occlusion_boost = 0.0` (zero change when no mod reverb zones exist).
- **Showcase:** `examples/codemods/mojave-alife-caravan/` (3 live A-Life agents with an auto-materializing Merchant Convoy on the starting road, off-screen Ridge Scout Patrol & Supply Runner Convoy, live `canyon_basin` I3DL2 reverb zone, and real-time HUD telemetry).

## 9. Pillar 7 (`3G`): Live Mod DevTools, `bevy_egui` `F8` Inspector & `<100 ms` Hot-Reload (`dev-tools`)

### Engine Dev Mode (`--codemod-dev`) & `<100 ms` Hot-Reload Preserving Session + Storage
- **CLI & Env Flags:** `--codemod-dev` (`NVF_CODEMOD_DEV=1`) enables live file-watching hot-reload and the sandboxed REPL; `--codemod-dev-open` (`NVF_CODEMOD_DEV_OPEN=1`) and `NVF_CODEMOD_DEV_GIZMOS=all` provide automated live-capture aids when developer mode is enabled.
- **Zero-Dep File Watcher (`CodemodDevWatcher`):** polls active loaded mod folders (`codemod.toml`, `.luau`, `.lua`, `.wasm`) every `40 ms` with `50 ms` debounce on `(mtime, size)` changes.
- **Session- & Storage-Preserving Reload (`reload_in_game_timed` + `reload_with_dependents`):**
  - Reloads the modified mod (plus any `3D` dependent mods in deterministic topological load order) without restarting the game or reloading a save.
  - Snapshots persistent `ModStorage` KV entries & RNG state before retiring the old generation (`RetireReason::Reload`) and restores them directly into the new generation, ensuring zero duplicate handles, modifier layers, HUD panels, or sim agents.
  - **Fault-safe recovery:** syntax or init errors are reported cleanly in red in the DevTools panel and log ring buffer without crashing the game, and saving a valid edit automatically recovers with storage intact.

### Refresh: changes made outside the game (#8186) [design]
File edits of a loaded mod reload as above. Everything else done outside the running game (a mod switched on or off in `codemods.ini`, a package folder replaced by an update, a new or removed package) applies on one press of **Refresh code mods** in the `F8` panel's toolbar, or of the refresh key. Developer mode only; without it nothing is read or changed.

- **What it does:** finds the packages again, re-reads `NVForever.ini`'s switch, `codemods.txt` and `codemods.ini`, makes the plan again and restarts the running session's mods from it, in the plan's order (`Host::restart_plan_in_game`). Every mod restarts, changed or not, so a changed file is read too: saved mod storage carries over as for a reload, while what the mods made while running (quests, markers, orders) goes. Mods are retired from the last of the load order to the first, so a dependent's `on-shutdown` runs while its dependencies are loaded. One mod's failure leaves the others running; the status line and the Logs tab name every mod that was running, or is switched on, and did not start, with the reason. A press without a loaded game is dropped. It is the only path that takes a replaced folder: reload and the file watcher still refuse it.
- **Caches:** what the engine read from mods' `assets/` goes with each mod's retired owner; the prop-mesh cache, remembered failures included, is emptied too.
- **Permissions:** a refresh does not ask again. A mod switched on with any approval on record runs, even when it now asks for more; a mod that is off, or was never approved, stays off. The approval on disk is not rewritten, so a later start asks as usual.
- **Key:** none by default. `Refresh_Key=<Controls-page name>` under `[CodeMods]` of `codemods.ini`; a game control bound to the same key wins, and a value that is not a key is logged and ignored. `F8` opens the panel and cannot be it. The key does nothing while the console is open or a text field has the keyboard. The developer rows (`Developer_Mode`, `Developer_Notice_Seen`, `Refresh_Key`, `File_Reload`) hold a `_`, which no mod ID can.
- **Launcher:** the Code Mods page's "Developer mode" box makes Play pass `--codemod-dev`; "Developer options…" sets the refresh key and "Reload when files change" (`File_Reload=0` stops the file watcher). The first tick opens those options; starting the game with `--codemod-dev` by hand skips that pop-up.
- **Limits:** a package that arrives in `Data` or in a mod layer during the game is found at the next start (the file index is made at start-up); packages in the home's `codemods/` are found at once. A mod's menu XML is read again at the next load, as for a switch in the pause menu.

### In-Game Code Mod Inspector (`tool_panel.rs` + `codemod_devtools.rs`)
- **Developer shortcut [design]:** DevTools registers only in developer mode. `F8` toggles the panel when no game control is bound to that key.
- **Built directly on `tool_panel.rs` (`bevy_egui 0.43.1`, `"nvf"` bundled font):** extends `ToolPanel` with multi-owner coordination (`open` + `spike_open` + `devtools_open` via `any_open()`) and `is_ready()`, preserving the zero-cost-when-closed `PrimaryEguiContext` invariant and `drop_stale_view` render-world cleanup (`0` stale `EguiCameraView` warnings) while sharing the toolkit with the Visual Preset Editor.
- **Safe Modal Input Isolation (`Phase3gBridge::is_devtools_open()`):** unlocks cursor grab and isolates movement, mouse look, weapon fire/aim, Pip-Boy (`flashlight.rs`), and vanilla Pause (`Escape` closes `F8` DevTools first without opening Pause); closing DevTools 100% restores gameplay controls.
- **5 Live Inspector Tabs inside `Code Mod DevTools`:**
  1. **`Profiler`:** real-time per-mod table (`mod_id`, `version`, `api`, `runtime`, `ACTIVE`/`FAULTED`/`DISABLED` status, rolling 64-sample `avg_us` & `peak_us`, frame fuel vs `FRAME_FUEL` progress bar, `ticks`, `events`, `faults`, inline `Reload` button) plus top toolbar (`--codemod-dev` status, `Reload All`, last reload latency badge).
  2. **`Registries`:** live read-only inspector for `LayeredModifierRegistry`, `OwnedHandleRegistry` (grouped by `mod_id`, `HandleKind`, `CleanupDomain`), `3D` `ModInterop` exports/subscriptions, and `3H` A-Life sim agents & reverb zones.
  3. **`REPL`:** interactive sandboxed Luau (`mlua`) console via the script-host internal `eval-repl` export (zero changes to the `0.1`/`0.2`/`0.3` WIT contracts). Strictly gated to `--codemod-dev`, bounded by `REPL_FUEL_BUDGET = 500_000` (infinite loops trap cleanly in milliseconds) and `REPL_MAX_OUTPUT_BYTES = 4096`.
  4. **`Gizmos`:** 5 independent 3D wireframe debug overlays via Bevy `Gizmos` (all `false` by default -> `0` runtime cost when disabled): `Raycasts`, `Capsules & Agents`, `Tethers & Joints`, `Navmesh Regions`, and `Triggers & Reverb Zones`.
  5. **`Logs`:** bounded ring buffer (`<= 256` entries) of codemod logs, hot-reload timings, and fault diagnostics with severity filter & `Clear`.

## 10. Controller input (`pad-input`, gated by `input.bind`, #8003)

- **Why.** `input-camera` (0.2) gives four axes a frame (`move-x/y`, `look-x/y`) and
  binds only the face buttons and bumpers. A mod that reads the controller itself (a
  skate or vehicle mod's flick tricks, trigger throttle) needs the triggers, both
  sticks with no dead zone and, above all, the readings between frames: a flick that
  goes out and springs back inside one frame is lost to a once-a-frame read. [design]
- **Where the readings come from.** On Windows the pad backend reads every pad every
  8 ms and reports each changed axis as its own event [documented: gilrs-core 0.6.8,
  `platform/windows_wgi/gamepad.rs`, `EVENT_THREAD_SLEEP_TIME`]; Bevy passes each as a
  `RawGamepadEvent`. `nvf_play::codemod_p2b::RawStickState` keeps each stick's raw
  (x, y) from frame to frame and records one whole reading per axis change, so a poll
  that moved both axes gives two readings, the first with only x moved. At most
  `MAX_STICK_SAMPLES` (32) a stick a frame, the newest kept. [design]
- **Snapshot.** `snapshot_dynamic_input` builds a `PadSnapshot` beside the axes:
  `pad-axis` gives the sticks as the game reads them (`pad::stick`, its dead zones) and
  the triggers' pressure (`LeftTrigger2`/`RightTrigger2`, the highest of the connected
  pads, 0..1); the samples are raw. It is empty unless mod input is allowed (playing,
  not suppressed), the window has focus and the controller is the device in use, the
  same rule as the 0.2 axes. The bridge publishes it with the actions and axes, and
  `pad-input` reads that copy. [design]
- **Why a new interface.** Adding cases to 0.2's `axis-kind` enum would change the
  type every compiled 0.2 guest imports (code-mods.md §11); a new 0.3 interface adds
  imports only mods that use it link. It takes no new token: reading the controller
  is what `input.bind` already grants. Bind names need no WIT change and work on 0.2
  as well (`parse_dynamic_bind`: triggers, D-pad, stick clicks, Start, Back). [design]
- **Luau.** Not yet: the bundled `luau_host.wasm` must be rebuilt with wasi-sdk to
  expose `pad_input`; compiled (Rust) mods have it now. [design]
- **Checked.** Unit tests `pad_bind_names_cover_triggers_dpad_stick_clicks_and_menu_buttons`,
  `raw_stick_readings_are_whole_readings_in_order_and_carry_over_frames`,
  `the_pad_snapshot_is_empty_unless_mod_input_is_allowed_and_focused` (nvf-play) and
  the capability table test (fnv-codemod). Not yet seen in game. [design]

## 11. The player's heading (`player-facing`, gated by `physics.write`, #8074)

**Why.** `physics-movement.set-velocity` lets a mod move the player (the skate mod,
#7302), but only the look input turns the player: a mod that steers with the left
stick and does tricks with the right had no way to face the player along its path.
[design]

**Held, not set.** `hold-facing` lasts one frame: the bridge's command fills
`nvf_play::codemod_p2b::HeldFacing`, and `apply_held_facing` puts it on
`Player::heading` once, after the look input and `control::detach_camera` and before
physics, then takes it. A mod holds the heading by calling every frame; one that stops
(unloaded, failed, or done) can never leave the player stuck facing one way.
`release-facing` drops the frame's hold when the same mod set it (another mod's hold
stays; the latest `hold-facing` of the frame wins and belongs to its mod). The heading is wrapped to 0..2pi; non-finite
values are refused by the host and ignored by the engine. [design]

**Weapon away.** `put-weapon-away` sends one command that clears
`PlayerControl::weapon_out` (and a lowered weapon, a held Ready Item or trigger, the
aim), the same change the Holster Weapon key makes, so the game's holster clip plays.
A mod that takes the player's hands (a board, a vehicle) calls it once and consumes
`Attack` and `ReadyItem` while it needs them. [design]

**Token.** `physics.write`, the token that already moves the player: facing is part
of moving the player, and a new token would ask players to approve the same power
twice. [design]

**Checked.** nvf-play `a_held_facing_turns_the_player_once_and_lapses_unless_renewed`
and the capability table test (fnv-codemod). [design]

## 12. Gameplay to the visual tier (`visual-share`, gated by `visual.bones`, #8088)

**Why.** A mod's gameplay and visual instances share no memory (code-mods.md §6.1;
one instance is #6194), and the visual tier may call no gameplay API, storage
included. A mod that decides a pose in gameplay (the skate mod's crouch, push and
trick) had no way to apply it in `on-visual-tick`. [design]

**Shape.** One byte buffer per mod, shared by its two instances
(`Runtime::visual_shares`, by id): `publish` replaces it from the gameplay tier
(4096 bytes at most, refused on the visual tier and in hooks), `latest` reads it on
either tier. A new gameplay instance (a reload) starts it empty. Bytes, not a record:
the mod picks its encoding, and the host keeps no schema. [design]

**Token.** `visual.bones`: the buffer only reaches the mod's own visual tier, which
that token already grants; a new token would ask players to approve nothing new.
[design]

**Checked.** The capability table test (fnv-codemod) and the skate mod in game, which
poses its rider from it. [design]
