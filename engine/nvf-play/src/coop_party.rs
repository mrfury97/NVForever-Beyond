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
//!   request ([`Msg::Open`], [`Msg::Pick`], [`Msg::Leave`]); the host answers a guest alone with
//!   [`Msg::Reply`]. The host's own game applies them with `Game::party_open` and the others;
//!   every check is there, and the host's guard only checks that a blob parses and is for
//!   the host.
//!
//! Log: `party mode: ...`.

use crate::coop_tables::{game, Tables, R, W};
use crate::lobby_settings::LobbySettings;
use crate::script::ScriptState;
use crate::PlaySet;
use bevy::prelude::*;
use fnv_game::coop_party::{Notice, Refusal, Reply, Request, Then};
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
    /// The host's answer to request `seq`.
    Reply { seq: u32, reply: Reply },
}

const T_ITEMS: u8 = 0;
const T_OPEN: u8 = 1;
const T_PICK: u8 = 2;
const T_LEAVE: u8 = 3;
const T_STATS: u8 = 4;
/// An open with a topic: a guest's script force greet (#7518).
const T_GREET: u8 = 5;
/// Values a [`Msg::Stats`] carries at most [design: S.P.E.C.I.A.L., karma and the skills are
/// 21, so this leaves room for more].
const STATS_MAX: usize = 40;
/// Perks and reputations a [`Msg::Stats`] carries at most: the game side's limits (tagged there).
const PERKS_MAX: usize = fnv_game::coop_party::PERKS_MAX;
const REPS_MAX: usize = fnv_game::coop_party::REPS_MAX;
const T_REPLY: u8 = 16;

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
            T_OPEN => Msg::Open { seq: r.u32()?, actor: r.u32()?, topic: 0 },
            T_GREET => match (r.u32()?, r.u32()?, r.u32()?) {
                (_, _, 0) => return None,
                (seq, actor, topic) => Msg::Open { seq, actor, topic },
            },
            T_PICK => Msg::Pick { seq: r.u32()?, index: r.u8()?, info: r.u32()? },
            T_LEAVE => Msg::Leave { seq: r.u32()? },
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
    mut held: Local<Held>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let g = &mut rt.game;
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on) else {
        g.party = Default::default();
        held.items.clear();
        held.pending = None;
        return;
    };
    if tables.host {
        // Where each actor with a physics character is drawn, for the reach checks: only while
        // a guest's request waits. Keyed by reference, so an actor's parts (which carry its
        // `RefVisual` with their own local transforms) never stand in for it; an actor with no
        // character falls back to its place in the world's state.
        g.party.drawn.clear();
        if let Some(phys) = phys.as_deref().filter(|_| tables.actions_in.iter().any(|a| a.2 == game::PARTY)) {
            g.party.drawn = phys.npcs.keys().filter_map(|&id| phys.npc_drawn_feet(id).map(|f| (FormId(id), f))).collect();
        }
        host_talks(g, tables, party_on(lobby.as_deref()), &mut held);
    } else {
        if let Some(time) = time.as_deref() {
            g.party.clock = time.elapsed_secs_f64();
        }
        guest_talks(g, tables, party_on(lobby.as_deref()), &mut held, &mut corner);
    }
}

fn host_talks(g: &mut fnv_game::Game, tables: &mut Tables, party: bool, held: &mut Held) {
    g.party.spots = tables.spots.iter().map(|(&id, &(space, feet))| (id, (FormId(space), feet))).collect();
    // A guest that left takes its talk with it.
    g.party.talks.retain(|id, _| tables.names.contains_key(id));
    held.items.retain(|id, _| tables.names.contains_key(id));
    g.party.traits.retain(|id, _| tables.names.contains_key(id));
    for (from, table, blob) in tables.take_actions(game::PARTY) {
        let (0, Some(msg)) = (table, Msg::decode(&blob)) else { continue };
        let at = tables.actors.get(&from).map(|r| FormId(*r));
        let reply = |seq: u32, reply: Reply| Msg::Reply { seq, reply }.encode();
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
            // choice on screen and can try again.
            Msg::Open { seq, .. } | Msg::Pick { seq, .. } if held.items.get(&from).is_none_or(|(s, _, whole)| *s != seq || !*whole) => {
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
            Msg::Pick { seq, index, info } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_pick(from, at, &items, usize::from(index), FormId(info));
                info!("party mode: {} picks {} ({}): {}", tables.name(from), index, g.data.name(FormId(info)), outcome(&r));
                tables.send(u32::from(from), game::PARTY, reply(seq, r));
            }
            Msg::Reply { .. } => {}
        }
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
    for (from, table, blob) in tables.take_actions(game::PARTY) {
        if from != 0 || u8::try_from(table).ok() != tables.me {
            continue;
        }
        if let Some(Msg::Reply { seq, reply }) = Msg::decode(&blob) {
            if held.pending == Some(seq) {
                held.pending = None;
                g.party_reply(reply);
            } else {
                info!("party mode: the host's answer to request {seq} came after this game stopped waiting for it ({}): only its item changes are taken", outcome(&reply));
                g.party_reply_late(&reply);
            }
        }
    }
    g.party_tick();
    if let Some(notice) = g.party.notice.take() {
        if matches!(notice, Notice::NoAnswer) {
            held.pending = None;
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
        let leave = matches!(req, Request::Leave);
        let m = match req {
            Request::Open { actor, topic } => Msg::Open { seq, actor: actor.0, topic: topic.map_or(0, |t| t.0) },
            Request::Pick { index, info } => Msg::Pick { seq, index: index.min(255) as u8, info: info.0 },
            Request::Leave => Msg::Leave { seq },
        };
        // The answer waited for; a Leave has none, and drops what was waited for.
        held.pending = (!leave).then_some(seq);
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
        use fnv_game::{Game, GameData};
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
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

        let mut tables = Tables { on: true, host: true, ..Default::default() };
        tables.names.insert(1, "Guest".into());
        let mut held = Held::default();

        // 1. Missing item snapshot for seq 1: host answers Busy (retryable), not NotAvailable.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Pick { seq: 1, index: 0, info: 42 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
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
    }
}
