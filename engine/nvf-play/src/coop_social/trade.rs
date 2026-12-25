//! A trade between two players, as Fallout 76's player vending works [design,
//! 2026-11-04]: each browses what the other carries and asks for items; the owner puts a
//! price on each item asked for (a price for one, for stacks); once priced, the asker can
//! buy for caps.
//!
//! An item is named by its base form and its [`Units`] (a weapon's or armour's condition,
//! the weapon's mods): the rows of the barter menu, so a damaged weapon and a sound one are
//! asked for, priced and bought apart. What the owner hands over is the units' own
//! inventory entries, each with all its extra data ([`Data`], carried by
//! [`Msg::TradeSold`]).
//!
//! Who holds what: the buyer's caps are taken when it buys ([`Trade::buy`]) and given back
//! if the owner cannot sell ([`Trade::refused`]); the owner gives the items and takes the
//! caps only when it agrees ([`Trade::buy_heard`], then `super` takes the units and says
//! [`Trade::sold_msg`]), and the buyer gets the items when told so ([`Trade::sold`]).
//! Plain state; `super` does the inventory and the wire.

use fnv_util::words::tr;
use super::wire::{Data, Line, Msg, Units, GROUPS_MAX, STOCK_PAGE};

/// The most a price may be, caps for one [design].
pub const PRICE_MAX: u32 = 99_999;

/// Where one of this player's asks stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskState {
    /// Waiting for the owner's price.
    Waiting,
    /// Priced: it can be bought.
    Priced(u32),
    /// The owner will not sell it.
    Declined,
    /// Bought at this price for one, the caps held; waiting for the items.
    Buying(u32),
    /// Done: the items came.
    Bought,
}

/// An item this player asked the other for.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub item: u32,
    pub units: Units,
    pub count: u16,
    pub state: AskState,
    /// The deal a buy of this ask went out under (0: not bought): the owner's sale and
    /// refusal name it, and only that one settles this ask.
    pub deal: u32,
    /// What the owner handed over, once it did (`state` is [`AskState::Bought`]): the
    /// groups of units with their own extra data, to go to the inventory.
    pub got: Vec<(Data, u16)>,
}

/// An item the other asked this player for: the price being set, and the one sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offer {
    pub item: u32,
    pub units: Units,
    pub count: u16,
    pub each: u32,
    pub sent: Option<u32>,
}

/// What the owner's game is to do with a buy it heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sale {
    /// Take `count` of `item`'s `units` from this player, give it `caps` (`count × each`,
    /// checked by [`cost`]), and tell the buyer ([`Trade::sold_msg`]).
    Sell { item: u32, units: Units, count: u16, each: u32, caps: u32 },
    Refuse,
    /// A deal already settled or refused (a resent or replayed message, a double press):
    /// nothing is taken, paid or answered again.
    Replay,
}

/// What `count` of something at `each` caps cost: None if that is not one the purse can
/// hold (over `i32::MAX`, the caps' own count) [design: a price is up to [`PRICE_MAX`] and
/// a count up to 65,535, which together pass it].
pub fn cost(each: u32, count: u16) -> Option<u32> {
    let total = u64::from(each) * u64::from(count);
    u32::try_from(total).ok().filter(|t| *t <= i32::MAX as u32)
}

#[derive(Debug, Clone, Default)]
pub struct Trade {
    pub with: u8,
    pub nonce: u16,
    /// What the other carries, as last heard (item, units, count), and the pages coming in.
    pub stock: Vec<Line>,
    pages: Vec<Option<Vec<Line>>>,
    pub asks: Vec<Ask>,
    pub offers: Vec<Offer>,
    /// The last stock sent, so it is sent again only when it changes.
    sent_stock: Option<Vec<Line>>,
    /// The buyer's: the last deal number made (a buy takes the next).
    last_deal: u32,
    /// The owner's: the deals it has settled or refused, once each (the newest
    /// [`DEALS_KEPT`]).
    settled: std::collections::BTreeSet<u32>,
}

/// How many settled deals an owner remembers [design: a trade is a few buys; the
/// buyer's numbers only rise, so the oldest are the ones no resend still names].
pub const DEALS_KEPT: usize = 256;

impl Trade {
    pub fn new(with: u8, nonce: u16) -> Trade {
        Trade { with, nonce, ..Default::default() }
    }

    /// The same trade with its deals numbered on from `last`. A guest that loads keeps its
    /// place in the lobby while its invitations count from the start again, so a trade of
    /// its new run can have the nonce of one before the load; from a random `last` its buys
    /// are not taken for that one's by the host, which passes each deal once [design].
    pub fn numbered_from(mut self, last: u32) -> Trade {
        self.last_deal = last;
        self
    }

