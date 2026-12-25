//! Party mode, the engine side (`fnv_game::coop_party` has the rules; docs/design/coop-quest-sync.md §8):
//! the host's lobby choice and the messages a guest's game and
//! the host's send each other for a conversation the host runs.
//!
//! - **The choice** (the lobby settings row [`KEY`], `crate::lobby_settings`): off by default, the
//!   host's own row counts for the whole party; a guest reads what the host told it, with the
//!   other rows.
//! - **Independent of Quest sync**: the host's world advances whoever moves a quest; what a
//!   guest's own save keeps of it follows that guest's Quest sync choice, as it always did.
//! - **The messages** ([`Msg`], actions of game [`game::PARTY`](crate::coop_tables::game::PARTY)):
//!   a guest sends its items ([`Msg::Items`], the player's place for the request), then its
//!   request ([`Msg::Open`], [`Msg::Pick`], [`Msg::Leave`], [`Msg::Activate`], [`Msg::Button`]);
//!   the host answers a guest alone with [`Msg::Reply`] or [`Msg::MenuReply`]. The host's own
//!   game applies them with `Game::party_open` and the others; every check is there, and the
//!   host's guard only checks that a blob parses and is for the host.
//!
//! Log: `party mode: ...`.

use crate::coop_tables::{game, Tables, R, W};
use crate::lobby_settings::LobbySettings;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::PlaySet;
use bevy::prelude::*;
use fnv_game::coop_joint::Source;
use fnv_game::coop_party::{Notice, Refusal, Reply, Request, Then};
use fnv_game::coop_party_menu::{MenuReply, MenuThen, BUTTONS_MAX};
use fnv_game::dialogue::{Challenge, Choice};
use fnv_sim::FormId;
use fnv_util::words::tr;
use std::collections::HashMap;

/// The Lobby row's and the test aid's name.
pub const KEY: &str = "party-mode";

/// Items one [`Msg::Items`] carries at most (a blob is at most `nvf_coop::action::BLOB_MAX`)
/// [design: eight bytes an item, so a message stays well under the blob's size].
pub const ITEMS_PER_MSG: usize = 100;
/// Item kinds a guest's snapshot holds at most ([`ITEMS_PER_MSG`] times 8) [design: more than
/// a character carries kinds of].
pub const ITEMS_MAX: usize = 800;
/// The most lines a [`Msg::Reply`] carries [design: the most one request's answer holds, a chain
/// of lines being cut at `fnv_game::coop_party::MAX_STEPS`, so this is that many; a longer one
/// is a malformed message, and 32 lines of 8 bytes stay far under the blob's size].
pub const LINES_MAX: usize = fnv_game::coop_party::MAX_STEPS;
/// The most choices a [`Msg::Reply`] carries [design: the most one question offers; a longer list
/// is cut, and a longer one on the wire is a malformed message].
pub const CHOICES_MAX: usize = 16;
/// The most item changes a [`Msg::Reply`] carries [design: the most one answer gives or takes; a
/// longer list is cut, and a longer one on the wire is a malformed message].
pub const CHANGES_MAX: usize = 32;

/// Whether party mode is on for this game: the lobby row (the host's word for a guest).
fn party_on(lobby: Option<&LobbySettings>) -> bool {
    lobby.is_some_and(|l| l.on(KEY))
}

// ---- the messages --------------------------------------------------------------------

/// A message of game [`game::PARTY`].
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// A guest's items (item form, count), the player's place for the request `seq` that
    /// follows; `last`: the whole list has come.
    Items { seq: u32, last: bool, entries: Vec<(u32, i32)> },
    /// A guest's character for the conditions of the lines: values (actor value, number) and
    /// perks (form, rank), sent before each request.
    Stats { stats: Vec<(u16, f32)>, perks: Vec<(u32, u8)>, reps: Vec<(u32, f32, f32)> },
    /// Talk to `actor`; `topic` 0: the greeting, else the topic a script's force greet named
    /// (sent as [`T_GREET`], so a no-topic open is the message it always was).
    Open { seq: u32, actor: u32, topic: u32 },
    Pick { seq: u32, index: u8, info: u32 },
    Leave { seq: u32 },
    /// A guest uses a story object the host runs (`fnv_game::coop_party_menu`).
    Activate { seq: u32, reference: u32 },
    /// A guest picks button `index` of the box the host sent it.
    Button { seq: u32, index: u8 },
    /// The host's answer to request `seq`.
    Reply { seq: u32, reply: Reply },
    /// What a result script changed in the guest's character (#8660), sent after the reply it
    /// came with: karma gained, perks (form, new rank) and reputation points (form, infamy, fame).
    /// A guest game that does not know the message drops it, as it does any it cannot decode.
    /// `source`: the stage or line the karma and perks came from, when a claimed stage's replay
    /// runs it again.
    Traits { karma: f32, perks: Vec<(u32, u8)>, reps: Vec<(u32, f32, f32)>, source: Option<Source> },
    /// The host's answer to an [`Msg::Activate`] or [`Msg::Button`].
    MenuReply { seq: u32, reply: MenuReply },
}

const T_ITEMS: u8 = 0;
const T_OPEN: u8 = 1;
const T_PICK: u8 = 2;
const T_LEAVE: u8 = 3;
const T_STATS: u8 = 4;
/// An open with a topic: a guest's script force greet (#7518).
const T_GREET: u8 = 5;
/// A guest's activation of a story object with a message box (#8122).
const T_ACTIVATE: u8 = 6;
/// A guest's button choice on a relayed message box (#8122).
const T_BUTTON: u8 = 7;
/// Values a [`Msg::Stats`] carries at most [design: S.P.E.C.I.A.L., karma and the skills are
/// 21, so this leaves room for more].
const STATS_MAX: usize = 40;
/// Perks and reputations a [`Msg::Stats`] carries at most: the game side's limits (tagged there).
const PERKS_MAX: usize = fnv_game::coop_party::PERKS_MAX;
const REPS_MAX: usize = fnv_game::coop_party::REPS_MAX;
/// The host's report of a script's change to a guest's character (#8660).
const T_TRAITS: u8 = 8;
/// A [`Msg::Traits`]' source: none, a quest's stage, a line's script.
const S_NONE: u8 = 0;
const S_STAGE: u8 = 1;
const S_LINE: u8 = 2;
const T_REPLY: u8 = 16;
const T_MENU_REPLY: u8 = 17;
const MENU_SHOWN: u8 = 0;
const MENU_DONE: u8 = 1;
const MENU_REFUSED: u8 = 2;

const THEN_CHOICES: u8 = 0;
const THEN_ENDED: u8 = 1;
const THEN_REFUSED: u8 = 2;

const C_PROMPT: u8 = 1;
const C_GOODBYE: u8 = 2;
const C_DARKENED: u8 = 4;
const C_DUMB: u8 = 8;
const C_CHALLENGE: u8 = 16;
const K_NEEDED: u8 = 1;
const K_HAVE: u8 = 2;
const K_SKILL: u8 = 4;

/// The choices a message holds: at most [`CHOICES_MAX`]. When the list is longer the middle
/// is cut and its end kept: the way out and the few entries before it (the host adds a guest's
/// trade and the like just before the way out), whichever way the way out is marked.
fn cut_choices(choices: &[Choice]) -> Vec<Choice> {
    if choices.len() <= CHOICES_MAX {
        return choices.to_vec();
    }
    let ways_out = choices.iter().rev().take_while(|c| c.goodbye).count();
    let tail = (ways_out + CHOICES_MAX / 4).min(CHOICES_MAX / 2);
    let mut out = choices[..CHOICES_MAX - tail].to_vec();
    out.extend_from_slice(&choices[choices.len() - tail..]);
    out
}

fn put_choice(w: &mut W, c: &Choice) {
    w.u32(c.topic.0).u32(c.info.0).u16(c.chars.min(u16::MAX as usize) as u16);
    let flags = [(c.prompt, C_PROMPT), (c.goodbye, C_GOODBYE), (c.darkened, C_DARKENED), (c.dumb, C_DUMB), (c.challenge.is_some(), C_CHALLENGE)];
    w.u8(flags.iter().filter(|(on, _)| *on).fold(0, |a, (_, f)| a | f));
    if let Some(ch) = &c.challenge {
        let k = [(ch.needed.is_some(), K_NEEDED), (ch.have.is_some(), K_HAVE), (ch.skill.is_some(), K_SKILL)];
        w.u32(ch.form.0).u8(k.iter().filter(|(on, _)| *on).fold(0, |a, (_, f)| a | f));
        w.f32(ch.needed.unwrap_or(0.0) as f32).f32(ch.have.unwrap_or(0.0) as f32).u16(ch.skill.unwrap_or(0));
    }
}

