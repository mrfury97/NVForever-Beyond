//! Unconscious actors (docs/spec-notes/unconscious.md §2): essential actors at zero
//! health and any actor whose Fatigue runs out are knocked out instead of dying, and get
//! up again; live actors knocked down (PushActorAway, explosions) lie down for a moment
//! the same way (§5).
//!
//! - A knockout ([`KnockOut`], `RefExtra::knocked_out`) has a cause and the game time it
//!   began. It is not SetUnconscious's flag (`RefExtra::unconscious`), which only
//!   scripts set and GetUnconscious reads [documented: GECK wiki GetUnconscious].
//! - Essential at zero health ([`Game::knock_out`] from `Game::hit`, the effects'
//!   health damage and KillActor): it keeps 1 health and does not die [documented:
//!   KillActor notes; design: what stays undone].
//! - Fatigue at zero ([`Game::fatigue_changed`], after any fatigue damage) [documented:
//!   GECK wiki Stats Tab - Creatures, "unconscious at zero"].
//! - Each frame ([`Game::tick_knockouts`]) fatigue returns at [`FATIGUE_RETURN`] a
//!   second, and the knocked out get up: fatigue knockouts after [`FATIGUE_DOWN`]
//!   seconds, fight or not, with their Fatigue whole; essential ones once no fight goes
//!   on within [`FIGHT_RADIUS`] of them (and at least [`ESSENTIAL_DOWN`] seconds), with
//!   health back to [`ESSENTIAL_UP_HEALTH`] of the maximum [owner rules 2026-10-17;
//!   design: the numbers, no setting in the data].
//! - **Getting up** is a stage of the knockout ([`KnockOut::rising`]): the actor still
//!   counts as knocked out — it does not move, fight or talk — until the engine has played
//!   its get-up clip ([`Game::finish_getting_up`]), or [`GETUP_MAX`] seconds for an
//!   actor nobody draws [owner rule 2026-10-17: NPCs do not move until their get-up
//!   animation is over].
//! - **Knockdowns** ([`Game::push_actor_away`], [`Game::knock_down`]) are knockouts
//!   with their own causes ([`Cause::Pushed`], [`Cause::KnockedDown`]) that last
//!   [`KNOCKDOWN_DOWN`] seconds; a push gives the body a velocity the engine takes
//!   ([`Game::take_shove`]).
//! - **Paralysis** ([`Cause::Paralyzed`], `crate::magic_archetypes`): down while a
//!   Paralysis effect lasts on the actor, the player too; GetKnockedState 1
//!   (docs/spec-notes/magic-archetypes.md §2).
//! - An actor flagged No Knockdowns and an Immobile creature are knocked down by nothing,
//!   and out neither by fatigue nor by paralysis ([`Game::knockout_flags_allow`], #7393).
//! - SetUnconscious holds a lying actor down until it is cleared (§5).
//! - The player is knocked down like anyone (§5.4) but never knocked out; enemies may
//!   still attack it while it lies (`Game::would_attack`).
//! - Each knockout and each getting up is an event ([`EventKind::KnockedOut`],
//!   [`EventKind::GotUp`]) for the engine (corner message, animations).

use crate::actor_values::FATIGUE;
use crate::combat::HEALTH;
use crate::functions::actor;
use crate::game::Game;
use crate::trace::EventKind;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};

