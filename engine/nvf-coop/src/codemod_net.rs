//! Wire protocol framing and chunking for Code Mods 0.3 Pillar 1 (`coop-net`).
//!
//! Backward-compatible with vanilla `nvf-coop`: when no `net.sync` mods are
//! loaded, zero `CODEMOD_REL` items or `Msg::CodemodUnreliable` packets are
//! ever transmitted. All lists, strings, payloads, and floats are strictly
//! bounded on decode; malformed frames are dropped without disconnecting the
//! vanilla co-op session.

use crate::rel::ITEM_MAX;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Reliable stream item kind reserved for `coop-net` (free `0x60..=0x6F` range).
pub const CODEMOD_REL: u8 = 0x60;
/// Maximum byte length of an unreliable `Msg::CodemodUnreliable` payload
/// (accommodates 1200-byte mod payload + header within one UDP packet).
pub const CODEMOD_UNREL_MAX: usize = 1350;
/// Maximum encoded length of a single reliable `CodemodWireMsg` (32 KiB).
pub const CODEMOD_REL_MAX_MSG: usize = 32 * 1024;
/// Maximum reliable payload bytes carried in a `ChannelMsg`.
pub const MAX_RELIABLE_PAYLOAD: usize = 8192;
/// Maximum unreliable payload bytes carried in a `ChannelMsg`.
pub const MAX_UNRELIABLE_PAYLOAD: usize = 1200;
/// Maximum key / mod-id / channel byte length on the wire.
pub const MAX_KEY_BYTES: usize = 64;
/// Maximum replicated KV value length on the wire.
pub const MAX_VALUE_BYTES: usize = 4096;
/// Maximum replicated entity metadata length on the wire.
pub const MAX_ENTITY_META_BYTES: usize = 2048;
/// Maximum mod entries in a single `ManifestHandshake`.
pub const MAX_HANDSHAKE_MODS: usize = 64;
/// Maximum entries in a single `StateSnapshot`.
pub const MAX_SNAPSHOT_ENTRIES: usize = 256;
/// Maximum chunks per reliable message (`32 * 1094 = 35_008` > `CODEMOD_REL_MAX_MSG`).
pub const MAX_CHUNKS: usize = 32;
/// Header bytes per reliable chunk: `[kind, reserved, stream_lo, stream_hi, idx, count]`.
const CHUNK_HEADER: usize = 6;
/// Maximum data bytes carried per reliable chunk.
const CHUNK_DATA_MAX: usize = ITEM_MAX - CHUNK_HEADER;
/// Maximum concurrent partial streams buffered per peer.
const MAX_PARTIAL_STREAMS_PER_PEER: usize = 8;
/// Maximum buffered partial bytes per peer.
const MAX_PARTIAL_BYTES_PER_PEER: usize = 64 * 1024;

/// Whether a reliable stream item belongs to `codemod_net`.
pub fn is_codemod_item(item: &[u8]) -> bool {
    item.first() == Some(&CODEMOD_REL)
}

/// One mod entry in a `ManifestHandshake`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModManifestWire {
    pub mod_id: String,
    pub version: String,
    pub api: String,
    pub sha256: [u8; 32],
}

/// Wire messages exchanged by `coop-net` peers over `nvf-coop`.
#[derive(Clone, Debug, PartialEq)]
pub enum CodemodWireMsg {
    ManifestHandshake {
        mods: Vec<ModManifestWire>,
    },
    ChannelMsg {
        mod_id: String,
        channel: String,
        /// `None` = broadcast / host; `Some(peer_id)` = targeted peer.
        target_peer: Option<u8>,
        /// Authoritative sender stamped by the host on relay (guest-supplied
        /// value is always overwritten by the host from the transport peer ID).
        sender_peer: u32,
        payload: Vec<u8>,
    },
    StateSet {
        mod_id: String,
        table_key: String,
        entry_key: String,
        value: Vec<u8>,
    },
    StateDelete {
        mod_id: String,
        table_key: String,
        entry_key: String,
    },
    StateSnapshot {
        mod_id: String,
        entries: Vec<(String, String, Vec<u8>)>,
    },
    EntityUpdate {
        mod_id: String,
        entity_key: String,
        kind: u8,
        pos: [f32; 3],
        rot: [f32; 4],
        vel: [f32; 3],
        meta: Vec<u8>,
        seq: u32,
    },
    EntityRemove {
        mod_id: String,
        entity_key: String,
    },
    ModRetired {
        mod_id: String,
    },
}

