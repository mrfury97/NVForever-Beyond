//! What two players say to each other for the interaction wheel: one [`Msg`] per action
//! of the game [`crate::coop_tables::game::SOCIAL`], its table the player it is for
//! (`nvf_coop::action`: on the reliable stream, through the host, which checks each).
//! Little-endian, a kind byte first; a blob that does not parse is ignored.
//!
//! A trade names its items by base form and [`Units`] (the barter menu's rows: a weapon's
//! or armour's condition and its mods), so a damaged weapon and a sound one are two rows,
//! and what a sale hands over carries each unit's whole extra data ([`Data`]).

use fnv_util::words::tr;
use crate::coop_tables::{R, W};

/// What tells one row of a trade's lists from another of the same item, as the barter
/// menu's rows do (`crate::menu::model::Row::units`): a weapon's or armour's condition
/// (`at`: a fraction; `None` for other items, every unit of which is one row) and the
/// attached weapon mods (flag bits 1, 2, 4).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Units {
    pub at: Option<f32>,
    pub mods: u8,
}

impl Units {
    /// The three mod slots' flags.
    pub const MODS_MASK: u8 = 7;

    /// The condition within 0 and 1 and only mod flags there are.
    pub fn in_bounds(&self) -> bool {
        self.at.is_none_or(|a| (0.0..=1.0).contains(&a)) && self.mods & !Self::MODS_MASK == 0
    }

    /// The inventory's pick of these units (`fnv_sim::inventory::Pick::row`).
    pub fn pick(&self) -> fnv_sim::Pick {
        fnv_sim::Pick::row(self.at, self.mods & Self::MODS_MASK)
    }

    fn write(&self, w: &mut W) {
        w.u8(u8::from(self.at.is_some()) | (self.mods & Self::MODS_MASK) << 1);
        if let Some(a) = self.at {
            w.f32(a);
        }
    }

    fn read(r: &mut R) -> Option<Units> {
        let f = r.u8()?;
        if f >> 4 != 0 {
            return None;
        }
        let at = if f & 1 != 0 { Some(r.f32()?) } else { None };
        Some(Units { at, mods: f >> 1 & Self::MODS_MASK })
    }
}

/// What one group of units a sale hands over carries beyond [`Units`]: the whole of the
/// inventory entry's extra data that a move between inventories keeps (the condition and
/// mods the units were listed with, the magazine a weapon was put away with, the owner),
/// as `nvf_coop::repl::ItemData` carries a dropped item's.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Data {
    pub condition: Option<f32>,
    pub mods: u8,
    pub magazine: Option<u16>,
    pub owner: Option<u32>,
}

impl Data {
    /// The most rounds a saved magazine may hold (as `nvf_coop::repl::ItemData`).
    pub const MAGAZINE_MAX: u16 = 4096;

    pub fn in_bounds(&self) -> bool {
        self.condition.is_none_or(|c| (0.0..=1.0).contains(&c)) && self.mods & !Units::MODS_MASK == 0 && self.magazine.is_none_or(|m| m <= Self::MAGAZINE_MAX)
    }

    /// What an inventory entry carries, as a sale hands it over: everything a move between
    /// inventories keeps (`fnv_sim::inventory::Extra`) but being worn and a planted charge.
    pub fn of(e: &fnv_sim::inventory::Extra) -> Data {
        Data { condition: e.condition, mods: e.mods, magazine: e.magazine.map(|m| m.min(u32::from(u16::MAX)) as u16), owner: e.owner.map(|o| o.0) }
    }

    /// The inventory entry's extra data for what was heard, held to bounds, its mods only
    /// those in `slots` (the item's own mod slots, flag bits), a condition of 1 or more
    /// kept as none as the inventory keeps it.
    pub fn extra(self, slots: u8) -> fnv_sim::inventory::Extra {
        let d = self.clamped();
        fnv_sim::inventory::Extra { condition: d.condition.filter(|c| *c < 1.0), owner: d.owner.map(fnv_sim::FormId), mods: d.mods & slots, magazine: d.magazine.map(u32::from), ..Default::default() }
    }

    /// The nearest values in bounds.
    pub fn clamped(self) -> Data {
        Data { condition: self.condition.map(|c| c.clamp(0.0, 1.0)), mods: self.mods & Units::MODS_MASK, magazine: self.magazine.map(|m| m.min(Self::MAGAZINE_MAX)), owner: self.owner }
    }

