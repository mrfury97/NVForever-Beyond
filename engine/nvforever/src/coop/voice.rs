//! Proximity voice on the co-op session (`nvf_coop::voice`, docs/design/coop-voice.md,
//! "Lane"): the audio half's encoded frames out (`nvf_play::coop_voice::VoiceOut`), the
//! other players' frames in (`VoiceIn`). This is the bridge between the two crates.
//!
//! - [`pump`], each frame: every [`VoiceOut`] the audio half wrote goes out on the voice
//!   lane (a guest's to the host, the host's to every guest); every frame the session took
//!   from another player ([`Coop::voice_heard`]) becomes a [`VoiceIn`]. Outside a session
//!   both are dropped, so single player is unchanged.
//! - The host's relay is in `take_events`, where the other guest messages are passed on
//!   ([`relay`]): a guest's frame the guard accepted (the sender's own id, within
//!   [`nvf_coop::voice::VOICE_FRAME_MAX`], within the rate) goes to every other player
//!   once.

use super::Coop;
use bevy::prelude::*;
use nvf_coop::voice::VoiceFrame;
use nvf_play::coop_voice::{VoiceIn, VoiceOut};

/// The host passes a guest's accepted frame on to the other guests.
pub(super) fn relay(coop: &Coop, frame: &VoiceFrame) {
    if let Some(link) = coop.link.as_ref().filter(|l| l.is_host()) {
        link.relay_voice(frame.player, frame.clone());
    }
}

/// The audio half's frames out, the lane's frames in (module notes).
pub(super) fn pump(mut coop: ResMut<Coop>, mut out: MessageReader<VoiceOut>, mut inn: MessageWriter<VoiceIn>) {
    let heard = std::mem::take(&mut coop.voice_heard);
    let Some(link) = coop.link.as_ref() else {
        out.clear();
        return;
    };
    for o in out.read() {
        // Over the size: not sent (the lane's rule).
        link.send_voice(o.data.clone());
    }
    for f in heard {
        inn.write(VoiceIn { player: f.player, seq: f.seq, data: f.data });
    }
}
