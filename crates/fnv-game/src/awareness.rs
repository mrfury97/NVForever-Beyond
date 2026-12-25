//! Detection states: what an actor does with what it perceives (docs/design/alert.md,
//! facts in docs/spec-notes/actor-behaviour.md §2.2–§2.3).
//!
//! Every actor is in one of four states [documented: GECK wiki Category:Detection]:
//! **Normal**, **Alert** (it has noticed something of an actor it would attack, but has
//! not detected it: it draws its weapon and searches), **Combat** (it detects an actor
//! it would attack) and **Lost** (it was fighting, and every target has gone undetected:
//! it searches like an alert actor). Alert, Combat and Lost are the combat states.
//!
//! What moves an actor between them:
//! - the detection values the engine measures (`crate::detection`), passed in through
//!   [`Game::observe_threat`] for each pair: a hostile above fSneakNoticedMin (−20) and
//!   at or below 0 (noticed: heard moving, glimpsed far away or in the dark) puts an
//!   **alarm** on the actor's alert list at the hostile's position; a hostile above 0
//!   (detected) goes on its **target list**;
//! - detection events (CreateDetectionEvent, impacts and explosions the engine raises,
//!   [`Game::queue_detection_event`]) that the actor hears ([`Game::hear_event`]), and
//!   being hurt by a hostile ([`Game::hurt_by`]): an alarm at where it happened;
//! - shots an enemy in Combat with it fires at it, once it detects nobody it fights
//!   (`crate::under_fire`, #9602): an alarm at the shooter;
//! - [`Game::lose_unmeasured`], in each round of the engine's measurements: a target
//!   whose pair is measured no more counts as hidden (#3390);
//! - [`Game::settle_awareness`], after each round of measurements: alarms and targets
//!   time out, and the state follows the documented transitions.
//!
//! Only actors the detector would attack count ([`Game::would_attack`]): what others do
//! is never a threat.
//!
//! [design, #2010] [`Timers::read`] reads detection timers from the load order, and again
//! after a game setting changes at run time ([`fnv_sim::World::settings_generation`], #7365);
//! Lost searches finish through [`Game::searched_once`], with a separate stall bound.

use crate::detection::{Band, Detection};
use crate::functions::actor::{actor_value, faction_relation, factions_of};
use crate::functions::{none, yes, Args, Ctx};
use crate::game::{event, Game};
use crate::package::flags;
use fnv_script::vm::Value;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const AGGRESSION: u16 = crate::actor_values::AGGRESSION;

/// How far from a player outdoors an actor in no cell may stand and still fight it
/// (`Game::fight_reaches_player`): two exterior cells of 4,096 units, the least reach of
/// the 5×5 loaded cells around the player's cell ([`Game::cells_around`]) [hypothesis:
/// the uGridsToLoad default of 5].
pub const CELLESS_FIGHT_REACH: f32 = 2.0 * 4096.0;

/// An actor's detection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub enum State {
    #[default]
    Normal,
    Alert,
    Combat,
    Lost,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Normal => "Normal",
            State::Alert => "Alert",
            State::Combat => "Combat",
            State::Lost => "Lost",
        }
    }

    /// Alert, Combat and Lost are combat states [documented: Category:Detection].
    pub fn in_combat(self) -> bool {
        self != State::Normal
    }

    /// The actor searches: Alert and Lost [documented: "Alert and Lost actors search …
    /// if their package allows"].
    pub fn searching(self) -> bool {
        matches!(self, State::Alert | State::Lost)
    }

    /// The Detection topic said on the change from `self` to `to`, named
    /// `<From>To<To>` [documented: GECK wiki Detection Tab]; `None` for changes that have
    /// no topic.
    pub fn topic_to(self, to: State) -> Option<&'static str> {
        Some(match (self, to) {
            (State::Normal, State::Alert) => "NormalToAlert",
            (State::Normal, State::Combat) => "NormalToCombat",
            (State::Alert, State::Combat) => "AlertToCombat",
            (State::Alert, State::Normal) => "AlertToNormal",
            (State::Combat, State::Normal) => "CombatToNormal",
            (State::Combat, State::Lost) => "CombatToLost",
            (State::Lost, State::Combat) => "LostToCombat",
            (State::Lost, State::Normal) => "LostToNormal",
            _ => return None,
        })
    }

    /// The topic said now and then while in this state [documented: Detection Tab,
    /// AlertIdle "while … searching for a target they have never detected", LostIdle for
    /// one they have lost].
    pub fn idle_topic(self) -> Option<&'static str> {
        match self {
            State::Alert => Some("AlertIdle"),
            State::Lost => Some("LostIdle"),
            _ => None,
        }
    }
}

/// CreateDetectionEvent's event types [documented: GECK wiki CreateDetectionEvent].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EventType {
    Bullet,
    Beam,
    Explosion,
    Generic,
}

impl EventType {
    pub fn from_code(c: i64) -> EventType {
        match c {
            0 => EventType::Bullet,
            1 => EventType::Beam,
            2 => EventType::Explosion,
            _ => EventType::Generic,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            EventType::Bullet => "bullet",
            EventType::Beam => "beam",
            EventType::Explosion => "explosion",
            EventType::Generic => "generic",
        }
    }
}

/// Why an alarm is on an actor's alert list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    /// A hostile it noticed (above −20, not detected).
    Noticed,
    /// A detection event it heard.
    Event(EventType),
    /// A hostile hurt it.
    Hurt,
    /// A target it was fighting went undetected: where it was last known to be.
    LostTarget,
    /// An ally it saw fighting is fighting this one (assistance, `crate::provocation`).
    Ally,
}

impl Cause {
    pub fn describe(self) -> String {
        match self {
            Cause::Noticed => "noticed".into(),
            Cause::Event(t) => format!("heard a {} event", t.name()),
            Cause::Hurt => "was hurt".into(),
            Cause::LostTarget => "lost sight".into(),
            Cause::Ally => "saw an ally fight".into(),
        }
    }
}

/// An entry of an actor's alert list: something of `owner` happened at `at`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Alarm {
    pub owner: FormId,
    /// Game space.
    pub at: [f32; 3],
    /// The detection value it was noticed with (the event's "size").
    pub size: f64,
    pub cause: Cause,
    /// `Game::time` it was raised, last refreshed, and runs out.
    pub raised: f64,
    pub refreshed: f64,
    pub expires: f64,
    /// Raised or refreshed by a direct `Band::Noticed` measurement (`Awareness::observe`),
    /// eligible for the never-detected Alert quick-drop (#5581). Unmeasured `Cause::Noticed`
    /// alarms (e.g. bystander danger-assist in `provocation.rs`) keep this false so they
    /// stay on [`Timers::alarm`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quick_drop: bool,
    /// When `owner` first became unnoticed (`Band::Hidden` or unmeasured) while a
    /// `quick_drop` alarm was active; cleared whenever `owner` is noticed again.
    /// Drives the never-detected Alert quick-drop ([`Timers::search_hidden_remove`]
    /// within [`Timers::search_hidden_max`], #5581).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_since: Option<f64>,
}

/// An entry of an actor's target list.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Target {
    /// The band and value of the latest measurement.
    pub band: Band,
    pub value: f64,
    /// Where it was last measured (game space).
    pub at: [f32; 3],
    /// When it was last detected (`Game::time`); `None`: never (put on the list by an
    /// event it made).
    pub detected: Option<f64>,
    /// Since when it has been hidden (at or below −20): the timer that takes it off the
    /// list.
    pub hidden_since: Option<f64>,
}

/// Detection timers, seconds of `Game::time` [design, #2010: setting-to-timer mapping;
/// observed defaults: issue #2010 capture, docs/spec-notes/npc-behaviour-compare.md §15.6].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timers {
    /// An alarm (noticed, hurt, an ally's call, an event heard) runs out this long after
    /// refresh [design: existing Alert policy]. fDetectionEventExpireTime is not read for
    /// it: by its name it is how long an event itself can be heard, and ours are heard in
    /// the round they are raised [hypothesis: the setting's name]; a 10 s alarm sent a
    /// camp's alarmer back to Normal before the party it called had searched (smoke
    /// `group-search`, #2010).
    pub alarm: f64,
    /// fCombatTargetLostRemoveTime; does not interrupt a Lost search [design, #2010].
    pub forget_target: f64,
    /// fCombatDetectionLostTime: no target detected for this long enters Lost
    /// [design, #2010; documented: GECK wiki Combat Search, a GameSetting delay].
    pub lost: f64,
    /// fCombatSearchTargetHiddenRemoveTime (built-in default 10.0 s): in Alert, a
    /// never-detected target that becomes unnoticed (`Band::Hidden`) and stays unnoticed
    /// for this long within [`Self::search_hidden_max`] of Alert starting
    /// (`Awareness::since`) drops its measured `Cause::Noticed` alarm early [documented:
    /// GECK wiki Combat Search; observed: #5581, alert_quick_drop_10 (10.36 s) vs
    /// alert_quick_drop_3 (4.20 s)].
    pub search_hidden_remove: f64,
    /// fCombatSearchTargetHiddenMaxTime (built-in default 20.0 s): the initial window of
    /// an Alert search (from `Awareness::since`) during which [`Self::search_hidden_remove`]
    /// may end the search early [documented: GECK wiki Combat Search; observed default:
    /// npc-behaviour-compare.md §16.1].
    pub search_hidden_max: f64,
    /// AlertIdle and LostIdle are said every this many seconds, a random time between the
    /// two [documented: Detection Tab, fCombatDetectionDialogueIdleMin/MaxElapsedTime;
    /// the defaults are FalloutNV.esm's values, observed 2026-10-11].
    pub idle_bark: (f64, f64),
    /// After an actor says a Detection line of one kind ([`bark_kind`]), neither it nor
    /// a member of its group ([`Game::bark_mates`]) within [`BARK_GROUP_RADIUS`] says one
    /// of the same kind for this many seconds [owner request 2026-10-11: "if an enemy in
    /// a group says a line … all the others don't shout the same line type"; design:
    /// the length is the longer idle-bark wait, fCombatDetectionDialogueIdleMaxElapsedTime,
    /// 15 s in FalloutNV.esm].
    pub bark_cooldown: f64,
}

impl Default for Timers {
    fn default() -> Timers {
        Timers {
            alarm: 20.0,
            forget_target: 30.0,
            lost: 15.0,
            search_hidden_remove: 10.0,
            search_hidden_max: 20.0,
            idle_bark: (5.0, 15.0),
            bark_cooldown: 15.0,
        }
    }
}

impl Timers {
    /// [design, #2010] Defaults overridden by the load order's game settings.
    pub fn read(g: &Game) -> Timers {
        let d = Timers::default();
        let s = |name: &str, v: f64| crate::combat::setting(g, name, v);
        let idle_bark = (s("fCombatDetectionDialogueIdleMinElapsedTime", d.idle_bark.0), s("fCombatDetectionDialogueIdleMaxElapsedTime", d.idle_bark.1));
        Timers {
            lost: s("fCombatDetectionLostTime", d.lost),
            forget_target: s("fCombatTargetLostRemoveTime", d.forget_target),
            search_hidden_remove: s("fCombatSearchTargetHiddenRemoveTime", d.search_hidden_remove),
            search_hidden_max: s("fCombatSearchTargetHiddenMaxTime", d.search_hidden_max),
            idle_bark,
            bark_cooldown: idle_bark.1.max(idle_bark.0),
            ..d
        }
    }
}

/// A Lost search without a completed share for this many seconds may expire
/// [design, #2010: safety for unavailable navigation/AI; not an original-game timer].
pub const LOST_SEARCH_STALL_SECONDS: f64 = 300.0;

/// Members of a group within this many game units of a Detection line's speaker do not
/// say a line of the same kind while its cooldown lasts [design: one exterior cell's
/// width, about the spread of a camp such as the Fiends' around Cook-Cook].
pub const BARK_GROUP_RADIUS: f32 = 4096.0;

/// The kind of a Detection topic, for the group cooldown: the three topics an actor says
/// on starting to fight (NormalToCombat, AlertToCombat, LostToCombat) are one kind, as
/// are the three on giving up (AlertToNormal, CombatToNormal, LostToNormal) and the two
/// idles (AlertIdle, LostIdle); NormalToAlert and CombatToLost are kinds of their own
/// [design: lines of one kind say the same thing].
pub fn bark_kind(topic: &'static str) -> &'static str {
    match topic {
        "NormalToCombat" | "AlertToCombat" | "LostToCombat" => "to combat",
        "AlertToNormal" | "CombatToNormal" | "LostToNormal" => "to normal",
        "AlertIdle" | "LostIdle" => "idle",
        t => t,
    }
}

/// Who of `said` (the lines said within the cooldown) holds back a line of `kind` by an
/// actor standing at `at`: the first that said a line of that kind within
/// [`BARK_GROUP_RADIUS`] of it and is of its group (`mates`, the actor itself included).
pub fn held_back_by(said: &[Said], kind: &str, at: Option<[f32; 3]>, mates: impl Fn(FormId) -> bool) -> Option<FormId> {
    let near = |s: &Said| at.is_none_or(|a| (a[0] - s.at[0]).hypot(a[1] - s.at[1]) <= BARK_GROUP_RADIUS);
    said.iter().find(|s| s.kind == kind && near(s) && mates(s.speaker)).map(|s| s.speaker)
}

/// A Detection line said: when, by whom, where, of what kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Said {
    pub kind: &'static str,
    pub speaker: FormId,
    pub at: [f32; 3],
    pub time: f64,
}

/// One actor's detection state, alert list and target list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Awareness {
    pub state: State,
    /// `Game::time` the state began.
    pub since: f64,
    pub alarms: Vec<Alarm>,
    pub targets: BTreeMap<FormId, Target>,
    /// When the next AlertIdle or LostIdle is due.
    pub next_idle_bark: Option<f64>,
    /// The target it fought last ([`Awareness::combat_target`] keeps it), remembered while
    /// it is out of sight, and since when it has fought it.
    pub fighting: Option<FormId>,
    pub fighting_since: f64,
    /// Within [`TARGET_COMMIT`] of turning to `fighting`: it keeps it while it detects it,
    /// unless another is much nearer ([`Awareness::settle`] sets it).
    pub committed: bool,
    /// Where it stood at its latest measurement (game space), for the commitment.
    pub at: Option<[f32; 3]>,
    /// When a member of its combat group last detected each of its targets
    /// ([`Game::share_sightings`]): a target a mate still detects is neither lost nor
    /// forgotten (docs/spec-notes/combat-groups.md §3).
    #[serde(default)]
    pub shared: BTreeMap<FormId, f64>,
    /// `Game::time` it went into Combat from Normal or Alert (not back from Lost): a
    /// fighter stands on its heading a moment before it turns to its target
    /// (`fnv_ai::alert::COMBAT_REACTION_SECONDS`, docs/spec-notes/actors.md §8.9).
    #[serde(default)]
    pub combat_began: Option<f64>,
    /// The player's Hostiles Prioritize Player tweak: it fights the player, while it
    /// detects it, over the companion it would have chosen ([`Game::prefer_player`]), and
    /// the companion that roll was made for (one roll each) [design: docs/design/tweaks.md].
    #[serde(default)]
    pub prefer_player: bool,
    #[serde(default)]
    pub rolled_for: Option<FormId>,
    /// Targets a script's StartCombat gave it that the engine has not measured since:
    /// not being measured yet does not hide them (see [`Awareness::lose_unmeasured`]).
    /// A knockout can remove the active target while the order still awaits detection.
    /// Saved as `GameSnapshot::scripted_combat`.
    #[serde(skip)]
    pub scripted: BTreeSet<FormId>,
    /// In Combat, the targets it detected within [`TARGET_HOLD`] at its last settle: it
    /// still knows of them when a measurement no longer has them Detected
    /// ([`Awareness::combat_target`], #9215). One it is no longer measured against is not
    /// among them ([`Awareness::lose_unmeasured`]).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub held: BTreeSet<FormId>,
    /// The hostiles in its plain view at their latest measurement (a clear line, within its
    /// field of view), detected or not ([`Awareness::perceives`], #9213).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub in_sight: BTreeSet<FormId>,
}

/// How long an actor that runs out of a fight a script gave it is in that fight
/// ([`Game::combat_blocks`]) [observed: about 0.1 s, the Silver Rush intro's customer, #9901].
const SCRIPTED_RUNAWAY_SECONDS: f64 = 0.1;

/// The detection value StartCombat gives its target, until it is measured
/// ([`Game::start_combat`]) [engineering choice].
const STARTED_VALUE: f64 = 100.0;

/// A fighter that detects no target now still knows of the one it fights for this many
/// seconds after it last detected it ([`Awareness::combat_target`]): it turns back to where
/// it last knew it to be. The state still goes by detection alone: Lost comes
/// [`Timers::lost`] after the last detection, as before. So do sneak attacks and the sneak
/// word ([`Game::fighting_target_of`])
/// [design, #9215: the band of the latest measurement alone made a fighter that turned
/// towards cover forget a sneaking player 270 units behind it within a quarter of a second
/// (player report R-QQ6LZA5M); the length: in the original most stretches in which a
/// fighter kept the player as its combat target without detecting it were under 10 s
/// (observed: npc-behaviour-compare.md §11), what a hit is then is observer check
/// 9215-fighter-that-turns-its-back].
pub const TARGET_HOLD: f64 = 10.0;

/// A fighter keeps its target while it detects it, unless another detected one is more
/// than this above it in detection value [design: owner 2026-10-16, NCR troopers
/// fighting Fiends turned between targets, the highest of values that change at every
/// measurement, every half second].
pub const TARGET_KEEP_MARGIN: f64 = 50.0;

/// For this many seconds after turning to a target a fighter keeps it while it detects
/// it, whatever the others' values; it turns earlier only when the target dies, goes or
/// is out of sight [design: owner 2026-10-19, fighters with several enemies "flicker
/// between targets"; a target switch cooldown of about 5 seconds], or when another is
/// nearer than [`TARGET_COMMIT_NEARER`] of its target's distance.
pub const TARGET_COMMIT: f64 = 5.0;

/// A fighter committed to a target turns to another nearer than this share of its
/// target's distance [design: with the commitment alone, NCR troopers kept firing at
/// Fiends 2,000 units off while melee Fiends charged them, took no cover and lost the
/// battle (smoke battle-ncr-fiends and combat-cover, merge run of PR #470, 2026-10-19);
/// detection value grows as the square of nearness, so the margin let them turn].
pub const TARGET_COMMIT_NEARER: f32 = 0.5;

/// A change of state, for the engine's log and the tools.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    pub actor: FormId,
    pub from: State,
    pub to: State,
    pub time: f64,
    /// Whom and what it is about: the target detected, the alarm's owner and cause.
    pub about: Option<FormId>,
    pub cause: Option<Cause>,
    pub at: Option<[f32; 3]>,
    pub value: Option<f64>,
}

impl Awareness {
    /// A measurement of a hostile `target`, at `at`.
    pub fn observe(&mut self, target: FormId, det: &Detection, at: [f32; 3], now: f64, t: &Timers) {
        self.scripted.remove(&target);
        if det.seen {
            self.in_sight.insert(target);
        } else {
            self.in_sight.remove(&target);
        }
        // One it still knows of and looks at: it knows where it is now.
        if self.held.contains(&target) && det.seen {
            if let Some(e) = self.targets.get_mut(&target) {
                e.at = at;
            }
        }
        match det.band {
            Band::Detected => {
                let e = self.targets.entry(target).or_insert(Target { band: det.band, value: det.value, at, detected: None, hidden_since: None });
                *e = Target { band: det.band, value: det.value, at, detected: Some(now), hidden_since: None };
            }
            Band::Noticed => {
                if let Some(e) = self.targets.get_mut(&target) {
                    e.band = det.band;
                    e.value = det.value;
                    e.hidden_since = None;
                }
                // Noticed and not detected: something to search for. An alarm of the
                // same hostile is moved to where it is now [documented: an Alert actor
                // re-centres its search on an enemy that stays within the alert band].
                self.alarm(target, at, det.value, Cause::Noticed, now, t);
                if let Some(a) = self.alarms.iter_mut().find(|a| a.owner == target && a.cause == Cause::Noticed) {
                    a.quick_drop = true;
                }
            }
            Band::Hidden => {
                if let Some(e) = self.targets.get_mut(&target) {
                    e.band = det.band;
                    e.value = det.value;
                    e.hidden_since.get_or_insert(now);
                }
                for a in &mut self.alarms {
                    if a.owner == target && a.quick_drop {
                        a.hidden_since.get_or_insert(now);
                    }
                }
            }
        }
    }

    /// Take up a comrade's fight with `who`, whom it does not detect, at `at`, where the
    /// comrade has it ([`crate::joining`], #9882): into Combat with `who` as its target, held
    /// and lost as one it detected at this moment.
    pub(crate) fn join(&mut self, actor: FormId, who: FormId, at: [f32; 3], now: f64) -> Change {
        let e = self.targets.entry(who).or_insert(Target { band: Band::Hidden, value: 0.0, at, detected: None, hidden_since: None });
        e.at = at;
        e.detected = Some(now);
        e.hidden_since = Some(now);
        self.held.insert(who);
        (self.fighting, self.fighting_since, self.committed) = (Some(who), now, true);
        let from = std::mem::replace(&mut self.state, State::Combat);
        (self.since, self.combat_began, self.next_idle_bark) = (now, Some(now), None);
        Change { actor, from, to: State::Combat, time: now, about: Some(who), cause: Some(Cause::Ally), at: Some(at), value: None }
    }

    /// Every target that is not `measured` any more counts as hidden from `now`: the
    /// engine's round has no measurement of the pair (the actor or the target left the
    /// loaded area, or they are out of detection reach), and nothing but a measurement
    /// moves a target's band, so it would stay detected, and the actor in Combat, for good
    /// (#3390) [design: an actor that perceives nothing of a target does not detect it;
    /// documented: Category:Detection, Combat to Lost "whenever all my targets are
    /// undetected"]. The timers go on as for a target measured hidden. A target a
    /// StartCombat gave it and not measured since is kept as the script set it.
    pub fn lose_unmeasured(&mut self, now: f64, measured: impl Fn(FormId) -> bool) {
        for (id, x) in &mut self.targets {
            // Detected in this round: measured.
            if x.band == Band::Hidden || x.detected == Some(now) || self.scripted.contains(id) || measured(*id) {
                continue;
            }
            x.band = Band::Hidden;
            x.hidden_since.get_or_insert(now);
            self.held.remove(id);
            self.in_sight.remove(id);
        }
        // A directly noticed target that left detection reach also counts as unnoticed
        // for the Alert quick-drop (#5581) [design].
        for a in &mut self.alarms {
            if a.quick_drop && a.refreshed != now && !measured(a.owner) {
                a.hidden_since.get_or_insert(now);
            }
        }
    }

    /// Every time this awareness counts by moves `seconds` into the past: its state,
    /// alarms and targets are as old as they would be after `seconds` of play
    /// ([`Game::pass_awareness_time`], #8958).
    pub fn age(&mut self, seconds: f64) {
        self.since -= seconds;
        self.fighting_since -= seconds;
        for t in [&mut self.next_idle_bark, &mut self.combat_began].into_iter().flatten() {
            *t -= seconds;
        }
        for a in &mut self.alarms {
            a.raised -= seconds;
            a.refreshed -= seconds;
            a.expires -= seconds;
            if let Some(h) = &mut a.hidden_since {
                *h -= seconds;
            }
        }
        for x in self.targets.values_mut() {
            for t in [&mut x.detected, &mut x.hidden_since].into_iter().flatten() {
                *t -= seconds;
            }
        }
        for s in self.shared.values_mut() {
            *s -= seconds;
        }
    }

