//! NPCs at scripted doors (docs/spec-notes/doors.md §5): an actor the AI walks through
//! a door whose script has an OnActivate block runs that block first, with itself as the
//! action reference, and goes through only if the block activates the door for it.
//!
//! - **The block runs for NPCs.** The original fires the activation event for NPCs that
//!   open doors, in unloaded cells too [observed: xNVSE OnActivate events naming NPCs at
//!   HVLevel1To2Door and vCCHQDoor, script-function-coverage.md §3.3]; the shipped door
//!   scripts are written for it: of the 214 scripted doors in the ten masters, 111 have
//!   a block that activates the door for whoever is not the player and VHDExteriorLadder
//!   moves an NPC to the ladder's linked marker itself [observed: the door survey,
//!   doors.md §5.1]; the GECK
//!   wiki's own IsActionRef example refuses the player and calls `Activate` for anyone
//!   else [documented: GECK wiki IsActionRef].
//! - **The extender hears every attempt, before the block.** Its OnActivate event
//!   (target the door, action reference the actor) "Runs BEFORE the OnActivate block
//!   occurs. Runs even if activation will be prevented" [documented: GECK wiki NVSE Event
//!   Handling, OnActivate row]; so it is dispatched as the actor is asked, whether the
//!   door has a block or not, is destroyed, refuses the actor or has a block for the
//!   player only (#2123). HVLevel1To2Door and vCCHQDoor, where the original's events
//!   named NPCs, are among the scripted doors with no OnActivate block [observed: the
//!   door survey, doors.md §5.1, read with script-function-coverage.md §3.3]. Heard once
//!   per crossing: the AI asks the door every step while the actor comes up to it and
//!   tells [`Game::npc_door_left`] on the step that goes through the door, or when the
//!   crossing is called off (the way changed or ended, another package), so its next crossing
//!   is heard again, kept answer or not; [`ASKED_SECONDS`] after it was heard a crossing
//!   the AI never closed counts as a new one. A block's `Activate` of the door for the
//!   actor is that same activation, not heard again; an extender handler is no part of
//!   the block, so its own `Activate` of the door is heard and does not let the actor
//!   through [design]. Whether the original fires it at doors with no script at all is
//!   not known [hypothesis: as at those two, whose scripts have no block; observer
//!   check 117].
//! - **The block decides.** An OnActivate block runs instead of the default activation;
//!   the door opens only when the block calls `Activate` [documented: GECK wiki Activate,
//!   "The OnActivate block of the object will be run instead of the default
//!   activation"]. That this holds for an NPC's walk through the door as for the player's
//!   hand is a [hypothesis]: no capture saw an NPC held at a door.
//! - **A load door lets it through anyway.** A teleport door (REFR XTEL) whose block
//!   activates nothing for an NPC still takes it to the other side; the block has run for
//!   its other doings. The packages say so: in FalloutNV.esm about 420 actor/package
//!   pairs walk through the Strip gates (VStripGate: the securitrons' gate posts and
//!   patrols, the NCR MPs' patrols, the Omerta thugs' VMS33ThugLeavePackage) and 15
//!   through Gomorrah's elevator doors (Nero's and Big Sal's ways between their rooms and
//!   the casino) [observed: `fnvtool ai reach`, `routes_through_door`], though their
//!   blocks call `Activate` for the player only [observed: the door survey]; refused,
//!   those packages would all be out of reach [hypothesis: the original moves an NPC
//!   through a load door its package goes through; refused through #729, 2026-10-25,
//!   until the owner's playtest].
//! - **A refused door** (one that opens in place) is closed to that actor's paths for [`REFUSED_SECONDS`], as a
//!   locked door without its key is (`fnv_nav::PathParams::refused_doors`); its package
//!   is taken up afresh and finds another way or is set aside as out of reach [design].
//! - **A block for the player only** (`Begin OnActivate player`, 12 of the scripted
//!   doors, IndDoorSmAnim01 among them) does not run for an NPC, so it cannot take its
//!   activation over: the NPC goes through as through a door without a script
//!   [hypothesis].
//! - **When it is asked**: once as the actor comes within reach of the door, then not
//!   again for [`ASKED_SECONDS`] (the walk through takes a few frames) [design]. The
//!   block's `Activate` lets the actor through without the default action: the AI moves
//!   it and opens the door, as for a door without a script. The door's activate children
//!   go off as on a default activation (`crate::traps`).
//!
//! Not saved [design: the answers last seconds; after a load the doors are asked again].