    /// Ask for the other's stock (on opening).
    pub fn browse(&self) -> Msg {
        Msg::TradeBrowse { nonce: self.nonce }
    }

    /// This player's stock for the other, in pages; empty when unchanged unless `again`.
    pub fn stock_msgs(&mut self, mine: &[Line], again: bool) -> Vec<Msg> {
        if !again && self.sent_stock.as_deref() == Some(mine) {
            return Vec::new();
        }
        self.sent_stock = Some(mine.to_vec());
        let chunks: Vec<&[Line]> = if mine.is_empty() { vec![&[]] } else { mine.chunks(STOCK_PAGE).collect() };
        let pages = chunks.len().min(255) as u8;
        chunks.into_iter().take(255).enumerate().map(|(i, c)| Msg::TradeStock { nonce: self.nonce, page: i as u8, pages, items: c.to_vec() }).collect()
    }

    /// A page of the other's stock; the stock is replaced once every page has come.
    pub fn stock_heard(&mut self, page: u8, pages: u8, items: Vec<Line>) {
        if pages == 0 || page >= pages {
            return;
        }
        if self.pages.len() != pages as usize {
            self.pages = vec![None; pages as usize];
        }
        self.pages[page as usize] = Some(items);
        if self.pages.iter().all(Option::is_some) {
            self.stock = std::mem::take(&mut self.pages).into_iter().flatten().flatten().filter(|(_, units, _)| units.in_bounds()).collect();
        }
    }

    /// How many of `item`'s `units` the other has, as last heard.
    pub fn in_stock(&self, item: u32, units: Units) -> u16 {
        self.stock.iter().filter(|(f, u, _)| *f == item && *u == units).map(|(_, _, n)| *n).sum()
    }

