//! One remote player's voice as a sound source for `audio_out`: an endless mono stream at
//! 48 kHz that plays what the game thread has decoded into its ring, silence where the ring
//! is empty. It plays through `sfx::Panned` (placed at the speaker's head, panned for the
//! listener, through the room's reverb like any world sound); the loudness (distance
//! falloff, Voice Volume, Mute) is a gain the game thread sets on it, eased here so it does
//! not click.

use std::collections::VecDeque;
use std::num::NonZero;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::asset::Asset;
use bevy::audio::{ChannelCount, Decodable, Sample, SampleRate, Source};
use bevy::reflect::TypePath;
use rodio::source::SeekError;

use super::codec::RATE;

/// The most the ring holds (samples, 400 ms); more is dropped from the old end, so a
/// stalled audio thread does not leave the voice behind [design].
pub const RING_MAX: usize = (RATE as usize) * 4 / 10;

/// How long the gain takes to move a whole unit (samples, 20 ms) [design].
const GAIN_EASE: f32 = 1.0 / (RATE as f32 * 0.02);

/// The samples of one speaker and the gain they play at, shared by the game thread (which
/// fills the ring and sets the gain) and the audio thread (which drains it).
#[derive(Clone, Debug)]
pub struct VoiceLine {
    ring: Arc<Mutex<VecDeque<f32>>>,
    gain: Arc<AtomicU32>,
}

impl Default for VoiceLine {
    fn default() -> Self {
        VoiceLine { ring: Arc::new(Mutex::new(VecDeque::with_capacity(RING_MAX))), gain: Arc::new(AtomicU32::new(0f32.to_bits())) }
    }
}

impl VoiceLine {
    /// Adds decoded samples.
    pub fn push(&self, samples: &[f32]) {
        let Ok(mut ring) = self.ring.lock() else { return };
        ring.extend(samples.iter().copied());
        let over = ring.len().saturating_sub(RING_MAX);
        if over > 0 {
            ring.drain(..over);
        }
    }

    pub fn set_gain(&self, g: f32) {
        self.gain.store(if g.is_finite() { g.max(0.0) } else { 0.0 }.to_bits(), Ordering::Relaxed);
    }

    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }

    /// Samples waiting.
    pub fn queued(&self) -> usize {
        self.ring.lock().map_or(0, |r| r.len())
    }
}

/// The sound asset of a [`VoiceLine`].
#[derive(Asset, TypePath, Clone, Debug)]
pub struct VoiceStream(pub VoiceLine);

pub struct VoiceStreamDecoder {
    line: VoiceLine,
    gain: f32,
}

impl Iterator for VoiceStreamDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let target = self.line.gain();
        self.gain += (target - self.gain).clamp(-GAIN_EASE, GAIN_EASE);
        // The audio thread never waits for the game thread: a ring busy at this moment is
        // an empty one (one sample of silence).
        let s = self.line.ring.try_lock().ok().and_then(|mut r| r.pop_front()).unwrap_or(0.0);
        Some(s * self.gain)
    }
}

impl Source for VoiceStreamDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        NonZero::<u16>::MIN
    }

    fn sample_rate(&self) -> SampleRate {
        NonZero::new(RATE).unwrap_or(NonZero::<u32>::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, _: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported { underlying_source: "a live voice" })
    }
}

impl Decodable for VoiceStream {
    type Decoder = VoiceStreamDecoder;

    fn decoder(&self) -> Self::Decoder {
        VoiceStreamDecoder { line: self.0.clone(), gain: 0.0 }
    }
}

/// The loudness of a voice at `distance` game units from the listener, with the host's
/// Voice Range `range`: full within [`NEAR`] of it, then falling to nothing at the range
/// in a squared line (the sound dies off faster than a straight line, as a voice does)
/// [design: the original has no voice chat; the numbers are NVForever's].
pub fn distance_gain(distance: f32, range: f32) -> f32 {
    if !(distance.is_finite() && range.is_finite()) || range <= 0.0 || distance >= range {
        return 0.0;
    }
    let near = range * NEAR;
    if distance <= near {
        return 1.0;
    }
    let left = 1.0 - (distance - near) / (range - near);
    left * left
}

/// The part of the range inside which a voice is at full strength [design].
pub const NEAR: f32 = 0.1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_full_near_falls_squared_and_is_gone_at_the_range() {
        let range = 2000.0;
        assert_eq!(distance_gain(0.0, range), 1.0);
        assert_eq!(distance_gain(range * NEAR, range), 1.0);
        let mid = distance_gain(range * (NEAR + 1.0) / 2.0, range);
        assert!((mid - 0.25).abs() < 1e-5, "half way is a quarter: {mid}");
        assert_eq!(distance_gain(range, range), 0.0);
        assert_eq!(distance_gain(range * 3.0, range), 0.0);
        let mut last = 1.0;
        for i in 0..=100 {
            let g = distance_gain(range * i as f32 / 100.0, range);
            assert!(g <= last + 1e-6, "never louder farther away");
            last = g;
        }
    }

    #[test]
    fn nonsense_distances_are_silent() {
        assert_eq!(distance_gain(f32::NAN, 100.0), 0.0);
        assert_eq!(distance_gain(10.0, 0.0), 0.0);
        assert_eq!(distance_gain(10.0, f32::INFINITY), 0.0);
    }

    #[test]
    fn the_stream_plays_the_ring_then_silence_and_eases_the_gain() {
        let line = VoiceLine::default();
        let stream = VoiceStream(line.clone());
        let mut d = stream.decoder();
        line.push(&[1.0; 10]);
        line.set_gain(1.0);
        let out: Vec<f32> = (0..12).map(|_| d.next().unwrap()).collect();
        // The gain starts at 0 and rises over 20 ms: the first samples are quiet.
        assert!(out[0] < 0.01 && out[1] > out[0]);
        // Past the ring's end: silence, never the end of the stream.
        assert_eq!(out[10], 0.0);
        assert_eq!(out[11], 0.0);
        assert!(d.next().is_some());
        assert_eq!(d.channels().get(), 1);
        assert_eq!(d.sample_rate().get(), RATE);
    }

    #[test]
    fn the_ring_keeps_the_newest_samples_when_it_overflows() {
        let line = VoiceLine::default();
        line.push(&vec![0.5; RING_MAX]);
        line.push(&[0.9; 100]);
        assert_eq!(line.queued(), RING_MAX);
        let mut d = VoiceStream(line.clone()).decoder();
        line.set_gain(1.0);
        // Skip the ease, then the newest samples come last.
        for _ in 0..RING_MAX - 100 {
            d.next();
        }
        assert!((0..100).map(|_| d.next().unwrap()).all(|s| (s - 0.9).abs() < 1e-4));
    }

    #[test]
    fn a_gain_that_is_not_a_number_is_silence() {
        let line = VoiceLine::default();
        line.set_gain(f32::NAN);
        assert_eq!(line.gain(), 0.0);
        line.set_gain(-1.0);
        assert_eq!(line.gain(), 0.0);
    }
}
