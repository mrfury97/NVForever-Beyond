# NVForever Code Mods 0.4 — Architecture & Gameplay / World Extensions

Status: **unstable (`api = "0.4"`, ZeroVer 0.x line) [design].** Code Mods `0.4`
extends the API `0.3.1` superset alongside the character motion tier
([code-mods-0.4-animation.md](code-mods-0.4-animation.md)).

Tags follow the charter: **[documented]** and **[observed]** cite their source;
**[design]** marks NVForever's own engineering choices, limits, and fallbacks.

## 1. Overview, Versioning & Runtime Policy [design]

- **ZeroVer 0.4 Superset of 0.3.1:** `schemas/codemod/wit-v04/world.wit`
  (`nvforever:api@0.4.0`, mirrored byte-for-byte in
  `crates/nvforever-codemod/wit-v04/world.wit`) includes
  `nvforever:api/code-mod-host-v031@0.3.1` and `code-mod-v031@0.3.1` via checked
  copies under `wit-v04/deps/api-0.3.1` (and `deps/api-0.3.0`, including
  `coop-net` / `net.sync`). `api = "0.1"` remains frozen; `0.2`, `0.3`,
  `0.3.1`, and `0.4` remain unstable until frozen by a named release.
- **Language Support (Luau + Wasm):** All gameplay-tier `0.4` interfaces are
  available to both Rust/WebAssembly components and Luau (`runtime = "luau"`)
  mods. Motion-tier tokens (`anim.pose`, `anim.movement`, `physics.rig`,
  `debug.draw`, `anim.assets`) remain WebAssembly-only per
  [code-mods-0.4-animation.md](code-mods-0.4-animation.md). No JS host exists.
- **Strict §6 Load-Fail & Runtime Gating:** Every `0.4` capability token is
  registered in `crates/fnv-codemod/src/capabilities.rs` with
  `min_api: ApiVersion::V04`. Older manifests (`0.1`–`0.3.1`) requesting a `0.4`
  token fail validation at load time, missing manifest permissions reject
  component imports at preflight, and every host call re-checks API version,
  capability approval, gameplay tier, and `!in_hook && !in_shutdown`.
