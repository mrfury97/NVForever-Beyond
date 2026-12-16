//! The host's checks on a guest's arm wrestling messages (`nvf_play::armwrestle_coop`,
//! game byte `nvf_play::coop_tables::game::ARMWRESTLE`), judged before the host's game sees
//! them (`social::host_rules` registers [`ArmWrestle`]).
//!
//! What the host lets through [design]:
//! - only while the host's Extra co-op games are on: with them off every message of the
//!   game is dropped;
//! - only for the table's own key (the saloon's cell, found by editor ID on the host:
//!   [`Open::arm_table`]), in a blob that reads;
//! - a seat is chair 0 or 1 (the blob's own reading takes anything else), and not one
//!   another guest holds (a guest cannot take a chair another player holds);
//! - taps, a leave and a call for the opponent only from a guest that sat down and has not
//!   left or gone quiet ([`SEAT_STALE`]): who is seated is what the host saw it say;
//! - a running count of taps within what a hand can tap in a whole match
//!   ([`ARM_TAPS_MAX`]); the host's game counts a guest's taps only as fast as a hand taps
//!   besides (`nvf_play::armwrestle_coop::TapCount::add_at`);
//! - never the match itself (`ArmAction::View`): only the host sends that.

use super::social::Open;
use nvf_coop::action::GameRule;
use nvf_coop::guard::{Ctx, Reason, Verdict};
use nvf_play::armwrestle_coop::{ArmAction, MAX_TAP_RATE};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The most taps a running count may say in one match: the pull's whole length at the most a
/// hand taps, with the countdown as slack [design].
pub const ARM_TAPS_MAX: u32 = ((fnv_game::armwrestle::TIME_LIMIT + fnv_game::armwrestle::COUNTDOWN) * MAX_TAP_RATE) as u32;

/// How long a guest's seat is remembered without a word from it [design: it says so again
/// every 1.5 s while no match shows, and counts its taps twice a second while one does].
pub const SEAT_STALE: Duration = Duration::from_secs(10);

pub(super) struct ArmWrestle {
    open: Open,
    /// Guest -> (chair, when it was last heard).
    seated: Mutex<BTreeMap<u8, (u8, Instant)>>,
}

impl ArmWrestle {
    pub(super) fn new(open: Open) -> ArmWrestle {
        ArmWrestle { open, seated: Mutex::new(BTreeMap::new()) }
    }
}

impl GameRule for ArmWrestle {
    fn check(&self, ctx: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        if !self.open.extra_on() {
            return Verdict::Drop(Reason::Rule("arm wrestling: the extra co-op games are off"));
        }
        let Some(a) = ArmAction::decode(blob) else { return Verdict::Drop(Reason::Rule("arm wrestling: unreadable")) };
        if self.open.arm_table() != Some(table) {
            return Verdict::Drop(Reason::Rule("arm wrestling: no such table"));
        }
        let mut seated = self.seated.lock().unwrap_or_else(|e| e.into_inner());
        seated.retain(|_, (_, at)| ctx.now.saturating_duration_since(*at) < SEAT_STALE);
        match a {
            ArmAction::Sit { side, strength } => {
                // A guest's Strength is a SPECIAL value: 1 to 10 [design].
                if !(1..=10).contains(&strength) {
                    return Verdict::Drop(Reason::Bounds);
                }
                if seated.iter().any(|(who, (s, _))| *who != from && *s == side) {
                    return Verdict::Drop(Reason::Rule("arm wrestling: that chair is taken"));
                }
                seated.insert(from, (side, ctx.now));
                Verdict::Accept
            }
            ArmAction::Taps { total, .. } => {
                let Some(held) = seated.get_mut(&from) else { return Verdict::Drop(Reason::Rule("arm wrestling: taps from nobody seated")) };
                if total > ARM_TAPS_MAX {
                    return Verdict::Drop(Reason::Bounds);
                }
                held.1 = ctx.now;
                Verdict::Accept
            }
            ArmAction::Npc => {
                let Some(held) = seated.get_mut(&from) else { return Verdict::Drop(Reason::Rule("arm wrestling: a call from nobody seated")) };
                held.1 = ctx.now;
                Verdict::Accept
            }
            ArmAction::Leave => {
                if seated.remove(&from).is_none() {
                    return Verdict::Drop(Reason::Rule("arm wrestling: a leave from nobody seated"));
                }
                Verdict::Accept
            }
            ArmAction::View(_) => Verdict::Drop(Reason::Rule("arm wrestling: only the host sends the match")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::action::{Action, Actions, ANYONE};
    use nvf_coop::guard::{Rate, Rule, Subject};
    use nvf_play::armwrestle_coop::{ArmPhase, ArmSide, ArmView, Wrestler};
    use nvf_play::coop_tables::game;

    /// A table key for the tests (the game's is the saloon's cell, told by the game).
    const TABLE_KEY: u32 = 0x0010_0001;

    fn rules(extra: bool) -> Actions {
        let open = Open::default();
        open.set_extra(extra);
        open.set_arm_table(Some(TABLE_KEY));
        let mut a = Actions::default();
        a.register(game::ARMWRESTLE, Rate { burst: 20.0, per_sec: 14.0 }, Box::new(ArmWrestle::new(open)));
        a
    }

    fn check(acts: &Actions, from: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: game::ARMWRESTLE, from: ANYONE, table, blob }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: None, forms: None }, &Subject::Item(&item))
    }

