//! A co-op guest's doctor [design: the heal and the rad removal a guest pays for apply to the guest, not to nothing or to the host]. The services a guest buys
//! act on the guest, the player in the dialogue, and are its own.
//!
//! **How the masters' doctors work** [observed: FalloutNV.esm's script records]:
//! - Rad removal: the line's result script sets stage 30 of the doctors' quest VDoctors
//!   and takes the player's caps (INFO 0x000CE87F); that stage's result script clears
//!   the player's radiation (QUST 0x000CE959 stage 30).
//! - Healing and the addiction cure: the line's result script sets the doctor's own
//!   Variable01 (1 heals, 2 cures) and takes the player's caps (INFO 0x000CE882). The
//!   doctor's object script then holds the player's controls, fades the screen and, 8 s
//!   later (10 s for the cure), sets the quest's stage 10 (whose result restores the
//!   player's health) or 20 (the addictions' spells removed) and moves Variable01 on to
//!   3 (SCPT 0x0013A7F6, and a dozen alike).
//!
//! **Why a guest got nothing.** A guest was offered only lines that trade, deal Caravan,
//! exchange chips or call ResetHealth themselves; and a replication guest's game runs no
//! world reference's script (`Game::world_logic_off`), so a doctor's Variable01 set in
//! the guest's game set nothing going there, and the host's doctor never heard of it.
//!
//! **What a guest does now** [design]:
//! - It is offered a doctor's service lines ([`Services::lines`]), decided by what a line
//!   does, not by the quest that holds it: its scripts only set a stage of a doctor quest
//!   ([`Services::quests`]), or, said by a doctor ([`Services::doctors`]), set the
//!   speaker's actor value or give the player a perk (an implant); they take the payment,
//!   may hold the controls and start the procedure's timer ([`Services::procedures`]) and
//!   write their talk's own state ([`Services::talk_state`]). A clinic's doctor keeps her
//!   heal and implants under her own talk quest (Doctor Usanagi, NPC_ 0x000EC7A3,
//!   vDialogueMedicalClinic QUST 0x001474CB).
//! - A timer quest the line started runs in the guest's game (`Game::guest_own_quests`):
//!   it gives the guest's controls back when the procedure is over.
//! - The line's scripts run in the guest's own game as before: `player` there is the
//!   guest's character, so the guest pays and the stage's result acts on it.
//! - The doctor's object script then runs in the guest's game for [`DOCTOR_RUN`] seconds
//!   (`Game::guest_own_refs`), as the original runs it for the player who paid: the fade,
//!   the controls, and the stage that heals or cures the guest. The host's doctor is not
//!   told; the host's game is untouched.
//! - What these scripts change of the guest's items and spells is the guest's own, not
//!   the host's story (`crate::coop_story`): the caps it paid stay paid and a cure stays
//!   cured in its own save (`Game::guest_service`). So do a cashier's chips.

use crate::data::{GameData, UnitId};
use crate::game::Game;
use fnv_script::ir::{Arg, Call, Expr, RefIndex, Stmt, Token, VarRef, VarSlot, XExpr};
use fnv_script::unit::RefSlot;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

const SET_STAGE: u16 = 0x1039;
const RESET_HEALTH: u16 = 0x1150;
const RESTORE_AV: u16 = 0x1182;
const REMOVE_SPELL: u16 = 0x101D;
const SHOW_MESSAGE: u16 = 0x1059;
const SET_AV: u16 = 0x100F;
const REMOVE_ITEM: u16 = 0x1052;
const ADD_PERK: u16 = 0x1176;
const DISABLE_PLAYER_CONTROLS: u16 = 0x1061;
const ENABLE_PLAYER_CONTROLS: u16 = 0x1060;
const START_QUEST: u16 = 0x1036;
const STOP_QUEST: u16 = 0x1037;
const GET_SECONDS_PASSED: u16 = 0x100C;
const APPLY_IMAGESPACE_MODIFIER: u16 = 0x1191;
const IS_IMAGESPACE_ACTIVE: u16 = 0x1232;
const ACTIVATE: u16 = 0x100D;
const EVALUATE_PACKAGE: u16 = 0x105E;
const REMOVE_ALL_TYPED_ITEMS: u16 = 0x1249;
const REMOVE_ALL_ITEMS: u16 = 0x10AD;
const GET_AV: u16 = 0x100E;
const IS_ACTION_REF: u16 = 0x1069;
const GET_DISABLED: u16 = 0x1023;
const GET_IN_CELL: u16 = 0x1043;
const GET_EQUIPPED: u16 = 0x10B6;
const SEND_TRESPASS_ALARM: u16 = 0x115C;
const IS_WEAPON_OUT: u16 = 0x1065;
const GET_WEAPON_ANIM_TYPE: u16 = 0x106C;

