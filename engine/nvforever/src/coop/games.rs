//! Co-op: the host's "Extra co-op games" choice for the whole party (`nvf_play::extra_games`).
//!
//! The host's own row decides; `replication` sends it to each guest (`Effect::Games`, when it
//! changes and when a guest's stream starts) and stores what a guest hears in
//! [`Coop::host_extra`]. This system carries the two between the session and the game's
//! [`ExtraGames`] resource: the host's value out, a guest's heard value in, and, outside a
//! session, the game's own row again.

use super::Coop;
use bevy::prelude::*;
use nvf_play::extra_games::ExtraGames;
use nvf_play::lobby_settings::LobbySettings;

pub(super) fn sync_extra_games(mut coop: ResMut<Coop>, games: Option<ResMut<ExtraGames>>) {
    let Some(mut games) = games else { return };
    let (extra, heard) = target(coop.is_host(), coop.is_guest(), games.own(), coop.host_extra);
    if coop.extra_games != extra && coop.is_host() {
        coop.extra_games = extra;
    }
    if !coop.is_guest() && coop.host_extra.is_some() {
        coop.host_extra = None;
    }
    if games.host() != heard {
        games.set_host(heard);
    }
}

/// The lobby settings (`nvf_play::lobby_settings`) between the store and the session: a host
/// sends its own values to the guests (`Coop::lobby_rows`) and its friendly-fire row is the
/// session's rule; a guest's store shows what the host sent, read-only, until the session
/// ends; join approval follows the host's own row (`nvf_coop::prefs`).
pub(super) fn sync_lobby_settings(mut coop: ResMut<Coop>, lobby: Option<ResMut<LobbySettings>>, p2: Option<Res<nvf_play::split_screen::PlayerTwo>>, mut script: Option<ResMut<nvf_play::script::ScriptState>>) {
    let Some(mut lobby) = lobby else { return };
    let (host, guest) = (coop.is_host(), coop.is_guest());
    // The difficulty lock counts only in a session; single player is never locked.
    if lobby.session() != (host || guest) {
        lobby.set_session(host || guest);
    }
    if host {
        let rows = lobby.host_rows();
        if coop.lobby_rows != rows {
            coop.lobby_rows = rows;
        }
    } else if !coop.lobby_rows.is_empty() {
        coop.lobby_rows.clear();
    }
    // The rule of the lobby this game opens (a guest hears the host's, `Effect::Rules`).
    if !guest {
        let fire = lobby.own_on("friendly-fire");
        if coop.friendly_fire != fire {
            coop.friendly_fire = fire;
        }
    }
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        rt.game.coop_no_friendly_fire = (host || guest) && !coop.friendly_fire;
        if !guest {
            rt.game.coop_hit_companions.clear();
        }
    }
    // Shared faction standing is the host's world's rule (`stand_ins`, `replication`).
    let shared = host && lobby.own_on("shared-faction-standing");
    if coop.shared_standing != shared {
        coop.shared_standing = shared;
    }
    if guest {
        // Before the host's word: its defaults, read-only.
        let heard = coop.host_lobby.clone().unwrap_or_default();
        if lobby.host().is_none_or(|h| h.len() != heard.len() || heard.iter().any(|(k, v)| h.get(k) != Some(v))) {
            lobby.set_host(Some(heard));
        }
    } else {
        if coop.host_lobby.is_some() {
            coop.host_lobby = None;
        }
        if lobby.host().is_some() {
            lobby.set_host(None);
        }
    }
    // The environment's `NVF_COOP_ASK=0` still wins inside `prefs::ask_before_join`.
    nvf_coop::prefs::set_ask_before_join(lobby.own_on("coop-ask"));
    // Freeze both names once the join request has gone out. Player 2 keeps its own.
    if !host && !guest && p2.is_none() {
        nvf_coop::prefs::set_username(&lobby.own_choice("username"));
        let name = nvf_coop::prefs::username();
        if coop.name != name {
            info!("co-op: username {name}");
            coop.name = name;
        }
    }
}

/// What the host sends, and what the game follows: a host sends its own row and follows it; a
/// guest follows what it heard (nothing yet: off, until the host's first word, whatever its
/// own row says); a game
/// in no session follows its own row.
fn target(host: bool, guest: bool, own: bool, heard: Option<bool>) -> (bool, Option<bool>) {
    match (host, guest) {
        (true, _) => (own, None),
        (_, true) => (own, Some(heard.unwrap_or(false))),
        _ => (own, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_sends_its_own_row_and_a_guest_follows_the_host() {
        assert_eq!(target(true, false, true, Some(false)), (true, None), "the host's row counts for itself");
        assert_eq!(target(false, true, true, Some(false)), (true, Some(false)), "a guest follows what it heard");
        assert_eq!(target(false, true, true, None), (true, Some(false)), "before the host's word: off, not the guest's own row");
        assert_eq!(target(false, false, true, Some(true)), (true, None), "no session: the game's own row");
    }
}
