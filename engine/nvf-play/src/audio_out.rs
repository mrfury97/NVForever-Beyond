//! The sound output: NVForever's stand-in for Bevy's `AudioPlugin` output, so sound
//! follows the audio device (engine behaviour, not a parity target: the original game's
//! behaviour on a device change is not documented here).
//!
//! **Why not Bevy's.** `bevy_audio` 0.19 opens the default device once at startup
//! (`AudioOutput`, `DeviceSinkBuilder::open_default_sink`) and keeps it for the whole run;
//! the resource is crate-private, so nothing outside can reopen it, and if no device
//! exists at startup the run stays silent [observed: bevy_audio-0.19.1
//! src/audio_output.rs]. cpal 0.17's WASAPI stream does not follow the default device
//! either: `default_output_device` resolves the endpoint once
//! (`GetDefaultAudioEndpoint`), the stream's client is activated on that endpoint, no
//! `IMMNotificationClient` is registered, and when the endpoint goes away the render
//! loop reports `DeviceNotAvailable` (`AUDCLNT_E_DEVICE_INVALIDATED`) to the error
//! callback and stops [observed: cpal-0.17.3 src/host/wasapi/device.rs `default_device`,
//! stream.rs `process_output`]. So after Windows switches the default output the sound
//! stays on the old device, and after an unplug it goes silent [hypothesis for the
//! unplug: read from the source, not watched on every driver].
//!
//! **How it works.**
//! - Every sound plays into one mixer that lives for the whole run ([`AudioOut::mixer`],
//!   48 kHz stereo; rodio converts each sound to it and the device's mixer converts it
//!   to the device). The device only taps that mixer, so dropping a device and opening
//!   another loses nothing: music, loops, radio, voice and one-shots carry on from where
//!   they were, the components (`AudioPlayer`, `AudioSink`, `PlaybackSettings`) are
//!   Bevy's own, and the call sites only swap `bevy::audio::AddAudioSource` for
//!   [`AddAudioSource`] here.
//! - A watcher thread owns the device. It reopens on: the stream's error callback
//!   (device gone or the stream invalidated; underruns are ignored, and an error about the
//!   timing information only is logged once while the stream plays on, #5496), the default output
//!   device's id changing (polled every [`POLL`]: one `GetDefaultAudioEndpoint` call,
//!   cheaper and simpler than a COM `IMMNotificationClient`, works on any cpal host, and
//!   1 s is inside the ~2 s the owner allowed), and the test aid. Opening tries the
//!   default device, then any other output device.
//! - With no device (none at startup, or all unplugged) the watcher drains the mixer at
//!   the real-time rate into nothing, so sounds still end on time (one-shots despawn,
//!   voice lines finish, music moves on), and it tries to open a device every [`POLL`].
//! - **Volumes by category** (owner request 2026-10-17, the original's audio menu:
//!   Master, Music, Footstep, Voice, Effects, Radio [observed: the owner's photo of the
//!   game's settings]). Each [`SoundCategory`] has a mixer of its own that plays into the
//!   run-long one at its volume times the master volume ([`SoundVolumes`]), so a change
//!   reaches the sounds already playing, eased over [`VOLUME_EASE`] so a slider does not
//!   click. A sound's category is the [`SoundCategory`] component of its entity, Effects
//!   without one. Music (the music and the main menu's theme), voice (dialogue lines) and
//!   radio tag their sounds; effects whose SOUN editor ID starts with `FST` (footsteps,
//!   jumps, landings, armour steps) are Footstep [hypothesis: which sounds the original
//!   counts as footsteps; the names are docs/spec-notes/audio.md §10]; everything else
//!   (shots, impacts, interface, placed and background sounds, the intro) is Effects
//!   [hypothesis]. A volume scales the samples linearly [hypothesis: the original's curve
//!   is not known; at its default Music 60 its main menu theme plays at 0.61 of the file,
//!   which a linear 0.6 matches; docs/spec-notes/audio.md]. They start at the original's
//!   defaults ([`DEFAULT_VOLUMES`]; issue #1450: all at 1 made music, voices and radio
//!   louder than the original). The settings page's Sound tab sets them
//!   ([`register_settings`]), kept in the INI like every row: an INI written before keeps
//!   its volumes, and the tab's Defaults goes back to these.
//! - **Slowed sound** (owner 2026-10-18: in slow motion sounds should be "more drawn out
//!   and lower pitch like the base game" [observed: the owner's ear, the original's kill
//!   camera and VATS]). [`SoundSpeed`] is the speed the engine's own slow motion (VATS
//!   mode, the death camera) asks sounds to play at; every playing sound of a slowed
//!   category follows it at once, as tape played slower: longer and lower together.
//!   Effects, footsteps and voices slow; music and radio do not, nor interface sounds
//!   ([`KeepsSpeed`]) [hypothesis: what the original leaves at speed]. A script's
//!   SetGlobalTimeMultiplier changes the same sounds by its multiplier unless it asked
//!   for sound unchanged (`script::time_multiplier`).
//! - Spatial `PlaybackSettings` (Bevy's `SpatialAudioSink`) are not built: NVForever pans
//!   its own sounds (`sfx::Panned`); a spatial request plays plain, with a warning.
//! - **The mix bus** ([`MixBus`], #2217) [design]: the run-long mixer on its way to the
//!   device (or to the drain without one) goes through one bus, kept with its state for
//!   the whole run (a reopened device taps the same bus). It measures the summed mix: the
//!   loudest sample and the samples over full scale (`abs(sample) > 1`, each channel
//!   counted apart; exactly ±1 is not over), before and after the output's protection.
//!   The protection is a look-ahead limiter ([`Limiter`]): one gain for both channels of
//!   a frame, no sample out over [`LIMIT_THRESHOLD`] (0.98), turned down in a straight
//!   line within the [`LIMIT_LOOKAHEAD`] (3 ms) before a peak (the deeper the cut, the
//!   earlier it starts) and back up over at most [`LIMIT_RELEASE`]
//!   (50 ms); a mix that stays at or below the threshold passes exactly as it is, 3 ms
//!   later (all sound is 3 ms later for it). Its delay and gain are the bus's, kept
//!   across a device reopen. Each pull measures its block locally and publishes the
//!   totals once; the audio thread takes no other lock and allocates nothing for it.
//!   Whether the original game limits or clips its mix is not known.
//! - **Stopping a playing sound** ([`stop_sound`], #2217) [design]: a sound stopped before
//!   its end (a voice taken over at the voice limit, a loop or a script's sound stopped,
//!   an ambient loop, a radio or a voice line no longer wanted, a holotape stopped, a
//!   film skipped) goes through one call,
//!   which counts why ([`SoundStops`]). Every sound plays through a [`DeclickSource`]
//!   round the whole of it (after its skip, take and repeat), and its entity carries the
//!   [`StopControl`] the source reads: a stop fades the sound out in a straight line over
//!   [`DECLICK_FADE`] (5 ms as heard: the fade is timed by the rate the player plays the
//!   source at, its rate times the sink's speed as rodio's speed stage reports it, slow
//!   motion's and a script's time multiplier included), reverb tail and all, then one frame of silence and
//!   its end for good. Its entity stays, [`Retiring`], until the fade has played out
//!   (a paused one is resumed for it), and [`cleanup_finished`] then removes it whatever
//!   its playback mode. One not attached to the output yet (it has made no sound) or
//!   already over is removed at once, uncounted. A sound's natural end and the fades of
//!   their own (music's layers, the background loops' beds, a script's fade) are not
//!   stops. The stop is the playing's, never the cached sound's (its samples are shared
//!   by every player of the file).
//!
//! Log lines: `audio output: opened <device> (<rate> Hz, <channels> ch, buffer <frames> frames, <ms> ms)`
//! (`buffer the device's default` when rodio asked for none; #7598), `audio output:
//! reopening (<why>)`, `audio output: no device (<why>); sound runs silent until one
//! appears`, `audio output: the stream stopped N times in a row, each within 2 s of opening
//! (last: <why>); trying again in N s` (#5496, #8573: the wait doubles with each further
//! quick failure, 5 s to 60 s, and a device change or asked-for reopen tries at once), and at the end `audio output summary: opened N times, M reopens, X s mixed,
//! Y s since the last open`, then `audio categories: music X s, footstep X s, voice X s,
//! effects X s, radio X s heard; volumes master N%, music N%, …` (the seconds in which a
//! category's mixer had sound, before its volume), then `audio categories after volumes:
//! music X s, … audible` (the same after its volume and the master's: what a slider
//! turned down leaves to be heard; #1077), then `audio mix: pre peak P, N samples over
//! full scale; post peak Q, M samples over full scale; K frames limited` (the mix bus's
//! measurements, peaks to nine decimals: `pre` the summed mix before the limiter, `post`
//! after it, K the stereo frames it played below unity gain), then `audio output: the
//! device got X s, peak P` (what the taps handed the output devices, measured where it
//! leaves the game, after the mute aid: `(muted: NVF_PLAY_TEST_MUTE)` and a peak of 0 with
//! it), then `audio output glitches: N underruns, M late pulls` (#7598). The stop counts
//! are told by `crate::sfx`'s report (`sfx hard stops: …`).
//!
//! **Output glitches** (#7598) [design]: an underrun the stream reports and a late pull
//! of the device's tap (a gap between two pulls longer than the device's buffer lasts,
//! [`LateWatch`]) are counted in [`Stats`]. The first of the run is warned of at once
//! (`audio output: the device ran short of sound (…)`), then at most one warning every
//! [`GLITCH_LOG_EVERY`] (5 min) counts those since the last (`audio output: N underruns,
//! M late pulls in the last X s (…in all)`), and the exit summary gives the totals; so a
//! player report's log and warning counts show them without flooding ([`GlitchLog`]).
//! cpal 0.17 reports underruns from ALSA and JACK only, not WASAPI [observed: cpal 0.17.3
//! source]: on Windows only the late pulls can show them. The buffer size is rodio's
//! (about 50 ms, `DeviceSinkBuilder::from_device`) [observed: rodio 0.22.2 source]; it is
//! left as it is until a report shows underruns.
//!
//! Test aids (no effect unless set):
//! - `NVF_PLAY_TEST_AUDIO_REOPEN=<seconds>[,...]` drops the device and opens the default
//!   one again at each time, as a switch of device would.
//! - `NVF_PLAY_TEST_MUTE=1` ([`MUTE_AID`]; the smoke runner sets it for every game it starts,
//!   `run --audible` leaves it out) [owner 2026-12-05: the tests start with the game muted]:
//!   the device plays silence and nothing else changes. Every sound plays, ends and is
//!   logged; the volumes, the mix bus's measurements and the summaries above are those of
//!   the sound as heard (the device's tap measures each block, then hands the device
//!   zeros); the device opens and reopens as ever. It drives nothing (one of
//!   `crate::test_aid`'s measuring aids), so the run stays attended and a load's new run
//!   keeps it. Log at the start: `test aid: muted (sound systems running): …`.

use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::asset::Asset;
use bevy::audio::{
    AudioLoader, AudioPlayer, AudioSink, AudioSinkPlayback, AudioSource, Decodable, GlobalVolume, PlaybackMode,
    PlaybackSettings, Volume,
};
use bevy::prelude::*;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::mixer::{Mixer, MixerSource};
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};

/// How often the watcher looks at the default device (and, with none open, tries to open one).
pub const POLL: Duration = Duration::from_secs(1);
/// The run-long mixer's format.
const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// Samples the device tap takes from the mixer per lock (an even number keeps the channels
/// in step).
const BLOCK: usize = 512;
/// How often the watcher drains the mixer while there is no device.
const DRAIN_STEP: Duration = Duration::from_millis(10);
/// A stream that fails this soon after it opened counts toward [`FailStreak`] (#5496).
const QUICK_FAIL: Duration = Duration::from_secs(2);
/// After this many quick stream failures in a row the watcher stops reopening at once and
/// waits [`BACKOFF_FIRST`] before the next try (#5496, #8573) [design].
const GIVE_UP_AFTER: u32 = 5;
/// The first wait after [`GIVE_UP_AFTER`] quick failures; each further quick failure doubles
/// it, up to [`BACKOFF_MAX`] (#8573) [design]. A passing CPU spike that starves the stream
/// (the player's report: POLLERR on every reopen while a cell loads) is over well within it.
const BACKOFF_FIRST: Duration = Duration::from_secs(5);
/// The longest wait between tries: a device that keeps failing is tried once a minute for
/// the rest of the run, never given up for good (#8573) [design].
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// How long a change of volume takes to reach its new level.
pub const VOLUME_EASE: Duration = Duration::from_millis(20);
/// A sample louder than this counts as sound for the categories' summary.
const HEARD: f32 = 1e-4;
/// The settings page's tab of volumes.
pub const GROUP_SOUND: &str = "Sound";

/// What kind of sound an entity's `AudioPlayer` is, for its volume (module notes);
/// Effects without the component.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundCategory {
    Music,
    Footstep,
    Voice,
    #[default]
    Effects,
    Radio,
}

impl SoundCategory {
    /// In the order of the original's audio menu.
    pub const ALL: [SoundCategory; 5] = [SoundCategory::Music, SoundCategory::Footstep, SoundCategory::Voice, SoundCategory::Effects, SoundCategory::Radio];

    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            SoundCategory::Music => "music",
            SoundCategory::Footstep => "footstep",
            SoundCategory::Voice => "voice",
            SoundCategory::Effects => "effects",
            SoundCategory::Radio => "radio",
        }
    }

    /// Whether the category's sounds slow with [`SoundSpeed`] (module notes).
    pub fn slows(self) -> bool {
        !matches!(self, SoundCategory::Music | SoundCategory::Radio)
    }

    /// The category of a sound effect by its SOUN editor ID (module notes).
    pub fn of_effect(edid: Option<&str>) -> SoundCategory {
        match edid.and_then(|e| e.get(..3)) {
            Some(p) if p.eq_ignore_ascii_case("FST") => SoundCategory::Footstep,
            _ => SoundCategory::Effects,
        }
    }
}

/// The speed the engine's slow motion asks sounds to play at, 1 for none (module notes);
/// a sound plays at its own speed times this.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SoundSpeed(pub f32);

impl Default for SoundSpeed {
    fn default() -> Self {
        SoundSpeed(1.0)
    }
}

/// The slowest slowed sound [design: below about 0.4 the shots and voices turn to a
/// drone nobody can make out].
pub const SOUND_FLOOR: f32 = 0.4;

/// The sound speed for the engine's slow motion at clock speed `clock`: its square root,
/// no lower than [`SOUND_FLOOR`] [design: sound stays nearer its speed than the picture;
/// the death camera's 0.25 plays sound at 0.5, an octave down, VATS firing's 0.5 at 0.71
/// and VATS marking's 0.05 at the floor].
pub fn slowed_sound(clock: f32) -> f32 {
    clock.clamp(0.0, 1.0).sqrt().max(SOUND_FLOOR)
}

/// A sound that never slows with [`SoundSpeed`]: the interface's.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct KeepsSpeed;

/// The volumes, each a linear part from 0 to 1: the master's (all sound) and each
/// category's. Shared with the mixing, so a change is heard at once.
#[derive(Resource, Clone)]
pub struct SoundVolumes(Arc<Levels>);

/// Cache-line-isolated meter counters so audio-thread `fetch_add` bursts never dirty
/// the read-mostly volume sliders cache line [design].
#[repr(align(64))]
#[derive(Default)]
struct MeterCounters {
    /// Stereo frames in which each category's mixer had sound.
    heard: [AtomicU64; 5],
    /// The same, after the category's volume and the master's.
    audible: [AtomicU64; 5],
}

#[repr(align(64))]
struct Levels {
    master: AtomicU32,
    /// A share of every category's sound on top of the master's: split screen lowers the
    /// other half's game during a conversation (nvforever `split/sound.rs`); 1 otherwise.
    duck: AtomicU32,
    categories: [AtomicU32; 5],
    /// Bumped whenever master, duck or a category changes so [`Gain`] skips redundant
    /// slider loads and easing math in the steady state [design].
    gen: AtomicU64,
    meters: MeterCounters,
}