    /// Ask for `count` of `item`'s `units`: a new ask, or a changed one (back to waiting).
    pub fn request(&mut self, item: u32, units: Units, count: u16) -> Result<Msg, &'static str> {
        let have = self.in_stock(item, units);
        if count == 0 || count > have {
            return Err(tr("they do not have that many"));
        }
        match self.asks.iter_mut().find(|a| a.item == item && a.units == units) {
            Some(a) if matches!(a.state, AskState::Buying(_)) => return Err(tr("already being bought")),
            Some(a) => *a = Ask { item, units, count, state: AskState::Waiting, deal: 0, got: Vec::new() },
            None => self.asks.push(Ask { item, units, count, state: AskState::Waiting, deal: 0, got: Vec::new() }),
        }
        Ok(Msg::TradeRequest { nonce: self.nonce, item, units, count })
    }

    /// This player no longer asks for `item`'s `units`: the ask goes (not one being bought or
    /// bought) and the owner is told with a request of 0, so its screen stops showing it.
    pub fn withdraw(&mut self, item: u32, units: Units) -> Option<Msg> {
        let before = self.asks.len();
        self.asks.retain(|a| !(a.item == item && a.units == units && !matches!(a.state, AskState::Buying(_) | AskState::Bought)));
        (self.asks.len() < before).then_some(Msg::TradeRequest { nonce: self.nonce, item, units, count: 0 })
    }

    /// The other asked for `count` of `item`'s `units`; this player has `have`; `value` is
    /// the item's own worth, the price it starts at.
    pub fn request_heard(&mut self, item: u32, units: Units, count: u16, have: u16, value: u32) {
        let count = count.min(have);
        if count == 0 {
            self.offers.retain(|o| !(o.item == item && o.units == units));
            return;
        }
        match self.offers.iter_mut().find(|o| o.item == item && o.units == units) {
            Some(o) => {
                o.count = count;
                o.sent = None;
            }
            None => self.offers.push(Offer { item, units, count, each: value.clamp(1, PRICE_MAX), sent: None }),
        }
    }

    /// Change the price being set for offer `i` by `by` caps.
    pub fn nudge(&mut self, i: usize, by: i64) {
        if let Some(o) = self.offers.get_mut(i) {
            o.each = (o.each as i64 + by).clamp(1, PRICE_MAX as i64) as u32;
        }
    }

    /// Set the price being set for offer `i` (within 1 and [`PRICE_MAX`]).
    pub fn set_price(&mut self, i: usize, each: u32) {
        if let Some(o) = self.offers.get_mut(i) {
            o.each = each.clamp(1, PRICE_MAX);
        }
    }

    /// Send offer `i`'s price.
    pub fn price(&mut self, i: usize) -> Option<Msg> {
        let o = self.offers.get_mut(i)?;
        o.sent = Some(o.each);
        Some(Msg::TradePrice { nonce: self.nonce, item: o.item, units: o.units, each: o.each })
    }

    /// Will not sell offer `i`.
    pub fn decline(&mut self, i: usize) -> Option<Msg> {
        let o = self.offers.remove(i);
        Some(Msg::TradePrice { nonce: self.nonce, item: o.item, units: o.units, each: 0 })
    }

    /// The owner's price for `item`'s `units` (0: declined).
    pub fn price_heard(&mut self, item: u32, units: Units, each: u32) {
        if let Some(a) = self.asks.iter_mut().find(|a| a.item == item && a.units == units && !matches!(a.state, AskState::Buying(_) | AskState::Bought)) {
            a.state = if each == 0 { AskState::Declined } else { AskState::Priced(each.min(PRICE_MAX)) };
        }
    }

    /// What ask `i` costs in all, if priced.
    pub fn total(&self, i: usize) -> Option<u32> {
        let a = self.asks.get(i)?;
        match a.state {
            AskState::Priced(each) => cost(each, a.count),
            _ => None,
        }
    }

    /// Buy ask `i` with `caps` carried: the caps to take now (held until the owner
    /// answers) and the message.
    pub fn buy(&mut self, i: usize, caps: u32) -> Result<(u32, Msg), &'static str> {
        let a = self.asks.get(i).ok_or(tr("it has no price yet"))?;
        let total = match (a.state, self.total(i)) {
            (AskState::Priced(_), None) => return Err(tr("not enough caps")), // more than any purse holds
            (_, total) => total.ok_or(tr("it has no price yet"))?,
        };
        if caps < total {
            return Err(tr("not enough caps"));
        }
        let a = &mut self.asks[i];
        let AskState::Priced(each) = a.state else { unreachable!() };
        a.state = AskState::Buying(each);
        self.last_deal = self.last_deal.wrapping_add(1).max(1);
        a.deal = self.last_deal;
        Ok((total, Msg::TradeBuy { nonce: self.nonce, deal: a.deal, item: a.item, units: a.units, count: a.count, each }))
    }

    /// The other buys: sold if this player sent that price for at least that many and
    /// still has them (`have`). A refusal is the reply to send; a sale is for `super` to
    /// carry out (the units out of the inventory, then [`Trade::sold_msg`]).
    pub fn buy_heard(&mut self, deal: u32, item: u32, units: Units, count: u16, each: u32, have: u16) -> (Sale, Option<Msg>) {
        // A deal is settled once: a second message of it (resent, replayed, pressed twice)
        // changes nothing and is not answered, so the buyer is not told two things.
        if deal == 0 || !self.settled.insert(deal) {
            return (Sale::Replay, None);
        }
        while self.settled.len() > DEALS_KEPT {
            self.settled.pop_first();
        }
        let caps = cost(each, count);
        let ok = self.offers.iter().position(|o| o.item == item && o.units == units && o.sent == Some(each) && count <= o.count && count <= have && count > 0);
        match ok.zip(caps) {
            Some((i, caps)) => {
                self.offers.remove(i);
                (Sale::Sell { item, units, count, each, caps }, None)
            }
            None => (Sale::Refuse, Some(Self::refused_msg(self.nonce, deal, item, units, count, each))),
        }
    }

    /// The reply that the owner could not sell.
    pub fn refused_msg(nonce: u16, deal: u32, item: u32, units: Units, count: u16, each: u32) -> Msg {
        Msg::TradeRefused { nonce, deal, item, units, count, each }
    }

    /// The reply that the owner sold, with the groups of units it took out of its
    /// inventory (more than [`GROUPS_MAX`] of them are joined: the extra ones keep only
    /// the condition and mods, which is what the rows tell apart).
    pub fn sold_msg(nonce: u16, deal: u32, item: u32, units: Units, count: u16, each: u32, groups: Vec<(Data, u16)>) -> Msg {
        Msg::TradeSold { nonce, deal, item, units, count, each, groups: fit_groups(groups) }
    }

    /// The owner sold: `count` of `item`'s `units` are this player's now (once), as
    /// `groups` (what the owner took, in bounds and as many as were asked for: see
    /// [`groups_for`]).
    pub fn sold(&mut self, deal: u32, item: u32, units: Units, count: u16, each: u32, groups: Vec<(Data, u16)>) -> bool {
        match self.asks.iter_mut().find(|a| a.deal == deal && a.item == item && a.units == units && a.count == count && a.state == AskState::Buying(each)) {
            Some(a) => {
                a.state = AskState::Bought;
                a.got = groups_for(units, count, groups);
                true
            }
            None => false,
        }
    }

    /// The owner refused: the caps to give back (once).
    pub fn refused(&mut self, deal: u32, item: u32, units: Units, count: u16, each: u32) -> Option<u32> {
        let a = self.asks.iter_mut().find(|a| a.deal == deal && a.item == item && a.units == units && a.count == count && a.state == AskState::Buying(each))?;
        a.state = AskState::Declined;
        Some(cost(each, count).unwrap_or(0))
    }

    /// The caps held for buys not yet answered (given back if the trade ends without
    /// their answers).
    pub fn held(&self) -> u32 {
        self.asks.iter().map(|a| if let AskState::Buying(each) = a.state { cost(each, a.count).unwrap_or(0) } else { 0 }).fold(0u32, u32::saturating_add)
    }
}