fn get_choice(r: &mut R) -> Option<Choice> {
    let (topic, info, chars, flags) = (FormId(r.u32()?), FormId(r.u32()?), r.u16()?, r.u8()?);
    let challenge = if flags & C_CHALLENGE != 0 {
        let (form, k) = (FormId(r.u32()?), r.u8()?);
        let (needed, have, skill) = (r.f32()?, r.f32()?, r.u16()?);
        Some(Challenge { form, difficulty: None, chance: None, needed: (k & K_NEEDED != 0).then_some(f64::from(needed)), have: (k & K_HAVE != 0).then_some(f64::from(have)), skill: (k & K_SKILL != 0).then_some(skill) })
    } else {
        None
    };
    Some(Choice { topic, info, chars: usize::from(chars), prompt: flags & C_PROMPT != 0, goodbye: flags & C_GOODBYE != 0, darkened: flags & C_DARKENED != 0, challenge, dumb: flags & C_DUMB != 0 })
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Msg::Items { seq, last, entries } => {
                w.u8(T_ITEMS).u32(*seq).u8(u8::from(*last)).u8(entries.len().min(ITEMS_PER_MSG) as u8);
                for (item, n) in entries.iter().take(ITEMS_PER_MSG) {
                    w.u32(*item).u32(*n as u32);
                }
            }
            Msg::Stats { stats, perks, reps } => {
                let (stats, perks, reps) = (&stats[..stats.len().min(STATS_MAX)], &perks[..perks.len().min(PERKS_MAX)], &reps[..reps.len().min(REPS_MAX)]);
                w.u8(T_STATS).u8(stats.len() as u8);
                for (code, v) in stats {
                    w.u16(*code).f32(*v);
                }
                w.u8(perks.len() as u8);
                for (perk, rank) in perks {
                    w.u32(*perk).u8(*rank);
                }
                w.u8(reps.len() as u8);
                for (rep, infamy, fame) in reps {
                    w.u32(*rep).f32(*infamy).f32(*fame);
                }
            }
            Msg::Traits { karma, perks, reps, source } => {
                let (perks, reps) = (&perks[..perks.len().min(PERKS_MAX)], &reps[..reps.len().min(REPS_MAX)]);
                w.u8(T_TRAITS).f32(*karma).u8(perks.len() as u8);
                for (perk, rank) in perks {
                    w.u32(*perk).u8(*rank);
                }
                w.u8(reps.len() as u8);
                for (rep, infamy, fame) in reps {
                    w.u32(*rep).f32(*infamy).f32(*fame);
                }
                match source {
                    None => w.u8(S_NONE),
                    Some(Source::Stage { quest, stage }) => w.u8(S_STAGE).u32(quest.0).u32(*stage as u32),
                    Some(Source::Line { info, end }) => w.u8(S_LINE).u32(info.0).u8(u8::from(*end)),
                };
            }
            Msg::Open { seq, actor, topic: 0 } => {
                w.u8(T_OPEN).u32(*seq).u32(*actor);
            }
            Msg::Open { seq, actor, topic } => {
                w.u8(T_GREET).u32(*seq).u32(*actor).u32(*topic);
            }
            Msg::Pick { seq, index, info } => {
                w.u8(T_PICK).u32(*seq).u8(*index).u32(*info);
            }
            Msg::Leave { seq } => {
                w.u8(T_LEAVE).u32(*seq);
            }
            Msg::Activate { seq, reference } => {
                w.u8(T_ACTIVATE).u32(*seq).u32(*reference);
            }
            Msg::Button { seq, index } => {
                w.u8(T_BUTTON).u32(*seq).u8(*index);
            }
            Msg::MenuReply { seq, reply } => {
                w.u8(T_MENU_REPLY).u32(*seq);
                match &reply.then {
                    MenuThen::Shown { message, buttons, hidden } => {
                        let hidden = &hidden[..hidden.len().min(BUTTONS_MAX)];
                        w.u8(MENU_SHOWN).u32(message.0).u8((*buttons).min(BUTTONS_MAX as u8)).u8(hidden.len() as u8);
                        for h in hidden {
                            w.u8(*h);
                        }
                    }
                    MenuThen::Done => {
                        w.u8(MENU_DONE);
                    }
                    MenuThen::Refused(why) => {
                        w.u8(MENU_REFUSED).u8(why.code());
                    }
                }
                let items = &reply.items[..reply.items.len().min(CHANGES_MAX)];
                w.u8(items.len() as u8);
                for (item, n) in items {
                    w.u32(item.0).u32(*n as u32);
                }
            }
            Msg::Reply { seq, reply } => {
                w.u8(T_REPLY).u32(*seq);
                match &reply.then {
                    Then::Choices { topic_list, .. } => w.u8(THEN_CHOICES).u8(0).u8(u8::from(*topic_list)),
                    Then::Ended => w.u8(THEN_ENDED).u8(0).u8(0),
                    Then::Refused(why) => w.u8(THEN_REFUSED).u8(why.code()).u8(0),
                };
                let lines = &reply.lines[..reply.lines.len().min(LINES_MAX)];
                w.u8(lines.len() as u8);
                for (t, i) in lines {
                    w.u32(t.0).u32(i.0);
                }
                let choices = match &reply.then {
                    Then::Choices { choices, .. } => cut_choices(choices),
                    _ => Vec::new(),
                };
                w.u8(choices.len() as u8);
                for c in &choices {
                    put_choice(&mut w, c);
                }
                let items = &reply.items[..reply.items.len().min(CHANGES_MAX)];
                w.u8(items.len() as u8);
                for (item, n) in items {
                    w.u32(item.0).u32(*n as u32);
                }
            }
        }
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Msg> {
        let mut r = R(blob);
        let m = match r.u8()? {
            T_ITEMS => {
                let (seq, last, n) = (r.u32()?, r.u8()? != 0, r.u8()? as usize);
                if n > ITEMS_PER_MSG {
                    return None;
                }
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    entries.push((r.u32()?, r.u32()? as i32));
                }
                Msg::Items { seq, last, entries }
            }
            T_STATS => {
                let n = r.u8()? as usize;
                if n > STATS_MAX {
                    return None;
                }
                let mut stats = Vec::with_capacity(n);
                for _ in 0..n {
                    stats.push((r.u16()?, r.f32()?));
                }
                let n = r.u8()? as usize;
                if n > PERKS_MAX {
                    return None;
                }
                let mut perks = Vec::with_capacity(n);
                for _ in 0..n {
                    perks.push((r.u32()?, r.u8()?));
                }
                let n = r.u8()? as usize;
                if n > REPS_MAX {
                    return None;
                }
                let mut reps = Vec::with_capacity(n);
                for _ in 0..n {
                    reps.push((r.u32()?, r.f32()?, r.f32()?));
                }
                Msg::Stats { stats, perks, reps }
            }
            T_TRAITS => {
                let karma = r.f32()?;
                let n = r.u8()? as usize;
                if n > PERKS_MAX {
                    return None;
                }
                let mut perks = Vec::with_capacity(n);
                for _ in 0..n {
                    perks.push((r.u32()?, r.u8()?));
                }
                let n = r.u8()? as usize;
                if n > REPS_MAX {
                    return None;
                }
                let mut reps = Vec::with_capacity(n);
                for _ in 0..n {
                    reps.push((r.u32()?, r.f32()?, r.f32()?));
                }
                let source = match r.u8()? {
                    S_NONE => None,
                    S_STAGE => Some(Source::Stage { quest: FormId(r.u32()?), stage: r.u32()? as i32 }),
                    S_LINE => Some(Source::Line { info: FormId(r.u32()?), end: r.u8()? != 0 }),
                    _ => return None,
                };
                Msg::Traits { karma, perks, reps, source }
            }
            T_OPEN => Msg::Open { seq: r.u32()?, actor: r.u32()?, topic: 0 },
            T_GREET => match (r.u32()?, r.u32()?, r.u32()?) {
                (_, _, 0) => return None,
                (seq, actor, topic) => Msg::Open { seq, actor, topic },
            },
            T_PICK => Msg::Pick { seq: r.u32()?, index: r.u8()?, info: r.u32()? },
            T_LEAVE => Msg::Leave { seq: r.u32()? },
            T_ACTIVATE => Msg::Activate { seq: r.u32()?, reference: r.u32()? },
            T_BUTTON => Msg::Button { seq: r.u32()?, index: r.u8()? },
            T_MENU_REPLY => {
                let seq = r.u32()?;
                let then = match r.u8()? {
                    MENU_SHOWN => {
                        let (message, buttons, n) = (FormId(r.u32()?), r.u8()?, r.u8()? as usize);
                        if usize::from(buttons) > BUTTONS_MAX || n > BUTTONS_MAX {
                            return None;
                        }
                        let mut hidden = Vec::with_capacity(n);
                        for _ in 0..n {
                            hidden.push(r.u8()?);
                        }
                        MenuThen::Shown { message, buttons, hidden }
                    }
                    MENU_DONE => MenuThen::Done,
                    MENU_REFUSED => MenuThen::Refused(Refusal::from_code(r.u8()?)?),
                    _ => return None,
                };
                let n = r.u8()? as usize;
                if n > CHANGES_MAX {
                    return None;
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push((FormId(r.u32()?), r.u32()? as i32));
                }
                Msg::MenuReply { seq, reply: MenuReply { then, items } }
            }
            T_REPLY => {
                let (seq, kind, why, topic_list) = (r.u32()?, r.u8()?, r.u8()?, r.u8()? != 0);
                let n = r.u8()? as usize;
                if n > LINES_MAX {
                    return None;
                }
                let mut lines = Vec::new();
                for _ in 0..n {
                    lines.push((FormId(r.u32()?), FormId(r.u32()?)));
                }
                let n = r.u8()? as usize;
                if n > CHOICES_MAX {
                    return None;
                }
                let mut choices = Vec::new();
                for _ in 0..n {
                    choices.push(get_choice(&mut r)?);
                }
                let n = r.u8()? as usize;
                if n > CHANGES_MAX {
                    return None;
                }
                let mut items = Vec::new();
                for _ in 0..n {
                    items.push((FormId(r.u32()?), r.u32()? as i32));
                }
                let then = match kind {
                    THEN_CHOICES => Then::Choices { choices, topic_list },
                    THEN_ENDED => Then::Ended,
                    THEN_REFUSED => Then::Refused(Refusal::from_code(why)?),
                    _ => return None,
                };
                Msg::Reply { seq, reply: Reply { lines, then, items } }
            }
            _ => return None,
        };
        r.done().then_some(m)
    }
}