    fn at(acts: &Actions, from: u8, a: ArmAction, now: Instant) -> Verdict {
        check(acts, from, TABLE_KEY, a.encode(), now)
    }

    fn sit(side: u8) -> ArmAction {
        ArmAction::Sit { side, strength: 5 }
    }

    #[test]
    fn the_game_is_dropped_while_the_extra_games_are_off() {
        let now = Instant::now();
        let off = Verdict::Drop(Reason::Rule("arm wrestling: the extra co-op games are off"));
        let acts = rules(false);
        for a in [sit(0), ArmAction::Taps { round: 1, total: 3 }, ArmAction::Leave, ArmAction::Npc] {
            assert_eq!(at(&acts, 1, a, now), off, "{a:?}");
        }
        assert_eq!(at(&rules(true), 1, sit(0), now), Verdict::Accept, "on: the same message is taken");
    }

    #[test]
    fn a_guest_says_only_what_a_chair_could() {
        let now = Instant::now();
        let acts = rules(true);
        assert_eq!(at(&acts, 1, sit(1), now), Verdict::Accept);
        assert_eq!(at(&acts, 1, ArmAction::Taps { round: 3, total: 0 }, now), Verdict::Accept);
        assert_eq!(at(&acts, 1, ArmAction::Taps { round: 3, total: ARM_TAPS_MAX }, now), Verdict::Accept);
        assert_eq!(at(&acts, 1, ArmAction::Taps { round: 1, total: ARM_TAPS_MAX + 1 }, now), Verdict::Drop(Reason::Bounds), "more taps than a match holds");
        assert_eq!(at(&acts, 1, ArmAction::Taps { round: 1, total: u32::MAX }, now), Verdict::Drop(Reason::Bounds));
        assert_eq!(at(&acts, 1, ArmAction::Npc, now), Verdict::Accept);
        // A chair past the second, a blob that does not read, and a table that is not its.
        let unread = Verdict::Drop(Reason::Rule("arm wrestling: unreadable"));
        assert_eq!(check(&acts, 1, TABLE_KEY, vec![0, 2, 5], now), unread);
        assert_eq!(check(&acts, 1, TABLE_KEY, vec![9], now), unread);
        assert_eq!(check(&acts, 1, TABLE_KEY, vec![], now), unread);
        assert_eq!(check(&acts, 1, 0x1234, ArmAction::Leave.encode(), now), Verdict::Drop(Reason::Rule("arm wrestling: no such table")));
        assert_eq!(at(&acts, 1, ArmAction::Leave, now), Verdict::Accept);
    }

    #[test]
    fn no_table_is_taken_before_the_host_is_at_one() {
        let open = Open::default();
        open.set_extra(true);
        let mut acts = Actions::default();
        acts.register(game::ARMWRESTLE, Rate { burst: 20.0, per_sec: 14.0 }, Box::new(ArmWrestle::new(open.clone())));
        let now = Instant::now();
        let none = Verdict::Drop(Reason::Rule("arm wrestling: no such table"));
        assert_eq!(at(&acts, 1, sit(0), now), none, "the host has told no table");
        open.set_arm_table(Some(TABLE_KEY));
        assert_eq!(at(&acts, 1, sit(0), now), Verdict::Accept, "its key is taken");
        open.set_arm_table(None);
        assert_eq!(at(&acts, 1, ArmAction::Leave, now), none, "the host left the saloon");
    }