/// How long a doctor's script runs in a guest's game after the guest's line: its
/// procedures take 8 s and 10 s and wait for the fade's end [observed: `fnvtool esm decode` of SCPT
/// 0x0013A7F6, its timers], with room to spare [design].
pub const DOCTOR_RUN: f32 = 30.0;

/// How long a control panel's script runs in a guest's game after the guest's own
/// activation: the animation of its handle ends, then the panel activates its door
/// [design: room for a panel's handle animation, a few seconds in the original game].
pub const PANEL_RUN: f32 = 10.0;
/// Seconds a guest's game runs the script of a campfire or a workbench it used, counted while
/// no box or menu is open: the guest's pick comes after the box, the menu stays its own [design].
pub const MENU_RUN: f32 = 60.0;

/// The masters' (and any mod's) doctors, found once from the data.
#[derive(Debug, Default)]
pub struct Services {
    /// Quests with no objectives whose stages only see to the player: heal it, restore
    /// its values, remove its spells (VDoctors 0x000CE959, Doctors 0x000963D4,
    /// 0x0015F0C0).
    pub quests: BTreeSet<FormId>,
    /// Object scripts that set a stage of one of [`Services::quests`].
    pub scripts: BTreeSet<FormId>,
    /// The base forms running one of [`Services::scripts`].
    pub doctors: BTreeSet<FormId>,
    /// Quests with no stages and no objectives whose script only waits, fades the screen and
    /// gives the player's controls back, then stops its own quest: the timer a doctor's line
    /// starts for the time the procedure takes (ImplantTimerQuest 0x00176ACB).
    pub procedures: BTreeSet<FormId>,
    /// Quests with no stages and no objectives whose script runs nothing (only variables): where a
    /// speaker's talk keeps what was said and bought (vDialogueMedicalClinic 0x001474CB, its
    /// implant count). Writing their variables moves no story.
    pub talk_state: BTreeSet<FormId>,
    /// Object scripts of a checkpoint: they put the player's items of a type into a container
    /// and give them back from it (`RemoveAllTypedItems` on the player, the container's
    /// `RemoveAllItems`), and write no quest but a talk's own state ([`Services::talk_state`]): a
    /// Strip casino's weapon check (the Tops' frisking triggers, SCPT 0x001287E2 and 0x001287E3).
    pub checkpoints: BTreeSet<FormId>,
    /// Quests with no stages and no objectives whose script only watches the player's weapon and
    /// sends a trespass alarm: a casino's security once the player is checked (VTopsSecurity
    /// 0x001292AC, SCPT 0x00129292). Starting one moves no story.
    pub watches: BTreeSet<FormId>,
    /// The lines a guest may buy a doctor's service with, or be checked at a casino's door with.
    pub lines: BTreeSet<FormId>,
}

/// The quests a unit's `set` statements write a variable of.
fn quests_written(data: &GameData, u: UnitId) -> Vec<FormId> {
    let c = data.unit(u);
    let mut out = Vec::new();
    c.program.walk(&mut |st| {
        if let Stmt::Set { target, .. } = st {
            if let Some(RefSlot::Form(f)) = target.on.and_then(|r| c.unit.slot(r)) {
                if data.is_quest(FormId(f)) {
                    out.push(FormId(f));
                }
            }
        }
    });
    out
}

/// The references a unit's `Activate` statements run on (`None`: one runs on a reference held
/// in a variable, or on none, and what it activates cannot be told).
fn activated(data: &GameData, u: UnitId) -> Option<Vec<FormId>> {
    let c = data.unit(u);
    let mut out = Vec::new();
    let mut known = true;
    c.program.walk(&mut |st| {
        if let Stmt::Call { call } = st {
            if call.opcode == ACTIVATE {
                match call.on.and_then(|r| c.unit.slot(r)) {
                    Some(RefSlot::Form(f)) => out.push(FormId(f)),
                    _ => known = false,
                }
            }
        }
    });
    known.then_some(out)
}

