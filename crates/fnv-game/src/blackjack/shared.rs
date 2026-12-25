//! A blackjack table several players share, against one dealer (docs/spec-notes/
//! coop-shared-tables.md). The host's game owns it ([`Shared`]): the shoe, the dealer's
//! cards and every seat. A seat is played on a [`Table`] of its own whose every card is
//! stacked from the shared shoe, so the seat plays exactly as the single table does; what
//! each seat's table took and the choices that took them are its log of [`Step`]s, from
//! which any game plays the same round on a table of its own ([`apply_step`]), with its
//! own menu, chips and earnings. The host decides every card; the others only follow.
//!
//! - **Being at a table** ([`Shared::arrive`]) is watching: the cards, bets and chips of
//!   every seat, nothing joined ([`Mode::Watching`]). Between hands a player sits
//!   ([`Shared::seat`], with a bet); anyone present starting a hand ([`Shared::deal`])
//!   deals in every player at the table who can cover the minimum bet, seated or not
//!   [design]. A player who arrives during a hand watches it and is dealt in by the next
//!   [`Shared::deal`], with no second prompt.
//! - **Playing.** The seats play at once, each on its own pace ([`Shared::act`]); every
//!   choice takes its cards from the one shoe as it is made. A seat whose hands are done
//!   waits ([`Table::waiting`]); when every seat is done the dealer draws once, the same
//!   cards for all, and each seat is settled against them ([`Shared::dealer_turn`]).
//! - **Leaving** ([`Shared::leave`]) is at once between hands; during one the seat stays
//!   on every hand (its undecided hands stand) and goes when the round is over, so the
//!   rest play on. A seat idle too long stands ([`TURN_SECONDS`]).
//!
//! The chips are each player's own: the table reads the chips a player says it carries
//! (to refuse a bet or a double it could not cover) and never moves them; each game takes
//! the bet from its own player and pays its own hands.
//!
//! [design: the multi-seat rules are NVForever's; one seat is the single table exactly.]

use super::{dealer_stands, Action, Card, Event, Phase, Refusal, Rules, Shoe, Table, MAX_CARDS};
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;

/// The most players at one table: the host and its guests.
pub const MAX_SEATS: usize = 6;
/// The most steps a seat's log of one round holds: a deal, the choices (the extra
/// switches are refused past this), the settling.
pub const MAX_STEPS: usize = 24;
/// The most times a seat may switch hands in a round [design].
pub const MAX_SWITCHES: usize = 4;
/// Seconds a seat may sit on its choice before the table stands for it [design].
pub const TURN_SECONDS: f32 = 45.0;

/// Where a player is at the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Present: sees the table, not in the game.
    Watching,
    /// Sat, with a bet, for the next hand.
    Seated,
    /// Dealt into the round under way.
    Playing,
}

/// One step of a seat's round: what its table is told to do, with the cards from the
/// shoe it takes (the first of them is the first drawn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The deal: the bet, whether the shoe was shuffled first, and the four cards (the
    /// seat's first, the dealer's up card, the seat's second, the dealer's hole card).
    Deal { bet: u32, shuffled: bool, cards: [Card; 4] },
    /// A choice, with the cards it takes (a hit and a double one, a split two).
    Act { action: Action, cards: Vec<Card> },
    /// The dealer's turn: whether the dealer draws and the cards it draws.
    Settle { dealer_plays: bool, extras: Vec<Card> },
}

/// A player's place at the table.
#[derive(Debug, Clone)]
pub struct Seat {
    pub player: u8,
    pub mode: Mode,
    pub bet: u32,
    /// The chips the player carries, beyond those staked, as its game said last.
    pub chips: u32,
    /// This round's steps (empty when not dealt in).
    pub log: Vec<Step>,
    pub table: Table,
    /// Asked to leave during a round.
    pub leaving: bool,
    /// When the seat last moved (the table's seconds).
    pub moved: f32,
}

impl Seat {
    /// The hands are done and the dealer's turn is awaited.
    pub fn waiting(&self) -> bool {
        self.mode == Mode::Playing && self.table.waiting
    }
}