/// A guest's items as the messages that carry them: at most [`ITEMS_MAX`] kinds, the
/// whole list marked `last` on the final one (an empty list is one empty message).
pub fn items_msgs(seq: u32, items: &[(FormId, i32)]) -> Vec<Msg> {
    let items = &items[..items.len().min(ITEMS_MAX)];
    let mut chunks: Vec<&[(FormId, i32)]> = items.chunks(ITEMS_PER_MSG).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let n = chunks.len();
    chunks.into_iter().enumerate().map(|(k, c)| Msg::Items { seq, last: k + 1 == n, entries: c.iter().map(|(i, n)| (i.0, *n)).collect() }).collect()
}

/// A change to a guest's character as the messages that carry it: the perks and reputations in
/// parts of at most [`PERKS_MAX`] and [`REPS_MAX`], the karma in the first only.
fn traits_msgs(c: &fnv_game::coop_party::TraitChange) -> Vec<Msg> {
    let (mut perks, mut reps) = (c.perks.chunks(PERKS_MAX), c.reps.chunks(REPS_MAX));
    let n = perks.len().max(reps.len()).max(1);
    (0..n)
        .map(|k| Msg::Traits {
            karma: if k == 0 { c.karma as f32 } else { 0.0 },
            perks: perks.next().unwrap_or_default().iter().map(|(p, r)| (p.0, *r)).collect(),
            reps: reps.next().unwrap_or_default().iter().map(|(r, [i, f])| (r.0, *i as f32, *f as f32)).collect(),
            source: c.source,
        })
        .collect()
}

// ---- the game's systems --------------------------------------------------------------

/// One guest's items: the request's sequence, the list, and whether it is whole.
type Snapshot = (u32, Vec<(FormId, i32)>, bool);

/// What the host has of each guest's items (the request's sequence, the list, whole or not).
#[derive(Default)]
struct Held {
    items: HashMap<u8, Snapshot>,
    /// A guest: the next request's sequence.
    seq: u32,
    /// A guest: the open or pick it waits for the host's answer to, by sequence; an answer to
    /// any other is late (the guest gave it up or asked again since) and only its item changes
    /// are taken.
    pending: Option<u32>,
    /// A guest: the object activate or button it waits for the host's menu answer to, by sequence.
    menu_pending: Option<u32>,
}

pub struct CoopPartyPlugin;

impl Plugin for CoopPartyPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            talks
                .after(crate::coop_talk::share)
                .in_set(PlaySet::Ui)
                .run_if(crate::coop_tables::Tables::coop_active),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn talks(
    mut script: Option<ResMut<ScriptState>>,
    mut tables: Option<ResMut<Tables>>,
    lobby: Option<Res<LobbySettings>>,
    mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>,
    time: Option<Res<Time<Real>>>,
    phys: Option<Res<crate::phys::PhysState>>,
    mut sim: Option<ResMut<SimState>>,
    mut held: Local<Held>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let g = &mut rt.game;
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on) else {
        g.party_menu_clear();
        g.party = Default::default();
        held.items.clear();
        held.pending = None;
        held.menu_pending = None;
        return;
    };
    if tables.host {
        // Where each actor is drawn in the host's current place (`phys.location()`), for the
        // reach checks: only while a guest's request waits. Keyed by reference, so an actor's
        // parts (which carry its `RefVisual` with their own local transforms) never stand in
        // for it. An actor drawn standing this frame without a character counts where it is
        // drawn standing: the residents walk the actors and the world's state keeps where the
        // data placed them, so a guest walking up to an NPC that had walked off and stopped
        // (Johnson Nash in Primm after his greeting) was judged by the placement, 470 units
        // away, and refused [observed: rt4, 0.10.0]. `drawn_space` carries that place's space.
        // Only an actor with neither falls back to its place in the world's state.
        g.party.drawn.clear();
        g.party.drawn_space = None;
        if let Some(phys) = phys.as_deref().filter(|_| tables.actions_in.iter().any(|a| a.2 == game::PARTY)) {
            let loc = phys.location();
            let space = loc.interior.unwrap_or(loc.world);
            g.party.drawn_space = (space != 0).then_some(FormId(space));
            g.party.drawn = phys.standing_drawn().map(|(id, f)| (FormId(id), f)).collect();
            g.party.drawn.extend(phys.npcs.keys().filter_map(|&id| phys.npc_drawn_feet(id).map(|f| (FormId(id), f))));
        }
    } else if let Some(time) = time.as_deref() {
        g.party.clock = time.elapsed_secs_f64();
    }
    // In the played world: outside it the game holds an empty stand-in, so the items a guest
    // told the host of were none, and what the host's scripts gave or took never reached it.
    let Some(sim) = sim.as_deref_mut() else { return };
    let party = party_on(lobby.as_deref());
    with_world(rt, sim, |rt| {
        if tables.host {
            host_talks(&mut rt.game, tables, party, &mut held);
        } else {
            guest_talks(&mut rt.game, tables, party, &mut held, &mut corner);
        }
    });
}