/// Stereo frames accumulated locally in [`Gain`] before flushing `heard`/`audible`
/// with a single relaxed `fetch_add` (cuts audio-thread atomic RMWs 128x) [design].
const GAIN_METER_BATCH: u64 = 128;

/// The volumes a new player starts with, in [`SoundCategory::ALL`]'s order: the
/// original's (`fDefaultMusicVolume` 0.6, `fDefaultFootVolume` 0.5, `fDefaultVoiceVolume`
/// 0.6, `fDefaultEffectsVolume` 1, `fDefaultRadioVolume` 0.5) [observed: Fallout_default.ini,
/// and the original's sliders read with GetGameVolume on an install left at its defaults:
/// 60, 50, 60, 100, 50]; master 1 (`fDefaultMasterVolume`).
pub const DEFAULT_VOLUMES: [f32; 5] = [0.6, 0.5, 0.6, 1.0, 0.5];

impl Default for SoundVolumes {
    fn default() -> Self {
        let level = |v: f32| AtomicU32::new(v.to_bits());
        SoundVolumes(Arc::new(Levels {
            master: level(1.0),
            duck: level(1.0),
            categories: DEFAULT_VOLUMES.map(level),
            gen: AtomicU64::new(1),
            meters: MeterCounters::default(),
        }))
    }
}

impl SoundVolumes {
    pub fn master(&self) -> f32 {
        f32::from_bits(self.0.master.load(Ordering::Relaxed))
    }

    pub fn set_master(&self, v: f32) {
        self.0.master.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.0.gen.fetch_add(1, Ordering::Release);
    }

    pub fn get(&self, c: SoundCategory) -> f32 {
        f32::from_bits(self.0.categories[c.index()].load(Ordering::Relaxed))
    }

    pub fn set(&self, c: SoundCategory, v: f32) {
        self.0.categories[c.index()].store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.0.gen.fetch_add(1, Ordering::Release);
    }

    /// The duck in force (split screen, nvforever `split/sound.rs`): 1 for none.
    pub fn duck(&self) -> f32 {
        f32::from_bits(self.0.duck.load(Ordering::Relaxed))
    }

    pub fn set_duck(&self, v: f32) {
        self.0.duck.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.0.gen.fetch_add(1, Ordering::Release);
    }

    /// What a category's sound is played at: its volume times the master's (and the
    /// duck's, [`SoundVolumes::duck`]); a change is eased to.
    pub fn gain(&self, c: SoundCategory) -> f32 {
        self.master() * self.get(c) * self.duck()
    }
}

/// A category's mixer as the run-long mixer hears it: at its [`SoundVolumes::gain`],
/// eased to a new one, never ending (silence when nothing plays).
struct Gain {
    inner: MixerSource,
    volumes: SoundVolumes,
    category: SoundCategory,
    now: f32,
    target: f32,
    seen_gen: u64,
    /// Samples of the stereo frame being counted for the summary, and whether one had
    /// sound before and after the gain.
    counted: u16,
    heard: bool,
    audible: bool,
    /// Local stereo-frame batch flushed every [`GAIN_METER_BATCH`] frames (and on drop)
    /// to avoid per-frame atomic RMWs on the mixer thread [design].
    batch_frames: u64,
    heard_pending: u64,
    audible_pending: u64,
}

impl Gain {
    fn new(inner: MixerSource, volumes: SoundVolumes, category: SoundCategory) -> Gain {
        let seen_gen = volumes.0.gen.load(Ordering::Acquire);
        let now = volumes.gain(category);
        Gain {
            inner,
            volumes,
            category,
            now,
            target: now,
            seen_gen,
            counted: 0,
            heard: false,
            audible: false,
            batch_frames: 0,
            heard_pending: 0,
            audible_pending: 0,
        }
    }

    #[inline]
    fn flush_meters(&mut self) {
        let idx = self.category.index();
        if self.heard_pending > 0 {
            self.volumes.0.meters.heard[idx].fetch_add(self.heard_pending, Ordering::Relaxed);
            self.heard_pending = 0;
        }
        if self.audible_pending > 0 {
            self.volumes.0.meters.audible[idx].fetch_add(self.audible_pending, Ordering::Relaxed);
            self.audible_pending = 0;
        }
        self.batch_frames = 0;
    }
}

impl Drop for Gain {
    fn drop(&mut self) {
        self.flush_meters();
    }
}

/// The most a gain moves per sample ([`VOLUME_EASE`] for the whole way).
#[inline]
fn ease_step() -> f32 {
    1.0 / (VOLUME_EASE.as_secs_f32() * RATE as f32 * CHANNELS as f32)
}

impl Iterator for Gain {
    type Item = rodio::Sample;

    #[inline]
    fn next(&mut self) -> Option<rodio::Sample> {
        let g = self.volumes.0.gen.load(Ordering::Acquire);
        if g != self.seen_gen {
            self.seen_gen = g;
            self.target = self.volumes.gain(self.category);
        }
        let diff = self.target - self.now;
        if diff != 0.0 {
            let step = ease_step();
            self.now += diff.clamp(-step, step);
        }
        let s = self.inner.next().unwrap_or(0.0);
        let out = s * self.now;
        self.heard |= s.abs() > HEARD;
        self.audible |= out.abs() > HEARD;
        self.counted += 1;
        if self.counted == CHANNELS {
            self.heard_pending += u64::from(self.heard);
            self.audible_pending += u64::from(self.audible);
            self.counted = 0;
            self.heard = false;
            self.audible = false;
            self.batch_frames += 1;
            if self.batch_frames >= GAIN_METER_BATCH {
                self.flush_meters();
            }
        }
        Some(out)
    }
}

impl Source for Gain {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        NonZero::new(CHANNELS).unwrap()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::new(RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Samples pulled per `guarded` panic-boundary call inside [`GuardedSource`]: amortises
/// `catch_unwind` + thread-local guard overhead 256x without crossing rodio span
/// boundaries [design].
const GUARD_CHUNK: usize = 256;

/// A playing sound that ends, instead of taking the audio output thread down with it, when
/// its decoder panics on a broken part of its file (nvf_assets::guard); every sound
/// played goes through one. A sample that is not a number (a garbled float file, a gain
/// from a broken place) is silence, so it cannot spread through the mix and the reverb.
struct GuardedSource<S> {
    inner: S,
    buf: [rodio::Sample; GUARD_CHUNK],
    pos: usize,
    len: usize,
    /// Format of the span currently held in `buf[pos..len]`, preserved until the buffer
    /// drains so mid-stream format changes on `inner` do not leak into the previous span.
    buf_channels: rodio::ChannelCount,
    buf_sample_rate: rodio::SampleRate,
    /// True when the chunk in `buf` reached the end of `inner`'s current span (or EOF),
    /// so `current_span_len` must report `Some(len - pos)` instead of adding the next span.
    span_ended: bool,
    dead: bool,
}

impl<S: Source> GuardedSource<S> {
    fn new(inner: S) -> Self {
        let buf_channels = inner.channels();
        let buf_sample_rate = inner.sample_rate();
        GuardedSource {
            inner,
            buf: [0.0; GUARD_CHUNK],
            pos: 0,
            len: 0,
            buf_channels,
            buf_sample_rate,
            span_ended: false,
            dead: false,
        }
    }
}

impl<S: Source> Iterator for GuardedSource<S> {
    type Item = rodio::Sample;

    #[inline]
    fn next(&mut self) -> Option<rodio::Sample> {
        if self.pos < self.len {
            let s = self.buf[self.pos];
            self.pos += 1;
            return Some(s);
        }
        if self.dead {
            return None;
        }
        let inner = &mut self.inner;
        let buf = &mut self.buf;
        match nvf_assets::guard::guarded(|| {
            let span_before = inner.current_span_len();
            let channels = inner.channels();
            let sample_rate = inner.sample_rate();
            let limit = match span_before {
                Some(0) => 1,
                Some(n) => n.min(GUARD_CHUNK),
                None => GUARD_CHUNK,
            };
            let mut n = 0;
            let mut eof = false;
            while n < limit {
                match inner.next() {
                    Some(x) => {
                        buf[n] = if x.is_finite() { x } else { 0.0 };
                        n += 1;
                    }
                    None => {
                        eof = true;
                        break;
                    }
                }
            }
            let span_ended = eof || span_before.is_some_and(|s| s > 0 && n >= s);
            Ok((n, channels, sample_rate, span_ended))
        }) {
            Ok((0, _, _, _)) => {
                self.pos = 0;
                self.len = 0;
                self.span_ended = false;
                None
            }
            Ok((n, channels, sample_rate, span_ended)) => {
                self.pos = 1;
                self.len = n;
                self.buf_channels = channels;
                self.buf_sample_rate = sample_rate;
                self.span_ended = span_ended;
                Some(self.buf[0])
            }
            Err(e) => {
                warn!("audio output: a sound's file broke while playing ({e}); it stops");
                self.dead = true;
                self.pos = 0;
                self.len = 0;
                self.span_ended = false;
                None
            }
        }
    }
}

impl<S: Source> Source for GuardedSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        if self.dead {
            Some(0)
        } else {
            let buffered = self.len - self.pos;
            if buffered > 0 && self.span_ended {
                Some(buffered)
            } else {
                self.inner.current_span_len().map(|rem| buffered.saturating_add(rem))
            }
        }
    }
    fn channels(&self) -> rodio::ChannelCount {
        if self.pos < self.len {
            self.buf_channels
        } else {
            self.inner.channels()
        }
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        if self.pos < self.len {
            self.buf_sample_rate
        } else {
            self.inner.sample_rate()
        }
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.pos = 0;
        self.len = 0;
        self.span_ended = false;
        self.inner.try_seek(pos)
    }
}

