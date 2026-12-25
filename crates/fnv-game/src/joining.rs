//! When the comrades of an actor that begins to fight a player join it (#9443, #9882).
//!
//! The original [observed: 2026-12-24, three Powder Gangers outdoors, one run each; times
//! from the start of the first one's fight]:
//! - **The player sneaking, in view of all three**: the others joined after 1 to 2 s, once
//!   they detected the player as well. With the first shot dead before that (after 0.4 s and
//!   1.4 s) they did not take the fight up, though they detected the player at that moment:
//!   the sneak word read `[DETECTED]`, then `[HIDDEN]` once they lost the player, and they
//!   attacked about 20 s and 60 s later in two runs, not within 40 s in the third. With it
//!   shot after they had joined (after 1.8 s and 5.8 s) they fought on to the end of the run,
//!   40 s or more, under `[DANGER]`.
//! - **The others behind a wall**, the player sneaking or standing: they joined after 2.2 and
//!   2.4 s without having detected the player, and had not after 5.9 s in another run. With
//!   the first dead before they joined (after 0.7, 1.5 and 5.9 s) they stayed out until one
//!   detected the player itself, 39 to 62 s later, and the word read `[HIDDEN]`, never
//!   `[CAUTION]`.
//! - **The player standing in the open**: all fought at once.
//!
//! The rule [design, the simplest that fits those runs]: a hostile in Normal that a comrade
//! calls to its fight with a player, or that half-notices the player or detects it sneaking
//! during that time, waits ([`Waiting`]) and neither searches nor fights, for [`JOIN_DELAY`]
//! with a view of the player and [`JOIN_DELAY_UNSEEN`] without.
//! - The comrade still fights at the end of the delay: the one waiting takes up what it
//!   detects, and one that was called and detects nothing goes into Combat with the player
//!   all the same, whom it knows to be where the comrade has it ([`Awareness::join`]). A
//!   comrade that only searches by then has it search.
//! - The comrade died, went down or calmed before that: nobody called it. It lets the player
//!   be until it has lost it (Hidden, no longer measured), or for [`Timers::alarm`] seconds
//!   [design: a bound, so nobody watches a target for good].
//! - It detects the player standing, hears a shot of its or is hurt by it: over at once.
//!
//! Indoors the same holds [observed: capture job `p53C_indoors_8021_9443`, 2026-12-24, #9892;
//! docs/spec-notes/combat-groups.md §5]. Not tried in the original: targets other than a
//! player (called at once, they search, as before).
//!
//! [`Awareness::join`]: crate::awareness::Awareness::join
//! [`Timers::alarm`]: crate::awareness::Timers::alarm

use crate::awareness::{Cause, State};
use crate::detection::{Band, Detection};
use crate::game::Game;
use fnv_sim::FormId;

/// Seconds of `Game::time` a comrade's fight with a player goes on before the others that
/// have a view of the player join [design: between the latest kill that left them out, 1.4 s, and the
/// earliest that did not, 1.8 s (observed, one run each; the module notes)]. No game
/// setting is known for it.
pub const JOIN_DELAY: f64 = 1.5;

/// The same for those without a view of the player [design: above the 1.5 s after which a
/// kill still left them out and below the 2.2 s after which one had joined (observed); the
/// original's is no one number, in another run they had not joined after 5.9 s].
pub const JOIN_DELAY_UNSEEN: f64 = 2.0;

/// An actor waiting to join a comrade's fight with a player (module notes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waiting {
    /// The comrade whose fight it is, and `Game::time` that fight began.
    pub by: FormId,
    pub since: f64,
    /// [`JOIN_DELAY`] or [`JOIN_DELAY_UNSEEN`].
    pub delay: f64,
    /// The comrade called it ([`Game::raise_alarms`]): whom about, and where that one was.
    pub called: Option<(FormId, [f32; 3])>,
}

