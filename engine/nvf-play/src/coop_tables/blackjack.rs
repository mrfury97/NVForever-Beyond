//! The shared blackjack table on the players' actions (docs/spec-notes/
//! coop-shared-tables.md): what a guest's game asks of the host ([`Intent`]), what the
//! host tells every game ([`Tell`], the table as `fnv_game::blackjack::shared` holds it),
//! and the systems that carry them ([`pump`]). The host's game owns the table: it keeps
//! one [`Shared`] per table in the world ([`TableHost`]), decides every card, and sends the
//! whole table to every game after each change. A guest only asks; the menu
//! (`crate::blackjack`) follows what it is told.
//!
//! A table is named by its reference in the world (`table` of the action). Every message
//! is a blob under [`BLOB_MAX`]; one that does not parse, or names
//! something out of bounds, is ignored here and refused by the host's guard first
//! (nvforever `coop/tables.rs`, which reads the same [`Intent::in_bounds`]).

use super::{game, Tables, R, W};
use crate::script::ScriptState;
use bevy::prelude::*;
use fnv_game::blackjack::shared::{Mode, SeatView, Shared, Step, View, MAX_SEATS, MAX_STEPS};
use fnv_game::blackjack::{Action, Card, CasinoDef, Phase, Refusal, Rules, MAX_CARDS};
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;
use std::collections::BTreeMap;

/// The longest blob an action carries (`nvf_coop::action::BLOB_MAX`).
pub const BLOB_MAX: usize = 1024;
/// The largest bet a table's script may set [design: far past any casino's].
pub const BET_MAX: u32 = 1_000_000;
/// The most chips a game may say it carries [design].
pub const CHIPS_MAX: u32 = 1_000_000_000;
/// The most tables the host keeps at once [design: the players are few].
pub const MAX_TABLES: usize = 16;
/// The most tells a game keeps waiting to be followed [design: a few frames' worth].
pub const QUEUE_MAX: usize = 32;

/// What a game asks of the host's table. The player is the sender (the host stamps it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// Walk up to the table (watching) with these rules of the table's script, the player
    /// carrying `chips` of the casino's.
    Arrive { casino: u32, min: u32, max: u32, chips: u32 },
    /// Sit for the next hand with a bet.
    Seat { bet: u32, chips: u32 },
    /// Start a hand: everyone at the table who can is dealt in.
    Deal { chips: u32 },
    /// A choice in the hand, `chips` those carried beyond the stakes.
    Act { action: Action, chips: u32 },
    /// Get up (a hand under way is played out first).
    Leave,
}

/// Why the host turned a player away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The host's game has no such casino.
    Closed,
    /// No place at the table (or no more tables).
    Full,
    /// Nobody at the table can cover the least bet.
    Chips,
}

/// What the host tells the games.
#[derive(Debug, Clone, PartialEq)]
pub enum Tell {
    /// The table as it stands.
    State(View),
    /// `player` was turned away.
    Refused { player: u8, why: Why },
}

const I_ARRIVE: u8 = 1;
const I_SEAT: u8 = 2;
const I_DEAL: u8 = 3;
const I_ACT: u8 = 4;
const I_LEAVE: u8 = 5;
const T_STATE: u8 = 16;
const T_REFUSED: u8 = 17;

fn action_code(a: Action) -> u8 {
    match a {
        Action::Hit => 0,
        Action::Stay => 1,
        Action::Double => 2,
        Action::Split => 3,
        Action::Switch => 4,
        Action::Surrender => 5,
    }
}

fn action_of(code: u8) -> Option<Action> {
    Some(match code {
        0 => Action::Hit,
        1 => Action::Stay,
        2 => Action::Double,
        3 => Action::Split,
        4 => Action::Switch,
        5 => Action::Surrender,
        _ => return None,
    })
}

impl Intent {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match *self {
            Intent::Arrive { casino, min, max, chips } => w.u8(I_ARRIVE).u32(casino).u32(min).u32(max).u32(chips),
            Intent::Seat { bet, chips } => w.u8(I_SEAT).u32(bet).u32(chips),
            Intent::Deal { chips } => w.u8(I_DEAL).u32(chips),
            Intent::Act { action, chips } => w.u8(I_ACT).u8(action_code(action)).u32(chips),
            Intent::Leave => w.u8(I_LEAVE),
        };
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Intent> {
        let mut r = R(blob);
        let i = match r.u8()? {
            I_ARRIVE => Intent::Arrive { casino: r.u32()?, min: r.u32()?, max: r.u32()?, chips: r.u32()? },
            I_SEAT => Intent::Seat { bet: r.u32()?, chips: r.u32()? },
            I_DEAL => Intent::Deal { chips: r.u32()? },
            I_ACT => Intent::Act { action: action_of(r.u8()?)?, chips: r.u32()? },
            I_LEAVE => Intent::Leave,
            _ => return None,
        };
        r.done().then_some(i)
    }

    /// Whether its numbers are ones a table's game makes (the host's guard drops the
    /// rest): a bet or a limit no more than [`BET_MAX`], the least bet at least 1 and no
    /// more than the most, the chips no more than [`CHIPS_MAX`].
    pub fn in_bounds(&self) -> bool {
        match *self {
            Intent::Arrive { min, max, chips, .. } => (1..=BET_MAX).contains(&min) && (min..=BET_MAX).contains(&max) && chips <= CHIPS_MAX,
            Intent::Seat { bet, chips } => bet <= BET_MAX && chips <= CHIPS_MAX,
            Intent::Deal { chips } | Intent::Act { chips, .. } => chips <= CHIPS_MAX,
            Intent::Leave => true,
        }
    }
}

