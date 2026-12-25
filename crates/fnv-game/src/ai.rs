//! AI package choice (Layer 6): which package of its list an actor runs, and when it
//! chooses again. Facts and their sources: docs/spec-notes/packages.md §3 (documented)
//! and §4 (observed in the game); the design: docs/design/actor-behaviour.md.
//!
//! - An actor's packages are tried top to bottom; the first valid one runs
//!   ([`Game::select_package`], [`Game::check_package`]).
//! - A script choosing again (`EvaluatePackage`) is [`Game::evaluate_package`]; the
//!   game's own periodic choice is [`Game::update_package`], which lets a Must Complete
//!   package finish first ([`Game::package_goal_met`]).
//! - With [`crate::game::GameConfig::package_interval`] set, [`Game::tick`] makes the
//!   periodic choice for the actors around the player and runs the packages' begin,
//!   end and change scripts. What a package then does (travel, sandbox, …) is the next
//!   layer's work.

use crate::functions;
use crate::game::Game;
use crate::package::{flags, Clock, Day, LocationKind, PackageCheck, PackageDef, TargetKind};
use crate::trace::EventKind;
use fnv_sim::FormId;
use std::collections::BTreeSet;

/// A script's write that moves GameHour by more than this many game hours on the clock
/// face ([`clock_face_hours`]) is a jump of the clock: the engine has every actor choose
/// its package now and puts the actors the player cannot see where their packages have
/// them, as at the end of a wait ([`crate::game::Game::take_hour_jump`]) [design, #2353:
/// the original's handling of a script's GameHour write is not described by any source
/// read, docs/spec-notes/packages.md §9; one hour is more than the periodic choice's
/// ~10 s lag stands for at any TimeScale in use, and less than a schedule's shortest
/// window].
pub const SCRIPT_HOUR_JUMP: f32 = 1.0;

/// `GetRandomPercent`'s index in a condition (schemas/script/functions.json).
const GET_RANDOM_PERCENT: u16 = 77;

/// How long, in seconds of [`Game::time`] (the clock GetSecondsPassed reads), a script
/// package whose goal was met stays the actor's current package (reading DONE) before a
/// choice lets it go: 14.4 s, 0.12 game hours at TimeScale 30 [observed: packages.md §4,
/// GoodspringsSettler04Ref's script-added Use Item At package read DONE for 0.12 game
/// hours, then his own package came back; od_06_reset_ai, owner-decision-captures.md §7,
/// RingoRef's finished DefaultStayAtEditorLocation read DONE for at least 600 game loops
/// (about 10 s at 60 frames a second) and his list package was back 1,500 loops after it
/// was given, walk included, which 14.4 s fits; neither package has a schedule duration.
/// design: counted on the running clock rather than the calendar, which only the engine
/// moves]. Dropping it at the very next choice (0 to 10 s after the goal) could undercut
/// Ringo's 600 loops (issue #5175).
pub const FINISHED_SCRIPT_PACKAGE_HOLD: f64 = 14.4;

/// How far apart two hours of the day are on the clock face, 0 to 12: 23:00 and 01:00
/// are two hours apart, whichever way the clock went.
pub fn clock_face_hours(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(24.0);
    d.min(24.0 - d)
}

/// What the layer that carries packages out (`fnv_ai`) has an actor do within its
/// current package, as it last told ([`Game::set_ai_phase`]); GetCurrentAIProcedure reads
/// it (`functions::ai_state`). `None` (the field unset): that layer does not run the
/// actor now (an actor out of the high process, or no such layer, as headless). Not
/// saved: told again on the actor's next update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiPhase {
    /// On its way to the package's location.
    Travelling,
    /// At the package's location, or the package has none to go to.
    There,
    /// In the area of a Sandbox package: what it does there.
    Sandbox(SandboxPhase),
    /// A Flee Not Combat package has a threat within its distance: the actor runs from it,
    /// or stands at the package's location facing it. The original runs a flee package of
    /// its own then, read as IsFleeing 1, GetCurrentAIPackage 10 FLEE and
    /// GetCurrentAIProcedure 16 FLEE (`functions::ai_state`) [observed: issue #7392's
    /// capture, 2026-12-11, VMS49StaceyREF on VMS49ChaseePackage (0x0014EB37) fleeing
    /// VMS49MaxREF: runtime package 0xFF00130B, 10 / 16 / IsFleeing 1 on 160 of 160
    /// samples; docs/spec-notes/packages.md §4].
    Fleeing,
    /// A spectator of a fight nearby (Observe Combat) runs from it, or watches it from
    /// where it ran to, out of a combat state: GetCurrentAIProcedure reads 9
    /// OBSERVE_COMBAT (`functions::ai_state`) [observed: onlookers in procedure
    /// OBSERVE_COMBAT read IsInCombat 0, `hv_knights` and `geckos`, 606 samples,
    /// docs/spec-notes/npc-behaviour-compare.md; documented: GECK wiki
    /// GetCurrentAIProcedure, 9 OBSERVE_COMBAT]. Issue #7376.
    ObservingCombat,
}

/// What a sandboxing actor does ([`AiPhase::Sandbox`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxPhase {
    /// Standing with nothing in particular to do (between two things).
    Standing,
    /// Walking to a spot of the area, or standing at it.
    Wandering,
    /// Walking to something to use (furniture, an idle marker).
    ToObject,
    AtIdleMarker,
    Sitting,
    /// A meal (on a seat when one was free).
    Eating,
    Sleeping,
    /// Got up from furniture, until the next thing it does begins.
    GotUp,
}

/// The least time between two scans for actors whose choice is due, in seconds.
const SCAN_STEP: f64 = 0.25;

