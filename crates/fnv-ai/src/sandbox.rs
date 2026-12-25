//! Sandboxing: what an actor under a Sandbox (or Wander) package does once it is in the
//! package's area. It looks at what is around it and picks one thing after another: a
//! seat, an idle marker, a walk to somewhere near; a bed at night; a seat at mealtimes.
//!
//! What is documented [GECK wiki, Sandbox Package] and followed here:
//! - the package's flags switch behaviours off (record bits "No Eating", "No Sleeping",
//!   "No Conversation", "No Idle Markers", "No Furniture", "No Wandering");
//! - objects are taken from within the package's radius; an object just used is not
//!   chosen again at once; each kind of behaviour has a weight that drops to zero when
//!   the kind was just chosen and grows back while others are;
//! - sleep: a start time rolled between `fSandboxSleepStartMin` (19) and
//!   `fSandboxSleepStartMax` (1), a duration between `fSandboxSleepDurationMin` (6) and
//!   `fSandboxSleepDurationMax` (10) hours, rolled when the package starts and again
//!   each day;
//! - meals: breakfast starting 6–9, lunch 11–14, dinner 17–20, lasting 0.5–2 hours
//!   (`fSandboxBreakfastMin` …), rolled the same way;
//! - low-energy actors spend more time sitting and eating, high-energy ones wandering
//!   and idling.
//!
//! What is ours, because the documentation gives no numbers ("various gamesettings and
//! formulas"): how an object is scored (nearer is better), how fast weights grow back,
//! how long each behaviour lasts, how long an object with no way to it stays out of the
//! choices (`RETRY_DELAYS`), when the object just used comes back as the only one open
//! (`SOLE_OBJECT_AGAIN_AFTER`, #1505), that an actor without a bed in its area does not
//! sleep, that an actor does not choose an idle marker whose idles are all another
//! skeleton's clips (`clip_fits`: a person at a robot's marker, #1660), and that a meal is
//! taken only on a free seat: with none, the actor goes on with its other choices through
//! the meal window (#2011). A bed is one the actor may sleep in: unowned, its own or its
//! faction's [observed: #5582, docs/spec-notes/furniture.md §10]. Not done: conversations between actors, picking up and eating
//! food (an eating actor sits down, as an Eat package's does), and the idles an idle
//! marker lists (the actor goes there and faces its way).

