//! The host's checks on a guest's drinking contest messages (`nvf_play::drink_coop`, game byte
//! `nvf_play::coop_tables::game::DRINK`), judged before the host's game sees them
//! (`social::host_rules` registers [`Drink`]).
//!
//! What the host lets through [design]: only while its Extra co-op games are on, and then what
//! [`nvf_play::drink_coop::Registry`] says of the contests it saw begin (its module notes: a
//! nonce under the guest's own id, a bottle the game made, answers to the inviter, a start
//! naming those who said yes, steering and getting up only from a seated drinker, snaps and the
//! end only from the inviter). The registry is one for the process; [`note_own`] tells it
//! the host's own messages as `social::pump` sends them, so a contest the host started is
//! known before any answer to it can come back.

use super::social::Open;
use bevy::prelude::*;
use nvf_coop::action::GameRule;
use nvf_coop::guard::{Ctx, Reason, Verdict};
use nvf_play::coop_tables::{game, Tables};
use nvf_play::drink_coop::Registry;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// The registry every host's rule and [`note_own`] share.
fn shared() -> Arc<Mutex<Registry>> {
    static REGISTRY: OnceLock<Arc<Mutex<Registry>>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default).clone()
}

/// Seconds on the registry's clock: since the first time anything asked.
fn secs(now: Instant) -> f64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    now.saturating_duration_since(*EPOCH.get_or_init(Instant::now)).as_secs_f64()
}

pub(super) struct Drink {
    open: Open,
    registry: Arc<Mutex<Registry>>,
}

impl Drink {
    pub(super) fn new(open: Open) -> Drink {
        Drink { open, registry: shared() }
    }
}

impl GameRule for Drink {
    fn check(&self, ctx: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        match registry.check(from, table, blob, secs(ctx.now), self.open.extra_on()) {
            Ok(()) => Verdict::Accept,
            Err(why) => {
                info!("co-op: player {from}'s drinking contest message is dropped: {why}");
                Verdict::Drop(Reason::Rule(why))
            }
        }
    }
}

/// The host's own drinking messages, noted as they go out. `social::pump` calls it on the
/// very list it is about to send: as a system of its own, ordered only before the pump, it
/// could run ahead of the contest's systems, and an invitation queued after it in the same
/// frame went out unknown to the registry, whose check then dropped every answer to it.
pub(super) fn note_own(tables: &Tables) {
    note_own_in(&shared(), tables, secs(Instant::now()));
}

