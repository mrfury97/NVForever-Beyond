//! A guest's place, kept in the host's save and given back on joining (shared progression;
//! docs/design/coop-shared-progress.md §5.1) [design: NVForever's own co-op; the original has
//! one player].
//!
//! - **What the host keeps.** For each guest that shares quest progress, the host records
//!   the place it sees of that guest's own connection (a worldspace or an interior cell,
//!   the feet and the heading), keyed by the guest's character ID
//!   (`fnv_game::coop_joint::SavedPlaces`, in the host's save). A guest sends no place:
//!   what it could claim is only its character (the join choice, which the host's guard
//!   already holds to one character per connection), so it cannot have a place saved for
//!   another character. Recording starts once the guest has arrived where the host put it
//!   (near its saved place, or near the host when it had none; after [`ARM_MAX`] seconds
//!   whatever has happened), so the place its own save left it at is never kept. A place is
//!   kept only when its cell or worldspace is a real record of the load order and its
//!   numbers are finite and inside `SavedPlace::LIMIT`. A character already followed on
//!   another connection that is heard is not followed on a second one. A guest whose game
//!   started again in its slot (a new Hello: [`Places::started_again`]) is waited for the
//!   same way once its join choice comes: the spot a fresh game stands at before it has
//!   travelled is not its place, and must not replace the one kept. A Hello with no join
//!   choice within [`HELLO_WAIT`] was the same game (it lost its stream), and it is recorded
//!   on. A join choice from a game already followed (the lobby changed what it shares) is
//!   no new join and changes nothing here [design].
//! - **What the host answers.** To each join choice that shares progress, the host answers
//!   that guest alone with [`Progress::Spawn`]: its character's saved place when that place
//!   still loads in this load order, else "none".
//! - **The guest.** The joining trip (`super::rejoin`) waits for the answer
//!   ([`SPAWN_WAIT`] at most) when this guest shares progress, and goes to the saved place
//!   instead of beside the host. A guest new to the save, one that shares nothing, a host
//!   with no answer in time and a place that no longer loads all go beside the host, as
//!   before. Single player and a lobby without shared progress keep today's behaviour.
//!
//! Log: `co-op: place: ...`.

use super::*;
use fnv_game::coop_joint::{CharacterId, SavedPlace, SavedPlaces};
use nvf_coop::progress::Progress;

/// A guest this near its target (units across, in its place) has arrived.
pub(super) const ARM_NEAR: f32 = 1500.0;
/// Recording starts after this long (seconds) whether it arrived or not.
pub(super) const ARM_MAX: f32 = 30.0;
/// After a new Hello in a followed slot: how long (seconds) the host waits for that game's
/// join choice before taking it for the same game with its stream started again [design].
/// A game started again sends its choice as soon as it is welcomed.
pub(super) const HELLO_WAIT: f32 = 10.0;
/// The most a joining guest waits for the host's answer (seconds) [design]: long enough for one
/// round trip on a poor link, short enough not to hold a loading screen.
pub(super) const SPAWN_WAIT: f32 = 5.0;

/// The host's answers and followed guests, and the guest's answer.
#[derive(Default)]
pub(super) struct Places {
    /// The host: join choices heard (guest id, character, shares progress), not yet answered.
    pub(super) asks: Vec<(u8, CharacterId, bool)>,
    /// The host: guests whose connection started again since the last step
    /// ([`Self::started_again`]).
    again: Vec<u8>,
    follow: BTreeMap<u8, Follow>,
    /// A guest: the host's answer to its join choice (none: no place known), and whether
    /// one came at all.
    pub(super) reply: Option<Reply>,
    pub(super) answered: bool,
    /// [design] Loading a save on the host keeps the guest in the same lobby.
    joined: bool,
}

struct Follow {
    character: CharacterId,
    target: Option<(Place, [f32; 3])>,
    since: f32,
    armed: bool,
    /// A new Hello came in this slot and no join choice since: a game started again will
    /// send one ([`HELLO_WAIT`]).
    hello: bool,
    /// The last place of this guest the load order has no record of (logged once each).
    refused: Option<Place>,
}

impl Places {
    pub(super) fn reset_guest(&mut self) {
        self.joined = false;
        self.reply = None;
        self.answered = false;
    }