    fn write(&self, w: &mut W) {
        w.u8(u8::from(self.condition.is_some()) | u8::from(self.mods != 0) << 1 | u8::from(self.magazine.is_some()) << 2 | u8::from(self.owner.is_some()) << 3);
        if let Some(c) = self.condition {
            w.f32(c);
        }
        if self.mods != 0 {
            w.u8(self.mods);
        }
        if let Some(m) = self.magazine {
            w.u16(m);
        }
        if let Some(o) = self.owner {
            w.u32(o);
        }
    }

    fn read(r: &mut R) -> Option<Data> {
        let f = r.u8()?;
        if f >> 4 != 0 {
            return None;
        }
        Some(Data {
            condition: if f & 1 != 0 { Some(r.f32()?) } else { None },
            mods: if f & 2 != 0 { r.u8()? } else { 0 },
            magazine: if f & 4 != 0 { Some(r.u16()?) } else { None },
            owner: if f & 8 != 0 { Some(r.u32()?) } else { None },
        })
    }
}

/// What a trade's stock lists: an item, its units, how many.
pub type Line = (u32, Units, u16);

/// The most groups of units one sale hands over (each its own condition, mods, magazine or
/// owner) [design: a stack's units seldom differ in more than a few ways; more groups are joined, `trade::fit_groups`].
pub const GROUPS_MAX: usize = 24;

/// What an invitation asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Duel,
    Trade,
    Caravan,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Duel, Kind::Trade, Kind::Caravan];

    pub fn code(self) -> u8 {
        match self {
            Kind::Duel => 1,
            Kind::Trade => 2,
            Kind::Caravan => 3,
        }
    }

    pub fn of(c: u8) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.code() == c)
    }

    /// The wheel's word for it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Duel => tr("Duel"),
            Kind::Trade => tr("Trade"),
            Kind::Caravan => tr("Play Caravan"),
        }
    }
}

/// A Caravan move on the wire, in the sender's own frame: its side is 0 and the other
/// player's is 1. The receiver turns the sides round ([`CaravanMove::flipped`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaravanMove {
    Play { card: u8, side: u8, track: u8, on: Option<u8> },
    Discard { card: u8 },
    DiscardTrack { track: u8 },
}

impl CaravanMove {
    /// The sender's own move, as its game has it. `None` when a number does not fit a byte.
    pub fn of(m: fnv_game::caravan::Move) -> Option<CaravanMove> {
        use fnv_game::caravan::Move;
        let b = |n: usize| u8::try_from(n).ok();
        Some(match m {
            Move::Play { card, side, track, on } => CaravanMove::Play { card: b(card)?, side: b(side)?, track: b(track)?, on: match on {
                Some(i) => Some(b(i)?),
                None => None,
            } },
            Move::Discard { card } => CaravanMove::Discard { card: b(card)? },
            Move::DiscardTrack { track } => CaravanMove::DiscardTrack { track: b(track)? },
        })
    }

    /// The move's numbers lie within the board: a card of the hand, one of the two sides,
    /// one of the tracks [design: the host's check of a guest's message,
    /// `nvforever::coop::social`]. The place on a caravan (`on`) has no bound of its own:
    /// the rules set no longest caravan (a caravan holds cards until the deck runs out,
    /// and a deck is every card a player owns, in pages), so the host never drops a legal
    /// move for it; a place that does not exist is refused by the receiving game's rules
    /// (`fnv_game::caravan::Game::apply`).
    pub fn in_bounds(&self) -> bool {
        use fnv_game::caravan::{HAND, TRACKS};
        match *self {
            CaravanMove::Play { card, side, track, .. } => usize::from(card) < HAND && side <= 1 && usize::from(track) < TRACKS,
            CaravanMove::Discard { card } => usize::from(card) < HAND,
            CaravanMove::DiscardTrack { track } => usize::from(track) < TRACKS,
        }
    }

    /// The move as the receiving game has it: the sides swapped, so what the sender called
    /// its own caravans are the receiver's opponent's.
    pub fn flipped(self) -> fnv_game::caravan::Move {
        use fnv_game::caravan::Move;
        match self {
            CaravanMove::Play { card, side, track, on } => Move::Play { card: card as usize, side: fnv_game::caravan::Game::other(side as usize), track: track as usize, on: on.map(usize::from) },
            CaravanMove::Discard { card } => Move::Discard { card: card as usize },
            CaravanMove::DiscardTrack { track } => Move::DiscardTrack { track: track as usize },
        }
    }
}

