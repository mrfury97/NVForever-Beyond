//! Carrying out Escort, Find, Use Item At, Ambush and Flee Not Combat packages (the
//! goals [`Escort`], [`Find`], [`UseAt`], [`Ambush`], [`Flee`] of `crate::goal`). The
//! rules, their sources and confidence: docs/spec-notes/packages.md §3.1 and
//! docs/design/actor-behaviour.md §5.10; the walks are `crate::carry`'s.
//!
//! - **Escort**: it walks to the destination and stops whenever the one it leads is more
//!   than the escort distance away, facing it, until it is within the distance less
//!   [`ESCORT_SLACK`] again; the player gone on ahead, nearer the destination, is not
//!   waited for (#7047).
//! - **Find**: it goes to the search location, then looks in the area for what the
//!   package names, nearest first, goes to it and acts on it ([`Act`]), until it has
//!   found the package's count; with nothing (more) to find its goal is met and it looks
//!   again every [`LOOK_SECONDS`]. Without a way after an actor it goes after, it tries
//!   again within seconds ([`Ai::find_chases`], #7047). With Allow Buying a vendor of the area whose merchant
//!   container holds what it looks for counts too: it goes up to the vendor and buys one
//!   ([`Ai::offer`], [`buying_price`]).
//! - **Use Item At**: it chooses what to use (the package's reference, the nearest free
//!   object of the package's kind in the area, or an item it carries), goes there and
//!   uses it.
//! - **Ambush**: it goes to the wait location and lies in wait there, standing still (with
//!   Hide While Ambushing too: the original's actor did not sneak, packages.md §4); the
//!   first detected enemy inside the trigger location sets it off: it starts combat
//!   with it (`Game::spring_ambush`) and its goal is met.
//! - **Flee Not Combat**: while something threatens it (the package's target, else the
//!   nearest actor, within the flee distance, that is its enemy: one of the two would
//!   attack the other) it runs, to the
//!   package's location or straight away (already inside the location's area: away
//!   within it, #7049; "near current location": it is there already and stays, #8851);
//!   with nothing threatening it its goal is met and it stands. It never starts a fight.

use crate::carry::{Activity, Ai, AiEvent};
use crate::goal::{self, Ambush, Area, Escort, Find, Flee, Goal, UseAt, Wanted};
use fnv_game::game::{ActMode, Game};
use fnv_game::repair::CAPS;
use fnv_game::package::furniture;
use fnv_nav::{NavGraph, Place};
use fnv_sim::FormId;
use serde::Serialize;

/// How far an actor is with one of these packages.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "errand", rename_all = "snake_case")]
pub enum Errand {
    /// Escort: on its way, or standing for the one it leads to come up.
    Escort { waiting: bool },
    /// Find: `centre` is the middle of the search area; on the way to the search
    /// location (`looking` false), or to `at`; `found` so far; `given_up`: objects it
    /// found no way to; it looks again from `next_look` (`Game::time`).
    Find { centre: Option<Place>, looking: bool, at: Option<FormId>, found: u32, given_up: Vec<FormId>, next_look: f64 },
    /// Use Item At: what it uses (`None`: nothing found; it stays at the location).
    UseAt { thing: Option<FormId> },
    /// Ambush: lying in wait (arrived), or set off.
    Ambush { lying: bool, sprung: bool },
    /// Flee Not Combat: running from `from` (`None`: nothing threatens it now); it looks
    /// again from `next_look`.
    Flee { from: Option<FormId>, next_look: f64 },
}

/// What a Find package's actor does with an object it reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Picks up an item reference (`Game::activate`).
    Takes,
    /// Takes one of the items it looks for from a dead actor.
    Loots,
    /// Harvests flora (`Game::activate`).
    Harvests,
    /// Sits on (or lies on) furniture.
    Uses,
    /// Activates an activator (`Game::activate`): its OnActivate block runs.
    Activates,
    /// Attacks an actor (Allow Killing): combat takes over.
    Attacks,
    /// Buys one of the items it looks for from a vendor (Allow Buying).
    Buys,
    /// Goes up to it and stands: an actor, a container, anything else.
    Reaches,
    /// Goes up to the player and starts a conversation (a force greet, packages.md §10).
    Greets,
}

/// An escort that stopped for the one it leads goes on once it is this much nearer
/// than the escort distance, game units [our choice; as `crate::carry::FOLLOW_SLACK`].
pub const ESCORT_SLACK: f32 = 64.0;
/// A Find package with nothing found looks again this often, seconds [our choice].
pub const LOOK_SECONDS: f64 = 10.0;
/// A fleeing actor looks at its threat this often, seconds [our choice].
pub const FLEE_LOOK_SECONDS: f64 = 1.0;
/// A fleeing actor without a destination runs to this much beyond the flee distance,
/// game units [our choice].
const FLEE_MARGIN: f32 = 256.0;
/// A fleeing actor already inside its package's location area runs to a spot in it only
/// when that is at least this much farther from the threat than where it stands, game
/// units [our choice] (#7049).
const FLEE_AREA_GAIN: f32 = 128.0;
/// Of the objects found, this many nearest are tried before it gives up for this look
/// [our choice].
const TRIES: usize = 4;
/// Objects more than this far above or below the area's centre are not looked at, game
/// units [our choice: another floor].
const AREA_HEIGHT: f32 = 512.0;
/// Fewest exterior cells searched around the centre, each way: an area of radius
/// infinite or larger than this many cells is cut there [our choice].
const MAX_CELLS: i32 = 2;
/// The object types that are weapons: any (12), ranged (21), melee (22) [documented:
/// xEdit wbObjectTypeEnum, "Weapons: Any", "Weapons: Ranged", "Weapons: Melee"]. Ranged
/// and melee are told apart by the weapon's animation type as the combat AI does
/// (`fnv_game::style_weapon::reach_of`: hand to hand, one-hand and two-hand melee are
/// melee, the guns and launchers ranged) [design]; grenades, mines and thrown weapons are
/// only "Weapons: Any" [hypothesis] (#7376).
const WEAPON_ANY: u32 = 12;
const WEAPON_RANGED: u32 = 21;
const WEAPON_MELEE: u32 = 22;
/// fBarterBuyBase and fBarterBuyMult when the load order does not set them [documented:
/// GECK wiki "Barter System Formula"; FalloutNV.esm sets the same, barter-menu.md §4].
const BUY_BASE: f32 = 1.55;
const BUY_MULT: f32 = -0.45;