use crate::game::{event, Game};
use crate::trace::EventKind;
use fnv_script::vm::Value;
use fnv_sim::FormId;

/// How long a door's refusal keeps it out of the actor's paths: one game hour at the
/// default TimeScale of 30, game time seconds [design: the package retry's hour,
/// `fnv_ai::AiConfig::retry_hours`].
pub const REFUSED_SECONDS: f64 = 120.0;

/// How long a door that let an actor through is not asked again for it, game seconds
/// [design].
pub const ASKED_SECONDS: f64 = 10.0;

/// What a door said to an actor walking through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorAnswer {
    /// Its script has no OnActivate block (or it has no script): the actor goes through.
    NoBlock,
    /// The block activated the door for the actor.
    Let,
    /// The block ran and did not activate the door.
    Refused,
    /// The block ran and did not activate the door, but it is a load door: the actor goes
    /// through all the same (module notes).
    LoadDoor,
}

/// A door's last answer to one actor and until when it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gate {
    pub answer: DoorAnswer,
    pub until: f64,
}

/// The block being run for an NPC at a door: who, which door, and whether the block
/// activated it ([`Game::npc_door_activated`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorRun {
    pub actor: FormId,
    pub door: FormId,
    pub let_through: bool,
}

impl Game<'_> {
    /// Whether `door`'s script has an OnActivate block.
    pub fn door_has_activate_block(&self, door: FormId) -> bool {
        self.ref_script(door).and_then(|s| self.data.enabled_script(s)).is_some_and(|u| u.has_block(event::ON_ACTIVATE))
    }

    /// `actor` (an NPC the AI walks) is about to go through `door`: unless it was asked
    /// lately, the extender hears the activation and the door's OnActivate block runs for
    /// it; say whether it may go through.
    pub fn npc_door(&mut self, actor: FormId, door: FormId) -> DoorAnswer {
        // The extender hears the crossing first, block or none, refused or not, answer
        // kept or not (module notes), before the block's run is set up [design, #2123].
        self.hear_npc_door(actor, door);
        if let Some(g) = self.door_gates.get(&(actor, door)).filter(|g| self.time < g.until) {
            return g.answer;
        }
        if !self.door_has_activate_block(door) || self.activation_refused(door) {
            return DoorAnswer::NoBlock;
        }
        let outer = self.npc_door_run.replace(DoorRun { actor, door, let_through: false });
        let ran = self.ref_event(door, event::ON_ACTIVATE, Some(Value::Ref(actor.0)), Some(actor));
        let run = std::mem::replace(&mut self.npc_door_run, outer).expect("set above");
        let (answer, keep) = match (ran, run.let_through) {
            // `Begin OnActivate player`: the block is not for this actor.
            (false, _) => (DoorAnswer::NoBlock, ASKED_SECONDS),
            (true, true) => (DoorAnswer::Let, ASKED_SECONDS),
            (true, false) if self.world.placed.get(door).is_some_and(|p| p.teleport.is_some()) => (DoorAnswer::LoadDoor, ASKED_SECONDS),
            (true, false) => (DoorAnswer::Refused, REFUSED_SECONDS),
        };
        let base = crate::functions::base_of(self, door).map(|b| self.data.name(b)).unwrap_or_default();
        tracing::info!("npc doors: {} at door {door} ({base}): {answer:?}", self.data.name(actor));
        self.door_gates.insert((actor, door), Gate { answer, until: self.time + keep });
        answer
    }

    /// The extender's OnActivate for `actor` at `door`, unless this crossing was heard
    /// already: until [`Game::npc_door_left`], or [`ASKED_SECONDS`] as a safety net. Kept
    /// apart from the answers ([`Game::door_gates`], which a door without a block does
    /// not get); expired crossings are dropped here [design, #2123].
    fn hear_npc_door(&mut self, actor: FormId, door: FormId) {
        let now = self.time;
        if self.door_heard.get(&(actor, door)).is_some_and(|&until| now < until) {
            return;
        }
        self.door_heard.retain(|_, until| now < *until);
        self.door_heard.insert((actor, door), now + ASKED_SECONDS);
        self.activation_heard(actor, door);
    }

    /// `actor`'s crossing of `door` is over: the AI found the door no longer the next of
    /// its way (gone through, or the way changed or ended). A later walk through it is a
    /// new crossing, heard again; the door's kept answer is untouched [design, #2123].
    pub fn npc_door_left(&mut self, actor: FormId, door: FormId) {
        self.door_heard.remove(&(actor, door));
    }

    /// Whether [`Game::npc_door`] is running `target`'s block for `actor`.
    pub(crate) fn in_npc_door_run(&self, actor: FormId, target: FormId) -> bool {
        self.npc_door_run.is_some_and(|r| r.actor == actor && r.door == target)
    }

    /// Inside [`Game::npc_door`]'s block run: the block's `Activate` of the door for the
    /// actor walking through. It lets the actor through (the AI moves it and opens the
    /// door, so no default action here) and sets off the door's activate children.
    /// Whether this was that activation.
    pub(crate) fn npc_door_activated(&mut self, actor: FormId, target: FormId) -> bool {
        let Some(run) = self.npc_door_run.as_mut().filter(|r| r.actor == actor && r.door == target) else { return false };
        run.let_through = true;
        self.emit(EventKind::Activated { reference: target, by: actor, outcome: None });
        self.set_off_children(target);
        true
    }

    /// The doors that refused `actor` and still stand refused: kept out of its paths.
    pub fn refused_doors(&self, actor: FormId) -> Vec<u32> {
        self.door_gates
            .iter()
            .filter(|((a, _), g)| *a == actor && g.answer == DoorAnswer::Refused && self.time < g.until)
            .map(|((_, d), _)| d.0)
            .collect()
    }
}