- **Post-Process Shaders Unchanged:** `render.shader` stays identical to
  `0.3.1` (#7469) with separate consent and Naga-validated WGSL limits; `0.4`
  adds no new WGSL or `Shader::from_wgsl` path.
- **Vanilla-Unchanged Default:** When no `0.4` code mod registers stations,
  weak points, cutscenes, or destructibles, vanilla radio, VATS, camera, and
  prop physics run unchanged.

## 2. Pillar 1 (`audio.radio`): Zero-ESP Radio Stations & Adaptive Music [design]

### Capability, Handles & Limits
- **Permission token:** `audio.radio` (`api = "0.4"`).
  - Approval label: `"Adds Pip-Boy radio stations and adaptive music"`.
  - Unlocks `nvforever:api/radio-audio@0.4.0`.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::Audio`):**
  - `HandleKind::RadioStation` (`MAX_RADIO_STATIONS_PER_MOD = 8`)
  - `HandleKind::MusicStems` (`MAX_MUSIC_STEMS_PER_MOD = 8`)
- **Validation & resource caps (`crates/fnv-codemod/src/phase4b.rs`,
  `engine/nvf-play/src/codemod_p4b.rs`):**
  - Tracks per station: `1..=MAX_RADIO_TRACKS` (`128`); track duration in
    `(0, 7200]` s when specified.
  - Transmitter: finite `position`, `radius` in `(0, 1_000_000]`,
    `static_falloff` in `0..=1`.
  - DJ commentary queue: `MAX_DJ_QUEUE_PER_STATION = 32` pending lines per
    station (oldest dropped if full; `interrupt: true` preempts active playback).
  - Adaptive music stems: `1..=MAX_MUSIC_STEMS` (`8`) uniquely named stems per
    set, stem weight in `0..=1`, volume in `0..=2`, `crossfade_ms <= 30_000`,
    `fade_ms <= 30_000`.
  - Labels: `<= MAX_LABEL_BYTES` (`128` B); subtitles: `<= MAX_SUBTITLE_BYTES`
    (`512` B); asset paths: `<= MAX_ASSET_PATH_BYTES` (`256` B), confined via
    `AnchoredDir` to the mod package (`.ogg` / `.wav`, max
    `MAX_PHASE4B_ASSET_BYTES = 16 MiB`).

### Synthetic Pip-Boy Station ID Isolation (`engine/nvf-play/src/radio.rs`)
- Zero-ESP code-mod stations have no plugin record and no placed reference in
  `SimState::world`. To display them cleanly in Pip-Boy `DATA -> Radio`,
  `Radio::allocate_codemod_station_id` maps each live 64-bit `HandleToken`
  bijectively into a dedicated engine-local UI-only window:
  **`CODEMOD_RADIO_SYNTH_START..CODEMOD_RADIO_SYNTH_END`
  (`0xFE7F_FE00..0xFE80_0000`, 512 slots)**, enforced at compile time to sit
  strictly below `LAMBDA_BASE` (`0xFE80_0000`) and `FormId::FIRST_DYNAMIC`
  (`0xFF00_0000`, created `PlaceAtMe` / co-op stand-in references), above
  `0xFE7F_F000` (`CODEMOD_SCULPT_COLLIDER_FORM_END`) and the `0.4` collider
  sub-windows, and disjoint from plugin indices `0x00..=0xFD` and internal
  receiver keys (`PIPBOY` / `PIPBOY_STATIC` / `TABLE`).
- **Hard isolation invariants:**
  1. `radio::enabled` checks `is_codemod_radio_synth_id(station_ref)` first and
     immediately returns `false` without querying `sim.world.is_enabled`.
  2. Tuning a code-mod station in Pip-Boy `DATA -> Radio` updates only
     `Radio::tuned_codemod_station` and sets `Game::radio.pipboy.on = false`,
     leaving `PipBoyRadio.station` untouched; `radio::play` also rejects or
     clears any synthetic ID in `pip.tune` / `pip.station`.
  3. `RECEIVED_SAVE_HOOK` filters out `is_codemod_radio_synth_id` on save,
     load, and FormID remap so synthetic IDs never leak into vanilla save data.
  4. Retiring or unregistering a station prunes its bijective mapping and
     despawns its live Bevy audio entity automatically.

### WIT Surface (`radio-audio`)
- `register-radio-station(spec) -> result<u64, error>`
- `unregister-radio-station(handle) -> result<bool, error>`
- `queue-radio-dj-line(station, asset, subtitle, interrupt) -> result<_, error>`
- `set-music-stems(spec) -> result<u64, error>`
- `update-music-stem-weights(handle, weights, crossfade-ms) -> result<_, error>`
- `clear-music-stems(handle, fade-ms) -> result<bool, error>`

## 3. Pillar 2A (`combat.vats`): Custom VATS Weak Points [design]

### Capability, Handles & Limits
- **Permission token:** `combat.vats` (`api = "0.4"`).
  - Approval label: `"Adds custom VATS weakpoints"`.
  - Unlocks `nvforever:api/combat-vats@0.4.0`.
- **Owned handle kind:** `HandleKind::VatsPart` (`CleanupDomain::Combat`,
  `MAX_VATS_PARTS_PER_MOD = 64`).
- **Validation bounds:**
  - `target`: `actor-ref(ref-id)`, `vehicle(u64)` (owned `HandleKind::Vehicle`),
    or `rig(u64)` (owned `HandleKind::SkinnedRig`).
  - `hit_radius`: `0.5..=2000.0`; `hit_chance_mod`: `-100.0..=100.0`;
    `damage_mult`: `0.0..=10.0`; `max_hp`: `1.0..=1_000_000.0`; finite
    `local_offset`.

### VATS Plumbing & Weak-Point Rules (`vats_mode.rs`, `combat.rs`)
- Every custom weak point carries its exact handle token in
  `custom_weakpoint: Option<u64>` across `ClassicPart`, `PreviewPart`, queued
  `Spot`, and `Combat::active_vats_weakpoint`. Vanilla body parts always have
  `custom_weakpoint: None`.
- **No name hijacking:** Hit resolution looks up custom weak points strictly by
  their handle token (`resolve_codemod_vats_hit_by_token`), so a custom weak
  point named `"Head"` can never intercept a vanilla `"Head"` VATS shot.
- **Hit chance & condition:** Custom weak-point hit chance starts from the
  target's base VATS chance plus `hit_chance_mod`, clamped to `0.0..=95.0`.
  Condition displays `hp / max_hp.max(1.0)` clamped to `0.0..=1.0`.
- **Damage & destruction:** Hits scale incoming damage by `damage_mult`,
  subtract from weak-point HP, emit `events-v04::vats-part-hit`, and (when
  `destructible` and HP reaches `0`) mark the part destroyed and emit
  `events-v04::vats-part-destroyed`.
- **WIT surface (`combat-vats`):** `register-vats-part`,
  `unregister-vats-part`, `get-vats-part-hp`.

## 4. Pillar 2B (`camera.cinematic`): Cutscene Sequencer [design]

### Capability, Handles & Limits
- **Permission token:** `camera.cinematic` (`api = "0.4"`).
  - Approval label: `"Plays scripted camera cutscenes"`.
  - Unlocks `nvforever:api/camera-cinematic@0.4.0`.
- **Owned handle kind:** `HandleKind::Cutscene` (`CleanupDomain::Input`,
  `MAX_CUTSCENES_PER_MOD = 8`).
- **Validation bounds:**
  - `duration_secs` in `0.05..=3600.0`.
  - `camera_track`: `1..=MAX_CAMERA_KEYFRAMES` (`256`) keyframes with
    monotonically non-decreasing `time_secs` in `0..=duration_secs`,
    `fov_deg` in `15.0..=140.0`, `roll_deg` in `-180.0..=180.0`, finite
    `position` and `look_at`.
  - `actor_cues`: `<= MAX_ACTOR_CUES` (`256`); `subtitles`:
    `<= MAX_SUBTITLE_CUES` (`256`), each with `duration_secs` in `(0, 120]`
    and optional `AnchoredDir`-confined `.ogg`/`.wav` `voice_asset`.
- **State restoration & priority:** Higher `priority` cutscenes win when
  multiple are active. Pressing `Esc` skips a `skippable` cutscene (transition
  to `CutsceneState::Skipped`). Completion, `Esc` skip, `stop-cutscene`, or
  owner retirement (`OwnerRetired`) all release movement locks, letterbox,
  camera override, and body-visibility override cleanly and emit
  `events-v04::cutscene-finished`.
- **WIT surface (`camera-cinematic`):** `play-cutscene`, `stop-cutscene`,
  `cutscene-status`.

## 5. Pillar 3 (`world.destruct`): Destructible Props & Debris [design]

### Capability, Handles & Limits
- **Permission token:** `world.destruct` (`api = "0.4"`).
  - Approval label: `"Makes props destructible with physics debris"`.
  - Unlocks `nvforever:api/world-destruct@0.4.0`.
- **Owned handle kind:** `HandleKind::Destructible` (`CleanupDomain::Physics`,
  `MAX_DESTRUCTIBLES_PER_MOD = 256`).
- **Targets & quotas:**
  - `target`: `world-ref(ref-id)` or `prop-handle(u64)` (owned
    `HandleKind::MeshInstance`).
  - `max_hp` in `1.0..=1_000_000.0`; `fracture-prop` damage in
    `0.0..=1_000_000.0`.
  - `stages`: `<= MAX_FRACTURE_STAGES` (`8`) stages with strictly descending
    `hp_threshold` in `[0, max_hp)`, optional `.glb`/`.gltf`
    `replacement_asset`, optional `.ogg`/`.wav` `sound_asset`, and optional
    `vfx_id`.
  - Debris quotas: `1..=MAX_DEBRIS_CHUNKS_PER_PROP` (`24`) chunks per prop,
    `MAX_ACTIVE_DEBRIS_GLOBAL = 128` active chunks globally, `impulse_scale` in
    `0.0..=100.0`, `lifetime_secs` in `0.25..=60.0`.
- **Visual, physics & navmesh consumer (`engine/nvforever/src/codemod_destruct.rs`):**
  - Stage replacement spawns an `AnchoredDir`-confined glTF mesh at the
    target's live Bevy `Transform` and hides original target visuals, restoring
    them cleanly on unregister or `OwnerRetired`.
  - Debris chunks spawn real dynamic Rapier bodies in `PhysState` and despawn
    on lifetime expiry or owner retirement.
  - Unbreached `prop-handle` targets allocate distinct static Rapier collider
    IDs starting at `DESTRUCT_PROP_COLLIDER_BASE = 0x7E80_0000`. On breach
    (`hp <= 0`), `disable-collision-on-breach` removes the target's Rapier
    collider (`PhysWorld::remove_ref`) and `invalidate-navmesh` removes
    matching runtime navmesh regions (`NavGraph::remove_runtime_region`, match
    margin `64.0` units), emitting `events-v04::prop-stage-changed` /
    `prop-fractured`.
- **WIT surface (`world-destruct`):** `register-destructible`,
  `unregister-destructible`, `fracture-prop`, `get-destructible-hp`.

## 6. Pillar 4 (`vfx.procedural`): Dynamic Textures & Procedural Meshes [design]

### Capability, Handles & Limits
- **Permission token:** `vfx.procedural` (`api = "0.4"`).
  - Approval label: `"Creates procedural textures and runtime triangle meshes"`.
  - Unlocks `nvforever:api/procedural-gfx@0.4.0`.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::Render`):**
  - `HandleKind::DynamicTexture` (`MAX_DYNAMIC_TEXTURES_PER_MOD = 32`)
  - `HandleKind::ProceduralMesh` (`MAX_PROCEDURAL_MESHES_PER_MOD = 64`)
