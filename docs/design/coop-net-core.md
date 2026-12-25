# Co-op: the network core

Status: built (`engine/nvf-coop`, `engine/nvf-play/src/lobby.rs`, `engine/nvforever/src/coop.rs`).
It is the first part of co-op, and the layer #3910 builds on: #3910 (the internet transport, Noise,
online codes, relays, join approval and Kick/Ban) goes on top of this part once it is merged. The
protocol here stays; only the transport underneath is replaced by #3910's, through the transport
seam below.

Tags as the charter asks. Everything here is `[design]`: co-op is NVForever's own, and the
original game has nothing to compare it with.

## Landing independent wire changes (#7432)

Everything in this section is [design]. No feature reserves a place in the merge
queue. A UI-only change needs no wire declaration. Keep actual dependencies
(for example, a new action that calls another PR's game logic) explicit.

* **Legacy branches only.** While shipping NVCO, keep exact matching. Assign
  the next unused byte at landing, after choosing the order. Rebase onto current
  main, reconcile IDs, field order, sizes, guard rules and tests, then rerun the
  affected co-op checks. Draft numbers are provisional. Never reuse a distributed
  layout's identity, including test builds. Do not wrap on exhaustion.
* **Cutover.** The negotiated family uses five ASCII bytes NVFCO followed by
  the kind. It cannot alias any NVCO plus byte, even an unpublished branch.
  The directory uses family 256, outside the legacy byte range. Leave both
  constants alone for feature PRs. Legacy and negotiated games cannot join each
  other. The directory can explain that mismatch, direct legacy packets drop.
  Nightly identity policy, load order and lobby admission still apply.
* **New feature.** Add one file under engine/nvf-coop/features with suffix
  .wire containing the dedicated issue number (nonzero u32), revision
  (nonzero u16, initially 1), and optional or required, separated by spaces.
  Voice retains ID 32. Never recycle IDs. Build discovery sorts declarations,
  rejects duplicate IDs and caps the offer at 128 entries. Change only the
  feature's revision when its own contract breaks. Check both merge orders
  against siblings touching the same codecs.
* **Optional.** Only for independent, safely omitted data. For example,
  item animation could use its own lane with no animation as the default.
  Do not append bytes to a fixed state record. Use kind 32, feature ID u32,
  payload length u16 and exactly that many bytes (at most 1024). Give the
  feature its own bounded codec and guard. Check agreement on send, relay
  and receive. Unknown or unselected lanes have no effect. Voice revision 1
  carries the existing voice body and defaults to silence.
* **Required.** Use for any change that must agree across the lobby, including
  authoritative item transfers or incompatible reliable records. Both builds
  must declare the same required ID and revision. This permits independent PRs
  to land in either order but deliberately refuses mixed gameplay semantics.
  Check for overlapping tags and layouts even with a declaration. Reserve a
  new core bit for incompatible changes to the common baseline itself.

### Join contract

Integers are little-endian. Hello appends a binding offer after the player
name. Welcome appends the selection after the proof. Both use a nonzero u32
core mask, u8 count, then strictly increasing (u32 ID, u16 revision, u8 mode)
entries. Mode 0 is optional and 1 required. The current core is bit zero.
A host pins one core for the lobby, including reconnects and late joins.
After admission it checks that the guest offered that core and the same required
set. It selects the intersection of exact optional revisions per peer. A guest
consents to any valid subset by sending Hello and validates the selection
before accepting gameplay. A lost Welcome is retried via Hello. A mismatch
uses kind 41, refusal proof and u32 reason (zero for core, otherwise feature
ID), without allocating a slot. Full and banned remain separate outcomes.

## What it does

- A host opens a lobby and up to five guests join it (`net::MAX_GUESTS`).
- Each game plays its own world, and each player's state reaches the others 20 times a
  second (`net::SEND_HZ`).
- A reliable, ordered stream (`rel.rs`) and the generic records it carries (`repl.rs`) are
  in place for the parts that share the world. Nothing uses them yet.
- What it does not do yet: draw the other players or share anything of the world. Those are
  the next parts, and they build on the hooks below.

## Off by default

- The Co-op switch (`nvf_play::lobby::CoopSwitch`) is a row of the settings page, `coop`
  (the Co-op tab), so it is kept in the settings file; it is off in a new home.
- While it is off:
  - the main menu hides Join Lobby (it takes no room in the column);
  - the pause menu hides its Co-op entry;
  - no socket is opened.
- The command-line flags that start a lobby come with the internet transport on top.

## The seam, and the interim secret

- No real transport is in this part: no sockets, no discovery, no lobby codes. A game
  hosting or joining says so on its screen; the internet transport that goes on top (#3910)
  plugs into the seam below. The tests carry packets in memory, or over loopback UDP
  (`seam::loopback`, test-only).
- `seam::Transport` carries datagrams: `send_to`, `recv_from` and `local_addr`.
- `seam::Admission` decides who is let in; `SharedSecret` is its interim implementation:
  - a 64-bit secret per lobby, from the operating system's random source (`getrandom`);
  - the host drops every Hello whose proof is wrong or 0;
  - the host's Welcome (and Full) carries a value keyed with the secret, the guest's token
    and its slot, and a guest takes no Welcome that does not check out;
  - a token rejoin is honoured only after the secret check.
- **This is an interim check until the transport is encrypted** (#3910's Noise handshake):
  the secret travels in the clear in the Hello, and the Welcome's check value is not
  cryptography. Both sit behind `seam::Admission`, which the handshake replaces.
- `Session::host_on` and `Session::join_on` take both a transport and an admission.

## The host checks every guest message (`guard.rs`)

All of it is sans-IO and tested on its own:

- **Who sent it:** the sender is the peer at the packet's address, never an id in the
  message.
- **Host-only messages:** Welcome, Full, Who and Names from a guest are dropped.
- **Rates:** each guest has a token bucket per message kind (`guard::default_rate`, changed
  with `set_rate`). An empty bucket drops the message.
- **States:**
  - Every number must be finite.
  - Feet must be within the world's bounds, at most `net::MAX_WORN` items may be worn, and
    the place must be one the host knows.
  - In the same place, a guest moves no faster than `guard::MAX_SPEED`. A jump is taken only
    after the guest keeps reporting from the new spot for `guard::SETTLE`, so a fast travel
    within one worldspace still goes through.
  - The weapon must be a WEAP, each worn item an ARMO, and the furniture a placed FURN
    reference, by the host's load order (`guard::FormCheck`, which `coop.rs` implements).
  - A form that fails is cleared, and the rest of the state is kept.
- **Names, looks and reliable frames:** names are cleaned, and looks and reliable frames are
  bounded.
- **The admit hook:**
  - `Guard::admit(from_id, kind, subject)` runs after the built-in checks and before any
    event or forward.
  - Later parts register a `Rule` per message kind, and per reliable item by its first byte
    (`Kind::Item`).
  - Rules see the guest's last accepted state (`Guard::last_state`).
  - The players' actions are reliable items of kind 0x40 (`action.rs`): their rule,
    `action::Actions`, checks each game's rate and blob ([coop-social](coop-social.md)).
- **Counts:**
  - Drops are counted per kind and reason (`Session::guard_stats`).
  - Each guest has a bad-message count, which a later kick policy will read
    (`Session::bad_messages`).

## Bounds

- `heard` and `sent`, the per-address traffic counts, keep at most `net::TRAFFIC_ADDRS`
  addresses.
- The reliable resend queue holds at most `rel::MAX_UNACKED` items. A full queue refuses
  (`send_reliable` returns false).
- Events waiting for the game are capped at `net::EVENTS_MAX`:
  - a newer state or look replaces the waiting one;
  - reliable frames are not taken while the events are full;
  - the overflow is counted.
- Rate buckets are capped at `guard::BUCKETS_MAX`.
- Every list on the wire has a decode bound.

## Writes

- Co-op writes through `fnv_install::guard_write` first, in the home (`fnv_install::EngineHome`):
  the switch is kept by the settings page with the other rows, and a later part writes the
  lobby's code for the host to copy.

## Optional join diagnostics (`#7719` optional feature `8016`) [design]

- `engine/nvf-coop/features/join_diag.wire` (`8016 1 optional`) carries optional pre-join
  version and active plugin load-order diagnostics over kind 32 extension datagrams (`<= 1024` bytes)
  without bumping `FAMILY` (`256`) or breaking compatibility with older peers that omit feature `8016`.
- **When both peers negotiate feature `8016`:** after `Msg::Welcome`, the host streams paged
  `DiagPacket::ProfilePage` packets holding its `nvf_build::describe()` version string,
  lossless FNV-1a 64-bit `load_order_hash`, truncation flag, and ordered plugin list (`<= 512`
  aggregate plugin ceiling with strict per-page header consistency); the guest validates build
  compatibility (`Build::plays_with`) and case-insensitive load order (authoritative lossless
  hash when wire display names exceed 128 bytes or counts are capped, plus duplicate-aware
  `diff_load_order`) before accepting `Event::Welcomed`, sending `Msg::Bye` and emitting
  `Event::JoinRejected(JoinError)` on mismatch. Alongside `Msg::Incompatible`, a host whose
  peer offered feature `8016` may also send an admission-proved `DiagPacket::HostBuild` packet so
  protocol or required-feature refusals display the host's build version.
- **Online fallback:** `nvf-signal`'s `CreateLobby` and `LobbyInfo` carry an optional
  `#[serde(default)] plugins: Vec<String>` list alongside `load_order_hash`; when a matchmaking
  server or host omits `plugins`, the guest falls back to comparing `load_order_hash`.
- **Modal popup (`engine/nvforever/src/coop/error_dialog.rs`):** failed joins keep
  `Joining::Failed(summary)` and `#6312`'s in-world notification intact while opening a
  dismissible Bevy UI dialog (`FormOver` / `FORM_Z`) showing missing/extra/out-of-order plugins
  (capped at `DIFF_CAP = 8` per section), exact host/guest builds, and actionable connection hints.