    /// A Lost actor out of the loaded area, where the AI carries out no search (`fnv_ai`
    /// process.rs), gives each target up once it has been hidden for
    /// [`Timers::forget_target`], as outside an active search [design, #3390: the search's
    /// own bound, [`LOST_SEARCH_STALL_SECONDS`], would have an enemy left in an unloaded
    /// cell hunt the player for 5 more minutes].
    pub fn give_up_search(&mut self, now: f64, t: &Timers) {
        if self.state != State::Lost {
            return;
        }
        let targets = &self.targets;
        let over = |o: &FormId| targets.get(o).is_none_or(|x| x.hidden_since.is_some_and(|h| now - h >= t.forget_target));
        self.alarms.retain(|a| a.cause != Cause::LostTarget || !over(&a.owner));
    }

    /// Put an alarm on the alert list, or refresh the one of the same owner and cause.
    /// An alert actor that hears an event adds its owner to its target list (not
    /// detected) [documented: Category:Detection].
    ///
    /// An "almost detected" event (`size` -20..0) while an event alarm detected above 0 is
    /// active is ignored: a search about a detected event is recentred only by events
    /// detected above 0 as well, whoever owns them and whatever their kind; one about an
    /// almost-detected event is recentred by every new event [documented: GECK wiki Combat
    /// Search; #7363].
    pub fn alarm(&mut self, owner: FormId, at: [f32; 3], size: f64, cause: Cause, now: f64, t: &Timers) {
        if matches!(cause, Cause::Event(_)) && size <= 0.0 && self.alarms.iter().any(|a| matches!(a.cause, Cause::Event(_)) && a.size > 0.0 && a.expires > now) {
            return;
        }
        let expires = now + match cause {
            Cause::LostTarget => LOST_SEARCH_STALL_SECONDS,
            _ => t.alarm,
        };
        match self.alarms.iter_mut().find(|a| a.owner == owner && a.cause == cause) {
            Some(a) => {
                a.at = at;
                a.size = size;
                a.refreshed = now;
                a.expires = expires;
                a.hidden_since = None;
            }
            None => self.alarms.push(Alarm { owner, at, size, cause, raised: now, refreshed: now, expires, quick_drop: false, hidden_since: None }),
        }
        if self.state.searching() && matches!(cause, Cause::Event(_)) {
            self.targets.entry(owner).or_insert(Target { band: Band::Hidden, value: size, at, detected: None, hidden_since: Some(now) });
        }
    }

    pub fn hunts(&self, who: FormId) -> bool {
        self.state.in_combat() && (self.targets.contains_key(&who) || self.alarms.iter().any(|x| x.owner == who))
    }

    /// Forget an actor (dead, gone, no longer hostile).
    pub fn forget(&mut self, who: FormId) {
        self.forget_target(who);
        self.scripted.remove(&who);
    }

    /// Drop active combat and search entries, preserving any pending StartCombat order.
    fn forget_target(&mut self, who: FormId) {
        self.targets.remove(&who);
        self.shared.remove(&who);
        self.held.remove(&who);
        self.in_sight.remove(&who);
        self.alarms.retain(|a| a.owner != who);
    }

    /// Who it fights: the target it detects now ([`Awareness::detected_target`]), or while
    /// it detects none, the one it fought last for as long as it still knows of it
    /// ([`TARGET_HOLD`], #9215); that one's [`Target::at`] is where it last knew it to be.
    pub fn combat_target(&self) -> Option<(FormId, &Target)> {
        self.detected_target().or_else(|| {
            let id = self.fighting.filter(|f| self.held.contains(f))?;
            self.targets.get(&id).map(|t| (id, t))
        })
    }

    /// Whom it fights of those it detects now: the target detected with the highest value,
    /// or the one it fought last while that is still detected and either within
    /// [`TARGET_KEEP_MARGIN`] of the highest or within [`TARGET_COMMIT`] of turning to it,
    /// the highest not much nearer ([`TARGET_COMMIT_NEARER`]). The commitment holds for one
    /// it still perceives too ([`Awareness::perceives`]): of two cloaked foes it does not
    /// turn to whichever fired last (#9213).
    pub fn detected_target(&self) -> Option<(FormId, &Target)> {
        if self.prefer_player {
            if let Some(t) = self.targets.get(&FormId::PLAYER_REF).filter(|t| t.band == Band::Detected) {
                return Some((FormId::PLAYER_REF, t));
            }
        }
        self.own_target()
    }

    /// Whether it knows where `who`, a target of its, is now: it detects it, or still knows
    /// of it ([`TARGET_HOLD`]) and has it in plain view [design, #9213: a cloak takes the
    /// whole visual term away (fSneakStealthboyMult 0), so a cloaked gunman was detected for
    /// the quarter of a second its shot was heard and gone again, and the fighter it stood
    /// in front of never got to fire back].
    pub fn perceives(&self, who: FormId) -> bool {
        self.targets.get(&who).is_some_and(|t| t.band == Band::Detected) || (self.held.contains(&who) && self.in_sight.contains(&who))
    }

    /// [`Awareness::detected_target`] by its own choice, without the player's tweak.
    pub fn own_target(&self) -> Option<(FormId, &Target)> {
        let best = self.targets.iter().filter(|(_, t)| t.band == Band::Detected).max_by(|a, b| a.1.value.total_cmp(&b.1.value)).map(|(id, t)| (*id, t))?;
        let away = |t: &Target| self.at.map_or(f32::INFINITY, |m| (t.at[0] - m[0]).hypot(t.at[1] - m[1]));
        let held = |t: &Target| self.committed && away(best.1) >= away(t) * TARGET_COMMIT_NEARER;
        let kept = self.fighting.and_then(|f| self.targets.get(&f).map(|t| (f, t))).filter(|(f, t)| (t.band == Band::Detected && t.value + TARGET_KEEP_MARGIN >= best.1.value) || (self.perceives(*f) && held(t)));
        Some(kept.unwrap_or(best))
    }

    /// The alarm a searching actor goes to: the latest raised or refreshed.
    pub fn search_alarm(&self) -> Option<&Alarm> {
        self.alarms.iter().max_by(|a, b| a.refreshed.total_cmp(&b.refreshed))
    }

    /// Time alarms and targets out and follow the transitions [documented:
    /// Category:Detection; the timers' lengths: [`Timers`]]. `may_alert`: the actor may
    /// become Alert (its package does not forbid it). Returns the change, if any.
    pub fn settle(&mut self, actor: FormId, now: f64, t: &Timers, may_alert: bool) -> Option<Change> {
        self.settle_retaining(actor, now, t, may_alert, |_| false)
    }

    fn settle_retaining(&mut self, actor: FormId, now: f64, t: &Timers, may_alert: bool, retain_order: impl Fn(FormId) -> bool) -> Option<Change> {
        let change = self.settle_state(actor, now, t, may_alert, retain_order);
        if self.state == State::Combat {
            let targets = &self.targets;
            self.held.extend(targets.iter().filter(|(_, x)| x.band == Band::Detected).map(|(id, _)| *id));
            self.held.retain(|id| targets.get(id).and_then(|x| x.detected).is_some_and(|d| now - d < TARGET_HOLD));
        } else {
            self.held.clear();
        }
        change
    }

    fn settle_state(&mut self, actor: FormId, now: f64, t: &Timers, may_alert: bool, retain_order: impl Fn(FormId) -> bool) -> Option<Change> {
        // Never-detected Alert quick-drop [documented: GECK wiki Combat Search; observed:
        // #5581, alert_quick_drop_10 / alert_quick_drop_3]: in Alert, if a target has
        // never been detected and stays unnoticed (`Band::Hidden`) for
        // `fCombatSearchTargetHiddenRemoveTime` completing within
        // `fCombatSearchTargetHiddenMaxTime` of the Alert search starting, drop its
        // `Cause::Noticed` alarm early.
        let alert_quick_drop = self.state == State::Alert && t.search_hidden_remove >= 0.0 && t.search_hidden_max >= 0.0;
        let search_since = self.since;
        let targets = &self.targets;
        self.alarms.retain(|a| {
            if a.cause == Cause::LostTarget && retain_order(a.owner) {
                return true;
            }
            if a.expires <= now {
                return false;
            }
            if alert_quick_drop
                && a.quick_drop
                && !targets.get(&a.owner).is_some_and(|x| x.detected.is_some())
                && a.hidden_since.is_some_and(|h| {
                    // Clamp to `search_since` so an alarm hidden while `may_alert == false`
                    // does not drop on the very next settle after entering Alert.
                    let hidden = h.max(search_since);
                    hidden + t.search_hidden_remove <= search_since + t.search_hidden_max + 1e-9
                        && now - hidden + 1e-9 >= t.search_hidden_remove
                })
            {
                return false;
            }
            true
        });
        // [design, #2010] Previously detected targets survive the wait to enter Lost
        // and their active search. Group sightings also retain targets (§3 of
        // docs/spec-notes/combat-groups.md), even with inverted timer overrides.
        let shared = &self.shared;
        let pending_lost = self.state == State::Combat && self.detected_target().is_none();
        self.targets.retain(|id, x| {
            retain_order(*id)
                || (pending_lost && x.detected.is_some())
                || self.alarms.iter().any(|a| a.owner == *id && a.cause == Cause::LostTarget)
                || !x.hidden_since.is_some_and(|h| now - h >= t.forget_target)
                || shared.get(id).is_some_and(|s| now - s < t.forget_target)
        });
        self.shared.retain(|id, _| self.targets.contains_key(id));
        // Called by an ally and not fighting yet: it takes the alarm's owner, the first of
        // the foe's side to start, while it detects it (§2).
        if self.fighting.is_none() {
            let called = self.alarms.iter().filter(|a| a.cause == Cause::Ally).max_by(|a, b| a.refreshed.total_cmp(&b.refreshed)).map(|a| a.owner);
            if let Some(owner) = called.filter(|o| self.targets.get(o).is_some_and(|x| x.band == Band::Detected)) {
                self.fighting = Some(owner);
                self.fighting_since = now;
                self.committed = true;
            }
        }
        let detected = self.detected_target().map(|(id, x)| (id, x.value, x.at));
        // A new target starts the commitment; one out of sight is remembered, so the
        // fighter goes back to it when it shows again.
        if let Some((id, ..)) = detected {
            if self.fighting != Some(id) {
                self.fighting = Some(id);
                self.fighting_since = now;
            }
        }
        self.committed = self.fighting.is_some() && now - self.fighting_since < TARGET_COMMIT;
        let latest = self.search_alarm().copied();
        let from = self.state;
        let (to, about, cause, at, value) = match (from, detected, latest) {
            // A hostile detected: Combat, from any state.
            (State::Normal | State::Alert | State::Lost, Some((id, v, at)), _) => (State::Combat, Some(id), None, Some(at), Some(v)),
            (State::Normal, None, Some(a)) if may_alert => (State::Alert, Some(a.owner), Some(a.cause), Some(a.at), Some(a.size)),
            (State::Alert, None, None) => (State::Normal, None, None, None, None),
            (State::Combat, None, _) => {
                if self.targets.is_empty() && latest.is_none() {
                    (State::Normal, None, None, None, None)
                } else if self.targets.iter().all(|(id, x)| x.detected.into_iter().chain(self.shared.get(id).copied()).all(|d| now - d >= t.lost)) {
                    // Every target undetected long enough, by it and by every member of
                    // its group: search where each was last known to be.
                    let lost: Vec<(FormId, Target)> = self.targets.iter().map(|(id, x)| (*id, *x)).collect();
                    for (id, x) in &lost {
                        self.alarm(*id, x.at, x.value, Cause::LostTarget, now, t);
                    }
                    let a = self.search_alarm().copied();
                    (State::Lost, a.map(|a| a.owner), a.map(|a| a.cause), a.map(|a| a.at), a.map(|a| a.size))
                } else {
                    return None;
                }
            }
            // Every target hidden (or gone) and the alert list empty.
            (State::Lost, None, None) if self.targets.iter().all(|(&id, x)| x.band == Band::Hidden && !retain_order(id)) => (State::Normal, None, None, None, None),
            _ => return None,
        };
        if to == from {
            return None;
        }
        self.state = to;
        self.since = now;
        self.next_idle_bark = None;
        if to == State::Combat {
            // [design, #2010] Re-detection ends this search; a later loss starts anew.
            self.alarms.retain(|a| a.cause != Cause::LostTarget);
        }
        if to == State::Combat && from != State::Lost {
            self.combat_began = Some(now);
        }
        if to == State::Normal {
            self.targets.clear();
            self.alarms.clear();
            self.fighting = None;
            self.committed = false;
            self.shared.clear();
        }
        Some(Change { actor, from, to, time: now, about, cause, at, value })
    }
}

/// A detection event waiting to be heard: the engine measures who hears it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectionEvent {
    pub owner: FormId,
    pub at: [f32; 3],
    /// Its sound level, in place of the action sound in the formula.
    pub level: f64,
    pub kind: EventType,
}

/// Seconds after the player hits a living actor during which `player.GetCombatTarget`
/// still names that actor when nothing is under the reticle [hypothesis: matches
/// `nvf_play::hud_target::HIT_SECONDS`; no source gives the original's exact window].
pub const PLAYER_HIT_TARGET_SECONDS: f64 = 5.0;