// ------------------------------------------------------------------ admitted by name

/// `Activate` (docs/spec-notes/script-functions.md).
const ACTIVATE: u16 = 0x100D;
/// `GetActionRef`.
const GET_ACTION_REF: u16 = 0x10CD;
/// `IsActionRef`.
const IS_ACTION_REF: u16 = 0x1069;
/// `Unlock`.
const UNLOCK: u16 = 0x1073;
/// `SetOpenState`.
const SET_OPEN_STATE: u16 = 0x10DD;

/// What a static read looks for in a block ([`AdmitRead`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// The scripted door's own `Activate` for the action reference (§5.3).
    Activate,
    /// `<door>.Unlock` or `<door>.SetOpenState 1` on this door, from another
    /// reference's block (§5.5).
    Opens(FormId),
}

/// A value as the static read of a door's block knows it: a number (references as their
/// FormID, as the interpreter compares them) or not known before the block runs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Known {
    Num(f64),
    Unknown,
}

/// A condition, or part of one, read for one actor: its value and whether a test of the
/// action reference in it named that actor (`IsActionRef <actor>`, `GetActionRef ==
/// <actor>`, `Begin OnActivate <actor>`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Guard {
    v: Known,
    named: bool,
}

impl Guard {
    const TRUE: Guard = Guard { v: Known::Num(1.0), named: false };
    const UNKNOWN: Guard = Guard { v: Known::Unknown, named: false };

    fn num(x: f64) -> Guard {
        Guard { v: Known::Num(x), named: false }
    }

    fn truth(self) -> Option<bool> {
        match self.v {
            Known::Num(x) => Some(x != 0.0),
            Known::Unknown => None,
        }
    }

    fn is_false(self) -> bool {
        self.truth() == Some(false)
    }

    /// `&&` in three values: false if either is false, true if both are true.
    fn and(self, o: Guard) -> Guard {
        let v = match (self.truth(), o.truth()) {
            (Some(false), _) | (_, Some(false)) => Known::Num(0.0),
            (Some(true), Some(true)) => Known::Num(1.0),
            _ => Known::Unknown,
        };
        Guard { v, named: self.named || o.named }
    }