/// Fatigue points that come back each second of game time [design].
pub const FATIGUE_RETURN: f64 = 10.0;
/// Seconds of game time an essential actor stays down at least [observed: RingoRef, made
/// essential and knocked out by KillActor with no fight about, lay 10.0 s and then got up
/// (GetAnimAction 13 for 2.2 s), AI observer campaign `functions_round` 2026-10-19,
/// docs/spec-notes/unconscious.md §2.10]; then until no fight goes on near it [owner rule
/// 2026-10-17].
pub const ESSENTIAL_DOWN: f64 = 10.0;
/// Game units around a knocked-out essential actor within which an actor in combat keeps
/// it down [design].
pub const FIGHT_RADIUS: f32 = 4096.0;
/// Seconds of game time a fatigue knockout lasts, fight or not [owner rule 2026-10-17;
/// design: a test value, the data has no setting for it].
pub const FATIGUE_DOWN: f64 = 30.0;
/// Seconds of game time the getting up lasts at most when the engine does not end it
/// sooner (an actor that is not drawn) [observed: GetAnimAction 13, the get-up, lasted
/// 2.41-2.53 s after RingoRef's pushes, AI observer campaign `knockdown_look` 2026-10-19,
/// docs/spec-notes/unconscious.md §5.5].
pub const GETUP_MAX: f64 = 2.5;
/// The share of its maximum health an essential actor gets up with, at least [design].
pub const ESSENTIAL_UP_HEALTH: f64 = 0.5;
/// Seconds of game time a knockdown (PushActorAway, an explosion) keeps an actor down,
/// from the push to the start of its get-up [observed: 2.38 s after four of five pushes
/// of RingoRef at forces 10 and 120, whatever the distance, as the player's
/// `PLAYER_KNOCKDOWN_DOWN`; 5.40 s after the fifth (force 40, the body against a wall),
/// campaign `knockdown_look` 2026-10-19, unconscious.md §5.5; explosions not measured].
pub const KNOCKDOWN_DOWN: f64 = 2.4;
/// Seconds the player lies knocked down before getting up: from the push until the
/// character is stood up for the get-up clip [observed: capture `kd_player_knockdown`
/// 2026-10-18, PushActorAway force 10, about 8 samples of 0.30 s in both views,
/// docs/spec-notes/unconscious.md §5.4].
pub const PLAYER_KNOCKDOWN_DOWN: f64 = 2.4;
/// Game units a second of the body's start velocity per point of PushActorAway's force
/// (the wiki calls it a "Havok force") [observed: RingoRef's reference flew 330-420
/// units/s at force 10 and 1,000-1,300 at force 40, campaign `knockdown_look`
/// 2026-10-19, unconscious.md §5.5].
pub const PUSH_SPEED: f32 = 30.0;
/// Seconds of game time a shove not yet taken waits on an actor killed since
/// ([`Game::take_shove`]): the engine takes it the frame it shows the death; an actor not
/// drawn loses it [design: chosen].
pub const DEAD_SHOVE_KEPT: f64 = 1.0;
/// The upward speed a push gives the body, game units a second, whatever the force (no
/// more than the push's own speed) [observed: the reference rose 42 units at force 10 and
/// 31 at force 40, 220-240 units/s at the start under the game's gravity; same campaign].
pub const PUSH_RISE: f32 = 220.0;
/// The upward share of an explosion's knockdown velocity [design].
pub const PUSH_LIFT: f32 = 0.25;
/// The master's Stimpak (`Stimpak`) [observed: FalloutNV.esm], what the player's Revive
/// Unconscious Companions tweak uses up.
pub const STIMPAK: FormId = FormId(0x0001_5169);

/// Why a companion could not be revived ([`Game::revive`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviveRefusal {
    /// Not a knocked-out companion (or the tweak is off).
    NotDown,
    /// The player carries no Stimpak.
    NoStimpak,
}

/// Why an actor is knocked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// An essential actor brought to zero health.
    Essential,
    /// Its Fatigue ran out.
    Fatigue,
    /// Knocked down by PushActorAway.
    Pushed,
    /// Knocked down by an explosion.
    KnockedDown,
    /// Paralysed by a Paralysis effect: down while one lasts on it
    /// (`crate::magic_archetypes`, docs/spec-notes/magic-archetypes.md §2).
    Paralyzed,
}