- **Canvas & geometry bounds (`crates/fnv-codemod/src/phase4c_procedural.rs`):**
  - Dynamic RGBA8 texture dimensions: `1..=MAX_DYNAMIC_TEXTURE_DIM` (`2048` px),
    counted against `CodeModAssetBudget` (`codemod-asset-budget` /
    `codemod-gltf-max-texture-mb`).
  - 2D canvas drawing: `<= MAX_CANVAS_OPS_PER_CALL` (`512`) ops per call,
    `<= MAX_CANVAS_OPS_PER_FRAME_PER_MOD` (`2048`) ops/frame/mod,
    `<= MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD` (`16 MiB`) uploaded/frame/mod,
    `<= MAX_BLIT_PIXELS_BYTES` (`4 MiB`) per raw RGBA8 blit, bitmap text
    `<= MAX_BITMAP_TEXT_LEN` (`256`) chars at scale `1..=8`, stroke thickness
    `<= 64` px.
  - Procedural triangle meshes: `<= MAX_PROCEDURAL_VERTICES` (`65_536`)
    vertices, `<= MAX_PROCEDURAL_INDICES` (`196_608`) indices, with finite
    bounds-checked attributes.
  - Target bindings (HUD images, `.glb` mesh materials) snapshot and restore
    original materials/images cleanly on unbind, destroy, or `OwnerRetired`.