const TAG_HANDSHAKE: u8 = 1;
const TAG_CHANNEL: u8 = 2;
const TAG_STATE_SET: u8 = 3;
const TAG_STATE_DELETE: u8 = 4;
const TAG_STATE_SNAPSHOT: u8 = 5;
const TAG_ENTITY_UPDATE: u8 = 6;
const TAG_ENTITY_REMOVE: u8 = 7;
const TAG_MOD_RETIRED: u8 = 8;

/// Whether `s` is a valid printable non-whitespace ASCII key (`1..=MAX_KEY_BYTES`).
pub fn is_valid_net_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_KEY_BYTES && s.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

fn write_str(out: &mut Vec<u8>, s: &str, max: usize) -> bool {
    if s.len() > max || s.len() > u16::MAX as usize {
        return false;
    }
    out.extend_from_slice(&(s.len() as u16).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    true
}

fn write_key(out: &mut Vec<u8>, s: &str) -> bool {
    if !is_valid_net_key(s) {
        return false;
    }
    write_str(out, s, MAX_KEY_BYTES)
}

fn write_bytes(out: &mut Vec<u8>, b: &[u8], max: usize) -> bool {
    if b.len() > max || b.len() > u16::MAX as usize {
        return false;
    }
    out.extend_from_slice(&(b.len() as u16).to_le_bytes());
    out.extend_from_slice(b);
    true
}

fn write_f32s(out: &mut Vec<u8>, vals: &[f32]) -> bool {
    if !vals.iter().all(|v| v.is_finite()) {
        return false;
    }
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    true
}

struct WireReader<'a>(&'a [u8]);

impl<'a> WireReader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Option<f32> {
        let v = f32::from_bits(self.u32()?);
        v.is_finite().then_some(v)
    }

    fn str_bounded(&mut self, max: usize) -> Option<String> {
        let len = usize::from(self.u16()?);
        if len > max {
            return None;
        }
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }

    fn key_bounded(&mut self) -> Option<String> {
        let s = self.str_bounded(MAX_KEY_BYTES)?;
        is_valid_net_key(&s).then_some(s)
    }

    fn bytes_bounded(&mut self, max: usize) -> Option<Vec<u8>> {
        let len = usize::from(self.u16()?);
        if len > max {
            return None;
        }
        Some(self.take(len)?.to_vec())
    }
}