fn put_cards(w: &mut W, cards: &[Card]) {
    w.u8(cards.len().min(255) as u8);
    for c in cards {
        w.u8(c.0);
    }
}

fn get_cards(r: &mut R, most: usize) -> Option<Vec<Card>> {
    let n = r.u8()? as usize;
    if n > most {
        return None;
    }
    (0..n).map(|_| r.u8().filter(|&c| c < 52).map(Card)).collect()
}

fn put_step(w: &mut W, s: &Step) {
    match s {
        Step::Deal { bet, shuffled, cards } => {
            w.u8(0).u32(*bet).u8(*shuffled as u8);
            for c in cards {
                w.u8(c.0);
            }
        }
        Step::Act { action, cards } => {
            w.u8(1).u8(action_code(*action));
            put_cards(w, cards);
        }
        Step::Settle { dealer_plays, extras } => {
            w.u8(2).u8(*dealer_plays as u8);
            put_cards(w, extras);
        }
    }
}

fn get_step(r: &mut R) -> Option<Step> {
    Some(match r.u8()? {
        0 => {
            let bet = r.u32()?;
            let shuffled = r.u8()? != 0;
            let mut cards = [Card(0); 4];
            for c in &mut cards {
                *c = r.u8().filter(|&c| c < 52).map(Card)?;
            }
            Step::Deal { bet, shuffled, cards }
        }
        1 => Step::Act { action: action_of(r.u8()?)?, cards: get_cards(r, 2)? },
        2 => Step::Settle { dealer_plays: r.u8()? != 0, extras: get_cards(r, MAX_CARDS)? },
        _ => return None,
    })
}

fn mode_code(m: Mode) -> u8 {
    match m {
        Mode::Watching => 0,
        Mode::Seated => 1,
        Mode::Playing => 2,
    }
}

fn phase_code(p: Phase) -> u8 {
    match p {
        Phase::Betting => 0,
        Phase::Playing => 1,
        Phase::Over => 2,
    }
}

impl Tell {
    /// The blob, or `None` past the action's size (a table never makes one: its logs are
    /// bounded, the tests hold the biggest under it).
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = W::default();
        match self {
            Tell::State(v) => {
                w.u8(T_STATE).u32(v.round).u8(phase_code(v.phase)).u8(v.hole_shown as u8).u32(v.casino);
                w.u32(v.rules.min_bet).u32(v.rules.max_bet).f32(v.rules.payout).u8(v.rules.stay_soft17 as u8);
                put_cards(&mut w, &v.dealer);
                w.u8(v.seats.len().min(255) as u8);
                for s in &v.seats {
                    w.u8(s.player).u8(mode_code(s.mode)).u8(s.leaving as u8).u32(s.bet).u32(s.chips);
                    w.u8(s.steps.len().min(255) as u8);
                    for st in &s.steps {
                        put_step(&mut w, st);
                    }
                }
            }
            Tell::Refused { player, why } => {
                w.u8(T_REFUSED).u8(*player).u8(match why {
                    Why::Closed => 0,
                    Why::Full => 1,
                    Why::Chips => 2,
                });
            }
        }
        // A log past the bound would not decode anywhere: never sent.
        let logs_ok = match self {
            Tell::State(v) => v.seats.len() <= MAX_SEATS && v.seats.iter().all(|s| s.steps.len() <= MAX_STEPS),
            Tell::Refused { .. } => true,
        };
        (logs_ok && w.0.len() <= BLOB_MAX).then_some(w.0)
    }

    pub fn decode(blob: &[u8]) -> Option<Tell> {
        let mut r = R(blob);
        let t = match r.u8()? {
            T_STATE => {
                let round = r.u32()?;
                let phase = match r.u8()? {
                    0 => Phase::Betting,
                    1 => Phase::Playing,
                    2 => Phase::Over,
                    _ => return None,
                };
                let hole_shown = r.u8()? != 0;
                let casino = r.u32()?;
                let (min_bet, max_bet, payout, soft) = (r.u32()?, r.u32()?, r.f32()?, r.u8()? != 0);
                if min_bet == 0 || max_bet < min_bet || max_bet > BET_MAX || !(0.0..=10.0).contains(&payout) {
                    return None;
                }
                let rules = Rules { min_bet, max_bet, payout, stay_soft17: soft };
                let dealer = get_cards(&mut r, MAX_CARDS)?;
                let n = r.u8()? as usize;
                if n > MAX_SEATS {
                    return None;
                }
                let mut seats = Vec::with_capacity(n);
                for _ in 0..n {
                    let player = r.u8()?;
                    let mode = match r.u8()? {
                        0 => Mode::Watching,
                        1 => Mode::Seated,
                        2 => Mode::Playing,
                        _ => return None,
                    };
                    let leaving = r.u8()? != 0;
                    let (bet, chips) = (r.u32()?, r.u32()?);
                    let steps_n = r.u8()? as usize;
                    if steps_n > MAX_STEPS {
                        return None;
                    }
                    let steps = (0..steps_n).map(|_| get_step(&mut r)).collect::<Option<Vec<_>>>()?;
                    seats.push(SeatView { player, mode, leaving, bet, chips, steps });
                }
                Tell::State(View { casino, rules, round, phase, hole_shown, dealer, seats })
            }
            T_REFUSED => Tell::Refused {
                player: r.u8()?,
                why: match r.u8()? {
                    0 => Why::Closed,
                    1 => Why::Full,
                    2 => Why::Chips,
                    _ => return None,
                },
            },
            _ => return None,
        };
        r.done().then_some(t)
    }
}

