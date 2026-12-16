//! Code-mod API 0.3 Pillar 1 (Phase 3A) domain types, validation, rate limiting,
//! and host-bridge traits: Co-op & Multiplayer Mod Sync (`coop-net` / `net.sync`)
//! and `events-v03`.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::validate_vec3;
use crate::ScopeEvent;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Maximum reliable channel payload size in bytes.
pub const MAX_RELIABLE_PAYLOAD_BYTES: usize = 8192;
/// Maximum unreliable channel payload size in bytes (fits within one UDP packet).
pub const MAX_UNRELIABLE_PAYLOAD_BYTES: usize = 1200;
/// Maximum length of a channel, table, entry, or entity key in UTF-8/ASCII bytes.
pub const MAX_KEY_BYTES: usize = 64;
/// Maximum number of replicated KV entries per mod.
pub const MAX_REPLICATED_ENTRIES_PER_MOD: usize = 256;
/// Maximum replicated KV value size in bytes.
pub const MAX_REPLICATED_VALUE_BYTES: usize = 4096;
/// Maximum number of replicated entities per mod.
pub const MAX_REPLICATED_ENTITIES_PER_MOD: usize = 128;
/// Maximum replicated entity metadata size in bytes.
pub const MAX_ENTITY_META_BYTES: usize = 2048;
/// Per-mod outbound message rate limit (messages per second).
pub const MAX_MSGS_PER_SEC: u32 = 64;
/// Per-mod outbound bandwidth rate limit (bytes per second).
pub const MAX_BYTES_PER_SEC: u32 = 65_536;
/// Maximum number of replicated state entries in a single snapshot wire message.
pub const MAX_SNAPSHOT_ENTRIES: usize = MAX_REPLICATED_ENTRIES_PER_MOD;
/// Maximum number of peers reported in lobby status.
pub const MAX_LOBBY_PEERS: usize = 16;

/// Synchronization status of a peer's mod relative to the local mod list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModSyncStatus {
    Matching,
    Missing,
    VersionMismatch,
}

impl ModSyncStatus {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Matching => "matching",
            Self::Missing => "missing",
            Self::VersionMismatch => "version-mismatch",
        }
    }
}

/// Information about a peer in the current co-op lobby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    pub peer_id: u32,
    pub name: String,
    pub is_host: bool,
    pub ping_ms: u32,
}

/// Mod manifest sync entry for one `(peer_id, mod_id)` pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModSyncEntry {
    pub peer_id: u32,
    pub mod_id: String,
    pub version: String,
    pub sha256: String,
    pub status: ModSyncStatus,
}

/// Snapshot of the local co-op lobby and mod manifest synchronization state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LobbyStatus {
    pub connected: bool,
    pub is_host: bool,
    pub local_peer_id: u32,
    pub peers: Vec<PeerInfo>,
    pub mod_sync: Vec<ModSyncEntry>,
}

/// Category of a host-authoritative replicated entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReplicatedEntityKind {
    Weather,
    Quest,
    Vehicle,
    Prop,
    Custom,
}

impl ReplicatedEntityKind {
    pub const ALL: [Self; 5] = [
        Self::Weather,
        Self::Quest,
        Self::Vehicle,
        Self::Prop,
        Self::Custom,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Weather => "weather",
            Self::Quest => "quest",
            Self::Vehicle => "vehicle",
            Self::Prop => "prop",
            Self::Custom => "custom",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Weather => 0,
            Self::Quest => 1,
            Self::Vehicle => 2,
            Self::Prop => 3,
            Self::Custom => 4,
        }
    }

    pub const fn from_wire(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Weather),
            1 => Some(Self::Quest),
            2 => Some(Self::Vehicle),
            3 => Some(Self::Prop),
            4 => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Specification for registering a host-authoritative replicated entity.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplicatedEntitySpec {
    pub entity_key: String,
    pub kind: ReplicatedEntityKind,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub vel: [f32; 3],
    pub meta: Vec<u8>,
}

/// Authoritative (on host) or smoothly interpolated (on client) state of a
/// replicated entity.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplicatedEntityState {
    pub entity_key: String,
    pub owner_mod: String,
    pub kind: ReplicatedEntityKind,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub vel: [f32; 3],
    pub meta: Vec<u8>,
    pub seq: u32,
}

