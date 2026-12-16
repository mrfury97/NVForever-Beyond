//! Talking activators: radios with lines, intercoms, loudspeakers (TACT records,
//! docs/spec-notes/talking-activators.md).
//!
//! - **Talking to one.** The default action of a talking activator is a conversation
//!   with it, as an actor's is [hypothesis: the masters' intercom scripts end their
//!   OnActivate block with `Activate` after SetTalkingActivatorActor, so the default
//!   action is what starts the talk, observed: e.g. the Tops' presidential intercom,
//!   VMS18's waiter intercom, Repcon's]. The simulation answers it with
//!   `Outcome::Talk` (`fnv_sim::World::activate`).
//! - **Who speaks.** The actor SetTalkingActivatorActor gave the activator (kept on the
//!   activator's reference, `RefExtra::talking_actor`) speaks through it: its lines,
//!   chosen with it as the speaker, in its voice; without one, or when that actor is dead,
//!   the activator speaks for itself, in its own voice type (TACT VNAM), except that a
//!   script's `StartConversation player` (a force greet) finding no line of the activator's own then says
//!   the dead actor's lines through it, and from then on the player's own talk to it too
//!   (`RefExtra::dead_voice`, cleared when a script sets another actor or none, kept for the same one) [design: Hoover Dam's control panel, whose lines are
//!   all Yes Man's, would otherwise never open, and No Gods, No Masters would stay at
//!   stage 10; whether the original does is
//!   observer check 5689-dead-talking-actor] [documented:
//!   catalogue SetTalkingActivatorActor, "makes a talking activator use the dialogue of
//!   a given actor; with no actor it reverts to normal behaviour"; hypothesis: the dead
//!   actor's case, which some scripts avoid by testing GetDead first, observed]. The
//!   activator must be there; the actor need not be (Benny talks from his suite).
//! - **No talking actor set yet.** A talking activator that no SetTalkingActivatorActor
//!   has reached speaks for the one actor the load order's scripts give it, when they
//!   name exactly one: its base's own script on itself, or any script on it by name
//!   [hypothesis, issue #2454: the Hidden Valley intercom's lines are all Ramos's, and
//!   after McNamara sends the player out the inner door's script (SCPT 000E3665) has it
//!   start a conversation; on the routes into the bunker that never touch the intercom
//!   (sneaking in) neither its OnActivate (SCPT 000A418A) nor Veronica's trigger (SCPT
//!   0015B6D5) has set Ramos, and without a line the controls that line 0016329B took
//!   never come back; observer check 185].
//! - **IsActorTalkingThroughActivator** is 1 on that actor while its lines are chosen,
//!   while the conversation through the activator runs, and while it says a line through
//!   the activator outside one (Say or SayTo on the activator, a conversation between
//!   actors through it), its result scripts included [documented: catalogue,
//!   "returns true if the actor is speaking via an activator; the actor must first be
//!   registered through the talking-activator setter"; GECK wiki
//!   IsActorTalkingThroughActivator: it tests whether the actor "is currently talking
//!   through an Activator", and "only returns true when the actor is actually in dialogue
//!   through the activator"; the 92 conditions of the masters' lines use it so, observed;
//!   hypothesis: that it holds during the conversation and the line, #2768]. The wiki's
//!   note that it is false when the talking actor was set by script is not followed: the
//!   masters' intercom lines whose actor only scripts set (Ramos's, Benny's) test it == 1
//!   [observed: docs/spec-notes/talking-activators.md §1].
//!   Outside one it is 0 with the actor set [observed: capture ac6]. The catalogue's
//!   note that IsTalkingActivatorActor is false "if the talking actor was assigned by
//!   script" does not hold: it read 1 after SetTalkingActivatorActor [observed: ac6].
//! - **Talking to one as an actor.** An actor's Say To Dialogue package or conversation
//!   aimed at a talking activator with a talking actor talks to that actor: the lines'
//!   conditions run on the target test it ([`Game::conditions_target`]), and the
//!   activator's replies are its lines [hypothesis, issue #3020: TTW's Dad at Vault 101's
//!   diner intercom, whose CG02IntercomConv lines test GetIsID CG02Jonas on the target].
//! - The engine looks at the activator, not at the far-away actor, while the
//!   conversation runs (`Conversation::through`).
//! - **A Goodbye greeting** through one opens a conversation, as a force greet's does
//!   (docs/spec-notes/dialogue.md §5), and the line ends it [owner statement 2026-10-22,
//!   of Chris Haversam's greeting that lets the player in, from the REPCONN intercom (INFO 000CD87E):
//!   "even if the line has a goodbye it still draws into dialogue"]. Said at the player
//!   without one, it was said where Chris is, upstairs in another cell, out of hearing;
//!   the player tried again, and the new conversation cut the silent line before its end
//!   script unlocked the door beside the intercom.

use crate::functions::{base_of, yes, Args, Ctx};
use crate::game::Game;
use fnv_script::vm::Value;
use fnv_sim::FormId;

