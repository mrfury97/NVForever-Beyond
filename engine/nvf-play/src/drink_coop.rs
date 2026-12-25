//! The drinking contest's stake page, its invitation and co-op [design: NVForever's own game;
//! the original has none]. One contest at a bottle; the game of the player who started it (the
//! leader) runs the contest, every other drinker's screen follows it.
//!
//! - **Only with the Extra co-op games on** [design]: the page does not open, nobody is invited
//!   and every message of the game is ignored with them off here; on the host, the guard drops a
//!   guest's message ([`Registry::check`], nvforever `coop/drink.rs`).
//! - **The stake page** ([`StakePage`]): E on the bottle opens the bet card the casino games
//!   use. The stake starts at 0 [design: nobody has to bet; `crate::stake::Stake`]; W raises it
//!   by a tenth of the player's caps, S lowers it, Enter goes on, Esc backs off. Alone, the
//!   opponents are the two nearest people who may drink (`crate::drink_contest::Fit`); with
//!   others in the session, the leader invites them and they match the stake by joining.
//! - **The invitation** ([`Msg`], one blob per message on the action bus, `game::DRINK`):
//!   `Invite` (to everyone: the bottle and the stake, its nonce under the inviter's id) is
//!   answered by each other player's game with `Answer` (yes with its caps and Endurance, or
//!   no: far from the bottle, busy, or too poor for the stake). A player near the bottle sees
//!   a prompt (Enter joins, N declines; [`ANSWER_SECONDS`] and it declines itself). The leader
//!   starts when everyone has answered or [`JOIN_SECONDS`] have passed: `Start` (to everyone)
//!   names the drinkers in slot order with their Endurance and carries the seed and the stake.
//!   Nobody joined: `Cancel`, and the contest is the lone player's against the NPCs.
//! - **During**: every game runs the whole contest from the seed (`fnv_game::drink_contest`).
//!   The leader's is the deciding one: a follower sends its steering ([`STEER_HZ`] a second,
//!   `Steer`) and its getting up (`Leave`), the leader sends the places ([`SNAP_HZ`] a second,
//!   `Snap`) and the end (`Over`), and the screens follow (`crate::drink_contest::DrinkLink`).
//!   A drinker who leaves the session passes out; the leader leaving ends the contest in a
//!   draw on the others' screens.
//! - **The pot** ([`payout`]): the stake times the drinkers. Each game takes its own player's
//!   stake from its caps when the contest starts and pays its own player: the winner the pot, a
//!   draw the stake back.
//! - **The host's checks** ([`Registry`]): a guest's message is judged against the sessions the
//!   host saw begin: a nonce under the guest's own id, a bottle the game made, a stake in range,
//!   answers only to the inviter, a start only from the inviter naming only players who said
//!   yes, steering and getting up only from a drinker of a running contest, snaps and the end
//!   only from the inviter, and a rate per kind (`Actions`).
//!
//! Test aids: `NVF_PLAY_TEST_DRINK_STAKE=<seconds>:<stake>` (E on the first bar's bottle, the
//! stake raised to that much, Enter), `NVF_PLAY_TEST_EXTRA_GAMES=<seconds>:on|off[,...]` (the
//! host's row, as the Lobby page sets it; `drink_world`). Log lines start `drink coop:`.

use crate::casino_hud::{self, row, CardText, CasinoFaces};
use crate::coop_tables::{game, Tables, R, W};
use crate::drink_contest::{near_with_fit, nearest_drinkers, npc_drinker, player_drinker, DrinkEnded, DrinkLink, DrinkScreen, DrinkStart, SlotSnap};
use crate::extra_games::{self, ExtraGames};
use crate::pad::ActionButtons;
use crate::pause::AidTime;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::stake::Stake;
use crate::{PlaySet, PlayState};
use bevy::prelude::*;
use fnv_game::caravan::CAPS;
use fnv_game::drink_contest::{Drinker, Who, Why};
use fnv_game::drink_table as dt;
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};
use std::collections::HashMap;

/// How near the bottle a player must stand to be invited in, game units [design: the bar's
/// own room].
pub const NEAR: f32 = 700.0;
/// The most a stake can be, caps [design: above any purse].
pub const STAKE_MAX: u32 = 1_000_000;
/// How long the leader waits for the answers, seconds [design].
pub const JOIN_SECONDS: f32 = 15.0;
/// How long an invited player has to answer before its game declines for it [design].
pub const ANSWER_SECONDS: f32 = 14.0;
/// How often a follower's steering goes out, and the leader's places (a second) [design].
pub const STEER_HZ: f32 = 12.0;
pub const SNAP_HZ: f32 = 8.0;
/// The longest a contest's tick can be, for a bound on a steer's tick: 20 minutes [design].
pub const MAX_TICK: u32 = 24_000;
/// The most NPCs that drink with a lone player [design].
pub const NPC_DRINKERS: usize = 2;

// ---- the wire -----------------------------------------------------------------------

/// A drinker's circle as the leader has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotWire {
    pub pos: [f32; 2],
    pub drift: [f32; 2],
    /// The target's radius.
    pub radius: f32,
    pub step: u8,
    /// The tick it passed out on and why (0 outside too long, 1 off centre at a drink, 2 got
    /// up).
    pub out: Option<(u32, u8)>,
}

/// What the players' games say to each other about a contest (see the module notes). Every
/// message names its session by `nonce`, its top four bits the inviter's id.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Invite { nonce: u16, bottle: u32, stake: u32 },
    Answer { nonce: u16, yes: bool, caps: u32, endurance: u8 },
    /// The drinkers (id, Endurance) in slot order, the inviter first.
    Start { nonce: u16, bottle: u32, seed: u64, stake: u32, drinkers: Vec<(u8, u8)> },
    Steer { nonce: u16, tick: u32, steer: [i8; 2] },
    Snap { nonce: u16, tick: u32, slots: Vec<SlotWire> },
    Leave { nonce: u16 },
    /// The end: the winner's id, none a draw.
    Over { nonce: u16, winner: Option<u8> },
    Cancel { nonce: u16 },
}

fn q(v: f32) -> u16 {
    ((v.clamp(-3.0, 3.0) * 10000.0).round() as i16) as u16
}

fn uq(v: u16) -> f32 {
    f32::from(v as i16) / 10000.0
}

/// A steering axis as a signed byte (-127..=127).
pub fn q8(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

pub fn uq8(v: i8) -> f32 {
    f32::from(v) / 127.0
}

impl Msg {
    pub fn nonce(&self) -> u16 {
        match self {
            Msg::Invite { nonce, .. } | Msg::Answer { nonce, .. } | Msg::Start { nonce, .. } | Msg::Steer { nonce, .. } | Msg::Snap { nonce, .. } | Msg::Leave { nonce } | Msg::Over { nonce, .. } | Msg::Cancel { nonce } => *nonce,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Msg::Invite { nonce, bottle, stake } => {
                w.u8(0).u16(*nonce).u32(*bottle).u32(*stake);
            }
            Msg::Answer { nonce, yes, caps, endurance } => {
                w.u8(1).u16(*nonce).u8(u8::from(*yes)).u32(*caps).u8(*endurance);
            }
            Msg::Start { nonce, bottle, seed, stake, drinkers } => {
                w.u8(2).u16(*nonce).u32(*bottle).u32(*seed as u32).u32((*seed >> 32) as u32).u32(*stake).u8(drinkers.len().min(dt::MARKS) as u8);
                for &(id, endurance) in drinkers.iter().take(dt::MARKS) {
                    w.u8(id).u8(endurance);
                }
            }
            Msg::Steer { nonce, tick, steer } => {
                w.u8(3).u16(*nonce).u32(*tick).u8(steer[0] as u8).u8(steer[1] as u8);
            }
            Msg::Snap { nonce, tick, slots } => {
                w.u8(4).u16(*nonce).u32(*tick).u8(slots.len().min(dt::MARKS) as u8);
                for s in slots.iter().take(dt::MARKS) {
                    w.u16(q(s.pos[0])).u16(q(s.pos[1])).u16(q(s.drift[0])).u16(q(s.drift[1])).u16(q(s.radius)).u8(s.step);
                    match s.out {
                        Some((t, why)) => w.u8(1).u32(t).u8(why),
                        None => w.u8(0).u32(0).u8(0),
                    };
                }
            }
            Msg::Leave { nonce } => {
                w.u8(5).u16(*nonce);
            }
            Msg::Over { nonce, winner } => {
                w.u8(6).u16(*nonce).u8(winner.unwrap_or(255));
            }
            Msg::Cancel { nonce } => {
                w.u8(7).u16(*nonce);
            }
        }
        w.0
    }

    /// The message a blob says; none when it is short, long, of no known kind or says
    /// something no game sends (a count past the marks, an Endurance out of range, a reason
    /// that is none of the three).
    pub fn decode(blob: &[u8]) -> Option<Msg> {
        let mut r = R(blob);
        let (kind, nonce) = (r.u8()?, r.u16()?);
        let m = match kind {
            0 => Msg::Invite { nonce, bottle: r.u32()?, stake: r.u32()? },
            1 => Msg::Answer { nonce, yes: r.u8()? != 0, caps: r.u32()?, endurance: r.u8()? },
            2 => {
                let bottle = r.u32()?;
                let (lo, hi) = (r.u32()?, r.u32()?);
                let stake = r.u32()?;
                let n = usize::from(r.u8()?);
                if n == 0 || n > dt::MARKS {
                    return None;
                }
                let mut drinkers = Vec::with_capacity(n);
                for _ in 0..n {
                    drinkers.push((r.u8()?, r.u8()?));
                }
                Msg::Start { nonce, bottle, seed: u64::from(lo) | u64::from(hi) << 32, stake, drinkers }
            }
            3 => Msg::Steer { nonce, tick: r.u32()?, steer: [r.u8()? as i8, r.u8()? as i8] },
            4 => {
                let tick = r.u32()?;
                let n = usize::from(r.u8()?);
                if n > dt::MARKS {
                    return None;
                }
                let mut slots = Vec::with_capacity(n);
                for _ in 0..n {
                    let (px, py, dx, dy, rad) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.u16()?);
                    let step = r.u8()?;
                    let (has, t, why) = (r.u8()?, r.u32()?, r.u8()?);
                    if has > 1 || why > 2 {
                        return None;
                    }
                    let radius = uq(rad);
                    if radius < 0.0 {
                        return None;
                    }
                    slots.push(SlotWire { pos: [uq(px), uq(py)], drift: [uq(dx), uq(dy)], radius, step, out: (has == 1).then_some((t, why)) });
                }
                Msg::Snap { nonce, tick, slots }
            }
            5 => Msg::Leave { nonce },
            6 => {
                let w = r.u8()?;
                Msg::Over { nonce, winner: (w != 255).then_some(w) }
            }
            7 => Msg::Cancel { nonce },
            _ => return None,
        };
        r.done().then_some(m)
    }
}