    pub(super) fn first_trip(&self) -> bool {
        !self.joined
    }

    /// [design] Only the first trip can use a saved place, even if another answer comes.
    pub(super) fn finish_trip(&mut self, eligible: bool) -> Option<Reply> {
        let use_place = self.first_trip() && eligible;
        self.joined = true;
        self.reply.take().filter(|_| use_place)
    }

    /// The host: guest `id`'s connection started again (a new Hello in its slot: its game
    /// was started again, or it lost what was on the way). Its place is not recorded again
    /// until it stands where it is kept, or its join choice is answered.
    pub(super) fn started_again(&mut self, id: u8) {
        if self.follow.contains_key(&id) && !self.again.contains(&id) {
            self.again.push(id);
        }
    }
}

/// What the host answered a joining guest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reply {
    pub(super) place: Place,
    pub(super) feet: [f32; 3],
    pub(super) yaw: f32,
}

/// A guest as the host sees it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seen {
    pub(super) id: u8,
    pub(super) heard: bool,
    pub(super) place: Place,
    pub(super) feet: [f32; 3],
    pub(super) yaw: f32,
}

fn place_of_saved(s: &SavedPlace) -> Place {
    if s.interior { Place::Interior(s.cell) } else { Place::Exterior(s.cell) }
}

fn saved_of(place: Place, feet: [f32; 3], yaw: f32) -> SavedPlace {
    match place {
        Place::Interior(cell) => SavedPlace { interior: true, cell, feet, yaw },
        Place::Exterior(cell) => SavedPlace { interior: false, cell, feet, yaw },
    }
}

/// The wire answer for a saved place (`None`: nowhere known).
pub(super) fn spawn_of(saved: Option<SavedPlace>) -> Progress {
    match saved {
        Some(s) => Progress::Spawn { found: true, interior: s.interior, cell: s.cell, feet: s.feet, yaw: s.yaw },
        None => Progress::Spawn { found: false, interior: false, cell: 0, feet: [0.0; 3], yaw: 0.0 },
    }
}

/// The answer as the guest takes it (`None`: none known, or not a place).
pub(super) fn reply_of(what: &Progress) -> Option<Reply> {
    match *what {
        Progress::Spawn { found: true, interior, cell, feet, yaw } if cell != 0 => {
            Some(Reply { place: if interior { Place::Interior(cell) } else { Place::Exterior(cell) }, feet, yaw })
        }
        _ => None,
    }
}

/// Whether a guest at `now` has arrived at `target` (same place, near across).
fn arrived(target: (Place, [f32; 3]), now: (Place, [f32; 3])) -> bool {
    target.0 == now.0 && (target.1[0] - now.1[0]).hypot(target.1[1] - now.1[1]) <= ARM_NEAR
}