/// The settings page's volumes: the master volume and each category's, as the original's
/// audio menu lists them, registered in the Sound group and shown on the Audio tab
/// (`crate::settings_layout`, #1953). Called by the binary after the picture's rows.
pub fn register_settings(app: &mut App) {
    use crate::settings::{add_setting, Setting, Slider};
    if !app.world().contains_resource::<SoundVolumes>() {
        return;
    }
    let slider = |get: fn(&World) -> f32, set: fn(&mut World, f32)| Slider { get, set, min: 0.0, step: 0.05, shown: None };
    add_setting(
        app,
        Setting::slider(
            "volume-master",
            GROUP_SOUND,
            "Master",
            "How loud all sound is: each volume below is a part of this one.",
            slider(|w| w.resource::<SoundVolumes>().master(), |w, v| w.resource::<SoundVolumes>().set_master(v)),
        ),
    );
    // Key, label, note, get, set.
    type Row = (&'static str, &'static str, &'static str, fn(&World) -> f32, fn(&mut World, f32));
    let rows: [Row; 5] = [
        ("volume-music", "Music", "The music of the place you are in and the main menu's theme.", |w| w.resource::<SoundVolumes>().get(SoundCategory::Music), |w, v| w.resource::<SoundVolumes>().set(SoundCategory::Music, v)),
        ("volume-footstep", "Footstep", "Footsteps, jumps and landings, yours and everyone's.", |w| w.resource::<SoundVolumes>().get(SoundCategory::Footstep), |w, v| w.resource::<SoundVolumes>().set(SoundCategory::Footstep, v)),
        ("volume-voice", "Voice", "Spoken lines: conversations and what people say around you.", |w| w.resource::<SoundVolumes>().get(SoundCategory::Voice), |w, v| w.resource::<SoundVolumes>().set(SoundCategory::Voice, v)),
        ("volume-effects", "Effects", "Every other sound: weapons, impacts, menus, doors and the sounds of places.", |w| w.resource::<SoundVolumes>().get(SoundCategory::Effects), |w, v| w.resource::<SoundVolumes>().set(SoundCategory::Effects, v)),
        ("volume-radio", "Radio", "Radio stations, from the Pip-Boy and from radios in the world.", |w| w.resource::<SoundVolumes>().get(SoundCategory::Radio), |w, v| w.resource::<SoundVolumes>().set(SoundCategory::Radio, v)),
    ];
    for (key, label, note, get, set) in rows {
        add_setting(app, Setting::slider(key, GROUP_SOUND, label, note, slider(get, set)));
    }
    if app.world().contains_resource::<crate::sfx::SfxSettings>() {
        add_setting(
            app,
            Setting {
                key: "reverb",
                group: GROUP_SOUND,
                label: "Reverb",
                note: "World sounds echo as the place you are in does (a cave, a hall, a small room). Off: they do not.",
                switches: "--no-reverb",
                get: |w| w.resource::<crate::sfx::SfxSettings>().reverb,
                set: |w, on| w.resource_mut::<crate::sfx::SfxSettings>().reverb = on,
                slider: None,
            },
        );
        add_setting(
            app,
            Setting {
                key: "sound-occlusion",
                group: GROUP_SOUND,
                label: "Sound occlusion",
                note: "Sounds behind walls, floors and closed doors are quieter and duller, as if heard through them. Off: every sound is heard as if in plain view.",
                switches: "--sound-occlusion",
                get: |w| w.resource::<crate::sfx::SfxSettings>().occlusion,
                set: |w, on| w.resource_mut::<crate::sfx::SfxSettings>().occlusion = on,
                slider: None,
            },
        );
    }
    if app.world().contains_resource::<crate::voice::VoiceSettings>() {
        add_setting(
            app,
            Setting {
                key: "voice-reverb",
                group: GROUP_SOUND,
                label: "Voice reverb",
                note: "What people say around you echoes in the place you are in, as Reverb does for world sounds. Conversations stay dry.",
                switches: "",
                get: |w| w.resource::<crate::voice::VoiceSettings>().reverb,
                set: |w, on| w.resource_mut::<crate::voice::VoiceSettings>().reverb = on,
                slider: None,
            },
        );
    }
}

/// The run-long mixer every sound plays into, and the line to the watcher thread.
#[derive(Resource)]
pub struct AudioOut {
    mixer: Mixer,
    /// Each category's mixer, in [`SoundCategory::ALL`]'s order, playing into `mixer`.
    categories: [Mixer; 5],
    watcher: Sender<Command>,
    stats: Arc<Stats>,
    /// The mix bus the watcher's device (or drain) pulls.
    bus: Arc<Mutex<MixBus>>,
    /// [`MUTE_AID`]: the devices are handed silence (for the report).
    muted: bool,
}

impl AudioOut {
    /// The mixer sounds play into (it outlives any device).
    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    /// The mixer a category's sounds play into.
    pub fn category_mixer(&self, c: SoundCategory) -> &Mixer {
        &self.categories[c.index()]
    }

    /// Drops the device and opens the default one again (`why` goes to the log).
    pub fn reopen(&self, why: &'static str) {
        let _ = self.watcher.send(Command::Reopen(why));
    }

    /// The run-long mixer, its categories' mixers and the bus, with no watcher thread
    /// started (the plugin starts one; the tests pull the bus themselves).
    fn new(volumes: &SoundVolumes) -> (AudioOut, std::sync::mpsc::Receiver<Command>) {
        let new_mixer = || rodio::mixer::mixer(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap());
        let (mixer, source) = new_mixer();
        let categories = SoundCategory::ALL.map(|c| {
            let (m, s) = new_mixer();
            mixer.add(Gain::new(s, volumes.clone(), c));
            m
        });
        let (tx, rx) = channel();
        let bus = Arc::new(Mutex::new(MixBus::new(source)));
        (AudioOut { mixer, categories, watcher: tx, stats: Arc::new(Stats::default()), bus, muted: false }, rx)
    }

    #[cfg(test)]
    pub(crate) fn drain_samples(&self, samples: usize) -> Vec<f32> {
        let mut output = Vec::with_capacity(samples);
        pull(&self.bus, &self.stats, samples, |sample| output.push(sample));
        output
    }

    /// Takes `samples` (even) from the bus at once, as the drain does without a device:
    /// the tests' stand-in for the audio thread.
    #[cfg(test)]
    pub(crate) fn drain(&self, samples: usize) {
        pull(&self.bus, &self.stats, samples, |_| {});
    }
}

/// The output without a device or watcher (the tests' [`AudioOutPlugin`]): the
/// `AudioPlayer<T>` sounds play into the mixer (their `Assets<T>` already there), and
/// [`AudioOut::drain`] takes them on.
#[cfg(test)]
pub(crate) fn test_output<T: Decodable + Asset>(app: &mut App) {
    let volumes = SoundVolumes::default();
    let (out, rx) = AudioOut::new(&volumes);
    // The watcher's line goes nowhere; dropping its end only makes a reopen a no-op.
    drop(rx);
    app.insert_resource(out)
        .insert_resource(volumes)
        .init_resource::<GlobalVolume>()
        .init_resource::<SoundSpeed>()
        .init_resource::<SoundStops>()
        .add_systems(PostUpdate, follow_sound_speed.before(AudioOutSystems))
        .add_systems(PostUpdate, (play_queued::<T>, cleanup_finished::<T>).in_set(AudioOutSystems));
}

enum Command {
    Reopen(&'static str),
    /// The stream of the given open (the watcher's count of opens) reported an error (sent
    /// from cpal's thread, the first time only). An error of an older open is stale (#8573).
    StreamFailed(u64, String),
    /// The open stream reported an error it plays on after (sent from cpal's thread, the
    /// first time only).
    StreamWarned(String),
}

/// What the watcher does with an error from the open stream (#5496).
#[derive(Debug, PartialEq, Eq)]
enum StreamErrorAction {
    /// Count it and keep the stream: an underrun, which the device recovers from by
    /// itself (#7598: counted in [`Stats::underruns`], logged by [`GlitchLog`]).
    Count,
    /// Say so once and keep the stream: the error is about the timing information only.
    /// cpal's ALSA backend reports a hardware timestamp that reads a hair before the
    /// stream's trigger timestamp ("get_htstamp ... was earlier than get_trigger_htstamp",
    /// cpal 0.17 `stream_timestamp_hardware`) and skips that period, but the stream goes
    /// on [observed: cpal 0.17.3 source, `output_stream_worker` continues]. Reopening
    /// starts a new trigger time and meets the same check again: the 130 reopens of #5496.
    Warn,
    /// Reopen the device: it is gone, the stream was invalidated, or the backend failed.
    Reopen,
}

fn stream_error_action(e: &rodio::cpal::StreamError) -> StreamErrorAction {
    use rodio::cpal::StreamError;
    match e {
        StreamError::BufferUnderrun => StreamErrorAction::Count,
        StreamError::BackendSpecific { err } if err.description.contains("get_trigger_htstamp") => StreamErrorAction::Warn,
        _ => StreamErrorAction::Reopen,
    }
}

/// One open stream's errors as its error callback sees them: what to tell the watcher.
struct StreamErrors {
    generation: u64,
    warned: bool,
    failed: bool,
}

impl StreamErrors {
    fn new(generation: u64) -> StreamErrors {
        StreamErrors { generation, warned: false, failed: false }
    }

    /// The message for the watcher about `e`, if any: a warning and a failure the first time
    /// each, nothing for an underrun (counted by the caller). cpal's ALSA worker reports a
    /// POLLERR and polls again without preparing the device, so the same error comes back at
    /// once, over and over, until the stream is dropped [observed: cpal 0.17.3 source,
    /// `poll_descriptors_and_prepare_buffer` and `output_stream_worker`]; queued behind the
    /// reopen, the copies were counted as quick failures of the streams opened after it
    /// [hypothesis: the four reopens within 0.4 s of #8573's report] (#8573).
    fn tell(&mut self, e: &rodio::cpal::StreamError) -> Option<Command> {
        match stream_error_action(e) {
            StreamErrorAction::Count => None,
            StreamErrorAction::Warn if self.warned => None,
            StreamErrorAction::Warn => {
                self.warned = true;
                Some(Command::StreamWarned(e.to_string()))
            }
            StreamErrorAction::Reopen if self.failed => None,
            StreamErrorAction::Reopen => {
                self.failed = true;
                Some(Command::StreamFailed(self.generation, e.to_string()))
            }
        }
    }
}

/// Stream failures soon after opening, in a row: a device whose stream fails every time
/// it opens is not reopened in a tight loop (#5496), but tried again after a wait that
/// grows, never given up for the rest of the run (#8573).
#[derive(Default)]
struct FailStreak {
    count: u32,
}

impl FailStreak {
    /// The open stream failed `open_for` after it opened: `None` to reopen at once, else how
    /// long to wait before the next try. A failure later than [`QUICK_FAIL`] starts the count
    /// over (and the wait with it).
    fn failed(&mut self, open_for: Duration) -> Option<Duration> {
        self.count = if open_for < QUICK_FAIL { self.count + 1 } else { 1 };
        let over = self.count.checked_sub(GIVE_UP_AFTER + 1)?;
        Some(BACKOFF_FIRST.saturating_mul(1u32 << over.min(16)).min(BACKOFF_MAX))
    }

    /// The default device changed or a reopen was asked for: try again from nothing.
    fn reset(&mut self) {
        *self = FailStreak::default();
    }
}

#[derive(Default)]
struct Stats {
    /// Stereo frames taken from the mixer, by a device or the drain.
    frames: AtomicU64,
    opens: AtomicU32,
    reopens: AtomicU32,
    /// `frames` when the last device opened.
    frames_at_open: AtomicU64,
    /// The mix bus's measurements ([`Meter`]), summed over the run: the peaks as the bits
    /// of a non-negative `f32` (whose order is the numbers' order, so `fetch_max` keeps
    /// the loudest), the samples over full scale and the frames limited.
    pre_peak: AtomicU32,
    pre_over: AtomicU64,
    post_peak: AtomicU32,
    post_over: AtomicU64,
    limited: AtomicU64,
    /// What the taps handed the output devices ([`Tap`]): the samples and the loudest of
    /// them (bits as the peaks above), after the mute aid.
    handed: AtomicU64,
    handed_peak: AtomicU32,
    /// Underruns the open stream reported (`StreamError::BufferUnderrun`; #7598).
    underruns: AtomicU64,
    /// Late pulls: the device's tap waited longer than the device's buffer lasts between
    /// two pulls ([`LateWatch`]; #7598).
    late: AtomicU64,
}

impl Stats {
    /// Adds a pull's measurements to the run's.
    fn publish(&self, m: &Meter) {
        self.pre_peak.fetch_max(m.pre_peak.to_bits(), Ordering::Relaxed);
        self.post_peak.fetch_max(m.post_peak.to_bits(), Ordering::Relaxed);
        self.pre_over.fetch_add(m.pre_over, Ordering::Relaxed);
        self.post_over.fetch_add(m.post_over, Ordering::Relaxed);
        self.limited.fetch_add(m.limited, Ordering::Relaxed);
    }

    /// The run's measurements so far.
    fn mix(&self) -> Meter {
        Meter {
            pre_peak: f32::from_bits(self.pre_peak.load(Ordering::Relaxed)),
            pre_over: self.pre_over.load(Ordering::Relaxed),
            post_peak: f32::from_bits(self.post_peak.load(Ordering::Relaxed)),
            post_over: self.post_over.load(Ordering::Relaxed),
            limited: self.limited.load(Ordering::Relaxed),
        }
    }
}

/// What the mix bus measured over some samples: the loudest sample and the samples over
/// full scale (`abs > 1`) before the output's protection (`pre`) and after it (`post`),
/// and the stereo frames the protection turned down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Meter {
    pre_peak: f32,
    pre_over: u64,
    post_peak: f32,
    post_over: u64,
    limited: u64,
}

/// Counts one sample into a peak and an over-full-scale count (a sample that is not a
/// number counts as neither).
fn measure(peak: &mut f32, over: &mut u64, s: f32) {
    let a = s.abs();
    if a > *peak {
        *peak = a;
    }
    if a > 1.0 {
        *over += 1;
    }
}

/// The run-long mix on its way to the output (module notes): the mixer every category
/// plays into, measured before and after the output's protection, the [`Limiter`]. Kept
/// in the bus with it for the whole run, so a reopened device goes on with its delay and
/// its gain as they were.
pub(crate) struct MixBus {
    source: MixerSource,
    limiter: Limiter,
    /// The right sample of a frame a pull of an odd number of samples stopped inside
    /// (the output pulls whole frames; kept so an odd pull loses nothing).
    carry: Option<f32>,
}

impl MixBus {
    fn new(source: MixerSource) -> MixBus {
        MixBus { source, limiter: Limiter::new(), carry: None }
    }

    /// `n` samples of the mix as the output gets them, each to `each`, measured into
    /// `meter` before the limiter and after it; silence where nothing plays. The mix is
    /// taken a stereo frame at a time.
    fn fill(&mut self, n: usize, meter: &mut Meter, mut each: impl FnMut(f32)) {
        let mut left = n;
        if left > 0 {
            if let Some(r) = self.carry.take() {
                each(r);
                left -= 1;
            }
        }
        while left > 0 {
            let l = self.source.next().unwrap_or(0.0);
            let r = self.source.next().unwrap_or(0.0);
            measure(&mut meter.pre_peak, &mut meter.pre_over, l);
            measure(&mut meter.pre_peak, &mut meter.pre_over, r);
            let (l, r, limited) = self.limiter.process(l, r);
            meter.limited += limited as u64;
            measure(&mut meter.post_peak, &mut meter.post_over, l);
            measure(&mut meter.post_peak, &mut meter.post_over, r);
            each(l);
            left -= 1;
            if left > 0 {
                each(r);
                left -= 1;
            } else {
                self.carry = Some(r);
            }
        }
    }
}

/// The limiter's ceiling: the loudest a sample leaves the mix bus (#2217) [design: a
/// little below full scale, so nothing reaches the device over it and ordinary sound
/// below it is not touched; whether the original limits its mix is not known].
pub const LIMIT_THRESHOLD: f32 = 0.98;
/// How far ahead the limiter looks, in 48 kHz frames: 3 ms [design: time enough to turn
/// the gain down before a peak, so one frame cannot pass over; it delays all sound by
/// as much].
pub const LIMIT_LOOKAHEAD: usize = 144;
/// The fastest the limiter's gain comes back up: from 0 to unity over this [design: not
/// so fast that it pumps between peaks close together].
pub const LIMIT_RELEASE: Duration = Duration::from_millis(50);
/// Room in the limiter's queue of coming peaks: at most `LIMIT_LOOKAHEAD + 2` are held.
const LIMIT_QUEUE: usize = 256;

/// The output's protection (#2217, module notes) [design]: a look-ahead limiter on the
/// summed 48 kHz stereo mix, after the categories' and the master's volumes, one gain
/// for both channels of a frame (so a sound's place in stereo is kept). Each frame `n`
/// needs a gain `a[n] = LIMIT_THRESHOLD / max(|left|, |right|)` when its louder sample is
/// over the threshold, else 1. The frame goes out [`LIMIT_LOOKAHEAD`] (`L`) frames later
/// at `gain[n] = min(ceiling[n], gain[n-1] + 1 / (48000 × LIMIT_RELEASE))`, where
/// `ceiling[n] = min(1, a[n+k] + k / L for k in 0..=L)`: the gain is never above what the
/// frame itself needs (no sample leaves over the threshold), starts down in a straight
/// line within the look-ahead before a peak (from the farthest frame whose `a + k / L` is
/// below 1: about 73 frames ahead for a peak needing 0.49, the whole `L` only for one
/// needing next to nothing), and comes back no faster than the release. The future
/// minimum is kept in a queue whose values rise from front to back (a frame's
/// `a + (m - n) / L`, compared by frame numbers' differences, so the numbers can wrap);
/// frames needing no turn-down are not queued. A stream that stays at or below the
/// threshold comes out exactly as it went in, `L` frames later; around an overload some
/// quieter samples are turned down with it. A frame with a sample that is not a number
/// (or infinite) is silence. A frame turned down has its samples held to the threshold
/// as well, so the product's rounding (one f32 step at most) cannot put one over it.
/// Buffers allocated at creation; per frame a few compares, two multiplies and two
/// clamps, nothing allocated, no lock, no log.
pub(crate) struct Limiter {
    /// The frames on their way out, `L` of them, and where the next goes in.
    delay: Box<[[f32; 2]]>,
    pos: usize,
    /// The coming frames that need turning down: (frame number, `a`), a ring.
    queue: Box<[(u32, f32)]>,
    head: usize,
    len: usize,
    /// The number of the next frame in (wrapping) and the gain of the last frame out.
    frame: u32,
    gain: f32,
}

impl Limiter {
    fn new() -> Limiter {
        Limiter::starting_at(0)
    }

    /// A limiter whose first frame is numbered `frame` (the tests' wrap of the numbers).
    fn starting_at(frame: u32) -> Limiter {
        Limiter {
            delay: vec![[0.0; 2]; LIMIT_LOOKAHEAD].into_boxed_slice(),
            pos: 0,
            queue: vec![(0, 0.0); LIMIT_QUEUE].into_boxed_slice(),
            head: 0,
            len: 0,
            frame,
            gain: 1.0,
        }
    }

    fn release_step() -> f32 {
        1.0 / (RATE as f32 * LIMIT_RELEASE.as_secs_f32())
    }

    /// Takes the frame `(l, r)` in and gives out the one [`LIMIT_LOOKAHEAD`] frames before
    /// it, limited, and whether its gain was below unity.
    fn process(&mut self, l: f32, r: f32) -> (f32, f32, bool) {
        let (l, r) = if l.is_finite() && r.is_finite() { (l, r) } else { (0.0, 0.0) };
        let la = LIMIT_LOOKAHEAD as f32;
        let i = self.frame;
        let peak = l.abs().max(r.abs());
        if peak > LIMIT_THRESHOLD {
            let a = LIMIT_THRESHOLD / peak;
            // Those behind it that would never be the lowest again go.
            while self.len > 0 {
                let (m, b) = self.queue[(self.head + self.len - 1) % LIMIT_QUEUE];
                if b - i.wrapping_sub(m) as f32 / la >= a {
                    self.len -= 1;
                } else {
                    break;
                }
            }
            self.queue[(self.head + self.len) % LIMIT_QUEUE] = (i, a);
            self.len += 1;
        }
        // The frame going out, `L` before this one; the queued frames before it go.
        let out = i.wrapping_sub(LIMIT_LOOKAHEAD as u32);
        while self.len > 0 && i.wrapping_sub(self.queue[self.head].0) > LIMIT_LOOKAHEAD as u32 {
            self.head = (self.head + 1) % LIMIT_QUEUE;
            self.len -= 1;
        }
        let ceiling = match self.len {
            0 => 1.0,
            _ => {
                let (m, a) = self.queue[self.head];
                (a + m.wrapping_sub(out) as f32 / la).min(1.0)
            }
        };
        self.gain = ceiling.min(self.gain + Limiter::release_step());
        let [ol, or] = std::mem::replace(&mut self.delay[self.pos], [l, r]);
        self.pos = (self.pos + 1) % LIMIT_LOOKAHEAD;
        self.frame = i.wrapping_add(1);
        if self.gain < 1.0 {
            // `|x| × gain` can round one f32 step over the threshold; held to it.
            let held = |s: f32| (s * self.gain).clamp(-LIMIT_THRESHOLD, LIMIT_THRESHOLD);
            (held(ol), held(or), true)
        } else {
            (ol, or, false)
        }
    }
}

/// Why a playing sound was stopped before its end ([`stop_sound`]), as the summary lines
/// name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// A one-shot taken over at its SOUN's voice limit (`crate::sfx::MAX_SAME`).
    Steal,
    /// A LoopSound stopped or started again.
    Loop,
    /// A script's StopSound (without a fade).
    Script,
    /// An ambient loop no longer heard, or of a place left.
    Ambient,
    /// A radio's track replaced, a receiver no longer heard, or of a place left.
    Radio,
    /// A voice line cut or replaced.
    Voice,
    /// A holotape's response cut: the tape stopped, by a script or by picking another
    /// (`crate::holotape`).
    Holotape,
    /// A film's sound cut: the film skipped (`crate::intro`).
    Film,
}