/// The contest's reason for a pass-out as a byte, and back.
pub fn why_code(w: Why) -> u8 {
    match w {
        Why::Outside => 0,
        Why::OffCentre => 1,
        Why::Left => 2,
    }
}

pub fn why_of(c: u8) -> Why {
    match c {
        1 => Why::OffCentre,
        2 => Why::Left,
        _ => Why::Outside,
    }
}

fn snap_of(s: &SlotWire) -> SlotSnap {
    SlotSnap { pos: s.pos, drift: s.drift, radius: s.radius, out: s.out.map(|(t, _)| t), why: why_of(s.out.map_or(0, |(_, w)| w)), step: u32::from(s.step) }
}

/// A session's nonce: the inviter's id in the top four bits [design: so no guest can speak
/// under another's].
pub fn nonce_for(id: u8, counter: u16) -> u16 {
    u16::from(id & 0xF) << 12 | (counter & 0xFFF)
}

// ---- the host's checks --------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Inviting,
    Running,
}

#[derive(Debug, Clone)]
struct Session {
    nonce: u16,
    leader: u8,
    bottle: u32,
    stake: u32,
    phase: Phase,
    yes: Vec<u8>,
    drinkers: Vec<u8>,
    last_tick: HashMap<u8, u32>,
    born: f64,
}

/// The host's co-op id.
pub const HOST_ID: u8 = 0;
/// How long a player who said yes waits for the Start or Cancel, seconds [design].
pub const YES_WAIT_SECONDS: f32 = 30.0;

/// A contest led by a guest decides the caps against the host only at stake 0 [design: only the
/// host leads a contest for caps; the host's game declines such an invitation].
fn guest_decides_for_caps(s: &Session, from: u8) -> bool {
    from != HOST_ID && s.stake > 0 && s.drinkers.contains(&HOST_ID)
}

/// Whether an invitation this player answered (or not) is dead: its inviter left the session, or
/// a yes has waited past [`YES_WAIT_SECONDS`] for its Start or Cancel.
fn invite_stale(answered: Option<bool>, since: f32, now: f32, leader_present: bool) -> bool {
    !leader_present || (answered == Some(true) && now - since >= YES_WAIT_SECONDS)
}

/// The least time between one player's invitations, seconds [design].
pub const INVITE_GAP: f64 = 1.0;
/// The most sessions the host keeps, and how long one lives, seconds [design: a contest is
/// minutes; the players are few].
pub const MAX_SESSIONS: usize = 8;
pub const SESSION_LIFE: f64 = 1800.0;

/// The contests the host saw begin, for its judgement of a guest's messages (module notes).
/// Pure: the time is the caller's, in seconds.
#[derive(Debug, Default)]
pub struct Registry {
    sessions: Vec<Session>,
    invited_at: HashMap<u8, f64>,
}

impl Registry {
    fn session(&self, nonce: u16) -> Option<&Session> {
        self.sessions.iter().find(|s| s.nonce == nonce)
    }

    fn expire(&mut self, now: f64) {
        self.sessions.retain(|s| now - s.born < SESSION_LIFE);
    }

    /// Guest `from`'s message (`table`, `blob`) at `now`: `Ok` when the host lets it through
    /// (and notes it), else why not. `extra`: the host's Extra co-op games row.
    pub fn check(&mut self, from: u8, table: u32, blob: &[u8], now: f64, extra: bool) -> Result<(), &'static str> {
        if !extra {
            return Err("drink: the extra co-op games are off");
        }
        let Some(m) = Msg::decode(blob) else { return Err("drink: unreadable") };
        self.expire(now);
        let everyone = table == game::EVERYONE;
        let endurance_ok = |e: u8| (1..=10).contains(&e);
        match &m {
            Msg::Invite { nonce, bottle, stake } => {
                if !everyone {
                    return Err("drink: an invitation is for everyone");
                }
                if *nonce >> 12 != u16::from(from & 0xF) {
                    return Err("drink: an invitation under another's nonce");
                }
                if *stake > STAKE_MAX {
                    return Err("drink: a stake past the limit");
                }
                if dt::bar_of_bottle(FormId(*bottle)).is_none() {
                    return Err("drink: no such bottle");
                }
                if self.invited_at.get(&from).is_some_and(|&t| now - t < INVITE_GAP) {
                    return Err("drink: too many invitations");
                }
            }
            Msg::Answer { nonce, yes, caps, endurance } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if s.phase != Phase::Inviting || from == s.leader {
                    return Err("drink: not an answer to its inviter's invitation");
                }
                if table != u32::from(s.leader) {
                    return Err("drink: an answer for no inviter");
                }
                if !endurance_ok(*endurance) {
                    return Err("drink: Endurance out of range");
                }
                if *yes && *caps < s.stake {
                    return Err("drink: a yes that cannot cover the stake");
                }
            }
            Msg::Start { nonce, bottle, stake, drinkers, .. } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if s.phase != Phase::Inviting || from != s.leader || !everyone {
                    return Err("drink: a start only from its inviter, once");
                }
                if *bottle != s.bottle || *stake != s.stake {
                    return Err("drink: a start that is not the invitation");
                }
                let ids: Vec<u8> = drinkers.iter().map(|d| d.0).collect();
                let unique = ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id));
                let said_yes = ids.iter().all(|id| *id == s.leader || s.yes.contains(id));
                if ids.len() < 2 || !unique || ids.first() != Some(&s.leader) || !said_yes || !drinkers.iter().all(|d| endurance_ok(d.1)) {
                    return Err("drink: a start naming drinkers who did not say yes");
                }
            }
            Msg::Steer { nonce, tick, steer } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if s.phase != Phase::Running || from == s.leader || !s.drinkers.contains(&from) {
                    return Err("drink: steering from no drinker of a running contest");
                }
                if table != u32::from(s.leader) {
                    return Err("drink: steering for no inviter");
                }
                if *tick > MAX_TICK || s.last_tick.get(&from).is_some_and(|&t| *tick < t) || steer.contains(&i8::MIN) {
                    return Err("drink: steering out of bounds");
                }
            }
            Msg::Snap { nonce, slots, .. } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if guest_decides_for_caps(s, from) {
                    return Err("drink: a guest does not decide a contest for caps against the host");
                }
                if s.phase != Phase::Running || from != s.leader || !everyone || slots.len() != s.drinkers.len() {
                    return Err("drink: a snap only from the inviter of a running contest");
                }
            }
            Msg::Leave { nonce } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if s.phase != Phase::Running || !s.drinkers.contains(&from) || table != u32::from(s.leader) {
                    return Err("drink: leaving by no drinker of a running contest");
                }
            }
            Msg::Over { nonce, winner } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if guest_decides_for_caps(s, from) {
                    return Err("drink: a guest does not decide a contest for caps against the host");
                }
                if s.phase != Phase::Running || from != s.leader || !everyone || winner.is_some_and(|w| !s.drinkers.contains(&w)) {
                    return Err("drink: an end only from the inviter, naming a drinker");
                }
            }
            Msg::Cancel { nonce } => {
                let s = self.session(*nonce).ok_or("drink: no such contest")?;
                if s.phase != Phase::Inviting || from != s.leader || !everyone {
                    return Err("drink: a cancel only from the inviter of an open invitation");
                }
            }
        }
        self.apply(from, &m, now);
        Ok(())
    }

    /// The host's own message (not judged): noted as it goes out.
    pub fn note_own(&mut self, from: u8, blob: &[u8], now: f64) {
        if let Some(m) = Msg::decode(blob) {
            self.expire(now);
            self.apply(from, &m, now);
        }
    }

    fn apply(&mut self, from: u8, m: &Msg, now: f64) {
        match m {
            Msg::Invite { nonce, bottle, stake } => {
                self.sessions.retain(|s| s.leader != from);
                self.invited_at.insert(from, now);
                self.sessions.push(Session { nonce: *nonce, leader: from, bottle: *bottle, stake: *stake, phase: Phase::Inviting, yes: Vec::new(), drinkers: Vec::new(), last_tick: HashMap::new(), born: now });
                while self.sessions.len() > MAX_SESSIONS {
                    self.sessions.remove(0);
                }
            }
            Msg::Answer { nonce, yes: true, .. } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.nonce == *nonce) {
                    if !s.yes.contains(&from) {
                        s.yes.push(from);
                    }
                }
            }
            Msg::Start { nonce, drinkers, .. } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.nonce == *nonce) {
                    s.phase = Phase::Running;
                    s.drinkers = drinkers.iter().map(|d| d.0).collect();
                }
            }
            Msg::Steer { nonce, tick, .. } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.nonce == *nonce) {
                    s.last_tick.insert(from, *tick);
                }
            }
            Msg::Over { nonce, .. } | Msg::Cancel { nonce } => self.sessions.retain(|s| s.nonce != *nonce),
            Msg::Answer { .. } | Msg::Snap { .. } | Msg::Leave { .. } => {}
        }
    }

    /// How many sessions the host keeps.
    pub fn open(&self) -> usize {
        self.sessions.len()
    }
}