impl<'a> Game<'a> {
    /// The AI package list of an actor reference: its base form's `PKID` list, or its
    /// template's when the template supplies the AI packages, followed through
    /// templates and leveled actor lists as the actor's factions are
    /// ([`GameData::base_package_list`]) [documented: xEdit template flags; hypothesis:
    /// which entry of a leveled list stands for the actor, `crate::templates::Picks`].
    ///
    /// [`GameData::base_package_list`]: crate::data::GameData::base_package_list
    pub fn package_list(&self, actor: FormId) -> Vec<FormId> {
        match functions::base_of(self, actor) {
            // AddPackageAt's, RemovePackageAt's and RemoveAllPackages' list first.
            Some(base) if self.other.package_lists.contains_key(&base) => self.other.package_lists[&base].clone(),
            Some(base) => self.template_source(base, actor, |d| d.template_packages).map(|(_, d)| d.packages.clone()).unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// A package's definition: a script's change of it, else the record's.
    pub fn package_def(&self, p: &FormId) -> Option<&'a PackageDef> {
        match self.package_overrides.get(p) {
            Some(d) => Some(*d),
            None => self.data.package_defs.get(p),
        }
    }

    /// The time schedules are checked against: GameHour and the calendar day (the
    /// weekday as GetDayOfWeek counts it). `None` when the load order has no time
    /// globals; schedules are then not applied.
    pub fn package_clock(&self) -> Option<Clock> {
        let c = self.world.calendar().ok()?;
        let (year, month, day) = (c.year as i64, (c.month as i64).clamp(0, 11), (c.day as i64).max(1));
        let dow = functions::misc::weekday(year, month + 1, day);
        let today = Day { day_of_week: dow as u8, month: month as u8, day: day as u8 };
        let (ym, yd) = if day > 1 {
            (month, day - 1)
        } else {
            let m = (month + 11) % 12;
            (m, fnv_sim::clock::days_in_month(if month == 0 { year - 1 } else { year }, m))
        };
        let yesterday = Day { day_of_week: ((dow + 6) % 7) as u8, month: ym as u8, day: yd as u8 };
        Some(Clock { hour: (c.hour as f64).rem_euclid(24.0), today, yesterday })
    }

    /// A reference's linked reference, SetLinkedReference's first [observed: jip-n7;
    /// no target puts back the record's].
    pub fn linked_ref(&self, actor: FormId) -> Option<FormId> {
        match self.jip2.links.get(&actor) {
            Some(l) => Some(*l),
            None => self.world.placed.get(actor).and_then(|p| p.linked),
        }
    }

    /// The reference a package's conditions run on with "Run on Target": the
    /// package's first target when it names a reference, or the actor's linked
    /// reference when the target is "linked reference" [documented: GECK wiki,
    /// Category:Packages; observed: the game reported exactly that reference as the
    /// package target, 21,704 samples, packages.md §4].
    pub fn package_target(&self, actor: FormId, def: &PackageDef) -> Option<FormId> {
        match def.target.map(|t| t.kind) {
            Some(TargetKind::Reference(f)) => f,
            Some(TargetKind::LinkedReference) => self.linked_ref(actor),
            _ => None,
        }
    }

    /// Whether `actor` may choose `package` now, and if not, the first reason. Checked
    /// in this order:
    /// 1. the schedule (`Schedule::allows`) [documented: the schedule is an implicit
    ///    condition and the conditions count only while it holds; observed];
    /// 2. a package located at, or aimed at, the actor's linked reference needs one,
    ///    except a Follow ([`PackageDef::needs_linked_ref`]) [documented for Patrol and
    ///    Ambush; observed: two coyotes without one ran their sandbox past
    ///    DefaultPatrolCasual, 15,518 samples; observed: a Primm trooper without one ran
    ///    DefaultFollowLinkedClose, issue #6030; hypothesis for the other types];
    /// 3. a package whose location the actor found unreachable is left out for a while
    ///    ([`Game::block_package`]) [hypothesis: what the game does with a package it
    ///    cannot carry out is not documented];
    /// 4. a Once Per Day package is not chosen again within 24 game hours of the
    ///    moment the actor chose it [documented]; one that is still running may go on
    ///    [hypothesis] until its duration ends it ([`Game::end_timed_packages`]) or its
    ///    goal is met: a finished one is "not immediately selected again after being
    ///    completed" [documented: GECK wiki, Category:Packages], so the next valid
    ///    package takes over [observed: TTW's CG02AndyCutCake, Must Complete and Once
    ///    Per Day, sets the cake stage CG02 16 only from its change script, which
    ///    needs Andy to leave it once he has cut the cake; issue #2221];
    /// 5. the conditions, with the actor as the subject;
    /// 6. a Dialogue package whose conversation with the player is over is not chosen
    ///    again while its conditions pass ([`Game::let_go_talked_package`]).
    pub fn check_package(&mut self, actor: FormId, package: FormId) -> PackageCheck {
        let Some(def) = self.package_def(&package) else { return PackageCheck::Missing };
        if self.package_clock().is_some_and(|c| !def.schedule.allows(&c)) {
            return PackageCheck::OutOfSchedule;
        }
        if def.needs_linked_ref() && self.linked_ref(actor).is_none() {
            return PackageCheck::NoLinkedRef;
        }
        let now = self.world.calendar().map(|c| c.days_passed).unwrap_or(0.0);
        if self.extra.get(&actor).and_then(|e| e.package_blocked.get(&package)).is_some_and(|until| now < *until) {
            return PackageCheck::Unreachable;
        }
        if def.has(flags::ONCE_PER_DAY) {
            let e = self.extra.get(&actor);
            // Finished, it still runs while its schedule duration holds it: the original's
            // Goodsprings geckos kept a FindFood that reached DONE until its 2 h were up
            // (owner-decision-captures.md §7; `Game::end_timed_packages`).
            let timed = e.is_some_and(|e| e.package_ends_by_schedule && e.package_ends.is_some_and(|(p, until)| p == package && (now as f64) < until));
            let running = e.is_some_and(|e| e.current_package == Some(package) && (!e.package_goal_met || timed));
            let chosen = e.and_then(|e| e.package_chosen_at.get(&package)).copied();
            if !running && chosen.is_some_and(|t| now - t < 1.0) {
                return PackageCheck::OncePerDay;
            }
        }
        let target = self.package_target(actor, def);
        // A list a script changed (One111's SetConditionFormOne…, `crate::nvse_one111`).
        let conds = self.condition_list(crate::ext_state::nvse_one111::ListKey::One(package), &def.conditions);
        let pass = self.conditions_pass(&conds, Some(actor), target, &format!("PACK {package}"));
        // 6. A Dialogue package whose conversation is over is not chosen again while its
        // conditions hold; once they fail it may be taken up afresh later
        // ([`Game::let_go_talked_package`], #6807).
        if let Some(e) = self.extra.get_mut(&actor).filter(|e| e.talked_package == Some(package)) {
            if pass {
                return PackageCheck::Talked;
            }
            e.talked_package = None;
        }
        if pass {
            PackageCheck::Valid
        } else {
            PackageCheck::ConditionsFail
        }
    }

    /// Whether `package`'s own conditions pass for `actor`, regardless of its schedule.
    pub fn package_conditions_pass(&mut self, actor: FormId, package: FormId) -> bool {
        let Some(def) = self.package_def(&package) else { return false };
        let target = self.package_target(actor, def);
        let conds = self.condition_list(crate::ext_state::nvse_one111::ListKey::One(package), &def.conditions);
        self.conditions_pass(&conds, Some(actor), target, &format!("PACK {package}"))
    }

    /// The package an actor runs when it evaluates its packages.
    ///
    /// - A script package (AddScriptPackage) overrides the list until its goal is met;
    ///   then this choice removes it [documented: catalogue summary of AddScriptPackage;
    ///   observed: RingoRef and SunnyRef ran packages that are in no list of theirs, and
    ///   od_06 (owner-decision-captures.md §7) saw a finished one let go].
    /// - Otherwise the first package of the list that is valid
    ///   ([`Game::check_package`]) [documented: GECK wiki, How Are Packages Evaluated;
    ///   observed: `L5.quest.condition_groups`, and 232,755 of 234,335 observer samples
    ///   show a package with no earlier unconditional package in its window; the rest
    ///   are the minutes a switch takes and the next rule, packages.md §4].
    /// - With no valid package the actor keeps the list package it runs [observed:
    ///   GoodspringsSettler01Ref kept GSSettlerAAMSandbox6x16 through the night, 1,466
    ///   samples outside its window, when no other package of its list applied;
    ///   hypothesis: that this is "keep the current one" rather than "the last of the
    ///   list", which are the same package there]; not when the current one's own
    ///   conditions fail: then the actor has no package and stands where it is, off any
    ///   furniture [hypothesis, from the data: Fallout 3's Mister Burke sits on his bar
    ///   chair under MS11BurkeBattle (MS11 battle 1); when the arrest talk sets battle 2
    ///   no package of his list applies, and Lucas Simms' script (Fallout 3's and TTW's
    ///   alike) has Burke shoot him only once Burke's GetSitting reads 0; issue #2235].
    pub fn select_package(&mut self, actor: FormId) -> Option<FormId> {
        self.select_package_with_refusals(actor).0
    }

    /// [`Game::select_package`], and the packages of the list it turned down before the
    /// chosen one, with why.
    fn select_package_with_refusals(&mut self, actor: FormId) -> (Option<FormId>, Vec<(FormId, PackageCheck)>) {
        let now = self.world.calendar().map(|c| c.days_passed as f64).unwrap_or(0.0);
        let clock = self.time;
        if let Some(e) = self.extra.get_mut(&actor) {
            // A script package whose goal was met is removed at the first choice once it
            // has stayed current, done, for `FINISHED_SCRIPT_PACKAGE_HOLD`
            // [documented: GECK wiki AddScriptPackage, "takes precedence over all other
            // packages until it is done"; observed: od_06_reset_ai 2026-10-19, RingoRef's
            // DefaultStayAtEditorLocation read DONE (17) for at least 600 game loops and
            // his list package by 900 loops later, with no ResetAI; see the constant for
            // the hold, issue #5175], unless it has a
            // schedule duration still running ([`Game::start_schedule_duration`]): then
            // it stays until that runs out [observed: the Strip's SS2 scene,
            // npc-behaviour-compare.md §10.1, the 3 h Must Complete travels
            // VStripSS2WallDrunk2 and VStripSS2WallDrunk3 stayed current after their
            // trooper arrived, 0.7 h for the latter until the next script package;
            // hypothesis: that the duration is what holds them].
            let timed = e.package_ends.is_some_and(|(p, until)| e.package_ends_by_schedule && Some(p) == e.script_package && now < until);
            let held = e.package_goal_met_at.is_some_and(|t| clock - t < FINISHED_SCRIPT_PACKAGE_HOLD);
            if e.script_package.is_some() && e.script_package == e.current_package && e.package_goal_met && !timed && !held {
                e.script_package = None;
            }
        }
        if let Some(p) = self.extra.get(&actor).and_then(|e| e.script_package) {
            return (Some(p), Vec::new());
        }
        let list = self.package_list(actor);
        // The conditions may ask for the actor's current package (GetIsCurrentPackage):
        // `current_package` answers with the one it had rather than choosing again.
        self.choosing_package.push(actor);
        let mut refused = Vec::new();
        let valid = list.iter().copied().find(|&p| {
            let check = self.check_package(actor, p);
            if check != PackageCheck::Valid {
                refused.push((p, check));
            }
            check == PackageCheck::Valid
        });
        let kept = match valid {
            Some(_) => None,
            // Keep the current list package when no other applies and its conditions
            // pass. Check them directly because a schedule or target problem can
            // short-circuit check_package before it reaches the conditions (#3041).
            //
            // Not an out-of-schedule package of an actor a script has put somewhere else
            // since it was chosen (`RefExtra::package_relocated`): the move ended the
            // errand, and the package's own hours are over (#3041: VERStalkersSouth01's
            // day branch moves the 18 night stalkers to their holding interior one at a
            // time and clears StalkersOn only after the last, so a stalker moved while
            // still on its 23:00 raid would keep it at 08:00 and look for a road from a
            // room with no door) [design].
            None => {
                let relocated = self.extra.get(&actor).is_some_and(|e| e.package_relocated);
                self.extra.get(&actor).and_then(|e| e.current_package).filter(|c| list.contains(c)).filter(|&c| {
                    let check = self.check_package(actor, c);
                    check != PackageCheck::ConditionsFail
                        && !(relocated && check == PackageCheck::OutOfSchedule)
                        && self.package_conditions_pass(actor, c)
                })
            }
        };
        self.choosing_package.pop();
        (valid.or(kept), refused)
    }

    /// Keep for the engine's log why a choice left `actor` without a package: `refused`,
    /// each package of its list with the reason ([`Game::package_none_notes`]); `None`
    /// when it chose one. Only for a choice that is carried out, not for one that asks
    /// what would be chosen ([`Game::would_choose`]). Noted again only once the reasons are others (#9863).
    fn note_no_package(&mut self, actor: FormId, refused: Option<Vec<(FormId, PackageCheck)>>) {
        match refused.filter(|r| !r.is_empty()) {
            Some(refused) => {
                if self.package_refusals.get(&actor) != Some(&refused) {
                    self.package_none_notes.insert(actor);
                    self.package_refusals.insert(actor, refused);
                }
            }
            None => {
                self.package_refusals.remove(&actor);
                self.package_none_notes.remove(&actor);
            }
        }
    }

    /// Whether the AI runs packages itself (their begin, end and change scripts and the
    /// periodic choice) rather than leaving them to the runner's inputs.
    pub fn runs_packages(&self) -> bool {
        self.cfg.package_interval.is_some()
    }

    /// Make `package` the actor's current package. A change is traced
    /// (`package_chosen`), starts the Once Per Day clock of the new package and, when
    /// the AI runs packages, runs the old package's change script and OnPackageChange
    /// and the new one's begin script and OnPackageStart [documented: GECK wiki,
    /// Category:Packages, Begin / End / Change]. The change script runs when the actor
    /// leaves a package for another, also one whose goal was met (its end script ran
    /// then) [hypothesis, from the data: TTW's CG02AndyCutCake (Must Complete, Once Per
    /// Day, nothing else ends it) has only its change script set the cake stage CG02 16
    /// the birthday party waits for; issue #2221. Most of the 99 packages of the TTW
    /// load order with both scripts give them the same lines].
    pub fn set_package(&mut self, actor: FormId, package: Option<FormId>) {
        let e = self.extra.entry(actor).or_default();
        let old = e.current_package;
        if old == package {
            // Chosen again: what an earlier choice of the conversation asked for is no longer asked
            // ([`Game::asked_package`] reads the current package again). A package to begin
            // afresh once the conversation closes stays held for that (#7046).
            if package.is_none() || self.conversation_restarts.get(&actor) != package.as_ref() {
                self.conversation_held.remove(&actor);
                self.conversation_restarts.remove(&actor);
            }
            let e = self.extra.entry(actor).or_default();
            if e.package_invalidated && package.is_some_and(|p| self.package_conditions_pass(actor, p)) {
                if let Some(e) = self.extra.get_mut(&actor).filter(|e| e.current_package == package && e.package_invalidated) {
                    e.package_invalidated = false;
                    e.package_goal_met = false;
                    e.package_relocated = false;
                    e.package_reached = false;
                    e.ai_reset = true;
                    // Its end script ran as the errand was finished: taken up again it begins
                    // afresh, its duration, start doors and begin script too [hypothesis: as a
                    // completed re-add, #7046].
                    if let Some(p) = package {
                        self.restart_package_or_hold(actor, p);
                    }
                }
            } else if let Some(p) = package.filter(|&p| self.use_weapon_fires_again(actor, p)) {
                // A list Use Weapon package whose volleys are spent, chosen again: it fires
                // again, begun afresh (`Game::use_weapon_fires_again`, #5449).
                if let Some(e) = self.extra.get_mut(&actor) {
                    e.package_goal_met = false;
                    e.package_relocated = false;
                    e.package_reached = false;
                    e.ai_reset = true;
                }
                tracing::info!("use weapon: {} {actor} takes up {} again, its volleys spent", self.data.name(actor), self.data.name(p));
                self.restart_package_or_hold(actor, p);
            }
            return;
        }
        // A speaker the conversation holds keeps the package it talks under until the
        // conversation closes ([`Game::in_player_conversation`]).
        if self.in_player_conversation(actor) {
            self.conversation_held.insert(actor, package);
            return;
        }
        let e = self.extra.entry(actor).or_default();
        e.current_package = package;
        e.package_invalidated = false;
        e.package_goal_met = false;
        e.package_relocated = false;
        e.package_reached = false;
        e.package_begun_past = false;
        e.continuing_pc_near = false;
        if let Some(p) = package.filter(|p| self.package_def(p).is_some_and(|d| d.has(flags::ONCE_PER_DAY))) {
            let now = self.world.calendar().map(|c| c.days_passed).unwrap_or(0.0);
            self.extra.entry(actor).or_default().package_chosen_at.insert(p, now);
        }
        // Before the begin script runs, so that a SetPackDuration there replaces it.
        self.start_schedule_duration(actor);
        self.emit(EventKind::PackageChosen { actor, package });
        if self.runs_packages() {
            // Doors the old package locks or unlocks as it ends, the new one as it starts.
            if let Some(o) = old {
                self.package_doors(actor, o, flags::LOCK_DOORS_AT_END, flags::UNLOCK_DOORS_AT_END);
            }
            if let Some(p) = package {
                self.package_doors(actor, p, flags::LOCK_DOORS_AT_START, flags::UNLOCK_DOORS_AT_START);
                self.package_location_doors(actor, p);
            }
            // Keep `current_package` at `package` while the outgoing package's Change
            // script and OnPackageChange run: if either calls EvaluatePackage,
            // `set_package` sees the new package instead of `old` and does not re-enter
            // `old`'s Change script recursively.
            if let Some(o) = old {
                self.run_package_event(actor, o, 2);
            }
            // Only run the new package's Begin script if the Change script did not
            // already switch the actor to another package.
            if let Some(p) = package {
                if self.extra.get(&actor).and_then(|e| e.current_package) == package {
                    self.begin_package(actor, p);
                }
            }
        }
    }

    /// `package`, the actor's current package, begins afresh as a newly chosen one does,
    /// for the script package added again after its goal was met (`AddScriptPackage`,
    /// #2424), which [`Game::set_package`] leaves alone as the package it already runs:
    /// its schedule duration counts again and, when the AI runs packages, its start doors
    /// and begin script and OnPackageStart run (#7046) [hypothesis, as the restart itself:
    /// `functions::actor::add_script_package`]; likewise a finished package chosen again
    /// after ResetAI or as an invalidated errand. Its Once Per Day clock and the
    /// trace of a change are left as they are: it is no change of package.
    pub(crate) fn restart_package(&mut self, actor: FormId, package: FormId) {
        if self.extra.get(&actor).and_then(|e| e.current_package) != Some(package) {
            return;
        }
        // Before the begin script runs, so that a SetPackDuration there replaces it.
        self.start_schedule_duration(actor);
        if self.runs_packages() {
            self.package_doors(actor, package, flags::LOCK_DOORS_AT_START, flags::UNLOCK_DOORS_AT_START);
            self.package_location_doors(actor, package);
            self.begin_package(actor, package);
        }
    }

    /// The begin script of `package`, `actor`'s current one, and OnPackageStart run; noted is
    /// whether the package's own conditions fail because of them
    /// (`RefExtra::package_begun_past`, #9863). Not looked at where nothing asks: without a
    /// begin script, for a type without a done state (nothing would end the hold), or with
    /// a random roll among the conditions, which would be drawn once more [design].
    fn begin_package(&mut self, actor: FormId, package: FormId) {
        self.run_package_event(actor, package, 0);
        let scripted = self.data.packages.get(&package).is_some_and(|p| p[0].is_some());
        let rolls = self.package_def(&package).is_some_and(|d| d.conditions.iter().any(|c| c.function == GET_RANDOM_PERCENT));
        let current = |g: &Game| g.extra.get(&actor).and_then(|e| e.current_package) == Some(package);
        let past = scripted && !rolls && current(self) && self.package_has_done_state(package) && !self.package_conditions_pass(actor, package);
        if let Some(e) = self.extra.get_mut(&actor).filter(|e| e.current_package == Some(package)) {
            e.package_begun_past = past;
        }
    }

    /// The periodic choice's own rule for a package under way whose begin script made its
    /// conditions fail: with nothing else valid it goes on until its goal is met, whatever
    /// its schedule says then. FalloutNV.esm's VChupacabraNightkinMoveToPen (0x000B9A27) is
    /// one: taken up at the start of its hour by an actor already loaded, it is walked to
    /// its end 19 game minutes later [observed: capture p53z_duration_zero_edges_9863].
    /// [hypothesis: that this holds for every such package, and that the periodic choice
    /// alone spares it. Taken up 32 and 54 minutes into the hour, just after the actor was
    /// enabled, the same package was dropped at once; here it is walked then too, as what
    /// tells the cases apart is not known.] Conditions that fail for another reason drop
    /// the package as before (Mister Burke, #2235), and so do EvaluatePackage and a script
    /// that moved the actor.
    fn begun_past_its_conditions(&self, actor: FormId) -> Option<FormId> {
        let e = self.extra.get(&actor)?;
        let p = e.current_package.filter(|_| e.package_begun_past && !e.package_goal_met && !e.package_relocated && e.script_package.is_none())?;
        self.package_list(actor).contains(&p).then_some(p)
    }

    /// [`Game::restart_package`], or, for a speaker a co-op conversation holds, once the
    /// conversation closes ([`Game::release_conversation_packages`]), as the package
    /// changes it asks for wait (#7046).
    pub(crate) fn restart_package_or_hold(&mut self, actor: FormId, package: FormId) {
        if self.in_player_conversation(actor) {
            self.conversation_held.entry(actor).or_insert(Some(package));
            self.conversation_restarts.insert(actor, package);
        } else {
            self.restart_package(actor, package);
        }
    }

    /// A package's door flags (`flags::LOCK_DOORS_AT_START` … `UNLOCK_DOORS_AT_LOCATION`):
    /// "the actor will lock or unlock all the doors in the cell" when the package starts or
    /// ends, and "for the duration of the package … will keep all doors in the cell locked
    /// or unlocked" [documented: GECK wiki Packages, Door Flags]. The cell is the actor's
    /// (the "at location" flags go through [`Game::package_location_doors`], which first
    /// checks the actor is at the package's location);
    /// only doors with an applicable lock (`World::lock_of`) are changed [design,
    /// #2538]. Lock and Unlock both change the source lock (`World::lock_source`), so a load
    /// door locked from the side without its own XLOC keeps its partner's level and key
    /// instead of gaining a keyless level-0 lock of its own [hypothesis, #2538, #7050:
    /// capture run15b_a checked refusals and reads, not package locking]. Returns how many
    /// doors changed.
    pub(crate) fn package_doors(&mut self, actor: FormId, package: FormId, lock: u32, unlock: u32) -> usize {
        let data = self.data;
        let Some(def) = self.package_def(&package) else { return 0 };
        let (locks, unlocks) = (def.has(lock), def.has(unlock));
        if !locks && !unlocks {
            return 0;
        }
        let Some(cell) = self.cell_of(actor) else { return 0 };
        let placed = self.world.placed;
        let doors: Vec<FormId> = placed.by_cell.get(&cell).into_iter().flatten().copied().filter(|r| data.sig(placed.get(*r).map_or(FormId(0), |p| p.base)).as_ref() == Some(b"DOOR")).collect();
        let mut changed = 0;
        for d in doors {
            let Some(l) = self.world.lock_of(d) else { continue };
            if locks && !l.locked {
                // The source, as `World::unlock` does; `World::lock` itself writes the
                // reference's own lock, as script `Lock` wants (#7050).
                let source = self.world.lock_source(d);
                changed += usize::from(self.world.lock(source, None).is_ok());
            } else if unlocks && !locks && l.locked {
                changed += usize::from(self.world.unlock(d).is_ok());
            }
        }
        if changed > 0 {
            self.package_door_notes.push((actor, package, locks, changed));
        }
        changed
    }

    /// The "at location" door flags (`flags::LOCK_DOORS_AT_LOCATION`,
    /// `flags::UNLOCK_DOORS_AT_LOCATION`) of `package`, applied to the actor's cell only
    /// while the actor is at the package's location ([`Game::at_package_location`]): not
    /// in the cell it sets out from nor in the cells it walks through [observed:
    /// 2026-12-11, #7415: a settler in GSGeneralStore given VRRCPapaKhanSleep, Lock Doors
    /// At Location, location in Red Rock Canyon, left the store's front door unlocked on
    /// every sample]. Checked as the package starts, at each periodic choice
    /// ([`Game::tick_packages`]), and at once on arrival ([`Game::set_ai_phase`] leaving
    /// `AiPhase::Travelling`, [`Game::package_goal_met`]) [design: how often the original
    /// checks is not known]. Returns how many doors changed.
    pub(crate) fn package_location_doors(&mut self, actor: FormId, package: FormId) -> usize {
        if !self.package_def(&package).is_some_and(|d| d.has(flags::LOCK_DOORS_AT_LOCATION) || d.has(flags::UNLOCK_DOORS_AT_LOCATION)) {
            return 0;
        }
        if !self.at_package_location(actor, package) {
            return 0;
        }
        self.package_doors(actor, package, flags::LOCK_DOORS_AT_LOCATION, flags::UNLOCK_DOORS_AT_LOCATION)
    }

    /// Whether `actor` is at `package`'s location, for the door flags
    /// ([`Game::package_location_doors`]) [design, #7415]:
    /// - not while the layer that carries packages out reports it on its way
    ///   (`AiPhase::Travelling`);
    /// - when the location names a cell (In Cell), a reference (Near Reference, Near
    ///   Linked Reference) or the actor's editor place (Near Editor Location), only in
    ///   that cell (the reference's cell as it stands now);
    /// - Near Current Location is where the actor is; a package with no location, or one
    ///   whose place is a kind of object rather than a reference or whose form is not in
    ///   the load order, has no cell to compare, so the actor counts as there (a headless
    ///   game without the AI layer then keeps applying the flags in its cell, as before).
    pub fn at_package_location(&self, actor: FormId, package: FormId) -> bool {
        if self.extra.get(&actor).and_then(|e| e.ai_phase) == Some(AiPhase::Travelling) {
            return false;
        }
        let Some(loc) = self.package_def(&package).and_then(|d| d.location) else { return true };
        let cell = match loc.kind {
            LocationKind::InCell(Some(c)) => Some(c),
            LocationKind::NearReference(Some(r)) => self.cell_of(r),
            LocationKind::NearLinked => self.linked_ref(actor).and_then(|r| self.cell_of(r)),
            LocationKind::NearEditor => self.world.placed.get(actor).and_then(|p| p.cell),
            _ => None,
        };
        cell.is_none_or(|c| self.cell_of(actor) == Some(c))
    }

    /// `EvaluatePackage`: the actor picks its package again ([`Game::select_package`])
    /// and keeps it as its current package, whatever it was running: even a Must
    /// Complete package is dropped [documented: GECK wiki, EvaluatePackage]. Without
    /// [`crate::game::GameConfig::package_interval`] the package is not started (its
    /// begin result script, OnPackageStart); the runner's `package` input stands in.
    pub fn evaluate_package(&mut self, actor: FormId) -> Option<FormId> {
        let (p, refused) = self.select_package_with_refusals(actor);
        self.note_no_package(actor, p.is_none().then_some(refused));
        self.set_package(actor, p);
        self.extra.get(&actor).and_then(|e| e.current_package)
    }

    /// The player's conversation with `actor` is over: a Dialogue package of its list
    /// that it runs is done, and the actor chooses again at once, leaving that package
    /// out while its conditions pass, until ResetAI (`Game::check_package` item 6).
    ///
    /// [hypothesis, from the data: a finished package is "not immediately selected
    /// again after being completed" (GECK wiki, Category:Packages); Camp McCarran's
    /// V22AngelaWilliamsTalkTrigger (SCPT 0x0017B776) turns the controls off every frame
    /// the player stands in it while Angela Williams's current package is
    /// V22WilliamsTalkToPlayerPackage, and only her greeting (INFO 0x000F1B05) gives
    /// them back, so the package must stop being current as her conversation ends or no
    /// player could leave; REPCONN's HarlandResetTrigger calls ResetAI to have Harland's
    /// Dialogue package greet again; SunnyRef ran another package after her
    /// conversation, packages.md §3] (#6807: four players held in Camp McCarran). A
    /// script package (AddScriptPackage) is left to its own rule (`select_package`).
    ///
    /// Running anything else, it makes its periodic choice now ([`Game::update_package`], so a
    /// Must Complete package still holds it) rather than up to an interval later
    /// [hypothesis, from the data: Doctor Lesko's line (Fallout 3's INFO 0x000C21CA) sets the
    /// variable that makes MS04DoctorLeskoInjects valid and calls no EvaluatePackage, and the
    /// quest script's timer leaves room for the injection only if he starts as the talk
    /// ends; he walked off for 6 s first (#9605)]. With no package valid it keeps the one it
    /// runs until that periodic choice, so a Find on its way to a greeting ends by its own rule
    /// (`fnv-ai`'s talk tests) [design].
    pub(crate) fn let_go_talked_package(&mut self, actor: FormId) {
        if !self.runs_packages() || self.is_dead(actor) {
            return;
        }
        let Some(e) = self.extra.get(&actor) else { return };
        let Some(p) = e.current_package.filter(|p| e.script_package != Some(*p)) else { return };
        if !self.package_def(&p).is_some_and(|d| d.ty == crate::package::PackageType::Dialogue) {
            if self.present(actor) && !self.ai_off(actor) && self.would_choose(actor).is_some() {
                self.update_package(actor);
            }
            return;
        }
        self.package_goal_met(actor);
        self.extra.entry(actor).or_default().talked_package = Some(p);
        self.evaluate_package(actor);
    }

    /// The actor's current package: the one last chosen, or chosen now when it never
    /// evaluated its packages (an actor always runs a package once loaded [hypothesis]).
    /// Asked while the actor chooses (a condition of one of its packages), it is the one
    /// the actor had, none on its first choice [hypothesis: choosing again from inside
    /// the choice would never end]; that case is traced as skipped, so that the sweep
    /// lists the packages whose conditions do it. An unloaded actor flagged No Low Level
    /// Processing chooses none ([`Game::unloaded_without_low_level`]).
    pub fn current_package(&mut self, actor: FormId) -> Option<FormId> {
        match self.extra.get(&actor).and_then(|e| e.current_package) {
            Some(p) => Some(p),
            None if self.choosing_package.contains(&actor) => {
                let what = format!("current package of {actor} asked by a package condition while it chooses its first one");
                self.emit(EventKind::Skipped { unit: "packages".into(), what });
                None
            }
            // An unloaded actor flagged No Low Level Processing does not choose (#7417).
            None if self.unloaded_without_low_level(actor) => None,
            None => self.evaluate_package(actor),
        }
    }

    /// Whether `actor` stands in a cell that is not loaded and its base is flagged No Low
    /// Level Processing (`ACBS` bit 9, [`Game::no_low_level_processing`]): such an actor
    /// neither chooses nor runs a scheduled package until its cell loads [documented: GECK
    /// wiki Category:NPC, "No Low Level Processing"; observed: 2026-12-11, Fallout: New
    /// Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, player in GSDocMitchellHouse at 07:00,
    /// the target cells never visited: NCRCFCarterREF (0x000CEF3C) and
    /// RSCharlieStepanicREF (0x001271D7), both flagged, read GetIsCurrentPackage 0 for their
    /// scheduled packages; the unflagged CliffBriscoeREF (0x0008CD28) read 1 for his,
    /// #7417]. An actor in no cell is not judged here [design].
    pub fn unloaded_without_low_level(&self, actor: FormId) -> bool {
        self.cell_of(actor).is_some_and(|c| !self.loaded_cells.contains(&c)) && self.no_low_level_processing(actor)
    }

    /// Whether `actor` (or the actor that speaks for it) is held by a conversation with a
    /// player in a co-op game, this game's own or another player's ([`Game::coop_talking`]).
    /// Single player is as before: game time stands still behind the conversation. The
    /// conversation holds the speaker where it stands while the world runs on behind it
    /// (`Game::world_runs_in_menu`): a package change a line's script asks for (EvaluatePackage,
    /// AddScriptPackage, ResetAI) takes effect once the conversation closes
    /// ([`Game::release_conversation_packages`]) [design: a speaker walking off in the middle
    /// of the line it is saying, a co-op host's world not being paused as a single-player
    /// one is; the stage that script belongs to then goes on as in single player].
    pub fn in_player_conversation(&self, actor: FormId) -> bool {
        if !self.coop_game {
            return false;
        }
        let who = self.talker(actor).0;
        self.dialogue.as_ref().is_some_and(|c| self.talker(c.actor).0 == who) || self.in_another_players_talk(actor)
    }

    /// Whether `trigger`'s OnTrigger block for the player waits for a co-op conversation to
    /// close, the player still standing in it. In single player no trigger block runs behind
    /// a conversation, the game standing still; in co-op the world runs on
    /// ([`Game::world_runs_in_menu`]), so what stands still then is
    /// - every trigger's per-frame block for the player while this player talks; and
    /// - while another player talks, the block of a trigger whose script names that speaker.
    ///
    /// [design: co-op only; observed: a co-op host's log, 0.10.0, issue #6807: Angela
    /// Williams's greeting (INFO 0x000F1B05) gave the controls back, and 18 ms later, the
    /// conversation still open, V22AngelaWilliamsTalkTrigger (SCPT 0x0017B776) took them
    /// again, her Dialogue package being current until the conversation closes
    /// ([`Game::let_go_talked_package`]); nothing gave them back after it.] The player
    /// entering or leaving a trigger still runs its blocks.
    pub fn trigger_waits_for_talk(&self, trigger: FormId) -> bool {
        if !self.coop_game {
            return false;
        }
        if self.dialogue.is_some() && self.party.guest.is_none() {
            return true;
        }
        if self.coop_talking.is_empty() && !self.party_talks_open() {
            return false;
        }
        let Some(unit) = self.ref_script(trigger).and_then(|s| self.data.enabled_script(s)) else { return false };
        unit.unit.refs.iter().any(|slot| match slot {
            fnv_script::unit::RefSlot::Form(f) => {
                let f = FormId(*f);
                f != FormId::PLAYER_REF && (self.in_player_conversation(f) || self.party_talks_with(f))
            }
            _ => false,
        })
    }

    /// A package change asked of `actor` while a co-op conversation holds it: noted, to be
    /// taken up by [`Game::release_conversation_packages`]. Returns whether it was held.
    pub(crate) fn hold_for_talk(&mut self, actor: FormId, asked: Option<FormId>) -> bool {
        let held = self.in_player_conversation(actor);
        if held {
            self.conversation_held.insert(actor, asked);
        }
        held
    }

    /// The package `actor` runs as a condition or script asks (GetIsCurrentPackage): the one a
    /// conversation holds back, if it holds one back, else the current package. A later line of
    /// the same conversation thus reads what an earlier line's script asked for, as in
    /// single player [design].
    pub fn asked_package(&mut self, actor: FormId) -> Option<FormId> {
        match self.conversation_held.get(&actor) {
            Some(p) => *p,
            None => self.current_package(actor),
        }
    }

    /// The actors held by a conversation whose conversation is over choose their package
    /// again, as EvaluatePackage makes them ([`Game::in_player_conversation`]).
    pub(crate) fn release_conversation_packages(&mut self) {
        if self.conversation_held.is_empty() {
            return;
        }
        let ready: Vec<FormId> = self.conversation_held.keys().copied().filter(|a| !self.in_player_conversation(*a)).collect();
        for a in ready {
            self.conversation_held.remove(&a);
            let restart = self.conversation_restarts.remove(&a);
            if self.present(a) && !self.extra.get(&a).is_some_and(|e| e.dead) && !self.ai_off(a) {
                self.evaluate_package(a);
                // A finished package taken up again meanwhile begins afresh now, as it does
                // outside a conversation, if it is still the one chosen (#7046).
                if let Some(p) = restart {
                    self.restart_package(a, p);
                }
            }
        }
    }

    /// The layer that carries packages out reports that the actor's current package
    /// reached its goal (the destination, the target found, the patrol's last point):
    /// a Must Complete or Must Reach Location package may now be replaced, and, when
    /// the AI runs packages, its end script and OnPackageDone run [documented: GECK
    /// wiki, Category:Packages].
    ///
    /// A package type with no done state (`PackageType::has_done_state`: Sandbox, Sleep,
    /// Eat, Guard, Wander, Follow, Accompany) never meets its goal: arriving changes
    /// nothing, a script package of that type stays until it is removed or replaced, and
    /// Must Complete keeps holding it (issue #2012). Must Reach Location lets it go
    /// once the actor is there (`package_reached`, issue #6045): the flag is about the
    /// location, not the goal [documented: GECK wiki, Category:Packages, "Must reach
    /// location"].
    pub fn package_goal_met(&mut self, actor: FormId) {
        let Some(p) = self.extra.get(&actor).and_then(|e| e.current_package.filter(|_| !e.package_goal_met)) else { return };
        if !self.package_has_done_state(p) {
            if let Some(e) = self.extra.get_mut(&actor) {
                e.package_reached = true;
            }
            if self.runs_packages() {
                self.package_location_doors(actor, p);
            }
            return;
        }
        let now = self.time;
        let Some(e) = self.extra.get_mut(&actor) else { return };
        e.package_goal_met = true;
        e.package_goal_met_at = Some(now);
        if self.runs_packages() {
            // The goal met is the place reached: the "at location" doors now, before the
            // end script.
            self.package_location_doors(actor, p);
            self.run_package_event(actor, p, 1);
        }
    }

    /// Finish an invalidated errand and let a later evaluation restart it if selected again.
    pub fn finish_invalidated_package(&mut self, actor: FormId, package: FormId) {
        let Some(e) = self.extra.get_mut(&actor).filter(|e| e.current_package == Some(package)) else { return };
        e.package_invalidated = true;
        self.package_goal_met(actor);
        // Given up rather than done: no hold ([`FINISHED_SCRIPT_PACKAGE_HOLD`]) [design].
        if let Some(e) = self.extra.get_mut(&actor) {
            e.package_goal_met_at = None;
        }
    }

    /// Whether `package`'s type has a done state (`PackageType::has_done_state`); a
    /// package with no record counts as having one.
    pub fn package_has_done_state(&self, package: FormId) -> bool {
        self.package_def(&package).is_none_or(|d| d.ty.has_done_state())
    }

    /// For the layer that carries packages out: whether ResetAI or reevaluation of an
    /// invalidated errand asked for `actor`'s package to be taken up afresh
    /// (`RefExtra::ai_reset`). The request is cleared when read [design].
    pub fn take_ai_reset(&mut self, actor: FormId) -> bool {
        // Held with the package while the actor is in a conversation with a player.
        if self.in_player_conversation(actor) {
            return false;
        }
        self.extra.get_mut(&actor).is_some_and(|e| std::mem::take(&mut e.ai_reset))
    }

    /// `actor` runs from a threat under its Flee Not Combat package ([`AiPhase::Fleeing`]),
    /// out of combat: IsFleeing reads 1, and GetCurrentAIPackage and GetCurrentAIProcedure
    /// read FLEE (10 and 16) [observed: issue #7392's capture].
    pub fn flees_by_package(&self, actor: FormId) -> bool {
        self.extra.get(&actor).is_some_and(|e| {
            e.ai_phase == Some(AiPhase::Fleeing) && e.current_package.and_then(|p| self.package_def(&p)).is_some_and(|d| d.ty == crate::package::PackageType::FleeNotCombat)
        })
    }

    /// The layer that carries packages out tells what `actor` does within its package
    /// ([`AiPhase`]; `None`: it does not run the actor now).
    /// An actor that stops travelling (and is still run) has arrived: the package's "at
    /// location" door flags apply at once ([`Game::package_location_doors`]) rather than
    /// at its next periodic choice.
    pub fn set_ai_phase(&mut self, actor: FormId, phase: Option<AiPhase>) {
        let before = match self.extra.get_mut(&actor) {
            Some(e) => std::mem::replace(&mut e.ai_phase, phase),
            None if phase.is_some() => std::mem::replace(&mut self.extra.entry(actor).or_default().ai_phase, phase),
            None => None,
        };
        if before == Some(AiPhase::Travelling) && phase.is_some_and(|p| p != AiPhase::Travelling) && self.runs_packages() {
            if let Some(p) = self.extra.get(&actor).and_then(|e| e.current_package) {
                self.package_location_doors(actor, p);
            }
        }
    }

    /// The layer that carries packages out found no way to `package`'s location: the
    /// actor does not choose it for the next `hours` game hours, and chooses again now
    /// (the next valid package of its list) [hypothesis: the game's behaviour is not
    /// documented; an actor standing still for ever would be the alternative].
    pub fn block_package(&mut self, actor: FormId, package: FormId, hours: f32) -> Option<FormId> {
        let now = self.world.calendar().map(|c| c.days_passed).unwrap_or(0.0);
        let e = self.extra.entry(actor).or_default();
        e.package_blocked.retain(|_, until| *until > now);
        e.package_blocked.insert(package, now + hours / 24.0);
        // The blocked package must not be kept as "the current one" either.
        if e.current_package == Some(package) && e.script_package != Some(package) {
            self.set_package(actor, None);
        }
        self.evaluate_package(actor)
    }

    /// A door was unlocked (a script's Unlock, a key, a lock picked): every package set
    /// aside because its place could not be reached ([`Game::block_package`]) may be
    /// chosen again, and the actors that set one aside choose now. Returns those actors
    /// [hypothesis: the original's handling is not documented; the actor would otherwise
    /// wait out the hour with the way already open].
    pub fn unblock_packages(&mut self) -> Vec<FormId> {
        let actors: Vec<FormId> = self.extra.iter().filter(|(_, e)| !e.package_blocked.is_empty()).map(|(a, _)| *a).collect();
        for &a in &actors {
            if let Some(e) = self.extra.get_mut(&a) {
                e.package_blocked.clear();
            }
            // One in a package's talk chooses after it (`Game::in_package_talk`, #9508).
            if !self.in_package_talk(a) {
                self.evaluate_package(a);
            }
        }
        actors
    }

    /// `actor` was put somewhere else (a script's MoveTo, a door, brought along with the
    /// player): the packages it set aside because their place could not be reached
    /// ([`Game::block_package`]) may be chosen again, and it chooses now, as after an
    /// unlocked door ([`Game::unblock_packages`]). Returns whether it had any [hypothesis:
    /// the original's handling is not documented; #3472: Rex, his follow package set aside
    /// at the scrapyard, stood idle for half an hour next to the player in Jacobstown].
    pub fn unblock_packages_of(&mut self, actor: FormId) -> bool {
        let had = self.extra.get_mut(&actor).is_some_and(|e| {
            let had = !e.package_blocked.is_empty();
            e.package_blocked.clear();
            had
        });
        if had {
            self.evaluate_package(actor);
        }
        had
    }

    /// A list package with a schedule duration and no starting hour runs for that many
    /// game hours from the moment the actor chose it, then ends
    /// ([`Game::end_timed_packages`]) [documented: GECK wiki SetPackDuration "sets the
    /// duration of the actor's current package", the Schedule tab sets it in hours, and
    /// Continue If PC Near holds a package "even if the package should have expired";
    /// hypothesis: counted from the choice, as no starting hour gives another start;
    /// observed: such lists are built as chains, e.g. the Goodsprings geckos' Once Per
    /// Day VCrGeckoFindFood 2 h, VCrGeckoPatrolRunningLinkedRef 3 h, VCrGeckoFindFood02
    /// 2 h, VCrGeckoPatrolRunning02LinkedRef 3 h, then a sandbox with no duration].
    /// A package with a starting hour ends with its window instead (the schedule
    /// check). A script package (AddScriptPackage) with a duration and no starting hour
    /// is timed the same way: done before its time, it stays until the time is up
    /// ([`Game::select_package`]) [observed: the Strip's SS2 scene,
    /// npc-behaviour-compare.md §10.1; hypothesis: from the moment it was given, as for a
    /// list package from its choice].
    fn start_schedule_duration(&mut self, actor: FormId) {
        let Some(e) = self.extra.get(&actor) else { return };
        let Some(p) = e.current_package else { return };
        let Some(def) = self.package_def(&p) else { return };
        if def.schedule.hour >= 0 || def.schedule.duration == 0 {
            return;
        }
        let now = self.world.calendar().map(|c| c.days_passed as f64).unwrap_or(0.0);
        let e = self.extra.entry(actor).or_default();
        e.package_ends = Some((p, now + def.schedule.duration as f64 / 24.0));
        e.package_ends_by_schedule = true;
    }

    /// Packages whose time is up end (SetPackDuration's, or the schedule duration of
    /// [`Game::start_schedule_duration`] once the package's goal was met): the package counts as done (its end script
    /// and OnPackageDone run, as for a goal met), the actor lets it go and chooses again
    /// at once, by the usual rules [hypothesis: what "duration" ends into is not
    /// documented; choosing again may pick the same package, which then starts afresh
    /// with its begin script; a Once Per Day package is not chosen again, which is what
    /// the flag is for: "not immediately selected again after being completed",
    /// documented: GECK wiki, Category:Packages]. A schedule duration does not end a
    /// package that is held ([`Game::package_held`]: Must Complete or Must Reach
    /// Location before its goal, Continue If PC Near with the player in the cell)
    /// [documented: the flags "will not terminate" until then]. With no other valid
    /// package the actor keeps the ended one [hypothesis, as the keep rule of
    /// [`Game::select_package`]], as a package it never left: no end doors, change script
    /// or OnPackageChange (#7046); its goal is forgotten and the AI works it again
    /// (`ai_reset`) [design]. A package changed in the meantime drops the timer.
    /// A package whose talk with another actor still goes on ends after it
    /// ([`Game::in_package_talk`], #9508).
    pub fn end_timed_packages(&mut self) {
        self.finish_package_talks();
        self.extra.refresh_index();
        if self.extra.index.package_ends.is_empty() {
            return;
        }
        let now = self.world.calendar().map(|c| c.days_passed as f64).unwrap_or(0.0);
        let mut due = Vec::new();
        let mut stale = Vec::new();
        for &a in &self.extra.index.package_ends {
            match self.extra.get(&a).and_then(|e| e.package_ends.map(|(p, until)| (e.current_package, p, until))) {
                Some((curr, p, until)) if curr == Some(p) => {
                    if now >= until {
                        due.push(a);
                    }
                }
                _ => stale.push(a),
            }
        }
        for a in stale {
            if let Some(e) = self.extra.get_mut(&a) {
                e.package_ends = None;
            }
        }
        for a in due {
            if self.extra.get(&a).is_some_and(|e| e.dead) || self.ai_off(a) {
                self.extra.entry(a).or_default().package_ends = None;
                continue;
            }
            if self.in_package_talk(a) {
                continue;
            }
            if self.extra.get(&a).is_some_and(|e| e.package_ends_by_schedule) {
                match self.package_held(a) {
                    // Its time is up: the actor wants to end it (IsContinuingPackagePCNear).
                    Some("continue if PC near") => {
                        // Not a package that runs on past its time until its goal is met.
                        let p = self.extra.get(&a).and_then(|e| e.current_package);
                        let runs_on = p.is_none_or(|p| self.package_has_done_state(p)) && self.extra.get(&a).is_some_and(|e| !e.package_goal_met);
                        self.extra.entry(a).or_default().continuing_pc_near |= !runs_on;
                        continue;
                    }
                    Some(_) => continue,
                    None => {}
                }
            }
            // A schedule duration ends the package only once its goal was met; until then
            // it runs on past its time, and ends as soon as the goal is met [observed:
            // owner-decision-captures.md §4 and §7, the Goodsprings geckos' Once Per Day
            // FindFood (2 h) and patrol (3 h) ran 4.7 to 13 h when they never finished,
            // and a FindFood that reached DONE ended 2 h after it began].
            // A type with no done state never meets its goal: its schedule duration ends
            // it on time, with no end script, and a script package of that type is let
            // go then (issue #2012) [design].
            let p = self.extra.get(&a).and_then(|e| e.current_package);
            let done_state = p.is_none_or(|p| self.package_has_done_state(p));
            if done_state && self.extra.get(&a).is_some_and(|e| e.package_ends_by_schedule && !e.package_goal_met) {
                continue;
            }
            let e = self.extra.entry(a).or_default();
            e.package_ends = None;
            // Its time is up: the duration ends it, with no further hold
            // ([`FINISHED_SCRIPT_PACKAGE_HOLD`] is for one with no duration).
            e.package_goal_met_at = None;
            if !done_state && e.script_package == p {
                e.script_package = None;
            }
            self.package_goal_met(a);
            // The actor chooses before it leaves the ended package (not
            // `evaluate_package`, which leaves it as soon as the choice finds nothing):
            // kept for want of another, it never left, so no end doors, change script or
            // OnPackageChange run (#7046). An ended list package is set aside during the
            // choice, so that it is not kept by the keep rule and Once Per Day counts it
            // as done, as when the actor had let it go first.
            let list_package = p.filter(|p| self.extra.get(&a).is_some_and(|e| e.script_package != Some(*p)));
            if list_package.is_some() {
                self.extra.entry(a).or_default().current_package = None;
            }
            let next = self.select_package(a);
            if list_package.is_some() {
                self.extra.entry(a).or_default().current_package = p;
            }
            let Some(next) = next else {
                // Nothing else is valid: the ended package goes on (no begin script),
                // its goal forgotten as when it was let go and taken back. The AI takes it
                // up afresh (`ai_reset`), as the let-go and choice did: otherwise it would
                // stay done at the old goal, never report it met again, and a Must
                // Complete package would hold for good [design].
                let e = self.extra.entry(a).or_default();
                e.package_invalidated = false;
                e.package_goal_met = false;
                e.package_relocated = false;
                e.package_reached = false;
                e.ai_reset = true;
                continue;
            };
            if list_package.is_some() {
                // Let go, then chosen: the same package chosen again starts afresh (its
                // begin script, its schedule duration counted again).
                self.set_package(a, None);
                // A change script that chose again (EvaluatePackage) has the last word. (A
                // speaker a conversation holds still has the ended package: it goes on
                // to hold the choice.)
                if !self.in_player_conversation(a) && self.extra.get(&a).is_some_and(|e| e.current_package.is_some()) {
                    continue;
                }
            }
            self.set_package(a, Some(next));
        }
    }

    /// Finish a discontinuous move after placement succeeded (MoveTo, a follower
    /// brought along, or a scripted door activation) [design: functions/refs.rs,
    /// followers.rs, game.rs]. Ordinary walking uses `set_actor_place` instead.
    pub(crate) fn note_relocated(&mut self, reference: FormId, cell: Option<FormId>, pos: [f32; 3]) {
        if self.ref_script(reference).is_some() {
            self.moved.insert(reference);
        }
        if reference != FormId::PLAYER_REF {
            self.teleported.insert(reference);
            // Moved away by a script: no talk keeps either side in its package.
            self.package_talks.retain(|a, t| *a != reference && t.target != reference);
            // A script relocating an actor running a Must Complete / Must Reach Location
            // package lets the next choice drop it if it is no longer valid (issue #3041:
            // VERStalkersSouth01 moves the night stalkers to their holding interior and
            // clears StalkersOn without calling EvaluatePackage) [design].
            if let Some(e) = self.extra.get_mut(&reference).filter(|e| e.current_package.is_some()) {
                e.package_relocated = true;
            }
            // A drawn object is redrawn at its destination, as after SetPos.
            if !is_actor_base(self.world.forms, functions::base_of(self, reference).unwrap_or(FormId(0))) {
                self.turned.insert(reference);
            }
        }
        self.emit(EventKind::Moved { reference, cell, pos });
    }

    /// The references a script put somewhere since the last call (MoveTo or a door; see
    /// [`Game::teleported`]).
    pub fn take_teleported(&mut self) -> BTreeSet<FormId> {
        std::mem::take(&mut self.teleported)
    }

    /// Put an actor somewhere without a trace event: the layer that moves actors calls
    /// this as they walk (a script's MoveTo is traced; a step is not).
    pub fn set_actor_place(&mut self, actor: FormId, cell: Option<FormId>, pos: [f32; 3], heading: f32) -> Result<(), String> {
        let s = self.world.get(actor).map_err(|e| e.to_string())?;
        s.cell = cell;
        s.pos = pos;
        s.rot[2] = heading;
        if self.ref_script(actor).is_some() {
            self.moved.insert(actor);
        }
        Ok(())
    }

    /// Why the game's own periodic choice would leave the current package alone, if
    /// it would: the package is Must Complete and has not met its goal, or Must Reach
    /// Location and the actor has not got there (its goal met, or, for a type with no
    /// done state, its location reached: `package_reached`), or it is Continue If PC Near and the player is in the actor's cell
    /// [documented: GECK wiki, Category:Packages flags].
    pub fn package_held(&self, actor: FormId) -> Option<&'static str> {
        let e = self.extra.get(&actor)?;
        let def = self.package_def(&e.current_package?)?;
        if !e.package_goal_met && !e.package_relocated {
            if def.has(flags::MUST_COMPLETE) {
                return Some("must complete");
            }
            // Arriving ends Must Reach Location even for a type whose goal is never met
            // (a Guard package: TrudyRef's gunfight post, issue #6045).
            if def.has(flags::MUST_REACH_LOCATION) && !e.package_reached {
                return Some("must reach location");
            }
        }
        let cell = self.cell_of(actor);
        if def.has(flags::CONTINUE_IF_PC_NEAR) && cell.is_some() && cell == self.cell_of(FormId::PLAYER_REF) {
            return Some("continue if PC near");
        }
        None
    }