/// At most [`GROUPS_MAX`] groups: the rest joined into one group with the same condition and
/// mods and no magazine or owner (a sale of that many differently loaded or owned units of
/// one row does not happen; this keeps the message whole if it does).
fn fit_groups(mut groups: Vec<(Data, u16)>) -> Vec<(Data, u16)> {
    if groups.len() <= GROUPS_MAX {
        return groups;
    }
    let rest = groups.split_off(GROUPS_MAX - 1);
    let n = rest.iter().fold(0u16, |n, g| n.saturating_add(g.1));
    let at = rest[0].0;
    groups.push((Data { magazine: None, owner: None, ..at }, n));
    groups
}

/// The groups a buyer gets for `count` of `units`, from those the owner sent: each held to
/// bounds (a condition 0 to 1, the three mod slots), in order up to `count`; a shortfall
/// (or none sent: an owner of another build) is made up of units with just the row's
/// condition and mods.
pub fn groups_for(units: Units, count: u16, sent: Vec<(Data, u16)>) -> Vec<(Data, u16)> {
    let mut out: Vec<(Data, u16)> = Vec::new();
    let mut left = count;
    for (d, n) in sent {
        let n = n.min(left);
        if n > 0 {
            out.push((d.clamped(), n));
            left -= n;
        }
    }
    if left > 0 {
        out.push((Data { condition: units.at, mods: units.mods, ..Default::default() }.clamped(), left));
    }
    out
}

