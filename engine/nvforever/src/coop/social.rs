//! The players' actions (`nvf_play::coop_tables`) on the session's reliable stream
//! (`nvf_coop::action`), and the host's checks on the guests' ones.
//!
//! - [`pump`], each frame: this game's actions out ([`Tables::actions_out`]), each as one
//!   reliable item; the others' in ([`Tables::actions_in`]). The host takes a guest's
//!   action (its guard admitted it: [`host_rules`]), stamps the sender on it
//!   (`nvf_coop::action::relay`) and passes it on to every other guest; a guest takes
//!   the host's items as they come, the sender already stamped.
//! - [`host_rules`]: what the host lets through, per game, beyond the guard's parse and
//!   blob size: a rate per guest, and the game's own check of what the blob says
//!   (module tests). A duel's or a trade's messages must name one the host saw begin
//!   ([`Open`]: the invitations it let through and its own).
//! - [`EmoteBounds`]: a guest's state names an emote of this build's catalog.
//! - Chat ([`ChatPart`]): a guest's parts are the host's alone, never relayed; the host's game
//!   sends each player its own copy of a message, the action's table naming that player.
//!
//! Log lines: `co-op actions: …` (a refused send, the first of each game heard).

use super::{label, Coop};
use bevy::prelude::*;
use nvf_coop::action::{self, Action, Actions, GameRule, ANYONE};
use nvf_coop::guard::{Ctx, Rate, Reason, Rule, Subject, Verdict};
use nvf_coop::net::MAX_GUESTS;
use nvf_play::coop_social::duel::DELAY_MS;
use nvf_play::coop_social::trade::{cost, PRICE_MAX};
use nvf_coop::repl::ItemData;
use nvf_play::coop_social::wire::{Data, Msg, Units};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use nvf_play::coop_tables::{game, Tables, R};
use nvf_play::world_marks::PingMsg;

/// Players' ids: the host 0, the guests 1 to [`MAX_GUESTS`].
fn a_player(id: u32) -> bool {
    id <= MAX_GUESTS as u32
}

/// The duels and trades under way, as the host saw them begin: (nonce, inviter, invited),
/// the newest last, at most [`OPEN_PER_INVITER`] of each inviter's (a new one forgets only
/// the inviter's own oldest, never another player's); and when each player last invited. Shared by the
/// guard's rule ([`Social`]) and [`pump`] (the host's own invitations) [design: a guest
/// cannot speak for a duel or a trade it is not in].
#[derive(Clone, Default)]
pub(super) struct Open(Arc<Mutex<OpenInner>>, Arc<AtomicBool>, Arc<AtomicU32>);

#[derive(Default)]
struct OpenInner {
    sessions: VecDeque<(u16, u8, u8)>,
    invited_at: BTreeMap<u8, Instant>,
    /// The trade buys let through, (session nonce, buyer, deal), the newest
    /// [`DEALS_KEPT`]: a deal passes once.
    deals: VecDeque<(u16, u8, u32)>,
}

/// How many trade deals the host remembers [design: as many as the owner does, per
/// session of one inviter's two at a time, with room].
const DEALS_KEPT: usize = 1024;

/// How many duels and trades the host remembers for each inviter [design: a duel and a
/// trade at once; the players are few ([`MAX_GUESTS`]), so the whole is bounded too].
const OPEN_PER_INVITER: usize = 2;
/// The least time between one player's invitations [design: one a second].
const INVITE_GAP: Duration = Duration::from_secs(1);

impl Open {
    /// The host's "Extra co-op games" row (`nvf_play::extra_games`), told each frame by
    /// [`pump`]: off, the host takes no Caravan invitation or message from a guest.
    pub(super) fn set_extra(&self, on: bool) {
        self.1.store(on, Ordering::Relaxed);
    }

    fn extra(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }

    /// The host's "Extra co-op games" row as [`pump`] last told it (for the other games'
    /// rules, `arm.rs`).
    pub(super) fn extra_on(&self) -> bool {
        self.extra()
    }

    /// The key arm wrestling matches go under in the host's game (the saloon's cell, found
    /// by editor ID: `nvf_play::armwrestle_coop::ArmBodies::table`), told each frame by
    /// [`pump`]; `None` while the host is not at the table. A guest's message for any other
    /// table is dropped (`arm.rs`).
    pub(super) fn set_arm_table(&self, key: Option<u32>) {
        self.2.store(key.unwrap_or(0), Ordering::Relaxed);
    }

    pub(super) fn arm_table(&self) -> Option<u32> {
        Some(self.2.load(Ordering::Relaxed)).filter(|k| *k != 0)
    }

    fn lock(&self) -> MutexGuard<'_, OpenInner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `by` invited `to` to the session `nonce`.
    pub(super) fn invited(&self, nonce: u16, by: u8, to: u8) {
        let mut o = self.lock();
        o.sessions.retain(|e| !(e.0 == nonce && e.1 == by));
        o.sessions.push_back((nonce, by, to));
        // Only this inviter's own oldest go: one player's invitations never end another
        // pair's duel or trade.
        while o.sessions.iter().filter(|e| e.1 == by).count() > OPEN_PER_INVITER {
            if let Some(i) = o.sessions.iter().position(|e| e.1 == by) {
                o.sessions.remove(i);
            }
        }
    }

    /// Player `id` left or joined: its duels and trades are over, and its deals with them
    /// (a guest that comes back counts its nonces and deals from the start again, so its
    /// first buys are not the old ones'), and its invitation clock starts again.
    pub(super) fn forget(&self, id: u8) {
        let mut o = self.lock();
        o.sessions.retain(|e| e.1 != id && e.2 != id);
        o.deals.retain(|d| d.1 != id);
        o.invited_at.remove(&id);
    }

    /// `a` and `b` are the two players of the session `nonce`.
    fn between(&self, nonce: u16, a: u8, b: u8) -> bool {
        self.lock().sessions.iter().any(|&(n, x, y)| n == nonce && ((x, y) == (a, b) || (x, y) == (b, a)))
    }

    /// `a` is one of the session's players.
    fn with(&self, nonce: u16, a: u8) -> bool {
        self.lock().sessions.iter().any(|&(n, x, y)| n == nonce && (x == a || y == a))
    }

    /// The buy `deal` of session `nonce` by `from` passes: once (a resent or replayed buy
    /// is the host's to drop, before it reaches the owner).
    fn deal_once(&self, nonce: u16, from: u8, deal: u32) -> bool {
        let mut o = self.lock();
        if o.deals.contains(&(nonce, from, deal)) {
            return false;
        }
        o.deals.push_back((nonce, from, deal));
        // The oldest go first.
        while o.deals.len() > DEALS_KEPT {
            o.deals.pop_front();
        }
        true
    }

    /// `by` may invite now (and is counted as having invited): at most one a [`INVITE_GAP`].
    fn may_invite(&self, by: u8, now: Instant) -> bool {
        let mut o = self.lock();
        if o.invited_at.get(&by).is_some_and(|&t| now.saturating_duration_since(t) < INVITE_GAP) {
            return false;
        }
        o.invited_at.insert(by, now);
        true
    }
}

/// The interaction wheel's messages [design]:
/// - one a guest can read, for another player;
/// - an invitation under the sender's own nonce (its id in the top 4 bits, as
///   `nvf_play::coop_social` makes them), at most one a second;
/// - any other message of a duel or a trade between the sender and that player that the
///   host saw begin; a thrown body's, of one the sender is in, since it goes to everyone;
/// - a duel's countdown within the duel's own (`nvf_play::coop_social::duel::DELAY_MS`), its
///   winner one of its two players or nobody, a thrown body's velocity within what a duel
///   throws (`nvf_play::coop_social::duel::THROW`, with room).
struct Social(Open);

/// The fastest a duel's thrown body may go, game units a second, along each axis [design].
const THROW_MAX: i32 = 1000;

