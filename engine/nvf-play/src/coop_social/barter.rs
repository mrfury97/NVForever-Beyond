//! The co-op trade on the barter menu's screen [design: trade
//! should look like the normal trade menu]. The menu's model ([`MenuModel`], marked
//! `coop`) is filled from the trade's book ([`super::trade::Trade`]) and drawn, keyed and
//! clicked exactly as an NPC's barter menu (`crate::menu`); its commands come here instead
//! of [`MenuModel::apply`], as they move nothing until the other player answers.
//!
//! - Left, this player's items; right, the other player's, as last heard. A row asked
//!   for carries the barter menu's put-up mark; its price column is the owner's price for
//!   one (a row not priced yet shows "--"). Each column's caps figure is that player's
//!   caps; the arrow and figure between them are the caps the priced asks would cost.
//! - On the other's row: Enter or a click asks for it ("How many?" for a stack), on a
//!   priced row buys it; Shift asks for the whole stack. On this player's row the other
//!   asked for: Enter or a click sets the price for one (the same prompt, "Price for one"),
//!   sent on Ok; Shift+Enter refuses it.
//! - A (Accept) sends every price not sent yet and buys every priced ask this player can
//!   pay for; X, Esc or Tab leave the trade.
//! - The line under the lists says where the selected item's trade stands, or what just
//!   happened.
//!
//! The caps of a buy are taken when bought and held until the owner confirms; given back
//! if refused or never answered (`super::trade`).

use fnv_util::words::{tr, trf};
use super::trade::{AskState, Trade, PRICE_MAX};
use super::wire::{Line, Units};
use super::wire::Msg;
use crate::menu::barter::Prices;
use crate::menu::model::{self, Command, Listing, MenuModel, Mode, Quantity, Row, Side};
use fnv_sim::{FormId, World};
use std::collections::BTreeMap;

/// How long a line of what happened stays under the lists (real seconds).
const EVENT_SECONDS: f32 = 5.0;

/// What a command asks of the game.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Send(Msg),
    /// Take this many caps from this player (held for a buy).
    TakeCaps(u32),
    /// A line for the screen.
    Say(String),
    Close,
}

/// The barter screen opened for a trade with `name`, whose puppet is `puppet`.
pub fn open(name: &str, puppet: u32) -> MenuModel {
    let mut m = MenuModel::empty(Mode::Barter(FormId(puppet)), name.to_string());
    m.coop = true;
    m.focus = Side::Container;
    m
}

/// A row for `count` of `item`, as the barter menu lists a stack.
pub fn row_of(world: &World<'_>, item: u32, units: Units, count: u16) -> Row {
    let forms = world.forms;
    let id = FormId(item);
    let it = forms.item(id);
    Row {
        item: id,
        at: units.at,
        name: model::modded_name(model::display_name(world, id), units.mods),
        count: count as i32,
        weight: it.as_ref().and_then(|i| i.weight),
        value: it.as_ref().and_then(|i| i.worth()),
        kind: it.as_ref().map(|i| i.kind),
        equipped: false,
        quest: false,
        condition: units.at,
        icon: world.item_icon(id),
        price: None,
        bartered: false,
        loaded: false,
        dim: false,
        mods: units.mods,
        mods_value: forms.mods_value(id, units.mods),
        folder: None,
        reference: None,
        live: false,
        source: None,
        ysi: None,
    }
}

/// The units a row stands for, as the trade names them.
pub fn units_of(r: &Row) -> Units {
    Units { at: r.at, mods: r.mods }
}