/// The host's side of a frame; `g` holds the played world ([`with_world`]).
fn host_talks(g: &mut fnv_game::Game, tables: &mut Tables, party: bool, held: &mut Held) {
    if g.party.on != party {
        info!("party mode: {} for this host: another player's hit or kill is the player's in a world actor's OnHit and OnDeath blocks", if party { "on" } else { "off" });
        g.party.on = party;
    }
    g.party.spots = tables.spots.iter().map(|(&id, &(space, feet))| (id, (FormId(space), feet))).collect();
    // A guest that left takes its talk with it; turning party mode off clears all open host boxes.
    g.party.talks.retain(|id, _| tables.names.contains_key(id));
    if !party {
        g.party.menu.boxes.clear();
    } else {
        g.party.menu.boxes.retain(|id, _| tables.names.contains_key(id));
    }
    held.items.retain(|id, _| tables.names.contains_key(id));
    g.party.traits.retain(|id, _| tables.names.contains_key(id));
    g.party.echo.retain(|id, _| tables.names.contains_key(id));
    // The lines of the guests' talks, heard in this world (`Game::party_echo_tick`).
    g.party_echo_tick();
    for (from, table, blob) in tables.take_actions(game::PARTY) {
        let (0, Some(msg)) = (table, Msg::decode(&blob)) else { continue };
        let at = tables.actors.get(&from).map(|r| FormId(*r));
        let reply = |seq: u32, reply: Reply| Msg::Reply { seq, reply }.encode();
        let menu_reply = |seq: u32, reply: MenuReply| Msg::MenuReply { seq, reply }.encode();
        match msg {
            Msg::Items { seq, last, entries } => {
                let e = held.items.entry(from).or_insert((seq, Vec::new(), false));
                if e.0 != seq {
                    *e = (seq, Vec::new(), false);
                }
                let room = ITEMS_MAX.saturating_sub(e.1.len());
                e.1.extend(entries.into_iter().take(room).map(|(i, n)| (FormId(i), n)));
                e.2 = last;
            }
            Msg::Stats { stats, perks, reps } => {
                let perks = perks.into_iter().map(|(p, r)| (FormId(p), r)).collect();
                let reps = reps.into_iter().map(|(r, i, f)| (FormId(r), [i, f])).collect();
                g.party_set_traits(from, &fnv_game::coop_party::Told { stats, perks, reps });
            }
            Msg::Leave { .. } => {
                if g.party_leave(from) {
                    info!("party mode: {} left its conversation", tables.name(from));
                }
            }
            Msg::Open { seq, .. } | Msg::Pick { seq, .. } if !party => {
                tables.send(u32::from(from), game::PARTY, reply(seq, Reply::refused(Refusal::Off)));
            }
            // Incomplete or missing item snapshot for this sequence (e.g. a dropped items
            // message): retryable `Busy` rather than `NotAvailable`, so the guest keeps the
            // choice on screen and can try again. So with no word yet of the guest's character:
            // the run would read and change the host's.
            Msg::Open { seq, .. } | Msg::Pick { seq, .. } if !g.party.traits.contains_key(&from) || held.items.get(&from).is_none_or(|(s, _, whole)| *s != seq || !*whole) => {
                tables.send(u32::from(from), game::PARTY, reply(seq, Reply::refused(Refusal::Busy)));
            }
            Msg::Open { seq, actor, topic } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let topic = (topic != 0).then_some(FormId(topic));
                let r = g.party_open_topic(from, at, &items, FormId(actor), topic);
                let asked = topic.map_or(String::new(), |t| format!(" (its script's force greet, topic {})", g.data.name(t)));
                info!("party mode: {} asks to talk to {}{asked}: {}", tables.name(from), g.data.name(FormId(actor)), outcome(&r));
                tables.send(u32::from(from), game::PARTY, reply(seq, r));
            }
            Msg::Activate { seq, .. } | Msg::Button { seq, .. } if !party => {
                g.party_menu_forget(from);
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, MenuReply::refused(Refusal::Off)));
            }
            Msg::Activate { seq, .. } | Msg::Button { seq, .. } if !g.party.traits.contains_key(&from) || held.items.get(&from).is_none_or(|(s, _, whole)| *s != seq || !*whole) => {
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, MenuReply::refused(Refusal::Busy)));
            }
            Msg::Activate { seq, reference } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_activate(from, at, &items, FormId(reference));
                info!("party mode: {} uses {}: {}", tables.name(from), g.data.name(FormId(reference)), menu_outcome(&r));
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, r));
            }
            Msg::Button { seq, index } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_button(from, at, &items, usize::from(index));
                info!("party mode: {} picks button {index}: {}", tables.name(from), menu_outcome(&r));
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, r));
            }
            Msg::Pick { seq, index, info } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_pick(from, at, &items, usize::from(index), FormId(info));
                info!("party mode: {} picks {} ({}): {}", tables.name(from), index, g.data.name(FormId(info)), outcome(&r));
                tables.send(u32::from(from), game::PARTY, reply(seq, r));
            }
            Msg::Reply { .. } | Msg::MenuReply { .. } | Msg::Traits { .. } => {}
        }
        // Keep each request's changes immediately after its reply on the reliable
        // stream, even when several requests arrive in one frame.
        send_traits(g, tables);
    }
}

fn send_traits(g: &mut fnv_game::Game, tables: &mut Tables) {
    for (guest, c) in std::mem::take(&mut g.party.changed) {
        if !tables.names.contains_key(&guest) {
            continue;
        }
        info!("party mode: {}'s character: karma {:+}, {} perk changes, {} reputation changes by the host's script", tables.name(guest), c.karma, c.perks.len(), c.reps.len());
        for m in traits_msgs(&c) {
            tables.send(u32::from(guest), game::PARTY, m.encode());
        }
    }
}

/// What the log says of a menu reply.
fn menu_outcome(r: &MenuReply) -> String {
    let items = if r.items.is_empty() { String::new() } else { format!(", {} item changes", r.items.len()) };
    match &r.then {
        MenuThen::Shown { message, buttons, .. } => format!("box {message} ({buttons} buttons){items}"),
        MenuThen::Done => format!("done{items}"),
        MenuThen::Refused(why) => format!("refused ({why:?})"),
    }
}

/// What the log says of a reply.
fn outcome(r: &Reply) -> String {
    let lines = r.lines.len();
    let items = if r.items.is_empty() { String::new() } else { format!(", items changed {:?}", r.items.iter().map(|(i, n)| format!("{i}:{n:+}")).collect::<Vec<_>>()) };
    match &r.then {
        Then::Choices { choices, .. } => format!("{lines} lines, {} choices{items}", choices.len()),
        Then::Ended => format!("{lines} lines, over{items}"),
        Then::Refused(why) => format!("refused ({why:?})"),
    }
}