fn calls(data: &GameData, u: UnitId) -> BTreeMap<u16, u64> {
    let mut n = BTreeMap::new();
    crate::intro::calls(&data.unit(u).program, &mut n);
    n
}

/// The quests a unit's reference list names.
pub(crate) fn quests_named(data: &GameData, u: UnitId) -> Vec<FormId> {
    data.unit(u)
        .unit
        .refs
        .iter()
        .filter_map(|r| match r {
            RefSlot::Form(f) if data.is_quest(FormId(*f)) => Some(FormId(*f)),
            _ => None,
        })
        .collect()
}

/// What a walk of a script's statements found: every reference list entry it uses (a call's
/// target and arguments, an expression's references and variables' owners, an assignment's
/// target) and whether some part could not be read.
#[derive(Default)]
struct Named {
    refs: Vec<RefIndex>,
    unread: bool,
}

impl Named {
    fn var(&mut self, v: &VarRef) {
        self.refs.extend(v.on);
        if let VarSlot::Global { global } = v.var {
            self.refs.push(global);
        }
    }
    fn arg(&mut self, a: &Arg) {
        match a {
            Arg::Ref(r) => self.refs.push(*r),
            Arg::Var(v) => self.var(v),
            Arg::FormatVars(v) => v.iter().for_each(|a| self.arg(a)),
            Arg::Raw(_) => self.unread = true,
            _ => {}
        }
    }
    fn call(&mut self, c: &Call) {
        self.refs.extend(c.on);
        c.args.iter().for_each(|a| self.arg(a));
    }
    fn expr(&mut self, e: &Expr) {
        for t in &e.0 {
            match t {
                Token::Ref { r } => self.refs.push(*r),
                Token::Var { var } => self.var(var),
                Token::Call { call } => self.call(call),
                Token::X { e } => self.x(e),
                Token::Raw { .. } => self.unread = true,
                Token::Num { .. } | Token::Op { .. } => {}
            }
        }
    }
    fn x(&mut self, e: &XExpr) {
        match e {
            XExpr::Var { var, .. } => self.var(var),
            XExpr::Ref { r } => self.refs.push(*r),
            XExpr::Call { call } => {
                if let Some(on) = &call.on {
                    self.x(on);
                }
                call.args.iter().for_each(|a| self.x(a));
            }
            XExpr::Unary { e, .. } => self.x(e),
            XExpr::Binary { l, r, .. } => {
                self.x(l);
                self.x(r);
            }
            XExpr::Member { l, .. } => self.x(l),
            XExpr::Assign { target, value, .. } => {
                self.x(target);
                self.x(value);
            }
            XExpr::Lambda { params, body, value, .. } => {
                params.iter().for_each(|v| self.var(v));
                self.stmts(body);
                if let Some(v) = value {
                    self.x(v);
                }
            }
            XExpr::Num { .. } | XExpr::Str { .. } | XExpr::Enum { .. } | XExpr::Axis { .. } => {}
        }
    }
    fn stmts(&mut self, body: &[Stmt]) {
        for st in body {
            match st {
                Stmt::Set { target, expr } => {
                    self.var(target);
                    self.expr(expr);
                }
                Stmt::If { arms, otherwise } => {
                    for a in arms {
                        self.expr(&a.cond);
                        self.stmts(&a.body);
                    }
                    if let Some(o) = otherwise {
                        self.stmts(o);
                    }
                }
                Stmt::Call { call } => self.call(call),
                Stmt::Unmatched { cond, .. } => {
                    if let Some(c) = cond {
                        self.expr(c);
                    }
                }
                Stmt::Let { expr } | Stmt::Eval { expr } | Stmt::GoToExpr { expr } => self.x(expr),
                Stmt::While { cond, body } => {
                    self.x(cond);
                    self.stmts(body);
                }
                Stmt::ForEach { head, body } => {
                    self.x(&head.var);
                    self.x(&head.source);
                    self.stmts(body);
                }
                Stmt::Raw { .. } => self.unread = true,
                Stmt::Return | Stmt::Label { .. } | Stmt::GoTo { .. } | Stmt::Break | Stmt::Continue => {}
            }
        }
    }
}