    /// `||` in three values: true if either is true, false if both are false.
    fn or(self, o: Guard) -> Guard {
        let v = match (self.truth(), o.truth()) {
            (Some(true), _) | (_, Some(true)) => Known::Num(1.0),
            (Some(false), Some(false)) => Known::Num(0.0),
            _ => Known::Unknown,
        };
        Guard { v, named: self.named || o.named }
    }

    fn not(self) -> Guard {
        let v = match self.truth() {
            Some(t) => Known::Num(if t { 0.0 } else { 1.0 }),
            None => Known::Unknown,
        };
        Guard { v, named: self.named }
    }
}

/// The static read of one scripted reference's blocks for one actor: a door's
/// OnActivate blocks ([`Game::door_script_admits`]) or a trigger's OnTriggerEnter blocks
/// ([`Game::trigger_opens_door_for`]).
struct AdmitRead<'g, 'a> {
    game: &'g Game<'a>,
    unit: &'g crate::data::Compiled,
    /// The reference whose script is read (its own variables are read as they stand).
    subject: FormId,
    actor: FormId,
    want: Want,
    /// An `Activate` counts only under a guard that names the actor (doors, §5.3); off
    /// for the furniture read, which asks whether any `Activate` can be reached.
    named_only: bool,
    /// Locals of the object's own script that a statement of its OnActivate blocks sets:
    /// not known before the block runs (the furniture read; empty for doors).
    set_in_block: Vec<u16>,
}

impl AdmitRead<'_, '_> {
    /// A reference-list entry as a form: an `SCRO` form, or a `ref` variable of the
    /// subject's own script as it holds it now.
    fn form(&self, r: fnv_script::ir::RefIndex) -> Option<FormId> {
        use fnv_script::unit::RefSlot;
        match self.unit.unit.slot(r)? {
            RefSlot::Form(f) => Some(FormId(f)),
            RefSlot::Local(v) => {
                let index = u16::try_from(v).ok()?;
                self.game.var(crate::game::InstKey::Ref { reference: self.subject }, index).as_form().map(FormId)
            }
            RefSlot::Unmapped(_) => None,
        }
    }

    /// A variable's value now: a global, a local of the door's script, or a variable of a
    /// quest's or reference's script (`Quest.var`).
    fn var(&self, v: &fnv_script::ir::VarRef) -> Known {
        use fnv_script::ir::VarSlot;
        let value = match v.var {
            VarSlot::Global { global } => self.form(global).and_then(|g| self.game.world.global(g).ok()).map(f64::from),
            VarSlot::Local { index, .. } if v.on.is_none() && self.set_in_block.contains(&index) => None,
            VarSlot::Local { index, .. } => {
                let key = match v.on {
                    None => Some(crate::game::InstKey::Ref { reference: self.subject }),
                    Some(on) => self.form(on).and_then(|f| self.game.instance_of(f)).map(|(k, _)| k),
                };
                key.map(|k| self.game.var(k, index).num())
            }
        };
        value.map_or(Known::Unknown, Known::Num)
    }

    /// The form a call's first argument names, if it is a reference.
    fn arg_form(&self, args: &[fnv_script::ir::Arg]) -> Option<FormId> {
        use fnv_script::ir::Arg;
        match args.first()? {
            Arg::Ref(r) => self.form(*r),
            Arg::Var(v) => match self.var(v) {
                Known::Num(x) => fnv_script::vm::Value::Num(x).as_form().map(FormId),
                Known::Unknown => None,
            },
            _ => None,
        }
    }