/// What the screen shows, from the book: the two lists, the trade's figures and the line
/// under them. `mine` is this player's stock (caps last, as [`super::my_stock`] gives it),
/// `event` a line of what happened with when it was said. Changes `m` only where it
/// differs, so the menu is drawn again only then.
pub fn fill(m: &mut MenuModel, book: &Trade, name: &str, mine: &[Line], world: &World<'_>, event: Option<&(String, f32)>, now: f32) -> bool {
    let forms = world.forms;
    let caps = model::CAPS.0;
    let own: Vec<Line> = mine.iter().copied().filter(|(f, _, _)| *f != caps).collect();
    let my_caps: u32 = mine.iter().filter(|(f, _, _)| *f == caps).map(|(_, _, n)| *n as u32).sum();
    let theirs: Vec<Line> = book.stock.iter().copied().filter(|(f, _, _)| *f != caps).collect();
    let their_caps = book.in_stock(caps, Units::default()) as u32;
    let mut lists = [Listing::default(), Listing::default()];
    let mut offered: [BTreeMap<model::Units, i32>; 2] = [BTreeMap::new(), BTreeMap::new()];
    let mut cost: u64 = 0;
    for (side, stock) in [(Side::Container, &theirs), (Side::Player, &own)] {
        let i = side as usize;
        let mut rows: Vec<Row> = Vec::new();
        for &(item, units, n) in stock.iter() {
            let mut r = row_of(world, item, units, n);
            match side {
                Side::Container => {
                    if let Some(a) = book.asks.iter().find(|a| a.item == item && a.units == units) {
                        r.bartered = true;
                        r.price = match a.state {
                            AskState::Priced(e) | AskState::Buying(e) => Some(e as f32),
                            _ => None,
                        };
                        if let AskState::Priced(e) = a.state {
                            cost += e as u64 * a.count as u64;
                            offered[i].insert(r.units(), a.count as i32);
                        }
                    }
                }
                Side::Player => {
                    if let Some(o) = book.offers.iter().find(|o| o.item == item && o.units == units) {
                        r.bartered = true;
                        r.price = Some(o.each as f32);
                        if o.sent != Some(o.each) {
                            offered[i].insert(r.units(), o.count as i32);
                        }
                    }
                }
            }
            rows.push(r);
        }
        rows.retain(|r| m.category[i].holds_item(r.kind, forms.item(r.item).as_deref()));
        rows.sort_by(|a, b| (!a.bartered, &a.name, a.item).cmp(&(!b.bartered, &b.name, b.item)));
        let weight = rows.iter().map(|r| r.weight.unwrap_or(0.0) as f64 * r.count as f64).sum();
        let value = rows.iter().map(|r| r.value.unwrap_or(0) as i64 * r.count as i64).sum();
        lists[i] = Listing { rows, weight, value, hidden: 0 };
    }
    let trade = model::Trade {
        merchant: match m.mode {
            Mode::Barter(r) => r,
            _ => FormId(0),
        },
        stock: FormId(0),
        hidden: Default::default(),
        caps: model::CAPS,
        discount: 0,
        skill: 0.0,
        prices: Prices::default(),
        offered,
        purse: [their_caps as i32, my_caps as i32],
        balance: -(cost.min(i64::MAX as u64) as i64),
        sells: None,
        withheld: Vec::new(),
        mult_set: [None; 2],
        also_from: Vec::new(),
        value_vectors: Default::default(),
    };
    let mut changed = false;
    // The selection stays on the same item when the rows move (as the barter menu's).
    let keep = [Side::Container, Side::Player].map(|side| m.selected_row(side).map(|r| r.units()));
    if m.lists != lists {
        m.lists = lists;
        changed = true;
    }
    for side in [Side::Container, Side::Player] {
        let i = side as usize;
        let n = m.lists[i].rows.len();
        let at = keep[i].and_then(|u| m.lists[i].rows.iter().position(|r| r.units() == u));
        let sel = at.unwrap_or(m.selected[i]).min(n.saturating_sub(1));
        let first = model::keep_in_view(m.scroll[i], sel, n, m.page());
        if (sel, first) != (m.selected[i], m.scroll[i]) {
            (m.selected[i], m.scroll[i]) = (sel, first);
            changed = true;
        }
    }
    if sync_quantity(m, book) {
        changed = true;
    }
    if m.trade.as_ref() != Some(&trade) {
        m.trade = Some(trade);
        changed = true;
    }
    let status = Some(match event.filter(|(_, at)| now - at < EVENT_SECONDS) {
        Some((line, _)) => line.clone(),
        None => hint(m, book, name),
    });
    if m.status != status {
        m.status = status;
        changed = true;
    }
    changed
}

/// Keep an open quantity prompt aligned with the live barter list and cancel it cleanly
/// if the item disappeared or its available count dropped below the requested amount.
fn sync_quantity(m: &mut MenuModel, book: &Trade) -> bool {
    let Some(mut q) = m.quantity else { return false };
    let rows = &m.lists[q.side as usize].rows;
    let pos = match (q.units, q.item) {
        (Some(units), _) => rows.iter().position(|r| r.units() == units),
        (None, Some(item)) => rows.iter().position(|r| r.item == item),
        (None, None) => (q.row < rows.len()).then_some(q.row),
    };
    let next = pos.and_then(|row_idx| {
        let r = &rows[row_idx];
        let (item, units) = (r.item.0, units_of(r));
        if q.label.is_some() {
            let o = book.offers.iter().find(|o| o.item == item && o.units == units)?;
            if r.count <= 0 {
                return None;
            }
            q.row = row_idx;
            q.item = Some(r.item);
            q.units = Some(r.units());
            let value = r.value.unwrap_or(1).max(1) as u32;
            q.max = price_max(o.each, value);
            q.amount = q.amount.clamp(1, q.max);
            Some(q)
        } else {
            if book.asks.iter().any(|a| a.item == item && a.units == units && matches!(a.state, AskState::Buying(_))) {
                return None;
            }
            let available = (r.count.max(0) as u16).min(book.in_stock(item, units)) as i32;
            if available <= 0 || q.amount > available {
                return None;
            }
            q.row = row_idx;
            q.item = Some(r.item);
            q.units = Some(r.units());
            q.max = available;
            Some(q)
        }
    });
    if next != m.quantity {
        m.quantity = next;
        true
    } else {
        false
    }
}