/// Whether a view is not older than the one held: a later round, or the same round no
/// earlier in its phase (a duplicate is the same; a late one of the round before is not).
pub fn not_older(held: &View, new: &View) -> bool {
    (new.round, phase_code(new.phase)) >= (held.round, phase_code(held.phase))
}

/// The tables the host's game keeps (module notes).
#[derive(Default)]
pub struct TableHost {
    tables: BTreeMap<u32, Shared>,
}

/// A seed for a table's shoe: different every time.
fn seed(table: u32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ (u64::from(table) << 17)
}

impl TableHost {
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn table(&self, id: u32) -> Option<&Shared> {
        self.tables.get(&id)
    }

    /// The table's cards that come out next (the test aid).
    pub fn stack(&mut self, id: u32, cards: &[Card]) {
        if let Some(t) = self.tables.get_mut(&id) {
            t.stack(cards);
        }
    }

    /// What `from` asked of `table`, at `now`; `casino` looks a casino up in the host's
    /// data. `Some(why)` when the player is to be told it was turned away. A player is at
    /// one table: arriving at another leaves the first.
    pub fn handle(&mut self, now: f32, from: u8, table: u32, intent: &Intent, casino: &dyn Fn(u32) -> Option<CasinoDef>) -> Option<Why> {
        if !intent.in_bounds() {
            return None;
        }
        match *intent {
            Intent::Arrive { casino: id, min, max, chips } => {
                for (&t, shared) in self.tables.iter_mut() {
                    if t != table {
                        shared.leave(from, now);
                    }
                }
                if !self.tables.contains_key(&table) {
                    if self.tables.len() >= MAX_TABLES {
                        return Some(Why::Full);
                    }
                    let Some(def) = casino(id) else { return Some(Why::Closed) };
                    let rules = Rules { min_bet: min, max_bet: max, payout: def.payout, stay_soft17: def.stay_soft17 };
                    self.tables.insert(table, Shared::new(rules, id, def.decks, def.shuffle_share, ChaCha8Rng::seed_from_u64(seed(table))));
                }
                self.tables.get_mut(&table).and_then(|t| t.arrive(from, chips, now).err()).map(|_| Why::Full)
            }
            Intent::Seat { bet, chips } => {
                if let Some(t) = self.tables.get_mut(&table) {
                    let _ = t.seat(from, bet, chips);
                }
                None
            }
            Intent::Deal { chips } => match self.tables.get_mut(&table).map(|t| t.deal(from, chips, now)) {
                Some(Err(Refusal::Chips)) => Some(Why::Chips),
                _ => None,
            },
            Intent::Act { action, chips } => {
                if let Some(t) = self.tables.get_mut(&table) {
                    let _ = t.act(from, action, chips, now);
                }
                None
            }
            Intent::Leave => {
                if let Some(t) = self.tables.get_mut(&table) {
                    t.leave(from, now);
                }
                None
            }
        }
    }

    /// Seats idle too long stand.
    pub fn tick(&mut self, now: f32) {
        for t in self.tables.values_mut() {
            t.tick(now);
        }
    }

    /// Every player of a table not `present` any more is gone (a dropped link or a
    /// leaver: it left its hands standing).
    pub fn gone(&mut self, present: impl Fn(u8) -> bool, now: f32) {
        for t in self.tables.values_mut() {
            let away: Vec<u8> = t.seats.iter().map(|s| s.player).filter(|&p| !present(p)).collect();
            for p in away {
                t.leave(p, now);
            }
        }
    }

    /// The tables that changed, as every game at them is told; an empty table is let go.
    pub fn tells(&mut self) -> Vec<(u32, View)> {
        let out = self.tables.iter_mut().flat_map(|(&id, t)| t.take_views().into_iter().map(move |v| (id, v))).collect();
        self.tables.retain(|_, t| !t.is_empty());
        out
    }
}

/// What this game's menu holds of the table it is at, the host's tables, and what it
/// asks of the host.
#[derive(Resource, Default)]
pub struct BlackjackNet {
    /// The tables this game keeps, when it hosts.
    pub host: TableHost,
    /// The table the menu is at.
    pub at: Option<u32>,
    /// The table as the host last told it.
    pub view: Option<View>,
    /// The tells not yet followed, in order: two in one frame (the end of a hand and the
    /// next deal) are both played, so no step of this seat's round is skipped.
    pub queue: Vec<View>,
    /// Told this game's player was turned away.
    pub refused: Option<Why>,
    /// Asked of the host, to be sent: table, what.
    pub out: Vec<(u32, Intent)>,
}

impl BlackjackNet {
    /// The menu walks up to a table.
    pub fn arrive(&mut self, table: u32, casino: u32, min: u32, max: u32, chips: u32) {
        self.at = Some(table);
        self.view = None;
        self.queue.clear();
        self.refused = None;
        self.out.push((table, Intent::Arrive { casino, min, max, chips }));
    }