use crate::furniture::{Eligibility, Held};
use crate::goal::{self, Goal};
use fnv_game::ai::SandboxPhase;
use fnv_game::game::Game;
use fnv_game::package::{furniture, type_flags, PackageDef};
use fnv_nav::graph::NONE;
use fnv_nav::{NavGraph, Place};
use fnv_sim::{FormId, settings::{Setting, builtin_default}};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The skeleton folder a model path lies in, as the first two folders under `meshes\`
/// in lower case (`characters\_male`, `creatures\protectron`); `None` for a path
/// without two folders.
fn skeleton_family(path: &str) -> Option<String> {
    let p = path.to_ascii_lowercase().replace('/', "\\");
    let p = p.strip_prefix("meshes\\").unwrap_or(&p);
    let mut parts = p.split('\\').filter(|s| !s.is_empty());
    let (a, b) = (parts.next()?, parts.next()?);
    // A file name is not a folder.
    parts.next()?;
    Some(format!("{a}\\{b}"))
}

/// Whether an idle clip at `clip` is one an actor with the skeleton model `skeleton` can
/// play: false only when both lie in known folders and the folders differ. A clip binds to
/// the actor's bones by name and the protectron's skeleton shares the biped's names, so
/// another skeleton's clip moves a person's head and neck to the robot's [observed:
/// #1660]. The original's rule is not known [design].
pub fn clip_fits(skeleton: &str, clip: &str) -> bool {
    match (skeleton_family(skeleton), skeleton_family(clip)) {
        (Some(s), Some(c)) => s == c,
        _ => true,
    }
}

/// Whether an actor with the skeleton model `skeleton` may choose an idle marker of base
/// `base`: unless every idle it lists names a `.kf` from another skeleton's folder
/// (`clip_fits`). One with no idles, or an idle naming no clip, stays open. A script's
/// SetIdleMarkerAnimation(s) list is the one read when there is one.
fn marker_fits(game: &Game, skeleton: &str, base: FormId) -> bool {
    let Some(c) = game.other.idle_markers.get(&base).or_else(|| game.data.idle_markers.get(&base)) else { return true };
    let clips: Vec<&str> = c.idles.iter().filter_map(|i| game.data.idles.get(i)?.model.as_deref()).filter(|m| m.to_ascii_lowercase().ends_with(".kf")).collect();
    clips.is_empty() || clips.len() < c.idles.len() || clips.iter().any(|m| clip_fits(skeleton, m))
}

/// Reach of a sandbox whose location has no radius of its own, game units [our choice;
/// the default sandbox packages use 512].
pub const DEFAULT_RADIUS: f32 = 512.0;

/// How far above or below its area's centre a sandboxer with a radius counts as off the
/// area ([`Sandbox::off_area`]): a floor or two, twice the 256 units a walk's arrival
/// allows (`Ai::within`) [our choice, #5543: what the original does is not measured].
pub const OFF_AREA_HEIGHT: f32 = 512.0;

/// The behaviours a package leaves on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Allowed {
    pub eating: bool,
    pub sleeping: bool,
    pub conversation: bool,
    pub idle_markers: bool,
    pub furniture: bool,
    pub wandering: bool,
}

impl Allowed {
    /// [design, #2715] The sole-marker exemption requires every other package
    /// behaviour off, even when an allowed alternative has no available objects.
    fn only_idle_markers(self) -> bool {
        self.idle_markers && !self.eating && !self.sleeping && !self.conversation && !self.furniture && !self.wandering
    }

    pub fn of(def: &PackageDef) -> Allowed {
        Allowed {
            eating: !def.sandbox_flag(type_flags::NO_EATING),
            sleeping: !def.sandbox_flag(type_flags::NO_SLEEPING),
            conversation: !def.sandbox_flag(type_flags::NO_CONVERSATION),
            idle_markers: !def.sandbox_flag(type_flags::NO_IDLE_MARKERS),
            furniture: !def.sandbox_flag(type_flags::NO_FURNITURE),
            wandering: !def.sandbox_flag(type_flags::NO_WANDERING),
        }
    }
}

/// What a sandboxing actor is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "doing", content = "object", rename_all = "snake_case")]
pub enum Doing {
    /// Nothing in particular (nothing around to use, or between two things).
    Standing,
    /// Walked to a spot in the area.
    Wandering,
    Sitting(FormId),
    AtIdleMarker(FormId),
    Sleeping(FormId),
    /// A meal, on a seat. The sandbox chooses a meal only when a seat is free (#2011);
    /// `None` is not chosen any more.
    Eating(Option<FormId>),
}

impl Doing {
    /// The furniture the behaviour uses.
    pub fn furniture(&self) -> Option<FormId> {
        match self {
            Doing::Sitting(f) | Doing::Sleeping(f) | Doing::Eating(Some(f)) => Some(*f),
            _ => None,
        }
    }

    fn object(&self) -> Option<FormId> {
        match self {
            Doing::AtIdleMarker(m) => Some(*m),
            d => d.furniture(),
        }
    }
}

/// When the current behaviour is over.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Until {
    /// `Game::time`, seconds.
    Time(f64),
    /// GameDaysPassed (sleep and meals run on the game's clock).
    Day(f32),
}

impl Until {
    fn due(self, game: &Game) -> bool {
        match self {
            Self::Time(t) => game.time >= t,
            Self::Day(d) => game.world.calendar().map_or(true, |c| c.days_passed >= d),
        }
    }
}

/// A behaviour chosen and what it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub doing: Doing,
    /// Where to go first, if anywhere.
    pub target: Option<Place>,
    /// The way to face there (an idle marker's).
    pub heading: Option<f32>,
    until: Until,
}

impl Choice {
    pub(crate) fn missed_schedule(&self, game: &Game) -> bool {
        matches!(self.until, Until::Day(_)) && self.until.due(game)
    }
}

/// A small deterministic generator (SplitMix64): a sandbox must not disturb the script
/// runtime's random numbers, and runs must repeat.
#[derive(Debug, Clone)]
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub(crate) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
}

/// The kinds of behaviour that take turns.
const FURNITURE: usize = 0;
const IDLE_MARKER: usize = 1;
const WANDER: usize = 2;

/// How long an object with no way to it stays out of the choices, seconds of `Game::time`
/// from each failure, longer with each failure in a row and capped at the last [design:
/// our balance of how soon an actor notices a restored way against what failed searches
/// cost; neither the documentation nor the original gives numbers].
const RETRY_DELAYS: [f64; 5] = [60.0, 120.0, 240.0, 480.0, 600.0];

/// Random points a guard's wander tries before it takes a triangle centre
/// ([`Sandbox::guard`]) [design, #2027].
const POINT_TRIES: usize = 8;

/// How long an actor does something else (stands or wanders) before the object it used
/// last may be chosen again when it is the only object open, seconds of `Game::time` from
/// the first other behaviour begun [design, #1505: the maintainer's handed-off choice, about
/// a short seat's or a default idle marker's stint (45 s, 30 s); under review in
/// owner-review.md]. The GECK wiki documents a related setting,
/// `iSandBoxPreventRepeatedActionTime`, default 30: a sandboxer does not repeat an action on
/// the same object until that many seconds have passed [documented: GECK wiki,
/// iSandBoxPreventRepeatedActionTime]. This rule is not that setting and claims no parity
/// with it: it applies only to the sole object, and counts from the other behaviour.
/// [design, #2715] `Allowed::only_idle_markers` exempts its sole eligible last marker.
pub const SOLE_OBJECT_AGAIN_AFTER: f64 = 60.0;

/// An object there was no way to, the last time the actor tried.
#[derive(Debug, Clone, Copy)]
struct FailedObject {
    /// `Game::time` from which it may be chosen again.
    retry_at: f64,
    /// Which of [`RETRY_DELAYS`] its last failure waits.
    stage: usize,
}

pub struct Sandbox {
    pub allowed: Allowed,
    centre: Place,
    /// Objects and wander spots within this of the centre; infinite for an "in cell"
    /// location (the whole cell).
    radius: f32,
    rng: Rng,
    weights: [f32; 3],
    last_object: Option<FormId>,
    /// `Game::time` when the first behaviour without an object began since the last object's
    /// ([`SOLE_OBJECT_AGAIN_AFTER`]); none until one has. Not saved, like `last_object`.
    other_since: Option<f64>,
    /// Objects there was no way to. An entry stays after its wait is over, to keep its
    /// stage, until the object's behaviour begins [design]. Not saved: a load starts it
    /// empty.
    failed_objects: BTreeMap<FormId, FailedObject>,
    /// The day the sleep and meal times were rolled for.
    day: i32,
    /// Start hour and duration in hours.
    sleep: (f32, f32),
    meals: [(f32, f32); 3],
    /// The actor's Energy level (`Game::energy_level`), 0 to 1, as the package started; the live
    /// `fAIEnergyLevelBase` is added where it is used ([`Sandbox::energy`]).
    energy: f32,
    pub doing: Doing,
    until: Until,
    /// Chosen, and being walked to.
    pub(crate) pending: Option<Choice>,
    /// `Game::time` when the last choice was made.
    chosen_at: f64,
    /// It got up from furniture for its last choice, which has not begun yet
    /// ([`Sandbox::phase`]).
    pub(crate) got_up: bool,
    /// Another behaviour took control; cancellation runs once until the next choice.
    interrupted: bool,
    /// Wander spots are random points of the navmesh within the radius, not triangle
    /// centres ([`Sandbox::guard`]).
    points: bool,
    /// Choices made in a meal window with no free seat, so no meal (#2011): for reports
    /// and smoke tests. Not saved.
    seatless_meals: u32,
}

/// A sandbox's day as a save keeps it ([`crate::progress`]): where its random numbers
/// stand, the day its sleep and meal times were rolled for, those times, and its energy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub rng: u64,
    pub day: i32,
    pub sleep: (f32, f32),
    pub meals: [(f32, f32); 3],
    pub energy: f32,
}

fn setting(game: &Game, name: &str, default: f32) -> f32 {
    game.world.forms.setting_f32(name).unwrap_or(default)
}

fn sandbox_default(name: &str) -> f64 {
    f64::from(builtin_default(name).and_then(Setting::as_f32).expect("sandbox setting default"))
}

fn live_setting(game: &Game, name: &str) -> f64 {
    game.world.setting_f32(name).filter(|v| v.is_finite()).map_or_else(|| sandbox_default(name), f64::from)
}

/// The settings of a timed sandbox activity (docs/spec-notes/sandbox-game-settings.md).
#[derive(Clone, Copy)]
enum ActivityTuning {
    Furniture,
    IdleMarker,
    Wandering,
}

impl ActivityTuning {
    fn duration_scale(self, game: &Game, sample: f32) -> f64 {
        let name = match self {
            Self::Furniture => "fSandboxDurationMultFurniture",
            Self::IdleMarker => "fSandboxDurationMultIdleMarker",
            Self::Wandering => "fSandboxDurationMultWandering",
        };
        let base = live_setting(game, "fSandboxDurationBase").max(0.0);
        let range = live_setting(game, "fSandboxDurationRangeMult").max(0.0);
        let activity = live_setting(game, name).max(0.0);
        let jitter = (1.0 + (2.0 * f64::from(sample) - 1.0) * range).max(0.0);
        (base / sandbox_default("fSandboxDurationBase")) * (activity / sandbox_default(name)) * jitter
    }

    /// How strongly energy leans the choice towards this kind: the live
    /// `fSandboxEnergyMult` and the kind's `fSandboxEnergyMult*`, each against its default,
    /// so the default settings keep the previous lean and a setting of the other sign turns
    /// it round [hypothesis: docs/spec-notes/sandbox-game-settings.md].
    fn energy_scale(self, game: &Game) -> f64 {
        let name = match self {
            Self::Furniture => "fSandboxEnergyMultFurniture",
            Self::IdleMarker => "fSandboxEnergyMultIdleMarker",
            Self::Wandering => "fSandboxEnergyMultWandering",
        };
        (live_setting(game, "fSandboxEnergyMult") / sandbox_default("fSandboxEnergyMult")) * (live_setting(game, name) / sandbox_default(name))
    }

    /// The weight factor of this kind for an actor of energy `e` (0 to 1): 1 at middle
    /// energy, moved by `(e - 0.5)` times [`Self::energy_scale`] against the default
    /// multiplier's sign (low energy sits; high energy idles and wanders), never below 0.
    /// At the defaults: furniture `1.5 - e`, idle markers and wandering `0.5 + e`, the
    /// lean before #5552.
    fn energy_lean(self, game: &Game, e: f32) -> f32 {
        let sign = match self {
            Self::Furniture => -1.0,
            Self::IdleMarker | Self::Wandering => 1.0,
        };
        (1.0 + sign * (f64::from(e) - 0.5) * self.energy_scale(game)).max(0.0) as f32
    }
}

fn hdist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Distance in three dimensions: the nearest bed or seat of a sandbox that spans floors is
/// the one on the actor's floor before one about as far across a floor up [design, #7367].
fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    hdist(a, b).hypot(a[2] - b[2])
}

impl Sandbox {
    /// The sandbox of `actor` under `def`, starting at `at` (where the actor arrived).
    pub fn start(game: &Game, actor: FormId, package: FormId, def: &PackageDef, goal: &Goal, at: Place) -> Sandbox {
        let (centre, radius) = match goal {
            Goal::Near { place, radius, .. } => (*place, if *radius > 0.0 { *radius } else { DEFAULT_RADIUS }),
            Goal::Inside { .. } => (at, f32::INFINITY),
            _ => (at, def.location.map(|l| l.radius as f32).filter(|r| *r > 0.0).unwrap_or(DEFAULT_RADIUS)),
        };
        // The actor's Energy as GetAV reads it (templates, spawned actors, SetAV/ModAV;
        // `Game::energy_level`, #7378); 50 when nothing gives one.
        let energy = game.energy_level(actor).map_or(0.5, |e| (e as f32 / 100.0).clamp(0.0, 1.0));
        let mut s = Sandbox {
            allowed: Allowed::of(def),
            centre,
            radius,
            rng: Rng((actor.0 as u64) << 32 | package.0 as u64),
            weights: [1.0; 3],
            last_object: None,
            other_since: None,
            failed_objects: BTreeMap::new(),
            day: i32::MIN,
            sleep: (0.0, 0.0),
            meals: [(0.0, 0.0); 3],
            energy,
            doing: Doing::Standing,
            until: Until::Time(f64::NEG_INFINITY),
            pending: None,
            got_up: false,
            interrupted: false,
            chosen_at: 0.0,
            points: false,
            seatless_meals: 0,
        };
        s.roll(game);
        s
    }

    /// Roll the day's sleep and meal times (when the package starts, then once a day).
    fn roll(&mut self, game: &Game) {
        let Ok(c) = game.world.calendar() else { return };
        let day = c.days_passed.floor() as i32;
        if day == self.day {
            return;
        }
        self.day = day;
        // The start may be after midnight (19:00 to 01:00): the maximum wraps.
        let (lo, mut hi) = (setting(game, "fSandboxSleepStartMin", 19.0), setting(game, "fSandboxSleepStartMax", 1.0));
        if hi < lo {
            hi += 24.0;
        }
        self.sleep = (self.rng.range(lo, hi).rem_euclid(24.0), self.rng.range(setting(game, "fSandboxSleepDurationMin", 6.0), setting(game, "fSandboxSleepDurationMax", 10.0)));
        let meal = [("fSandboxBreakfastMin", 6.0, "fSandboxBreakfastMax", 9.0), ("fSandboxLunchMin", 11.0, "fSandboxLunchMax", 14.0), ("fSandboxDinnerMin", 17.0, "fSandboxDinnerMax", 20.0)];
        for (i, (a, da, b, db)) in meal.into_iter().enumerate() {
            let start = self.rng.range(setting(game, a, da), setting(game, b, db));
            let hours = self.rng.range(setting(game, "fSandboxMealDurationMin", 0.5), setting(game, "fSandboxMealDurationMax", 2.0));
            self.meals[i] = (start, hours);
        }
    }

    /// The day as a save keeps it ([`crate::progress`]).
    pub fn schedule(&self) -> Schedule {
        Schedule { rng: self.rng.0, day: self.day, sleep: self.sleep, meals: self.meals, energy: self.energy }
    }

    /// Put back the day a save kept: the same times today, and the same rolls on the
    /// days after ([`crate::progress`]).
    pub fn set_schedule(&mut self, s: &Schedule) {
        self.rng = Rng(s.rng);
        self.day = s.day;
        self.sleep = s.sleep;
        self.meals = s.meals;
        self.energy = s.energy;
    }

    /// The day's sleep window (start hour, hours) and meals, for reports and tests.
    pub fn times(&self) -> ((f32, f32), [(f32, f32); 3]) {
        (self.sleep, self.meals)
    }

    /// How many choices this sandbox made inside a meal window with no free seat, so
    /// without a meal (#2011; reports and smoke tests).
    pub fn seatless_meal_choices(&self) -> u32 {
        self.seatless_meals
    }

    /// The energy the sandbox chooses by, 0 to 1: the actor's Energy as GetAV reads it
    /// (`Game::energy_level`, #7378: AI data, templates, spawns, SetAV/ModAV; 50 when
    /// nothing gives one) plus the live `fAIEnergyLevelBase`, taken in the same 0–100
    /// units [hypothesis: its default is 0, so with it unchanged this is that Energy, as
    /// before #5552].
    fn energy(&self, game: &Game) -> f32 {
        (self.energy + (live_setting(game, "fAIEnergyLevelBase") / 100.0) as f32).clamp(0.0, 1.0)
    }

    /// Whether the behaviour in hand is over.
    pub fn due(&self, game: &Game) -> bool {
        self.until.due(game)
    }

    /// Give up the current choice when another behaviour takes control [design].
    /// The next package update chooses afresh, retaining the day, random sequence and
    /// object-selection history. This is neither an arrival nor a failed route.
    /// Returns true only on the first interruption, so the caller can relinquish the
    /// sandbox's movement without clearing the interrupting behaviour's later walks.
    pub(crate) fn interrupt(&mut self) -> bool {
        if self.interrupted {
            return false;
        }
        self.interrupted = true;
        self.pending = None;
        self.got_up = false;
        self.doing = Doing::Standing;
        self.until = Until::Time(f64::NEG_INFINITY);
        true
    }

    /// Hours left of a window that started at `start` and lasts `hours`, at `hour`.
    fn left(start: f32, hours: f32, hour: f32) -> Option<f32> {
        let since = (hour - start).rem_euclid(24.0);
        (since < hours).then_some(hours - since)
    }

    /// The objects of the area: references of the cells round the centre within the
    /// radius (the centre's own cell in an interior, and for an area that is the whole
    /// cell; outdoors the exterior cells the circle reaches, so a sandbox across a cell
    /// border sees both sides, and references created at run time there too:
    /// `errand::cells_around`), at about the actor's height unless the area is the whole
    /// cell (every floor of it, #7367), present, not waiting out a failed way to them, not
    /// held by as many others as can have it ([`Held`]: an idle marker or a chair another
    /// actor, the player too, has or is on; a bench with no seat left; #5544), and not
    /// flagged Ignored By Sandbox (XIBS: Nipton's captives' restraint markers, #7351;
    /// `fnv_sim::refs::PlacedRef::ignored_by_sandbox`). None while the actor is in another
    /// space than the area's: the area's coordinates mean nothing there (#5543).
    fn objects(&self, game: &Game, held: &Held, eligibility: &Eligibility, at: Place) -> Vec<(FormId, [f32; 3], f32)> {
        if at.space != self.centre.space {
            return Vec::new();
        }
        let refs = game.world.placed;
        let cells: Vec<FormId> = if self.radius.is_infinite() {
            // The whole cell: the centre's own, as before #5543.
            let Some(cell) = goal::cell_of_place(refs, &self.centre) else { return Vec::new() };
            refs.by_cell.get(&cell).into_iter().flatten().copied().collect()
        } else {
            crate::errand::cells_around(game, self.centre, self.radius)
        };
        cells
            .into_iter()
            .filter(|r| self.failed_objects.get(r).is_none_or(|f| game.time >= f.retry_at) && held.open(game, eligibility, *r))
            .filter_map(|r| {
                let p = refs.get(r)?;
                if p.ignored_by_sandbox {
                    return None;
                }
                let near = self.radius.is_infinite() || hdist(p.pos, self.centre.pos) <= self.radius;
                (near && goal::on_reachable_floor(self.radius, p.pos[2] - at.pos[2]) && game.present(r)).then_some((r, p.pos, p.rot[2]))
            })
            .collect()
    }

    /// A spot of the navmesh to wander to: a triangle of the actor's walkable area
    /// within the radius, picked at random.
    fn wander_spot(&mut self, nav: &NavGraph, at: Place) -> Option<Place> {
        // In another space the centre's coordinates name no spot there (#5543).
        if at.space != self.centre.space {
            return None;
        }
        let here = nav.locate(at.space, at.pos, 256.0).or_else(|| nav.nearest(at.space, at.pos, 256.0).map(|n| n.0))?;
        let area = nav.area[here as usize];
        if area == NONE {
            return None;
        }
        // The whole cell is at most this far away [our choice for "in cell"].
        let reach = if self.radius.is_infinite() { 2048.0 } else { self.radius };
        let centre = self.centre.pos;
        let step = self.min_step();
        // Near the actor's floor, unless the area is the whole cell: the spots are of the
        // actor's own walkable area, so a spot a floor up or down has a way there
        // [design, #7367].
        let in_cell = self.radius.is_infinite();
        let level = |pos: [f32; 3]| in_cell || (pos[2] - at.pos[2]).abs() < 400.0;
        // A guard's small area holds few triangle centres (outdoors one or two within 128
        // units of a Goodsprings settler's editor location [observed: `fnvtool nav near`]):
        // a random point of the actor's walkable area within the radius, else a centre as
        // below [design, #2027].
        if self.points {
            for _ in 0..POINT_TRIES {
                let (turn, out) = (self.rng.next() * std::f32::consts::TAU, reach * self.rng.next().sqrt());
                let (x, y) = (centre[0] + out * turn.cos(), centre[1] + out * turn.sin());
                let Some(t) = nav.locate(at.space, [x, y, centre[2]], 256.0) else { continue };
                let pos = [x, y, nav.height_on(t, x, y)];
                if nav.area[t as usize] == area && level(pos) && hdist(pos, at.pos) > step {
                    return Some(Place { space: at.space, pos });
                }
            }
        }
        let spots: Vec<u32> = nav
            .triangles_near(at.space, centre[0], centre[1], reach)
            .into_iter()
            .filter(|t| nav.area[*t as usize] == area && nav.usable(*t))
            .filter(|t| {
                let c = nav.centre(*t);
                hdist(c, centre) <= reach && level(c) && hdist(c, at.pos) > step
            })
            .collect();
        if spots.is_empty() {
            return None;
        }
        let pick = spots[((self.rng.next() * spots.len() as f32) as usize).min(spots.len() - 1)];
        Some(Place { space: at.space, pos: nav.centre(pick) })
    }

    fn rescan_delay(&mut self, game: &Game) -> f64 {
        let bound = |name, default| match game.world.setting_value(name) {
            Some(Setting::Int(value)) => (*value).max(1),
            _ => default,
        };
        let a = bound("iMinSandboxRescanSeconds", 3);
        let b = bound("iMaxSandboxRescanSeconds", 6);
        if a == b {
            return f64::from(a);
        }
        let (lo, hi) = (f64::from(a.min(b)), f64::from(a.max(b)));
        lo + (f64::from(self.rng.next()) * (hi - lo + 1.0)).floor()
    }

    /// Choose what to do next, standing at `at`.
    /// `held`: what others hold ([`crate::Ai::held`]).
    pub fn next(&mut self, game: &Game, nav: &NavGraph, held: &Held, actor: FormId, at: Place, eligibility: &mut Eligibility) -> Choice {
        self.choose(game, nav, held, actor, at, eligibility, false).expect("an ordinary sandbox can always stand")
    }

    /// During Wait, only the calendar advances. Keep an unexpired sleep or meal
    /// and choose only scheduled activities against the new hour.
    pub(crate) fn during_wait(&mut self, game: &Game, nav: &NavGraph, held: &Held, actor: FormId, at: Place, eligibility: &mut Eligibility) -> Option<Choice> {
        if (!self.allowed.sleeping && !self.allowed.eating)
            || (matches!(self.until, Until::Day(_)) && !self.due(game))
        {
            return None;
        }
        let choice = self.choose(game, nav, held, actor, at, eligibility, true)?;
        self.interrupted = false;
        Some(choice)
    }

    #[allow(clippy::too_many_arguments)]
    fn choose(&mut self, game: &Game, nav: &NavGraph, held: &Held, actor: FormId, at: Place, eligibility: &mut Eligibility, scheduled_only: bool) -> Option<Choice> {
        if !scheduled_only {
            self.interrupted = false;
            self.chosen_at = game.time;
        }
        self.roll(game);
        let cal = game.world.calendar().ok();
        let (hour, days) = cal.map_or((12.0, 0.0), |c| (c.hour, c.days_passed));
        let data = game.data;
        let refs = game.world.placed;
        let objects = self.objects(game, held, eligibility, at);
        // Of the seats and beds only: the idle markers are in the same list.
        let excluded = eligibility.excluded_casual(game, actor, objects.iter().map(|o| o.0));
        let flags = |r: FormId| refs.get(r).filter(|_| !excluded.contains(&r)).and_then(|p| data.furniture.get(&p.base)).copied();
        let nearest = |want: u32, open: &dyn Fn(FormId) -> bool| {
            objects
                .iter()
                .filter(|o| flags(o.0).is_some_and(|f| f & want != 0) && open(o.0))
                .min_by(|a, b| dist(a.1, at.pos).total_cmp(&dist(b.1, at.pos)))
                .copied()
        };
        let place = |pos: [f32; 3]| Some(Place { space: at.space, pos });
        // Night: to bed, if there is one the actor may sleep in: unowned, its own or its
        // faction's (`furniture::may_sleep_in`, #5582).
        if self.allowed.sleeping {
            let bed = nearest(furniture::SLEEP, &|r| crate::furniture::may_sleep_in(game, actor, r));
            if let (Some(left), Some(bed)) = (Self::left(self.sleep.0, self.sleep.1, hour), bed) {
                return Some(Choice { doing: Doing::Sleeping(bed.0), target: place(bed.1), heading: None, until: Until::Day(days + left / 24.0) });
            }
        }
        // Mealtimes: on a seat, and only when one is free. With none (no seat in the area,
        // each one kept for another actor, waiting out a failed way, or furniture off) the
        // meal is not chosen and the day's other choices go on [design, #2011: the original
        // reported no EAT procedure under Sandbox packages that allow eating, ~240
        // actor-hours, observed: docs/spec-notes/npc-behaviour-compare.md §6a; until
        // 2026-11-11 a seatless meal held the actor standing to the window's end].
        if self.allowed.eating {
            if let Some(left) = self.meals.iter().find_map(|&(start, hours)| Self::left(start, hours, hour)) {
                if let Some(seat) = nearest(furniture::SIT, &|_| true).filter(|_| self.allowed.furniture) {
                    return Some(Choice { doing: Doing::Eating(Some(seat.0)), target: place(seat.1), heading: None, until: Until::Day(days + left / 24.0) });
                }
                if !scheduled_only {
                    self.seatless_meals += 1;
                }
            }
        }
        if scheduled_only {
            return matches!(self.until, Until::Day(_)).then_some(Choice {
                doing: Doing::Standing, target: None, heading: None, until: Until::Time(game.time),
            });
        }
        // [design, #1505, #2715] Candidates per kind, without
        // the object just used, unless it is the only one open and the actor has done
        // something else for a while since (#1505), with the idle-only exception below.
        let fresh = |o: &&(FormId, [f32; 3], f32)| Some(o.0) != self.last_object;
        let seats: Vec<&(FormId, [f32; 3], f32)> = objects.iter().filter(|o| flags(o.0).is_some_and(|f| f & furniture::SIT != 0)).collect();
        // Not a marker whose idles are all another skeleton's (`marker_fits`): a person
        // left at a robot's marker played the protectron's clips (#1660).
        let skeleton = std::cell::OnceCell::new();
        let fits = |base: FormId| marker_fits(game, skeleton.get_or_init(|| fnv_game::live_reads::skeleton_model(game, actor)), base);
        let markers: Vec<&(FormId, [f32; 3], f32)> =
            objects.iter().filter(|o| refs.get(o.0).is_some_and(|p| data.idle_markers.contains_key(&p.base) && fits(p.base))).collect();
        let another = (self.allowed.furniture && seats.iter().any(fresh)) || (self.allowed.idle_markers && markers.iter().any(fresh));
        // [design, #2715] With only idle markers allowed and only the last marker
        // open, keep using it instead of inserting Standing. The action-type rule
        // allows repetition "unless it has no other options" [documented: GECK wiki,
        // Sandbox Package, Action Selection]. The object exemption is provisional
        // [hypothesis: the original scene is unmeasured; observer check 208].
        let sole_idle_marker = self.allowed.only_idle_markers() && markers.len() == 1 && Some(markers[0].0) == self.last_object;
        let again = !another && (sole_idle_marker || self.other_since.is_some_and(|t| game.time - t >= SOLE_OBJECT_AGAIN_AFTER));
        let seats: Vec<_> = seats.into_iter().filter(|o| again || fresh(o)).collect();
        let markers: Vec<_> = markers.into_iter().filter(|o| again || fresh(o)).collect();
        let spot = if self.allowed.wandering { self.wander_spot(nav, at) } else { None };
        // Energy: the less of it, the more sitting; the more, the more walking about
        // [documented: GECK wiki, Sandbox Package], by the live sandbox energy settings.
        let e = self.energy(game);
        let lean = [ActivityTuning::Furniture, ActivityTuning::IdleMarker, ActivityTuning::Wandering].map(|k| k.energy_lean(game, e));
        let open = [self.allowed.furniture && !seats.is_empty(), self.allowed.idle_markers && !markers.is_empty(), spot.is_some()];
        let mut w = [0.0f32; 3];
        for k in 0..3 {
            if open[k] {
                w[k] = self.weights[k] * lean[k];
            }
        }
        // A kind just chosen has weight zero; it is still taken when nothing else is open.
        if w.iter().sum::<f32>() <= 0.0 {
            for k in 0..3 {
                if open[k] {
                    w[k] = 1.0;
                }
            }
        }
        let total: f32 = w.iter().sum();
        if total <= 0.0 {
            let seconds = if self.points { 10.0 } else { self.rescan_delay(game) };
            return Some(Choice { doing: Doing::Standing, target: None, heading: None, until: Until::Time(game.time + seconds) });
        }
        let mut roll = self.rng.next() * total;
        let kind = (0..3).find(|k| {
            roll -= w[*k];
            roll < 0.0
        });
        let kind = kind.unwrap_or_else(|| (0..3).rfind(|k| w[*k] > 0.0).unwrap_or(WANDER));
        for (k, wk) in self.weights.iter_mut().enumerate() {
            *wk = if k == kind { 0.0 } else { (*wk + 0.5).min(1.0) };
        }
        // Within a kind, nearer objects are likelier.
        let sample = self.rng.next();
        let chance = self.rng.next();
        let wander_sample = self.rng.next();
        let pick = |list: &[&(FormId, [f32; 3], f32)]| -> (FormId, [f32; 3], f32) {
            let score = |o: &&(FormId, [f32; 3], f32)| 1.0 / (1.0 + hdist(o.1, at.pos) / 256.0);
            let mut roll = chance * list.iter().map(score).sum::<f32>();
            **list
                .iter()
                .find(|o| {
                    roll -= score(o);
                    roll < 0.0
                })
                .unwrap_or(&list[list.len() - 1])
        };
        Some(match kind {
            FURNITURE => {
                let o = pick(&seats);
                let seconds = (45.0 + 120.0 * f64::from(1.0 - e)) * ActivityTuning::Furniture.duration_scale(game, sample);
                Choice { doing: Doing::Sitting(o.0), target: place(o.1), heading: None, until: Until::Time(game.time + seconds) }
            }
            IDLE_MARKER => {
                let o = pick(&markers);
                // The marker's idle timer times its idles, when it has them.
                let listed = refs.get(o.0).and_then(|p| data.idle_markers.get(&p.base)).map(|c| c.timer as f64 * c.idles.len().max(1) as f64).filter(|s| *s > 0.0);
                let seconds = listed.unwrap_or(30.0).clamp(15.0, 90.0) * ActivityTuning::IdleMarker.duration_scale(game, sample);
                Choice { doing: Doing::AtIdleMarker(o.0), target: place(o.1), heading: Some(o.2), until: Until::Time(game.time + seconds) }
            }
            _ => {
                let seconds = if self.points {
                    // Guard packages keep their separate, fixed patrol cadence.
                    4.0 + 8.0 * f64::from(wander_sample)
                } else {
                    8.0 * ActivityTuning::Wandering.duration_scale(game, wander_sample)
                };
                Choice { doing: Doing::Wandering, target: spot, heading: None, until: Until::Time(game.time + seconds) }
            }
        })
    }

    /// Whether it is on its way to a spot of the area it chose only to wander to: any other
    /// spot would do as well, unlike the place of an object.
    pub fn walks_to_wander(&self) -> bool {
        self.pending.as_ref().is_some_and(|c| c.doing == Doing::Wandering && c.target.is_some())
    }

    /// What the actor does, as GetCurrentAIProcedure reads it (`fnv_game::ai::SandboxPhase`;
    /// the codes, docs/spec-notes/packages.md §4, procedure codes): up from furniture until the next
    /// thing begins; walking to a spot of the area as wandering, to something to use as
    /// such; else what it does.
    pub fn phase(&self) -> SandboxPhase {
        if self.got_up {
            return SandboxPhase::GotUp;
        }
        let doing = match &self.pending {
            Some(c) if !matches!(c.doing, Doing::Standing | Doing::Wandering) => return SandboxPhase::ToObject,
            Some(c) => c.doing,
            None => self.doing,
        };
        match doing {
            Doing::Standing => SandboxPhase::Standing,
            Doing::Wandering => SandboxPhase::Wandering,
            Doing::Sitting(_) => SandboxPhase::Sitting,
            Doing::AtIdleMarker(_) => SandboxPhase::AtIdleMarker,
            Doing::Sleeping(_) => SandboxPhase::Sleeping,
            Doing::Eating(_) => SandboxPhase::Eating,
        }
    }

    /// The behaviour of `choice` begins now (the actor is at its place).
    pub(crate) fn begin(&mut self, game: &Game, choice: &Choice) {
        self.pending = None;
        self.got_up = false;
        self.doing = choice.doing;
        self.last_object = choice.doing.object().or(self.last_object);
        // The time away from the last object counts from the first other behaviour begun.
        self.other_since = match choice.doing.object() {
            Some(_) => None,
            None => self.other_since.or(Some(game.time)),
        };
        if let Some(object) = choice.doing.object() {
            self.failed_objects.remove(&object);
        }
        // The time a timed behaviour lasts counts from getting there.
        self.until = match choice.until {
            Until::Time(t) if choice.target.is_some() => Until::Time(game.time + (t - self.chosen_at).max(1.0)),
            u => u,
        };
    }

    /// Nothing came of a choice (no way to its object): stand a little, then choose again;
    /// the object waits out its next delay before it can be chosen.
    pub(crate) fn failed(&mut self, game: &Game, choice: &Choice) {
        self.pending = None;
        self.got_up = false;
        if let Some(object) = choice.doing.object() {
            let stage = self.failed_objects.get(&object).map_or(0, |f| (f.stage + 1).min(RETRY_DELAYS.len() - 1));
            self.failed_objects.insert(object, FailedObject { retry_at: game.time + RETRY_DELAYS[stage], stage });
        }
        self.doing = Doing::Standing;
        self.until = Until::Time(game.time + 5.0);
    }

    /// The wandering of a Guard package whose location has a radius over 0: "If it has a
    /// radius greater than 0, the actor will wander within that radius" [documented: GECK
    /// wiki, Guard Package, Guard Location]. A sandbox that only wanders, round `centre`
    /// within `radius` (over 0): no seats, idle markers, meals or beds, whatever the
    /// record's type-specific bits (they are not Sandbox switches on a Guard,
    /// `PackageDef::sandbox_flag`). Its spots are random points of the navmesh within the
    /// radius; its pauses (4 to 12 seconds at a spot) and walk are a sandbox's wander
    /// [design, #2027: the original's cadence is not measured, observer check 115].
    pub fn guard(game: &Game, actor: FormId, package: FormId, def: &PackageDef, centre: Place, radius: f32) -> Sandbox {
        let mut s = Sandbox::start(game, actor, package, def, &Goal::Near { place: centre, radius, reference: None }, centre);
        s.allowed = Allowed { eating: false, sleeping: false, conversation: false, idle_markers: false, furniture: false, wandering: true };
        s.points = true;
        s
    }

    /// Where the area is: its centre and radius (infinite for an "in cell" location), for
    /// reports and test aids.
    pub fn area(&self) -> (Place, f32) {
        (self.centre, self.radius)
    }

    /// How far a wander spot must be from where the actor stands: 64 units [our choice];
    /// for a guard's area half its radius when that is less, so that a radius of 32 or 64
    /// still has spots to go to [design, #2027].
    fn min_step(&self) -> f32 {
        if self.points {
            (self.radius * 0.5).min(64.0)
        } else {
            64.0
        }
    }

    /// How near a chosen spot counts as reached without a walk: `None` for the AI's own
    /// arrival distance (`AiConfig::arrive`); for a guard's area half its smallest step,
    /// which a small radius makes shorter [design, #2027].
    pub(crate) fn reach(&self) -> Option<f32> {
        self.points.then(|| self.min_step() * 0.5)
    }

    /// Whether `at` is off the area: in another space (through a door, or chasing a
    /// target into another cell), or, for an area with a radius, outside its circle or
    /// more than [`OFF_AREA_HEIGHT`] above or below its centre. A sandboxer found so
    /// when it goes back to its package gives the sandbox up and walks back to the area
    /// before it sandboxes again (`Ai::back_to_package`) [design, #2027 for a guard's
    /// wander, #5543 for every sandbox].
    pub(crate) fn off_area(&self, at: Place) -> bool {
        if at.space != self.centre.space {
            return true;
        }
        self.radius.is_finite() && (hdist(at.pos, self.centre.pos) > self.radius || (at.pos[2] - self.centre.pos[2]).abs() > OFF_AREA_HEIGHT)
    }
}

#[cfg(test)]
#[path = "floors_tests.rs"]
mod floors_tests;

#[cfg(test)]
#[path = "bed_ownership_tests.rs"]
mod bed_ownership_tests;

#[cfg(test)]
mod game_settings_tests {
    use super::*;
    use fnv_esm::{LoadOrder, Schema};
    use fnv_game::{GameData, game::GameConfig};
    use fnv_nav::Space;
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, World};
    use std::path::Path;

    const ACTOR: FormId = FormId(0x801);
    const AT: Place = Place { space: Space::Interior(0x800), pos: [0.0; 3] };

    fn with_game(test: impl FnOnce(&mut Game, &mut Sandbox)) {
        with_records(FormStore::default(), test);
    }

    /// As [`with_game`], with `forms` as the load order's records (its GMSTs).
    fn with_records(forms: FormStore, test: impl FnOnce(&mut Game, &mut Sandbox)) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let functions = root.join("schemas/script/functions.json");
        let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
        let order = LoadOrder::new(&[]).unwrap();
        let refs = RefTable::default();
        let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(),
            &serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap(), &refs);
        let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig::default());
        let mut sandbox = Sandbox::start(&game, ACTOR, FormId(0x802), &PackageDef::default(), &Goal::Inside { space: AT.space, at: AT }, AT);
        test(&mut game, &mut sandbox);
    }

    /// The sandbox's energy is the actor's Energy as GetAV reads it (#7378): 50 when
    /// nothing gives one, SetAV's value when a script set it.
    #[test]
    fn the_sandbox_reads_the_actors_live_energy() {
        with_game(|game, sandbox| {
            assert_eq!(sandbox.schedule().energy, 0.5, "nothing gives one: 50");
            game.extra.entry(ACTOR).or_default().actor_values.insert(fnv_game::actor_values::ENERGY, 20.0);
            let again = Sandbox::start(game, ACTOR, FormId(0x802), &PackageDef::default(), &Goal::Inside { space: AT.space, at: AT }, AT);
            assert!((again.schedule().energy - 0.2).abs() < 1e-6, "SetAV Energy 20");
        });
    }

    #[test]
    fn live_duration_base_and_per_activity_multipliers_scale_the_previous_cadences() {
        use ActivityTuning::{Furniture, IdleMarker, Wandering};
        let kinds = [
            (Furniture, "fSandboxDurationMultFurniture", 3.0),
            (IdleMarker, "fSandboxDurationMultIdleMarker", 1.5),
            (Wandering, "fSandboxDurationMultWandering", 0.5),
        ];
        with_game(|game, _| {
            game.world.change_setting("fSandboxDurationBase", Setting::Float(50.0)).unwrap();
            for (kind, _, _) in kinds {
                assert_eq!(kind.duration_scale(game, 0.5), 5.0);
            }
            game.world.change_setting("fSandboxDurationBase", Setting::Float(10.0)).unwrap();
            for (i, (_, name, default)) in kinds.into_iter().enumerate() {
                game.world.change_setting(name, Setting::Float(default * 2.0)).unwrap();
                for (j, (kind, _, _)) in kinds.into_iter().enumerate() {
                    assert_eq!(kind.duration_scale(game, 0.5), if i == j { 2.0 } else { 1.0 });
                }
                game.world.change_setting(name, Setting::Float(default)).unwrap();
            }
            game.world.change_setting("fSandboxDurationRangeMult", Setting::Float(0.5)).unwrap();
            for (kind, _, _) in kinds {
                assert_eq!((kind.duration_scale(game, 0.0), kind.duration_scale(game, 0.75)), (0.5, 1.25));
            }
        });
    }

    /// Off the area (#5543): another space for any sandbox; for one with a radius, also
    /// outside the circle or the height band round its centre.
    #[test]
    fn off_the_area_in_another_space_or_outside_the_circle_or_band() {
        with_game(|game, sandbox| {
            let elsewhere = Place { space: Space::Interior(0x900), pos: [0.0; 3] };
            // "In cell": anywhere in the cell is on it.
            assert!(!sandbox.off_area(Place { pos: [5000.0, 5000.0, 2000.0], ..AT }));
            assert!(sandbox.off_area(elsewhere));
            let def = PackageDef::default();
            let near = Sandbox::start(game, ACTOR, FormId(0x802), &def, &Goal::Near { place: AT, radius: 300.0, reference: None }, AT);
            let at = |pos| Place { space: AT.space, pos };
            assert!(!near.off_area(at([200.0, 200.0, 0.0])));
            assert!(near.off_area(at([250.0, 250.0, 0.0])));
            assert!(!near.off_area(at([0.0, 0.0, OFF_AREA_HEIGHT])));
            assert!(near.off_area(at([0.0, 0.0, -OFF_AREA_HEIGHT - 1.0])));
            assert!(near.off_area(elsewhere));
        });
    }

    /// In another space than its area's a sandbox chooses no object and no spot there:
    /// the area's coordinates name nothing in that space (#5543).
    #[test]
    fn in_another_space_it_chooses_no_target() {
        with_game(|game, sandbox| {
            let elsewhere = Place { space: Space::Interior(0x900), pos: [0.0; 3] };
            for _ in 0..8 {
                let next = sandbox.next(game, &NavGraph::default(), &Held::default(), ACTOR, elsewhere, &mut Eligibility::default());
                assert_eq!((next.doing, next.target), (Doing::Standing, None));
            }
        });
    }

    fn leans(game: &Game, e: f32) -> [f32; 3] {
        [ActivityTuning::Furniture, ActivityTuning::IdleMarker, ActivityTuning::Wandering].map(|k| k.energy_lean(game, e))
    }

    #[test]
    fn default_energy_settings_keep_the_previous_lean() {
        with_game(|game, _| {
            for e in [0.0, 0.25, 0.5, 1.0] {
                assert_eq!(leans(game, e), [1.5 - e, 0.5 + e, 0.5 + e]);
            }
        });
    }

    #[test]
    fn live_energy_multipliers_scale_and_turn_the_lean() {
        with_game(|game, _| {
            // The overall multiplier doubles every kind's lean away from 1.
            game.world.change_setting("fSandboxEnergyMult", Setting::Float(0.10)).unwrap();
            assert_eq!(leans(game, 0.25), [1.5, 0.5, 0.5]);
            assert_eq!(leans(game, 1.0), [0.0, 2.0, 2.0]);
            game.world.change_setting("fSandboxEnergyMult", Setting::Float(0.0)).unwrap();
            assert_eq!(leans(game, 0.0), [1.0; 3]);
            game.world.change_setting("fSandboxEnergyMult", Setting::Float(0.05)).unwrap();
            // A kind's own multiplier moves that kind alone.
            game.world.change_setting("fSandboxEnergyMultWandering", Setting::Float(0.40)).unwrap();
            assert_eq!(leans(game, 0.75), [0.75, 1.25, 1.5]);
            game.world.change_setting("fSandboxEnergyMultWandering", Setting::Float(0.20)).unwrap();
            // The other sign turns it round: a tired actor no longer favours seats.
            game.world.change_setting("fSandboxEnergyMultFurniture", Setting::Float(0.10)).unwrap();
            assert_eq!(leans(game, 0.0), [0.5, 0.5, 0.5]);
            assert_eq!(leans(game, 1.0), [1.5, 1.5, 1.5]);
        });
    }

    #[test]
    fn live_energy_level_base_shifts_the_actors_energy() {
        with_game(|game, sandbox| {
            // No AIDT record for the actor: middle energy.
            assert_eq!(sandbox.energy(game), 0.5);
            game.world.change_setting("fAIEnergyLevelBase", Setting::Float(25.0)).unwrap();
            assert_eq!(sandbox.energy(game), 0.75);
            game.world.change_setting("fAIEnergyLevelBase", Setting::Float(-80.0)).unwrap();
            assert_eq!(sandbox.energy(game), 0.0);
            // The stored level (what a save keeps) is the actor's own, unchanged.
            assert_eq!(sandbox.schedule().energy, 0.5);
        });
    }

    #[test]
    fn the_load_orders_energy_setting_wins_over_the_default() {
        let mut forms = FormStore::default();
        forms.settings.insert("fsandboxenergymult".into(), Setting::Float(0.10));
        with_records(forms, |game, _| {
            assert_eq!(leans(game, 1.0), [0.0, 2.0, 2.0]);
            // A run-time change wins over the record.
            game.world.change_setting("fSandboxEnergyMult", Setting::Float(0.05)).unwrap();
            assert_eq!(leans(game, 1.0), [0.5, 1.5, 1.5]);
        });
    }

    #[test]
    fn nothing_open_rescans_within_live_integer_bounds() {
        with_game(|game, sandbox| {
            let delays = |sandbox: &mut Sandbox, game: &Game| {
                let next = sandbox.next(game, &NavGraph::default(), &Held::default(), ACTOR, AT, &mut Eligibility::default());
                assert_eq!(next.doing, Doing::Standing);
                let Until::Time(at) = next.until else { panic!("expected a timed rescan") };
                (at - game.time) as i32
            };
            for _ in 0..32 {
                assert!((3..=6).contains(&delays(sandbox, game)));
            }
            game.world.change_setting("iMinSandboxRescanSeconds", Setting::Int(12)).unwrap();
            game.world.change_setting("iMaxSandboxRescanSeconds", Setting::Int(12)).unwrap();
            assert_eq!(delays(sandbox, game), 12);
            game.world.change_setting("iMaxSandboxRescanSeconds", Setting::Int(9)).unwrap();
            for _ in 0..32 {
                assert!((9..=12).contains(&delays(sandbox, game)));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::clip_fits;

    #[test]
    fn a_person_does_not_play_the_protectrons_clips() {
        // The robot idle marker in front of the car at Vikki and Vance (#1660).
        let human = "Characters\\_Male\\skeleton.nif";
        assert!(!clip_fits(human, "Creatures\\Protectron\\IdleAnims\\MTSpecialIdle_Halt.kf"));
        assert!(!clip_fits("Creatures\\Protectron\\Skeleton.nif", "Characters\\_Male\\IdleAnims\\DLCAnims\\LeanTable.kf"));
    }

    #[test]
    fn a_clip_of_the_actors_own_folder_fits_whatever_the_case_and_prefix() {
        assert!(clip_fits("Characters\\_Male\\skeleton.nif", "characters\\_male\\idleanims\\talk_armscrossed.kf"));
        assert!(clip_fits("meshes\\Creatures\\Protectron\\Skeleton.nif", "Creatures/Protectron/IdleAnims/MTSpecialIdle_Activate.kf"));
    }

    #[test]
    fn what_is_not_known_stays_allowed() {
        // No skeleton read, or a path without two folders.
        assert!(clip_fits("", "Creatures\\Protectron\\IdleAnims\\MTSpecialIdle_Halt.kf"));
        assert!(clip_fits("Characters\\_Male\\skeleton.nif", "idle.kf"));
    }
}