    /// The periodic choice the game makes for an actor (about every 10 seconds
    /// [documented: "seem to be", GECK wiki; observed: actors switched 0.4 to 26 real
    /// seconds after a schedule boundary]): choose again unless the current package is
    /// held ([`Game::package_held`]) or a Dialogue package's talk with another actor
    /// holds it ([`Game::in_package_talk`]).
    pub fn update_package(&mut self, actor: FormId) -> Option<FormId> {
        self.finish_package_talks();
        if self.in_package_talk(actor) {
            return self.extra.get(&actor).and_then(|e| e.current_package);
        }
        match self.package_held(actor) {
            Some("continue if PC near") => {
                // Whether the choice wanted another package is what
                // IsContinuingPackagePCNear reads ([`Game::continuing_package_pc_near`]).
                let wants = self.would_choose_another(actor);
                if let Some(e) = self.extra.get_mut(&actor) {
                    e.continuing_pc_near = wants;
                }
            }
            Some(_) => {}
            None => {
                if let Some(e) = self.extra.get_mut(&actor) {
                    e.continuing_pc_near = false;
                }
                let (chosen, refused) = self.select_package_with_refusals(actor);
                if chosen.is_some() {
                    // Its conditions pass again (or it is replaced): failing later is not
                    // its begin script's doing.
                    if let Some(e) = self.extra.get_mut(&actor) {
                        e.package_begun_past = false;
                    }
                }
                let package = chosen.or_else(|| self.begun_past_its_conditions(actor));
                self.note_no_package(actor, package.is_none().then_some(refused));
                self.set_package(actor, package);
            }
        }
        self.extra.get(&actor).and_then(|e| e.current_package)
    }

