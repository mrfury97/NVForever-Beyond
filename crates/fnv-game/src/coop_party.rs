//! Party mode: a co-op lobby setting under which every player talks to anyone and moves
//! the shared quests on, as a party and not as guests of the host (docs/design/coop-quest-sync.md §8).
//! NVForever's own design [design]: the original has one player.
//!
//! Without it a co-op guest talks only to trade, to play and to change chips
//! ([`Game::guest_lines`]), and its own game runs the conversation. With it:
//!
//! - **The host's world runs the conversation.** A guest's game asks (`Request::Open`,
//!   `Request::Pick`, `Request::Leave`); the host's game opens the conversation for that guest
//!   ([`Game::party_open`]), picks its choices ([`Game::party_pick`]) and answers with the lines
//!   said and the choices that follow, or the end ([`Reply`]). The NPC's topics, conditions
//!   and quest stages are the host's world's; the result scripts run there, so a stage they
//!   set is the host's and reaches every player through the quest sync as any stage does.
//!   The guest's game says the lines (voice, subtitles) and shows the choices
//!   ([`Game::party_reply`]); it runs no result script of them itself.
//! - **Every other player hears the NPC too** ([`Game::party_echo_tick`]): the host's world says
//!   the reply's lines after it, one after another, as lines only heard (`Game::say_line_heard`:
//!   no script runs again), so the host hears the NPC where it stands, as vanilla NPC speech is
//!   heard, and its other guests hear them as any line of the host's world. The guest of the
//!   talk says them itself and does not hear that copy (`Game::set_remote_speech`) [observed:
//!   in game, NVForever co-op, 2026-12-11: the host heard nothing of an NPC a
//!   guest talked to]. A new answer cuts the line being said for the one before; a guest that
//!   leaves lets it end and drops the rest.
//! - **The guest stands for the player while its conversation runs on the host.** For the
//!   length of one request the host's game seats the guest's items in the player's place
//!   ([`Game::party_swap`]): a line's condition on the player's items (`GetItemCount`) is
//!   asked of what the guest carries, a script's RemoveItem and AddItem change the guest's
//!   items, not the host's, and the change goes back to the guest as the reply's `items`. So
//!   a key item is delivered by the player that holds it, a player without it is not offered
//!   the line, and a reward (items, caps) is the guest's alone. XP and a quest's completion
//!   go to every player as they always do. What the guest says of its character (S.P.E.C.I.A.L.,
//!   skills, karma, perks, reputations: [`Traits`], [`Game::party_set_traits`]) stands for the
//!   player's the same way, within the game's ranges: a skill check reads the guest's, not the
//!   host's. A condition on where the player is (its cell, its distance) reads the guest's
//!   actor ([`Game::party_place_of`], #8918). Everything else of the host's character (level,
//!   equipment, health) is the host's and is not swapped: a condition on it reads the host's.
//!   A refused opening (`NothingToSay`) is logged with the conditions that held each greeting
//!   back (`Game::why_nothing_to_say`). A result
//!   script's change to the guest's karma, reputations or perks is made on the stand-in; the
//!   swap puts the host's own back, and the change goes to the guest as a [`TraitChange`]
//!   ([`PartyState::changed`], the engine's `Traits` message after the reply), which the guest's
//!   game applies to its own character ([`Game::party_apply_traits`]) (#8660). A reputation a
//!   host's own quest script grants is the host's alone: sharing it is the Shared faction
//!   standing row's job (`crate::coop_standing`), as the guest's talk then reads the host's
//!   and its result scripts change the host's. A companion perk is the host's alone
//!   (`crate::coop_uniques`): one a guest's line gives goes to the host.
//! - **Trade, Caravan and chips stay on the guest's own game** ([`Game::guest_lines`]): the
//!   barter menu is the player's own screen. Choosing such a line runs it there. A Goodbye
//!   ends the talk and any other line brings the same choices back.
//! - **A superset of the default** ([`Game::party_add_services`]): what a guest is offered
//!   without Party mode (trade, Caravan, chips: [`Game::guest_lines`]) stays offered next to
//!   the host's own choices, and a greeting of the host's that opens no conversation (it takes
//!   leave, for the host's story) is said and then those are offered
//!   ([`Game::party_services_talk`]) instead of "nothing to say".
//! - **Lines that would act on the host are left out** ([`Game::party_host_only`]): a doctor's
//!   heal and cure, the repair, recipe, casino, barber and surgeon menus act on, or open on, the
//!   screen of the game that runs the line, which here is the host's, so a guest is not offered
//!   them [design]. A guest without Party mode is not offered them either on this branch
//!   (`guest_lines` has trade, Caravan and chips); running a guest's doctor and repair on its
//!   own game is the guest-services follow-up.
//! - **The host checks every request** ([`Game::party_open`], [`Game::party_pick`]): the
//!   NPC is within [`TALK_REACH`] of that guest's actor (a pick: within [`PICK_REACH`], the
//!   distance a talk may stretch to), nobody else is in a conversation with it, the choice
//!   picked is one the guest was offered and is still sayable for that guest's items.
//!   A host on a loading screen or in a menu other than the Pip-Boy's pages refuses with
//!   [`Refusal::HostBusy`] (the guest is told the host is busy, and may try again); the
//!   host's Pip-Boy holds nothing, it is set aside for the guest's run
//!   ([`Game::party_held`], #8167). Before, any host menu refused as [`Refusal::Busy`], so
//!   a host reading its map after a talk left the guest told "someone else is talking"
//!   [observed: reports R-LXEATMBF and R-ZTLSEJES, the refusals ran exactly while the
//!   host's Pip-Boy was open, `menu 1002 open` to its close].
//!
//! - **Companions** ([`Game::party_pick`], #7801): a companion's own hire or fire line
//!   (`crate::coop_companions`: its result script calls SetPlayerTeammate) is the guest's.
//!   The guest's game sends it over the companions' wire as it does without Party mode
//!   ([`Game::choose`]), and the host, if a pick of one comes all the same, runs it as that
//!   wire does ([`Game::coop_companion_line`]): with the guest as the leader, by its own
//!   party limits. Before this a Party-mode hire ran on the host as the host's own [observed:
//!   in the code, `party_choose` sent every pick to the host, ahead of `choose`'s companion
//!   check]: the companion was the host's (no leader in the roster, the host's party
//!   limits, following the host), the hiring guest's game never learnt of it (it marks a
//!   companion a teammate only from the host's party message, `Game::coop_view_set_led`), so
//!   there its compass and crosshair judged her as a stranger by its own world's factions
//!   ([`Game::would_attack`] against its player). That this is what made Veronica "hate the
//!   players" in the report is a [hypothesis]; on the host, the hostility rule already reads
//!   another player's actor as the player, whom a teammate never attacks (`awareness.rs`,
//!   `Game::hostility_as`) [observed: in the code], so the report's first hypothesis (the
//!   stand-ins judged as strangers on the host) does not hold there.
//!
//! Party mode does not depend on Quest sync: the host's world moves whoever acts; what a guest's
//! own save keeps of it follows that guest's Quest sync as before.
//!
//! Nothing here runs for a game alone or with the setting off ([`PartyState::remote`] is
//! false, the host never answers): single player is unchanged.

use crate::coop_companions::CharacterId;
use crate::coop_joint::Source;
use crate::dialogue::{ended, Choice, Conversation};
use crate::game::Game;
use crate::trace::EventKind;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// How near a guest's actor must be to the NPC to open a conversation, game units
/// [design: the player's own reach is 150, `nvf_play::activate::pick::REACH`; a guest's
/// request is a moment old and the NPC may have moved a step].
pub const TALK_REACH: f32 = 400.0;
/// How far a running talk may stretch (a pick); the guest's game ends its own talk when
/// the two walk [`WALKED_AWAY`] apart (`nvf_play::coop_talk`), so the host's bound is that
/// beyond the opening reach.
pub const PICK_REACH: f32 = TALK_REACH + WALKED_AWAY;
/// `nvf_play::coop_talk::WALKED_AWAY`, repeated: this crate does not know that one.
pub const WALKED_AWAY: f32 = 600.0;
/// Lines the host runs through for one request at most (a runaway chain ends the talk)
/// [design: more than any greeting and its answer chain say].
pub const MAX_STEPS: usize = 32;
/// Seconds a guest waits for the host's answer before it gives the talk up [design: past a
/// slow link's round trip several times over]. Counted on [`PartyState::clock`], which runs
/// while the world is paused.
pub const WAIT: f64 = 8.0;
/// Seconds a guest waits for the host's answer to a Goodbye before it closes the talk itself
/// [design: the host's farewell line is said when it comes back within a round trip or two;
/// past that the player's Goodbye wins and the host is told the talk is over].
pub const GOODBYE_WAIT: f64 = 1.0;
/// Seconds between two requests of a guest at least; a click or an E sooner is not taken
/// [design: one request is a few messages (its character, its items, the ask), and the host's
/// guard takes `nvforever` `coop::social` PARTY's rate of them; pacing requests keeps normal
/// inventories and short rapid-click bursts within that budget so asks are not dropped
/// unanswered].
pub const MIN_GAP: f64 = 0.35;