/// The table, as the host's game holds it.
#[derive(Debug, Clone)]
pub struct Shared {
    /// The casino's record the table belongs to.
    pub casino: u32,
    pub rules: Rules,
    shoe: Shoe,
    rng: ChaCha8Rng,
    pub phase: Phase,
    pub round: u32,
    pub dealer: Vec<Card>,
    pub hole_shown: bool,
    pub seats: Vec<Seat>,
    /// Settlements that must be told before the updated roster or the next deal.
    settlements: Vec<View>,
    /// The state changed since [`Shared::take_dirty`].
    dirty: bool,
}

/// What the others are told of a seat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatView {
    pub player: u8,
    pub mode: Mode,
    pub leaving: bool,
    pub bet: u32,
    pub chips: u32,
    pub steps: Vec<Step>,
}

/// What every game at the table is told: the whole table as the host holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub casino: u32,
    pub rules: Rules,
    pub round: u32,
    pub phase: Phase,
    pub hole_shown: bool,
    pub dealer: Vec<Card>,
    pub seats: Vec<SeatView>,
}

impl View {
    pub fn seat(&self, player: u8) -> Option<&SeatView> {
        self.seats.iter().find(|s| s.player == player)
    }
}

impl SeatView {
    /// The seat's hands as its log leaves them: its table played from the steps.
    pub fn table(&self, rules: Rules) -> Table {
        let mut t = seat_table(rules);
        for step in &self.steps {
            let _ = apply_step(&mut t, step);
        }
        t
    }
}

/// A table for one seat: its cards come from the stack, never its own shoe.
pub fn seat_table(rules: Rules) -> Table {
    let mut t = Table::new(rules, 1, 0.0, ChaCha8Rng::seed_from_u64(0));
    t.hold_dealer = true;
    t
}

/// Play `step` on a seat's table: the same calls the host made, with the cards it took.
/// The table never refuses for chips (the host already judged the choice by them).
pub fn apply_step(t: &mut Table, step: &Step) -> Result<Vec<Event>, Refusal> {
    t.hold_dealer = true;
    let r = match step {
        Step::Deal { bet, cards, .. } => {
            t.stack(cards);
            t.deal(*bet, u32::MAX)
        }
        Step::Act { action, cards } => {
            t.stack(cards);
            t.act(*action, u32::MAX)
        }
        Step::Settle { dealer_plays, extras } => {
            t.stack(extras);
            t.settle(*dealer_plays)
        }
    };
    // Cards stacked and not drawn (a refused step) must not reach the next one.
    t.clear_stack();
    r
}

impl Shared {
    pub fn new(rules: Rules, casino: u32, decks: u32, share: f32, mut rng: ChaCha8Rng) -> Shared {
        let shoe = Shoe::new(decks, share, &mut rng);
        Shared { casino, rules, shoe, rng, phase: Phase::Betting, round: 0, dealer: Vec::new(), hole_shown: false, seats: Vec::new(), settlements: Vec::new(), dirty: true }
    }

    pub fn seat_of(&self, player: u8) -> Option<&Seat> {
        self.seats.iter().find(|s| s.player == player)
    }

    fn seat_mut(&mut self, player: u8) -> Option<&mut Seat> {
        self.seats.iter_mut().find(|s| s.player == player)
    }

    /// Whether anyone is at the table.
    pub fn is_empty(&self) -> bool {
        self.seats.is_empty()
    }

    /// Whether the state changed since the last call (the table is told then).
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// `player` walks up: watching, whatever is on. Told again, it only updates its chips.
    pub fn arrive(&mut self, player: u8, chips: u32, now: f32) -> Result<(), Refusal> {
        self.dirty = true;
        if let Some(s) = self.seat_mut(player) {
            s.chips = chips;
            // Back at the table in the hand it got up from: its hands are stood, the seat stays.
            s.leaving = false;
            return Ok(());
        }
        if self.seats.len() >= MAX_SEATS {
            return Err(Refusal::NotNow);
        }
        let table = seat_table(self.rules);
        self.seats.push(Seat { player, mode: Mode::Watching, bet: self.rules.min_bet, chips, log: Vec::new(), table, leaving: false, moved: now });
        Ok(())
    }

    /// `player` gets up: at once between hands (or when only watching); during a round its
    /// hands stay (what it has not decided stands) and the seat goes with the round.
    pub fn leave(&mut self, player: u8, now: f32) {
        let Some(i) = self.seats.iter().position(|s| s.player == player) else { return };
        self.dirty = true;
        if self.phase != Phase::Playing || self.seats[i].mode != Mode::Playing {
            self.seats.remove(i);
            return;
        }
        self.seats[i].leaving = true;
        self.stand(i, now);
        self.advance();
    }