impl GameRule for Social {
    fn check(&self, ctx: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some(m) = Msg::decode(blob) else { return Verdict::Drop(Reason::Rule("social: unreadable")) };
        if !a_player(table) || table == u32::from(from) {
            return Verdict::Drop(Reason::Rule("social: for no other player"));
        }
        let to = table as u8;
        let nonce = m.nonce();
        // Play Caravan is a game NVForever adds: with the Extra co-op games off nobody may
        // start one on this host's party; a game already begun is carried on, and its messages
        // still pass, whatever the row says now [design].
        let caravan = matches!(m, Msg::Invite { kind: nvf_play::coop_social::wire::Kind::Caravan, .. });
        if caravan && !self.0.extra() {
            return Verdict::Drop(Reason::Rule("social: the extra co-op games are off"));
        }
        let known = match m {
            Msg::Invite { .. } => {
                if nonce >> 12 != u16::from(from & 0xF) {
                    return Verdict::Drop(Reason::Rule("social: an invitation under another's nonce"));
                }
                if !self.0.may_invite(from, ctx.now) {
                    return Verdict::Drop(Reason::Rate);
                }
                self.0.invited(nonce, from, to);
                return Verdict::Accept;
            }
            Msg::Thrown { .. } => self.0.with(nonce, from),
            _ => self.0.between(nonce, from, to),
        };
        if !known {
            return Verdict::Drop(Reason::Rule("social: no such duel or trade"));
        }
        // A buy passes once: its deal is the buyer's number for it (0 is none).
        if let Msg::TradeBuy { deal, .. } = m {
            if deal == 0 || !self.0.deal_once(nonce, from, deal) {
                return Verdict::Drop(Reason::Rule("social: a trade deal that was heard before"));
            }
        }
        let item_ok = |item: u32| ctx.forms.is_none_or(|f| f.item(item));
        // What a line or a sale names of an item's units and data: in bounds, and what that
        // item can have (mods only in its own slots).
        let units_ok = |item: u32, u: &Units| u.in_bounds() && ctx.forms.is_none_or(|f| f.item_data(item, &ItemData { condition: u.at, mods: u.mods, ..Default::default() }));
        let data_ok = |item: u32, d: &Data| d.in_bounds() && ctx.forms.is_none_or(|f| f.item_data(item, &ItemData { condition: d.condition, mods: d.mods, magazine: d.magazine, owner: d.owner }));
        // A price is 1 to PRICE_MAX (a price of 0 is the owner declining); what a count of
        // them costs fits in the caps a player holds (`trade::cost`).
        let priced = |item: u32, units: &Units, count: u16, each: u32| count >= 1 && (1..=PRICE_MAX).contains(&each) && cost(each, count).is_some() && item_ok(item) && units_ok(item, units);
        let in_bounds = match m {
            Msg::TradeStock { items, .. } => items.iter().all(|(item, units, count)| *count >= 1 && item_ok(*item) && units_ok(*item, units)),
            // (a count of 0 withdraws the request)
            Msg::TradeRequest { item, units, .. } => item_ok(item) && units_ok(item, &units),
            Msg::TradePrice { item, units, each, .. } => each <= PRICE_MAX && item_ok(item) && units_ok(item, &units),
            Msg::TradeBuy { item, units, count, each, .. } | Msg::TradeRefused { item, units, count, each, .. } => priced(item, &units, count, each),
            // The units a sale hands over add up to what was bought, each in bounds.
            Msg::TradeSold { item, units, count, each, groups, .. } => priced(item, &units, count, each) && groups.iter().map(|g| u32::from(g.1)).sum::<u32>() == u32::from(count) && groups.iter().all(|(d, n)| *n >= 1 && data_ok(item, d)),
            Msg::DuelFreeze { delay_ms, .. } => (DELAY_MS.0..=DELAY_MS.1).contains(&delay_ms),
            Msg::DuelOver { winner, .. } => winner == from || winner == to || winner == u8::MAX, // 255: nobody
            Msg::Thrown { velocity, .. } => velocity.iter().all(|v| v.abs() <= THROW_MAX),
            // A Caravan deck: card forms this load order has, at most what a deck holds.
            Msg::CaravanDeck { cards, .. } => cards.len() <= nvf_play::coop_social::wire::DECK_PAGE && cards.iter().all(|&c| ctx.forms.is_none_or(|f| f.caravan_card(c))),
            // A move's side is one of the two, its track and cards within the board's.
            Msg::CaravanMove { mv, .. } => nvf_play::coop_social::wire::CaravanMove::in_bounds(&mv),
            // A stake offer is no more than the caps the sender says it holds, and only the
            // inviter (whose id is in the nonce) announces the stake as agreed.
            Msg::CaravanBet { funds, offer, agreed, .. } => offer.is_none_or(|o| o <= funds) && (!agreed || nonce >> 12 == u16::from(from & 0xF)),
            // The rest carry nothing to bound: a session's own words.
            Msg::Invite { .. } | Msg::Answer { .. } | Msg::Quit { .. } | Msg::DuelReady { .. } | Msg::DuelHit { .. } | Msg::TradeBrowse { .. } => true,
        };
        if !in_bounds {
            return Verdict::Drop(Reason::Bounds);
        }
        Verdict::Accept
    }
}

/// A guest's state: its emote one of this build's (`nvf_play::emotes::CATALOG`; 0 none),
/// in a phase there is (`nvf_coop::net::emote`) [design: the others' games look the emote
/// up by its number].
pub(super) struct EmoteBounds;

impl Rule for EmoteBounds {
    fn check(&self, _: &Ctx, subject: &Subject) -> Verdict {
        if let Subject::Msg(nvf_coop::net::Msg::State { state, .. }) = subject {
            let e = &state.emote;
            if usize::from(e.id) > nvf_play::emotes::CATALOG.len() || e.phase > nvf_coop::net::emote::ONCE {
                return Verdict::Drop(Reason::Bounds);
            }
        }
        Verdict::Accept
    }
}

/// A ping: for everyone, readable, at a place the host knows, its point near where the
/// guest last stood [design: a ping is something the guest can see; the guard's
/// `Reason::Moved` reach is the guest's own movement, this is the ping's].
struct Ping;

/// How far from the guest's last state a ping's point may be (game units) [design: past a
/// long sight line].
const PING_REACH: f32 = 30_000.0;

impl GameRule for Ping {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some(p) = PingMsg::decode(blob) else { return Verdict::Drop(Reason::Rule("ping: unreadable")) };
        if table != game::EVERYONE {
            return Verdict::Drop(Reason::Rule("ping: not for everyone"));
        }
        if p.clear {
            return Verdict::Accept;
        }
        let place = if p.interior != 0 { nvf_coop::net::Place::Interior(p.interior) } else { nvf_coop::net::Place::Exterior(p.world) };
        if ctx.forms.is_some_and(|f| !f.place(place)) {
            return Verdict::Drop(Reason::Bounds);
        }
        if let Some(last) = ctx.last {
            let d = (0..3).map(|i| (p.pos[i] - last.feet[i]).powi(2)).sum::<f32>().sqrt();
            if d > PING_REACH {
                return Verdict::Drop(Reason::Moved);
            }
        }
        Verdict::Accept
    }
}

/// The actor a guest talks to: table 0, one reference (0: none), a placed actor the host
/// knows. Not measured against the guest: the host's rule sees the actor's place in the
/// plugins, not where it is now (a companion or a scheduled NPC is far from it) [design].
struct Talk;

impl GameRule for Talk {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        let mut r = R(blob);
        let (0, Some(actor), true) = (table, r.u32(), r.done()) else { return Verdict::Drop(Reason::Rule("talk: not one reference")) };
        if actor == 0 {
            return Verdict::Accept; // the talk is over
        }
        let Some(forms) = ctx.forms else { return Verdict::Accept };
        if forms.actor(actor) {
            return Verdict::Accept;
        }
        // A reference made at run time (0xFF...) is in no plugin: the host's table cannot
        // judge it, and the guest did nothing wrong in naming it.
        if actor >> 24 == 0xFF {
            return Verdict::Drop(Reason::Unknown);
        }
        Verdict::Drop(Reason::Rule("talk: not a placed actor"))
    }
}

