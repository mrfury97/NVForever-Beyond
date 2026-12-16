//! The jitter buffer of one remote player's voice [design].
//!
//! Frames come off the lane in sequence order as far as the lane goes (it already drops
//! late and duplicate ones), but they come in bursts, and some never come. The buffer
//! holds [`TARGET`] frames (60 ms) before it starts, then hands one frame per 20 ms tick
//! to the decoder ([`Playout`]):
//!
//! - the next frame, when it is there ([`Playout::Frame`]);
//! - when it is missing but the one after it is held, a recovery from that frame's
//!   in-band redundancy ([`Playout::Recover`], Opus FEC);
//! - when both are missing, the decoder's own concealment ([`Playout::Conceal`]), for at
//!   most [`MAX_CONCEAL`] frames in a row, then the stream is over ([`Playout::Silence`]);
//! - a frame that arrives after its tick has passed is late and dropped.
//!
//! A run that falls behind (more than [`MAX_DEPTH`] frames held) skips its oldest frames
//! to catch up. A frame far ahead of what is expected, or any frame after the stream has
//! gone quiet, starts a new run: sequence numbers are `u16` and wrap.

use std::collections::VecDeque;

/// Frames held before playing starts: 60 ms [design].
pub const TARGET: usize = 3;
/// Frames held at most; more are skipped from the old end: 160 ms [design].
pub const MAX_DEPTH: usize = 8;
/// Missing frames in a row that are concealed before the stream counts as over [design].
pub const MAX_CONCEAL: u32 = 4;
/// A frame this far ahead of the next one expected starts a new run [design].
pub const MAX_AHEAD: u16 = 32;

/// What the decoder is to do for one 20 ms tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playout {
    /// Decode this packet.
    Frame(Vec<u8>),
    /// A frame was lost: rebuild it from this (the next) packet's redundancy; the packet
    /// itself comes out of the next tick as a [`Playout::Frame`].
    Recover(Vec<u8>),
    /// A frame was lost and nothing follows yet: conceal it.
    Conceal,
    /// Nothing is playing.
    Silence,
}

/// What the buffer has counted, for the log and the tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JitterStats {
    pub late: u32,
    pub duplicate: u32,
    pub recovered: u32,
    pub concealed: u32,
    pub skipped: u32,
    pub restarts: u32,
}

#[derive(Debug)]
pub struct JitterBuffer {
    /// Frame `next + i` is `slots[i]`.
    slots: VecDeque<Option<Vec<u8>>>,
    next: u16,
    state: State,
    lost_run: u32,
    pub stats: JitterStats,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Nothing held, nothing playing: the next frame starts a run.
    Idle,
    /// Holding frames until [`TARGET`] are in.
    Filling,
    Playing,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        JitterBuffer { slots: VecDeque::new(), next: 0, state: State::Idle, lost_run: 0, stats: JitterStats::default() }
    }
}

impl JitterBuffer {
    pub fn new() -> JitterBuffer {
        JitterBuffer::default()
    }

    /// Whether a stream is playing or filling.
    pub fn active(&self) -> bool {
        self.state != State::Idle
    }

