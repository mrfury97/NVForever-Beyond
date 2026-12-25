//! What the players' games send each other in co-op beyond their states: actions, short
//! messages one game sends for the others' (an invitation, a duel's signal, a trade's
//! offer, a ping). nvforever `coop.rs` carries them on the session's reliable stream
//! (`nvf_coop::action`: each once, in order, the host passing a guest's on to the other
//! guests after its checks) from [`Tables::actions_out`], and fills
//! [`Tables::actions_in`] with the others'.
//!
//! An action names its layout with a `game` byte ([`game`]) and whom or what it is for
//! with a `table` (a player's id, or [`game::EVERYONE`]); every player's game gets every
//! action and takes the ones for it. Every blob is little-endian, its game's own layout
//! ([`W`], [`R`]); one that does not parse is ignored.

use fnv_util::words::{tr, trf};
use bevy::prelude::*;
use std::collections::HashMap;

pub mod blackjack;
pub mod matches;
pub use matches::*;

/// The layouts of the actions, by their `game` byte (never 0).
pub mod game {
    /// A blackjack table shared by the players at it (`crate::coop_tables::blackjack`;
    /// the table is the one in the world, its reference).
    pub const BLACKJACK: u8 = 1;
    /// A darts board (`crate::coop_tables::matches::DartsView`; the table the board).
    pub const DARTS: u8 = 20;
    /// A Five Finger Fillet knife (`FilletView`; the table the knife).
    pub const FILLET: u8 = 22;
    /// The interaction wheel's messages between two players (`crate::coop_social::wire`;
    /// their table the player they are for).
    pub const SOCIAL: u8 = 7;
    /// A ping (`crate::world_marks`; table [`EVERYONE`]).
    pub const PING: u8 = 10;
    /// An arm wrestling match's messages (`crate::armwrestle_coop::ArmAction`; their table
    /// the saloon's cell, `crate::armwrestle_coop::ArmBodies::table`).
    pub const ARMWRESTLE: u8 = 15;
    /// A drinking contest's messages (`crate::drink_coop::Msg`; table the player they are
    /// for, or [`EVERYONE`]).
    pub const DRINK: u8 = 16;
    /// A pool table (`crate::pool::PoolView`; the table the placed table).
    pub const POOL: u8 = 21;
    /// A table's view (`matches::Tables::send_view`): its table the table, its blob the
    /// game's byte then the game's view; an empty blob: the player left its table.
    pub const VIEW: u8 = 23;
    /// The actor a player is in a conversation with, 0 for none (`crate::coop_talk`;
    /// table 0).
    pub const TALK: u8 = 40;
    /// A guest's conversation run by the host, in party mode (`crate::coop_party`): the
    /// guest's requests (table 0) and the host's answers (table the guest's id).
    pub const PARTY: u8 = 41;
    /// A chat message's part, public or a whisper (`crate::coop_chat`; the table [`EVERYONE`]
    /// for a public message, the target for a whisper). A guest's go to the host alone, which
    /// cleans them and sends them on to whoever should have them, so they are not relayed
    /// to every guest as other actions are.
    pub const CHAT: u8 = 70;
    /// Skipping the host's scenes and films together (`crate::coop_skip`): the host's
    /// offers to everyone ([`EVERYONE`]), a guest's presses to the host (table 0).
    pub const SKIP: u8 = 42;
    /// A co-op companion's lines and commands to the host and the host's party, offers and
    /// answers back (`crate::coop_companions`; table 0 to the host, a guest's id or
    /// [`EVERYONE`] from it).
    pub const COMPANION: u8 = 61;
    /// The table of an action for every player.
    pub const EVERYONE: u32 = u32::MAX;

    /// The game's name, as the lobby and the notes say it.
    pub fn word(g: u8) -> &'static str {
        match g {
            BLACKJACK => "blackjack",
            DARTS => "darts",
            FILLET => "five finger fillet",
            POOL => "pool",
            _ => "a table",
        }
    }
}