/// Where the selected item's trade stands.
fn hint(m: &MenuModel, book: &Trade, name: &str) -> String {
    let Some(r) = m.selected_row(m.focus) else {
        return match m.focus {
            Side::Container => trf("{name} has nothing to trade", &[("name", &name)]),
            Side::Player => tr("You have nothing to trade").into(),
        };
    };
    let (item, units) = (r.item.0, units_of(r));
    match m.focus {
        Side::Container => match book.asks.iter().find(|a| a.item == item && a.units == units) {
            None => trf("Enter: ask {name} for {item}", &[("name", &name), ("item", &r.name)]),
            Some(a) => match a.state {
                AskState::Waiting => trf("Asked for {count}: waiting for {name}'s price", &[("count", &a.count), ("name", &name)]),
                AskState::Priced(e) => trf("{count} for {each} caps each ({total} caps): Enter or A buys", &[("count", &a.count), ("each", &e), ("total", &(e as u64 * a.count as u64))]),
                AskState::Buying(_) => trf("Bought: waiting for {name} to hand it over", &[("name", &name)]),
                AskState::Declined => trf("{name} will not sell this: Enter asks again", &[("name", &name)]),
                AskState::Bought => tr("Bought").into(),
            },
        },
        Side::Player => match book.offers.iter().find(|o| o.item == item && o.units == units) {
            None => trf("{name} has not asked for this", &[("name", &name)]),
            Some(o) if o.sent == Some(o.each) => trf("{name} asks for {count}: {each} caps each sent. Enter: change, Shift+Enter: refuse", &[("name", &name), ("count", &o.count), ("each", &o.each)]),
            Some(o) => trf("{name} asks for {count}. Enter: set a price (now {each} each), Shift+Enter: refuse", &[("name", &name), ("count", &o.count), ("each", &o.each)]),
        },
    }
}

/// The most the price prompt goes to for an item worth `value`, its price now `each`.
pub fn price_max(each: u32, value: u32) -> i32 {
    (each.max(value).max(5) as u64 * 4).clamp(20, PRICE_MAX as u64) as i32
}

fn select(m: &mut MenuModel, side: Side, row: i64) {
    let i = side as usize;
    let n = m.lists[i].rows.len();
    m.focus = side;
    m.selected[i] = row.clamp(0, n.saturating_sub(1) as i64) as usize;
    m.scroll[i] = model::keep_in_view(m.scroll[i], m.selected[i], n, m.page());
}

trait Floor {
    /// The least the prompt goes to: a count down to 0 (nothing moves), a price to 1.
    fn min(&self) -> i32;
}

impl Floor for model::Quantity {
    fn min(&self) -> i32 {
        if self.label.is_some() {
            1
        } else {
            0
        }
    }
}