    /// A postfix condition read for the actor. Anything but the action-reference tests,
    /// variables, numbers, references and comparison or logic operators is not known
    /// before the block runs.
    fn cond(&self, e: &fnv_script::ir::Expr) -> Guard {
        use fnv_script::ir::{Op, Token};
        // An item that is the action reference itself (`GetActionRef`), for `==`/`!=`.
        let mut stack: Vec<(Guard, bool)> = Vec::new();
        for t in &e.0 {
            let item = match t {
                Token::Num { value, .. } => (Guard::num(*value), false),
                Token::Var { var } => (Guard { v: self.var(var), named: false }, false),
                Token::Ref { r } => (self.form(*r).map_or(Guard::UNKNOWN, |f| Guard::num(f64::from(f.0))), false),
                Token::Call { call } if call.opcode == IS_ACTION_REF && call.on.is_none() => match self.arg_form(&call.args) {
                    Some(f) => (Guard { v: Known::Num(if f == self.actor { 1.0 } else { 0.0 }), named: f == self.actor }, false),
                    None => (Guard::UNKNOWN, false),
                },
                Token::Call { call } if call.opcode == GET_ACTION_REF && call.on.is_none() => (Guard::num(f64::from(self.actor.0)), true),
                Token::Call { .. } => (Guard::UNKNOWN, false),
                Token::Op { op: Op::Neg } => {
                    let Some((g, _)) = stack.pop() else { return Guard::UNKNOWN };
                    let v = match g.v {
                        Known::Num(x) => Known::Num(-x),
                        Known::Unknown => Known::Unknown,
                    };
                    (Guard { v, named: g.named }, false)
                }
                Token::Op { op } => {
                    let (Some((b, b_actor)), Some((a, a_actor))) = (stack.pop(), stack.pop()) else { return Guard::UNKNOWN };
                    let g = match op {
                        Op::And => a.and(b),
                        Op::Or => a.or(b),
                        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                            let v = match (a.v, b.v) {
                                (Known::Num(x), Known::Num(y)) => Known::Num(if match op {
                                    Op::Eq => x == y,
                                    Op::Ne => x != y,
                                    Op::Lt => x < y,
                                    Op::Le => x <= y,
                                    Op::Gt => x > y,
                                    _ => x >= y,
                                } {
                                    1.0
                                } else {
                                    0.0
                                }),
                                _ => Known::Unknown,
                            };
                            // `GetActionRef == <actor>` (either side) names it.
                            let names = matches!(op, Op::Eq | Op::Ne) && ((a_actor && b.v == a.v) || (b_actor && a.v == b.v));
                            Guard { v, named: a.named || b.named || names }
                        }
                        // Arithmetic is left to the block [design: no condition of the
                        // kind here needs it].
                        _ => Guard { v: Known::Unknown, named: a.named || b.named },
                    };
                    (g, false)
                }
                Token::X { .. } | Token::Raw { .. } => return Guard::UNKNOWN,
            };
            stack.push(item);
        }
        match stack.as_slice() {
            [(g, _)] => *g,
            _ => Guard::UNKNOWN,
        }
    }

    /// Whether a statement is a call of `Activate` on the door for the action reference,
    /// as a block's own: `Activate` or `Activate <actor>`, with no run-on-activate flag
    /// (which would be no default activation; `fnv_game::functions::refs::activate`).
    fn activates_for_actor(&self, call: &fnv_script::ir::Call) -> bool {
        use fnv_script::ir::Arg;
        if let Want::Opens(door) = self.want {
            return self.opens(call, door);
        }
        if call.opcode != ACTIVATE || call.on.is_some() {
            return false;
        }
        let who = match call.args.first() {
            None => true,
            Some(_) => self.arg_form(&call.args) == Some(self.actor),
        };
        let flag = match call.args.get(1) {
            None => false,
            Some(Arg::Int(i) | Arg::Int32(i)) => *i != 0,
            Some(Arg::Float(f)) => *f != 0.0,
            Some(_) => true,
        };
        who && !flag
    }

    /// Whether a statement unlocks `door` or sets it open: `<door>.Unlock`, or
    /// `<door>.SetOpenState <a number that is not 0>` (an open door bars no way, locked
    /// or not: docs/spec-notes/navmesh.md).
    fn opens(&self, call: &fnv_script::ir::Call, door: FormId) -> bool {
        use fnv_script::ir::Arg;
        if call.on.and_then(|r| self.form(r)) != Some(door) {
            return false;
        }
        match call.opcode {
            UNLOCK => true,
            SET_OPEN_STATE => match call.args.first() {
                Some(Arg::Int(i) | Arg::Int32(i)) => *i != 0,
                Some(Arg::Float(f)) => *f != 0.0,
                _ => false,
            },
            _ => false,
        }
    }

    /// Walk `body` reached under `guard`: whether what is looked for (an `Activate` for
    /// the actor, or the door's unlocking: [`Want`]) in it is
    /// reached under a guard that is not false and names the actor; and the guard the
    /// statements after `body` are reached under (`None`: never, it always returns).
    fn walk(&self, body: &[fnv_script::ir::Stmt], mut guard: Guard) -> (bool, Option<Guard>) {
        use fnv_script::ir::Stmt;
        for st in body {
            if guard.is_false() {
                return (false, Some(guard));
            }
            match st {
                Stmt::Call { call } if self.activates_for_actor(call) => {
                    if guard.named || !self.named_only {
                        return (true, Some(guard));
                    }
                }
                Stmt::Return => return (false, None),
                Stmt::If { arms, otherwise } => {
                    // The guard of "no arm so far was taken".
                    let mut none_yet = Guard::TRUE;
                    // The guard after the If: any branch that does not return.
                    let mut after: Option<Guard> = None;
                    let mut join = |g: Option<Guard>| {
                        after = match (after, g) {
                            (Some(a), Some(b)) => Some(a.or(b)),
                            (a, b) => a.or(b),
                        }
                    };
                    for arm in arms {
                        let c = self.cond(&arm.cond);
                        let (hit, out) = self.walk(&arm.body, guard.and(none_yet).and(c));
                        if hit {
                            return (true, out);
                        }
                        join(out);
                        none_yet = none_yet.and(c.not());
                    }
                    let rest = guard.and(none_yet);
                    match otherwise {
                        Some(o) => {
                            let (hit, out) = self.walk(o, rest);
                            if hit {
                                return (true, out);
                            }
                            join(out);
                        }
                        None => join(Some(rest)),
                    }
                    match after {
                        Some(g) => guard = g,
                        None => return (false, None),
                    }
                }
                // A loop's body may run: its condition is not known here.
                Stmt::While { body, .. } | Stmt::ForEach { body, .. } => {
                    let (hit, _) = self.walk(body, guard.and(Guard::UNKNOWN));
                    if hit {
                        return (true, Some(guard));
                    }
                }
                _ => {}
            }
        }
        (false, Some(guard))
    }

    /// The guard of a block's parameter for the actor (`Begin OnActivate <ref>`): it runs
    /// only for that reference or a member of that form list; a parameter that is no
    /// reference is left to the block.
    fn block_param(&self, block: &fnv_script::ir::Block) -> Guard {
        use fnv_script::ir::Arg;
        match block.params.as_deref() {
            None | Some([]) => Guard::TRUE,
            Some([Arg::Ref(r), ..]) => match self.form(*r) {
                Some(f) if f == self.actor || crate::functions::refs::list_members(self.game, f).contains(&self.actor) => Guard { v: Known::Num(1.0), named: true },
                Some(_) => Guard::num(0.0),
                None => Guard::UNKNOWN,
            },
            Some(_) => Guard::UNKNOWN,
        }
    }
}

