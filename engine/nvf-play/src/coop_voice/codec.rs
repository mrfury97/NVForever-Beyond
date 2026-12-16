//! The Opus codec for co-op voice chat: a safe wrapper over `unsafe-libopus` (libopus
//! 1.3.1 translated to Rust; BSD-3-Clause; docs/design/dependencies.md).
//!
//! 48 kHz mono, 20 ms frames of [`FRAME`] samples, voice tuning, about [`BITRATE`] bit/s
//! with a variable bit rate, and in-band forward error correction on [design]. A frame
//! the network lost is concealed by the decoder ([`Decoder::conceal`], Opus's own
//! loss concealment) or, when the next frame arrived, recovered from the redundancy it
//! carries ([`Decoder::recover`]).

use std::ptr::NonNull;

use unsafe_libopus::{
    opus_decode, opus_decoder_create, opus_decoder_destroy, opus_encode, opus_encoder_create, opus_encoder_ctl, opus_encoder_destroy,
    OpusDecoder, OpusEncoder, OPUS_APPLICATION_VOIP, OPUS_SET_BITRATE_REQUEST, OPUS_SET_COMPLEXITY_REQUEST, OPUS_SET_INBAND_FEC_REQUEST,
    OPUS_SET_PACKET_LOSS_PERC_REQUEST, OPUS_SET_VBR_REQUEST,
};

/// The sample rate of the codec and of everything around it.
pub const RATE: u32 = 48_000;
/// Samples in one 20 ms frame [design].
pub const FRAME: usize = 960;
/// Target bit rate [design].
pub const BITRATE: i32 = 24_000;
/// The packet loss the encoder expects, so its in-band FEC spends bits on redundancy [design].
pub const EXPECTED_LOSS_PERCENT: i32 = 10;
/// The most bytes one encoded frame may take: the lane's `VOICE_FRAME_MAX` [design].
pub const MAX_PACKET: usize = 512;