/// Every actor's [`Awareness`], the events not yet heard and the changes not yet told.
/// Saves keep the actors in a fight and `forced` (#971); the rest the engine measures again.
#[derive(Debug, Clone, Default)]
pub struct Awarenesses {
    pub actors: BTreeMap<FormId, Awareness>,
    pub events: Vec<DetectionEvent>,
    /// State changes since the engine last took them.
    pub changes: Vec<Change>,
    /// Detection topic lines said: the change's or idle topic, the speaker and the line.
    pub barks: Vec<(&'static str, FormId, Option<FormId>)>,
    /// Detection lines said within the last cooldown, for the group cooldown.
    pub said: Vec<Said>,
    /// Detection lines not said for the group cooldown: the topic, the actor held back
    /// and the one that had said a line of that kind.
    pub held_back: Vec<(&'static str, FormId, FormId)>,
    pub timers: Option<Timers>,
    /// The [`fnv_sim::World::settings_generation`] `timers` were read at: a game setting
    /// changed since (SetNumericGameSetting, `setgs`) reads them again (#7365).
    pub timers_generation: u64,
    /// How close each actor wants to be to its target, and how far it may be before it
    /// has to close in again (its weapon's range, its reach), game units: the engine's
    /// combat AI says, the AI that moves actors closes in (`fnv_ai::alert`). Not set: it
    /// holds its ground.
    pub engage: BTreeMap<FormId, (f32, f32)>,
    /// Actors aiming down their sights now (the engine's combat AI says): the AI that
    /// moves actors has them walk, not run (`fnv_ai::alert`).
    pub aiming: std::collections::BTreeSet<FormId>,
    /// Fighters crouched to fire (the engine's combat AI says, docs/design/combat-ai.md
    /// §14.2): `Game::sneaks` reads it while they are in Combat; the AI that moves actors
    /// stands them up when it sets off (`fnv_ai::alert`).
    pub crouching: std::collections::BTreeSet<FormId>,
    /// The share of the running speed each actor keeps (the engine's combat AI says):
    /// below 1 with a two-handed weapon drawn, or for a creature whose own run is slower
    /// (the owner's playtest list 5 items 61 and 25). Not set: 1.
    pub pace: BTreeMap<FormId, f32>,
    /// Scripted hostility, including orders whose target is temporarily out of sight
    /// or unable to fight.
    pub forced: std::collections::BTreeSet<(FormId, FormId)>,
    /// Pairs of `forced` where a measurement had the actor detect its target since the
    /// order: the band StartCombat writes itself does not count
    /// ([`Game::unprovoked_scripted_fight`], #9901). Not saved: the next round of
    /// measurements after a load finds it again.
    pub found_out: std::collections::BTreeSet<(FormId, FormId)>,
    /// Actors that ran out of a fight a script gave them against the player, and when,
    /// until they next detect the player: for the log only
    /// ([`crate::provocation::Note::RunawaySees`]).
    pub ran_out: BTreeMap<FormId, f64>,
    /// Combat groups' state: strengths, posts, flights, searches (`crate::combat_group`).
    pub tactics: crate::combat_group::Tactics,
    /// `(actor, target) -> Game::time` until which an unreachable `Cause::Noticed` alarm
    /// is suppressed after `actor` found no navmesh path to any point of its search
    /// ([`Game::abandon_unreachable_alert`], #3031) [design: prevents an unseen hostile
    /// behind a locked door or on another floor from holding an actor in `State::Alert`
    /// indefinitely; `Band::Detected` clears the entry immediately so real sight enters
    /// `State::Combat` with no delay].
    pub unreachable_noticed: BTreeMap<(FormId, FormId), f64>,
    /// Last living actor struck by the player and the `Game::time` of that hit, for
    /// `player.GetCombatTarget` [documented: `schemas/script/notes.json` GetCombatTarget;
    /// window [`PLAYER_HIT_TARGET_SECONDS`] is hypothesis]. Kept separate from
    /// `jip.pc_target` so hits never fire spurious `pctargetchange` events [design].
    pub(crate) player_hit_target: Option<(FormId, f64)>,
    /// Actors searching for the player (Alert or Lost, the player on their target or
    /// alert list) that would not attack the player at their last settle
    /// ([`Game::settle_awareness`], [`Game::would_attack`]): they count for neither the
    /// sneak word's `[CAUTION]` nor the level-up gate ([`Game::searches_for_player`],
    /// #3139). So are those in a fight with the player's side alone that would not attack
    /// the player ([`Game::in_players_fight`], #9444). Worked out again at every settle, so not saved.
    pub calm_to_player: BTreeSet<FormId>,
    /// Who fired at whom last (`crate::under_fire`, #9602). Not saved: the next shot tells it
    /// again.
    pub(crate) under_fire: crate::under_fire::UnderFire,
    /// Who waits to join a comrade's fight with whom (`crate::joining`, #9443). Not saved.
    pub(crate) waiting: BTreeMap<(FormId, FormId), crate::joining::Waiting>,
    rng: u64,
}

impl Awarenesses {
    /// The time stamps kept beside the actors' own move `seconds` into the past, as
    /// [`Awareness::age`] moves theirs ([`Game::pass_awareness_time`], #8958): the
    /// unreachable suppressions, the Detection lines said (their group cooldown,
    /// [`Timers::bark_cooldown`]) and the player's last hit (`player.GetCombatTarget`'s
    /// [`PLAYER_HIT_TARGET_SECONDS`]) and the shots noted for who is under fire
    /// (`crate::under_fire`, #9602), so none of them outlasts the waited time.
    pub fn age_kept(&mut self, seconds: f64) {
        for until in self.unreachable_noticed.values_mut() {
            *until -= seconds;
        }
        for s in &mut self.said {
            s.time -= seconds;
        }
        if let Some((_, at)) = &mut self.player_hit_target {
            *at -= seconds;
        }
        self.under_fire.age(seconds);
        for w in self.waiting.values_mut() {
            w.since -= seconds;
        }
    }

    /// The share of the running speed `actor` keeps ([`Self::pace`]).
    pub fn pace_of(&self, actor: FormId) -> f32 {
        self.pace.get(&actor).copied().unwrap_or(1.0)
    }

    pub fn state(&self, actor: FormId) -> State {
        self.actors.get(&actor).map_or(State::Normal, |a| a.state)
    }

    pub fn get(&self, actor: FormId) -> Option<&Awareness> {
        self.actors.get(&actor)
    }

    /// Whether any actor in a combat state has `who` on its target list or alert list.
    pub fn hunted(&self, who: FormId) -> bool {
        self.actors.values().any(|a| a.hunts(who))
    }

    /// Take the changes since the last call.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// A number in [0, 1) from the module's own sequence (the bark timer), so that the
    /// game's random numbers stay as they were.
    pub(crate) fn unit(&mut self) -> f64 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.rng >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Where a reference is now, game space.
pub fn position(g: &Game, r: FormId) -> Option<[f32; 3]> {
    g.world.peek(r).map(|s| s.pos).or_else(|| g.world.placed.get(r).map(|p| p.pos))
}

/// What [`Game::would_attack`]'s rule decided for a pair, and by which of its rules: the
/// first that held, in the order the rule asks them. Only [`Hostile::No`] is not hostile.
/// For the log of a fight's start ([`Game::hostility_text`]): a player's report showed an
/// actor going for the companion with nothing in the log saying why (#3335).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    No,
    /// StartCombat made the pair hostile.
    Forced,
    /// `actor` holds a grudge against `other` (it was attacked, `crate::provocation`).
    Grudge,
    /// `other` is the player's teammate, and `actor` would attack the player.
    AsAgainstThePlayer,
    /// `actor` is the player's teammate and `other` would attack the player.
    DefendsThePlayer,
    /// `actor` is a passive teammate and `other` fights the player's side.
    FightsThePlayersSide,
    /// The player's crimes made `actor` an enemy (GetActorCrimePlayerEnemy).
    CrimeEnemy,
    /// The player is an enemy of one of `actor`'s factions (GetActorFactionPlayerEnemy).
    FactionFlag,
    /// `actor`'s Aggression against its relation to `other` (`GetFactionRelation`'s codes:
    /// 0 neutral, 1 enemy, 2 ally, 3 friend).
    Aggression { aggression: i64, relation: i64 },
}

impl Hostile {
    pub fn is(self) -> bool {
        self != Hostile::No
    }

    fn of(hostile: bool, why: Hostile) -> Hostile {
        if hostile {
            why
        } else {
            Hostile::No
        }
    }
}

/// What [`Game::kin`] reads of one actor (kept by `detection::Round::kin`).
#[derive(Debug, Clone)]
pub(crate) struct KinFacts {
    base: Option<FormId>,
    factions: Vec<FormId>,
    /// One of its factions names reactions (not only utility factions).
    fights: bool,
}

impl Game<'_> {
    pub(crate) fn awareness_timers(&mut self) -> Timers {
        let generation = self.world.settings_generation();
        if self.awareness.timers_generation != generation {
            self.awareness.timers_generation = generation;
            self.awareness.timers = None;
        }
        match self.awareness.timers {
            Some(t) => t,
            None => {
                let t = Timers::read(self);
                self.awareness.timers = Some(t);
                t
            }
        }
    }

    /// Whether `actor` would attack `other` on detecting it: what its records say
    /// [documented: GECK wiki GetFactionCombatReaction: "Enemy actors are attacked on sight
    /// by Aggressive and Very Aggressive actors", "Neutrals will be attacked by Very
    /// Aggressive actors", allies and friends are not], the factions combined as
    /// `GetFactionRelation` does; a Frenzied actor attacks anyone [hypothesis]. Neither may
    /// be dead, disabled or unconscious, and `actor` not the player's
    /// teammate when `other` is the player. Actors with a faction in common, or of the
    /// same base form, never attack each other [engineering choice: without it Very
    /// Aggressive creatures of one kind, neutral to each other, would fight].
    /// A restrained actor cannot attack, but StartCombat can target it [design, #4990].
    ///
    /// Nobody attacks a ghost (SetGhost 1): "Enemies of this calling ref will not go into
    /// combat or detect an actor with this flag" [documented: GECK wiki SetGhost notes];
    /// that holds for a ghosted player too, the note naming no exception (the player's
    /// exception is about damage only, `Game::is_immune`). Not even StartCombat or a
    /// grudge makes a ghost a target [hypothesis: the note names no exception for them].
    /// A ghost still attacks others ("Can inflict damage").
    pub fn would_attack(&mut self, actor: FormId, other: FormId) -> bool {
        !self.is_ghost(other) && self.hostile_to(actor, other)
    }

    /// Whether `actor` would attack the player as this player's view shows it (the
    /// compass's red tick, the hostile prompt, the crosshair and aim helpers, the perks'
    /// marks): [`Game::would_attack`] on this game's own faction table; on a co-op guest, for
    /// an actor the host has sent its verdict for ([`Game::coop_verdicts`]), the host's
    /// verdict instead. The host's world is the only world: its scripts' `SetEnemy`
    /// (Hidden Valley's entry made the Brotherhood neutral to the player) never runs on
    /// the guest, whose own table would keep that faction an enemy (#8264), and its quest
    /// stages make people hostile the guest's table does not know (VMS16's Powder Gangers).
    /// An actor the host has said nothing of yet: this game's own rule, or the host's word
    /// of hostility.
    pub fn would_attack_player_in_view(&mut self, actor: FormId) -> bool {
        if self.coop_guest && self.coop_verdicts.contains(&actor) {
            return self.coop_hostile.contains(&actor);
        }
        self.coop_hostile.contains(&actor) || self.would_attack(actor, FormId::PLAYER_REF)
    }

    /// Whether `actor`'s records alone set it on the player on sight: its Aggression
    /// against its factions' relation to the player's, the last rule of
    /// [`Game::would_attack`] [documented: GECK wiki GetFactionCombatReaction, as there].
    /// Not asked: grudges, the player's crimes, StartCombat, and whether it can attack at
    /// this moment (knocked down, out cold, restrained, the player a ghost). For judging a
    /// kill (`crate::crime`, #9702): `would_attack` answers for now, and is false for a
    /// Very Aggressive enemy lying knocked down. Never a teammate, a fixture, a
    /// combat-disabled actor or another player's actor.
    pub fn attacks_player_on_sight(&mut self, actor: FormId) -> bool {
        self.on_sight_rule(actor).is_some()
    }

    /// [`Game::attacks_player_on_sight`]'s Aggression and relation, when they make
    /// `actor` attack the player on sight.
    pub(crate) fn on_sight_rule(&mut self, actor: FormId) -> Option<(i64, i64)> {
        let player = FormId::PLAYER_REF;
        if actor == player || self.is_coop_actor(actor) || self.has_teammate_flag(actor) || self.is_fixture(actor) || self.combat_disabled(actor) {
            return None;
        }
        let of_actor = self.aggression_kept(actor);
        match self.by_aggression(actor, player, &|r| (r == actor).then_some(of_actor), None) {
            Some(Hostile::Aggression { aggression, relation }) => Some((aggression, relation)),
            _ => None,
        }
    }

    /// Whether `r` is a ghost now: SetGhost 1, or its base is flagged Is Ghost (CREA ACBS
    /// bit 29, from the definition supplying its base data) and no SetGhost 0 cleared it
    /// (docs/spec-notes/actor-flags.md §3).
    pub fn is_ghost(&self, r: FormId) -> bool {
        let e = self.extra.get(&r);
        if e.is_some_and(|e| e.ghost) {
            return true;
        }
        if e.is_some_and(|e| e.ghost_off) {
            return false;
        }
        crate::functions::base_of(self, r).is_some_and(|b| self.base_is_ghost(b, r))
    }

    /// Whether `base` (of the reference `r`) is flagged Is Ghost on its own record, or
    /// its leveled list's pick's, not an actor template's Base Data
    /// (`GameData::own_flags_source_at_with`, actor-flags.md §3, #6518). For callers that know the base while the game's world
    /// does not hold the reference (the engine, outside `with_world`).
    pub fn base_is_ghost(&self, base: FormId, r: FormId) -> bool {
        // Only creatures carry the flag: an NPC base skips the template walk (detection
        // asks this for every pair of actors).
        if self.data.actors.get(&base).is_some_and(|d| &d.sig == b"NPC_") {
            return false;
        }
        self.own_flags_source(base, r)
            .is_some_and(|(id, d)| &d.sig == b"CREA" && self.acbs_flag(id, d, crate::actor_values::acbs::IS_GHOST, |d| d.is_ghost))
    }

    /// `target` is a ghost that `detector` would otherwise attack: such an enemy does not
    /// detect it [documented: GECK wiki SetGhost notes, "Enemies of this calling ref will
    /// not go into combat or detect an actor with this flag"]. Others (and the player)
    /// detect a ghost as anyone.
    pub fn ghost_hidden_from(&mut self, detector: FormId, target: FormId) -> bool {
        self.is_ghost(target) && self.hostile_to(detector, target)
    }

    /// [`Game::would_attack`] without the ghost rule; kept for the rest of a detection
    /// round while one runs ([`Game::begin_detection_round`]).
    fn hostile_to(&mut self, actor: FormId, other: FormId) -> bool {
        if let Some(&h) = self.detection_round.as_ref().and_then(|r| r.hostile.as_ref()?.get(&(actor, other))) {
            return h;
        }
        let h = self.hostile_to_now(actor, other);
        if let Some(kept) = self.detection_round.as_mut().and_then(|r| r.hostile.as_mut()) {
            kept.insert((actor, other), h);
        }
        h
    }

    fn hostile_to_now(&mut self, actor: FormId, other: FormId) -> bool {
        // What the rule reads that is looked up with `&mut`: both actors' Aggression (the
        // rule asks it of `actor`, and of `other` when it asks how `other` stands towards
        // the player), and in a round their kinship facts, kept for it.
        let (of_actor, of_other) = (self.aggression_kept(actor), self.aggression_kept(other));
        self.keep_kin_facts(actor);
        self.keep_kin_facts(other);
        let aggression = |r: FormId| (r == actor).then_some(of_actor).or((r == other).then_some(of_other));
        self.hostility(actor, other, &aggression).is_some_and(Hostile::is)
    }

    /// Why `actor` would attack `other` now, for the log ([`Hostile`]); `None` when it
    /// would not. Worked out afresh, outside any detection round's kept answers.
    pub fn hostility_reason(&mut self, actor: FormId, other: FormId) -> Option<Hostile> {
        if self.is_ghost(other) {
            return None;
        }
        let (of_actor, of_other) = (self.aggression_kept(actor), self.aggression_kept(other));
        let aggression = |r: FormId| (r == actor).then_some(of_actor).or((r == other).then_some(of_other));
        self.hostility(actor, other, &aggression).filter(|h| h.is())
    }

    /// [`Game::hostility_reason`] in words, for the `hostility:` log line: the rule, and for a
    /// faction's flag which factions and since when; for a teammate, the reason against
    /// the player too.
    pub fn hostility_text(&mut self, actor: FormId, other: FormId) -> Option<String> {
        let why = self.hostility_reason(actor, other)?;
        let name = |g: &Game, r: FormId| if r == FormId::PLAYER_REF { "the player".to_string() } else { g.data.name(r) };
        Some(match why {
            Hostile::No => unreachable!("filtered"),
            Hostile::Forced => "StartCombat made them hostile".to_string(),
            Hostile::Grudge => {
                let other_name = name(self, other);
                match self.provocations.grudges.get(&(actor, other)).map(|g| g.why) {
                    Some(crate::provocation::Why::Assist { victim }) => {
                        format!("it holds a grudge against {other_name} (helps {} against {other_name})", name(self, victim))
                    }
                    Some(crate::provocation::Why::Aggro) => {
                        format!("it holds a grudge against {other_name} (stayed inside its aggro radius)")
                    }
                    Some(crate::provocation::Why::Ambush) => format!("it ambushed {other_name}"),
                    Some(crate::provocation::Why::Assault) | None => {
                        format!("it holds a grudge against {other_name} (it was attacked)")
                    }
                }
            }
            Hostile::AsAgainstThePlayer => {
                let inner = self.hostility_text(actor, FormId::PLAYER_REF).unwrap_or_else(|| "?".to_string());
                format!("{} is the player's teammate, and it would attack the player: {inner}", name(self, other))
            }
            Hostile::DefendsThePlayer => {
                let inner = self.hostility_text(other, FormId::PLAYER_REF).unwrap_or_else(|| "?".to_string());
                format!("it is the player's teammate, and {} would attack the player: {inner}", name(self, other))
            }
            Hostile::FightsThePlayersSide => format!("a passive teammate, and {} fights the player's side", name(self, other)),
            Hostile::CrimeEnemy => {
                let since = self.player.crime_enemy_since.get(&actor).copied();
                let days = since.zip(self.game_days()).map_or(String::new(), |(d, now)| format!(", {:.2} days ago", now - d));
                format!("the player's crimes made it an enemy{days}")
            }
            Hostile::FactionFlag => {
                let now = self.game_days();
                let flags: Vec<String> = crate::functions::actor::factions_of(self, actor)
                    .into_iter()
                    .filter(|f| self.player.enemy_of.contains(f))
                    .map(|f| {
                        let by = match (self.player.enemy_of_crimes.get(&f), self.player.enemy_of_script.contains(&f)) {
                            (Some(&d), _) => now.map_or("a crime's flag".to_string(), |n| format!("a crime's flag, {:.2} days old", n - d)),
                            (None, true) => "a script's flag (or one kept from a save made before crimes were dated)".to_string(),
                            (None, false) => "flagged".to_string(),
                        };
                        format!("{} ({by})", name(self, f))
                    })
                    .collect();
                format!("the player is an enemy of its faction {}", flags.join(", "))
            }
            Hostile::Aggression { aggression, relation } => {
                let rel = match relation {
                    1 => "enemy",
                    2 => "ally",
                    3 => "friend",
                    _ => "neutral",
                };
                format!("its Aggression {aggression} against its relation {rel} ({relation}) to {}", name(self, other))
            }
        })
    }

    /// Why `actor` fights `other`, for the `hostility:` log line: [`Game::hostility_text`],
    /// and when no rule of [`Game::hostility`] makes it hostile (so something else put it
    /// in the fight: an ally's alarm, an order it kept, a rule that has since lapsed) a
    /// line that says so, with its Aggression and the alarms it holds, so a fight nobody
    /// can explain is still in the log [design, #6205].
    pub fn combat_reason(&mut self, actor: FormId, other: FormId) -> String {
        if let Some(text) = self.hostility_text(actor, other) {
            return text;
        }
        let aggression = self.aggression_kept(actor);
        let name = |g: &Game, r: FormId| if r == FormId::PLAYER_REF { "the player".to_string() } else { g.data.name(r) };
        let mut held: Vec<String> = self
            .awareness
            .get(actor)
            .map(|a| a.alarms.iter().map(|x| format!("{} ({})", name(self, x.owner), x.cause.describe())).collect())
            .unwrap_or_default();
        held.sort();
        let held = if held.is_empty() { "none".to_string() } else { held.join(", ") };
        format!("no rule makes it hostile to {} (Aggression {aggression}; no grudge, no StartCombat, no crime): it took the fight up some other way; alarms it holds: {held}", name(self, other))
    }

    /// Whether `r` is a fixture that never fights: a creature flagged Immobile whose AI
    /// data (Aggression Unaggressive, Assistance Helps Nobody) never starts or joins a
    /// fight and that carries no weapon. It cannot move, turn to a foe or hurt one, so
    /// it never takes a combat target, never answers an alarm or a call for help and is
    /// never hostile ([`Game::hostility`], [`Game::start_combat`],
    /// [`Game::settle_awareness`]), whatever the player did to it or to its factions,
    /// and the engine never turns it (`nvforever` residents.rs). [documented: GECK wiki
    /// Stats Tab for Creatures, Immobile; AI Data, Aggression "Unaggressive: will not
    /// initiate combat", Assistance "Helps Nobody"; observed: in FalloutNV.esm these are
    /// the placed MrHouse and MrHouseOFFLINE (his screens), NVCRMrHouse (his life-support
    /// chamber) and NVCRFestus (a ghosted robot), and YesManMainframe (Yes Man's screen, placed
    /// disabled where House's is, #9900); the turrets, also Immobile and Unaggressive, carry their guns (CNTO), and
    /// no other placed actor of the masters is one (tests/fixtures_data.rs); hypothesis: that the original lets such an actor take no part in a
    /// fight, as the owner ruled for the screens and the chamber, issue #2431.] The
    /// screens are Invulnerable by their records ([`Game::is_immune`]); the chamber is a
    /// ghost while sealed (its script's SetGhost 1) and House's body killable once the
    /// terminal unseals it (owner ruling 2026-11-13).
    pub fn is_fixture(&self, r: FormId) -> bool {
        if !self.is_immobile(r) {
            return false;
        }
        let calm = self.def_following(r, |d| d.template_ai).is_some_and(|d| d.aggression == Some(0) && d.assistance == Some(0));
        // Armed (`Game::carries_weapon`): the turrets carry their guns.
        calm && !self.carries_weapon(r)
    }

    /// Whether `SetCombatDisabled 1` keeps `r` out of combat: the actor never enters
    /// combat with other actors (though others may still attack it, and UseWeapon /
    /// Use Weapon packages still work); reset on every load [documented: GECK wiki
    /// SetCombatDisabled].
    pub fn combat_disabled(&self, r: FormId) -> bool {
        self.gaps.combat_disabled.contains(&r)
    }

    /// The rule of [`Game::hostile_to`], read-only: `aggression` gives an actor's
    /// Aggression; `None` when it gives none for an actor the rule asks about. Another
    /// player's actor (co-op) is never hostile by this rule.
    fn hostility(&self, actor: FormId, other: FormId, aggression: &dyn Fn(FormId) -> Option<i64>) -> Option<Hostile> {
        self.hostility_as(actor, other, aggression, true)
    }

    /// [`Game::hostility`], with `forced` false leaving StartCombat's orders out: what the
    /// records, grudges and crimes alone say.
    fn hostility_as(&self, actor: FormId, other: FormId, aggression: &dyn Fn(FormId) -> Option<i64>, forced: bool) -> Option<Hostile> {
        // Check the actual target before reading a guest's standing through PLAYER_REF.
        if self.is_dead(other) {
            return Some(Hostile::No);
        }
        self.hostility_wearing(actor, other, aggression, forced, None)
    }

    /// Whether `actor` is hostile to the side `companion` defends. [design] While the host
    /// or the companion's leader is down, that is every player still up, each by its own
    /// standing; who leads the companion does not change.
    fn hostile_to_party(&self, actor: FormId, companion: FormId, aggression: &dyn Fn(FormId) -> Option<i64>) -> Option<bool> {
        if !self.coop_game || !(self.is_dead(FormId::PLAYER_REF) || self.is_dead(self.follow_target(companion))) {
            return Some(self.hostility(actor, FormId::PLAYER_REF, aggression)?.is());
        }
        for player in self.living_players() {
            if self.hostility(actor, player, aggression)?.is() {
                return Some(true);
            }
        }
        Some(false)
    }

    /// [`Game::hostility_as`]; with `worn`, `other` is the player as another player wearing
    /// those disguises stands (`crate::coop_standing`, shared faction standing): its crimes
    /// and faction reactions read through them.
    fn hostility_wearing(&self, actor: FormId, other: FormId, aggression: &dyn Fn(FormId) -> Option<i64>, forced: bool, worn: Option<crate::coop_standing::Worn>) -> Option<Hostile> {
        if actor == other || actor == FormId::PLAYER_REF || self.is_coop_actor(actor) || !self.world.is_enabled(actor).unwrap_or(false) {
            return Some(Hostile::No);
        }
        // A fixture or combat-disabled actor never fights (issue #2431; SetCombatDisabled).
        if self.is_fixture(actor) || self.combat_disabled(actor) {
            return Some(Hostile::No);
        }
        let out = |r| self.extra.get(&r).is_some_and(|e| e.out_cold());
        let restrained = |r| self.extra.get(&r).is_some_and(|e| e.restrained);
        // A knocked-down player stays a target (unconscious.md §5.4) [design].
        let player_down = other == FormId::PLAYER_REF && self.extra.get(&other).is_some_and(|e| e.knocked_out.is_some() && !e.unconscious && !e.restrained);
        if self.is_dead(actor) || out(actor) || restrained(actor) || (out(other) && !player_down) {
            return Some(Hostile::No);
        }
        if forced && self.awareness.forced.contains(&(actor, other)) {
            return Some(Hostile::Forced);
        }
        if restrained(other) {
            return Some(Hostile::No);
        }
        if self.provocations.holds(actor, other) {
            return Some(Hostile::Grudge);
        }
        // Another player of a co-op game is attacked whenever the player would be
        // (`crate::coop`) [design]; with shared faction standing, through its own
        // disguises (`crate::coop_standing`).
        if self.is_coop_actor(other) {
            return self.hostility_wearing(actor, FormId::PLAYER_REF, aggression, true, self.standing_lens(other));
        }
        // The player's teammates "act and react as if in the player faction for the
        // purposes of combat. Other actors will treat the actor as if he were in the
        // player faction" [documented: GECK wiki SetPlayerTeammate]: a teammate never
        // attacks the player or another teammate; others attack a teammate when they would
        // attack the player; a teammate attacks whoever would attack the player, and
        // whoever its own records say [design: the companion keeps its own enmities, as
        // Boone's for the Legion] (`crate::followers`).
        let (mate, other_mate) = (self.is_teammate(actor), self.is_teammate(other));
        if mate && (other_mate || other == FormId::PLAYER_REF) {
            return Some(Hostile::No);
        }
        // A coward a script set on a player it would leave alone is no teammate's foe, and
        // its fight is the player's alone ([`Game::harmless_scripted_foe`], #6091).
        if other_mate {
            let against = self.hostile_to_party(actor, other, aggression)? && !self.harmless_scripted(actor, aggression)?;
            return Some(Hostile::of(against, Hostile::AsAgainstThePlayer));
        }
        if mate && self.harmless_scripted(other, aggression)? {
            return Some(Hostile::No);
        }
        // A companion set passive on the wheel (`FollowerSwitchAggressive` 0) leaves alone
        // whoever does not fight the player's side, its own enmities too; a grudge (a hit)
        // counted above [hypothesis: the wheel's Passive "follows your lead",
        // docs/spec-notes/companion-wheel.md §4].
        if mate && self.is_passive_teammate(actor) {
            return Some(Hostile::of(self.fights_the_players_side(other), Hostile::FightsThePlayersSide));
        }
        if mate && self.hostile_to_party(other, actor, aggression)? {
            return Some(Hostile::DefendsThePlayer);
        }
        if other == FormId::PLAYER_REF {
            if self.has_teammate_flag(actor) {
                return Some(Hostile::No);
            }
            // The player's crimes (`crate::crime`): its own crime enmity, else a flag on
            // one of its factions.
            let crime = match worn {
                Some(w) => self.crime_enemy_wearing(actor, w),
                None => self.crime_enemy(actor),
            };
            if crime {
                return Some(if self.player.crime_enemies.contains(&actor) { Hostile::CrimeEnemy } else { Hostile::FactionFlag });
            }
        } else {
            if !self.world.is_enabled(other).unwrap_or(false) {
                return Some(Hostile::No);
            }
            // A Frenzied actor (Aggression >= 3) attacks members of its own faction too
            // [observed: npc-behaviour-compare.md §16.7; documented: GECK wiki AI Data Tab].
            if self.kin_in_round(actor, other) && aggression(actor)? < 3 {
                return Some(Hostile::No);
            }
            // "Defensive Combat": "The actor will not attack an NPC or creature, unless he
            // is attacked first" [documented: GECK wiki Packages, Flags tab]; being
            // attacked is a grudge, which counts above.
            if self.package_has(actor, flags::DEFENSIVE_COMBAT) {
                return Some(Hostile::No);
            }
        }
        self.by_aggression(actor, other, aggression, worn)
    }

    /// The last rule of [`Game::hostility`]: `actor`'s Aggression against its faction
    /// relation to `other`, nothing else asked.
    fn by_aggression(&self, actor: FormId, other: FormId, aggression: &dyn Fn(FormId) -> Option<i64>, worn: Option<crate::coop_standing::Worn>) -> Option<Hostile> {
        let mut relation = match worn {
            Some(w) if other == FormId::PLAYER_REF => self.relation_wearing(actor, w),
            _ => self.relation_in_round(actor, other),
        };
        // "Cannot be set to be Friend or Ally to anyone" [documented: GECK wiki AI Data
        // Tab]: a Frenzied target loses Ally/Friend protection here as well as in
        // `Game::reaction_to`.
        if matches!(relation, 2 | 3) && other != FormId::PLAYER_REF && aggression(other).is_some_and(|a| a >= 3) {
            relation = 0;
        }
        let aggression = aggression(actor)?;
        let hostile = match aggression {
            a if a >= 3 => true,
            2 => relation != 2 && relation != 3,
            1 => relation == 1,
            _ => false,
        };
        Some(Hostile::of(hostile, Hostile::Aggression { aggression, relation }))
    }

    /// Whether `foe` is a harmless scripted foe of the player's: it fights the player only
    /// because a script told it to (StartCombat), the player has neither hit it nor given
    /// it a grudge, its records and the player's crimes leave the player alone, and it
    /// flees from every fight (its own Confidence Cowardly, not frenzied; a cornered
    /// coward that turns to fight stays one, [`Game::flees_every_fight`]). The
    /// player's teammates leave such an actor alone, and its fight is not set on them
    /// either (`Game::hostility`), so its allies have no fight against a teammate to take
    /// up [design, #6091: the StartCombat on the player that the Silver Rush intro gives
    /// its Cowardly customer (INFO 0x0012423E), which only makes him run out (#2520),
    /// drew Boone and ED-E on him and the Van Graffs on them, and failed Birds of a
    /// Feather (observed:
    /// smoke companion-silver-rush-intro-calm before the fix); whether the original's
    /// companions shoot him is observer check
    /// 6091-companions-scripted-fights-and-console-reputation]. A brave actor a script
    /// sets on the player is fought as before (General Oliver, observer-checks.md 217).
    pub fn harmless_scripted_foe(&mut self, foe: FormId) -> bool {
        let of_foe = self.aggression_kept(foe);
        self.harmless_scripted(foe, &|r| (r == foe).then_some(of_foe)).unwrap_or(false)
    }

    /// [`Game::harmless_scripted_foe`], read-only: `aggression` as for [`Game::hostility`].
    fn harmless_scripted(&self, foe: FormId, aggression: &dyn Fn(FormId) -> Option<i64>) -> Option<bool> {
        let player = FormId::PLAYER_REF;
        if foe == player || self.is_teammate(foe) || !self.awareness.forced.contains(&(foe, player)) || self.provocations.holds(foe, player) {
            return Some(false);
        }
        if self.awareness.get(foe).is_some_and(|a| a.alarms.iter().any(|x| x.cause == Cause::Hurt && x.owner == player)) {
            return Some(false);
        }
        if !self.flees_every_fight(foe) {
            return Some(false);
        }
        Some(!self.hostility_as(foe, player, aggression, false)?.is())
    }

    /// Whether `actor`'s own Confidence is Cowardly (read as [`Game::aggression_of`] reads
    /// Aggression) and it is not frenzied: [`Game::always_flees`] without `&mut` and
    /// without this fight's boosts. A coward cornered at its flee spot turns to fight
    /// (its rating raised), but it stays a coward a script set on the player: with the
    /// boost, the Silver Rush customer, cornered by the companions crowding the door,
    /// drew them on him again in a loaded smoke run [observed: smoke
    /// companion-silver-rush-intro-calm, #6091].
    fn flees_every_fight(&self, actor: FormId) -> bool {
        let code = crate::actor_values::CONFIDENCE;
        let e = self.extra.get(&actor);
        let base = e
            .and_then(|e| e.actor_values.get(&code))
            .copied()
            .unwrap_or_else(|| self.def_following(actor, |d| d.template_ai).and_then(|d| d.confidence).unwrap_or(2) as f64);
        let perm = e.and_then(|e| e.av_permanent.get(&code)).copied().unwrap_or(0.0);
        let temp = e.and_then(|e| e.av_temporary.get(&code)).copied().unwrap_or(0.0);
        let dmg = e.and_then(|e| e.av_damage.get(&code)).copied().unwrap_or(0.0);
        (base + perm + temp - dmg).round() as i64 <= 0 && !self.is_frenzied(actor)
    }

    /// Whether `actor`'s current package keeps it out of Alert: the package flag "No
    /// Combat Alert" [hypothesis: what the flag's name says; no source describes it].
    pub(crate) fn no_combat_alert(&mut self, actor: FormId) -> bool {
        self.current_package(actor).and_then(|p| self.package_def(&p)).is_some_and(|d| d.has(flags::NO_COMBAT_ALERT))
    }

    /// Whether `actor`'s current package has the flag "Continue During Combat" in a way
    /// that may keep it on its package while it is in a combat state (Alert, Combat,
    /// Lost). 399 of FalloutNV.esm's 4,163 packages set it [observed 2026-10-11]. When
    /// it does hold the actor is the AI's to decide by the package type and where the
    /// actor and its target are (`fnv_ai` alert, docs/design/alert.md §5.2, #2155): only
    /// on the way of a Travel-kind package, and on a Guard while the target is outside
    /// [`Game::guard_combat_radius`]. A held actor keeps carrying its package out instead
    /// of searching or closing in; its state, weapon and barks are as for any other actor.
    ///
    /// Not for a teammate of the player on a Follow package: it fights as any other
    /// actor does (closes in, its combat style's radius holding it) and follows again
    /// once the fight is over. Every follower's Follow package sets the flag [observed:
    /// FollowersVeronicaFollowPlayerDEFAULT, FollowersBooneFollowPlayerDEFAULT], and in
    /// the original a melee companion goes after its targets [observed: the owner's
    /// playtest 2026-11-04, #1534]; read as "follow on", Veronica only struck enemies
    /// that came to the player.
    pub fn continues_during_combat(&mut self, actor: FormId) -> bool {
        let Some(p) = self.current_package(actor) else { return false };
        let Some((on, follow)) = self.package_def(&p).map(|d| (d.has(flags::CONTINUE_DURING_COMBAT), d.ty == crate::package::PackageType::Follow)) else { return false };
        on && !(follow && self.is_teammate(actor))
    }

    /// How far from its post a Guard package with Continue During Combat lets its actor
    /// pursue a target: the package's location radius × fCombatGuardRadiusMult (1.5) or
    /// fCombatGuardRadiusMin (384), whichever is higher [documented: GECK wiki export,
    /// "Combat Package Flags"; the defaults are FalloutNV.esm's, read from the load order
    /// when a plugin sets them; observed: two Guard packages held their trooper so,
    /// docs/handoff/observer-checks.md check 106].
    pub fn guard_combat_radius(&self, def: &crate::package::PackageDef) -> f32 {
        let mult = crate::combat::setting(self, "fCombatGuardRadiusMult", 1.5) as f32;
        let min = crate::combat::setting(self, "fCombatGuardRadiusMin", 384.0) as f32;
        let radius = def.location.filter(|l| !matches!(l.kind, crate::package::LocationKind::InCell(_))).map_or(0, |l| l.radius.max(0));
        (radius as f32 * mult).max(min)
    }

    fn waiting_to_ambush(&self, actor: FormId) -> bool {
        matches!(self.awareness.state(actor), State::Normal | State::Alert)
            && self.extra.get(&actor).is_some_and(|e| {
                !e.package_goal_met
                    && e.ai_phase == Some(crate::ai::AiPhase::There)
                    && e.current_package.and_then(|p| self.package_def(&p)).is_some_and(|p| p.ty == crate::package::PackageType::Ambush)
            })
    }

    fn ambush_anchor(&self, reference: FormId) -> Option<crate::detection::AmbushAnchor> {
        let placed = self.world.placed.get(reference);
        let (cell, pos, rot) = match self.world.peek(reference) {
            Some(state) => (state.cell, state.pos, state.rot),
            None => {
                let placed = placed?;
                (placed.cell, placed.pos, placed.rot)
            }
        };
        Some(crate::detection::AmbushAnchor {
            reference,
            cell: cell?,
            pos,
            rot: placed.and_then(|p| p.primitive).map(|_| rot),
        })
    }

    fn ambush_sighting(&self, actor: FormId, target: FormId, at: [f32; 3]) -> Option<crate::detection::AmbushSighting> {
        use crate::package::LocationKind;

        let package = self.extra.get(&actor)?.current_package?;
        let anchor = match self.package_def(&package)?.location2.map(|l| l.kind) {
            Some(LocationKind::NearReference(reference)) => Some(self.ambush_anchor(reference?)?),
            Some(LocationKind::NearLinked) => Some(self.ambush_anchor(self.linked_ref(actor)?)?),
            Some(LocationKind::NearCurrent) | None => Some(self.ambush_anchor(actor)?),
            _ => None,
        };
        Some(crate::detection::AmbushSighting { package, cell: self.cell_of(target)?, at, anchor })
    }

    /// The engine measured `target` from `detector` at `at` (game space): when the
    /// detector would attack the target, the measurement feeds its detection state.
    /// What others do is no threat; a target it no longer would attack is forgotten.
    pub fn observe_threat(&mut self, detector: FormId, target: FormId, det: &Detection, at: [f32; 3]) {
        if target == FormId::PLAYER_REF && det.band == Band::Detected {
            if let Some(left) = self.awareness.ran_out.remove(&detector) {
                self.provocations.notes.push(crate::provocation::Note::RunawaySees { actor: detector, after: self.time - left });
            }
        }
        if self.waiting_to_ambush(detector) {
            // [design] Keep the measured location even for a package target that is neutral.
            // The trigger must contain this sighting and the target's current position.
            if det.band == Band::Detected {
                let sighting = self.ambush_sighting(detector, target, at);
                if let Some((sample, _)) = self.detection.pairs.get_mut(&(detector, target)).filter(|(sample, time)| {
                    sample.band == Band::Detected && *time == self.time
                }) {
                    sample.ambush_sighting = sighting;
                }
            }
            // A real hit or call for help can interrupt the wait. Only its owner can
            // advance the resulting Alert with ordinary detection outside the trigger.
            if !self.awareness.get(detector).is_some_and(|a| a.alarms.iter().any(|alarm| {
                alarm.owner == target && alarm.expires > self.time && matches!(alarm.cause, Cause::Hurt | Cause::Ally)
            })) {
                return;
            }
        }
        if !self.would_attack(detector, target) {
            let knocked_out = self.knockout(detector).is_some() || self.knockout(target).is_some();
            self.awareness.unreachable_noticed.remove(&(detector, target));
            if let Some(a) = self.awareness.actors.get_mut(&detector) {
                if knocked_out {
                    a.forget_target(target);
                } else {
                    a.forget(target);
                }
            }
            return;
        }
        if self.neutral_out_of_reach(detector, target, at) {
            return;
        }
        let mut det = *det;
        if det.cloaked && !self.fights_cloaked(detector, target) {
            if !det.loud && !self.knows_of(detector, target) {
                return;
            }
            // Something to look for, not to fight (#9881). The pair's own record keeps the
            // band measured.
            if det.band == Band::Detected {
                det.band = Band::Noticed;
            }
        }
        let det = &det;
        if self.waits_to_join(detector, target, det) {
            return;
        }
        let t = self.awareness_timers();
        let now = self.time;
        match det.band {
            Band::Detected => {
                self.awareness.unreachable_noticed.remove(&(detector, target));
            }
            Band::Noticed => {
                if let Some(&until) = self.awareness.unreachable_noticed.get(&(detector, target)) {
                    if now < until {
                        return;
                    }
                    self.awareness.unreachable_noticed.remove(&(detector, target));
                }
            }
            Band::Hidden => {}
        }
        // Nothing to keep for a hidden hostile the actor knows nothing of.
        if det.band == Band::Hidden && !self.awareness.actors.contains_key(&detector) {
            return;
        }
        let me = position(self, detector);
        let a = self.awareness.actors.entry(detector).or_default();
        a.at = me.or(a.at);
        a.observe(target, det, at, now, &t);
        if det.band == Band::Detected && self.awareness.forced.contains(&(detector, target)) {
            self.awareness.found_out.insert((detector, target));
        }
    }

    /// Whether `actor` has a reason to look out for `other` already: it is in a combat state
    /// (about anyone), or `other` is on its alert or target list (it heard a shot of
    /// `other`'s, was hurt by it, was called by an ally, or a script set it on `other`).
    ///
    /// Without one, a hostile takes up no search over a cloaked `other` that it perceives by
    /// its steps or by its own skill alone ([`Detection::cloaked`]); a fight takes more
    /// ([`Self::fights_cloaked`])
    /// [design, #9149, the simplest rule that fits every trial of the original (observed:
    /// one hostile, no walk tried): a player standing still with a Stealth Boy was never
    /// noticed, down to about 170 units, while by the formula the hostile's skill term
    /// alone, with no sneak skill against it as the player does not sneak, is above
    /// fSneakNoticedMin there; one running was detected out to about 1,200 units, and no
    /// fight began]. The detection value stays the formula's, so GetDetected and the sneak
    /// word's `[DETECTED]` read a running one as detected, as observed. A walk was not tried:
    /// observer check 9149-stealth-boy-walk-and-distance.
    pub fn knows_of(&self, actor: FormId, other: FormId) -> bool {
        self.awareness.get(actor).is_some_and(|a| a.state.in_combat() || a.targets.contains_key(&other) || a.alarms.iter().any(|x| x.owner == other && x.expires > self.time))
    }

    /// A change of state happened: kept for the log and the alarms, and said aloud.
    pub(crate) fn note_change(&mut self, c: Change) {
        // When it first fought in this fight, for the alarms' first starter.
        if c.to == State::Combat {
            self.awareness.tactics.searched.retain(|(actor, _), _| *actor != c.actor);
            self.awareness.tactics.started.entry(c.actor).or_insert(c.time);
        }
        self.awareness.changes.push(c);
        // [design] An unloaded actor's awareness can settle without audible barks.
        if let Some(topic) = c.from.topic_to(c.to).filter(|_| self.present_in_loaded_space(c.actor, None)) {
            self.detection_bark(c.actor, c.about, topic);
        }
    }

    /// Whether `actor` takes up a fight with a cloaked `other` it detects: it fights already
    /// (anyone; Combat or Lost), or `other` hurt it, an ally called it against `other`, or a
    /// script set it on `other`. A noise alone, a shot included, has it search [observed:
    /// 2026-12-24, one hostile, a shot past it from 600 units by a player under a Stealth
    /// Boy: detected for about 5 s, it came within 148 units, no fight; nor did being
    /// detected begin one in any other trial, #9149, #9881]. That a hit or a call does begin
    /// one is [hypothesis]: neither was tried.
    pub fn fights_cloaked(&self, actor: FormId, other: FormId) -> bool {
        self.awareness.get(actor).is_some_and(|a| {
            matches!(a.state, State::Combat | State::Lost)
                || a.scripted.contains(&other)
                || a.alarms.iter().any(|x| x.owner == other && x.expires > self.time && matches!(x.cause, Cause::Hurt | Cause::Ally))
        })
    }

    /// `actor` finished a search for `about` without finding a navmesh path to any search
    /// point (#3031) [design]: drop its unreachable alarm and suppress re-raising
    /// `Cause::Noticed` for `about` for [`Timers::alarm`] seconds so it can return to
    /// `Normal` and carry out its package. Real detection (`Band::Detected`) clears the
    /// suppression immediately and enters `Combat`.
    pub fn abandon_unreachable_alert(&mut self, actor: FormId, about: FormId) {
        let t = self.awareness_timers();
        let now = self.time;
        self.awareness.unreachable_noticed.insert((actor, about), now + t.alarm);
        let Some(a) = self.awareness.actors.get_mut(&actor) else { return };
        match a.state {
            State::Alert => {
                a.alarms.retain(|x| x.owner != about);
                self.awareness.tactics.searched.remove(&(actor, about));
            }
            State::Lost => {
                a.alarms.retain(|x| !(x.owner == about && x.cause == Cause::Noticed));
                if let Some(target) = a.targets.get_mut(&about).filter(|x| x.band == Band::Noticed) {
                    target.band = Band::Hidden;
                    target.hidden_since.get_or_insert(now);
                }
            }
            _ => {}
        }
    }

    /// `actor` was moved to another space (`MoveTo` / `Ai::relocate`, #3031) [design]:
    /// alarms carry coordinates without a space, so drop alarms from the previous space
    /// and any unreachable-noticed cooldowns from it.
    pub fn clear_stale_space_alarms(&mut self, actor: FormId) {
        let now = self.time;
        self.awareness.unreachable_noticed.retain(|&(a, _), _| a != actor);
        if let Some(a) = self.awareness.actors.get_mut(&actor) {
            a.alarms.clear();
            for target in a.targets.values_mut() {
                if target.band == Band::Noticed {
                    target.band = Band::Hidden;
                    target.hidden_since.get_or_insert(now);
                }
            }
        }
    }

    /// `detector` would attack `target` only as a Very Aggressive actor attacks a
    /// Neutral (no grudge, no forced fight, not the player), it has an aggro radius
    /// that its package allows, and `at` (where it measured the target) is outside that
    /// radius, and it is not already fighting `target`: it leaves the target alone for
    /// now [hypothesis, #2547: HELIOS One's guard dogs (CrDogNCRAggressive, Very
    /// Aggressive, aggro radius 2,000 on) went for the NCR troopers 2,800 units off,
    /// which the owner never saw in the original; the radius is the one distance the
    /// records give such an actor; observer checks 144 and 163]. A fight with a third
    /// party (such as the player) does not drop the bound for unrelated Neutral
    /// bystanders [design, #3459].
    /// The player is left to the aggro radius rules ([`Game::aggro_tick`]) and the
    /// on-sight rule as before.
    pub(crate) fn neutral_out_of_reach(&mut self, detector: FormId, target: FormId, at: [f32; 3]) -> bool {
        // A fight once begun with `target` goes on wherever `target` runs [design].
        if target == FormId::PLAYER_REF
            || detector == FormId::PLAYER_REF
            || self.awareness.get(detector).is_some_and(|a| matches!(a.state, State::Combat | State::Lost) && a.targets.contains_key(&target))
        {
            return false;
        }
        if self.awareness.forced.contains(&(detector, target)) || self.provocations.holds(detector, target) {
            return false;
        }
        if self.aggression_kept(detector) != 2 || self.relation_in_round(detector, target) != 0 {
            return false;
        }
        let Some(radius) = self.aggro_radius(detector) else { return false };
        if !self.package_allows_aggro(detector) {
            return false;
        }
        let Some(me) = position(self, detector) else { return false };
        let d = ((me[0] - at[0]).powi(2) + (me[1] - at[1]).powi(2) + (me[2] - at[2]).powi(2)).sqrt() as f64;
        d > radius
    }

    /// Raise a detection event for the engine to measure (CreateDetectionEvent, an
    /// impact, an explosion).
    pub fn queue_detection_event(&mut self, ev: DetectionEvent) {
        self.awareness.events.push(ev);
    }

    /// Take the events raised since the last call.
    pub fn take_detection_events(&mut self) -> Vec<DetectionEvent> {
        std::mem::take(&mut self.awareness.events)
    }

    /// `detector` measured `ev` at `det`: one that would attack the event's owner, is not
    /// in Combat and detects it (above −20) is alarmed [documented: Category:Detection,
    /// "Actors ignore the event if they would not act aggressively toward its owner, or if
    /// they are already in Combat"]. Returns whether it was.
    pub fn hear_event(&mut self, detector: FormId, ev: &DetectionEvent, det: &Detection) -> bool {
        // [design] A noise by itself does not interrupt a waiting Ambush.
        // SetActorsAI 0: it processes no detection [documented: GECK wiki SetActorsAI].
        if det.band == Band::Hidden
            || self.ai_off(detector)
            || self.awareness.state(detector) == State::Combat
            || self.waiting_to_ambush(detector)
            || !self.would_attack(detector, ev.owner)
        {
            return false;
        }
        if self.neutral_out_of_reach(detector, ev.owner, ev.at) {
            return false;
        }
        let t = self.awareness_timers();
        let now = self.time;
        self.awareness.actors.entry(detector).or_default().alarm(ev.owner, ev.at, det.value, Cause::Event(ev.kind), now, &t);
        true
    }

    /// `actor` was hurt by `by`, who stands at `at`: an alarm at the attacker's position
    /// when the actor would attack it [documented: Normal → Alert when a hostile hurts the
    /// detector, an event at the hostile's position]. Returns whether it was alarmed.
    pub fn hurt_by(&mut self, actor: FormId, by: FormId, at: [f32; 3]) -> bool {
        if !self.would_attack(actor, by) {
            return false;
        }
        let t = self.awareness_timers();
        let now = self.time;
        self.awareness.actors.entry(actor).or_default().alarm(by, at, 0.0, Cause::Hurt, now, &t);
        true
    }

    /// After a round's pairs, before [`Game::settle_awareness`], with the old pairs
    /// forgotten (`Detections::forget_older_than`): a target whose pair is not in the table
    /// counts as hidden ([`Awareness::lose_unmeasured`]), and a Lost actor outside the
    /// loaded area gives its search up in time ([`Awareness::give_up_search`], #3390).
    /// Only the engine's rounds call this,
    /// and a round measures every pair within reach (none waits its turn): without them
    /// (headless runs) nothing is ever measured, and that hides nobody.
    ///
    /// Left as they are: actors with their AI off (SetActorsAI 0, `tai`), which measure
    /// nothing and do not search; and the player as a target while nobody's sight of the
    /// player is measured (`tdetect`, the test aid that leaves the player unseen).
    pub fn lose_unmeasured(&mut self, loaded: &BTreeSet<FormId>) {
        // Loaded actors can go unmeasured because of distance or knockout. An
        // unmeasured initial order can also wait for its first measurement offscreen.
        let actors = &self.awareness.actors;
        self.awareness.forced.retain(|(actor, target)| {
            (loaded.contains(actor) && loaded.contains(target)) || actors.get(actor).is_some_and(|a| a.scripted.contains(target))
        });
        let t = self.awareness_timers();
        let now = self.time;
        let ids: Vec<FormId> = self.awareness.actors.keys().copied().filter(|&id| !self.ai_off(id)).collect();
        let detection = &self.detection;
        for id in ids {
            let Some(a) = self.awareness.actors.get_mut(&id) else { continue };
            a.lose_unmeasured(now, |o| (o == FormId::PLAYER_REF && !detection.measures_player) || detection.pairs.contains_key(&(id, o)));
            if !loaded.contains(&id) {
                a.give_up_search(now, &t);
            }
        }
    }

    /// `seconds` of play passed while a menu held the game (an hour of a wait or a sleep,
    /// `fnv_ai::Ai::pass_time`; `Game::time` stands still meanwhile): every actor's
    /// awareness ages by them, with nothing measured in between, before the actors walk
    /// [hypothesis, #8958: what the original's detection does during a wait is not
    /// documented; observer check 8958-alert-through-a-wait]. So an alarm older than
    /// [`Timers::alarm`] has run out and its Alert ends; a fighter whose targets stayed
    /// undetected goes Lost, and a Lost search gives up as out of the loaded area
    /// ([`Awareness::give_up_search`]: the hour's walk carries out no search). Without
    /// it, the clock that times alarms stood still while the searchers walked for the
    /// hour to the spot they searched, where the player waited, and fought at once when
    /// the menu closed. Left as they are: actors with their AI off, a target a script's
    /// StartCombat gave and not measured since ([`Awareness::lose_unmeasured`]), and the
    /// player while nobody's sight of it is measured (`tdetect`). The changes are told as
    /// any settle's; the Detection lines are not said in a menu ([`Game::detection_bark`]).
    pub fn pass_awareness_time(&mut self, seconds: f64) {
        if seconds <= 0.0 {
            return;
        }
        self.awareness.age_kept(seconds);
        if self.awareness.actors.is_empty() {
            return;
        }
        let now = self.time;
        let t = self.awareness_timers();
        let unseen_player = !self.detection.measures_player;
        let ids: Vec<FormId> = self.awareness.actors.keys().copied().filter(|&id| !self.ai_off(id)).collect();
        for &id in &ids {
            let Some(a) = self.awareness.actors.get_mut(&id) else { continue };
            // As `Awareness::lose_unmeasured`, but a target detected at `now` too: the
            // clock stands in the menu, so that was the last round before it.
            let kept = |o: FormId| a.scripted.contains(&o) || (o == FormId::PLAYER_REF && unseen_player);
            for (o, x) in &mut a.targets {
                if x.band != Band::Hidden && !kept(*o) {
                    x.band = Band::Hidden;
                    x.hidden_since.get_or_insert(now);
                }
            }
            for x in &mut a.alarms {
                if x.quick_drop && !kept(x.owner) {
                    x.hidden_since.get_or_insert(now);
                }
            }
            a.age(seconds);
        }
        // Combat to Lost first (the search's alarms are raised now), then the search
        // given up and Lost to Normal.
        self.settle_awareness();
        for id in ids {
            let Some(a) = self.awareness.actors.get_mut(&id) else { continue };
            // Its targets have been hidden since the waited time began.
            a.give_up_search(now, &t);
        }
        self.settle_awareness();
    }

    /// [design] A pursuit counts for the player while its actor is present in the
    /// player's loaded space or shares its cell-less headless world. Offscreen
    /// awareness can time out normally.
    pub fn player_in_combat(&self) -> bool {
        let player = FormId::PLAYER_REF;
        let space = self.space_of(player);
        self.awareness.actors.iter().any(|(&id, a)| a.hunts(player) && self.present_in_loaded_space(id, space))
    }

    /// After a round of measurements: every actor's alarms and targets time out and its
    /// state changes as documented; the changes are kept for the engine
    /// ([`Awarenesses::take_changes`]) and the Detection topics are said
    /// ([`Game::detection_bark`]). Actors that are gone or dead are dropped.
    pub fn settle_awareness(&mut self) {
        let t = self.awareness_timers();
        let now = self.time;
        // Knockout and other temporary attack restrictions can empty the target list.
        // A script's order lives separately so a later detection can resume the fight.
        let mut forced = std::mem::take(&mut self.awareness.forced);
        // A restrained actor's own orders go (#7362); one against a restrained target stays
        // (StartCombat may target it, #4990).
        let restrained = |g: &Self, r: FormId| g.extra.get(&r).is_some_and(|e| e.restrained);
        forced.retain(|&(actor, target)| {
            self.present(actor) && !self.is_dead(actor) && !self.is_fixture(actor) && !self.combat_disabled(actor) && !restrained(self, actor)
                && (target == FormId::PLAYER_REF || self.present(target)) && !self.is_dead(target)
        });
        self.awareness.forced = forced;
        self.awareness.unreachable_noticed.retain(|_, until| *until > now);
        self.awareness.under_fire.forget_older(now);
        self.share_sightings();
        let ids: Vec<FormId> = self.awareness.actors.keys().copied().collect();
        for id in ids {
            if !self.present(id) || self.is_dead(id) || self.extra.get(&id).is_some_and(|e| e.dead) {
                self.awareness.actors.remove(&id);
                self.awareness.unreachable_noticed.retain(|&(a, _), _| a != id);
                self.provocations.calm(id);
                self.awareness.tactics.calm(id);
                continue;
            }
            // A fixture or combat-disabled actor keeps no targets or alarms, from whatever
            // gave them (an ally's call, a hit, a crime): it stays Normal
            // (`Game::is_fixture`, `Game::combat_disabled`, issue #2431). So does a
            // restrained one: SetRestrained 1 on a combatant ended its combat, IsInCombat 0
            // from the next sample [observed: captures run15b_t1 and run15b_t2,
            // actor-behaviour.md] (#7362).
            if self.is_fixture(id) || self.combat_disabled(id) || restrained(self, id) {
                if let Some(a) = self.awareness.actors.remove(&id).filter(|a| a.state != State::Normal) {
                    self.awareness.changes.push(Change { actor: id, from: a.state, to: State::Normal, time: now, about: None, cause: None, at: None, value: None });
                }
                self.provocations.calm(id);
                self.awareness.tactics.calm(id);
                continue;
            }
            // Targets and alarm owners that died or went are forgotten, and so are those
            // knocked out: no longer a threat until they are up and seen again
            // (docs/spec-notes/unconscious.md §3) [design, owner request 2026-10-17]. A
            // dead player is forgotten too, whether or not the engine measures it again:
            // a fighter whose targets are all dead goes back to Normal and says
            // CombatToNormal, not CombatToLost [documented: Category:Detection, "Combat
            // --> Normal … no targets in my combat list (i.e. they're all dead …)";
            // docs/spec-notes/combat-dialogue.md §5].
            // [design] Forget each downed body separately. Living guests keep their
            // own target entries even when the host supplies their faction standing.
            let gone: Vec<FormId> = {
                let a = &self.awareness.actors[&id];
                let gone = |o: FormId| if o == FormId::PLAYER_REF { self.is_dead(o) } else { !self.present(o) || self.is_dead(o) || self.knockout(o).is_some() };
                a.targets.keys().copied().chain(a.alarms.iter().map(|x| x.owner)).filter(|&o| gone(o)).collect()
            };
            let may_alert = !self.no_combat_alert(id);
            let forced = &self.awareness.forced;
            let a = self.awareness.actors.get_mut(&id).expect("listed");
            // A knockout can remove the target before the first usable measurement.
            // The pending marker follows the order's lifetime, even with no active target.
            a.scripted.retain(|&target| forced.contains(&(id, target)));
            for o in gone {
                a.forget_target(o);
            }
            // With nobody it detects left to fight, whoever is firing at it (#9602).
            self.turn_to_shooters(id, &t);
            let forced = &self.awareness.forced;
            let a = self.awareness.actors.get_mut(&id).expect("listed");
            let change = a.settle_retaining(id, now, &t, may_alert, |target| forced.contains(&(id, target)));
            if self.tweaks.hostiles_prefer_player {
                self.prefer_player(id, change.is_some_and(|c| c.to == State::Combat));
            }
            let a = self.awareness.actors.get_mut(&id).expect("listed");
            let idle_due = a.state.idle_topic().is_some() && a.next_idle_bark.is_some_and(|due| now >= due);
            let schedule = a.state.idle_topic().is_some() && (a.next_idle_bark.is_none() || idle_due);
            if schedule {
                let wait = t.idle_bark.0 + (t.idle_bark.1 - t.idle_bark.0).max(0.0) * self.awareness.unit();
                self.awareness.actors.get_mut(&id).expect("listed").next_idle_bark = Some(now + wait);
            }
            let a = &self.awareness.actors[&id];
            let (state, about) = (a.state, a.search_alarm().map(|x| x.owner).or(a.combat_target().map(|x| x.0)));
            if let Some(c) = change {
                // Back in Normal: the fights it took up because it was hit are over.
                if c.to == State::Normal {
                    self.provocations.calm(id);
                    self.awareness.tactics.calm(id);
                }
                self.note_change(c);
            } else if idle_due {
                if let Some(topic) = state.idle_topic().filter(|_| self.present_in_loaded_space(id, None)) {
                    self.detection_bark(id, about, topic);
                }
            }
            // Whether it still would attack the player it searches for, for
            // [`Game::searches_for_player`] (#3139), or beside whose companion's fight it
            // stands, for [`Game::in_players_fight`] (#9444), asked here where the rule may be
            // worked out (`&mut`).
            let searches_player = state.searching() && self.awareness.actors.get(&id).is_some_and(|a| a.hunts(FormId::PLAYER_REF));
            if (searches_player || self.in_fight_beside_player(id)) && !self.would_attack(id, FormId::PLAYER_REF) {
                self.awareness.calm_to_player.insert(id);
            } else {
                self.awareness.calm_to_player.remove(&id);
            }
            if state == State::Normal && self.awareness.actors.get(&id).is_some_and(|a| a.alarms.is_empty() && a.targets.is_empty() && a.scripted.is_empty()) {
                self.awareness.actors.remove(&id);
            }
        }
        let actors = &self.awareness.actors;
        self.awareness.calm_to_player.retain(|id| actors.contains_key(id));
    }

    /// Whether `actor` takes part in the player's danger as the HUD and the level-up gate
    /// count it ([`Game::fights_player`], [`Game::searches_for_player`], #3139): alive,
    /// neither disabled nor deleted (a disabled reference is out of the game, as
    /// `Game::hostility_as` and [`Game::settle_awareness`] already treat it [design]; one
    /// the world does not hold is left to the settle, which drops it),
    /// its AI running (not SetActorsAI 0 or `tai`: the actor's AI does not run [documented:
    /// GECK wiki SetActorsAI]; such an actor searches for nobody, [`Game::lose_unmeasured`]),
    /// and neither a fixture nor combat-disabled ([`Game::is_fixture`],
    /// [`Game::combat_disabled`]: they never fight).
    fn takes_part_against_player(&self, actor: FormId) -> bool {
        let out = self.world.is_enabled(actor).is_ok_and(|on| !on) || self.world.peek(actor).is_some_and(|r| r.deleted());
        !self.is_dead(actor) && !out && !self.ai_off(actor) && !self.is_fixture(actor) && !self.combat_disabled(actor)
    }

    /// Whether `actor`'s fight can reach the player: it stands in the loaded area of the
    /// player's space, as [`Game::player_in_combat`] counts a pursuit. A persistent actor
    /// left in Combat with the player across the map, or one in no cell (a StartCombat
    /// order not measured since, which [`Awareness::lose_unmeasured`] keeps), fights
    /// nobody the player can meet [design: #8268, a Powder Ganger 50,000 units off "in no
    /// cell" held the sneak word on `[COMBAT]` at Black Mountain]. An actor in no cell
    /// that stands within [`CELLESS_FIGHT_REACH`] of a player outdoors (or in no cell
    /// either) does reach it: PlaceAtMe copies the player's cell, which can be none
    /// outdoors, so a foe placed beside the player can have none [hypothesis]. So does one
    /// in no cell within that reach of a player indoors when its own placement is the
    /// player's interior [hypothesis: #9285, a script-enabled persistent super mutant of
    /// the player's cell fought it "in no cell" and the word stayed `[HIDDEN]`]. An actor
    /// outdoors in the player's worldspace is where its position is: the grid cell at its
    /// position must be loaded, not the cell it was last given, which can lag behind it
    /// [design: #9137, a Lobotomite fighting the player 385 units off kept a cell that was
    /// not loaded, so the sneak word showed `[DETECTED]` and not `[DANGER]`].
    fn fight_reaches_player(&self, actor: FormId) -> bool {
        let player = FormId::PLAYER_REF;
        // An actor this world does not hold at all: a script-created one while the engine
        // has lent the live world elsewhere (its HUD, compass and XP meter ask between
        // `nvf_play::script::with_world` steps). Where it stands is not known here, so
        // its fight counts, as before #8268 [observed: smoke `hud-sneak-left-behind`].
        if self.world.peek(actor).is_none() && self.world.placed.get(actor).is_none() {
            return true;
        }
        if self.present_in_loaded_space(actor, self.space_of(player)) {
            return true;
        }
        let pos = |r: FormId| self.world.peek(r).map(|s| s.pos).or_else(|| self.world.placed.get(r).map(|p| p.pos));
        if let Some(cell) = self.cell_of(actor) {
            // Outdoors in the player's worldspace, it stands in the grid cell its position
            // falls in, whatever cell it was last given: a Lobotomite fighting the player
            // 385 units off kept a cell that was not loaded and the sneak word stayed
            // `[DETECTED]` [observed: #9137's report log; why its cell lagged: not known].
            let world = self.world.placed.world_of(cell);
            let stands = world.is_some() && world == self.space_of(player);
            let grid = pos(actor).and_then(|at| self.world.placed.exterior_cell_at(cell, at));
            return stands && grid.is_some_and(|g| self.loaded_cells.contains(&g)) && self.present(actor);
        }
        if !self.present(actor) {
            return false;
        }
        // The player indoors: a cell-less actor's position is in that cell's frame only
        // when the actor belongs there, its own placement is the player's interior (a
        // persistent, initially disabled foe a script enabled there had no game-side cell
        // while it fought the player, #9285 [observed: report log]; why it had none is not
        // known). Any other cell-less actor's position says nothing about that cell.
        if let Some(here) = self.cell_of(player).filter(|&c| self.world.placed.world_of(c).is_none()) {
            if self.world.placed.get(actor).and_then(|p| p.cell) != Some(here) {
                return false;
            }
        }
        let (Some(a), Some(p)) = (pos(actor), pos(player)) else { return false };
        (a[0] - p[0]).hypot(a[1] - p[1]) <= CELLESS_FIGHT_REACH
    }

    /// Whether `actor` fights the player: in Combat with the player as its target as
    /// [`Game::fighting_target_of`] reads it (ITR's ForceCombatTarget first, as the
    /// player reports' snapshot and GetCombatTarget read it, #9137), taking part
    /// (`Game::takes_part_against_player`), and where its fight can reach the player
    /// (`Game::fight_reaches_player`). The sneak word's `[DANGER]`.
    pub fn fights_player(&self, actor: FormId) -> bool {
        self.fighting_target_of(actor) == Some(FormId::PLAYER_REF)
            && self.takes_part_against_player(actor)
            && self.fight_reaches_player(actor)
    }

    /// Whether `actor` searches for the player: Alert or Lost with the player on its
    /// target or alert list, taking part (`Game::takes_part_against_player`), not with
    /// the player ([`Game::with_player`], #1159), and an actor that would attack the
    /// player at its last settle ([`Awarenesses::calm_to_player`]). The sneak word's
    /// `[CAUTION]` [hypothesis: the word means someone hostile searches for the player,
    /// [`Game::player_sneak_state`]]. Alert and Lost are the states of an actor that has
    /// noticed or lost "an actor it would attack" [documented: GECK wiki
    /// Category:Detection]: one searching for a player it would no longer attack (an
    /// Unaggressive creature's search carried over in a save, #3139) is not hunting it.
    pub fn searches_for_player(&self, actor: FormId) -> bool {
        self.awareness.get(actor).is_some_and(|a| a.state.searching() && a.hunts(FormId::PLAYER_REF))
            && !self.awareness.calm_to_player.contains(&actor)
            && !self.with_player(actor)
            && self.takes_part_against_player(actor)
    }

    /// Whether `actor` hunts the player itself (the level-up gate counts it, and more:
    /// [`Game::in_players_fight`]): in Combat with the player on its target or alert
    /// list, taking part and where its fight can reach the player (as
    /// [`Game::fights_player`], #8268), or searching for the player
    /// ([`Game::searches_for_player`]).
    pub fn hunts_player(&self, actor: FormId) -> bool {
        let Some(a) = self.awareness.get(actor) else { return false };
        match a.state {
            State::Combat => a.hunts(FormId::PLAYER_REF) && self.takes_part_against_player(actor) && self.fight_reaches_player(actor),
            State::Alert | State::Lost => self.searches_for_player(actor),
            State::Normal => false,
        }
    }

    /// Whether `actor` is in the player's fight, which holds the level-up menu and the
    /// reputation box (`crate::experience::hunters`, `nvf_play::after_combat`): it hunts
    /// the player ([`Game::hunts_player`]), or it is in the fight without having the
    /// player on its lists ([`Game::in_fight_beside_player`]) and would attack the player
    /// at its last settle, takes part, is not with the player, and stands within
    /// [`crate::combat_group::ALARM_RADIUS`] of the player where its fight can reach it
    /// [design, #9444: the owner's rule of 2026-10-16, no level-up menu until the player
    /// is out of combat and nobody looks for them; when one enemy dies, the next holds
    /// the menu whomever of the player's side it was called about]. An actor whose alarm
    /// ran out or whose search ended is out of the fight.
    /// Not the sneak word's rule: a fight with a companion is not the player's `[DANGER]`.
    pub fn in_players_fight(&self, actor: FormId) -> bool {
        if self.hunts_player(actor) {
            return true;
        }
        let near = || match (position(self, actor), position(self, FormId::PLAYER_REF)) {
            (Some(a), Some(p)) => (a[0] - p[0]).hypot(a[1] - p[1]) <= crate::combat_group::ALARM_RADIUS,
            _ => true,
        };
        self.in_fight_beside_player(actor)
            && !self.awareness.calm_to_player.contains(&actor)
            && !self.with_player(actor)
            && self.takes_part_against_player(actor)
            && self.fight_reaches_player(actor)
            && near()
    }

    /// Whether `actor` is in a fight with the player's side without hunting the player
    /// itself: in a combat state about an actor with the player ([`Game::with_player`]; an
    /// alarm names the first of the foe's side to start, [`Game::first_starter`], who can
    /// be a companion), or called by an ally ([`Cause::Ally`]) about the player's side and
    /// still Normal (its package forbids Alert, or it has not settled since the call).
    fn in_fight_beside_player(&self, actor: FormId) -> bool {
        let Some(a) = self.awareness.get(actor) else { return false };
        if a.hunts(FormId::PLAYER_REF) {
            return false;
        }
        let ours = |o: FormId| o == FormId::PLAYER_REF || self.with_player(o);
        match a.state {
            State::Normal => a.alarms.iter().any(|x| x.cause == Cause::Ally && ours(x.owner)),
            _ => a.targets.keys().copied().chain(a.alarms.iter().map(|x| x.owner)).any(ours),
        }
    }

    /// `actor` says its line of the Detection topic `topic` about `about` (the
    /// conditions' target), when the load order has the topic, the actor is not already
    /// speaking and no conversation or menu holds the game [documented: Detection Tab],
    /// and neither it nor a member of its group near it has said a line of the same kind
    /// within the cooldown ([`Timers::bark_cooldown`], [`Game::bark_mates`]). A warning
    /// (GuardTrespass) has no cooldown: each of the warnings, `fAITrespassWarningTimer`
    /// apart, is said (`crate::aggro`, `crate::crime`) [design: the 15 s cooldown kept the
    /// second warning silent]; and it cuts a hello the actor is still saying [design: a
    /// Gomorrah guard's hello as the player came near silenced his first warning, smoke
    /// `warning-guard-draws`, 2026-10-25].
    pub fn detection_bark(&mut self, actor: FormId, about: Option<FormId>, topic: &'static str) {
        let warning = topic == "GuardTrespass";
        let hello_only = self.speech.iter().filter(|s| s.speaker == actor).all(|s| s.hello) && !self.dialogue.as_ref().is_some_and(|c| c.actor == actor);
        if self.time_held() || self.talks_with_player(actor) || (self.is_talking(actor) && !(warning && hello_only)) {
            return;
        }
        let data = self.data;
        let Some(t) = data.by_edid(topic).filter(|t| data.topic_defs.contains_key(t)) else { return };
        let cooldown = self.awareness_timers().bark_cooldown;
        let now = self.time;
        let kind = bark_kind(topic);
        let at = position(self, actor);
        self.awareness.said.retain(|s| now - s.time < cooldown);
        let said = self.awareness.said.clone();
        if let Some(by) = held_back_by(&said, kind, at, |other| self.bark_mates(actor, other)).filter(|_| !warning) {
            self.awareness.held_back.push((topic, actor, by));
            return;
        }
        let line = self.say(actor, about, t, false);
        if line.is_some() {
            self.awareness.said.push(Said { kind, speaker: actor, at: at.unwrap_or_default(), time: now });
            // A nearby group-mate answers it (FleeResponse, StartCombatResponse …;
            // `crate::combat_lines`).
            self.queue_response(actor, topic);
        }
        self.awareness.barks.push((topic, actor, line));
    }

    /// `actor`'s current Aggression (0 Unaggressive … 3 Frenzied), read-only. Reuses
    /// the detection round's cached value while one is active so round hostility and
    /// reaction/group checks stay consistent without re-walking template chains.
    pub fn aggression_of(&self, actor: FormId) -> f64 {
        if let Some(&a) = self.detection_round.as_ref().and_then(|r| r.aggression.get(&actor)) {
            return a as f64;
        }
        let code = AGGRESSION;
        let base = self
            .extra
            .get(&actor)
            .and_then(|e| e.actor_values.get(&code))
            .copied()
            .unwrap_or_else(|| self.def_following(actor, |d| d.template_ai).and_then(|d| d.aggression).unwrap_or(0) as f64);
        let perm = self.extra.get(&actor).and_then(|e| e.av_permanent.get(&code)).copied().unwrap_or(0.0);
        let temp = self.extra.get(&actor).and_then(|e| e.av_temporary.get(&code)).copied().unwrap_or(0.0)
            + self.codemod_av_temporary.get(&(actor, code)).copied().unwrap_or(0.0);
        let dmg = self.extra.get(&actor).and_then(|e| e.av_damage.get(&code)).copied().unwrap_or(0.0);
        self.fold_codemod_av_layers(actor, code, base + perm + temp - dmg)
    }

    /// Whether `actor` is Frenzied (`Aggression >= 3`): attacks anyone else, cannot be
    /// Friend or Ally to anyone, and never forms combat groups with other actors
    /// [documented: GECK wiki AI Data Tab; observed: npc-behaviour-compare.md §16.7].
    pub fn is_frenzied(&self, actor: FormId) -> bool {
        actor != FormId::PLAYER_REF && self.aggression_of(actor) >= 3.0
    }

    /// Whether two actors are of one group for the Detection lines' cooldown: the same
    /// actor, the same base form, or a faction in common [design: the rule by which
    /// [`Game::would_attack`] keeps them from fighting each other; the game's combat
    /// groups are not built]. Frenzied actors never share a group.
    pub fn bark_mates(&self, a: FormId, b: FormId) -> bool {
        a == b || (!self.is_frenzied(a) && !self.is_frenzied(b) && self.kin(a, b))
    }

    /// Whether two actors are of one kind, so that they never fight each other: placed
    /// from the same base form, or with a faction in common [engineering choice: without
    /// it Very Aggressive creatures of one kind, neutral to each other, would fight].
    /// Since 2026-10-12 (combat-ai.md §12.4) never when the factions of either name the
    /// other's an enemy, and a faction in common that names no reactions of its own (a
    /// utility faction: GeneralIdleFaction, voice and dialogue factions) counts only when
    /// one of the two has no faction that names reactions [design: NCR troopers and Fiends
    /// are both in GeneralIdleFaction, which names none, and their own factions,
    /// NCRFactionNV and FiendsFactionNV, name 23 and 6 others, but not each other:
    /// observed].
    pub fn kin(&self, a: FormId, b: FormId) -> bool {
        if a == b || self.as_player(a) == FormId::PLAYER_REF || self.as_player(b) == FormId::PLAYER_REF {
            return false;
        }
        self.kin_with(a, b, &self.kin_facts(a), &self.kin_facts(b))
    }

    /// [`Game::kin`] from the facts a detection round keeps while it keeps its hostility
    /// (`detection::Round::kin`, [`Game::keep_kin_facts`]); worked out here without them.
    pub(crate) fn kin_in_round(&self, a: FormId, b: FormId) -> bool {
        if a == b || a == FormId::PLAYER_REF || b == FormId::PLAYER_REF {
            return false;
        }
        let kept = self.detection_round.as_ref().filter(|r| r.hostile.is_some()).map(|r| (r.kin.get(&a), r.kin.get(&b)));
        match kept {
            Some((Some(fa), Some(fb))) => self.kin_with(a, b, fa, fb),
            _ => self.kin(a, b),
        }
    }

    /// `faction_relation(a, b)` from the factions a detection round keeps with its
    /// hostility (`detection::Round::kin`), without the kept relations' lock: a round's
    /// relations are new, so on its threads each pair's first ask took the lock to write
    /// and they waited on each other (#1799). Worked out as `faction_relation` does
    /// otherwise.
    /// [`Game::relation_in_round`] of `a` towards the player as another player wearing
    /// `worn` stands (`crate::coop_standing`).
    fn relation_wearing(&self, a: FormId, worn: crate::coop_standing::Worn) -> i64 {
        let round = self.detection_round.as_ref().filter(|r| r.hostile.is_some());
        let mine = round.and_then(|r| r.kin.get(&a)).map(|f| f.factions.clone()).unwrap_or_else(|| factions_of(self, a));
        let player = round.and_then(|r| r.kin.get(&FormId::PLAYER_REF)).map(|f| f.factions.clone()).unwrap_or_else(|| factions_of(self, FormId::PLAYER_REF));
        crate::coop_standing::relation_wearing(self, &mine, player, worn)
    }

    fn relation_in_round(&self, a: FormId, b: FormId) -> i64 {
        let kept = self.detection_round.as_ref().filter(|r| r.hostile.is_some()).map(|r| (r.kin.get(&a), r.kin.get(&b)));
        match kept {
            Some((Some(fa), Some(fb))) => crate::functions::actor::factions_between(self, &fa.factions, b, &fb.factions),
            _ => faction_relation(self, a, b),
        }
    }

    /// Keep `r`'s kinship facts for the rest of a detection round's hostility (the
    /// player's too: its factions serve the relations, `Game::relation_in_round`).
    fn keep_kin_facts(&mut self, r: FormId) {
        let wanted = self.detection_round.as_ref().is_some_and(|round| round.hostile.is_some() && !round.kin.contains_key(&r));
        if wanted {
            let f = self.kin_facts(r);
            if let Some(round) = self.detection_round.as_mut() {
                round.kin.insert(r, f);
            }
        }
    }

    /// Before a round's pairs: each of `actors`' Aggression and kinship facts kept, so
    /// that [`Game::round_hostility`] can work out who would attack whom among them
    /// without `&mut`, on other threads (#1799).
    pub fn prepare_round_hostility(&mut self, actors: &[FormId]) {
        if self.detection_round.as_ref().is_none_or(|r| r.hostile.is_none()) {
            return;
        }
        for &a in actors {
            self.aggression_kept(a);
            self.keep_kin_facts(a);
        }
    }

    /// In a detection round whose hostility ended ([`Game::end_detection_hostility`]), keep
    /// it again, worked out afresh, for a step that asks about the same actors over and
    /// over: each of `actors`' Aggression and kinship facts now, who would attack whom when
    /// asked. The step calls [`Game::forget_hostility_answers`] after everything it does
    /// that changes who would attack whom, and ends with `end_detection_hostility`. Outside
    /// a round nothing is kept.
    pub(crate) fn keep_hostility_afresh(&mut self, actors: impl IntoIterator<Item = FormId>) {
        self.end_detection_hostility();
        let Some(round) = self.detection_round.as_mut() else { return };
        round.hostile = Some(Default::default());
        for a in actors {
            self.aggression_kept(a);
            self.keep_kin_facts(a);
        }
    }

    /// A grudge or an alarm was added: who would attack whom is asked again. The actors'
    /// Aggression and kinship facts stay, which neither changes.
    pub(crate) fn forget_hostility_answers(&mut self) {
        if let Some(kept) = self.detection_round.as_mut().and_then(|r| r.hostile.as_mut()) {
            kept.clear();
        }
    }

    /// [`Game::hostile_to`]`(actor, other)` as the round would work it out, read-only
    /// (for threads): `None` outside a round's hostility, or when it lacks a fact
    /// ([`Game::prepare_round_hostility`]). Nothing a round's pairs do changes what it
    /// reads, so it is what the pair would get when it is asked.
    pub fn round_hostility(&self, actor: FormId, other: FormId) -> Option<bool> {
        let round = self.detection_round.as_ref()?;
        let kept = round.hostile.as_ref()?;
        if let Some(&h) = kept.get(&(actor, other)) {
            return Some(h);
        }
        self.hostility(actor, other, &|r| round.aggression.get(&r).copied()).map(Hostile::is)
    }

    /// Keep answers of [`Game::round_hostility`] for the rest of the round's hostility.
    pub fn keep_round_hostility(&mut self, answers: impl IntoIterator<Item = ((FormId, FormId), bool)>) {
        if let Some(kept) = self.detection_round.as_mut().and_then(|r| r.hostile.as_mut()) {
            kept.extend(answers);
        }
    }

    /// What [`Game::kin`] reads of one actor: its base (placed or created at run time,
    /// PlaceAtMe), its factions, and whether one of them names reactions.
    fn kin_facts(&self, r: FormId) -> KinFacts {
        let factions = factions_of(self, r);
        let fights = factions.iter().any(|f| self.faction_names_reactions(f));
        KinFacts { base: crate::functions::base_of(self, r), factions, fights }
    }

    fn faction_names_reactions(&self, f: &FormId) -> bool {
        self.data.faction_reactions.get(f).is_some_and(|v| !v.is_empty())
    }

    /// Whether [`Game::kin`] holds for the two only by factions in common that are no
    /// side of a fight (`GameData::divided_faction`: they name no reactions and the
    /// records put them on enemies of each other) while just one of the two has a
    /// faction that names reactions: the other's records take no side. Such kin never
    /// fight each other, but neither takes up the other's fights
    /// (`Game::help_reaction`) [engineering choice, #8576: NVDLC02TribalsFaction
    /// 0x0100F675 names no reactions and holds White Legs, Dead Horses and Sorrows
    /// alike; a Sorrow in it alone took up a White Leg's fight against the player
    /// (observed: fnvtool esm decode, a run of 2026-12-18)].
    pub fn kin_takes_no_side(&self, a: FormId, b: FormId) -> bool {
        if !self.kin(a, b) {
            return false;
        }
        let (fa, fb) = (self.kin_facts(a), self.kin_facts(b));
        if (fa.base.is_some() && fa.base == fb.base) || fa.fights == fb.fights {
            return false;
        }
        fa.factions.iter().filter(|f| fb.factions.contains(f)).all(|f| self.data.divided_faction(*f))
    }

    fn kin_with(&self, a: FormId, b: FormId, fa: &KinFacts, fb: &KinFacts) -> bool {
        if self.relation_in_round(a, b) == 1 || self.relation_in_round(b, a) == 1 {
            return false;
        }
        if fa.base.is_some() && fa.base == fb.base {
            return true;
        }
        let mut shared = fa.factions.iter().filter(|f| fb.factions.contains(f)).peekable();
        let any_shared = shared.peek().is_some();
        shared.any(|f| self.faction_names_reactions(f)) || (any_shared && (!fa.fights || !fb.fights))
    }

    /// [design] A live AV write can supersede the snapshot between pairs.
    /// Both sides of a pair, including teammate checks, can consult aggression.
    pub(crate) fn invalidate_aggression(&mut self, actor: FormId, code: u16) {
        if code != AGGRESSION {
            return;
        }
        if let Some(round) = self.detection_round.as_mut() {
            if round.aggression.remove(&actor).is_none() {
                return;
            }
            if let Some(answers) = round.hostile.as_mut() {
                answers.clear();
            }
            self.aggression_kept(actor);
        }
    }

    /// `actor`'s Aggression, kept for the rest of a detection round's hostility
    /// (`detection::Round::aggression`).
    fn aggression_kept(&mut self, actor: FormId) -> i64 {
        let keep = self.detection_round.as_ref().is_some_and(|r| r.hostile.is_some());
        if let Some(&a) = self.detection_round.as_ref().filter(|_| keep).and_then(|r| r.aggression.get(&actor)) {
            return a;
        }
        let a = actor_value(self, actor, AGGRESSION).unwrap_or(0.0) as i64;
        if let Some(round) = self.detection_round.as_mut().filter(|_| keep) {
            round.aggression.insert(actor, a);
        }
        a
    }
}

/// How a combat start ended ([`Game::start_combat_outcome`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombatStart {
    Started,
    /// The actor cannot fight (dead, a fixture, restrained, the player …).
    Refused,
    /// An `ITR:OnPreStartCombat` handler returned 0.
    Vetoed,
}

