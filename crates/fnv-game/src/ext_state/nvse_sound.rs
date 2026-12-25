//! What `nvse_sound` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use fnv_sim::FormId;
use std::collections::HashMap;

/// A sound recorded for script queries.
#[derive(Debug, Clone, PartialEq)]
pub struct Played {
    pub id: u32,
    pub sound: FormId,
    /// The source reference, if placed at one.
    pub source: Option<FormId>,
    /// The frame it was asked for in.
    pub frame: u64,
    /// When it ends on [`SoundState::clock`]; `None` while the engine has not said, or for a
    /// looping sound.
    pub until: Option<f64>,
    pub looping: bool,
    /// A named animation key tracked for IsSoundPlaying.
    pub anim_key: bool,
    /// The frame StopSound stopped it in.
    pub stopped: Option<u64>,
}

/// This file's session state (not saved).
#[derive(Debug, Default)]
pub struct SoundState {
    pub next_id: u32,
    pub played: Vec<Played>,
    /// Seconds of play since the session began, for the sounds' ends.
    pub clock: f64,
    /// Sounds StopSound stopped, for the engine to take: the SOUN and the id of the last
    /// sound asked for before the stop ([`SoundState::ask`]'s ids rise), so the engine
    /// stops the playings asked for before it, also those of the same frame, and still
    /// plays one asked for after it. So `PlaySound X; StopSound X` in one frame plays
    /// nothing [engineering choice; hypothesis: what the original does with that order in
    /// one frame is not known, docs/spec-notes/audio.md §11.5, observer check 82].
    pub stops: Vec<(FormId, u32)>,
    /// Session `SetSoundFlag` bitmask overrides (and `TempCloneForm` snapshots), by `SOUN`.
    pub flags: HashMap<FormId, u32>,
}

impl SoundState {
    /// Note a sound asked for in `frame`; its id for the engine.
    pub fn ask(&mut self, sound: FormId, source: Option<FormId>, frame: u64) -> u32 {
        self.next_id = self.next_id.wrapping_add(1);
        self.played.push(Played { id: self.next_id, sound, source, frame, until: None, looping: false, anim_key: false, stopped: None });
        self.next_id
    }

    /// A sound the game played itself at `source` in `frame`, for `seconds`: IsSoundPlaying
    /// with that reference (or none) reads it as it reads a script's [observed: in-game
    /// probe 2026-11-14 (#2541), `IsSoundPlaying FSTConcSolidWalkR <actor>` and
    /// `FSTArmorPowerR` read 1 on walking actors' footfalls; the earlier hypothesis that
    /// the game's own sounds are not counted is wrong for footsteps].
    pub fn engine_played(&mut self, sound: FormId, source: FormId, frame: u64, seconds: f64) {
        self.record_engine_sound(sound, source, frame, seconds, false);
    }

    /// A resolved Sound: key on an actor or player clip [design, #5656].
    pub fn engine_played_anim_key(&mut self, sound: FormId, source: FormId, frame: u64, seconds: f64) {
        self.record_engine_sound(sound, source, frame, seconds, true);
    }

    pub fn record_engine_sound(&mut self, sound: FormId, source: FormId, frame: u64, seconds: f64, anim_key: bool) {
        self.next_id = self.next_id.wrapping_add(1);
        let until = Some(self.clock + seconds);
        self.played.push(Played { id: self.next_id, sound, source: Some(source), frame, until, looping: false, anim_key, stopped: None });
    }

    /// The engine's word on sound `id`: it lasts `seconds`, or (`None`) it loops.
    pub fn heard(&mut self, id: u32, seconds: Option<f32>) {
        let clock = self.clock;
        if let Some(p) = self.played.iter_mut().find(|p| p.id == id) {
            match seconds {
                Some(s) => p.until = Some(clock + f64::from(s)),
                None => p.looping = true,
            }
        }
    }

    /// StopSound of `sound` in `frame`: every playing of it not stopped yet is stopped, and
    /// the engine is told when there was a stoppable playing. Named animation keys clear
    /// their query entries only. A playing asked for earlier in the same frame is
    /// stopped too, before it is heard
    /// [engineering choice; the original's behaviour is not known, audio.md §11.5].
    pub fn stop(&mut self, sound: FormId, frame: u64) {
        self.stop_matching(sound, frame, true);
    }

    /// Stop the playings eligible for StopSoundLooping and the path sound commands.
    pub fn stop_stoppable(&mut self, sound: FormId, frame: u64) {
        self.stop_matching(sound, frame, false);
    }

    pub fn stop_matching(&mut self, sound: FormId, frame: u64, include_anim_keys: bool) {
        let mut any = false;
        for p in self.played.iter_mut().filter(|p| p.sound == sound && p.stopped.is_none() && (include_anim_keys || !p.anim_key)) {
            p.stopped = Some(frame);
            any |= !p.anim_key;
        }
        if any {
            self.stops.push((sound, self.next_id));
        }
    }

    /// One frame of `dt` seconds ends; sounds over or stopped before `frame` are dropped.
    pub fn tick(&mut self, dt: f64, frame: u64) {
        self.clock += dt;
        let clock = self.clock;
        self.played.retain(|p| p.stopped.is_none_or(|f| f >= frame) && p.until.is_none_or(|u| clock < u));
    }

    /// Whether `p` counts as playing in `frame`: from the second frame after it was asked
    /// for, until its end, and in the frame StopSound stopped it [observed: sound1 on both
    /// machines, sound2a–d (twice) and sky-sound, IsSoundPlaying 0 in PlaySound's frame and
    /// the next and 1 from the one after; 1 in StopSound's frame, 0 from the next].
    pub fn playing(&self, p: &Played, frame: u64) -> bool {
        p.frame + 1 < frame && p.stopped.is_none_or(|f| f == frame) && p.until.is_none_or(|u| self.clock < u)
    }

    /// Whether any playing of `sound` counts as playing in `frame` ([`SoundState::playing`]).
    pub fn is_playing(&self, sound: FormId, frame: u64) -> bool {
        self.played.iter().any(|p| p.sound == sound && self.playing(p, frame))
    }

    /// Whether StopSoundLooping sees a currently playing sound.
    pub fn is_stoppable_playing(&self, sound: FormId, frame: u64) -> bool {
        self.played.iter().any(|p| p.sound == sound && !p.anim_key && self.playing(p, frame))
    }
}
