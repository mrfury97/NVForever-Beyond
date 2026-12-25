//! Being fired at (#9602; docs/design/alert.md §4.1): a fighter with nobody left to fight
//! turns to the enemy that is shooting at it.
//!
//! An actor in Combat ignores every noise [documented: GECK wiki Category:Detection,
//! "Actors ignore the event if … they are already in Combat"], so the shots of an enemy it
//! has not detected leave nothing on its alert list. When its own target then died or got
//! away it went back to Normal, holstered its weapon and walked off under fire [observed:
//! player report R-LKH8ZT5D, Paladin Hoss in NVForever 0.10.1].
//!
//! The rule [design; observer check 9602-fired-at-when-the-target-dies]: each NPC's shot
//! notes whom its shooter fights ([`Game::note_shot`]). At a settle, an actor in a combat
//! state that detects no target of its own gets an alarm at each shooter that fired at it
//! within [`UNDER_FIRE_SECONDS`] and still fights it ([`Game::turn_to_shooters`]). With
//! something on its alert list it does not go back to Normal [documented: Combat → Normal
//! needs "nothing in my alert list"]; it searches for the shooter and fights it once it
//! detects it. One its records would leave alone it holds a grudge against, as if hit.
//!
//! The alarm is the fighter's own: it reaches nobody else, and an actor in Normal is left
//! to what it hears ([`Game::hear_event`]). The player's shots are not noted: how NPCs find
//! the player stays with detection.

use crate::awareness::{position, Cause, EventType, State, Timers};
use crate::game::Game;
use crate::provocation::{Grudge, Note, Why};
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// How long after a shot at it an actor counts as under fire [design: longer than the pause
/// for a reload].
pub const UNDER_FIRE_SECONDS: f64 = 10.0;

/// The alarm's size: above 0, so that the search goes to the shooter and not midway
/// (`fnv_ai::alert`, `search_centre`) [design].
const SHOOTER_ALARM_SIZE: f64 = 1.0;

/// The last shot of each shooter at each actor.
#[derive(Debug, Clone, Default)]
pub(crate) struct UnderFire {
    /// (whom it was fired at, the shooter) → when, and where the shooter stood.
    shots: BTreeMap<(FormId, FormId), (f64, [f32; 3])>,
}

impl UnderFire {
    pub(crate) fn forget_older(&mut self, now: f64) {
        self.shots.retain(|_, (time, _)| now - *time < UNDER_FIRE_SECONDS);
    }

    /// The shots move `seconds` into the past, with the rest of the awareness's time stamps
    /// ([`crate::awareness::Awarenesses::age_kept`]): a shot from before a wait is old after it.
    pub(crate) fn age(&mut self, seconds: f64) {
        for (time, _) in self.shots.values_mut() {
            *time -= seconds;
        }
    }
}

impl Game<'_> {
    /// `shooter` fired its weapon: a shot at the actor it fights now. Not the player's
    /// (module notes), nor a shot of an actor that fights nobody.
    pub fn note_shot(&mut self, shooter: FormId) {
        let Some(target) = self.fights_now(shooter).filter(|&t| t != FormId::PLAYER_REF) else { return };
        let Some(at) = position(self, shooter) else { return };
        self.awareness.under_fire.shots.insert((target, shooter), (self.time, at));
    }

    /// Whom `foe` fights while it is in Combat, a target it has just lost sight of included
    /// ([`Game::combat_target_of`]); nobody while it only searches. Never the player's.
    fn fights_now(&self, foe: FormId) -> Option<FormId> {
        if foe == FormId::PLAYER_REF || self.awareness.state(foe) != State::Combat {
            return None;
        }
        self.combat_target_of(foe)
    }

    /// Whether an actor in Combat is fighting `actor` now.
    pub fn fought_by_someone(&self, actor: FormId) -> bool {
        self.awareness.actors.keys().any(|&foe| foe != actor && self.fights_now(foe) == Some(actor) && self.present(foe) && !self.is_dead(foe))
    }

    /// `actor`, in a combat state and detecting no target of its own, is alarmed about each
    /// enemy firing at it (module notes). Called for each actor while the awareness settles,
    /// after its dead and lost targets are forgotten and before its state changes.
    pub(crate) fn turn_to_shooters(&mut self, actor: FormId, t: &Timers) {
        if !self.awareness.get(actor).is_some_and(|a| a.state.in_combat() && a.combat_target().is_none()) || self.ai_off(actor) || self.knockout(actor).is_some() {
            return;
        }
        let from = (actor, FormId(0));
        let shooters: Vec<(FormId, [f32; 3])> =
            self.awareness.under_fire.shots.range(from..).take_while(|((at, _), _)| *at == actor).map(|((_, shooter), (_, place))| (*shooter, *place)).collect();
        let now = self.time;
        for (shooter, at) in shooters {
            if self.fights_now(shooter) != Some(actor) || !self.present(shooter) || self.is_dead(shooter) || self.knockout(shooter).is_some() {
                continue;
            }
            // An ally's or friend's shots are strays, as its hits are
            // (`Game::attacked_by_actor`).
            if !self.would_attack(actor, shooter) {
                if self.comrades(actor, shooter) || self.is_ghost(shooter) {
                    continue;
                }
                self.provocations.grudges.insert((actor, shooter), Grudge { why: Why::Assault, since: now });
                // As `Game::join_against_dangers` notes one gone for itself.
                self.provocations.notes.push(Note::Assists { helper: actor, victim: actor, attacker: shooter });
            }
            if let Some(a) = self.awareness.actors.get_mut(&actor) {
                a.alarm(shooter, at, SHOOTER_ALARM_SIZE, Cause::Event(EventType::Bullet), now, t);
            }
        }
    }
}