impl StopReason {
    /// How many reasons there are.
    pub const COUNT: usize = 8;
    pub const ALL: [StopReason; StopReason::COUNT] =
        [StopReason::Steal, StopReason::Loop, StopReason::Script, StopReason::Ambient, StopReason::Radio, StopReason::Voice, StopReason::Holotape, StopReason::Film];
    /// The reasons the summary lines first had; the later ones are told at the end of each
    /// line, so what reads the earlier fields reads them as before.
    const FIRST: usize = 6;

    fn index(self) -> usize {
        self as usize
    }

    fn name(self) -> &'static str {
        match self {
            StopReason::Steal => "steals",
            StopReason::Loop => "loop stops",
            StopReason::Script => "script stops",
            StopReason::Ambient => "ambient stops",
            StopReason::Radio => "radio stops",
            StopReason::Voice => "voice stops",
            StopReason::Holotape => "holotape stops",
            StopReason::Film => "film stops",
        }
    }
}

/// The playing sounds stopped before their end, by [`StopReason`]: removed at once,
/// mid-waveform (`hard`), or faded out (`declicked`, and of those the fades that ended,
/// `completed`). One not attached to the output yet, or already over, counts as neither.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct SoundStops {
    pub hard: [u32; StopReason::COUNT],
    pub declicked: [u32; StopReason::COUNT],
    pub completed: u32,
}

impl SoundStops {
    /// `N steals, N loop stops, …` of `counts`, for `reasons`.
    fn fields(counts: &[u32; StopReason::COUNT], reasons: &[StopReason]) -> String {
        reasons.iter().map(|r| format!("{} {}", counts[r.index()], r.name())).collect::<Vec<_>>().join(", ")
    }

    /// The `sfx hard stops: …` summary line, every reason.
    pub fn hard_line(&self) -> String {
        format!("sfx hard stops: {}", SoundStops::fields(&self.hard, &StopReason::ALL))
    }

    /// The `sfx declicks: …` summary line: the first reasons, the fades played out and
    /// not, then the later reasons (`…; C completed, W pending; H holotape stops, F film
    /// stops`); W counts every reason's.
    pub fn declick_line(&self) -> String {
        let started: u32 = self.declicked.iter().sum();
        let (first, later) = StopReason::ALL.split_at(StopReason::FIRST);
        format!(
            "sfx declicks: {}; {} completed, {} pending; {}",
            SoundStops::fields(&self.declicked, first),
            self.completed,
            started.saturating_sub(self.completed),
            SoundStops::fields(&self.declicked, later)
        )
    }
}

/// How long a sound stopped before its end takes to fade out (#2217) [design: a straight
/// fall of the amplitude, short enough to keep the attack of what takes its place, long
/// enough not to cut the waveform; how the original stops a sound is not known].
pub const DECLICK_FADE: Duration = Duration::from_millis(5);

/// What a playing sound's [`DeclickSource`] shares with the main thread: whether it was
/// asked to stop (once set, never cleared), and the speed its player plays it at (the
/// sink's speed, slow motion's included), so its fade lasts [`DECLICK_FADE`] as heard.
struct StopShared {
    stop: AtomicBool,
    speed: AtomicU32,
}

/// The stop of one playing sound (module notes), put on its entity with its sink by
/// [`play_queued`]. Of the playing, not of the asset: a cached sound's samples are shared
/// by many players, a stop is not.
#[derive(Component, Clone)]
pub struct StopControl(Arc<StopShared>);

impl StopControl {
    fn new(speed: f32) -> StopControl {
        let c = StopControl(Arc::new(StopShared { stop: AtomicBool::new(false), speed: AtomicU32::new(0) }));
        c.set_speed(speed);
        c
    }

    /// Asks the sound to fade out and end; asking again changes nothing.
    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.0.stop.load(Ordering::Relaxed)
    }

    pub(crate) fn set_speed(&self, speed: f32) {
        self.0.speed.store(speed.to_bits(), Ordering::Relaxed);
    }
}

/// A playing sound fading out after a stop ([`stop_sound`]): its entity and sink stay
/// until the fade has played out, then [`cleanup_finished`] removes it, whatever its
/// playback mode. Its owner no longer counts it as its own (the owner's marker or map
/// entry goes at the stop) and leaves its pause and volume alone; a voice limit still
/// counts it until it has ended (`crate::sfx`).
#[derive(Component, Debug)]
pub struct Retiring;

/// A whole playing sound (after its skip, take and repeat), faded out over
/// [`DECLICK_FADE`] once its [`StopControl`] says stop, then ended for good: a straight
/// fall of the amplitude, one gain for all the channels of a frame, the tail of its
/// reverb with it, then one frame of silence and the end. Outside the repeat, so a looped
/// sound cannot start again after its fade. One multiply a sample, nothing allocated.
pub(crate) struct DeclickSource<S> {
    inner: S,
    control: Arc<StopShared>,
    /// The gain of the frame being played and the samples of it still to come.
    gain: f32,
    left: u16,
    channels: u16,
    /// Fading (a stop was seen at a frame's start); ended (it never plays again).
    fading: bool,
    done: bool,
}

impl<S: Source> DeclickSource<S> {
    fn new(inner: S, control: &StopControl) -> DeclickSource<S> {
        let channels = inner.channels().get().max(1);
        DeclickSource { inner, control: control.0.clone(), gain: 1.0, left: 0, channels, fading: false, done: false }
    }

    /// How much the gain falls in a frame of the source: [`DECLICK_FADE`] of playing time
    /// at the rate its player plays it at ([`played_rate`]: slowed, a frame lasts longer).
    fn step(&self) -> f32 {
        let speed = f32::from_bits(self.control.speed.load(Ordering::Relaxed));
        1.0 / (played_rate(self.inner.sample_rate().get(), speed) * DECLICK_FADE.as_secs_f32())
    }
}

/// The frames a second a source of `rate` Hz is played at by a player at `speed`: what
/// the player's speed stage reports to the mixer, `rate × speed` in whole hertz, at least
/// 1 (rodio 0.22's `Speed::sample_rate`, which `Player::set_speed` drives; Bevy's
/// `AudioSink::set_speed` passes the speed on as it is). The fade is timed by the same
/// number, so it lasts [`DECLICK_FADE`] as heard at any speed the sink is given (a speed
/// that is not a number, or not above 0, plays at 1 Hz there and here).
fn played_rate(rate: u32, speed: f32) -> f32 {
    (rate as f32 * speed).max(1.0) as u32 as f32
}

impl<S: Source> Iterator for DeclickSource<S> {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<rodio::Sample> {
        if self.done {
            return None;
        }
        if self.left == 0 {
            // A frame starts: the stop is read here, so every channel of a frame shares
            // its gain.
            if self.fading || self.control.stop.load(Ordering::Relaxed) {
                if self.fading && self.gain <= 0.0 {
                    // The frame of silence has played.
                    self.done = true;
                    return None;
                }
                self.fading = true;
                self.gain = (self.gain - self.step()).max(0.0);
            }
            self.left = self.channels;
        }
        self.left -= 1;
        if self.fading && self.gain <= 0.0 {
            // The last frame, silent: the source is not read for it.
            return Some(0.0);
        }
        match self.inner.next() {
            Some(s) => Some(if self.fading { s * self.gain } else { s }),
            None => {
                self.done = true;
                None
            }
        }
    }
}

impl<S: Source> Source for DeclickSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        if self.done {
            Some(0)
        } else {
            self.inner.current_span_len()
        }
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(pos)
    }
}

/// Modulates a live or pending sound's volume and playback speed without
/// restarting it. Updates `PlaybackSettings` (so pending-decode sounds and
/// future `SoundSpeed` changes inherit the new pitch/volume) and, if an active
/// `AudioSink` is already attached, applies the new volume/speed immediately
/// (keeping `StopControl`'s declick fade speed synchronized).
#[allow(clippy::too_many_arguments)]
pub fn modulate_sound(
    settings: &mut PlaybackSettings,
    sink: Option<&mut AudioSink>,
    control: Option<&StopControl>,
    category: SoundCategory,
    keeps_speed: bool,
    global_volume: f32,
    slow_speed: f32,
    linear_volume: f32,
    pitch: f32,
) {
    let clamped_vol = if linear_volume.is_finite() {
        linear_volume.clamp(0.0, 4.0)
    } else {
        0.0
    };
    let clamped_pitch = if pitch.is_finite() {
        pitch.clamp(0.1, 4.0)
    } else {
        1.0
    };
    settings.volume = Volume::Linear(clamped_vol);
    settings.speed = clamped_pitch;
    if let Some(sink) = sink {
        let effective_vol = Some(clamped_vol * global_volume)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 4.0);
        let effective_speed =
            (clamped_pitch * speed_factor(slow_speed, category, keeps_speed)).clamp(0.05, 8.0);
        sink.set_volume(Volume::Linear(effective_vol));
        sink.set_speed(effective_speed);
        if let Some(c) = control {
            c.set_speed(effective_speed);
        }
    }
}

/// Stops the sound `entity` plays, before its end, for `why` (module notes): a sound
/// attached to the output and still playing fades out over [`DECLICK_FADE`] (counted as
/// a declick; a paused one is resumed so its fade can play out) and is [`Retiring`] until
/// its fade has ended; one asked for but not attached yet (no sound made) or already over
/// is removed at once, uncounted. Asking again for a sound already fading changes
/// nothing. A sound attached without a [`StopControl`] (none is) would be removed at
/// once and counted as a hard stop. The caller drops its own claim on the sound (its
/// marker, its map entry) itself.
pub fn stop_sound(commands: &mut Commands, entity: Entity, why: StopReason) {
    commands.entity(entity).queue_silenced(move |e: EntityWorldMut| stop_now(e, why));
}

fn stop_now(mut e: EntityWorldMut, why: StopReason) {
    if e.contains::<Retiring>() {
        return;
    }
    let playing = e.get::<AudioSink>().is_some_and(|s| !s.empty());
    if !playing {
        e.despawn();
        return;
    }
    let Some(control) = e.get::<StopControl>().cloned() else {
        if let Some(mut stops) = e.get_resource_mut::<SoundStops>() {
            stops.hard[why.index()] += 1;
        }
        e.despawn();
        return;
    };
    control.stop();
    if let Some(sink) = e.get::<AudioSink>() {
        if sink.is_paused() {
            sink.play();
        }
    }
    e.insert(Retiring);
    if let Some(mut stops) = e.get_resource_mut::<SoundStops>() {
        stops.declicked[why.index()] += 1;
    }
}

/// The output and the playing of every `AudioPlayer<T>` registered with [`AddAudioSource`].
pub struct AudioOutPlugin;

impl Plugin for AudioOutPlugin {
    fn build(&self, app: &mut App) {
        let volumes = SoundVolumes::default();
        let (mut out, rx) = AudioOut::new(&volumes);
        let muted = mutes(std::env::var(MUTE_AID).ok().as_deref());
        out.muted = muted;
        let (shared, thread_tx, thread_stats) = (out.bus.clone(), out.watcher.clone(), out.stats.clone());
        if let Err(e) = std::thread::Builder::new()
            .name("audio output".into())
            .spawn(move || watch(shared, rx, thread_tx, thread_stats, muted))
        {
            warn!("audio output: no watcher thread ({e}); no sound");
        }
        if muted {
            app.add_systems(Startup, || {
                info!("test aid: muted (sound systems running): NVF_PLAY_TEST_MUTE gives the output device silence; every sound, volume and measurement is as heard")
            });
        }
        app.insert_resource(out)
            .insert_resource(volumes)
            .init_resource::<GlobalVolume>()
            .init_resource::<SoundSpeed>()
            .init_resource::<SoundStops>()
            .add_systems(Update, test_reopen)
            .add_systems(PostUpdate, (follow_sound_speed, follow_split_sound.run_if(resource_exists::<SplitSound>)).before(AudioOutSystems))
            .add_systems(Last, report)
            .add_audio_source::<AudioSource>()
            .init_asset_loader::<AudioLoader>();
    }
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct AudioOutSystems;

/// Split screen's player 2 (nvforever `split.rs`, `split/sound.rs`): while the players
/// are together (`own_world` false) this game plays only its interface's sounds
/// ([`KeepsSpeed`]) and the voice of its own conversation ([`OwnConversation`]); player
/// 1's game plays the world for both, so nothing is heard twice. While they are apart,
/// this game plays its own world too [design: player 2
/// gets sounds when they are not in the same area as the host].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SplitSound {
    pub own_world: bool,
}

impl SplitSound {
    /// Whether a sound plays muted in this game (`split` its [`SplitSound`], if it is
    /// player 2's).
    pub fn mutes(split: Option<&SplitSound>, keeps: bool, own_conversation: bool) -> bool {
        split.is_some_and(|s| !s.own_world) && !keeps && !own_conversation
    }
}

/// The voice of this game's player's own conversation: split screen's player 2 always
/// plays it ([`SplitSound`]); a conversation runs in that player's own game, so no other
/// game plays it.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct OwnConversation;

/// A `PlaybackMode::Despawn` sound: despawned when it ends (Bevy's marker is crate-private).
#[derive(Component)]
struct DespawnWhenDone;

/// A `PlaybackMode::Remove` sound: its audio components removed when it ends.
#[derive(Component)]
struct RemoveWhenDone;

/// Registers a [`Decodable`] asset type so its `AudioPlayer<T>` entities play through
/// [`AudioOut`] (the replacement for `bevy::audio::AddAudioSource`).
pub trait AddAudioSource {
    fn add_audio_source<T: Decodable + Asset>(&mut self) -> &mut Self;
}

impl AddAudioSource for App {
    fn add_audio_source<T: Decodable + Asset>(&mut self) -> &mut Self {
        self.init_asset::<T>()
            .add_systems(PostUpdate, (play_queued::<T>, cleanup_finished::<T>).in_set(AudioOutSystems))
    }
}

/// [design] rodio 0.22.2 (source/repeat.rs) buffers the first pass for replay.
/// A looping PcmDecoder wraps internally, so that pass would grow forever.
/// A duration still cuts a finite clip out of the stream for rodio to repeat.
fn needs_buffered_repeat(source: &dyn std::any::Any, settings: &PlaybackSettings) -> bool {
    matches!(settings.mode, PlaybackMode::Loop)
        && (settings.duration.is_some() || !source.downcast_ref::<crate::sfx::PcmSound>().is_some_and(crate::sfx::PcmSound::loops_in_decoder))
}

/// Starts every `AudioPlayer<T>` without a sink whose asset has loaded (as Bevy's
/// `play_queued_audio_system`, plain sinks only).
#[allow(clippy::type_complexity)]
fn play_queued<T: Decodable + Asset>(
    out: Option<Res<AudioOut>>,
    sources: Res<Assets<T>>,
    (global, split): (Res<GlobalVolume>, Option<Res<SplitSound>>),
    slow: Res<SoundSpeed>,
    queued: Query<(Entity, &AudioPlayer<T>, &PlaybackSettings, Option<&SoundCategory>, Has<KeepsSpeed>, Has<OwnConversation>), Without<AudioSink>>,
    mut warned: Local<bool>,
    mut commands: Commands,
) {
    let Some(out) = out else { return };
    for (entity, player, settings, category, keeps, own_conversation) in &queued {
        let Some(source) = sources.get(&player.0) else { continue };
        if settings.spatial && !*warned {
            *warned = true;
            warn!("audio output: spatial sound is not built; {entity} plays without it");
        }
        // A broken file's decoder that panics while opening is that sound's failure, not
        // the game's (nvf_assets::guard): the sound is dropped.
        let decoder = match nvf_assets::guard::guarded(|| Ok(source.decoder())) {
            Ok(d) => GuardedSource::new(d),
            Err(e) => {
                warn!("audio output: a sound could not be opened ({e}); it is skipped");
                commands.entity(entity).try_despawn();
                continue;
            }
        };
        let sink = Player::connect_new(out.category_mixer(category.copied().unwrap_or_default()));
        let speed = settings.speed * speed_factor(slow.0, category.copied().unwrap_or_default(), keeps);
        let control = StopControl::new(speed);
        // The whole sound, its repeat included, goes through the declick (a stop inside
        // the repeat would let the repeat start it again).
        let looped = needs_buffered_repeat(source, settings);
        match (settings.start_position, settings.duration, looped) {
            (Some(s), Some(d), true) => append_declicked(&sink, decoder.skip_duration(s).take_duration(d).repeat_infinite(), &control),
            (Some(s), None, true) => append_declicked(&sink, decoder.skip_duration(s).repeat_infinite(), &control),
            (None, Some(d), true) => append_declicked(&sink, decoder.take_duration(d).repeat_infinite(), &control),
            (None, None, true) => append_declicked(&sink, decoder.repeat_infinite(), &control),
            (Some(s), Some(d), false) => append_declicked(&sink, decoder.skip_duration(s).take_duration(d), &control),
            (Some(s), None, false) => append_declicked(&sink, decoder.skip_duration(s), &control),
            (None, Some(d), false) => append_declicked(&sink, decoder.take_duration(d), &control),
            (None, None, false) => append_declicked(&sink, decoder, &control),
        }
        let mut sink = AudioSink::new(sink);
        if settings.muted || SplitSound::mutes(split.as_deref(), keeps, own_conversation) {
            sink.mute();
        }
        sink.set_speed(speed);
        // A volume that is not a number would reach the mix after the guard: silence.
        sink.set_volume(Volume::Linear(Some(settings.volume.to_linear() * global.volume.to_linear()).filter(|v| v.is_finite()).unwrap_or(0.0)));
        if settings.paused {
            sink.pause();
        }
        let mut e = commands.entity(entity);
        match settings.mode {
            PlaybackMode::Loop | PlaybackMode::Once => e.insert((sink, control)),
            PlaybackMode::Despawn => e.insert((sink, control, DespawnWhenDone)),
            PlaybackMode::Remove => e.insert((sink, control, RemoveWhenDone)),
        };
    }
}

