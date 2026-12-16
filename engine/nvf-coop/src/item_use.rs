//! Optional item-use animations on their own negotiated lane (`docs/design/coop-net-core.md`,
//! feature `7758` revision `1`, optional): eat, drink or inject events that ride an
//! unreliable, sequenced kind-32 extension packet beside the core `PlayerState` wire.
//!
//! - [`use_kind`]: wire values for the three animated use kinds (`EAT`, `DRINK`, `INJECT`).
//! - [`ItemUse`]: the player who used an item, a wrapping sequence number (`u16`), and the
//!   use kind.
//! - [`encode`] / [`decode`]: the bounded 4-byte message body (after the kind-32 extension
//!   envelope).
//! - [`Receiver`]: per-player wrapping sequence check and deduplication ([`newer`]), so
//!   repeated UDP copies play once and late/out-of-order copies are ignored.
//! - [`Sender`]: numbers the local player's animated item uses.
//! - [`check`]: the host's sender and kind checks on a guest's event; the rate is the
//!   guard's token bucket for `Kind::ItemUse` ([`RATE`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::guard::Rate;
use crate::net::COPIES;

/// Wire values for [`ItemUse::kind`]: which use animation a consumed item plays on the
/// stand-in (one value per animation [design]).
pub mod use_kind {
    /// No animation (never sent on the optional lane).
    pub const NONE: u8 = 0;
    /// Food: eating.
    pub const EAT: u8 = 1;
    /// A drink: drinking.
    pub const DRINK: u8 = 2;
    /// A stimpak or a chem: injecting.
    pub const INJECT: u8 = 3;

    /// Whether `kind` names one of the animated item-use kinds carried on the wire.
    pub fn valid(kind: u8) -> bool {
        matches!(kind, EAT | DRINK | INJECT)
    }
}

/// Exact body length of an encoded [`ItemUse`] inside a kind-32 extension envelope:
/// `player` (`u8`), `seq` (`u16` LE), `kind` (`u8`) [design].
pub const BODY_LEN: usize = 4;

/// The guard's rate for a guest's item-use packets, scaled by [`COPIES`] so each logical
/// item use may travel in `COPIES` UDP copies while flooding is bounded [design].
pub const RATE: Rate = Rate { burst: 12.0 * COPIES as f32, per_sec: 6.0 * COPIES as f32 };

/// A peer silent this long on the item-use lane starts a new sequence run [design].
pub const RESYNC: Duration = Duration::from_secs(5);

/// One animated item-use event on the optional lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemUse {
    pub player: u8,
    pub seq: u16,
    pub kind: u8,
}

/// The message body: `player`, `seq` (little-endian), `kind`. `None` when `kind` is not a
/// valid animated use ([`use_kind::valid`]).
pub fn encode(u: &ItemUse) -> Option<[u8; BODY_LEN]> {
    if !use_kind::valid(u.kind) {
        return None;
    }
    let seq = u.seq.to_le_bytes();
    Some([u.player, seq[0], seq[1], u.kind])
}

/// A body as [`encode`] wrote it (`None` for any other length or an unknown `kind`).
pub fn decode(b: &[u8]) -> Option<ItemUse> {
    if b.len() != BODY_LEN {
        return None;
    }
    let kind = b[3];
    if !use_kind::valid(kind) {
        return None;
    }
    Some(ItemUse { player: b[0], seq: u16::from_le_bytes([b[1], b[2]]), kind })
}

/// Whether `seq` is after `last` on the wrapping `u16` circle (within half of it).
pub fn newer(seq: u16, last: u16) -> bool {
    let d = seq.wrapping_sub(last);
    d != 0 && d < 0x8000
}

/// Why the host refuses a guest's item-use event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `kind` is not a valid animated use (`EAT`, `DRINK`, `INJECT`).
    Kind,
    /// `player` is not the sender's own id.
    Player,
}

/// The host's checks on an item-use event from guest `sender` (the rate is the guard's
/// bucket).
pub fn check(sender: u8, u: &ItemUse) -> Result<(), Refusal> {
    if !use_kind::valid(u.kind) {
        return Err(Refusal::Kind);
    }
    if u.player != sender {
        return Err(Refusal::Player);
    }
    Ok(())
}

/// The order and duplicate check on item-use events heard: one run per player.
#[derive(Default)]
pub struct Receiver {
    last: HashMap<u8, (u16, Instant)>,
}