/// The quests a unit's GameMode blocks name (a call's target or argument, an expression's
/// reference, a variable of a quest's script read or written): the only blocks of a doctor's script
/// that run in a guest's game (`Game::guest_own_refs`), so a quest named in its OnHit, OnDeath or
/// other blocks (a doctor's own story) is not the procedure's [design]. `None` when a part of
/// those blocks cannot be read (an undecoded statement or parameter) or names a reference held in
/// a variable: the script then is no doctor's.
pub fn game_mode_quests_named(data: &GameData, u: UnitId) -> Option<Vec<FormId>> {
    let c = data.unit(u);
    let mut n = Named::default();
    for b in c.program.blocks.iter().filter(|b| b.event == crate::game::event::GAME_MODE) {
        n.stmts(&b.body);
    }
    if n.unread {
        return None;
    }
    let mut out = Vec::new();
    for r in n.refs {
        match c.unit.slot(r) {
            Some(RefSlot::Form(f)) if data.is_quest(FormId(f)) => out.push(FormId(f)),
            Some(RefSlot::Local(_)) => return None,
            _ => {}
        }
    }
    Some(out)
}

/// The quests a unit's StartQuest statements start (a result script's body and its blocks, also
/// inside an `if`). `None` when one starts a quest held in a variable, or names no quest the
/// unit's list holds: what it starts cannot be told.
fn quests_started(data: &GameData, u: UnitId) -> Option<Vec<FormId>> {
    let c = data.unit(u);
    let mut out = Vec::new();
    let mut known = true;
    c.program.walk(&mut |st| {
        if let Stmt::Call { call } = st {
            if call.opcode == START_QUEST {
                match call.args.first().and_then(|a| if let Arg::Ref(r) = a { c.unit.slot(*r) } else { None }) {
                    Some(RefSlot::Form(f)) => out.push(FormId(f)),
                    _ => known = false,
                }
            }
        }
    });
    known.then_some(out)
}