/// Split screen's player 2: when the players come together or go apart ([`SplitSound`]),
/// the world's sounds already playing go silent or are heard (a loop's ambience, a song
/// from a radio), as new ones start.
#[allow(clippy::type_complexity)]
fn follow_split_sound(split: Option<Res<SplitSound>>, mut sinks: Query<(&mut AudioSink, &PlaybackSettings, Has<KeepsSpeed>, Has<OwnConversation>)>) {
    let Some(split) = split.filter(|s| s.is_changed()) else { return };
    for (mut sink, settings, keeps, own_conversation) in &mut sinks {
        let mute = settings.muted || SplitSound::mutes(Some(&split), keeps, own_conversation);
        if mute && !sink.is_muted() {
            sink.mute();
        } else if !mute && sink.is_muted() {
            sink.unmute();
        }
    }
}

/// Appends a whole sound to its player through its [`DeclickSource`].
fn append_declicked<S: Source + Send + 'static>(sink: &Player, source: S, control: &StopControl) {
    sink.append(DeclickSource::new(source, control));
}

/// What a sound's own speed is multiplied by at sound speed `slow`.
fn speed_factor(slow: f32, category: SoundCategory, keeps: bool) -> f32 {
    if keeps || !category.slows() {
        1.0
    } else {
        slow
    }
}

/// A change of [`SoundSpeed`] reaches every sound already playing (new ones start at it,
/// [`play_queued`]).
#[allow(clippy::type_complexity)]
fn follow_sound_speed(
    slow: Res<SoundSpeed>,
    sinks: Query<(&AudioSink, &PlaybackSettings, Option<&SoundCategory>, Has<KeepsSpeed>, Option<&StopControl>)>,
    mut told: Local<Option<f32>>,
) {
    if !slow.is_changed() {
        return;
    }
    let before = told.replace(slow.0).unwrap_or(1.0);
    // Easing changes it every frame: the log tells only of slowing and of speed back
    // (below 0.995, so the speed told as slowed reads below 1.00).
    let slowed = |s: f32| s < 0.995;
    if slowed(before) != slowed(slow.0) {
        info!("sound speed: {before:.2} -> {:.2}", slow.0);
    }
    for (sink, settings, category, keeps, control) in &sinks {
        let speed = settings.speed * speed_factor(slow.0, category.copied().unwrap_or_default(), keeps);
        sink.set_speed(speed);
        // The fade of a stopped sound follows its speed.
        if let Some(c) = control {
            c.set_speed(speed);
        }
    }
}

/// Despawns (or strips) finished `Despawn` (`Remove`) sounds, as Bevy's
/// `cleanup_finished_audio`, and despawns the [`Retiring`] ones whose fade has ended,
/// whatever their mode (counted as completed declicks).
#[allow(clippy::type_complexity)]
fn cleanup_finished<T: Decodable + Asset>(
    mut commands: Commands,
    despawn: Query<(Entity, &AudioSink), (With<DespawnWhenDone>, With<AudioPlayer<T>>, Without<Retiring>)>,
    remove: Query<(Entity, &AudioSink), (With<RemoveWhenDone>, With<AudioPlayer<T>>, Without<Retiring>)>,
    retiring: Query<(Entity, &AudioSink), (With<Retiring>, With<AudioPlayer<T>>)>,
    mut stops: Option<ResMut<SoundStops>>,
) {
    for (entity, sink) in &retiring {
        if sink.empty() {
            commands.entity(entity).try_despawn();
            if let Some(stops) = stops.as_mut() {
                stops.completed += 1;
            }
        }
    }
    for (entity, sink) in &despawn {
        if sink.empty() {
            commands.entity(entity).try_despawn();
        }
    }
    for (entity, sink) in &remove {
        if sink.empty() {
            commands.entity(entity).remove::<(AudioPlayer<T>, AudioSink, PlaybackSettings, RemoveWhenDone)>();
        }
    }
}

/// Test aid `NVF_PLAY_TEST_MUTE=1` (module notes): the device plays silence, all else as heard.
pub const MUTE_AID: &str = "NVF_PLAY_TEST_MUTE";