impl Game<'_> {
    /// Whether `door`'s own OnActivate block lets `actor` through by name, read from the
    /// script without running it (docs/spec-notes/doors.md §5.3, #8055): a call of
    /// `Activate` for the action reference is reached under conditions that are not
    /// false for `actor` and that name it (`IsActionRef <actor>`, `GetActionRef ==
    /// <actor>`, `Begin OnActivate <actor>`). Variables are read as they stand; a function
    /// other than those two is not known before the block runs, so it does not count
    /// against the actor. A locked door the block admits is open to the actor's paths,
    /// as an owned door is; at the door the block itself decides ([`Game::npc_door`]).
    /// A block that lets everyone but the player through, naming no one, does not count
    /// [design: the narrowest rule; such locked doors keep NPCs out as before].
    pub fn door_script_admits(&self, actor: FormId, door: FormId) -> bool {
        if self.activation_refused(door) {
            return false;
        }
        let Some(unit) = self.ref_script(door).and_then(|s| self.data.enabled_script(s)) else { return false };
        let read = AdmitRead { game: self, unit, subject: door, actor, want: Want::Activate, named_only: true, set_in_block: Vec::new() };
        unit.program.blocks.iter().filter(|b| b.event == event::ON_ACTIVATE).any(|b| read.walk(&b.body, read.block_param(b)).0)
    }

    /// Whether `furniture`'s own OnActivate block keeps `actor` (an NPC or creature the
    /// AI would seat on it) off it, read from the script without running it
    /// (docs/spec-notes/furniture.md §11, #8294): the object has a block that runs for
    /// the actor, and no call of `Activate` for the action reference can be reached in
    /// it for that actor. An OnActivate block runs instead of the default activation, so
    /// furniture whose block never activates it for an actor is not used by that actor.
    ///
    /// Read as [`Game::door_script_admits`] reads a door: `IsActionRef`, `GetActionRef`
    /// compared and the block's own parameter are decided for the actor; globals and
    /// `Quest.var` are read as they stand; anything else is not known and counts for the
    /// actor (it may sit). A local the block itself sets (`set who to GetActionRef`), an
    /// extended statement or a loop makes the read give up: not refused. So `false`
    /// means "not known to refuse", never a promise that the block activates.
    pub fn furniture_script_refuses(&self, actor: FormId, furniture: FormId) -> bool {
        use fnv_script::ir::{Stmt, VarSlot};
        let Some(unit) = self.ref_script(furniture).and_then(|s| self.data.enabled_script(s)) else { return false };
        let blocks: Vec<&fnv_script::ir::Block> = unit.program.blocks.iter().filter(|b| b.event == event::ON_ACTIVATE).collect();
        if blocks.is_empty() {
            return false;
        }
        // What the blocks set of the script's own locals, and whether they hold a
        // statement this read does not follow.
        fn scan(body: &[Stmt], set: &mut Vec<u16>) -> bool {
            body.iter().all(|st| match st {
                Stmt::Set { target, .. } => {
                    if let (None, VarSlot::Local { index, .. }) = (target.on, target.var) {
                        set.push(index);
                    }
                    true
                }
                Stmt::If { arms, otherwise } => arms.iter().all(|a| scan(&a.body, set)) && otherwise.as_deref().is_none_or(|o| scan(o, set)),
                Stmt::Return | Stmt::Call { .. } => true,
                _ => false,
            })
        }
        let mut set_in_block = Vec::new();
        if !blocks.iter().all(|b| scan(&b.body, &mut set_in_block)) {
            return false;
        }
        let read = AdmitRead { game: self, unit, subject: furniture, actor, want: Want::Activate, named_only: false, set_in_block };
        let mut runs = false;
        for b in blocks {
            let param = read.block_param(b);
            match param.truth() {
                // Not this actor's block: it cannot take its activation over.
                Some(false) => continue,
                Some(true) => runs = true,
                // A parameter that is no reference: left to the block.
                None => return false,
            }
            if read.walk(&b.body, param).0 {
                return false;
            }
        }
        runs
    }
}

