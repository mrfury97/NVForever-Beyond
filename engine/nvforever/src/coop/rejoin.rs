//! Beside the host on joining, and back beside it after everyone was down [design].
//!
//! **Joining.** Any save joins any save, and only the character carries over: a guest
//! loads into the host's world at the host's location (a guest whose save was in another
//! worldspace or interior woke up there otherwise). So each time this
//! run is welcomed by a host, the guest is taken beside the host once, under the syncing
//! screen (`super::syncing` holds its ask until the trip is done), as soon as its own game
//! is kept and the host has stood in its place for [`HOST_SETTLED`]. A guest already
//! within [`ALREADY_NEAR`] of the host in its place stays where it is. Its own game stays
//! where it left it (`nvf_play::save::SoloBase`): a save made while visiting loads back
//! there.
//!
//! A run started with [`super::REJOIN_ENV`] set (a guest's reload after every player was
//! down; what sets it is the progress side's) joins the host's again. A guest's save is
//! its own game where it left it (`nvf_play::save::SoloBase`), and free roam moves a guest
//! to the host only when the host's script moves the host (`super::leash`), so the guest
//! would wake up at its own save's spot, far from the party. That run takes the guest
//! beside the host once: as soon
//! as this game is kept as the guest's own, the host is heard, and the host has stood in
//! its place for [`HOST_SETTLED`] seconds (its own reload's loading screen is over).
//!
//! **After the host loads a save** (#5908): the host's game starts again, says so to its
//! guests and hosts the same lobby in its new run (`super::connect::hand_over`); a guest
//! the new run welcomes back is taken beside the host once more, under the syncing screen,
//! wherever the save put the host (`Coop::host_event` sets it).
//!
//! Log: `co-op: joined: beside the host at …`, `co-op: joined: already beside the host`,
//! `co-op: back after everyone was down: beside the host at …`, `co-op: the host loaded a
//! save: going beside the host again once it has settled`.

use super::{at_main_menu, place_of, Coop};
use bevy::prelude::*;
use nvf_coop::net::Place;
use nvf_play::loading::{Loading, TravelRequest};
use nvf_play::player::Player;
use nvf_play::{Location, Travel};

/// A joining guest this near the host (units across, in its place) is not moved
/// [design: well within sight; the leash's step-out puts it beside the host].
const ALREADY_NEAR: f32 = 1000.0;

/// The host must have stood in its place this long (seconds) before a guest is brought
/// to it: the host's own reload puts it there behind a loading screen.
const HOST_SETTLED: f32 = 2.0;

/// Whether the trip beside the host may go now (pure, for the tests).
fn ready(guest: bool, kept: bool, host_lost: bool, loading: bool, host_here_since: Option<f32>, now: f32) -> bool {
    guest && kept && !host_lost && !loading && host_here_since.is_some_and(|t| now - t >= HOST_SETTLED)
}

/// Whether the trip beside the host goes again: the host's new run welcomed this guest back
/// after a load (taken, so once).
fn again_after_load(flag: &mut bool) -> bool {
    std::mem::take(flag)
}

/// Whether a guest at `mine` (its place and feet) is beside the host already (pure).
fn already_near(mine: Option<(Place, [f32; 3])>, host: Place, host_feet: [f32; 3]) -> bool {
    mine.is_some_and(|(p, f)| p == host && (f[0] - host_feet[0]).hypot(f[1] - host_feet[1]) <= ALREADY_NEAR)
}

/// What the joining trip keeps: whether this link was taken beside the host, and whether
/// this run follows an all-down reload (read once).
#[derive(Default)]
pub(super) struct Trip {
    rejoin: Option<bool>,
    done: bool,
    /// When the guest began waiting for the host's answer about its saved place.
    waiting_since: Option<f32>,
}