impl CodemodWireMsg {
    /// Encode to compact little-endian bytes, enforcing all size and float bounds.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(128);
        match self {
            Self::ManifestHandshake { mods } => {
                if mods.len() > MAX_HANDSHAKE_MODS {
                    return None;
                }
                out.push(TAG_HANDSHAKE);
                out.push(mods.len() as u8);
                for m in mods {
                    if !write_key(&mut out, &m.mod_id)
                        || !write_str(&mut out, &m.version, 32)
                        || !write_str(&mut out, &m.api, 16)
                    {
                        return None;
                    }
                    out.extend_from_slice(&m.sha256);
                }
            }
            Self::ChannelMsg {
                mod_id,
                channel,
                target_peer,
                sender_peer,
                payload,
            } => {
                out.push(TAG_CHANNEL);
                if !write_key(&mut out, mod_id) || !write_key(&mut out, channel) {
                    return None;
                }
                match target_peer {
                    Some(p) => {
                        out.push(1);
                        out.push(*p);
                    }
                    None => {
                        out.push(0);
                        out.push(0);
                    }
                }
                out.extend_from_slice(&sender_peer.to_le_bytes());
                if !write_bytes(&mut out, payload, MAX_RELIABLE_PAYLOAD) {
                    return None;
                }
            }
            Self::StateSet {
                mod_id,
                table_key,
                entry_key,
                value,
            } => {
                out.push(TAG_STATE_SET);
                if !write_key(&mut out, mod_id)
                    || !write_key(&mut out, table_key)
                    || !write_key(&mut out, entry_key)
                    || !write_bytes(&mut out, value, MAX_VALUE_BYTES)
                {
                    return None;
                }
            }
            Self::StateDelete {
                mod_id,
                table_key,
                entry_key,
            } => {
                out.push(TAG_STATE_DELETE);
                if !write_key(&mut out, mod_id)
                    || !write_key(&mut out, table_key)
                    || !write_key(&mut out, entry_key)
                {
                    return None;
                }
            }
            Self::StateSnapshot { mod_id, entries } => {
                if entries.len() > MAX_SNAPSHOT_ENTRIES {
                    return None;
                }
                out.push(TAG_STATE_SNAPSHOT);
                if !write_key(&mut out, mod_id) {
                    return None;
                }
                out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
                for (t, k, v) in entries {
                    if !write_key(&mut out, t)
                        || !write_key(&mut out, k)
                        || !write_bytes(&mut out, v, MAX_VALUE_BYTES)
                    {
                        return None;
                    }
                }
            }
            Self::EntityUpdate {
                mod_id,
                entity_key,
                kind,
                pos,
                rot,
                vel,
                meta,
                seq,
            } => {
                if *kind > 4 {
                    return None;
                }
                out.push(TAG_ENTITY_UPDATE);
                if !write_key(&mut out, mod_id) || !write_key(&mut out, entity_key) {
                    return None;
                }
                out.push(*kind);
                if !write_f32s(&mut out, pos)
                    || !write_f32s(&mut out, rot)
                    || !write_f32s(&mut out, vel)
                {
                    return None;
                }
                out.extend_from_slice(&seq.to_le_bytes());
                if !write_bytes(&mut out, meta, MAX_ENTITY_META_BYTES) {
                    return None;
                }
            }
            Self::EntityRemove { mod_id, entity_key } => {
                out.push(TAG_ENTITY_REMOVE);
                if !write_key(&mut out, mod_id) || !write_key(&mut out, entity_key) {
                    return None;
                }
            }
            Self::ModRetired { mod_id } => {
                out.push(TAG_MOD_RETIRED);
                if !write_key(&mut out, mod_id) {
                    return None;
                }
            }
        }
        if out.len() > CODEMOD_REL_MAX_MSG {
            return None;
        }
        Some(out)
    }

    /// Decode from bytes, rejecting any trailing garbage, non-finite float, or
    /// out-of-bounds length.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > CODEMOD_REL_MAX_MSG {
            return None;
        }
        let mut r = WireReader(bytes);
        let tag = r.u8()?;
        let msg = match tag {
            TAG_HANDSHAKE => {
                let count = usize::from(r.u8()?);
                if count > MAX_HANDSHAKE_MODS {
                    return None;
                }
                let mut mods = Vec::with_capacity(count);
                for _ in 0..count {
                    let mod_id = r.key_bounded()?;
                    let version = r.str_bounded(32)?;
                    let api = r.str_bounded(16)?;
                    let hash = r.take(32)?;
                    let mut sha256 = [0u8; 32];
                    sha256.copy_from_slice(hash);
                    mods.push(ModManifestWire {
                        mod_id,
                        version,
                        api,
                        sha256,
                    });
                }
                Self::ManifestHandshake { mods }
            }
            TAG_CHANNEL => {
                let mod_id = r.key_bounded()?;
                let channel = r.key_bounded()?;
                let has_target = r.u8()?;
                let target_val = r.u8()?;
                let target_peer = match has_target {
                    0 => None,
                    1 => Some(target_val),
                    _ => return None,
                };
                let sender_peer = r.u32()?;
                let payload = r.bytes_bounded(MAX_RELIABLE_PAYLOAD)?;
                Self::ChannelMsg {
                    mod_id,
                    channel,
                    target_peer,
                    sender_peer,
                    payload,
                }
            }
            TAG_STATE_SET => {
                let mod_id = r.key_bounded()?;
                let table_key = r.key_bounded()?;
                let entry_key = r.key_bounded()?;
                let value = r.bytes_bounded(MAX_VALUE_BYTES)?;
                Self::StateSet {
                    mod_id,
                    table_key,
                    entry_key,
                    value,
                }
            }
            TAG_STATE_DELETE => {
                let mod_id = r.key_bounded()?;
                let table_key = r.key_bounded()?;
                let entry_key = r.key_bounded()?;
                Self::StateDelete {
                    mod_id,
                    table_key,
                    entry_key,
                }
            }
            TAG_STATE_SNAPSHOT => {
                let mod_id = r.key_bounded()?;
                let count = usize::from(r.u16()?);
                if count > MAX_SNAPSHOT_ENTRIES {
                    return None;
                }
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let t = r.key_bounded()?;
                    let k = r.key_bounded()?;
                    let v = r.bytes_bounded(MAX_VALUE_BYTES)?;
                    entries.push((t, k, v));
                }
                Self::StateSnapshot { mod_id, entries }
            }
            TAG_ENTITY_UPDATE => {
                let mod_id = r.key_bounded()?;
                let entity_key = r.key_bounded()?;
                let kind = r.u8()?;
                if kind > 4 {
                    return None;
                }
                let pos = [r.f32()?, r.f32()?, r.f32()?];
                let rot = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                let vel = [r.f32()?, r.f32()?, r.f32()?];
                let seq = r.u32()?;
                let meta = r.bytes_bounded(MAX_ENTITY_META_BYTES)?;
                Self::EntityUpdate {
                    mod_id,
                    entity_key,
                    kind,
                    pos,
                    rot,
                    vel,
                    meta,
                    seq,
                }
            }
            TAG_ENTITY_REMOVE => {
                let mod_id = r.key_bounded()?;
                let entity_key = r.key_bounded()?;
                Self::EntityRemove { mod_id, entity_key }
            }
            TAG_MOD_RETIRED => {
                let mod_id = r.key_bounded()?;
                Self::ModRetired { mod_id }
            }
            _ => return None,
        };
        r.0.is_empty().then_some(msg)
    }

    /// Encode as an unreliable datagram payload. Only `ChannelMsg` (with
    /// `payload.len() <= MAX_UNRELIABLE_PAYLOAD`) and `EntityUpdate` may travel
    /// unreliably, and must fit within `CODEMOD_UNREL_MAX`.
    pub fn encode_unreliable(&self) -> Option<Vec<u8>> {
        match self {
            Self::ChannelMsg { payload, .. } if payload.len() <= MAX_UNRELIABLE_PAYLOAD => {}
            Self::EntityUpdate { .. } => {}
            _ => return None,
        }
        let encoded = self.encode()?;
        (encoded.len() <= CODEMOD_UNREL_MAX).then_some(encoded)
    }

    /// Decode an unreliable datagram payload, permitting only `ChannelMsg`
    /// (`payload.len() <= MAX_UNRELIABLE_PAYLOAD`) and `EntityUpdate`.
    pub fn decode_unreliable(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > CODEMOD_UNREL_MAX {
            return None;
        }
        let msg = Self::decode(bytes)?;
        match &msg {
            Self::ChannelMsg { payload, .. } if payload.len() <= MAX_UNRELIABLE_PAYLOAD => Some(msg),
            Self::EntityUpdate { .. } => Some(msg),
            _ => None,
        }
    }
}

