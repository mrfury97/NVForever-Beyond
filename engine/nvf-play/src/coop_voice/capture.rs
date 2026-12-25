//! The microphone: input devices through `cpal` (already built for the sound output,
//! `audio_out.rs`), and the capture stream that turns the device's samples into 20 ms mono
//! frames at 48 kHz ([`Mono48`]).
//!
//! A `cpal` stream may not leave the thread that made it on every platform, so a thread
//! of its own owns it for as long as the capture lives; the frames come to the game
//! through a bounded channel ([`FRAMES_QUEUED`]), and a frame the game is too slow to take
//! is dropped, never waited for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::cpal::{FromSample, SampleFormat, SizedSample};

use super::talk::Mono48;

/// Frames (20 ms each) the channel holds before the oldest wait is given up on [design]: a
/// quarter of a second.
pub const FRAMES_QUEUED: usize = 12;

/// The names of the system's microphones, the default one's first ("" is the default in
/// settings; a name not listed any more falls back to it).
pub fn input_devices() -> Vec<String> {
    listed().into_iter().map(|(n, _)| n).collect()
}

/// The microphones the row lists, each with the name it shows: the default first, then the
/// rest the host gives. On Linux (ALSA) only real capture devices, named briefly
/// ([`alsa_names`], #9484).
fn listed() -> Vec<(String, rodio::cpal::Device)> {
    let host = rodio::cpal::default_host();
    let alsa = host.id().name() == "Alsa";
    let devices: Vec<rodio::cpal::Device> = host.default_input_device().into_iter().chain(host.input_devices().into_iter().flatten()).collect();
    // (the PCM's id on ALSA, else empty; the description's first line).
    let raw: Vec<(String, String)> = devices
        .iter()
        .map(|d| d.description().map(|x| (x.driver().unwrap_or_default().to_string(), x.name().to_string())).unwrap_or_default())
        .collect();
    let names = if alsa { alsa_names(&raw) } else { raw.into_iter().map(|(_, line)| (!line.is_empty()).then_some(line)).collect() };
    let mut out: Vec<(String, rodio::cpal::Device)> = Vec::new();
    for (name, d) in names.into_iter().zip(devices) {
        if let Some(n) = name.filter(|n| !out.iter().any(|(m, _)| m == n)) {
            out.push((n, d));
        }
    }
    out
}

/// The names ALSA's PCMs are listed by, `None` for one left out (#9484): ALSA lists every
/// PCM hint, its plugins too (`null`, the rate converters, Speex DSP, upmix and downmix),
/// each by its long description [observed: 0.10.0 Linux and Steam Deck logs, the row's fit
/// check]. Kept [design]: `default` ("System default"), the sound servers `pipewire` and
/// `pulse`, and each card's `sysdefault:` and `plughw:` PCMs (the card's own, with format
/// conversion), named by the card (the description's first line up to its comma, the
/// whole line when two share a card name).
fn alsa_names(raw: &[(String, String)]) -> Vec<Option<String>> {
    let mut taken: Vec<String> = Vec::new();
    raw.iter()
        .map(|(pcm, line)| {
            let name = match pcm.as_str() {
                "default" => "System default".to_string(),
                "pipewire" => "PipeWire".to_string(),
                "pulse" => "PulseAudio".to_string(),
                p if p.starts_with("sysdefault:") || p.starts_with("plughw:") => {
                    let card = line.split(',').next().unwrap_or(line).trim().to_string();
                    if card.is_empty() {
                        return None;
                    }
                    if taken.contains(&card) {
                        line.trim().to_string()
                    } else {
                        card
                    }
                }
                _ => return None,
            };
            taken.push(name.clone());
            Some(name)
        })
        .collect()
}

fn device_name(d: &rodio::cpal::Device) -> Option<String> {
    d.description().ok().map(|d| d.name().to_string())
}

/// Which device a saved name opens: the one listed by that name, else the default. A name
/// no longer listed (a plugin PCM a former build listed, #9484) opens the default.
pub fn pick_device(saved: &str) -> Option<rodio::cpal::Device> {
    if !saved.is_empty() {
        if let Some((_, d)) = listed().into_iter().find(|(n, _)| n == saved) {
            return Some(d);
        }
    }
    rodio::cpal::default_host().default_input_device()
}

/// Which of `listed` a saved name picks: its own place, or 0 (the default's) when it is
/// empty or no longer there.
pub fn pick_index(saved: &str, listed: &[String]) -> usize {
    listed.iter().position(|n| n == saved).unwrap_or(0)
}