/// The co-op side of the actions, kept by nvforever `coop.rs`.
#[derive(Resource, Default, Debug)]
pub struct Tables {
    /// A co-op session is on.
    pub on: bool,
    /// This player's id in it.
    pub me: Option<u8>,
    /// This game hosts the session.
    pub host: bool,
    pub names: HashMap<u8, String>,
    /// The host: each guest's actor in this world (the reference), when it has one.
    pub actors: HashMap<u8, u32>,
    /// The host: each guest's place by the pose the host heard (space, feet).
    pub spots: HashMap<u8, (u32, [f32; 3])>,
    /// Negotiated text chat (`nvf_coop::net::CHAT_FEATURE`) is active with our peer link
    /// (for a host, host supports chat; for a guest, host agreed on feature 8124).
    pub chat: bool,
    /// The host: players in the session that negotiated text chat (the host too).
    pub chat_peers: Vec<u8>,
    /// Actions to send: table, game, blob.
    pub actions_out: Vec<(u32, u8, Vec<u8>)>,
    /// Actions from the others: from, table, game, blob.
    pub actions_in: Vec<(u8, u32, u8, Vec<u8>)>,
    /// The players near this one (same place, within [`WATCH_RANGE`]); matches' view layer.
    pub near: Vec<u8>,
    /// What this player's table shows now (table, game, blob).
    pub out: Option<TableView>,
    /// The others' views: table, game, blob, when heard (real seconds).
    pub seen: HashMap<u8, (u32, u8, Vec<u8>, f32)>,
    /// Joined players' bare heartbeats: table, game, when (real seconds); the match owner's proof they are still there.
    pub here: HashMap<u8, (u32, u8, f32)>,
    /// Players who said they left a table (an empty view) while this player had that table
    /// open: the player and the table. Kept while that table stays open here.
    pub left: Vec<(u8, u32)>,
    /// The players in the session and in this place, near or far, a lost link or not
    /// ([`Tables::near`] leaves out the far and the lost).
    pub around: Vec<u8>,
    /// Those of [`Tables::around`] whose link is lost for now (the session waits for them).
    pub lost: Vec<u8>,
    /// Seats counted as left because their player is gone from the session without a word
    /// (`matches::presence`): nobody takes such a player's stake.
    pub dropped: Vec<u8>,
    /// The view last sent and when (real seconds).
    pub(crate) sent: Option<(f32, Option<TableView>)>,
}

impl Tables {
    /// A co-op session is on, from what this game may have of it (`None`: no co-op side in
    /// this app). The social layer (the emote wheel, pings, name tags, the interaction
    /// wheel, one talk per NPC) works only then [owner decision 2026-11-28, #4875: nothing
    /// in the social layer works in single player].
    pub fn in_session(tables: Option<&Tables>) -> bool {
        tables.is_some_and(|t| t.on)
    }

    /// Bevy run condition: true only while a co-op session is active.
    pub fn coop_active(tables: Option<Res<Tables>>) -> bool {
        Self::in_session(tables.as_deref())
    }

    /// Bevy run condition: true while a co-op session is active or still has buffered
    /// session state to drain on disconnect.
    pub fn coop_active_or_pending(tables: Option<Res<Tables>>) -> bool {
        tables.is_some_and(|t| {
            t.on
                || t.out.is_some()
                || !t.seen.is_empty()
                || !t.here.is_empty()
                || !t.around.is_empty()
                || !t.left.is_empty()
                || !t.actions_in.is_empty()
                || !t.actions_out.is_empty()
        })
    }

    /// An action for the others (nothing outside a session).
    pub fn send(&mut self, table: u32, game: u8, blob: Vec<u8>) {
        if self.on {
            self.actions_out.push((table, game, blob));
        }
    }

    /// The actions of `game` heard since the last call: from, table, blob.
    pub fn take_actions(&mut self, game: u8) -> Vec<(u8, u32, Vec<u8>)> {
        let mut out = Vec::new();
        self.actions_in.retain(|(from, table, g, blob)| {
            if *g == game {
                out.push((*from, *table, blob.clone()));
                false
            } else {
                true
            }
        });
        out
    }

    pub fn name(&self, player: u8) -> String {
        self.names.get(&player).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| if player == 0 { tr("Host").into() } else { trf("Player {n}", &[("n", &player)]) })
    }
}

// ---- the blobs ----------------------------------------------------------------------

#[derive(Default)]
pub struct W(pub Vec<u8>);

impl W {
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.u8(v.len().min(255) as u8);
        self.0.extend_from_slice(&v[..v.len().min(255)]);
        self
    }
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }
}

pub struct R<'a>(pub &'a [u8]);

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A float, finite only.
    pub fn f32(&mut self) -> Option<f32> {
        self.take(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).filter(|v| v.is_finite())
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u8()? as usize;
        self.take(n)
    }
    pub fn str(&mut self) -> Option<String> {
        self.bytes().map(|b| String::from_utf8_lossy(b).into_owned())
    }
    pub fn done(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_go_out_only_in_a_session_and_come_in_by_game() {
        let mut t = Tables::default();
        t.send(1, game::SOCIAL, vec![1]);
        assert!(t.actions_out.is_empty(), "no session");
        t.on = true;
        t.send(1, game::SOCIAL, vec![1]);
        assert_eq!(t.actions_out, vec![(1, game::SOCIAL, vec![1])]);
        t.actions_in = vec![(2, 0, game::PING, vec![9]), (3, 1, game::SOCIAL, vec![8])];
        assert_eq!(t.take_actions(game::SOCIAL), vec![(3, 1, vec![8])]);
        assert_eq!(t.actions_in, vec![(2, 0, game::PING, vec![9])], "the others stay");
    }

    #[test]
    fn a_blob_reads_back_and_refuses_what_is_short_or_not_finite() {
        let mut w = W::default();
        w.u8(1).u16(2).u32(3).f32(4.5).str("Doc");
        let mut r = R(&w.0);
        assert_eq!((r.u8(), r.u16(), r.u32(), r.f32(), r.str()), (Some(1), Some(2), Some(3), Some(4.5), Some("Doc".into())));
        assert!(r.done());
        assert_eq!(R(&f32::NAN.to_le_bytes()).f32(), None);
        assert_eq!(R(&[1, 0]).u32(), None);
    }
}