/// Split an encoded reliable `CodemodWireMsg` into `rel::ITEM_MAX`-bounded items
/// tagged with [`CODEMOD_REL`].
pub fn encode_reliable_chunks(stream_id: u16, msg: &CodemodWireMsg) -> Option<Vec<Vec<u8>>> {
    let raw = msg.encode()?;
    let chunk_count = raw.len().div_ceil(CHUNK_DATA_MAX).max(1);
    if chunk_count > MAX_CHUNKS {
        return None;
    }
    let mut items = Vec::with_capacity(chunk_count);
    let sid = stream_id.to_le_bytes();
    for (idx, slice) in raw.chunks(CHUNK_DATA_MAX).enumerate() {
        let mut item = Vec::with_capacity(CHUNK_HEADER + slice.len());
        item.push(CODEMOD_REL);
        item.push(0);
        item.extend_from_slice(&sid);
        item.push(idx as u8);
        item.push(chunk_count as u8);
        item.extend_from_slice(slice);
        items.push(item);
    }
    Some(items)
}

struct PartialStream {
    chunk_count: u8,
    received: u8,
    chunks: Vec<Option<Vec<u8>>>,
    bytes: usize,
    last_touch: Instant,
}

/// Bounded per-peer chunk reassembler for reliable `CODEMOD_REL` items.
#[derive(Default)]
pub struct ChunkReassembler {
    peers: HashMap<u8, HashMap<u16, PartialStream>>,
}