/// What a player puts up for trade, from its inventory's groups (item, units, count): every
/// item but caps, at most `u16::MAX` of each row. The caller leaves out what is worn, quest
/// items and planted explosives.
pub fn tradeable(items: impl IntoIterator<Item = (u32, Units, i32)>, caps: u32) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for (f, units, n) in items.into_iter().filter(|(f, _, _)| *f != caps) {
        let n = u16::try_from(n.clamp(0, i32::from(u16::MAX))).unwrap_or(0);
        if n == 0 {
            continue;
        }
        match out.iter_mut().find(|(g, u, _)| *g == f && *u == units) {
            Some(line) => line.2 = line.2.saturating_add(n),
            None => out.push((f, units, n)),
        }
    }
    // By item, then the sounder first (a row's condition, mods).
    out.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.at.unwrap_or(1.0).total_cmp(&a.1.at.unwrap_or(1.0))).then(a.1.mods.cmp(&b.1.mods)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const STIM: u32 = 0x0001_5169;
    const GUN: u32 = 0x0001_4EA9;
    const CAPS: u32 = 0xF;
    /// Plain units: no condition, no mods.
    const P: Units = Units { at: None, mods: 0 };
    /// A gun at 37 % and one at full condition, each with its first mod.
    const WORN: Units = Units { at: Some(0.37), mods: 1 };
    const SOUND: Units = Units { at: Some(1.0), mods: 0 };

    #[test]
    fn what_is_up_for_trade() {
        let t = tradeable([(STIM, P, 3), (CAPS, P, 500), (0x200, P, 1), (0x300, P, 0)], CAPS);
        assert_eq!(t, vec![(0x200, P, 1), (STIM, P, 3)]);
        assert_eq!(tradeable([(5, P, 2), (5, P, 3)], CAPS), vec![(5, P, 5)], "split stacks counted once");
        assert_eq!(tradeable([(5, P, i32::MAX), (5, P, 9)], CAPS), vec![(5, P, u16::MAX)], "at most a u16");
    }

    #[test]
    fn a_damaged_weapon_and_a_sound_one_are_two_lines() {
        let t = tradeable([(GUN, SOUND, 1), (GUN, WORN, 1), (GUN, SOUND, 1), (STIM, P, 2)], CAPS);
        assert_eq!(t, vec![(GUN, SOUND, 2), (GUN, WORN, 1), (STIM, P, 2)], "by item, the sounder first, each condition apart");
        // The same units differing in mods are apart too.
        let modded = Units { mods: 2, ..SOUND };
        assert_eq!(tradeable([(GUN, SOUND, 1), (GUN, modded, 1)], CAPS).len(), 2);
    }

    #[test]
    fn stock_goes_in_pages() {
        let mine: Vec<Line> = (0..(STOCK_PAGE as u32 * 2 + 5)).map(|i| (i + 1, P, 1)).collect();
        let mut owner = Trade::new(1, 4);
        let msgs = owner.stock_msgs(&mine, false);
        assert_eq!(msgs.len(), 3);
        assert!(owner.stock_msgs(&mine, false).is_empty(), "unchanged: not sent again");
        assert_eq!(owner.stock_msgs(&mine, true).len(), 3, "asked again");
        let mut buyer = Trade::new(0, 4);
        // Out of order, and the stock is only taken once whole.
        for m in msgs.iter().rev() {
            assert!(buyer.stock.is_empty());
            if let Msg::TradeStock { page, pages, items, .. } = m.clone() {
                buyer.stock_heard(page, pages, items);
            }
        }
        assert_eq!(buyer.stock, mine);
        // Nothing to trade still says so.
        let empty = owner.stock_msgs(&[], false);
        assert_eq!(empty, vec![Msg::TradeStock { nonce: 4, page: 0, pages: 1, items: vec![] }]);
    }

    #[test]
    fn stock_with_units_out_of_bounds_is_not_kept() {
        let mut buyer = Trade::new(0, 4);
        buyer.stock_heard(0, 1, vec![(GUN, Units { at: Some(3.0), mods: 0 }, 1), (GUN, WORN, 1)]);
        assert_eq!(buyer.stock, vec![(GUN, WORN, 1)]);
    }

    /// The buyer's and the owner's books, with the owner holding 5 stimpaks and a gun at
    /// 37 % with a mod.
    fn pair() -> (Trade, Trade) {
        let mut buyer = Trade::new(1, 7);
        let mut owner = Trade::new(0, 7);
        for m in owner.stock_msgs(&[(GUN, WORN, 1), (STIM, P, 5)], false) {
            if let Msg::TradeStock { page, pages, items, .. } = m {
                buyer.stock_heard(page, pages, items);
            }
        }
        (buyer, owner)
    }

    #[test]
    fn asked_priced_and_bought_per_item() {
        let (mut buyer, mut owner) = pair();
        assert!(buyer.request(STIM, P, 6).is_err(), "more than they have");
        assert!(buyer.request(STIM, P, 0).is_err());
        assert_eq!(buyer.request(STIM, P, 3), Ok(Msg::TradeRequest { nonce: 7, item: STIM, units: P, count: 3 }));
        assert!(buyer.buy(0, 1_000).is_err(), "no price yet");
        owner.request_heard(STIM, P, 3, 5, 75);
        assert_eq!(owner.offers, vec![Offer { item: STIM, units: P, count: 3, each: 75, sent: None }]);
        // The owner sets the price for one.
        owner.nudge(0, -25);
        owner.nudge(0, -1_000);
        assert_eq!(owner.offers[0].each, 1, "never under 1");
        owner.nudge(0, 39);
        let Some(Msg::TradePrice { each, .. }) = owner.price(0) else { panic!() };
        assert_eq!(each, 40);
        buyer.price_heard(STIM, P, 40);
        assert_eq!(buyer.total(0), Some(120), "40 each for 3");
        assert!(buyer.buy(0, 119).is_err(), "not enough caps");
        let (take, msg) = buyer.buy(0, 500).unwrap();
        assert_eq!(take, 120);
        assert_eq!(buyer.held(), 120);
        let Msg::TradeBuy { deal, item, units, count, each, .. } = msg else { panic!() };
        let (sale, reply) = owner.buy_heard(deal, item, units, count, each, 5);
        assert_eq!(sale, Sale::Sell { item: STIM, units: P, count: 3, each: 40, caps: 120 });
        assert_eq!(reply, None, "the sale is told once the units are out of the inventory");
        assert!(owner.offers.is_empty());
        let Msg::TradeSold { deal, item, units, count, each, groups, .. } = Trade::sold_msg(owner.nonce, deal, item, units, count, each, vec![(Data::default(), 3)]) else { panic!() };
        assert!(buyer.sold(deal, item, units, count, each, groups));
        assert!(!buyer.sold(deal, item, units, count, each, vec![]), "the items come once");
        assert_eq!(buyer.asks[0].state, AskState::Bought);
        assert_eq!(buyer.asks[0].got, vec![(Data::default(), 3)]);
        assert_eq!(buyer.held(), 0);
    }

    #[test]
    fn a_damaged_weapon_is_bought_as_it_is() {
        let (mut buyer, mut owner) = pair();
        // The sound-condition line is not the one the owner has: not asked for.
        assert!(buyer.request(GUN, SOUND, 1).is_err(), "the owner has none at full condition");
        assert!(buyer.request(GUN, P, 1).is_err(), "nor one without a condition");
        assert_eq!(buyer.request(GUN, WORN, 1), Ok(Msg::TradeRequest { nonce: 7, item: GUN, units: WORN, count: 1 }));
        // An ask for the same item's other units is its own ask.
        assert_eq!(buyer.in_stock(GUN, WORN), 1);
        owner.request_heard(GUN, WORN, 1, 1, 200);
        assert_eq!(owner.offers[0].units, WORN);
        owner.price(0);
        buyer.price_heard(GUN, WORN, 200);
        let (_, Msg::TradeBuy { deal, item, units, count, each, .. }) = buyer.buy(0, 500).unwrap() else { panic!() };
        assert_eq!(units, WORN, "the buy names the row it means");
        // The owner has none at those units now (it fixed or sold it): refused.
        let (sale, reply) = owner.buy_heard(deal, item, units, count, each, 0);
        assert_eq!((sale, reply.is_some()), (Sale::Refuse, true));
        // Taken out of the inventory, the unit goes whole: its data, a magazine and an owner too.
        let data = Data { condition: Some(0.37), mods: 1, magazine: Some(4), owner: Some(0x14) };
        let Msg::TradeSold { groups, .. } = Trade::sold_msg(owner.nonce, deal, item, units, count, each, vec![(data, 1)]) else { panic!() };
        assert!(buyer.sold(deal, item, units, count, each, groups));
        assert_eq!(buyer.asks[0].got, vec![(data, 1)], "kept exactly");
    }

    #[test]
    fn what_a_buyer_gets_is_held_to_bounds_and_to_the_count_asked() {
        let wild = Data { condition: Some(9.0), mods: 0xFF, magazine: Some(u16::MAX), owner: Some(1) };
        let got = groups_for(WORN, 2, vec![(wild, 1), (Data::default(), 5)]);
        assert_eq!(got, vec![(wild.clamped(), 1), (Data::default(), 1)], "in bounds, and no more than asked");
        assert!(got.iter().all(|(d, _)| d.in_bounds()));
        // None sent (an owner of an older build): the row's own condition and mods.
        assert_eq!(groups_for(WORN, 3, vec![]), vec![(Data { condition: Some(0.37), mods: 1, ..Default::default() }, 3)]);
        // Fewer than asked: the rest is made up of the row's.
        assert_eq!(groups_for(WORN, 3, vec![(Data { condition: Some(0.37), mods: 1, ..Default::default() }, 1)]).iter().map(|g| g.1).sum::<u16>(), 3);
        assert_eq!(groups_for(P, 2, vec![(Data::default(), 0)]), vec![(Data::default(), 2)], "an empty group is nothing");
    }

    #[test]
    fn a_sale_of_many_groups_stays_whole() {
        let groups: Vec<(Data, u16)> = (0..GROUPS_MAX as u16 + 6).map(|i| (Data { condition: Some(0.5), magazine: Some(i), ..Default::default() }, 1)).collect();
        let (_, owner) = pair();
        let Msg::TradeSold { groups: sent, .. } = Trade::sold_msg(owner.nonce, 1, GUN, SOUND, GROUPS_MAX as u16 + 6, 1, groups) else { panic!() };
        assert_eq!(sent.len(), GROUPS_MAX);
        assert_eq!(sent.iter().map(|g| g.1).sum::<u16>(), GROUPS_MAX as u16 + 6, "every unit still there");
        assert_eq!(sent.last().map(|g| g.0.condition), Some(Some(0.5)), "the joined keep their condition");
    }

    #[test]
    fn a_total_over_the_caps_a_player_can_hold_is_refused_not_wrapped() {
        assert_eq!(cost(PRICE_MAX, u16::MAX), None, "6.5e9 is over i32::MAX");
        assert_eq!(cost(40, 3), Some(120));
        assert_eq!(cost(PRICE_MAX, 21_475), Some(2_147_478_525), "just under i32::MAX");
        assert_eq!(cost(PRICE_MAX, 21_476), None, "just over");
        // The owner refuses such a buy and says so; its items stay.
        let (mut buyer, mut owner) = pair();
        owner.request_heard(STIM, P, u16::MAX, u16::MAX, 10);
        owner.offers[0].each = PRICE_MAX;
        owner.price(0);
        let (sale, back) = owner.buy_heard(1, STIM, P, u16::MAX, PRICE_MAX, u16::MAX);
        assert_eq!(sale, Sale::Refuse);
        assert!(matches!(back, Some(Msg::TradeRefused { .. })));
        assert_eq!(owner.offers.len(), 1, "still for sale");
        // The buyer cannot start one either: no total, no buy, nothing held.
        buyer.asks.push(Ask { item: STIM, units: P, count: u16::MAX, state: AskState::Priced(PRICE_MAX), deal: 0, got: vec![] });
        assert_eq!(buyer.total(buyer.asks.len() - 1), None);
        assert!(buyer.buy(buyer.asks.len() - 1, u32::MAX).is_err());
        assert_eq!(buyer.held(), 0);
    }

    #[test]
    fn a_buy_the_owner_cannot_honour_gives_the_caps_back() {
        let (mut buyer, mut owner) = pair();
        let _ = buyer.request(STIM, P, 2);
        owner.request_heard(STIM, P, 2, 5, 10);
        owner.price(0);
        buyer.price_heard(STIM, P, 10);
        let (_, msg) = buyer.buy(0, 100).unwrap();
        let Msg::TradeBuy { deal, item, units, count, each, .. } = msg else { panic!() };
        // The owner sold or used them meanwhile.
        let (sale, back) = owner.buy_heard(deal, item, units, count, each, 1);
        assert_eq!(sale, Sale::Refuse);
        let Some(Msg::TradeRefused { deal, item, units, count, each, .. }) = back else { panic!() };
        assert_eq!(buyer.refused(deal, item, units, count, each), Some(20));
        assert_eq!(buyer.refused(deal, item, units, count, each), None, "given back once");
        assert_eq!(buyer.held(), 0);
    }

    /// An owner and a buyer with a priced ask of `count` stimpaks at 10 each.
    fn priced(count: u16) -> (Trade, Trade) {
        let (mut buyer, mut owner) = pair();
        let _ = buyer.request(STIM, P, count);
        owner.request_heard(STIM, P, count, 5, 10);
        owner.price(0);
        buyer.price_heard(STIM, P, 10);
        (buyer, owner)
    }

    #[test]
    fn a_deal_is_settled_once_however_often_its_buy_is_heard() {
        let (mut buyer, mut owner) = priced(2);
        let (_, Msg::TradeBuy { deal, item, units, count, each, .. }) = buyer.buy(0, 100).unwrap() else { panic!() };
        assert_eq!(buyer.buy(0, 100), Err("it has no price yet"), "a double press is not a second buy");
        assert_eq!(buyer.held(), 20, "held once");
        let (sale, _) = owner.buy_heard(deal, item, units, count, each, 5);
        assert!(matches!(sale, Sale::Sell { caps: 20, .. }));
        // The same message again (resent, replayed by a guest): nothing to sell, no answer.
        assert_eq!(owner.buy_heard(deal, item, units, count, each, 5), (Sale::Replay, None));
        // Even once the owner offers the same row at the same price again.
        owner.request_heard(STIM, P, 2, 5, 10);
        owner.price(0);
        assert_eq!(owner.buy_heard(deal, item, units, count, each, 5), (Sale::Replay, None), "not sold twice");
        assert_eq!(owner.offers.len(), 1, "the new offer is untouched");
        assert_eq!(owner.buy_heard(0, item, units, count, each, 5), (Sale::Replay, None), "deal 0 is no deal");
        // A refusal is settled once too: the caps come back once, not twice.
        let (mut buyer, mut owner) = priced(2);
        let (_, Msg::TradeBuy { deal, item, units, count, each, .. }) = buyer.buy(0, 100).unwrap() else { panic!() };
        let (sale, Some(Msg::TradeRefused { deal: said, .. })) = owner.buy_heard(deal, item, units, count, each, 0) else { panic!() };
        assert_eq!((sale, said), (Sale::Refuse, deal));
        assert_eq!(owner.buy_heard(deal, item, units, count, each, 0), (Sale::Replay, None), "refused once, not twice");
        assert_eq!(buyer.refused(deal, item, units, count, each), Some(20));
        assert_eq!(buyer.refused(deal, item, units, count, each), None);
    }

    #[test]
    fn a_sale_or_refusal_settles_only_the_deal_it_names() {
        let (mut buyer, _) = priced(2);
        let (_, Msg::TradeBuy { deal, item, units, count, each, .. }) = buyer.buy(0, 100).unwrap() else { panic!() };
        assert!(!buyer.sold(deal + 1, item, units, count, each, vec![]), "another deal's sale gives nothing");
        assert_eq!(buyer.refused(deal + 1, item, units, count, each), None, "another deal's refusal gives no caps back");
        assert_eq!(buyer.held(), 20);
        assert!(buyer.sold(deal, item, units, count, each, vec![(Data::default(), 2)]));
        assert!(!buyer.sold(deal, item, units, count, each, vec![(Data::default(), 2)]), "a replayed sale gives nothing more");
        assert_eq!(buyer.refused(deal, item, units, count, each), None, "and a refusal after a sale takes nothing back");
        // The next buy has its own deal.
        let _ = buyer.request(STIM, P, 1);
        buyer.price_heard(STIM, P, 10);
        let (_, Msg::TradeBuy { deal: next, .. }) = buyer.buy(0, 100).unwrap() else { panic!() };
        assert!(next > deal);
    }

    #[test]
    fn the_deals_an_owner_remembers_are_bounded() {
        let (_, mut owner) = priced(1);
        for d in 1..=(DEALS_KEPT as u32 + 50) {
            let _ = owner.buy_heard(d, STIM, P, 1, 10, 0);
        }
        assert_eq!(owner.settled.len(), DEALS_KEPT);
        assert_eq!(owner.settled.first(), Some(&51), "the oldest are forgotten");
    }

    #[test]
    fn a_partial_stack_buy_moves_exactly_the_count_asked() {
        let (mut buyer, mut owner) = priced(2);
        let (take, Msg::TradeBuy { deal, item, units, count, each, .. }) = buyer.buy(0, 100).unwrap() else { panic!() };
        assert_eq!((take, count), (20, 2), "2 of the 5, at 10 each");
        let (Sale::Sell { count: n, caps, .. }, _) = owner.buy_heard(deal, item, units, count, each, 5) else { panic!() };
        assert_eq!((n, caps), (2, 20));
        // The owner hands over two units of two conditions in the one row's groups; the
        // buyer gets exactly 2, each group as it was.
        let a = Data { condition: Some(0.5), magazine: Some(0), ..Default::default() };
        let b = Data { condition: Some(0.5), owner: Some(0x14), ..Default::default() };
        assert!(buyer.sold(deal, item, units, count, each, vec![(a, 1), (b, 1), (Data::default(), 3)]));
        assert_eq!(buyer.asks[0].got, vec![(a, 1), (b, 1)], "no more than asked, per-unit data not merged");
    }

    #[test]
    fn a_changed_price_or_count_is_not_bought_at_the_old_one() {
        let (mut buyer, mut owner) = pair();
        let _ = buyer.request(STIM, P, 2);
        owner.request_heard(STIM, P, 2, 5, 10);
        owner.price(0);
        // The buyer pays 10 each but the owner has since asked 12.
        owner.nudge(0, 2);
        owner.price(0);
        let (sale, _) = owner.buy_heard(1, STIM, P, 2, 10, 5);
        assert_eq!(sale, Sale::Refuse);
        // Declined: the buyer cannot buy it.
        owner.decline(0);
        buyer.price_heard(STIM, P, 0);
        assert_eq!(buyer.asks[0].state, AskState::Declined);
        assert!(buyer.buy(0, 1_000).is_err());
        // Asked again for more: a fresh wait for a price.
        let _ = buyer.request(STIM, P, 4);
        assert_eq!(buyer.asks, vec![Ask { item: STIM, units: P, count: 4, state: AskState::Waiting, deal: 0, got: vec![] }]);
        owner.request_heard(STIM, P, 9, 5, 10);
        assert_eq!(owner.offers[0].count, 5, "no more than the owner has");
        owner.request_heard(STIM, P, 1, 0, 10);
        assert!(owner.offers.is_empty(), "none left: no offer");
    }

    #[test]
    fn a_price_for_one_row_is_not_the_price_of_another_of_the_same_item() {
        let (mut buyer, mut owner) = pair();
        buyer.stock.push((GUN, SOUND, 1));
        let _ = buyer.request(GUN, WORN, 1);
        let _ = buyer.request(GUN, SOUND, 1);
        buyer.price_heard(GUN, SOUND, 500);
        assert_eq!(buyer.asks[0].state, AskState::Waiting, "the damaged one's price has not come");
        assert_eq!(buyer.asks[1].state, AskState::Priced(500));
        // The owner's side: a buy at the sound one's price does not sell the damaged one.
        owner.request_heard(GUN, WORN, 1, 1, 50);
        owner.price(0);
        let (sale, _) = owner.buy_heard(1, GUN, SOUND, 1, 50, 1);
        assert_eq!(sale, Sale::Refuse);
    }
}