    /// Whether the package choice would now give `actor` a package other than its current
    /// one ([`Game::would_choose`]).
    fn would_choose_another(&mut self, actor: FormId) -> bool {
        let Some(current) = self.extra.get(&actor).and_then(|e| e.current_package) else { return false };
        self.would_choose(actor) != Some(current)
    }

    /// What the package choice ([`Game::select_package`]) would now give `actor`, without
    /// making the choice: the script package a finished choice would remove is kept.
    fn would_choose(&mut self, actor: FormId) -> Option<FormId> {
        let script = self.extra.get(&actor).and_then(|e| e.script_package);
        let chosen = self.select_package(actor);
        if let Some(e) = self.extra.get_mut(&actor) {
            e.script_package = script;
        }
        chosen
    }

    /// `IsContinuingPackagePCNear`: the actor wants another package but its current
    /// one, flagged Continue If PC Near, holds it because the player is in its cell
    /// [documented: GECK wiki IsContinuingPackagePCNear, "the actor wants to switch to
    /// a new package but can't because the player is in the same cell"]. "Wants" is
    /// what the last periodic choice or schedule duration end found
    /// (`RefExtra::continuing_pc_near`), read with the hold as it is now, so the
    /// player leaving the cell reads 0 at once [hypothesis: whether the original
    /// latches the wish at its periodic choice or checks it at each call is not known;
    /// issue #7376].
    pub fn continuing_package_pc_near(&self, actor: FormId) -> bool {
        self.extra.get(&actor).is_some_and(|e| e.continuing_pc_near) && self.package_held(actor) == Some("continue if PC near")
    }