impl Game<'_> {
    /// The StartCombat targets not measured since, for a save.
    pub(crate) fn scripted_combat(&self) -> BTreeSet<(FormId, FormId)> {
        self.awareness.actors.iter().flat_map(|(&a, x)| x.scripted.iter().map(move |&t| (a, t))).collect()
    }

    /// [`Game::scripted_combat`] from a save, after its actors and forced pairs. `None`: a
    /// save from before it was kept (#3390). There a forced pair's target counts as not
    /// measured while it still has what StartCombat gave it, the value above all: a
    /// measurement overwrites it, and a measured value (a sum of unclamped terms,
    /// `Settings::evaluate`) is exactly that only by coincidence. So an enemy a script set
    /// on the player that was measured and then left behind is not taken for one [design].
    pub(crate) fn restore_scripted_combat(&mut self, saved: Option<&BTreeSet<(FormId, FormId)>>) {
        if let Some(saved) = saved {
            // A pending order can be saved while knockout keeps its target inactive.
            for &(actor, target) in saved.intersection(&self.awareness.forced) {
                self.awareness.actors.entry(actor).or_default().scripted.insert(target);
            }
            return;
        }
        let untouched = |x: &Target| x.band == Band::Detected && x.value == STARTED_VALUE && x.detected.is_some() && x.hidden_since.is_none();
        for &(actor, target) in &self.awareness.forced {
            let Some(a) = self.awareness.actors.get_mut(&actor) else { continue };
            if a.targets.get(&target).is_some_and(untouched) {
                a.scripted.insert(target);
            }
        }
    }

    /// `actor.StartCombat target`: the actor fights `target` from now on, whatever the
    /// records say of hostility, until StopCombat [documented: catalogue notes, "Forces
    /// the calling actor to start combat with a target actor"]. It counts as detecting the
    /// target at once (Combat); one it cannot see it loses and searches for, as any
    /// other (`Awareness::settle`) [engineering choice]. The target's combat group (the
    /// catalogue's second case) is not built: there are no combat groups yet.
    ///
    /// Returns whether the order took: false when the actor cannot fight (below) or an
    /// `ITR:OnPreStartCombat` handler vetoed it ([`Game::itr_pre_start_combat_allows`]).
    pub fn start_combat(&mut self, actor: FormId, target: FormId) -> bool {
        self.start_combat_outcome(actor, target) == CombatStart::Started
    }

    /// [`Game::start_combat`], telling a refusal from a handler's veto.
    pub fn start_combat_outcome(&mut self, actor: FormId, target: FormId) -> CombatStart {
        self.begin_combat(actor, target, None)
    }

    /// Whether ITR's `ITR:OnPreStartCombat` handlers let `actor` start combat with
    /// `target`. A handler's `SetFunctionValue 0` vetoes; a nonzero value, no explicit
    /// value or no handler allows [documented: Nexus #96922 changelog, v2.2.0, the
    /// cancellable `ITR:OnPre*` events]. The arguments are (actor, target) with the actor
    /// as the calling reference [documented: issue #5775; hypothesis: no public
    /// parameter page]. A veto is sticky: a later handler cannot allow again, as
    /// `ITR:OnPreFastTravel` documents for its veto [hypothesis for this event]. Not
    /// sent while the actor already fights the target (an AI package re-issues its
    /// attack order every tick) nor for a combat start a handler itself causes, which
    /// goes ahead unasked [design]. No handler: no allocation, no dispatch.
    pub fn itr_pre_start_combat_allows(&mut self, actor: FormId, target: FormId) -> bool {
        const EVENT: &str = "ITR:OnPreStartCombat";
        if !self.handled("itr:onprestartcombat") || self.handling_event(EVENT) {
            return true;
        }
        let fighting = self.awareness.actors.get(&actor).is_some_and(|a| {
            a.state == State::Combat && a.targets.get(&target).is_some_and(|t| t.band == Band::Detected)
        });
        if fighting {
            return true;
        }
        self.dispatch_pre_event(EVENT, Some(actor), Some(target), true, |_| {
            vec![fnv_script::vm::XVal::Ref(actor.0), fnv_script::vm::XVal::Ref(target.0)]
        })
    }

    /// Spring an ambush on a detected target whose measured location passes the
    /// package's trigger test. The AI also checks the target's current location.
    /// [design] If the trigger moved since the sighting, wait for a fresh measurement.
    /// [design] A package can name a target its actor would normally leave alone. A
    /// grudge keeps it hostile for this fight and lets ordinary searches end the fight.
    pub fn spring_ambush(
        &mut self,
        actor: FormId,
        target: FormId,
        trigger_anchor: Option<FormId>,
        inside_trigger: impl FnOnce(&Self, FormId, [f32; 3]) -> bool,
    ) -> bool {
        if (target == FormId::PLAYER_REF && (self.toggles.detection_off || !self.detection.measures_player))
            || self.is_ghost(target)
        {
            return false;
        }
        // "This will not force an actor to attack a friend/ally" [documented: GECK wiki
        // Ambush Package]: not sprung on one its factions count as an Ally or a Friend,
        // unless either is Frenzied (who has no friends), as StartCombat (#7376).
        if !self.is_frenzied(actor) && !self.is_frenzied(target) && matches!(faction_relation(self, actor, self.as_player(target)), 2 | 3) {
            return false;
        }
        let Some(detection) = self.detection.get(actor, target).copied().filter(|d| d.band == Band::Detected) else { return false };
        let Some(sighting) = detection.ambush_sighting else { return false };
        if self.extra.get(&actor).and_then(|e| e.current_package) != Some(sighting.package)
            || sighting.anchor.map(|anchor| anchor.reference) != trigger_anchor
            || sighting.anchor != trigger_anchor.and_then(|reference| self.ambush_anchor(reference))
        {
            return false;
        }
        inside_trigger(self, sighting.cell, sighting.at) && self.begin_combat(actor, target, Some(detection)) == CombatStart::Started
    }

    fn begin_combat(&mut self, actor: FormId, target: FormId, ambush: Option<Detection>) -> CombatStart {
        // A fixture, combat-disabled, restrained, or SetUnconscious actor takes no combat
        // target (`Game::is_fixture`, `Game::combat_disabled`, issue #2431; SetRestrained 1
        // blocked StartCombat Player with IsInCombat=0, GetLifeState=5 [observed:
        // 2026-11-25, FNV 1.4.0.525, w6d8_09_set_restrained_lifestate_and_combat]). An
        // unconscious actor (SetUnconscious 1) takes no combat target either, matching
        // the GECK wiki SetUnconscious ("Actors that are unconscious will not use AI
        // behavior") (#7048). Only SetUnconscious's own flag is checked, not out_cold():
        // a knocked-out actor keeps its fight (unconscious.md §3 rule 7), and a forced
        // combat target on a fatigue-knocked actor still starts (nvse_itr2
        // fake_hits_combat_targets_ammo_aid_and_resurrection).
        if actor == FormId::PLAYER_REF
            || actor == target
            || self.is_dead(actor)
            || self.is_dead(target)
            || self.is_fixture(actor)
            || self.combat_disabled(actor)
            || self.extra.get(&actor).is_some_and(|e| e.restrained || e.unconscious)
        {
            return CombatStart::Refused;
        }
        // Handlers may change the world; check the actors again after them.
        if !self.itr_pre_start_combat_allows(actor, target) {
            return CombatStart::Vetoed;
        }
        if self.is_dead(actor) || self.is_dead(target) {
            return CombatStart::Refused;
        }
        let t = self.awareness_timers();
        let now = self.time;
        let at = position(self, target).unwrap_or_default();
        if ambush.is_some() && !self.would_attack(actor, target) {
            self.provocations.grudges.entry((actor, target)).or_insert(crate::provocation::Grudge { why: crate::provocation::Why::Ambush, since: now });
        }
        let a = self.awareness.actors.entry(actor).or_default();
        if let Some(detection) = ambush {
            a.observe(target, &detection, at, now, &t);
        } else {
            // A new order: it has not detected its target since. One given again while the
            // first still holds changes nothing.
            if self.awareness.forced.insert((actor, target)) {
                self.awareness.found_out.remove(&(actor, target));
            }
            a.targets.insert(target, Target { band: Band::Detected, value: STARTED_VALUE, at, detected: Some(now), hidden_since: None });
            a.scripted.insert(target);
        }
        if let Some(c) = a.settle(actor, now, &t, true) {
            self.awareness.changes.push(c);
            if let Some(topic) = c.from.topic_to(c.to) {
                self.detection_bark(actor, Some(target), topic);
            }
        }
        CombatStart::Started
    }

    /// Whether `actor` fights `foe` only because a script told it to, and has not come upon
    /// it itself yet: a StartCombat on the player, who has not hit it and whom it would not
    /// attack otherwise (no grudge, its records leave the player alone). Until it detects
    /// the player its allies do not take the fight up and it sends them no alarm
    /// (`crate::provocation` module notes, "Assistance") [observed: #9901, captures
    /// obs_silver_rush_intro_01_alone, p55k, p55l, p55o, p55p, p55q, p55r, 2026-12-24, the player
    /// standing still in the Silver Rush: a thug noticed the player within 0.3 s of his
    /// StartCombat and the first of the others joined at 0.4 s; the volunteer, made brave,
    /// noticed the player after 7.5 to 7.7 s, nobody joined before and the first 0.1 to
    /// 0.3 s after; the customer did only once his fight was over, the volunteer as he is
    /// not at all, and nobody joined]. That its own detection is what decides is [hypothesis].
    ///
    /// Detection counts from a measurement made after the order, once the actor's
    /// OnStartCombat blocks have run: they may take it out of the fight
    /// ([`Game::runs_out_of_its_fight`], as they do the Silver Rush customer) [design]. The
    /// player's teammates count as the player here: the actor is after them only because
    /// of its order, unless one of them hit it [design].
    pub fn unprovoked_scripted_fight(&mut self, actor: FormId, foe: FormId) -> bool {
        if !self.only_a_script_set_it_on(actor, foe) {
            return false;
        }
        let met = self.fighting.contains(&actor) && self.awareness.found_out.contains(&(actor, FormId::PLAYER_REF));
        !met || self.runs_out_of_its_fight(actor)
    }

    /// Whether `actor`'s only reason to fight `foe` (the player, or a teammate of the
    /// player's) is a StartCombat on the player: [`Game::unprovoked_scripted_fight`]
    /// without the question whether it has detected the player.
    fn only_a_script_set_it_on(&mut self, actor: FormId, foe: FormId) -> bool {
        let player = FormId::PLAYER_REF;
        let provoked = |g: &Self, by: FormId| {
            g.provocations.holds(actor, by) || g.awareness.get(actor).is_some_and(|a| a.alarms.iter().any(|x| x.cause == Cause::Hurt && x.owner == by))
        };
        // A dead actor's fight is over; it calls no allies either way.
        if (foe != player && !self.is_teammate(foe)) || self.is_dead(actor) || !self.awareness.forced.contains(&(actor, player)) || provoked(self, player) {
            return false;
        }
        if foe != player && (self.awareness.forced.contains(&(actor, foe)) || provoked(self, foe)) {
            return false;
        }
        self.awareness.forced.remove(&(actor, player));
        let own = self.hostile_to_now(actor, player);
        self.awareness.forced.insert((actor, player));
        !own
    }

    /// Whether a script gave `actor` a package that takes it out of its fight: the one
    /// AddScriptPackage put on it, with the flag Continue During Combat, of any type but
    /// those that fight themselves (Ambush, Use Weapon, Guard) [design]. The case it comes
    /// from is a Travel package: the Silver Rush customer's, 0x00124270 [observed: its type
    /// and flag, FalloutNV.esm PACK PKDT, `fnvtool esm decode`]. The actor's ordinary
    /// packages do not count: 399 of the master's set the flag, for actors that fight on
    /// their way ([`Game::continues_during_combat`]).
    fn runs_out_of_its_fight(&self, actor: FormId) -> bool {
        use crate::package::PackageType;
        self.extra
            .get(&actor)
            .and_then(|e| e.script_package)
            .and_then(|p| self.package_def(&p))
            .is_some_and(|d| d.has(flags::CONTINUE_DURING_COMBAT) && !matches!(d.ty, PackageType::Ambush | PackageType::UseWeapon | PackageType::Guard))
    }

    /// Actors a script alone set on the player that run out on a script package going on
    /// during combat ([`Game::runs_out_of_its_fight`]) leave the fight [`SCRIPTED_RUNAWAY_SECONDS`] after it began, with
    /// nobody drawn in [observed: #9901, the Silver Rush intro's customer
    /// VFSVanGraffCustomerREF 0x00124121, 6 runs: his fight ends after about 0.1 s on the
    /// package 0x00124270 his OnStartCombat gives him; he notices the player 0.8 to 1.3 s
    /// after that, and VMS29a stays at 0]. A fight that ended later would bring his allies
    /// in. One the player hit or that is hostile by itself stays in its
    /// fight [hypothesis: not watched]. Asked before new fights' OnStartCombat blocks run.
    fn end_runaways_fights(&mut self) {
        let now = self.time;
        let due: Vec<FormId> = self
            .fighting
            .iter()
            .copied()
            .filter(|id| self.awareness.get(*id).is_some_and(|a| a.state.in_combat() && a.combat_began.is_none_or(|t| now - t >= SCRIPTED_RUNAWAY_SECONDS)))
            .filter(|id| self.runs_out_of_its_fight(*id))
            .collect();
        for actor in due {
            // Only where the player is all it fights: a fight with anybody else goes on.
            let others = self.awareness.get(actor).is_some_and(|a| a.targets.keys().any(|&t| t != FormId::PLAYER_REF && !self.is_teammate(t)));
            if others || !self.allies_stay_out(actor, FormId::PLAYER_REF) {
                continue;
            }
            let after = self.awareness.get(actor).and_then(|a| a.combat_began).map_or(0.0, |t| now - t);
            self.stop_combat(actor);
            self.awareness.ran_out.insert(actor, now);
            self.provocations.notes.push(crate::provocation::Note::RunsOut { actor, after });
        }
    }

    /// `actor.StopCombat`: the actor leaves its combat state [documented: catalogue
    /// notes, "Ends the calling actor's combat state so it stops fighting"]; what
    /// StartCombat forced on it is undone. It may start again on what it perceives next.
    pub fn stop_combat(&mut self, actor: FormId) {
        self.awareness.forced.retain(|(a, _)| *a != actor);
        self.awareness.unreachable_noticed.retain(|&(a, _), _| a != actor);
        self.provocations.calm(actor);
        self.awareness.tactics.calm(actor);
        self.forgive_crimes(actor);
        if let Some(a) = self.awareness.actors.remove(&actor) {
            if a.state != State::Normal {
                self.awareness.changes.push(Change { actor, from: a.state, to: State::Normal, time: self.time, about: None, cause: None, at: None, value: None });
            }
        }
    }

    /// Clear `actor`'s active combat state and scripted `StartCombat` orders on an
    /// essential knockout [observed: npc-behaviour-compare.md §16.5, `essential_getup`].
    /// Unlike [`Game::stop_combat`], crime hostility is left intact so an essential actor
    /// made hostile by a crime or its own factions can re-engage after waking [design].
    /// Pushing the `State -> Normal` change (and thus firing `OnCombatEnd` on the next
    /// tick) is a [hypothesis: §16.5 observed `IsInCombat 0` at knockout; `OnCombatEnd`
    /// was not recorded].
    pub(crate) fn clear_essential_knockout_combat(&mut self, actor: FormId) {
        self.awareness.forced.retain(|(a, _)| *a != actor);
        self.awareness.unreachable_noticed.retain(|&(a, _), _| a != actor);
        self.provocations.calm(actor);
        self.awareness.tactics.calm(actor);
        if let Some(a) = self.awareness.actors.remove(&actor) {
            if a.state != State::Normal {
                self.awareness.changes.push(Change { actor, from: a.state, to: State::Normal, time: self.time, about: None, cause: None, at: None, value: None });
            }
        }
    }
}