impl Cause {
    pub fn name(self) -> &'static str {
        match self {
            Cause::Essential => "essential",
            Cause::Fatigue => "fatigue",
            Cause::Pushed => "pushed",
            Cause::KnockedDown => "knocked_down",
            Cause::Paralyzed => "paralyzed",
        }
    }

    /// A knockdown: the actor is not out cold, only down for a moment.
    pub fn knockdown(self) -> bool {
        matches!(self, Cause::Pushed | Cause::KnockedDown)
    }

    /// Not out cold: a knockdown or a paralysis. The player can be laid down so; no KOed
    /// or Wake line, no Fatigue restored on getting up.
    pub fn awake(self) -> bool {
        self.knockdown() || self == Cause::Paralyzed
    }

    /// Which cause wins when a second one comes while the actor lies: essential over
    /// fatigue over a paralysis over a knockdown.
    fn rank(self) -> u8 {
        match self {
            Cause::Essential => 3,
            Cause::Fatigue => 2,
            Cause::Paralyzed => 1,
            Cause::Pushed | Cause::KnockedDown => 0,
        }
    }
}

/// What happened to a knocked-out actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Happened {
    /// It was knocked out.
    Down,
    /// Its time to get up came while a fight went on near it: it stays down (once a
    /// knockout).
    Held,
    /// It got up.
    Up,
}

/// A knockout or a getting up, for the engine ([`Game::take_knockout_news`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct News {
    pub actor: FormId,
    pub cause: Cause,
    pub what: Happened,
}

/// A knockout in progress.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KnockOut {
    pub cause: Cause,
    /// Game time ([`Game::time`]) it began.
    pub at: f64,
    /// The side the body lies on, as the engine saw it come to rest (IsFacingUp); `None`
    /// until then.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub facing_up: Option<bool>,
    /// Whether its left side faces up, as the engine saw the body come to rest
    /// (IsLeftUp, the quadrupeds' check); `None` until then.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub left_up: Option<bool>,
    /// A fight near it has held it down past its time (told once).
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub held: bool,
    /// Game time it began to get up: from then until [`Game::finish_getting_up`] it plays
    /// its get-up clip and still does not move.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub rising: Option<f64>,
    /// PushActorAway laid it down: GetKnockedState reads 0 until it is up, also when it
    /// is knocked out meanwhile, and the player can open its inventory [documented: GECK
    /// wiki GetKnockedState and PushActorAway notes].
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub pushed: bool,
    /// The velocity (game units a second, game space) its body is to be thrown with,
    /// until the engine takes it ([`Game::take_shove`]).
    #[serde(skip)]
    pub shove: Option<[f32; 3]>,
}

impl KnockOut {
    /// Lying down (not yet getting up).
    pub fn lying(&self) -> bool {
        self.rising.is_none()
    }
}

impl crate::game::RefExtra {
    /// Knocked out, or set unconscious by a script.
    pub fn out_cold(&self) -> bool {
        self.unconscious || self.knocked_out.is_some()
    }

    /// Dead or knocked out (a knockdown too): its body falls, and it is off any furniture
    /// it was on (#7043). Not SetUnconscious's flag alone, which lays nobody down: the
    /// scheduled sleepers (SCPT 0x00159A99) set it while lying in bed and stay there
    /// (docs/spec-notes/unconscious.md §5.1, §5.2 rule 6) [hypothesis, from those scripts].
    pub fn fallen(&self) -> bool {
        self.dead || self.knocked_out.is_some()
    }
}