// ---- the pot ------------------------------------------------------------------------

/// What this player's game pays at the end: the winner the pot, a draw (nobody won) the stake
/// back, a loser nothing.
pub fn payout(won: bool, draw: bool, stake: u32, pot: u32) -> u32 {
    if won {
        pot
    } else if draw {
        stake
    } else {
        0
    }
}

/// The caps the player carries.
fn caps_of(sim: &mut SimState) -> u32 {
    sim.world.item_count(FormId::PLAYER_REF, CAPS).unwrap_or(0).max(0) as u32
}

fn take_caps(sim: &mut SimState, n: u32) -> u32 {
    let n = n.min(caps_of(sim));
    if n > 0 {
        let _ = sim.world.remove_item(FormId::PLAYER_REF, CAPS, i32::try_from(n).unwrap_or(i32::MAX));
    }
    n
}

fn give_caps(sim: &mut SimState, n: u32) {
    if n > 0 {
        let _ = sim.world.add_item(FormId::PLAYER_REF, CAPS, i32::try_from(n).unwrap_or(i32::MAX));
    }
}

// ---- the local state ----------------------------------------------------------------

/// E on a bottle with the extra games on (`crate::drink_world`).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrinkActivate {
    pub bottle: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Accept,
    Back,
}

/// The stake page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub bottle: u32,
    pub stake: Stake,
    /// The others in the session will be invited.
    pub coop: bool,
    /// The NPCs that would drink with a lone player: reference and name.
    pub npcs: Vec<(u32, String)>,
    pub wish: Option<Wish>,
}

impl Page {
    /// Nobody to drink with: alone, and no one near who may.
    pub fn blocked(&self) -> bool {
        !self.coop && self.npcs.is_empty()
    }

    pub fn drinkers(&self) -> usize {
        1 + self.npcs.len()
    }
}

#[derive(Resource, Default)]
pub struct StakePage(pub Option<Page>);

#[derive(Debug)]
struct Lobby {
    nonce: u16,
    bottle: u32,
    stake: u32,
    /// Who was invited (every other player in the session).
    expect: Vec<u8>,
    /// Those who said yes: id and Endurance.
    yes: Vec<(u8, u8)>,
    no: Vec<u8>,
    opened: f32,
}

#[derive(Debug)]
struct Invited {
    nonce: u16,
    leader: u8,
    stake: u32,
    since: f32,
    answered: Option<bool>,
}

/// The contest this game is in.
#[derive(Debug)]
struct Active {
    nonce: u16,
    bottle: u32,
    leader: u8,
    /// The players in slot order (empty: a lone player's contest).
    ids: Vec<u8>,
    taken: u32,
    authority: bool,
    steers: Vec<Option<[f32; 2]>>,
    dropped: Vec<usize>,
    sent_leave: bool,
    over_sent: bool,
    called_off: bool,
    last_steer: f32,
    last_sent: [i8; 2],
    last_snap: f32,
    seen_screen: bool,
    gone: u32,
}

impl Active {
    fn new(nonce: u16, bottle: u32, leader: u8, ids: Vec<u8>, taken: u32, authority: bool) -> Active {
        let n = ids.len();
        Active { nonce, bottle, leader, ids, taken, authority, steers: vec![None; n], dropped: Vec::new(), sent_leave: false, over_sent: false, called_off: false, last_steer: 0.0, last_sent: [0; 2], last_snap: 0.0, seen_screen: false, gone: 0 }
    }
}

#[derive(Resource, Default)]
pub struct DrinkCoop {
    counter: u16,
    lobby: Option<Lobby>,
    invited: Option<Invited>,
    active: Option<Active>,
    /// The page put the game in a menu.
    in_menu: bool,
}

impl DrinkCoop {
    pub fn busy(&self) -> bool {
        self.lobby.is_some() || self.active.is_some()
    }
}

pub struct DrinkCoopPlugin;

impl Plugin for DrinkCoopPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StakePage>().init_resource::<DrinkCoop>().add_message::<DrinkActivate>().add_systems(
            Update,
            // Before the scripts, as the contest's `open` it starts (#7899).
            (reset_when_off, open_page, page_keys, page_apply, hear, lobby_tick, invite_keys, during, settle, test_aid).chain().after(PlaySet::Activation).before(PlaySet::Scripts),
        );
        app.add_systems(Update, (draw_page, draw_banner).after(PlaySet::Ui));
    }
}

fn now_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1
}

/// Whether this player stands near the bottle `bottle`: in its cell, within [`NEAR`] across and
/// 300 up or down [design].
fn near_bottle(sim: &mut SimState, bottle: u32) -> bool {
    let (Some(me), Some(b)) = (sim.world.peek(FormId::PLAYER_REF).map(|s| (s.cell, s.pos)), sim.world.peek(FormId(bottle)).map(|s| (s.cell, s.pos))) else { return false };
    me.0 == b.0 && (me.1[0] - b.1[0]).hypot(me.1[1] - b.1[1]) <= NEAR && (me.1[2] - b.1[2]).abs() <= 300.0
}

fn endurance_of(script: &mut Option<ResMut<ScriptState>>, sim: &mut SimState) -> u8 {
    script.as_mut().and_then(|s| s.rt.as_mut()).map_or(5, |rt| {
        with_world(rt, sim, |rt| fnv_game::functions::actor_value(&mut rt.game, FormId::PLAYER_REF, fnv_game::actor_values::ENDURANCE).unwrap_or(5.0)).round().clamp(1.0, 10.0) as u8
    })
}

/// The other players of the session, by id.
fn others(t: &Tables) -> Vec<u8> {
    let me = t.me;
    let mut ids: Vec<u8> = t.names.keys().copied().filter(|id| Some(*id) != me).collect();
    ids.sort_unstable();
    ids
}

/// With the Extra co-op games off here, everything of the game is put away (and the page
/// closed): a stake held for a contest still to start is not held.
#[allow(clippy::too_many_arguments)]
fn reset_when_off(
    extra: Option<Res<ExtraGames>>,
    mut page: ResMut<StakePage>,
    mut coop: ResMut<DrinkCoop>,
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    mut link: ResMut<DrinkLink>,
    mut screen: ResMut<DrinkScreen>,
    (mut sim, mut script): (ResMut<SimState>, Option<ResMut<ScriptState>>),
) {
    if extra_games::enabled(extra.as_deref()) {
        return;
    }
    if page.0.take().is_some() && coop.in_menu {
        coop.in_menu = false;
        if *state.get() == PlayState::Menu {
            next.set(PlayState::Playing);
        }
    }
    coop.lobby = None;
    coop.invited = None;
    // A contest on is ended here: the screen closed, the lock let go, this player's own stake back.
    if let Some(a) = coop.active.take() {
        give_caps(&mut sim, a.taken);
        info!("drink coop: the extra co-op games went off: the contest ends here, {} caps given back", a.taken);
        screen.0 = None;
        if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.other.alt_locks.remove(crate::drink_contest::LOCK_KEY);
        }
        *link = DrinkLink::default();
    }
}

#[allow(clippy::too_many_arguments)]
fn open_page(
    mut activated: MessageReader<DrinkActivate>,
    extra: Option<Res<ExtraGames>>,
    mut page: ResMut<StakePage>,
    mut coop: ResMut<DrinkCoop>,
    screen: Res<DrinkScreen>,
    world: Option<Res<crate::drink_world::DrinkWorld>>,
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    tables: Option<Res<Tables>>,
    (mut script, mut sim): (Option<ResMut<ScriptState>>, ResMut<SimState>),
) {
    for a in activated.read() {
        if !extra_games::enabled(extra.as_deref()) {
            info!("drink coop: the bottle {:08X} is used with the extra co-op games off: nothing opens", a.bottle);
            continue;
        }
        if page.0.is_some() || screen.0.is_some() || coop.busy() || coop.invited.is_some() || world.as_deref().is_some_and(|w| w.at.is_some()) || *state.get() != PlayState::Playing {
            continue;
        }
        let funds = caps_of(&mut sim);
        let session = tables.as_deref().filter(|t| t.on).map(others).unwrap_or_default();
        let coop_on = !session.is_empty();
        let mut npcs = Vec::new();
        if !coop_on {
            if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
                let me = sim.world.peek(FormId::PLAYER_REF).map_or([0.0; 3], |s| s.pos);
                let near = with_world(rt, &mut sim, |rt| near_with_fit(&rt.game));
                for r in nearest_drinkers(near, me, NPC_DRINKERS) {
                    let d = npc_drinker(rt, &mut sim, r);
                    npcs.push((r.0, d.name));
                }
            }
        }
        info!("drink coop: the stake page opens at the bottle {:08X}: {} caps, {}", a.bottle, funds, if coop_on { format!("{} other player(s) in the session", session.len()) } else { format!("{} NPC(s) to drink with", npcs.len()) });
        page.0 = Some(Page { bottle: a.bottle, stake: Stake::new(true, funds, session.iter().copied()), coop: coop_on, npcs, wish: None });
        coop.in_menu = true;
        next.set(PlayState::Menu);
    }
}

fn page_keys(keys: ActionButtons<KeyCode>, mut page: ResMut<StakePage>) {
    let Some(p) = page.0.as_mut() else { return };
    let keys = keys.snapshot();
    if keys.any_just_pressed([KeyCode::Escape, KeyCode::Tab]) {
        p.wish = Some(Wish::Back);
        return;
    }
    if keys.any_just_pressed([KeyCode::KeyW, KeyCode::ArrowUp]) {
        p.stake.raise();
        p.stake.mine = p.stake.mine.min(STAKE_MAX);
    }
    if keys.any_just_pressed([KeyCode::KeyS, KeyCode::ArrowDown]) {
        p.stake.mine = p.stake.mine.saturating_sub(p.stake.step());
    }
    if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
        p.wish = Some(Wish::Accept);
    }
}