impl Receiver {
    /// Whether the event is taken: the first of a run, or newer than the newest taken from
    /// this player. Duplicate copies and out-of-order older packets are dropped.
    pub fn take(&mut self, player: u8, seq: u16, now: Instant) -> bool {
        match self.last.get_mut(&player) {
            Some((last, at)) if now.saturating_duration_since(*at) < RESYNC => {
                if !newer(seq, *last) {
                    return false;
                }
                *last = seq;
                *at = now;
                true
            }
            _ => {
                self.last.insert(player, (seq, now));
                true
            }
        }
    }

    /// Forget a player (it left or reconnected).
    pub fn forget(&mut self, player: u8) {
        self.last.remove(&player);
    }

    /// Forget every player (e.g. guest renegotiating or moving host).
    pub fn clear(&mut self) {
        self.last.clear();
    }
}

/// Numbers the local player's animated item-use events.
#[derive(Default)]
pub struct Sender {
    next: u16,
}

impl Sender {
    /// The next event for `player`; `None` when `kind` is not an animated use.
    pub fn next(&mut self, player: u8, kind: u8) -> Option<ItemUse> {
        if !use_kind::valid(kind) {
            return None;
        }
        let seq = self.next;
        self.next = self.next.wrapping_add(1);
        Some(ItemUse { player, seq, kind })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_bounds() {
        for kind in [use_kind::EAT, use_kind::DRINK, use_kind::INJECT] {
            let u = ItemUse { player: 3, seq: 0xABCD, kind };
            let bytes = encode(&u).unwrap();
            assert_eq!(bytes.len(), BODY_LEN);
            assert_eq!(decode(&bytes), Some(u));
        }
        assert!(encode(&ItemUse { player: 1, seq: 0, kind: use_kind::NONE }).is_none());
        assert!(encode(&ItemUse { player: 1, seq: 0, kind: use_kind::INJECT + 1 }).is_none());
        assert!(decode(&[]).is_none());
        assert!(decode(&[1, 0, 0]).is_none());
        assert!(decode(&[1, 0, 0, use_kind::EAT, 0]).is_none());
        assert!(decode(&[1, 0, 0, use_kind::NONE]).is_none());
        assert!(decode(&[1, 0, 0, use_kind::INJECT + 1]).is_none());
    }

    #[test]
    fn newer_wraps() {
        assert!(newer(1, 0));
        assert!(!newer(0, 0));
        assert!(!newer(0, 1));
        assert!(newer(2, 65534));
        assert!(!newer(65534, 2));
    }

    #[test]
    fn receiver_drops_duplicates_and_out_of_order() {
        let t = Instant::now();
        let mut r = Receiver::default();
        assert!(r.take(1, 10, t));
        assert!(!r.take(1, 10, t), "duplicate UDP copy");
        assert!(r.take(1, 12, t));
        assert!(!r.take(1, 11, t), "out of order");
        assert!(r.take(2, 0, t), "another player has its own run");
    }

    #[test]
    fn receiver_wraps_forgets_clears_and_resyncs() {
        let t = Instant::now();
        let mut r = Receiver::default();
        assert!(r.take(1, 65534, t));
        assert!(r.take(1, 1, t));
        assert!(!r.take(1, 65535, t));
        assert!(r.take(1, 0, t + RESYNC + Duration::from_millis(1)));
        r.forget(1);
        assert!(r.take(1, 0, t));
        r.clear();
        assert!(r.take(1, 0, t));
    }

    #[test]
    fn sender_numbers_wraps_and_rejects_invalid_kind() {
        let mut s = Sender { next: u16::MAX };
        assert!(s.next(0, use_kind::NONE).is_none());
        assert!(s.next(0, 9).is_none());
        assert_eq!(s.next(2, use_kind::EAT), Some(ItemUse { player: 2, seq: u16::MAX, kind: use_kind::EAT }));
        assert_eq!(s.next(2, use_kind::DRINK), Some(ItemUse { player: 2, seq: 0, kind: use_kind::DRINK }));
    }

    #[test]
    fn host_checks() {
        assert_eq!(check(2, &ItemUse { player: 2, seq: 0, kind: use_kind::INJECT }), Ok(()));
        assert_eq!(check(2, &ItemUse { player: 3, seq: 0, kind: use_kind::EAT }), Err(Refusal::Player));
        assert_eq!(check(2, &ItemUse { player: 0, seq: 0, kind: use_kind::EAT }), Err(Refusal::Player));
        assert_eq!(check(2, &ItemUse { player: 2, seq: 0, kind: use_kind::NONE }), Err(Refusal::Kind));
        assert_eq!(check(2, &ItemUse { player: 2, seq: 0, kind: use_kind::INJECT + 1 }), Err(Refusal::Kind));
    }
}
