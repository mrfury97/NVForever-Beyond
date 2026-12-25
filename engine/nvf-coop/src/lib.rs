//! Co-op for NVForever: a host and up to five guests, each playing their own game and
//! seeing the others' players (docs/design/coop-networking.md). The protocol layer:
//! joining and hosting a lobby, every player's state reaching the others, and the host's
//! world reaching its guests (the host runs the world: its NPCs, hits, doors, the clock).
//!
//! `net` is the session (the messages and who talks to whom), `rel` the reliable ordered
//! stream inside it, `repl` the kinds of item that stream carries, `guard` the host's
//! checks on everything a guest sends, `world` the host's checks on the world's messages,
//! `progress` shared progress on the reliable stream (quest rewards, stage offers, kill
//! credit, the host's quest, level and `story`, with the host's checks on what a guest
//! sends of it), `action` the players' actions for each other (the social layer's
//! messages) with the host's checks on them, and `seam` what carries the packets
//! ([`seam::Transport`]) and who may join.
//!
//! Under the seam, the internet transport: `stack` (the transport the session is given),
//! `sockets` (IPv4 and IPv6), `noise` (every packet sealed, a key per player), `online`
//! and `signal_io` (online codes through the matchmaking service, and the checks that find
//! a path between two games), `portmap` and `reach` (the router asked to let friends in),
//! `code` (address codes for LAN play) and `prefs` (the player's Co-op settings).

pub mod action;
pub mod acts;
pub mod code;
pub mod codemod_net;
pub mod guard;
pub mod item_use;
pub mod join_error;
pub mod loot;
pub mod net;
pub mod noise;
pub mod online;
pub mod portmap;
pub mod prefs;
pub mod progress;
pub mod reach;
pub mod rel;
pub mod repl;
pub mod seam;
pub mod signal_io;
pub mod sockets;
pub mod stack;
pub mod story;
pub mod voice;
pub mod world;

// Arbitrary and mutated bytes against every decoder a peer or the network reaches (#4948).
#[cfg(test)]
mod fuzz;
/// Where this build came from, as it tells the co-op service (#4939): the GitHub repository
/// whose CI built it (release.yml sets `NVF_BUILD_ORIGIN` to `github.repository`, so a fork's
/// CI names the fork), or `source` for a local build. Self-reported, so a label for telling
/// builds apart and for the service to block a misbehaving one, never proof a build is genuine.
/// The one reading of `NVF_BUILD_ORIGIN`, shared with the overlays' build tag (`nvf_build::ORIGIN`, #5092).
pub const BUILD_ORIGIN: &str = nvf_build::ORIGIN;

/// Whether a build of this origin (as the service cleaned it) is from somewhere other than the
/// main repository. A build from before the field (`unknown`) says nothing, so it is not.
pub fn unofficial(origin: &str) -> bool {
    use nvf_signal::wire::{MOVED_ORIGIN, OFFICIAL_ORIGIN, UNKNOWN_ORIGIN};
    ![OFFICIAL_ORIGIN, MOVED_ORIGIN, UNKNOWN_ORIGIN].contains(&origin)
}

#[cfg(test)]
mod origin_tests {
    #[test]
    fn origins_from_elsewhere_are_unofficial() {
        assert!(!super::unofficial("lootjunkieazza/nvforever"));
        assert!(!super::unofficial("forever-engine/nvforever"), "after the move (#9647)");
        assert!(!super::unofficial("unknown"));
        assert!(super::unofficial("source"));
        assert!(super::unofficial("someone/nvforever"));
        assert_eq!(nvf_signal::wire::clean_origin(Some("LootJunkieAzza/NVForever")), nvf_signal::wire::OFFICIAL_ORIGIN);
        // The build tag's idea of the project's repository is the service's (#5092).
        assert_eq!(nvf_build::MAIN_ORIGIN, nvf_signal::wire::OFFICIAL_ORIGIN);
        assert_eq!(nvf_build::MOVED_ORIGIN, nvf_signal::wire::MOVED_ORIGIN);
    }
}