#[allow(clippy::too_many_arguments)]
fn page_apply(
    mut page: ResMut<StakePage>,
    mut coop: ResMut<DrinkCoop>,
    mut link: ResMut<DrinkLink>,
    tables: Option<ResMut<Tables>>,
    time: AidTime,
    (state, mut next): (Res<State<PlayState>>, ResMut<NextState<PlayState>>),
    (mut script, mut sim): (Option<ResMut<ScriptState>>, ResMut<SimState>),
    mut starts: MessageWriter<DrinkStart>,
) {
    let Some(p) = page.0.as_mut() else { return };
    let Some(wish) = p.wish.take() else { return };
    if wish == Wish::Accept && p.blocked() {
        return;
    }
    let Some(p) = page.0.take() else { return };
    coop.in_menu = false;
    if *state.get() == PlayState::Menu {
        next.set(PlayState::Playing);
    }
    if wish == Wish::Back {
        info!("drink coop: the stake page is closed");
        return;
    }
    let stake = p.stake.mine.min(p.stake.max()).min(STAKE_MAX);
    if p.coop {
        let (Some(mut tables), now) = (tables, time.elapsed_secs()) else { return };
        let Some(me) = tables.me else { return };
        coop.counter = coop.counter.wrapping_add(1);
        let nonce = nonce_for(me, coop.counter);
        let expect = others(&tables);
        tables.send(game::EVERYONE, game::DRINK, Msg::Invite { nonce, bottle: p.bottle, stake }.encode());
        info!("drink coop: invitation {nonce:04X} sent to {} player(s): stake {stake} caps", expect.len());
        coop.lobby = Some(Lobby { nonce, bottle: p.bottle, stake, expect, yes: Vec::new(), no: Vec::new(), opened: now });
        return;
    }
    // Alone: the player and the nearest people who may drink [design].
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    let mut drinkers = vec![player_drinker(rt, &mut sim, 0, tr("You"))];
    for (r, _) in &p.npcs {
        drinkers.push(npc_drinker(rt, &mut sim, FormId(*r)));
    }
    let taken = take_caps(&mut sim, stake);
    let seed = now_seed();
    info!("drink coop: a lone contest at {:08X} against {} NPC(s), stake {taken} caps, seed {seed}", p.bottle, drinkers.len() - 1);
    coop.active = Some(Active::new(0, p.bottle, 0, Vec::new(), taken, true));
    *link = DrinkLink::default();
    starts.write(DrinkStart { bottle: p.bottle, drinkers, seed, stake });
}

/// Starts the co-op contest `m` (a `Start`) in this game, when this player is one of its
/// drinkers: the stake taken, the link set, the screen asked to open.
#[allow(clippy::too_many_arguments)]
fn begin(coop: &mut DrinkCoop, link: &mut DrinkLink, starts: &mut MessageWriter<DrinkStart>, sim: &mut SimState, tables: &Tables, me: u8, leader: u8, m: &Msg) -> bool {
    let Msg::Start { nonce, bottle, seed, stake, drinkers } = m else { return false };
    let ids: Vec<u8> = drinkers.iter().map(|d| d.0).collect();
    let Some(slot) = ids.iter().position(|&i| i == me) else { return false };
    let list: Vec<Drinker> = drinkers.iter().map(|&(id, endurance)| Drinker { who: Who::Player(id), name: tables.name(id), endurance }).collect();
    let taken = take_caps(sim, *stake);
    info!("drink coop: contest {nonce:04X} starts at {bottle:08X}: {} drinker(s), this player's slot {slot}, stake {taken} caps, {}", ids.len(), if leader == me { "deciding" } else { "following" });
    let n = ids.len();
    coop.active = Some(Active::new(*nonce, *bottle, leader, ids, taken, leader == me));
    *link = DrinkLink { on: true, authority: leader == me, local: Some(slot), steer: vec![None; n], ..default() };
    starts.write(DrinkStart { bottle: *bottle, drinkers: list, seed: *seed, stake: *stake });
    true
}

#[allow(clippy::too_many_arguments)]
fn hear(
    extra: Option<Res<ExtraGames>>,
    tables: Option<ResMut<Tables>>,
    mut coop: ResMut<DrinkCoop>,
    mut link: ResMut<DrinkLink>,
    time: AidTime,
    screen: Res<DrinkScreen>,
    world: Option<Res<crate::drink_world::DrinkWorld>>,
    (mut sim, mut script): (ResMut<SimState>, Option<ResMut<ScriptState>>),
    mut starts: MessageWriter<DrinkStart>,
) {
    let Some(mut tables) = tables else { return };
    let heard = tables.take_actions(game::DRINK);
    if !extra_games::enabled(extra.as_deref()) {
        return;
    }
    let Some(me) = tables.me.filter(|_| tables.on) else { return };
    let at_table = world.as_deref().is_some_and(|w| w.at.is_some());
    let now = time.elapsed_secs();
    if let Some(i) = coop.invited.as_ref() {
        if invite_stale(i.answered, i.since, now, tables.names.contains_key(&i.leader)) {
            info!("drink coop: the invitation {:04X} is dead (its inviter left or never started it)", i.nonce);
            coop.invited = None;
        }
    }
    for (from, table, blob) in heard {
        let Some(m) = Msg::decode(&blob) else { continue };
        if from == me {
            continue;
        }
        match m {
            Msg::Invite { nonce, bottle, stake } => {
                let busy = coop.busy() || coop.invited.is_some() || screen.0.is_some() || at_table;
                let near = near_bottle(&mut sim, bottle);
                let caps = caps_of(&mut sim);
                let endurance = endurance_of(&mut script, &mut sim);
                let for_caps = tables.host && from != HOST_ID && stake > 0;
                if busy || !near || caps < stake || for_caps {
                    info!(
                        "drink coop: invitation {nonce:04X} from {}: declined ({})",
                        tables.name(from),
                        if for_caps { "only the host leads a contest for caps" } else if busy { "busy" } else if !near { "not near the bottle" } else { "cannot cover the stake" }
                    );
                    tables.send(u32::from(from), game::DRINK, Msg::Answer { nonce, yes: false, caps, endurance }.encode());
                } else {
                    info!("drink coop: invitation {nonce:04X} from {}: stake {stake} caps", tables.name(from));
                    coop.invited = Some(Invited { nonce, leader: from, stake, since: now, answered: None });
                }
            }
            Msg::Answer { nonce, yes, endurance, .. } => {
                let Some(l) = coop.lobby.as_mut().filter(|l| l.nonce == nonce && table == u32::from(me) && l.expect.contains(&from)) else { continue };
                if l.yes.iter().any(|y| y.0 == from) || l.no.contains(&from) {
                    continue;
                }
                info!("drink coop: {} answers {}", tables.name(from), if yes { "yes" } else { "no" });
                if yes {
                    l.yes.push((from, endurance.clamp(1, 10)));
                } else {
                    l.no.push(from);
                }
            }
            Msg::Start { nonce, stake, .. } => {
                let ok = coop.invited.as_ref().is_some_and(|i| i.nonce == nonce && i.leader == from && i.answered == Some(true));
                if ok && coop.active.is_none() {
                    coop.invited = None;
                    if at_table {
                        info!("drink coop: contest {nonce:04X}: already at a contest, takes no part");
                        tables.send(u32::from(from), game::DRINK, Msg::Leave { nonce }.encode());
                    } else if caps_of(&mut sim) < stake {
                        // The caps went since the yes: no part in it, no stake taken.
                        info!("drink coop: contest {nonce:04X}: this player can no longer cover the stake, takes no part");
                        tables.send(u32::from(from), game::DRINK, Msg::Leave { nonce }.encode());
                    } else {
                        begin(&mut coop, &mut link, &mut starts, &mut sim, &tables, me, from, &m);
                    }
                }
            }
            Msg::Cancel { nonce } => {
                if coop.invited.as_ref().is_some_and(|i| i.nonce == nonce && i.leader == from) {
                    info!("drink coop: the invitation {nonce:04X} was called off");
                    coop.invited = None;
                }
            }
            Msg::Steer { nonce, steer, .. } => {
                let Some(a) = coop.active.as_mut().filter(|a| a.nonce == nonce && from != a.leader) else { continue };
                if let Some(slot) = a.ids.iter().position(|&i| i == from) {
                    a.steers[slot] = Some([uq8(steer[0]), uq8(steer[1])]);
                }
            }
            Msg::Leave { nonce } => {
                let Some(a) = coop.active.as_mut().filter(|a| a.nonce == nonce && a.authority) else { continue };
                if let Some(slot) = a.ids.iter().position(|&i| i == from) {
                    if !a.dropped.contains(&slot) {
                        a.dropped.push(slot);
                    }
                }
            }
            Msg::Snap { nonce, tick, slots } => {
                if coop.active.as_ref().is_some_and(|a| a.nonce == nonce && from == a.leader && !a.authority && slots.len() == a.ids.len()) {
                    link.snap = Some((tick, slots.iter().map(snap_of).collect()));
                }
            }
            Msg::Over { nonce, winner } => {
                let Some(a) = coop.active.as_ref().filter(|a| a.nonce == nonce && from == a.leader && !a.authority) else { continue };
                link.winner = Some(winner.and_then(|w| a.ids.iter().position(|&i| i == w)));
            }
        }
    }
}