/// The most cards one deck message carries (4 bytes each, under the table blob's limit);
/// a longer deck goes in several pages ([`deck_pages`], [`DeckPages`]).
pub const DECK_PAGE: usize = 200;

/// The most stock lines one message carries (11 bytes each at the most, under the table
/// blob's limit).
pub const STOCK_PAGE: usize = 90;

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Would you like to …? `nonce` names the session from here on.
    Invite { kind: Kind, nonce: u16 },
    Answer { nonce: u16, yes: bool },
    /// The session is over for the sender (it left, cancelled, went away).
    Quit { nonce: u16 },
    /// Duel: the sender is in position (back turned, far enough, a pistol), or not.
    DuelReady { nonce: u16, ready: bool },
    /// Duel, from the challenger: freeze now; the draw comes after `delay_ms`.
    DuelFreeze { nonce: u16, delay_ms: u16 },
    /// Duel: the sender's shot hit.
    DuelHit { nonce: u16 },
    /// Duel, from the challenger: who won (a player id; 255 nobody).
    DuelOver { nonce: u16, winner: u8 },
    /// Duel, from the loser to every player: its own game threw its body with this
    /// velocity (whole game units a second, game space), so every copy of it is thrown
    /// the same [design: the propulsion is sent to all players].
    Thrown { nonce: u16, velocity: [i32; 3] },
    /// Trade: send me what you carry.
    TradeBrowse { nonce: u16 },
    /// Trade: what the sender carries (item, units, count), page `page` of `pages`.
    TradeStock { nonce: u16, page: u8, pages: u8, items: Vec<Line> },
    /// Trade: the sender would like `count` of `item`'s `units`.
    TradeRequest { nonce: u16, item: u32, units: Units, count: u16 },
    /// Trade: the owner's price for each of `item`'s `units` asked for (0: it will not sell).
    TradePrice { nonce: u16, item: u32, units: Units, each: u32 },
    /// Trade: deal `deal` (a number the buyer makes once for each buy: the owner settles
    /// a deal once, so a resent or replayed message pays and takes nothing twice) --
    /// the requester pays `each` × `count` caps for `item`'s `units` (its caps are
    /// held).
    TradeBuy { nonce: u16, deal: u32, item: u32, units: Units, count: u16, each: u32 },
    /// Trade: the owner gave the items and took the caps. `groups` are the units handed
    /// over, each group with its own extra data (condition, mods, magazine, owner) and
    /// count, together `count`: the buyer's inventory gets them as they were.
    TradeSold { nonce: u16, deal: u32, item: u32, units: Units, count: u16, each: u32, groups: Vec<(Data, u16)> },
    /// Trade: the owner could not sell (it no longer has them, the price changed).
    TradeRefused { nonce: u16, deal: u32, item: u32, units: Units, count: u16, each: u32 },
    /// Caravan: page `page` of `pages` of the sender's deck (card forms).
    CaravanDeck { nonce: u16, page: u8, pages: u8, cards: Vec<u32> },
    /// Caravan: the sender's move.
    CaravanMove { nonce: u16, mv: CaravanMove },
    /// Caravan: the sender's caps, and the stake it offers, if it has made an offer;
    /// `agreed`: the inviter announces that `offer` is the stake (`crate::stake`).
    CaravanBet { nonce: u16, funds: u32, offer: Option<u32>, agreed: bool },
}