/// The host's step (pure): answer the join choices heard, then record where each followed
/// guest is. `ok`: whether a place is a real record of the load order.
/// Returns the answers to send, as (guest id, item).
pub(super) fn host_step(
    places: &mut Places,
    saved: &mut SavedPlaces,
    guests: &[Seen],
    host_here: Option<(Place, [f32; 3])>,
    ok: &dyn Fn(Place) -> bool,
    now: f32,
) -> Vec<(u8, Progress)> {
    let mut out = Vec::new();
    // A connection that started again: wait for it at the place kept, as on joining. A game
    // that only lost its stream stands there and is recorded on; one started again stands
    // where its own save left it until its join choice is answered below.
    for id in std::mem::take(&mut places.again) {
        if let Some(f) = places.follow.get_mut(&id) {
            f.target = saved.get(f.character).map(|s| (place_of_saved(&s), s.feet)).or(f.target);
            (f.since, f.armed, f.hello) = (now, false, true);
            info!("co-op: place: player {} said Hello again: its place waits for its join choice ({HELLO_WAIT} s at most)", id + 1);
        }
    }
    for (id, character, on) in std::mem::take(&mut places.asks) {
        if !on {
            // Shares nothing: nothing is kept, nothing is answered.
            if places.follow.remove(&id).is_some() {
                info!("co-op: place: player {} shares no progress now: its place is no longer kept up", id + 1);
            }
            continue;
        }
        let taken = places.follow.iter().any(|(other, f)| *other != id && f.character == character && guests.iter().any(|g| g.id == *other && g.heard));
        if character == 0 || taken {
            warn!("co-op: place: player {} claims a character another connection holds: no place given or kept", id + 1);
            out.push((id, spawn_of(None)));
            continue;
        }
        let place = saved.get(character).filter(|s| s.sane() && ok(place_of_saved(s)));
        match place {
            Some(s) => info!("co-op: place: player {} (character {character:016x}) goes back to {:?} {:?}", id + 1, place_of_saved(&s), s.feet),
            None if saved.get(character).is_some() => info!("co-op: place: player {} (character {character:016x}) was saved where this load order has no such place: beside the host", id + 1),
            None => info!("co-op: place: player {} (character {character:016x}) is new to this save: beside the host", id + 1),
        }
        out.push((id, spawn_of(place)));
        // A new join starts the wait: another character, or the same one after a new Hello
        // (its game started again, and goes to the place just told). A choice sent again by
        // a game already followed (its lobby settings changed) is no join: its follow goes
        // on as it is, or a guest whose settings change now and then would never be kept.
        if places.follow.get(&id).is_none_or(|f| f.character != character || f.hello) {
            let target = place.map(|s| (place_of_saved(&s), s.feet)).or(host_here);
            places.follow.insert(id, Follow { character, target, since: now, armed: false, hello: false, refused: None });
        }
    }
    // Guests that left are not followed; a place already kept stays in the save. A guest that is
    // connected but has sent no state yet stays followed (it is listed with `heard` false).
    places.follow.retain(|id, _| guests.iter().any(|g| g.id == *id));
    for (id, f) in &mut places.follow {
        let Some(g) = guests.iter().find(|g| g.id == *id && g.heard) else { continue };
        if !f.armed {
            let wait = if f.hello { HELLO_WAIT } else { ARM_MAX };
            if now - f.since >= wait || f.target.is_some_and(|t| arrived(t, (g.place, g.feet))) {
                (f.armed, f.hello) = (true, false);
            } else {
                continue;
            }
        }
        if !ok(g.place) {
            if f.refused != Some(g.place) {
                f.refused = Some(g.place);
                info!("co-op: place: player {} is at {:?}, no record of this load order: not kept", id + 1, g.place);
            }
            continue;
        }
        let s = saved_of(g.place, g.feet, g.yaw);
        let before = saved.get(f.character);
        if before == Some(s) {
            continue;
        }
        if !saved.remember(f.character, s) {
            // Numbers out of range (`SavedPlace::sane`): the place kept stays.
            if f.refused != Some(g.place) {
                f.refused = Some(g.place);
                info!("co-op: place: player {} is at {:?} {:?}, numbers no place holds: not kept", id + 1, g.place, s.feet);
            }
            continue;
        }
        f.refused = None;
        // One line when the place kept changes cell or worldspace (or is the first): not at
        // every step the guest takes.
        if before.is_none_or(|b| (b.interior, b.cell) != (s.interior, s.cell)) {
            match before {
                Some(b) => info!("co-op: place: player {} (character {:016x}) recorded at {:?} {:?}, replacing {:?} {:?}", id + 1, f.character, g.place, s.feet, place_of_saved(&b), b.feet),
                None => info!("co-op: place: player {} (character {:016x}) recorded at {:?} {:?}, its first", id + 1, f.character, g.place, s.feet),
            }
        }
    }
    out
}

/// Where a joining guest goes (pure): the saved place, else beside the host.
/// Returns (place, feet, heading in radians, from the saved place).
pub(super) fn target(reply: Option<Reply>, host_place: Place, host_feet: [f32; 3], host_yaw: f32, slot: u8) -> (Place, [f32; 3], f32, bool) {
    match reply {
        Some(r) => (r.place, r.feet, r.yaw, true),
        None => (host_place, scene::beside_slot(host_feet, host_yaw, slot), host_yaw, false),
    }
}

