//! Talk modes, the level meter and the microphone's conversion to the codec's format
//! (48 kHz mono) [design].

use super::codec::{FRAME, RATE};

/// How the microphone is opened to the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TalkMode {
    /// Sent while the "Voice: Push to Talk" control is held.
    #[default]
    PushToTalk,
    /// Sent while the voice is over the threshold, and for [`HANG_FRAMES`] after.
    OpenMic,
}

impl TalkMode {
    pub const ALL: [TalkMode; 2] = [TalkMode::PushToTalk, TalkMode::OpenMic];

    pub fn name(self) -> &'static str {
        match self {
            TalkMode::PushToTalk => "Push to Talk",
            TalkMode::OpenMic => "Open Mic",
        }
    }

    pub fn from_index(i: i64) -> TalkMode {
        TalkMode::ALL.get(i.max(0) as usize).copied().unwrap_or_default()
    }

    pub fn index(self) -> i64 {
        TalkMode::ALL.iter().position(|&m| m == self).unwrap_or(0) as i64
    }
}

/// Open Mic keeps sending this many frames (200 ms) after the voice falls under the
/// threshold, so the ends of words are not cut [design].
pub const HANG_FRAMES: u32 = 10;
/// The default Open Mic threshold, on the level meter's scale (0 to 1; the meter shows the
/// square root of the frame's level, so the quiet end has room) [design].
pub const DEFAULT_THRESHOLD: f32 = 0.2;

/// Decides, frame by frame, whether the microphone is being sent.
#[derive(Debug, Default)]
pub struct Gate {
    hang: u32,
}

impl Gate {
    /// One 20 ms frame: `level` is its [`rms`], `held` the Push to Talk control.
    pub fn open(&mut self, mode: TalkMode, level: f32, threshold: f32, held: bool) -> bool {
        match mode {
            TalkMode::PushToTalk => {
                self.hang = 0;
                held
            }
            TalkMode::OpenMic => {
                if level >= threshold {
                    self.hang = HANG_FRAMES;
                    true
                } else if self.hang > 0 {
                    self.hang -= 1;
                    true
                } else {
                    false
                }
            }
        }
    }
}

/// The level of a frame: its root mean square, 0 to 1.
pub fn rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt()
}

/// What the settings row's level meter shows: the frame level with a quick rise and a
/// slow fall (a bar about a second long to empty) [design].
#[derive(Debug, Default)]
pub struct Meter {
    pub value: f32,
}

impl Meter {
    /// Meter fall per 20 ms frame.
    pub const FALL: f32 = 0.04;

    pub fn feed(&mut self, level: f32) {
        // The scale is not linear: speech sits low in the range, so the bar shows its
        // square root.
        let shown = level.clamp(0.0, 1.0).sqrt();
        self.value = if shown > self.value { shown } else { (self.value - Self::FALL).max(shown) };
    }
}

/// A float sample to the codec's 16 bits, clipped.
pub fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Converts the device's interleaved stream to 48 kHz mono and cuts it into 20 ms
/// frames. Down-sampling averages the input each output sample covers; up-sampling
/// interpolates between neighbours.
pub struct Mono48 {
    channels: usize,
    step: f64,
    /// Mono input not yet used.
    pending: Vec<f32>,
    /// Position of the next output sample in `pending`, in input samples.
    pos: f64,
    out: Vec<f32>,
}

impl Mono48 {
    pub fn new(rate: u32, channels: u16) -> Mono48 {
        Mono48 { channels: channels.max(1) as usize, step: rate.max(1) as f64 / RATE as f64, pending: Vec::new(), pos: 0.0, out: Vec::new() }
    }