impl Msg {
    pub fn nonce(&self) -> u16 {
        match self {
            Msg::Invite { nonce, .. }
            | Msg::Answer { nonce, .. }
            | Msg::Quit { nonce }
            | Msg::DuelReady { nonce, .. }
            | Msg::DuelFreeze { nonce, .. }
            | Msg::DuelHit { nonce }
            | Msg::DuelOver { nonce, .. }
            | Msg::Thrown { nonce, .. }
            | Msg::TradeBrowse { nonce }
            | Msg::TradeStock { nonce, .. }
            | Msg::TradeRequest { nonce, .. }
            | Msg::TradePrice { nonce, .. }
            | Msg::TradeBuy { nonce, .. }
            | Msg::TradeSold { nonce, .. }
            | Msg::TradeRefused { nonce, .. }
            | Msg::CaravanDeck { nonce, .. }
            | Msg::CaravanMove { nonce, .. }
            | Msg::CaravanBet { nonce, .. } => *nonce,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Msg::Invite { kind, nonce } => w.u8(1).u16(*nonce).u8(kind.code()),
            Msg::Answer { nonce, yes } => w.u8(2).u16(*nonce).u8(*yes as u8),
            Msg::Quit { nonce } => w.u8(3).u16(*nonce),
            Msg::DuelReady { nonce, ready } => w.u8(10).u16(*nonce).u8(*ready as u8),
            Msg::DuelFreeze { nonce, delay_ms } => w.u8(11).u16(*nonce).u16(*delay_ms),
            Msg::DuelHit { nonce } => w.u8(12).u16(*nonce),
            Msg::DuelOver { nonce, winner } => w.u8(13).u16(*nonce).u8(*winner),
            Msg::Thrown { nonce, velocity } => w.u8(14).u16(*nonce).u32(velocity[0] as u32).u32(velocity[1] as u32).u32(velocity[2] as u32),
            Msg::TradeBrowse { nonce } => w.u8(20).u16(*nonce),
            Msg::TradeStock { nonce, page, pages, items } => {
                w.u8(21).u16(*nonce).u8(*page).u8(*pages).u8(items.len().min(STOCK_PAGE) as u8);
                for (f, units, n) in items.iter().take(STOCK_PAGE) {
                    w.u32(*f);
                    units.write(&mut w);
                    w.u16(*n);
                }
                &mut w
            }
            Msg::TradeRequest { nonce, item, units, count } => {
                w.u8(22).u16(*nonce).u32(*item);
                units.write(&mut w);
                w.u16(*count)
            }
            Msg::TradePrice { nonce, item, units, each } => {
                w.u8(23).u16(*nonce).u32(*item);
                units.write(&mut w);
                w.u32(*each)
            }
            Msg::TradeBuy { nonce, deal, item, units, count, each } => {
                w.u8(24).u16(*nonce).u32(*deal).u32(*item);
                units.write(&mut w);
                w.u16(*count).u32(*each)
            }
            Msg::TradeSold { nonce, deal, item, units, count, each, groups } => {
                w.u8(25).u16(*nonce).u32(*deal).u32(*item);
                units.write(&mut w);
                w.u16(*count).u32(*each).u8(groups.len().min(GROUPS_MAX) as u8);
                for (d, n) in groups.iter().take(GROUPS_MAX) {
                    d.write(&mut w);
                    w.u16(*n);
                }
                &mut w
            }
            Msg::TradeRefused { nonce, deal, item, units, count, each } => {
                w.u8(26).u16(*nonce).u32(*deal).u32(*item);
                units.write(&mut w);
                w.u16(*count).u32(*each)
            }
            Msg::CaravanDeck { nonce, page, pages, cards } => {
                w.u8(30).u16(*nonce).u8(*page).u8(*pages).u8(cards.len().min(DECK_PAGE) as u8);
                for c in cards.iter().take(DECK_PAGE) {
                    w.u32(*c);
                }
                &mut w
            }
            Msg::CaravanMove { nonce, mv } => match *mv {
                CaravanMove::Play { card, side, track, on } => w.u8(31).u16(*nonce).u8(0).u8(card).u8(side).u8(track).u8(on.map_or(0, |_| 1)).u8(on.unwrap_or(0)),
                CaravanMove::Discard { card } => w.u8(31).u16(*nonce).u8(1).u8(card),
                CaravanMove::DiscardTrack { track } => w.u8(31).u16(*nonce).u8(2).u8(track),
            },
            Msg::CaravanBet { nonce, funds, offer, agreed } => w.u8(32).u16(*nonce).u32(*funds).u32(offer.unwrap_or(0)).u8(offer.is_some() as u8 | (*agreed as u8) << 1),
        };
        w.0
    }