/// Why a frame could not be encoded or decoded.
#[derive(Debug, PartialEq, Eq)]
pub enum CodecError {
    /// The codec could not be created.
    Create(i32),
    /// The input was not a whole frame.
    FrameSize,
    /// libopus refused the packet (a corrupt one from the network).
    Opus(i32),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Create(e) => write!(f, "opus: could not create the codec ({e})"),
            CodecError::FrameSize => write!(f, "opus: not a whole 20 ms frame"),
            CodecError::Opus(e) => write!(f, "opus: error {e}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// Encodes 20 ms frames of 16-bit mono.
pub struct Encoder {
    st: NonNull<OpusEncoder>,
}

// SAFETY: the state is owned by this value alone and libopus keeps no thread-local state.
unsafe impl Send for Encoder {}
// SAFETY: every method takes `&mut self`; a shared reference reaches nothing.
unsafe impl Sync for Encoder {}

impl Encoder {
    pub fn new() -> Result<Encoder, CodecError> {
        let mut err = 0i32;
        // SAFETY: plain create call; the result is checked.
        let raw = unsafe { opus_encoder_create(RATE as i32, 1, OPUS_APPLICATION_VOIP, &mut err) };
        let st = NonNull::new(raw).filter(|_| err == 0).ok_or(CodecError::Create(err))?;
        // SAFETY: `st` is a live encoder; each request takes one i32.
        unsafe {
            opus_encoder_ctl!(st.as_ptr(), OPUS_SET_BITRATE_REQUEST, BITRATE);
            opus_encoder_ctl!(st.as_ptr(), OPUS_SET_VBR_REQUEST, 1i32);
            opus_encoder_ctl!(st.as_ptr(), OPUS_SET_INBAND_FEC_REQUEST, 1i32);
            opus_encoder_ctl!(st.as_ptr(), OPUS_SET_PACKET_LOSS_PERC_REQUEST, EXPECTED_LOSS_PERCENT);
            opus_encoder_ctl!(st.as_ptr(), OPUS_SET_COMPLEXITY_REQUEST, 5i32);
        }
        Ok(Encoder { st })
    }

    /// One frame ([`FRAME`] samples) to its packet.
    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>, CodecError> {
        if pcm.len() != FRAME {
            return Err(CodecError::FrameSize);
        }
        let mut out = vec![0u8; MAX_PACKET];
        // SAFETY: `pcm` holds FRAME samples, `out` MAX_PACKET bytes, the state is live.
        let n = unsafe { opus_encode(self.st.as_ptr(), pcm.as_ptr(), FRAME as i32, out.as_mut_ptr(), out.len() as i32) };
        if n < 0 {
            return Err(CodecError::Opus(n));
        }
        out.truncate(n as usize);
        Ok(out)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created by `opus_encoder_create`, dropped once.
        unsafe { opus_encoder_destroy(self.st.as_ptr()) }
    }
}

/// Decodes one remote player's packets.
pub struct Decoder {
    st: NonNull<OpusDecoder>,
}

// SAFETY: as the encoder.
unsafe impl Send for Decoder {}
// SAFETY: as the encoder.
unsafe impl Sync for Decoder {}

impl Decoder {
    pub fn new() -> Result<Decoder, CodecError> {
        let mut err = 0i32;
        // SAFETY: plain create call; the result is checked.
        let raw = unsafe { opus_decoder_create(RATE as i32, 1, &mut err) };
        let st = NonNull::new(raw).filter(|_| err == 0).ok_or(CodecError::Create(err))?;
        Ok(Decoder { st })
    }

    fn run(&mut self, packet: Option<&[u8]>, fec: bool) -> Result<[i16; FRAME], CodecError> {
        let mut pcm = [0i16; FRAME];
        let (data, len) = match packet {
            Some(p) => (p.as_ptr(), p.len() as i32),
            None => (std::ptr::null(), 0),
        };
        // SAFETY: `data` is null with length 0 (loss concealment) or a live slice; `pcm`
        // has room for FRAME samples; the state is live.
        let n = unsafe { opus_decode(self.st.as_ptr(), data, len, pcm.as_mut_ptr(), FRAME as i32, fec as i32) };
        if n < 0 {
            return Err(CodecError::Opus(n));
        }
        Ok(pcm)
    }

    /// A received packet to its frame.
    pub fn decode(&mut self, packet: &[u8]) -> Result<[i16; FRAME], CodecError> {
        if packet.is_empty() || packet.len() > MAX_PACKET {
            return Err(CodecError::Opus(-1));
        }
        self.run(Some(packet), false)
    }

    /// The frame *before* `next` (a lost one), rebuilt from the redundancy `next` carries.
    pub fn recover(&mut self, next: &[u8]) -> Result<[i16; FRAME], CodecError> {
        if next.is_empty() || next.len() > MAX_PACKET {
            return Err(CodecError::Opus(-1));
        }
        self.run(Some(next), true)
    }

    /// A lost frame with nothing after it yet: the decoder's concealment.
    pub fn conceal(&mut self) -> Result<[i16; FRAME], CodecError> {
        self.run(None, false)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: created by `opus_decoder_create`, dropped once.
        unsafe { opus_decoder_destroy(self.st.as_ptr()) }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A voiced-sounding test tone: a 200 Hz carrier with a 5 Hz wobble.
    pub fn tone(frame_no: usize) -> Vec<i16> {
        (0..FRAME)
            .map(|i| {
                let t = (frame_no * FRAME + i) as f32 / RATE as f32;
                ((t * 200.0 * std::f32::consts::TAU).sin() * (0.6 + 0.3 * (t * 5.0 * std::f32::consts::TAU).sin()) * 12000.0) as i16
            })
            .collect()
    }

    fn energy(f: &[i16]) -> f64 {
        f.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / f.len() as f64
    }

    #[test]
    fn frames_round_trip_with_energy_and_a_small_packet() {
        let mut e = Encoder::new().unwrap();
        let mut d = Decoder::new().unwrap();
        let mut bytes = 0;
        let mut last = [0i16; FRAME];
        for n in 0..40 {
            let p = e.encode(&tone(n)).unwrap();
            assert!(!p.is_empty() && p.len() <= MAX_PACKET);
            bytes += p.len();
            last = d.decode(&p).unwrap();
        }
        // 24 kbit/s is 60 bytes per 20 ms; VBR with FEC stays well under the lane's maximum.
        assert!(bytes / 40 < 160, "average {} bytes", bytes / 40);
        let want = energy(&tone(39));
        let got = energy(&last);
        assert!(got > want * 0.2 && got < want * 3.0, "energy {got} vs {want}");
    }

    #[test]
    fn a_wrong_sized_frame_is_refused() {
        let mut e = Encoder::new().unwrap();
        assert_eq!(e.encode(&[0; 100]), Err(CodecError::FrameSize));
    }

    #[test]
    fn a_lost_frame_is_concealed_and_recovered_from_the_next() {
        let mut e = Encoder::new().unwrap();
        let mut d = Decoder::new().unwrap();
        let packets: Vec<_> = (0..12).map(|n| e.encode(&tone(n)).unwrap()).collect();
        for p in &packets[..8] {
            d.decode(p).unwrap();
        }
        // Frame 8 is lost. With frame 9 in hand, FEC rebuilds it; without, PLC makes one.
        let fec = d.recover(&packets[9]).unwrap();
        assert!(energy(&fec) > 1000.0, "FEC frame is not silence");
        let next = d.decode(&packets[9]).unwrap();
        assert!(energy(&next) > 1000.0);
        let plc = d.conceal().unwrap();
        assert!(energy(&plc) > 0.0);
    }

    #[test]
    fn garbage_packets_are_refused_not_crashed_on() {
        let mut d = Decoder::new().unwrap();
        assert!(d.decode(&[]).is_err());
        assert!(d.decode(&[0u8; 600]).is_err());
        for len in 1..40usize {
            let junk: Vec<u8> = (0..len).map(|i| (i * 37 + len * 11) as u8).collect();
            let _ = d.decode(&junk); // an error or noise, never a panic
        }
    }
}