fn note_own_in(registry: &Mutex<Registry>, tables: &Tables, now: f64) {
    if !tables.on || !tables.host || tables.actions_out.iter().all(|(_, g, _)| *g != game::DRINK) {
        return;
    }
    let me = tables.me.unwrap_or(0);
    let mut registry = registry.lock().unwrap_or_else(|e| e.into_inner());
    for (_, _, blob) in tables.actions_out.iter().filter(|(_, g, _)| *g == game::DRINK) {
        registry.note_own(me, blob, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::action::{Action, Actions, ANYONE};
    use nvf_coop::guard::{Rate, Rule, Subject};
    use nvf_play::drink_coop::{nonce_for, Msg};
    use std::time::Duration;

    const BOTTLE: u32 = 0xFF7F_A102;

    fn rules(open: &Open) -> (Actions, Arc<Mutex<Registry>>) {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let mut a = Actions::default();
        a.register(game::DRINK, Rate { burst: 30.0, per_sec: 20.0 }, Box::new(Drink { open: open.clone(), registry: registry.clone() }));
        (a, registry)
    }

    fn check(acts: &Actions, from: u8, table: u32, m: &Msg, now: Instant) -> Verdict {
        let item = Action { game: game::DRINK, from: ANYONE, table, blob: m.encode() }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: None, forms: None }, &Subject::Item(&item))
    }

    #[test]
    fn an_answer_to_an_invitation_queued_in_the_same_frame_is_taken() {
        let open = Open::default();
        open.set_extra(true);
        let (acts, registry) = rules(&open);
        let now = Instant::now();
        let invite = Msg::Invite { nonce: nonce_for(0, 1), bottle: BOTTLE, stake: 0 };
        let answer = Msg::Answer { nonce: nonce_for(0, 1), yes: true, caps: 0, endurance: 5 };
        // Unknown to the registry, the answer is dropped: what the host did when its
        // invitation went out unnoted.
        assert_eq!(check(&acts, 2, 0, &answer, now), Verdict::Drop(Reason::Rule("drink: no such contest")));
        // The contest queues its invitation; the pump notes the list it sends, whatever ran
        // before it this frame.
        let mut tables = Tables::default();
        (tables.on, tables.host, tables.me) = (true, true, Some(0));
        tables.actions_out.push((game::EVERYONE, game::DRINK, invite.encode()));
        note_own_in(&registry, &tables, secs(now));
        assert_eq!(check(&acts, 2, 0, &answer, now), Verdict::Accept);
        // A guest's game notes nothing: only the host judges.
        let fresh = Arc::new(Mutex::new(Registry::default()));
        tables.host = false;
        note_own_in(&fresh, &tables, secs(now));
        assert_eq!(fresh.lock().unwrap().open(), 0);
    }

    #[test]
    fn nothing_of_the_game_is_taken_with_the_extra_games_off() {
        let open = Open::default();
        let (acts, registry) = rules(&open);
        let now = Instant::now();
        let invite = Msg::Invite { nonce: nonce_for(1, 1), bottle: BOTTLE, stake: 0 };
        assert_eq!(check(&acts, 1, game::EVERYONE, &invite, now), Verdict::Drop(Reason::Rule("drink: the extra co-op games are off")), "off by default");
        assert_eq!(registry.lock().unwrap().open(), 0);
        open.set_extra(true);
        assert_eq!(check(&acts, 1, game::EVERYONE, &invite, now + Duration::from_secs(2)), Verdict::Accept);
        open.set_extra(false);
        let answer = Msg::Answer { nonce: nonce_for(1, 1), yes: true, caps: 10, endurance: 5 };
        assert_eq!(check(&acts, 2, 1, &answer, now + Duration::from_secs(3)), Verdict::Drop(Reason::Rule("drink: the extra co-op games are off")), "turned off again: dropped");
    }

    #[test]
    fn a_guest_is_heard_only_in_a_contest_the_host_saw_and_it_is_seated_in() {
        let open = Open::default();
        open.set_extra(true);
        let (acts, registry) = rules(&open);
        let now = Instant::now();
        let n = nonce_for(0, 1);
        let steer = Msg::Steer { nonce: n, tick: 4, steer: [3, 3] };
        assert!(matches!(check(&acts, 2, 0, &steer, now), Verdict::Drop(_)), "no such contest yet");
        // The host's own invitation, noted as it went out, and guest 2's yes.
        registry.lock().unwrap().note_own(0, &Msg::Invite { nonce: n, bottle: BOTTLE, stake: 0 }.encode(), 0.0);
        assert_eq!(check(&acts, 2, 0, &Msg::Answer { nonce: n, yes: true, caps: 0, endurance: 5 }, now), Verdict::Accept);
        assert!(matches!(check(&acts, 2, 0, &steer, now), Verdict::Drop(_)), "not started yet");
        registry.lock().unwrap().note_own(0, &Msg::Start { nonce: n, bottle: BOTTLE, seed: 1, stake: 0, drinkers: vec![(0, 5), (2, 5)] }.encode(), 1.0);
        assert_eq!(check(&acts, 2, 0, &steer, now), Verdict::Accept, "guest 2 is seated");
        assert!(matches!(check(&acts, 3, 0, &steer, now), Verdict::Drop(_)), "guest 3 is not");
        assert!(matches!(check(&acts, 2, 0, &Msg::Over { nonce: n, winner: Some(2) }, now), Verdict::Drop(_)), "a guest does not end it");
    }

    #[test]
    fn the_rate_is_kept_per_guest() {
        let open = Open::default();
        open.set_extra(true);
        let (acts, _) = rules(&open);
        let now = Instant::now();
        let n = nonce_for(2, 1);
        let leave = Msg::Leave { nonce: n };
        let dropped = (0..40).filter(|_| matches!(check(&acts, 2, 1, &leave, now), Verdict::Drop(Reason::Rate))).count();
        assert!(dropped >= 5, "a burst past the rate is dropped as such");
    }
}