impl ChunkReassembler {
    pub fn reset_peer(&mut self, peer: u8) {
        self.peers.remove(&peer);
    }

    pub fn clear(&mut self) {
        self.peers.clear();
    }

    /// Evict incomplete streams whose last chunk arrived more than `max_age` ago.
    pub fn prune_stale(&mut self, now: Instant, max_age: Duration) {
        self.peers.retain(|_, streams| {
            streams.retain(|_, s| now.saturating_duration_since(s.last_touch) <= max_age);
            !streams.is_empty()
        });
    }

    fn evict_oldest(peer_map: &mut HashMap<u16, PartialStream>, keep_id: Option<u16>) -> bool {
        let oldest = peer_map
            .iter()
            .filter(|(&id, _)| Some(id) != keep_id)
            .min_by_key(|(_, s)| s.last_touch)
            .map(|(&id, _)| id);
        if let Some(id) = oldest {
            peer_map.remove(&id);
            true
        } else {
            false
        }
    }

    /// Feed one reliable item from `peer`. Returns `Some(msg)` when a complete,
    /// valid message is reassembled. Invalid or oversized chunks are dropped.
    pub fn push_item(&mut self, peer: u8, item: &[u8]) -> Option<CodemodWireMsg> {
        self.push_item_at(peer, item, Instant::now())
    }