/// Why the host does not run a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The lobby's Party mode is off.
    Off = 1,
    /// The NPC is not within reach of the guest.
    OutOfReach = 2,
    /// Another player (the host included) is in a conversation with the NPC.
    Busy = 3,
    /// The NPC has nothing to say to the guest (no greeting, unconscious, dead...).
    NothingToSay = 4,
    /// The choice is not one the guest was offered, or is not sayable for its items now.
    NotAvailable = 5,
    /// The guest has no conversation open.
    NoTalk = 6,
    /// The host knows no place for the guest yet (no pose heard, no actor in the world).
    NoPlace = 7,
    /// The host's game is held: a loading screen, or a menu other than the Pip-Boy's
    /// pages (a container, barter, message box...). Retryable; nobody is talking to the
    /// NPC, so the guest is told the host is busy, not that someone else is talking
    /// (#8167).
    HostBusy = 8,
}

impl Refusal {
    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(c: u8) -> Option<Refusal> {
        [Refusal::Off, Refusal::OutOfReach, Refusal::Busy, Refusal::NothingToSay, Refusal::NotAvailable, Refusal::NoTalk, Refusal::NoPlace, Refusal::HostBusy].into_iter().find(|r| r.code() == c)
    }
}

/// What comes after the lines a request made the NPC say.
#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    /// The player chooses; `topic_list`: the choices are the topic list (the player may leave).
    Choices { choices: Vec<Choice>, topic_list: bool },
    /// The conversation is over.
    Ended,
    /// The request was not run.
    Refused(Refusal),
}

/// The host's answer to a guest's request.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    /// The lines said, in order: (topic, info).
    pub lines: Vec<(FormId, FormId)>,
    pub then: Then,
    /// The change to the guest's items the scripts made: (item, net count), taken and given.
    pub items: Vec<(FormId, i32)>,
}

impl Reply {
    pub fn refused(why: Refusal) -> Reply {
        Reply { lines: Vec::new(), then: Then::Refused(why), items: Vec::new() }
    }
}

/// What a guest's game asks of the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Talk to `actor`; `topic`: a script's force greet names its topic (none: the greeting).
    Open { actor: FormId, topic: Option<FormId> },
    Pick { index: usize, info: FormId },
    Leave,
    /// Use a story object the host runs (`crate::coop_party_menu`).
    Activate { reference: FormId },
    /// The button picked on the box the host sent (`crate::coop_party_menu`).
    Button { index: usize },
}

/// The host's record of one guest's conversation.
#[derive(Debug, Clone)]
pub struct HostTalk {
    pub conv: Conversation,
    /// The actor that speaks (`Game::talker`), for who-is-talking-to-whom.
    pub speaker: FormId,
}

/// A guest's side of a conversation the host runs.
#[derive(Debug, Clone, Default)]
pub struct GuestTalk {
    /// Lines still to say, then what follows them.
    queue: VecDeque<(FormId, FormId)>,
    then: Option<Then>,
    /// A request is out: nothing is chosen until the answer.
    waiting: Option<f64>,
    /// The line being said is one this game runs itself (trade, Caravan, chips), and the
    /// choices that come back after it.
    local: Option<Vec<Choice>>,
    /// The choices a pick took off the screen while the host answers: put back when the host
    /// refuses the pick.
    held: Option<Vec<Choice>>,
    /// The line the pending pick asked for, and whether it was a Goodbye (the talk closes on
    /// any answer, a refusal or [`GOODBYE_WAIT`]).
    picked: Option<(FormId, bool)>,
}

/// What a guest's game says on screen about a request the host did not run as asked
/// (`nvf_play::coop_party`). An opening the host refused is [`PartyState::refused`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The host refused a pick: the talk goes on (busy, the line not sayable) or is over
    /// (out of reach, no talk, party mode off, no place).
    PickRefused(Refusal),
    /// The host did not answer within [`WAIT`]: the talk is given up.
    NoAnswer,
}

/// What a guest says of its character for the lines' conditions: the values the dialogue
/// reads (S.P.E.C.I.A.L., skills, karma) and its perks. The host checks the ranges and the
/// perks; it cannot see the guest's save, so the guest's word stands within them.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Traits {
    pub stats: BTreeMap<u16, f64>,
    pub perks: BTreeMap<FormId, u8>,
    /// Infamy (0) and fame (1) per reputation.
    pub reps: BTreeMap<FormId, [f64; 2]>,
}

/// What a guest tells of its character, as it goes over the wire.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Told {
    pub stats: Vec<(u16, f32)>,
    pub perks: Vec<(FormId, u8)>,
    /// Reputation, infamy, fame.
    pub reps: Vec<(FormId, [f32; 2])>,
}

/// What a result script changed in a guest's character while the host ran its talk (#8660):
/// the karma, the perks that now differ and the reputation points, to be applied to the guest's
/// own character.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TraitChange {
    /// Karma gained (negative: lost).
    pub karma: f64,
    /// Perks whose rank differs now: (perk, new rank), 0 for a perk lost.
    pub perks: Vec<(FormId, u8)>,
    /// Infamy and fame points gained (negative: lost) per reputation.
    pub reps: Vec<(FormId, [f64; 2])>,
    /// The stage or line the karma and perks came from, where a claimed stage's replay runs it
    /// again (`crate::coop_joint::LiveAward`). None: nothing gives them a second time.
    pub source: Option<Source>,
}

/// While a guest acts: which script changed its karma and perks ([`TraitChange::by_source`]).
#[derive(Debug, Default)]
pub(crate) struct Sourced {
    pub(crate) karma: Vec<(Option<Source>, f64)>,
    /// The last script that changed each perk.
    pub(crate) perks: BTreeMap<FormId, Option<Source>>,
    /// The lines that set a stage: only those are replayed.
    lines: Vec<Source>,
}

impl Sourced {
    /// `source`, if a claimed stage's replay runs it.
    fn replayable(&self, source: Option<Source>) -> Option<Source> {
        source.filter(|s| matches!(s, Source::Stage { .. }) || self.lines.contains(s))
    }
}

impl TraitChange {
    pub fn is_empty(&self) -> bool {
        self.karma == 0.0 && self.perks.is_empty() && self.reps.is_empty()
    }

    /// What differs between a guest's character `before` and the perks and reputations `after`
    /// a script ran, with `karma` the karma it gained.
    fn between(before: &Traits, perks: &BTreeMap<FormId, u8>, reps: &BTreeMap<FormId, [f64; 2]>, karma: f64) -> TraitChange {
        let mut c = TraitChange { karma, ..TraitChange::default() };
        for p in before.perks.keys().chain(perks.keys()).collect::<BTreeSet<_>>() {
            let (was, now) = (before.perks.get(p).copied().unwrap_or(0), perks.get(p).copied().unwrap_or(0));
            if was != now {
                c.perks.push((*p, now));
            }
        }
        for r in before.reps.keys().chain(reps.keys()).collect::<BTreeSet<_>>() {
            let (was, now) = (before.reps.get(r).copied().unwrap_or([0.0; 2]), reps.get(r).copied().unwrap_or([0.0; 2]));
            let d = [now[0] - was[0], now[1] - was[1]];
            if d.iter().any(|v| v.abs() > 1e-9) {
                c.reps.push((*r, d));
            }
        }
        c
    }

    /// Keep the host's clamped steps in order. Only neighbours with the same replay
    /// decision can safely share a delta. Perks still carry their final ranks once.
    fn by_source(self, from: &Sourced) -> Vec<TraitChange> {
        fn part(parts: &mut Vec<TraitChange>, source: Option<Source>) -> &mut TraitChange {
            let i = parts.iter().position(|p| p.source == source).unwrap_or_else(|| {
                parts.push(TraitChange { source, ..TraitChange::default() });
                parts.len() - 1
            });
            &mut parts[i]
        }

        let mut parts: Vec<TraitChange> = Vec::new();
        for &(source, delta) in &from.karma {
            let source = from.replayable(source);
            if let Some(last) = parts.last_mut().filter(|p| p.source == source) {
                last.karma += delta;
            } else {
                parts.push(TraitChange { karma: delta, source, ..TraitChange::default() });
            }
        }
        // A capped or cancelling award still needs one mark. Keep that message
        // empty so the receiver can tell it apart from a perk-only chunk.
        let mut markers = Vec::new();
        parts.retain(|p| {
            if p.karma != 0.0 {
                return true;
            }
            if let Some(s) = p.source.filter(|s| !markers.contains(s)) {
                markers.push(s);
            }
            false
        });
        for (p, rank) in self.perks {
            let source = from.replayable(from.perks.get(&p).copied().flatten());
            part(&mut parts, source).perks.push((p, rank));
        }
        if !self.reps.is_empty() {
            part(&mut parts, None).reps = self.reps;
        }
        for source in markers {
            if !parts.iter().any(|p| p.source == Some(source) && p.karma != 0.0) {
                parts.push(TraitChange { source: Some(source), ..TraitChange::default() });
            }
        }
        parts
    }
}

/// Reputations a guest tells the host at most [design: the game has fewer factions than
/// this].
pub const REPS_MAX: usize = 24;
/// The most fame or infamy the host takes for a reputation (the game sets no limit) [design:
/// far above what play reaches, so only a nonsense value is cut].
const REP_LIMIT: f64 = 100_000.0;

/// The actor values a guest tells the host: S.P.E.C.I.A.L., karma and the skills.
pub fn trait_codes() -> Vec<u16> {
    use crate::actor_values::{KARMA, SKILLS, SPECIALS};
    SPECIALS.chain(std::iter::once(KARMA)).chain(SKILLS).collect()
}

/// Perks a guest tells the host at most [design: more than the game's perk list holds a
/// character at once].
pub const PERKS_MAX: usize = 64;