/// Find the doctors (module notes).
///
/// `ref_script` gives a placed reference's object script (a line's `Activate` names the
/// reference, not its base).
pub fn services(data: &GameData, ref_script: &dyn Fn(FormId) -> Option<FormId>) -> Services {
    let cares = [RESET_HEALTH, RESTORE_AV, REMOVE_SPELL];
    let quests: BTreeSet<FormId> = data
        .quests
        .iter()
        .filter(|(_, d)| d.objectives.is_empty())
        .filter(|(_, d)| {
            let units: Vec<UnitId> = d.stages.values().flatten().filter_map(|e| e.unit).collect();
            let all: Vec<BTreeMap<u16, u64>> = units.iter().map(|&u| calls(data, u)).collect();
            !all.is_empty()
                && all.iter().any(|c| c.keys().any(|k| cares.contains(k)))
                && all.iter().all(|c| c.keys().all(|k| cares.contains(k) || *k == SHOW_MESSAGE))
        })
        .map(|(q, _)| *q)
        .collect();
    let scripts: BTreeSet<FormId> = data
        .scripts
        .iter()
        .filter(|(_, &u)| data.units[u].is_enabled())
        .filter(|(_, &u)| {
            // Its procedure (the GameMode blocks, the only ones a guest's game runs) names
            // only doctors' quests: a procedure that also reads or moves a story quest is
            // the host's story. A quest named in its other blocks (a doctor with a story of
            // his own, such as the first town's) does not make it one [design].
            let Some(named) = game_mode_quests_named(data, u) else { return false };
            calls(data, u).contains_key(&SET_STAGE) && named.iter().any(|q| quests.contains(q)) && named.iter().all(|q| quests.contains(q))
        })
        .map(|(s, _)| *s)
        .collect();
    let doctors: BTreeSet<FormId> = data.form_script.iter().filter(|(_, s)| scripts.contains(s)).map(|(b, _)| *b).collect();
    // A quest of no story: no stages, no objectives. Its script decides what it is.
    let storyless = |d: &crate::quest::QuestDef| d.stages.is_empty() && d.objectives.is_empty();
    let script_of = |d: &crate::quest::QuestDef| d.script.and_then(|s| data.scripts.get(&s).copied()).filter(|&u| data.units[u].is_enabled());
    let procedures: BTreeSet<FormId> = data
        .quests
        .iter()
        .filter(|(_, d)| storyless(d))
        .filter(|(q, d)| {
            let Some(u) = script_of(d) else { return false };
            let timer = [GET_SECONDS_PASSED, APPLY_IMAGESPACE_MODIFIER, IS_IMAGESPACE_ACTIVE, ENABLE_PLAYER_CONTROLS, DISABLE_PLAYER_CONTROLS, STOP_QUEST];
            let n = calls(data, u);
            n.contains_key(&ENABLE_PLAYER_CONTROLS) && n.keys().all(|k| timer.contains(k)) && quests_named(data, u).iter().all(|o| o == *q)
        })
        .map(|(q, _)| *q)
        .collect();
    let talk_state: BTreeSet<FormId> = data
        .quests
        .iter()
        .filter(|(_, d)| storyless(d) && script_of(d).is_some_and(|u| data.unit(u).program.blocks.is_empty() && data.unit(u).program.top.is_empty()))
        .map(|(q, _)| *q)
        .collect();
    // A checkpoint's script: it reads what it likes (the followers' flags, the player's Sneak),
    // and writes only its talk's own state.
    let checkpoints: BTreeSet<FormId> = data
        .scripts
        .iter()
        .filter(|(_, &u)| data.units[u].is_enabled())
        .filter(|(_, &u)| {
            let check = [REMOVE_ALL_TYPED_ITEMS, REMOVE_ALL_ITEMS, EVALUATE_PACKAGE, GET_AV, IS_ACTION_REF, GET_DISABLED];
            let n = calls(data, u);
            n.contains_key(&REMOVE_ALL_TYPED_ITEMS) && n.contains_key(&REMOVE_ALL_ITEMS) && n.keys().all(|k| check.contains(k)) && quests_written(data, u).iter().all(|q| talk_state.contains(q))
        })
        .map(|(s, _)| *s)
        .collect();
    let watches: BTreeSet<FormId> = data
        .quests
        .iter()
        .filter(|(_, d)| storyless(d))
        .filter(|(_, d)| {
            let Some(u) = script_of(d) else { return false };
            let watch = [GET_IN_CELL, IS_WEAPON_OUT, GET_WEAPON_ANIM_TYPE, GET_EQUIPPED, SEND_TRESPASS_ALARM];
            let n = calls(data, u);
            n.contains_key(&SEND_TRESPASS_ALARM) && n.keys().all(|k| watch.contains(k)) && quests_named(data, u).is_empty()
        })
        .map(|(q, _)| *q)
        .collect();
    let lines = data
        .infos
        .iter()
        .filter(|(_, d)| {
            let units: Vec<UnitId> = d.begin.into_iter().chain(d.end).collect();
            if units.is_empty() {
                return false;
            }
            let mut n: BTreeMap<u16, u64> = BTreeMap::new();
            let mut named = Vec::new();
            let mut started = Vec::new();
            for &u in &units {
                for (k, c) in calls(data, u) {
                    *n.entry(k).or_default() += c;
                }
                named.extend(quests_named(data, u));
                let Some(s) = quests_started(data, u) else { return false };
                started.extend(s);
            }
            // The only quest it may start is a procedure's timer: starting any other (a talk
            // quest's topics, a story) is the host's. Every StartQuest is one of those read.
            if n.get(&START_QUEST).copied().unwrap_or(0) != started.len() as u64 || !started.iter().all(|q| procedures.contains(q) || watches.contains(q)) {
                return false;
            }
            // A casino's weapon check [design: judged by what it does, as a doctor's line]: it
            // activates a checkpoint ([`Services::checkpoints`]), turns the speaker to its next
            // package, holds the controls a moment, starts the casino's watch
            // ([`Services::watches`]) and writes only its talk's own state (the Tops greeter's
            // INFO 0x00128585, 0x0012857F, 0x0016230D).
            let mut targets = Vec::new();
            for &u in &units {
                let Some(t) = activated(data, u) else { return false };
                targets.extend(t);
            }
            let check = [ACTIVATE, EVALUATE_PACKAGE, DISABLE_PLAYER_CONTROLS, ENABLE_PLAYER_CONTROLS, START_QUEST];
            if !targets.is_empty() {
                let written: Vec<FormId> = units.iter().flat_map(|&u| quests_written(data, u)).collect();
                return n.keys().all(|k| check.contains(k))
                    && targets.iter().all(|&t| ref_script(t).is_some_and(|s| checkpoints.contains(&s)))
                    && written.iter().all(|q| talk_state.contains(q))
                    && named.iter().all(|q| talk_state.contains(q) || watches.contains(q));
            }
            // What the line does decides it, not the quest that holds it [design: a clinic's doctor
            // keeps her heal and implants under her own talk quest]: it takes the payment, sets a
            // doctor quest's stage or the doctor's actor value, gives the player a perk (an implant),
            // holds the controls and starts the procedure's timer ([`Services::procedures`]), and
            // writes only its talk's own state ([`Services::talk_state`]).
            let does = [SET_STAGE, SET_AV, REMOVE_ITEM, ADD_PERK, DISABLE_PLAYER_CONTROLS, START_QUEST];
            let only = n.keys().all(|k| does.contains(k));
            let named_ok = named.iter().all(|q| quests.contains(q) || procedures.contains(q) || talk_state.contains(q));
            let stage = n.contains_key(&SET_STAGE) && named.iter().any(|q| quests.contains(q));
            let doctor = (n.contains_key(&SET_AV) || n.contains_key(&ADD_PERK)) && crate::coverage::line_actor(data, d).is_some_and(|a| doctors.contains(&a));
            only && named_ok && (stage || doctor)
        })
        .map(|(i, _)| *i)
        .collect();
    Services { quests, scripts, doctors, procedures, talk_state, checkpoints, watches, lines }
}