/// How long a microphone may take to open.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// A running capture; stopped (and its thread joined) when dropped.
pub struct Capture {
    pub frames: Receiver<Vec<f32>>,
    /// The name of the device that opened (empty while it is still opening).
    pub device: String,
    /// The opening's answer, until it came.
    ready: Option<Receiver<Result<String, String>>>,
    began: Instant,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Starts opening `saved` (or the default device) on a thread of its own, without waiting
    /// (a device that is slow or stuck must not stall the game): [`Capture::poll`] says when
    /// it is open. `Err`: the thread could not start.
    pub fn begin(saved: &str) -> Result<Capture, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = sync_channel::<Vec<f32>>(FRAMES_QUEUED);
        let (ready_tx, ready_rx) = sync_channel::<Result<String, String>>(1);
        let saved = saved.to_string();
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("coop-voice-capture".into())
            .spawn(move || run(&saved, tx, ready_tx, flag))
            .map_err(|e| format!("could not start the capture thread ({e})"))?;
        Ok(Capture { frames: rx, device: String::new(), ready: Some(ready_rx), began: Instant::now(), stop, thread: Some(thread) })
    }

    /// `None` while it is still opening; `Some(Ok)` once open; `Some(Err)`: why not, for the
    /// log (the capture is then to be dropped).
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        let Some(ready) = self.ready.as_ref() else { return Some(Ok(())) };
        match ready.try_recv() {
            Ok(Ok(name)) => {
                self.device = name;
                self.ready = None;
                Some(Ok(()))
            }
            Ok(Err(e)) => {
                self.ready = None;
                Some(Err(e))
            }
            Err(TryRecvError::Empty) if self.began.elapsed() < OPEN_WAIT => None,
            Err(TryRecvError::Empty) => Some(Err("the microphone took too long to open".into())),
            Err(TryRecvError::Disconnected) => Some(Err("the capture thread ended".into())),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(saved: &str, tx: SyncSender<Vec<f32>>, ready: SyncSender<Result<String, String>>, stop: Arc<AtomicBool>) {
    let opened = open(saved, tx);
    let stream = match opened {
        Ok((stream, name)) => {
            let _ = ready.send(Ok(name));
            stream
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(stream);
}

fn open(saved: &str, tx: SyncSender<Vec<f32>>) -> Result<(rodio::cpal::Stream, String), String> {
    let device = pick_device(saved).ok_or("there is no microphone")?;
    let name = device_name(&device).unwrap_or_else(|| "an unnamed microphone".into());
    let supported = device.default_input_config().map_err(|e| format!("{name}: {e}"))?;
    let (rate, channels, format) = (supported.sample_rate(), supported.channels(), supported.sample_format());
    let config: rodio::cpal::StreamConfig = supported.into();
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, rate, channels, tx),
        SampleFormat::I16 => build::<i16>(&device, &config, rate, channels, tx),
        SampleFormat::U16 => build::<u16>(&device, &config, rate, channels, tx),
        SampleFormat::I32 => build::<i32>(&device, &config, rate, channels, tx),
        other => Err(format!("{name}: sample format {other:?} is not supported")),
    }
    .map_err(|e| format!("{name}: {e}"))?;
    stream.play().map_err(|e| format!("{name}: {e}"))?;
    Ok((stream, name))
}

fn build<T: SizedSample + Send + 'static>(
    device: &rodio::cpal::Device,
    config: &rodio::cpal::StreamConfig,
    rate: u32,
    channels: u16,
    tx: SyncSender<Vec<f32>>,
) -> Result<rodio::cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let mut conv = Mono48::new(rate, channels);
    let mut floats: Vec<f32> = Vec::new();
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                floats.clear();
                floats.extend(data.iter().map(|s| s.to_sample::<f32>()));
                conv.push(&floats, |frame| {
                    // A full channel: the game is behind; this frame is dropped.
                    let _ = tx.try_send(frame.to_vec());
                });
            },
            |e| bevy::log::warn!("co-op voice: microphone error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_name_picks_its_place_else_the_default() {
        let listed = vec!["Default Mic".to_string(), "USB Headset".to_string()];
        assert_eq!(pick_index("USB Headset", &listed), 1);
        assert_eq!(pick_index("", &listed), 0);
        assert_eq!(pick_index("Unplugged Thing", &listed), 0);
        assert_eq!(pick_index("x", &[]), 0);
    }

    /// #9484: ALSA's plugins are left out and the rest named briefly; the default first.
    #[test]
    fn alsa_lists_real_capture_devices_by_short_names() {
        let raw: Vec<(String, String)> = [
            ("default", "Default ALSA Output (currently PipeWire Media Server)"),
            ("null", "Discard all samples (playback) or generate zero samples (capture)"),
            ("lavrate", "Rate Converter Plugin Using Libav/FFmpeg Library"),
            ("samplerate", "Rate Converter Plugin Using Samplerate Library"),
            ("speex", "Plugin using Speex DSP (resample, agc, denoise, echo, dereverb)"),
            ("upmix", "Plugin for channel upmix (4,6,8)"),
            ("vdownmix", "Plugin for channel downmix (stereo) with a simple spacialization"),
            ("pipewire", "PipeWire Sound Server"),
            ("sysdefault:CARD=Generic", "HD-Audio Generic, ALC256 Analog"),
            ("hw:CARD=Generic,DEV=0", "HD-Audio Generic, ALC256 Analog"),
            ("plughw:CARD=Generic,DEV=0", "HD-Audio Generic, ALC256 Analog"),
            ("plughw:CARD=Generic,DEV=1", "HD-Audio Generic, ALC256 Alt Analog"),
            ("sysdefault:CARD=Mic", "USB Microphone, USB Audio"),
            ("front:CARD=Mic,DEV=0", "USB Microphone, USB Audio"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .to_vec();
        let names = alsa_names(&raw);
        let kept: Vec<&str> = names.iter().flatten().map(String::as_str).collect();
        assert_eq!(
            kept,
            ["System default", "PipeWire", "HD-Audio Generic", "HD-Audio Generic, ALC256 Analog", "HD-Audio Generic, ALC256 Alt Analog", "USB Microphone"]
        );
        assert!(names[1..7].iter().all(Option::is_none), "the plugins are left out: {names:?}");
        // A name a former build saved (a plugin's description) is not listed: the default.
        let listed: Vec<String> = kept.iter().map(|s| s.to_string()).collect();
        assert_eq!(pick_index("Rate Converter Plugin Using Samplerate Library", &listed), 0);
    }

    /// The machine may have no microphone (a CI runner): listing never panics.
    #[test]
    fn listing_the_devices_does_not_panic() {
        let _ = input_devices();
    }
}