    pub fn decode(b: &[u8]) -> Option<Msg> {
        let mut r = R(b);
        let kind = r.u8()?;
        let nonce = r.u16()?;
        let m = match kind {
            1 => Msg::Invite { nonce, kind: Kind::of(r.u8()?)? },
            2 => Msg::Answer { nonce, yes: r.u8()? != 0 },
            3 => Msg::Quit { nonce },
            10 => Msg::DuelReady { nonce, ready: r.u8()? != 0 },
            11 => Msg::DuelFreeze { nonce, delay_ms: r.u16()? },
            12 => Msg::DuelHit { nonce },
            13 => Msg::DuelOver { nonce, winner: r.u8()? },
            14 => Msg::Thrown { nonce, velocity: [r.u32()? as i32, r.u32()? as i32, r.u32()? as i32] },
            20 => Msg::TradeBrowse { nonce },
            21 => {
                let (page, pages, n) = (r.u8()?, r.u8()?, r.u8()? as usize);
                if n > STOCK_PAGE || page >= pages {
                    return None;
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push((r.u32()?, Units::read(&mut r)?, r.u16()?));
                }
                Msg::TradeStock { nonce, page, pages, items }
            }
            22 => Msg::TradeRequest { nonce, item: r.u32()?, units: Units::read(&mut r)?, count: r.u16()? },
            23 => Msg::TradePrice { nonce, item: r.u32()?, units: Units::read(&mut r)?, each: r.u32()? },
            24 => Msg::TradeBuy { nonce, deal: r.u32()?, item: r.u32()?, units: Units::read(&mut r)?, count: r.u16()?, each: r.u32()? },
            25 => {
                let (deal, item, units, count, each) = (r.u32()?, r.u32()?, Units::read(&mut r)?, r.u16()?, r.u32()?);
                let n = r.u8()? as usize;
                if n > GROUPS_MAX {
                    return None;
                }
                let mut groups = Vec::with_capacity(n);
                for _ in 0..n {
                    groups.push((Data::read(&mut r)?, r.u16()?));
                }
                Msg::TradeSold { nonce, deal, item, units, count, each, groups }
            }
            26 => Msg::TradeRefused { nonce, deal: r.u32()?, item: r.u32()?, units: Units::read(&mut r)?, count: r.u16()?, each: r.u32()? },
            30 => {
                let (page, pages, n) = (r.u8()?, r.u8()?, r.u8()? as usize);
                if n > DECK_PAGE || page >= pages {
                    return None;
                }
                let mut cards = Vec::with_capacity(n);
                for _ in 0..n {
                    cards.push(r.u32()?);
                }
                Msg::CaravanDeck { nonce, page, pages, cards }
            }
            31 => {
                let mv = match r.u8()? {
                    0 => {
                        let (card, side, track, has, on) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?);
                        if side > 1 || has > 1 {
                            return None;
                        }
                        CaravanMove::Play { card, side, track, on: (has == 1).then_some(on) }
                    }
                    1 => CaravanMove::Discard { card: r.u8()? },
                    2 => CaravanMove::DiscardTrack { track: r.u8()? },
                    _ => return None,
                };
                Msg::CaravanMove { nonce, mv }
            }
            32 => {
                let (funds, offer, flags) = (r.u32()?, r.u32()?, r.u8()?);
                if flags > 3 {
                    return None;
                }
                Msg::CaravanBet { nonce, funds, offer: (flags & 1 == 1).then_some(offer), agreed: flags & 2 == 2 }
            }
            _ => return None,
        };
        r.done().then_some(m)
    }
}

/// A deck as the messages that carry it, a page of [`DECK_PAGE`] cards each (one page,
/// empty, for no cards). More than 255 pages are not made: nobody owns that many cards.
pub fn deck_pages(nonce: u16, cards: &[u32]) -> Vec<Msg> {
    let chunks: Vec<&[u32]> = if cards.is_empty() { vec![&[]] } else { cards.chunks(DECK_PAGE).take(255).collect() };
    let pages = chunks.len() as u8;
    chunks.into_iter().enumerate().map(|(i, c)| Msg::CaravanDeck { nonce, page: i as u8, pages, cards: c.to_vec() }).collect()
}

/// The pages of the other player's deck as they come, in whatever order, until all are in.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeckPages {
    of: u8,
    got: std::collections::BTreeMap<u8, Vec<u32>>,
}

impl DeckPages {
    /// A page heard; the whole deck once every page is in (and the pages start over).
    pub fn push(&mut self, page: u8, pages: u8, cards: Vec<u32>) -> Option<Vec<u32>> {
        if pages != self.of {
            *self = DeckPages { of: pages, ..Default::default() };
        }
        self.got.insert(page, cards);
        if self.got.len() < pages as usize {
            return None;
        }
        let deck = std::mem::take(&mut self.got).into_values().flatten().collect();
        self.of = 0;
        Some(deck)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    proptest::proptest! {
        /// Any blob a player's game sends (#4948): no panic, and what decodes encodes to
        /// bytes that decode the same.
        #[test]
        fn any_blob_decodes_or_is_refused(b in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..300)) {
            for k in 0..=255u8 {
                let mut b = b.clone();
                if let Some(x) = b.first_mut() { *x = k; }
                if let Some(m) = Msg::decode(&b) {
                    proptest::prop_assert_eq!(Msg::decode(&m.encode()), Some(m));
                }
            }
        }
    }