/// The actor a line belongs to (`crate::coverage::line_actor`): its fixed speaker, else
/// its own GetIsID condition's.
pub fn line_speaker(data: &GameData, info: &crate::data::InfoDef) -> Option<FormId> {
    crate::coverage::line_actor(data, info)
}

impl Game<'_> {
    /// The doctors of the load order ([`services`]), found once.
    pub fn coop_services(&self) -> &Services {
        self.coop_services.get_or_init(|| {
            let data = self.data;
            let placed = &self.world.placed;
            services(data, &|r| placed.get(r).and_then(|p| data.form_script.get(&p.base).copied()))
        })
    }

    /// Run a dialogue line's result script `unit`, said by `actor`. In a co-op guest's
    /// game it is the guest's own doing (`Game::guest_service`), and a doctor's script it
    /// sets going runs here ([`Game::guest_own_refs`]).
    pub fn run_info_result(&mut self, actor: FormId, unit: UnitId, quest: Option<FormId>) {
        let guest = self.coop_guest;
        if guest {
            self.guest_service += 1;
        }
        let idle: Vec<FormId> = if guest { self.coop_services().procedures.iter().copied().filter(|q| !self.quests.get(q).is_some_and(|s| s.running)).collect() } else { Vec::new() };
        self.run_result(unit, crate::game::RunCtx { self_ref: Some(actor), action_ref: None, quest });
        if guest {
            self.guest_service -= 1;
            // A procedure's timer the line started runs here, in the guest's own game: it gives the
            // guest's controls back when the fade is over (`Game::guest_own_quests`).
            let running = |g: &Self, q: &FormId| g.quests.get(q).is_some_and(|s| s.running);
            let done: Vec<FormId> = self.guest_own_quests.iter().copied().filter(|q| !running(self, q)).collect();
            for q in done {
                self.guest_own_quest(q, false);
            }
            let started: Vec<FormId> = idle.into_iter().filter(|q| running(self, q)).collect();
            for q in started {
                if self.guest_own_quest(q, true) {
                    tracing::info!("co-op: this guest's line started {}, a procedure's timer: it runs here", self.data.name(q));
                }
            }
            let script = self.ref_script(actor);
            if script.is_some_and(|s| self.coop_services().scripts.contains(&s)) && !self.guest_own_refs.contains_key(&actor) {
                tracing::info!("co-op: this guest's line set {}'s doctor script going: it runs here for {DOCTOR_RUN} s", self.data.name(actor));
                self.guest_own_refs.insert(actor, DOCTOR_RUN);
            }
        }
    }

    /// A co-op guest's own hand activation of `target` ran its OnActivate block here. A
    /// control panel whose GameMode block then activates the reference it is linked to,
    /// with the player (`Compiled::game_mode_activates_link_with_player`), has its script
    /// run here for [`PANEL_RUN`] seconds ([`Game::guest_own_refs`]): a guest's game runs
    /// no world reference's script, so the panel never got to open its door for the
    /// guest (Vault 3, V03ControlPodScript, ACTI 0x000F2DF8). Chosen from the script's
    /// program, never by name. Does nothing outside a co-op guest's game.
    pub(crate) fn guest_panel_activated(&mut self, target: FormId) {
        if !self.coop_guest {
            return;
        }
        let Some(script) = self.ref_script(target) else { return };
        let menu = self.party_own_menu_script(script);
        if !menu && !self.data.script(script).is_some_and(|u| u.game_mode_activates_link_with_player()) {
            return;
        }
        let run = if menu { MENU_RUN } else { PANEL_RUN };
        tracing::info!("co-op: this guest set {}'s script going: it runs here for {run} s", self.data.name(target));
        self.guest_own_refs.insert(target, run);
    }

    /// A guest's: the references of [`Game::guest_own_refs`] whose scripts run this frame,
    /// their time counted down by `dt` (gone when it runs out).
    pub(crate) fn guest_own_refs_due(&mut self, dt: f64) -> Vec<FormId> {
        if !self.coop_guest {
            self.guest_own_refs.clear();
            return Vec::new();
        }
        // A doctor the host's fight has killed sees to nobody: its script goes back to the
        // host's world and its story.
        let dead: Vec<FormId> = self.guest_own_refs.keys().copied().filter(|&r| self.is_dead(r)).collect();
        for r in dead {
            self.guest_own_refs.remove(&r);
        }
        // The time does not run while the guest has a box or a menu open: it reads the box's
        // button, or browses a station's menu, for as long as it likes.
        let waiting = self.message_box.is_some() || !self.boxes.is_empty() || self.menu.is_some();
        self.guest_own_refs.retain(|_, left| {
            if !waiting {
                *left -= dt as f32;
            }
            *left > 0.0
        });
        self.guest_own_refs.keys().copied().filter(|&r| self.present(r)).collect()
    }
}