/// The guest's side of a frame; `g` holds the played world ([`with_world`]).
fn guest_talks(
    g: &mut fnv_game::Game,
    tables: &mut Tables,
    on: bool,
    held: &mut Held,
    corner: &mut Option<ResMut<crate::corner_messages::CornerMessages>>,
) {
    if g.party.remote != on {
        info!("party mode: {} for this game", if on { "on" } else { "off" });
        g.party.remote = on;
    }
    if !on {
        g.party_menu_clear();
        held.menu_pending = None;
    }
    for (from, table, blob) in tables.take_actions(game::PARTY) {
        if from != 0 || u8::try_from(table).ok() != tables.me {
            continue;
        }
        match Msg::decode(&blob) {
            Some(Msg::Reply { seq, reply }) => {
                g.party_begin_traits();
                if held.pending == Some(seq) {
                    held.pending = None;
                    g.party_reply(reply);
                } else {
                    info!("party mode: the host's answer to request {seq} came after this game stopped waiting for it ({}): only its item changes are taken", outcome(&reply));
                    g.party_reply_late(&reply);
                }
            }
            // The host ran the line already: taken even when Party mode went off since.
            Some(Msg::Traits { karma, perks, reps, source }) => {
                let c = fnv_game::coop_party::TraitChange {
                    karma: f64::from(karma),
                    perks: perks.into_iter().map(|(p, r)| (FormId(p), r)).collect(),
                    reps: reps.into_iter().map(|(r, i, f)| (FormId(r), [f64::from(i), f64::from(f)])).collect(),
                    source,
                };
                info!("party mode: the host's script changed this game's character: karma {:+}, {} perks, {} reputations", c.karma, c.perks.len(), c.reps.len());
                g.party_apply_traits(&c);
            }
            Some(Msg::MenuReply { seq, reply }) => {
                g.party_begin_traits();
                if on && held.menu_pending == Some(seq) {
                    held.menu_pending = None;
                    g.party_menu_reply(reply);
                } else {
                    info!("party mode: the host's menu answer to request {seq} came after this game stopped waiting for it ({}): only its item changes are taken", menu_outcome(&reply));
                    g.party_menu_reply_late(&reply);
                }
            }
            _ => {}
        }
    }
    g.party_tick();
    g.party_menu_tick();
    if let Some(notice) = g.party.notice.take() {
        if matches!(notice, Notice::NoAnswer) {
            held.pending = None;
            if g.party.menu.waiting.is_none() {
                held.menu_pending = None;
            }
        }
        let line = match notice {
            Notice::NoAnswer => tr("The host did not answer."),
            Notice::PickRefused(Refusal::Busy | Refusal::HostBusy) => tr("The host is busy. Try again in a moment."),
            Notice::PickRefused(Refusal::OutOfReach) => tr("Too far away to talk."),
            Notice::PickRefused(Refusal::Off) => tr("Party mode is off."),
            Notice::PickRefused(Refusal::NoPlace) => tr("The host cannot find you yet."),
            Notice::PickRefused(Refusal::NoTalk) => tr("The conversation is over."),
            Notice::PickRefused(Refusal::NothingToSay | Refusal::NotAvailable) => tr("Nothing to say."),
        };
        info!("party mode: the host did not run the request: {notice:?}");
        if let Some(c) = corner.as_mut() {
            c.push(line.to_string().into());
        }
    }
    if let Some(why) = g.party.refused.take() {
        let line = match why {
            Refusal::Busy => tr("Someone else is talking to them."),
            // The host is in a menu or loading, nobody is talking to the NPC (#8167).
            Refusal::HostBusy => tr("The host is busy. Try again in a moment."),
            Refusal::OutOfReach => tr("Too far away to talk."),
            Refusal::Off => tr("Party mode is off."),
            Refusal::NoPlace => tr("The host cannot find you yet."),
            Refusal::NothingToSay | Refusal::NotAvailable | Refusal::NoTalk => tr("Nothing to say."),
        };
        info!("party mode: the host did not open the conversation: {why:?}");
        if let Some(c) = corner.as_mut() {
            c.push(line.to_string().into());
        }
    }
    for req in std::mem::take(&mut g.party.out) {
        if !on && matches!(req, Request::Activate { .. } | Request::Button { .. }) {
            continue;
        }
        held.seq = held.seq.wrapping_add(1);
        let seq = held.seq;
        if !matches!(req, Request::Leave) {
            let mut items: Vec<(FormId, i32)> = g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map(|i| i.iter().filter(|(_, n)| *n > 0).collect()).unwrap_or_default();
            items.sort_by_key(|(i, _)| i.0);
            let told = g.party_my_traits();
            let (perks, reps) = (told.perks.iter().map(|(p, r)| (p.0, *r)).collect(), told.reps.iter().map(|(r, [i, f])| (r.0, *i, *f)).collect());
            tables.send(0, game::PARTY, Msg::Stats { stats: told.stats, perks, reps }.encode());
            for m in items_msgs(seq, &items) {
                tables.send(0, game::PARTY, m.encode());
            }
        }
        let m = match req {
            Request::Open { actor, topic } => Msg::Open { seq, actor: actor.0, topic: topic.map_or(0, |t| t.0) },
            Request::Pick { index, info } => Msg::Pick { seq, index: index.min(255) as u8, info: info.0 },
            Request::Leave => Msg::Leave { seq },
            Request::Activate { reference } => Msg::Activate { seq, reference: reference.0 },
            Request::Button { index } => Msg::Button { seq, index: index.min(255) as u8 },
        };
        // The answer waited for; a Leave has none, and drops what was waited for.
        match req {
            Request::Open { .. } | Request::Pick { .. } => held.pending = Some(seq),
            Request::Leave => held.pending = None,
            Request::Activate { .. } | Request::Button { .. } => held.menu_pending = Some(seq),
        }
        tables.send(0, game::PARTY, m.encode());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(topic: u32, info: u32) -> Choice {
        Choice { topic: FormId(topic), info: FormId(info), chars: 12, prompt: false, goodbye: false, darkened: false, challenge: None, dumb: false }
    }

    #[test]
    fn every_message_encodes_and_decodes() {
        let challenge = Choice { challenge: Some(Challenge { form: FormId(0x4BB), difficulty: None, chance: None, needed: Some(40.0), have: Some(35.0), skill: Some(43) }), prompt: true, darkened: true, ..choice(3, 4) };
        let msgs = [
            Msg::Items { seq: 7, last: false, entries: vec![(0x0F, 250), (0x1234, 1)] },
            Msg::Items { seq: 7, last: true, entries: vec![] },
            Msg::Stats { stats: vec![(43, 61.0), (23, -250.0)], perks: vec![(0x1234, 2)], reps: vec![(0x55, 3.5, 120.0)] },
            Msg::Stats { stats: vec![], perks: vec![], reps: vec![] },
            Msg::Open { seq: 8, actor: 0x0010_4C16, topic: 0 },
            Msg::Open { seq: 8, actor: 0x0010_4C16, topic: 0x0300_1234 },
            Msg::Pick { seq: 9, index: 3, info: 0x0012_3456 },
            Msg::Leave { seq: 10 },
            Msg::Activate { seq: 11, reference: 0x000A_CDA3 },
            Msg::Button { seq: 12, index: 2 },
            Msg::MenuReply { seq: 11, reply: MenuReply { then: MenuThen::Shown { message: FormId(0x000A_F687), buttons: 3, hidden: vec![1] }, items: vec![] } },
            Msg::MenuReply { seq: 12, reply: MenuReply { then: MenuThen::Done, items: vec![(FormId(0x0F), -5)] } },
            Msg::MenuReply { seq: 12, reply: MenuReply::refused(Refusal::OutOfReach) },
            Msg::Reply { seq: 8, reply: Reply { lines: vec![(FormId(1), FormId(2)), (FormId(3), FormId(4))], then: Then::Choices { choices: vec![choice(5, 6), challenge], topic_list: true }, items: vec![(FormId(0x0F), -30), (FormId(0x22), 1)] } },
            Msg::Reply { seq: 9, reply: Reply { lines: vec![], then: Then::Ended, items: vec![] } },
            Msg::Reply { seq: 9, reply: Reply::refused(Refusal::Busy) },
            Msg::Reply { seq: 9, reply: Reply::refused(Refusal::NoPlace) },
            Msg::Reply { seq: 9, reply: Reply::refused(Refusal::HostBusy) },
        ];
        for m in msgs {
            assert_eq!(Msg::decode(&m.encode()), Some(m.clone()), "{m:?}");
        }
    }

    #[test]
    fn a_list_cut_to_the_messages_size_keeps_the_way_out() {
        let mut list: Vec<Choice> = (0..20).map(|i| choice(i, 100 + i)).collect();
        list.last_mut().unwrap().goodbye = true;
        let cut = cut_choices(&list);
        assert_eq!(cut.len(), CHOICES_MAX);
        assert!(cut.last().unwrap().goodbye && cut.last().unwrap().info == FormId(119));
        // The entries just before the way out (a guest's trade) are kept with it.
        assert!(cut.iter().any(|c| c.info == FormId(118)) && cut.iter().any(|c| c.info == FormId(116)));
        assert_eq!(cut[0].info, FormId(100));
        assert_eq!(cut_choices(&list[..5]).len(), 5);
    }

    #[test]
    fn a_message_that_does_not_parse_is_refused() {
        let ok = Msg::Pick { seq: 1, index: 2, info: 3 }.encode();
        assert!(Msg::decode(&ok[..ok.len() - 1]).is_none(), "short");
        assert!(Msg::decode(&[ok.clone(), vec![0]].concat()).is_none(), "trailing bytes");
        assert!(Msg::decode(&[99]).is_none(), "unknown tag");
        assert!(Msg::decode(&[]).is_none());
        // A refusal with a code this build does not know, a list of items too long.
        let mut bad = Msg::Reply { seq: 1, reply: Reply::refused(Refusal::Busy) }.encode();
        bad[6] = 200;
        assert!(Msg::decode(&bad).is_none());
        let mut long = Msg::Items { seq: 1, last: true, entries: vec![(1, 1)] }.encode();
        long[6] = 101;
        assert!(Msg::decode(&long).is_none());
    }

    #[test]
    fn a_traits_message_round_trips_and_its_counts_are_capped() {
        for source in [None, Some(Source::Stage { quest: FormId(0x900), stage: -1 }), Some(Source::Line { info: FormId(0x901), end: true })] {
            let m = Msg::Traits { karma: -25.0, perks: vec![(7, 1), (8, 0)], reps: vec![(9, 0.0, 12.5)], source };
            assert_eq!(Msg::decode(&m.encode()), Some(m));
        }
        let big = Msg::Traits { karma: 0.0, perks: (0..200).map(|i| (i, 1)).collect(), reps: (0..200).map(|i| (i, 1.0, 1.0)).collect(), source: None };
        assert!(big.encode().len() <= 1024, "{} bytes", big.encode().len());
        match Msg::decode(&big.encode()) {
            Some(Msg::Traits { perks, reps, .. }) => assert!(perks.len() == PERKS_MAX && reps.len() == REPS_MAX),
            other => panic!("{other:?}"),
        }
        // A count over the caps on the wire is a malformed message.
        let mut bad = Msg::Traits { karma: 0.0, perks: vec![], reps: vec![], source: None }.encode();
        bad[5] = PERKS_MAX as u8 + 1;
        assert!(Msg::decode(&bad).is_none());
    }

    #[test]
    fn a_large_change_goes_whole_in_several_messages_and_its_karma_once() {
        let c = fnv_game::coop_party::TraitChange {
            karma: 25.0,
            perks: (0..PERKS_MAX as u32 + 1).map(|i| (FormId(i), 1)).collect(),
            reps: (0..REPS_MAX as u32 * 2 + 1).map(|i| (FormId(i), [0.0, 1.0])).collect(),
            source: Some(Source::Stage { quest: FormId(0x900), stage: 10 }),
        };
        let (mut karma, mut perks, mut reps) = (0.0, 0, 0);
        let msgs = traits_msgs(&c);
        assert_eq!(msgs.len(), 3);
        for m in msgs {
            match Msg::decode(&m.encode()) {
                Some(Msg::Traits { karma: k, perks: p, reps: r, source }) => {
                    assert_eq!(source, c.source);
                    karma += k;
                    perks += p.len();
                    reps += r.len();
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((karma, perks, reps), (25.0, c.perks.len(), c.reps.len()));
        let only_karma = fnv_game::coop_party::TraitChange { karma: -5.0, ..Default::default() };
        assert_eq!(traits_msgs(&only_karma), vec![Msg::Traits { karma: -5.0, perks: vec![], reps: vec![], source: None }]);
    }

    #[test]
    fn the_biggest_reply_and_every_items_message_fit_an_action() {
        let big = Reply {
            lines: (0..40).map(|i| (FormId(i), FormId(i))).collect(),
            then: Then::Choices { choices: (0..40).map(|i| Choice { challenge: Some(Challenge { form: FormId(i), difficulty: None, chance: None, needed: Some(1.0), have: Some(2.0), skill: Some(3) }), ..choice(i, i) }).collect(), topic_list: false },
            items: (0..60).map(|i| (FormId(i), 1)).collect(),
        };
        let m = Msg::Reply { seq: 1, reply: big }.encode();
        assert!(m.len() <= 1024, "{} bytes", m.len());
        match Msg::decode(&m) {
            Some(Msg::Reply { reply, .. }) => {
                assert_eq!(reply.lines.len(), LINES_MAX);
                assert!(matches!(&reply.then, Then::Choices { choices, .. } if choices.len() == CHOICES_MAX));
                assert_eq!(reply.items.len(), CHANGES_MAX);
            }
            other => panic!("{other:?}"),
        }
        // A count over the caps on the wire is a malformed message.
        let empty = Msg::Reply { seq: 1, reply: Reply { lines: vec![], then: Then::Ended, items: vec![] } }.encode();
        assert!(Msg::decode(&empty).is_some());
        for (at, max) in [(8, LINES_MAX), (9, CHOICES_MAX), (10, CHANGES_MAX)] {
            let mut bad = empty.clone();
            bad[at] = max as u8 + 1;
            assert!(Msg::decode(&bad).is_none(), "byte {at}");
        }
        let items: Vec<(FormId, i32)> = (0..1000).map(|i| (FormId(i), 1)).collect();
        let msgs = items_msgs(5, &items);
        assert_eq!(msgs.len(), ITEMS_MAX / ITEMS_PER_MSG, "kinds past the cap are left out");
        assert!(msgs.iter().all(|m| m.encode().len() <= 1024));
        assert!(matches!(msgs.last(), Some(Msg::Items { last: true, .. })));
        assert!(matches!(&msgs[0], Msg::Items { last: false, .. }));
        assert_eq!(items_msgs(5, &[]), vec![Msg::Items { seq: 5, last: true, entries: vec![] }], "no items is one empty message");
    }

    #[test]
    fn party_mode_is_off_until_chosen_needs_no_quest_sync_and_a_guest_follows_the_host() {
        use crate::lobby_settings::LobbySettings;
        let mut l = LobbySettings::default();
        assert!(!party_on(Some(&l)) && !party_on(None), "off by default");
        assert!(l.set_own(KEY, "1"));
        assert!(party_on(Some(&l)), "no other condition holds it (not Quest sync)");
        l.set_host(Some(vec![(KEY.to_string(), "0".to_string())]));
        assert!(!party_on(Some(&l)), "a guest follows the host's word");
        l.set_host(Some(vec![(KEY.to_string(), "1".to_string())]));
        assert!(party_on(Some(&l)));
        l.set_host(None);
        assert!(party_on(Some(&l)), "the session ended: its own row");
    }

    #[test]
    fn incomplete_or_missing_item_snapshot_refuses_as_busy_not_not_available() {
        use fnv_esm::{LoadOrder, Plugin, Schema};
        use fnv_game::game::GameConfig;
        use fnv_game::GameData;
        use fnv_sim::{FormStore, RefTable, SimConfig, World};

        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let sub = [&b"HEDR"[..], &(hedr.len() as u16).to_le_bytes(), &hedr].concat();
        let tes4 = [&b"TES4"[..], &(sub.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &[0; 4], &[0; 4], &15u16.to_le_bytes(), &[0; 2], &sub].concat();
        let plugins = vec![Plugin::parse(&tes4, "PartyHost.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
        let data = GameData::build(&lo, &schema, fnv_script::FunctionTable::load(&functions).unwrap(), &json, &refs);
        let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

        let mut tables = Tables { on: true, host: true, ..Default::default() };
        tables.names.insert(1, "Guest".into());
        let mut held = Held::default();

        // 1. Missing item snapshot for seq 1: host answers Busy (retryable), not NotAvailable.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Pick { seq: 1, index: 0, info: 42 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert!(g.party.on);
        assert_eq!(tables.actions_out.len(), 1);
        let (table, kind, blob) = tables.actions_out.remove(0);
        assert_eq!((table, kind), (1, game::PARTY));
        assert_eq!(Msg::decode(&blob), Some(Msg::Reply { seq: 1, reply: Reply::refused(Refusal::Busy) }));

        // 2. Incomplete item snapshot (last: false) for seq 2: still Busy.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 2, last: false, entries: vec![(0xF, 10)] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Pick { seq: 2, index: 0, info: 42 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(tables.actions_out.len(), 1);
        let (_, _, blob) = tables.actions_out.remove(0);
        assert_eq!(Msg::decode(&blob), Some(Msg::Reply { seq: 2, reply: Reply::refused(Refusal::Busy) }));

        // 3. Stale snapshot (seq 2 complete, request is seq 3): still Busy.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 2, last: true, entries: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Open { seq: 3, actor: 100, topic: 0 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(tables.actions_out.len(), 1);
        let (_, _, blob) = tables.actions_out.remove(0);
        assert_eq!(Msg::decode(&blob), Some(Msg::Reply { seq: 3, reply: Reply::refused(Refusal::Busy) }));

        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(!g.party.on);
    }

    #[test]
    fn party_menu_wire_tags_do_not_collide_and_host_guest_flow_handles_busy_off_and_late_replies() {
        use fnv_esm::{LoadOrder, Plugin, Schema};
        use fnv_game::game::GameConfig;
        use fnv_game::GameData;
        use fnv_sim::{FormStore, RefTable, SimConfig, World};

        // Tags T_GREET (5), T_ACTIVATE (6), T_BUTTON (7) remain distinct on the wire.
        assert_ne!(T_GREET, T_ACTIVATE);
        assert_ne!(T_ACTIVATE, T_BUTTON);
        assert_eq!(Msg::Open { seq: 1, actor: 10, topic: 20 }.encode()[0], T_GREET);
        assert_eq!(Msg::Activate { seq: 1, reference: 10 }.encode()[0], T_ACTIVATE);
        assert_eq!(Msg::Button { seq: 1, index: 2 }.encode()[0], T_BUTTON);

        // Over-limit MenuReply bounds and unknown MenuThen tags are rejected.
        let shown = Msg::MenuReply { seq: 1, reply: MenuReply { then: MenuThen::Shown { message: FormId(10), buttons: 3, hidden: vec![1] }, items: vec![] } }.encode();
        assert!(Msg::decode(&shown[..shown.len() - 1]).is_none());
        let mut bad_btns = shown.clone();
        bad_btns[10] = BUTTONS_MAX as u8 + 1;
        assert!(Msg::decode(&bad_btns).is_none());
        let mut bad_hidden = shown.clone();
        bad_hidden[11] = BUTTONS_MAX as u8 + 1;
        assert!(Msg::decode(&bad_hidden).is_none());
        let mut bad_then = Msg::MenuReply { seq: 1, reply: MenuReply { then: MenuThen::Done, items: vec![] } }.encode();
        bad_then[5] = 9;
        assert!(Msg::decode(&bad_then).is_none());

        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let sub = [&b"HEDR"[..], &(hedr.len() as u16).to_le_bytes(), &hedr].concat();
        let tes4 = [&b"TES4"[..], &(sub.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &[0; 4], &[0; 4], &15u16.to_le_bytes(), &[0; 2], &sub].concat();
        let plugins = vec![Plugin::parse(&tes4, "PartyMenuHost.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
        let data = GameData::build(&lo, &schema, fnv_script::FunctionTable::load(&functions).unwrap(), &json, &refs);
        let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, "Guest".into());
        let mut held = Held::default();

        // Missing snapshot -> Busy; Party mode off -> Off.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Activate { seq: 1, reference: 0xB00 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 1, reply: MenuReply::refused(Refusal::Busy) }));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 2, index: 0 }.encode()));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 2, reply: MenuReply::refused(Refusal::Off) }));

        // Guest sends Request::Activate and ignores late MenuReply box (seq mismatch).
        let mut guest_tables = Tables { on: true, host: false, me: Some(1), ..Default::default() };
        let mut guest_held = Held::default();
        let mut corner = None;
        g.party.out.push(Request::Activate { reference: FormId(0xB00) });
        guest_talks(&mut g, &mut guest_tables, true, &mut guest_held, &mut corner);
        let seq = guest_held.menu_pending.expect("waiting for Activate reply");
        assert!(guest_tables.actions_out.iter().any(|(_, game_id, blob)| *game_id == game::PARTY && matches!(Msg::decode(blob), Some(Msg::Activate { seq: s, reference: 0xB00 }) if s == seq)));
        // Late/mismatched sequence does not clear menu_pending or open a box.
        let stale = MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 3, hidden: vec![] }, items: vec![] };
        guest_tables.actions_in.push((0, 1, game::PARTY, Msg::MenuReply { seq: seq.wrapping_add(1), reply: stale }.encode()));
        guest_talks(&mut g, &mut guest_tables, true, &mut guest_held, &mut corner);
        assert_eq!(guest_held.menu_pending, Some(seq));
        assert!(g.message_box.is_none());

        // Host clears g.party.menu.boxes on party=false with zero incoming messages, and rejects
        // a subsequent stale Msg::Button with Refusal::NoTalk after re-enable and complete snapshot.
        g.party.menu.boxes.insert(
            1,
            fnv_game::coop_party_menu::HostBox {
                reference: FormId(0xB00),
                state: fnv_game::game::MessageBox {
                    message: FormId(0x300),
                    buttons: 3,
                    pressed: None,
                    owner: Some("host-box".into()),
                    hidden: Vec::new(),
                },
            },
        );
        tables.actions_in.clear();
        tables.actions_out.clear();
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(g.party.menu.boxes.is_empty());
        assert!(tables.actions_out.is_empty());

        // No word yet of the guest's character: Busy, so nothing runs on the host's own.
        let snap = Msg::Items { seq: 11, last: true, entries: Vec::new() }.encode();
        tables.actions_in.push((1, 0, game::PARTY, snap.clone()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 11, index: 0 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 11, reply: MenuReply::refused(Refusal::Busy) }));

        tables.actions_in.push((1, 0, game::PARTY, Msg::Stats { stats: vec![], perks: vec![], reps: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, snap));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 11, index: 0 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 11, reply: MenuReply::refused(Refusal::NoTalk) }));

        // Guest clears HOST_BOX, waiting, and menu_pending on party off, suppresses queued stale
        // Request::Button, preserves unrelated MessageBox, and handles late MenuReply safely after re-enable.
        let mut g2 = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        g2.coop_guest = true;
        g2.party.remote = true;
        g2.cfg.modal_message_boxes = true;
        g2.show_box_buttons(FormId(0x302), 1);
        g2.party_menu_reply(MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 3, hidden: vec![] }, items: vec![] });
        if let Some(b) = &mut g2.message_box {
            b.pressed = Some(1);
        }
        g2.party.out.push(Request::Button { index: 1 });
        guest_held.menu_pending = Some(seq);
        guest_tables.actions_out.clear();
        guest_talks(&mut g2, &mut guest_tables, false, &mut guest_held, &mut corner);
        assert!(!g2.party.remote);
        assert!(g2.party.menu.waiting.is_none());
        assert!(g2.party.menu.box_serial.is_none());
        assert!(guest_held.menu_pending.is_none());
        assert!(g2.message_box.is_none());
        assert_eq!(g2.boxes, vec![FormId(0x302)]);
        assert!(!guest_tables.actions_out.iter().any(|(_, id, _)| *id == game::PARTY));

        // Unrelated non-HOST_BOX message box is untouched across party off->on, and old seq reply stays late.
        g2.message_box = Some(fnv_game::game::MessageBox { message: FormId(0x302), buttons: 1, pressed: None, owner: Some("local".into()), hidden: Vec::new() });
        guest_tables.actions_in.push((
            0,
            1,
            game::PARTY,
            Msg::MenuReply { seq, reply: MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 3, hidden: vec![] }, items: vec![] } }.encode(),
        ));
        guest_talks(&mut g2, &mut guest_tables, true, &mut guest_held, &mut corner);
        assert_eq!(g2.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some("local"));
        assert_eq!(g2.boxes, vec![FormId(0x302)]);
    }

    // ---- the whole system, over a played world the game holds only in its turns ----------

    const TOKEN: FormId = FormId(0x700);
    const PAY: FormId = FormId(0x701);
    const CLERK: FormId = FormId(0x320);
    const SHOP: FormId = FormId(0x200);
    const DELIVER: FormId = FormId(0xA03);

    /// A clerk in a shop with a greeting, a chat, a goodbye and a delivery: offered to a player
    /// holding a token (`GetItemCount >= 1` on the target), its result takes the token and
    /// gives five of the pay.
    fn clerk_plugin() -> fnv_esm::Plugin {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |text: &str| [text.as_bytes(), &[0]].concat();
        let id = |v: u32| v.to_le_bytes().to_vec();
        let record = |sig: &[u8; 4], form: u32, subs: &[Subrecord]| {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &form.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        };
        let group = |label: [u8; 4], kind: i32, body: &[u8]| [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat();
        // `player.<op> <item slot> <count>`, the player reference 1 of the script.
        let call = |op: u16, slot: u16, count: i32| {
            let params = [&2u16.to_le_bytes()[..], b"r", &slot.to_le_bytes(), b"n", &count.to_le_bytes()].concat();
            [&0x1Cu16.to_le_bytes()[..], &1u16.to_le_bytes(), &op.to_le_bytes(), &(params.len() as u16).to_le_bytes(), &params].concat()
        };
        let unit = |code: &[u8], refs: &[u32]| {
            let head = [&[0u8; 4][..], &(refs.len() as u32).to_le_bytes(), &(code.len() as u32).to_le_bytes(), &[0; 4], &0u16.to_le_bytes(), &1u16.to_le_bytes()].concat();
            let mut out = vec![sub(b"SCHR", head)];
            if !code.is_empty() {
                out.push(sub(b"SCDA", code.to_vec()));
            }
            out.extend(refs.iter().map(|r| sub(b"SCRO", id(*r))));
            out
        };
        let holds_token = [&[0x60u8, 0, 0, 0][..], &1f32.to_le_bytes(), &47u16.to_le_bytes(), &[0; 2], &TOKEN.0.to_le_bytes(), &[0; 4], &1u32.to_le_bytes(), &[0; 4]].concat();
        // A topic with its one line; `kind` its type, `flags` 2 for the top level.
        let topic = |form: u32, edid: &str, kind: u8, flags: u8, info: u32, goodbye: u8, cond: Option<Vec<u8>>, end: Vec<Subrecord>| {
            let trdt = [id(0), id(50), vec![0; 4], vec![1, 0, 0, 0], id(0), vec![0; 4]].concat();
            let mut line = vec![sub(b"DATA", vec![0, 0, goodbye, 0]), sub(b"QSTI", id(0x900)), sub(b"TRDT", trdt), sub(b"NAM1", z(edid)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))];
            line.extend(cond.map(|c| sub(b"CTDA", c)));
            line.extend(unit(&[], &[]));
            line.push(sub(b"NEXT", vec![]));
            line.extend(end);
            line.push(sub(b"ANAM", id(0x920)));
            let subs = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![kind, flags])];
            [record(b"DIAL", form, &subs), group(form.to_le_bytes(), 7, &record(b"INFO", info, &line))].concat()
        };
        let deliver = unit(&[call(0x1052, 2, 1), call(0x1002, 3, 5)].concat(), &[FormId::PLAYER_REF.0, TOKEN.0, PAY.0]);
        let misc = |form: u32, edid: &str| record(b"MISC", form, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())]);
        let npc = |form: u32, edid: &str| record(b"NPC_", form, &[sub(b"EDID", z(edid))]);
        let quest = record(b"QUST", 0x900, &[sub(b"EDID", z("ShopQuest")), sub(b"DATA", vec![1, 50, 0, 0, 0, 0, 0, 0])]);
        let placed = record(b"ACHR", CLERK.0, &[sub(b"EDID", z("ShopClerkREF")), sub(b"NAME", id(0x920)), sub(b"DATA", vec![0; 24])]);
        let shop = [record(b"CELL", SHOP.0, &[sub(b"EDID", z("Shop")), sub(b"DATA", vec![1])]), group(SHOP.0.to_le_bytes(), 6, &group(SHOP.0.to_le_bytes(), 9, &placed))].concat();
        let end = || unit(&[], &[]);
        let bytes = [
            record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
            group(*b"MISC", 0, &[misc(TOKEN.0, "ShopToken"), misc(PAY.0, "ShopPay")].concat()),
            group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE.0, "Player"), npc(0x920, "ShopClerk")].concat()),
            group(*b"QUST", 0, &quest),
            group(
                *b"DIAL",
                0,
                &[
                    topic(0x930, "GREETING", 0, 0, 0xA01, 0, None, end()),
                    topic(0x931, "GOODBYE", 1, 0, 0xA02, 1, None, end()),
                    topic(0x932, "ShopDeliver", 0, 2, DELIVER.0, 0, Some(holds_token), deliver),
                    topic(0x933, "ShopChat", 0, 2, 0xA04, 0, None, end()),
                ]
                .concat(),
            ),
            group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &shop))),
        ]
        .concat();
        fnv_esm::Plugin::parse(&bytes, "Shop.esm".into()).unwrap()
    }

    /// One player's game with [`talks`], as the engine keeps it: the played world in
    /// [`SimState`], an empty stand-in in the game.
    fn player_app(host: bool) -> App {
        let mut script = ScriptState::over_plugins(&[clerk_plugin()]);
        let rt = script.rt.as_mut().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let world = std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default()));
        let mut sim = SimState { forms, refs, world };
        with_world(rt, &mut sim, |rt| rt.game.new_game());
        rt.game.coop_guest = !host;
        sim.world.get(CLERK).unwrap().cell = Some(SHOP);
        let mut tables = Tables { on: true, host, me: Some(u8::from(!host)), ..Default::default() };
        if host {
            tables.names.insert(1, "Guest".into());
            tables.spots.insert(1, (SHOP.0, [100.0, 0.0, 0.0]));
        }
        let mut lobby = LobbySettings::default();
        assert!(lobby.set_own(KEY, "1"));
        let mut app = App::new();
        app.insert_resource(script).insert_resource(sim).insert_resource(tables).insert_resource(lobby).add_systems(Update, talks);
        app.update();
        app
    }

    /// What the player does in `app`'s game, in the played world as the menus do it.
    fn play<R>(app: &mut App, f: impl FnOnce(&mut fnv_game::Game) -> R) -> R {
        app.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game))
        })
    }

    /// `from`'s messages reach `to`, whose game takes them; they are returned decoded.
    fn deliver_messages(from: &mut App, sender: u8, to: &mut App) -> Vec<Msg> {
        let sent = std::mem::take(&mut from.world_mut().resource_mut::<Tables>().actions_out);
        let msgs = sent.iter().filter_map(|(_, _, blob)| Msg::decode(blob)).collect();
        to.world_mut().resource_mut::<Tables>().actions_in.extend(sent.into_iter().map(|(table, game, blob)| (sender, table, game, blob)));
        to.update();
        msgs
    }

    /// The guest talks to the clerk and the host answers; the guest's greeting is skipped over.
    /// Returns what the guest sent.
    fn open_talk(guest: &mut App, host: &mut App) -> Vec<Msg> {
        play(guest, |g| g.start_dialogue(CLERK, None)).unwrap();
        guest.update();
        let asked = deliver_messages(guest, 1, host);
        deliver_messages(host, 0, guest);
        play(guest, |g| {
            for _ in 0..8 {
                if g.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
                    g.skip_response();
                }
            }
            // Past the pause between two requests.
            g.party.clock += 1.0;
        });
        asked
    }

    fn offered(app: &mut App) -> Vec<FormId> {
        play(app, |g| g.dialogue.as_ref().expect("the conversation opened").choices.iter().map(|c| c.info).collect())
    }

    fn give(app: &mut App, item: FormId, count: i32) {
        app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, item, count).unwrap();
    }

    fn carried(app: &mut App, item: FormId) -> i32 {
        app.world_mut().resource_mut::<SimState>().world.item_count(FormId::PLAYER_REF, item).unwrap()
    }

    #[test]
    fn a_guests_own_items_reach_the_host_and_show_the_choice_they_open() {
        for tokens in [0, 2] {
            let (mut host, mut guest) = (player_app(true), player_app(false));
            // The host's own token never counts for the guest.
            give(&mut host, TOKEN, 1);
            if tokens > 0 {
                give(&mut guest, TOKEN, tokens);
            }
            let asked = open_talk(&mut guest, &mut host);
            let told: Vec<(u32, i32)> = (tokens > 0).then_some((TOKEN.0, tokens)).into_iter().collect();
            assert!(asked.iter().any(|m| matches!(m, Msg::Items { last: true, entries, .. } if *entries == told)), "{asked:?}");
            let list = offered(&mut guest);
            assert!(!list.is_empty(), "the clerk always has something to say");
            assert_eq!(list.contains(&DELIVER), tokens > 0, "{tokens} tokens: {list:?}");
        }
    }

    #[test]
    fn what_the_hosts_script_takes_and_gives_changes_the_guests_own_inventory() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        give(&mut host, TOKEN, 1);
        give(&mut guest, TOKEN, 2);
        open_talk(&mut guest, &mut host);
        let at = offered(&mut guest).iter().position(|i| *i == DELIVER).expect("the delivery is offered");
        play(&mut guest, |g| g.choose(at)).unwrap();
        guest.update();
        deliver_messages(&mut guest, 1, &mut host);
        deliver_messages(&mut host, 0, &mut guest);
        assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (1, 5), "one token taken, the pay given");
        assert_eq!((carried(&mut host, TOKEN), carried(&mut host, PAY)), (1, 0), "the host's own items stay");
    }
}