/// The leader's wait: starts once everyone answered or the time is up.
#[allow(clippy::too_many_arguments)]
fn lobby_tick(
    mut coop: ResMut<DrinkCoop>,
    mut link: ResMut<DrinkLink>,
    tables: Option<ResMut<Tables>>,
    time: AidTime,
    (mut sim, mut script): (ResMut<SimState>, Option<ResMut<ScriptState>>),
    mut starts: MessageWriter<DrinkStart>,
) {
    let Some(l) = coop.lobby.as_ref() else { return };
    let now = time.elapsed_secs();
    let Some(mut tables) = tables.filter(|t| t.on) else {
        coop.lobby = None;
        return;
    };
    let Some(me) = tables.me else { return };
    let answered = l.yes.len() + l.no.len();
    // Players who left the session no longer count.
    let gone = l.expect.iter().filter(|id| !tables.names.contains_key(id)).count();
    if answered + gone < l.expect.len() && now - l.opened < JOIN_SECONDS {
        return;
    }
    let Some(l) = coop.lobby.take() else { return };
    if caps_of(&mut sim) < l.stake {
        tables.send(game::EVERYONE, game::DRINK, Msg::Cancel { nonce: l.nonce }.encode());
        info!("drink coop: the leader's caps no longer cover the stake: invitation {:04X} called off", l.nonce);
        return;
    }
    let mut yes: Vec<(u8, u8)> = l.yes.into_iter().filter(|y| tables.names.contains_key(&y.0)).collect();
    yes.sort_unstable();
    yes.truncate(dt::MARKS - 1);
    let endurance = endurance_of(&mut script, &mut sim);
    if yes.is_empty() {
        tables.send(game::EVERYONE, game::DRINK, Msg::Cancel { nonce: l.nonce }.encode());
        info!("drink coop: nobody joined invitation {:04X}: the contest is against the NPCs", l.nonce);
        // The lone player's contest, as the page would start it.
        let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
        let me_pos = sim.world.peek(FormId::PLAYER_REF).map_or([0.0; 3], |s| s.pos);
        let near = with_world(rt, &mut sim, |rt| near_with_fit(&rt.game));
        let mut drinkers = vec![player_drinker(rt, &mut sim, 0, tr("You"))];
        for r in nearest_drinkers(near, me_pos, NPC_DRINKERS) {
            drinkers.push(npc_drinker(rt, &mut sim, r));
        }
        if drinkers.len() < 2 {
            info!("drink coop: nobody to drink with either: the contest is off");
            return;
        }
        let taken = take_caps(&mut sim, l.stake);
        info!("drink coop: a lone contest at {:08X} against {} NPC(s), stake {taken} caps", l.bottle, drinkers.len() - 1);
        coop.active = Some(Active::new(0, l.bottle, 0, Vec::new(), taken, true));
        *link = DrinkLink::default();
        starts.write(DrinkStart { bottle: l.bottle, drinkers, seed: now_seed(), stake: l.stake });
        return;
    }
    let mut ds = vec![(me, endurance)];
    ds.extend(yes);
    let m = Msg::Start { nonce: l.nonce, bottle: l.bottle, seed: now_seed(), stake: l.stake, drinkers: ds };
    tables.send(game::EVERYONE, game::DRINK, m.encode());
    begin(&mut coop, &mut link, &mut starts, &mut sim, &tables, me, me, &m);
}

/// The invited player's keys (Enter joins, N declines) and its game's own decline when the time
/// is up.
fn invite_keys(
    keys: ActionButtons<KeyCode>,
    mut coop: ResMut<DrinkCoop>,
    tables: Option<ResMut<Tables>>,
    time: AidTime,
    world: Option<Res<crate::drink_world::DrinkWorld>>,
    (mut sim, mut script): (ResMut<SimState>, Option<ResMut<ScriptState>>),
    state: Res<State<PlayState>>,
) {
    let Some(i) = coop.invited.as_mut().filter(|i| i.answered.is_none()) else { return };
    let Some(mut tables) = tables.filter(|t| t.on) else {
        coop.invited = None;
        return;
    };
    let keys = keys.snapshot();
    let playing = *state.get() == PlayState::Playing;
    let late = time.elapsed_secs() - i.since >= ANSWER_SECONDS;
    let yes = playing && keys.just_pressed(KeyCode::Enter);
    let no = (playing && keys.just_pressed(KeyCode::KeyN)) || late;
    if !yes && !no {
        return;
    }
    let caps = caps_of(&mut sim);
    let at_table = world.as_deref().is_some_and(|w| w.at.is_some());
    let yes = yes && caps >= i.stake && !at_table;
    i.answered = Some(yes);
    let (nonce, leader) = (i.nonce, i.leader);
    let endurance = endurance_of(&mut script, &mut sim);
    tables.send(u32::from(leader), game::DRINK, Msg::Answer { nonce, yes, caps, endurance }.encode());
    info!("drink coop: this player answers invitation {nonce:04X} {}", if yes { "yes" } else { "no" });
    if !yes {
        coop.invited = None;
    }
}

/// The contest's traffic while this game is in one.
fn during(mut coop: ResMut<DrinkCoop>, mut link: ResMut<DrinkLink>, screen: Res<DrinkScreen>, tables: Option<ResMut<Tables>>, time: AidTime) {
    let Some(a) = coop.active.as_mut() else { return };
    let now = time.elapsed_secs();
    let d = screen.0.as_ref().filter(|d| d.bottle == a.bottle);
    if d.is_some() {
        a.seen_screen = true;
        a.gone = 0;
    } else if a.seen_screen {
        a.gone += 1;
    }
    if a.ids.is_empty() {
        return; // a lone player's contest: nothing on the wire
    }
    let Some(mut tables) = tables.filter(|t| t.on) else {
        // The session ended: for a follower the inviter is gone, the contest ends in a draw here.
        if !a.authority && !a.called_off {
            a.called_off = true;
            link.winner = Some(None);
            info!("drink coop: the session ended: the contest ends in a draw");
        }
        return;
    };
    let Some(d) = d else { return };
    link.steer = a.steers.clone();
    if a.authority {
        // A player who left the session passes out.
        let me = tables.me;
        for (slot, id) in a.ids.iter().enumerate() {
            if Some(*id) != me && !tables.names.contains_key(id) && !a.dropped.contains(&slot) {
                a.dropped.push(slot);
            }
        }
        for slot in std::mem::take(&mut a.dropped) {
            if !link.drop_slot.contains(&slot) {
                link.drop_slot.push(slot);
            }
        }
        let c = &d.contest;
        let nonce = a.nonce;
        let snap = |tick| Msg::Snap {
            nonce,
            tick,
            slots: c.slots.iter().map(|s| SlotWire { pos: s.pos, drift: s.drift, radius: s.radius, step: s.step.min(255) as u8, out: s.out.map(|(t, w)| (t, why_code(w))) }).collect(),
        };
        if now - a.last_snap >= 1.0 / SNAP_HZ || (c.winner.is_some() && !a.over_sent) {
            a.last_snap = now;
            tables.send(game::EVERYONE, game::DRINK, snap(c.tick).encode());
        }
        if let (Some(w), false) = (c.winner, a.over_sent) {
            a.over_sent = true;
            let winner = w.and_then(|s| a.ids.get(s).copied());
            tables.send(game::EVERYONE, game::DRINK, Msg::Over { nonce: a.nonce, winner }.encode());
            info!("drink coop: contest {:04X} over: {}", a.nonce, winner.map_or_else(|| "a draw".to_string(), |id| format!("player {id} wins")));
        }
    } else {
        // The leader left the session: the contest ends in a draw here.
        if !a.called_off && !tables.names.contains_key(&a.leader) {
            a.called_off = true;
            link.winner = Some(None);
            info!("drink coop: the inviter left: the contest ends in a draw");
        }
        let steer = [q8(link.my_steer[0]), q8(link.my_steer[1])];
        if now - a.last_steer >= 1.0 / STEER_HZ && (steer != a.last_sent || now - a.last_steer >= 0.25) && d.contest.winner.is_none() {
            a.last_steer = now;
            a.last_sent = steer;
            tables.send(u32::from(a.leader), game::DRINK, Msg::Steer { nonce: a.nonce, tick: d.contest.tick.min(MAX_TICK), steer }.encode());
        }
        if link.leave && !a.sent_leave {
            a.sent_leave = true;
            link.leave = false;
            tables.send(u32::from(a.leader), game::DRINK, Msg::Leave { nonce: a.nonce }.encode());
        }
    }
}

/// The contest's end: the pot to the winner, the stake back on a draw; or the stake back when
/// the screen is gone without an end (a load, a lost link).
fn settle(mut coop: ResMut<DrinkCoop>, mut link: ResMut<DrinkLink>, mut ended: MessageReader<DrinkEnded>, mut sim: ResMut<SimState>) {
    for e in ended.read() {
        let Some(a) = coop.active.as_ref().filter(|a| a.bottle == e.bottle) else { continue };
        let pay = payout(e.won, e.winner.is_none(), a.taken, e.pot);
        give_caps(&mut sim, pay);
        info!("drink coop: the contest ends ({}): {} caps staked, {pay} paid", if e.won { "won" } else if e.winner.is_none() { "a draw" } else { "lost" }, a.taken);
        coop.active = None;
        *link = DrinkLink::default();
    }
    if coop.active.as_ref().is_some_and(|a| a.gone > 30) {
        if let Some(a) = coop.active.take() {
            give_caps(&mut sim, a.taken);
            info!("drink coop: the contest's screen is gone without an end: {} caps given back", a.taken);
        }
        *link = DrinkLink::default();
    }
}

// ---- the page and the prompts -------------------------------------------------------

#[derive(Component)]
struct PageRoot;

fn stake_text(stake: u32) -> String {
    if stake == 0 {
        tr("No stake").into()
    } else {
        trf("Stake: {n} caps each", &[("n", &stake)])
    }
}

/// The page's words: title, sub line, rows and foot.
pub fn page_words(p: &Page) -> (String, String, Vec<casino_hud::MenuRow>, String) {
    let stake = p.stake.mine;
    let drinkers = p.drinkers().max(2);
    let sub = if p.coop {
        tr("The others near the bottle are invited.").to_string()
    } else if p.npcs.is_empty() {
        tr("Nobody here to drink with.").to_string()
    } else {
        trf("Against {names}.", &[("names", &p.npcs.iter().map(|n| n.1.clone()).collect::<Vec<_>>().join(", "))])
    };
    let go = if p.coop { tr("Send the invitation") } else { tr("Start the contest") };
    let rows = vec![
        row("W", tr("Raise the stake")).enabled(p.stake.can_raise()),
        row("S", tr("Lower the stake")).enabled(p.stake.mine > 0),
        row("Enter", go).enabled(!p.blocked()),
        row("Esc", tr("Back off")),
    ];
    let foot = if stake == 0 {
        tr("No stake: the contest is for the glory. Keep your circle inside the target as it shrinks; Tab gets up.").to_string()
    } else {
        trf("The last one standing takes the pot: {n} caps with {k} drinking. Tab gets up.", &[("n", &stake.saturating_mul(drinkers as u32)), ("k", &drinkers)])
    };
    (stake_text(stake), sub, rows, foot)
}