/// Whether [`MUTE_AID`]'s value mutes the device: `1`. Any other value (`0`, as a smoke
/// scenario that is to be heard sets it) or none leaves the sound on.
fn mutes(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// The device's view of the run-long mixer: never ends (silence when nothing plays), so
/// the device mixer keeps it. Muted ([`MUTE_AID`]), it hands the device silence once the
/// bus has measured each block, so the bus runs as for a device that is heard.
struct Tap {
    shared: Arc<Mutex<MixBus>>,
    stats: Arc<Stats>,
    muted: bool,
    buf: Vec<f32>,
    pos: usize,
    late: LateWatch,
}

impl Tap {
    fn new(shared: Arc<Mutex<MixBus>>, stats: Arc<Stats>, muted: bool, buffer: Option<Duration>) -> Tap {
        Tap { shared, stats, muted, buf: Vec::with_capacity(BLOCK), pos: 0, late: LateWatch::new(buffer) }
    }
}

/// Late pulls of the device's tap (#7598) [design]: the device asks for sound while it
/// still holds at most one buffer of it, so a gap between two pulls longer than the
/// buffer lasts means it ran out in between [hypothesis: holds for a stream that fills
/// its whole buffer, as cpal's WASAPI and ALSA streams do]. Counted where the backend
/// reports no underruns of its own: cpal 0.17 reports them on ALSA and JACK only, not
/// on WASAPI [observed: cpal 0.17.3 source, `StreamError::BufferUnderrun` sent only from
/// `host/alsa` and `host/jack`]. A stream whose buffer size is not known is not watched.
struct LateWatch {
    limit: Option<Duration>,
    last: Option<Instant>,
}

impl LateWatch {
    fn new(limit: Option<Duration>) -> LateWatch {
        LateWatch { limit, last: None }
    }

    /// A pull at `now`: whether it came late (the first pull after opening never does).
    fn pull(&mut self, now: Instant) -> bool {
        let late = matches!((self.limit, self.last), (Some(limit), Some(last)) if now.saturating_duration_since(last) > limit);
        self.last = Some(now);
        late
    }
}

impl Iterator for Tap {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<rodio::Sample> {
        if self.pos == self.buf.len() {
            self.buf.clear();
            let muted = self.muted;
            if self.late.pull(Instant::now()) {
                self.stats.late.fetch_add(1, Ordering::Relaxed);
            }
            pull(&self.shared, &self.stats, BLOCK, |s| self.buf.push(if muted { 0.0 } else { s }));
            // What the device gets, measured where it leaves the game.
            let peak = self.buf.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            self.stats.handed.fetch_add(self.buf.len() as u64, Ordering::Relaxed);
            self.stats.handed_peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
            self.pos = 0;
        }
        self.pos += 1;
        Some(self.buf[self.pos - 1])
    }
}

impl Source for Tap {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        NonZero::new(CHANNELS).unwrap()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::new(RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Takes `n` samples (even) from the mix bus, silence where nothing plays: the device's
/// tap and the drain without a device alike, so both are measured the same way. The
/// block's measurements are published once, after the lock is let go.
fn pull(shared: &Mutex<MixBus>, stats: &Stats, n: usize, each: impl FnMut(f32)) {
    let mut meter = Meter::default();
    shared.lock().unwrap_or_else(|e| e.into_inner()).fill(n, &mut meter, each);
    stats.frames.fetch_add((n / CHANNELS as usize) as u64, Ordering::Relaxed);
    stats.publish(&meter);
}

fn default_id() -> Option<String> {
    let device = rodio::cpal::default_host().default_output_device()?;
    device.id().ok().map(|id| id.to_string())
}

fn device_name(device: &rodio::cpal::Device) -> String {
    device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "an unnamed device".into())
}

/// Opens the default output device, else the first other one that opens, and taps the mixer
/// (muted with [`MUTE_AID`]: [`Tap`]).
/// `generation` tags the stream's errors (#8573).
fn open(shared: &Arc<Mutex<MixBus>>, tx: &Sender<Command>, stats: &Arc<Stats>, muted: bool, generation: u64) -> Result<MixerDeviceSink, String> {
    let host = rodio::cpal::default_host();
    let mut candidates: Vec<rodio::cpal::Device> = host.default_output_device().into_iter().collect();
    let default = candidates.first().and_then(|d| d.id().ok());
    if let Ok(all) = host.output_devices() {
        candidates.extend(all.filter(|d| d.id().ok() != default || default.is_none()));
    }
    let mut first_err = None;
    for device in candidates {
        let name = device_name(&device);
        let tx = tx.clone();
        let counts = stats.clone();
        let mut errors = StreamErrors::new(generation);
        let opened = DeviceSinkBuilder::from_device(device).and_then(|b| {
            b.with_error_callback(move |e: rodio::cpal::StreamError| {
                if stream_error_action(&e) == StreamErrorAction::Count {
                    counts.underruns.fetch_add(1, Ordering::Relaxed);
                }
                if let Some(command) = errors.tell(&e) {
                    let _ = tx.send(command);
                }
            })
            .open_stream()
        });
        match opened {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                let config = sink.config();
                let buffer = match config.buffer_size() {
                    rodio::cpal::BufferSize::Fixed(frames) => Some(*frames),
                    rodio::cpal::BufferSize::Default => None,
                };
                let lasts = buffer.map(|f| Duration::from_secs_f64(f as f64 / config.sample_rate().get() as f64));
                info!("audio output: opened {name} ({} Hz, {} ch, {})", config.sample_rate(), config.channel_count(), buffer_text(buffer, lasts));
                sink.mixer().add(Tap::new(shared.clone(), stats.clone(), muted, lasts));
                stats.opens.fetch_add(1, Ordering::Relaxed);
                stats.frames_at_open.store(stats.frames.load(Ordering::Relaxed), Ordering::Relaxed);
                return Ok(sink);
            }
            Err(e) => {
                first_err.get_or_insert(format!("{name}: {e}"));
            }
        }
    }
    Err(first_err.unwrap_or_else(|| "no output device".into()))
}

/// The opened line's buffer size: frames asked for and how long they last.
fn buffer_text(frames: Option<u32>, lasts: Option<Duration>) -> String {
    match (frames, lasts) {
        (Some(f), Some(d)) => format!("buffer {f} frames, {:.1} ms", d.as_secs_f64() * 1000.0),
        _ => "buffer the device's default".into(),
    }
}

/// How often at most a line counts the glitches since the last one (#7598) [design].
const GLITCH_LOG_EVERY: Duration = Duration::from_secs(300);

/// The rate-limited log of output glitches (#7598) [design]: the first underrun or late
/// pull of the run gets a line at once; after it, one line every [`GLITCH_LOG_EVERY`] at
/// most, and only when there were more; the exit summary gives the totals.
#[derive(Default)]
struct GlitchLog {
    /// The totals (underruns, late pulls) the last line told.
    told: (u64, u64),
    last_line: Option<Instant>,
}

impl GlitchLog {
    /// The line to log at `now` for the run's totals so far, if any.
    fn line(&mut self, underruns: u64, late: u64, now: Instant) -> Option<String> {
        if (underruns, late) == self.told {
            return None;
        }
        let line = match self.last_line {
            None => format!(
                "audio output: the device ran short of sound ({underruns} underruns, {late} late pulls so far); a sound may have popped. Further ones are counted every {} s and at exit",
                GLITCH_LOG_EVERY.as_secs()
            ),
            Some(last) if now.saturating_duration_since(last) >= GLITCH_LOG_EVERY => format!(
                "audio output: {} underruns, {} late pulls in the last {:.0} s ({underruns} and {late} in all)",
                underruns - self.told.0,
                late - self.told.1,
                now.saturating_duration_since(last).as_secs_f64()
            ),
            Some(_) => return None,
        };
        self.told = (underruns, late);
        self.last_line = Some(now);
        Some(line)
    }
}

/// The watcher thread: owns the device, reopens it on a change, drains the mixer without one.
fn watch(shared: Arc<Mutex<MixBus>>, rx: std::sync::mpsc::Receiver<Command>, tx: Sender<Command>, stats: Arc<Stats>, muted: bool) {
    let mut device: Option<MixerDeviceSink> = None;
    let mut last_default = default_id();
    let mut next_poll = Instant::now();
    let mut last_drain = Instant::now();
    let mut reported_none = false;
    let mut reason: Option<String> = Some(String::new());
    let mut opened_at = Instant::now();
    let mut streak = FailStreak::default();
    // The opens so far (tags each stream's errors) and when the back-off's wait ends.
    let mut generation: u64 = 0;
    let mut retry_at: Option<Instant> = None;
    let mut glitches = GlitchLog::default();
    loop {
        let wait = if device.is_some() { next_poll.saturating_duration_since(Instant::now()) } else { DRAIN_STEP };
        match rx.recv_timeout(wait) {
            Ok(Command::Reopen(why)) => {
                streak.reset();
                retry_at = None;
                reason = Some(why.to_string());
            }
            // An error of a stream already dropped is stale: counted, it would charge the
            // new stream with the old one's failure (#8573).
            Ok(Command::StreamFailed(of, e)) if device.is_some() && of == generation => match streak.failed(opened_at.elapsed()) {
                None => reason = Some(format!("the stream stopped: {e}")),
                Some(wait) => {
                    warn!(
                        "audio output: the stream stopped {} times in a row, each within {} s of opening (last: {e}); trying again in {} s",
                        streak.count,
                        QUICK_FAIL.as_secs(),
                        wait.as_secs()
                    );
                    device = None;
                    last_drain = Instant::now();
                    retry_at = Some(Instant::now() + wait);
                }
            },
            Ok(Command::StreamWarned(e)) => warn!("audio output: the device reported ({e}); only timing information, the stream plays on"),
            Ok(Command::StreamFailed(..)) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        if device.is_none() {
            // Sound goes on into nothing at the real-time rate (capped, should the thread stall).
            let frames = ((now - last_drain).as_secs_f64() * RATE as f64).min(RATE as f64) as usize;
            last_drain = now;
            pull(&shared, &stats, frames * CHANNELS as usize, |_| {});
        }
        if now >= next_poll {
            next_poll = now + POLL;
            if let Some(line) = glitches.line(stats.underruns.load(Ordering::Relaxed), stats.late.load(Ordering::Relaxed), now) {
                warn!("{line}");
            }
            let current = default_id();
            if current != last_default {
                last_default = current;
                if last_default.is_some() && reason.is_none() {
                    streak.reset();
                    retry_at = None;
                    reason = Some("the default output device changed".into());
                }
            }
            if device.is_none() && reason.is_none() {
                match retry_at {
                    Some(at) if now < at => {}
                    Some(_) => {
                        retry_at = None;
                        reason = Some("trying again after the stream kept stopping".into());
                    }
                    None => reason = Some(String::new()),
                }
            }
        }
        let Some(why) = reason.take() else { continue };
        if !why.is_empty() {
            info!("audio output: reopening ({why})");
            stats.reopens.fetch_add(1, Ordering::Relaxed);
        }
        // The old stream goes first: one tap pulls the mixer at a time.
        device = None;
        last_drain = Instant::now();
        generation += 1;
        match open(&shared, &tx, &stats, muted, generation) {
            Ok(d) => {
                device = Some(d);
                opened_at = Instant::now();
                reported_none = false;
            }
            Err(e) if !reported_none => {
                reported_none = true;
                warn!("audio output: no device ({e}); sound runs silent until one appears");
            }
            Err(_) => {}
        }
        next_poll = Instant::now() + POLL;
    }
}

/// `NVF_PLAY_TEST_AUDIO_REOPEN=<seconds>[,...]`: a reopen at each time.
fn test_reopen(time: Res<Time<Real>>, out: Res<AudioOut>, mut times: Local<Option<Vec<f32>>>) {
    let times = times.get_or_insert_with(|| {
        std::env::var("NVF_PLAY_TEST_AUDIO_REOPEN")
            .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect())
            .unwrap_or_default()
    });
    let now = time.elapsed_secs();
    times.retain(|t| {
        let due = *t <= now;
        if due {
            out.reopen("test aid");
        }
        !due
    });
}

fn report(mut exit: MessageReader<AppExit>, out: Res<AudioOut>, volumes: Res<SoundVolumes>) {
    if exit.read().last().is_some() {
        let s = &out.stats;
        let frames = s.frames.load(Ordering::Relaxed);
        info!(
            "audio output summary: opened {} times, {} reopens, {:.1} s mixed, {:.1} s since the last open",
            s.opens.load(Ordering::Relaxed),
            s.reopens.load(Ordering::Relaxed),
            frames as f64 / RATE as f64,
            frames.saturating_sub(s.frames_at_open.load(Ordering::Relaxed)) as f64 / RATE as f64,
        );
        let heard = SoundCategory::ALL.map(|c| format!("{} {:.1} s", c.name(), volumes.0.meters.heard[c.index()].load(Ordering::Relaxed) as f64 / RATE as f64));
        let levels = SoundCategory::ALL.map(|c| format!("{} {:.0}%", c.name(), volumes.get(c) * 100.0));
        info!("audio categories: {} heard; volumes master {:.0}%, {}", heard.join(", "), volumes.master() * 100.0, levels.join(", "));
        let audible = SoundCategory::ALL.map(|c| format!("{} {:.1} s", c.name(), volumes.0.meters.audible[c.index()].load(Ordering::Relaxed) as f64 / RATE as f64));
        info!("audio categories after volumes: {} audible", audible.join(", "));
        let m = s.mix();
        info!(
            "audio mix: pre peak {:.9}, {} samples over full scale; post peak {:.9}, {} samples over full scale; {} frames limited",
            m.pre_peak, m.pre_over, m.post_peak, m.post_over, m.limited
        );
        let handed = s.handed.load(Ordering::Relaxed);
        info!(
            "audio output: the device got {:.1} s, peak {:.9}{}",
            (handed / CHANNELS as u64) as f64 / RATE as f64,
            f32::from_bits(s.handed_peak.load(Ordering::Relaxed)),
            if out.muted { " (muted: NVF_PLAY_TEST_MUTE)" } else { "" }
        );
        info!(
            "audio output glitches: {} underruns, {} late pulls",
            s.underruns.load(Ordering::Relaxed),
            s.late.load(Ordering::Relaxed)
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_looping_pcm_never_builds_a_replay_buffer() {
        use super::{needs_buffered_repeat, Decodable, PlaybackSettings};
        let finite = crate::sfx::PcmSound::from_samples(vec![0.25, -0.25], 1, 22050);
        let looping = finite.with_controls(None, None, true);
        let mut settings = PlaybackSettings::LOOP;
        assert!(needs_buffered_repeat(&finite, &settings));
        assert!(!needs_buffered_repeat(&looping, &settings));
        let mut decoder = looping.decoder();
        for _ in 0..100_000 {
            assert_eq!(decoder.next(), Some(0.25));
            assert_eq!(decoder.next(), Some(-0.25));
        }
        settings.start_position = Some(std::time::Duration::from_secs(1));
        assert!(!needs_buffered_repeat(&looping, &settings));
        settings.duration = Some(std::time::Duration::from_secs(2));
        assert!(needs_buffered_repeat(&looping, &settings));
        assert!(!needs_buffered_repeat(&finite, &PlaybackSettings::ONCE));
    }


    #[test]
    fn a_timestamp_out_of_order_is_warned_not_reopened() {
        use super::{stream_error_action, StreamErrorAction};
        use rodio::cpal::{BackendSpecificError, StreamError};
        // The player's line, cpal 0.17.3's ALSA backend (#5496).
        let description = "get_htstamp `43676.678380145` was earlier than get_trigger_htstamp `43676.678544264`".to_string();
        assert_eq!(stream_error_action(&StreamError::BackendSpecific { err: BackendSpecificError { description } }), StreamErrorAction::Warn);
        assert_eq!(stream_error_action(&StreamError::BufferUnderrun), StreamErrorAction::Count);
        assert_eq!(stream_error_action(&StreamError::DeviceNotAvailable), StreamErrorAction::Reopen);
        assert_eq!(stream_error_action(&StreamError::StreamInvalidated), StreamErrorAction::Reopen);
        let other = BackendSpecificError { description: "snd_pcm_writei failed".into() };
        assert_eq!(stream_error_action(&StreamError::BackendSpecific { err: other }), StreamErrorAction::Reopen);
    }

    #[test]
    fn quick_failures_in_a_row_wait_before_the_next_try() {
        use super::{FailStreak, BACKOFF_FIRST, BACKOFF_MAX, GIVE_UP_AFTER, QUICK_FAIL};
        use std::time::Duration;
        let quick = Duration::from_millis(5);
        let mut streak = FailStreak::default();
        for _ in 0..GIVE_UP_AFTER {
            assert_eq!(streak.failed(quick), None, "reopened at once");
        }
        assert_eq!(streak.failed(quick), Some(BACKOFF_FIRST), "the sixth quick failure in a row waits");
        streak.reset();
        assert_eq!(streak.failed(quick), None, "a device change tries again at once");
        // A stream that played a while before it failed starts the count over.
        for _ in 0..GIVE_UP_AFTER - 1 {
            assert_eq!(streak.failed(quick), None);
        }
        assert_eq!(streak.failed(QUICK_FAIL + Duration::from_secs(1)), None);
        assert_eq!(streak.count, 1);
        // A device that never plays is tried again for the whole run, the wait doubling up
        // to the cap and staying there.
        let mut streak = FailStreak::default();
        let waits: Vec<_> = (0..1000).filter_map(|_| streak.failed(quick)).collect();
        assert_eq!(waits.len(), 1000 - GIVE_UP_AFTER as usize, "never given up");
        assert_eq!(&waits[..4], &[BACKOFF_FIRST, BACKOFF_FIRST * 2, BACKOFF_FIRST * 4, BACKOFF_FIRST * 8]);
        assert!(waits.iter().all(|w| *w <= BACKOFF_MAX));
        assert_eq!(waits.last(), Some(&BACKOFF_MAX));
    }

    /// #8573, made-up sequence shaped like the report: a CPU spike fails six streams in a
    /// row within 2 s of opening; the watcher waits, and once the spike has passed the next
    /// stream plays on, and a later failure is reopened at once.
    #[test]
    fn a_passing_spike_waits_then_plays_again() {
        use super::{FailStreak, BACKOFF_FIRST, GIVE_UP_AFTER};
        use std::time::Duration;
        let mut streak = FailStreak::default();
        let spike = [10, 80, 100, 90, 120, 50].map(Duration::from_millis);
        let actions: Vec<_> = spike.iter().map(|t| streak.failed(*t)).collect();
        assert!(actions[..GIVE_UP_AFTER as usize].iter().all(Option::is_none));
        assert_eq!(actions[GIVE_UP_AFTER as usize], Some(BACKOFF_FIRST));
        // After the wait the stream plays for minutes, then fails once: reopened at once.
        assert_eq!(streak.failed(Duration::from_secs(300)), None);
    }

    /// #8573: one stream's flood of the same error is one message, tagged with its open.
    #[test]
    fn a_stream_reports_its_failure_once() {
        use super::{Command, StreamErrors};
        use rodio::cpal::{BackendSpecificError, StreamError};
        let pollerr = || StreamError::BackendSpecific { err: BackendSpecificError { description: "`alsa::poll()` returned POLLERR".into() } };
        let mut errors = StreamErrors::new(7);
        assert!(matches!(errors.tell(&pollerr()), Some(Command::StreamFailed(7, _))));
        for _ in 0..1000 {
            assert!(errors.tell(&pollerr()).is_none(), "the repeats are not sent");
        }
        assert!(errors.tell(&StreamError::BufferUnderrun).is_none(), "an underrun is only counted");
        let stamp = BackendSpecificError { description: "get_htstamp `1.0` was earlier than get_trigger_htstamp `1.1`".into() };
        assert!(matches!(errors.tell(&StreamError::BackendSpecific { err: stamp.clone() }), Some(Command::StreamWarned(_))));
        assert!(errors.tell(&StreamError::BackendSpecific { err: stamp }).is_none(), "warned once");
    }

    /// #7598: underruns and late pulls are counted, the first gets a line at once and the
    /// rest at most one line every `GLITCH_LOG_EVERY`, only when there were more.
    #[test]
    fn glitches_are_logged_at_once_then_rate_limited() {
        use super::{GlitchLog, GLITCH_LOG_EVERY};
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut log = GlitchLog::default();
        assert_eq!(log.line(0, 0, t0), None, "no glitch, no line");
        let first = log.line(1, 0, t0).expect("the first underrun is told at once");
        assert!(first.contains("1 underruns, 0 late pulls so far"), "{first}");
        // A burst of underruns within the interval: no line each.
        for n in 2..1000 {
            assert_eq!(log.line(n, 3, t0 + Duration::from_secs(n / 10)), None, "{n}: one line per interval at most");
        }
        let later = t0 + GLITCH_LOG_EVERY;
        let line = log.line(1000, 3, later).expect("the interval's count is told");
        assert!(line.contains("999 underruns, 3 late pulls in the last 300 s (1000 and 3 in all)"), "{line}");
        // Nothing new: no line however long it has been.
        assert_eq!(log.line(1000, 3, later + GLITCH_LOG_EVERY * 4), None);
        assert!(log.line(1000, 4, later + GLITCH_LOG_EVERY * 4).is_some(), "a late pull alone is told too");
    }

    /// #7598: a pull later than the device's buffer lasts counts; the first pull after
    /// opening and a stream of unknown buffer never do.
    #[test]
    fn a_pull_later_than_the_buffer_lasts_counts() {
        use super::LateWatch;
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = LateWatch::new(Some(ms(46)));
        assert!(!w.pull(t0), "the first pull");
        assert!(!w.pull(t0 + ms(10)), "a device period");
        assert!(!w.pull(t0 + ms(56)), "exactly the buffer");
        assert!(w.pull(t0 + ms(103)), "47 ms: the buffer ran dry");
        assert!(!w.pull(t0 + ms(110)));
        let mut unknown = LateWatch::new(None);
        assert!(!unknown.pull(t0));
        assert!(!unknown.pull(t0 + Duration::from_secs(5)));
    }

    #[test]
    fn the_opened_line_names_the_buffer() {
        use super::buffer_text;
        use std::time::Duration;
        assert_eq!(buffer_text(Some(2048), Some(Duration::from_secs_f64(2048.0 / 44_100.0))), "buffer 2048 frames, 46.4 ms");
        assert_eq!(buffer_text(None, None), "buffer the device's default");
    }

    use super::*;
    use rodio::buffer::SamplesBuffer;

    fn ones(samples: usize) -> SamplesBuffer {
        SamplesBuffer::new(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap(), vec![1.0; samples])
    }

    #[test]
    fn footsteps_are_the_fst_records() {
        for (edid, c) in [
            (Some("FSTDirtWalkL"), SoundCategory::Footstep),
            (Some("fstWaterSwim"), SoundCategory::Footstep),
            (Some("WPNPistol10mmFire3D"), SoundCategory::Effects),
            (Some("FS"), SoundCategory::Effects),
            (None, SoundCategory::Effects),
        ] {
            assert_eq!(SoundCategory::of_effect(edid), c, "{edid:?}");
        }
    }

    /// Outside split screen the duck stays at 1 and the gain is the master's times the
    /// category's, to the bit: nothing of split screen reaches a single player's sound
    /// (only split screen's `split/sound.rs` sets the duck).
    #[test]
    fn without_split_screen_the_duck_changes_no_gain() {
        let volumes = SoundVolumes::default();
        volumes.set_master(0.73);
        volumes.set(SoundCategory::Voice, 0.41);
        assert_eq!(volumes.duck(), 1.0);
        for c in SoundCategory::ALL {
            assert_eq!(volumes.gain(c).to_bits(), (volumes.master() * volumes.get(c)).to_bits(), "{c:?}");
        }
        assert!(!SplitSound::mutes(None, false, false), "no SplitSound: no sound is muted");
    }

    /// `follow_split_sound` runs only in split screen's player 2 (the one game with a
    /// [`SplitSound`]): a single player's app never runs it.
    #[test]
    fn a_single_players_app_never_runs_follow_split_sound() {
        #[derive(Resource, Default)]
        struct Ran(u32);
        let mut app = App::new();
        app.init_resource::<Ran>().add_systems(Update, (|mut r: ResMut<Ran>| r.0 += 1).run_if(resource_exists::<SplitSound>));
        app.update();
        assert_eq!(app.world().resource::<Ran>().0, 0);
        app.insert_resource(SplitSound::default());
        app.update();
        assert_eq!(app.world().resource::<Ran>().0, 1);
    }

    #[test]
    fn the_volumes_start_at_the_originals_defaults() {
        let volumes = SoundVolumes::default();
        assert_eq!(volumes.master(), 1.0);
        assert_eq!(SoundCategory::ALL.map(|c| volumes.get(c)), [0.6, 0.5, 0.6, 1.0, 0.5], "music, footstep, voice, effects, radio");
        assert!((volumes.gain(SoundCategory::Music) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn a_category_plays_at_its_volume_times_the_master_and_eases_to_a_change() {
        let volumes = SoundVolumes::default();
        volumes.set(SoundCategory::Music, 1.0);
        let (music, source) = rodio::mixer::mixer(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap());
        let mut gain = Gain::new(source, volumes.clone(), SoundCategory::Music);
        music.add(ones(RATE as usize));
        assert_eq!(gain.next(), Some(1.0), "full volume at the start");
        volumes.set_master(0.5);
        volumes.set(SoundCategory::Music, 0.5);
        volumes.set(SoundCategory::Effects, 0.0);
        let eased: Vec<f32> = gain.by_ref().take(10).collect();
        assert!(eased.windows(2).all(|w| w[1] < w[0]) && eased[9] > 0.9, "eased down, not jumped: {eased:?}");
        let ease = (VOLUME_EASE.as_secs_f32() * RATE as f32 * CHANNELS as f32) as usize;
        let settled = gain.by_ref().nth(ease).unwrap();
        assert!((settled - 0.25).abs() < 1e-4, "{settled}");
        // With nothing playing: silence, not the end.
        let rest = gain.by_ref().take(RATE as usize * 2).last();
        assert_eq!(rest, Some(0.0));
        assert!(volumes.0.meters.heard[SoundCategory::Music.index()].load(Ordering::Relaxed) > 0);
        assert_eq!(volumes.0.meters.heard[SoundCategory::Voice.index()].load(Ordering::Relaxed), 0);
    }

    /// Issue #9522 (a crash right after the music volume was dragged in the pause menu): every
    /// volume row of the settings page moved across its whole range and back, a step at a time
    /// as a drag moves it, while music and every other category mix on another thread, as the
    /// audio thread does. Each value lands in [`SoundVolumes`], the mix stays finite and within
    /// [0, 1], and nothing panics on either side.
    #[test]
    fn volume_rows_swept_across_their_range_while_music_plays() {
        let mut app = App::new();
        let volumes = SoundVolumes::default();
        app.insert_resource(volumes.clone());
        register_settings(&mut app);
        let mut mixers = Vec::new();
        let mut gains = Vec::new();
        for c in SoundCategory::ALL {
            let (mixer, source) = rodio::mixer::mixer(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap());
            mixer.add(ones(RATE as usize * 4));
            mixers.push(mixer);
            gains.push(Gain::new(source, volumes.clone(), c));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let mixing = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut frames = 0u64;
                while !stop.load(Ordering::Relaxed) || frames < 4096 {
                    for g in &mut gains {
                        let s = g.next().expect("a category's mixer never ends");
                        assert!(s.is_finite() && (0.0..=1.0).contains(&s), "{s}");
                    }
                    frames += 1;
                }
                frames
            })
        };
        let keys = ["volume-master", "volume-music", "volume-footstep", "volume-voice", "volume-effects", "volume-radio"];
        for key in keys {
            let i = app.world().resource::<crate::settings::Settings>().index(key).unwrap_or_else(|| panic!("{key} is a row"));
            let up = (0..=20).map(|k| k as f32 * 0.05);
            let down = (0..=20).rev().map(|k| k as f32 * 0.05);
            for v in up.chain(down).chain([0.6, 1.0]) {
                let set = crate::settings::set_slider(app.world_mut(), i, v).unwrap_or_else(|| panic!("{key} takes {v}"));
                assert!((set - v).abs() < 1e-4, "{key}: {set} for {v}");
                let s = app.world().resource::<crate::settings::Settings>().list()[i];
                assert!(((s.slider.unwrap().get)(app.world()) - v).abs() < 1e-4, "{key} holds {v}");
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert!(mixing.join().expect("the mixing thread never panics") >= 4096);
        assert_eq!(volumes.get(SoundCategory::Music), 1.0);
        drop(mixers);
    }

    #[test]
    fn a_category_turned_down_is_heard_but_not_audible() {
        let volumes = SoundVolumes::default();
        volumes.set(SoundCategory::Radio, 0.0);
        let (radio, source) = rodio::mixer::mixer(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap());
        let mut gain = Gain::new(source, volumes.clone(), SoundCategory::Radio);
        radio.add(ones(RATE as usize));
        assert!(gain.by_ref().take(RATE as usize).all(|s| s == 0.0));
        let count = |c: &[AtomicU64; 5]| c[SoundCategory::Radio.index()].load(Ordering::Relaxed);
        assert!(count(&volumes.0.meters.heard) > 0);
        assert_eq!(count(&volumes.0.meters.audible), 0);
    }

    #[test]
    fn slow_motion_slows_effects_and_voices_not_music_radio_or_the_interface() {
        assert_eq!(slowed_sound(1.0), 1.0);
        assert!((slowed_sound(0.25) - 0.5).abs() < 1e-6, "the death camera: an octave down");
        assert!((slowed_sound(0.5) - 0.5f32.sqrt()).abs() < 1e-6, "VATS firing");
        assert_eq!(slowed_sound(0.05), SOUND_FLOOR, "VATS marking");
        assert_eq!(slowed_sound(0.0), SOUND_FLOOR);
        assert_eq!(slowed_sound(2.0), 1.0, "never faster");
        for c in [SoundCategory::Effects, SoundCategory::Footstep, SoundCategory::Voice] {
            assert_eq!(speed_factor(0.5, c, false), 0.5, "{c:?}");
            assert_eq!(speed_factor(0.5, c, true), 1.0, "{c:?}, interface");
        }
        for c in [SoundCategory::Music, SoundCategory::Radio] {
            assert_eq!(speed_factor(0.5, c, false), 1.0, "{c:?}");
        }
    }

    /// A stereo 48 kHz mix of known samples: loud ones of either sign, ones exactly at
    /// full scale (not over), quiet ones and silence.
    fn known_mix() -> Vec<f32> {
        let pattern = [0.5, -0.5, 1.0, -1.0, 1.25, -0.25, -2.5, 0.0, 0.0, 1.000_001, 0.0, 0.0, -0.999, 0.75];
        pattern.iter().copied().cycle().take(4096).collect()
    }

    /// The peak and the count over full scale of `samples`, worked out plainly.
    fn expected(samples: &[f32]) -> (f32, u64) {
        let peak = samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
        (peak, samples.iter().filter(|s| s.abs() > 1.0).count() as u64)
    }

    fn bus_of(samples: &[f32]) -> Mutex<MixBus> {
        let (mixer, source) = rodio::mixer::mixer(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap());
        mixer.add(SamplesBuffer::new(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap(), samples.to_vec()));
        Mutex::new(MixBus::new(source))
    }

    #[test]
    fn mix_measurements_count_before_and_after_limiting() {
        let samples = known_mix();
        let (peak, over) = expected(&samples);
        assert_eq!((peak, over), (2.5, 3 * (4096 / 14) as u64 + 2), "the pattern's own count (1.25, -2.5 and 1.000001 per round; the last part round holds two)");
        // Pulled in the device's blocks, in uneven blocks, and drained into nothing (the
        // watcher without a device), past the end of the sound into silence.
        let (mut outputs, mut meters) = (Vec::new(), Vec::new());
        for blocks in [vec![BLOCK; 10], vec![2, 6, 98, 1000, 40, 3974], vec![5120]] {
            let (bus, stats) = (bus_of(&samples), Stats::default());
            let mut out = Vec::new();
            for (i, &n) in blocks.iter().enumerate() {
                if i == blocks.len() - 1 && blocks.len() == 1 {
                    pull(&bus, &stats, n, |_| {});
                } else {
                    pull(&bus, &stats, n, |s| out.push(s));
                }
            }
            let m = stats.mix();
            // Before the limiter: the mix's own overloads, exactly.
            assert_eq!((m.pre_peak, m.pre_over), (peak, over), "{blocks:?}");
            // After it: none over full scale, nothing over its threshold.
            assert_eq!(m.post_over, 0, "{blocks:?}");
            assert!(m.post_peak <= LIMIT_THRESHOLD && m.post_peak > 0.5, "{blocks:?}: post peak {}", m.post_peak);
            assert!(m.limited > 0, "{blocks:?}");
            assert_eq!(stats.frames.load(Ordering::Relaxed), 5120 / CHANNELS as u64);
            meters.push(m);
            outputs.push(out);
        }
        assert!(meters.windows(2).all(|w| w[0] == w[1]), "the same measurements however it is pulled: {meters:?}");
        // The output is the limiter's of the mix (the sound, then silence), the first
        // look-ahead silent: the bus adds the limiter and nothing else.
        let mut limiter = Limiter::new();
        let direct: Vec<f32> = samples.chunks(2).chain(std::iter::repeat_n(&[0.0f32, 0.0][..], (5120 - samples.len()) / 2)).flat_map(|f| {
            let (l, r, _) = limiter.process(f[0], f[1]);
            [l, r]
        }).collect();
        assert_eq!(outputs[0], direct);
        assert!(outputs[0][..2 * LIMIT_LOOKAHEAD].iter().all(|&s| s == 0.0), "3 ms late");
        assert!(outputs[0][samples.len() + 2 * LIMIT_LOOKAHEAD..].iter().all(|&s| s == 0.0), "silence after the sound");
        assert_eq!(outputs[0], outputs[1], "the same however it is split");
    }

    #[test]
    fn reopening_preserves_the_mix_bus() {
        let samples = known_mix();
        let shared = Arc::new(bus_of(&samples));
        let stats = Arc::new(Stats::default());
        // One device's tap takes a block, then it goes and another taps the same bus.
        let first: Vec<f32> = Tap::new(shared.clone(), stats.clone(), false, None).take(BLOCK).collect();
        let second: Vec<f32> = Tap::new(shared.clone(), stats.clone(), false, None).take(BLOCK).collect();
        // As one tap pulling the same mix all along: the limiter's delay and gain went on
        // from one tap to the next (its history kept), nothing lost or played twice.
        let (one, one_stats) = (bus_of(&samples), Stats::default());
        let mut along = Vec::new();
        pull(&one, &one_stats, 2 * BLOCK, |s| along.push(s));
        assert_eq!(first, along[..BLOCK], "the first tap");
        assert_eq!(second, along[BLOCK..], "the second goes on where the first stopped");
        assert!(second.iter().any(|&s| s != 0.0) && first[2 * LIMIT_LOOKAHEAD..].iter().any(|&s| s != 0.0));
        // The measurements go on across the taps.
        let (peak, over) = expected(&samples[..2 * BLOCK]);
        let m = stats.mix();
        assert_eq!((m.pre_peak, m.pre_over, m.post_over), (peak, over, 0));
        assert_eq!(m, one_stats.mix());
        assert!(m.limited > 0);
        assert_eq!(stats.frames.load(Ordering::Relaxed), (2 * BLOCK / CHANNELS as usize) as u64);
    }

    /// The mute aid ([`MUTE_AID`]): the device gets silence, and the bus measures the mix and
    /// moves on as it does for a device that is heard, so a smoke run's sound lines (what
    /// played, the meters, the peaks) are those of the sound as heard.
    #[test]
    fn a_muted_tap_gives_the_device_silence_and_measures_the_mix_as_heard() {
        let samples = known_mix();
        let tap = |muted| {
            let stats = Arc::new(Stats::default());
            let out: Vec<f32> = Tap::new(Arc::new(bus_of(&samples)), stats.clone(), muted, None).take(2 * BLOCK).collect();
            (out, stats)
        };
        let (heard, heard_stats) = tap(false);
        let (muted, muted_stats) = tap(true);
        assert!(heard[2 * LIMIT_LOOKAHEAD..].iter().any(|&s| s != 0.0), "without the aid the mix reaches the device");
        assert!(muted.iter().all(|&s| s == 0.0), "with it the device gets silence");
        assert_eq!(muted_stats.mix(), heard_stats.mix(), "the measurements are the heard mix's");
        assert!(muted_stats.mix().pre_peak > 1.0 && muted_stats.mix().limited > 0);
        assert_eq!(muted_stats.frames.load(Ordering::Relaxed), heard_stats.frames.load(Ordering::Relaxed));
        // The report's `the device got` line: the samples handed and their peak, the heard
        // mix's without the aid, 0 with it.
        let handed = |s: &Stats| (s.handed.load(Ordering::Relaxed), f32::from_bits(s.handed_peak.load(Ordering::Relaxed)));
        let peak = heard.iter().fold(0.0f32, |p, s| p.max(s.abs()));
        assert_eq!(handed(&heard_stats), (2 * BLOCK as u64, peak));
        assert!(peak > 0.5 && peak <= LIMIT_THRESHOLD);
        assert_eq!(handed(&muted_stats), (2 * BLOCK as u64, 0.0));
        // Only `1` mutes: a scenario that is to be heard sets `0`.
        assert!(mutes(Some("1")) && mutes(Some(" 1 ")));
        assert!(!mutes(None) && !mutes(Some("0")) && !mutes(Some("")));
    }

    /// `frames` through a fresh limiter starting at frame number `start`: what comes out,
    /// moved back by the look-ahead (the frame out for each frame in), and the frames it
    /// turned down.
    fn limit(frames: &[[f32; 2]], start: u32) -> (Vec<[f32; 2]>, usize) {
        let mut limiter = Limiter::starting_at(start);
        let mut limited = 0;
        let mut out: Vec<[f32; 2]> = frames
            .iter()
            .chain(std::iter::repeat_n(&[0.0f32, 0.0], LIMIT_LOOKAHEAD))
            .map(|f| {
                let (l, r, down) = limiter.process(f[0], f[1]);
                limited += down as usize;
                [l, r]
            })
            .collect();
        assert!(out[..LIMIT_LOOKAHEAD].iter().all(|f| *f == [0.0, 0.0]), "the look-ahead's silence first");
        out.drain(..LIMIT_LOOKAHEAD);
        (out, limited)
    }

    /// The limiter as its definition says, worked out plainly: each frame's ceiling the
    /// minimum over its whole window, frames before the first as silence.
    fn limit_plainly(frames: &[[f32; 2]]) -> Vec<[f32; 2]> {
        let la = LIMIT_LOOKAHEAD as isize;
        let a = |m: isize| match frames.get(m as usize).filter(|_| m >= 0) {
            Some(f) if f[0].abs().max(f[1].abs()) > LIMIT_THRESHOLD => LIMIT_THRESHOLD / f[0].abs().max(f[1].abs()),
            _ => 1.0,
        };
        let mut gain = 1.0f32;
        let mut out = Vec::new();
        for j in 0..(frames.len() as isize + la) {
            let n = j - la;
            let ceiling = (0..=la).map(|k| a(n + k) + k as f32 / la as f32).fold(1.0f32, f32::min);
            gain = ceiling.min(gain + Limiter::release_step());
            if n >= 0 {
                let f = frames[n as usize];
                out.push(if gain < 1.0 { [f[0] * gain, f[1] * gain] } else { f });
            }
        }
        out
    }

    #[test]
    fn the_limiter_has_unity_gain_below_threshold() {
        // Signed samples up to the threshold, both ways and exactly at it, and silence.
        let mut rng = 0x2217u32;
        let mut next = || {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (rng >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        let mut frames: Vec<[f32; 2]> = (0..20_000).map(|_| [next() * LIMIT_THRESHOLD, next() * LIMIT_THRESHOLD]).collect();
        frames[100] = [LIMIT_THRESHOLD, -LIMIT_THRESHOLD];
        frames[101] = [-LIMIT_THRESHOLD, LIMIT_THRESHOLD];
        for f in &mut frames[5000..6000] {
            *f = [0.0, 0.0];
        }
        assert!(frames.iter().flatten().all(|s| s.abs() <= LIMIT_THRESHOLD));
        let (out, limited) = limit(&frames, 0);
        // Exactly as it went in, after the look-ahead's delay.
        assert_eq!(limited, 0);
        assert!(out == frames, "unity gain below the threshold");
    }

    #[test]
    fn the_limiter_catches_a_single_frame_peak() {
        let la = LIMIT_LOOKAHEAD;
        let step = Limiter::release_step();
        let quiet = [0.5f32, -0.25];
        let ratio = |f: [f32; 2]| f[1] / f[0];
        // One frame far over full scale in quiet sound.
        let mut frames = vec![quiet; 5000];
        let at = 1000;
        frames[at] = [2.0, -1.0];
        let a = LIMIT_THRESHOLD / 2.0;
        // The farthest frame before the peak whose ceiling (a + k / L) is below unity.
        let reach = (0..=la).rev().find(|&k| a + k as f32 / (la as f32) < 1.0).unwrap();
        assert!(reach > la / 2 && reach < la);
        let (out, limited) = limit(&frames, 0);
        assert!(out.iter().flatten().all(|s| s.abs() <= LIMIT_THRESHOLD), "nothing out over the threshold");
        assert!((out[at][0] - LIMIT_THRESHOLD).abs() < 1e-6 && (ratio(out[at]) + 0.5).abs() < 1e-6, "the peak at the threshold: {:?}", out[at]);
        assert!(out.iter().all(|f| (ratio(*f) + 0.5).abs() < 1e-5), "one gain for both channels: the stereo kept");
        // Turned down in a straight line within the look-ahead before it, not before.
        assert_eq!(out[at - reach - 1], quiet);
        assert!(out[at - reach][0] < quiet[0]);
        // The gain each frame played at: its output over its own input (the peak's too).
        let gain = |n: usize| out[n][0] / frames[n][0];
        assert!((gain(at - la / 2) - (a + 0.5)).abs() < 1e-5, "{}", gain(at - la / 2));
        assert!((at - reach + 1..=at).all(|n| gain(n) < gain(n - 1)), "falling to the peak");
        // Back up no faster than the release, all the way to unity, then as it was.
        let back = (at + 1..out.len()).find(|&n| out[n] == quiet).expect("back to unity");
        assert!((at + 1..back).all(|n| gain(n) >= gain(n - 1) && gain(n) - gain(n - 1) <= step * 1.01));
        assert!((back - at) as f32 >= (1.0 - a) / step - 1.0, "{} frames to come back", back - at);
        assert!(out[back..] == frames[back..]);
        assert_eq!(limited, back - (at - reach));
        // A sustained overload: held at the threshold all through, stereo kept, then
        // released to unity.
        let mut frames = vec![quiet; 8000];
        for f in &mut frames[1000..3000] {
            *f = [1.5, -0.75];
        }
        let (out, _) = limit(&frames, 0);
        assert!(out.iter().flatten().all(|s| s.abs() <= LIMIT_THRESHOLD));
        assert!(out[1000..3000].iter().all(|f| (f[0] - LIMIT_THRESHOLD).abs() < 1e-5 && (ratio(*f) + 0.5).abs() < 1e-5));
        let released = 3000 + ((1.0 - LIMIT_THRESHOLD / 1.5) / step).ceil() as usize + 2;
        assert!(out[released..] == frames[released..], "released to unity by frame {released}");
        // Peaks close together, of every size (some of whose products round one f32 step
        // over the threshold before the hold): the queue's minimum is the plain one, and
        // the frame numbers wrapping round (a day of 48 kHz frames) change nothing.
        let mut frames = vec![quiet; 6000];
        for (k, n) in (300..5500).step_by(37).enumerate() {
            let size = 0.9 + (k % 9) as f32 * 0.4;
            frames[n] = [size, -size * 0.5];
            frames[n + 3] = [-size * 0.7, size];
        }
        let (out, _) = limit(&frames, 0);
        let plain = limit_plainly(&frames);
        assert_eq!(out.len(), plain.len());
        for (n, (o, p)) in out.iter().zip(&plain).enumerate() {
            // The plain one is not held to the threshold: a step apart at most.
            assert!((o[0] - p[0]).abs() < 1e-6 && (o[1] - p[1]).abs() < 1e-6, "frame {n}: {o:?} against {p:?}");
        }
        assert!(out.iter().flatten().all(|s| s.abs() <= LIMIT_THRESHOLD));
        assert!(limit(&frames, u32::MAX - 2000).0 == out, "across the wrap of the frame numbers");
        // A frame that is not a number is silence, not a gain of nothing for ever.
        let mut frames = vec![quiet; 1000];
        frames[10] = [f32::NAN, 0.5];
        frames[11] = [f32::INFINITY, 0.5];
        let (out, _) = limit(&frames, 0);
        assert_eq!((out[10], out[11]), ([0.0, 0.0], [0.0, 0.0]));
        assert_eq!(out[12..], frames[12..]);
    }

    /// A stereo 48 kHz source of `frames` frames, left 0.5 and right -0.25 throughout.
    fn steady(frames: usize) -> SamplesBuffer {
        SamplesBuffer::new(NonZero::new(CHANNELS).unwrap(), NonZero::new(RATE).unwrap(), [0.5f32, -0.25].repeat(frames))
    }

    /// The frames a declicked source plays from its stop to its end (`None`), left and
    /// right; the stop asked for again on each of the first `again` frames.
    fn fade_of<S: Source>(d: &mut DeclickSource<S>, control: &StopControl, again: usize) -> Vec<(f32, f32)> {
        control.stop();
        let mut frames = Vec::new();
        while let Some(l) = d.next() {
            let r = d.next().expect("whole frames");
            frames.push((l, r));
            if frames.len() < again {
                control.stop();
            }
            assert!(frames.len() < 10 * RATE as usize, "the fade never ends");
        }
        frames
    }

    #[test]
    fn a_stopped_source_fades_then_ends() {
        let fade_frames = (DECLICK_FADE.as_secs_f64() * RATE as f64).round() as usize;
        for (speed, frames_expected) in [(1.0, fade_frames), (0.5, fade_frames / 2), (2.0, fade_frames * 2)] {
            let control = StopControl::new(speed);
            let mut d = DeclickSource::new(steady(RATE as usize), &control);
            // As it is until the stop.
            let before: Vec<f32> = d.by_ref().take(200).collect();
            assert_eq!(before, [0.5, -0.25].repeat(100));
            let frames = fade_of(&mut d, &control, 0);
            // About 5 ms as heard: the source's frames scaled by its speed (slowed, each
            // lasts longer), then one frame of silence.
            assert!(frames.len().abs_diff(frames_expected + 1) <= 1, "speed {speed}: {} frames", frames.len());
            assert_eq!(*frames.last().unwrap(), (0.0, 0.0), "a final frame of silence");
            // Falling all the way, one gain for both channels of each frame.
            let gains: Vec<f32> = frames.iter().map(|&(l, r)| {
                assert!((r - l * -0.5).abs() < 1e-6, "the channels share the frame's gain: {l} {r}");
                l / 0.5
            }).collect();
            assert!(gains[0] < 1.0 && gains.windows(2).all(|w| w[1] < w[0]), "speed {speed}: {gains:?}");
            // Ended for good.
            assert_eq!((d.next(), d.next()), (None, None));
            control.stop();
            assert_eq!(d.next(), None);
        }
        // A source that ends on its own while it is not stopped ends as it is.
        let control = StopControl::new(1.0);
        assert_eq!(DeclickSource::new(steady(3), &control).collect::<Vec<_>>(), [0.5, -0.25].repeat(3));
        // A mono source: one sample a frame.
        let control = StopControl::new(1.0);
        let mono = SamplesBuffer::new(NonZero::new(1).unwrap(), NonZero::new(RATE).unwrap(), vec![1.0; RATE as usize]);
        let mut d = DeclickSource::new(mono, &control);
        control.stop();
        let fade: Vec<f32> = d.by_ref().collect();
        assert!(fade.len().abs_diff(fade_frames + 1) <= 1 && *fade.last().unwrap() == 0.0, "{}", fade.len());
    }

    #[test]
    fn a_repeated_source_stays_stopped_after_its_fade() {
        // A short sound going round (as a loop plays, `play_queued`): the declick is
        // round the repeat, so the repeat cannot start it again after the fade.
        let control = StopControl::new(1.0);
        let mut d = DeclickSource::new(steady(30).repeat_infinite(), &control);
        assert_eq!(d.by_ref().take(2 * 75).count(), 150, "round more than twice");
        let once = fade_of(&mut d, &control, 0);
        assert_eq!(*once.last().unwrap(), (0.0, 0.0));
        for _ in 0..1000 {
            assert_eq!(d.next(), None, "ended for good");
        }
        // Asking again and again while it fades does not draw the fade out.
        let control = StopControl::new(1.0);
        let mut d = DeclickSource::new(steady(30).repeat_infinite(), &control);
        d.by_ref().take(20).count();
        let again = fade_of(&mut d, &control, usize::MAX);
        assert_eq!(again.len(), once.len());
        assert_eq!(d.next(), None);
    }

    #[test]
    fn the_fade_lasts_its_time_at_any_playback_speed() {
        // Speeds far outside the old [0.05, 20] guess (a script's SetGlobalTimeMultiplier
        // 0.01, a fast one): the fade is timed by the rate the player plays the source at,
        // so it lasts about 5 ms of output, give or take a frame of the source.
        for speed in [0.01f32, 0.02, 40.0, 100.0] {
            let control = StopControl::new(speed);
            let mut d = DeclickSource::new(steady(RATE as usize), &control);
            d.by_ref().take(20).count();
            let frames = fade_of(&mut d, &control, 0);
            assert_eq!(*frames.last().unwrap(), (0.0, 0.0), "speed {speed}: a final frame of silence");
            let played = played_rate(RATE, speed) as f64;
            let heard = frames.len() as f64 / played;
            let slack = (1.0 / played).max(DECLICK_FADE.as_secs_f64() * 0.02);
            assert!((heard - DECLICK_FADE.as_secs_f64()).abs() <= slack, "speed {speed}: {} frames, {:.3} ms of output", frames.len(), heard * 1000.0);
        }
        // The rate the player's speed stage reports: whole hertz, never below 1.
        assert_eq!(played_rate(RATE, 0.01), 480.0);
        assert_eq!(played_rate(RATE, 40.0), 1_920_000.0);
        for odd in [0.0, -1.0, f32::NAN] {
            assert_eq!(played_rate(RATE, odd), 1.0, "{odd}");
        }
        // A speed that is not a number still ends at once, not never.
        let control = StopControl::new(f32::NAN);
        let mut d = DeclickSource::new(steady(100), &control);
        assert!(fade_of(&mut d, &control, 0).len() <= 2);
    }

    #[test]
    fn stop_lines_name_every_reason() {
        let mut stops = SoundStops::default();
        assert_eq!(
            stops.hard_line(),
            "sfx hard stops: 0 steals, 0 loop stops, 0 script stops, 0 ambient stops, 0 radio stops, 0 voice stops, 0 holotape stops, 0 film stops"
        );
        stops.declicked = [1, 2, 3, 4, 5, 6, 7, 8];
        stops.completed = 20;
        assert_eq!(
            stops.declick_line(),
            "sfx declicks: 1 steals, 2 loop stops, 3 script stops, 4 ambient stops, 5 radio stops, 6 voice stops; 20 completed, 16 pending; 7 holotape stops, 8 film stops"
        );
    }

    #[test]
    fn volumes_stay_within_a_full_amount() {
        let v = SoundVolumes::default();
        v.set(SoundCategory::Radio, 1.5);
        v.set_master(-1.0);
        assert_eq!((v.get(SoundCategory::Radio), v.master(), v.gain(SoundCategory::Radio)), (1.0, 0.0, 0.0));
    }

    #[test]
    fn guarded_source_chunks_samples_sanitizes_non_finite_and_stops_on_panic() {
        struct SpanSource {
            samples: Vec<f32>,
            pos: usize,
            panic_at: Option<usize>,
        }
        impl Iterator for SpanSource {
            type Item = rodio::Sample;
            fn next(&mut self) -> Option<Self::Item> {
                if self.panic_at == Some(self.pos) {
                    panic!("synthetic decoder panic");
                }
                let v = *self.samples.get(self.pos)?;
                self.pos += 1;
                Some(v)
            }
        }
        impl Source for SpanSource {
            fn current_span_len(&self) -> Option<usize> {
                Some(self.samples.len().saturating_sub(self.pos))
            }
            fn channels(&self) -> rodio::ChannelCount {
                std::num::NonZero::new(1).unwrap()
            }
            fn sample_rate(&self) -> rodio::SampleRate {
                std::num::NonZero::new(48_000).unwrap()
            }
            fn total_duration(&self) -> Option<Duration> {
                None
            }
        }

        let mut samples = vec![0.5f32; GUARD_CHUNK + 10];
        samples[3] = f32::NAN;
        samples[GUARD_CHUNK + 1] = f32::INFINITY;
        let mut g = GuardedSource::new(SpanSource { samples, pos: 0, panic_at: None });
        assert_eq!(g.current_span_len(), Some(GUARD_CHUNK + 10));
        assert_eq!(g.next(), Some(0.5));
        assert_eq!(g.current_span_len(), Some(GUARD_CHUNK + 9));
        let rest: Vec<f32> = g.collect();
        assert_eq!(rest.len(), GUARD_CHUNK + 9);
        assert_eq!(rest[2], 0.0, "NaN sanitized to 0.0");
        assert_eq!(rest[GUARD_CHUNK], 0.0, "INFINITY sanitized to 0.0");

        let mut panicking = GuardedSource::new(SpanSource { samples: vec![0.25; 10], pos: 0, panic_at: Some(0) });
        assert_eq!(panicking.next(), None);
        assert_eq!(panicking.current_span_len(), Some(0));
        assert_eq!(panicking.next(), None);
    }

    #[test]
    fn guarded_source_preserves_span_boundary_and_format_until_buffer_drains() {
        // Multi-span decoder whose channels and sample_rate change immediately once the
        // last sample of span 0 is pulled from `inner`.
        struct MultiSpanSource {
            spans: Vec<(u16, u32, Vec<f32>)>,
            span_idx: usize,
            sample_idx: usize,
        }
        impl MultiSpanSource {
            fn current(&self) -> &(u16, u32, Vec<f32>) {
                &self.spans[self.span_idx.min(self.spans.len() - 1)]
            }
        }
        impl Iterator for MultiSpanSource {
            type Item = rodio::Sample;
            fn next(&mut self) -> Option<Self::Item> {
                while self.span_idx < self.spans.len() {
                    let samples = &self.spans[self.span_idx].2;
                    if self.sample_idx < samples.len() {
                        let v = samples[self.sample_idx];
                        self.sample_idx += 1;
                        if self.sample_idx == samples.len() && self.span_idx + 1 < self.spans.len() {
                            self.span_idx += 1;
                            self.sample_idx = 0;
                        }
                        return Some(v);
                    }
                    self.span_idx += 1;
                    self.sample_idx = 0;
                }
                None
            }
        }
        impl Source for MultiSpanSource {
            fn current_span_len(&self) -> Option<usize> {
                if self.span_idx >= self.spans.len() {
                    Some(0)
                } else {
                    Some(self.spans[self.span_idx].2.len().saturating_sub(self.sample_idx))
                }
            }
            fn channels(&self) -> rodio::ChannelCount {
                std::num::NonZero::new(self.current().0).unwrap()
            }
            fn sample_rate(&self) -> rodio::SampleRate {
                std::num::NonZero::new(self.current().1).unwrap()
            }
            fn total_duration(&self) -> Option<Duration> {
                None
            }
        }

        // Case 1: short span (< GUARD_CHUNK) followed by a different-format span.
        let mut g = GuardedSource::new(MultiSpanSource {
            spans: vec![
                (1, 22_050, vec![0.1, 0.2, 0.3, 0.4, 0.5]),
                (2, 48_000, vec![0.6, 0.7, 0.8, 0.9]),
            ],
            span_idx: 0,
            sample_idx: 0,
        });
        assert_eq!((g.current_span_len(), g.channels().get(), g.sample_rate().get()), (Some(5), 1, 22_050));
        for rem_after in (1..=4).rev() {
            assert!(g.next().is_some());
            assert_eq!(
                (g.current_span_len(), g.channels().get(), g.sample_rate().get()),
                (Some(rem_after), 1, 22_050),
                "span 0 must keep its own remaining length and format while buffered"
            );
        }
        // Draining the last sample of span 0 exposes span 1's length and format.
        assert_eq!(g.next(), Some(0.5));
        assert_eq!((g.current_span_len(), g.channels().get(), g.sample_rate().get()), (Some(4), 2, 48_000));
        for rem_after in (0..=3).rev() {
            assert!(g.next().is_some());
            assert_eq!((g.current_span_len(), g.channels().get(), g.sample_rate().get()), (Some(rem_after), 2, 48_000));
        }
        assert_eq!(g.next(), None);

        // Case 2: span longer than GUARD_CHUNK (256 + 5) transitioning to a second span.
        let span0_len = GUARD_CHUNK + 5;
        let mut g2 = GuardedSource::new(MultiSpanSource {
            spans: vec![
                (1, 22_050, vec![0.25; span0_len]),
                (2, 44_100, vec![0.75; 7]),
            ],
            span_idx: 0,
            sample_idx: 0,
        });
        for i in 0..span0_len {
            assert_eq!(g2.next(), Some(0.25));
            let rem = span0_len - 1 - i;
            if rem > 0 {
                assert_eq!((g2.current_span_len(), g2.channels().get(), g2.sample_rate().get()), (Some(rem), 1, 22_050));
            } else {
                assert_eq!((g2.current_span_len(), g2.channels().get(), g2.sample_rate().get()), (Some(7), 2, 44_100));
            }
        }
        let rest: Vec<f32> = g2.collect();
        assert_eq!(rest, vec![0.75; 7]);
    }
}