/// Local manifest descriptor announced during co-op lobby handshakes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalModManifest {
    pub mod_id: String,
    pub version: String,
    pub api: String,
    pub sha256: [u8; 32],
}

impl LocalModManifest {
    pub fn sha256_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for b in self.sha256 {
            use std::fmt::Write;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }
}

/// Event kinds for API 0.3 `events-v03`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventKindV03 {
    NetMessage,
    ReplicatedStateChanged,
    ReplicatedEntityUpdated,
    PeerJoined,
    PeerLeft,
    PortalTraversed,
    InteropTopic,
    UiMenu,
    SimAgentTick,
    SimAgentMaterialized,
    SimAgentDematerialized,
}

impl EventKindV03 {
    pub const ALL: [Self; 11] = [
        Self::NetMessage,
        Self::ReplicatedStateChanged,
        Self::ReplicatedEntityUpdated,
        Self::PeerJoined,
        Self::PeerLeft,
        Self::PortalTraversed,
        Self::InteropTopic,
        Self::UiMenu,
        Self::SimAgentTick,
        Self::SimAgentMaterialized,
        Self::SimAgentDematerialized,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::NetMessage => "net-message",
            Self::ReplicatedStateChanged => "replicated-state-changed",
            Self::ReplicatedEntityUpdated => "replicated-entity-updated",
            Self::PeerJoined => "peer-joined",
            Self::PeerLeft => "peer-left",
            Self::PortalTraversed => "portal-traversed",
            Self::InteropTopic => "interop-topic",
            Self::UiMenu => "ui-menu",
            Self::SimAgentTick => "sim-agent-tick",
            Self::SimAgentMaterialized => "sim-agent-materialized",
            Self::SimAgentDematerialized => "sim-agent-dematerialized",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    pub const fn is_network(self) -> bool {
        matches!(
            self,
            Self::NetMessage
                | Self::ReplicatedStateChanged
                | Self::ReplicatedEntityUpdated
                | Self::PeerJoined
                | Self::PeerLeft
        )
    }

    pub const fn bit(self) -> u32 {
        match self {
            Self::NetMessage => 1 << 0,
            Self::ReplicatedStateChanged => 1 << 1,
            Self::ReplicatedEntityUpdated => 1 << 2,
            Self::PeerJoined => 1 << 3,
            Self::PeerLeft => 1 << 4,
            Self::PortalTraversed => 1 << 5,
            Self::InteropTopic => 1 << 6,
            Self::UiMenu => 1 << 7,
            Self::SimAgentTick => 1 << 8,
            Self::SimAgentMaterialized => 1 << 9,
            Self::SimAgentDematerialized => 1 << 10,
        }
    }
}

/// Event payloads delivered to API 0.3 mods via `on-event-v03`.
#[derive(Clone, Debug, PartialEq)]
pub enum EventV03 {
    NetMessage {
        /// Owning mod ID so messages are scoped strictly to the same mod across peers.
        target_mod_id: String,
        sender_peer: u32,
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    },
    ReplicatedStateChanged {
        target_mod_id: String,
        table_key: String,
        entry_key: String,
        value: Option<Vec<u8>>,
    },
    ReplicatedEntityUpdated {
        target_mod_id: String,
        entity_key: String,
        removed: bool,
        state: Option<ReplicatedEntityState>,
    },
    PeerJoined {
        peer: PeerInfo,
    },
    PeerLeft {
        peer_id: u32,
    },
    PortalTraversed {
        target_mod_id: Option<String>,
        portal_handle: u64,
        actor: u32,
        dst_cell: Option<String>,
    },
    InteropTopic {
        subscriber_mod_id: String,
        publisher_mod_id: String,
        topic: String,
        payload: Vec<u8>,
    },
    UiMenu(crate::phase3f::UiMenuEvent),
    SimAgentTick(crate::phase3h::SimAgentEvent),
    SimAgentMaterialized(crate::phase3h::SimAgentEvent),
    SimAgentDematerialized(crate::phase3h::SimAgentEvent),
}

impl EventV03 {
    pub const fn kind(&self) -> EventKindV03 {
        match self {
            Self::NetMessage { .. } => EventKindV03::NetMessage,
            Self::ReplicatedStateChanged { .. } => EventKindV03::ReplicatedStateChanged,
            Self::ReplicatedEntityUpdated { .. } => EventKindV03::ReplicatedEntityUpdated,
            Self::PeerJoined { .. } => EventKindV03::PeerJoined,
            Self::PeerLeft { .. } => EventKindV03::PeerLeft,
            Self::PortalTraversed { .. } => EventKindV03::PortalTraversed,
            Self::InteropTopic { .. } => EventKindV03::InteropTopic,
            Self::UiMenu(_) => EventKindV03::UiMenu,
            Self::SimAgentTick(_) => EventKindV03::SimAgentTick,
            Self::SimAgentMaterialized(_) => EventKindV03::SimAgentMaterialized,
            Self::SimAgentDematerialized(_) => EventKindV03::SimAgentDematerialized,
        }
    }