    /// `player` sits for the next hand with `bet` (`chips` carried): between hands only.
    pub fn seat(&mut self, player: u8, bet: u32, chips: u32) -> Result<(), Refusal> {
        if self.phase == Phase::Playing {
            return Err(Refusal::NotNow);
        }
        let rules = self.rules;
        let seat = self.seat_mut(player).ok_or(Refusal::NotNow)?;
        if bet < rules.min_bet || bet > rules.max_bet {
            return Err(Refusal::Limits);
        }
        if bet > chips {
            return Err(Refusal::Chips);
        }
        seat.bet = bet;
        seat.chips = chips;
        seat.mode = Mode::Seated;
        self.dirty = true;
        Ok(())
    }

    fn draw(&mut self) -> Card {
        self.shoe.draw(&mut self.rng)
    }

    /// `by`, at the table between hands, starts a hand: every player present who can
    /// cover the least bet is dealt in, at the bet it sat with or else its last.
    pub fn deal(&mut self, by: u8, chips: u32, now: f32) -> Result<(), Refusal> {
        if self.phase == Phase::Playing {
            return Err(Refusal::NotNow);
        }
        self.seat_mut(by).ok_or(Refusal::NotNow)?.chips = chips;
        let (min, max) = (self.rules.min_bet, self.rules.max_bet);
        let dealt: Vec<usize> = (0..self.seats.len()).filter(|&i| self.seats[i].chips >= min).collect();
        if dealt.is_empty() {
            return Err(Refusal::Chips);
        }
        let shuffled = self.shoe.due();
        if shuffled {
            self.shoe.shuffle(&mut self.rng);
        }
        self.round += 1;
        self.phase = Phase::Playing;
        self.hole_shown = false;
        self.dirty = true;
        let first: Vec<Card> = dealt.iter().map(|_| self.draw()).collect();
        let up = self.draw();
        let second: Vec<Card> = dealt.iter().map(|_| self.draw()).collect();
        let hole = self.draw();
        self.dealer = vec![up, hole];
        for s in &mut self.seats {
            s.log.clear();
            s.leaving = false;
            if s.mode == Mode::Playing {
                s.mode = Mode::Seated;
            }
        }
        for (n, &i) in dealt.iter().enumerate() {
            let s = &mut self.seats[i];
            let bet = s.bet.clamp(min, max).min(s.chips);
            let step = Step::Deal { bet, shuffled, cards: [first[n], up, second[n], hole] };
            // The seat's table is told as every game's will be.
            s.table = seat_table(self.rules);
            let _ = apply_step(&mut s.table, &step);
            s.log.push(step);
            s.mode = Mode::Playing;
            s.bet = bet;
            s.chips -= bet;
            s.moved = now;
        }
        self.advance();
        Ok(())
    }

    /// `player`'s choice, `chips` the chips it carries beyond those staked.
    pub fn act(&mut self, player: u8, action: Action, chips: u32, now: f32) -> Result<(), Refusal> {
        if self.phase != Phase::Playing {
            return Err(Refusal::NotNow);
        }
        let i = self.seats.iter().position(|s| s.player == player).ok_or(Refusal::NotNow)?;
        let s = &self.seats[i];
        if s.mode != Mode::Playing || s.leaving {
            return Err(Refusal::NotNow);
        }
        // A switch could go on for ever: a few a round (the log is bounded by them: a deal,
        // a split, [`MAX_SWITCHES`] switches, at most 5 hits and a stay for each of two
        // hands, the settling, under [`MAX_STEPS`]).
        if action == Action::Switch && s.log.iter().filter(|st| matches!(st, Step::Act { action: Action::Switch, .. })).count() >= MAX_SWITCHES {
            return Err(Refusal::NotNow);
        }
        let legal = s.table.legal(chips);
        if !legal.allows(action) {
            let short = matches!(action, Action::Double | Action::Split) && !s.table.waiting && s.table.hands.get(s.table.active).is_some_and(|h| chips < h.bet);
            return Err(if short { Refusal::Chips } else { Refusal::NotNow });
        }
        self.take_step(i, action, chips, now);
        self.advance();
        Ok(())
    }