impl Game<'_> {
    /// The comrade of `actor` that has fought `target` longest, and since when.
    fn first_to_fight(&self, actor: FormId, target: FormId) -> Option<(FormId, f64)> {
        let mut first: Option<(FormId, f64)> = None;
        for (&id, a) in &self.awareness.actors {
            // One that detected it in this round is about to fight it.
            let about_to = matches!(a.state, State::Normal | State::Alert);
            if id == actor || a.state == State::Lost || !a.targets.get(&target).is_some_and(|t| !about_to || t.band == Band::Detected) || !self.fights_on(id) || !self.comrades(actor, id) {
                continue;
            }
            let began = if about_to { self.time } else { a.combat_began.unwrap_or(a.since) };
            if first.is_none_or(|(_, t)| began < t) {
                first = Some((id, began));
            }
        }
        first
    }

    /// Whether the rule covers `target`: a player, the only target the trials had
    /// (a fighter crouched to fire sneaks too) [design].
    fn a_player(&self, target: FormId) -> bool {
        target == FormId::PLAYER_REF || self.is_coop_player(target)
    }

    /// Whether `who` can still fight: alive, up and here.
    fn fights_on(&self, who: FormId) -> bool {
        !self.is_dead(who) && !self.is_out_cold(who) && self.present(who)
    }

    /// `actor`, measuring `target`, waits for a comrade's fight with it instead of taking the
    /// measurement up (module notes). Called by [`Game::observe_threat`].
    pub(crate) fn waits_to_join(&mut self, actor: FormId, target: FormId, det: &Detection) -> bool {
        let key = (actor, target);
        let in_the_open = det.band == Band::Detected && !det.target_sneaking;
        if in_the_open || !self.a_player(target) || self.awareness.state(actor) != State::Normal || self.knows_of(actor, target) {
            // The wait is over, a comrade's call included: it is in the fight.
            if let Some(w) = self.awareness.waiting.remove(&key) {
                self.answer_call(actor, w, det.band == Band::Detected);
            }
            return false;
        }
        let kept = self.awareness.waiting.get(&key).copied();
        if kept.is_some_and(|w| self.still_fighting(w.by)) {
            return true;
        }
        if det.band == Band::Hidden {
            // It lost the target after its comrade's death: it starts afresh.
            self.awareness.waiting.remove(&key);
            return false;
        }
        match self.first_to_fight(actor, target) {
            Some((by, since)) if self.time - since < JOIN_DELAY => {
                self.awareness.waiting.insert(key, Waiting { by, since, delay: JOIN_DELAY, called: None });
                true
            }
            Some(_) => {
                self.awareness.waiting.remove(&key);
                false
            }
            None => kept.is_some(),
        }
    }

    fn still_fighting(&self, who: FormId) -> bool {
        self.fights_on(who) && self.awareness.state(who).in_combat()
    }

    /// `sender` calls `receiver` about `about`, fighting `foe` at `at`: whether that is a call
    /// to a fight with a player, which `receiver` waits with or joins, instead of being
    /// alarmed now (module notes).
    pub(crate) fn call_waits(&mut self, receiver: FormId, sender: FormId, foe: FormId, about: FormId, at: [f32; 3]) -> bool {
        if !self.a_player(foe) || self.awareness.state(receiver) != State::Normal || self.knows_of(receiver, foe) || self.no_combat_alert(receiver) {
            return false;
        }
        let has_view = self.detection.pairs.get(&(receiver, foe)).is_some_and(|(d, _)| d.clear || d.band != Band::Hidden);
        let delay = if has_view { JOIN_DELAY } else { JOIN_DELAY_UNSEEN };
        // The sender's fight, after its notice, starts the delay anew.
        let since = self.awareness.get(sender).map_or(self.time, |a| a.combat_began.unwrap_or(a.since));
        let w = Waiting { by: sender, since, delay, called: Some((about, at)) };
        if self.time - since >= delay {
            self.awareness.waiting.remove(&(receiver, foe));
            self.answer_call(receiver, w, false);
        } else {
            self.awareness.waiting.insert((receiver, foe), w);
        }
        true
    }

    /// The waits that are over ([`Game::raise_alarms`], once a round): the comrade fought on
    /// for the delay, or the bound after its death ran out.
    pub(crate) fn end_waits(&mut self) {
        let (now, bound) = (self.time, self.awareness_timers().alarm);
        for (key, w) in std::mem::take(&mut self.awareness.waiting) {
            let (actor, target) = key;
            if !self.fights_on(actor) || self.is_dead(target) {
                continue;
            }
            // The sums of round times, within a rounding error.
            let age = now - w.since + 1e-9;
            if self.still_fighting(w.by) {
                if age >= w.delay {
                    let detects = self.detection.pairs.get(&key).is_some_and(|(d, _)| d.band == Band::Detected);
                    self.answer_call(actor, w, detects);
                } else {
                    self.awareness.waiting.insert(key, w);
                }
            } else if age < bound && self.detection.pairs.contains_key(&key) {
                self.awareness.waiting.insert(key, Waiting { called: None, ..w });
            }
        }
    }

    /// The call `actor` waited with reaches it, if its comrade still fights. One that
    /// `detects` the player fights by that; another joins a comrade in Combat unseeing, and
    /// searches with one that only searches.
    fn answer_call(&mut self, actor: FormId, w: Waiting, detects: bool) {
        let Some((about, at)) = w.called.filter(|(about, _)| self.still_fighting(w.by) && !self.is_dead(*about)) else { return };
        // Where the comrade knows the foe to be by now.
        let at = self.awareness.get(w.by).and_then(|a| a.targets.get(&about)).map_or(at, |t| t.at);
        let (now, t) = (self.time, self.awareness_timers());
        let fight = self.awareness.state(w.by) == State::Combat && self.awareness.state(actor) != State::Combat;
        let a = self.awareness.actors.entry(actor).or_default();
        a.alarm(about, at, 0.0, Cause::Ally, now, &t);
        if fight && !detects {
            let change = a.join(actor, about, at, now);
            self.note_change(change);
        }
    }
}