impl Game<'_> {
    /// The OnStartCombat and OnCombatEnd blocks, run at the start of each
    /// [`Game::tick`] for the changes of state since the last one:
    ///
    /// - an actor that reaches Combat runs OnStartCombat with its combat target as the
    ///   block's subject (`Begin OnStartCombat player` runs only when it fights the
    ///   player) [documented: GECK wiki event handler table, OnStartCombat's Target and
    ///   Starter; observed: 86 of the 140 OnStartCombat blocks of the six masters name
    ///   the player, the rest nothing or one Dead Money actor, decompiled];
    /// - one that then goes back to Normal runs OnCombatEnd [documented: the table's
    ///   OnCombatEnd, Target and Ender]. Losing the target and searching (Lost) and
    ///   finding it again is the same fight [hypothesis]: the blocks run once a fight;
    /// - Alert alone (noticed, not fighting) runs neither [hypothesis: Alert has no
    ///   target to start combat with];
    /// - an actor that dies or is disabled while fighting runs no OnCombatEnd
    ///   [hypothesis: OnDeath tells the end].
    pub fn combat_blocks(&mut self) {
        self.end_runaways_fights();
        let started: Vec<(FormId, Option<FormId>)> = self
            .awareness
            .actors
            .iter()
            .filter(|(id, a)| a.state == State::Combat && !self.fighting.contains(id))
            .map(|(id, a)| (*id, a.combat_target().map(|(t, _)| t)))
            .collect();
        let ended: Vec<FormId> = self.fighting.iter().copied().filter(|id| self.awareness.state(*id) == State::Normal).collect();
        for r in ended {
            self.fighting.remove(&r);
            if !self.is_dead(r) && self.world.is_enabled(r).unwrap_or(false) {
                self.ref_event(r, event::ON_COMBAT_END, None, None);
                self.queue_code_mod_event(crate::code_mod::Event::Combat { actor: r, target: None, started: false });
            }
        }
        for (r, target) in started {
            self.fighting.insert(r);
            self.ref_event(r, event::ON_START_COMBAT, target.map(|t| Value::Ref(t.0)), target);
            self.queue_code_mod_event(crate::code_mod::Event::Combat { actor: r, target, started: true });
        }
    }
}