impl Game<'_> {
    /// Whether `r` is a placed talking activator (base TACT).
    pub fn is_talking_activator(&self, r: FormId) -> bool {
        base_of(self, r).and_then(|b| self.data.sig(b)).is_some_and(|s| &s == b"TACT")
    }

    /// Who speaks when the player talks to `r`, and through which activator (module
    /// notes): an actor is itself; a talking activator its talking actor while that one
    /// lives, else (no SetTalkingActivatorActor has reached it) the one actor its
    /// scripts name ([`Game::scripted_talking_actor`]) while that one lives, else itself.
    /// A script that clears the actor gets the activator's own voice back.
    pub fn talker(&self, r: FormId) -> (FormId, Option<FormId>) {
        if !self.is_talking_activator(r) {
            return (r, None);
        }
        // Set by script (cleared included: the activator's own voice, documented
        // "reverts to normal behaviour"), else what its scripts name.
        let actor = match self.extra.get(&r).filter(|e| e.talking_actor_set || e.talking_actor.is_some()) {
            Some(e) => e.talking_actor,
            None => self.scripted_talking_actor(r),
        };
        let actor = actor.filter(|&a| !self.is_dead(a));
        (actor.unwrap_or(r), Some(r))
    }

    /// The talking actor a script gave the talking activator `r` when it is dead: the one
    /// [`Game::talker`] passed over for the activator's own voice. `None` when `r` is no
    /// talking activator, no `SetTalkingActivatorActor` reached it (the actor its scripts
    /// name is a guess, not a given), or that actor lives.
    pub fn dead_talking_actor(&self, r: FormId) -> Option<FormId> {
        if !self.is_talking_activator(r) {
            return None;
        }
        let e = self.extra.get(&r).filter(|e| e.talking_actor_set || e.talking_actor.is_some())?;
        e.talking_actor.filter(|&a| self.is_dead(a))
    }

    /// Who a line's conditions run on the target test when `r` is the listener: a talking
    /// activator's talking actor while one speaks for it ([`Game::talker`]), else `r`
    /// (module notes, "Talking to one"). An actor talking to an intercom talks to the
    /// actor on the other end: Dad's Dialogue package aimed at Vault 101's diner intercom
    /// (CG02DadTalkToJonasOnIntercom, TTW) says CG02IntercomConv, whose first line tests
    /// GetIsID CG02Jonas on the target [observed: `fnvtool dialogue lines`; hypothesis:
    /// the original makes the talking actor the other party, issue #3020; documented:
    /// SetTalkingActivatorActor "makes a talking activator use the dialogue of a given
    /// actor"].
    pub fn conditions_target(&self, r: FormId) -> FormId {
        if !self.is_talking_activator(r) {
            return r;
        }
        self.talker(r).0
    }

    /// The talking actor the load order's scripts give the talking activator `r`, when
    /// they name exactly one: the `SetTalkingActivatorActor` calls of its base's own
    /// script (on itself) and the calls of any script on `r` by name (module notes,
    /// "No talking actor set yet"). `None` when no script names one, or several do.
    pub fn scripted_talking_actor(&self, r: FormId) -> Option<FormId> {
        const SET_TALKING_ACTIVATOR_ACTOR: u16 = 0x1171;
        let own = base_of(self, r).and_then(|b| self.data.script_of_base(b));
        let mut named: Option<FormId> = None;
        for c in &self.data.units {
            let is_own = own.is_some_and(|s| self.data.script(s).is_some_and(|o| std::ptr::eq(o, c)));
            let form = |i: fnv_script::ir::RefIndex| match c.unit.slot(i) {
                Some(fnv_script::unit::RefSlot::Form(f)) => Some(FormId(f)),
                _ => None,
            };
            let mut several = false;
            c.program.walk(&mut |st| {
                let fnv_script::ir::Stmt::Call { call } = st else { return };
                if call.opcode != SET_TALKING_ACTIVATOR_ACTOR {
                    return;
                }
                let on_r = match call.on {
                    None => is_own,
                    Some(i) => form(i) == Some(r),
                };
                if !on_r {
                    return;
                }
                let actor = match call.args.first() {
                    Some(fnv_script::ir::Arg::Ref(i)) => form(*i),
                    _ => None,
                };
                // A call that clears the actor or names it by a variable names none.
                let Some(actor) = actor else { return };
                match named {
                    None => named = Some(actor),
                    Some(a) if a != actor => several = true,
                    _ => {}
                }
            });
            if several {
                return None;
            }
        }
        named
    }

    /// The activator `actor` talks through now, if any (module notes): while its line is
    /// chosen or its end script runs (`Game::talking_through`), while it says a line
    /// through one outside the conversation with the player (`Speech::through`: Say or
    /// SayTo on the activator, a conversation between actors through it; its begin script
    /// runs then), and in the conversation with the player through one.
    pub fn talking_through(&self, actor: FormId) -> Option<FormId> {
        if let Some((a, t)) = self.talking_through {
            if a == actor {
                return Some(t);
            }
        }
        if let Some(t) = self.speech.iter().find(|s| s.speaker == actor).and_then(|s| s.through) {
            return Some(t);
        }
        self.dialogue.as_ref().filter(|c| c.actor == actor).and_then(|c| c.through)
    }

    /// Where the conversation with the player is heard and looked at: the activator it
    /// goes through, else its actor.
    pub fn dialogue_place(&self) -> Option<FormId> {
        self.dialogue.as_ref().map(|c| c.through.unwrap_or(c.actor))
    }
}

/// `IsActorTalkingThroughActivator` on the calling actor (module notes).
pub fn is_actor_talking_through_activator(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.talking_through(r).is_some())
}

/// `activator.IsTalkingActivatorActor actor`: 1 when `actor` is the activator's talking
/// actor [documented: catalogue summary], set by script too [observed: capture ac6, 0
/// before, 1 after SetTalkingActivatorActor, 0 once cleared].
pub fn is_talking_activator_actor(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let actor = a.form(0)?;
    yes(g.extra.get(&r).and_then(|e| e.talking_actor) == Some(actor))
}
