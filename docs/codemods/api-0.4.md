# Code Mods API 0.4 authoring guide

Code Mods `0.4` (`api = "0.4"`) is a superset of API `0.3.1` (including `0.1`,
`0.2`, `0.3`, and `0.3.1` interfaces) that adds the character motion tier
(WebAssembly-only, see
[code-mods-0.4-animation.md](../design/code-mods-0.4-animation.md)) and new
gameplay/world extensions usable from both Rust/WebAssembly and Luau mods
([code-mods-0.4.md](../design/code-mods-0.4.md)) [design].

API `0.1` is frozen; APIs `0.2`, `0.3`, `0.3.1`, and `0.4` are unstable until a
named release freezes them and may still change between releases. The canonical
WIT contract lives in
[`schemas/codemod/wit-v04/world.wit`](../../schemas/codemod/wit-v04/world.wit)
(mirrored byte-for-byte in
[`crates/nvforever-codemod/wit-v04/world.wit`](../../crates/nvforever-codemod/wit-v04/world.wit)).

## Manifest (`codemod.toml`) & capabilities

Set `api = "0.4"` in `codemod.toml` and request only the permissions your mod
uses. Requesting any `0.4` token in an older manifest (`0.1`–`0.3.1`) fails
load validation; missing a required token fails component preflight and runtime
checks.

### Gameplay & world capabilities (`api = "0.4"`, Wasm & Luau)

| Capability token | WIT interface (`nvforever:api@0.4.0`) | Purpose |
| --- | --- | --- |
| `audio.radio` | `radio-audio` | Zero-ESP Pip-Boy radio stations, DJ queues, and adaptive multi-stem music |
| `combat.vats` | `combat-vats` | Custom VATS weak points on actors, vehicles, and skinned rigs |
| `camera.cinematic` | `camera-cinematic` | Declarative multi-track cutscene sequencer with `Esc` skip and state restore |
| `world.destruct` | `world-destruct` | Destructible props, glTF fracture stages, Rapier debris, collision/navmesh breach |
| `vfx.procedural` | `procedural-gfx` | Dynamic RGBA8 canvas textures (`<= 2048` px) and runtime triangle meshes |
| `net.localhost` | `external-bridge` | Opt-in loopback HTTP/1.1, `ws://`, and UDP telemetry (off by default) |
| `net.http` | `external-bridge` | Opt-in cleartext public HTTP/1.1 and `ws://` to approved `[network].allow_hosts` (off by default) |
| `world.build` *(0.3+)* | `world-builder-v04` | Streaming worldspaces/cells, static chunks, heightfields, lighting volumes, save-only `PlaceKey` |
| `vfx.draw` / `render.material` / `assets.preload` *(0.2+/0.3+/0.3.1+)* | `vfx-render-v04` | Static prop batches, local reflection probes, GPU texture capability queries |
| `anim.rig` / `combat.vats` *(0.3+/0.4)* | `anim-ik-v04` | `NavGraph` rig locomotion and joint-bound physics/VATS hit proxies |
| `dialogue.scene` | `dialogue-v04` | Authored modal dialogue scenes (list/wheel choices, optional voice lip-sync) |
| `events` *(0.1+)* | `events-v04` | Subscribe to `0.4` events (`on-event-v04`) |

### Character motion tier capabilities (`api = "0.4"`, Wasm-only)

See [code-mods-0.4-animation.md](../design/code-mods-0.4-animation.md) for the
motion tier design and budgets.

| Capability token | WIT interface (`nvforever:api@0.4.0`) | Purpose |
| --- | --- | --- |
| `anim.pose` | `pose-control` | Claim actor bone poses for the motion tier |
| `anim.movement` | `movement-control` | Claim actor root motion / capsule displacement |
| `physics.rig` | `physical-rig` | Powered physical rigs on living actors |
| `debug.draw` | `motion-debug` | Motion-tier debug shapes (development only) |
| `anim.assets` | `anim-assets` | Read package animation assets and engine clip data |