/// Party mode's state in one game.
#[derive(Debug, Default)]
pub struct PartyState {
    /// A guest: party mode is on (the host's setting). Set by the engine (`nvf_play::coop_party`).
    pub remote: bool,
    /// The host: party mode is on (its own lobby row). Set by the engine
    /// (`nvf_play::coop_party`); an NPC's own greet of the host then waits for every player
    /// ([`Game::story_gate_npc`]), and another player's hit or kill is the player's in a
    /// world actor's own `OnHit player` and `OnDeath player` blocks ([`Game::party_hit_counts`]).
    pub on: bool,
    /// The host: a guest's items stand for the player's while this is set.
    pub acting: Option<u8>,
    /// The host: the acting guest's actor in this world, while a request of its runs
    /// ([`Game::party_open`], [`Game::party_pick`]): a condition on where the player is
    /// reads that actor's place ([`Game::party_place_of`]).
    pub acting_at: Option<FormId>,
    /// The host: what each guest said of its character (skills, S.P.E.C.I.A.L., karma, perks).
    pub traits: BTreeMap<u8, Traits>,
    /// The host: where each guest is by its own word (space, feet), from the pose the host heard
    /// of it (set by the engine); the reach checks use it before the guest's actor, whose place
    /// the AI may have moved.
    pub spots: BTreeMap<u8, (FormId, [f32; 3])>,
    /// The host: where the engine draws each actor now (its feet), set by the engine
    /// (`nvf_play::coop_party`) while a guest's request waits; the reach checks take it before
    /// the actor's place in the world's state, which can lag behind an actor a script walks.
    /// The guests are shown the drawn place, so the check measures what the guest sees.
    pub drawn: BTreeMap<FormId, [f32; 3]>,
    /// The host: the space (interior cell or worldspace) that [`PartyState::drawn`] is drawn in,
    /// set by the engine (`nvf_play::coop_party`) from `PhysState::location` whenever `drawn` is
    /// filled. The reach checks take it before the player's or actor's space in the world's state.
    pub drawn_space: Option<FormId>,
    /// The host's actors simulated undrawn around the guests (space: interior cell or worldspace; feet).
    /// The engine fills this each time it shares them, for the reach checks.
    pub undrawn: BTreeMap<FormId, (FormId, [f32; 3])>,
    /// The host: while a guest acts, its values that stand for the player's (`functions::actor`).
    pub stats: Option<BTreeMap<u16, f64>>,
    /// The host: what scripts changed in a guest's character, for the engine to send it
    /// (`nvf_play::coop_party`).
    pub changed: Vec<(u8, TraitChange)>,
    /// Guest: replay decisions for this reply, including lines resumed after a stage.
    karma_decisions: Vec<(Source, bool)>,
    /// The host: while a guest acts, which script changed what in its character.
    pub(crate) sourced: Sourced,
    /// The host: each guest's conversation.
    pub talks: BTreeMap<u8, HostTalk>,
    /// A guest: the conversation the host runs for this game.
    pub guest: Option<GuestTalk>,
    /// A guest: asked to open, with when; waits for the host's answer.
    pub opening: Option<(FormId, f64)>,
    /// A guest: the opening asked for is a script's force greet (`Game::open_dialogue`), with
    /// its topic: the host's refusal is not put on the screen (the player asked for nothing).
    pub opening_forced: Option<Option<FormId>>,
    /// A guest: requests for the engine to send.
    pub out: Vec<Request>,
    /// A guest: the host refused the opening (the engine says so on screen).
    pub refused: Option<Refusal>,
    /// A guest's use of a story object the host runs, and its message box
    /// (`crate::coop_party_menu`).
    pub menu: crate::coop_party_menu::MenuState,
    /// A guest: what else the engine says on screen about a request ([`Notice`]).
    pub notice: Option<Notice>,
    /// A guest: real seconds, set by the engine each frame; the waits ([`WAIT`],
    /// [`GOODBYE_WAIT`], [`MIN_GAP`]) count on it, so a world paused for every player's menu
    /// does not hold a request forever.
    pub clock: f64,
    /// A guest: no request goes out before this [`PartyState::clock`] ([`MIN_GAP`]).
    next_ask: f64,
    /// A guest: the conversation is being closed by the host's answer: no Leave goes back.
    closing: bool,
    /// The lines the host leaves out of a guest's choices ([`Game::party_host_only`]), found
    /// once.
    host_only: std::sync::OnceLock<BTreeSet<FormId>>,
    /// The host: each guest's talk as the host's world says it for the others to hear
    /// ([`Game::party_echo_tick`]).
    pub echo: BTreeMap<u8, Echo>,
}

/// The lines of a guest's talk the host's world says for the other players to hear
/// ([`Game::party_echo_tick`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Echo {
    /// The NPC that speaks (`Game::talker`).
    pub speaker: FormId,
    /// The guest's actor in the host's world, whom the lines are said to.
    pub target: Option<FormId>,
    /// The lines (topic, info) still to say, in order.
    pub queue: VecDeque<(FormId, FormId)>,
    /// The line being said now.
    pub saying: Option<FormId>,
}

impl GuestTalk {
    /// The line being said is one this game runs itself.
    pub fn is_local(&self) -> bool {
        self.local.is_some()
    }
}

impl PartyState {
    /// The talk is being closed by the host's own answer.
    pub fn closing_now(&self) -> bool {
        self.closing
    }
}

/// The items `inv` holds, by base form.
fn counts(inv: Option<&fnv_sim::inventory::Inventory>) -> BTreeMap<FormId, i32> {
    inv.map(|i| i.iter().filter(|(_, n)| *n > 0).collect()).unwrap_or_default()
}

/// The net change from `before` to `after`.
pub fn delta(before: &BTreeMap<FormId, i32>, after: &BTreeMap<FormId, i32>) -> Vec<(FormId, i32)> {
    let mut out = Vec::new();
    for (&item, &n) in after {
        let was = before.get(&item).copied().unwrap_or(0);
        if n != was {
            out.push((item, n - was));
        }
    }
    for (&item, &was) in before {
        if !after.contains_key(&item) && was != 0 {
            out.push((item, -was));
        }
    }
    out
}

/// Whether `actor` is free for guest `who` to talk to: no one else's conversation is with the
/// speaker `speaker`. `others` are the speakers of the host's own conversation and of every
/// other guest's, `heard` the actors the other players announced ([`Game::coop_talking`]).
/// A guest that already talks to it (its own talk, announced) may open it again.
pub fn talk_free(speaker: FormId, others: &[FormId], heard: &[FormId], already_its_own: bool) -> bool {
    !others.contains(&speaker) && (already_its_own || !heard.contains(&speaker))
}

/// Whether two places are within `reach` of each other in the same space.
pub fn within(a: Option<(FormId, [f32; 3])>, b: Option<(FormId, [f32; 3])>, reach: f32) -> bool {
    match (a, b) {
        (Some((sa, pa)), Some((sb, pb))) => sa == sb && (0..3).map(|i| (pa[i] - pb[i]).powi(2)).sum::<f32>() <= reach * reach,
        _ => false,
    }
}

/// The menus that open on, and the services that act on, the screen and the player of the
/// game that runs the line: ShowRepairMenu, ShowRecipeMenu, ShowBlackJackMenuParams,
/// ShowRouletteMenuParams, ShowSlotMachineMenuParams, ShowBarberMenu, ShowPlasticSurgeonMenu,
/// ShowLoveTesterMenuParams, ShowRaceMenu, ShowTraitMenu and ShowSPECIALBookMenuParams
/// (`crate::functions`). ShowBarterMenu and ShowCaravanMenu are not here: a guest runs those
/// itself ([`Game::guest_lines`]).
const SCREEN_MENUS: [u16; 11] = [0x117A, 0x1250, 0x1254, 0x1256, 0x1252, 0x11F1, 0x11F2, 0x1245, 0x10DA, 0x1268, 0x11EE];

/// Whether a program with these `calls` (`crate::intro::calls`) opens one of [`SCREEN_MENUS`].
pub(crate) fn opens_screen_menu(calls: &BTreeMap<u16, u64>) -> bool {
    SCREEN_MENUS.iter().any(|o| calls.contains_key(o))
}

/// [`Game::party_host_only`]: the lines whose scripts call one of [`SCREEN_MENUS`], and the
/// doctors' service lines.
fn host_only_lines(game: &Game) -> BTreeSet<FormId> {
    let data = game.data;
    let opens_menu = |u: crate::data::UnitId| {
        let mut n = BTreeMap::new();
        crate::intro::calls(&data.unit(u).program, &mut n);
        opens_screen_menu(&n)
    };
    let mut out: BTreeSet<FormId> = data.infos.iter().filter(|(_, d)| d.begin.into_iter().chain(d.end).any(opens_menu)).map(|(i, _)| *i).collect();
    out.extend(game.coop_services().lines.iter().copied());
    out
}