/// A guest's party-mode request (`nvf_play::coop_party`): table 0, a message that parses, one
/// the guest sends (its items and its three requests; the host's answers are never a guest's),
/// and an opened actor a placed one. The reach, who else is talking and the choice are the host's
/// game's to check (`fnv_game::coop_party`).
struct Party;

impl GameRule for Party {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        use nvf_play::coop_party::Msg;
        if table != 0 {
            return Verdict::Drop(Reason::Rule("party: not for the host"));
        }
        match Msg::decode(blob) {
            Some(Msg::Open { actor, .. }) => match ctx.forms {
                Some(forms) if !forms.actor(actor) && actor >> 24 != 0xFF => Verdict::Drop(Reason::Rule("party: not a placed actor")),
                _ => Verdict::Accept,
            },
            Some(Msg::Activate { reference, .. }) => {
                if reference == 0 {
                    Verdict::Drop(Reason::Bounds)
                } else {
                    Verdict::Accept
                }
            }
            Some(Msg::Items { .. } | Msg::Stats { .. } | Msg::Pick { .. } | Msg::Leave { .. } | Msg::Button { .. }) => Verdict::Accept,
            Some(Msg::Reply { .. } | Msg::MenuReply { .. } | Msg::Traits { .. }) => Verdict::Drop(Reason::HostOnly),
            None => Verdict::Drop(Reason::Rule("party: unreadable")),
        }
    }
}

/// A guest's chat message part (`nvf_play::coop_chat`): one that parses, of a kind a guest
/// sends (an overheard whisper is the host's to make), a public one for everyone and a
/// whisper for the other player it names, never the sender. The host's game puts the parts
/// together, cleans and cuts the text at the lobby's limit and keeps each sender's message
/// budget (`nvf_play::coop_chat::HostChat`); this is the parse and the names [design, #8124].
struct ChatPart;

impl GameRule for ChatPart {
    fn check(&self, _: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        use nvf_play::coop_chat::{Kind, Part};
        let Some(p) = Part::decode(blob) else { return Verdict::Drop(Reason::Rule("chat: unreadable")) };
        match p.kind {
            Kind::Overheard => Verdict::Drop(Reason::HostOnly),
            Kind::Public if table != game::EVERYONE => Verdict::Drop(Reason::Rule("chat: a public message for one player")),
            Kind::Whisper if table != u32::from(p.other) || !a_player(table) || table == u32::from(from) => Verdict::Drop(Reason::Rule("chat: a whisper for no other player")),
            _ => Verdict::Accept,
        }
    }
}

/// A guest's companion request (`nvf_play::coop_companions`): a line or a wheel command, for
/// the host (table 0), naming a placed actor the host knows. Only a guest's requests are
/// taken: the party, the offers and the answers are the host's to tell. What the line is, who leads the
/// companion and whether the guest is near enough are the host's game's to judge: it knows
/// the world and the party; this is the parse and the names [design].
struct Companions;

impl GameRule for Companions {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        use nvf_play::coop_companions::Msg as C;
        let Some(m) = C::decode(blob) else {
            return Verdict::Drop(Reason::Rule("companions: unreadable"));
        };
        if table != 0 {
            return Verdict::Drop(Reason::Rule("companions: not for the host"));
        }
        let item_ok = |item: u32| item != 0 && ctx.forms.is_none_or(|f| f.item(item));
        let actor = match m {
            C::Line { actor, info } if info != 0 => actor,
            C::Wheel { actor, command }
                if usize::from(command) < fnv_game::companion_wheel::Command::ALL.len() =>
            {
                actor
            }
            C::Stimpak { actor, item } | C::Spent { actor, item, .. } if item_ok(item) => actor,
            C::InvOpen { actor } => actor,
            // The moves are of at least one and of items the game has: what the companion
            // holds and what it may be given is the host's game's to judge.
            C::InvMoves { actor, moves }
                if !moves.is_empty()
                    && moves.len() <= fnv_game::coop_companions::MOVES_MAX
                    && moves.iter().all(|&(item, count, _)| count >= 1 && item_ok(item)) =>
            {
                actor
            }
            // What the guest is: no actor, within bounds when it parses.
            C::Stats { .. } => return Verdict::Accept,
            C::Line { .. }
            | C::Wheel { .. }
            | C::Stimpak { .. }
            | C::Spent { .. }
            | C::InvMoves { .. } => return Verdict::Drop(Reason::Bounds),
            _ => return Verdict::Drop(Reason::Rule("companions: only the host tells the party")),
        };
        if actor == 0 {
            return Verdict::Drop(Reason::Bounds);
        }
        let Some(forms) = ctx.forms else {
            return Verdict::Accept;
        };
        if forms.actor(actor) {
            return Verdict::Accept;
        }
        // As a talk: a reference made at run time is in no plugin, and no fault of the guest's.
        if actor >> 24 == 0xFF {
            return Verdict::Drop(Reason::Unknown);
        }
        Verdict::Drop(Reason::Rule("companions: not a placed actor"))
    }
}

/// A guest's skip of the host's scene (`nvf_play::coop_skip`): only a press, and only to
/// the host (table 0); the offers, skips and ends are the host's alone.
struct Skip;

impl GameRule for Skip {
    fn check(&self, _: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        match nvf_play::coop_skip::Msg::decode(blob) {
            None => Verdict::Drop(Reason::Rule("skip: unreadable")),
            Some(nvf_play::coop_skip::Msg::Press { .. }) if table == 0 => Verdict::Accept,
            Some(nvf_play::coop_skip::Msg::Press { .. }) => Verdict::Drop(Reason::Rule("skip: a press is for the host")),
            Some(_) => Verdict::Drop(Reason::Rule("skip: only the host offers")),
        }
    }
}

/// The host's checks on actions, for its guard ([`Actions::kind`]).
pub(super) fn host_rules(open: Open) -> Actions {
    let mut a = Actions::default();
    // [design: a wheel's exchange is a few messages a second; a trade's stock pages come
    // in a burst.]
    a.register(game::SOCIAL, Rate { burst: 24.0, per_sec: 12.0 }, Box::new(Social(open.clone())));
    // [design: a ping a second is plenty; a few at once to place one and clear it.]
    a.register(game::PING, Rate { burst: 4.0, per_sec: 1.0 }, Box::new(Ping));
    // [design: told on a change and again every few seconds.]
    a.register(
        game::TALK,
        Rate {
            burst: 4.0,
            per_sec: 2.0,
        },
        Box::new(Talk),
    );
    // [design: a hire or a command now and then; a few at once to give several.]
    a.register(
        game::COMPANION,
        Rate {
            burst: 6.0,
            per_sec: 3.0,
        },
        Box::new(Companions),
    );
    // The shared blackjack table's asks (`super::tables`).
    super::tables::register(&mut a);
    // [design: a request is a few messages (its character, its items, then the ask), a guest
    // asks at most one each `fnv_game::coop_party::MIN_GAP` (0.35 s), and a big inventory is
    // up to eight items messages: burst 40 / 24 per sec leaves room for normal inventories
    // and short rapid-click bursts without dropping an ask unanswered.]
    a.register(game::PARTY, Rate { burst: 40.0, per_sec: 24.0 }, Box::new(Party));
    // [design: a guest presses once a scene; a few for a run of short scenes.]
    a.register(game::SKIP, Rate { burst: 4.0, per_sec: 1.0 }, Box::new(Skip));
    // The co-op matches' asks (`super::matches`).
    super::matches::register(&mut a);
    // [design: a drinking contest's steering goes 12 times a second; answers, a leave and the rest are a
    // few a minute.]
    a.register(game::DRINK, Rate { burst: 30.0, per_sec: 20.0 }, Box::new(super::drink::Drink::new(open.clone())));
    // [design: the count of taps goes every 0.08 s while tapping and again every few seconds; a
    // seat, a leave and a call for the opponent are a few a minute.]
    a.register(game::ARMWRESTLE, Rate { burst: 20.0, per_sec: 14.0 }, Box::new(super::arm::ArmWrestle::new(open)));
    // [design: a message is one part, or up to 45 for the longest; the host's game keeps the
    // message budget (`nvf_play::coop_chat::SPAM_BURST`), this bounds the parts.]
    a.register(game::CHAT, Rate { burst: 48.0, per_sec: 24.0 }, Box::new(ChatPart));
    a
}

