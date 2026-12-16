//! Live engine bridge for Code Mods 0.3 Pillar 1 (Phase 3A):
//! Co-op & Multiplayer Mod Sync (`coop-net` / `net.sync`) over `nvf-coop`.

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase3a::{
    EventV03, LobbyStatus, LocalModManifest, ModRateBucket, ModSyncEntry, ModSyncStatus, PeerInfo,
    Phase3aAction, Phase3aCommand, Phase3aHost, ReplicatedEntityKind, ReplicatedEntityState,
    MAX_REPLICATED_ENTITIES_PER_MOD, MAX_REPLICATED_ENTRIES_PER_MOD, MAX_UNRELIABLE_PAYLOAD_BYTES,
};
use fnv_codemod::ScopeEvent;
use nvf_coop::codemod_net::{CodemodWireMsg, ModManifestWire, CODEMOD_REL_MAX_MSG};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// Maximum outbound packets buffered before dropping oldest (prevents unbounded growth).
const MAX_OUTBOUND_QUEUE: usize = 1024;
/// Interpolation response speed on clients (exponential smoothing factor per second).
const INTERP_SPEED: f32 = 12.0;
/// Maximum dead-reckoning extrapolation horizon on clients (seconds).
const MAX_EXTRAP_SECS: f32 = 0.25;

/// An outbound wire packet ready for `nvf_coop::net::Link`.
#[derive(Clone, Debug, PartialEq)]
pub struct OutboundPacket {
    /// `None` = broadcast (host) or host (guest); `Some(id)` = targeted guest (host).
    pub to: Option<u8>,
    pub reliable: bool,
    pub wire: CodemodWireMsg,
}

#[derive(Clone, Debug)]
struct InterpolatedEntity {
    owner_mod: String,
    entity_key: String,
    kind: ReplicatedEntityKind,
    /// Authoritative target pose (or local authoritative pose on host).
    target_pos: [f32; 3],
    target_rot: [f32; 4],
    vel: [f32; 3],
    /// Smoothed client display pose (equals target on host).
    current_pos: [f32; 3],
    current_rot: [f32; 4],
    meta: Vec<u8>,
    seq: u32,
    since_update: f32,
}

impl InterpolatedEntity {
    fn to_state(&self, is_client: bool) -> ReplicatedEntityState {
        let (pos, rot) = if is_client {
            (self.current_pos, self.current_rot)
        } else {
            (self.target_pos, self.target_rot)
        };
        ReplicatedEntityState {
            entity_key: self.entity_key.clone(),
            owner_mod: self.owner_mod.clone(),
            kind: self.kind,
            pos,
            rot,
            vel: self.vel,
            meta: self.meta.clone(),
            seq: self.seq,
        }
    }
}

#[derive(Default)]
struct Phase3aInner {
    connected: bool,
    is_host: bool,
    local_peer_id: u32,
    peers: Vec<PeerInfo>,
    local_manifests: Vec<LocalModManifest>,
    /// Peer manifests received during handshake, keyed by peer_id.
    peer_manifests: BTreeMap<u32, Vec<ModManifestWire>>,
    /// Replicated KV tables: `(mod_id, table_key, entry_key) -> value`.
    replicated_state: BTreeMap<(String, String, String), Vec<u8>>,
    /// Replicated entities: `(mod_id, entity_key) -> InterpolatedEntity`.
    entities: BTreeMap<(String, String), InterpolatedEntity>,
    /// Handle token -> `(mod_id, entity_key)` for host-owned entities.
    entity_tokens: BTreeMap<HandleToken, (String, String)>,
    /// Handle token -> owning `OwnerScope` for finished-handle reclamation.
    entity_owners: BTreeMap<HandleToken, OwnerScope>,
    /// Handles retired/evicted externally awaiting `ScopeState::drain_finished_handles`.
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    /// Inbound per-`(peer_id, mod_id)` rate/bandwidth limiter.
    inbound_limiter: BTreeMap<(u32, String), ModRateBucket>,
    /// Outbound wire packets awaiting transmission by `coop::codemod_sync`.
    outbound: VecDeque<OutboundPacket>,
    /// Pending local events (e.g. from local host mutations or loopback).
    pending_events: VecDeque<EventV03>,
    /// Monotonic sequence counter for host entity updates.
    next_entity_seq: u32,
}