/// `actor.StartCombat target` ([`Game::start_combat`]).
/// A co-op random encounter's `StartCombat player` is with the player nearest the
/// attacker (`crate::coop`, the encounter notes).
/// Ignored when neither actor is Frenzied and the caller is in a faction that makes it
/// an Ally or Friend of the target [documented: GECK wiki StartCombat; observed:
/// npc-behaviour-compare.md §16.4, two allied GoodspringsFaction settlers stayed at
/// IsInCombat 0]. Kept in the script wrapper so non-script callers (`ForceCombatTarget`,
/// Find/Ambush packages) are not blocked.
///
/// Also ignored when the caller and the target are in different spaces (one indoors and
/// the other outdoors, or in two different interiors): an order that cannot reach its
/// target through a load door does nothing (#6937, [`crosses_spaces`]).
pub fn start_combat(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let mut target = a.form(0)?;
    if target == FormId::PLAYER_REF && ctx.self_ref.is_some_and(|s| g.coop_encounter(s)) {
        if let Some((p, _)) = g.nearest_player(r) {
            target = p;
        }
    }
    if !g.is_frenzied(r) && !g.is_frenzied(target) && matches!(faction_relation(g, r, g.as_player(target)), 2 | 3) {
        return none();
    }
    if crosses_spaces(g, r, target) {
        return none();
    }
    g.start_combat(r, target);
    none()
}