/// What `buyer` pays a vendor for one `item`, whole caps: the item's value (SetItemValue's,
/// else the record's) times `fBarterBuyBase + Barter × fBarterBuyMult / 100` at the
/// buyer's Barter skill, never under the value, rounded to the nearest cap, halves up
/// [documented: the player's buying price, GECK wiki "Barter System Formula",
/// barter-menu.md §4; hypothesis: an actor buying on its package pays as the player
/// would, at its own skill, and condition is not counted].
pub fn buying_price(game: &mut Game, buyer: FormId, item: FormId) -> u32 {
    let value = game.forms.item_values.get(&item).copied().or_else(|| game.world.forms.item(item).and_then(|i| i.value)).unwrap_or(0).max(0);
    let skill = fnv_game::functions::actor_value(game, buyer, fnv_game::actor_values::BARTER).unwrap_or(0.0) as f32;
    let base = game.world.setting_f32("fBarterBuyBase").unwrap_or(BUY_BASE);
    let mult = game.world.setting_f32("fBarterBuyMult").unwrap_or(BUY_MULT);
    let price = value as f32 * (base + skill * mult / 100.0).max(1.0);
    (price + 0.5).floor() as u32
}

/// Whether `item` (a base form carried by `holder`) is what `wanted` names.
fn item_wanted(game: &Game, holder: FormId, item: FormId, wanted: Wanted) -> bool {
    game.data.sig(item).is_some_and(|s| match wanted {
        Wanted::Base(b) => b == item || fnv_game::functions::list_members(game, b).contains(&item),
        Wanted::Type(c) => of_type(game, holder, item, &s, c),
        _ => false,
    })
}