fn sanitize_quat(q: [f32; 4]) -> [f32; 4] {
    if !q.iter().all(|v| v.is_finite()) {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let len_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if !len_sq.is_finite() || len_sq < 1e-12 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let inv = 1.0 / len_sq.sqrt();
    [q[0] * inv, q[1] * inv, q[2] * inv, q[3] * inv]
}

fn slerp_quat(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let a = sanitize_quat(a);
    let mut b = sanitize_quat(b);
    let t = t.clamp(0.0, 1.0);
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        dot = -dot;
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    if dot > 0.9995 {
        let out = [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ];
        return sanitize_quat(out);
    }
    let theta_0 = dot.clamp(-1.0, 1.0).acos();
    let theta = theta_0 * t;
    let sin_theta = theta.sin();
    let sin_theta_0 = theta_0.sin();
    if sin_theta_0.abs() < 1e-6 {
        return b;
    }
    let s0 = theta.cos() - dot * sin_theta / sin_theta_0;
    let s1 = sin_theta / sin_theta_0;
    sanitize_quat([
        s0 * a[0] + s1 * b[0],
        s0 * a[1] + s1 * b[1],
        s0 * a[2] + s1 * b[2],
        s0 * a[3] + s1 * b[3],
    ])
}

fn lerp_vec3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn hex_sha256(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

impl Phase3aInner {
    fn push_outbound(&mut self, pkt: OutboundPacket) {
        if self.outbound.len() >= MAX_OUTBOUND_QUEUE {
            self.outbound.pop_front();
        }
        self.outbound.push_back(pkt);
    }

    fn is_client(&self) -> bool {
        self.connected && !self.is_host
    }

    fn count_mod_state(&self, mod_id: &str) -> usize {
        self.replicated_state
            .keys()
            .filter(|(m, _, _)| m == mod_id)
            .count()
    }

    fn count_mod_entities(&self, mod_id: &str) -> usize {
        self.entities.keys().filter(|(m, _)| m == mod_id).count()
    }

    fn compute_mod_sync(&self) -> Vec<ModSyncEntry> {
        let mut out = Vec::new();
        let local_by_id: BTreeMap<&str, &LocalModManifest> = self
            .local_manifests
            .iter()
            .map(|m| (m.mod_id.as_str(), m))
            .collect();

        for (&peer_id, remote_mods) in &self.peer_manifests {
            let remote_by_id: BTreeMap<&str, &ModManifestWire> = remote_mods
                .iter()
                .map(|m| (m.mod_id.as_str(), m))
                .collect();

            for (mod_id, local) in &local_by_id {
                match remote_by_id.get(mod_id) {
                    Some(remote) => {
                        let status = if remote.version == local.version
                            && remote.sha256 == local.sha256
                        {
                            ModSyncStatus::Matching
                        } else {
                            ModSyncStatus::VersionMismatch
                        };
                        out.push(ModSyncEntry {
                            peer_id,
                            mod_id: (*mod_id).to_owned(),
                            version: remote.version.clone(),
                            sha256: hex_sha256(&remote.sha256),
                            status,
                        });
                    }
                    None => {
                        out.push(ModSyncEntry {
                            peer_id,
                            mod_id: (*mod_id).to_owned(),
                            version: String::new(),
                            sha256: String::new(),
                            status: ModSyncStatus::Missing,
                        });
                    }
                }
            }
            for (mod_id, remote) in &remote_by_id {
                if !local_by_id.contains_key(mod_id) {
                    out.push(ModSyncEntry {
                        peer_id,
                        mod_id: (*mod_id).to_owned(),
                        version: remote.version.clone(),
                        sha256: hex_sha256(&remote.sha256),
                        status: ModSyncStatus::Missing,
                    });
                }
            }
        }
        out
    }

    fn handshake_wire(&self) -> CodemodWireMsg {
        CodemodWireMsg::ManifestHandshake {
            mods: self
                .local_manifests
                .iter()
                .map(|m| ModManifestWire {
                    mod_id: m.mod_id.clone(),
                    version: m.version.clone(),
                    api: m.api.clone(),
                    sha256: m.sha256,
                })
                .collect(),
        }
    }

    fn peer_matches_local_mod(&self, peer_id: u32, mod_id: &str) -> bool {
        let Some(local) = self.local_manifests.iter().find(|m| m.mod_id == mod_id) else {
            return false;
        };
        let Some(remote_mods) = self.peer_manifests.get(&peer_id) else {
            return false;
        };
        remote_mods
            .iter()
            .any(|r| r.mod_id == local.mod_id && r.version == local.version && r.sha256 == local.sha256)
    }

    fn is_known_local_mod(&self, mod_id: &str) -> bool {
        self.local_manifests.iter().any(|m| m.mod_id == mod_id)
    }

    fn check_inbound_rate(&mut self, peer_key: u32, mod_id: &str, bytes: usize) -> bool {
        // Never allocate a fresh rate-limit bucket for an arbitrary peer-supplied `mod_id`
        // that is not loaded locally; bucket unknown IDs under a single sentinel per peer
        // so a malicious peer cannot grow `inbound_limiter` without bound.
        let bucket_key = match mod_id {
            "__handshake__" | "__invalid__" | "__unknown__" => mod_id,
            other if self.is_known_local_mod(other) => other,
            _ => "__unknown__",
        };
        let now = Instant::now();
        let bucket = self
            .inbound_limiter
            .entry((peer_key, bucket_key.to_owned()))
            .or_insert_with(|| ModRateBucket::new(now));
        bucket.try_consume(now, bytes)
    }

    fn enqueue_full_snapshot_for(&mut self, peer_id: u8) {
        if !self.is_host {
            return;
        }
        // Group replicated KV state by mod_id.
        let mut by_mod: BTreeMap<String, Vec<(String, String, Vec<u8>)>> = BTreeMap::new();
        for ((m, t, k), v) in &self.replicated_state {
            by_mod
                .entry(m.clone())
                .or_default()
                .push((t.clone(), k.clone(), v.clone()));
        }
        // Pack as many entries as fit strictly within CODEMOD_REL_MAX_MSG into the
        // initial clearing StateSnapshot, and stream any overflow entries as reliable
        // StateSet packets so >32 KiB tables (up to 256 x 4 KiB) never drop silently.
        const SNAPSHOT_BUDGET: usize = CODEMOD_REL_MAX_MSG - 512;
        for (mod_id, entries) in by_mod {
            let mut initial = Vec::new();
            let mut overflow = Vec::new();
            let mut est_bytes = 16usize.saturating_add(mod_id.len());
            for (t, k, v) in entries {
                let entry_bytes = 6usize
                    .saturating_add(t.len())
                    .saturating_add(k.len())
                    .saturating_add(v.len());
                if overflow.is_empty() && est_bytes.saturating_add(entry_bytes) <= SNAPSHOT_BUDGET {
                    est_bytes = est_bytes.saturating_add(entry_bytes);
                    initial.push((t, k, v));
                } else {
                    overflow.push((t, k, v));
                }
            }
            self.push_outbound(OutboundPacket {
                to: Some(peer_id),
                reliable: true,
                wire: CodemodWireMsg::StateSnapshot {
                    mod_id: mod_id.clone(),
                    entries: initial,
                },
            });
            for (table_key, entry_key, value) in overflow {
                self.push_outbound(OutboundPacket {
                    to: Some(peer_id),
                    reliable: true,
                    wire: CodemodWireMsg::StateSet {
                        mod_id: mod_id.clone(),
                        table_key,
                        entry_key,
                        value,
                    },
                });
            }
        }
        // Send every replicated entity as a reliable EntityUpdate.
        let entity_wires: Vec<CodemodWireMsg> = self
            .entities
            .values()
            .map(|e| CodemodWireMsg::EntityUpdate {
                mod_id: e.owner_mod.clone(),
                entity_key: e.entity_key.clone(),
                kind: e.kind.to_wire(),
                pos: e.target_pos,
                rot: e.target_rot,
                vel: e.vel,
                meta: e.meta.clone(),
                seq: e.seq,
            })
            .collect();
        for wire in entity_wires {
            self.push_outbound(OutboundPacket {
                to: Some(peer_id),
                reliable: true,
                wire,
            });
        }
    }

    fn retire_mod(&mut self, mod_id: &str) {
        let state_keys: Vec<_> = self
            .replicated_state
            .keys()
            .filter(|(m, _, _)| m == mod_id)
            .cloned()
            .collect();
        for key in state_keys {
            self.replicated_state.remove(&key);
        }
        let ent_keys: Vec<_> = self
            .entities
            .keys()
            .filter(|(m, _)| m == mod_id)
            .cloned()
            .collect();
        for key in ent_keys {
            self.entities.remove(&key);
        }
        let retired_tokens: Vec<HandleToken> = self
            .entity_tokens
            .iter()
            .filter(|(_, (m, _))| m == mod_id)
            .map(|(&tok, _)| tok)
            .collect();
        for tok in retired_tokens {
            self.entity_tokens.remove(&tok);
            self.entity_owners.remove(&tok);
        }
        if self.connected && self.is_host {
            self.push_outbound(OutboundPacket {
                to: None,
                reliable: true,
                wire: CodemodWireMsg::ModRetired {
                    mod_id: mod_id.to_owned(),
                },
            });
        }
    }
}

/// Shared Bevy resource & `fnv_codemod::phase3a::Phase3aHost` bridge.
#[derive(Clone, Default, Resource)]
pub struct Phase3aBridge {
    inner: Arc<Mutex<Phase3aInner>>,
}

impl Phase3aBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Phase3aInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn has_net_sync_mods(&self) -> bool {
        !self.lock().local_manifests.is_empty()
    }

    pub fn set_local_manifests(&self, manifests: Vec<LocalModManifest>) {
        self.lock().local_manifests = manifests;
    }

    pub fn local_manifests(&self) -> Vec<LocalModManifest> {
        self.lock().local_manifests.clone()
    }

    /// Update lobby connectivity, host status, local peer ID, and peer list.
    pub fn update_lobby_meta(
        &self,
        connected: bool,
        is_host: bool,
        local_peer_id: u32,
        peers: Vec<PeerInfo>,
    ) {
        let mut inner = self.lock();
        inner.connected = connected;
        inner.is_host = is_host;
        inner.local_peer_id = local_peer_id;
        inner.peers = peers;
    }

    /// Queue a manifest handshake to `to` (`None` = broadcast / host).
    pub fn send_handshake(&self, to: Option<u8>) {
        let mut inner = self.lock();
        if !inner.connected || inner.local_manifests.is_empty() {
            return;
        }
        let wire = inner.handshake_wire();
        inner.push_outbound(OutboundPacket {
            to,
            reliable: true,
            wire,
        });
    }

    /// Called when a peer joins the lobby: sends handshake + (if host) full
    /// replicated state/entity snapshot, and emits `EventV03::PeerJoined`.
    pub fn on_peer_joined(&self, peer: PeerInfo) -> EventV03 {
        let mut inner = self.lock();
        if let Ok(peer_u8) = u8::try_from(peer.peer_id) {
            if !inner.local_manifests.is_empty() {
                let wire = inner.handshake_wire();
                inner.push_outbound(OutboundPacket {
                    to: Some(peer_u8),
                    reliable: true,
                    wire,
                });
            }
            if inner.is_host {
                inner.enqueue_full_snapshot_for(peer_u8);
            }
        }
        EventV03::PeerJoined { peer }
    }

    /// Called when a peer's reliable stream resets: re-sends manifest handshake
    /// and (when host) re-enqueues the full replicated state & entity snapshot.
    pub fn on_rel_reset(&self, peer_id: u8) {
        let mut inner = self.lock();
        if !inner.connected {
            return;
        }
        if !inner.local_manifests.is_empty() {
            let wire = inner.handshake_wire();
            let to = if inner.is_host { Some(peer_id) } else { None };
            inner.push_outbound(OutboundPacket {
                to,
                reliable: true,
                wire,
            });
        }
        if inner.is_host {
            inner.enqueue_full_snapshot_for(peer_id);
        }
    }

    /// Called when a peer leaves the lobby.
    pub fn on_peer_left(&self, peer_id: u32) -> EventV03 {
        let mut inner = self.lock();
        inner.peer_manifests.remove(&peer_id);
        inner.peers.retain(|p| p.peer_id != peer_id);
        inner.inbound_limiter.retain(|(p, _), _| *p != peer_id);
        EventV03::PeerLeft { peer_id }
    }

    /// Called when leaving a lobby or when the host is gone: resets peer state
    /// and (on clients) clears host-replicated tables/entities cleanly.
    pub fn on_disconnected(&self) {
        let mut inner = self.lock();
        let was_client = inner.connected && !inner.is_host;
        inner.connected = false;
        inner.is_host = false;
        inner.local_peer_id = 0;
        inner.peers.clear();
        inner.peer_manifests.clear();
        inner.inbound_limiter.clear();
        inner.outbound.clear();
        if was_client {
            inner.replicated_state.clear();
            inner.entities.clear();
            for (tok, owner) in std::mem::take(&mut inner.entity_owners) {
                inner.finished_handles.push((owner, tok));
            }
            inner.entity_tokens.clear();
        }
    }

    /// Advance client-side smooth entity interpolation (`lerp` pos + `slerp` quat
    /// + bounded velocity extrapolation). No-op on host or solo.
    pub fn tick(&self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.25);
        let mut inner = self.lock();
        if !inner.is_client() {
            return;
        }
        let alpha = 1.0 - (-INTERP_SPEED * dt).exp();
        for ent in inner.entities.values_mut() {
            ent.since_update = (ent.since_update + dt).min(MAX_EXTRAP_SECS);
            let extrap = [
                ent.target_pos[0] + ent.vel[0] * ent.since_update,
                ent.target_pos[1] + ent.vel[1] * ent.since_update,
                ent.target_pos[2] + ent.vel[2] * ent.since_update,
            ];
            let safe_extrap = if extrap.iter().all(|v| v.is_finite()) {
                extrap
            } else {
                ent.target_pos
            };
            ent.current_pos = lerp_vec3(ent.current_pos, safe_extrap, alpha);
            ent.current_rot = slerp_quat(ent.current_rot, ent.target_rot, alpha);
        }
    }

    /// Drain outbound packets to transmit over `nvf_coop::net::Link`.
    pub fn drain_outbound(&self) -> Vec<OutboundPacket> {
        self.lock().outbound.drain(..).collect()
    }

    /// Drain locally queued `EventV03`s.
    pub fn drain_pending_events(&self) -> Vec<EventV03> {
        self.lock().pending_events.drain(..).collect()
    }

    /// Process one decoded wire message received from transport peer `sender_peer`
    /// (`0` = host when received by a guest; `1..=255` = guest ID when received by host).
    /// Returns any `EventV03`s to dispatch to local API 0.3 mods.
    pub fn ingest_wire(
        &self,
        sender_peer: u8,
        reliable: bool,
        wire: CodemodWireMsg,
    ) -> Vec<EventV03> {
        let mut inner = self.lock();
        let mut events = Vec::new();
        let authoritative_sender = u32::from(sender_peer);

        // Unreliable channel strictly allows only ChannelMsg (<= 1200B) and EntityUpdate.
        if !reliable {
            match &wire {
                CodemodWireMsg::ChannelMsg { payload, .. }
                    if payload.len() <= MAX_UNRELIABLE_PAYLOAD_BYTES => {}
                CodemodWireMsg::EntityUpdate { .. } => {}
                _ => return events,
            }
        }

        // Enforce inbound per-(peer, mod_id) rate & bandwidth budget:
        // - On host: ALL guest-to-host packets are rate-limited by `(authoritative_sender, mod_id)`.
        // - On client: `ChannelMsg` is rate-limited by `(wire_sender, mod_id)` so one relayed guest
        //   cannot starve another guest or the host; `ManifestHandshake` is limited on peer 0;
        //   authoritative host replication packets (`State*`, `Entity*`, `ModRetired`) from host
        //   peer 0 are exempt from the 64 KiB/s channel bucket (bounded by 256 state / 128 entity
        //   caps and host outbound rate limiting) so >64 KiB join/RelReset snapshots never drop.
        let rate_check: Option<(u32, &str, usize)> = if inner.is_host {
            let (rate_mod, rate_bytes): (&str, usize) = match &wire {
                CodemodWireMsg::ManifestHandshake { mods } => {
                    ("__handshake__", mods.len() * 64 + 16)
                }
                CodemodWireMsg::ChannelMsg {
                    mod_id,
                    channel,
                    payload,
                    ..
                } => (mod_id.as_str(), channel.len().saturating_add(payload.len())),
                CodemodWireMsg::StateSet {
                    mod_id,
                    table_key,
                    entry_key,
                    value,
                } => (
                    mod_id.as_str(),
                    table_key
                        .len()
                        .saturating_add(entry_key.len())
                        .saturating_add(value.len()),
                ),
                CodemodWireMsg::StateDelete {
                    mod_id,
                    table_key,
                    entry_key,
                } => (mod_id.as_str(), table_key.len().saturating_add(entry_key.len())),
                CodemodWireMsg::StateSnapshot { mod_id, entries } => {
                    let b: usize = entries
                        .iter()
                        .map(|(t, k, v)| t.len() + k.len() + v.len())
                        .sum();
                    (mod_id.as_str(), b.min(65_536))
                }
                CodemodWireMsg::EntityUpdate {
                    mod_id,
                    entity_key,
                    meta,
                    ..
                } => (
                    mod_id.as_str(),
                    40usize
                        .saturating_add(entity_key.len())
                        .saturating_add(meta.len()),
                ),
                CodemodWireMsg::EntityRemove { mod_id, entity_key } => {
                    (mod_id.as_str(), entity_key.len().saturating_add(16))
                }
                CodemodWireMsg::ModRetired { mod_id } => (mod_id.as_str(), 16),
            };
            Some((authoritative_sender, rate_mod, rate_bytes))
        } else {
            match &wire {
                CodemodWireMsg::ChannelMsg {
                    mod_id,
                    channel,
                    sender_peer: wire_sender,
                    payload,
                    ..
                } => Some((
                    *wire_sender,
                    mod_id.as_str(),
                    channel.len().saturating_add(payload.len()),
                )),
                CodemodWireMsg::ManifestHandshake { mods } => {
                    Some((authoritative_sender, "__handshake__", mods.len() * 64 + 16))
                }
                CodemodWireMsg::StateSet { .. }
                | CodemodWireMsg::StateDelete { .. }
                | CodemodWireMsg::StateSnapshot { .. }
                | CodemodWireMsg::EntityUpdate { .. }
                | CodemodWireMsg::EntityRemove { .. }
                | CodemodWireMsg::ModRetired { .. }
                    if sender_peer == 0 =>
                {
                    None
                }
                _ => Some((authoritative_sender, "__invalid__", 64)),
            }
        };
        if let Some((peer_key, rate_mod, rate_bytes)) = rate_check {
            if !inner.check_inbound_rate(peer_key, rate_mod, rate_bytes) {
                return events;
            }
        }

        match wire {
            CodemodWireMsg::ManifestHandshake { mods } => {
                inner.peer_manifests.insert(authoritative_sender, mods);
            }
            CodemodWireMsg::ChannelMsg {
                mod_id,
                channel,
                target_peer,
                sender_peer: wire_sender,
                payload,
            } => {
                if !inner.peer_matches_local_mod(authoritative_sender, &mod_id) {
                    return events;
                }
                if inner.is_host {
                    // Anti-spoof: ALWAYS overwrite sender_peer with the transport peer ID!
                    let stamped_sender = authoritative_sender;
                    match target_peer {
                        None => {
                            // Broadcast from guest: deliver locally to host AND relay to matching guests.
                            events.push(EventV03::NetMessage {
                                target_mod_id: mod_id.clone(),
                                sender_peer: stamped_sender,
                                channel: channel.clone(),
                                payload: payload.clone(),
                                reliable,
                            });
                            let relay_peers: Vec<u8> = inner
                                .peers
                                .iter()
                                .filter_map(|p| u8::try_from(p.peer_id).ok())
                                .filter(|&pid| {
                                    pid != 0
                                        && pid != sender_peer
                                        && inner.peer_matches_local_mod(u32::from(pid), &mod_id)
                                })
                                .collect();
                            for pid in relay_peers {
                                inner.push_outbound(OutboundPacket {
                                    to: Some(pid),
                                    reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id: mod_id.clone(),
                                        channel: channel.clone(),
                                        target_peer: Some(pid),
                                        sender_peer: stamped_sender,
                                        payload: payload.clone(),
                                    },
                                });
                            }
                        }
                        Some(0) => {
                            // Targeted to host.
                            events.push(EventV03::NetMessage {
                                target_mod_id: mod_id,
                                sender_peer: stamped_sender,
                                channel,
                                payload,
                                reliable,
                            });
                        }
                        Some(dst) => {
                            // Relay to another guest only if its manifest also matches `mod_id`.
                            if inner.peers.iter().any(|p| p.peer_id == u32::from(dst))
                                && inner.peer_matches_local_mod(u32::from(dst), &mod_id)
                            {
                                inner.push_outbound(OutboundPacket {
                                    to: Some(dst),
                                    reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id,
                                        channel,
                                        target_peer: Some(dst),
                                        sender_peer: stamped_sender,
                                        payload,
                                    },
                                });
                            }
                        }
                    }
                } else {
                    // Client receiving from host: host already stamped authoritative `wire_sender`
                    // (0 for host-originated, or guest peer_id for relayed messages).
                    events.push(EventV03::NetMessage {
                        target_mod_id: mod_id,
                        sender_peer: wire_sender,
                        channel,
                        payload,
                        reliable,
                    });
                }
            }
            CodemodWireMsg::StateSet {
                mod_id,
                table_key,
                entry_key,
                value,
            } => {
                // Strictly host-authoritative and manifest-matched.
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                if !inner.replicated_state.contains_key(&key)
                    && inner.count_mod_state(&mod_id) >= MAX_REPLICATED_ENTRIES_PER_MOD
                {
                    return events;
                }
                inner.replicated_state.insert(key, value.clone());
                events.push(EventV03::ReplicatedStateChanged {
                    target_mod_id: mod_id,
                    table_key,
                    entry_key,
                    value: Some(value),
                });
            }
            CodemodWireMsg::StateDelete {
                mod_id,
                table_key,
                entry_key,
            } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                if inner.replicated_state.remove(&key).is_some() {
                    events.push(EventV03::ReplicatedStateChanged {
                        target_mod_id: mod_id,
                        table_key,
                        entry_key,
                        value: None,
                    });
                }
            }
            CodemodWireMsg::StateSnapshot { mod_id, entries } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                inner.replicated_state.retain(|(m, _, _), _| m != &mod_id);
                for (table_key, entry_key, value) in
                    entries.into_iter().take(MAX_REPLICATED_ENTRIES_PER_MOD)
                {
                    inner.replicated_state.insert(
                        (mod_id.clone(), table_key.clone(), entry_key.clone()),
                        value.clone(),
                    );
                    events.push(EventV03::ReplicatedStateChanged {
                        target_mod_id: mod_id.clone(),
                        table_key,
                        entry_key,
                        value: Some(value),
                    });
                }
            }
            CodemodWireMsg::EntityUpdate {
                mod_id,
                entity_key,
                kind,
                pos,
                rot,
                vel,
                meta,
                seq,
            } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let Some(kind) = ReplicatedEntityKind::from_wire(kind) else {
                    return events;
                };
                let rot = sanitize_quat(rot);
                let key = (mod_id.clone(), entity_key.clone());
                if let Some(existing) = inner.entities.get_mut(&key) {
                    if seq < existing.seq {
                        return events;
                    }
                    existing.kind = kind;
                    existing.target_pos = pos;
                    existing.target_rot = rot;
                    existing.vel = vel;
                    existing.meta = meta;
                    existing.seq = seq;
                    existing.since_update = 0.0;
                } else {
                    if inner.count_mod_entities(&mod_id) >= MAX_REPLICATED_ENTITIES_PER_MOD {
                        return events;
                    }
                    inner.entities.insert(
                        key.clone(),
                        InterpolatedEntity {
                            owner_mod: mod_id.clone(),
                            entity_key: entity_key.clone(),
                            kind,
                            target_pos: pos,
                            target_rot: rot,
                            vel,
                            current_pos: pos,
                            current_rot: rot,
                            meta,
                            seq,
                            since_update: 0.0,
                        },
                    );
                }
                if let Some(ent) = inner.entities.get(&key) {
                    events.push(EventV03::ReplicatedEntityUpdated {
                        target_mod_id: mod_id,
                        entity_key,
                        removed: false,
                        state: Some(ent.to_state(true)),
                    });
                }
            }
            CodemodWireMsg::EntityRemove { mod_id, entity_key } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let key = (mod_id.clone(), entity_key.clone());
                if inner.entities.remove(&key).is_some() {
                    events.push(EventV03::ReplicatedEntityUpdated {
                        target_mod_id: mod_id,
                        entity_key,
                        removed: true,
                        state: None,
                    });
                }
            }
            CodemodWireMsg::ModRetired { mod_id } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let removed_state: Vec<_> = inner
                    .replicated_state
                    .keys()
                    .filter(|(m, _, _)| m == &mod_id)
                    .cloned()
                    .collect();
                for k in removed_state {
                    inner.replicated_state.remove(&k);
                    events.push(EventV03::ReplicatedStateChanged {
                        target_mod_id: k.0,
                        table_key: k.1,
                        entry_key: k.2,
                        value: None,
                    });
                }
                let removed_ents: Vec<_> = inner
                    .entities
                    .keys()
                    .filter(|(m, _)| m == &mod_id)
                    .cloned()
                    .collect();
                for k in removed_ents {
                    inner.entities.remove(&k);
                    events.push(EventV03::ReplicatedEntityUpdated {
                        target_mod_id: k.0,
                        entity_key: k.1,
                        removed: true,
                        state: None,
                    });
                }
            }
        }
        events
    }
}

