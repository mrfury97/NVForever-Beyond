//! The extenders' sound functions over the sounds scripts play (`PlaySound`,
//! `PlaySound3D`; `fnv_game::sound`): IsSoundPlaying, StopSound, StopSoundAlt,
//! GetSoundPlayers, IsSoundPlayingFromPath [documented: their pages; observed: sound1, the
//! peer's captures of 2026-10-27].
//!
//! The rules keep each sound a script asked for ([`Played`]) until it ends; the engine plays
//! it and says how long it lasts or that it loops (`nvf_play::world_sounds`), and stops
//! what StopSound names. Headless, nothing says a sound ended: it counts as playing until
//! stopped [design].

use fnv_game::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;
use serde_json::Value as Json;
// Its state is defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_sound::{Played, SoundState};

/// Number of addressable `SOUN` `SNDD`/`SNDX` flag bits (`0..=31`); documented wiki IDs
/// cover `0..=13`, original FNV + JIP LN 57.30 also accepts bits `14` and `15` [documented:
/// GECK wiki GetSoundFlag, SetSoundFlag; xEdit wbDefinitionsFNV.pas SOUN; observed:
/// `w6d2_08_sound_flag_oob_and_clone`], and upper bits `16..=31` follow the 32-bit `u32`
/// flag field [design].
pub const SOUND_FLAG_COUNT: u8 = 32;

/// What this module adds to `Game`.
pub trait NvseSoundGame {
    fn sound_flags_override(&self, sound: FormId) -> Option<u32>;
    fn sound_flags(&self, sound: FormId) -> Option<u32>;
    fn sound_flag(&self, sound: FormId, flag_id: u8) -> bool;
    fn set_sound_flag(&mut self, sound: FormId, flag_id: u8, on: bool) -> bool;
}

impl NvseSoundGame for Game<'_> {
    /// The session `SetSoundFlag` bitmask override directly stored for `sound` (including
    /// any override snapshotted at `TempCloneForm` creation time).
    fn sound_flags_override(&self, sound: FormId) -> Option<u32> {
        self.gaps.sounds.flags.get(&sound).copied()
    }

    /// Effective `SNDD`/`SNDX` flag bitmask for `sound` (`SOUN` or `TempCloneForm` `SOUN`):
    /// direct session override first, else authored `SNDD`/`SNDX` flags on `unclone(sound)`.
    fn sound_flags(&self, sound: FormId) -> Option<u32> {
        let orig = self.unclone(sound);
        if self.data.sig(orig) != Some(*b"SOUN") {
            return None;
        }
        if let Some(&bits) = self.gaps.sounds.flags.get(&sound) {
            return Some(bits);
        }
        let raw = self
            .data
            .record_field(orig, "SNDD", "flags")
            .or_else(|| self.data.record_field(orig, "SNDX", "flags"))
            .and_then(Json::as_u64)
            .unwrap_or(0);
        Some(raw as u32)
    }

    /// Effective value of `SOUN` flag bit `flag_id` (`0..=31`) (`GetSoundFlag`).
    fn sound_flag(&self, sound: FormId, flag_id: u8) -> bool {
        flag_id < SOUND_FLAG_COUNT && self.sound_flags(sound).is_some_and(|bits| (bits & (1u32 << flag_id)) != 0)
    }

    /// Override `SOUN` flag bit `flag_id` (`0..=31`) on `sound` for the session
    /// (`SetSoundFlag`). Returns `true` when `sound` resolves to a `SOUN` and
    /// `flag_id < 32`; returns `false` without mutating state otherwise.
    fn set_sound_flag(&mut self, sound: FormId, flag_id: u8, on: bool) -> bool {
        if flag_id >= SOUND_FLAG_COUNT {
            return false;
        }
        let Some(now) = self.sound_flags(sound) else { return false };
        let next = if on { now | (1u32 << flag_id) } else { now & !(1u32 << flag_id) };
        self.gaps.sounds.flags.insert(sound, next);
        true
    }
}

/// The `Game` methods of this module that only this crate uses.
pub(crate) trait NvseSoundOwn {
    fn snapshot_sound_flags(&mut self, source: FormId, clone: FormId);
}

impl NvseSoundOwn for Game<'_> {
    /// Snapshot any active session `SetSoundFlag` override from `source` onto `clone` at
    /// `TempCloneForm` creation time. Pre-clone edits carry onto `clone`, while post-clone
    /// edits on `source` stay isolated from already-created clones.
    fn snapshot_sound_flags(&mut self, source: FormId, clone: FormId) {
        if let Some(&bits) = self.gaps.sounds.flags.get(&source) {
            self.gaps.sounds.flags.insert(clone, bits);
        }
    }
}

fn flag_id(args: &[XVal], k: usize) -> Option<u8> {
    match args.get(k)? {
        XVal::Num(x) if x.is_finite() && x.fract() == 0.0 && (0.0..f64::from(SOUND_FLAG_COUNT)).contains(x) => Some(*x as u8),
        _ => None,
    }
}

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(r) if *r != 0 => Some(FormId(*r)),
        _ => None,
    }
}