    /// Optional mod ID filter so mod-scoped network events only deliver to the
    /// matching mod (never cross-mod leakage).
    pub fn target_mod_id(&self) -> Option<&str> {
        match self {
            Self::NetMessage { target_mod_id, .. }
            | Self::ReplicatedStateChanged { target_mod_id, .. }
            | Self::ReplicatedEntityUpdated { target_mod_id, .. } => Some(target_mod_id.as_str()),
            Self::InteropTopic {
                subscriber_mod_id, ..
            } => Some(subscriber_mod_id.as_str()),
            Self::PortalTraversed { target_mod_id, .. } => target_mod_id.as_deref(),
            Self::UiMenu(ev) => Some(ev.target_mod_id.as_str()),
            Self::SimAgentTick(ev)
            | Self::SimAgentMaterialized(ev)
            | Self::SimAgentDematerialized(ev) => Some(ev.target_mod_id.as_str()),
            Self::PeerJoined { .. } | Self::PeerLeft { .. } => None,
        }
    }
}

/// Commands emitted by `coop-net` host calls, committed transactionally with `ScopeState`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3aCommand {
    SendToPeer {
        peer_id: u32,
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    },
    SendToHost {
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    },
    Broadcast {
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    },
    SetReplicatedState {
        table_key: String,
        entry_key: String,
        value: Vec<u8>,
    },
    DeleteReplicatedState {
        table_key: String,
        entry_key: String,
    },
    RegisterReplicatedEntity {
        token: HandleToken,
        spec: ReplicatedEntitySpec,
    },
    UpdateReplicatedEntity {
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        vel: [f32; 3],
        meta: Option<Vec<u8>>,
    },
    RemoveReplicatedEntity {
        token: HandleToken,
    },
}

/// Committed actions delivered to [`Phase3aHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3aAction {
    Command {
        owner: OwnerScope,
        command: Phase3aCommand,
    },
    Scope(ScopeEvent),
}

/// Engine bridge trait implemented by `nvf_play::codemod_p3a::Phase3aBridge`
/// (and test doubles in `fnv-codemod` unit tests).
pub trait Phase3aHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase3aAction]);

    fn lobby_status(&self) -> LobbyStatus {
        LobbyStatus::default()
    }

    fn is_authoritative_host(&self) -> bool {
        let status = self.lobby_status();
        !status.connected || status.is_host
    }

    fn get_replicated_state(
        &self,
        _mod_id: &str,
        _table_key: &str,
        _entry_key: &str,
    ) -> Option<Vec<u8>> {
        None
    }

    fn list_replicated_keys(&self, _mod_id: &str, _table_key: &str) -> Vec<String> {
        Vec::new()
    }

    fn replicated_state_count(&self, _mod_id: &str) -> usize {
        0
    }

    fn get_replicated_entity(
        &self,
        _mod_id: &str,
        _entity_key: &str,
    ) -> Option<ReplicatedEntityState> {
        None
    }

    fn list_replicated_entities(&self, _mod_id: &str) -> Vec<ReplicatedEntityState> {
        Vec::new()
    }

    fn has_replicated_entity_key(&self, _mod_id: &str, _entity_key: &str) -> bool {
        false
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

/// Validate an ASCII safe key (channel, table-key, entry-key, entity-key):
/// non-empty, `<= MAX_KEY_BYTES`, printable non-whitespace ASCII (`0x21..=0x7E`).
pub fn validate_net_key(field: &str, key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(format!(
            "{field} length {} exceeds max {MAX_KEY_BYTES} bytes",
            key.len()
        ));
    }
    if !key.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
        return Err(format!(
            "{field} must contain only printable ASCII characters without whitespace or control chars"
        ));
    }
    Ok(())
}