impl Phase3aHost for Phase3aBridge {
    fn apply_actions(&self, actions: &[Phase3aAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3aAction::Command { owner, command } => {
                    let mod_id = owner.mod_id.to_string();
                    match command {
                        Phase3aCommand::SendToPeer {
                            peer_id,
                            channel,
                            payload,
                            reliable,
                        } => {
                            if !inner.connected {
                                continue;
                            }
                            let Ok(dst) = u8::try_from(*peer_id) else {
                                continue;
                            };
                            let sender = inner.local_peer_id;
                            if inner.is_host && dst == 0 {
                                inner.pending_events.push_back(EventV03::NetMessage {
                                    target_mod_id: mod_id,
                                    sender_peer: sender,
                                    channel: channel.clone(),
                                    payload: payload.clone(),
                                    reliable: *reliable,
                                });
                            } else {
                                let to = if inner.is_host { Some(dst) } else { None };
                                inner.push_outbound(OutboundPacket {
                                    to,
                                    reliable: *reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id,
                                        channel: channel.clone(),
                                        target_peer: Some(dst),
                                        sender_peer: sender,
                                        payload: payload.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::SendToHost {
                            channel,
                            payload,
                            reliable,
                        } => {
                            if !inner.connected {
                                continue;
                            }
                            let sender = inner.local_peer_id;
                            if inner.is_host {
                                inner.pending_events.push_back(EventV03::NetMessage {
                                    target_mod_id: mod_id,
                                    sender_peer: sender,
                                    channel: channel.clone(),
                                    payload: payload.clone(),
                                    reliable: *reliable,
                                });
                            } else {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: *reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id,
                                        channel: channel.clone(),
                                        target_peer: Some(0),
                                        sender_peer: sender,
                                        payload: payload.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::Broadcast {
                            channel,
                            payload,
                            reliable,
                        } => {
                            if !inner.connected {
                                continue;
                            }
                            let sender = inner.local_peer_id;
                            inner.push_outbound(OutboundPacket {
                                to: None,
                                reliable: *reliable,
                                wire: CodemodWireMsg::ChannelMsg {
                                    mod_id,
                                    channel: channel.clone(),
                                    target_peer: None,
                                    sender_peer: sender,
                                    payload: payload.clone(),
                                },
                            });
                        }
                        Phase3aCommand::SetReplicatedState {
                            table_key,
                            entry_key,
                            value,
                        } => {
                            if inner.is_client() {
                                continue;
                            }
                            let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                            if !inner.replicated_state.contains_key(&key)
                                && inner.count_mod_state(&mod_id) >= MAX_REPLICATED_ENTRIES_PER_MOD
                            {
                                continue;
                            }
                            inner.replicated_state.insert(key, value.clone());
                            if inner.connected {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: true,
                                    wire: CodemodWireMsg::StateSet {
                                        mod_id,
                                        table_key: table_key.clone(),
                                        entry_key: entry_key.clone(),
                                        value: value.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::DeleteReplicatedState {
                            table_key,
                            entry_key,
                        } => {
                            if inner.is_client() {
                                continue;
                            }
                            let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                            if inner.replicated_state.remove(&key).is_some() && inner.connected {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: true,
                                    wire: CodemodWireMsg::StateDelete {
                                        mod_id,
                                        table_key: table_key.clone(),
                                        entry_key: entry_key.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::RegisterReplicatedEntity { token, spec } => {
                            if inner.is_client() {
                                continue;
                            }
                            inner.next_entity_seq = inner.next_entity_seq.wrapping_add(1).max(1);
                            let seq = inner.next_entity_seq;
                            let rot = sanitize_quat(spec.rot);
                            let key = (mod_id.clone(), spec.entity_key.clone());
                            inner.entities.insert(
                                key.clone(),
                                InterpolatedEntity {
                                    owner_mod: mod_id.clone(),
                                    entity_key: spec.entity_key.clone(),
                                    kind: spec.kind,
                                    target_pos: spec.pos,
                                    target_rot: rot,
                                    vel: spec.vel,
                                    current_pos: spec.pos,
                                    current_rot: rot,
                                    meta: spec.meta.clone(),
                                    seq,
                                    since_update: 0.0,
                                },
                            );
                            inner.entity_tokens.insert(*token, key);
                            inner.entity_owners.insert(*token, owner.clone());
                            if inner.connected {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: true,
                                    wire: CodemodWireMsg::EntityUpdate {
                                        mod_id,
                                        entity_key: spec.entity_key.clone(),
                                        kind: spec.kind.to_wire(),
                                        pos: spec.pos,
                                        rot,
                                        vel: spec.vel,
                                        meta: spec.meta.clone(),
                                        seq,
                                    },
                                });
                            }
                        }
                        Phase3aCommand::UpdateReplicatedEntity {
                            token,
                            pos,
                            rot,
                            vel,
                            meta,
                        } => {
                            if inner.is_client() {
                                continue;
                            }
                            let Some(key) = inner.entity_tokens.get(token).cloned() else {
                                continue;
                            };
                            inner.next_entity_seq = inner.next_entity_seq.wrapping_add(1).max(1);
                            let seq = inner.next_entity_seq;
                            let rot = sanitize_quat(*rot);
                            let wire_opt = if let Some(ent) = inner.entities.get_mut(&key) {
                                ent.target_pos = *pos;
                                ent.target_rot = rot;
                                ent.current_pos = *pos;
                                ent.current_rot = rot;
                                ent.vel = *vel;
                                if let Some(m) = meta {
                                    ent.meta = m.clone();
                                }
                                ent.seq = seq;
                                ent.since_update = 0.0;
                                Some(CodemodWireMsg::EntityUpdate {
                                    mod_id: ent.owner_mod.clone(),
                                    entity_key: ent.entity_key.clone(),
                                    kind: ent.kind.to_wire(),
                                    pos: ent.target_pos,
                                    rot: ent.target_rot,
                                    vel: ent.vel,
                                    meta: ent.meta.clone(),
                                    seq,
                                })
                            } else {
                                None
                            };
                            if inner.connected {
                                if let Some(wire) = wire_opt {
                                    let reliable = wire.encode_unreliable().is_none();
                                    inner.push_outbound(OutboundPacket {
                                        to: None,
                                        reliable,
                                        wire,
                                    });
                                }
                            }
                        }
                        Phase3aCommand::RemoveReplicatedEntity { token } => {
                            if inner.is_client() {
                                continue;
                            }
                            if let Some((m, entity_key)) = inner.entity_tokens.remove(token) {
                                inner.entity_owners.remove(token);
                                inner.entities.remove(&(m.clone(), entity_key.clone()));
                                if inner.connected {
                                    inner.push_outbound(OutboundPacket {
                                        to: None,
                                        reliable: true,
                                        wire: CodemodWireMsg::EntityRemove {
                                            mod_id: m,
                                            entity_key,
                                        },
                                    });
                                }
                            }
                        }
                    }
                }
                Phase3aAction::Scope(event) => match event {
                    ScopeEvent::HandlesReleased { released, .. } => {
                        for (token, _) in released {
                            if let Some((m, entity_key)) = inner.entity_tokens.remove(token) {
                                inner.entity_owners.remove(token);
                                inner.entities.remove(&(m.clone(), entity_key.clone()));
                                if inner.connected && inner.is_host {
                                    inner.push_outbound(OutboundPacket {
                                        to: None,
                                        reliable: true,
                                        wire: CodemodWireMsg::EntityRemove {
                                            mod_id: m,
                                            entity_key,
                                        },
                                    });
                                }
                            }
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        inner.retire_mod(&owner.mod_id);
                    }
                    ScopeEvent::LayersCleared { .. } => {}
                },
            }
        }
    }

    fn lobby_status(&self) -> LobbyStatus {
        let inner = self.lock();
        LobbyStatus {
            connected: inner.connected,
            is_host: inner.is_host,
            local_peer_id: inner.local_peer_id,
            peers: inner.peers.clone(),
            mod_sync: inner.compute_mod_sync(),
        }
    }

    fn is_authoritative_host(&self) -> bool {
        let inner = self.lock();
        !inner.connected || inner.is_host
    }

    fn get_replicated_state(
        &self,
        mod_id: &str,
        table_key: &str,
        entry_key: &str,
    ) -> Option<Vec<u8>> {
        self.lock()
            .replicated_state
            .get(&(mod_id.to_owned(), table_key.to_owned(), entry_key.to_owned()))
            .cloned()
    }

    fn list_replicated_keys(&self, mod_id: &str, table_key: &str) -> Vec<String> {
        self.lock()
            .replicated_state
            .keys()
            .filter(|(m, t, _)| m == mod_id && t == table_key)
            .map(|(_, _, k)| k.clone())
            .collect()
    }

    fn replicated_state_count(&self, mod_id: &str) -> usize {
        self.lock().count_mod_state(mod_id)
    }

    fn get_replicated_entity(
        &self,
        mod_id: &str,
        entity_key: &str,
    ) -> Option<ReplicatedEntityState> {
        let inner = self.lock();
        let is_client = inner.is_client();
        inner
            .entities
            .get(&(mod_id.to_owned(), entity_key.to_owned()))
            .map(|e| e.to_state(is_client))
    }

    fn list_replicated_entities(&self, mod_id: &str) -> Vec<ReplicatedEntityState> {
        let inner = self.lock();
        let is_client = inner.is_client();
        inner
            .entities
            .values()
            .filter(|e| e.owner_mod == mod_id)
            .map(|e| e.to_state(is_client))
            .collect()
    }

    fn has_replicated_entity_key(&self, mod_id: &str, entity_key: &str) -> bool {
        self.lock()
            .entities
            .contains_key(&(mod_id.to_owned(), entity_key.to_owned()))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::phase3a::ReplicatedEntitySpec;
    use nvf_coop::codemod_net::{encode_reliable_chunks, is_codemod_item, ChunkReassembler};
    use nvf_coop::net::{Event, Session};
    use nvf_coop::seam::{SharedSecret, Transport};
    use std::collections::HashMap;
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Mutex as StdMutex;
    use std::time::{Duration, Instant};

    type LoopbackQueues = HashMap<SocketAddr, VecDeque<(Vec<u8>, SocketAddr)>>;

    /// In-memory loopback `nvf_coop::seam::Transport` connecting host & client sessions.
    #[derive(Clone, Default)]
    struct LoopbackHub {
        queues: Arc<StdMutex<LoopbackQueues>>,
    }

    struct LoopbackSocket {
        addr: SocketAddr,
        hub: LoopbackHub,
    }

    impl LoopbackHub {
        fn bind(&self, port: u16) -> LoopbackSocket {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
            self.queues.lock().unwrap().entry(addr).or_default();
            LoopbackSocket {
                addr,
                hub: self.clone(),
            }
        }
    }

    impl Transport for LoopbackSocket {
        fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
            if let Some(q) = self.hub.queues.lock().unwrap().get_mut(&to) {
                q.push_back((buf.to_vec(), self.addr));
            }
            Ok(buf.len())
        }

        fn recv_from(&mut self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
            let mut queues = self.hub.queues.lock().unwrap();
            let Some((pkt, from)) = queues.get_mut(&self.addr).and_then(VecDeque::pop_front) else {
                return Ok(None);
            };
            let n = pkt.len().min(buf.len());
            buf[..n].copy_from_slice(&pkt[..n]);
            Ok(Some((n, from)))
        }

        fn local_addr(&self) -> io::Result<SocketAddr> {
            Ok(self.addr)
        }
    }

    fn flush_bridge_to_session(bridge: &Phase3aBridge, session: &mut Session, stream_seq: &mut u16) {
        for pkt in bridge.drain_outbound() {
            if pkt.reliable {
                *stream_seq = stream_seq.wrapping_add(1);
                if let Some(chunks) = encode_reliable_chunks(*stream_seq, &pkt.wire) {
                    for c in chunks {
                        let _ = session.send_reliable(pkt.to, c);
                    }
                }
            } else if let Some(raw) = pkt.wire.encode_unreliable() {
                let _ = session.send_codemod_unreliable(pkt.to, raw);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pump_sessions(
        host: &mut Session,
        client: &mut Session,
        host_bridge: &Phase3aBridge,
        client_bridge: &Phase3aBridge,
        host_reasm: &mut ChunkReassembler,
        client_reasm: &mut ChunkReassembler,
        stream_seq: &mut u16,
        clock: &mut Instant,
        steps: usize,
    ) -> (Vec<EventV03>, Vec<EventV03>) {
        let mut host_events = Vec::new();
        let mut client_events = Vec::new();
        for _ in 0..steps {
            flush_bridge_to_session(host_bridge, host, stream_seq);
            flush_bridge_to_session(client_bridge, client, stream_seq);
            *clock += Duration::from_millis(20);
            host.tick(*clock);
            client.tick(*clock);

            for ev in host.take_events() {
                match ev {
                    Event::Joined { id, name } => {
                        host_bridge.update_lobby_meta(
                            true,
                            true,
                            0,
                            vec![
                                PeerInfo {
                                    peer_id: 0,
                                    name: "Host".into(),
                                    is_host: true,
                                    ping_ms: 0,
                                },
                                PeerInfo {
                                    peer_id: u32::from(id),
                                    name: name.clone(),
                                    is_host: false,
                                    ping_ms: 1,
                                },
                            ],
                        );
                        host_events.push(host_bridge.on_peer_joined(PeerInfo {
                            peer_id: u32::from(id),
                            name,
                            is_host: false,
                            ping_ms: 1,
                        }));
                    }
                    Event::Reliable { id, item } if is_codemod_item(&item) => {
                        if let Some(wire) = host_reasm.push_item(id, &item) {
                            host_events.extend(host_bridge.ingest_wire(id, true, wire));
                        }
                    }
                    Event::CodemodUnreliable { id, payload } => {
                        if let Some(wire) = CodemodWireMsg::decode(&payload) {
                            host_events.extend(host_bridge.ingest_wire(id, false, wire));
                        }
                    }
                    _ => {}
                }
            }
            for ev in client.take_events() {
                match ev {
                    Event::Welcomed(my_id) => {
                        client_bridge.update_lobby_meta(
                            true,
                            false,
                            u32::from(my_id),
                            vec![
                                PeerInfo {
                                    peer_id: 0,
                                    name: "Host".into(),
                                    is_host: true,
                                    ping_ms: 1,
                                },
                                PeerInfo {
                                    peer_id: u32::from(my_id),
                                    name: "Client".into(),
                                    is_host: false,
                                    ping_ms: 0,
                                },
                            ],
                        );
                        client_bridge.send_handshake(None);
                    }
                    Event::Reliable { id, item } if is_codemod_item(&item) => {
                        if let Some(wire) = client_reasm.push_item(id, &item) {
                            client_events.extend(client_bridge.ingest_wire(id, true, wire));
                        }
                    }
                    Event::CodemodUnreliable { id, payload } => {
                        if let Some(wire) = CodemodWireMsg::decode(&payload) {
                            client_events.extend(client_bridge.ingest_wire(id, false, wire));
                        }
                    }
                    _ => {}
                }
            }
            host_events.extend(host_bridge.drain_pending_events());
            client_events.extend(client_bridge.drain_pending_events());
        }
        (host_events, client_events)
    }

    #[test]
    fn two_peer_nvf_coop_loopback_end_to_end() {
        let hub = LoopbackHub::default();
        let host_sock = hub.bind(41000);
        let client_sock = hub.bind(41001);
        let host_addr = host_sock.local_addr().unwrap();

        let secret = SharedSecret::new(0xC0DE_0301).unwrap();
        let mut host = Session::host_on(Box::new(host_sock), Box::new(secret));
        let mut client = Session::join_on(
            Box::new(client_sock),
            Box::new(secret),
            &[host_addr],
            0,
            "Client",
            12345,
        );

        let host_bridge = Phase3aBridge::new();
        let client_bridge = Phase3aBridge::new();

        // Register manifests: "coop-demo" matches, "extra-host" missing on client, "ver-mod" mismatches.
        host_bridge.set_local_manifests(vec![
            LocalModManifest {
                mod_id: "coop-demo".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x11; 32],
            },
            LocalModManifest {
                mod_id: "ver-mod".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x22; 32],
            },
            LocalModManifest {
                mod_id: "extra-host".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x33; 32],
            },
        ]);
        client_bridge.set_local_manifests(vec![
            LocalModManifest {
                mod_id: "coop-demo".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x11; 32],
            },
            LocalModManifest {
                mod_id: "ver-mod".into(),
                version: "2.0.0".into(),
                api: "0.3".into(),
                sha256: [0x99; 32],
            },
        ]);

        // Host pre-populates replicated state before client joins (tests full join snapshot!).
        let owner = OwnerScope {
            session: SessionEpoch(1),
            mod_id: Arc::from("coop-demo"),
            tier: TierKind::Gameplay,
            generation: InstanceGeneration(1),
            worker: 0,
        };
        host_bridge.update_lobby_meta(true, true, 0, vec![]);
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::SetReplicatedState {
                table_key: "weather".into(),
                entry_key: "preset".into(),
                value: b"radstorm".to_vec(),
            },
        }]);

        let mut host_reasm = ChunkReassembler::default();
        let mut client_reasm = ChunkReassembler::default();
        let mut stream_seq = 0u16;
        let mut clock = Instant::now();

        // 1. Handshake + join snapshot!
        let (h_ev, c_ev) = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            25,
        );
        assert!(h_ev.iter().any(|e| matches!(e, EventV03::PeerJoined { .. })));
        assert!(c_ev.iter().any(|e| matches!(
            e,
            EventV03::ReplicatedStateChanged { table_key, entry_key, value: Some(v), .. }
            if table_key == "weather" && entry_key == "preset" && v == b"radstorm"
        )));
        assert_eq!(
            client_bridge.get_replicated_state("coop-demo", "weather", "preset"),
            Some(b"radstorm".to_vec())
        );

        // Verify manifest handshake status on host: Matching, VersionMismatch, Missing!
        let host_status = host_bridge.lobby_status();
        assert!(host_status.connected && host_status.is_host);
        let find_sync = |id: &str| {
            host_status
                .mod_sync
                .iter()
                .find(|e| e.mod_id == id)
                .map(|e| e.status)
        };
        assert_eq!(find_sync("coop-demo"), Some(ModSyncStatus::Matching));
        assert_eq!(find_sync("ver-mod"), Some(ModSyncStatus::VersionMismatch));
        assert_eq!(find_sync("extra-host"), Some(ModSyncStatus::Missing));

        // 2. Large reliable (8192B multi-chunk) + unreliable channel delivery with anti-spoof!
        let big_payload = vec![0x5Au8; 8192];
        client_bridge.apply_actions(&[
            Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SendToHost {
                    channel: "bulk".into(),
                    payload: big_payload.clone(),
                    reliable: true,
                },
            },
            Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SendToHost {
                    channel: "telemetry".into(),
                    payload: b"ping-unrel".to_vec(),
                    reliable: false,
                },
            },
        ]);
        // Also verify guest cannot spoof sender_peer on wire: ingest_wire stamps transport peer ID!
        let spoofed = host_bridge.ingest_wire(
            1,
            false,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "spoof".into(),
                target_peer: Some(0),
                sender_peer: 0, // guest tried to claim host peer 0!
                payload: b"fake".to_vec(),
            },
        );
        assert!(matches!(
            spoofed.as_slice(),
            [EventV03::NetMessage { sender_peer: 1, channel, .. }] if channel == "spoof"
        ));
        // And guest StateSet wire injection is strictly ignored by host!
        let _ = host_bridge.ingest_wire(
            1,
            true,
            CodemodWireMsg::StateSet {
                mod_id: "coop-demo".into(),
                table_key: "weather".into(),
                entry_key: "preset".into(),
                value: b"hacked".to_vec(),
            },
        );
        assert_eq!(
            host_bridge.get_replicated_state("coop-demo", "weather", "preset"),
            Some(b"radstorm".to_vec())
        );

        let (h_ev2, _) = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            25,
        );
        assert!(h_ev2.iter().any(|e| matches!(
            e,
            EventV03::NetMessage { sender_peer: 1, channel, payload, reliable: true, .. }
            if channel == "bulk" && payload == &big_payload
        )));
        assert!(h_ev2.iter().any(|e| matches!(
            e,
            EventV03::NetMessage { sender_peer: 1, channel, payload, reliable: false, .. }
            if channel == "telemetry" && payload == b"ping-unrel"
        )));

        // 3. Replicated entity sync + smooth client interpolation + OwnerRetired cleanup!
        let token = HandleToken::new(1).unwrap();
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::RegisterReplicatedEntity {
                token,
                spec: ReplicatedEntitySpec {
                    entity_key: "buggy-1".into(),
                    kind: ReplicatedEntityKind::Vehicle,
                    pos: [0.0, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                    vel: [10.0, 0.0, 0.0],
                    meta: b"v1".to_vec(),
                },
            },
        }]);
        let _ = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            15,
        );
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::UpdateReplicatedEntity {
                token,
                pos: [100.0, 0.0, 0.0],
                rot: [0.0, 0.0, 0.70710677, 0.70710677],
                vel: [10.0, 0.0, 0.0],
                meta: Some(b"v2".to_vec()),
            },
        }]);
        let _ = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            15,
        );
        // Tick client interpolation smoothly toward target [100, 0, 0].
        client_bridge.tick(0.05);
        let mid = client_bridge
            .get_replicated_entity("coop-demo", "buggy-1")
            .expect("client has replicated entity");
        assert!(mid.pos[0] > 10.0 && mid.pos[0] < 99.0, "interpolated mid pos: {:?}", mid.pos);
        assert!(mid.rot.iter().all(|v| v.is_finite()));
        assert_eq!(mid.meta, b"v2");

        // OwnerRetired on host broadcasts ModRetired -> client cleans up both state & entity!
        host_bridge.apply_actions(&[Phase3aAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner.clone(),
            reason: fnv_codemod::RetireReason::Unload,
            targets: vec![],
            released: vec![],
        })]);
        let (_, c_ev3) = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            15,
        );
        assert!(c_ev3.iter().any(|e| matches!(
            e,
            EventV03::ReplicatedEntityUpdated { entity_key, removed: true, .. }
            if entity_key == "buggy-1"
        )));
        assert!(client_bridge.get_replicated_entity("coop-demo", "buggy-1").is_none());
        assert!(client_bridge
            .get_replicated_state("coop-demo", "weather", "preset")
            .is_none());

        // Disconnect clears client lobby state cleanly.
        client_bridge.on_disconnected();
        assert!(!client_bridge.lobby_status().connected);
    }

    #[test]
    fn phase3a_r1_security_snapshot_pagination_rel_reset_and_loopback() {
        let host_bridge = Phase3aBridge::new();
        let client_bridge = Phase3aBridge::new();
        let manifest_ok = LocalModManifest {
            mod_id: "coop-demo".into(),
            version: "1.0.0".into(),
            api: "0.3".into(),
            sha256: [0x42; 32],
        };
        let manifest_other = LocalModManifest {
            mod_id: "other-mod".into(),
            version: "1.0.0".into(),
            api: "0.3".into(),
            sha256: [0x77; 32],
        };
        host_bridge.set_local_manifests(vec![manifest_ok.clone(), manifest_other.clone()]);
        client_bridge.set_local_manifests(vec![manifest_ok.clone()]);

        host_bridge.update_lobby_meta(
            true,
            true,
            0,
            vec![
                PeerInfo { peer_id: 0, name: "Host".into(), is_host: true, ping_ms: 0 },
                PeerInfo { peer_id: 1, name: "P1".into(), is_host: false, ping_ms: 1 },
                PeerInfo { peer_id: 2, name: "P2".into(), is_host: false, ping_ms: 1 },
            ],
        );
        client_bridge.update_lobby_meta(
            true,
            false,
            1,
            vec![
                PeerInfo { peer_id: 0, name: "Host".into(), is_host: true, ping_ms: 1 },
                PeerInfo { peer_id: 1, name: "P1".into(), is_host: false, ping_ms: 0 },
            ],
        );

        // Finding #1: Before handshake, client rejects StateSet & host rejects ChannelMsg.
        assert!(client_bridge
            .ingest_wire(
                0,
                true,
                CodemodWireMsg::StateSet {
                    mod_id: "coop-demo".into(),
                    table_key: "t".into(),
                    entry_key: "k".into(),
                    value: b"v".to_vec(),
                },
            )
            .is_empty());
        assert!(host_bridge
            .ingest_wire(
                1,
                true,
                CodemodWireMsg::ChannelMsg {
                    mod_id: "coop-demo".into(),
                    channel: "c".into(),
                    target_peer: Some(0),
                    sender_peer: 1,
                    payload: b"early".to_vec(),
                },
            )
            .is_empty());

        // Exchange matching handshakes for peer 1 (coop-demo matches; peer 2 has NO manifest -> never relayed!).
        let _ = host_bridge.ingest_wire(
            1,
            true,
            CodemodWireMsg::ManifestHandshake {
                mods: vec![ModManifestWire {
                    mod_id: "coop-demo".into(),
                    version: "1.0.0".into(),
                    api: "0.3".into(),
                    sha256: [0x42; 32],
                }],
            },
        );
        let _ = client_bridge.ingest_wire(
            0,
            true,
            CodemodWireMsg::ManifestHandshake {
                mods: vec![ModManifestWire {
                    mod_id: "coop-demo".into(),
                    version: "1.0.0".into(),
                    api: "0.3".into(),
                    sha256: [0x42; 32],
                }],
            },
        );

        // Finding #1: Unreliable StateSet / ModRetired must be rejected in ingest_wire!
        assert!(client_bridge
            .ingest_wire(
                0,
                false,
                CodemodWireMsg::StateSet {
                    mod_id: "coop-demo".into(),
                    table_key: "t".into(),
                    entry_key: "k".into(),
                    value: b"forged-unrel".to_vec(),
                },
            )
            .is_empty());

        // Finding #1: Host broadcast relay skips peer 2 (no matching manifest) and rejects mismatched mod_id.
        let _ = host_bridge.drain_outbound();
        let evs = host_bridge.ingest_wire(
            1,
            true,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "c".into(),
                target_peer: None,
                sender_peer: 1,
                payload: b"ok".to_vec(),
            },
        );
        assert_eq!(evs.len(), 1);
        assert!(host_bridge.drain_outbound().is_empty(), "peer 2 without matching manifest must not receive relay");

        // Finding #1: Inbound per-(peer, mod) rate limiter drops flood cleanly.
        let mut accepted = 0usize;
        for _ in 0..80 {
            let e = host_bridge.ingest_wire(
                1,
                false,
                CodemodWireMsg::ChannelMsg {
                    mod_id: "coop-demo".into(),
                    channel: "spam".into(),
                    target_peer: Some(0),
                    sender_peer: 1,
                    payload: b"x".to_vec(),
                },
            );
            accepted += e.len();
        }
        assert!(accepted <= 64, "inbound rate limiter must cap flood at <= 64 msgs/s, got {accepted}");

        // Finding #4 & #6 & R2: >75 KiB replicated state (26 x 3000B = 78 KiB) AND 80 replicated
        // entities sync 100% intact on client join / on_rel_reset without hitting the 64 KiB/s
        // channel rate limiter!
        let owner = OwnerScope {
            session: SessionEpoch(1),
            mod_id: Arc::from("coop-demo"),
            tier: TierKind::Gameplay,
            generation: InstanceGeneration(1),
            worker: 0,
        };
        for i in 0..26 {
            host_bridge.apply_actions(&[Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SetReplicatedState {
                    table_key: "big".into(),
                    entry_key: format!("entry-{i:02}"),
                    value: vec![i as u8; 3000],
                },
            }]);
        }
        for i in 1..=80u64 {
            host_bridge.apply_actions(&[Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::RegisterReplicatedEntity {
                    token: HandleToken::new(100 + i).unwrap(),
                    spec: ReplicatedEntitySpec {
                        entity_key: format!("ent-{i:03}"),
                        kind: ReplicatedEntityKind::Prop,
                        pos: [i as f32, 0.0, 0.0],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        vel: [0.0; 3],
                        meta: b"ok".to_vec(),
                    },
                },
            }]);
        }
        let _ = host_bridge.drain_outbound();
        host_bridge.on_rel_reset(1);
        let reset_pkts = host_bridge.drain_outbound();
        assert!(reset_pkts.len() >= 95, "78 KiB KV + 80 entities must split cleanly");
        for pkt in reset_pkts {
            assert!(pkt.wire.encode().is_some(), "every paginated snapshot packet must encode");
            let _ = client_bridge.ingest_wire(0, true, pkt.wire);
        }
        for i in 0..26 {
            assert_eq!(
                client_bridge.get_replicated_state("coop-demo", "big", &format!("entry-{i:02}")),
                Some(vec![i as u8; 3000]),
                "78 KiB overflow entry {i} must arrive intact"
            );
        }
        for i in 1..=80u64 {
            assert!(
                client_bridge
                    .get_replicated_entity("coop-demo", &format!("ent-{i:03}"))
                    .is_some(),
                "replicated entity {i} of 80 must arrive intact"
            );
        }

        // R2: Client ChannelMsg rate limiting isolates distinct wire_sender peers so a flood
        // from relayed peer 2 cannot starve peer 3 or host peer 0!
        let mut p2_accepted = 0usize;
        for _ in 0..80 {
            let e = client_bridge.ingest_wire(
                0,
                false,
                CodemodWireMsg::ChannelMsg {
                    mod_id: "coop-demo".into(),
                    channel: "spam".into(),
                    target_peer: Some(1),
                    sender_peer: 2,
                    payload: b"flood".to_vec(),
                },
            );
            p2_accepted += e.len();
        }
        assert!(p2_accepted <= 64, "peer 2 flood must be capped at <= 64, got {p2_accepted}");
        let p3_ev = client_bridge.ingest_wire(
            0,
            false,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "chat".into(),
                target_peer: Some(1),
                sender_peer: 3,
                payload: b"hello-from-p3".to_vec(),
            },
        );
        assert_eq!(p3_ev.len(), 1, "peer 3 must not be starved by peer 2 flood");
        let host_ev = client_bridge.ingest_wire(
            0,
            true,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "chat".into(),
                target_peer: Some(1),
                sender_peer: 0,
                payload: b"hello-from-host".to_vec(),
            },
        );
        assert_eq!(host_ev.len(), 1, "host channel must not be starved by peer 2 flood");

        // Finding #6: Host SendToPeer(0) loops back via pending_events.
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::SendToPeer {
                peer_id: 0,
                channel: "self".into(),
                payload: b"loop".to_vec(),
                reliable: true,
            },
        }]);
        let pending = host_bridge.drain_pending_events();
        assert!(pending.iter().any(|e| matches!(
            e,
            EventV03::NetMessage { sender_peer: 0, channel, payload, .. }
            if channel == "self" && payload == b"loop"
        )));

        // Finding #5: apply_actions enforces MAX_REPLICATED_ENTRIES_PER_MOD (256 cap).
        for i in 0..(MAX_REPLICATED_ENTRIES_PER_MOD + 20) {
            host_bridge.apply_actions(&[Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SetReplicatedState {
                    table_key: "cap".into(),
                    entry_key: format!("k{i}"),
                    value: b"1".to_vec(),
                },
            }]);
        }
        assert_eq!(host_bridge.replicated_state_count("coop-demo"), MAX_REPLICATED_ENTRIES_PER_MOD);

        // Maintainer review #3: peer flooding arbitrary fake mod_ids must NOT grow
        // `inbound_limiter` without bound (all unknown mod_ids collapse to `__unknown__`).
        let before_buckets = host_bridge.inner.lock().unwrap().inbound_limiter.len();
        for i in 0..250 {
            let _ = host_bridge.ingest_wire(
                1,
                false,
                CodemodWireMsg::ChannelMsg {
                    mod_id: format!("fake-mod-{i}"),
                    channel: "spam".into(),
                    target_peer: Some(0),
                    sender_peer: 1,
                    payload: b"x".to_vec(),
                },
            );
        }
        let after_buckets = host_bridge.inner.lock().unwrap().inbound_limiter.len();
        assert!(
            after_buckets <= before_buckets + 1,
            "unknown mod_ids must not allocate per-id inbound_limiter entries (before={before_buckets}, after={after_buckets})"
        );
    }
}
