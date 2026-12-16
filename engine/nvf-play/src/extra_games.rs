//! "Extra co-op games": the one switch for every game NVForever adds that the original game
//! does not have [design]: arm wrestling, drinking, Caravan against a player
//! on the interaction wheel, and any new table or wheel game after it. Off by
//! default, so nothing is added to a game without its players choosing it.
//!
//! The choice is the host's and counts for the whole party: a host's own game reads its own
//! row (kept in its lobby settings file, `crate::lobby_settings`), a guest's game reads what
//! the host told it (`nvf_coop::repl::Effect::Games`, set by `nvforever`'s replication) and
//! its own row means nothing while it is in a session.
//!
//! **Vanilla games stay as they are**: single-player Caravan, the casino tables and sharing
//! them in a co-op session are not added games and are not gated here.
//!
//! **How a game gates itself** (one accessor for all of them): `extra_games::enabled(res)`
//! with `Option<Res<ExtraGames>>` in a system, or `extra_games::on(world)` with a `&World`.
//! With it off, the game's wheel entry, table props and prompts do not appear at all, and a
//! host refuses a guest's message for the game (`ExtraGames::on` on the host is its own row).

use bevy::prelude::*;

/// The lobby settings row's key (`crate::lobby_settings`, which hands the host's choice to
/// [`ExtraGames::set_own`]).
pub const KEY: &str = "extra-coop-games";

/// Where the choice stands in this game.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct ExtraGames {
    /// This game's own row: what it chooses when it hosts or plays alone.
    own: bool,
    /// What the host told this game, while it is a guest in a session.
    host: Option<bool>,
}

impl ExtraGames {
    /// Whether the extra games are on for this game now: the host's word for a guest, its
    /// own row otherwise.
    pub fn on(&self) -> bool {
        self.host.unwrap_or(self.own)
    }

    /// This game's own row.
    pub fn own(&self) -> bool {
        self.own
    }

    pub fn set_own(&mut self, on: bool) {
        self.own = on;
    }

    /// The host's word reached this guest (`Some`), or the session ended (`None`).
    pub fn set_host(&mut self, host: Option<bool>) {
        self.host = host;
    }

    pub fn host(&self) -> Option<bool> {
        self.host
    }
}

/// The accessor for a system: no resource (a headless run without the plugin) is off.
pub fn enabled(games: Option<&ExtraGames>) -> bool {
    games.is_some_and(ExtraGames::on)
}

/// The accessor for code with the world.
pub fn on(world: &World) -> bool {
    enabled(world.get_resource::<ExtraGames>())
}

pub struct ExtraGamesPlugin;

impl Plugin for ExtraGamesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ExtraGames>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extra_games_are_off_until_chosen() {
        let g = ExtraGames::default();
        assert!(!g.on());
        assert!(!enabled(Some(&g)));
        assert!(!enabled(None), "no plugin: off");
    }

    #[test]
    fn a_hosts_row_counts_for_itself_and_a_guest_follows_the_host() {
        let mut g = ExtraGames::default();
        g.set_own(true);
        assert!(g.on(), "the host's own row");
        // A guest whose own row is on, told the host has them off: off.
        g.set_host(Some(false));
        assert!(!g.on(), "the host's word wins for a guest");
        // The host turns them on: the guest's game follows, whatever its own row is.
        let mut guest = ExtraGames::default();
        guest.set_host(Some(true));
        assert!(guest.on());
        // The session ends: the guest's own row again.
        guest.set_host(None);
        assert!(!guest.on());
    }

    #[test]
    fn the_games_follow_the_lobby_settings_row() {
        let mut app = App::new();
        app.add_plugins(ExtraGamesPlugin);
        assert!(!on(app.world()));
        app.world_mut().resource_mut::<ExtraGames>().set_own(true);
        assert!(on(app.world()));
    }
}