    /// Run a choice already judged legal on seat `i`, with its cards from the shoe.
    fn take_step(&mut self, i: usize, action: Action, chips: u32, now: f32) {
        let n = match action {
            Action::Hit | Action::Double => 1,
            Action::Split => 2,
            Action::Stay | Action::Switch | Action::Surrender => 0,
        };
        let cards: Vec<Card> = (0..n).map(|_| self.draw()).collect();
        let step = Step::Act { action, cards };
        let s = &mut self.seats[i];
        let staked = s.table.staked();
        let _ = apply_step(&mut s.table, &step);
        // The chips a double or a split took from the player.
        s.chips = chips.saturating_sub(s.table.staked().saturating_sub(staked));
        s.log.push(step);
        s.moved = now;
        self.dirty = true;
    }

    /// Stand on every hand seat `i` has not decided (it left, or took too long).
    fn stand(&mut self, i: usize, now: f32) {
        // At most two hands, each stood once; the bound keeps a fault from looping.
        for _ in 0..4 {
            let s = &self.seats[i];
            if s.table.waiting || !s.table.legal(s.chips).stay {
                break;
            }
            let chips = s.chips;
            self.take_step(i, Action::Stay, chips, now);
        }
    }

    /// Stand for the seats idle too long (`now`, the table's seconds); whether any did.
    pub fn tick(&mut self, now: f32) -> bool {
        if self.phase != Phase::Playing {
            return false;
        }
        let late: Vec<usize> = (0..self.seats.len()).filter(|&i| self.seats[i].mode == Mode::Playing && !self.seats[i].table.waiting && now - self.seats[i].moved > TURN_SECONDS).collect();
        for &i in &late {
            self.stand(i, now);
        }
        if !late.is_empty() {
            self.advance();
        }
        !late.is_empty()
    }

    /// The dealer's turn once every seat dealt in is done.
    fn advance(&mut self) {
        if self.phase != Phase::Playing {
            return;
        }
        let playing = || self.seats.iter().filter(|s| s.mode == Mode::Playing);
        if playing().next().is_some() && playing().all(|s| s.table.waiting) {
            self.dealer_turn();
        }
    }

    /// The dealer draws once, the same cards for every seat, and each seat is settled.
    fn dealer_turn(&mut self) {
        let plays = self.seats.iter().any(|s| s.mode == Mode::Playing && s.table.needs_dealer());
        let mut extras = Vec::new();
        if plays {
            let mut d = self.dealer.clone();
            while d.len() < MAX_CARDS && !dealer_stands(&d, self.rules.stay_soft17) {
                let c = self.draw();
                d.push(c);
                extras.push(c);
            }
        }
        self.dealer.extend(&extras);
        self.hole_shown = true;
        for s in self.seats.iter_mut().filter(|s| s.mode == Mode::Playing) {
            let step = Step::Settle { dealer_plays: plays, extras: extras.clone() };
            let _ = apply_step(&mut s.table, &step);
            s.chips = s.chips.saturating_add(s.table.hands.iter().map(|h| h.paid).sum());
            s.log.push(step);
            s.mode = Mode::Seated;
        }
        self.phase = Phase::Over;
        if self.seats.iter().any(|s| s.leaving) {
            self.settlements.push(self.view());
            self.seats.retain(|s| !s.leaving);
        }
        self.dirty = true;
    }

    /// Tell leaving seats how their hands paid before telling everyone who remains.
    pub fn take_views(&mut self) -> Vec<View> {
        let mut views = std::mem::take(&mut self.settlements);
        if self.take_dirty() {
            views.push(self.view());
        }
        views
    }

    /// Cards that come out next (the test aid).
    pub fn stack(&mut self, cards: &[Card]) {
        self.shoe.stack(cards);
    }