fn hdist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Whether an item base form is one an actor can pick up [documented: inventory record
/// types, aid-items.md and items].
fn is_item(sig: &[u8; 4]) -> bool {
    matches!(sig, b"ALCH" | b"AMMO" | b"ARMO" | b"BOOK" | b"INGR" | b"KEYM" | b"MISC" | b"WEAP" | b"NOTE" | b"CHIP" | b"IMOD" | b"CCRD" | b"CMNY")
}

/// Whether `r` (a reference with base `base`, `sig` its base's record signature) is of
/// object type `code` (PTDT object type, `fnv_game::package::object_type_name`).
pub(crate) fn of_type(game: &Game, r: FormId, base: FormId, sig: &[u8; 4], code: u32) -> bool {
    let ref_sig = game.world.placed.get(r).map(|p| p.sig);
    let actor = matches!(ref_sig, Some(s) if &s == b"ACHR" || &s == b"ACRE") || matches!(sig, b"NPC_" | b"CREA");
    let food = || game.data.ingestibles.get(&base).is_some_and(|d| d.flags & 2 != 0 || d.equip_type == 12);
    match code {
        1 => sig == b"ACTI",
        2 | 4 | 19 | 20 => sig == b"ARMO",
        3 => sig == b"BOOK",
        5 => sig == b"CONT",
        6 => sig == b"DOOR",
        7 => sig == b"INGR",
        8 => sig == b"LIGH",
        9 => sig == b"MISC",
        10 => sig == b"FLOR",
        11 => sig == b"FURN",
        WEAPON_ANY => sig == b"WEAP",
        WEAPON_RANGED | WEAPON_MELEE => {
            use fnv_game::style_weapon::{reach_of, Reach};
            let reach = reach_of(game.data.weapon_anim_types.get(&base).copied());
            sig == b"WEAP" && reach == if code == WEAPON_MELEE { Reach::Melee } else { Reach::Ranged }
        }
        13 => sig == b"AMMO",
        14 => actor && (sig == b"NPC_" || ref_sig.is_some_and(|s| &s == b"ACHR")),
        15 => actor && (sig == b"CREA" || ref_sig.is_some_and(|s| &s == b"ACRE")),
        16 => sig == b"KEYM",
        17 => sig == b"ALCH",
        18 => sig == b"ALCH" && food(),
        28 => actor,
        _ => false,
    }
}

impl Ai {
    /// Where `actor` stands now.
    fn feet(&self, actor: FormId) -> Place {
        let w = &self.agents[&actor].walker;
        Place { space: w.space, pos: w.feet }
    }

    /// The actor a Find package's walk goes after, while it goes after one: a way there
    /// not found is tried again shortly, the package kept, rather than set aside for a
    /// game hour, as a Follow's is ([`Ai::follow_no_way`], up to its
    /// `FOLLOW_NO_WAY_GIVE_UP`) [design: the rule of #7047 on the sibling walk; an object
    /// that does not move keeps the set-aside].
    pub(crate) fn find_chases(&self, game: &Game, actor: FormId) -> Option<FormId> {
        match &self.agents[&actor].errand {
            Some(Errand::Find { looking: true, at: Some(object), .. }) if self.moves(game, *object) => Some(*object),
            _ => None,
        }
    }

    fn errand_mut(&mut self, actor: FormId) -> &mut Option<Errand> {
        &mut self.agents.get_mut(&actor).expect("listed").errand
    }

    /// Whether `r` is in the world, enabled and, for an actor, alive.
    fn alive(game: &Game, r: FormId) -> bool {
        game.present(r) && !game.extra.get(&r).is_some_and(|e| e.dead)
    }

    /// One of these packages is new (`crate::carry`'s `begin`): set off.
    pub(crate) fn errand_begin(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId, goal: &Goal) {
        let feet = self.feet(actor);
        match goal {
            Goal::Escort(e) => {
                *self.errand_mut(actor) = Some(Errand::Escort { waiting: false });
                if self.escort_too_far(game, actor, e) {
                    self.escort_wait(game, actor, package, e);
                } else {
                    self.escort_on(game, nav, actor, package, e);
                }
            }
            Goal::Find(f) => {
                *self.errand_mut(actor) = Some(Errand::Find { centre: f.area.centre, looking: false, at: None, found: 0, given_up: Vec::new(), next_look: 0.0 });
                match self.way_to(feet, &f.search) {
                    Some(to) => self.plan(game, nav, actor, package, to, None),
                    None => self.find_look(game, nav, actor, package, f),
                }
            }
            Goal::UseAt(u) => self.use_begin(game, nav, actor, package, u),
            Goal::Ambush(a) => {
                *self.errand_mut(actor) = Some(Errand::Ambush { lying: false, sprung: false });
                match self.way_to(feet, &a.wait) {
                    Some(to) => self.plan(game, nav, actor, package, to, None),
                    None => self.lie_in_wait(game, actor, package, a),
                }
            }
            Goal::Flee(_) => {
                *self.errand_mut(actor) = Some(Errand::Flee { from: None, next_look: 0.0 });
                self.agents.get_mut(&actor).expect("listed").activity = Activity::There;
            }
            _ => {}
        }
    }

    /// The walk of one of these packages ended (`crate::carry`'s `arrived`).
    pub(crate) fn errand_arrived(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId) {
        let a = self.agents.get_mut(&actor).expect("listed");
        a.activity = Activity::There;
        let (seconds, travelled) = (game.time - a.trip_started, a.walker.travelled - a.trip_from);
        let (goal, errand) = (a.goal.clone(), a.errand.clone());
        match (goal, errand) {
            (Some(Goal::Escort(e)), Some(Errand::Escort { waiting: false })) => {
                // At the destination: done, and it stands with the one it led.
                self.log(game, actor, AiEvent::Arrived { package, seconds, travelled, patrol_point: None });
                if self.way_to(self.feet(actor), &e.to).is_none() {
                    game.package_goal_met(actor);
                }
            }
            (Some(Goal::Find(f)), Some(Errand::Find { at: Some(object), .. })) => self.find_reached(game, nav, actor, package, &f, object),
            (Some(Goal::Find(f)), Some(Errand::Find { at: None, .. })) => {
                self.log(game, actor, AiEvent::Arrived { package, seconds, travelled, patrol_point: None });
                self.find_look(game, nav, actor, package, &f);
            }
            (Some(Goal::UseAt(_)), Some(Errand::UseAt { thing })) => {
                self.log(game, actor, AiEvent::Arrived { package, seconds, travelled, patrol_point: None });
                self.use_it(game, actor, package, thing);
            }
            (Some(Goal::Ambush(am)), Some(Errand::Ambush { sprung: false, .. })) => {
                self.log(game, actor, AiEvent::Arrived { package, seconds, travelled, patrol_point: None });
                self.lie_in_wait(game, actor, package, &am);
            }
            // Back at its wait location after the fight (`Ai::back_to_package`): it stands.
            (Some(Goal::Ambush(_)), Some(Errand::Ambush { sprung: true, .. })) => {
                self.log(game, actor, AiEvent::Arrived { package, seconds, travelled, patrol_point: None });
            }
            (Some(Goal::Flee(fl)), Some(Errand::Flee { from, .. })) => {
                // Arrived with the threat still within the flee distance: not safe yet, it
                // looks again at once and runs on (or stays, at its location) rather than
                // meeting its goal, which would end a script or Once Per Day package with
                // the threat at hand (#7049) [design].
                if self.threat(game, actor, &fl).is_some() {
                    self.flee_look(game, nav, actor, package, &fl, from);
                    return;
                }
                self.log(game, actor, AiEvent::FleeSafe { package, from, seconds });
                *self.errand_mut(actor) = Some(Errand::Flee { from: None, next_look: game.time + FLEE_LOOK_SECONDS });
                game.package_goal_met(actor);
            }
            _ => {}
        }
    }

    /// One update of one of these packages (`crate::carry`'s `step_actor`).
    pub(crate) fn errand_step(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, dt: f32) {
        let a = &self.agents[&actor];
        let (Some(package), Some(goal), Some(errand)) = (a.package, a.goal.clone(), a.errand.clone()) else { return };
        let travelling = a.activity == Activity::Travelling;
        match (goal, errand) {
            (Goal::Escort(e), Errand::Escort { waiting }) => {
                let far = self.escort_too_far(game, actor, &e);
                if waiting {
                    if let Some(t) = goal::place_of_ref(game, e.target).filter(|t| t.space == self.feet(actor).space) {
                        self.face(game, actor, t, dt);
                    }
                    let near = goal::place_of_ref(game, e.target).is_some_and(|t| {
                        let f = self.feet(actor);
                        t.space == f.space && hdist(t.pos, f.pos) <= (e.distance - ESCORT_SLACK).max(self.cfg.arrive)
                    });
                    // The player it waited for has gone past it towards the destination
                    // (#7047): it goes on too.
                    if near || !Self::alive(game, e.target) || self.escort_led_ahead(game, actor, &e) {
                        self.escort_on(game, nav, actor, package, &e);
                    }
                } else if travelling && far {
                    self.escort_wait(game, actor, package, &e);
                }
            }
            (Goal::Find(f), Errand::Find { looking: true, at, next_look, .. }) => match at {
                // The one it goes after moves: it goes after it, and is there once within
                // the package's distance.
                Some(object) if game.world.placed.get(object).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE")) || object == FormId::PLAYER_REF => {
                    let Some(t) = goal::place_of_ref(game, object).filter(|_| Self::alive(game, object)) else {
                        self.find_look(game, nav, actor, package, &f);
                        return;
                    };
                    if self.agents[&actor].follow_no_way.is_some_and(|r| r.package != package || r.target != object) {
                        self.agents.get_mut(&actor).expect("listed").follow_no_way = None;
                    }
                    let feet = self.feet(actor);
                    if t.space == feet.space && hdist(t.pos, feet.pos) <= f.distance.max(self.cfg.arrive * 3.0) {
                        let a = self.agents.get_mut(&actor).expect("listed");
                        (a.walker.follower, a.activity, a.follow_no_way) = (None, Activity::There, None);
                        self.find_reached(game, nav, actor, package, &f, object);
                    } else if !travelling && !self.no_way_pending(game, actor, package, object) {
                        // Without a way after it, it waits and tries again shortly
                        // (`Ai::find_chases`, #7047); a way found again starts the waits
                        // over.
                        self.plan(game, nav, actor, package, t, None);
                        let a = self.agents.get_mut(&actor).expect("listed");
                        if a.activity == Activity::Travelling {
                            a.follow_no_way = None;
                        }
                    }
                }
                // Gone before it got there (someone else took it): it looks again.
                Some(object) if !game.present(object) => self.find_look(game, nav, actor, package, &f),
                None if !travelling && game.time >= next_look => self.find_look(game, nav, actor, package, &f),
                _ => {}
            },
            (Goal::Ambush(am), Errand::Ambush { lying: true, sprung: false }) => self.ambush_watch(game, actor, package, &am),
            (Goal::Flee(fl), Errand::Flee { from, next_look }) if game.time >= next_look => self.flee_look(game, nav, actor, package, &fl, from),
            _ => {}
        }
    }

    // ---- Escort ------------------------------------------------------------------

    /// Whether the one an escort leads is too far behind: farther than the escort
    /// distance, or in another space. One that is gone or dead is not waited for, nor
    /// the player gone on ahead ([`Ai::escort_led_ahead`], #7047).
    fn escort_too_far(&self, game: &Game, actor: FormId, e: &Escort) -> bool {
        if !Self::alive(game, e.target) {
            return false;
        }
        let feet = self.feet(actor);
        goal::place_of_ref(game, e.target).is_none_or(|t| t.space != feet.space || hdist(t.pos, feet.pos) > e.distance) && !self.escort_led_ahead(game, actor, e)
    }

    /// Whether the one an escort leads is the player and has gone on ahead: already at
    /// the destination (inside its cell, for an interior), or in the escort's space and
    /// nearer the destination than the escort is. The escort then goes on towards the
    /// destination rather than standing to wait [design: LootJunkieAzza/NVForever#7047,
    /// not checked against a source]. A player behind it is waited for as before
    /// (packages.md §3.1, §4).
    fn escort_led_ahead(&self, game: &Game, actor: FormId, e: &Escort) -> bool {
        if e.target != FormId::PLAYER_REF {
            return false;
        }
        let Some(t) = goal::place_of_ref(game, e.target) else { return false };
        let feet = self.feet(actor);
        match e.to.as_ref() {
            Goal::Near { place, .. } => self.way_to(t, &e.to).is_none() || (t.space == feet.space && place.space == feet.space && hdist(t.pos, place.pos) < hdist(feet.pos, place.pos)),
            Goal::Inside { .. } => self.way_to(t, &e.to).is_none(),
            // No destination: it stays with the one it leads [our choice, `goal::escort`].
            _ => false,
        }
    }

    fn escort_wait(&mut self, game: &mut Game, actor: FormId, package: FormId, e: &Escort) {
        let feet = self.feet(actor);
        let away = goal::place_of_ref(game, e.target).filter(|t| t.space == feet.space).map(|t| hdist(t.pos, feet.pos));
        let a = self.agents.get_mut(&actor).expect("listed");
        (a.walker.follower, a.activity) = (None, Activity::There);
        a.errand = Some(Errand::Escort { waiting: true });
        self.log(game, actor, AiEvent::EscortWaits { package, target: e.target, away });
    }

    fn escort_on(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId, e: &Escort) {
        let was_waiting = matches!(self.agents[&actor].errand, Some(Errand::Escort { waiting: true }));
        *self.errand_mut(actor) = Some(Errand::Escort { waiting: false });
        if was_waiting {
            self.log(game, actor, AiEvent::EscortOn { package, target: e.target });
        }
        match self.way_to(self.feet(actor), &e.to) {
            Some(to) => self.plan(game, nav, actor, package, to, None),
            None => {
                self.agents.get_mut(&actor).expect("listed").activity = Activity::There;
                game.package_goal_met(actor);
            }
        }
    }

    // ---- Find --------------------------------------------------------------------

    /// The objects of the area that `wanted` names, with how far each is from `from`,
    /// nearest first. An item owned by another is left alone without Allow Stealing; a
    /// dead actor counts when it carries it; with Allow Killing a living one counts when it
    /// carries it, or for a creature finder whenever it is not kin, ally or friend; with
    /// Allow Buying a living vendor counts when it has one to sell that the actor can pay
    /// for ([`Ai::offer`]).
    #[allow(clippy::too_many_arguments)]
    fn objects(&self, game: &mut Game, actor: FormId, wanted: Wanted, area: &Area, centre: Place, kill: bool, steal: bool, buy: bool, from: Place) -> Vec<(f32, FormId)> {
        let refs = game.world.placed;
        let data = game.data;
        let mut found: Vec<(f32, FormId)> = Vec::new();
        let finder_creature = fnv_game::functions::base_of(game, actor).and_then(|b| data.sig(b)).as_ref() == Some(b"CREA");
        let consider = |game: &mut Game, r: FormId, out: &mut Vec<(f32, FormId)>| {
            if r == actor || !game.present(r) {
                return;
            }
            let Some(p) = goal::place_of_ref(game, r).filter(|p| area.is_anywhere() || p.space == centre.space) else { return };
            if !area.is_anywhere() && (hdist(p.pos, centre.pos) > area.radius || (p.pos[2] - centre.pos[2]).abs() > AREA_HEIGHT) {
                return;
            }
            let base = fnv_game::functions::base_of(game, r).unwrap_or(FormId(0));
            let sig = data.sig(base).unwrap_or(*b"    ");
            let is_actor = refs.get(r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
            let dead = game.extra.get(&r).is_some_and(|e| e.dead);
            // No AI Acquire (#962): an object, container or body so flagged is not
            // searched for, unless the package names that one reference. A living actor
            // stays a target for Allow Killing / Buying: the flag speaks of picking up.
            // [hypothesis for the exceptions]
            if (!is_actor || dead) && !matches!(wanted, Wanted::Reference(_)) && refs.get(r).is_some_and(|p| p.no_ai_acquire()) {
                return;
            }
            let matches = |b: FormId, s: &[u8; 4], game: &Game| match wanted {
                Wanted::Reference(x) => r == x,
                Wanted::Base(x) => b == x || fnv_game::functions::list_members(game, x).contains(&b),
                Wanted::Type(code) => of_type(game, r, b, s, code),
                Wanted::Nothing => false,
            };
            let faction = match wanted {
                Wanted::Base(x) => is_actor && data.sig(x).as_ref() == Some(b"FACT") && fnv_game::functions::faction_rank(game, r, x) >= 0,
                _ => false,
            };
            if matches(base, &sig, game) || faction {
                // An actor it looks for: alive, unless it looks for one reference.
                if is_actor && dead && !matches!(wanted, Wanted::Reference(_)) {
                    return;
                }
                if !is_actor && !steal && is_item(&sig) {
                    let owner = game.world.peek(r).and_then(|s| s.extra.owner).or_else(|| refs.get(r).and_then(|p| p.owner));
                    let mine = owner.is_none_or(|o| Some(o) == refs.get(actor).map(|p| p.base) || fnv_game::functions::faction_rank(game, actor, o) >= 0);
                    if !mine {
                        return;
                    }
                }
                out.push((goal::dist(p.pos, from.pos), r));
                return;
            }
            // A vendor with one of what it looks for in stock, alive: it buys one (Allow
            // Buying) [hypothesis: the flag's name is all that is documented].
            if is_actor && !dead && buy && !matches!(wanted, Wanted::Reference(_)) && Self::offer(game, actor, r, wanted).is_some() {
                out.push((goal::dist(p.pos, from.pos), r));
                return;
            }
            // An actor carrying what it looks for, dead: it takes it. With Allow Killing,
            // a creature attacks any living actor of the area that is not its kin, ally or
            // friend, whatever that actor carries; a person only one carrying it
            // [hypothesis for people: the shipped NPC packages with the flag look for
            // containers, collars or weapons]. For creatures [observed: gecko 0x0016518B on
            // VCrGeckoFindFood (Find, object type Food, Allow Killing), Unaggressive by its
            // own AI data, started fights with two bloatflies, a radroach and a protectron
            // (no food in its inventory or death item) and left the other gecko alone; a
            // Very Aggressive gecko on its Patrol attacked bloatflies too; AI observer
            // campaigns `gecko_find` 2026-10-19, owner-decision-captures.md §6].
            if is_actor && !matches!(wanted, Wanted::Reference(_)) && (dead || kill) {
                let target = if dead || !finder_creature {
                    carried(game, r).iter().any(|i| data.sig(*i).is_some_and(|s| matches(*i, &s, game)))
                } else {
                    let relation = fnv_game::functions::faction_relation(game, actor, r);
                    !game.kin(actor, r) && relation != 2 && relation != 3
                };
                if target {
                    out.push((goal::dist(p.pos, from.pos), r));
                }
            }
        };
        if let Wanted::Reference(r) = wanted {
            consider(game, r, &mut found);
        } else if wanted != Wanted::Nothing {
            for r in cells_around(game, centre, area.radius) {
                consider(game, r, &mut found);
            }
            // The player is found only by a package that names them (`Wanted::Reference`,
            // Cachino's, #2473), not by one looking for NPCs or "Actors: Any" (object types
            // 14 / 28) or any other kind (#7076) [hypothesis: whether the masters' four NPC
            // and one Actors: Any Find packages mean the player too is open, packages.md
            // §3.1]. The area's references hold no player (no plugin places one,
            // `World::initial`): this line only says so.
            found.retain(|(_, r)| *r != FormId::PLAYER_REF);
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found.dedup_by_key(|x| x.1);
        found
    }

    /// A Find package's actor looks in its area and sets off to the nearest object it
    /// looks for; with none its goal is met and it looks again later.
    fn find_look(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId, f: &Find) {
        let feet = self.feet(actor);
        let Some(Errand::Find { centre, found, given_up, .. }) = self.agents[&actor].errand.clone() else { return };
        let centre = centre.unwrap_or(feet);
        if found >= f.count {
            return;
        }
        // Furniture another actor sits on or is on its way to is not free (as for Use Item
        // At): in Fallout 3's G.O.A.T. (CG03, TTW) every student's Find looks for "any
        // furniture" near the classroom marker, and without this two of them went to
        // the same desk and stood beside it. A seat the player (or any actor the engine
        // seats) is on is not free either; a bench is while it has a seat (#5544).
        let held = self.held(game, actor);
        let objects: Vec<(f32, FormId)> = self.objects(game, actor, f.wanted, &f.area, centre, f.kill, f.steal, f.buy || self.cfg.find_buying, feet)
            .into_iter()
            .filter(|(_, r)| !given_up.contains(r))
            .filter(|(_, r)| held.open(game, &self.furniture, *r))
            .collect::<Vec<_>>()
            .into_iter()
            // Furniture it has no clips for is not what it looks for: passed over before
            // a way is planned, it counts for nothing (`crate::furniture`).
            .filter(|(_, r)| self.furniture.fits_assigned(game, actor, *r))
            .collect();
        let mut given_up = given_up;
        for (_, object) in objects.into_iter().take(TRIES) {
            let Some(to) = goal::place_of_ref(game, object) else { continue };
            let params = self.path_params(game, actor);
            let running = game.package_def(&package).is_some_and(|d| d.has(fnv_game::package::flags::ALWAYS_RUN));
            let speed = self.pace(game, actor, running);
            let own = Ai::walk_pace_of(game, actor, running, speed);
            let a = self.agents.get_mut(&actor).expect("listed");
            (a.walker.speed, a.walk_pace) = (speed, own);
            let near = to.space == feet.space && hdist(to.pos, feet.pos) <= self.cfg.arrive.max(f.distance);
            let way = if near { Ok(0.0) } else { a.walker.go_to(nav, to, &params).map(|p| p.length) };
            let length = match way {
                Ok(length) => length,
                Err(e) => {
                    given_up.push(object);
                    let (why, _) = crate::carry::why_unreachable(game, nav, feet, to, &params, &e, &[]);
                    self.log(game, actor, AiEvent::FindNoWay { package, object, why });
                    continue;
                }
            };
            a.errand = Some(Errand::Find { centre: Some(centre), looking: true, at: Some(object), found, given_up, next_look: 0.0 });
            a.follow_no_way = None;
            if near {
                a.walker.follower = None;
                a.activity = Activity::There;
            } else {
                a.activity = Activity::Travelling;
                a.trip_started = game.time;
                a.trip_from = a.walker.travelled;
            }
            if game.data.furniture.contains_key(&fnv_game::functions::base_of(game, object).unwrap_or(FormId(0))) {
                // Kept for it from now, so the next actor looks for another.
                self.reserve(actor, object);
            }
            self.log(game, actor, AiEvent::FindGoes { package, object, length });
            if near {
                self.find_reached(game, nav, actor, package, f, object);
            }
            return;
        }
        // Nothing (more) to find: it stays, and its goal is met [our choice: else a Must
        // Complete Find with nothing in reach would hold its actor for ever].
        let first = matches!(self.agents[&actor].errand, Some(Errand::Find { looking: false, .. }) | Some(Errand::Find { at: Some(_), .. }));
        let a = self.agents.get_mut(&actor).expect("listed");
        a.activity = Activity::There;
        a.follow_no_way = None;
        a.errand = Some(Errand::Find { centre: Some(centre), looking: true, at: None, found, given_up, next_look: game.time + LOOK_SECONDS });
        if first {
            self.log(game, actor, AiEvent::NothingFound { package, found });
            game.package_goal_met(actor);
        }
    }

    /// At the object it went to: act on it ([`Act`]), and look for the next.
    fn find_reached(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId, f: &Find, object: FormId) {
        let refs = game.world.placed;
        let base = fnv_game::functions::base_of(game, object).unwrap_or(FormId(0));
        let sig = game.data.sig(base).unwrap_or(*b"    ");
        let is_actor = object == FormId::PLAYER_REF || refs.get(object).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
        let dead = game.extra.get(&object).is_some_and(|e| e.dead);
        let buy = (f.buy || self.cfg.find_buying) && is_actor && !dead && !matches!(f.wanted, Wanted::Reference(_));
        let offer = if buy { Self::offer(game, actor, object, f.wanted) } else { None };
        let act = if is_actor && dead && !matches!(f.wanted, Wanted::Reference(_)) {
            // Take one of what it looks for from the body.
            let data = game.data;
            let wanted = f.wanted;
            let item = carried(game, object).into_iter().find(|i| {
                data.sig(*i).is_some_and(|s| match wanted {
                    Wanted::Base(b) => b == *i || fnv_game::functions::list_members(game, b).contains(i),
                    Wanted::Type(c) => of_type(game, object, *i, &s, c),
                    _ => false,
                })
            });
            if let Some(item) = item {
                let _ = game.world.transfer(object, actor, item, 1);
                game.extra.entry(actor).or_default().used_item = Some(item);
            }
            Act::Loots
        } else if let Some((stock, item, price)) = offer {
            // It pays the vendor's merchant container, where the vendor's caps are, and
            // the item comes out of it [hypothesis: as the player's trade, barter-menu.md
            // §4].
            let paid = price == 0 || game.world.transfer(actor, stock, CAPS, price as i32).is_ok_and(|n| n == price as i32);
            if paid && game.world.transfer(stock, actor, item, 1).is_ok_and(|n| n == 1) {
                game.extra.entry(actor).or_default().used_item = Some(item);
                self.log(game, actor, AiEvent::Bought { package, vendor: object, item, price });
            }
            Act::Buys
        } else if object == FormId::PLAYER_REF && !dead && !f.kill && game.combat_target_of(actor).is_none() {
            // It reaches the player: it talks to them, as a Dialogue package's force greet
            // does [hypothesis, issue #2473: Cachino's Find for the player ends only on
            // GetTalkedToPC; packages.md §10]. Held, and tried again every update, while
            // something solid is between them or a menu or loading screen is up.
            let away = goal::place_of_ref(game, object).map_or(0.0, |t| hdist(t.pos, self.feet(actor).pos));
            if game.in_menu() || game.loading {
                return;
            }
            // [design] A conversation can invalidate Find while the greeting waits.
            // Finish the errand so Must Complete and script packages can yield normally.
            if !game.package_conditions_pass(actor, package) {
                self.unseen_greets.remove(&actor);
                let a = self.agents.get_mut(&actor).expect("listed");
                (a.errand, a.walker.follower, a.activity) = (None, None, Activity::There);
                game.finish_invalidated_package(actor, package);
                return;
            }
            if !game.greet_sight(actor, object) {
                if self.unseen_greets.insert(actor) {
                    self.log(game, actor, AiEvent::TalkUnseen { package, target: object, away });
                }
                return;
            }
            self.unseen_greets.remove(&actor);
            // A co-op host's story NPC waits for every player to be near, as a Dialogue
            // package's greet does (`crate::carry`, `Game::story_gate_npc`).
            if object == FormId::PLAYER_REF && game.story_gate_npc(actor) {
                return;
            }
            match game.force_greet(actor, None) {
                Ok(line) => {
                    let greeting = crate::carry::greets(game, actor);
                    self.log(game, actor, AiEvent::Talk { package, target: object, line, away, say_to: false, greeting });
                }
                Err(why) => self.log(game, actor, AiEvent::NoTalk { package, why }),
            }
            Act::Greets
        } else if is_actor && !dead && f.kill {
            game.start_combat(actor, object);
            Act::Attacks
        } else if is_actor {
            Act::Reaches
        } else if is_item(&sig) {
            let _ = game.activate(actor, object, ActMode::Default);
            game.extra.entry(actor).or_default().used_item = Some(base);
            Act::Takes
        } else if &sig == b"FLOR" {
            let _ = game.activate(actor, object, ActMode::Default);
            game.extra.entry(actor).or_default().used_item = Some(base);
            Act::Harvests
        } else if &sig == b"FURN" {
            self.set_using(game, actor, Some(object));
            Act::Uses
        } else if &sig == b"ACTI" {
            // An activator is activated [documented: GECK wiki Category:Packages, "Find:
            // Idles play when 'activating' the target of the find"; hypothesis: with the
            // default activation, as an item is picked up] (#7376).
            let _ = game.activate(actor, object, ActMode::Default);
            game.extra.entry(actor).or_default().used_item = Some(base);
            Act::Activates
        } else {
            Act::Reaches
        };
        self.log(game, actor, AiEvent::Found { package, object, act });
        let Some(Errand::Find { centre, found, mut given_up, .. }) = self.agents[&actor].errand.clone() else { return };
        // A body, a container or an attacked actor is not looked at again this time; a
        // vendor is, while it has more to sell.
        if act != Act::Buys {
            given_up.push(object);
        }
        let found = if act == Act::Attacks { found } else { found + 1 };
        let a = self.agents.get_mut(&actor).expect("listed");
        a.errand = Some(Errand::Find { centre, looking: true, at: None, found, given_up, next_look: game.time + LOOK_SECONDS });
        a.activity = Activity::There;
        if found >= f.count {
            game.package_goal_met(actor);
        } else if act != Act::Attacks && act != Act::Uses {
            self.find_look(game, nav, actor, package, f);
        }
    }

    /// What `buyer` would buy from `vendor`: the vendor's merchant container, the cheapest
    /// item in it that `wanted` names and the buyer can pay for, and its price
    /// ([`buying_price`]). `None` when the vendor has no merchant container (an actor
    /// without one is not a vendor), nothing that is wanted, or nothing affordable
    /// [hypothesis: the merchant container is the vendor's stock as in the barter menu;
    /// the cheapest is our choice]. Only what the vendor sells: an item whose category is
    /// among its services (`fnv_game::services`, as in the barter menu;
    /// docs/spec-notes/vendor-services.md §4) [hypothesis: actors buy as the player does].
    pub fn offer(game: &mut Game, buyer: FormId, vendor: FormId, wanted: Wanted) -> Option<(FormId, FormId, u32)> {
        if !Self::alive(game, vendor) {
            return None;
        }
        let stock = game.merchant_container(vendor)?;
        let caps = game.world.item_count(buyer, CAPS).unwrap_or(0).max(0) as u32;
        let items: Vec<FormId> = carried(game, stock).into_iter().filter(|i| *i != CAPS && game.sells(vendor, *i) && item_wanted(game, stock, *i, wanted)).collect();
        let mut best: Option<(u32, FormId)> = None;
        for item in items {
            let base = buying_price(game, buyer, item);
            let price = game.barter_quote(vendor, item, true, f64::from(base)).round() as u32;
            if price <= caps && best.is_none_or(|(p, i)| (price, item) < (p, i)) {
                best = Some((price, item));
            }
        }
        best.map(|(price, item)| (stock, item, price))
    }

    // ---- Use Item At ---------------------------------------------------------------

    /// Choose what to use and set off to it.
    fn use_begin(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId, u: &UseAt) {
        let feet = self.feet(actor);
        let centre = u.area.centre.unwrap_or(feet);
        // An item it carries: used where it is.
        if let Wanted::Base(b) = u.wanted {
            if game.data.ingestibles.contains_key(&b) {
                *self.errand_mut(actor) = Some(Errand::UseAt { thing: None });
                let has = game.world.item_count(actor, b).unwrap_or(0) > 0;
                if has && game.world.remove_item(actor, b, 1).is_ok() {
                    game.ingest(actor, b);
                    game.extra.entry(actor).or_default().used_item = Some(b);
                }
                self.agents.get_mut(&actor).expect("listed").activity = Activity::There;
                self.log(game, actor, AiEvent::UsesItem { package, item: b, had: has });
                game.package_goal_met(actor);
                return;
            }
        }
        let held = self.held(game, actor);
        let sit = |game: &Game, r: FormId| fnv_game::functions::base_of(game, r).and_then(|b| game.data.furniture.get(&b)).is_some_and(|f| f & furniture::SIT != 0);
        let thing = match u.wanted {
            // Furniture it has no clips for is nothing to use: it goes to the package's
            // place and its goal is met, as when a search finds nothing (`crate::furniture`).
            Wanted::Reference(r) => Some(r).filter(|r| self.furniture.fits_assigned(game, actor, *r)),
            Wanted::Nothing => None,
            w => {
                let area = Area { centre: Some(centre), radius: u.area.radius };
                // Nearest to the package's location, not to the actor: The King, coming up
                // from his throne, took a floor mattress a floor below the suite chair his
                // package names (#6936) [hypothesis: the original's pick is not observed].
                // An "in cell" location (no radius) has no point to measure from: nearest
                // to the actor there.
                let from = if u.area.radius.is_finite() { centre } else { feet };
                let found = self.objects(game, actor, w, &area, centre, false, true, false, from);
                let open: Vec<FormId> = found.into_iter().map(|x| x.1).filter(|r| held.open(game, &self.furniture, *r)).filter(|r| !u.sit_down || sit(game, *r)).collect();
                open.into_iter().find(|r| self.furniture.fits_assigned(game, actor, *r))
            }
        };
        *self.errand_mut(actor) = Some(Errand::UseAt { thing });
        if let Some(f) = thing.filter(|r| game.data.furniture.contains_key(&fnv_game::functions::base_of(game, *r).unwrap_or(FormId(0)))) {
            // Kept for it from now [as `crate::sandbox`'s furniture].
            self.reserve(actor, f);
        }
        let to = match thing {
            Some(t) => goal::place_of_ref(game, t),
            None => self.way_to(feet, &u.at),
        };
        match to {
            Some(to) if !(to.space == feet.space && hdist(to.pos, feet.pos) <= self.cfg.arrive) => self.plan(game, nav, actor, package, to, None),
            _ => {
                self.agents.get_mut(&actor).expect("listed").activity = Activity::There;
                self.use_it(game, actor, package, thing);
            }
        }
    }

    /// At what it uses: furniture it sits (or lies) on, anything else it stands at,
    /// facing the way the object faces. Its goal is met.
    fn use_it(&mut self, game: &mut Game, actor: FormId, package: FormId, thing: Option<FormId>) {
        if let Some(t) = thing {
            let base = fnv_game::functions::base_of(game, t);
            if base.is_some_and(|b| game.data.furniture.contains_key(&b)) {
                self.set_using(game, actor, Some(t));
            } else {
                let h = game.world.peek(t).map(|s| s.rot[2]).or_else(|| game.world.placed.get(t).map(|p| p.rot[2]));
                self.agents.get_mut(&actor).expect("listed").face_to = h;
            }
            if let Some(b) = base {
                game.extra.entry(actor).or_default().used_item = Some(b);
            }
        }
        self.log(game, actor, AiEvent::UsesAt { package, thing });
        game.package_goal_met(actor);
    }

    // ---- Ambush ------------------------------------------------------------------

    fn lie_in_wait(&mut self, game: &mut Game, actor: FormId, package: FormId, a: &Ambush) {
        let ag = self.agents.get_mut(&actor).expect("listed");
        ag.activity = Activity::There;
        ag.errand = Some(Errand::Ambush { lying: true, sprung: false });
        self.log(game, actor, AiEvent::AmbushWaits { package, hidden: a.hide });
    }

    /// Lying in wait: the first detected enemy inside the trigger location sets it off.
    fn ambush_watch(&mut self, game: &mut Game, actor: FormId, package: FormId, a: &Ambush) {
        let feet = self.feet(actor);
        let base = |game: &Game, r: FormId| fnv_game::functions::base_of(game, r);
        let mut candidates: Vec<FormId> = match a.target {
            Wanted::Reference(r) => vec![r],
            _ => std::iter::once(FormId::PLAYER_REF).chain(self.agents.keys().copied()).filter(|r| *r != actor).collect(),
        };
        candidates.retain(|r| Self::alive(game, *r));
        let anchor = match a.trigger {
            goal::Trigger::NearReference { reference, .. } => Some(reference),
            goal::Trigger::NearActor { .. } => Some(actor),
            _ => None,
        };
        let mut enemy = None;
        for c in candidates {
            let Some(at) = goal::place_of_ref(game, c) else { continue };
            if at.space != feet.space || !a.trigger.holds_actor(game, feet, c, at) {
                continue;
            }
            let counts = match a.target {
                Wanted::Reference(_) => true,
                Wanted::Base(b) => base(game, c) == Some(b) || fnv_game::functions::faction_rank(game, c, b) >= 0,
                _ => game.would_attack(actor, c),
            };
            if counts && game.spring_ambush(actor, c, anchor, |game, cell, pos| {
                let measured = Place { space: goal::space_of_cell(game.world.placed, cell), pos };
                measured.space == feet.space && a.trigger.holds_actor(game, feet, c, measured)
            }) {
                enemy = Some((c, hdist(at.pos, feet.pos)));
                break;
            }
        }
        let Some((enemy, away)) = enemy else { return };
        self.agents.get_mut(&actor).expect("listed").errand = Some(Errand::Ambush { lying: false, sprung: true });
        self.log(game, actor, AiEvent::AmbushSprung { package, enemy, away });
        game.package_goal_met(actor);
    }

    // ---- Flee Not Combat -------------------------------------------------------------

    /// What threatens a fleeing actor now: the package's target within the flee
    /// distance, whoever it is, else the nearest enemy within it (one of the two would
    /// attack the other). A named target is fled from even when neither would attack the
    /// other [observed: issue #7392's capture, 2026-12-11: VMS49StaceyREF on
    /// VMS49ChaseePackage ran across Freeside from VMS49MaxREF, GetFactionRelation 0 both
    /// ways and IsInCombat 0; a Goodsprings settler given VTerrifyingPresencePackage (flee
    /// the player, 768) read FLEE 10 / 16 with the player no enemy, standing at its "near
    /// current location" destination, packages.md §4]. With no target named only an
    /// enemy counts [observed: EasyPeteRef stood in DONE with the player about,
    /// packages.md §4; hypothesis: that an enemy makes it run].
    fn threat(&self, game: &mut Game, actor: FormId, f: &Flee) -> Option<(FormId, Place)> {
        let feet = self.feet(actor);
        let near = |game: &Game, r: FormId| goal::place_of_ref(game, r).filter(|p| p.space == feet.space && hdist(p.pos, feet.pos) <= f.distance && Self::alive(game, r));
        let enemy = |game: &mut Game, r: FormId| game.would_attack(r, actor) || game.would_attack(actor, r);
        if let Some(t) = f.from {
            return near(game, t).map(|p| (t, p));
        }
        let mut best: Option<(f32, FormId, Place)> = None;
        for c in std::iter::once(FormId::PLAYER_REF).chain(self.agents.keys().copied()).filter(|r| *r != actor) {
            let Some(p) = near(game, c) else { continue };
            let d = hdist(p.pos, feet.pos);
            if best.as_ref().is_none_or(|b| d < b.0) && enemy(game, c) {
                best = Some((d, c, p));
            }
        }
        best.map(|b| (b.1, b.2))
    }

    fn flee_look(&mut self, game: &mut Game, nav: &NavGraph, actor: FormId, package: FormId, f: &Flee, was: Option<FormId>) {
        let threat = self.threat(game, actor, f);
        let travelling = self.agents[&actor].activity == Activity::Travelling;
        let next_look = game.time + FLEE_LOOK_SECONDS;
        let Some((from, at)) = threat else {
            // Nothing to flee: it stands, and the package has done what it is for
            // [observed: EasyPeteRef, whose Flee Not Combat package was current with no
            // threat about, stood in procedure DONE, packages.md §4].
            if !travelling {
                let first = was.is_some() || !game.extra.get(&actor).is_some_and(|e| e.package_goal_met);
                self.agents.get_mut(&actor).expect("listed").errand = Some(Errand::Flee { from: None, next_look });
                if first {
                    self.log(game, actor, AiEvent::FleeSafe { package, from: was, seconds: 0.0 });
                    game.package_goal_met(actor);
                }
            }
            return;
        };
        self.agents.get_mut(&actor).expect("listed").errand = Some(Errand::Flee { from: Some(from), next_look });
        if travelling && was == Some(from) {
            return;
        }
        let feet = self.feet(actor);
        // To the package's location, else straight away from the threat.
        let mut tries: Vec<Place> = Vec::new();
        // Already inside the package's location area: it keeps away from the threat
        // within that area (#7049) [documented: GECK wiki Flee not Combat Package, "The
        // actor will continue to try to maintain the distance from the flee target";
        // Radius, "The area around the target location that I can flee to"].
        let mut area = None;
        if let Some(to) = f.to.as_deref() {
            match (self.way_to(feet, to), to) {
                (Some(p), _) => tries.push(p),
                (None, Goal::Near { place, radius, .. }) if *radius > self.cfg.arrive => area = Some((*place, *radius)),
                // In its package's interior cell: the area is the cell's walkable space,
                // the same rule without a radius (#7049) [design].
                (None, Goal::Inside { at, .. }) => area = Some((*at, f32::INFINITY)),
                // There already, at a marker (no area to run about in) or "near current
                // location" (`Goal::Here`: there wherever it stands [observed: the
                // Goodsprings settler, `goal::flee`]): it stays (its goal met), facing
                // the threat.
                (None, _) => {
                    self.flee_stays(game, actor, package, from, at);
                    return;
                }
            }
        }
        if f.to.is_none() || area.is_some() {
            let (dx, dy) = (feet.pos[0] - at.pos[0], feet.pos[1] - at.pos[1]);
            let base = if dx.hypot(dy) > 1.0 { dy.atan2(dx) } else { 0.0 };
            let reach = f.distance + FLEE_MARGIN;
            // Inside the area a spot counts only when it gains [`FLEE_AREA_GAIN`]: at the
            // far side from the threat it stands instead of shuffling.
            let gain = if area.is_some() { FLEE_AREA_GAIN } else { 0.0 };
            for turn in [0.0f32, 30.0, -30.0, 60.0, -60.0, 90.0, -90.0] {
                let h = base + turn.to_radians();
                let mut p = [at.pos[0] + reach * h.cos(), at.pos[1] + reach * h.sin(), feet.pos[2]];
                // Pulled in to the area, a little inside its edge.
                if let Some((c, r)) = area {
                    let (ox, oy) = (p[0] - c.pos[0], p[1] - c.pos[1]);
                    let (d, keep) = (ox.hypot(oy), r - self.cfg.arrive);
                    if d > keep {
                        p = [c.pos[0] + ox * keep / d, c.pos[1] + oy * keep / d, feet.pos[2]];
                    }
                }
                if let Some((_, p)) = nav.nearest(feet.space, p, 512.0) {
                    // The navmesh's nearest point is in the actor's own space: all a cell
                    // asks for.
                    let inside = area.is_none_or(|(c, r)| r.is_infinite() || self.within(Place { space: feet.space, pos: p }, c, r));
                    if inside && hdist(p, at.pos) > hdist(feet.pos, at.pos) + gain {
                        tries.push(Place { space: feet.space, pos: p });
                    }
                }
            }
            // Nowhere in the area farther from the threat: it stays, as there already.
            if tries.is_empty() && area.is_some() {
                self.flee_stays(game, actor, package, from, at);
                return;
            }
        }
        let params = self.path_params(game, actor);
        let speed = self.pace(game, actor, true);
        let a = self.agents.get_mut(&actor).expect("listed");
        (a.walker.speed, a.walk_pace) = (speed, None);
        for to in tries {
            let Ok(length) = a.walker.go_to(nav, to, &params).map(|p| p.length) else { continue };
            a.activity = Activity::Travelling;
            a.trip_started = game.time;
            a.trip_from = a.walker.travelled;
            self.log(game, actor, AiEvent::FleeRuns { package, from, to: to.pos, length });
            return;
        }
        // Nowhere to run: it stands facing the threat.
        a.activity = Activity::There;
        a.walker.follower = None;
        self.face(game, actor, at, FLEE_LOOK_SECONDS as f32);
    }

    /// At the package's location with nowhere better in it to go: it stays (its goal
    /// met), facing the threat `from` at `at`.
    fn flee_stays(&mut self, game: &mut Game, actor: FormId, package: FormId, from: FormId, at: Place) {
        self.agents.get_mut(&actor).expect("listed").activity = Activity::There;
        self.face(game, actor, at, FLEE_LOOK_SECONDS as f32);
        if !game.extra.get(&actor).is_some_and(|e| e.package_goal_met) {
            self.log(game, actor, AiEvent::FleeSafe { package, from: Some(from), seconds: 0.0 });
            game.package_goal_met(actor);
        }
    }
}

/// The items `r` carries (its inventory set up first).
fn carried(game: &mut Game, r: FormId) -> Vec<FormId> {
    game.world.get(r).ok().and_then(|s| s.inventory.as_ref()).map(|inv| inv.iter().filter(|(_, n)| *n > 0).map(|(i, _)| i).collect()).unwrap_or_default()
}

/// The references (placed and created at run time) of the cells an area around `centre`
/// covers: the cell itself in an interior, the exterior cells within `radius` (at most
/// [`MAX_CELLS`] each way) outdoors.
pub(crate) fn cells_around(game: &Game, centre: Place, radius: f32) -> Vec<FormId> {
    let refs = game.world.placed;
    let mut cells = Vec::new();
    match centre.space {
        fnv_nav::Space::Interior(c) => cells.push(FormId(c)),
        fnv_nav::Space::World(w) => {
            let (cx, cy) = fnv_world::cell_of(centre.pos[0], centre.pos[1]);
            let k = ((radius / 4096.0).ceil() as i32).clamp(1, MAX_CELLS);
            if let Some(grid) = refs.world_grid.get(&FormId(w)) {
                for dx in -k..=k {
                    for dy in -k..=k {
                        cells.extend(grid.get(&(cx + dx, cy + dy)).copied());
                    }
                }
            }
        }
    }
    let mut out: Vec<FormId> = cells.iter().flat_map(|c| refs.by_cell.get(c).into_iter().flatten().copied()).collect();
    out.extend(game.world.created().filter(|(_, s)| s.cell.is_some_and(|c| cells.contains(&c)) && !s.deleted()).map(|(id, _)| id));
    out
}