impl Game<'_> {
    // ---- the host ------------------------------------------------------------------

    /// The lines Party mode does not offer a guest: a service that would act on the host's
    /// player (a doctor's heal) or open a menu on the host's screen (module notes). Found once.
    pub fn party_host_only(&self) -> &BTreeSet<FormId> {
        self.party.host_only.get_or_init(|| host_only_lines(self))
    }

    /// What a guest is offered without Party mode ([`Game::guest_opening`]): the lines of
    /// [`Game::guest_lines`] (and the way out). Asked on the host's side, where no guest
    /// filter applies.
    fn party_default_choices(&mut self, actor: FormId) -> Vec<Choice> {
        let Some(greeting) = self.data.greeting else { return Vec::new() };
        let all = self.guest_opening(actor, greeting);
        self.guest_choices(actor, all)
    }

    /// Party mode is a superset of the default: the trade, Caravan and chip lines a guest
    /// is offered without it stay offered in the host's conversation, however the host's
    /// own lines go (a doctor's greeting for the host's story may list none of them). Added
    /// before the way out when the open conversation does not offer them.
    fn party_add_services(&mut self, actor: FormId, only_lists: bool) {
        // Inside a line's own choices (a quest's Yes and No) nothing is added.
        if self.dialogue.as_ref().is_none_or(|c| c.actor != actor || (only_lists && !c.topic_list)) {
            return;
        }
        let lines = self.guest_lines().clone();
        let goodbye = self.data.goodbye;
        let extra: Vec<Choice> = self.party_default_choices(actor).into_iter().filter(|c| lines.contains(&c.info)).collect();
        let Some(c) = self.dialogue.as_mut() else { return };
        // The same line, or the same topic (a cashier's exchange the host's list has too).
        let have: BTreeSet<FormId> = c.choices.iter().flat_map(|ch| [ch.info, ch.topic]).collect();
        let at = c.choices.iter().rposition(|ch| ch.goodbye || Some(ch.topic) == goodbye).unwrap_or(c.choices.len());
        let extra: Vec<Choice> = extra.into_iter().filter(|e| !have.contains(&e.info) && !have.contains(&e.topic)).collect();
        c.choices.splice(at..at, extra);
    }

    /// Whether `actor` could be talked to but has no line for the player: not away, dead or
    /// out cold (those are refused as before).
    fn party_could_talk(&self, actor: FormId) -> bool {
        let (speaker, through) = self.talker(actor);
        self.present(through.unwrap_or(speaker)) && !self.extra.get(&speaker).is_some_and(|e| e.dead) && (through.is_some() || !self.is_out_cold(speaker))
    }

    /// The host's greeting opened no conversation: a guest that can trade, play or change
    /// chips with the NPC gets the conversation it has without Party mode, run by the host
    /// so the way out ends it. Nothing is opened when nothing of that is on offer.
    fn party_services_talk(&mut self, actor: FormId, through: Option<FormId>) {
        let lines = self.guest_lines().clone();
        let choices = self.party_default_choices(actor);
        if !choices.iter().any(|c| lines.contains(&c.info)) {
            return;
        }
        self.dialogue = Some(Conversation { actor, through, line: None, choices, topic_list: true, lines: 0, then: None, ending: false });
    }

    /// Run `f` as guest `guest`'s conversation (`conv`, or none to start one) with that
    /// guest's `items` in the player's place (module notes). The host's own conversation,
    /// items and screen hook are put back after, the events that would show or play the
    /// talk on the host's screen are dropped, and what happened to the guest's items is
    /// returned as a change.
    pub(crate) fn party_swap<R>(&mut self, guest: u8, items: &BTreeMap<FormId, i32>, conv: Option<Conversation>, f: impl FnOnce(&mut Self) -> R) -> (R, Option<Conversation>, Vec<(FormId, i32)>) {
        let host_talk = std::mem::replace(&mut self.dialogue, conv);
        let hook = self.ui_dialogue_hook.take();
        // The host's Pip-Boy is the host's screen, not the guest's: it is set aside for the
        // run, so the guest's lines are said through ([`Game::skip_response`] stops under
        // any menu) (#8167). No menu event is sent while it is aside: it is back after, or
        // closed for the host when the run left another menu open (#9274).
        let host_menu = self.menu.take_if(|m| crate::game::menus::is_pipboy(*m));
        let mark = self.events.len();
        let mut inv = fnv_sim::inventory::Inventory::default();
        for (&item, &n) in items {
            if n > 0 {
                inv.add(item, n);
            }
        }
        let host_inv = self.world.get(FormId::PLAYER_REF).ok().and_then(|s| s.inventory.replace(inv));
        // The guest's character reads for the player's where the host knows it.
        let traits = self.party.traits.get(&guest).cloned();
        let host_karma = traits.as_ref().map(|_| crate::functions::actor::actor_value(self, FormId::PLAYER_REF, crate::actor_values::KARMA).unwrap_or(0.0));
        let before = traits.clone();
        let host_perks = traits.as_ref().map(|t| {
            let order = std::mem::replace(&mut self.player.perk_order, t.perks.keys().copied().collect());
            (std::mem::replace(&mut self.player.perks, t.perks.clone()), order)
        });
        // Shared faction standing: the host's reputations stay in place, read and changed as the
        // party's.
        let host_reps = traits.as_ref().filter(|_| !self.coop_standing.on).map(|t| (std::mem::replace(&mut self.player.reputation, t.reps.clone()), std::mem::take(&mut self.player.reputation_hidden)));
        self.party.stats = traits.map(|t| t.stats);
        self.party.acting = Some(guest);
        self.party.sourced = Sourced::default();
        let r = f(self);
        self.party.acting = None;
        let mut sourced = std::mem::take(&mut self.party.sourced);
        let stats = self.party.stats.take();
        let mut host_gains: Vec<(FormId, u8)> = Vec::new();
        // What the script changed in the guest's character (#8660): `Game::change_karma` moved
        // the guest's karma in `stats`; any other function that moved the player's moved the
        // host's own, which the host gets back. The perks and reputations are the guest's, read
        // before they are put back.
        if let (Some(before), Some(was)) = (before, host_karma) {
            let now = crate::functions::actor::actor_value(self, FormId::PLAYER_REF, crate::actor_values::KARMA).unwrap_or(was);
            let moved = now - was;
            if moved != 0.0 {
                let _ = crate::functions::actor::shift_base(self, FormId::PLAYER_REF, crate::actor_values::KARMA, -moved);
            }
            let held = before.stats.get(&crate::actor_values::KARMA).copied().unwrap_or(was);
            let karma = moved + stats.and_then(|s| s.get(&crate::actor_values::KARMA).copied()).map_or(0.0, |k| k - held);
            let reps = if host_reps.is_some() { &self.player.reputation } else { &before.reps };
            let mut change = TraitChange::between(&before, &self.player.perks, reps, karma);
            // A companion perk is the host's alone (`crate::coop_uniques`).
            let (hosts, guests): (Vec<_>, Vec<_>) = std::mem::take(&mut change.perks).into_iter().partition(|(p, _)| self.coop_uniques().is_companion_perk(*p));
            host_gains = hosts;
            change.perks = guests;
            if !change.is_empty() {
                if let Some(t) = self.party.traits.get_mut(&guest) {
                    for &(p, rank) in &change.perks {
                        if rank == 0 {
                            t.perks.remove(&p);
                        } else {
                            t.perks.insert(p, rank);
                        }
                    }
                    // Reputations the guest told stay out when the host's standing is shared.
                    if !self.coop_standing.on {
                        t.reps = self.player.reputation.clone();
                    }
                    if karma != 0.0 {
                        t.stats.insert(crate::actor_values::KARMA, held + karma);
                    }
                }
            }
            // Direct actor-value edits moved the host's base separately from the
            // stand-in. Apply that remainder after the recorded script steps.
            if moved != 0.0 {
                sourced.karma.push((None, moved));
            }
            self.party.changed.extend(change.by_source(&sourced).into_iter().map(|c| (guest, c)));
        }
        if let Some((ranks, order)) = host_perks {
            self.player.perks = ranks;
            self.player.perk_order = order;
        }
        for (p, rank) in host_gains {
            let own = self.player.perks.get(&p).copied().unwrap_or(0);
            if rank > own {
                self.player.perks.insert(p, rank);
                if own == 0 {
                    self.player.perk_order.push(p);
                }
            }
        }
        if let Some((r, hidden)) = host_reps {
            self.player.reputation = r;
            self.player.reputation_hidden = hidden;
        }
        let after = counts(self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()));
        if let Ok(s) = self.world.get(FormId::PLAYER_REF) {
            s.inventory = host_inv;
        }
        // What the host's screen would show or play of a talk that is not the host's.
        let mut at = 0;
        self.events.retain(|e| {
            at += 1;
            at <= mark
                || !matches!(
                    e.kind,
                    EventKind::DialogueStarted { .. }
                        | EventKind::ChoiceMade { .. }
                        | EventKind::LineStarted { .. }
                        | EventKind::ResponseSaid { .. }
                        | EventKind::LineEnded { .. }
                        | EventKind::DialogueEnded { .. }
                        | EventKind::ChoicesOffered { .. }
                        | EventKind::ItemAdded { to: FormId::PLAYER_REF, .. }
                        | EventKind::ItemRemoved { from: FormId::PLAYER_REF, .. }
                )
        });
        let conv = std::mem::replace(&mut self.dialogue, host_talk);
        self.ui_dialogue_hook = hook;
        self.party_restore_host_menu(host_menu);
        (r, conv, delta(items, &after))
    }

    /// A stage was set: while a guest acts, the line that did it is one its replay runs.
    pub(crate) fn party_line_set_stage(&mut self) {
        if self.party.acting.is_some() {
            self.party.sourced.lines.extend(self.coop_source.filter(|s| matches!(s, Source::Line { .. })));
        }
    }

    /// A script changed the player's `perk`: while a guest acts, which script it was.
    pub(crate) fn party_perk_changed(&mut self, perk: FormId) {
        if self.party.acting.is_some() {
            self.party.sourced.perks.insert(perk, self.coop_source);
        }
    }

    /// The host's Pip-Boy put aside by [`Game::party_swap`] (`host_menu`) after the guest's
    /// run. Nothing opened: it is back as it was. A message box, tutorial or book the run
    /// opened: it waits under that menu, as it does when one opens over the Pip-Boy outside
    /// Party mode ([`Game::pipboy_under_message`]). Any other menu (a guest's campfire
    /// opening the recipe menu, #8569) replaces it as a second menu does, and the Pip-Boy is
    /// closed for the host with its close event, so the engine lowers the arm and the run's
    /// menu takes input; it is never dropped silently while the arm stays up (#9274)
    /// [design: closing is the simpler of closing it and holding the run's menu until the
    /// host leaves the Pip-Boy, and the host can always leave the run's menu as any other].
    fn party_restore_host_menu(&mut self, host_menu: Option<u16>) {
        use crate::game::menus;
        let Some(host) = host_menu else { return };
        match self.menu {
            None => self.menu = Some(host),
            // The run opened a Pip-Boy page itself: the Pip-Boy is still up, as the open menu.
            Some(m) if menus::is_pipboy(m) => {}
            Some(menus::MESSAGE | menus::TUTORIAL | menus::BOOK) if self.menu_under.is_none() => self.menu_under = Some(host),
            Some(_) => {
                self.emit(EventKind::MenuClosed { menu: host });
                self.jip_menu_event("menuclose", host);
            }
        }
    }

    /// Say the running conversation's lines to their end (a request's whole run): each
    /// response is skipped over as the player's click would. The lines said since the
    /// conversation had `before` lines are added to `lines`. Stops at the choices, at an end,
    /// or when a menu or loading screen holds the game or [`MAX_STEPS`] lines are said.
    fn party_run(&mut self, lines: &mut Vec<(FormId, FormId)>, before: u32) {
        let mut done = before;
        for _ in 0..MAX_STEPS * 4 {
            let Some(c) = self.dialogue.as_ref() else { return };
            let Some(l) = c.line.as_ref() else { return };
            if c.lines > done {
                lines.push((l.topic, l.info));
                done = c.lines;
                if lines.len() >= MAX_STEPS {
                    break;
                }
            }
            if !self.skip_response() {
                break;
            }
        }
        // Held by a menu, or a chain that does not end: the talk ends here.
        if self.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            self.end_dialogue_as(ended::LEFT);
        }
    }

    /// The reply for a conversation after its lines: the choices, or the end.
    fn party_then(&mut self, guest: u8, conv: Option<Conversation>, speaker: FormId) -> Then {
        let conv = conv.map(|mut c| {
            let hidden = self.party_host_only();
            c.choices.retain(|ch| !hidden.contains(&ch.info));
            c
        });
        match conv {
            Some(c) if !c.choices.is_empty() => {
                let then = Then::Choices { choices: c.choices.clone(), topic_list: c.topic_list };
                self.party.talks.insert(guest, HostTalk { conv: c, speaker });
                then
            }
            _ => {
                self.party.talks.remove(&guest);
                Then::Ended
            }
        }
    }

    /// The speakers of every conversation but guest `except`'s: the host's own and the other
    /// guests'.
    fn party_speakers(&self, except: u8) -> Vec<FormId> {
        let own = self.dialogue.as_ref().map(|c| self.talker(c.actor).0);
        own.into_iter().chain(self.party.talks.iter().filter(|(g, _)| **g != except).map(|(_, t)| t.speaker)).collect()
    }

    /// Whether a guest's conversation is open on this host.
    pub(crate) fn party_talks_open(&self) -> bool {
        !self.party.talks.is_empty()
    }

    /// Whether a guest's conversation open on this host is with `actor`.
    pub(crate) fn party_talks_with(&self, actor: FormId) -> bool {
        let actor = self.talker(actor).0;
        self.party.talks.values().any(|t| t.speaker == actor)
    }

    /// Whether the host's game holds every guest request ([`Refusal::HostBusy`]): a loading
    /// screen, or an open menu that is not one of the Pip-Boy's pages. The Pip-Boy is only
    /// the host's own screen and the guest's run sets it aside ([`Game::party_swap`]), so a
    /// host reading its map does not stop a guest's talk (#8167) [design].
    pub fn party_held(&self) -> bool {
        self.loading || self.menu.is_some_and(|m| !crate::game::menus::is_pipboy(m))
    }

    /// Take what guest `guest` says of its character: values within the game's ranges
    /// (S.P.E.C.I.A.L. 1-10, skills 0-100, karma within iKarmaMin and iKarmaMax, else -1000 to
    /// 1000) for the codes of
    /// [`trait_codes`], and perks the game's data knows, at a rank it allows. Anything else is
    /// left out.
    pub fn party_set_traits(&mut self, guest: u8, told: &Told) {
        let (stats, perks) = (&told.stats, &told.perks);
        use crate::actor_values::{KARMA, SKILLS, SPECIALS};
        let codes = trait_codes();
        let mut t = Traits::default();
        for &(code, v) in stats {
            if !codes.contains(&code) || !v.is_finite() {
                continue;
            }
            let v = f64::from(v);
            let v = if code == KARMA {
                let max = self.world.setting_f32("iKarmaMax").map_or(1000.0, f64::from);
                let min = self.world.setting_f32("iKarmaMin").map_or(-1000.0, f64::from);
                v.min(max).max(min)
            } else if SPECIALS.contains(&code) {
                v.clamp(1.0, 10.0)
            } else if SKILLS.contains(&code) {
                v.clamp(0.0, 100.0)
            } else {
                continue;
            };
            t.stats.insert(code, v);
        }
        for &(perk, rank) in perks.iter().take(PERKS_MAX) {
            if let Some(def) = self.data.perks.get(&perk) {
                if (1..=def.ranks.max(1)).contains(&rank) {
                    t.perks.insert(perk, rank);
                }
            }
        }
        // Shared faction standing: the guest's talk reads the host's fame and infamy
        // (`crate::coop_standing`), so its own are left out.
        let reps = if self.coop_standing.on { &[][..] } else { &told.reps[..] };
        for &(r, [infamy, fame]) in reps.iter().take(REPS_MAX) {
            if self.data.reputations.contains_key(&r) && infamy.is_finite() && fame.is_finite() {
                t.reps.insert(r, [f64::from(infamy).clamp(0.0, REP_LIMIT), f64::from(fame).clamp(0.0, REP_LIMIT)]);
            }
        }
        self.party.traits.insert(guest, t);
    }

    /// A guest: what this game's player is, for [`Game::party_set_traits`] on the host.
    pub fn party_my_traits(&mut self) -> Told {
        let stats = trait_codes()
            .into_iter()
            .filter_map(|c| crate::functions::actor::actor_value(self, FormId::PLAYER_REF, c).ok().map(|v| (c, v as f32)))
            .collect();
        let perks = self.player.perks.iter().take(PERKS_MAX).map(|(p, r)| (*p, *r)).collect();
        let held: Vec<FormId> = self.player.reputation.keys().chain(self.player.reputation_hidden.keys()).copied().collect::<std::collections::BTreeSet<_>>().into_iter().take(REPS_MAX).collect();
        let reps = held
            .into_iter()
            .map(|r| {
                let [i, f] = crate::functions::reputation_real(self, r);
                (r, [i as f32, f as f32])
            })
            .collect();
        Told { stats, perks, reps }
    }

    /// Where guest `guest` is: the pose the host heard of it (`party.spots`), else where its actor
    /// in this world `at` stands.
    fn party_spot(&self, guest: u8, at: Option<FormId>) -> Option<(FormId, [f32; 3])> {
        self.party.spots.get(&guest).copied().or_else(|| at.and_then(|a| self.space_pos(a)))
    }

    /// Whether `place` is within `reach` of guest `guest`: no place known for the guest is
    /// [`Refusal::NoPlace`], not "out of reach". An out-of-reach refusal is logged with both
    /// places and where the guest's came from.
    pub(crate) fn party_reach(&self, guest: u8, at: Option<FormId>, place: FormId, reach: f32) -> Result<(), Refusal> {
        let Some(from) = self.party_spot(guest, at) else {
            tracing::info!("party mode: no place is known for guest {guest} (no pose heard, actor {at:?} not placed)");
            return Err(Refusal::NoPlace);
        };
        // A drawn place is in the space the engine draws (`party.drawn_space`), else the host
        // player's space in the world's state, else the actor's own space. The world's state
        // can keep an actor the AI walks out of one cell in the cell it left
        // (Sunny walking the player out of the Prospector Saloon still stood in the saloon by it,
        // so a guest beside her at the campfire was out of reach [observed: player's log,
        // 0.10.0]). An actor the host does not draw is where the host simulates it round the
        // guests (`party.undrawn`): the world's state only moves a guest's follower when its
        // leader changes space, so out in the world it keeps a place it left long ago
        // [observed: player's log, 0.10.0].
        let (to, source) = if let Some(&feet) = self.party.drawn.get(&place) {
            (self.party.drawn_space.or_else(|| self.space_pos(FormId::PLAYER_REF).map(|(space, _)| space)).or_else(|| self.space_pos(place).map(|(space, _)| space)).map(|space| (space, feet)), "drawn")
        } else if let Some(&spot) = self.party.undrawn.get(&place) {
            (Some(spot), "simulated")
        } else {
            (self.space_pos(place), "in the world's state")
        };
        if within(Some(from), to, reach) {
            return Ok(());
        }
        let told = if self.party.spots.contains_key(&guest) { "its pose" } else { "its actor" };
        tracing::info!("party mode: guest {guest} is at {from:?} ({told}), {place} is at {to:?} ({source}): out of reach ({reach})");
        Err(Refusal::OutOfReach)
    }

    /// Guest `guest` (its actor in this world `at`, its items `items`) asks to talk to
    /// `actor`: the host checks the request and, if it stands, runs the greeting. The check
    /// is the module notes' one; a conversation of this guest's that was open is closed first.
    pub fn party_open(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, actor: FormId) -> Reply {
        self.party_open_topic(guest, at, items, actor, None)
    }

    /// [`Game::party_open`] on `topic` (none: the greeting): a guest's script force greet
    /// names one (StartConversation's topic) [design: the host's world says what the
    /// guest's script asked for, #7518].
    pub fn party_open_topic(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, actor: FormId, topic: Option<FormId>) -> Reply {
        let (speaker, through) = self.talker(actor);
        let place = through.unwrap_or(speaker);
        if let Err(why) = self.party_reach(guest, at, place, TALK_REACH) {
            return Reply::refused(why);
        }
        if self.party_held() {
            return Reply::refused(Refusal::HostBusy);
        }
        let already = self.party.talks.get(&guest).is_some_and(|t| t.speaker == speaker);
        let heard: Vec<FormId> = self.coop_talking.iter().map(|t| self.talker(*t).0).collect();
        if !talk_free(speaker, &self.party_speakers(guest), &heard, already) {
            return Reply::refused(Refusal::Busy);
        }
        self.party.talks.remove(&guest);
        self.party_echo_stop(guest);
        let mut lines = Vec::new();
        let mut why = None;
        self.party.acting_at = at;
        let (started, conv, items_after) = self.party_swap(guest, items, None, |g| {
            // A script's scene is not held by the story gate, nor is a guest's talk: the
            // guest is where the NPC is.
            let r = g.start_script_dialogue(actor, topic);
            if r.is_ok() && g.dialogue.is_some() {
                g.party_run(&mut lines, 0);
                g.party_add_services(speaker, false);
            } else if let (Ok(info), Some(greeting)) = (&r, g.data.greeting) {
                // A greeting with the Goodbye flag is just said, no conversation opens
                // ([`Game::open_dialogue`]): the guest hears that line, and is offered
                // what a guest is offered without Party mode (trade, Caravan, chips)
                // [design: Party mode lifts the default's limit, it does not narrow it].
                // With none of that, the talk is over, as it is for a player of one game.
                lines.push((greeting, *info));
                // The line is the guest's to hear through the reply: the speech the host's
                // own game started for it is finished here (its end script, unless Run
                // Immediately ran it) and taken away, so the host and the guest's game do not
                // hear it a second time.
                if let Some(k) = g.speech.iter().position(|s| s.speaker == speaker && s.info == *info && !s.remote) {
                    g.end_line(k);
                }
                g.party_services_talk(speaker, through);
            } else if r.is_err() && g.party_could_talk(actor) {
                // No line to say to this player: the guest still has the trade it would
                // have without Party mode (`Game::guest_opening`).
                g.party_services_talk(speaker, through);
            }
            // Refused: what held each line back, judged as the guest's talk was (its items,
            // its character, its place) (#8918).
            if let (Err(e), None) = (&r, &g.dialogue) {
                why = Some(g.party_why_refused(actor, topic, e));
            }
            r
        });
        self.party.acting_at = None;
        match started {
            r if conv.is_some() || (r.is_ok() && !lines.is_empty()) => {
                let then = self.party_then(guest, conv, speaker);
                self.party_echo(guest, speaker, at, &lines);
                Reply { lines, then, items: items_after }
            }
            r => {
                let why = why.unwrap_or_else(|| format!("{r:?}, no line said"));
                tracing::info!("party mode: {} has nothing to say to guest {guest}: {why}", self.data.name(speaker));
                Reply::refused(Refusal::NothingToSay)
            }
        }
    }

    /// Why the host's `actor` opened no conversation of `topic` (none: the greeting) for the
    /// acting guest, `refused` being what the opening said: the line the dialogue debugger
    /// gives (`Game::why_nothing_to_say`) when the actor had no line, else `refused` alone
    /// (not there, unconscious …). Run inside [`Game::party_swap`].
    fn party_why_refused(&mut self, actor: FormId, topic: Option<FormId>, refused: &str) -> String {
        let (speaker, through) = self.talker(actor);
        let Some(topic) = topic.or(self.data.greeting) else { return refused.to_string() };
        if !refused.contains("has no line") {
            return refused.to_string();
        }
        // As the opening chose: IsActorTalkingThroughActivator holds while the lines are judged.
        let outer = std::mem::replace(&mut self.talking_through, through.map(|t| (speaker, t)));
        let why = self.why_nothing_to_say(speaker, Some(FormId::PLAYER_REF), topic);
        self.talking_through = outer;
        why
    }

    /// The reference whose place a condition on `r`'s place reads (GetInCell, GetDistance,
    /// GetInSameCell …): while a guest's request runs on the host, a condition on the
    /// player's place reads that guest's actor ([`PartyState::acting_at`]), the player of
    /// that talk; anything else, and a script's own call, reads `r` [design: the guest stands
    /// for the player as its items and character do (module notes); the original has one
    /// player, who is always where its conversation is; #8918]. A guest actor the world has
    /// no place for leaves the player's.
    pub(crate) fn party_place_of(&self, in_condition: bool, r: FormId) -> FormId {
        match self.party.acting_at {
            Some(a) if in_condition && r == FormId::PLAYER_REF && self.party.acting.is_some() && self.cell_of(a).is_some() => a,
            _ => r,
        }
    }

    /// Guest `guest` (at `at`, with `items`) picks entry `index` (the line `info`) of the
    /// choices it was offered: the host runs it. Refused when the guest has no talk open,
    /// is farther than [`PICK_REACH`], the entry is not the one offered at that place, or
    /// the line cannot be said now with the guest's items.
    pub fn party_pick(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, index: usize, info: FormId) -> Reply {
        let Some(talk) = self.party.talks.get(&guest).cloned() else { return Reply::refused(Refusal::NoTalk) };
        let place = talk.conv.through.unwrap_or(talk.speaker);
        if let Err(why) = self.party_reach(guest, at, place, PICK_REACH) {
            self.party.talks.remove(&guest);
            return Reply::refused(why);
        }
        if self.party_held() {
            return Reply::refused(Refusal::HostBusy);
        }
        // A list longer than the message holds is cut in the middle (the way out is kept), so
        // the guest's index may be short of the host's: the line is found by what was offered.
        let index = match talk.conv.choices.get(index) {
            Some(c) if c.info == info => index,
            _ => match talk.conv.choices.iter().position(|c| c.info == info) {
                Some(at) => at,
                None => return Reply::refused(Refusal::NotAvailable),
            },
        };
        let actor = talk.conv.actor;
        // A companion's own hire or fire line is the guest's, not the host's (module notes).
        if let Some(r) = self.party_companion_pick(guest, at, talk.speaker, info) {
            return r;
        }
        let before = talk.conv.lines;
        self.party_echo_stop(guest);
        let mut lines = Vec::new();
        self.party.acting_at = at;
        let (picked, conv, items_after) = self.party_swap(guest, items, Some(talk.conv), |g| {
            // Still sayable for what the guest carries now (a key item may have gone).
            if !g.can_say(actor, Some(FormId::PLAYER_REF), info) {
                return Err(Refusal::NotAvailable);
            }
            match g.choose(index) {
                Ok(_) => {
                    g.party_run(&mut lines, before);
                    g.party_add_services(actor, true);
                    Ok(())
                }
                Err(_) => Err(Refusal::NotAvailable),
            }
        });
        self.party.acting_at = None;
        match picked {
            Ok(()) => {
                let then = self.party_then(guest, conv, talk.speaker);
                self.party_echo(guest, talk.speaker, at, &lines);
                Reply { lines, then, items: items_after }
            }
            Err(why) => Reply::refused(why),
        }
    }

    /// The character guest `guest` plays, by its actor in this world `at`: the leader whose
    /// stand-in that actor is (`Game::coop_party`'s stand-ins, which the engine sets each
    /// frame for the guests in the session).
    fn party_leader(&self, at: Option<FormId>) -> Option<CharacterId> {
        let at = at?;
        self.coop_party.stand_ins.iter().find(|(_, s)| **s == at).map(|(c, _)| *c)
    }

    /// Guest `guest` picked `info` of `speaker`, a companion's own hire or fire line
    /// ([`Game::coop_companion_lines`]): `None` for any other line. The host runs it as the
    /// companions' wire does ([`Game::coop_companion_line`]), with the guest as the
    /// companion's leader and that guest's own party limits, so the companion joins the
    /// guest's party (module notes, "Companions"). The talk is over when it ran, as a hire
    /// line ends the talk without Party mode; refused, the talk stays and the line is left
    /// out. A guest whose character the host does not know is refused: the line is never
    /// run as the host's.
    fn party_companion_pick(&mut self, guest: u8, at: Option<FormId>, speaker: FormId, info: FormId) -> Option<Reply> {
        self.coop_companion_lines().lines.get(&info)?;
        let name = self.data.name(speaker);
        let Some(leader) = self.party_leader(at) else {
            tracing::info!("party mode: guest {guest} picked {name}'s companion line {info}, but no character is known for its actor {at:?}: refused");
            return Some(Reply::refused(Refusal::NotAvailable));
        };
        match self.coop_companion_line(leader, speaker, info) {
            Ok(joined) => {
                self.party.talks.remove(&guest);
                let what = if joined { "joins" } else { "leaves" };
                tracing::info!("party mode: guest {guest} picked {name}'s companion line {info}: {name} {what} its party");
                Some(Reply { lines: Vec::new(), then: Then::Ended, items: Vec::new() })
            }
            Err(why) => {
                tracing::info!("party mode: guest {guest} picked {name}'s companion line {info}: refused ({why})");
                Some(Reply::refused(Refusal::NotAvailable))
            }
        }
    }

    /// Guest `guest`'s conversation is over (it left, or walked away): forgotten. No result
    /// script runs, as for a player who leaves a conversation.
    pub fn party_leave(&mut self, guest: u8) -> bool {
        // The line being said ends as it would; the rest is not said.
        if let Some(e) = self.party.echo.get_mut(&guest) {
            e.queue.clear();
        }
        let Some(talk) = self.party.talks.remove(&guest) else { return false };
        // Its Dialogue package is done with the conversation, as when any player leaves one
        // (`Game::end_dialogue_as`, #6807).
        self.let_go_talked_package(talk.conv.actor);
        true
    }

    /// The host's world says guest `guest`'s reply `lines` after it, `speaker` to the guest's
    /// actor `target` (module notes); what was left of the one before is gone.
    fn party_echo(&mut self, guest: u8, speaker: FormId, target: Option<FormId>, lines: &[(FormId, FormId)]) {
        self.party_echo_stop(guest);
        if !lines.is_empty() {
            self.party.echo.insert(guest, Echo { speaker, target, queue: lines.iter().copied().collect(), saying: None });
        }
    }

    /// Guest `guest`'s talk is said no more in the host's world: the line being said is cut
    /// (no script runs: it ran with the talk) and the rest dropped.
    fn party_echo_stop(&mut self, guest: u8) {
        let Some(e) = self.party.echo.remove(&guest) else { return };
        if let Some(info) = e.saying {
            self.cut_line_where(|s| !s.remote && s.speaker == e.speaker && s.info == info);
        }
    }

    /// The host, each frame: each guest's talk says its next line once the one before is
    /// over (module notes). A speaker saying a line of its own waits for it.
    pub fn party_echo_tick(&mut self) {
        let guests: Vec<u8> = self.party.echo.keys().copied().collect();
        for guest in guests {
            let Some(e) = self.party.echo.get(&guest) else { continue };
            let speaker = e.speaker;
            if self.speech.iter().any(|s| s.speaker == speaker) {
                continue;
            }
            let Some(e) = self.party.echo.get_mut(&guest) else { continue };
            let Some((topic, info)) = e.queue.pop_front() else {
                self.party.echo.remove(&guest);
                continue;
            };
            e.saying = Some(info);
            let target = e.target;
            self.say_line_heard(speaker, target, topic, info);
        }
    }

    // ---- the guest -----------------------------------------------------------------

    /// This game's player asks to talk to `actor` and the host runs the talk: the request
    /// goes out and nothing opens until the answer. Called from the conversation's start in
    /// a guest with party mode on.
    pub(crate) fn party_ask_open(&mut self, actor: FormId) -> Result<(FormId, Option<u32>), String> {
        // A talk record with no conversation on screen is left over: it would hold every
        // later request back.
        if self.dialogue.is_none() && self.party.guest.take().is_some() {
            tracing::info!("party mode: a talk with no conversation open was dropped");
        }
        if self.party.opening.is_some() || self.party.guest.is_some() {
            return Err("a conversation is waiting for the host".into());
        }
        self.party_ask_host(actor, None)
    }

    /// A script's force greet of this player (StartConversation) on a guest with party mode
    /// on: asked of the host as [`Game::party_ask_open`], with the script's `topic` (none:
    /// the greeting). A refusal is logged, not shown: the player asked for nothing.
    pub(crate) fn party_ask_open_topic(&mut self, actor: FormId, topic: Option<FormId>) -> Result<(FormId, Option<u32>), String> {
        if self.party.opening.is_some() || self.party.guest.is_some() {
            return Err("a conversation is waiting for the host".into());
        }
        self.party_ask_host(actor, Some(topic))
    }

    /// The open request sent to the host, at most one each [`MIN_GAP`]: `forced` is a script's
    /// force greet and its topic, `None` the player's own ask.
    fn party_ask_host(&mut self, actor: FormId, forced: Option<Option<FormId>>) -> Result<(FormId, Option<u32>), String> {
        if self.party.clock < self.party.next_ask {
            return Err("asked again too soon: the last request was a moment ago".into());
        }
        let now = self.party.clock;
        self.party.opening = Some((actor, now));
        self.party.opening_forced = forced;
        self.party.next_ask = now + MIN_GAP;
        self.party.out.push(Request::Open { actor, topic: forced.flatten() });
        Ok((FormId(0), None))
    }

    /// The host's answer to a request this game no longer waits for (it gave up, or asked
    /// again since): only its item changes are taken, which the host's world has made already;
    /// its lines and choices are for a talk that is gone.
    pub fn party_reply_late(&mut self, reply: &Reply) {
        if !reply.items.is_empty() {
            self.party_apply_items(&reply.items);
        }
    }

    /// Each dialogue or menu reply starts its own stream of trait changes.
    pub fn party_begin_traits(&mut self) {
        self.party.karma_decisions.clear();
    }

    fn party_take_karma(&mut self, source: Source) -> bool {
        if let Some(&(_, take)) = self.party.karma_decisions.iter().find(|(s, _)| *s == source) {
            return take;
        }
        let take = self.player.claims.karma_arrived(source);
        self.party.karma_decisions.push((source, take));
        take
    }

    /// A guest: the host ran a result script for this game's character and changed its karma,
    /// perks or reputations: the same change is made here (#8660). What the host sent is held to
    /// what the game knows: a perk or reputation this game's data does not have is left out.
    /// A perk is set to its rank: the quest stages a rank sets ran on the host. It counts as
    /// the host's story ([`crate::coop_story`]), taken back when the guest leaves unless its
    /// claimed stages keep it. Karma and perks that name their source are left out when this
    /// character's own world replayed that source already (`crate::coop_joint::LiveAward`).
    pub fn party_apply_traits(&mut self, c: &TraitChange) {
        if c.is_empty() {
            if let Some(source) = c.source {
                self.party_take_karma(source);
            }
            return;
        }
        if c.karma.is_finite() && c.karma != 0.0 && c.source.is_none_or(|s| self.party_take_karma(s)) {
            let max = self.world.setting_f32("iKarmaMax").map_or(1000.0, f64::from);
            let min = self.world.setting_f32("iKarmaMin").map_or(-1000.0, f64::from);
            let span = (max - min).max(0.0);
            self.change_karma(c.karma.clamp(-span, span), "a result script the host ran for this game's character");
        }
        for &(perk, rank) in c.perks.iter().take(PERKS_MAX) {
            let Some(max) = self.data.perks.get(&perk).map(|d| d.ranks.max(1)) else { continue };
            let rank = rank.min(max);
            if rank > 0 && c.source.is_some_and(|s| !self.player.claims.perk_arrived(s, perk, rank)) {
                continue;
            }
            let was = self.player.perks.get(&perk).copied().unwrap_or(0);
            if self.coop_guest {
                self.coop_story.record_perk(perk, was);
            }
            if rank == 0 {
                self.player.perks.remove(&perk);
                self.player.perk_order.retain(|&p| p != perk);
                continue;
            }
            self.player.perks.insert(perk, rank);
            if was == 0 {
                self.player.perk_order.retain(|&p| p != perk);
                self.player.perk_order.push(perk);
            }
            tracing::info!("party mode: the host's script set this game's character's perk {} to rank {rank}", self.data.name(perk));
        }
        for &(r, d) in c.reps.iter().take(REPS_MAX) {
            if !self.data.reputations.contains_key(&r) {
                continue;
            }
            for (axis, v) in d.into_iter().enumerate() {
                if v.is_finite() && v != 0.0 {
                    crate::functions::reputation::change(self, r, axis, v.clamp(-REP_LIMIT, REP_LIMIT));
                }
            }
        }
    }

    /// The host answered. A guest that waited to open takes the conversation up; one in a
    /// conversation says the lines and shows the choices (module notes).
    pub fn party_reply(&mut self, reply: Reply) {
        if !reply.items.is_empty() {
            self.party_apply_items(&reply.items);
        }
        if let Then::Refused(why) = reply.then {
            if self.party.opening.take().is_some() {
                if self.party.opening_forced.take().is_some() {
                    tracing::info!("party mode: the host did not open the script's force greet: {why:?}");
                } else {
                    self.party.refused = Some(why);
                }
                return;
            }
            // A pick the host would not run: the choices stay as they were, so the ones the
            // pick took off the screen are put back; a line the host cannot say now is left
            // out, so it is not asked for again and again.
            let Some(talk) = self.party.guest.as_mut() else {
                return;
            };
            talk.waiting = None;
            let (held, picked) = (talk.held.take(), talk.picked.take());
            // The player's Goodbye closes the talk whatever the host said; the host is told.
            if picked.is_some_and(|(_, goodbye)| goodbye) {
                self.party.closing = false;
                self.end_dialogue_as(ended::GOODBYE);
                return;
            }
            self.party.notice = Some(Notice::PickRefused(why));
            let unsayable = matches!(why, Refusal::NotAvailable | Refusal::NothingToSay);
            if let Some(c) = self.dialogue.as_mut() {
                c.ending = false;
                if let Some(mut held) = held.filter(|_| c.choices.is_empty()) {
                    if let Some((info, _)) = picked.filter(|_| unsayable) {
                        held.retain(|ch| ch.info != info);
                    }
                    c.choices = held;
                }
            }
            let nothing_left = self.dialogue.as_ref().is_some_and(|c| c.choices.is_empty());
            if matches!(why, Refusal::NoTalk | Refusal::OutOfReach | Refusal::Off | Refusal::NoPlace) {
                self.party.closing = true;
                self.end_dialogue_as(ended::LEFT);
                self.party.closing = false;
            } else if nothing_left {
                // No choice is left to make: over, the host told.
                self.party.closing = false;
                self.end_dialogue_as(ended::NO_CHOICES);
            } else {
                self.dialogue_transition();
            }
            return;
        }
        if let Some((actor, _)) = self.party.opening.take() {
            if self.dialogue.is_some() {
                return;
            }
            self.dialogue = Some(Conversation { actor, through: None, line: None, choices: Vec::new(), topic_list: false, lines: 0, then: None, ending: false });
            self.party.guest = Some(GuestTalk::default());
            let topic = self.party.opening_forced.take().flatten().or(self.data.greeting).unwrap_or(FormId(0));
            self.emit(EventKind::DialogueStarted { actor, topic });
            self.consume_wake_talk(actor);
        }
        let Some(talk) = self.party.guest.as_mut() else { return };
        talk.waiting = None;
        talk.held = None;
        talk.picked = None;
        talk.local = None;
        talk.queue = reply.lines.into_iter().collect();
        talk.then = Some(reply.then);
        if let Some(c) = self.dialogue.as_mut() {
            c.ending = false;
        }
        self.party_next();
    }

    /// Say the next queued line, or, when none is left, show the choices or end the talk.
    fn party_next(&mut self) {
        let Some(actor) = self.dialogue.as_ref().map(|c| c.actor) else { return };
        let Some(talk) = self.party.guest.as_mut() else { return };
        if let Some((topic, info)) = talk.queue.pop_front() {
            self.speak(actor, topic, info);
            return;
        }
        match talk.then.take() {
            Some(Then::Choices { choices, topic_list }) => {
                if let Some(c) = self.dialogue.as_mut() {
                    c.line = None;
                    c.choices = choices.clone();
                    c.topic_list = topic_list;
                    c.ending = false;
                }
                self.emit(EventKind::ChoicesOffered { actor, choices });
                self.dialogue_transition();
            }
            _ => {
                self.party.closing = true;
                self.end_dialogue_as(ended::GOODBYE);
                self.party.closing = false;
            }
        }
    }

    /// A line of the talk is over (the engine's `finish_line`, a guest in party mode): its
    /// own (trade, Caravan, chips) runs its end script here, then ends on Goodbye or restores
    /// the same choices. The host's lines run no scripts here and the next goes on.
    pub(crate) fn party_line_over(&mut self, actor: FormId, topic: FormId, info: FormId) {
        let local = self.party.guest.as_ref().and_then(|t| t.local.clone());
        if let Some(c) = self.dialogue.as_mut() {
            c.line = None;
        }
        self.emit(EventKind::LineEnded { speaker: actor, info, cut: false });
        let Some(choices) = local else {
            self.party_next();
            return;
        };
        let dv = self.dialogue_view();
        let leaves = if let Some(def) = dv.info(&info) {
            if !def.has(crate::data::info_flag::RUN_IMMEDIATELY) {
                self.run_line_result(actor, def, info, true);
            }
            // A trade its begin script asked for opens now (#9764), before the talk may end.
            self.open_held_barter();
            self.ends_conversation(actor, topic, def)
        } else {
            false
        };
        if let Some(t) = self.party.guest.as_mut() {
            t.local = None;
        }
        // A Goodbye ends the talk after its result runs, leaving any menu it opened up.
        if leaves {
            // The host still holds this guest's talk: ending it here tells the host (Leave).
            self.end_dialogue_as(ended::GOODBYE);
            return;
        }
        if let Some(c) = self.dialogue.as_mut().filter(|c| c.actor == actor) {
            c.choices = choices;
            c.ending = false;
        }
        self.dialogue_transition();
    }

    /// The player picks entry `index` in a talk the host runs: a line of this game's own
    /// (trade, Caravan, chips) is said here even if it ends the talk. Any other line is
    /// asked of the host.
    pub(crate) fn party_choose(&mut self, index: usize) -> Result<FormId, String> {
        let c = self.dialogue.as_ref().ok_or("no conversation is running")?;
        if self.party.guest.as_ref().is_some_and(|t| t.waiting.is_some()) {
            return Err("the host has not answered the last pick yet".into());
        }
        if c.line.is_some() || c.ending {
            return Err("the actor is still speaking".into());
        }
        if self.party.clock < self.party.next_ask {
            return Err("picked again too soon: the last request was a moment ago".into());
        }
        let actor = c.actor;
        let choice = c.choices.get(index).cloned().ok_or_else(|| format!("no choice {index} ({} offered)", c.choices.len()))?;
        let all = c.choices.clone();
        self.emit(EventKind::ChoiceMade { actor, index, topic: choice.topic, info: choice.info });
        // A companion's hire or fire line the host offered this guest goes over the
        // companions' wire, as without Party mode (`Game::choose`), and the talk ends: the
        // host runs it with this guest as the leader (module notes, "Companions").
        if self.coop_view.offers.get(&actor).is_some_and(|v| v.contains(&choice.info)) {
            self.coop_view.out.push(crate::coop_companions::Request::Line { actor, info: choice.info });
            self.party.next_ask = self.party.clock + MIN_GAP;
            self.end_dialogue_as(ended::GOODBYE);
            return Ok(choice.info);
        }
        if self.guest_lines().contains(&choice.info) {
            if let Some(t) = self.party.guest.as_mut() {
                t.local = Some(all);
            }
            self.speak(actor, choice.topic, choice.info);
            return Ok(choice.info);
        }
        let now = self.party.clock;
        self.party.next_ask = now + MIN_GAP;
        if let Some(t) = self.party.guest.as_mut() {
            t.waiting = Some(now);
            t.picked = Some((choice.info, choice.goodbye));
        }
        if let Some(c) = self.dialogue.as_mut() {
            let held = std::mem::take(&mut c.choices);
            if let Some(t) = self.party.guest.as_mut() {
                t.held = Some(held);
            }
            c.ending = true;
        }
        self.party.out.push(Request::Pick { index, info: choice.info });
        Ok(choice.info)
    }

    /// The host did not answer in [`WAIT`] seconds: the talk is given up and the player told;
    /// a Goodbye it did not answer in [`GOODBYE_WAIT`] closes the talk. Called each frame,
    /// after the engine set [`PartyState::clock`].
    pub fn party_tick(&mut self) {
        let now = self.party.clock;
        if self.party.opening.is_some_and(|(_, at)| (now - at).abs() > WAIT) {
            self.party.opening = None;
            self.party.opening_forced = None;
            self.party.notice = Some(Notice::NoAnswer);
        }
        let Some(t) = self.party.guest.as_ref() else { return };
        let Some(at) = t.waiting else { return };
        let goodbye = t.picked.is_some_and(|(_, g)| g);
        if goodbye && (now - at).abs() > GOODBYE_WAIT {
            self.party.closing = false;
            self.end_dialogue_as(ended::GOODBYE);
        } else if (now - at).abs() > WAIT {
            self.party.notice = Some(Notice::NoAnswer);
            self.party.closing = false;
            self.end_dialogue_as(ended::LEFT);
        }
    }

    /// The host's change to this player's items (a key item delivered, a reward): taken and
    /// given on this game's player as they are. They are the character's own, not the host's
    /// story's, so they are not undone when the guest leaves.
    pub(crate) fn party_apply_items(&mut self, items: &[(FormId, i32)]) {
        for &(item, n) in items {
            let r = if n < 0 { self.world.remove_item(FormId::PLAYER_REF, item, -n).map(|_| ()) } else { self.world.add_item(FormId::PLAYER_REF, item, n).map(|_| ()) };
            if let Err(e) = r {
                tracing::warn!("party mode: the host's change of {item} by {n} did not apply: {e}");
                continue;
            }
            if n > 0 {
                self.emit(EventKind::ItemAdded { to: FormId::PLAYER_REF, item, count: n, silent: false });
            } else {
                self.emit(EventKind::ItemRemoved { from: FormId::PLAYER_REF, item, count: -n, silent: false });
            }
        }
    }
}

#[cfg(test)]
#[path = "coop_party_perk_tests.rs"]
mod coop_party_perk_tests;

#[cfg(test)]
#[path = "coop_party_traits_tests.rs"]
mod coop_party_traits_tests;

#[cfg(test)]
#[path = "coop_party_menu_swap_tests.rs"]
mod coop_party_menu_swap_tests;