/// A command of the barter screen (keys, clicks, the wheel) on the trade. `my_caps` is
/// what this player carries.
pub fn command(m: &mut MenuModel, book: &mut Trade, cmd: Command, my_caps: u32) -> Vec<Effect> {
    let mut fx = Vec::new();
    // The prompt open: only its own commands (Close cancels it).
    if let Some(mut q) = m.quantity {
        match cmd {
            Command::AmountStep(by) => q.amount = q.amount.saturating_add(by).clamp(q.min(), q.max),
            Command::Amount(n) => q.amount = n.clamp(q.min(), q.max),
            Command::AmountOk => {
                m.quantity = None;
                let Some(row) = m.quantity_row(&q).cloned() else {
                    return fx;
                };
                let (item, units) = (row.item.0, units_of(&row));
                if q.label.is_some() {
                    if row.count > 0 {
                        if let Some(i) = book.offers.iter().position(|o| o.item == item && o.units == units) {
                            book.set_price(i, q.amount.clamp(1, PRICE_MAX as i32) as u32);
                            fx.extend(book.price(i).map(Effect::Send));
                        }
                    }
                } else {
                    let buying = book.asks.iter().any(|a| a.item == item && a.units == units && matches!(a.state, AskState::Buying(_)));
                    let available = (row.count.max(0) as u16).min(book.in_stock(item, units));
                    if !buying && available > 0 {
                        if q.amount == 0 {
                            // A count of 0 moves nothing and costs nothing: the row's ask (if it is not
                            // being bought, or bought) is dropped, and the owner told, so its screen
                            // stops showing "asks for N".
                            fx.extend(book.withdraw(item, units).map(Effect::Send));
                        } else if q.amount >= 1 && q.amount <= available as i32 {
                            ask(book, item, units, q.amount as u16, &mut fx);
                        }
                    }
                }
                return fx;
            }
            Command::AmountCancel | Command::Close => {
                m.quantity = None;
                return fx;
            }
            _ => return fx,
        }
        m.quantity = Some(q);
        return fx;
    }
    let f = m.focus;
    let sel = m.selected[f as usize] as i64;
    match cmd {
        Command::Up => select(m, f, sel - 1),
        Command::Down => select(m, f, sel + 1),
        Command::PageUp => select(m, f, sel - m.page() as i64),
        Command::PageDown => select(m, f, sel + m.page() as i64),
        Command::Scroll(n) => select(m, f, sel + n as i64),
        Command::Focus(side) => select(m, side, m.selected[side as usize] as i64),
        Command::Hover(side, row) => {
            select(m, side, row as i64);
            m.pointer_pick = true;
        }
        Command::Select(side, row) if side == f && row as i64 == sel => return command(m, book, Command::One, my_caps),
        Command::Select(side, row) => select(m, side, row as i64),
        Command::Category(side, by) => m.category[side as usize] = m.category[side as usize].step(by),
        Command::SetCategory(side, c) => m.category[side as usize] = c,
        Command::One | Command::Stack => {
            let whole = cmd == Command::Stack;
            let Some(r) = m.selected_row(f).cloned() else { return fx };
            let (item, units) = (r.item.0, units_of(&r));
            match f {
                Side::Container => match book.asks.iter().position(|a| a.item == item && a.units == units) {
                    Some(i) if !whole && matches!(book.asks[i].state, AskState::Priced(_)) => buy(book, i, my_caps, &mut fx),
                    Some(i) if matches!(book.asks[i].state, AskState::Buying(_)) => fx.push(Effect::Say(tr("Already bought: waiting for the items").into())),
                    _ => {
                        let have = book.in_stock(item, units);
                        if whole || have <= 1 {
                            ask(book, item, units, have.max(1), &mut fx);
                        } else {
                            m.quantity = Some(Quantity { cmd: Command::One, side: f, row: m.selected[f as usize], item: Some(r.item), units: Some(r.units()), max: have as i32, amount: have as i32, label: None });
                        }
                    }
                },
                Side::Player => match book.offers.iter().position(|o| o.item == item && o.units == units) {
                    Some(i) if whole => {
                        fx.extend(book.decline(i).map(Effect::Send));
                        fx.push(Effect::Say(trf("You will not sell {item}", &[("item", &r.name)])));
                    }
                    Some(i) => {
                        let o = book.offers[i];
                        let value = r.value.unwrap_or(1).max(1) as u32;
                        m.quantity = Some(Quantity { cmd: Command::One, side: f, row: m.selected[f as usize], item: Some(r.item), units: Some(r.units()), max: price_max(o.each, value), amount: o.each as i32, label: Some(tr("Price for one (caps)")) });
                    }
                    None => fx.push(Effect::Say(tr("Nobody has asked for that").into())),
                },
            }
        }
        Command::Accept => {
            let mut done = false;
            for i in 0..book.offers.len() {
                if book.offers[i].sent != Some(book.offers[i].each) {
                    fx.extend(book.price(i).map(Effect::Send));
                    done = true;
                }
            }
            let mut caps = my_caps;
            for i in 0..book.asks.len() {
                if let Some(total) = book.total(i) {
                    let before = fx.len();
                    buy(book, i, caps, &mut fx);
                    if fx[before..].iter().any(|e| matches!(e, Effect::TakeCaps(_))) {
                        caps -= total;
                    }
                    done = true;
                }
            }
            if !done {
                fx.push(Effect::Say(tr("Nothing to settle: ask for an item or set a price").into()));
            }
        }
        Command::Close => fx.push(Effect::Close),
        _ => {}
    }
    fx
}

fn ask(book: &mut Trade, item: u32, units: Units, count: u16, fx: &mut Vec<Effect>) {
    match book.request(item, units, count) {
        Ok(msg) => fx.push(Effect::Send(msg)),
        Err(why) => fx.push(Effect::Say(trf("Cannot ask: {why}", &[("why", &why)]))),
    }
}