fn text(args: &[XVal], k: usize) -> Option<String> {
    match args.get(k)? {
        XVal::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn yes(b: bool) -> XVal {
    XVal::Num(if b { 1.0 } else { 0.0 })
}

/// The functions of this file; `None` for any other name.
pub(crate) fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let zero = XVal::Num(0.0);
    let frame = g.frame;
    let v = match name {
        // `sound [source]`: whether a recorded sound is playing (`SoundState::playing`); with a source, only one
        // played at that reference [observed: sound1, PlaySound3D on the player read 1
        // with the player, 0 with Doc Mitchell's base, 1 with no source; a looping SOUN
        // (EMTMedicalBeep01) still 1 after 120 frames, a one-shot (UIVATSLoop) 1 for one
        // frame; hypothesis: sounds the game plays itself are not counted].
        "issoundplaying" => {
            let Some(s) = form(args, 0) else { return Some(Ok(zero)) };
            let src = form(args, 1);
            let st = &g.gaps.sounds;
            yes(st.played.iter().any(|p| p.sound == s && src.is_none_or(|r| p.source == Some(r)) && st.playing(p, frame)))
        }
        // `sound`: every playing of the sound stops; IsSoundPlaying still reads 1 in this
        // frame [observed: sound1, 1 in StopSound's frame, 0 from the next].
        "stopsound" => {
            if let Some(s) = form(args, 0) {
                g.gaps.sounds.stop(s, frame);
            }
            zero
        }
        // JohnnyGuitar's `sound ref`: returns 0 and leaves the sound playing [observed:
        // sound1, a PlaySound3D on the player still playing 6 frames on; hypothesis: it
        // stops only sounds the game attached to the reference itself; observed: gaps4,
        // returns 0]. nvse_gaps also had an arm for it, which never ran (#7895).
        "stopsoundalt" => zero,
        // JIP's `sound flagID [newValue]` (`0..=31`, SNDD/SNDX flags; `0..=13` documented,
        // `14`/`15` observed in `w6d2_08_sound_flag_oob_and_clone`, `16..=31` [design])
        // [documented: GECK wiki GetSoundFlag, SetSoundFlag; observed: gaps4, SetSoundFlag
        // returns 0].
        "getsoundflag" => {
            let (Some(s), Some(bit)) = (form(args, 0), flag_id(args, 1)) else { return Some(Ok(zero)) };
            yes(g.sound_flag(s, bit))
        }
        "setsoundflag" => {
            if let (Some(s), Some(bit)) = (form(args, 0), flag_id(args, 1)) {
                let on = args.get(2).is_some_and(XVal::truthy);
                g.set_sound_flag(s, bit, on);
            }
            zero
        }
        // `sound`: the references a placed (3D) playing of the sound is at; none is no
        // array [observed: sound1, ar_Size -1 for a PlaySound sound, 1 for PlaySound3D on
        // the player].
        "getsoundplayers" => {
            let Some(s) = form(args, 0) else { return Some(Ok(zero)) };
            let st = &g.gaps.sounds;
            let mut at: Vec<u32> = st.played.iter().filter(|p| p.sound == s && !p.anim_key && st.playing(p, frame)).filter_map(|p| p.source.map(|r| r.0)).collect();
            at.dedup();
            if at.is_empty() {
                zero
            } else {
                let entries = at.into_iter().enumerate().map(|(i, r)| (XKey::Num(i as f64), XVal::Ref(r))).collect();
                XVal::Array(g.ext.new_array(ArrayKind::List, entries))
            }
        }
        // `path [source]`: 0 for every path form tried while the sound played [observed:
        // sound1, "fx\..", "Data\Sound\fx\..", with and without the player; hypothesis:
        // a path form not yet found reads 1].
        "issoundplayingfrompath" => {
            let _ = (text(args, 0), subject);
            zero
        }
        _ => return None,
    };
    Some(Ok(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_plays_from_the_second_frame_until_it_ends_or_stops() {
        let mut st = SoundState::default();
        let id = st.ask(FormId(7), None, 10);
        let p = st.played[0].clone();
        assert!(!st.playing(&p, 10));
        assert!(!st.playing(&p, 11));
        assert!(st.playing(&p, 12));
        st.heard(id, Some(0.05));
        st.tick(0.02, 11);
        assert!(st.playing(&st.played[0].clone(), 12));
        st.tick(0.04, 12);
        assert!(st.played.is_empty());
        // Stopped: still playing in the stop's frame, gone after.
        st.ask(FormId(7), None, 20);
        st.played[0].stopped = Some(23);
        assert!(st.playing(&st.played[0].clone(), 23));
        st.tick(0.02, 24);
        assert!(st.played.is_empty());
    }

    #[test]
    fn a_stop_names_the_last_sound_asked_for_before_it() {
        let mut st = SoundState::default();
        // PlaySound, then StopSound in the same frame: the stop covers that play.
        let first = st.ask(FormId(7), None, 10);
        st.stop(FormId(7), 10);
        assert_eq!(st.stops, vec![(FormId(7), first)]);
        // StopSound, then PlaySound: the new one is asked for after it, a higher id.
        let second = st.ask(FormId(7), None, 10);
        assert!(second > first);
        // A stop with nothing of the sound playing tells the engine nothing.
        st.stops.clear();
        st.stop(FormId(8), 10);
        assert!(st.stops.is_empty());
    }
}
