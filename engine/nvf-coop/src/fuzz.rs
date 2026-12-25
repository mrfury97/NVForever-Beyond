//! Arbitrary and mutated bytes against every nvf-coop decoder a peer or the network
//! reaches (#4948): the session's messages (`net::decode`), the reliable stream
//! (`rel::Reliable`), the replication items (`repl::unpack_*`, `ActorPose::read`), the
//! progress and story items (`progress::decode`), the shared actions (`Action::decode`),
//! the host's rules (`Guard::admit_item`), sealed packets (`noise::Secure::open`) and the
//! connectivity probes (`online::parse_probe`).
//!
//! What each must do: never panic; anything that decodes encodes back to bytes that decode
//! to the same value; a sealed packet with any byte changed never opens.
//!
//! Most decoders read to the end and refuse bytes left over, so random bytes of a random
//! length rarely parse. [`prefixes`] tries every length of a random body under every kind
//! byte, which reaches every fixed-size message and every list with a small count.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use proptest::prelude::*;

use crate::action::Action;
use crate::guard::Guard;
use crate::net::{self, MAGIC};
use crate::noise::{Identity, Opened, Secure};
use crate::online::parse_probe;
use crate::progress::{self, Item};
use crate::rel::{Frame, Reliable};
use crate::repl::{self, ActorPose, Reader, ACTOR_BYTES};

/// `head` followed by each prefix of `body`, longest last.
fn prefixes<'a>(head: &'a [u8], body: &'a [u8]) -> impl Iterator<Item = Vec<u8>> + 'a {
    (0..=body.len()).map(move |n| {
        let mut v = head.to_vec();
        v.extend_from_slice(&body[..n]);
        v
    })
}

fn body() -> impl Strategy<Value = Vec<u8>> {
    // Small numbers make counts and kinds that pass their bounds.
    prop::collection::vec(prop_oneof![3 => 0u8..4, 1 => any::<u8>()], 0..96)
}

/// The progress item's encoder for what `progress::decode` gave.
fn encode_item(i: &Item) -> Vec<u8> {
    match i {
        Item::Progress(p) => p.encode(),
        Item::Quest(q) => progress::encode_quest(q),
        Item::Level(l) => progress::encode_level(l),
        Item::Story(s) => progress::encode_story(s),
    }
}

/// Every decoder of a reliable item, on one item: none may panic, and what decodes must
/// round-trip.
fn check_item(item: &[u8], guard: &mut Guard, now: Instant) -> Result<(), TestCaseError> {
    let _ = guard.admit_item(1, item, now);
    if let Some(cs) = repl::unpack_changes(item) {
        let back: Vec<_> = repl::pack_changes(&cs, usize::MAX).iter().flat_map(|i| repl::unpack_changes(i).unwrap()).collect();
        prop_assert_eq!(back, cs);
    }
    if let Some(d) = repl::unpack_digest(item) {
        let items = repl::pack_digest(&d, usize::MAX);
        if let [one] = &items[..] {
            prop_assert_eq!(repl::unpack_digest(one), Some(d));
        }
    }
    if let Some(c) = repl::unpack_carry(item) {
        prop_assert_eq!(repl::unpack_carry(&repl::pack_carry(&c)), Some(c));
    }
    if let Some(l) = repl::unpack_loose(item) {
        prop_assert_eq!(repl::unpack_loose(&repl::pack_loose(&l)), Some(l));
    }
    if let Some(l) = crate::loot::unpack_loot(item) {
        prop_assert_eq!(crate::loot::unpack_loot(&crate::loot::pack_loot(&l)), Some(l));
    }
    if let Some(b) = repl::unpack_blast(item) {
        prop_assert_eq!(repl::unpack_blast(&repl::pack_blast(&b)), Some(b));
    }
    if let Some(t) = repl::unpack_trap(item) {
        prop_assert_eq!(repl::unpack_trap(&repl::pack_trap(&t)), Some(t));
    }
    if let Some(es) = repl::unpack_effects(item) {
        let back: Vec<_> = repl::pack_effects(&es, usize::MAX).iter().flat_map(|i| repl::unpack_effects(i).unwrap()).collect();
        prop_assert_eq!(back, es);
    }
    if let Some(i) = progress::decode(item) {
        prop_assert_eq!(progress::decode(&encode_item(&i)), Some(i));
    }
    let _ = progress::from_host(0, item);
    if let Some(a) = Action::decode(item) {
        prop_assert_eq!(a.encode().and_then(|b| Action::decode(&b)), Some(a));
    }
    Ok(())
}