/// The host: answer the join choices and keep the guests' places (module notes).
pub(super) fn host_places(coop: &mut Coop, g: &mut fnv_game::Game, sim: Option<&nvf_play::sim::SimState>, here: Option<(Place, [f32; 3])>, now: f32) {
    if coop.progress.places.asks.is_empty() && coop.progress.places.follow.is_empty() {
        return;
    }
    let guests: Vec<Seen> = coop
        .peers
        .iter()
        .map(|(&id, q)| match q.samples.back() {
            Some((_, s)) => Seen { id, heard: !q.lost, place: s.place, feet: s.feet, yaw: s.yaw },
            // Connected, nothing heard yet: kept as followed, never recorded from.
            None => Seen { id, heard: false, place: Place::Exterior(0), feet: [0.0; 3], yaw: 0.0 },
        })
        .collect();
    let ok = |p: Place| {
        sim.is_some_and(|s| match p {
            Place::Interior(c) => s.forms.sig(FormId(c)) == Some(*b"CELL") && s.refs.world_of(FormId(c)).is_none(),
            Place::Exterior(w) => s.forms.sig(FormId(w)) == Some(*b"WRLD"),
        })
    };
    let sent = host_step(&mut coop.progress.places, &mut g.coop_places, &guests, here, &ok, now);
    let Some(link) = coop.link.as_ref() else { return };
    for (id, what) in sent {
        if !link.send_reliable(Some(id), Progress::For { to: id, what: Box::new(what) }.encode()) {
            warn!("co-op: place: the answer to player {} was not sent: the stream is full", id + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRIP: Place = Place::Exterior(0x0013_B308);
    const HOUSE: Place = Place::Interior(0x0010_4C2B);

    fn ok(p: Place) -> bool {
        p != Place::Interior(0xDEAD)
    }

    fn seen(id: u8, place: Place, x: f32) -> Seen {
        Seen { id, heard: true, place, feet: [x, 0.0, 10.0], yaw: 1.0 }
    }

    #[test]
    fn a_new_character_is_answered_none_and_kept_once_it_is_beside_the_host() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        pl.asks.push((1, 77, true));
        let host = Some((STRIP, [100.0, 0.0, 0.0]));
        // Its own save left it far away: nothing kept yet.
        let out = host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 5.0)], host, &ok, 0.0);
        assert_eq!(out, vec![(1, spawn_of(None))]);
        assert!(saved.is_empty());
        // Beside the host: kept from then on, and it follows the guest.
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 300.0)], host, &ok, 1.0);
        assert_eq!(saved.get(77), Some(SavedPlace { interior: false, cell: 0x0013_B308, feet: [300.0, 0.0, 10.0], yaw: 1.0 }));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 9.0)], host, &ok, 2.0);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((true, 0x0010_4C2B)));
    }

    #[test]
    fn a_saved_character_is_sent_back_and_its_old_place_survives_until_it_arrives() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let there = SavedPlace { interior: true, cell: 0x0010_4C2B, feet: [50.0, 60.0, 0.0], yaw: 2.0 };
        assert!(saved.remember(77, there));
        pl.asks.push((2, 77, true));
        let host = Some((STRIP, [100.0, 0.0, 0.0]));
        // The guest still shows its own save's spot while it travels: the saved place stays.
        let out = host_step(&mut pl, &mut saved, &[seen(2, STRIP, 4000.0)], host, &ok, 0.0);
        assert_eq!(out, vec![(2, spawn_of(Some(there)))]);
        host_step(&mut pl, &mut saved, &[seen(2, STRIP, 4001.0)], host, &ok, 5.0);
        assert_eq!(saved.get(77), Some(there));
        // Arrived (in the interior, near the saved spot): it moves on from there.
        let at = Seen { id: 2, heard: true, place: HOUSE, feet: [60.0, 60.0, 0.0], yaw: 0.5 };
        host_step(&mut pl, &mut saved, &[at], host, &ok, 6.0);
        assert_eq!(saved.get(77).map(|s| s.feet), Some([60.0, 60.0, 0.0]));
    }

    #[test]
    fn recording_starts_after_the_wait_even_if_the_guest_never_arrived() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        pl.asks.push((1, 5, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 0.0)], Some((STRIP, [0.0; 3])), &ok, 0.0);
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 0.0)], Some((STRIP, [0.0; 3])), &ok, ARM_MAX - 1.0);
        assert!(saved.is_empty());
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 0.0)], Some((STRIP, [0.0; 3])), &ok, ARM_MAX);
        assert!(saved.get(5).is_some());
    }

    #[test]
    fn a_saved_place_the_load_order_lacks_goes_beside_the_host_and_is_not_followed_into_it() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let gone = SavedPlace { interior: true, cell: 0xDEAD, feet: [0.0; 3], yaw: 0.0 };
        saved.remember(9, gone);
        pl.asks.push((1, 9, true));
        let out = host_step(&mut pl, &mut saved, &[seen(1, STRIP, 100.0)], Some((STRIP, [100.0, 0.0, 0.0])), &ok, 0.0);
        assert_eq!(out, vec![(1, spawn_of(None))]);
        // Beside the host now: the old place is replaced by the real one.
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 120.0)], Some((STRIP, [100.0, 0.0, 0.0])), &ok, 1.0);
        assert_eq!(saved.get(9).map(|s| s.cell), Some(0x0013_B308));
        // A place that is not a real record is never kept, whatever the guest reports.
        host_step(&mut pl, &mut saved, &[seen(1, Place::Interior(0xDEAD), 0.0)], None, &ok, 2.0);
        assert_eq!(saved.get(9).map(|s| s.cell), Some(0x0013_B308));
    }

    #[test]
    fn a_join_choice_before_the_first_player_state_keeps_the_follow() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        pl.asks.push((1, 4, true));
        // Connected but silent so far: listed with nothing heard.
        let silent = Seen { id: 1, heard: false, place: Place::Exterior(0), feet: [0.0; 3], yaw: 0.0 };
        let out = host_step(&mut pl, &mut saved, &[silent], Some((STRIP, [0.0; 3])), &ok, 0.0);
        assert_eq!(out, vec![(1, spawn_of(None))]);
        assert!(pl.follow.contains_key(&1));
        assert!(saved.is_empty());
        // Its first state arrives: the place is recorded after the wait, as for any guest.
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 0.0)], Some((STRIP, [0.0; 3])), &ok, ARM_MAX);
        assert!(saved.get(4).is_some());
        // Gone from the connections: no longer followed.
        host_step(&mut pl, &mut saved, &[], None, &ok, ARM_MAX + 1.0);
        assert!(pl.follow.is_empty());
    }

    #[test]
    fn a_game_started_again_in_its_slot_keeps_the_place_it_had() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let host = Some((STRIP, [100.0, 0.0, 0.0]));
        // The guest joins beside the host, then walks into the house: kept there.
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 150.0)], host, &ok, 0.0);
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 60.0);
        let kept = saved.get(77).expect("kept in the house");
        assert_eq!((kept.interior, kept.cell), (true, 0x0010_4C2B));
        // Its game starts again in the same slot (a new Hello), and the fresh game's first
        // states show where its own save left it, far away, before its join choice comes.
        pl.started_again(1);
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 9000.0)], host, &ok, 61.0);
        assert_eq!(saved.get(77), Some(kept), "the fresh game's own spot is not kept");
        // The same character's join choice: answered with the place it had.
        pl.asks.push((1, 77, true));
        let out = host_step(&mut pl, &mut saved, &[seen(1, STRIP, 9000.0)], host, &ok, 62.5);
        assert_eq!(out, vec![(1, spawn_of(Some(kept)))]);
        assert_eq!(saved.get(77), Some(kept));
        // Still on its way: nothing changes. Arrived: followed again from there.
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 9000.0)], host, &ok, 64.0);
        assert_eq!(saved.get(77), Some(kept));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 55.0)], host, &ok, 66.0);
        assert_eq!(saved.get(77).map(|s| s.feet), Some([55.0, 0.0, 10.0]));
    }

    #[test]
    fn a_new_characters_first_join_is_kept_on_when_its_hello_came_just_before_its_choice() {
        // The order of a first join: the connection's Hello (nothing is followed yet), then
        // the join choice of a character new to the save, standing beside the host.
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let host = Some((HOUSE, [0.0, 0.0, 0.0]));
        pl.started_again(1);
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 30.0)], host, &ok, 0.0);
        assert!(saved.is_empty() && pl.follow.is_empty(), "nothing to wait for before the choice");
        pl.asks.push((1, 77, true));
        let out = host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 30.0)], host, &ok, 0.034);
        assert_eq!(out, vec![(1, spawn_of(None))]);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((true, 0x0010_4C2B)), "its first place");
        // It goes to another cell half a minute later: the place kept is replaced at once.
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 4000.0)], host, &ok, 28.0);
        assert_eq!(saved.get(77), Some(SavedPlace { interior: false, cell: 0x0013_B308, feet: [4000.0, 0.0, 10.0], yaw: 1.0 }));
        // A Hello in the same step as the choice (both heard in one frame) changes nothing.
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        pl.started_again(1);
        pl.asks.push((1, 78, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 30.0)], host, &ok, 0.0);
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 4000.0)], host, &ok, 1.0);
        assert_eq!(saved.get(78).map(|s| s.interior), Some(false));
    }

    #[test]
    fn a_choice_sent_again_by_a_followed_game_does_not_stop_the_recording() {
        // The guest joins beside the host in the house and is kept there.
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let host = Some((HOUSE, [0.0, 0.0, 0.0]));
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 0.0);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((true, 0x0010_4C2B)));
        // Its lobby settings change, so the same game sends its choice again, and it walks
        // out to the strip: it is kept there at once, not after another wait.
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 5000.0)], host, &ok, 20.0);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((false, 0x0013_B308)), "kept where it went");
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 5100.0)], host, &ok, 21.5);
        assert_eq!(saved.get(77).map(|s| s.feet), Some([5100.0, 0.0, 10.0]));
    }

    #[test]
    fn a_hello_with_no_join_choice_is_the_same_game_and_is_recorded_on() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let host = Some((HOUSE, [0.0, 0.0, 0.0]));
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 0.0);
        // Behind a loading screen its stream starts again (a Hello), and it comes out far
        // from where it was kept. No join choice follows: after the short wait it is the
        // same game, and where it stands is kept.
        pl.started_again(1);
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 5000.0)], host, &ok, 100.0);
        assert_eq!(saved.get(77).map(|s| s.interior), Some(true), "not yet: a fresh game would send its choice");
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 5000.0)], host, &ok, 100.0 + HELLO_WAIT - 0.5);
        assert_eq!(saved.get(77).map(|s| s.interior), Some(true));
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 5000.0)], host, &ok, 100.0 + HELLO_WAIT);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((false, 0x0013_B308)));
        // A stream that started again while it stands where it is kept changes nothing.
        pl.started_again(1);
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 5010.0)], host, &ok, 200.0);
        assert_eq!(saved.get(77).map(|s| s.feet), Some([5010.0, 0.0, 10.0]));
    }

    #[test]
    fn a_guest_behind_a_loading_screen_is_kept_in_a_cell_the_host_is_not_in() {
        // The guest joins beside the host in the house and is kept there.
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let host = Some((HOUSE, [0.0, 0.0, 0.0]));
        const SALOON: Place = Place::Interior(0x0010_6185);
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 0.0);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((true, 0x0010_4C2B)));
        // Behind its loading screen it still reports the house; out of it, it stands in
        // another interior, which the host has not loaded: kept there at once.
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 26.0);
        host_step(&mut pl, &mut saved, &[seen(1, SALOON, -4.0)], host, &ok, 28.0);
        assert_eq!(saved.get(77), Some(saved_of(SALOON, [-4.0, 0.0, 10.0], 1.0)));
    }

    #[test]
    fn a_guest_that_turned_sharing_off_in_the_lobby_is_kept_where_it_was_until_it_shares_again() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let host = Some((HOUSE, [0.0, 0.0, 0.0]));
        const SALOON: Place = Place::Interior(0x0010_6185);
        pl.asks.push((1, 77, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 0.0);
        // Six seconds on its lobby turns quest sync off, then it travels: the place kept
        // stays the house, however long it stands elsewhere.
        pl.asks.push((1, 77, false));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 40.0)], host, &ok, 6.0);
        host_step(&mut pl, &mut saved, &[seen(1, SALOON, -4.0)], host, &ok, 28.0);
        host_step(&mut pl, &mut saved, &[seen(1, SALOON, -4.0)], host, &ok, 120.0);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((true, 0x0010_4C2B)));
        // Sharing again is a join choice like the first: answered with the place kept, and
        // recorded on after the wait (it does not go back there by itself).
        pl.asks.push((1, 77, true));
        let out = host_step(&mut pl, &mut saved, &[seen(1, SALOON, -4.0)], host, &ok, 130.0);
        assert_eq!(out.len(), 1);
        assert_eq!(saved.get(77).map(|s| s.cell), Some(0x0010_4C2B));
        host_step(&mut pl, &mut saved, &[seen(1, SALOON, -4.0)], host, &ok, 130.0 + ARM_MAX);
        assert_eq!(saved.get(77).map(|s| (s.interior, s.cell)), Some((true, 0x0010_6185)));
    }

    #[test]
    fn a_guest_that_shares_nothing_is_neither_answered_nor_kept() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        pl.asks.push((1, 3, false));
        let out = host_step(&mut pl, &mut saved, &[seen(1, STRIP, 0.0)], Some((STRIP, [0.0; 3])), &ok, 100.0);
        assert!(out.is_empty() && saved.is_empty());
        // Turning sharing off later stops the following.
        pl.asks.push((1, 3, true));
        host_step(&mut pl, &mut saved, &[seen(1, STRIP, 0.0)], Some((STRIP, [0.0; 3])), &ok, 0.0);
        assert!(saved.get(3).is_some());
        pl.asks.push((1, 3, false));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 0.0)], None, &ok, 1.0);
        assert_eq!(saved.get(3).map(|s| s.interior), Some(false));
    }

    #[test]
    fn a_guest_cannot_have_another_connected_characters_place_saved_or_read() {
        let (mut pl, mut saved) = (Places::default(), SavedPlaces::default());
        let theirs = SavedPlace { interior: true, cell: 0x0010_4C2B, feet: [1.0, 2.0, 3.0], yaw: 0.0 };
        saved.remember(11, theirs);
        pl.asks.push((1, 11, true));
        host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 1.0), seen(2, STRIP, 0.0)], Some((STRIP, [0.0; 3])), &ok, 0.0);
        // A second connection claims the same character while the first is heard: nothing.
        pl.asks.push((2, 11, true));
        let out = host_step(&mut pl, &mut saved, &[seen(1, HOUSE, 1.0), seen(2, STRIP, 0.0)], Some((STRIP, [0.0; 3])), &ok, 40.0);
        assert_eq!(out, vec![(2, spawn_of(None))]);
        assert_eq!(saved.get(11).map(|s| s.feet), Some([1.0, 0.0, 10.0]), "only the first connection's own place is kept");
        // Character 0 is no character.
        pl.asks.push((3, 0, true));
        let out = host_step(&mut pl, &mut saved, &[seen(3, STRIP, 0.0)], None, &ok, 41.0);
        assert_eq!(out, vec![(3, spawn_of(None))]);
        assert!(saved.get(0).is_none());
    }

    #[test]
    fn only_the_first_trip_in_each_lobby_uses_the_saved_place() {
        let mut places = Places::default();
        let reply = Reply { place: HOUSE, feet: [1.0, 2.0, 3.0], yaw: 0.5 };
        let trip = |places: &mut Places| {
            places.reply = Some(reply);
            places.answered = true;
            let answer = places.finish_trip(true);
            assert_eq!(places.reply, None);
            target(answer, STRIP, [0.0; 3], 0.0, 1)
        };
        assert_eq!(trip(&mut places), (HOUSE, reply.feet, reply.yaw, true));
        assert_eq!(trip(&mut places), target(None, STRIP, [0.0; 3], 0.0, 1));
        places.reset_guest();
        assert!(!places.answered);
        assert_eq!(trip(&mut places), (HOUSE, reply.feet, reply.yaw, true));
    }

    #[test]
    fn the_guest_goes_to_the_saved_place_else_beside_the_host() {
        let r = Reply { place: HOUSE, feet: [1.0, 2.0, 3.0], yaw: 0.5 };
        assert_eq!(target(Some(r), STRIP, [0.0; 3], 0.0, 1), (HOUSE, [1.0, 2.0, 3.0], 0.5, true));
        let (p, feet, yaw, saved) = target(None, STRIP, [100.0, 100.0, 0.0], 1.0, 1);
        assert_eq!((p, yaw, saved), (STRIP, 1.0, false));
        assert_ne!(feet, [100.0, 100.0, 0.0], "beside the host, not on it");
        assert_eq!(reply_of(&spawn_of(None)), None);
        assert_eq!(reply_of(&spawn_of(Some(SavedPlace { interior: true, cell: 0x0010_4C2B, feet: [1.0, 2.0, 3.0], yaw: 0.5 }))), Some(r));
    }
}