## 7. Pillar 5 (`net.localhost`, `net.http`): Opt-In External Bridge [design]

*Maintainer decision (2026-12-15, #8110): `net.http` is allowed behind its
capability token plus per-mod `allow_hosts` approval in `codemods.ini` that
lapses whenever `allow_hosts` changes.*

### Threat Model, Consent Flow & Preflight (§6)
- **Off by default — two-layer opt-in:** Declaring `net.localhost` or `net.http`
  and enabling a mod in Settings -> Code Mods does **not** grant network access.
  Every mod must list exact `host:port` endpoints under `[network].allow_hosts`
  in `codemod.toml` (wildcards, credentials, whitespace, and control characters
  are rejected). In **Settings -> Code Mods**, enabled network mods display a
  separate **`Network access`** row (`Off by default. Allowed hosts: ...`).
  Turning it on opens a confirmation modal listing the exact `Network hosts`
  string.
- **Tamper-evident approval signature (`codemods.ini`):** Confirmed approvals
  are saved under `[CodeModNetworkApproved]` in `codemods.ini` keyed by a
  canonical signature of the mod's `[network].allow_hosts` list. If a mod
  update adds, removes, or alters any entry in `allow_hosts`, the signature no
  longer matches and network access automatically reverts to **Off** until the
  player explicitly approves the updated host list.
- **Cleartext-only transport notice:** The built-in worker supports plain
  `http://` and `ws://` only (`https://` and `wss://` are rejected). Anything a
  mod transmits over `net.http` to a public host travels unencrypted over the
  network; mods must never send secrets or credentials over it.
- **Strict preflight & per-target token separation:**
  - `telemetry-broadcast` (loopback UDP) requires `net.localhost` at load time
    and at runtime.
  - HTTP and WebSocket functions (`http-request`, `ws-connect`, `ws-send`,
    `ws-close`) require **at least one** of `net.localhost` or `net.http` at
    load-time preflight (§6: importing `external-bridge` with neither fails the
    load).
  - At runtime, `net.localhost` permits loopback targets only (rejects LAN and
    public hosts), and `net.http` permits public hosts only (rejects loopback
    and all non-public ranges). A mod that needs both must declare both tokens.

### Limits, Timeouts, Redirects & SSRF / DNS-Rebinding Guards
- **Worker & payload limits (`crates/fnv-codemod/src/phase4c_bridge.rs`):**
  - HTTP/1.1: URL `<= 2048` B, `<= 32` headers (names `<= 128` B ASCII token,
    values `<= 4096` B with CR/LF/NUL rejected), request body `<= 1 MiB`,
    response body `<= 4 MiB`, timeout clamped `250..=30_000` ms (default
    `5_000` ms), `MAX_INFLIGHT_HTTP_PER_MOD = 8`. **Automatic 3xx redirects are
    never followed** (the 3xx response is returned directly to the mod).
  - WebSockets (`HandleKind::WebSocket`, `CleanupDomain::Gameplay`):
    `MAX_OPEN_WS_PER_MOD = 4`, `MAX_WS_MESSAGE_BYTES = 256 KiB`,
    `MAX_WS_OUTBOUND_QUEUE = 64`.
  - Loopback UDP telemetry (`net.localhost` only): channel `<= 64` B, payload
    `<= 8192` B, `MAX_TELEMETRY_PER_SEC_PER_MOD = 120`.
- **Every resolved IP checked before connecting:** DNS resolution runs on the
  background worker and validates **every** returned `SocketAddr` before
  opening the TCP socket, preventing DNS-rebinding TOCTOU.
- **Blocked IP ranges under `net.http` (`is_non_public_ip`):**
  - **IPv4:** `0.0.0.0/8` ("this network"; routes to localhost on Linux),
    `127.0.0.0/8` (loopback), `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`
    (RFC 1918 private LAN), `169.254.0.0/16` (link-local / cloud metadata),
    `100.64.0.0/10` (RFC 6598 CGNAT), `192.0.0.0/24` (IETF protocol
    assignments), `198.18.0.0/15` (benchmarking), `224.0.0.0/4` (multicast),
    `240.0.0.0/4` (reserved), and `255.255.255.255` (broadcast).
  - **IPv6:** `::1` (loopback), `::` (unspecified), `ff00::/8` (multicast),
    `fc00::/7` (ULA), `fe80::/10` (link-local), `fec0::/10` (deprecated
    site-local), `2001:db8::/32` (documentation), IPv4-mapped `::ffff:0:0/96`
    when the embedded IPv4 is non-public, IPv4-compatible `::/96` when the
    embedded IPv4 is non-public, IPv4-translated `::ffff:0:0:0/96`, 6to4
    `2002::/16`, NAT64 well-known `64:ff9b::/96` and local-use `64:ff9b:1::/48`,
    and Teredo `2001::/32`.

## 8. Pillar 6 (`world-builder-v04`, `world.build`): Streaming Worlds & `PlaceKey` Saves [design]

### Capability, Handles & Limits
- **Permission token:** `world.build` (`api = "0.4"`). Unlocks
  `nvforever:api/world-builder-v04@0.4.0`.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::WorldBuilder`):**
  - `HandleKind::Worldspace` (`MAX_WORLDSPACES_PER_MOD = 16`)
  - `HandleKind::WorldCell` (`MAX_CELLS_PER_MOD = 256`, `<= 16` aliases/cell)
  - `HandleKind::StaticChunk` (`MAX_STATIC_CHUNKS_PER_MOD = 512`)
  - `HandleKind::Heightfield` (`MAX_HEIGHTFIELDS_PER_MOD = 128`, grid dim
    `<= 129`, `<= 16_641` samples, `MAX_HEIGHTFIELD_COLLISION_BYTES_PER_MOD = 32 MiB`)
  - `HandleKind::LightingVolume` (`MAX_LIGHTING_VOLUMES_PER_MOD = 128`)
- **Collision-free synthetic Rapier collider windows (`engine/nvforever/src/codemod_world_builder.rs`):**
  - Static chunk colliders: `V04_CHUNK_COLLIDER_BASE = 0xFE7F_F000` (2,048 slots: `0xFE7F_F000..0xFE7F_F800`)
  - Heightfield colliders: `V04_HEIGHTFIELD_COLLIDER_BASE = 0xFE7F_F800` (1,024 slots: `0xFE7F_F800..0xFE7F_FC00`)
  - Strictly above `0.3` sculpt colliders (`0xFE7F_E000..0xFE7F_F000`), below
    `RIG_PROXY_COLLIDER_BASE` (`0xFE7F_FC00..0xFE7F_FE00`) and
    `CODEMOD_RADIO_SYNTH_START` (`0xFE7F_FE00..0xFE80_0000`), and strictly below
    `LAMBDA_BASE` (`0xFE80_0000`).
- **Save-only `PlaceKey` persistence (no co-op sync in 0.4):**
  - `PlaceKey` (`PLACE_KEY_WIRE_VERSION = 1`: `mod_id`, `world_key`,
    `cell_key`, optional `chunk_key`) is read via `current-place()` and
    persisted strictly in NVForever's own save under the reserved
    `CodeModSaveState` record `__nvf_world_v04__` / `place_v1`.
  - Co-op `PlaceKey` replication is **not** part of this feature; if added in
    the future it will require its own negotiated `features/*.wire` entry in
    `nvf-coop`.
- **WIT surface (`world-builder-v04`):** `define-worldspace`, `define-cell`,
  `register-static-chunk`, `register-heightfield`, `register-lighting-volume`,
  `current-place`.

## 9. Pillar 7 (`vfx-render-v04`): Prop Batches, Reflection Probes & Texture Caps [design]

- **Permission tokens:**
  - `spawn-static-batch`: `vfx.draw` (`HandleKind::StaticBatch`,
    `CleanupDomain::Render`, `MAX_STATIC_BATCHES_PER_MOD = 128`,
    `MAX_STATIC_BATCH_INSTANCES = 2048`).
  - `register-reflection-probe`: `render.material`
    (`HandleKind::ReflectionProbe`, `CleanupDomain::Render`,
    `MAX_REFLECTION_PROBES_PER_MOD = 64`), wired into `reflection_sky`.
  - `texture-capabilities`: allowed with any of `assets.preload`, `vfx.draw`,
    or `render.material`; reports live GPU format support (`bc7`, `astc`,
    `etc2`, `ktx2`, `dds`, `max-texture-dim`).
- **glTF texture & DevTools extensions:** `codemod_gltf` adds bounded decoding
  for uncompressed RGBA8 KTX2 (`R8G8B8A8_UNORM` / `R8G8B8A8_SRGB`, rejecting
  supercompressed BasisU cleanly) and DDS images within `CodeModAssetBudget`;
  `texture-capabilities().ktx2` reports `false` when BasisU GPU transcoding is
  not present so mods never misdetect compressed KTX2 support. DevTools hot
  reload integrates cleanly with `0.4` resources.

## 10. Pillar 8 (`anim-ik-v04`): Rig NavGraph Locomotion & Joint Hit Proxies [design]

- **Permission tokens:**
  - `move-rig-to-navmesh`, `stop-rig-locomotion`: `anim.rig`. Drives skinned
    `.glb` rigs along generation-tagged `NavGraph` paths with bounded replans
    (`MAX_RIG_REPLANS = 16`).
  - `attach-rig-proxy`: `anim.rig` or `combat.vats` (`HandleKind::RigHitProxy`,
    `CleanupDomain::Animation`, `MAX_RIG_PROXIES_PER_MOD = 128`,
    `MAX_RIG_PROXIES_PER_RIG = 16`). Attaches box/capsule hit proxies to rig
    joints using synthetic Rapier collider IDs in
    `RIG_PROXY_COLLIDER_BASE = 0xFE7F_FC00..0xFE7F_FE00` (512 slots), wired
    into combat hit detection and (when `vats-part: true`) VATS weak-point
    targeting.

## 11. Pillar 9 (`dialogue.scene` / `dialogue-v04`): Modal Dialogue Scenes [design]

- **Permission token:** `dialogue.scene` (`api = "0.4"`).
  - Approval label: `"Opens custom modal dialogue scenes and choice wheels"`.
  - Unlocks `nvforever:api/dialogue-v04@0.4.0`.
- **Owned handle kind:** `HandleKind::DialogueScene` (`CleanupDomain::Dialogue`,
  `MAX_DIALOGUE_SCENES_PER_MOD = 4`).
- **Validation & UI bounds:** `<= MAX_DIALOGUE_LINES` (`16`) lines per stage
  (`<= 1024` B each), `<= MAX_DIALOGUE_CHOICES` (`12`) choices per stage
  (`<= 256` B label each), `list-layout` or `wheel-layout`, optional `0.3.1`
  voice asset (`AnchoredDir`-confined `.ogg`/`.wav`) + actor lip-sync cue.
- **Modal lease cleanup:** Opening a scene with `modal-input: true` acquires a
  modal input lease; closing via choice selection, `close-dialogue-scene`,
  `Esc` (when `allow-escape: true`), interruption, or `OwnerRetired` always
  releases the lease cleanly and emits `events-v04::dialogue-closed`.
- **WIT surface (`dialogue-v04`):** `open-dialogue-scene`,
  `set-dialogue-stage`, `close-dialogue-scene`.

## 12. `0.4` Gameplay Events (`events-v04`) & Luau Host [design]

Gated by `events` (`api = "0.4"`). Mods subscribe/unsubscribe via
`subscribe-v04` / `unsubscribe-v04` and receive deliveries on `on-event-v04`:
- `radio-track-finished`, `radio-quest-news`
- `vats-part-hit`, `vats-part-destroyed`
- `cutscene-finished`
- `prop-stage-changed`, `prop-fractured`
- `net-http-response`, `net-ws-message`, `net-ws-closed`
- `dialogue-choice`, `dialogue-closed`

The bundled Luau script host (`crates/fnv-codemod/assets/luau_host.wasm`)
implements all `0.1`–`0.3.1` modules (including `coop_net`) plus all non-motion
`0.4` modules (`radio_audio`, `combat_vats`, `camera_cinematic`,
`world_destruct`, `procedural_gfx`, `external_bridge`, `world_builder_v04`,
`vfx_render_v04`, `anim_ik_v04`, `dialogue_v04`, `events_v04`). Motion-tier
interfaces remain Wasm-only.
