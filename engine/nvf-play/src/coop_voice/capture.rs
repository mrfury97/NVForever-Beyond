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
    let host = rodio::cpal::default_host();
    let default = host.default_input_device().and_then(|d| device_name(&d));
    let mut names: Vec<String> = default.iter().cloned().collect();
    if let Ok(all) = host.input_devices() {
        for d in all {
            if let Some(n) = device_name(&d) {
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
    }
    names
}

fn device_name(d: &rodio::cpal::Device) -> Option<String> {
    d.description().ok().map(|d| d.name().to_string())
}

/// Which device a saved name opens: the one called that, else the default.
pub fn pick_device(saved: &str) -> Option<rodio::cpal::Device> {
    let host = rodio::cpal::default_host();
    if !saved.is_empty() {
        if let Ok(all) = host.input_devices() {
            if let Some(d) = all.into_iter().find(|d| device_name(d).as_deref() == Some(saved)) {
                return Some(d);
            }
        }
    }
    host.default_input_device()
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

    /// The machine may have no microphone (a CI runner): listing never panics.
    #[test]
    fn listing_the_devices_does_not_panic() {
        let _ = input_devices();
    }
}