/// Whether a script's StartCombat from `actor` on `target` crosses spaces
/// ([`Game::space_of`]: the worldspace outdoors, the cell indoors), so that it does nothing.
/// Both must have a cell; a cell-less headless actor shares every space.
///
/// [documented: GECK wiki StartCombat, local export: a target the caller cannot see
/// is searched for, and the search "will abort … if the target is too far away", the
/// caller going back to non-hostile]. [hypothesis] A target behind a load door is past
/// that reach at once, so the order has no lasting effect. The original was not watched
/// doing this: observer check 6937-tabitha-booth-startcombat-across-spaces.
/// BMDJBoothEntryScript (FalloutNV.esm SCPT 0x000EC069) has Tabitha start
/// combat with the player, with no check of the quest. After the peaceful ending Tabitha walks off
/// outdoors behind Rhonda. A player entering the booth upstairs in the broadcast
/// building made her hostile from outside, and she came back to attack [observed: player
/// report R-7H8PVR5G]. While she is still in the building, the order starts the fight as
/// before.
pub(crate) fn crosses_spaces(g: &Game, actor: FormId, target: FormId) -> bool {
    matches!((g.space_of(actor), g.space_of(target)), (Some(a), Some(b)) if a != b)
}

/// `actor.StopCombat` ([`Game::stop_combat`]).
pub fn stop_combat(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.stop_combat(r);
    none()
}

/// `actor.StopCombatAlarmOnActor`: every actor fighting or hunting the calling actor
/// stops ([`Game::stop_combat`]) [documented: GECK wiki StopCombatAlarmOnActor, "Ends the
/// fighting flag for all enemies targeting the specified actor"], and so does the calling
/// actor itself: a fiend fighting the player and a settler left combat on the call
/// (IsInCombat 0, no combat target, not the player's combat target), and the settler
/// with it [observed: 2026-12-11, FNV 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, issue
/// #7390, crime-karma.md]. The player calling it leaves only its hunters to stop:
/// the capture had an NPC caller, and the player has no AI combat state here [design].
pub fn stop_combat_alarm_on_actor(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let hunters: Vec<FormId> = g.awareness.actors.iter().filter(|(id, a)| **id != r && a.state.in_combat() && (a.targets.contains_key(&r) || a.alarms.iter().any(|x| x.owner == r))).map(|(id, _)| *id).collect();
    if r != FormId::PLAYER_REF {
        g.stop_combat(r);
    }
    for h in hunters {
        g.stop_combat(h);
    }
    none()
}

/// `actor.IsInCombat`: 1 in a combat state (Alert, Combat, Lost) [documented: GECK wiki
/// Category:Detection, the three are combat states]; the player is in combat while an
/// actor in a combat state has it on its target or alert list [documented: GECK wiki
/// IsInCombat, "will return 1 if enemies are actively searching for the player"]. The
/// actor must share the player's loaded space or cell-less headless world
/// ([`Game::player_in_combat`], [design]).
pub fn is_in_combat(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if r == FormId::PLAYER_REF {
        return yes(g.player_in_combat());
    }
    yes(g.awareness.state(r).in_combat())
}

/// `actor.GetCombatTarget`: the actor it fights ([`Game::combat_target_of`]): for NPCs,
/// the detected target with the highest value [engineering choice: no source says how the
/// original picks among several], kept while it is out of sight, 0 outside Combat and
/// Lost; for the player, the living actor under the reticle within `fAutoAimMaxDistance`
/// or recently struck by the player [documented: `schemas/script/notes.json`
/// GetCombatTarget].
pub fn get_combat_target(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(g.combat_target_of(r).map(|t| Value::Ref(t.0)).unwrap_or(Value::NONE))
}

impl Game<'_> {
    /// The player's Hostiles Prioritize Player tweak, after `id`'s targets settled: when
    /// the target it would choose is one of the player's companions and the player is
    /// detected at the threshold or above, one roll (the start chance when it has just
    /// gone into Combat, else the mid-fight one) sets it on the player instead while it
    /// detects the player. Out of Combat the choice is cleared [design: docs/design/tweaks.md].
    pub fn prefer_player(&mut self, id: FormId, started: bool) {
        let Some(a) = self.awareness.actors.get(&id) else { return };
        if a.state != State::Combat {
            if a.prefer_player || a.rolled_for.is_some() {
                let a = self.awareness.actors.get_mut(&id).expect("listed");
                (a.prefer_player, a.rolled_for) = (false, None);
            }
            return;
        }
        let own = a.own_target().map(|(t, _)| t);
        let player = a.targets.get(&FormId::PLAYER_REF).filter(|t| t.band == Band::Detected).map(|t| t.value);
        let Some(companion) = own.filter(|&t| t != FormId::PLAYER_REF && self.is_teammate(t)) else { return };
        if a.rolled_for == Some(companion) {
            return;
        }
        let tw = &self.tweaks;
        let (chance, threshold) = (if started { tw.prefer_player_start } else { tw.prefer_player_mid }, tw.prefer_player_detection);
        let Some(_) = player.filter(|&v| v >= f64::from(threshold)) else { return };
        let roll = self.awareness.unit();
        let a = self.awareness.actors.get_mut(&id).expect("listed");
        a.rolled_for = Some(companion);
        a.prefer_player = roll < f64::from(chance);
        tracing::info!("awareness: {id} would fight companion {companion}: {} (Hostiles Prioritize Player, roll {roll:.2} against {chance:.2})", if a.prefer_player { "fights the player" } else { "keeps it" });
    }

    /// The actor `r` fights, as scripts read it ([`get_combat_target`]); also what a
    /// condition run on "Combat Target" runs on (docs/spec-notes/packages.md §7.5) and
    /// what the extender queries that ask for it read.
    ///
    /// In Combat or Lost: ITR's ForceCombatTarget first, then the detected target
    /// [`Awareness::detected_target`] picks, and while it detects none, the one it fought last
    /// ([`Awareness::fighting`]) as long as that is alive and still on its target list or
    /// alert list. An actor of the original fighting the player kept the player as its
    /// combat target, procedure COMBAT, while GetDetected player read 0, for stretches
    /// of under 10 real s up to 293 s [observed: npc-behaviour-compare.md §11, 73
    /// stretches]. When it lets go is our own rule [design, #2121]: when the target dies
    /// or is forgotten (dead, gone, no longer hostile, `Awareness::forget`, or off both
    /// lists by their timers), when it turns to another, at StopCombat and on going back
    /// to Normal; no timer of its own (how long the original keeps it: #2010).
    /// For `FormId::PLAYER_REF`: ITR's `ForceCombatTarget` if set, else the living actor
    /// under the player's reticle within `fAutoAimMaxDistance` (`current_pc_target`), else
    /// the last living actor struck by the player within [`PLAYER_HIT_TARGET_SECONDS`]
    /// [documented: `schemas/script/notes.json` GetCombatTarget; living/present-in-space
    /// filtering and hit-target decay window are design/hypothesis matching the HUD target
    /// health bar].
    pub fn combat_target_of(&self, r: FormId) -> Option<FormId> {
        if r == FormId::PLAYER_REF {
            if let Some(t) = self.itr_forced_target(r) {
                return Some(t);
            }
            if let Some(t) = self.current_pc_target().filter(|&t| self.is_valid_player_combat_target(t)) {
                return Some(t);
            }
            return self
                .awareness
                .player_hit_target
                .filter(|&(t, at)| {
                    self.time >= at
                        && self.time - at <= PLAYER_HIT_TARGET_SECONDS
                        && self.is_valid_player_combat_target(t)
                })
                .map(|(t, _)| t);
        }
        let a = self.awareness.get(r).filter(|a| matches!(a.state, State::Combat | State::Lost))?;
        // ITR's ForceCombatTarget over the actor's own choice (`crate::nvse_itr2`).
        if let Some(t) = self.itr_forced_target(r) {
            return Some(t);
        }
        a.detected_target().map(|(t, _)| t).or_else(|| a.fighting.filter(|&f| !self.is_dead(f) && (a.targets.contains_key(&f) || a.alarms.iter().any(|x| x.owner == f))))
    }

    /// Whether `t` is a living non-player actor (`NPC_`/`CREA`) currently present in the
    /// player's loaded space, eligible for `player.GetCombatTarget` [design].
    pub(crate) fn is_valid_player_combat_target(&self, t: FormId) -> bool {
        self.is_pc_target_actor(t)
            && !self.is_dead(t)
            && self.present_in_loaded_space(t, self.space_of(FormId::PLAYER_REF))
    }

    /// The actor `r` fights and detects now: in Combat, ITR's ForceCombatTarget, else the
    /// target [`Awareness::detected_target`] picks, while it detects that one; not one it
    /// only still knows of ([`TARGET_HOLD`]). The sneak word's `[DANGER]` goes by it
    /// ([`Game::fights_player`]). What [`Game::combat_target_of`] read before #2121; kept
    /// for the player reports' snapshot (`nvforever` `reports/snapshot.rs`), whose
    /// `combat_target` field keeps its meaning.
    pub fn fighting_target_of(&self, r: FormId) -> Option<FormId> {
        let a = self.awareness.get(r).filter(|a| a.state == State::Combat)?;
        if let Some(t) = self.itr_forced_target(r) {
            return Some(t);
        }
        a.detected_target().filter(|(_, x)| x.band == Band::Detected).map(|(t, _)| t)
    }

    /// Whether `actor` has `target` in its sight as a fighter does, to fire at it: in plain
    /// view at the latest measurement, and detected or still known of
    /// ([`Awareness::perceives`]).
    pub fn fighter_sees(&self, actor: FormId, target: FormId) -> bool {
        self.detection.get(actor, target).is_some_and(|d| d.seen && (d.band == Band::Detected || self.awareness.get(actor).is_some_and(|a| a.perceives(target))))
    }
}

/// `location.CreateDetectionEvent owner level [type]`: a detection event at the calling
/// reference [documented: GECK wiki CreateDetectionEvent; the type 0 bullet, 1 beam, 2
/// explosion, 3 generic; generic when not given: hypothesis]. Who hears it is the
/// engine's to measure.
pub fn create_detection_event(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let at_ref = ctx.subject()?;
    let owner = a.form(0)?;
    let level = a.num_or(1, 0.0).max(0.0);
    let kind = EventType::from_code(a.num_or(2, 3.0) as i64);
    let at = if at_ref == FormId::PLAYER_REF { g.player_pos() } else { position(g, at_ref) };
    if let Some(at) = at {
        g.queue_detection_event(DetectionEvent { owner, at, level, kind });
    }
    none()
}

/// `actor.SetAlert flag`: the alerted animation state (weapon drawn), kept with the
/// reference [documented: GECK wiki SetAlert, "purely an animation state", savebaked].
pub fn set_alert(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.extra.entry(r).or_default().alerted = a.num_or(0, 0.0) != 0.0;
    none()
}

/// `actor.GetIsAlerted`: 1 in the alerted animation state [documented: catalogue notes;
/// GECK wiki SetAlert, "purely an animation state"], set with SetAlert or ITR's
/// SetAlertNS ([`Game::is_alerted`]); a combat state does not set it. In the original
/// GetIsAlerted read 0 in every sample of about 480,000 living actors, 14,312 of them
/// in combat [observed: npc-behaviour-compare.md §11; owner-decision-captures.md §3].
/// Not while it warns (`Game::warning_to`) either: a young gecko warning the player read
/// 0 [observed: capture `warnings`, young_gecko, 2026-10-24]. What an actor draws is
/// [`Game::draws_weapon`], which still counts the combat states.
pub fn get_is_alerted(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.is_alerted(r))
}

impl Game<'_> {
    /// Whether `actor` is alerted as scripts read it ([`get_is_alerted`]): SetAlert's
    /// flag or ITR's SetAlertNS, nothing else [design, #2121].
    pub fn is_alerted(&self, actor: FormId) -> bool {
        self.extra.get(&actor).is_some_and(|e| e.alerted) || self.itr_alert(actor)
    }

    /// Whether `actor` stands in its alerted stance: alerted ([`Game::is_alerted`]) or in
    /// a combat state (Alert, Combat, Lost) [hypothesis: Alert is "weapon out",
    /// Category:Detection]. What [`Game::is_alerted`] read before #2121: the weapon
    /// drawing ([`Game::draws_weapon`]) and the creatures' stance (`nvforever`
    /// `creature_stance.rs`) keep it, so drawn weapons and stances are as before; the
    /// IDLE tree's conditions read GetIsAlerted as scripts do (docs/design/alert.md §6).
    pub fn alert_stance(&self, actor: FormId) -> bool {
        self.is_alerted(actor) || self.awareness.state(actor).in_combat()
    }

    /// Whether `actor` draws its weapon (a creature its unarmed stance): in its alerted
    /// stance ([`Game::alert_stance`]), or warning the player (`Game::warning_to`)
    /// [observed: the young gecko's GetAnimAction read 0, "equip weapon", from its first
    /// warning until it fought, IsWeaponOut 0 until then (capture `warnings`,
    /// 2026-10-24); owner 2026-10-24: warning guards draw].
    pub fn draws_weapon(&self, actor: FormId) -> bool {
        self.alert_stance(actor) || self.warning_to(actor).is_some()
    }

    fn player_pos(&self) -> Option<[f32; 3]> {
        position(self, FormId::PLAYER_REF)
    }
}