#[cfg(test)]
mod named_tests {
    use super::*;
    use fnv_script::ir::{Arm, VarLetter, XAssign};

    fn local(on: Option<u16>) -> VarRef {
        VarRef { on: on.map(RefIndex), var: VarSlot::Local { index: 1, letter: VarLetter::Short } }
    }
    fn found(body: &[Stmt]) -> (Vec<u16>, bool) {
        let mut n = Named::default();
        n.stmts(body);
        (n.refs.iter().map(|r| r.0).collect(), n.unread)
    }

    /// A story quest's variable written in a GameMode block (`set StoryQ.var to 1`) is named.
    #[test]
    fn a_quest_variable_written_is_named() {
        let set = Stmt::Set { target: local(Some(7)), expr: Expr(Vec::new()) };
        assert_eq!(found(std::slice::from_ref(&set)).0, vec![7]);
        let nested = Stmt::If { arms: vec![Arm { cond: Expr(Vec::new()), body: vec![set] }], otherwise: None };
        assert_eq!(found(&[nested]).0, vec![7]);
    }

    /// So are a quest's variable read, and the quests in an extended expression's places.
    #[test]
    fn a_quest_variable_read_or_in_an_extended_expression_is_named() {
        let read = Expr(vec![Token::Var { var: local(Some(3)) }]);
        assert_eq!(found(&[Stmt::Set { target: local(None), expr: read }]).0, vec![3]);
        let arg = Call { on: None, opcode: 0x1039, has_params: true, args: vec![Arg::Var(local(Some(4)))] };
        assert_eq!(found(&[Stmt::Call { call: arg }]).0, vec![4]);
        let x = XExpr::Assign { op: XAssign::Set, target: Box::new(XExpr::Var { var: local(Some(5)), form: false }), value: Box::new(XExpr::Ref { r: RefIndex(6) }) };
        assert_eq!(found(&[Stmt::Let { expr: x.clone() }]).0, vec![5, 6]);
        assert_eq!(found(&[Stmt::While { cond: x.clone(), body: Vec::new() }]).0, vec![5, 6]);
        assert_eq!(found(&[Stmt::Eval { expr: x }]).0, vec![5, 6]);
    }

    /// A statement the decoder could not explain cannot be judged: the script is no doctor's.
    #[test]
    fn a_raw_statement_is_unread() {
        assert!(found(&[Stmt::Raw { opcode: 0x1234, body: vec![1] }]).1);
        let nested = Stmt::If { arms: vec![Arm { cond: Expr(Vec::new()), body: vec![Stmt::Raw { opcode: 1, body: Vec::new() }] }], otherwise: None };
        assert!(found(&[nested]).1);
    }
}