/// A guest, each time this run is welcomed by a host: beside the host, once (module
/// notes).
#[allow(clippy::too_many_arguments)]
pub(super) fn rejoin_host(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    loading: Option<Res<Loading>>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
    (loc, player): (Option<Res<Location>>, Option<Res<Player>>),
    mut travel: MessageWriter<TravelRequest>,
    (progress, mut trip): (Option<Res<nvf_play::coop_progress::CoopProgress>>, Local<Trip>),
) {
    // Read once, and taken out of the environment so a later load of this run does not
    // say so again.
    let rejoin = *trip.rejoin.get_or_insert_with(|| {
        let on = std::env::var_os(super::REJOIN_ENV).is_some();
        std::env::remove_var(super::REJOIN_ENV);
        if on {
            info!("co-op: this run follows an all-down reload: the guest goes beside the host once it is heard");
        }
        on
    });
    // Each new link (a join, or a join again after leaving) makes one trip.
    let welcomed = coop.is_guest() && coop.link.as_ref().and_then(|l| l.id()).is_some();
    if !welcomed {
        trip.done = false;
        trip.waiting_since = None;
        coop.join_trip = false;
        coop.progress.places.reset_guest();
        return;
    }
    // Welcomed back by the host's new run after it loaded a save (`Coop::host_event`): the
    // save may have put the host anywhere, so the trip goes again (#5908).
    if again_after_load(&mut coop.trip_again) {
        info!("co-op: the host loaded a save: going beside the host again once it has settled");
        trip.done = false;
    }
    if trip.done && !coop.progress.places.first_trip() {
        return;
    }
    coop.join_trip = true;
    if at_main_menu(main_menu.as_deref()) {
        return;
    }
    let now = time.elapsed_secs();
    let since = coop.host_place.map(|(_, t)| t);
    if !ready(coop.is_guest(), solo.is_some(), coop.host_lost, loading.is_some_and(|l| l.active()), since, now) {
        return;
    }
    let Some(host) = coop.host else { return };
    // A guest that shares quest progress asks the host where its character was: the host's
    // answer comes with the join choice, so it is waited for a moment (`super::places`).
    let eligible = !rejoin && coop.link.as_ref().is_some_and(|link| link.guest_place_selected());
    let use_place = coop.progress.places.first_trip() && eligible;
    if use_place && progress.as_deref().is_some_and(|p| p.joint_on == Some(true)) && !coop.progress.places.answered {
        let since = *trip.waiting_since.get_or_insert(now);
        if now - since < super::places::SPAWN_WAIT {
            return;
        }
        info!("co-op: place: no answer from the host in {} s: beside the host", super::places::SPAWN_WAIT);
    }
    trip.done = true;
    trip.waiting_since = None;
    let reply = coop.progress.places.finish_trip(eligible);
    coop.join_trip = false;
    let mine = loc.as_deref().map(place_of).zip(player.as_deref().map(|p| p.feet));
    // Where the host's save kept this character, else beside the host, each guest its own
    // place (`scene::beside_slot`).
    let slot = coop.link.as_ref().and_then(|l| l.id()).unwrap_or(1);
    let (place, feet, yaw, saved) = super::places::target(reply, host.place, host.feet, host.yaw, slot);
    if !rejoin && already_near(mine, place, if saved { feet } else { host.feet }) {
        if saved {
            info!("co-op: joined: already at its saved place {place:?}: not moved");
        } else {
            info!("co-op: joined: already beside the host at {:?}: not moved", host.place);
        }
        return;
    }
    let (world, interior) = match place {
        Place::Interior(c) => (None, Some(c)),
        Place::Exterior(w) => (Some(w), None),
    };
    let from = mine.map_or_else(|| "nowhere yet".to_string(), |(p, f)| format!("{p:?} ({:.0}, {:.0}, {:.0})", f[0], f[1], f[2]));
    if rejoin {
        info!("co-op: back after everyone was down: beside the host at {:?} {feet:?} (from {from})", host.place);
    } else if saved {
        info!("co-op: joined: back at its saved place {place:?} {feet:?} (from its own save's place, {from})");
    } else {
        info!("co-op: joined: beside the host at {:?} {feet:?} (from its own save's place, {from})", host.place);
    }
    travel.write(TravelRequest(Travel { world, interior, feet, heading_deg: yaw.to_degrees(), pitch_deg: None }));
    coop.last_leash = Some(now);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_once_the_host_has_settled() {
        // Not before the guest's game is kept, the host is heard and has settled.
        assert!(!ready(true, false, false, false, Some(0.0), 10.0));
        assert!(!ready(true, true, false, false, None, 10.0));
        assert!(!ready(true, true, false, false, Some(9.0), 10.0));
        assert!(ready(true, true, false, false, Some(8.0), 10.0));
        // Not while this game loads, nor with a lost host, nor on the host.
        assert!(!ready(true, true, false, true, Some(0.0), 10.0));
        assert!(!ready(true, true, true, false, Some(0.0), 10.0));
        assert!(!ready(false, true, false, false, Some(0.0), 10.0));
    }

    /// A host's load (#5908): the trip goes once more when the new run welcomed the guest
    /// back, and only once.
    #[test]
    fn a_hosts_load_sends_the_guest_beside_it_again_once() {
        let mut flag = true;
        assert!(again_after_load(&mut flag));
        assert!(!flag && !again_after_load(&mut flag));
    }

    #[test]
    fn a_guest_elsewhere_is_taken_to_the_host() {
        let strip = Place::Exterior(0x0013_B308);
        let host = [100.0, 200.0, 0.0];
        // Another worldspace, or an interior: taken.
        assert!(!already_near(Some((Place::Exterior(0x3C), host)), strip, host));
        assert!(!already_near(Some((Place::Interior(0x00AB_C10A), host)), strip, host));
        // Same worldspace, far: taken; near: stays.
        assert!(!already_near(Some((strip, [5000.0, 200.0, 0.0])), strip, host));
        assert!(already_near(Some((strip, [400.0, 600.0, 0.0])), strip, host));
        // Its place not known yet: taken.
        assert!(!already_near(None, strip, host));
    }
}