    /// A weapon at 41 %, with its first and third mod, put away with 7 rounds, owned.
    const DAMAGED: Units = Units { at: Some(0.41), mods: 5 };
    const DATA: Data = Data { condition: Some(0.41), mods: 5, magazine: Some(7), owner: Some(0x0001_3BA3) };

    #[test]
    fn every_message_comes_back_whole() {
        let all = [
            Msg::Invite { kind: Kind::Trade, nonce: 7 },
            Msg::Answer { nonce: 7, yes: true },
            Msg::Answer { nonce: 7, yes: false },
            Msg::Quit { nonce: 65_535 },
            Msg::DuelReady { nonce: 1, ready: true },
            Msg::DuelFreeze { nonce: 1, delay_ms: 6_999 },
            Msg::DuelHit { nonce: 1 },
            Msg::DuelOver { nonce: 1, winner: 255 },
            Msg::Thrown { nonce: 1, velocity: [-226, 226, 180] },
            Msg::TradeBrowse { nonce: 2 },
            Msg::TradeStock { nonce: 2, page: 0, pages: 2, items: vec![(0x0001_5169, Units::default(), 3), (0xF, Units::default(), 1)] },
            Msg::TradeRequest { nonce: 2, item: 0x0001_5169, units: Units::default(), count: 2 },
            Msg::TradePrice { nonce: 2, item: 0x0001_5169, units: Units::default(), each: 45 },
            Msg::TradeBuy { nonce: 2, deal: 9, item: 0x0001_5169, units: Units::default(), count: 2, each: 45 },
            Msg::TradeSold { nonce: 2, deal: 9, item: 0x0001_5169, units: Units::default(), count: 2, each: 45, groups: vec![(Data::default(), 2)] },
            Msg::TradeRefused { nonce: 2, deal: 9, item: 0x0001_5169, units: Units::default(), count: 2, each: 45 },
            // A damaged, modded weapon: its units and its data go whole, in every message.
            Msg::TradeStock { nonce: 2, page: 0, pages: 1, items: vec![(0x0001_5169, DAMAGED, 1), (0x0001_5169, Units { at: Some(1.0), mods: 0 }, 2)] },
            Msg::TradeRequest { nonce: 2, item: 0x0001_5169, units: DAMAGED, count: 1 },
            Msg::TradePrice { nonce: 2, item: 0x0001_5169, units: DAMAGED, each: 45 },
            Msg::TradeBuy { nonce: 2, deal: 9, item: 0x0001_5169, units: DAMAGED, count: 1, each: 45 },
            Msg::TradeSold { nonce: 2, deal: 9, item: 0x0001_5169, units: DAMAGED, count: 3, each: 45, groups: vec![(DATA, 1), (Data { magazine: Some(0), ..DATA }, 2)] },
            Msg::TradeRefused { nonce: 2, deal: 9, item: 0x0001_5169, units: DAMAGED, count: 1, each: 45 },
            Msg::Invite { kind: Kind::Caravan, nonce: 9 },
            Msg::CaravanDeck { nonce: 3, page: 0, pages: 1, cards: vec![0x0015_D7A2, 0x0010_0000, 7] },
            Msg::CaravanDeck { nonce: 3, page: 1, pages: 2, cards: Vec::new() },
            Msg::CaravanMove { nonce: 3, mv: CaravanMove::Play { card: 7, side: 1, track: 2, on: Some(4) } },
            Msg::CaravanMove { nonce: 3, mv: CaravanMove::Play { card: 0, side: 0, track: 0, on: None } },
            Msg::CaravanMove { nonce: 3, mv: CaravanMove::Discard { card: 5 } },
            Msg::CaravanMove { nonce: 3, mv: CaravanMove::DiscardTrack { track: 2 } },
            Msg::CaravanBet { nonce: 3, funds: 1_234, offer: None, agreed: false },
            Msg::CaravanBet { nonce: 3, funds: u32::MAX, offer: Some(0), agreed: false },
            Msg::CaravanBet { nonce: 3, funds: 50, offer: Some(u32::MAX), agreed: true },
        ];
        for m in all {
            let b = m.encode();
            assert!(b.len() <= nvf_coop_blob_limit(), "{m:?} is too long");
            assert_eq!(Msg::decode(&b), Some(m.clone()), "{m:?}");
            assert_eq!(Msg::decode(&b[..b.len() - 1]), None, "{m:?} cut short");
        }
        assert_eq!(Msg::decode(&[99, 0, 0]), None);
        assert_eq!(Msg::decode(&[1, 0, 0, 9]), None, "an unknown kind of invitation");
        assert_eq!(Msg::decode(&[31, 0, 0, 3, 0]), None, "an unknown kind of move");
        assert_eq!(Msg::decode(&[31, 0, 0, 0, 1, 2, 0, 0, 0]), None, "a play on a third side");
        assert_eq!(Msg::decode(&[32, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 4]), None, "an unknown flag");
    }

