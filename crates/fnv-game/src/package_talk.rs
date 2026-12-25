//! The talk between two actors that a Dialogue package carries, and the package's end
//! (docs/spec-notes/dialogue.md §5.1, issues #9508 and #9161).
//!
//! The package lasts for its whole talk [hypothesis, from the data: TTW's
//! MQ06ElderTalktoLi (0x0605FD14) has the condition `MQ06.LiConv == 0`, each line of its
//! talk raises `LiConv`, and its end script starts Doctor Li's force greet of the player;
//! ended on its condition, it cut its own talk after two of its lines; observer check
//! 9508-package-talk-outlasts-its-condition]. So while the talk goes on:
//! - neither side's periodic choice, nor a duration running out, changes its package
//!   ([`Game::in_package_talk`]);
//! - the package's goal is met, and its end script runs, once the talk is over.
//!
//! What a script asks for outright is obeyed at once, as before: EvaluatePackage drops
//! even a Must Complete package [documented: GECK wiki, EvaluatePackage].
//!
//! Nobody is held for longer than the lines are said: whether the talk goes on is read
//! from the lines themselves ([`Game::speech`]), so whatever ends or cuts them (a side
//! dead or disabled, the player's talk with either) ends the hold too. A side that fights
//! or that a script moved is not held at all.

use crate::game::Game;
use fnv_sim::FormId;

/// A talk an actor's Dialogue package carries ([`Game::begin_package_talk`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackageTalk {
    pub(crate) package: FormId,
    /// The other side: an actor, or a talking activator.
    pub(crate) target: FormId,
    /// The topic of a Say To package's one line, which opens the talk.
    pub(crate) say_to: Option<FormId>,
}

impl Game<'_> {
    /// `actor`'s Dialogue package `package` talks with `target`, another actor or a
    /// talking activator: its conversation or its Say To line (of the topic `say_to`) has
    /// begun, or was going on already (after a load).
    pub fn begin_package_talk(&mut self, actor: FormId, package: FormId, target: FormId, say_to: Option<FormId>) {
        // The first line's own script may have given it another package.
        if self.extra.get(&actor).and_then(|e| e.current_package) == Some(package) {
            self.package_talks.insert(actor, PackageTalk { package, target, say_to });
        }
    }

    /// Whether a line of a conversation between `a` and `b` is being said.
    pub fn talk_together(&self, a: FormId, b: FormId) -> bool {
        self.speech.iter().any(|s| s.conversation.is_some() && s.target.is_some_and(|t| (s.place(), t) == (a, b) || (s.place(), t) == (b, a)))
    }

    fn talk_goes_on(&self, actor: FormId, t: &PackageTalk) -> bool {
        self.talk_together(actor, t.target)
            || t.say_to.is_some_and(|topic| self.speech.iter().any(|s| s.say_to && s.conversation.is_none() && s.speaker == actor && s.topic == topic))
    }

    /// Whether the talk of `actor`'s own current package goes on.
    pub fn package_talks_on(&self, actor: FormId) -> bool {
        self.package_talks.get(&actor).is_some_and(|t| self.extra.get(&actor).and_then(|e| e.current_package) == Some(t.package) && self.talk_goes_on(actor, t))
    }

    /// Whether `actor` is on either side of a talk a Dialogue package carries, which keeps
    /// it in its package until the talk is over (module notes). Not while it fights.
    pub fn in_package_talk(&self, actor: FormId) -> bool {
        !self.package_talks.is_empty()
            && !self.awareness.state(actor).in_combat()
            && self.package_talks.iter().any(|(a, t)| (*a == actor || t.target == actor) && self.package_talks_on(*a))
    }

    /// The packages whose talk is over have met their goal: their end scripts run now,
    /// before anyone chooses a package again. The layer that carries packages out
    /// (`fnv_ai`) would tell the same at its next update of the actor, but a choice in
    /// between would leave a package whose condition the talk failed without its end, and
    /// an actor out of the loaded area is not told of at all. One that is dead, gone or
    /// whose AI is off, or that has another package by now, is left as it is; one a co-op
    /// conversation holds waits for that to close ([`Game::in_player_conversation`]).
    pub(crate) fn finish_package_talks(&mut self) {
        if self.package_talks.is_empty() {
            return;
        }
        let over: Vec<FormId> = self.package_talks.keys().copied().filter(|a| !self.package_talks_on(*a) && !self.in_player_conversation(*a)).collect();
        for a in over {
            let Some(t) = self.package_talks.remove(&a) else { continue };
            if self.extra.get(&a).and_then(|e| e.current_package) == Some(t.package) && self.present(a) && !self.is_dead(a) && !self.ai_off(a) {
                self.package_goal_met(a);
                self.no_hold_after_talk(a);
            }
        }
    }

    /// The Dialogue package `actor` has done its talking to another actor with is over: a
    /// script package (AddScriptPackage) goes at once and the actor chooses again, with
    /// neither the hold of [`crate::ai::FINISHED_SCRIPT_PACKAGE_HOLD`] nor Continue If PC
    /// Near keeping it, unless its schedule duration still runs ([`Game::select_package`])
    /// [hypothesis, from the data: TTW's Protector Casdin refuses the player while
    /// Defender Morgan's current package is FFOutcastMorganYellForCasdin (0x0A0777B5), one
    /// Say To line to him (#9161); documented: GECK wiki AddScriptPackage, it takes
    /// precedence "until it is done". The hold was observed on a Use Item At and a
    /// stay-in-place package, not on a Dialogue one; observer check
    /// 9161-script-talk-package-end]. A list package waits for the periodic choice.
    pub fn let_go_script_talk(&mut self, actor: FormId) {
        if self.runs_packages() && self.no_hold_after_talk(actor) {
            self.evaluate_package(actor);
        }
    }

    /// `actor`'s current package, if it is a finished Dialogue package a script gave it,
    /// goes at its next choice. Returns whether it is one.
    fn no_hold_after_talk(&mut self, actor: FormId) -> bool {
        let Some(e) = self.extra.get(&actor).filter(|e| e.package_goal_met && e.script_package == e.current_package) else { return false };
        let dialogue = e.script_package.and_then(|p| self.package_def(&p)).is_some_and(|d| d.ty == crate::package::PackageType::Dialogue);
        if let Some(e) = self.extra.get_mut(&actor).filter(|_| dialogue) {
            e.package_goal_met_at = None;
        }
        dialogue
    }
}