    fn held(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    fn restart(&mut self, seq: u16) {
        self.slots.clear();
        self.next = seq;
        self.lost_run = 0;
        self.state = State::Filling;
    }

    /// A frame from the lane.
    pub fn push(&mut self, seq: u16, data: Vec<u8>) {
        if self.state == State::Idle {
            self.restart(seq);
        }
        let offset = seq.wrapping_sub(self.next) as i16;
        if offset < 0 {
            // Before the next one expected. While filling, a frame a little early moves
            // the start back (reordered at the start of a run); otherwise it is late.
            let back = offset.unsigned_abs();
            if self.state == State::Filling && back <= MAX_DEPTH as u16 {
                for _ in 0..back {
                    self.slots.push_front(None);
                }
                self.next = seq;
                self.slots[0] = Some(data);
            } else {
                self.stats.late += 1;
            }
            return;
        }
        let offset = offset as u16;
        if offset >= MAX_AHEAD {
            self.stats.restarts += 1;
            self.restart(seq);
            self.slots.push_back(Some(data));
            return;
        }
        let i = offset as usize;
        while self.slots.len() <= i {
            self.slots.push_back(None);
        }
        if self.slots[i].is_some() {
            self.stats.duplicate += 1;
        } else {
            self.slots[i] = Some(data);
        }
        // Behind by too much: skip the oldest frames.
        while self.held() > MAX_DEPTH {
            self.slots.pop_front();
            self.next = self.next.wrapping_add(1);
            self.stats.skipped += 1;
            while matches!(self.slots.front(), Some(None)) {
                self.slots.pop_front();
                self.next = self.next.wrapping_add(1);
            }
        }
    }

    fn advance(&mut self) -> Option<Vec<u8>> {
        self.next = self.next.wrapping_add(1);
        self.slots.pop_front().flatten()
    }

    /// One 20 ms tick of playout.
    pub fn pop(&mut self) -> Playout {
        match self.state {
            State::Idle => return Playout::Silence,
            State::Filling => {
                if self.held() < TARGET {
                    return Playout::Silence;
                }
                self.state = State::Playing;
            }
            State::Playing => {}
        }
        if matches!(self.slots.front(), Some(Some(_))) {
            self.lost_run = 0;
            return Playout::Frame(self.advance().unwrap_or_default());
        }
        // The next frame is missing.
        if let Some(Some(after)) = self.slots.get(1) {
            let after = after.clone();
            self.advance();
            self.lost_run = 0;
            self.stats.recovered += 1;
            return Playout::Recover(after);
        }
        if self.lost_run >= MAX_CONCEAL {
            self.slots.clear();
            self.state = State::Idle;
            self.lost_run = 0;
            return Playout::Silence;
        }
        self.lost_run += 1;
        self.stats.concealed += 1;
        self.advance();
        Playout::Conceal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(n: u16) -> Vec<u8> {
        vec![n as u8, (n >> 8) as u8]
    }

    /// Runs a schedule: frame `i` (sequence `base + i`) arrives at `arrive[i]` ms
    /// (`None` is lost); the playout ticks every 20 ms from 0. Returns what every tick
    /// played, and the buffer.
    fn run(base: u16, arrive: &[Option<u32>], ticks: u32) -> (Vec<Playout>, JitterBuffer) {
        let mut b = JitterBuffer::new();
        let mut out = Vec::new();
        for t in 0..ticks {
            // Arrivals in this tick's window, in arrival-time order.
            let mut due: Vec<(u32, usize)> = arrive.iter().enumerate().filter_map(|(i, a)| a.filter(|&a| a.div_ceil(20) == t).map(|a| (a, i))).collect();
            due.sort();
            for (_, i) in due {
                b.push(base.wrapping_add(i as u16), pkt(i as u16));
            }
            out.push(b.pop());
        }
        (out, b)
    }

    fn frames(out: &[Playout]) -> Vec<Vec<u8>> {
        out.iter().filter_map(|p| if let Playout::Frame(d) = p { Some(d.clone()) } else { None }).collect()
    }

    /// What played up to the last real frame: after it the stream is over and the buffer
    /// conceals and goes quiet by design.
    fn while_streaming(out: &[Playout]) -> &[Playout] {
        let last = out.iter().rposition(|p| matches!(p, Playout::Frame(_))).unwrap_or(0);
        &out[..=last]
    }

    fn count(out: &[Playout], f: impl Fn(&Playout) -> bool) -> usize {
        while_streaming(out).iter().filter(|p| f(p)).count()
    }

    #[test]
    fn steady_stream_plays_every_frame_in_order_after_the_target_fills() {
        let arrive: Vec<_> = (0..20).map(|i| Some(i * 20)).collect();
        let (out, b) = run(100, &arrive, 30);
        // Silence until 3 frames are in (ticks 0..2), then every frame once, in order.
        assert!(out[..2].iter().all(|p| *p == Playout::Silence));
        let got = frames(&out);
        assert_eq!(got, (0..20u16).map(pkt).collect::<Vec<_>>());
        assert_eq!(b.stats.late, 0);
        assert_eq!(count(&out, |p| matches!(p, Playout::Conceal | Playout::Recover(_))), 0);
    }

    #[test]
    fn jitter_under_the_target_is_absorbed() {
        // Each frame is up to 40 ms late, in a pattern; the 60 ms of buffer holds it.
        let arrive: Vec<_> = (0..40u32).map(|i| Some(i * 20 + [0, 35, 10, 40, 5, 25][(i % 6) as usize])).collect();
        let (out, b) = run(0, &arrive, 60);
        let got = frames(&out);
        assert_eq!(got, (0..40u16).map(pkt).collect::<Vec<_>>());
        assert_eq!(b.stats.late, 0);
        assert_eq!(count(&out, |p| matches!(p, Playout::Conceal | Playout::Recover(_))), 0);
    }

    #[test]
    fn a_reordered_pair_plays_in_order() {
        // Frame 5 arrives after frame 6 but before its tick.
        let mut arrive: Vec<_> = (0..12u32).map(|i| Some(i * 20)).collect();
        arrive[5] = Some(5 * 20 + 15);
        arrive[6] = Some(6 * 20 - 10);
        let (out, b) = run(0, &arrive, 20);
        assert_eq!(frames(&out), (0..12u16).map(pkt).collect::<Vec<_>>());
        assert_eq!(b.stats.late, 0);
    }

    #[test]
    fn a_frame_after_its_tick_is_dropped_late() {
        let mut b = JitterBuffer::new();
        for i in 0..5 {
            b.push(i, pkt(i));
        }
        assert_eq!(b.pop(), Playout::Frame(pkt(0)));
        assert_eq!(b.pop(), Playout::Frame(pkt(1)));
        b.push(0, pkt(0));
        b.push(1, pkt(1));
        assert_eq!(b.stats.late, 2);
        assert_eq!(b.pop(), Playout::Frame(pkt(2)));
    }

    #[test]
    fn a_duplicate_is_counted_and_ignored() {
        let mut b = JitterBuffer::new();
        b.push(7, pkt(7));
        b.push(7, pkt(7));
        assert_eq!(b.stats.duplicate, 1);
    }

    #[test]
    fn one_lost_frame_is_recovered_from_the_next() {
        let mut arrive: Vec<_> = (0..12u32).map(|i| Some(i * 20)).collect();
        arrive[6] = None;
        let (out, b) = run(0, &arrive, 20);
        assert!(out.contains(&Playout::Recover(pkt(7))));
        assert_eq!(b.stats.recovered, 1);
        assert_eq!(count(&out, |p| *p == Playout::Conceal), 0);
        // The frame after the recovery still plays as a frame.
        assert!(frames(&out).contains(&pkt(7)));
    }

    #[test]
    fn two_lost_in_a_row_conceal_then_recover() {
        let mut arrive: Vec<_> = (0..14u32).map(|i| Some(i * 20)).collect();
        arrive[6] = None;
        arrive[7] = None;
        let (out, b) = run(0, &arrive, 22);
        assert_eq!(count(&out, |p| *p == Playout::Conceal), 1);
        assert_eq!(b.stats.recovered, 1);
        let i = out.iter().position(|p| *p == Playout::Conceal).unwrap();
        assert_eq!(out[i + 1], Playout::Recover(pkt(8)));
    }

    #[test]
    fn a_stream_that_stops_is_concealed_briefly_then_silent_and_restarts() {
        let arrive: Vec<_> = (0..6u32).map(|i| Some(i * 20)).collect();
        let (out, mut b) = run(0, &arrive, 30);
        let concealed = out.iter().filter(|p| **p == Playout::Conceal).count();
        assert_eq!(concealed as u32, MAX_CONCEAL);
        assert_eq!(*out.last().unwrap(), Playout::Silence);
        assert!(!b.active());
        // A new run at an unrelated sequence number plays from its own start.
        for i in 0..3 {
            b.push(40_000 + i, pkt(i));
        }
        assert_eq!(b.pop(), Playout::Frame(pkt(0)));
    }

    #[test]
    fn sequence_numbers_wrap() {
        let arrive: Vec<_> = (0..10u32).map(|i| Some(i * 20)).collect();
        let (out, b) = run(65_532, &arrive, 20);
        assert_eq!(frames(&out).len(), 10);
        assert_eq!(b.stats.late, 0);
    }

    #[test]
    fn a_jump_far_ahead_starts_a_new_run() {
        let mut b = JitterBuffer::new();
        for i in 0..4 {
            b.push(i, pkt(i));
        }
        b.push(1000, pkt(1000));
        assert_eq!(b.stats.restarts, 1);
        b.push(1001, pkt(1001));
        b.push(1002, pkt(1002));
        assert_eq!(b.pop(), Playout::Frame(pkt(1000)));
    }

    #[test]
    fn a_burst_after_a_stall_skips_to_catch_up() {
        let mut b = JitterBuffer::new();
        for i in 0..20 {
            b.push(i, pkt(i));
        }
        assert!(b.stats.skipped > 0);
        assert!(b.held() <= MAX_DEPTH);
        // It plays the newest frames, in order.
        let Playout::Frame(first) = b.pop() else { panic!("frame") };
        let Playout::Frame(second) = b.pop() else { panic!("frame") };
        assert!(first[0] < second[0] && first[0] >= 20 - MAX_DEPTH as u8);
    }

    #[test]
    fn nothing_is_played_before_the_target_is_held() {
        let mut b = JitterBuffer::new();
        b.push(0, pkt(0));
        b.push(1, pkt(1));
        assert_eq!(b.pop(), Playout::Silence);
        b.push(2, pkt(2));
        assert_eq!(b.pop(), Playout::Frame(pkt(0)));
    }
}