    #[test]
    fn a_seat_says_a_strength_of_one_to_ten() {
        let now = Instant::now();
        let acts = rules(true);
        for strength in [0, 11, 255] {
            assert_eq!(at(&acts, 1, ArmAction::Sit { side: 0, strength }, now), Verdict::Drop(Reason::Bounds), "{strength}");
        }
        for strength in [1, 10] {
            assert_eq!(at(&acts, 1, ArmAction::Sit { side: 0, strength }, now), Verdict::Accept, "{strength}");
        }
    }

    #[test]
    fn taps_a_call_and_a_leave_come_only_from_the_seated() {
        let now = Instant::now();
        let acts = rules(true);
        let nobody = |what: &'static str| Verdict::Drop(Reason::Rule(what));
        assert_eq!(at(&acts, 2, ArmAction::Taps { round: 1, total: 4 }, now), nobody("arm wrestling: taps from nobody seated"));
        assert_eq!(at(&acts, 2, ArmAction::Npc, now), nobody("arm wrestling: a call from nobody seated"));
        assert_eq!(at(&acts, 2, ArmAction::Leave, now), nobody("arm wrestling: a leave from nobody seated"));
        assert_eq!(at(&acts, 2, sit(0), now), Verdict::Accept);
        assert_eq!(at(&acts, 2, ArmAction::Taps { round: 1, total: 4 }, now), Verdict::Accept);
        assert_eq!(at(&acts, 2, ArmAction::Leave, now), Verdict::Accept);
        assert_eq!(at(&acts, 2, ArmAction::Taps { round: 1, total: 5 }, now), nobody("arm wrestling: taps from nobody seated"), "up: no more taps");
    }

    #[test]
    fn a_chair_another_guest_holds_is_not_taken_until_it_goes_quiet() {
        let now = Instant::now();
        let acts = rules(true);
        let taken = Verdict::Drop(Reason::Rule("arm wrestling: that chair is taken"));
        assert_eq!(at(&acts, 1, sit(0), now), Verdict::Accept);
        assert_eq!(at(&acts, 2, sit(0), now), taken);
        assert_eq!(at(&acts, 2, sit(1), now), Verdict::Accept, "the other chair is free");
        assert_eq!(at(&acts, 1, sit(0), now), Verdict::Accept, "its own again");
        // Silent past SEAT_STALE (a guest that dropped), the chair is free again.
        let later = now + SEAT_STALE + Duration::from_secs(1);
        assert_eq!(at(&acts, 3, sit(0), later), Verdict::Accept);
    }

    #[test]
    fn only_the_host_sends_the_match() {
        let now = Instant::now();
        let acts = rules(true);
        let side = |who| ArmSide { who, taps: 4, strength: 5 };
        let v = ArmView { owner: 0, round: 1, meter: 0.1, phase: ArmPhase::Pulling(20.0), sides: [side(Wrestler::Player(0)), side(Wrestler::Player(1))] };
        assert_eq!(at(&acts, 1, sit(0), now), Verdict::Accept);
        assert_eq!(at(&acts, 1, ArmAction::View(v), now), Verdict::Drop(Reason::Rule("arm wrestling: only the host sends the match")));
    }

    #[test]
    fn a_flood_of_counts_is_dropped_at_the_rate() {
        let now = Instant::now();
        let acts = rules(true);
        assert_eq!(at(&acts, 1, sit(0), now), Verdict::Accept);
        let sent: Vec<Verdict> = (0..40).map(|_| at(&acts, 1, ArmAction::Taps { round: 1, total: 5 }, now)).collect();
        // The burst is 20, the seat's word took one of them.
        assert_eq!(sent.iter().filter(|v| **v == Verdict::Accept).count(), 19);
        assert_eq!(sent[39], Verdict::Drop(Reason::Rate));
    }

    #[test]
    fn a_hand_taps_this_many_in_a_match() {
        assert_eq!(ARM_TAPS_MAX, 528);
    }
}