fn draw_page(mut commands: Commands, page: Res<StakePage>, casino: Option<Res<CasinoFaces>>, roots: Query<Entity, With<PageRoot>>, mut last: Local<Option<Page>>) {
    if *last == page.0 {
        return;
    }
    *last = page.0.clone();
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some(p) = page.0.as_ref() else { return };
    let plain;
    let faces = match casino.as_deref() {
        Some(f) => f,
        None => {
            plain = CasinoFaces::plain();
            &plain
        }
    };
    let (title, sub, rows, foot) = page_words(p);
    let root = commands.spawn((PageRoot, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(Color::srgba(0.05, 0.03, 0.02, 0.85)), GlobalZIndex(25))).id();
    commands.entity(root).with_children(|c| casino_hud::menu_card(c, faces, CardText { title: &title, sub: &sub, rows: &rows, foot: &foot }));
}

#[derive(Component)]
struct BannerRoot;

/// What the banner says now: the invited player's prompt, or the leader's wait.
pub fn banner_text(coop: &DrinkCoop, name_of: impl Fn(u8) -> String) -> Option<String> {
    if let Some(i) = coop.invited.as_ref().filter(|i| i.answered.is_none()) {
        let head = if i.stake == 0 { trf("{name} invites you to a drinking contest.", &[("name", &name_of(i.leader))]) } else { trf("{name} invites you to a drinking contest for {n} caps each.", &[("name", &name_of(i.leader)), ("n", &i.stake)]) };
        return Some(format!("{head}\n{}", tr("Enter: join    N: decline")));
    }
    if let Some(l) = coop.lobby.as_ref() {
        return Some(trf("Waiting for the others to answer: {a} of {n}.", &[("a", &(l.yes.len() + l.no.len())), ("n", &l.expect.len())]));
    }
    None
}

fn draw_banner(mut commands: Commands, coop: Res<DrinkCoop>, tables: Option<Res<Tables>>, casino: Option<Res<CasinoFaces>>, roots: Query<Entity, With<BannerRoot>>, mut last: Local<Option<String>>) {
    let text = banner_text(&coop, |id| tables.as_deref().map_or_else(|| id.to_string(), |t| t.name(id)));
    if *last == text {
        return;
    }
    *last = text.clone();
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some(text) = text else { return };
    let plain;
    let faces = match casino.as_deref() {
        Some(f) => f,
        None => {
            plain = CasinoFaces::plain();
            &plain
        }
    };
    let root = commands.spawn((BannerRoot, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(24), Pickable::IGNORE)).id();
    commands.entity(root).with_children(|c| casino_hud::banner(c, faces, &text));
}

// ---- the test aid -------------------------------------------------------------------