#[cfg(test)]
#[path = "stop_combat_alarm_tests.rs"]
mod stop_combat_alarm_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const ME: FormId = FormId(0x100);
    const FOE: FormId = FormId(0x200);
    const FOE2: FormId = FormId(0x300);

    fn det(value: f64) -> Detection {
        let band = if value > 0.0 {
            Band::Detected
        } else if value > -20.0 {
            Band::Noticed
        } else {
            Band::Hidden
        };
        Detection { value, band, ..Default::default() }
    }

    fn step(a: &mut Awareness, now: f64) -> Option<(State, State)> {
        a.settle(ME, now, &Timers::default(), true).map(|c| (c.from, c.to))
    }

    #[test]
    fn a_wait_ages_the_bark_cooldowns_and_the_players_last_hit_too() {
        let mut w = Awarenesses::default();
        w.said.push(Said { kind: bark_kind("NormalToCombat"), speaker: ME, at: [0.0; 3], time: 100.0 });
        w.player_hit_target = Some((FOE, 100.0));
        w.unreachable_noticed.insert((ME, FOE), 110.0);
        w.age_kept(120.0);
        // At `Game::time` 100 (the clock stands in the menu), both are 2 minutes old: the
        // 15 s cooldown and the 5 s window have run out.
        assert_eq!(w.said[0].time, -20.0);
        assert!(100.0 - w.said[0].time >= Timers::default().bark_cooldown);
        assert_eq!(w.player_hit_target, Some((FOE, -20.0)));
        assert!(w.player_hit_target.is_some_and(|(_, at)| 100.0 - at > PLAYER_HIT_TARGET_SECONDS));
        assert_eq!(w.unreachable_noticed[&(ME, FOE)], -10.0);
    }

    #[test]
    fn a_group_says_one_detection_line_of_a_kind_at_a_time() {
        let (a, b, c, stranger) = (FormId(0xA), FormId(0xB), FormId(0xC), FormId(0xD));
        let group = |x: FormId| x != stranger;
        // A fiend said its "to combat" line here 3 s ago.
        let said = [Said { kind: bark_kind("NormalToCombat"), speaker: a, at: [0.0, 0.0, 0.0], time: 10.0 }];
        // Its mates nearby do not say one of that kind (AlertToCombat and LostToCombat
        // are the same kind), nor does it itself.
        assert_eq!(held_back_by(&said, bark_kind("AlertToCombat"), Some([500.0, 0.0, 0.0]), group), Some(a));
        assert_eq!(held_back_by(&said, bark_kind("LostToCombat"), Some([0.0, 3000.0, 0.0]), group), Some(a));
        assert_eq!(held_back_by(&said, bark_kind("NormalToCombat"), Some([0.0, 0.0, 0.0]), |x| x == a), Some(a));
        // Another kind, an actor of another group, a mate far away: they speak.
        assert_eq!(held_back_by(&said, bark_kind("CombatToLost"), Some([500.0, 0.0, 0.0]), group), None);
        assert_eq!(held_back_by(&said, bark_kind("NormalToCombat"), Some([500.0, 0.0, 0.0]), |x| x == b || x == c), None);
        assert_eq!(held_back_by(&said, bark_kind("NormalToCombat"), Some([BARK_GROUP_RADIUS + 1.0, 0.0, 0.0]), group), None);
        assert_eq!((bark_kind("AlertIdle"), bark_kind("LostIdle"), bark_kind("NormalToAlert")), ("idle", "idle", "NormalToAlert"));
        // The cooldown is the longer idle-bark wait.
        assert_eq!(Timers::default().bark_cooldown, Timers::default().idle_bark.1);
    }

    /// #7363 [documented: GECK wiki Combat Search]: an almost-detected event (-20..0)
    /// neither replaces nor supersedes an active event alarm detected above 0, whoever
    /// owns it and whatever its kind; a detected event recentres it; an almost-detected
    /// search is recentred by every new event.
    #[test]
    fn an_almost_detected_event_leaves_a_detected_event_search_alone() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.alarm(FOE, [100.0, 0.0, 0.0], 10.0, Cause::Event(EventType::Bullet), 0.0, &t);
        // Same owner and kind, almost detected: ignored, not overwritten.
        a.alarm(FOE, [500.0, 0.0, 0.0], -5.0, Cause::Event(EventType::Bullet), 1.0, &t);
        // Another kind, another owner: no fresher alarm to hijack the search.
        a.alarm(FOE, [600.0, 0.0, 0.0], -5.0, Cause::Event(EventType::Explosion), 2.0, &t);
        a.alarm(FOE2, [700.0, 0.0, 0.0], 0.0, Cause::Event(EventType::Beam), 3.0, &t);
        assert_eq!(a.alarms.len(), 1);
        let s = a.search_alarm().unwrap();
        assert_eq!((s.at, s.size), ([100.0, 0.0, 0.0], 10.0));
        // A new detected event recentres it.
        a.alarm(FOE2, [800.0, 0.0, 0.0], 3.0, Cause::Event(EventType::Bullet), 4.0, &t);
        assert_eq!(a.search_alarm().unwrap().at, [800.0, 0.0, 0.0]);
        // Once the detected alarms ran out, almost-detected events count again.
        let later = 4.0 + t.alarm + 1.0;
        a.alarm(FOE, [900.0, 0.0, 0.0], -5.0, Cause::Event(EventType::Bullet), later, &t);
        assert_eq!(a.search_alarm().unwrap().at, [900.0, 0.0, 0.0]);

        // An almost-detected search is recentred by any new event.
        let mut b = Awareness::default();
        b.alarm(FOE, [100.0, 0.0, 0.0], -10.0, Cause::Event(EventType::Bullet), 0.0, &t);
        b.alarm(FOE2, [200.0, 0.0, 0.0], -3.0, Cause::Event(EventType::Explosion), 1.0, &t);
        assert_eq!(b.search_alarm().unwrap().at, [200.0, 0.0, 0.0]);
        b.alarm(FOE, [300.0, 0.0, 0.0], 4.0, Cause::Event(EventType::Bullet), 2.0, &t);
        assert_eq!(b.search_alarm().unwrap().at, [300.0, 0.0, 0.0]);
        // A noticed hostile's alarm is not an event: it does not block one.
        let mut c = Awareness::default();
        c.alarm(FOE, [100.0, 0.0, 0.0], 10.0, Cause::Noticed, 0.0, &t);
        c.alarm(FOE2, [200.0, 0.0, 0.0], -5.0, Cause::Event(EventType::Bullet), 1.0, &t);
        assert_eq!(c.alarms.len(), 2);
    }

    /// Hostiles Prioritize Player: with the choice set, the player while detected, else
    /// its own choice.
    #[test]
    fn a_fighter_set_on_the_player_fights_it_while_detected() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(50.0), [100.0, 0.0, 0.0], 0.0, &t);
        a.observe(FormId::PLAYER_REF, &det(10.0), [900.0, 0.0, 0.0], 0.0, &t);
        assert_eq!(a.combat_target().map(|x| x.0), Some(FOE));
        a.prefer_player = true;
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId::PLAYER_REF));
        assert_eq!(a.own_target().map(|x| x.0), Some(FOE));
        a.forget(FormId::PLAYER_REF);
        assert_eq!(a.combat_target().map(|x| x.0), Some(FOE));
    }

    #[test]
    fn a_noticed_hostile_alerts_and_the_alert_runs_out() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t);
        assert_eq!(step(&mut a, 0.0), Some((State::Normal, State::Alert)));
        assert_eq!(a.search_alarm().map(|x| x.at), Some([100.0, 0.0, 0.0]));
        // Still noticed: the alarm moves with it and stays.
        a.observe(FOE, &det(-12.0), [150.0, 0.0, 0.0], 15.0, &t);
        assert_eq!(step(&mut a, 15.0), None);
        assert_eq!(a.search_alarm().map(|x| x.at), Some([150.0, 0.0, 0.0]));
        // Not noticed again: the alarm runs out, back to Normal.
        a.observe(FOE, &det(-40.0), [150.0, 0.0, 0.0], 20.0, &t);
        assert_eq!(step(&mut a, 34.9), None);
        assert_eq!(step(&mut a, 35.0), Some((State::Alert, State::Normal)));
        assert!(a.alarms.is_empty() && a.targets.is_empty());
    }

    #[test]
    fn a_hidden_hostile_does_nothing() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(-30.0), [0.0; 3], 0.0, &t);
        assert_eq!(step(&mut a, 0.0), None);
        assert_eq!(a.state, State::Normal);
    }

    #[test]
    fn a_fighter_keeps_its_target_within_the_margin() {
        let mut a = Awareness::default();
        let t = |value: f64| Target { band: Band::Detected, value, at: [0.0; 3], detected: Some(0.0), hidden_since: None };
        a.targets.insert(FormId(1), t(60.0));
        a.targets.insert(FormId(2), t(40.0));
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(1)));
        a.fighting = Some(FormId(1));
        // The other's value goes above, within the margin: it keeps its target.
        a.targets.insert(FormId(2), t(100.0));
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(1)));
        // Beyond the margin, or its target no longer detected: it turns to the other.
        a.targets.insert(FormId(2), t(60.0 + TARGET_KEEP_MARGIN + 1.0));
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(2)));
        a.targets.insert(FormId(2), t(70.0));
        a.targets.insert(FormId(1), Target { band: Band::Noticed, ..t(60.0) });
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(2)));
    }

    /// #9215 (player report R-QQ6LZA5M): a fighter that turns towards cover, a sneaking
    /// player 272 units behind it, measures -7.7 (noticed) with nothing seen or heard. It
    /// knows of its foe a while longer and fights it, at where it last knew it to be; the
    /// Lost timer goes by detection alone.
    #[test]
    fn a_fighter_that_turns_its_back_still_knows_of_its_target() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(50.0), [100.0, 0.0, 0.0], 0.0, &t);
        assert_eq!(step(&mut a, 0.0), Some((State::Normal, State::Combat)));
        for i in 1..40 {
            let now = f64::from(i) * 0.25;
            a.observe(FOE, &det(-7.7), [300.0, 0.0, 0.0], now, &t);
            assert_eq!(a.combat_target().map(|(id, x)| (id, x.at)), Some((FOE, [100.0, 0.0, 0.0])), "at {now} s");
            assert!(a.detected_target().is_none() && !a.perceives(FOE));
            assert_eq!(step(&mut a, now), None);
        }
        a.observe(FOE, &det(-7.7), [300.0, 0.0, 0.0], TARGET_HOLD, &t);
        step(&mut a, TARGET_HOLD);
        assert!(a.combat_target().is_none(), "undetected for the whole hold");
        assert_eq!((a.state, step(&mut a, t.lost)), (State::Combat, Some((State::Combat, State::Lost))));
        assert!(a.combat_target().is_none());
    }

    /// A foe it detects now comes before one it only still knows of, and one that died or
    /// left its measurements is known no longer.
    #[test]
    fn a_known_target_gives_way_to_a_detected_one_and_goes_with_it() {
        let t = Timers::default();
        let other = FormId(0x0000_0999);
        let mut a = Awareness::default();
        a.observe(FOE, &det(50.0), [0.0; 3], 0.0, &t);
        step(&mut a, 0.0);
        a.observe(FOE, &det(-7.7), [0.0; 3], 1.0, &t);
        step(&mut a, 1.0);
        let mut b = a.clone();
        b.observe(other, &det(5.0), [0.0; 3], 1.0, &t);
        assert_eq!(b.combat_target().map(|x| x.0), Some(other));
        let mut gone = a.clone();
        gone.forget(FOE);
        assert!(gone.combat_target().is_none());
        a.lose_unmeasured(1.25, |_| false);
        assert!(a.combat_target().is_none());
    }

    /// The detection of a cloaked, standing gunman in the detector's plain view outdoors,
    /// by the formula and its default settings; `shot`: its rifle was heard this round.
    fn cloaked(distance: f64, shot: bool) -> Detection {
        use crate::detection::{Pair, Settings, Situation};
        let s = Situation { distance, exterior: true, line_of_sight: true, in_view: true, light: 20.0, detector_alert: true, action_sound: if shot { 100.0 } else { 0.0 }, ..Default::default() };
        Settings::default().evaluate(&Pair { target_invisible: true, ..Default::default() }, &s)
    }

    /// #9213 (player report R-FA2WX82G): a cloaked super mutant (Chameleon 95) in plain view
    /// shoots every 3 s. It is detected only in the round its shot is heard; between the
    /// shots the fighter still knows where it is, near and far, and may fire back.
    #[test]
    fn a_cloaked_gunman_in_plain_view_stays_a_target_between_its_shots() {
        let t = Timers::default();
        for distance in [400.0, 1636.0] {
            let mut a = Awareness::default();
            let mut detected = 0;
            for i in 0..120 {
                let (now, shot) = (f64::from(i) * 0.25, i % 12 == 0);
                let d = cloaked(distance, shot);
                assert_eq!(d.band == Band::Detected, shot, "{distance} units, {now} s: {d:?}");
                detected += usize::from(d.band == Band::Detected);
                let at = [distance as f32, now as f32, 0.0];
                a.observe(FOE, &d, at, now, &t);
                step(&mut a, now);
                assert_eq!(a.state, State::Combat);
                assert!(a.perceives(FOE));
                assert_eq!(a.combat_target().map(|(id, x)| (id, x.at)), Some((FOE, at)), "seen where it is now");
            }
            assert_eq!(detected, 10);
            // It stops shooting: known for the hold after its last shot, then no longer.
            let last = 27.0;
            a.observe(FOE, &cloaked(distance, false), [0.0; 3], last + TARGET_HOLD, &t);
            step(&mut a, last + TARGET_HOLD);
            assert!(!a.perceives(FOE) && a.combat_target().is_none());
        }
    }

    /// Two cloaked gunmen shoot in turn: a fighter committed to one keeps it while it is in
    /// plain view, and turns to the other when it goes behind something.
    #[test]
    fn a_fighter_does_not_turn_to_whichever_cloaked_foe_fired_last() {
        let t = Timers::default();
        let round = |a: &mut Awareness, now: f64, shoots: FormId, first_in_sight: bool| {
            for foe in [FOE, FOE2] {
                let mut d = cloaked(1000.0, shoots == foe);
                d.seen = foe != FOE || first_in_sight;
                a.observe(foe, &d, [1000.0, 0.0, 0.0], now, &t);
            }
            a.at = Some([0.0; 3]);
            step(a, now);
            a.combat_target().map(|x| x.0)
        };
        let mut a = Awareness::default();
        assert_eq!(round(&mut a, 0.0, FOE, true), Some(FOE));
        assert_eq!(round(&mut a, 1.0, FOE2, true), Some(FOE));
        assert_eq!(round(&mut a, 2.0, FOE, true), Some(FOE));
        let mut hidden = a.clone();
        assert_eq!(round(&mut hidden, 3.0, FOE2, false), Some(FOE2), "out of sight: the other at once");
        assert_eq!(round(&mut a, TARGET_COMMIT, FOE2, true), Some(FOE2), "the commitment over");
    }

    /// With the Lost timer set shorter than the hold, a searching fighter's memory does not
    /// put it back into Combat.
    #[test]
    fn a_lost_fighter_holds_no_target() {
        let t = Timers { lost: 3.0, ..Timers::default() };
        let mut a = Awareness::default();
        a.observe(FOE, &det(50.0), [0.0; 3], 0.0, &t);
        a.settle(ME, 0.0, &t, true);
        a.observe(FOE, &det(-7.7), [0.0; 3], 3.0, &t);
        assert_eq!(a.settle(ME, 3.0, &t, true).map(|c| c.to), Some(State::Lost));
        assert!(a.combat_target().is_none());
        a.observe(FOE, &det(-7.7), [0.0; 3], 3.25, &t);
        assert_eq!(a.settle(ME, 3.25, &t, true), None);
        assert_eq!(a.state, State::Lost);
    }

    #[test]
    fn a_fighter_commits_to_a_new_target() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FormId(1), &det(60.0), [0.0; 3], 0.0, &t);
        a.observe(FormId(2), &det(40.0), [0.0; 3], 0.0, &t);
        step(&mut a, 0.0);
        assert_eq!(a.fighting, Some(FormId(1)));
        // Far above its target within the commitment: it keeps its target, unless the
        // other is much nearer.
        a.at = Some([0.0; 3]);
        a.observe(FormId(1), &det(60.0), [1000.0, 0.0, 0.0], 1.0, &t);
        a.observe(FormId(2), &det(60.0 + TARGET_KEEP_MARGIN + 10.0), [600.0, 0.0, 0.0], 1.0, &t);
        step(&mut a, 1.0);
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(1)));
        a.observe(FormId(2), &det(60.0 + TARGET_KEEP_MARGIN + 10.0), [400.0, 0.0, 0.0], 1.0, &t);
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(2)), "a much nearer one breaks it");
        a.observe(FormId(2), &det(60.0 + TARGET_KEEP_MARGIN + 10.0), [600.0, 0.0, 0.0], 1.0, &t);
        // The commitment over: the margin decides.
        step(&mut a, TARGET_COMMIT);
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(2)));
        // Its new target out of sight: it turns back at once, committed again.
        let s = TARGET_COMMIT + 1.0;
        step(&mut a, s);
        a.observe(FormId(2), &det(-5.0), [0.0; 3], s, &t);
        step(&mut a, s);
        assert_eq!((a.fighting, a.committed), (Some(FormId(1)), true));
        // Its target dead (forgotten): it turns to the other at once.
        a.observe(FormId(2), &det(10.0), [0.0; 3], s + 1.0, &t);
        a.forget(FormId(1));
        step(&mut a, s + 1.0);
        assert_eq!(a.combat_target().map(|x| x.0), Some(FormId(2)));
    }

    #[test]
    fn detected_goes_to_combat_from_normal_and_from_alert() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(5.0), [0.0; 3], 0.0, &t);
        assert_eq!(step(&mut a, 0.0), Some((State::Normal, State::Combat)));
        let mut b = Awareness::default();
        b.observe(FOE, &det(-5.0), [0.0; 3], 0.0, &t);
        step(&mut b, 0.0);
        b.observe(FOE, &det(3.0), [0.0; 3], 1.0, &t);
        assert_eq!(step(&mut b, 1.0), Some((State::Alert, State::Combat)));
        assert_eq!(b.combat_target().map(|x| x.0), Some(FOE));
    }

    #[test]
    fn combat_loses_its_target_searches_and_gives_up() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(10.0), [10.0, 0.0, 0.0], 0.0, &t);
        step(&mut a, 0.0);
        // Undetected (noticed) for less than the lost timer: still Combat.
        a.observe(FOE, &det(-5.0), [20.0, 0.0, 0.0], 1.0, &t);
        assert_eq!(step(&mut a, t.lost - 0.5), None);
        // Long enough: Lost, searching where it was last seen.
        assert_eq!(step(&mut a, t.lost), Some((State::Combat, State::Lost)));
        assert!(a.alarms.iter().any(|x| x.cause == Cause::LostTarget && x.owner == FOE));
        // Seen again: Combat.
        let s = t.lost + 1.0;
        a.observe(FOE, &det(1.0), [30.0, 0.0, 0.0], s, &t);
        assert_eq!(step(&mut a, s), Some((State::Lost, State::Combat)));
        // [design, #2010] Hidden: Lost after the lost timer, retained through a search;
        // without AI progress the safety deadline eventually releases it.
        a.observe(FOE, &det(-50.0), [30.0, 0.0, 0.0], s + 1.0, &t);
        assert_eq!(step(&mut a, s + t.lost - 0.5), None);
        assert_eq!(step(&mut a, s + t.lost), Some((State::Combat, State::Lost)));
        assert!(a.targets.contains_key(&FOE), "lost before it is forgotten");
        assert_eq!(step(&mut a, s + t.lost + 30.0), None, "ordinary timers cannot interrupt the search");
        assert!(a.targets.contains_key(&FOE));
        assert_eq!(step(&mut a, s + t.lost + LOST_SEARCH_STALL_SECONDS), Some((State::Lost, State::Normal)));
    }

    #[test]
    fn a_target_a_mate_detects_is_neither_lost_nor_forgotten() {
        // #972 (docs/spec-notes/combat-groups.md §3): hidden from it for longer than both
        // timers, but a member of its group saw it half a second ago.
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(10.0), [0.0; 3], 0.0, &t);
        step(&mut a, 0.0);
        a.observe(FOE, &det(-50.0), [0.0; 3], 0.5, &t);
        let end = t.lost.max(t.forget_target) + 5.0;
        let mut s = 1.0;
        while s <= end {
            a.shared.insert(FOE, s - 0.5);
            assert_eq!(step(&mut a, s), None, "at {s}");
            s += 1.0;
        }
        assert!(a.targets.contains_key(&FOE));
        // The mates lose it too: Lost the lost timer after their last sighting.
        let last = s - 1.5;
        assert_eq!(step(&mut a, last + t.lost - 0.5), None);
        assert_eq!(step(&mut a, last + t.lost), Some((State::Combat, State::Lost)));
    }

    #[test]
    fn a_fighter_called_by_an_ally_takes_the_alarms_owner() {
        // #972 (combat-groups.md §2): alarmed about FOE2 (the first of the foes to start),
        // it detects FOE far better, yet takes FOE2 while it detects it.
        let t = Timers::default();
        let mut a = Awareness::default();
        a.alarm(FOE2, [0.0; 3], 0.0, Cause::Ally, 0.0, &t);
        step(&mut a, 0.0);
        a.observe(FOE, &det(10.0 + TARGET_KEEP_MARGIN + 30.0), [0.0; 3], 1.0, &t);
        a.observe(FOE2, &det(10.0), [0.0; 3], 1.0, &t);
        assert_eq!(step(&mut a, 1.0), Some((State::Alert, State::Combat)));
        assert_eq!(a.combat_target().map(|x| x.0), Some(FOE2));
        // Without the call it takes the one it detects best.
        let mut b = Awareness::default();
        b.observe(FOE, &det(10.0 + TARGET_KEEP_MARGIN + 30.0), [0.0; 3], 1.0, &t);
        b.observe(FOE2, &det(10.0), [0.0; 3], 1.0, &t);
        step(&mut b, 1.0);
        assert_eq!(b.combat_target().map(|x| x.0), Some(FOE));
    }

    #[test]
    fn combat_ends_when_no_target_is_left() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(10.0), [0.0; 3], 0.0, &t);
        step(&mut a, 0.0);
        a.forget(FOE);
        assert_eq!(step(&mut a, 0.5), Some((State::Combat, State::Normal)));
    }

    #[test]
    fn an_event_heard_while_alert_puts_its_owner_on_the_target_list() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.alarm(FOE, [0.0; 3], -10.0, Cause::Event(EventType::Bullet), 0.0, &t);
        assert!(a.targets.is_empty(), "not yet alert");
        assert_eq!(step(&mut a, 0.0), Some((State::Normal, State::Alert)));
        a.alarm(FOE2, [5.0, 0.0, 0.0], -10.0, Cause::Event(EventType::Generic), 1.0, &t);
        assert!(a.targets.contains_key(&FOE2) && a.targets[&FOE2].detected.is_none());
        assert_eq!(a.search_alarm().map(|x| x.owner), Some(FOE2), "the latest alarm is searched");
    }

    #[test]
    fn no_combat_alert_keeps_the_actor_normal_but_not_out_of_combat() {
        let t = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(-10.0), [0.0; 3], 0.0, &t);
        assert_eq!(a.settle(ME, 0.0, &t, false), None);
        a.observe(FOE, &det(10.0), [0.0; 3], 1.0, &t);
        assert_eq!(a.settle(ME, 1.0, &t, false).map(|c| c.to), Some(State::Combat));
    }

    #[test]
    fn the_topics_are_named_from_and_to() {
        assert_eq!(State::Normal.topic_to(State::Alert), Some("NormalToAlert"));
        assert_eq!(State::Combat.topic_to(State::Lost), Some("CombatToLost"));
        assert_eq!(State::Alert.topic_to(State::Lost), None);
        assert_eq!(State::Lost.idle_topic(), Some("LostIdle"));
        assert!(State::Lost.in_combat() && !State::Normal.in_combat() && !State::Combat.searching());
    }

    #[test]
    fn alert_quick_drops_when_never_detected_target_hides_early() {
        // #5581 (alert_quick_drop_10 / alert_quick_drop_3): default 10 s within 20 s.
        let t10 = Timers::default();
        let mut a = Awareness::default();
        a.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 2.86, &t10);
        assert_eq!(a.settle(ME, 2.86, &t10, true).map(|c| (c.from, c.to)), Some((State::Normal, State::Alert)));
        a.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 6.64, &t10);
        assert_eq!(a.settle(ME, 16.5, &t10, true), None);
        assert_eq!(a.settle(ME, 16.64, &t10, true).map(|c| (c.from, c.to)), Some((State::Alert, State::Normal)));

        // Overridden fCombatSearchTargetHiddenRemoveTime = 3.0 s.
        let t3 = Timers { search_hidden_remove: 3.0, ..t10 };
        let mut b = Awareness::default();
        b.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 2.85, &t3);
        assert_eq!(b.settle(ME, 2.85, &t3, true).map(|c| (c.from, c.to)), Some((State::Normal, State::Alert)));
        b.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 6.63, &t3);
        assert_eq!(b.settle(ME, 9.5, &t3, true), None);
        assert_eq!(b.settle(ME, 9.63, &t3, true).map(|c| (c.from, c.to)), Some((State::Alert, State::Normal)));

        // Re-noticing before remove time elapses resets the hidden clock.
        let mut c = Awareness::default();
        c.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t10);
        c.settle(ME, 0.0, &t10, true);
        c.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 2.0, &t10);
        c.observe(FOE, &det(-10.0), [120.0, 0.0, 0.0], 4.0, &t10);
        c.observe(FOE, &det(-100.0), [120.0, 0.0, 0.0], 5.0, &t10);
        assert_eq!(c.settle(ME, 12.0, &t10, true), None, "first hide at 2 s was reset by re-notice at 4 s");
        assert_eq!(c.settle(ME, 15.0, &t10, true).map(|x| (x.from, x.to)), Some((State::Alert, State::Normal)));

        // Past search_hidden_max (hide at 11 s + 10 s = 21 s > 20 s): falls back to alarm expiry.
        let mut d = Awareness::default();
        d.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t10);
        d.settle(ME, 0.0, &t10, true);
        d.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 10.5, &t10);
        d.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 11.0, &t10);
        assert_eq!(d.settle(ME, 21.5, &t10, true), None, "outside search_hidden_max window");
        assert_eq!(d.settle(ME, 30.5, &t10, true).map(|x| (x.from, x.to)), Some((State::Alert, State::Normal)));

        // Unmeasured target leaving detection reach also quick-drops via lose_unmeasured.
        let mut e = Awareness::default();
        e.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t10);
        e.settle(ME, 0.0, &t10, true);
        e.lose_unmeasured(1.0, |_| false);
        assert_eq!(e.settle(ME, 10.9, &t10, true), None);
        assert_eq!(e.settle(ME, 11.0, &t10, true).map(|x| (x.from, x.to)), Some((State::Alert, State::Normal)));

        // Non-quick-drop alarms (heard-event, ally, hurt, and unmeasured bystander
        // danger-assist `Cause::Noticed` from `provocation.rs`) keep `Timers::alarm`.
        for cause in [Cause::Event(EventType::Bullet), Cause::Ally, Cause::Hurt, Cause::Noticed] {
            let mut f = Awareness::default();
            f.alarm(FOE, [100.0, 0.0, 0.0], -5.0, cause, 0.0, &t3);
            assert_eq!(f.settle(ME, 0.0, &t3, true).map(|x| (x.from, x.to)), Some((State::Normal, State::Alert)));
            f.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 1.0, &t3);
            f.lose_unmeasured(1.0, |_| false);
            assert_eq!(f.settle(ME, 10.0, &t3, true), None, "{cause:?} keeps Timers::alarm");
            assert_eq!(f.settle(ME, 20.0, &t3, true).map(|x| (x.from, x.to)), Some((State::Alert, State::Normal)));
        }

        // Hidden while `may_alert == false`, then Alert allowed later: hidden clock counts
        // from Alert start (`since`), avoiding a one-round Alert blip.
        let mut g = Awareness::default();
        g.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t3);
        assert_eq!(g.settle(ME, 0.0, &t3, false), None);
        g.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 1.0, &t3);
        assert_eq!(g.settle(ME, 5.0, &t3, true).map(|x| (x.from, x.to)), Some((State::Normal, State::Alert)));
        assert_eq!(g.settle(ME, 5.5, &t3, true), None, "does not immediately drop on the next settle");
        assert_eq!(g.settle(ME, 8.0, &t3, true).map(|x| (x.from, x.to)), Some((State::Alert, State::Normal)));

        // Edge values: remove == 0 drops on first settle after hide; negative disables quick-drop.
        let t0 = Timers { search_hidden_remove: 0.0, ..t10 };
        let mut h = Awareness::default();
        h.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t0);
        h.settle(ME, 0.0, &t0, true);
        h.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 2.0, &t0);
        assert_eq!(h.settle(ME, 2.0, &t0, true).map(|x| (x.from, x.to)), Some((State::Alert, State::Normal)));

        let t_neg = Timers { search_hidden_remove: -1.0, ..t10 };
        let mut k = Awareness::default();
        k.observe(FOE, &det(-10.0), [100.0, 0.0, 0.0], 0.0, &t_neg);
        k.settle(ME, 0.0, &t_neg, true);
        k.observe(FOE, &det(-100.0), [100.0, 0.0, 0.0], 1.0, &t_neg);
        assert_eq!(k.settle(ME, 15.0, &t_neg, true), None, "negative remove disables quick-drop");

        // Save compatibility: Alarm JSON without `quick_drop` / `hidden_since` deserializes
        // with defaults, and round-trips with both set.
        let legacy = Alarm { owner: FOE, at: [1.0, 2.0, 3.0], size: -10.0, cause: Cause::Noticed, raised: 0.0, refreshed: 0.0, expires: 20.0, quick_drop: false, hidden_since: None };
        let old_json = serde_json::to_string(&legacy).unwrap();
        assert!(!old_json.contains("quick_drop") && !old_json.contains("hidden_since"), "{old_json}");
        let old: Alarm = serde_json::from_str(&old_json).expect("legacy alarm JSON");
        assert!(!old.quick_drop && old.hidden_since.is_none());
        let with_fields = Alarm { quick_drop: true, hidden_since: Some(6.5), ..old };
        let round: Alarm = serde_json::from_str(&serde_json::to_string(&with_fields).unwrap()).unwrap();
        assert_eq!(round, with_fields);
    }
}

#[cfg(test)]
#[path = "w6d8_restrained_combat_tests.rs"]
mod w6d8_restrained_combat_tests;