    #[test]
    fn a_plain_unit_costs_one_byte_and_a_damaged_one_five() {
        let len = |units| Msg::TradeRequest { nonce: 2, item: 1, units, count: 1 }.encode().len();
        assert_eq!(len(Units::default()) + 4, len(Units { at: Some(0.5), mods: 0 }), "the condition is a float");
        assert_eq!(len(Units::default()), len(Units { at: None, mods: 7 }), "the mods are in the flag byte");
    }

    #[test]
    fn units_and_data_out_of_bounds_do_not_pass_and_non_numbers_do_not_parse() {
        assert!(Units::default().in_bounds() && DAMAGED.in_bounds() && DATA.in_bounds());
        assert!(!Units { at: Some(1.5), mods: 0 }.in_bounds() && !Units { at: Some(-0.5), mods: 0 }.in_bounds());
        assert!(!Data { condition: Some(2.0), ..Default::default() }.in_bounds());
        assert!(!Data { mods: 8, ..Default::default() }.in_bounds());
        assert!(!Data { magazine: Some(Data::MAGAZINE_MAX + 1), ..Default::default() }.in_bounds());
        assert!(Data { condition: Some(2.0), mods: 9, magazine: Some(u16::MAX), owner: Some(1) }.clamped().in_bounds());
        for bad in [f32::NAN, f32::INFINITY] {
            let units = Units { at: Some(bad), mods: 0 };
            assert_eq!(Msg::decode(&Msg::TradeRequest { nonce: 1, item: 1, units, count: 1 }.encode()), None);
            let data = Data { condition: Some(bad), ..Default::default() };
            assert_eq!(Msg::decode(&Msg::TradeSold { nonce: 1, deal: 9, item: 1, units: Units::default(), count: 1, each: 1, groups: vec![(data, 1)] }.encode()), None);
        }
        // An unknown flag does not parse; nor do more groups than a sale hands over.
        let mut b = Msg::TradeRequest { nonce: 1, item: 1, units: Units::default(), count: 1 }.encode();
        b[7] = 0x10;
        assert_eq!(Msg::decode(&b), None);
        let mut b = Msg::TradeSold { nonce: 1, deal: 9, item: 1, units: Units::default(), count: 1, each: 1, groups: vec![(Data::default(), 1)] }.encode();
        let at = b.len() - 4; // the groups' count: before the one group's flag byte and count
        b[at] = (GROUPS_MAX + 1) as u8;
        assert_eq!(Msg::decode(&b), None);
    }

    /// The co-op wire's limit for an action's blob (`nvf_coop::action::BLOB_MAX`).
    fn nvf_coop_blob_limit() -> usize {
        1024
    }

    #[test]
    fn a_full_stock_page_fits_the_wire() {
        // The longest line: a condition and mods; the longest sale: every group with all four.
        let stock = Msg::TradeStock { nonce: 1, page: 0, pages: 1, items: vec![(1, DAMAGED, 1); STOCK_PAGE] };
        assert!(stock.encode().len() <= nvf_coop_blob_limit());
        let sold = Msg::TradeSold { nonce: 1, deal: 9, item: 1, units: DAMAGED, count: GROUPS_MAX as u16, each: 1, groups: vec![(DATA, 1); GROUPS_MAX] };
        assert!(sold.encode().len() <= nvf_coop_blob_limit());
    }

    #[test]
    fn a_full_deck_page_fits_the_wire() {
        let deck = Msg::CaravanDeck { nonce: 1, page: 0, pages: 1, cards: vec![u32::MAX; DECK_PAGE] };
        assert!(deck.encode().len() <= nvf_coop_blob_limit());
        assert_eq!(Msg::decode(&deck.encode()), Some(deck));
    }