    /// The table as every game at it is told.
    pub fn view(&self) -> View {
        View {
            casino: self.casino,
            rules: self.rules,
            round: self.round,
            phase: self.phase,
            hole_shown: self.hole_shown,
            dealer: self.dealer.clone(),
            seats: self.seats.iter().map(|s| SeatView { player: s.player, mode: s.mode, leaving: s.leaving, bet: s.bet, chips: s.chips, steps: s.log.clone() }).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Outcome;
    use super::*;

    fn cards(s: &str) -> Vec<Card> {
        s.split_whitespace().map(|c| Card::parse(c).unwrap()).collect()
    }

    fn table() -> Shared {
        Shared::new(Rules { min_bet: 5, max_bet: 100, payout: 1.5, stay_soft17: false }, 0x42, 3, 0.5, ChaCha8Rng::seed_from_u64(9))
    }

    /// Two seats (players 0 and 1) at a table, the cards stacked as dealt: first of 0, first
    /// of 1, dealer up, second of 0, second of 1, hole, then what follows.
    fn two(deal: &str, then: &str) -> Shared {
        let mut t = table();
        t.arrive(0, 500, 0.0).unwrap();
        t.arrive(1, 300, 0.0).unwrap();
        // One stack: a second call would come out before the first.
        t.stack(&cards(&format!("{deal} {then}")));
        t
    }

    fn outcome(t: &Shared, p: u8) -> Vec<(Outcome, u32)> {
        t.seat_of(p).unwrap().table.hands.iter().map(|h| (h.outcome.unwrap(), h.paid)).collect()
    }

    #[test]
    fn arriving_is_watching_and_sitting_is_between_hands_only() {
        let mut t = table();
        t.arrive(1, 100, 0.0).unwrap();
        assert_eq!(t.seat_of(1).unwrap().mode, Mode::Watching);
        assert!(t.view().seat(1).unwrap().steps.is_empty(), "nothing dealt: only watching");
        t.seat(1, 10, 100).unwrap();
        assert_eq!(t.seat_of(1).unwrap().mode, Mode::Seated);
        assert_eq!(t.seat(1, 4, 100), Err(Refusal::Limits));
        assert_eq!(t.seat(1, 101, 500), Err(Refusal::Limits));
        assert_eq!(t.seat(1, 50, 20), Err(Refusal::Chips));
        assert_eq!(t.seat(9, 10, 100), Err(Refusal::NotNow), "not at the table");
        t.arrive(2, 100, 0.0).unwrap();
        t.deal(1, 100, 0.0).unwrap();
        assert_eq!(t.seat(2, 10, 100), Err(Refusal::NotNow), "no sitting down mid-hand");
    }

    #[test]
    fn one_player_starting_a_hand_deals_in_everyone_at_the_table_who_can() {
        let mut t = table();
        t.arrive(0, 500, 0.0).unwrap();
        t.arrive(1, 300, 0.0).unwrap(); // watching
        t.arrive(2, 3, 0.0).unwrap(); // watching, too poor for the least bet
        t.seat(0, 20, 500).unwrap();
        t.stack(&cards("10h 9c 6d 7s 8h 5c"));
        t.deal(0, 500, 1.0).unwrap();
        assert_eq!(t.seat_of(0).unwrap().mode, Mode::Playing);
        assert_eq!(t.seat_of(1).unwrap().mode, Mode::Playing, "joined by the start, no prompt");
        assert_eq!(t.seat_of(2).unwrap().mode, Mode::Watching, "cannot cover the least bet: still watching");
        assert!(t.seat_of(2).unwrap().log.is_empty());
        assert_eq!(t.seat_of(0).unwrap().bet, 20);
        assert_eq!(t.seat_of(1).unwrap().bet, 5, "a watcher's bet is the least");
        assert_eq!((t.seat_of(0).unwrap().chips, t.seat_of(1).unwrap().chips), (480, 295), "each player's chips are its own");
        assert_eq!(t.dealer, cards("6d 5c"), "one dealer for all: up card and hole");
        assert_eq!(t.seat_of(0).unwrap().table.hands[0].cards, cards("10h 7s"));
        assert_eq!(t.seat_of(1).unwrap().table.hands[0].cards, cards("9c 8h"));
    }

    #[test]
    fn someone_arriving_mid_hand_watches_it_and_is_dealt_in_by_the_next() {
        let mut t = two("10h 9c 6d 7s 8h 5c", "");
        t.deal(0, 500, 0.0).unwrap();
        t.arrive(2, 200, 1.0).unwrap();
        assert_eq!(t.seat_of(2).unwrap().mode, Mode::Watching);
        assert_eq!(t.seat(2, 10, 200), Err(Refusal::NotNow), "joining waits for the end of the hand");
        assert_eq!(t.act(2, Action::Stay, 200, 1.0), Err(Refusal::NotNow), "a watcher cannot play");
        assert!(t.view().seat(2).unwrap().steps.is_empty(), "it sees the cards, holds none");
        t.act(0, Action::Stay, 495, 2.0).unwrap();
        t.act(1, Action::Stay, 295, 2.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
        assert_eq!(t.seat_of(2).unwrap().mode, Mode::Watching);
        t.deal(2, 200, 3.0).unwrap();
        assert_eq!(t.seat_of(2).unwrap().mode, Mode::Playing, "dealt in at the next hand on its own");
        assert_eq!(t.round, 2);
    }

    #[test]
    fn one_dealer_and_one_shoe_serve_every_seat_while_each_seat_is_settled_on_its_own_chips() {
        // Seat 0: 10 + 7 = 17 stays. Seat 1: 9 + 6 = 15 hits a 5 to 20, stays.
        // Dealer 8 + 5 = 13 draws a 9 to 22: busts.
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.seat(0, 20, 500).unwrap();
        t.seat(1, 50, 300).unwrap();
        t.deal(0, 500, 0.0).unwrap();
        // Both pick at once, in either order.
        t.act(1, Action::Hit, 250, 1.0).unwrap();
        assert_eq!(t.phase, Phase::Playing, "the other seat is still to choose");
        t.act(0, Action::Stay, 480, 1.0).unwrap();
        assert_eq!(t.phase, Phase::Playing, "seat 0 is done, seat 1 may still draw");
        t.act(1, Action::Stay, 250, 1.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
        assert_eq!(t.dealer, cards("8h 5c 9d"));
        assert!(t.hole_shown);
        assert_eq!(outcome(&t, 0), vec![(Outcome::Win, 40)]);
        assert_eq!(outcome(&t, 1), vec![(Outcome::Win, 100)]);
        // Each player's chips are its own: the stake out, the pay back.
        assert_eq!(t.seat_of(0).unwrap().chips, 480 + 40);
        assert_eq!(t.seat_of(1).unwrap().chips, 250 + 100);
        assert_eq!(t.seat_of(0).unwrap().table.dealer, cards("8h 5c 9d"), "every seat's table saw the dealer's draw");
        assert_eq!(t.seat_of(1).unwrap().table.dealer, cards("8h 5c 9d"));
    }

    #[test]
    fn the_dealer_does_not_draw_when_every_hand_is_gone_or_a_natural() {
        // Seat 0 busts (10 + 6, hits a K), seat 1 surrenders: nothing stands.
        let mut t = two("10h 10c 8h 6s 6d 9c", "Kd");
        t.deal(0, 500, 0.0).unwrap();
        t.act(0, Action::Hit, 495, 1.0).unwrap();
        t.act(1, Action::Surrender, 295, 1.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
        assert_eq!(t.dealer, cards("8h 9c"), "no draw");
        assert_eq!(outcome(&t, 0), vec![(Outcome::Bust, 0)]);
        assert_eq!(outcome(&t, 1), vec![(Outcome::Surrendered, 3)]);
        // A lone natural settles at the deal.
        let mut t = table();
        t.arrive(0, 100, 0.0).unwrap();
        t.stack(&cards("Ah 9c Kd 7s"));
        t.deal(0, 100, 0.0).unwrap();
        assert_eq!(t.phase, Phase::Over, "nobody has a choice to make");
        assert_eq!(outcome(&t, 0), vec![(Outcome::Blackjack, 12)]);
        assert_eq!(t.seat_of(0).unwrap().chips, 95 + 12);
    }

    #[test]
    fn a_seat_waits_for_the_others_before_the_dealer_plays() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        t.act(0, Action::Stay, 495, 1.0).unwrap();
        assert!(t.seat_of(0).unwrap().waiting());
        assert_eq!(t.dealer.len(), 2, "no card for the dealer while a seat still chooses");
        assert!(!t.hole_shown);
        assert_eq!(t.act(0, Action::Stay, 495, 1.0), Err(Refusal::NotNow), "a duplicate of a finished seat's choice");
        assert_eq!(t.act(0, Action::Hit, 495, 1.0), Err(Refusal::NotNow));
    }

    #[test]
    fn a_seat_that_leaves_mid_hand_stands_and_the_rest_play_on() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        t.leave(1, 1.0);
        assert!(t.seat_of(1).unwrap().leaving);
        assert_eq!(t.phase, Phase::Playing, "player 0 plays on");
        assert!(t.seat_of(1).unwrap().waiting(), "its hand stands");
        t.act(0, Action::Stay, 495, 2.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
        assert!(t.seat_of(1).is_none(), "gone with the round");
        assert!(t.seat_of(0).is_some());
        // Its hand was played out and paid: the view it was told ended with the settling.
        assert_eq!(t.seat_of(0).unwrap().mode, Mode::Seated, "the next hand's seat");
    }

    #[test]
    fn a_leaving_seat_is_settled_before_it_disappears() {
        for own_turn in [false, true] {
            let mut t = two("10h 9c 8h 7s 6d 5c", "5h");
            t.deal(0, 500, 0.0).unwrap();
            if own_turn {
                t.act(0, Action::Stay, 495, 1.0).unwrap();
            } else {
                t.act(1, Action::Stay, 295, 1.0).unwrap();
            }
            t.leave(1, 2.0);
            if !own_turn {
                t.act(0, Action::Stay, 495, 3.0).unwrap();
            }
            let views = t.take_views();
            assert_eq!(views[0].phase, Phase::Over);
            let seat = views[0].seat(1).unwrap();
            assert!(seat.leaving);
            assert!(matches!(seat.steps.last(), Some(Step::Settle { .. })));
            assert_eq!(seat.chips, 295, "15 loses to 18 even when leaving");
            assert!(views[1].seat(1).is_none());
            assert!(t.seat_of(1).is_none());
            assert!(t.take_views().is_empty());
        }
    }

    #[test]
    fn leaving_between_hands_is_at_once_and_leaving_twice_changes_nothing() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "");
        t.leave(1, 0.0);
        assert!(t.seat_of(1).is_none());
        t.leave(1, 0.0);
        t.leave(7, 0.0);
        assert_eq!(t.seats.len(), 1);
        // A watcher leaving mid-hand is just gone.
        let mut t = two("10h 9c 8h 7s 6d 5c", "");
        t.seat(0, 10, 500).unwrap();
        t.arrive(2, 99, 0.0).unwrap();
        t.deal(0, 500, 0.0).unwrap();
        t.arrive(3, 5, 0.0).unwrap();
        t.leave(3, 1.0);
        assert!(t.seat_of(3).is_none());
        assert_eq!(t.phase, Phase::Playing);
    }

    #[test]
    fn every_player_gone_mid_hand_finishes_it_and_leaves_an_empty_table() {
        // A dropped link is a leave.
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        t.leave(0, 1.0);
        t.leave(1, 1.0);
        assert_eq!(t.phase, Phase::Over);
        assert!(t.is_empty());
        assert!(t.take_dirty());
    }

    #[test]
    fn a_seat_idle_too_long_stands() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        t.act(0, Action::Stay, 495, 5.0).unwrap();
        assert!(!t.tick(TURN_SECONDS - 1.0));
        assert!(t.tick(TURN_SECONDS + 1.0), "seat 1 never chose");
        assert_eq!(t.phase, Phase::Over);
        assert!(!t.tick(1000.0), "no round: nothing to stand for");
    }

    #[test]
    fn a_hostile_choice_is_refused_and_takes_nothing_from_the_shoe() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        let before = t.view();
        assert_eq!(t.act(1, Action::Split, 295, 1.0), Err(Refusal::NotNow), "not a pair");
        assert_eq!(t.act(1, Action::Double, 2, 1.0), Err(Refusal::Chips), "cannot cover it");
        assert_eq!(t.act(77, Action::Hit, 1000, 1.0), Err(Refusal::NotNow), "no such player");
        assert_eq!(t.view(), before, "nothing changed");
        assert_eq!(t.deal(1, 295, 1.0), Err(Refusal::NotNow), "a deal in the middle of a hand");
        assert_eq!(t.deal(9, 295, 1.0), Err(Refusal::NotNow));
        t.act(0, Action::Stay, 495, 1.0).unwrap();
        t.act(1, Action::Stay, 295, 1.0).unwrap();
        assert_eq!(t.act(1, Action::Stay, 295, 1.0), Err(Refusal::NotNow), "late: the hand is over");
        assert_eq!(t.phase, Phase::Over);
        // Arriving twice is one seat.
        t.arrive(1, 123, 9.0).unwrap();
        assert_eq!(t.seats.len(), 2);
        assert_eq!(t.seat_of(1).unwrap().chips, 123);
    }