/// Validate a channel message payload against reliable / unreliable budgets.
pub fn validate_channel_payload(payload: &[u8], reliable: bool) -> Result<(), String> {
    let limit = if reliable {
        MAX_RELIABLE_PAYLOAD_BYTES
    } else {
        MAX_UNRELIABLE_PAYLOAD_BYTES
    };
    if payload.len() > limit {
        return Err(format!(
            "{} payload length {} exceeds max {limit} bytes",
            if reliable { "reliable" } else { "unreliable" },
            payload.len()
        ));
    }
    Ok(())
}

/// Validate a replicated KV value against `MAX_REPLICATED_VALUE_BYTES`.
pub fn validate_replicated_value(value: &[u8]) -> Result<(), String> {
    if value.len() > MAX_REPLICATED_VALUE_BYTES {
        return Err(format!(
            "replicated value length {} exceeds max {MAX_REPLICATED_VALUE_BYTES} bytes",
            value.len()
        ));
    }
    Ok(())
}

/// Validate and normalize a quaternion `[x, y, z, w]`. Rejects non-finite or
/// near-zero quaternions so client SLERP can never divide by zero or NaN.
pub fn validate_quat(field: &str, q: [f32; 4]) -> Result<[f32; 4], String> {
    if !q.iter().all(|v| v.is_finite()) {
        return Err(format!("{field} must have finite components"));
    }
    let len_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if !len_sq.is_finite() || len_sq < 1e-12 {
        return Err(format!("{field} must be a non-degenerate quaternion"));
    }
    let inv = 1.0 / len_sq.sqrt();
    Ok([q[0] * inv, q[1] * inv, q[2] * inv, q[3] * inv])
}

/// Validate a [`ReplicatedEntitySpec`], normalizing its quaternion.
pub fn validate_replicated_entity_spec(
    spec: &ReplicatedEntitySpec,
) -> Result<ReplicatedEntitySpec, String> {
    validate_net_key("entity-key", &spec.entity_key)?;
    validate_vec3(spec.pos, "pos")?;
    let rot = validate_quat("rot", spec.rot)?;
    validate_vec3(spec.vel, "vel")?;
    if spec.meta.len() > MAX_ENTITY_META_BYTES {
        return Err(format!(
            "entity meta length {} exceeds max {MAX_ENTITY_META_BYTES} bytes",
            spec.meta.len()
        ));
    }
    Ok(ReplicatedEntitySpec {
        entity_key: spec.entity_key.clone(),
        kind: spec.kind,
        pos: spec.pos,
        rot,
        vel: spec.vel,
        meta: spec.meta.clone(),
    })
}

/// Validated `(pos, normalized_rot, vel)` tuple returned by [`validate_replicated_entity_update`].
pub type ValidatedEntityPose = ([f32; 3], [f32; 4], [f32; 3]);

/// Validate an entity update payload, normalizing its quaternion.
pub fn validate_replicated_entity_update(
    pos: [f32; 3],
    rot: [f32; 4],
    vel: [f32; 3],
    meta: Option<&[u8]>,
) -> Result<ValidatedEntityPose, String> {
    validate_vec3(pos, "pos")?;
    let rot = validate_quat("rot", rot)?;
    validate_vec3(vel, "vel")?;
    if let Some(m) = meta {
        if m.len() > MAX_ENTITY_META_BYTES {
            return Err(format!(
                "entity meta length {} exceeds max {MAX_ENTITY_META_BYTES} bytes",
                m.len()
            ));
        }
    }
    Ok((pos, rot, vel))
}

/// Per-mod token-bucket rate limiter enforcing both `MAX_MSGS_PER_SEC` and
/// `MAX_BYTES_PER_SEC` without disconnecting vanilla co-op.
#[derive(Clone, Debug)]
pub struct ModRateBucket {
    msg_tokens: f64,
    byte_tokens: f64,
    last_refill: Instant,
    max_msgs: f64,
    max_bytes: f64,
}

impl ModRateBucket {
    pub fn new(now: Instant) -> Self {
        Self::with_limits(now, MAX_MSGS_PER_SEC, MAX_BYTES_PER_SEC)
    }

    pub fn with_limits(now: Instant, max_msgs: u32, max_bytes: u32) -> Self {
        Self {
            msg_tokens: f64::from(max_msgs),
            byte_tokens: f64::from(max_bytes),
            last_refill: now,
            max_msgs: f64::from(max_msgs),
            max_bytes: f64::from(max_bytes),
        }
    }