    /// The menu asks the host for something at its table.
    pub fn ask(&mut self, intent: Intent) {
        if let Some(t) = self.at {
            // Only the last bet matters: a run of bet changes is one ask.
            if matches!(intent, Intent::Seat { .. }) {
                self.out.retain(|(tb, i)| !(*tb == t && matches!(i, Intent::Seat { .. })));
            }
            self.out.push((t, intent));
        }
    }

    /// The menu leaves its table.
    pub fn leave(&mut self) {
        self.ask(Intent::Leave);
        self.detach();
    }

    /// Stop following a table whose host has already been told we left.
    pub fn detach(&mut self) {
        self.at = None;
        self.view = None;
        self.queue.clear();
        self.refused = None;
    }

    fn hear(&mut self, table: u32, tell: Tell, me: u8) {
        if self.at != Some(table) {
            return;
        }
        match tell {
            Tell::State(v) => {
                if self.view.as_ref().is_none_or(|held| not_older(held, &v)) {
                    if self.queue.len() >= QUEUE_MAX {
                        self.queue.remove(0);
                    }
                    self.queue.push(v.clone());
                    self.view = Some(v);
                }
            }
            Tell::Refused { player, why } if player == me => self.refused = Some(why),
            Tell::Refused { .. } => {}
        }
    }
}

/// The host's game reads the casino from its own data.
fn casino_of(script: Option<&ScriptState>, id: u32) -> Option<CasinoDef> {
    script?.rt.as_ref()?.game.data.casinos.get(&FormId(id)).cloned()
}