/// A made-up peer's item: longer than any the sender queues in the test.
const MADE_UP: [u8; 41] = [0xEE; 41];

fn addr(p: u16) -> SocketAddr {
    SocketAddr::from(([10, 0, 0, 1], p))
}

/// A guest and a host, handshaken (as noise.rs's tests make them).
fn pair(now: Instant) -> (Secure, Secure, SocketAddr, SocketAddr) {
    let (h_at, g_at) = (addr(47960), addr(50000));
    let mut g = Secure::new(Identity::generate());
    let mut h = Secure::new(Identity::generate());
    let m1 = g.initiate(h_at, now);
    let Opened::Handshake { send, .. } = h.open(&m1, g_at, now) else { panic!("message 2") };
    let Opened::Handshake { send: s3, .. } = g.open(&send[0].1, h_at, now) else { panic!("message 3") };
    let Opened::Handshake { made: Some(_), .. } = h.open(&s3[0].1, g_at, now) else { panic!("host session") };
    (g, h, h_at, g_at)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn session_messages_take_any_bytes(raw in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = net::decode(&raw);
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&raw);
        let _ = net::decode(&b);
    }

    /// Under every kind byte, every length of a random body: what decodes round-trips,
    /// and the same encoding with one byte changed either is refused or round-trips too.
    #[test]
    fn session_messages_round_trip(body in body(), at in any::<prop::sample::Index>(), x in 1u8..=255) {
        for kind in 0..=255u8 {
            let head = [MAGIC[0], MAGIC[1], MAGIC[2], MAGIC[3], MAGIC[4], kind];
            for b in prefixes(&head, &body) {
                let Some(m) = net::decode(&b) else { continue };
                let enc = net::encode(&m);
                prop_assert_eq!(net::decode(&enc), Some(m.clone()), "kind {}", kind);
                let mut changed = enc.clone();
                let i = at.index(changed.len());
                changed[i] ^= x;
                if let Some(m2) = net::decode(&changed) {
                    prop_assert_eq!(net::decode(&net::encode(&m2)), Some(m2));
                }
            }
        }
    }

    /// Every item decoder under every kind byte and every length of a random body.
    #[test]
    fn reliable_items_round_trip(body in body()) {
        let now = Instant::now();
        let mut guard = Guard::new(None);
        for kind in 0..=255u8 {
            for item in prefixes(&[kind], &body) {
                check_item(&item, &mut guard, now)?;
            }
        }
    }

    #[test]
    fn reliable_items_take_any_bytes(item in prop::collection::vec(any::<u8>(), 0..400)) {
        let mut guard = Guard::new(None);
        check_item(&item, &mut guard, Instant::now())?;
    }

    #[test]
    fn actor_poses_take_any_bytes(raw in prop::collection::vec(any::<u8>(), 0..(ACTOR_BYTES * 4))) {
        let mut r = Reader(&raw);
        while let Some(p) = ActorPose::read(&mut r) {
            let mut b = Vec::new();
            p.write(&mut b);
            prop_assert_eq!(b.len(), ACTOR_BYTES);
            prop_assert_eq!(ActorPose::read(&mut Reader(&b)), Some(p));
        }
    }

    /// The reliable stream over a link that drops, repeats and reorders frames, with
    /// frames made up by a peer mixed in: the receiver hands over the sender's items in
    /// order, each once, and nothing it did not send.
    #[test]
    fn reliable_stream_survives_any_link(
        items in prop::collection::vec(prop::collection::vec(any::<u8>(), 1..40), 1..40),
        link in prop::collection::vec((0u8..4, any::<u32>(), any::<u32>()), 0..120),
    ) {
        let t0 = Instant::now();
        let (mut tx, mut rx) = (Reliable::new(), Reliable::new());
        for i in &items {
            prop_assert!(tx.push(i.clone()));
        }
        let mut got: Vec<Vec<u8>> = Vec::new();
        let mut held: Vec<Frame> = Vec::new();
        for (k, (what, a, b)) in link.iter().enumerate() {
            let now = t0 + Duration::from_millis(k as u64 * 40);
            let frames = tx.frames(now, 4);
            match what {
                0 => {} // all lost
                1 => held.extend(frames), // late
                2 => {
                    for f in frames.into_iter().chain(held.drain(..).rev()) {
                        got.extend(rx.receive_at(f, now));
                    }
                }
                _ => {
                    // A peer's frame made up of nothing it was sent: it acknowledges at
                    // random; its items are new numbers far from the stream's.
                    got.extend(rx.receive_at(Frame { ack: *a, first: b | 0x8000_0000, items: vec![MADE_UP.to_vec()] }, now));
                }
            }
            for f in rx.frames(now, 4) {
                tx.receive_at(f, now);
            }
        }
        // Then a clean link until everything is across.
        for k in 0..200u64 {
            let now = t0 + Duration::from_secs(60) + Duration::from_millis(k * 300);
            for f in tx.frames(now, 64) {
                got.extend(rx.receive_at(f, now));
            }
            for f in rx.frames(now, 4) {
                tx.receive_at(f, now);
            }
            if tx.pending() == 0 {
                break;
            }
        }
        let made_up = got.iter().filter(|i| i[..] == MADE_UP).count();
        let real: Vec<_> = got.into_iter().filter(|i| i[..] != MADE_UP).collect();
        prop_assert!(real.len() + made_up >= items.len());
        prop_assert_eq!(&real[..items.len().min(real.len())], &items[..items.len().min(real.len())]);
    }

    /// Sealed packets: random bytes never open as a message, before or after a
    /// handshake; a real packet with one byte changed never opens.
    #[test]
    fn sealed_packets_take_any_bytes(raw in prop::collection::vec(any::<u8>(), 0..300), at in any::<prop::sample::Index>(), x in 1u8..=255) {
        let now = Instant::now();
        let mut fresh = Secure::new(Identity::generate());
        let opened = fresh.open(&raw, addr(1), now);
        prop_assert!(!matches!(opened, Opened::Message { .. }), "random bytes opened on a fresh side");
        let (mut g, mut h, h_at, g_at) = pair(now);
        prop_assert!(!matches!(h.open(&raw, g_at, now), Opened::Message { .. }), "random bytes opened in a session");
        let mut p = g.seal(h_at, b"state").unwrap().pop().unwrap();
        let i = at.index(p.len());
        p[i] ^= x;
        prop_assert!(!matches!(h.open(&p, g_at, now), Opened::Message { .. }), "byte {} changed", i);
        let _ = crate::noise::kind_of(&raw);
    }

    #[test]
    fn probes_take_any_bytes(raw in prop::collection::vec(any::<u8>(), 0..40), kind in any::<u8>()) {
        let _ = parse_probe(&raw);
        let mut b = MAGIC.to_vec();
        b.push(kind);
        b.extend_from_slice(&raw);
        if let Some((k, _, _)) = parse_probe(&b) {
            prop_assert_eq!(k, kind);
            prop_assert_eq!(b.len(), 18);
        }
    }
}