// ------------------------------------------------------- promised by a trigger (§5.5)

/// Every statement call of `body`, loops and both sides of every `If` included.
fn calls_in<'p>(body: &'p [fnv_script::ir::Stmt], out: &mut Vec<&'p fnv_script::ir::Call>) {
    use fnv_script::ir::Stmt;
    for st in body {
        match st {
            Stmt::Call { call } => out.push(call),
            Stmt::If { arms, otherwise } => {
                for arm in arms {
                    calls_in(&arm.body, out);
                }
                if let Some(o) = otherwise {
                    calls_in(o, out);
                }
            }
            Stmt::While { body, .. } | Stmt::ForEach { body, .. } => calls_in(body, out),
            _ => {}
        }
    }
}

impl Game<'_> {
    /// The placed scripted references whose OnTriggerEnter blocks hold an `Unlock` or a
    /// `SetOpenState` called on a form their script names, by that form: read once from
    /// the load order's scripts ([`crate::data::GameData::scripted_by_cell`]), whatever
    /// the conditions. [`Game::trigger_opens_door_for`] reads the conditions.
    fn door_openers(&self) -> &std::collections::HashMap<FormId, Vec<FormId>> {
        use fnv_script::unit::RefSlot;
        self.door_openers.get_or_init(|| {
            let mut by_script: std::collections::HashMap<FormId, Vec<FormId>> = Default::default();
            let mut out: std::collections::HashMap<FormId, Vec<FormId>> = Default::default();
            for &r in self.data.scripted_by_cell.values().flatten() {
                let Some(script) = self.ref_script(r) else { continue };
                let targets = by_script.entry(script).or_insert_with(|| {
                    let Some(unit) = self.data.enabled_script(script) else { return Vec::new() };
                    let mut calls = Vec::new();
                    for b in unit.program.blocks.iter().filter(|b| b.event == event::ON_TRIGGER_ENTER) {
                        calls_in(&b.body, &mut calls);
                    }
                    let mut targets: Vec<FormId> = calls
                        .iter()
                        .filter(|c| matches!(c.opcode, UNLOCK | SET_OPEN_STATE))
                        .filter_map(|c| match unit.unit.slot(c.on?)? {
                            RefSlot::Form(f) => Some(FormId(f)),
                            _ => None,
                        })
                        .collect();
                    targets.sort_unstable();
                    targets.dedup();
                    targets
                });
                for &t in targets.iter().filter(|&&t| t != r) {
                    out.entry(t).or_default().push(r);
                }
            }
            out
        })
    }

    /// Whether a trigger's script would open `door` for `actor` by name when the actor
    /// walks into it (docs/spec-notes/doors.md §5.5, #8291): some placed reference that
    /// is in the world, in the door's cell, has an OnTriggerEnter block that reaches
    /// `<door>.Unlock` or `<door>.SetOpenState 1` under conditions that are not false for
    /// `actor` and that name it (`IsActionRef <actor>`, `GetActionRef == <actor>`, `Begin
    /// OnTriggerEnter <actor>`), read as [`Game::door_script_admits`] reads a door's own
    /// block: variables as they stand (a trigger's `doOnce` already set makes it false),
    /// other functions not known. Such a locked door is open to the actor's path
    /// planning, so it sets out and can walk into the trigger; the lock itself is kept
    /// until the block runs, and an actor that comes to the door still locked is turned
    /// back ([`Game::npc_door_kept_shut`]). Where the trigger stands is not looked at.
    pub fn trigger_opens_door_for(&self, actor: FormId, door: FormId) -> bool {
        let Some(triggers) = self.door_openers().get(&door) else { return false };
        let cell = self.cell_of(door);
        triggers.iter().any(|&t| {
            if cell.is_none() || self.cell_of(t) != cell || !self.present(t) {
                return false;
            }
            let Some(unit) = self.ref_script(t).and_then(|s| self.data.enabled_script(s)) else { return false };
            let read = AdmitRead { game: self, unit, subject: t, actor, want: Want::Opens(door), named_only: true, set_in_block: Vec::new() };
            unit.program.blocks.iter().filter(|b| b.event == event::ON_TRIGGER_ENTER).any(|b| read.walk(&b.body, read.block_param(b)).0)
        })
    }

    /// `actor` came to `door`, which its way was planned through on a trigger's promise
    /// ([`Game::trigger_opens_door_for`]), and found it still locked: the door is closed
    /// to its paths for [`REFUSED_SECONDS`], as a door whose block refused it [design,
    /// #8291: without this it would plan through the door again at once and stand
    /// asking it every step].
    pub fn npc_door_kept_shut(&mut self, actor: FormId, door: FormId) {
        tracing::info!("npc doors: {} at door {door}: still locked, no trigger opened it", self.data.name(actor));
        self.door_gates.insert((actor, door), Gate { answer: DoorAnswer::Refused, until: self.time + REFUSED_SECONDS });
    }
}