    #[test]
    fn a_deck_of_any_size_is_paged_and_comes_back_whole() {
        for len in [0usize, 30, 54, DECK_PAGE, DECK_PAGE + 1, 3 * DECK_PAGE + 7] {
            let deck: Vec<u32> = (0..len as u32).map(|i| 0x0010_0000 + i * 3).collect();
            let pages = deck_pages(9, &deck);
            assert_eq!(pages.len(), len.div_ceil(DECK_PAGE).max(1), "{len} cards");
            let mut asm = DeckPages::default();
            let mut done = None;
            // The last page first: the order does not matter.
            for m in pages.iter().rev() {
                let b = m.encode();
                assert!(b.len() <= nvf_coop_blob_limit(), "a page of {len} cards is too long");
                let Some(Msg::CaravanDeck { page, pages, cards, .. }) = Msg::decode(&b) else { panic!("{m:?}") };
                assert!(done.is_none(), "complete before the last page");
                done = asm.push(page, pages, cards);
            }
            assert_eq!(done, Some(deck), "{len} cards");
        }
    }

    #[test]
    fn a_page_heard_twice_or_a_new_deck_starts_over() {
        let mut asm = DeckPages::default();
        assert_eq!(asm.push(0, 2, vec![1]), None);
        assert_eq!(asm.push(0, 2, vec![1]), None, "the same page again is no more");
        // Another deck begins (a different page count): the old pages are dropped.
        assert_eq!(asm.push(0, 3, vec![5]), None);
        assert_eq!(asm.push(2, 3, vec![7]), None);
        assert_eq!(asm.push(1, 3, vec![6]), Some(vec![5, 6, 7]));
    }

    #[test]
    fn a_long_caravan_still_takes_a_move() {
        // A caravan can be longer than 16 cards (low cards, a deck of every card owned).
        for on in [0u8, 15, 16, 17, 40, 200, 255] {
            assert!(CaravanMove::Play { card: 7, side: 1, track: 2, on: Some(on) }.in_bounds(), "a place {on} deep");
        }
        assert!(!CaravanMove::Play { card: 8, side: 0, track: 0, on: None }.in_bounds(), "a ninth card of the hand");
        assert!(!CaravanMove::Play { card: 0, side: 2, track: 0, on: None }.in_bounds(), "a third side");
        assert!(!CaravanMove::DiscardTrack { track: 3 }.in_bounds(), "a fourth track");
    }

    #[test]
    fn a_move_is_turned_round_for_the_other_game() {
        use fnv_game::caravan::Move;
        let mine = Move::Play { card: 3, side: 1, track: 2, on: Some(1) };
        let wire = CaravanMove::of(mine).unwrap();
        assert_eq!(wire.flipped(), Move::Play { card: 3, side: 0, track: 2, on: Some(1) }, "the sender's opponent's caravan is the receiver's own");
        let own = Move::Play { card: 0, side: 0, track: 1, on: None };
        assert_eq!(CaravanMove::of(own).unwrap().flipped(), Move::Play { card: 0, side: 1, track: 1, on: None });
        assert_eq!(CaravanMove::of(Move::Discard { card: 4 }).unwrap().flipped(), Move::Discard { card: 4 });
        assert_eq!(CaravanMove::of(Move::DiscardTrack { track: 1 }).unwrap().flipped(), Move::DiscardTrack { track: 1 });
        assert_eq!(CaravanMove::of(Move::Discard { card: 300 }), None, "a number past a byte is not sent");
    }

    #[test]
    fn an_oversized_or_misnumbered_stock_page_is_refused() {
        let mut b = Msg::TradeStock { nonce: 1, page: 0, pages: 1, items: vec![(1, Units::default(), 1)] }.encode();
        // The count byte (after kind, nonce, page and pages) says more than a page holds.
        b[5] = (STOCK_PAGE + 1) as u8;
        b.extend(std::iter::repeat_n(0, 8 * STOCK_PAGE));
        assert_eq!(Msg::decode(&b), None, "more items than a page");
        let past = Msg::TradeStock { nonce: 1, page: 2, pages: 2, items: Vec::new() }.encode();
        assert_eq!(Msg::decode(&past), None, "a page past the last");
        let mut b = Msg::CaravanDeck { nonce: 1, page: 0, pages: 1, cards: vec![1] }.encode();
        b[5] = (DECK_PAGE + 1) as u8;
        b.extend(std::iter::repeat_n(0, 4 * DECK_PAGE));
        assert_eq!(Msg::decode(&b), None, "more cards than a page");
        let past = Msg::CaravanDeck { nonce: 1, page: 2, pages: 2, cards: Vec::new() }.encode();
        assert_eq!(Msg::decode(&past), None, "a deck page past the last");
    }
}