fn buy(book: &mut Trade, i: usize, caps: u32, fx: &mut Vec<Effect>) {
    match book.buy(i, caps) {
        Ok((take, msg)) => {
            fx.push(Effect::TakeCaps(take));
            fx.push(Effect::Send(msg));
        }
        Err(why) => fx.push(Effect::Say(trf("Cannot buy: {why}", &[("why", &why)]))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::model::Category;

    const STIM: u32 = 0x0001_5169;
    const ROUND: u32 = 0x0000_4241;
    const GUN: u32 = 0x0001_4EA9;
    const P: Units = Units { at: None, mods: 0 };

    /// A world over no records (the stores are leaked: a test's world lives as long).
    fn forms() -> World<'static> {
        let forms: &'static fnv_sim::forms::FormStore = Box::leak(Box::default());
        let placed: &'static fnv_sim::RefTable = Box::leak(Box::default());
        World::new(forms, placed, fnv_sim::SimConfig::default())
    }

    /// The buyer's and the owner's books and screens: the owner has 5 stimpaks and 20
    /// rounds and 300 caps, the buyer 100 caps.
    fn pair() -> ((Trade, MenuModel), (Trade, MenuModel)) {
        let mut buyer = Trade::new(1, 7);
        let owner = Trade::new(0, 7);
        buyer.stock = vec![(model::CAPS.0, P, 300), (ROUND, P, 20), (STIM, P, 5)];
        let (mut bm, mut om) = (open("Owner", 0xFF00_0001), open("Buyer", 0xFF00_0002));
        assert_eq!(bm.category[0], Category::All);
        let f = forms();
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);
        fill(&mut om, &owner, "Buyer", &[(ROUND, P, 20), (STIM, P, 5), (model::CAPS.0, P, 300)], &f, None, 0.0);
        ((buyer, bm), (owner, om))
    }

    fn sent(fx: &[Effect]) -> Vec<Msg> {
        fx.iter().filter_map(|e| if let Effect::Send(m) = e { Some(m.clone()) } else { None }).collect()
    }

    #[test]
    fn the_screen_shows_both_inventories_and_caps() {
        let ((_, bm), (_, om)) = pair();
        let theirs: Vec<u32> = bm.lists[Side::Container as usize].rows.iter().map(|r| r.item.0).collect();
        assert_eq!(theirs.len(), 2, "caps are a figure, not a row: {theirs:?}");
        assert!(bm.lists[Side::Player as usize].rows.is_empty());
        assert_eq!(bm.trade.as_ref().unwrap().purse, [300, 100]);
        assert_eq!(om.trade.as_ref().unwrap().purse, [0, 300]);
        assert!(bm.coop && matches!(bm.mode, Mode::Barter(_)));
        assert!(bm.status.as_deref().unwrap().starts_with("Enter: ask Owner for"));
    }

    #[test]
    fn ask_price_and_buy_through_the_barter_commands() {
        let ((mut buyer, mut bm), (mut owner, mut om)) = pair();
        let f = forms();
        // The buyer picks the stimpaks (a stack: "How many?"), asks for 3.
        let row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, row), 100);
        assert!(command(&mut bm, &mut buyer, Command::One, 100).is_empty());
        let q = bm.quantity.unwrap();
        assert_eq!((q.max, q.amount, q.label), (5, 5, None));
        command(&mut bm, &mut buyer, Command::AmountStep(-2), 100);
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: STIM, units: P, count: 3 }]);
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);
        let r = bm.selected_row(Side::Container).unwrap();
        assert!(r.bartered && r.price.is_none(), "asked, no price yet");
        // The owner hears it: its row is marked; Enter opens the price prompt.
        owner.request_heard(STIM, P, 3, 5, 75);
        fill(&mut om, &owner, "Buyer", &[(ROUND, P, 20), (STIM, P, 5)], &f, None, 0.0);
        let mine = om.lists[1].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        assert_eq!(mine, 0, "asked rows first");
        command(&mut om, &mut owner, Command::Hover(Side::Player, mine), 300);
        command(&mut om, &mut owner, Command::One, 300);
        let q = om.quantity.unwrap();
        assert_eq!((q.amount, q.label), (75, Some("Price for one (caps)")));
        command(&mut om, &mut owner, Command::Amount(30), 300);
        let fx = command(&mut om, &mut owner, Command::AmountOk, 300);
        assert_eq!(sent(&fx), vec![Msg::TradePrice { nonce: 7, item: STIM, units: P, each: 30 }]);
        // The buyer sees the price, the arrow's figure is the cost; A buys.
        buyer.price_heard(STIM, P, 30);
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);
        assert_eq!(bm.selected_row(Side::Container).unwrap().price, Some(30.0));
        assert_eq!(bm.trade.as_ref().unwrap().balance, -90);
        assert!(bm.trade.as_ref().unwrap().affordable());
        let fx = command(&mut bm, &mut buyer, Command::Accept, 100);
        assert_eq!(fx[0], Effect::TakeCaps(90));
        assert_eq!(sent(&fx), vec![Msg::TradeBuy { nonce: 7, deal: 1, item: STIM, units: P, count: 3, each: 30 }]);
        assert_eq!(buyer.held(), 90);
    }

    #[test]
    fn the_count_goes_down_to_zero_and_zero_moves_and_costs_nothing() {
        let ((mut buyer, mut bm), (mut owner, mut om)) = pair();
        let row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::AmountStep(-100), 100);
        assert_eq!(bm.quantity.unwrap().amount, 0, "not stopped at 1");
        command(&mut bm, &mut buyer, Command::Amount(-3), 100);
        assert_eq!(bm.quantity.unwrap().amount, 0);
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert!(fx.is_empty(), "nothing is sent, nothing is taken");
        assert!(bm.quantity.is_none() && buyer.asks.is_empty() && buyer.held() == 0);
        // A row asked for already: 0 drops that ask (nothing was bought).
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(2), 100);
        assert_eq!(sent(&command(&mut bm, &mut buyer, Command::AmountOk, 100)).len(), 1);
        assert_eq!(buyer.asks.len(), 1);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(0), 100);
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert!(buyer.asks.is_empty(), "the row is not asked for any more");
        // The owner is told, so its screen stops showing the ask.
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: buyer.nonce, item: STIM, units: P, count: 0 }]);
        owner.request_heard(STIM, P, 2, 5, 75);
        assert_eq!(owner.offers.len(), 1);
        owner.request_heard(STIM, P, 0, 5, 75);
        assert!(owner.offers.is_empty(), "the withdrawal clears the owner's offer row");
        // A row bought is not withdrawn: its ask stays (the items are coming) and nothing is sent.
        buyer.asks.push(crate::coop_social::trade::Ask { item: STIM, units: P, count: 2, state: AskState::Bought, deal: 1, got: vec![] });
        assert_eq!(buyer.withdraw(STIM, P), None);
        assert_eq!(buyer.asks.len(), 1);
        buyer.asks.clear();
        // The price prompt still starts at 1 (a price of 0 is a refusal, its own command).
        owner.request_heard(STIM, P, 3, 5, 75);
        let f = forms();
        fill(&mut om, &owner, "Buyer", &[(STIM, P, 5)], &f, None, 0.0);
        command(&mut om, &mut owner, Command::Hover(Side::Player, 0), 0);
        command(&mut om, &mut owner, Command::One, 0);
        command(&mut om, &mut owner, Command::AmountStep(-1000), 0);
        assert_eq!(om.quantity.unwrap().amount, 1);
    }

    #[test]
    fn refusing_closing_and_the_prompt_cancel() {
        let ((mut buyer, mut bm), (mut owner, mut om)) = pair();
        let f = forms();
        // Shift asks for the whole stack at once.
        let row = bm.lists[0].rows.iter().position(|r| r.item.0 == ROUND).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, row), 100);
        let fx = command(&mut bm, &mut buyer, Command::Stack, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: ROUND, units: P, count: 20 }]);
        owner.request_heard(ROUND, P, 20, 20, 1);
        fill(&mut om, &owner, "Buyer", &[(ROUND, P, 20)], &f, None, 0.0);
        command(&mut om, &mut owner, Command::Focus(Side::Player), 0);
        // A prompt cancelled sends nothing; Shift+Enter refuses.
        command(&mut om, &mut owner, Command::One, 0);
        assert!(command(&mut om, &mut owner, Command::Close, 0).is_empty());
        assert!(om.quantity.is_none());
        let fx = command(&mut om, &mut owner, Command::Stack, 0);
        assert_eq!(sent(&fx), vec![Msg::TradePrice { nonce: 7, item: ROUND, units: P, each: 0 }]);
        assert!(owner.offers.is_empty());
        // Accept with nothing to settle says so; X leaves.
        assert!(matches!(command(&mut om, &mut owner, Command::Accept, 0)[..], [Effect::Say(_)]));
        assert_eq!(command(&mut om, &mut owner, Command::Close, 0), vec![Effect::Close]);
    }

    #[test]
    fn a_damaged_weapon_is_its_own_row_and_is_asked_for_as_it_is() {
        let f = forms();
        let (worn, sound) = (Units { at: Some(0.37), mods: 1 }, Units { at: Some(1.0), mods: 0 });
        let mut buyer = Trade::new(1, 7);
        buyer.stock = vec![(model::CAPS.0, P, 300), (GUN, sound, 2), (GUN, worn, 1)];
        let mut bm = open("Owner", 0xFF00_0001);
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);
        let rows = &bm.lists[Side::Container as usize].rows;
        assert_eq!(rows.len(), 2, "the same weapon in two conditions is two rows");
        let at = rows.iter().position(|r| r.at == Some(0.37)).unwrap();
        assert_eq!((rows[at].count, rows[at].mods, rows[at].condition), (1, 1, Some(0.37)));
        assert!(rows[at].name.ends_with('+'), "its mod shows as the menu shows it: {}", rows[at].name);
        // Asking for the damaged row asks for the damaged weapon, not any of the item.
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, at), 100);
        let fx = command(&mut bm, &mut buyer, Command::One, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: GUN, units: worn, count: 1 }]);
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);
        let rows = &bm.lists[Side::Container as usize].rows;
        let marked: Vec<_> = rows.iter().filter(|r| r.bartered).map(|r| r.at).collect();
        assert_eq!(marked, vec![Some(0.37)], "only the asked-for row is marked");
        // The owner's price for the sound one does not price the damaged one.
        buyer.price_heard(GUN, sound, 400);
        assert_eq!(buyer.asks[0].state, AskState::Waiting);
    }

    #[test]
    fn the_price_prompt_reaches_past_the_value() {
        assert_eq!(price_max(1, 1), 20);
        assert_eq!(price_max(75, 75), 300);
        assert_eq!(price_max(PRICE_MAX, 1), PRICE_MAX as i32);
    }

    #[test]
    fn reordering_barter_list_while_quantity_prompt_is_open_confirms_original_item() {
        let ((mut buyer, mut bm), (mut owner, mut om)) = pair();
        let f = forms();

        // Buyer opens the quantity prompt on STIM while ROUND is above it, then the list reorders.
        let stim_row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        assert_ne!(stim_row, 0, "test expects STIM not at row 0 initially");
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, stim_row), 100);
        assert!(command(&mut bm, &mut buyer, Command::One, 100).is_empty());
        command(&mut bm, &mut buyer, Command::Amount(3), 100);
        assert_eq!(bm.quantity.unwrap().item, Some(FormId(STIM)));

        // Reorder directly without fill: STIM moves to row 0, ROUND moves to STIM's old row.
        bm.lists[0].rows.swap(0, stim_row);
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: STIM, units: P, count: 3 }]);
        assert!(bm.quantity.is_none());

        // Owner opens the price prompt on STIM (row 0), then ROUND becomes bartered and sorts ahead.
        owner.request_heard(STIM, P, 3, 5, 75);
        fill(&mut om, &owner, "Buyer", &[(ROUND, P, 20), (STIM, P, 5)], &f, None, 0.0);
        let stim_row = om.lists[1].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        assert_eq!(stim_row, 0);
        command(&mut om, &mut owner, Command::Hover(Side::Player, stim_row), 300);
        command(&mut om, &mut owner, Command::One, 300);
        command(&mut om, &mut owner, Command::Amount(42), 300);

        owner.request_heard(ROUND, P, 10, 20, 1);
        fill(&mut om, &owner, "Buyer", &[(ROUND, P, 20), (STIM, P, 5)], &f, None, 0.0);
        let new_stim_row = om.lists[1].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        assert_eq!(new_stim_row, 1, "ROUND sorted ahead of STIM");
        assert_eq!(om.quantity.unwrap().row, new_stim_row);
        assert_eq!(om.quantity.unwrap().item, Some(FormId(STIM)));

        let fx = command(&mut om, &mut owner, Command::AmountOk, 300);
        assert_eq!(sent(&fx), vec![Msg::TradePrice { nonce: 7, item: STIM, units: P, each: 42 }]);
        let round_offer = owner.offers.iter().find(|o| o.item == ROUND).unwrap();
        assert_eq!((round_offer.each, round_offer.sent), (1, None));
    }

    #[test]
    fn removing_item_or_dropping_stock_before_confirm_cancels_cleanly() {
        let f = forms();

        // Removing the target row directly before AmountOk cancels without touching another row.
        let ((mut buyer, mut bm), _) = pair();
        let stim_row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, stim_row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(2), 100);
        bm.lists[0].rows.remove(stim_row);
        if bm.lists[0].rows.is_empty() {
            bm.lists[0].rows.push(row_of(&f, ROUND, P, 20));
        }
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert!(fx.is_empty());
        assert!(bm.quantity.is_none());
        assert!(buyer.asks.is_empty());

        // Removing the item via stock update + fill also cancels the open prompt cleanly.
        let ((mut buyer, mut bm), _) = pair();
        let stim_row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, stim_row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(2), 100);
        buyer.stock = vec![(model::CAPS.0, P, 300), (ROUND, P, 20)];
        assert!(fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0));
        assert!(bm.quantity.is_none());
        assert!(command(&mut bm, &mut buyer, Command::AmountOk, 100).is_empty());
        assert!(buyer.asks.is_empty());

        // Dropping available count below the requested amount cancels cleanly.
        let ((mut buyer, mut bm), _) = pair();
        let stim_row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, stim_row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(4), 100);
        buyer.stock = vec![(model::CAPS.0, P, 300), (ROUND, P, 20), (STIM, P, 2)];
        assert!(command(&mut bm, &mut buyer, Command::AmountOk, 100).is_empty());
        assert!(bm.quantity.is_none());
        assert!(buyer.asks.is_empty());

        // Dropping available count while staying >= requested amount clamps max and still confirms.
        let ((mut buyer, mut bm), _) = pair();
        let stim_row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, stim_row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(2), 100);
        buyer.stock = vec![(model::CAPS.0, P, 300), (ROUND, P, 20), (STIM, P, 3)];
        assert!(fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0));
        assert_eq!(bm.quantity.map(|q| (q.amount, q.max)), Some((2, 3)));
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: STIM, units: P, count: 2 }]);
    }

    #[test]
    fn unchanged_list_confirmation_still_works_for_asks_and_prices() {
        let ((mut buyer, mut bm), (mut owner, mut om)) = pair();
        let f = forms();
        let stim_row = bm.lists[0].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, stim_row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(4), 100);
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: STIM, units: P, count: 4 }]);
        assert!(bm.quantity.is_none());

        owner.request_heard(STIM, P, 4, 5, 75);
        fill(&mut om, &owner, "Buyer", &[(ROUND, P, 20), (STIM, P, 5)], &f, None, 0.0);
        let mine = om.lists[1].rows.iter().position(|r| r.item.0 == STIM).unwrap();
        command(&mut om, &mut owner, Command::Hover(Side::Player, mine), 300);
        command(&mut om, &mut owner, Command::One, 300);
        command(&mut om, &mut owner, Command::Amount(55), 300);
        let fx = command(&mut om, &mut owner, Command::AmountOk, 300);
        assert_eq!(sent(&fx), vec![Msg::TradePrice { nonce: 7, item: STIM, units: P, each: 55 }]);
        assert!(om.quantity.is_none());
    }

    #[test]
    fn price_and_units_identity_survives_reorders_saturates_and_cancels_on_disappearance() {
        let f = forms();
        let (worn, sound) = (Units { at: Some(0.37), mods: 1 }, Units { at: Some(1.0), mods: 0 });
        let mut buyer = Trade::new(1, 7);
        buyer.stock = vec![(model::CAPS.0, P, 300), (GUN, sound, 2), (GUN, worn, 2)];
        let mut bm = open("Owner", 0xFF00_0001);
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);

        // Buyer opens the quantity prompt on the worn modded GUN row (not the sound GUN row).
        let worn_row = bm.lists[0].rows.iter().position(|r| units_of(r) == worn).unwrap();
        let sound_row = bm.lists[0].rows.iter().position(|r| units_of(r) == sound).unwrap();
        assert_ne!(worn_row, sound_row);
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, worn_row), 100);
        assert!(command(&mut bm, &mut buyer, Command::One, 100).is_empty());
        let worn_units = bm.lists[0].rows[worn_row].units();
        assert_eq!(bm.quantity.unwrap().item, Some(FormId(GUN)));
        assert_eq!(bm.quantity.unwrap().units, Some(worn_units));
        assert_eq!(bm.quantity_row(&bm.quantity.unwrap()).map(units_of), Some(worn));

        // AmountStep saturates instead of overflowing and clamps to [0, max].
        command(&mut bm, &mut buyer, Command::AmountStep(i32::MIN), 100);
        assert_eq!(bm.quantity.unwrap().amount, 0);
        command(&mut bm, &mut buyer, Command::AmountStep(i32::MAX), 100);
        assert_eq!(bm.quantity.unwrap().amount, 2);
        command(&mut bm, &mut buyer, Command::Amount(1), 100);

        // Swapping the two GUN rows directly confirms against the worn row, not the sound row.
        bm.lists[0].rows.swap(worn_row, sound_row);
        let fx = command(&mut bm, &mut buyer, Command::AmountOk, 100);
        assert_eq!(sent(&fx), vec![Msg::TradeRequest { nonce: 7, item: GUN, units: worn, count: 1 }]);
        assert!(bm.quantity.is_none());

        // If the worn row disappears while the sound row remains, sync_quantity cancels cleanly
        // rather than falling back to the sound row of the same FormId.
        fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0);
        let worn_row = bm.lists[0].rows.iter().position(|r| units_of(r) == worn).unwrap();
        command(&mut bm, &mut buyer, Command::Hover(Side::Container, worn_row), 100);
        command(&mut bm, &mut buyer, Command::One, 100);
        command(&mut bm, &mut buyer, Command::Amount(1), 100);
        buyer.stock = vec![(model::CAPS.0, P, 300), (GUN, sound, 2)];
        assert!(fill(&mut bm, &buyer, "Owner", &[(model::CAPS.0, P, 100)], &f, None, 0.0));
        assert!(bm.quantity.is_none(), "disappeared units must cancel instead of matching sibling units");

        // Owner receives asks for both GUN variants, opens price prompt on worn, reorders, and confirms.
        let mut owner = Trade::new(0, 7);
        let mut om = open("Buyer", 0xFF00_0002);
        owner.request_heard(GUN, sound, 2, 2, 200);
        owner.request_heard(GUN, worn, 2, 2, 100);
        fill(&mut om, &owner, "Buyer", &[(GUN, sound, 2), (GUN, worn, 2)], &f, None, 0.0);
        let worn_row = om.lists[1].rows.iter().position(|r| units_of(r) == worn).unwrap();
        let sound_row = om.lists[1].rows.iter().position(|r| units_of(r) == sound).unwrap();
        command(&mut om, &mut owner, Command::Hover(Side::Player, worn_row), 300);
        command(&mut om, &mut owner, Command::One, 300);
        assert_eq!(om.quantity.unwrap().units, Some(worn_units));

        // Price prompt AmountStep saturates and stays clamped within [1, max].
        command(&mut om, &mut owner, Command::AmountStep(i32::MIN), 300);
        assert_eq!(om.quantity.unwrap().amount, 1);
        command(&mut om, &mut owner, Command::AmountStep(i32::MAX), 300);
        assert_eq!(om.quantity.unwrap().amount, om.quantity.unwrap().max);
        command(&mut om, &mut owner, Command::Amount(150), 300);

        om.lists[1].rows.swap(worn_row, sound_row);
        let fx = command(&mut om, &mut owner, Command::AmountOk, 300);
        assert_eq!(sent(&fx), vec![Msg::TradePrice { nonce: 7, item: GUN, units: worn, each: 150 }]);
        let sound_offer = owner.offers.iter().find(|o| o.item == GUN && o.units == sound).unwrap();
        assert_eq!((sound_offer.each, sound_offer.sent), (200, None));

        // If the worn offer/row disappears while sound remains, the open price prompt cancels cleanly.
        owner.request_heard(GUN, worn, 2, 2, 100);
        fill(&mut om, &owner, "Buyer", &[(GUN, sound, 2), (GUN, worn, 2)], &f, None, 0.0);
        let worn_row = om.lists[1].rows.iter().position(|r| units_of(r) == worn).unwrap();
        command(&mut om, &mut owner, Command::Hover(Side::Player, worn_row), 300);
        command(&mut om, &mut owner, Command::One, 300);
        command(&mut om, &mut owner, Command::Amount(120), 300);
        assert!(fill(&mut om, &owner, "Buyer", &[(GUN, sound, 2)], &f, None, 0.0));
        assert!(om.quantity.is_none(), "removed units must cancel open price prompt");
        assert!(command(&mut om, &mut owner, Command::AmountOk, 300).is_empty());
    }
}