    /// Attempt to consume 1 message and `bytes` bytes at timestamp `now`.
    /// Returns `true` if allowed, `false` if rate-limited (bucket unchanged).
    pub fn try_consume(&mut self, now: Instant, bytes: usize) -> bool {
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .min(Duration::from_secs(2))
            .as_secs_f64();
        if elapsed > 0.0 {
            self.msg_tokens = (self.msg_tokens + elapsed * self.max_msgs).min(self.max_msgs);
            self.byte_tokens = (self.byte_tokens + elapsed * self.max_bytes).min(self.max_bytes);
            self.last_refill = now;
        }
        let cost_bytes = bytes as f64;
        if self.msg_tokens < 1.0 || self.byte_tokens < cost_bytes {
            return false;
        }
        self.msg_tokens -= 1.0;
        self.byte_tokens -= cost_bytes;
        true
    }
}

/// Per-mod map of rate buckets.
#[derive(Debug, Default)]
pub struct ModRateLimiter {
    buckets: BTreeMap<String, ModRateBucket>,
}

impl ModRateLimiter {
    pub fn check_and_consume(&mut self, mod_id: &str, now: Instant, bytes: usize) -> bool {
        let bucket = self
            .buckets
            .entry(mod_id.to_owned())
            .or_insert_with(|| ModRateBucket::new(now));
        bucket.try_consume(now, bytes)
    }

    pub fn remove_mod(&mut self, mod_id: &str) {
        self.buckets.remove(mod_id);
    }

    pub fn clear(&mut self) {
        self.buckets.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_and_payload_validation_enforces_budgets() {
        assert!(validate_net_key("channel", "chat.global_1:a-b/c").is_ok());
        assert!(validate_net_key("channel", "").is_err());
        assert!(validate_net_key("channel", &"a".repeat(MAX_KEY_BYTES + 1)).is_err());
        assert!(validate_net_key("channel", "has space").is_err());
        assert!(validate_net_key("channel", "ctrl\nchar").is_err());

        assert!(validate_channel_payload(&vec![0u8; MAX_RELIABLE_PAYLOAD_BYTES], true).is_ok());
        assert!(
            validate_channel_payload(&vec![0u8; MAX_RELIABLE_PAYLOAD_BYTES + 1], true).is_err()
        );
        assert!(validate_channel_payload(&vec![0u8; MAX_UNRELIABLE_PAYLOAD_BYTES], false).is_ok());
        assert!(
            validate_channel_payload(&vec![0u8; MAX_UNRELIABLE_PAYLOAD_BYTES + 1], false).is_err()
        );
        assert!(validate_replicated_value(&vec![0u8; MAX_REPLICATED_VALUE_BYTES]).is_ok());
        assert!(validate_replicated_value(&vec![0u8; MAX_REPLICATED_VALUE_BYTES + 1]).is_err());
    }

    #[test]
    fn quat_validation_rejects_degenerate_and_normalizes() {
        let q = validate_quat("rot", [0.0, 0.0, 0.0, 2.0]).unwrap();
        assert!((q[3] - 1.0).abs() < 1e-6);
        assert!(validate_quat("rot", [0.0, 0.0, 0.0, 0.0]).is_err());
        assert!(validate_quat("rot", [f32::NAN, 0.0, 0.0, 1.0]).is_err());
        assert!(validate_quat("rot", [f32::INFINITY, 0.0, 0.0, 1.0]).is_err());
    }

    #[test]
    fn token_bucket_enforces_msg_and_byte_rates() {
        let t0 = Instant::now();
        let mut bucket = ModRateBucket::new(t0);
        for _ in 0..MAX_MSGS_PER_SEC {
            assert!(bucket.try_consume(t0, 64));
        }
        assert!(!bucket.try_consume(t0, 64));
        // Refill after 1 second.
        let t1 = t0 + Duration::from_secs(1);
        assert!(bucket.try_consume(t1, 64));

        // Byte cap check: 8 * 8192 = 65536 bytes allowed, 9th rejected.
        let mut byte_bucket = ModRateBucket::new(t0);
        for _ in 0..8 {
            assert!(byte_bucket.try_consume(t0, 8192));
        }
        assert!(!byte_bucket.try_consume(t0, 1));
    }
}