/// Each frame: what the games asked and told ([`Tables::take_actions`]), the host's tables
/// (their seats' idle time, the players gone), and what is to go out.
pub fn pump(real: Res<Time<Real>>, tables: Option<ResMut<Tables>>, mut net: ResMut<BlackjackNet>, script: Option<Res<ScriptState>>) {
    let Some(mut tables) = tables else { return };
    if !tables.on {
        if net.at.is_some() || net.view.is_some() || !net.host.is_empty() || !net.out.is_empty() {
            *net = BlackjackNet::default();
        }
        return;
    }
    let now = real.elapsed_secs();
    let me = tables.me.unwrap_or(0);
    let host = tables.host;
    let lookup = |id: u32| casino_of(script.as_deref(), id);
    for (from, table, blob) in tables.take_actions(game::BLACKJACK) {
        if host {
            // A guest's ask, from a player of the session (the host stamped the sender).
            if from != me && tables.names.contains_key(&from) {
                if let Some(intent) = Intent::decode(&blob) {
                    if let Some(why) = net.host.handle(now, from, table, &intent, &lookup) {
                        tables.send(table, game::BLACKJACK, Tell::Refused { player: from, why }.encode().unwrap_or_default());
                    }
                }
            }
        } else if from == 0 {
            // Only the host speaks for a table.
            if let Some(tell) = Tell::decode(&blob) {
                net.hear(table, tell, me);
            }
        }
    }
    for (table, intent) in std::mem::take(&mut net.out) {
        if host {
            if let Some(why) = net.host.handle(now, me, table, &intent, &lookup) {
                net.hear(table, Tell::Refused { player: me, why }, me);
                tables.send(table, game::BLACKJACK, Tell::Refused { player: me, why }.encode().unwrap_or_default());
            }
        } else {
            tables.send(table, game::BLACKJACK, intent.encode());
        }
    }
    if !host {
        return;
    }
    let names: Vec<u8> = tables.names.keys().copied().collect();
    net.host.gone(|p| names.contains(&p), now);
    net.host.tick(now);
    for (table, view) in net.host.tells() {
        match Tell::State(view.clone()).encode() {
            Some(blob) => tables.send(table, game::BLACKJACK, blob),
            None => warn!("co-op tables: the table {table:08X} is too big to tell"),
        }
        net.hear(table, Tell::State(view), me);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_game::blackjack::shared::{MAX_SWITCHES, TURN_SECONDS};

    fn def() -> CasinoDef {
        CasinoDef { decks: 2, shuffle_share: 0.5, payout: 1.5, stay_soft17: true, ..Default::default() }
    }

    fn lookup(id: u32) -> Option<CasinoDef> {
        (id == 7).then(def)
    }

    fn cards(s: &str) -> Vec<Card> {
        s.split_whitespace().map(|c| Card::parse(c).unwrap()).collect()
    }

    const T: u32 = 0x1234;
    /// Two seats' hands dealt (17 and 15 against 13), the dealer then drawing a 5.
    const DEAL: &str = "10h 9c 8h 7s 6d 5c 5h 9d";

    fn arrive(chips: u32) -> Intent {
        Intent::Arrive { casino: 7, min: 5, max: 100, chips }
    }

    #[test]
    fn every_intent_round_trips_and_nothing_else_parses() {
        for i in [arrive(50), Intent::Seat { bet: 10, chips: 20 }, Intent::Deal { chips: 3 }, Intent::Act { action: Action::Surrender, chips: 0 }, Intent::Leave] {
            assert_eq!(Intent::decode(&i.encode()), Some(i), "{i:?}");
        }
        assert_eq!(Intent::decode(&[]), None);
        assert_eq!(Intent::decode(&[99]), None);
        assert_eq!(Intent::decode(&[I_ACT, 9, 0, 0, 0, 0]), None, "no such action");
        let mut long = Intent::Leave.encode();
        long.push(0);
        assert_eq!(Intent::decode(&long), None, "trailing bytes");
        let mut short = Intent::Deal { chips: 1 }.encode();
        short.pop();
        assert_eq!(Intent::decode(&short), None);
    }

    #[test]
    fn an_intents_numbers_are_bounded() {
        assert!(arrive(50).in_bounds());
        assert!(!Intent::Arrive { casino: 7, min: 0, max: 100, chips: 1 }.in_bounds(), "a least bet of nothing");
        assert!(!Intent::Arrive { casino: 7, min: 50, max: 10, chips: 1 }.in_bounds(), "least above most");
        assert!(!Intent::Arrive { casino: 7, min: 1, max: BET_MAX + 1, chips: 1 }.in_bounds());
        assert!(!Intent::Seat { bet: u32::MAX, chips: 1 }.in_bounds());
        assert!(!Intent::Deal { chips: CHIPS_MAX + 1 }.in_bounds());
        assert!(Intent::Act { action: Action::Hit, chips: CHIPS_MAX }.in_bounds());
    }

    fn played_view() -> View {
        let mut t = Shared::new(Rules { min_bet: 5, max_bet: 100, payout: 1.5, stay_soft17: false }, 7, 2, 0.5, ChaCha8Rng::seed_from_u64(1));
        t.arrive(0, 500, 0.0).unwrap();
        t.arrive(1, 300, 0.0).unwrap();
        t.arrive(2, 4, 0.0).unwrap();
        t.stack(&cards("8h 9c 10d 8s 3c 5c 3d 10c 4d 6s Kh"));
        t.deal(0, 500, 0.0).unwrap();
        t.act(0, Action::Split, 495, 1.0).unwrap();
        t.act(1, Action::Double, 295, 1.0).unwrap();
        t.view()
    }

    #[test]
    fn the_table_round_trips_and_its_followers_play_the_same_hands() {
        let v = played_view();
        let blob = Tell::State(v.clone()).encode().unwrap();
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v.clone())));
        for why in [Why::Closed, Why::Full, Why::Chips] {
            let t = Tell::Refused { player: 3, why };
            assert_eq!(Tell::decode(&t.encode().unwrap()), Some(t));
        }
        // Cut anywhere, a blob is never a table.
        for n in 0..blob.len() {
            assert_eq!(Tell::decode(&blob[..n]), None, "cut at {n}");
        }
    }

    #[test]
    fn the_biggest_table_fits_the_blob() {
        // Six seats, each at the log's bound: a deal, as many choices as the log holds
        // (the most cards a choice takes), the settling; the dealer at its most cards.
        let step_act = |n: usize| Step::Act { action: Action::Split, cards: vec![Card(1); n] };
        let mut steps = vec![Step::Deal { bet: u32::MAX, shuffled: true, cards: [Card(0); 4] }];
        steps.extend((0..MAX_STEPS - 2).map(|_| step_act(2)));
        steps.push(Step::Settle { dealer_plays: true, extras: vec![Card(2); MAX_CARDS] });
        assert_eq!(steps.len(), MAX_STEPS);
        let seat = |p| SeatView { player: p, mode: Mode::Playing, leaving: true, bet: u32::MAX, chips: u32::MAX, steps: steps.clone() };
        let v = View { casino: u32::MAX, rules: Rules { min_bet: 1, max_bet: BET_MAX, payout: 1.5, stay_soft17: true }, round: u32::MAX, phase: Phase::Over, hole_shown: true, dealer: vec![Card(3); MAX_CARDS], seats: (0..MAX_SEATS as u8).map(seat).collect() };
        let blob = Tell::State(v.clone()).encode().expect("six full seats fit under the blob limit");
        assert!(blob.len() <= BLOB_MAX, "{}", blob.len());
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v)));
        eprintln!("the biggest table is {} of {BLOB_MAX} bytes", blob.len());
    }

    #[test]
    fn a_seat_that_switches_as_often_as_it_may_still_fits_every_bound() {
        let mut t = Shared::new(Rules { min_bet: 5, max_bet: 100, payout: 1.5, stay_soft17: false }, 7, 2, 0.5, ChaCha8Rng::seed_from_u64(1));
        t.arrive(0, 5000, 0.0).unwrap();
        t.stack(&cards("8h 10d 8s 5c 2c 2d"));
        t.deal(0, 5000, 0.0).unwrap();
        t.act(0, Action::Split, 4995, 0.0).unwrap();
        let mut n = 0;
        while t.act(0, Action::Switch, 4990, 0.0).is_ok() {
            n += 1;
            assert!(n <= MAX_SWITCHES);
        }
        // Then every hit the hands may take, and the stands.
        while t.act(0, Action::Hit, 4990, 0.0).is_ok() {}
        while t.phase == Phase::Playing {
            t.act(0, Action::Stay, 4990, 0.0).unwrap();
        }
        let v = t.view();
        assert!(v.seats[0].steps.len() <= MAX_STEPS, "{}", v.seats[0].steps.len());
        let blob = Tell::State(v.clone()).encode().expect("a table with the most a seat can do is told");
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v)));
        // A log past the bound is never sent (nobody could read it).
        let mut big = t.view();
        big.seats[0].steps = vec![Step::Act { action: Action::Stay, cards: vec![] }; MAX_STEPS + 1];
        assert_eq!(Tell::State(big).encode(), None);
    }

    #[test]
    fn a_hostile_blob_is_not_a_table() {
        let good = Tell::State(played_view()).encode().unwrap();
        // A card past the deck, a count past the seats, a phase that is none.
        let mut bad = good.clone();
        let dealer_at = 1 + 4 + 1 + 1 + 4 + 4 + 4 + 4 + 1 + 1; // the first dealer card (after its count)
        bad[dealer_at] = 52;
        assert_eq!(Tell::decode(&bad), None, "card 52");
        let mut bad = good.clone();
        bad[5] = 9;
        assert_eq!(Tell::decode(&bad), None, "phase 9");
        // An f32 payout that is not a number.
        let mut bad = good;
        let payout_at = 1 + 4 + 1 + 1 + 4 + 4 + 4;
        bad[payout_at..payout_at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(Tell::decode(&bad), None, "NaN payout");
    }

    #[test]
    fn the_host_creates_a_table_from_the_casino_and_turns_back_an_unknown_one() {
        let mut h = TableHost::default();
        assert_eq!(h.handle(0.0, 1, T, &Intent::Arrive { casino: 99, min: 5, max: 100, chips: 10 }, &lookup), Some(Why::Closed), "no table is made for an unknown casino");
        assert!(h.is_empty());
        assert_eq!(h.handle(0.0, 1, T, &arrive(10), &lookup), None);
        let t = h.table(T).unwrap();
        assert_eq!((t.rules.min_bet, t.rules.max_bet, t.rules.payout, t.rules.stay_soft17, t.casino), (5, 100, 1.5, true, 7));
        assert_eq!(h.handle(0.0, 1, T, &Intent::Arrive { casino: 7, min: 0, max: 0, chips: 1 }, &lookup), None, "out of bounds: ignored");
        assert_eq!(h.table(T).unwrap().seats.len(), 1);
    }

    #[test]
    fn a_player_is_at_one_table_and_an_emptied_table_is_let_go() {
        let mut h = TableHost::default();
        h.handle(0.0, 1, 100, &arrive(10), &lookup);
        h.handle(0.0, 1, 200, &arrive(10), &lookup);
        assert!(h.table(100).unwrap().is_empty(), "arriving elsewhere got up from the first");
        assert_eq!(h.table(200).unwrap().seats.len(), 1);
        let told = h.tells();
        assert!(told.iter().any(|(id, _)| *id == 200));
        assert!(h.table(100).is_none(), "an empty table is dropped");
        assert!(h.tells().is_empty(), "nothing changed since");
    }

    #[test]
    fn too_many_tables_are_refused() {
        let mut h = TableHost::default();
        for i in 0..MAX_TABLES as u32 {
            h.tables.insert(i, Shared::new(Rules { min_bet: 1, max_bet: 2, payout: 1.5, stay_soft17: false }, 7, 1, 0.5, ChaCha8Rng::seed_from_u64(0)));
        }
        assert_eq!(h.handle(0.0, 1, 999, &arrive(10), &lookup), Some(Why::Full));
        assert!(h.table(999).is_none());
        // A table already there is still joined.
        assert_eq!(h.handle(0.0, 1, 3, &arrive(10), &lookup), None);
        assert_eq!(h.table(3).unwrap().seats.len(), 1);
    }

    #[test]
    fn a_hand_nobody_can_cover_is_refused_to_its_starter() {
        let mut h = TableHost::default();
        h.handle(0.0, 1, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 2 }, &lookup);
        assert_eq!(h.handle(0.0, 1, T, &Intent::Deal { chips: 2 }, &lookup), Some(Why::Chips));
    }

    #[test]
    fn a_stranger_cannot_play_a_table_it_never_arrived_at() {
        let mut h = TableHost::default();
        h.handle(0.0, 1, T, &arrive(100), &lookup);
        h.handle(0.0, 1, T, &Intent::Deal { chips: 100 }, &lookup);
        h.tells();
        let before = h.table(T).unwrap().view();
        for i in [Intent::Act { action: Action::Stay, chips: 90 }, Intent::Deal { chips: 100 }, Intent::Seat { bet: 5, chips: 100 }, Intent::Leave] {
            assert_eq!(h.handle(1.0, 4, T, &i, &lookup), None);
        }
        assert_eq!(h.handle(1.0, 4, 0xBEEF, &Intent::Deal { chips: 5 }, &lookup), None, "no such table");
        assert_eq!(h.table(T).unwrap().view(), before);
        assert!(h.tells().is_empty(), "nothing changed");
    }

    #[test]
    fn a_dropped_player_is_got_up_and_its_hand_played_out() {
        let mut h = TableHost::default();
        h.handle(0.0, 0, T, &arrive(100), &lookup);
        h.handle(0.0, 1, T, &arrive(100), &lookup);
        h.stack(T, &cards("10h 9c 8h 7s 6d 5c 5h 9d"));
        h.handle(0.0, 0, T, &Intent::Deal { chips: 100 }, &lookup);
        h.handle(1.0, 0, T, &Intent::Act { action: Action::Stay, chips: 95 }, &lookup);
        assert_eq!(h.table(T).unwrap().phase, Phase::Playing);
        h.gone(|p| p == 0, 2.0);
        assert_eq!(h.table(T).unwrap().phase, Phase::Over, "the dropped player's hand stood, the hand finished");
        assert!(h.table(T).unwrap().seat_of(1).is_none());
        h.tick(2.0 + TURN_SECONDS * 2.0);
    }

    // ---- the systems: a host's game and a guest's game, the link between them stepped by
    // hand so a message can come at any moment ------------------------------------------

    struct Game {
        app: App,
    }

    impl Game {
        fn new(host: bool, me: u8) -> Game {
            let mut app = App::new();
            let script = ScriptState::over_plugins_with(&[], |d| {
                d.casinos.insert(FormId(7), def());
            });
            let mut t = Tables { on: true, me: Some(me), host, ..Default::default() };
            for p in 0..3u8 {
                t.names.insert(p, format!("P{p}"));
            }
            app.init_resource::<Time<Real>>().insert_resource(t).init_resource::<BlackjackNet>().insert_resource(script).add_systems(Update, pump);
            Game { app }
        }

        fn frame(&mut self) {
            self.app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(100));
            self.app.update();
        }

        fn net(&mut self) -> Mut<'_, BlackjackNet> {
            self.app.world_mut().resource_mut::<BlackjackNet>()
        }

        fn tables(&mut self) -> Mut<'_, Tables> {
            self.app.world_mut().resource_mut::<Tables>()
        }

        /// The actions this game sent, taken: table, blob (game checked).
        fn sent(&mut self) -> Vec<(u32, Vec<u8>)> {
            std::mem::take(&mut self.tables().actions_out).into_iter().inspect(|(_, g, _)| assert_eq!(*g, game::BLACKJACK)).map(|(t, _, b)| (t, b)).collect()
        }

        fn hear(&mut self, from: u8, sent: Vec<(u32, Vec<u8>)>) {
            for (t, b) in sent {
                self.tables().actions_in.push((from, t, game::BLACKJACK, b));
            }
        }

        fn view(&mut self) -> Option<View> {
            self.net().view.clone()
        }
    }

    /// One frame of each game, the host's asked and the guest's told in between.
    fn link(host: &mut Game, guests: &mut [(u8, &mut Game)]) {
        for (id, g) in guests.iter_mut() {
            g.frame();
            let sent = g.sent();
            host.hear(*id, sent);
        }
        host.frame();
        let told = host.sent();
        for (_, g) in guests.iter_mut() {
            g.hear(0, told.clone());
            g.frame();
        }
    }

    #[test]
    fn a_guest_walks_up_watches_and_is_dealt_in_by_the_hosts_hand() {
        let (mut host, mut guest) = (Game::new(true, 0), Game::new(false, 1));
        // The host's player walks up (its menu), then the guest asks; the host tells it.
        host.net().arrive(T, 7, 5, 100, 300);
        link(&mut host, &mut [(1, &mut guest)]);
        guest.net().arrive(T, 7, 5, 100, 200);
        link(&mut host, &mut [(1, &mut guest)]);
        let v = guest.view().expect("told the table");
        assert_eq!(v.seat(1).map(|s| s.mode), Some(Mode::Watching), "watching, nothing joined");
        assert!(v.seat(1).unwrap().steps.is_empty());
        // The host's player starts the hand; the cards are stacked (a test aid).
        host.net().host.stack(T, &cards(DEAL));
        host.net().ask(Intent::Deal { chips: 300 });
        link(&mut host, &mut [(1, &mut guest)]);
        let (hv, gv) = (host.view().unwrap(), guest.view().unwrap());
        assert_eq!(hv, gv, "one table, told to both: the same cards and the same bets");
        assert_eq!(gv.seat(1).unwrap().mode, Mode::Playing, "the guest was dealt in by the host's start");
        assert_eq!(gv.seat(0).unwrap().mode, Mode::Playing);
        assert_eq!(gv.round, 1);
        // Both stand, in either order, the guest's ask arriving a frame after the host's.
        host.net().ask(Intent::Act { action: Action::Stay, chips: 295 });
        link(&mut host, &mut [(1, &mut guest)]);
        assert_eq!(guest.view().unwrap().phase, Phase::Playing, "still waiting for the guest");
        guest.net().ask(Intent::Act { action: Action::Stay, chips: 195 });
        link(&mut host, &mut [(1, &mut guest)]);
        assert_eq!(guest.view().unwrap().phase, Phase::Over);
        assert_eq!(host.view().unwrap(), guest.view().unwrap(), "the same result to every viewer");
    }

    #[test]
    fn only_the_host_speaks_for_a_table() {
        let (mut host, mut guest) = (Game::new(true, 0), Game::new(false, 1));
        host.net().arrive(T, 7, 5, 100, 300);
        link(&mut host, &mut [(1, &mut guest)]);
        guest.net().arrive(T, 7, 5, 100, 200);
        link(&mut host, &mut [(1, &mut guest)]);
        let held = guest.view().unwrap();
        // Another guest's message, relayed to this guest with its stamp, is no table.
        let mut forged = held.clone();
        forged.round = 99;
        forged.seats[0].chips = 1_000_000;
        guest.hear(2, vec![(T, Tell::State(forged.clone()).encode().unwrap())]);
        guest.frame();
        assert_eq!(guest.view().unwrap(), held, "a guest's State is ignored");
        // And a guest's ask reaching another guest does nothing there.
        let ask = Intent::Deal { chips: 1 }.encode();
        guest.hear(2, vec![(T, ask)]);
        guest.frame();
        assert!(guest.sent().is_empty());
        // A host-side game also ignores a State from a guest, and an ask from no player.
        host.hear(1, vec![(T, Tell::State(forged).encode().unwrap())]);
        host.hear(9, vec![(T, Intent::Deal { chips: 50 }.encode())]);
        host.frame();
        assert_eq!(host.net().host.table(T).unwrap().round, 0, "no hand was started by a stranger");
    }

    #[test]
    fn late_and_duplicate_tells_leave_the_view_as_it_was() {
        let (mut host, mut guest) = (Game::new(true, 0), Game::new(false, 1));
        guest.net().arrive(T, 7, 5, 100, 200);
        host.net().arrive(T, 7, 5, 100, 200);
        link(&mut host, &mut [(1, &mut guest)]);
        host.net().host.stack(T, &cards(DEAL));
        guest.net().ask(Intent::Deal { chips: 200 });
        link(&mut host, &mut [(1, &mut guest)]);
        let playing = guest.view().unwrap();
        assert_eq!(playing.round, 1);
        // A duplicate of the same state, then the older state from before the deal.
        let blob = Tell::State(playing.clone()).encode().unwrap();
        let old = View { round: 0, phase: Phase::Betting, seats: vec![], dealer: vec![], ..playing.clone() };
        guest.hear(0, vec![(T, blob.clone()), (T, blob), (T, Tell::State(old).encode().unwrap())]);
        guest.frame();
        assert_eq!(guest.view().unwrap(), playing);
        // A tell of a table the guest is not at is not kept.
        guest.hear(0, vec![(0x9999, Tell::State(playing.clone()).encode().unwrap())]);
        guest.frame();
        assert_eq!(guest.view().unwrap(), playing);
        // Garbage is nothing.
        guest.hear(0, vec![(T, vec![16, 1, 2, 3]), (T, vec![])]);
        guest.frame();
        assert_eq!(guest.view().unwrap(), playing);
    }

    #[test]
    fn a_guest_that_leaves_the_session_is_got_up_and_the_rest_play_on() {
        let (mut host, mut g1, mut g2) = (Game::new(true, 0), Game::new(false, 1), Game::new(false, 2));
        for g in [&mut g1, &mut g2] {
            g.net().arrive(T, 7, 5, 100, 200);
        }
        host.net().arrive(T, 7, 5, 100, 200);
        link(&mut host, &mut [(1, &mut g1), (2, &mut g2)]);
        host.net().host.stack(T, &cards("10h 9c 7d 8h 7s 6d 3h 5c 5h 9d"));
        g1.net().ask(Intent::Deal { chips: 200 });
        link(&mut host, &mut [(1, &mut g1), (2, &mut g2)]);
        assert_eq!(g2.view().unwrap().seats.len(), 3);
        // Player 2's link drops: it is no longer in the session.
        host.tables().names.remove(&2);
        link(&mut host, &mut [(1, &mut g1)]);
        let v = g1.view().unwrap();
        assert!(v.seat(2).is_none() || v.seat(2).is_some_and(|s| s.leaving), "got up (or standing out the hand)");
        // The others finish the hand.
        host.net().ask(Intent::Act { action: Action::Stay, chips: 195 });
        g1.net().ask(Intent::Act { action: Action::Stay, chips: 195 });
        link(&mut host, &mut [(1, &mut g1)]);
        let v = g1.view().unwrap();
        assert_eq!(v.phase, Phase::Over);
        assert!(v.seat(2).is_none(), "gone with the round");
        assert_eq!(v.seats.len(), 2);
    }

    #[test]
    fn an_unknown_casino_tells_the_guest_it_was_turned_away() {
        let (mut host, mut guest) = (Game::new(true, 0), Game::new(false, 1));
        guest.net().arrive(T, 99, 5, 100, 200);
        link(&mut host, &mut [(1, &mut guest)]);
        assert_eq!(guest.net().refused, Some(Why::Closed));
        assert!(guest.view().is_none());
        // A hand nobody can cover.
        guest.net().arrive(T, 7, 5, 100, 1);
        link(&mut host, &mut [(1, &mut guest)]);
        guest.net().ask(Intent::Deal { chips: 1 });
        link(&mut host, &mut [(1, &mut guest)]);
        assert_eq!(guest.net().refused, Some(Why::Chips));
    }

    #[test]
    fn a_session_that_ends_clears_the_table_everywhere() {
        let (mut host, mut guest) = (Game::new(true, 0), Game::new(false, 1));
        guest.net().arrive(T, 7, 5, 100, 200);
        host.net().arrive(T, 7, 5, 100, 200);
        link(&mut host, &mut [(1, &mut guest)]);
        assert!(guest.view().is_some() && !host.net().host.is_empty());
        for g in [&mut host, &mut guest] {
            g.tables().on = false;
            g.frame();
            assert!(g.view().is_none() && g.net().at.is_none() && g.net().host.is_empty() && g.net().out.is_empty());
        }
    }

    #[test]
    fn an_idle_guest_is_stood_for_by_the_host() {
        let (mut host, mut guest) = (Game::new(true, 0), Game::new(false, 1));
        guest.net().arrive(T, 7, 5, 100, 200);
        host.net().arrive(T, 7, 5, 100, 200);
        link(&mut host, &mut [(1, &mut guest)]);
        host.net().host.stack(T, &cards(DEAL));
        host.net().ask(Intent::Deal { chips: 200 });
        link(&mut host, &mut [(1, &mut guest)]);
        host.net().ask(Intent::Act { action: Action::Stay, chips: 195 });
        link(&mut host, &mut [(1, &mut guest)]);
        assert_eq!(guest.view().unwrap().phase, Phase::Playing);
        // The guest says nothing for the whole turn.
        host.app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(TURN_SECONDS + 1.0));
        link(&mut host, &mut [(1, &mut guest)]);
        assert_eq!(guest.view().unwrap().phase, Phase::Over, "the table stood for it");
    }
}