    /// Takes interleaved samples; calls `frame` for each whole 20 ms frame now ready.
    pub fn push(&mut self, interleaved: &[f32], mut frame: impl FnMut(&[f32])) {
        for chunk in interleaved.chunks_exact(self.channels) {
            self.pending.push(chunk.iter().sum::<f32>() / self.channels as f32);
        }
        if self.step <= 1.0 {
            while self.pos + 1.0 < self.pending.len() as f64 {
                let i = self.pos as usize;
                let f = (self.pos - i as f64) as f32;
                self.out.push(self.pending[i] * (1.0 - f) + self.pending[i + 1] * f);
                self.pos += self.step;
            }
        } else {
            loop {
                let end = self.pos + self.step;
                if end > self.pending.len() as f64 {
                    break;
                }
                let (a, b) = (self.pos as usize, (end.ceil() as usize).min(self.pending.len()));
                let slice = &self.pending[a..b.max(a + 1).min(self.pending.len())];
                self.out.push(slice.iter().sum::<f32>() / slice.len() as f32);
                self.pos = end;
            }
        }
        // Drop the input already used.
        let used = (self.pos as usize).min(self.pending.len());
        self.pending.drain(..used);
        self.pos -= used as f64;
        while self.out.len() >= FRAME {
            frame(&self.out[..FRAME]);
            self.out.drain(..FRAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_to_talk_follows_the_control() {
        let mut g = Gate::default();
        assert!(!g.open(TalkMode::PushToTalk, 0.9, 0.04, false));
        assert!(g.open(TalkMode::PushToTalk, 0.0, 0.04, true));
        assert!(!g.open(TalkMode::PushToTalk, 0.0, 0.04, false));
    }

    #[test]
    fn open_mic_opens_over_the_threshold_and_hangs_after() {
        let mut g = Gate::default();
        assert!(!g.open(TalkMode::OpenMic, 0.01, 0.04, true), "the control does nothing in Open Mic");
        assert!(g.open(TalkMode::OpenMic, 0.2, 0.04, false));
        for _ in 0..HANG_FRAMES {
            assert!(g.open(TalkMode::OpenMic, 0.0, 0.04, false));
        }
        assert!(!g.open(TalkMode::OpenMic, 0.0, 0.04, false));
        // Back over the threshold re-arms the hang.
        assert!(g.open(TalkMode::OpenMic, 0.05, 0.04, false));
        assert!(g.open(TalkMode::OpenMic, 0.0, 0.04, false));
    }

    #[test]
    fn rms_of_known_signals() {
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[0.5; 100]) - 0.5).abs() < 1e-6);
        let sine: Vec<f32> = (0..4800).map(|i| (i as f32 / 4800.0 * 100.0 * std::f32::consts::TAU).sin()).collect();
        assert!((rms(&sine) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    }

    #[test]
    fn meter_rises_fast_and_falls_slowly() {
        let mut m = Meter::default();
        m.feed(0.25);
        assert!((m.value - 0.5).abs() < 1e-6);
        m.feed(0.0);
        assert!((m.value - (0.5 - Meter::FALL)).abs() < 1e-6);
        for _ in 0..100 {
            m.feed(0.0);
        }
        assert_eq!(m.value, 0.0);
    }

    #[test]
    fn talk_mode_indexes_round_trip_and_out_of_range_is_push_to_talk() {
        for m in TalkMode::ALL {
            assert_eq!(TalkMode::from_index(m.index()), m);
        }
        assert_eq!(TalkMode::from_index(-3), TalkMode::PushToTalk);
        assert_eq!(TalkMode::from_index(99), TalkMode::PushToTalk);
    }

    fn collect(rate: u32, channels: u16, input: &[f32], chunk: usize) -> Vec<Vec<f32>> {
        let mut c = Mono48::new(rate, channels);
        let mut frames = Vec::new();
        for part in input.chunks(chunk * channels as usize) {
            c.push(part, |f| frames.push(f.to_vec()));
        }
        frames
    }

    #[test]
    fn a_48k_mono_stream_passes_through_in_whole_frames() {
        let input: Vec<f32> = (0..FRAME * 5).map(|i| (i % 100) as f32 / 100.0).collect();
        let frames = collect(48_000, 1, &input, 333);
        assert!(frames.len() >= 4 && frames.len() <= 5);
        assert!(frames.iter().all(|f| f.len() == FRAME));
        assert!((frames[0][10] - 0.10).abs() < 1e-4);
    }

    #[test]
    fn stereo_is_averaged_to_mono() {
        let mut input = Vec::new();
        for _ in 0..FRAME * 3 {
            input.extend([0.2f32, 0.6]);
        }
        let frames = collect(48_000, 2, &input, 480);
        assert!((frames[0][100] - 0.4).abs() < 1e-5);
    }

    #[test]
    fn a_44100_tone_keeps_its_frequency_at_48k() {
        let hz = 440.0;
        let input: Vec<f32> = (0..44_100).map(|i| (i as f32 / 44_100.0 * hz * std::f32::consts::TAU).sin()).collect();
        let frames = collect(44_100, 1, &input, 441);
        let all: Vec<f32> = frames.concat();
        // Frames come out at the right count for the second of input (48000 / 960 = 50).
        assert!((frames.len() as i32 - 50).abs() <= 1, "{} frames", frames.len());
        // Zero crossings: 440 Hz is 880 crossings a second.
        let crossings = all.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / (all.len() as f32 / 48_000.0);
        assert!((crossings - hz).abs() < 6.0, "{crossings}");
    }

    #[test]
    fn a_96k_stream_is_averaged_down_to_48k() {
        let input = vec![0.5f32; 96_000];
        let frames = collect(96_000, 1, &input, 960);
        assert!((frames.len() as i32 - 50).abs() <= 1);
        assert!((frames[3][400] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_16k_stream_is_interpolated_up_to_48k() {
        let input: Vec<f32> = (0..16_000).map(|i| (i as f32 / 16_000.0 * 200.0 * std::f32::consts::TAU).sin()).collect();
        let frames = collect(16_000, 1, &input, 160);
        assert!((frames.len() as i32 - 50).abs() <= 1);
    }

    #[test]
    fn to_i16_clips() {
        assert_eq!(to_i16(2.0), 32767);
        assert_eq!(to_i16(-2.0), -32767);
        assert_eq!(to_i16(0.0), 0);
    }
}