All API `0.1`–`0.3.1` tokens (including `net.sync` and consent-gated
`render.shader`) remain available under `api = "0.4"`.

### Luau package

Use a matching engine and `fnvtool` build with Luau API 0.4 support. A build
that requires a compiled component for 0.4 cannot load this example.

[design] Save this as `codemod.toml` beside `main.luau`. The example requests
radio and event access. Keep `script-permissions` in sync with the capabilities
your scripts use and include each one in `permissions`. Leave out `component`
for a Luau package. See [script host permissions](script-host.md#host-bindings-and-permissions).

```toml
id = "example-v04-luau"
name = "Example 0.4 Luau Radio"
version = "0.1.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Example Author"]
license = "MIT"
description = "A Luau radio station with event callbacks"
function-prefix = "ExampleRadio_"
permissions = ["events", "audio.radio"]
script-permissions = ["events", "audio.radio"]
```

### Wasm component

```toml
id = "example-v04-radio"
name = "Example 0.4 Radio"
version = "0.1.0"
api = "0.4"
component = "example_v04_radio.wasm"
authors = ["Author Name"]
license = "MIT OR Apache-2.0"
description = "Minimal API 0.4 code mod"
function-prefix = "ExampleV04_"
permissions = ["events", "audio.radio"]
```

## Language bindings (`0.4` modules & callbacks)

| WIT interface (`0.4.0`) | Luau global (`runtime = "luau"`) | Rust SDK (`nvforever_codemod::v04`) |
| --- | --- | --- |
| `radio-audio` | `nvf.radio_audio` | `v04::radio_audio` |
| `combat-vats` | `nvf.combat_vats` | `v04::combat_vats` |
| `camera-cinematic` | `nvf.camera_cinematic` | `v04::camera_cinematic` |
| `world-destruct` | `nvf.world_destruct` | `v04::world_destruct` |
| `procedural-gfx` | `nvf.procedural_gfx` | `v04::procedural_gfx` |
| `external-bridge` | `nvf.external_bridge` | `v04::external_bridge` |
| `world-builder-v04` | `nvf.world_builder_v04` | `v04::world_builder_v04` |
| `vfx-render-v04` | `nvf.vfx_render_v04` | `v04::vfx_render_v04` |
| `anim-ik-v04` | `nvf.anim_ik_v04` | `v04::anim_ik_v04` |
| `dialogue-v04` | `nvf.dialogue_v04` | `v04::dialogue_v04` |
| `events-v04` | `nvf.events_v04` | `v04::events_v04` |

API `0.4` adds the `on_event_v04(event)` Luau callback (`CodeModV04::on_event_v04`
in Rust). Motion-tier interfaces (`pose-control`, `movement-control`,
`physical-rig`, `anim-assets`, `motion-kernels`, `anim-events`, `motion-debug`)
are Wasm-only.

## Extensions overview

### 1. Zero-ESP radio & adaptive music (`radio-audio`, `audio.radio`)
- Register up to `8` Pip-Boy radio stations per mod (`register-radio-station`,
  `1..=128` `.ogg`/`.wav` tracks per station, optional worldspace transmitter
  position, radius, and static falloff), unregister with
  `unregister-radio-station`, and queue up to `32` DJ lines per station with
  `queue-radio-dj-line`.
- Drive phase-locked adaptive music with `set-music-stems` (up to `8` stem
  sets per mod, `1..=8` stems per set), smooth `update-music-stem-weights`
  (`crossfade-ms <= 30_000`), and `clear-music-stems`.
- Zero-ESP stations use isolated UI-only Pip-Boy IDs (`0xFE7F_FE00..0xFE80_0000`)
  and never write synthetic FormIDs into vanilla saves.

### 2. Custom VATS weak points (`combat-vats`, `combat.vats`)
- Attach up to `64` custom weak points per mod to an `actor-ref`, owned
  `vehicle`, or owned `rig` via `register-vats-part` (`hit-radius`
  `0.5..=2000`, `hit-chance-mod` `-100..=100`, `damage-mult` `0..=10`,
  `max-hp` `1..=1_000_000`, optional `destructible`).
- Inspect HP with `get-vats-part-hp` and remove with `unregister-vats-part`.
- Subscribe to `events-v04::vats-part-hit` and `vats-part-destroyed`.

### 3. Cutscene sequencer (`camera-cinematic`, `camera.cinematic`)
- Start declarative cutscenes with `play-cutscene` (up to `8` per mod; up to
  `256` camera keyframes, `256` actor cues, `256` subtitle cues; optional
  letterbox, body visibility, movement lock, priority, and `Esc` skip).
- Query with `cutscene-status`, cancel with `stop-cutscene`, and listen for
  `events-v04::cutscene-finished`. Engine camera, movement locks, and letterbox
  state always restore cleanly on completion, skip, stop, or mod unload.

### 4. Destructible props & debris (`world-destruct`, `world.destruct`)
- Register up to `256` destructibles per mod on a `world-ref` or owned
  `prop-handle` (`MeshInstance`) via `register-destructible`, with up to `8`
  descending HP fracture stages (optional `.glb`/`.gltf` replacement mesh,
  `.ogg`/`.wav` sound, and VFX ID) and optional Rapier debris (`1..=24` chunks
  per prop, `128` active globally).
- Apply impact damage with `fracture-prop`, query HP with
  `get-destructible-hp`, and clean up with `unregister-destructible`.
- On breach (`hp <= 0`), optional `disable-collision-on-breach` removes the
  prop's Rapier collider and `invalidate-navmesh` removes matching runtime
  navmesh regions, emitting `events-v04::prop-stage-changed` and
  `prop-fractured`.

### 5. Procedural textures & meshes (`procedural-gfx`, `vfx.procedural`)
- Allocate up to `32` dynamic RGBA8 textures (`1..=2048` px, counted against
  `CodeModAssetBudget`) with bounded 2D canvas drawing (`<= 512` ops/call,
  `<= 2048` ops/frame, `<= 16 MiB` upload/frame, `<= 4 MiB` raw RGBA8 blit) and
  bind them to HUD images or `.glb` mesh materials with automatic restore on
  destroy or mod unload.
- Build up to `64` runtime triangle meshes per mod (`<= 65_536` vertices,
  `<= 196_608` indices).

### 6. Opt-in external bridge (`external-bridge`, `net.localhost` & `net.http`)
- Both tokens are **strictly off by default** even after the player enables the
  mod. Declare exact `host:port` targets (no wildcards or credentials) in
  `codemod.toml`:

  ```toml
  permissions = ["events", "net.localhost", "net.http"]

  [network]
  allow_hosts = ["127.0.0.1:8080", "api.example.com:80"]
  ```

- **What the player is asked:** In **Settings -> Code Mods**, enabled mods with
  network permissions show a dedicated **`Network access`** row (`Off` by
  default) displaying the exact `[network].allow_hosts` list. Enabling it opens
  a confirmation prompt naming the mod and its host list. Approval is stored in
  `codemods.ini` (`[CodeModNetworkApproved]`) with a signature of `allow_hosts`
  and automatically lapses whenever a mod update changes `allow_hosts`.
- **Cleartext only & limits:** Only `http://` and `ws://` are supported
  (`https://` and `wss://` are refused; traffic over `net.http` is
  unencrypted). Requests never follow 3xx redirects, enforce timeouts
  (`250..=30_000` ms, default `5_000` ms), cap bodies (`1 MiB` request, `4 MiB`
  response, `<= 32` headers, `<= 8` in-flight HTTP, `<= 4` open WebSockets at
  `<= 256 KiB`/msg), and deliver responses via `events-v04`
  (`net-http-response`, `net-ws-message`, `net-ws-closed`).
- **What is blocked:** `net.localhost` allows loopback only (`127.0.0.0/8`,
  `::1`, IPv4-mapped `::ffff:127.0.0.0/104`, plus loopback UDP
  `telemetry-broadcast` at `<= 120` msgs/s, `<= 8192` B). `net.http` allows
  public hosts only and blocks every non-public IP range after DNS resolution:
  - **IPv4:** `0.0.0.0/8` ("this network"; routes to localhost on Linux),
    `127.0.0.0/8` (loopback), `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`
    (RFC 1918 private LAN), `169.254.0.0/16` (link-local / cloud metadata),
    `100.64.0.0/10` (RFC 6598 CGNAT), `192.0.0.0/24` (RFC 6890 IETF protocol
    assignments), `198.18.0.0/15` (RFC 2544 benchmarking), `224.0.0.0/4`
    (multicast), `240.0.0.0/4` (RFC 1112 reserved), and `255.255.255.255`
    (broadcast).
  - **IPv6:** `::1` (loopback), `::` (unspecified), `ff00::/8` (multicast),
    `fc00::/7` (ULA), `fe80::/10` (link-local), `fec0::/10` (deprecated
    site-local), `2001:db8::/32` (documentation), IPv4-mapped `::ffff:0:0/96`
    when the embedded IPv4 is non-public, IPv4-compatible `::/96` when the
    embedded IPv4 is non-public, IPv4-translated `::ffff:0:0:0/96`, 6to4
    `2002::/16`, NAT64 well-known `64:ff9b::/96` and local-use `64:ff9b:1::/48`,
    and Teredo `2001::/32`.

### 7. Streaming worlds & `PlaceKey` saves (`world-builder-v04`, `world.build`)
- Define up to `16` worldspaces (`define-worldspace`), `256` cells
  (`define-cell`, `<= 16` aliases each), `512` static visual/collision chunks
  (`register-static-chunk`), `128` tiled heightfields (`register-heightfield`,
  grid dim `<= 129`, `<= 32 MiB` collision per mod), and `128` blending
  lighting volumes (`register-lighting-volume`).
- Query the player's current location with `current-place()`, which returns a
  versioned `PlaceKey` persisted in NVForever's save (`__nvf_world_v04__` /
  `place_v1`). Co-op `PlaceKey` sync is not part of this API cut.