    #[test]
    fn coming_back_to_a_hand_one_left_keeps_the_seat() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        t.leave(1, 1.0);
        t.arrive(1, 290, 2.0).unwrap();
        t.act(0, Action::Stay, 495, 3.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
        assert!(t.seat_of(1).is_some(), "it came back before the end: the seat stays");
    }

    #[test]
    fn a_full_table_turns_the_next_player_away() {
        let mut t = table();
        for p in 0..MAX_SEATS as u8 {
            t.arrive(p, 100, 0.0).unwrap();
        }
        assert_eq!(t.arrive(MAX_SEATS as u8, 100, 0.0), Err(Refusal::NotNow));
        assert_eq!(t.seats.len(), MAX_SEATS);
    }

    #[test]
    fn a_game_following_the_log_plays_the_same_hands_as_the_host() {
        let mut t = two("8h 9c 10d 8s 3c 5c", "3d 10c 4d 6s Kh");
        t.deal(0, 500, 0.0).unwrap();
        t.act(0, Action::Split, 495, 1.0).unwrap();
        t.act(0, Action::Switch, 490, 1.0).unwrap();
        t.act(0, Action::Stay, 490, 1.0).unwrap();
        t.act(0, Action::Hit, 490, 1.0).unwrap();
        t.act(0, Action::Stay, 490, 1.0).unwrap();
        t.act(1, Action::Double, 295, 2.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
        let v = t.view();
        for s in &v.seats {
            let host = &t.seat_of(s.player).unwrap().table;
            let followed = s.table(v.rules);
            assert_eq!(followed.hands, host.hands, "player {}", s.player);
            assert_eq!(followed.dealer, host.dealer);
            assert_eq!(followed.waiting, host.waiting);
        }
        assert_eq!(v.dealer, t.dealer);
    }

    #[test]
    fn a_stale_log_step_does_not_leak_into_the_next_round() {
        let mut t = two("10h 9c 8h 7s 6d 5c", "5h 9d");
        t.deal(0, 500, 0.0).unwrap();
        t.act(0, Action::Stay, 495, 1.0).unwrap();
        t.act(1, Action::Stay, 295, 1.0).unwrap();
        assert_eq!(t.seat_of(0).unwrap().log.len(), 3, "deal, stay, settle");
        t.deal(0, 520, 2.0).unwrap();
        assert_eq!(t.seat_of(0).unwrap().log.len(), 1, "a new round's log starts again");
        assert_eq!(t.round, 2);
    }

    #[test]
    fn switches_cannot_grow_a_log_without_end() {
        // Split eights, then switch between the hands for ever.
        let mut t = table();
        t.arrive(0, 5000, 0.0).unwrap();
        t.stack(&cards("8h 10d 8s 5c 2c 2d"));
        t.deal(0, 5000, 0.0).unwrap();
        t.act(0, Action::Split, 4995, 0.0).unwrap();
        let mut refused = false;
        for _ in 0..100 {
            if t.act(0, Action::Switch, 4990, 0.0).is_err() {
                refused = true;
                break;
            }
        }
        assert!(refused);
        assert_eq!(t.seat_of(0).unwrap().log.iter().filter(|s| matches!(s, Step::Act { action: Action::Switch, .. })).count(), MAX_SWITCHES);
        assert!(t.seat_of(0).unwrap().log.len() <= MAX_STEPS);
        // The seat can still finish its round.
        t.act(0, Action::Stay, 4990, 0.0).unwrap();
        t.act(0, Action::Stay, 4990, 0.0).unwrap();
        assert_eq!(t.phase, Phase::Over);
    }

    #[test]
    fn a_shuffle_is_told_with_the_deal() {
        let mut t = Shared::new(Rules { min_bet: 1, max_bet: 10, payout: 1.5, stay_soft17: false }, 1, 1, 0.1, ChaCha8Rng::seed_from_u64(2));
        t.arrive(0, 1000, 0.0).unwrap();
        let mut told = 0;
        for _ in 0..30 {
            t.deal(0, 1000, 0.0).unwrap();
            if matches!(t.seat_of(0).unwrap().log[0], Step::Deal { shuffled: true, .. }) {
                told += 1;
            }
            while t.phase == Phase::Playing {
                t.act(0, Action::Stay, 900, 0.0).unwrap();
            }
        }
        assert!(told >= 2, "{told}");
    }
}