/// `NVF_PLAY_TEST_DRINK_STAKE=<seconds>:<stake>`: E on the first bar's bottle at that time (the
/// world aids' clock), the stake raised to at least that, then Enter. Not a game behaviour.
fn test_aid(time: AidTime, mut stage: Local<u8>, mut activate: MessageWriter<DrinkActivate>, mut page: ResMut<StakePage>, state: Res<State<PlayState>>) {
    if *stage >= 3 {
        return;
    }
    let Some((at, stake)) = std::env::var("NVF_PLAY_TEST_DRINK_STAKE").ok().and_then(|v| {
        let (a, b) = v.trim().split_once(':')?;
        Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<u32>().ok()?))
    }) else {
        *stage = 3;
        return;
    };
    match *stage {
        0 if *state.get() == PlayState::Playing && time.world_secs().is_some_and(|t| t >= at) => {
            if let Some(b) = dt::BARS.first() {
                info!("drink coop: test aid presses E on the bottle");
                activate.write(DrinkActivate { bottle: b.bottle().0 });
                *stage = 1;
            }
        }
        1 => {
            if let Some(p) = page.0.as_mut() {
                while p.stake.mine < stake && p.stake.can_raise() {
                    p.stake.raise();
                }
                *stage = 2;
            }
        }
        2 => {
            if let Some(p) = page.0.as_mut() {
                info!("drink coop: test aid presses Enter at {} caps", p.stake.mine);
                p.wish = Some(Wish::Accept);
            }
            *stage = 3;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTTLE: u32 = 0xFF7F_A102;
    const LEADER: u8 = 1;

    fn invite(leader: u8, n: u16, stake: u32) -> Vec<u8> {
        Msg::Invite { nonce: nonce_for(leader, n), bottle: BOTTLE, stake }.encode()
    }

    fn all(r: &mut Registry, from: u8, table: u32, blob: Vec<u8>, now: f64) -> Result<(), &'static str> {
        r.check(from, table, &blob, now, true)
    }

    /// A registry with guest 1's invitation answered yes by guests 2 and 3.
    fn invited() -> (Registry, u16) {
        let mut r = Registry::default();
        let n = nonce_for(LEADER, 1);
        all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 1, 50), 0.0).unwrap();
        for g in [2u8, 3] {
            all(&mut r, g, u32::from(LEADER), Msg::Answer { nonce: n, yes: true, caps: 100, endurance: 5 }.encode(), 1.0).unwrap();
        }
        (r, n)
    }

    fn start(n: u16, ids: &[u8]) -> Vec<u8> {
        Msg::Start { nonce: n, bottle: BOTTLE, seed: 0x1234_5678_9ABC, stake: 50, drinkers: ids.iter().map(|&i| (i, 5)).collect() }.encode()
    }

    #[test]
    fn every_message_comes_back_as_it_went() {
        let snap = Msg::Snap {
            nonce: 7,
            tick: 123,
            slots: vec![SlotWire { pos: [0.25, -0.5], drift: [0.1, 0.0], radius: 0.85, step: 3, out: None }, SlotWire { pos: [1.0, 0.5], drift: [0.0, -0.2], radius: 0.6, step: 9, out: Some((400, 1)) }],
        };
        for m in [
            Msg::Invite { nonce: 0x1001, bottle: BOTTLE, stake: 75 },
            Msg::Answer { nonce: 0x1001, yes: true, caps: 300, endurance: 7 },
            Msg::Start { nonce: 0x1001, bottle: BOTTLE, seed: u64::MAX - 5, stake: 75, drinkers: vec![(1, 4), (0, 9)] },
            Msg::Steer { nonce: 0x1001, tick: 99, steer: [-127, 64] },
            snap,
            Msg::Leave { nonce: 0x1001 },
            Msg::Over { nonce: 0x1001, winner: Some(2) },
            Msg::Over { nonce: 0x1001, winner: None },
            Msg::Cancel { nonce: 0x1001 },
        ] {
            let b = m.encode();
            let back = Msg::decode(&b).expect("decodes");
            // The circles are sent in 1/10000 units: equal to that.
            match (&m, &back) {
                (Msg::Snap { slots: a, .. }, Msg::Snap { slots: b, .. }) => {
                    assert_eq!(a.len(), b.len());
                    for (x, y) in a.iter().zip(b) {
                        assert!((x.pos[0] - y.pos[0]).abs() < 1e-3 && (x.radius - y.radius).abs() < 1e-3 && x.out == y.out && x.step == y.step);
                    }
                }
                _ => assert_eq!(m, back),
            }
            assert!(Msg::decode(&b[..b.len() - 1]).is_none(), "a short blob is refused: {m:?}");
            let mut long = b.clone();
            long.push(0);
            assert!(Msg::decode(&long).is_none(), "a long blob is refused: {m:?}");
        }
        assert!(Msg::decode(&[]).is_none());
        assert!(Msg::decode(&[99, 0, 0]).is_none(), "no such kind");
        // A start naming no drinker, or past the marks.
        let mut b = Msg::Start { nonce: 1, bottle: 1, seed: 1, stake: 0, drinkers: vec![(0, 5)] }.encode();
        b[19] = 0;
        assert!(Msg::decode(&b).is_none());
        b[19] = 9;
        assert!(Msg::decode(&b).is_none());
    }

    #[test]
    fn a_session_runs_from_invitation_to_the_end() {
        let (mut r, n) = invited();
        // The inviter starts with the two who said yes.
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 2, 3]), 2.0), Ok(()));
        // A drinker steers for the inviter; a snap and the end come from the inviter.
        let steer = |tick| Msg::Steer { nonce: n, tick, steer: [10, -10] }.encode();
        assert_eq!(all(&mut r, 2, u32::from(LEADER), steer(5), 3.0), Ok(()));
        let snap = Msg::Snap { nonce: n, tick: 5, slots: vec![SlotWire { pos: [0.0; 2], drift: [0.0; 2], radius: 1.0, step: 0, out: None }; 3] }.encode();
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, snap, 3.0), Ok(()));
        assert_eq!(all(&mut r, 3, u32::from(LEADER), Msg::Leave { nonce: n }.encode(), 4.0), Ok(()));
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, Msg::Over { nonce: n, winner: Some(2) }.encode(), 5.0), Ok(()));
        assert_eq!(r.open(), 0, "the session is closed");
        assert!(all(&mut r, 2, u32::from(LEADER), steer(6), 6.0).is_err(), "nothing after the end");
    }

    #[test]
    fn nothing_is_taken_with_the_extra_games_off() {
        let mut r = Registry::default();
        assert_eq!(r.check(LEADER, game::EVERYONE, &invite(LEADER, 1, 0), 0.0, false), Err("drink: the extra co-op games are off"));
        assert_eq!(r.open(), 0, "and nothing is noted");
        assert_eq!(r.check(LEADER, game::EVERYONE, &invite(LEADER, 1, 0), 0.0, true), Ok(()));
    }

    #[test]
    fn an_invitation_is_bounded_and_under_the_guests_own_nonce() {
        let mut r = Registry::default();
        let ok = invite(LEADER, 1, 50);
        assert!(all(&mut r, LEADER, 3, ok.clone(), 0.0).is_err(), "for everyone only");
        assert!(all(&mut r, 2, game::EVERYONE, ok.clone(), 0.0).is_err(), "another's nonce");
        assert!(all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 1, STAKE_MAX + 1), 0.0).is_err(), "a stake past the limit");
        assert!(all(&mut r, LEADER, game::EVERYONE, Msg::Invite { nonce: nonce_for(LEADER, 1), bottle: 0x1234, stake: 0 }.encode(), 0.0).is_err(), "no such bottle");
        assert!(all(&mut r, LEADER, game::EVERYONE, vec![0, 1], 0.0).is_err(), "unreadable");
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, ok, 0.0), Ok(()));
        assert!(all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 2, 50), 0.5).is_err(), "one invitation a second");
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 2, 50), 1.0), Ok(()));
        assert_eq!(r.open(), 1, "a new invitation replaces the inviter's old one");
        // Bounded in all.
        for g in 1..=8u8 {
            let _ = r.check(g, game::EVERYONE, &invite(g, 1, 0), 10.0 + f64::from(g) * 2.0, true);
        }
        assert!(r.open() <= MAX_SESSIONS);
    }

    #[test]
    fn answers_go_to_the_inviter_only_and_a_yes_must_cover_the_stake() {
        let mut r = Registry::default();
        let n = nonce_for(LEADER, 1);
        all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 1, 50), 0.0).unwrap();
        let yes = |caps, e| Msg::Answer { nonce: n, yes: true, caps, endurance: e }.encode();
        assert!(all(&mut r, 2, 3, yes(100, 5), 0.0).is_err(), "to another player");
        assert!(all(&mut r, LEADER, u32::from(LEADER), yes(100, 5), 0.0).is_err(), "the inviter does not answer itself");
        assert!(all(&mut r, 2, u32::from(LEADER), yes(49, 5), 0.0).is_err(), "cannot cover the stake");
        assert!(all(&mut r, 2, u32::from(LEADER), yes(100, 0), 0.0).is_err(), "Endurance 0");
        assert!(all(&mut r, 2, u32::from(LEADER), yes(100, 11), 0.0).is_err(), "Endurance 11");
        assert!(all(&mut r, 2, u32::from(LEADER), Msg::Answer { nonce: 0x7777, yes: true, caps: 100, endurance: 5 }.encode(), 0.0).is_err(), "no such session");
        assert_eq!(all(&mut r, 2, u32::from(LEADER), yes(100, 5), 0.0), Ok(()));
        assert_eq!(all(&mut r, 3, u32::from(LEADER), Msg::Answer { nonce: n, yes: false, caps: 0, endurance: 5 }.encode(), 0.0), Ok(()), "a no needs no caps");
    }

    #[test]
    fn a_start_names_only_the_inviter_and_those_who_said_yes() {
        let (mut r, n) = invited();
        assert!(all(&mut r, 2, game::EVERYONE, start(n, &[LEADER, 2, 3]), 2.0).is_err(), "not the inviter");
        assert!(all(&mut r, LEADER, 2, start(n, &[LEADER, 2, 3]), 2.0).is_err(), "not for everyone");
        assert!(all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 2, 4]), 2.0).is_err(), "player 4 never said yes");
        assert!(all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER]), 2.0).is_err(), "no one to drink with");
        assert!(all(&mut r, LEADER, game::EVERYONE, start(n, &[2, LEADER, 3]), 2.0).is_err(), "the inviter first");
        assert!(all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 2, 2]), 2.0).is_err(), "twice");
        let other_stake = Msg::Start { nonce: n, bottle: BOTTLE, seed: 1, stake: 5000, drinkers: vec![(LEADER, 5), (2, 5)] }.encode();
        assert!(all(&mut r, LEADER, game::EVERYONE, other_stake, 2.0).is_err(), "not the stake invited");
        assert!(all(&mut r, LEADER, game::EVERYONE, Msg::Start { nonce: n, bottle: BOTTLE, seed: 1, stake: 50, drinkers: vec![(LEADER, 5), (2, 99)] }.encode(), 2.0).is_err(), "Endurance 99");
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 2]), 2.0), Ok(()));
        assert!(all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 2]), 2.0).is_err(), "once");
    }

    #[test]
    fn steering_is_for_the_drinkers_of_a_running_contest() {
        let (mut r, n) = invited();
        let steer = |tick, s| Msg::Steer { nonce: n, tick, steer: s }.encode();
        assert!(all(&mut r, 2, u32::from(LEADER), steer(1, [0, 0]), 2.0).is_err(), "before the start");
        all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 2]), 2.0).unwrap();
        assert!(all(&mut r, 3, u32::from(LEADER), steer(1, [0, 0]), 3.0).is_err(), "player 3 is not seated");
        assert!(all(&mut r, 4, u32::from(LEADER), steer(1, [0, 0]), 3.0).is_err(), "a stranger");
        assert!(all(&mut r, LEADER, u32::from(LEADER), steer(1, [0, 0]), 3.0).is_err(), "the inviter steers itself");
        assert!(all(&mut r, 2, 3, steer(1, [0, 0]), 3.0).is_err(), "for no inviter");
        assert!(all(&mut r, 2, u32::from(LEADER), steer(MAX_TICK + 1, [0, 0]), 3.0).is_err(), "a tick past 20 minutes");
        assert!(all(&mut r, 2, u32::from(LEADER), steer(1, [i8::MIN, 0]), 3.0).is_err(), "an axis past a stroke");
        assert_eq!(all(&mut r, 2, u32::from(LEADER), steer(40, [127, -127]), 3.0), Ok(()));
        assert!(all(&mut r, 2, u32::from(LEADER), steer(30, [0, 0]), 3.0).is_err(), "time does not run back");
        assert_eq!(all(&mut r, 2, u32::from(LEADER), Msg::Leave { nonce: n }.encode(), 4.0), Ok(()));
        assert!(all(&mut r, 3, u32::from(LEADER), Msg::Leave { nonce: n }.encode(), 4.0).is_err(), "only a drinker leaves");
        // Snaps and the end only from the inviter, the snap one place a drinker, the winner a
        // drinker.
        let snap = |k: usize| Msg::Snap { nonce: n, tick: 1, slots: vec![SlotWire { pos: [0.0; 2], drift: [0.0; 2], radius: 1.0, step: 0, out: None }; k] }.encode();
        assert!(all(&mut r, 2, game::EVERYONE, snap(2), 4.0).is_err(), "a guest's snap");
        assert!(all(&mut r, LEADER, game::EVERYONE, snap(3), 4.0).is_err(), "three places for two drinkers");
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, snap(2), 4.0), Ok(()));
        assert!(all(&mut r, 2, game::EVERYONE, Msg::Over { nonce: n, winner: Some(2) }.encode(), 5.0).is_err(), "a guest's end");
        assert!(all(&mut r, LEADER, game::EVERYONE, Msg::Over { nonce: n, winner: Some(3) }.encode(), 5.0).is_err(), "player 3 was not seated");
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, Msg::Over { nonce: n, winner: None }.encode(), 5.0), Ok(()));
    }

    #[test]
    fn a_cancel_closes_an_open_invitation_only_for_its_inviter() {
        let (mut r, n) = invited();
        assert!(all(&mut r, 2, game::EVERYONE, Msg::Cancel { nonce: n }.encode(), 2.0).is_err());
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, Msg::Cancel { nonce: n }.encode(), 2.0), Ok(()));
        assert_eq!(r.open(), 0);
    }

    #[test]
    fn the_hosts_own_invitation_is_one_its_checks_know() {
        let mut r = Registry::default();
        let n = nonce_for(0, 1);
        r.note_own(0, &invite(0, 1, 20), 0.0);
        assert_eq!(all(&mut r, 2, 0, Msg::Answer { nonce: n, yes: true, caps: 50, endurance: 5 }.encode(), 1.0), Ok(()));
        r.note_own(0, &start(n, &[0, 2]), 2.0);
        assert_eq!(all(&mut r, 2, 0, Msg::Steer { nonce: n, tick: 3, steer: [1, 1] }.encode(), 3.0), Ok(()));
        assert!(all(&mut r, 3, 0, Msg::Steer { nonce: n, tick: 3, steer: [1, 1] }.encode(), 3.0).is_err());
    }

    #[test]
    fn a_guest_does_not_decide_a_contest_for_caps_against_the_host() {
        let mut r = Registry::default();
        let n = nonce_for(LEADER, 1);
        all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 1, 50), 0.0).unwrap();
        // The host's own yes is noted as it goes out.
        r.note_own(0, &Msg::Answer { nonce: n, yes: true, caps: 100, endurance: 5 }.encode(), 1.0);
        all(&mut r, LEADER, game::EVERYONE, start(n, &[LEADER, 0]), 2.0).unwrap();
        let over = Msg::Over { nonce: n, winner: Some(LEADER) }.encode();
        assert!(all(&mut r, LEADER, game::EVERYONE, over, 3.0).is_err(), "a guest's end against the host at stake");
        // At stake 0 the same contest is allowed.
        let mut r = Registry::default();
        let n0 = nonce_for(LEADER, 2);
        all(&mut r, LEADER, game::EVERYONE, invite(LEADER, 2, 0), 0.0).unwrap();
        r.note_own(0, &Msg::Answer { nonce: n0, yes: true, caps: 0, endurance: 5 }.encode(), 1.0);
        let st = Msg::Start { nonce: n0, bottle: BOTTLE, seed: 1, stake: 0, drinkers: vec![(LEADER, 5), (0, 5)] }.encode();
        all(&mut r, LEADER, game::EVERYONE, st, 2.0).unwrap();
        assert_eq!(all(&mut r, LEADER, game::EVERYONE, Msg::Over { nonce: n0, winner: Some(0) }.encode(), 3.0), Ok(()));
    }

    #[test]
    fn a_yes_that_nobody_followed_up_runs_out() {
        assert!(!invite_stale(Some(true), 10.0, 20.0, true));
        assert!(invite_stale(Some(true), 10.0, 10.0 + YES_WAIT_SECONDS, true), "no Start or Cancel in time");
        assert!(invite_stale(Some(true), 10.0, 11.0, false), "the inviter left");
        assert!(invite_stale(None, 10.0, 11.0, false));
        assert!(!invite_stale(None, 10.0, 100.0, true), "the unanswered one has its own timeout");
    }

    #[test]
    fn old_sessions_are_forgotten() {
        let (mut r, n) = invited();
        assert!(all(&mut r, 2, u32::from(LEADER), Msg::Leave { nonce: n }.encode(), SESSION_LIFE + 5.0).is_err());
        assert_eq!(r.open(), 0);
    }

    #[test]
    fn the_pot_goes_to_the_winner_and_a_draw_gives_the_stake_back() {
        assert_eq!(payout(true, false, 50, 150), 150);
        assert_eq!(payout(false, false, 50, 150), 0);
        assert_eq!(payout(false, true, 50, 150), 50);
        assert_eq!(payout(true, true, 50, 150), 150, "a win is a win");
        assert_eq!(payout(false, true, 0, 0), 0);
    }

    #[test]
    fn the_stake_starts_at_nothing_and_is_bounded_by_the_purse() {
        let mut p = Page { bottle: BOTTLE, stake: Stake::new(true, 200, [1]), coop: false, npcs: vec![(1, "A".into())], wish: None };
        assert_eq!(p.stake.mine, 0);
        p.stake.raise();
        assert_eq!(p.stake.mine, 20, "a tenth of 200");
        for _ in 0..30 {
            p.stake.raise();
        }
        assert_eq!(p.stake.mine, 200, "no more than the purse");
        assert!(!p.stake.can_raise());
        let (title, ..) = page_words(&p);
        assert!(title.contains("200"));
        assert!(!p.blocked());
        p.npcs.clear();
        assert!(p.blocked(), "alone with nobody to drink with");
        p.coop = true;
        assert!(!p.blocked(), "others are invited instead");
    }

    #[test]
    fn nonces_carry_the_inviters_id() {
        for id in 0..=8u8 {
            assert_eq!(nonce_for(id, 0xABCD) >> 12, u16::from(id));
            assert_eq!(nonce_for(id, 0xABCD) & 0xFFF, 0xBCD);
        }
    }

    #[test]
    fn the_banner_says_what_is_asked_of_the_player() {
        let mut c = DrinkCoop::default();
        assert_eq!(banner_text(&c, |_| String::new()), None);
        c.invited = Some(Invited { nonce: 1, leader: 2, stake: 30, since: 0.0, answered: None });
        let t = banner_text(&c, |id| format!("P{id}")).unwrap();
        assert!(t.contains("P2") && t.contains("30"), "{t}");
        c.invited.as_mut().unwrap().answered = Some(true);
        assert_eq!(banner_text(&c, |_| String::new()), None, "answered: the prompt goes");
        c.lobby = Some(Lobby { nonce: 1, bottle: BOTTLE, stake: 0, expect: vec![1, 2], yes: vec![(1, 5)], no: vec![], opened: 0.0 });
        assert!(banner_text(&c, |_| String::new()).unwrap().contains("1 of 2"));
    }

    #[test]
    fn remote_reinvite_during_knockout_recovery_keeps_first_person_pov() {
        use crate::control::{PlayerControl, Pov};
        use crate::drink_contest::{DrinkContestPlugin, DrinkEnded};
        use crate::drink_world::{DrinkWorld, DrinkWorldPlugin};
        use crate::player::Player;
        use crate::sim::placed_ref;

        let bar = &dt::BARS[0];
        let bottle = bar.bottle().0;
        let mut extra = ExtraGames::default();
        extra.set_own(true);
        let mut tables = Tables { on: true, me: Some(1), host: false, ..Default::default() };
        tables.names.insert(0, "Host".into());
        tables.names.insert(1, "Guest".into());

        let mut sim = SimState::over_placed([placed_ref(FormId::PLAYER_REF.0), placed_ref(bottle)]);
        sim.world.get(FormId::PLAYER_REF).unwrap();
        sim.world.get(FormId(bottle)).unwrap();

        let mut app = App::new();
        app.add_plugins((bevy::state::app::StatesPlugin, DrinkContestPlugin, DrinkCoopPlugin, DrinkWorldPlugin))
            .insert_resource(State::new(PlayState::Playing))
            .init_resource::<NextState<PlayState>>()
            .init_resource::<Time<()>>()
            .init_resource::<Time<Real>>()
            .init_resource::<crate::pause::PlayClock>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<bevy::input::mouse::AccumulatedMouseMotion>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { pov: Pov::First, ..default() })
            .insert_resource(extra)
            .insert_resource(tables)
            .insert_resource(sim)
            .insert_resource(ScriptState::over_no_plugins())
            .add_message::<crate::emotes::EmoteAsk>()
            .add_message::<crate::flourish::Flourish>();

        // 1. Enter first co-op contest in First person.
        let n1 = nonce_for(0, 1);
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, game::EVERYONE, game::DRINK, Msg::Invite { nonce: n1, bottle, stake: 0 }.encode()));
        app.update();
        assert!(app.world().resource::<DrinkCoop>().invited.is_some());

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::Enter);
        app.world_mut().resource_mut::<Tables>().actions_in.push((
            0,
            game::EVERYONE,
            game::DRINK,
            Msg::Start { nonce: n1, bottle, seed: 11, stake: 0, drinkers: vec![(0, 5), (1, 5)] }.encode(),
        ));
        app.update();
        app.update();
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);
        assert_eq!(app.world().resource::<DrinkWorld>().at.map(|a| a.pov), Some(Pov::First));
        assert!(app.world().resource::<DrinkScreen>().0.is_some());

        // 2. Player passes out and contest 1 ends while knockout get-up recovery stays active.
        app.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(with_world(rt, &mut sim, |rt| rt.game.knock_down(FormId::PLAYER_REF, None, [0.0; 3])));
        });
        app.world_mut().resource_mut::<DrinkScreen>().0 = None;
        app.world_mut().resource_mut::<Messages<DrinkEnded>>().write(DrinkEnded { bottle, winner: Some(Who::Player(0)), won: false, pot: 0 });
        app.update();
        app.update();
        assert!(app.world().resource::<DrinkCoop>().active.is_none());
        assert!(app.world().resource::<DrinkScreen>().0.is_none());
        assert!(app.world().resource::<DrinkWorld>().at.is_some(), "knockout recovery keeps world.at pending");
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);

        // 3. Valid nearby remote invite during knockout recovery must be declined and must not overwrite saved POV.
        let n2 = nonce_for(0, 2);
        {
            let mut tables = app.world_mut().resource_mut::<Tables>();
            tables.actions_out.clear();
            tables.actions_in.push((0, game::EVERYONE, game::DRINK, Msg::Invite { nonce: n2, bottle, stake: 0 }.encode()));
        }
        app.update();
        assert!(app.world().resource::<DrinkCoop>().invited.is_none());
        assert!(
            app.world().resource::<Tables>().actions_out.iter().any(|(_, _, b)| matches!(Msg::decode(b), Some(Msg::Answer { nonce, yes: false, .. }) if nonce == n2)),
            "remote invite during knockout recovery must be declined"
        );
        // Even if an invitation was already pending before recovery, Enter and Start must decline/leave.
        app.world_mut().resource_mut::<DrinkCoop>().invited = Some(Invited { nonce: n2, leader: 0, stake: 0, since: 0.0, answered: None });
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::Enter);
        assert!(app.world().resource::<DrinkCoop>().invited.is_none(), "Enter during knockout recovery must decline pending invite");
        app.world_mut().resource_mut::<DrinkCoop>().invited = Some(Invited { nonce: n2, leader: 0, stake: 0, since: 0.0, answered: Some(true) });
        app.world_mut().resource_mut::<Tables>().actions_in.push((
            0,
            game::EVERYONE,
            game::DRINK,
            Msg::Start { nonce: n2, bottle, seed: 22, stake: 0, drinkers: vec![(0, 5), (1, 5)] }.encode(),
        ));
        app.update();
        app.update();
        assert!(app.world().resource::<DrinkCoop>().active.is_none());
        assert!(app.world().resource::<DrinkScreen>().0.is_none());

        // 4. Knockout recovery completes: POV restores cleanly to First.
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.end_knockout(FormId::PLAYER_REF);
        app.update();
        assert!(app.world().resource::<DrinkWorld>().at.is_none());
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);

        // 5. Same nearby remote invite after recovery completes succeeds and restores First on finish.
        let n3 = nonce_for(0, 3);
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, game::EVERYONE, game::DRINK, Msg::Invite { nonce: n3, bottle, stake: 0 }.encode()));
        app.update();
        assert!(app.world().resource::<DrinkCoop>().invited.is_some());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::Enter);
        app.world_mut().resource_mut::<Tables>().actions_in.push((
            0,
            game::EVERYONE,
            game::DRINK,
            Msg::Start { nonce: n3, bottle, seed: 33, stake: 0, drinkers: vec![(0, 5), (1, 5)] }.encode(),
        ));
        app.update();
        app.update();
        assert_eq!(app.world().resource::<DrinkWorld>().at.map(|a| a.pov), Some(Pov::First));
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);

        app.world_mut().resource_mut::<DrinkScreen>().0 = None;
        app.world_mut().resource_mut::<Messages<DrinkEnded>>().write(DrinkEnded { bottle, winner: Some(Who::Player(1)), won: true, pot: 0 });
        app.update();
        app.update();
        assert!(app.world().resource::<DrinkWorld>().at.is_none());
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
    }
}