### 8. Render/VFX extensions (`vfx-render-v04`)
- Spawn up to `128` instanced static prop batches (`spawn-static-batch`,
  `vfx.draw`, up to `2048` instances/batch).
- Register up to `64` local reflection probes (`register-reflection-probe`,
  `render.material`), wired into `reflection_sky`.
- Query live GPU texture format capabilities via `texture-capabilities()`
  (`assets.preload`, `vfx.draw`, or `render.material`); uncompressed RGBA8 KTX2
  and DDS images inside `.glb`/`.gltf` assets decode within
  `CodeModAssetBudget`.

### 9. Rig locomotion & joint hit proxies (`anim-ik-v04`)
- Navigate skinned `.glb` rigs along `NavGraph` with `move-rig-to-navmesh`
  (`max-replans <= 16`) and `stop-rig-locomotion` (`anim.rig`).
- Attach up to `128` box/capsule joint hit proxies per mod (`<= 16` per rig)
  via `attach-rig-proxy` (`anim.rig` or `combat.vats`), wired into combat hits
  and optional VATS targeting (`vats-part = true`).

### 10. Modal dialogue scenes (`dialogue-v04`, `dialogue.scene`)
- Open up to `4` authored dialogue scenes per mod via `open-dialogue-scene`,
  update stages with `set-dialogue-stage` (`<= 16` lines, `<= 12` list or wheel
  choices, optional `0.3.1` voice lip-sync cue), and close with
  `close-dialogue-scene`.
- Subscribe to `events-v04::dialogue-choice` and `dialogue-closed`. Modal input
  leases always release cleanly on close, `Esc`, interrupt, or mod unload.