    /// As [`Self::push_item`], using explicit timestamp `now` for deterministic tests.
    pub fn push_item_at(
        &mut self,
        peer: u8,
        item: &[u8],
        now: Instant,
    ) -> Option<CodemodWireMsg> {
        if item.len() < CHUNK_HEADER || item[0] != CODEMOD_REL || item[1] != 0 {
            return None;
        }
        let stream_id = u16::from_le_bytes([item[2], item[3]]);
        let idx = usize::from(item[4]);
        let count = usize::from(item[5]);
        if count == 0 || count > MAX_CHUNKS || idx >= count {
            return None;
        }
        let data = &item[CHUNK_HEADER..];
        if data.len() > CHUNK_DATA_MAX {
            return None;
        }
        // Fast path: single-chunk message needs no buffering.
        if count == 1 {
            return CodemodWireMsg::decode(data);
        }

        let peer_map = self.peers.entry(peer).or_default();
        if !peer_map.contains_key(&stream_id) {
            // Evict oldest incomplete streams if peer hit stream or byte caps so
            // dropped/stalled streams can never permanently wedge a peer.
            while peer_map.len() >= MAX_PARTIAL_STREAMS_PER_PEER {
                if !Self::evict_oldest(peer_map, None) {
                    return None;
                }
            }
            while peer_map.values().map(|s| s.bytes).sum::<usize>().saturating_add(data.len())
                > MAX_PARTIAL_BYTES_PER_PEER
            {
                if !Self::evict_oldest(peer_map, None) {
                    return None;
                }
            }
            peer_map.insert(
                stream_id,
                PartialStream {
                    chunk_count: count as u8,
                    received: 0,
                    chunks: vec![None; count],
                    bytes: 0,
                    last_touch: now,
                },
            );
        }

        // Check total peer budget before mutating; evict oldest OTHER stream if needed.
        while peer_map.values().map(|s| s.bytes).sum::<usize>().saturating_add(data.len())
            > MAX_PARTIAL_BYTES_PER_PEER
        {
            if !Self::evict_oldest(peer_map, Some(stream_id)) {
                peer_map.remove(&stream_id);
                return None;
            }
        }

        let stream = peer_map.get_mut(&stream_id)?;
        if usize::from(stream.chunk_count) != count {
            peer_map.remove(&stream_id);
            return None;
        }
        stream.last_touch = now;
        if stream.chunks[idx].is_none() {
            if stream.bytes.saturating_add(data.len()) > CODEMOD_REL_MAX_MSG {
                peer_map.remove(&stream_id);
                return None;
            }
            stream.chunks[idx] = Some(data.to_vec());
            stream.received = stream.received.saturating_add(1);
            stream.bytes = stream.bytes.saturating_add(data.len());
        }

        if usize::from(stream.received) == count {
            let finished = peer_map.remove(&stream_id)?;
            let mut full = Vec::with_capacity(finished.bytes);
            for part in finished.chunks {
                full.extend_from_slice(&part?);
            }
            return CodemodWireMsg::decode(&full);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_large_reliable_channel_chunks() {
        let msg = CodemodWireMsg::ChannelMsg {
            mod_id: "coop-demo".into(),
            channel: "chat.main".into(),
            target_peer: Some(2),
            sender_peer: 0,
            payload: vec![0xAB; MAX_RELIABLE_PAYLOAD],
        };
        let chunks = encode_reliable_chunks(7, &msg).expect("chunk 8192B payload");
        assert!(chunks.len() >= 8);
        assert!(chunks.iter().all(|c| c.len() <= ITEM_MAX && is_codemod_item(c)));

        let mut reassembler = ChunkReassembler::default();
        let mut out = None;
        for chunk in chunks {
            if let Some(decoded) = reassembler.push_item(1, &chunk) {
                out = Some(decoded);
            }
        }
        assert_eq!(out, Some(msg));
    }

    #[test]
    fn rejects_non_finite_and_oversized_messages() {
        let bad_entity = CodemodWireMsg::EntityUpdate {
            mod_id: "m".into(),
            entity_key: "e".into(),
            kind: 2,
            pos: [f32::NAN, 0.0, 0.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            vel: [0.0; 3],
            meta: Vec::new(),
            seq: 1,
        };
        assert!(bad_entity.encode().is_none());

        let too_big_unrel = CodemodWireMsg::ChannelMsg {
            mod_id: "m".into(),
            channel: "c".into(),
            target_peer: None,
            sender_peer: 0,
            payload: vec![1u8; MAX_UNRELIABLE_PAYLOAD + 1],
        };
        assert!(too_big_unrel.encode_unreliable().is_none());
        assert!(too_big_unrel.encode().is_some());
    }

    #[test]
    fn decode_unreliable_and_key_validation_reject_forged_frames() {
        // Reliable-only variants must be rejected by encode_unreliable & decode_unreliable.
        let state_set = CodemodWireMsg::StateSet {
            mod_id: "m".into(),
            table_key: "t".into(),
            entry_key: "k".into(),
            value: b"v".to_vec(),
        };
        assert!(state_set.encode_unreliable().is_none());
        let raw_state = state_set.encode().unwrap();
        assert!(CodemodWireMsg::decode_unreliable(&raw_state).is_none());

        // ChannelMsg with >1200B payload must be rejected by decode_unreliable.
        let big_ch = CodemodWireMsg::ChannelMsg {
            mod_id: "m".into(),
            channel: "c".into(),
            target_peer: None,
            sender_peer: 0,
            payload: vec![1u8; MAX_UNRELIABLE_PAYLOAD + 1],
        };
        let raw_big = big_ch.encode().unwrap();
        assert!(CodemodWireMsg::decode_unreliable(&raw_big).is_none());

        // Valid ChannelMsg & EntityUpdate pass decode_unreliable.
        let ok_ch = CodemodWireMsg::ChannelMsg {
            mod_id: "m".into(),
            channel: "c".into(),
            target_peer: None,
            sender_peer: 0,
            payload: b"ok".to_vec(),
        };
        let raw_ok = ok_ch.encode_unreliable().unwrap();
        assert_eq!(CodemodWireMsg::decode_unreliable(&raw_ok), Some(ok_ch));

        // Empty / whitespace / control-char keys rejected on both encode & decode.
        for bad_key in ["", "has space", "ctrl\nchar", "non\x7fascii"] {
            let msg = CodemodWireMsg::ModRetired {
                mod_id: bad_key.into(),
            };
            assert!(msg.encode().is_none());
            // Hand-craft raw wire frame with invalid key to test decode rejection.
            let mut raw = vec![TAG_MOD_RETIRED];
            raw.extend_from_slice(&(bad_key.len() as u16).to_le_bytes());
            raw.extend_from_slice(bad_key.as_bytes());
            assert!(CodemodWireMsg::decode(&raw).is_none());
        }
    }

    #[test]
    fn reassembler_evicts_oldest_and_prunes_stale_without_wedging() {
        let t0 = Instant::now();
        let mut r = ChunkReassembler::default();
        // Open MAX_PARTIAL_STREAMS_PER_PEER incomplete streams (chunk 0 of 2 each).
        for sid in 1..=(MAX_PARTIAL_STREAMS_PER_PEER as u16) {
            let mut item = vec![CODEMOD_REL, 0];
            item.extend_from_slice(&sid.to_le_bytes());
            item.push(0);
            item.push(2);
            item.extend_from_slice(&[0u8; 32]);
            assert!(r.push_item_at(1, &item, t0 + Duration::from_millis(u64::from(sid))).is_none());
        }
        // A new complete 2-chunk message must evict the oldest incomplete stream and succeed!
        let fresh = CodemodWireMsg::ChannelMsg {
            mod_id: "coop-demo".into(),
            channel: "chat".into(),
            target_peer: None,
            sender_peer: 1,
            payload: vec![7u8; 1500],
        };
        let chunks = encode_reliable_chunks(99, &fresh).unwrap();
        assert!(chunks.len() >= 2);
        let mut decoded = None;
        for c in chunks {
            if let Some(m) = r.push_item_at(1, &c, t0 + Duration::from_secs(1)) {
                decoded = Some(m);
            }
        }
        assert_eq!(decoded, Some(fresh));

        // Stale incomplete streams are pruned after max_age.
        r.prune_stale(t0 + Duration::from_secs(20), Duration::from_secs(15));
        assert!(r.peers.is_empty());

        // Per-stream size cap: exceeding CODEMOD_REL_MAX_MSG (30 * 1094 = 32820 > 32768) drops the stream cleanly.
        let mut big_stream = ChunkReassembler::default();
        let mut dropped = false;
        for idx in 0..32u8 {
            let mut item = vec![CODEMOD_REL, 0, 1, 0, idx, 32];
            item.extend_from_slice(&vec![0xAA; CHUNK_DATA_MAX]);
            assert!(big_stream.push_item_at(2, &item, t0).is_none());
            if idx >= 28 && !big_stream.peers.get(&2).is_some_and(|m| m.contains_key(&1)) {
                dropped = true;
                break;
            }
        }
        assert!(dropped, "stream exceeding CODEMOD_REL_MAX_MSG must be dropped");
    }
}