impl Game<'_> {
    /// The actor's knockout, if it is knocked out.
    pub fn knockout(&self, r: FormId) -> Option<KnockOut> {
        self.extra.get(&r).and_then(|e| e.knocked_out)
    }

    /// Knocked out, or set unconscious by a script: it does not fight, talk or move.
    pub fn is_out_cold(&self, r: FormId) -> bool {
        self.extra.get(&r).is_some_and(|e| e.out_cold())
    }

    /// Whether `r` lets go of the furniture it uses or has kept: fallen
    /// ([`crate::game::RefExtra::fallen`]) or not present (disabled or deleted): what
    /// the AI (`fnv_ai`) lets go of its kept furniture on; the engine's seats follow the
    /// bodies it shows fallen (#7043).
    pub fn lets_go_of_furniture(&self, r: FormId) -> bool {
        !self.present(r) || self.extra.get(&r).is_some_and(|e| e.fallen())
    }

    /// Knock `r` out for `cause` (see the module notes). A stronger cause replaces the
    /// one it lies with (essential over fatigue over a knockdown; its time starts again);
    /// otherwise one already lying stays as it is. Returns whether it went down now.
    pub fn knock_out(&mut self, r: FormId, cause: Cause, by: Option<FormId>) -> bool {
        self.knock(r, cause, by, None)
    }

    fn knock(&mut self, r: FormId, cause: Cause, by: Option<FormId>, shove: Option<[f32; 3]>) -> bool {
        // The player is knocked down but never knocked out (§2.1, §5.4).
        if (r == FormId::PLAYER_REF && !cause.awake()) || self.is_dead(r) {
            // The player's tweak: a killing knockdown by the player still counts for the
            // challenges [design: docs/design/tweaks.md].
            if self.is_dead(r) && self.tweaks.lethal_knockdowns_count && by == Some(FormId::PLAYER_REF) && cause.knockdown() {
                self.challenge_knockdown(r);
            }
            return false;
        }
        let old = self.knockout(r);
        let replaces = match old {
            None => true,
            Some(k) if k.lying() => cause.rank() > k.cause.rank(),
            // Getting up and knocked again: down again, unless only tired again.
            Some(_) => cause != Cause::Fatigue,
        };
        let pushed = cause == Cause::Pushed || old.is_some_and(|k| k.pushed && k.lying());
        if !replaces {
            // Still lying: a push throws the body again and marks it pushed.
            if let Some(k) = self.extra.get_mut(&r).and_then(|e| e.knocked_out.as_mut()).filter(|k| k.lying()) {
                k.pushed |= pushed;
                k.shove = shove.or(k.shove);
            }
            return false;
        }
        let now = self.time;
        let facing_up = old.filter(|k| k.lying()).and_then(|k| k.facing_up);
        let left_up = old.filter(|k| k.lying()).and_then(|k| k.left_up);
        let e = self.extra.entry(r).or_default();
        e.knocked_out = Some(KnockOut { cause, at: now, facing_up, left_up, held: false, rising: None, pushed, shove });
        // Off the furniture it was on: GetSitting and its kin read 0 from now, and the seat
        // is free (#7043). The player's own use is the engine's, and the player is not
        // knocked down on furniture (`can_knock_down`).
        if r != FormId::PLAYER_REF {
            e.furniture = None;
        }
        // What it last detected reads Hidden at once, as SetUnconscious's does: the engine
        // stops measuring a body on the ground, and its last readings would otherwise
        // stand until they expire (#7361). Up again, its next measurement decides. The
        // player, only ever knocked down, keeps its own detections [design].
        if r != FormId::PLAYER_REF {
            self.forget_detected_by(r);
        }
        self.emit(EventKind::KnockedOut { actor: r, cause: cause.name() });
        // JIP's ragdoll handlers: knocked down, knocked out, out of fatigue or paralysed,
        // when the body was not already lying [documented: SetOnRagdollEventHandler;
        // hypothesis: a stronger cause on a body lying already is no new ragdoll].
        if !old.is_some_and(|k| k.lying()) {
            self.jip_event("ragdoll", Some(r), Vec::new());
        }
        self.knockout_news.push(News { actor: r, cause, what: Happened::Down });
        if !cause.awake() {
            self.combat_line(r, by, "KOed");
        } else if cause.knockdown() {
            // Knocked down but not out [documented: GECK wiki Combat Tab, KnockedBack].
            self.combat_line(r, by, "KnockedBack");
            if by == Some(FormId::PLAYER_REF) && r != FormId::PLAYER_REF {
                self.challenge_knockdown(r);
            }
        }
        if cause == Cause::Essential {
            // Essential knockout clears crippled limbs and the actor's active fight
            // immediately [observed: npc-behaviour-compare.md §16.5, essential_getup].
            // For a weapon hit that knocks out an essential neutral actor, the engine's
            // subsequent `attacked_by` call still records an assault grudge so the
            // victim can re-engage after waking [hypothesis: §16.5 tested DamageAV
            // without an attacker].
            for code in crate::actor_values::LIMB_CONDITIONS {
                if actor::damage(self, r, code) > 0.0 {
                    actor::restore(self, r, code, f64::MAX);
                }
            }
            self.clear_essential_knockout_combat(r);
        }
        true
    }

    /// Whether `r` is an actor that can be knocked down: alive, an NPC or creature
    /// without the "No Knockdowns" flag (its own record's, never a template's) and not an
    /// "Immobile" creature [documented: GECK wiki PushActorAway notes, Category:NPC
    /// Template Data]; the player too, unless on furniture or in a conversation [design:
    /// unconscious.md §5.4; six shipped PushActorAway calls throw the player, §5.1].
    pub fn can_knock_down(&self, r: FormId) -> bool {
        if self.is_dead(r) {
            return false;
        }
        if r == FormId::PLAYER_REF {
            // The player's tweak: never in god mode [design: docs/design/tweaks.md].
            if self.tweaks.no_knockdown_in_god_mode && self.toggles.god_mode {
                return false;
            }
            return self.furniture_use(r).is_none() && self.dialogue.is_none();
        }
        self.knockout_flags_allow(r)
    }

    /// Whether `r`'s base flags let it be knocked down or out: no "No Knockdowns" flag
    /// (its own record's, never a template's) and not an "Immobile" creature
    /// [documented: GECK wiki PushActorAway notes, Category:NPC Template Data]. A fatigue
    /// or Paralysis knockout follows them too: in the original a turret flagged Immobile,
    /// a turret flagged both and a creature flagged No Knockdowns stayed at
    /// GetKnockedState 0 through Fatigue -30 and through Paralysis 1, where a plain NPC
    /// went down [observed: #7393's 2026-12-11 capture, FNV 1.4.0.525]. An essential's
    /// knockout does not ask (not measured) (#7393).
    pub fn knockout_flags_allow(&self, r: FormId) -> bool {
        self.source_following(r, |_| false).is_some_and(|(id, d)| {
            let no_knockdowns = self.acbs_flag(id, d, crate::actor_values::acbs::NO_KNOCKDOWNS, |d| d.no_knockdowns);
            let immobile = &d.sig == b"CREA" && self.acbs_flag(id, d, crate::actor_values::acbs::IMMOBILE, |d| d.immobile);
            !no_knockdowns && !immobile
        })
    }

    /// `source.PushActorAway target force`: `target` is knocked down ([`Cause::Pushed`])
    /// and its body thrown away from `source` (towards it for a negative force), straight
    /// up without a source [documented: GECK wiki PushActorAway]; the speed is
    /// [`PUSH_SPEED`] per point of force, with [`PUSH_RISE`] upwards [observed]. Returns
    /// whether it was pushed (refused as [`Game::can_knock_down`] says).
    pub fn push_actor_away(&mut self, source: Option<FormId>, target: FormId, force: f64) -> bool {
        if !self.can_knock_down(target) {
            return false;
        }
        let speed = force as f32 * PUSH_SPEED;
        let to = self.world.get(target).ok().map(|s| s.pos);
        let from = source.filter(|&s| s != target).and_then(|s| self.world.get(s).ok().map(|s| s.pos));
        let away = from.zip(to).and_then(|(from, to)| {
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            let len = (dx * dx + dy * dy).sqrt();
            (len > 1e-3).then_some([dx / len, dy / len])
        });
        let shove = match away {
            Some([x, y]) => [x * speed, y * speed, PUSH_RISE.min(speed.abs())],
            None => [0.0, 0.0, speed.abs()],
        };
        self.knock(target, Cause::Pushed, source, Some(shove));
        true
    }

    /// An explosion knocked `r` down ([`Cause::KnockedDown`], GetKnockedState 2), its
    /// body thrown with `shove` (game units a second). Returns whether it went down.
    pub fn knock_down(&mut self, r: FormId, by: Option<FormId>, shove: [f32; 3]) -> bool {
        self.can_knock_down(r) && self.knock(r, Cause::KnockedDown, by, Some(shove))
    }

    /// The velocity a knockdown gave `r`'s body, once: the engine throws the ragdoll with
    /// it.
    pub fn take_shove(&mut self, r: FormId) -> Option<[f32; 3]> {
        self.extra.get_mut(&r).and_then(|e| e.knocked_out.as_mut()).and_then(|k| k.shove.take())
    }

    /// Take `amount` from `r`'s Fatigue as DamageAV does (an ammo effect's Fatigue Mod).
    pub fn damage_fatigue(&mut self, r: FormId, amount: f64) {
        crate::functions::actor::damage_fatigue(self, r, amount);
    }

    /// The actor's Fatigue was lowered: at 0 or less it is knocked out (cause fatigue),
    /// unless its flags spare it ([`Game::knockout_flags_allow`]).
    pub fn fatigue_changed(&mut self, r: FormId) {
        if self.knockout(r).is_some() || r == FormId::PLAYER_REF || self.is_dead(r) || !self.knockout_flags_allow(r) {
            return;
        }
        // Only actors have a Fatigue to run out of.
        if self.stats_def(r).is_none() {
            return;
        }
        if actor::actor_value(self, r, FATIGUE).is_ok_and(|v| v <= 0.0) {
            let by = self.extra.get(&r).and_then(|e| e.last_hit).and_then(|h| h.attacker);
            self.knock_out(r, Cause::Fatigue, by);
        }
    }

    /// The knockouts and getting up since the last call.
    pub fn take_knockout_news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.knockout_news)
    }

    /// The engine saw the knocked-out body come to rest on its back (`up`) or front.
    pub fn set_knocked_side(&mut self, r: FormId, up: bool) {
        if let Some(k) = self.extra.get_mut(&r).and_then(|e| e.knocked_out.as_mut()) {
            k.facing_up = Some(up);
        }
    }

    /// The engine saw the knocked-out body come to rest with its left side up (`up`) or
    /// its right side (IsLeftUp).
    pub fn set_knocked_left_up(&mut self, r: FormId, up: bool) {
        if let Some(k) = self.extra.get_mut(&r).and_then(|e| e.knocked_out.as_mut()) {
            k.left_up = Some(up);
        }
    }

    /// The engine finished playing the actor's get-up clip: the knockout is over and it
    /// may move again.
    pub fn finish_getting_up(&mut self, r: FormId) {
        if self.knockout(r).is_some_and(|k| !k.lying()) {
            self.end_knockout(r);
        }
    }

    /// The knockout ends at once (ResurrectActor): no event, nothing restored.
    pub fn end_knockout(&mut self, r: FormId) {
        if let Some(e) = self.extra.get_mut(&r) {
            e.knocked_out = None;
        }
    }

    /// Whether an actor in combat (not dead, not knocked out itself) stands within
    /// [`FIGHT_RADIUS`] of `r`, in the same interior or worldspace. The player fights
    /// when someone fights it, so its foes count.
    pub fn fight_near(&mut self, r: FormId) -> bool {
        let fighters: Vec<FormId> = self.awareness.actors.iter().filter(|(id, a)| **id != r && a.state.in_combat()).map(|(id, _)| *id).collect();
        let Some((cell, at)) = self.world.get(r).ok().map(|s| (s.cell, s.pos)) else { return false };
        let space = |g: &Game, c: Option<FormId>| c.map(|c| g.world.placed.world_of(c).unwrap_or(c));
        let mine = space(self, cell);
        let able: Vec<FormId> = fighters.into_iter().filter(|&f| !self.is_dead(f) && self.knockout(f).is_none()).collect();
        able.into_iter().any(|f| {
            let Some((c, p)) = self.world.get(f).ok().map(|s| (s.cell, s.pos)) else { return false };
            mine.is_some() && space(self, c) == mine && (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f32>().sqrt() <= FIGHT_RADIUS
        })
    }

    /// One frame of `dt` game seconds: fatigue returns, and the knocked out whose time
    /// has come begin to get up (see the module notes). Returns those who began to.
    pub fn tick_knockouts(&mut self, dt: f64) -> Vec<FormId> {
        self.extra.refresh_index();
        if !self.extra.index.fatigue_damaged.is_empty() {
            let tired: Vec<FormId> = self
                .extra.index
                .fatigue_damaged
                .iter()
                .copied()
                .filter(|r| self.extra.get(r).is_some_and(|e| e.av_damage.contains_key(&FATIGUE)))
                .collect();
            for r in tired {
                actor::restore(self, r, FATIGUE, FATIGUE_RETURN * dt);
            }
        }
        self.extra.refresh_index();
        if self.extra.index.knocked_out.is_empty() {
            return Vec::new();
        }
        let now = self.time;
        let down: Vec<(FormId, KnockOut)> = self
            .extra.index
            .knocked_out
            .iter()
            .copied()
            .filter_map(|r| self.extra.get(&r).and_then(|e| e.knocked_out).map(|k| (r, k)))
            .collect();
        let mut up = Vec::new();
        for (r, k) in down {
            if self.is_dead(r) {
                // Killed while down: it stays dead. A shove the engine has not taken yet
                // waits a moment for it: pushed and killed by the same script
                // (`PushActorAway` then `KillActor`), the body is thrown as it dies
                // (#2749) [design].
                if k.shove.is_none() || now - k.at >= DEAD_SHOVE_KEPT {
                    self.end_knockout(r);
                }
                continue;
            }
            if let Some(since) = k.rising {
                // Nobody ended its getting up (not drawn): over after its time.
                if now - since + 1e-9 >= GETUP_MAX {
                    self.end_knockout(r);
                }
                continue;
            }
            let rises = match k.cause {
                Cause::Fatigue => now - k.at + 1e-9 >= FATIGUE_DOWN,
                Cause::Essential => now - k.at + 1e-9 >= self.essential_down(r),
                Cause::Pushed | Cause::KnockedDown => now - k.at + 1e-9 >= if r == FormId::PLAYER_REF { PLAYER_KNOCKDOWN_DOWN } else { KNOCKDOWN_DOWN },
                // Down while a Paralysis effect lasts (`crate::magic_archetypes`).
                Cause::Paralyzed => !self.paralysis_holds(r),
            };
            // SetUnconscious holds a lying actor down until it is cleared [hypothesis:
            // the thugs that fake death, SCPT 0x00118A77, push their actor down, set it
            // unconscious and clear it only when hit].
            // A Paralysis effect holds it down whatever laid it down last (#1847).
            if !rises || self.paralysis_holds(r) || self.extra.get(&r).is_some_and(|e| e.unconscious) {
                continue;
            }
            if k.cause == Cause::Essential && self.fight_near(r) {
                if !k.held {
                    if let Some(k) = self.extra.get_mut(&r).and_then(|e| e.knocked_out.as_mut()) {
                        k.held = true;
                    }
                    self.knockout_news.push(News { actor: r, cause: k.cause, what: Happened::Held });
                }
                continue;
            }
            self.begin_getting_up(r, k);
            up.push(r);
        }
        up
    }

    /// `r`, lying knocked out as `k`, begins to get up now: its Fatigue whole after
    /// unconsciousness, an essential one's health back to [`ESSENTIAL_UP_HEALTH`], the
    /// events, and its Wake line.
    fn begin_getting_up(&mut self, r: FormId, k: KnockOut) {
        if !k.cause.awake() {
            actor::restore(self, r, FATIGUE, f64::MAX);
        }
        if k.cause == Cause::Essential {
            let max = actor::actor_value_base(self, r, HEALTH);
            let health = actor::actor_value(self, r, HEALTH).unwrap_or(max);
            let want = max * ESSENTIAL_UP_HEALTH;
            if health < want {
                actor::restore(self, r, HEALTH, want - health);
            }
        }
        let now = self.time;
        if let Some(k) = self.extra.get_mut(&r).and_then(|e| e.knocked_out.as_mut()) {
            k.rising = Some(now);
        }
        self.emit(EventKind::GotUp { actor: r, cause: k.cause.name() });
        self.knockout_news.push(News { actor: r, cause: k.cause, what: Happened::Up });
        // "Said when an actor wakes from unconsciousness" [documented: GECK wiki
        // Combat Tab, Wake; docs/spec-notes/combat-dialogue.md §5]; not after a
        // knockdown, which is no unconsciousness [design].
        if !k.cause.awake() {
            self.combat_line(r, None, "Wake");
        }
    }

    /// Whether the player may revive `r` under the Revive Unconscious Companions tweak:
    /// a companion knocked out at zero health, still lying [design: docs/design/tweaks.md].
    pub fn can_revive(&self, r: FormId) -> bool {
        self.tweaks.revive_companions && !self.is_dead(r) && self.is_teammate(r) && self.knockout(r).is_some_and(|k| k.cause == Cause::Essential && k.lying())
    }

    /// The player revives the knocked-out companion `r` with a Stimpak (the tweak): one
    /// is used up and `r` gets up at once, as when its time comes, whatever fight goes on
    /// [design: docs/design/tweaks.md].
    pub fn revive(&mut self, r: FormId) -> Result<(), ReviveRefusal> {
        if !self.can_revive(r) {
            return Err(ReviveRefusal::NotDown);
        }
        if self.world.item_count(FormId::PLAYER_REF, STIMPAK).unwrap_or(0) < 1 {
            return Err(ReviveRefusal::NoStimpak);
        }
        let _ = self.world.remove_item(FormId::PLAYER_REF, STIMPAK, 1);
        let Some(k) = self.knockout(r) else { return Err(ReviveRefusal::NotDown) };
        self.begin_getting_up(r, k);
        Ok(())
    }

    /// Revive every living teammate knocked out at zero health on cell change under the
    /// Revive Unconscious Companions tweak (`bReviveWhenChangingCells`, without consuming a
    /// Stimpak) [design: docs/design/tweaks.md]. Returns the revived companions' FormIDs.
    pub fn revive_companions_on_cell_change(&mut self) -> Vec<FormId> {
        if !self.tweaks.revive_companions || !self.tweaks.revive_on_cell_change {
            return Vec::new();
        }
        let down: Vec<(FormId, KnockOut)> = self
            .extra
            .iter()
            .filter_map(|(&r, e)| {
                let k = e.knocked_out?;
                (k.cause == Cause::Essential && k.lying() && self.is_teammate(r) && !self.is_dead(r)).then_some((r, k))
            })
            .collect();
        let mut revived = Vec::with_capacity(down.len());
        for (r, k) in down {
            self.begin_getting_up(r, k);
            revived.push(r);
        }
        revived
    }

    /// Seconds a knocked-out essential actor `r` lies at least: [`ESSENTIAL_DOWN`], or for
    /// a companion the time the Revive Unconscious Companions tweak sets (0 keeps ours).
    fn essential_down(&self, r: FormId) -> f64 {
        let t = f64::from(self.tweaks.revive_down_seconds);
        if self.tweaks.revive_companions && t > 0.0 && self.is_teammate(r) {
            t
        } else {
            ESSENTIAL_DOWN
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causes_have_names() {
        assert_eq!(Cause::Essential.name(), "essential");
        assert_eq!(Cause::Fatigue.name(), "fatigue");
        assert_eq!(Cause::Pushed.name(), "pushed");
        assert!(Cause::KnockedDown.knockdown() && !Cause::Essential.knockdown());
        assert!(Cause::Essential.rank() > Cause::Fatigue.rank() && Cause::Fatigue.rank() > Cause::Pushed.rank());
        assert!(Cause::Paralyzed.awake() && !Cause::Paralyzed.knockdown() && Cause::Paralyzed.rank() > Cause::Pushed.rank());
    }
}

#[cfg(test)]
#[path = "knocked_out_detector_tests.rs"]
mod knocked_out_detector_tests;
