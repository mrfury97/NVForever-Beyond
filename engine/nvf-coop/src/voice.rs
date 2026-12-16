//! Proximity voice on its own lane (docs/design/coop-voice.md, "Lane"): encoded voice
//! frames that ride an unreliable, sequenced message beside the reliable stream. A frame
//! is opaque bytes here (the audio half's codec is not this crate's); a late or repeated
//! frame is dropped by the receiver and never resent.
//!
//! - [`VoiceFrame`]: the player who spoke, a sequence number (wrapping `u16`), the bytes.
//! - [`encode`] / [`decode`]: the message's body (after the net layer's header).
//! - [`Receiver`]: the order check, one run per speaker ([`newer`]).
//! - [`Sender`]: numbers a player's own frames.
//! - [`check`]: the host's size and sender checks on a guest's frame; the rate is the
//!   guard's token bucket for `Kind::Voice` ([`RATE`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::guard::Rate;

/// The most one frame's bytes take [design: an Opus 20 ms frame is about 40-160 bytes].
pub const VOICE_FRAME_MAX: usize = 512;
/// Frames a player may send at once after a quiet spell [design].
pub const VOICE_BURST: f32 = 10.0;
/// Frames a player may send a second in the long run [design: 50 a second is 20 ms
/// frames; 10 more for the clock's drift].
pub const VOICE_RATE: f32 = 60.0;
/// The guard's rate for a guest's voice frames.
pub const RATE: Rate = Rate { burst: VOICE_BURST, per_sec: VOICE_RATE };
/// A speaker silent this long starts a new run: its next frame is taken whatever its
/// `seq` [design].
pub const VOICE_RESYNC: Duration = Duration::from_secs(2);
/// Bytes before the data: the player and the sequence number.
const HEAD: usize = 3;

/// One encoded voice frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFrame {
    pub player: u8,
    pub seq: u16,
    pub data: Vec<u8>,
}

/// The message body: `player`, `seq` (little-endian), then the bytes. None when the data
/// is over [`VOICE_FRAME_MAX`].
pub fn encode(f: &VoiceFrame) -> Option<Vec<u8>> {
    if f.data.len() > VOICE_FRAME_MAX {
        return None;
    }
    let mut b = Vec::with_capacity(HEAD + f.data.len());
    b.push(f.player);
    b.extend_from_slice(&f.seq.to_le_bytes());
    b.extend_from_slice(&f.data);
    Some(b)
}

/// A body as [`encode`] wrote it (None: cut short, or the data over [`VOICE_FRAME_MAX`]).
pub fn decode(b: &[u8]) -> Option<VoiceFrame> {
    if b.len() < HEAD || b.len() - HEAD > VOICE_FRAME_MAX {
        return None;
    }
    Some(VoiceFrame { player: b[0], seq: u16::from_le_bytes([b[1], b[2]]), data: b[HEAD..].to_vec() })
}

/// Whether `seq` is after `last` on the wrapping `u16` circle (within half of it).
pub fn newer(seq: u16, last: u16) -> bool {
    let d = seq.wrapping_sub(last);
    d != 0 && d < 0x8000
}

/// Why the host refuses a guest's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The data is over [`VOICE_FRAME_MAX`].
    Size,
    /// `player` is not the sender's own id.
    Player,
}

/// The host's checks on a frame from guest `sender` (the rate is the guard's bucket).
pub fn check(sender: u8, f: &VoiceFrame) -> Result<(), Refusal> {
    if f.data.len() > VOICE_FRAME_MAX {
        return Err(Refusal::Size);
    }
    if f.player != sender {
        return Err(Refusal::Player);
    }
    Ok(())
}

/// The order check on frames heard: one run per speaker.
#[derive(Default)]
pub struct Receiver {
    last: HashMap<u8, (u16, Instant)>,
}

impl Receiver {
    /// Whether the frame is taken: the first of a run, or newer than the newest taken from
    /// this speaker. A late, repeated or reordered frame is not.
    pub fn take(&mut self, player: u8, seq: u16, now: Instant) -> bool {
        match self.last.get_mut(&player) {
            Some((last, at)) if now.saturating_duration_since(*at) < VOICE_RESYNC => {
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

    /// Forget a speaker (it left).
    pub fn forget(&mut self, player: u8) {
        self.last.remove(&player);
    }
}

/// Numbers the local player's frames.
#[derive(Default)]
pub struct Sender {
    next: u16,
}

impl Sender {
    /// The next frame for `player`; None when `data` is over [`VOICE_FRAME_MAX`].
    pub fn frame(&mut self, player: u8, data: Vec<u8>) -> Option<VoiceFrame> {
        if data.len() > VOICE_FRAME_MAX {
            return None;
        }
        let seq = self.next;
        self.next = self.next.wrapping_add(1);
        Some(VoiceFrame { player, seq, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(player: u8, seq: u16, n: usize) -> VoiceFrame {
        VoiceFrame { player, seq, data: vec![7; n] }
    }

    #[test]
    fn round_trips_and_bounds() {
        for n in [0, 1, 160, VOICE_FRAME_MAX] {
            let f = frame(3, 0xABCD, n);
            assert_eq!(decode(&encode(&f).unwrap()), Some(f));
        }
        assert!(encode(&frame(1, 1, VOICE_FRAME_MAX + 1)).is_none());
        assert!(decode(&[1, 2]).is_none());
        assert!(decode(&[0; HEAD + VOICE_FRAME_MAX + 1]).is_none());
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
    fn receiver_drops_late_and_repeated() {
        let t = Instant::now();
        let mut r = Receiver::default();
        assert!(r.take(1, 100, t));
        assert!(!r.take(1, 100, t));
        assert!(r.take(1, 103, t));
        assert!(!r.take(1, 101, t), "late");
        assert!(r.take(1, 104, t));
        assert!(r.take(2, 5, t), "another speaker has its own run");
    }

    #[test]
    fn receiver_wraps_and_resyncs() {
        let t = Instant::now();
        let mut r = Receiver::default();
        assert!(r.take(1, 65534, t));
        assert!(r.take(1, 1, t));
        assert!(!r.take(1, 65535, t));
        // Silent past the resync time: a restarted sender is heard from its start.
        assert!(r.take(1, 5, t + VOICE_RESYNC + Duration::from_millis(1)));
        r.forget(1);
        assert!(r.take(1, 0, t));
    }

    #[test]
    fn sender_numbers_and_wraps() {
        let mut s = Sender { next: 65535 };
        assert_eq!(s.frame(0, vec![1]).unwrap().seq, 65535);
        assert_eq!(s.frame(0, vec![1]).unwrap().seq, 0);
        assert!(s.frame(0, vec![0; VOICE_FRAME_MAX + 1]).is_none());
    }

    #[test]
    fn host_checks() {
        assert_eq!(check(2, &frame(2, 0, VOICE_FRAME_MAX)), Ok(()));
        assert_eq!(check(2, &frame(2, 0, VOICE_FRAME_MAX + 1)), Err(Refusal::Size));
        assert_eq!(check(2, &frame(3, 0, 10)), Err(Refusal::Player));
        assert_eq!(check(2, &frame(0, 0, 10)), Err(Refusal::Player));
    }
}