    /// The actors scripts created at run time (PlaceAtMe of an NPC_, CREA or leveled
    /// actor list) that are still in the world: they take part in the AI, detection and
    /// combat as placed actors do.
    pub fn created_actors(&self) -> Vec<FormId> {
        let forms = self.world.forms;
        self.world.created().filter(|(_, s)| !s.deleted() && is_actor_base(forms, s.base)).map(|(id, _)| id).collect()
    }

    /// Placed actors whose packages the periodic choice covers: those in loaded cells
    /// and those that already run a package, but for unloaded ones flagged No Low Level
    /// Processing [hypothesis: the game goes on choosing for
    /// actors it has started; observed: actors in unloaded interiors changed package at
    /// their schedule, together, ai-observer.md §7].
    pub fn package_actors(&self) -> BTreeSet<FormId> {
        let placed = self.world.placed;
        let is_actor = |r: &FormId| placed.get(*r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
        let mut out: BTreeSet<FormId> = BTreeSet::new();
        for c in &self.loaded_cells {
            out.extend(placed.by_cell.get(c).into_iter().flatten().filter(|r| is_actor(r)));
        }
        out.extend(self.moved_in(&self.loaded_cells).into_iter().filter(is_actor));
        // Actors scripts created (PlaceAtMe) choose packages as placed ones do: those
        // in the loaded cells, from the world's index by cell rather than every
        // reference ever created (`Game::created_actors`, deleted ones included; #1992).
        let forms = self.world.forms;
        let mut here = Vec::new();
        for &c in &self.loaded_cells {
            self.world.changed_in_cell(c, &mut here);
        }
        out.extend(here.into_iter().filter(|&r| {
            r >= FormId::FIRST_DYNAMIC && self.world.peek(r).is_some_and(|s| !s.deleted() && is_actor_base(forms, s.base))
        }));
        out.retain(|r| self.cell_of(*r).is_some_and(|c| self.loaded_cells.contains(&c)));
        // A created actor that runs a package stays covered once its cell unloads, as a
        // placed one does (#7046). Unloaded actors flagged No Low Level Processing are
        // left out until their cell loads (`Game::unloaded_without_low_level`, #7417).
        let runs = |r: &FormId| is_actor(r) || (*r >= FormId::FIRST_DYNAMIC && self.world.peek(*r).is_some_and(|s| !s.deleted() && is_actor_base(forms, s.base)));
        out.extend(self.running_package_actors(runs).into_iter().filter(|r| !self.unloaded_without_low_level(*r)));
        out
    }

    /// The placed actors running a package (`RefExtra::current_package`), loaded or not:
    /// from the lazy `ExtraIndex` and the writes it has not taken yet, not a walk over
    /// every reference a playthrough touched (#1992) [design].
    fn running_package_actors(&self, is_actor: impl Fn(&FormId) -> bool) -> Vec<FormId> {
        if self.extra.index.initialized {
            // The index is exact for every reference but those written since it was
            // last brought up to date: only those are read again.
            let dirty = self.extra.dirty_refs();
            let mut out: Vec<FormId> = self.extra.index.packaged.iter().copied().filter(|r| !dirty.contains(r) && is_actor(r)).collect();
            out.extend(dirty.iter().copied().filter(|r| is_actor(r) && self.extra.get(r).is_some_and(|e| e.current_package.is_some())));
            out
        } else {
            self.extra.iter().filter(|(r, e)| e.current_package.is_some() && is_actor(r)).map(|(r, _)| *r).collect()
        }
    }

    /// What bears on `actor`'s package choice besides its packages, in words for a log
    /// (#9863): what keeps it from choosing or from carrying its package out, and when the
    /// periodic choice has it next (a time past means that the choice passes it over).
    pub fn package_choice_state(&self, actor: FormId) -> String {
        let e = self.extra.get(&actor);
        let mut out: Vec<String> = [
            (!self.present(actor), "disabled or deleted"),
            (self.is_dead(actor), "dead"),
            (self.ai_off(actor), "its AI off"),
            (e.is_some_and(|e| e.out_cold()), "unconscious"),
            (e.is_some_and(|e| e.restrained), "restrained"),
            (self.awareness.state(actor).in_combat(), "in combat"),
            (!self.cell_of(actor).is_some_and(|c| self.loaded_cells.contains(&c)), "its cell not loaded"),
        ]
        .into_iter()
        .filter(|w| w.0)
        .map(|w| w.1.to_string())
        .collect();
        out.push(match e.and_then(|e| e.package_due) {
            Some(due) => format!("next choice in {:.0} s", due - self.time),
            None => "no periodic choice yet".into(),
        });
        out.join(", ")
    }

    /// Every actor the periodic choice covers chooses now, as at its turn
    /// ([`Game::update_package`]), with the packages' begin, end and change scripts; its
    /// turns in the interval stay as they were. For game time that passes while a menu
    /// holds the game (an hour of a wait or a sleep): the periodic choice goes by
    /// [`Game::time`], which stands still there. [engineering choice: what the original's
    /// actors do while the player waits is not described by any source read;
    /// docs/spec-notes/wait-menu.md §7.]
    pub fn choose_packages_now(&mut self) {
        if !self.runs_packages() {
            return;
        }
        self.end_timed_packages();
        for a in self.package_actors() {
            if self.present(a) && !self.extra.get(&a).is_some_and(|e| e.dead) && !self.ai_off(a) {
                self.update_package(a);
            }
        }
    }

    /// The periodic package choice, from [`Game::tick`]: every actor chooses when it is
    /// first seen and then every `package_interval` seconds. Actors do not all choose
    /// in the same frame: each has a fixed phase within the interval, from its FormID
    /// [our choice; observed: switch delays after a boundary are spread, not equal].
    pub(crate) fn tick_packages(&mut self) {
        let Some(interval) = self.cfg.package_interval.filter(|i| *i > 0.0) else { return };
        self.end_timed_packages();
        if self.time < self.package_scan_due {
            return;
        }
        let now = self.time;
        let mut next = now + interval;
        for a in self.package_actors() {
            if !self.present(a) || self.extra.get(&a).is_some_and(|e| e.dead) || self.ai_off(a) {
                continue;
            }
            // An actor walking into a loaded cell for the first time dresses as one loaded
            // there (`Game::outfit_loaded_actors`).
            let _ = self.world.outfit(a);
            self.maybe_apply_npc_weapon_mods(a);
            let due = match self.extra.get(&a).and_then(|e| e.package_due) {
                Some(d) => d,
                None => {
                    // First sight: choose now, then keep to the actor's phase.
                    let phase = (a.0.wrapping_mul(2_654_435_761) >> 22) as f64 / 1024.0;
                    self.update_package(a);
                    now + interval * phase
                }
            };
            let due = if now >= due {
                self.update_package(a);
                // Doors kept locked or unlocked while the actor is at the package's location.
                if let Some(p) = self.extra.get(&a).and_then(|e| e.current_package) {
                    self.package_location_doors(a, p);
                }
                due + interval * ((now - due) / interval).floor().max(0.0) + interval
            } else {
                due
            };
            self.extra.entry(a).or_default().package_due = Some(due);
            next = next.min(due);
        }
        self.package_scan_due = next.max(now + SCAN_STEP);
    }
}

/// Whether `base` is an actor base: an NPC_, a CREA, or a leveled list of them (LVLN,
/// LVLC), whose placed reference stands for one of its entries (`crate::templates`).
pub fn is_actor_base(forms: &fnv_sim::FormStore, base: FormId) -> bool {
    matches!(forms.sig(base), Some(s) if [b"NPC_", b"CREA", b"LVLN", b"LVLC"].contains(&&s))
}