/// The actions out and in (module notes), and the session [`Tables`] shows.
pub(super) fn pump(mut coop: ResMut<Coop>, mut tables: ResMut<Tables>, mut heard: Local<Vec<u8>>, arm: Option<Res<nvf_play::armwrestle_coop::ArmBodies>>) {
    let coop = &mut *coop;
    coop.social_open.set_extra(coop.extra_games);
    coop.social_open.set_arm_table(arm.and_then(|a| a.table));
    let inbox = std::mem::take(&mut coop.actions_in);
    let Some(link) = coop.link.as_ref() else {
        if tables.on {
            *tables = Tables::default();
        }
        return;
    };
    let me = link.id();
    let host = link.is_host();
    let names = coop.peers.iter().map(|(&id, p)| (id, label(id, &p.name))).chain(me.map(|id| (id, coop.name.clone()))).collect();
    let on = me.is_some();
    let chat = on && link.supports_peer(0, nvf_coop::net::CHAT_FEATURE);
    let mut chat_peers: Vec<u8> = if host && chat {
        std::iter::once(0)
            .chain(coop.peers.keys().copied().filter(|&id| link.supports_peer(id, nvf_coop::net::CHAT_FEATURE)))
            .collect()
    } else {
        Vec::new()
    };
    chat_peers.sort_unstable();
    chat_peers.dedup();
    if tables.on != on || tables.me != me || tables.host != host || tables.names != names || tables.chat != chat || tables.chat_peers != chat_peers {
        (tables.on, tables.me, tables.host, tables.names, tables.chat, tables.chat_peers) = (on, me, host, names, chat, chat_peers);
    }
    // The guests' actors in this world, for the host's party-mode reach checks.
    let actors: std::collections::HashMap<u8, u32> = if host { coop.peers.iter().filter_map(|(&id, p)| Some((id, p.actor?.0))).collect() } else { Default::default() };
    if tables.actors != actors {
        tables.actors = actors;
    }
    let spots: std::collections::HashMap<u8, (u32, [f32; 3])> = if host { coop.peers.iter().filter_map(|(&id, p)| p.newest().map(|s| (id, (super::space_of(s.place), s.feet)))).collect() } else { Default::default() };
    if tables.spots != spots {
        tables.spots = spots;
    }
    if !on {
        tables.actions_out.clear();
        return;
    }
    // The host's own drinking contest messages, noted for its checks before they go.
    super::drink::note_own(&tables);
    for (table, g, blob) in std::mem::take(&mut tables.actions_out) {
        // A guest's sender byte is never read: the host stamps it.
        let from = if host { me.unwrap_or(0) } else { ANYONE };
        // The host's own invitations open a duel or trade its checks know of.
        if host && g == game::SOCIAL {
            if let Some(Msg::Invite { nonce, .. }) = Msg::decode(&blob) {
                coop.social_open.invited(nonce, from, table as u8);
            }
        }
        if g == game::CHAT && !chat {
            continue;
        }
        let Some(item) = (Action { game: g, from, table, blob }).encode() else {
            warn!("co-op actions: an action of game {g} is too long to send");
            continue;
        };
        // A party-mode answer is for the one guest it names (its items are its own), and so
        // is a chat part: the host sends each negotiated player its own copy (`nvf_play::coop_chat`).
        let to = (host && (g == game::PARTY || g == game::CHAT)).then(|| u8::try_from(table).ok()).flatten();
        if host && g == game::CHAT && !to.is_some_and(|target| link.supports_peer(target, nvf_coop::net::CHAT_FEATURE)) {
            continue;
        }
        if !link.send_reliable(to, item) {
            warn!("co-op actions: the stream refused an action of game {g} (full)");
        }
    }
    for (id, item) in inbox {
        let Some(a) = Action::decode(&item) else { continue };
        if a.game == game::CHAT {
            let sender = if host { id } else { 0 };
            if !link.supports_peer(sender, nvf_coop::net::CHAT_FEATURE) {
                continue;
            }
        }
        let a = if host {
            // Admitted by the guard already; to the other guests, the sender stamped.
            let a = action::relay(id, a);
            // A guest's party-mode request and chat parts are the host's alone to take.
            if let Some(item) = a.encode().filter(|_| a.game != game::PARTY && a.game != game::CHAT) {
                for &guest in coop.peers.keys().filter(|&&g| g != id && g != 0) {
                    if !link.send_reliable(Some(guest), item.clone()) {
                        warn!("co-op actions: player {}'s stream refused a relayed action (full)", guest + 1);
                    }
                }
            }
            a
        } else {
            a
        };
        if !heard.contains(&a.game) {
            heard.push(a.game);
            info!("co-op actions: the first of game {} heard, from player {}", a.game, a.from + 1);
        }
        tables.actions_in.push((a.from, a.table, a.game, a.blob));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plain units: no condition, no mods.
    const P: Units = Units { at: None, mods: 0 };
    use nvf_coop::net::{EmoteState, Place, PlayerState};
    use nvf_play::coop_social::wire::Kind;

    fn check(acts: &Actions, from: u8, g: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: g, from: ANYONE, table, blob }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: None, forms: None }, &Subject::Item(&item))
    }

    #[test]
    fn the_host_takes_a_guests_skip_press_only_for_itself() {
        use nvf_play::coop_skip::{Msg as SkipMsg, SkipRule};
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let press = SkipMsg::Press { scene: 3 }.encode();
        assert_eq!(check(&acts, 1, game::SKIP, 0, press.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SKIP, game::EVERYONE, press, now), Verdict::Drop(Reason::Rule("skip: a press is for the host")));
        let offer = SkipMsg::Offer { scene: 3, rule: SkipRule::Anyone, film: false, votes: 0, needed: 1 }.encode();
        assert_eq!(check(&acts, 2, game::SKIP, game::EVERYONE, offer, now), Verdict::Drop(Reason::Rule("skip: only the host offers")));
        assert_eq!(check(&acts, 2, game::SKIP, 0, SkipMsg::Skip { scene: 3, film: true }.encode(), now), Verdict::Drop(Reason::Rule("skip: only the host offers")));
        assert_eq!(check(&acts, 2, game::SKIP, 0, vec![2, 1], now), Verdict::Drop(Reason::Rule("skip: unreadable")));
    }

    const NO_SUCH: Verdict = Verdict::Drop(Reason::Rule("social: no such duel or trade"));

    #[test]
    fn the_host_takes_a_guests_social_messages_only_for_another_player() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let invite = |nonce| Msg::Invite { kind: Kind::Duel, nonce }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 1, invite(1 << 12 | 1), now), Verdict::Drop(Reason::Rule("social: for no other player")), "to itself");
        assert_eq!(check(&acts, 1, game::SOCIAL, 9, invite(1 << 12 | 1), now), Verdict::Drop(Reason::Rule("social: for no other player")), "no such player");
        assert_eq!(check(&acts, 1, game::SOCIAL, 0, vec![99, 0, 0], now), Verdict::Drop(Reason::Rule("social: unreadable")));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(2 << 12 | 1), now), Verdict::Drop(Reason::Rule("social: an invitation under another's nonce")));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(1 << 12 | 1), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SOCIAL, 3, invite(1 << 12 | 2), now), Verdict::Drop(Reason::Rate), "one invitation a second");
        assert_eq!(check(&acts, 1, game::SOCIAL, 3, invite(1 << 12 | 2), now + Duration::from_secs(1)), Verdict::Accept);
    }

    #[test]
    fn a_duel_or_trade_is_spoken_for_only_by_its_two_players() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 2 << 12 | 7;
        let answer = Msg::Answer { nonce, yes: true }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, answer.clone(), now), NO_SUCH, "before any invitation");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, Msg::Invite { kind: Kind::Trade, nonce }.encode(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, answer.clone(), now), Verdict::Accept, "the invited answers");
        assert_eq!(check(&acts, 3, game::SOCIAL, 2, answer, now), NO_SUCH, "a third player cannot");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, Msg::TradeRequest { nonce, item: 0xF, units: Units::default(), count: 1 }.encode(), now), Verdict::Accept);
        assert_eq!(check(&acts, 3, game::SOCIAL, 1, Msg::Quit { nonce }.encode(), now), NO_SUCH);
        // The host's own invitation (`pump` records it).
        open.invited(5, 0, 3);
        assert_eq!(check(&acts, 3, game::SOCIAL, 0, Msg::Answer { nonce: 5, yes: false }.encode(), now), Verdict::Accept);
        // Bounded per inviter: one player's many invitations forget its own oldest, never
        // another pair's session.
        for n in 0..200u16 {
            open.invited(100 + n, 4, 5);
        }
        assert_eq!(check(&acts, 3, game::SOCIAL, 0, Msg::Quit { nonce: 5 }.encode(), now), Verdict::Accept, "the host's invitation to player 3 is still open");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, answer_to(nonce), now), Verdict::Accept, "so is the pair's trade");
        assert_eq!(check(&acts, 5, game::SOCIAL, 4, Msg::Quit { nonce: 100 }.encode(), now), NO_SUCH, "the spammer's oldest are gone");
        assert_eq!(check(&acts, 5, game::SOCIAL, 4, Msg::Quit { nonce: 299 }.encode(), now), Verdict::Accept, "its newest stay");
        assert_eq!(open.lock().sessions.iter().filter(|e| e.1 == 4).count(), OPEN_PER_INVITER);
    }

    #[test]
    fn a_trade_buy_passes_the_host_once() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        let n = std::cell::Cell::new(0u64);
        let ok = |from: u8, to: u32, m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, from, game::SOCIAL, to, m.encode(), now + Duration::from_secs(n.get()))
        };
        let buy = |deal| Msg::TradeBuy { nonce, deal, item: 0x100, units: Units::default(), count: 2, each: 10 };
        let replay = Verdict::Drop(Reason::Rule("social: a trade deal that was heard before"));
        assert_eq!(ok(1, 2, buy(7)), Verdict::Accept);
        assert_eq!(ok(1, 2, buy(7)), replay, "the same buy again is not passed on");
        assert_eq!(ok(1, 2, buy(7)), replay, "nor a third time");
        assert_eq!(ok(1, 2, buy(8)), Verdict::Accept, "the next deal is its own");
        assert_eq!(ok(1, 2, buy(0)), replay, "no deal number: no buy");
        // Another buyer's deal 7 of another session is another deal.
        open.invited(2 << 12 | 1, 2, 1);
        assert_eq!(ok(2, 1, Msg::TradeBuy { nonce: 2 << 12 | 1, deal: 7, item: 0x100, units: Units::default(), count: 2, each: 10 }), Verdict::Accept);
    }

    #[test]
    fn a_guest_that_comes_back_buys_again_under_its_restarted_nonces_and_deals() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        let n = std::cell::Cell::new(0u64);
        let ok = |m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, 1, game::SOCIAL, 2, m.encode(), now + Duration::from_secs(n.get()))
        };
        let buy = |deal| Msg::TradeBuy { nonce, deal, item: 0x100, units: Units::default(), count: 2, each: 10 };
        let replay = Verdict::Drop(Reason::Rule("social: a trade deal that was heard before"));
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), Verdict::Accept);
        // The same session invited again (a repeated invitation): its deals stay.
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), replay, "a repeated invitation does not forget the deal");
        // The guest left co-op and came back: the host's leave handling forgets it (the
        // same call `Event::Left` and `Event::Joined` make), and its counters start again
        // at the same nonce and deal 1.
        crate::coop::forget_player(&open, 1);
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), Verdict::Accept, "the first buy of the new session passes");
        assert_eq!(ok(buy(1)), replay, "and still only once");
        // A guest whose game crashed and came back within the grace keeps its slot: the
        // host sees a Hello with a new token (`Event::Restarted`), which also forgets it.
        let hello = nvf_coop::net::Event::Restarted { id: 1 };
        let id = crate::coop::guest_started_over(&hello, true).expect("a restarted game starts the guest over");
        // A known token's Hello (the host was silent a while) does not: the session goes on.
        assert_eq!(crate::coop::guest_started_over(&nvf_coop::net::Event::RelReset { id: 1 }, true), None);
        crate::coop::forget_player(&open, id);
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), Verdict::Accept, "the restarted guest's first buy passes");
        assert_eq!(crate::coop::guest_started_over(&hello, false), None, "a guest's own game forgets nothing");
        assert_eq!(crate::coop::guest_started_over(&nvf_coop::net::Event::Restarted { id: 0 }, true), None, "the host's stream is not a guest");
    }

    #[test]
    fn the_hosts_deal_memory_forgets_the_oldest_first() {
        let open = Open::default();
        for deal in 1..=(DEALS_KEPT as u32 + 10) {
            assert!(open.deal_once(1 << 12 | 1, 1, deal));
        }
        assert_eq!(open.lock().deals.len(), DEALS_KEPT);
        assert!(open.deal_once(1 << 12 | 1, 1, 1), "the oldest was forgotten");
        assert!(!open.deal_once(1 << 12 | 1, 1, DEALS_KEPT as u32 + 10), "the newest is remembered");
    }

    #[test]
    fn a_trades_units_and_what_a_sale_hands_over_are_bounded() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        let n = std::cell::Cell::new(0u64);
        let ok = |m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, 1, game::SOCIAL, 2, m.encode(), now + Duration::from_secs(n.get()))
        };
        let refused = Verdict::Drop(Reason::Bounds);
        let worn = Units { at: Some(0.37), mods: 1 };
        // A damaged weapon with a mod it has: listed, asked for, priced, bought.
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x101, worn, 1), (0x101, Units { at: Some(1.0), mods: 0 }, 2)] }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x101, units: worn, count: 1 }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeBuy { nonce, deal: 1, item: 0x101, units: worn, count: 1, each: 40 }), Verdict::Accept);
        // A condition past full or below none, a mod slot that does not exist, a mod the
        // weapon does not have: refused, in a line, an ask, a price and a buy.
        for (i, bad) in [Units { at: Some(1.5), mods: 0 }, Units { at: Some(-0.2), mods: 0 }, Units { at: None, mods: 4 }].into_iter().enumerate() {
            assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x101, bad, 1)] }), refused, "{bad:?}");
            assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x101, units: bad, count: 1 }), refused, "{bad:?}");
            assert_eq!(ok(Msg::TradePrice { nonce, item: 0x101, units: bad, each: 5 }), refused, "{bad:?}");
            assert_eq!(ok(Msg::TradeBuy { nonce, deal: 2 + i as u32, item: 0x101, units: bad, count: 1, each: 5 }), refused, "{bad:?}");
        }
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x100, units: Units { at: None, mods: 1 }, count: 1 }), refused, "an item with no mod slot");
        // What a sale hands over: groups that add up to the count, each in bounds and
        // fitting the item.
        let sold = |count: u16, groups: Vec<(Data, u16)>| Msg::TradeSold { nonce, deal: 1, item: 0x101, units: worn, count, each: 40, groups };
        let data = Data { condition: Some(0.37), mods: 1, magazine: Some(6), owner: Some(0x14) };
        assert_eq!(ok(sold(3, vec![(data, 1), (Data { magazine: Some(0), ..data }, 2)])), Verdict::Accept);
        assert_eq!(ok(sold(3, vec![(data, 1), (data, 1)])), refused, "fewer than bought");
        assert_eq!(ok(sold(1, vec![(data, 1), (data, 1)])), refused, "more than bought");
        assert_eq!(ok(sold(1, vec![(Data { condition: Some(2.0), ..data }, 1)])), refused, "a condition past full");
        assert_eq!(ok(sold(1, vec![(Data { mods: 4, ..data }, 1)])), refused, "a mod the weapon does not have");
        assert_eq!(ok(sold(1, vec![(Data { magazine: Some(Data::MAGAZINE_MAX + 1), ..data }, 1)])), refused, "a magazine past any clip");
        assert_eq!(ok(sold(1, vec![(Data { owner: Some(0xBAD), ..data }, 1)])), refused, "an owner the host does not know");
        assert_eq!(ok(sold(1, vec![])), refused, "no units at all");
    }

    fn answer_to(nonce: u16) -> Vec<u8> {
        Msg::Answer { nonce, yes: true }.encode()
    }

    /// The items 0x100 to 0x1FF are a player's; the placed actors 0x10C1DB and 0x10C1DC.
    struct Forms;

    impl nvf_coop::guard::FormCheck for Forms {
        fn carriable(&self, _: u32) -> bool {
            false
        }
        fn wearable(&self, _: u32) -> bool {
            false
        }
        fn furniture(&self, _: u32) -> bool {
            false
        }
        fn item(&self, form: u32) -> bool {
            (0x100..0x200).contains(&form) || form == 0xF
        }
        /// Item 0x101 has its first two mod slots; no other has any.
        fn item_data(&self, form: u32, data: &ItemData) -> bool {
            data.mods & !(if form == 0x101 { 0b011 } else { 0 }) == 0 && data.owner.is_none_or(|o| o != 0xBAD)
        }
        fn caravan_card(&self, form: u32) -> bool {
            (0x300..0x400).contains(&form)
        }
        fn actor(&self, reference: u32) -> bool {
            matches!(reference, 0x0010_C1DB | 0x0010_C1DC)
        }
    }

    fn check_forms(acts: &Actions, from: u8, g: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: g, from: ANYONE, table, blob }.encode().unwrap();
        let last = nvf_coop::guard::LastState { place: Place::Exterior(0xDA726), feet: [0.0; 3], weapon: 0, weapon_before: None, at: now };
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: Some(last), forms: Some(&Forms) }, &Subject::Item(&item))
    }

    #[test]
    fn a_trades_items_prices_and_totals_are_bounded() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        // Each a second on from the last: this is the bounds' test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let ok = |m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, 1, game::SOCIAL, 2, m.encode(), now + Duration::from_secs(n.get()))
        };
        let refused = Verdict::Drop(Reason::Bounds);
        // Stock: items a player can hold, each at least one.
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x100, P, 3), (0xF, P, 40)] }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x100, P, 0)] }), refused, "none of it");
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x100, P, 1), (0x9999, P, 1)] }), refused, "not an item");
        // A request.
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x100, units: P, count: 1 }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x100, units: P, count: 0 }), Verdict::Accept, "a request withdrawn");
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x9999, units: P, count: 1 }), refused);
        // A price: 0 declines, over PRICE_MAX is refused.
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x100, units: P, each: 0 }), Verdict::Accept);
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x100, units: P, each: PRICE_MAX }), Verdict::Accept);
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x100, units: P, each: PRICE_MAX + 1 }), refused);
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x9999, units: P, each: 5 }), refused);
        // A buy, a sale and a refusal: count, price, total and item.
        // (each buy under a deal of its own: a deal passes once)
        let deals = std::cell::Cell::new(100u32);
        let deal = || {
            deals.set(deals.get() + 1);
            deals.get()
        };
        for make in [
            (|nonce, item, count, each, deal| Msg::TradeBuy { nonce, deal, item, units: P, count, each }) as fn(u16, u32, u16, u32, u32) -> Msg,
            |nonce, item, count, each, deal| Msg::TradeSold { nonce, deal, item, units: P, count, each, groups: vec![(Data::default(), count)] },
            |nonce, item, count, each, deal| Msg::TradeRefused { nonce, deal, item, units: P, count, each },
        ] {
            assert_eq!(ok(make(nonce, 0x100, 3, 40, deal())), Verdict::Accept);
            assert_eq!(ok(make(nonce, 0x100, 0, 40, deal())), refused, "no count");
            assert_eq!(ok(make(nonce, 0x100, 3, 0, deal())), refused, "no price");
            assert_eq!(ok(make(nonce, 0x100, 3, PRICE_MAX + 1, deal())), refused, "over the price cap");
            assert_eq!(ok(make(nonce, 0x100, u16::MAX, PRICE_MAX, deal())), refused, "a total past i32::MAX");
            assert_eq!(ok(make(nonce, 0x100, 21_475, PRICE_MAX, deal())), Verdict::Accept, "just under it");
            assert_eq!(ok(make(nonce, 0x100, 21_476, PRICE_MAX, deal())), refused, "just over it");
            assert_eq!(ok(make(nonce, 0x9999, 3, 40, deal())), refused, "not an item");
        }
    }

    #[test]
    fn a_talk_names_a_placed_actor() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        // Each a few seconds on from the last: this is the rule's test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let talk = |actor: u32| {
            n.set(n.get() + 1);
            check_forms(&acts, 2, game::TALK, 0, actor.to_le_bytes().to_vec(), now + Duration::from_secs(5 * n.get()))
        };
        assert_eq!(talk(0x0010_C1DB), Verdict::Accept, "a placed actor");
        // A companion or a scheduled NPC is far from its place in the plugins: its live place
        // is not the table's, so the guest is not refused for it.
        assert_eq!(talk(0x0010_C1DC), Verdict::Accept, "an actor far from where the guest stood");
        assert_eq!(talk(0), Verdict::Accept, "the talk is over");
        assert_eq!(talk(0xDEAD_BEEF), Verdict::Drop(Reason::Rule("talk: not a placed actor")), "a reference the host does not know");
        // Made at run time: not in the plugins, refused, and not counted as the guest's fault.
        assert_eq!(talk(0xFF00_0123), Verdict::Drop(Reason::Unknown), "a spawned actor");
    }

    #[test]
    fn a_companion_request_names_a_placed_actor_for_the_host() {
        use nvf_play::coop_companions::{Answer, Msg as C};
        let acts = host_rules(Open::default());
        let now = Instant::now();
        // Each a few seconds on from the last: this is the rule's test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let ask = |table: u32, m: C| {
            n.set(n.get() + 1);
            check_forms(
                &acts,
                1,
                game::COMPANION,
                table,
                m.encode(),
                now + Duration::from_secs(5 * n.get()),
            )
        };
        let (boone, hire) = (0x0010_C1DB, 0x0015_F30D);
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: boone,
                    info: hire
                }
            ),
            Verdict::Accept,
            "a placed companion's line"
        );
        assert_eq!(
            ask(
                0,
                C::Wheel {
                    actor: boone,
                    command: 2
                }
            ),
            Verdict::Accept,
            "a wheel command"
        );
        assert_eq!(
            ask(
                0,
                C::Stimpak {
                    actor: boone,
                    item: 0x150
                }
            ),
            Verdict::Accept,
            "a stimpak on a placed companion"
        );
        assert_eq!(
            ask(0, C::InvOpen { actor: boone }),
            Verdict::Accept,
            "open the companion's inventory"
        );
        assert_eq!(
            ask(
                0,
                C::InvMoves {
                    actor: boone,
                    moves: vec![(0x150, 2, true), (0x151, 1, false)]
                }
            ),
            Verdict::Accept,
            "a take and a give"
        );
        for moves in [
            vec![],
            vec![(0x150, 0, true)],
            vec![(0, 1, false)],
        ] {
            assert_eq!(
                ask(
                    0,
                    C::InvMoves {
                        actor: boone,
                        moves
                    }
                ),
                Verdict::Drop(Reason::Bounds),
                "no moves, none of an item, no item"
            );
        }
        // Too many moves never reaches the rule: the encoder cuts a list short, so the
        // oversized request is raw bytes, and it does not parse.
        let mut raw = vec![9];
        raw.extend(boone.to_le_bytes());
        raw.push((fnv_game::coop_companions::MOVES_MAX + 1) as u8);
        raw.extend(vec![0u8; (fnv_game::coop_companions::MOVES_MAX + 1) * 7]);
        assert_eq!(
            check_forms(&acts, 1, game::COMPANION, 0, raw, now + Duration::from_secs(900)),
            Verdict::Drop(Reason::Rule("companions: unreadable")),
            "too many moves"
        );
        assert_eq!(
            ask(
                0,
                C::Spent {
                    actor: boone,
                    item: 0x150,
                    ok: true
                }
            ),
            Verdict::Accept,
            "the guest's game says it spent the item"
        );
        for m in [
            C::Spend {
                actor: boone,
                item: 0x150,
            },
            C::InvList {
                actor: boone,
                open: true,
                items: vec![],
            },
            C::InvRefused {
                actor: boone,
                moves: vec![],
            },
        ] {
            assert_eq!(
                ask(0, m),
                Verdict::Drop(Reason::Rule("companions: only the host tells the party")),
                "the host's to tell"
            );
        }
        assert_eq!(
            ask(
                0,
                C::Stats {
                    stats: vec![(5, 7.0)],
                    perks: vec![]
                }
            ),
            Verdict::Accept,
            "what the guest is"
        );
        assert_eq!(
            ask(
                0,
                C::Stimpak {
                    actor: boone,
                    item: 0
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no item"
        );
        assert_eq!(
            ask(
                2,
                C::Line {
                    actor: boone,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Rule("companions: not for the host")),
            "for another player"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: boone,
                    info: 0
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no line"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: 0,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no companion"
        );
        assert_eq!(
            ask(
                0,
                C::Wheel {
                    actor: boone,
                    command: 8
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no such button"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: 0xDEAD_BEEF,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Rule("companions: not a placed actor")),
            "not an actor the host knows"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: 0xFF00_0123,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Unknown),
            "made at run time"
        );
        // The party, the offers and the answers are the host's to tell, never a guest's.
        for m in [
            C::Party {
                led: vec![(boone, 1, 0)],
                perks: vec![1],
            },
            C::Offers {
                actor: boone,
                infos: vec![hire],
            },
            C::Answer {
                actor: boone,
                info: hire,
                answer: Answer::Joined,
            },
        ] {
            assert_eq!(
                ask(0, m),
                Verdict::Drop(Reason::Rule("companions: only the host tells the party"))
            );
        }
        assert_eq!(
            check_forms(
                &acts,
                1,
                game::COMPANION,
                0,
                vec![1, 2, 3],
                now + Duration::from_secs(900)
            ),
            Verdict::Drop(Reason::Rule("companions: unreadable"))
        );
        // A flood is kept to the rate.
        let flood = |i: u64| {
            check_forms(
                &acts,
                3,
                game::COMPANION,
                0,
                C::Wheel {
                    actor: boone,
                    command: 1,
                }
                .encode(),
                now + Duration::from_millis(i),
            )
        };
        let verdicts: Vec<Verdict> = (0..8).map(flood).collect();
        assert!(
            verdicts[..6].iter().all(|v| *v == Verdict::Accept),
            "the burst"
        );
        assert_eq!(verdicts[7], Verdict::Drop(Reason::Rate), "past it");
    }

    #[test]
    fn an_unknown_reference_is_not_a_bad_message() {
        let mut g = nvf_coop::guard::Guard::default();
        g.note(nvf_coop::guard::Kind::State, Reason::Unknown, Some(1));
        assert_eq!(g.bad(1), 0);
        g.note(nvf_coop::guard::Kind::State, Reason::Bounds, Some(1));
        assert_eq!(g.bad(1), 1);
    }

    #[test]
    fn a_duels_countdown_winner_and_throw_are_bounded() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        let freeze = |delay_ms| Msg::DuelFreeze { nonce, delay_ms }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, freeze(DELAY_MS.0), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, freeze(DELAY_MS.1 + 1), now), Verdict::Drop(Reason::Bounds));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, freeze(0), now), Verdict::Drop(Reason::Bounds));
        let over = |winner| Msg::DuelOver { nonce, winner }.encode();
        for winner in [1, 2, 255] {
            assert_eq!(check(&acts, 1, game::SOCIAL, 2, over(winner), now), Verdict::Accept, "winner {winner}");
        }
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, over(3), now), Verdict::Drop(Reason::Bounds), "not in the duel");
        // A thrown body goes to everyone: any table but the sender, of a duel it is in.
        let thrown = |velocity| Msg::Thrown { nonce, velocity }.encode();
        assert_eq!(check(&acts, 2, game::SOCIAL, 0, thrown([-226, 226, 180]), now), Verdict::Accept);
        assert_eq!(check(&acts, 2, game::SOCIAL, 0, thrown([0, 0, 50_000]), now), Verdict::Drop(Reason::Bounds), "faster than a duel throws");
        assert_eq!(check(&acts, 3, game::SOCIAL, 0, thrown([0, 0, 10]), now), NO_SUCH, "not in the duel");
    }

    #[test]
    fn a_caravan_deck_is_checked_as_caravan_cards_not_as_inventory_items() {
        let open = Open::default();
        open.set_extra(true);
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 6;
        open.invited(nonce, 1, 2);
        let deck = |cards: Vec<u32>| Msg::CaravanDeck { nonce, page: 0, pages: 1, cards }.encode();
        // 0x300..0x400 are cards in the test's load order, and are not items.
        assert_eq!(check_forms(&acts, 1, game::SOCIAL, 2, deck(vec![0x300, 0x301, 0x3FF]), now), Verdict::Accept, "cards the load order has");
        assert_eq!(check_forms(&acts, 1, game::SOCIAL, 2, deck(vec![0x300, 0x100]), now + Duration::from_secs(5)), Verdict::Drop(Reason::Bounds), "an item is no card");
        assert_eq!(check_forms(&acts, 1, game::SOCIAL, 2, deck(vec![0x300, 0x9999]), now + Duration::from_secs(10)), Verdict::Drop(Reason::Bounds), "a form it does not have");
    }

    #[test]
    fn a_caravan_move_may_go_deep_and_only_the_inviter_announces_the_stake() {
        use nvf_play::coop_social::wire::CaravanMove;
        let open = Open::default();
        open.set_extra(true);
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 5;
        open.invited(nonce, 1, 2);
        let mv = |on| Msg::CaravanMove { nonce, mv: CaravanMove::Play { card: 3, side: 1, track: 2, on } }.encode();
        for on in [None, Some(0), Some(16), Some(17), Some(60)] {
            assert_eq!(check(&acts, 1, game::SOCIAL, 2, mv(on), now), Verdict::Accept, "a legal place {on:?}");
        }
        let off_board = Msg::CaravanMove { nonce, mv: CaravanMove::Play { card: 9, side: 1, track: 2, on: None } }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, off_board, now), Verdict::Drop(Reason::Bounds));
        let bet = |funds, offer, agreed| Msg::CaravanBet { nonce, funds, offer, agreed }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, bet(100, Some(40), true), now), Verdict::Accept, "the inviter agrees");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, bet(100, Some(40), true), now), Verdict::Drop(Reason::Bounds), "the other cannot announce");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, bet(100, Some(40), false), now), Verdict::Accept, "but may offer");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, bet(30, Some(40), false), now), Verdict::Drop(Reason::Bounds), "more than it holds");
    }

    #[test]
    fn a_caravan_invitation_is_dropped_while_the_extra_games_are_off() {
        use nvf_play::coop_social::wire::{CaravanMove, Kind};
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 7;
        let invite = |kind| Msg::Invite { kind, nonce }.encode();
        let off = Verdict::Drop(Reason::Rule("social: the extra co-op games are off"));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Caravan), now), off, "off by default");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Duel), now + Duration::from_secs(2)), Verdict::Accept, "duels are not gated: they are NVForever's own");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Trade), now + Duration::from_secs(4)), Verdict::Accept, "trades too");
        open.invited(nonce, 1, 2);
        let mv = Msg::CaravanMove { nonce, mv: CaravanMove::Play { card: 3, side: 1, track: 2, on: None } }.encode();
        let bet = Msg::CaravanBet { nonce, funds: 10, offer: None, agreed: false }.encode();
        // A game already begun carries on whatever the row says now.
        for blob in [mv.clone(), bet] {
            assert_eq!(check(&acts, 1, game::SOCIAL, 2, blob, now), Verdict::Accept);
        }
        open.set_extra(true);
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, mv, now), Verdict::Accept, "on: the host lets it through");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Caravan), now + Duration::from_secs(6)), Verdict::Accept);
    }

    #[test]
    fn a_guests_emote_is_one_of_the_catalog() {
        let state = |id, phase| {
            let mut state = PlayerState::at(Place::Exterior(0xDA726), [0.0; 3], 0.0);
            state.emote = EmoteState { id, phase, ..EmoteState::default() };
            nvf_coop::net::Msg::State { id: 1, seq: 1, state }
        };
        let ctx = Ctx { from_id: Some(1), kind: nvf_coop::guard::Kind::State, now: Instant::now(), last: None, forms: None };
        let n = nvf_play::emotes::CATALOG.len() as u8;
        for (id, phase, want) in [(0, 0, Verdict::Accept), (n, nvf_coop::net::emote::ONCE, Verdict::Accept), (n + 1, 0, Verdict::Drop(Reason::Bounds)), (1, 9, Verdict::Drop(Reason::Bounds))] {
            assert_eq!(EmoteBounds.check(&ctx, &Subject::Msg(&state(id, phase))), want, "emote {id}, phase {phase}");
        }
    }

    #[test]
    fn party_menu_messages_check_sender_table_bounds_and_host_only() {
        use fnv_game::coop_party::Refusal;
        use fnv_game::coop_party_menu::MenuReply;
        use nvf_play::coop_party::Msg;
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let activate = Msg::Activate { seq: 1, reference: 0x000A_CDA3 }.encode();
        let zero_ref = Msg::Activate { seq: 1, reference: 0 }.encode();
        let button = Msg::Button { seq: 2, index: 2 }.encode();
        let reply = Msg::MenuReply { seq: 1, reply: MenuReply::refused(Refusal::Busy) }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, activate.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 1, activate, now), Verdict::Drop(Reason::Rule("party: not for the host")));
        assert_eq!(check(&acts, 1, game::PARTY, 0, zero_ref, now), Verdict::Drop(Reason::Bounds));
        assert_eq!(check(&acts, 1, game::PARTY, 0, button, now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 0, reply, now), Verdict::Drop(Reason::HostOnly));
        // A guest cannot give itself karma, perks or reputation: the report is the host's to send (#8660).
        let traits = Msg::Traits { karma: 500.0, perks: vec![(1, 1)], reps: vec![(2, 0.0, 9.0)], source: None }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, traits, now), Verdict::Drop(Reason::HostOnly));
    }

    #[test]
    fn pings_and_talks_are_checked_and_kept_to_their_rates() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let ping = PingMsg { world: 0xDA726, interior: 0, pos: [1.0, 2.0, 3.0], target: 0, clear: false, actor: false }.encode();
        assert_eq!(check(&acts, 1, game::PING, 0, ping.clone(), now), Verdict::Drop(Reason::Rule("ping: not for everyone")));
        for _ in 0..3 {
            assert_eq!(check(&acts, 1, game::PING, game::EVERYONE, ping.clone(), now), Verdict::Accept);
        }
        assert_eq!(check(&acts, 1, game::PING, game::EVERYONE, ping.clone(), now), Verdict::Drop(Reason::Rate), "over the burst");
        assert_eq!(check(&acts, 1, game::PING, game::EVERYONE, ping, now + Duration::from_secs(2)), Verdict::Accept, "refilled");
        assert_eq!(check(&acts, 2, game::TALK, 0, 0x0010_C1DBu32.to_le_bytes().to_vec(), now), Verdict::Accept);
        assert_eq!(check(&acts, 2, game::TALK, 0, vec![1, 2, 3], now), Verdict::Drop(Reason::Rule("talk: not one reference")));
        assert_eq!(check(&acts, 2, game::TALK, 5, 0u32.to_le_bytes().to_vec(), now), Verdict::Drop(Reason::Rule("talk: not one reference")));
        assert_eq!(check(&acts, 2, 99, 0, Vec::new(), now), Verdict::Drop(Reason::Rule("action of no known game")));
    }

    #[test]
    fn chat_parts_are_checked_at_the_host_and_overheard_from_a_guest_is_refused() {
        use nvf_play::coop_chat::{split, Kind, Part, NO_ONE};
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let pub_blob = split("hello", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        assert_eq!(check(&acts, 1, game::CHAT, game::EVERYONE, pub_blob.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::CHAT, 2, pub_blob, now), Verdict::Drop(Reason::Rule("chat: a public message for one player")));
        let w_blob = split("psst", Kind::Whisper, 2, NO_ONE, 2).remove(0);
        assert_eq!(check(&acts, 1, game::CHAT, 2, w_blob.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::CHAT, 0, w_blob.clone(), now), Verdict::Drop(Reason::Rule("chat: a whisper for no other player")));
        let self_w = split("psst", Kind::Whisper, 1, NO_ONE, 3).remove(0);
        assert_eq!(check(&acts, 1, game::CHAT, 1, self_w, now), Verdict::Drop(Reason::Rule("chat: a whisper for no other player")));
        let overheard = Part { kind: Kind::Overheard, other: 2, sender: 1, id: 4, index: 0, count: 1, text: b"hi".to_vec() }.encode();
        assert_eq!(check(&acts, 1, game::CHAT, 0, overheard, now), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check(&acts, 1, game::CHAT, game::EVERYONE, vec![0, 1], now), Verdict::Drop(Reason::Rule("chat: unreadable")));
    }

    #[test]
    fn pump_gates_chat_by_peer_negotiation_and_drops_unsolicited_inbound() {
        use nvf_play::coop_chat::{split, Kind, NO_ONE};
        struct NullTransport;
        impl nvf_coop::seam::Transport for NullTransport {
            fn send_to(&self, bytes: &[u8], _: std::net::SocketAddr) -> std::io::Result<usize> { Ok(bytes.len()) }
            fn recv_from(&mut self, _: &mut [u8]) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> { Ok(None) }
            fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
                Ok("127.0.0.1:0".parse().unwrap())
            }
        }
        let secret = || Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        // Host with unnegotiated peer 1: host tables.chat is true, chat_peers has only [0],
        // unsolicited inbound CHAT from peer 1 is dropped and outbound CHAT to peer 1 is skipped.
        let host_session = nvf_coop::net::Session::host_on(Box::new(NullTransport), secret());
        let mut app = App::new();
        app.insert_resource(Coop::new("Host".into()));
        app.world_mut().resource_mut::<Coop>().link = Some(nvf_coop::net::Link::new(host_session).unwrap());
        let bad_blob = split("unsolicited", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        let item = Action { game: game::CHAT, from: ANYONE, table: game::EVERYONE, blob: bad_blob.clone() }.encode().unwrap();
        app.world_mut().resource_mut::<Coop>().actions_in.push((1, item));
        app.init_resource::<Tables>();
        app.world_mut().resource_mut::<Tables>().actions_out.push((1, game::CHAT, bad_blob));
        app.add_systems(Update, pump);
        app.update();
        let tables = app.world().resource::<Tables>();
        assert!(tables.chat);
        assert_eq!(tables.chat_peers, vec![0]);
        assert!(tables.actions_in.is_empty(), "unsolicited CHAT from unnegotiated peer 1 dropped");

        // Unnegotiated guest (no Welcome agreement yet): tables.chat is false, CHAT actions skipped.
        let guest_session = nvf_coop::net::Session::join_on(
            Box::new(NullTransport),
            secret(),
            &["127.0.0.1:7777".parse().unwrap()],
            0,
            "Guest",
            9,
        );
        let mut g_app = App::new();
        g_app.insert_resource(Coop::new("Guest".into()));
        g_app.world_mut().resource_mut::<Coop>().link = Some(nvf_coop::net::Link::new(guest_session).unwrap());
        g_app.init_resource::<Tables>();
        g_app.add_systems(Update, pump);
        g_app.update();
        assert!(!g_app.world().resource::<Tables>().chat);
        assert!(g_app.world().resource::<Tables>().chat_peers.is_empty());
    }
}
