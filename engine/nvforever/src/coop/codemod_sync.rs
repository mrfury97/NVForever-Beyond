//! Code Mods 0.3 Pillar 1 (`coop-net`) live engine synchronization over `nvf-coop`.
//!
//! Bridges `nvf_coop::net::Link` with `nvf_play::codemod_p3a::Phase3aBridge`
//! and dispatches `EventV03` to loaded API 0.3 mods. Zero network traffic is
//! emitted when no `net.sync` mods are active.

use super::*;
use nvf_play::codemods::host_api::phase3a::{EventV03, PeerInfo};
use nvf_coop::codemod_net::{encode_reliable_chunks, ChunkReassembler, CodemodWireMsg};
use nvf_play::codemod_p3a::Phase3aBridge;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct CodemodSync {
    pub inbound_rel: Vec<(u8, Vec<u8>)>,
    pub inbound_unrel: Vec<(u8, Vec<u8>)>,
    pub rel_resets: Vec<u8>,
    reassembler: ChunkReassembler,
    stream_seq: u16,
    was_connected: bool,
    handshake_sent: bool,
    known_peers: BTreeSet<u32>,
}

pub(super) fn pump(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    bridge: Option<Res<Phase3aBridge>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
) {
    let Some(bridge) = bridge else {
        coop.codemod.inbound_rel.clear();
        coop.codemod.inbound_unrel.clear();
        coop.codemod.rel_resets.clear();
        return;
    };

    let inbound_rel = std::mem::take(&mut coop.codemod.inbound_rel);
    let inbound_unrel = std::mem::take(&mut coop.codemod.inbound_unrel);
    let rel_resets = std::mem::take(&mut coop.codemod.rel_resets);

    let is_host = coop.is_host();
    let guest_peer_id = coop.link.as_ref().and_then(nvf_coop::net::Link::id);
    // Treat a guest as connected only once Welcomed (`link.id().is_some()`), so we
    // never misreport `local_peer_id == 0` or skip host `pid == 0` before handshake.
    let connected = coop.link.is_some() && (is_host || guest_peer_id.is_some());
    if !connected {
        if coop.codemod.was_connected {
            coop.codemod.was_connected = false;
            coop.codemod.handshake_sent = false;
            coop.codemod.known_peers.clear();
            coop.codemod.reassembler.clear();
            bridge.on_disconnected();
        }
        // Still drain any solo local pending events cleanly.
        let pending = bridge.drain_pending_events();
        dispatch_events(&pending, script.as_deref_mut(), sim.as_deref_mut());
        return;
    }

    let local_peer_id = if is_host {
        0u32
    } else {
        u32::from(guest_peer_id.expect("checked guest_peer_id"))
    };
    let rtts: HashMap<u8, u32> = coop
        .link
        .as_ref()
        .map(|l| {
            l.paths()
                .into_iter()
                .filter_map(|(id, _, rtt)| rtt.map(|d| (id, d.as_millis().min(u32::MAX as u128) as u32)))
                .collect()
        })
        .unwrap_or_default();

    let mut peers = Vec::with_capacity(coop.peers.len() + 1);
    peers.push(PeerInfo {
        peer_id: local_peer_id,
        name: coop.name.clone(),
        is_host,
        ping_ms: 0,
    });
    for (&pid, peer) in &coop.peers {
        let pid_u32 = u32::from(pid);
        if pid_u32 == local_peer_id {
            continue;
        }
        peers.push(PeerInfo {
            peer_id: pid_u32,
            name: peer.name.clone(),
            is_host: pid == 0,
            ping_ms: rtts.get(&pid).copied().unwrap_or(0),
        });
    }

    bridge.update_lobby_meta(true, is_host, local_peer_id, peers.clone());

    let mut events_to_dispatch: Vec<EventV03> = Vec::new();

    if !coop.codemod.was_connected {
        coop.codemod.was_connected = true;
        coop.codemod.handshake_sent = false;
    }
    if !coop.codemod.handshake_sent
        && bridge.has_net_sync_mods()
        && (is_host || coop.link.as_ref().and_then(nvf_coop::net::Link::id).is_some())
    {
        bridge.send_handshake(None);
        coop.codemod.handshake_sent = true;
    }

    // Track peer joins and departures.
    let current_peer_ids: BTreeSet<u32> = peers
        .iter()
        .map(|p| p.peer_id)
        .filter(|&id| id != local_peer_id)
        .collect();
    for peer in &peers {
        if peer.peer_id != local_peer_id && coop.codemod.known_peers.insert(peer.peer_id) {
            events_to_dispatch.push(bridge.on_peer_joined(peer.clone()));
        }
    }
    let departed: Vec<u32> = coop
        .codemod
        .known_peers
        .difference(&current_peer_ids)
        .copied()
        .collect();
    for pid in departed {
        coop.codemod.known_peers.remove(&pid);
        if let Ok(pid_u8) = u8::try_from(pid) {
            coop.codemod.reassembler.reset_peer(pid_u8);
        }
        events_to_dispatch.push(bridge.on_peer_left(pid));
    }

    for peer_id in rel_resets {
        coop.codemod.reassembler.reset_peer(peer_id);
        bridge.on_rel_reset(peer_id);
    }

    let now = std::time::Instant::now();
    coop.codemod
        .reassembler
        .prune_stale(now, std::time::Duration::from_secs(15));

    for (sender, item) in inbound_rel {
        if let Some(wire) = coop.codemod.reassembler.push_item_at(sender, &item, now) {
            events_to_dispatch.extend(bridge.ingest_wire(sender, true, wire));
        }
    }
    for (sender, payload) in inbound_unrel {
        if let Some(wire) = CodemodWireMsg::decode_unreliable(&payload) {
            events_to_dispatch.extend(bridge.ingest_wire(sender, false, wire));
        }
    }

    bridge.tick(time.delta_secs());
    events_to_dispatch.extend(bridge.drain_pending_events());

    dispatch_events(
        &events_to_dispatch,
        script.as_deref_mut(),
        sim.as_deref_mut(),
    );

    // Flush outbound packets over the active nvf-coop Link.
    let outbound = bridge.drain_outbound();
    if !outbound.is_empty() {
        let mut seq = coop.codemod.stream_seq;
        if let Some(link) = coop.link.as_ref() {
            for pkt in outbound {
                if pkt.reliable {
                    seq = seq.wrapping_add(1);
                    if let Some(chunks) = encode_reliable_chunks(seq, &pkt.wire) {
                        for chunk in chunks {
                            let _ = link.send_reliable(pkt.to, chunk);
                        }
                    }
                } else if let Some(raw) = pkt.wire.encode_unreliable() {
                    let _ = link.send_codemod_unreliable(pkt.to, raw);
                }
            }
        }
        coop.codemod.stream_seq = seq;
    }
}

fn dispatch_events(
    events: &[EventV03],
    script: Option<&mut nvf_play::script::ScriptState>,
    sim: Option<&mut nvf_play::sim::SimState>,
) {
    if events.is_empty() {
        return;
    }
    let (Some(script), Some(sim)) = (script, sim) else {
        return;
    };
    let Some(rt) = script.rt.as_mut() else {
        return;
    };
    for event in events {
        nvf_play::codemods::dispatch_event_v03(rt, sim, event.clone());
    }
}
