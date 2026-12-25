//! Shared loot: one set of contents for every container and dead body, in the host's world.
//!
//! The host's lobby has a "Shared loot" row (`shared-loot`, off until chosen; it reaches the
//! guests with the other lobby rows, `crate::repl::Effect::Lobby`). Off, every player loots
//! their own copy, as before. On, the host's world holds the one copy: a guest that opens a
//! container or a body is told what the host's holds ([`Loot::Stock`]); what the guest takes
//! or puts is a request ([`Loot::Request`]) the host decides ([`Shared::request`]) and
//! answers ([`Loot::Result`]); what changes for the others, by a guest's request or by the
//! host's own player, goes to every guest looking at it ([`Loot::Delta`]), so an open menu
//! follows. (Items lying in the world are not here: a pickup of one goes through
//! [`crate::repl::Loose::Took`], which the host honours for any item while the row is on.)
//!
//! This module is the arithmetic and the wire, with no world in it: the host's side holds a
//! container through [`Holder`] and decides each move against what it holds *now*, never what
//! a guest says it holds ([`Shared`]); a guest's side ([`Guest`]) keeps what the host last
//! confirmed, what the guest has asked for since, and what its own copy shows, and says how to
//! make its copy follow ([`Fix`]). `nvforever`'s `coop::loot` carries both to the game's
//! inventories.
//!
//! **Races [design].** The host handles requests one at a time, in the order they reach it.
//! Two players taking the last item: the first request is applied (the item moves), the
//! second finds none and is applied for 0, so its answer takes the item back out of that
//! guest's pockets: it is refused cleanly, nothing is doubled and nothing lost. A take for
//! more than is there is applied for what is there. A guest's pickup is its own game's at
//! once (the menu moves the item, as the rest of the game does) and the host's answer
//! corrects it, as a player's pickup of a dropped item is (`Loose::Refused`).
//!
//! **What the host does not trust [design].** The form of every move must be an item
//! ([`Shared::request`]'s `is_item`, and the guard's own check on the wire), a count is
//! between 1 and [`COUNT_MAX`], a request has at most [`MOVES_MAX`] moves, and a guest
//! requests only what it has opened ([`Loot::Open`], which the game side checks for reach and
//! kind first; a refused open answers [`Loot::Refused`] so the guest's own copy stays intact
//! and read-only). What a guest *puts* is the one thing the host cannot check against the
//! guest's pockets (the guest's inventory is its own game's); each request may put at most
//! [`PUT_MAX`] items in total (any excess of a larger legitimate stack is returned to the
//! guest's pockets via [`Loot::Result`], so nothing is silently lost) and LOOT messages are
//! rate-limited.
//!
//! Wire: a [`crate::repl::kind::LOOT`] item, a tag byte, then little-endian words; every list
//! is bounded and a count is never 0. Items only the host sends (`Stock`,
//! `Result`, `Delta`, `Refused`) are dropped from a guest (`crate::world`).

use std::collections::{BTreeMap, BTreeSet};

use crate::repl::{kind, Reader};

/// The most of one item a single move may name [design: as a drop's stack].
pub const COUNT_MAX: i32 = 65_535;
/// The most items a guest's single request may put in total [design: bounds unverified guest
/// puts per operation; any excess of a legitimate larger stack is returned to the guest's
/// pockets via [`Loot::Result`] with no silent loss].
pub const PUT_MAX: i32 = 1_000;
/// The most moves in one request, result or delta [design: a "take all" of a large
/// container, in several items when it needs; 12 bytes a move in the reliable item's budget].
pub const MOVES_MAX: usize = 64;
/// The most stacks in one stock item [design: 8 bytes a stack, under the reliable item's
/// budget with room].
pub const STOCK_MAX: usize = 100;

/// One move of a request: `delta` of `base` out of the container (negative: a take) or into
/// it (positive: a put).
pub type Move = (u32, i32);

/// A message of shared loot (module notes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loot {
    /// Guest to host: the guest opened this container or body.
    Open { reference: u32 },
    /// Guest to host: the guest closed it.
    Close { reference: u32 },
    /// Host to guest: what the host's container holds, whole: in items of at most
    /// [`STOCK_MAX`] stacks, the guest taking it up when `last` arrives. An empty list with
    /// `last` is a container the host holds nothing of.
    Stock { reference: u32, last: bool, items: Vec<Move> },
    /// Guest to host: the guest's takes and puts, the guest's own copy already moved.
    Request { reference: u32, moves: Vec<Move> },
    /// Host to the asking guest: of each request move (`asked`, `applied`, the same sign, no
    /// more in number), what the host applied. Short of what was asked, the guest's copy gives
    /// the difference back.
    Result { reference: u32, moves: Vec<(u32, i32, i32)> },
    /// Host to the other guests looking at it: what changed in the container.
    Delta { reference: u32, moves: Vec<Move> },
    /// Host to guest: the guest's open was refused (locked, alive, out of reach); the guest
    /// keeps its own local copy intact and read-only.
    Refused { reference: u32 },
}

fn write_moves(b: &mut Vec<u8>, moves: &[Move]) {
    b.extend_from_slice(&(moves.len() as u32).to_le_bytes());
    for &(base, n) in moves {
        b.extend_from_slice(&base.to_le_bytes());
        b.extend_from_slice(&n.to_le_bytes());
    }
}

fn read_moves(r: &mut Reader, max: usize, nonzero: bool) -> Option<Vec<Move>> {
    let n = r.u32()? as usize;
    if n > max {
        return None;
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let (base, count) = (r.u32()?, r.i32()?);
        if nonzero && (count == 0 || count.unsigned_abs() > COUNT_MAX as u32) {
            return None;
        }
        v.push((base, count));
    }
    Some(v)
}

pub fn pack_loot(l: &Loot) -> Vec<u8> {
    let mut b = vec![kind::LOOT];
    let tag = |b: &mut Vec<u8>, t: u8, reference: u32| {
        b.push(t);
        b.extend_from_slice(&reference.to_le_bytes());
    };
    match l {
        Loot::Open { reference } => tag(&mut b, 1, *reference),
        Loot::Close { reference } => tag(&mut b, 2, *reference),
        Loot::Stock { reference, last, items } => {
            tag(&mut b, 3, *reference);
            b.push(u8::from(*last));
            write_moves(&mut b, items);
        }
        Loot::Request { reference, moves } => {
            tag(&mut b, 4, *reference);
            write_moves(&mut b, moves);
        }
        Loot::Result { reference, moves } => {
            tag(&mut b, 5, *reference);
            b.extend_from_slice(&(moves.len() as u32).to_le_bytes());
            for &(base, asked, applied) in moves {
                b.extend_from_slice(&base.to_le_bytes());
                b.extend_from_slice(&asked.to_le_bytes());
                b.extend_from_slice(&applied.to_le_bytes());
            }
        }
        Loot::Delta { reference, moves } => {
            tag(&mut b, 6, *reference);
            write_moves(&mut b, moves);
        }
        Loot::Refused { reference } => tag(&mut b, 7, *reference),
    }
    b
}

/// A [`kind::LOOT`] item (None: it does not parse, a list is too long, a count is 0 or past
/// [`COUNT_MAX`], or a stock has a stack that is not positive).
pub fn unpack_loot(item: &[u8]) -> Option<Loot> {
    let (&k, rest) = item.split_first()?;
    if k != kind::LOOT {
        return None;
    }
    let mut r = Reader(rest);
    let l = match r.u8()? {
        1 => Loot::Open { reference: r.u32()? },
        2 => Loot::Close { reference: r.u32()? },
        3 => {
            let (reference, last) = (r.u32()?, r.u8()? != 0);
            let items = read_moves(&mut r, STOCK_MAX, true)?;
            if items.iter().any(|&(_, n)| n < 0) {
                return None;
            }
            Loot::Stock { reference, last, items }
        }
        4 => Loot::Request { reference: r.u32()?, moves: read_moves(&mut r, MOVES_MAX, true)? },
        5 => {
            let reference = r.u32()?;
            let n = r.u32()? as usize;
            if n > MOVES_MAX {
                return None;
            }
            let mut moves = Vec::with_capacity(n);
            for _ in 0..n {
                let (base, asked, applied) = (r.u32()?, r.i32()?, r.i32()?);
                // The same direction, and no more than was asked.
                let fine = asked != 0 && asked.unsigned_abs() <= COUNT_MAX as u32 && applied.signum() * asked.signum() >= 0 && applied.unsigned_abs() <= asked.unsigned_abs();
                if !fine {
                    return None;
                }
                moves.push((base, asked, applied));
            }
            Loot::Result { reference, moves }
        }
        6 => Loot::Delta { reference: r.u32()?, moves: read_moves(&mut r, MOVES_MAX, true)? },
        7 => Loot::Refused { reference: r.u32()? },
        _ => return None,
    };
    r.0.is_empty().then_some(l)
}

/// The host's containers, as the arbiter needs them: what a reference holds, and takes and
/// puts that report what happened. The game side implements it on the host's world.
pub trait Holder {
    /// What `reference` holds (item, count > 0), by item; None: it holds nothing (not loaded,
    /// no inventory).
    fn items(&mut self, reference: u32) -> Option<BTreeMap<u32, i32>>;
    /// Take up to `n` of `base` out; how many came out.
    fn take(&mut self, reference: u32, base: u32, n: i32) -> i32;
    /// Put `n` of `base` in; how many went in.
    fn put(&mut self, reference: u32, base: u32, n: i32) -> i32;
}

/// What the host knows of a container some guests are looking at.
#[derive(Default)]
struct Watch {
    watchers: BTreeSet<u8>,
    /// What the guests were last told it holds.
    told: BTreeMap<u32, i32>,
}

/// A message for a guest.
pub type Out = (u8, Loot);

/// The host's side: which guests look at which container, what each was last told, and the
/// decisions (module notes).
#[derive(Default)]
pub struct Shared {
    watches: BTreeMap<u32, Watch>,
}

fn changes(told: &BTreeMap<u32, i32>, now: &BTreeMap<u32, i32>) -> Vec<Move> {
    let mut v = Vec::new();
    for (&base, &n) in now {
        let was = told.get(&base).copied().unwrap_or(0);
        if n != was {
            v.push((base, n - was));
        }
    }
    for (&base, &was) in told {
        if !now.contains_key(&base) {
            v.push((base, -was));
        }
    }
    v
}

fn stock(reference: u32, items: &BTreeMap<u32, i32>) -> Vec<Loot> {
    let all: Vec<Move> = items.iter().map(|(&b, &n)| (b, n)).collect();
    let mut chunks: Vec<&[Move]> = all.chunks(STOCK_MAX).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let n = chunks.len();
    chunks.into_iter().enumerate().map(|(i, c)| Loot::Stock { reference, last: i + 1 == n, items: c.to_vec() }).collect()
}

fn deltas(reference: u32, to: &BTreeSet<u8>, moves: Vec<Move>, out: &mut Vec<Out>) {
    for chunk in moves.chunks(MOVES_MAX) {
        for &g in to {
            out.push((g, Loot::Delta { reference, moves: chunk.to_vec() }));
        }
    }
}

impl Shared {
    /// The containers some guest is looking at.
    pub fn watched(&self) -> impl Iterator<Item = u32> + '_ {
        self.watches.keys().copied()
    }

    /// Whether `guest` is looking at `reference`.
    pub fn watching(&self, guest: u8, reference: u32) -> bool {
        self.watches.get(&reference).is_some_and(|w| w.watchers.contains(&guest))
    }

    /// Guest `guest` opened `reference` (the game side has checked it is a container or a
    /// dead body within its reach): it is told what the host holds now. Opened again, it is
    /// told again.
    pub fn open(&mut self, h: &mut impl Holder, guest: u8, reference: u32) -> Vec<Out> {
        let now = h.items(reference).unwrap_or_default();
        let w = self.watches.entry(reference).or_default();
        // The others keep what they were told; a guest told the whole again is told what
        // the others were not.
        let mut out = Vec::new();
        if !w.watchers.is_empty() {
            deltas_flush(reference, &w.watchers.clone(), &mut w.told, &now, &mut out);
        } else {
            w.told = now.clone();
        }
        w.watchers.insert(guest);
        out.extend(stock(reference, &now).into_iter().map(|l| (guest, l)));
        out
    }

    /// The game side refused `guest`'s open: it is told the open was refused so its own copy
    /// stays intact and read-only instead of being wiped.
    pub fn refuse_open(&mut self, guest: u8, reference: u32) -> Vec<Out> {
        // Not watching: its later requests are refused, and nothing reaches it.
        if let Some(w) = self.watches.get_mut(&reference) {
            w.watchers.remove(&guest);
            if w.watchers.is_empty() {
                self.watches.remove(&reference);
            }
        }
        vec![(guest, Loot::Refused { reference })]
    }

    /// The game side refused `guest`'s request (not within reach, say): every move is
    /// answered as applied for nothing, so the guest's own copy gives it all back.
    pub fn refuse(&self, guest: u8, reference: u32, moves: &[Move]) -> Vec<Out> {
        let moves: Vec<(u32, i32, i32)> = moves.iter().take(MOVES_MAX).filter(|&&(_, d)| d != 0 && d.unsigned_abs() <= COUNT_MAX as u32).map(|&(b, d)| (b, d, 0)).collect();
        vec![(guest, Loot::Result { reference, moves })]
    }

    /// Guest `guest` closed `reference`.
    pub fn close(&mut self, guest: u8, reference: u32) {
        if let Some(w) = self.watches.get_mut(&reference) {
            w.watchers.remove(&guest);
            if w.watchers.is_empty() {
                self.watches.remove(&reference);
            }
        }
    }

    /// Guest `guest` left: it looks at nothing.
    pub fn forget(&mut self, guest: u8) {
        for w in self.watches.values_mut() {
            w.watchers.remove(&guest);
        }
        self.watches.retain(|_, w| !w.watchers.is_empty());
    }

    /// A request of guest `guest` on `reference`, decided against what the host holds now
    /// (module notes): the answer to the guest, and what the others looking at it are told.
    /// What the host's own player changed since the last word goes out first, so every guest
    /// hears the changes in the order they happened. `is_item`: whether a form is an item the
    /// load order has.
    pub fn request(&mut self, h: &mut impl Holder, guest: u8, reference: u32, moves: &[Move], is_item: impl Fn(u32) -> bool) -> Vec<Out> {
        let mut out = Vec::new();
        let watching = self.watching(guest, reference);
        if watching {
            if let Some(w) = self.watches.get_mut(&reference) {
                let now = h.items(reference).unwrap_or_default();
                let to = w.watchers.clone();
                deltas_flush(reference, &to, &mut w.told, &now, &mut out);
            }
        }
        let mut result = Vec::with_capacity(moves.len());
        let mut applied_all: Vec<Move> = Vec::new();
        let mut put_budget = PUT_MAX;
        for &(base, delta) in moves.iter().take(MOVES_MAX) {
            // A count no guest's item carries (the wire refuses it first): not answered.
            if delta == 0 || delta.unsigned_abs() > COUNT_MAX as u32 {
                continue;
            }
            let n = delta.abs();
            let valid = watching && is_item(base);
            let applied = if !valid {
                0
            } else if delta < 0 {
                -h.take(reference, base, n).clamp(0, n)
            } else {
                let cap = n.min(put_budget);
                if cap > 0 {
                    let added = h.put(reference, base, cap).clamp(0, cap);
                    put_budget -= added;
                    added
                } else {
                    0
                }
            };
            result.push((base, delta, applied));
            if applied != 0 {
                applied_all.push((base, applied));
                if let Some(w) = self.watches.get_mut(&reference) {
                    let t = w.told.entry(base).or_insert(0);
                    *t += applied;
                    if *t <= 0 {
                        w.told.remove(&base);
                    }
                }
            }
        }
        out.push((guest, Loot::Result { reference, moves: result }));
        if let Some(w) = self.watches.get(&reference) {
            let others: BTreeSet<u8> = w.watchers.iter().copied().filter(|&g| g != guest).collect();
            deltas(reference, &others, applied_all, &mut out);
        }
        out
    }

    /// Every watched container against what the guests were last told: the changes the
    /// host's own play (or a script, or an actor) made go to the guests looking at it. A
    /// container the host no longer holds is told to be empty and let go.
    pub fn sweep(&mut self, h: &mut impl Holder) -> Vec<Out> {
        let mut out = Vec::new();
        let mut gone = Vec::new();
        for (&reference, w) in &mut self.watches {
            let Some(now) = h.items(reference) else {
                for &g in &w.watchers {
                    out.extend(stock(reference, &BTreeMap::new()).into_iter().map(|l| (g, l)));
                }
                gone.push(reference);
                continue;
            };
            let to = w.watchers.clone();
            deltas_flush(reference, &to, &mut w.told, &now, &mut out);
        }
        for r in gone {
            self.watches.remove(&r);
        }
        out
    }
}

/// What changed from `told` to `now`, to `to`; `told` becomes `now`.
fn deltas_flush(reference: u32, to: &BTreeSet<u8>, told: &mut BTreeMap<u32, i32>, now: &BTreeMap<u32, i32>, out: &mut Vec<Out>) {
    let moves = changes(told, now);
    if !moves.is_empty() {
        deltas(reference, to, moves, out);
        *told = now.clone();
    }
}

/// What a guest's game must do to its own copies so they follow the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// The container's copy should hold `to` of `base`.
    Container { reference: u32, base: u32, to: i32 },
    /// The player's own pockets change by `delta` of `base` (positive: give back items the
    /// guest put in and the host refused; negative: take out items it took and the host
    /// refused).
    Player { base: u32, delta: i32 },
}

/// What a guest keeps of one container it looks at.
#[derive(Default)]
struct Seen {
    /// What the host last confirmed it holds (None: not heard yet).
    host: Option<BTreeMap<u32, i32>>,
    /// A stock in several items, building.
    building: BTreeMap<u32, i32>,
    /// What this guest asked for that the host has not answered, by item (the container's
    /// side: a take is negative).
    pending: BTreeMap<u32, i32>,
    /// What this guest's copy held as of the last frame this side read or wrote it.
    copy: BTreeMap<u32, i32>,
    /// The menu is closed: kept until every ask is answered.
    closed: bool,
    /// The host refused this open: keep the guest's local copy intact and read-only.
    refused: bool,
}

/// A guest's side (module notes): what the host confirmed, what was asked since, and what
/// the guest's own copy shows.
#[derive(Default)]
pub struct Guest {
    seen: BTreeMap<u32, Seen>,
}

impl Seen {
    /// What the copy should hold of `base`: the host's word plus what this guest asked for
    /// since, never below 0.
    fn target(&self, base: u32) -> i32 {
        match &self.host {
            // Not heard yet: the copy as it is.
            None => self.copy.get(&base).copied().unwrap_or(0),
            Some(h) => (h.get(&base).copied().unwrap_or(0) + self.pending.get(&base).copied().unwrap_or(0)).max(0),
        }
    }

    /// The fixes that bring the copy to its target, over every item either knows; the copy
    /// then reads as the target.
    fn settle(&mut self, reference: u32) -> Vec<Fix> {
        let bases: BTreeSet<u32> = self.copy.keys().chain(self.pending.keys()).chain(self.host.iter().flat_map(|h| h.keys())).copied().collect();
        let mut fixes = Vec::new();
        for base in bases {
            let to = self.target(base);
            if self.copy.get(&base).copied().unwrap_or(0) != to {
                fixes.push(Fix::Container { reference, base, to });
            }
            if to > 0 {
                self.copy.insert(base, to);
            } else {
                self.copy.remove(&base);
            }
        }
        fixes
    }
}

impl Guest {
    /// Whether this guest holds state for `reference`.
    pub fn knows(&self, reference: u32) -> bool {
        self.seen.contains_key(&reference)
    }

    /// The containers whose menu is open here.
    pub fn open_ones(&self) -> impl Iterator<Item = u32> + '_ {
        self.seen.iter().filter(|(_, s)| !s.closed).map(|(&r, _)| r)
    }

    /// The menu of `reference` opened here, its copy holding `copy`: the message to send.
    pub fn open(&mut self, reference: u32, copy: BTreeMap<u32, i32>) -> Loot {
        self.seen.insert(reference, Seen { copy, ..Seen::default() });
        Loot::Open { reference }
    }

    /// The menu of `reference` closed: the message to send. What it asked and the host has
    /// not answered is still answered for. A refused open needs no close on the wire.
    pub fn close(&mut self, reference: u32) -> Option<Loot> {
        let s = self.seen.get_mut(&reference).filter(|s| !s.closed)?;
        s.closed = true;
        let refused = s.refused;
        if s.pending.is_empty() {
            self.seen.remove(&reference);
        }
        (!refused).then_some(Loot::Close { reference })
    }

    /// Everything forgotten (the session ended, or the host's stream started again).
    pub fn clear(&mut self) {
        self.seen.clear();
    }

    /// The copy of `reference` now holds `copy`: what the guest did with it since the last
    /// look goes to the host as a request (its takes and puts), in requests of at most
    /// [`MOVES_MAX`] moves each. Moves larger than [`COUNT_MAX`] are split into wire-valid
    /// steps so large stacks are never dropped silently.
    pub fn frame(&mut self, reference: u32, copy: &BTreeMap<u32, i32>) -> Vec<Loot> {
        let Some(s) = self.seen.get_mut(&reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
        let mut moves = Vec::new();
        for (base, mut d) in changes(&s.copy, copy) {
            while d != 0 {
                let step = d.clamp(-COUNT_MAX, COUNT_MAX);
                moves.push((base, step));
                d -= step;
            }
        }
        s.copy = copy.clone();
        for &(base, d) in &moves {
            let p = s.pending.entry(base).or_insert(0);
            *p += d;
            if *p == 0 {
                s.pending.remove(&base);
            }
        }
        moves.chunks(MOVES_MAX).map(|c| Loot::Request { reference, moves: c.to_vec() }).collect()
    }

    /// If `reference` is open in refused (read-only) mode and the local copy changed since
    /// the last read, return the fixes that restore the local container and undo the player's
    /// move so the refused container stays intact and read-only.
    pub fn revert_refused(&mut self, reference: u32, copy: &BTreeMap<u32, i32>) -> Vec<Fix> {
        let Some(s) = self.seen.get(&reference).filter(|s| !s.closed && s.refused) else { return Vec::new() };
        let moves = changes(&s.copy, copy);
        if moves.is_empty() {
            return Vec::new();
        }
        let mut fixes = Vec::new();
        for (base, delta) in moves {
            fixes.push(Fix::Player { base, delta });
            let to = s.copy.get(&base).copied().unwrap_or(0);
            fixes.push(Fix::Container { reference, base, to });
        }
        fixes
    }

    /// The guest's copy of `reference` was written as asked ([`Fix`]) and now holds `copy`.
    pub fn wrote(&mut self, reference: u32, copy: &BTreeMap<u32, i32>) {
        if let Some(s) = self.seen.get_mut(&reference) {
            s.copy = copy.clone();
            if s.refused && s.pending.is_empty() {
                s.host = Some(copy.clone());
            }
        }
    }

    /// A message from the host: what the guest's copies must do.
    pub fn hear(&mut self, l: &Loot) -> Vec<Fix> {
        match l {
            Loot::Open { .. } | Loot::Close { .. } | Loot::Request { .. } => Vec::new(),
            Loot::Stock { reference, last, items } => {
                let Some(s) = self.seen.get_mut(reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
                for &(base, n) in items {
                    *s.building.entry(base).or_insert(0) += n.max(0);
                }
                if !*last {
                    return Vec::new();
                }
                s.host = Some(std::mem::take(&mut s.building));
                s.settle(*reference)
            }
            Loot::Delta { reference, moves } => {
                let Some(s) = self.seen.get_mut(reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
                let Some(host) = s.host.as_mut() else { return Vec::new() };
                for &(base, d) in moves {
                    let n = host.entry(base).or_insert(0);
                    *n = (*n + d).max(0);
                    if *n == 0 {
                        host.remove(&base);
                    }
                }
                s.settle(*reference)
            }
            Loot::Refused { reference } => {
                let Some(s) = self.seen.get_mut(reference).filter(|s| !s.closed) else { return Vec::new() };
                s.refused = true;
                s.building.clear();
                // Keep the guest's intact pre-open local inventory (copy - pending) as the
                // read-only baseline so any in-flight request the host refuses settles back
                // to it without wiping the container.
                let mut intact = BTreeMap::new();
                let bases: BTreeSet<u32> = s.copy.keys().chain(s.pending.keys()).copied().collect();
                for base in bases {
                    let orig = (s.copy.get(&base).copied().unwrap_or(0) - s.pending.get(&base).copied().unwrap_or(0)).max(0);
                    if orig > 0 {
                        intact.insert(base, orig);
                    }
                }
                s.host = Some(intact);
                Vec::new()
            }
            Loot::Result { reference, moves } => {
                let Some(s) = self.seen.get_mut(reference) else { return Vec::new() };
                let mut fixes = Vec::new();
                for &(base, asked, applied) in moves {
                    // The guest's pending ask is answered: what the host did is the host's
                    // word now; what it did not is given back from the guest's pockets.
                    if let Some(p) = s.pending.get_mut(&base) {
                        *p -= asked;
                        if *p == 0 {
                            s.pending.remove(&base);
                        }
                    }
                    if let Some(h) = s.host.as_mut() {
                        let n = h.entry(base).or_insert(0);
                        *n = (*n + applied).max(0);
                        if *n == 0 {
                            h.remove(&base);
                        }
                    }
                    if asked != applied {
                        fixes.push(Fix::Player { base, delta: asked - applied });
                    }
                }
                if s.closed {
                    if s.pending.is_empty() {
                        self.seen.remove(reference);
                    }
                } else {
                    fixes.extend(s.settle(*reference));
                }
                fixes
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAFE: u32 = 0x0010_0001;
    const CAPS: u32 = 0x0F;
    const STIMPAK: u32 = 0x0001_5169;
    const PISTOL: u32 = 0x0001_1111;

    /// A host world of a few containers.
    #[derive(Default)]
    struct World(BTreeMap<u32, BTreeMap<u32, i32>>);

    impl World {
        fn with(reference: u32, items: &[(u32, i32)]) -> World {
            let mut w = World::default();
            w.0.insert(reference, items.iter().copied().collect());
            w
        }
        fn count(&self, reference: u32, base: u32) -> i32 {
            self.0.get(&reference).and_then(|c| c.get(&base)).copied().unwrap_or(0)
        }
    }

    impl Holder for World {
        fn items(&mut self, reference: u32) -> Option<BTreeMap<u32, i32>> {
            self.0.get(&reference).cloned()
        }
        fn take(&mut self, reference: u32, base: u32, n: i32) -> i32 {
            let Some(c) = self.0.get_mut(&reference) else { return 0 };
            let have = c.get(&base).copied().unwrap_or(0);
            let t = have.min(n).max(0);
            if have - t == 0 {
                c.remove(&base);
            } else {
                c.insert(base, have - t);
            }
            t
        }
        fn put(&mut self, reference: u32, base: u32, n: i32) -> i32 {
            let Some(c) = self.0.get_mut(&reference) else { return 0 };
            *c.entry(base).or_insert(0) += n;
            n
        }
    }

    fn items(base: u32) -> bool {
        [CAPS, STIMPAK, PISTOL].contains(&base)
    }

    fn result_of(out: &[Out], guest: u8) -> Vec<(u32, i32, i32)> {
        out.iter()
            .find_map(|(g, l)| match l {
                Loot::Result { moves, .. } if *g == guest => Some(moves.clone()),
                _ => None,
            })
            .expect("a result")
    }

    fn deltas_to(out: &[Out], guest: u8) -> Vec<Move> {
        out.iter()
            .filter_map(|(g, l)| match l {
                Loot::Delta { moves, .. } if *g == guest => Some(moves.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn every_message_round_trips_and_nothing_else_parses() {
        let all = vec![
            Loot::Open { reference: SAFE },
            Loot::Close { reference: SAFE },
            Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 120), (STIMPAK, 3)] },
            Loot::Stock { reference: SAFE, last: true, items: vec![] },
            Loot::Stock { reference: SAFE, last: false, items: vec![(PISTOL, 1)] },
            Loot::Request { reference: SAFE, moves: vec![(CAPS, -50), (STIMPAK, 2)] },
            Loot::Result { reference: SAFE, moves: vec![(CAPS, -50, -20), (STIMPAK, 2, 2), (PISTOL, -1, 0)] },
            Loot::Delta { reference: SAFE, moves: vec![(CAPS, -30), (PISTOL, 1)] },
            Loot::Refused { reference: SAFE },
        ];
        for l in all {
            let b = pack_loot(&l);
            assert_eq!(unpack_loot(&b), Some(l.clone()), "{l:?}");
            assert_eq!(unpack_loot(&b[..b.len() - 1]), None, "short: {l:?}");
            let mut long = b.clone();
            long.push(0);
            assert_eq!(unpack_loot(&long), None, "trailing bytes: {l:?}");
            assert_eq!(crate::repl::unpack_loose(&b), None);
            assert_eq!(crate::repl::unpack_carry(&b), None);
        }
        assert_eq!(unpack_loot(&[]), None);
        assert_eq!(unpack_loot(&[kind::LOOT, 99]), None, "an unknown tag");
        assert_eq!(unpack_loot(&[kind::LOOSE, 0, 1]), None, "another kind");
    }

    #[test]
    fn bad_counts_and_lists_do_not_parse() {
        for moves in [vec![(CAPS, 0)], vec![(CAPS, COUNT_MAX + 1)], vec![(CAPS, -COUNT_MAX - 1)], vec![(CAPS, i32::MIN)]] {
            for l in [Loot::Request { reference: SAFE, moves: moves.clone() }, Loot::Delta { reference: SAFE, moves }] {
                assert_eq!(unpack_loot(&pack_loot(&l)), None, "{l:?}");
            }
        }
        let too_many = vec![(CAPS, 1); MOVES_MAX + 1];
        assert_eq!(unpack_loot(&pack_loot(&Loot::Request { reference: SAFE, moves: too_many })), None);
        assert!(unpack_loot(&pack_loot(&Loot::Request { reference: SAFE, moves: vec![(CAPS, 1); MOVES_MAX] })).is_some());
        assert_eq!(unpack_loot(&pack_loot(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, -1)] })), None, "a stock holds no negative stack");
        assert_eq!(unpack_loot(&pack_loot(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 0)] })), None, "nor an empty one");
        assert_eq!(unpack_loot(&pack_loot(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 1); STOCK_MAX + 1] })), None);
        // A list that says more than the item holds.
        let mut b = pack_loot(&Loot::Request { reference: SAFE, moves: vec![(CAPS, -1)] });
        b[6] = 9;
        assert_eq!(unpack_loot(&b), None);
        // A result that applied more than asked, or the other way.
        for (asked, applied) in [(-2, -3), (-2, 1), (2, -1), (2, 3), (0, 0)] {
            assert_eq!(unpack_loot(&pack_loot(&Loot::Result { reference: SAFE, moves: vec![(CAPS, asked, applied)] })), None, "{asked} {applied}");
        }
    }

    #[test]
    fn opening_tells_the_guest_what_the_host_holds_and_a_big_one_comes_in_parts() {
        let mut w = World::with(SAFE, &[(CAPS, 200), (STIMPAK, 4)]);
        let mut s = Shared::default();
        let out = s.open(&mut w, 1, SAFE);
        assert_eq!(out, vec![(1, Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 200), (STIMPAK, 4)] })]);
        assert!(s.watching(1, SAFE) && !s.watching(2, SAFE));
        // Nothing there (not loaded): an empty stock, not an error.
        let out = s.open(&mut w, 1, 0x999);
        assert_eq!(out, vec![(1, Loot::Stock { reference: 0x999, last: true, items: vec![] })]);
        // Many stacks: several items, the last marked.
        let many: Vec<(u32, i32)> = (0..250u32).map(|i| (0x1000 + i, 1)).collect();
        w.0.insert(0x50, many.iter().copied().collect());
        let out = s.open(&mut w, 2, 0x50);
        assert_eq!(out.len(), 3);
        assert!(matches!(&out[0].1, Loot::Stock { last: false, items, .. } if items.len() == STOCK_MAX));
        assert!(matches!(&out[2].1, Loot::Stock { last: true, items, .. } if items.len() == 50));
        // The guest rebuilds it whole.
        let mut g = Guest::default();
        g.open(0x50, BTreeMap::new());
        let mut fixes = Vec::new();
        for (_, l) in &out {
            fixes.extend(g.hear(l));
        }
        assert_eq!(fixes.len(), 250);
    }

    #[test]
    fn a_take_is_applied_and_the_other_guest_hears_of_it() {
        let mut w = World::with(SAFE, &[(CAPS, 100), (STIMPAK, 4)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -30), (STIMPAK, -1)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -30, -30), (STIMPAK, -1, -1)]);
        assert_eq!((w.count(SAFE, CAPS), w.count(SAFE, STIMPAK)), (70, 3));
        assert_eq!(deltas_to(&out, 2), vec![(CAPS, -30), (STIMPAK, -1)]);
        assert!(deltas_to(&out, 1).is_empty(), "the asker has its answer, not a delta");
        // A put goes in and shows for the other.
        let out = s.request(&mut w, 2, SAFE, &[(PISTOL, 1)], items);
        assert_eq!(result_of(&out, 2), vec![(PISTOL, 1, 1)]);
        assert_eq!(w.count(SAFE, PISTOL), 1);
        assert_eq!(deltas_to(&out, 1), vec![(PISTOL, 1)]);
    }

    #[test]
    fn two_guests_taking_the_last_item_the_first_wins_and_the_second_is_refused() {
        let mut w = World::with(SAFE, &[(STIMPAK, 1)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let first = s.request(&mut w, 2, SAFE, &[(STIMPAK, -1)], items);
        let second = s.request(&mut w, 1, SAFE, &[(STIMPAK, -1)], items);
        assert_eq!(result_of(&first, 2), vec![(STIMPAK, -1, -1)]);
        assert_eq!(result_of(&second, 1), vec![(STIMPAK, -1, 0)], "the loser's take is applied for nothing");
        assert_eq!(w.count(SAFE, STIMPAK), 0);
        // Between the two, the loser was told the item went.
        assert_eq!(deltas_to(&first, 1), vec![(STIMPAK, -1)]);
        assert!(deltas_to(&second, 2).is_empty(), "a refused take changes nothing for the others");
    }

    #[test]
    fn a_take_of_more_than_is_there_is_applied_for_what_is_there() {
        let mut w = World::with(SAFE, &[(CAPS, 5)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -60_000)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -60_000, -5)]);
        assert_eq!(w.count(SAFE, CAPS), 0);
        assert_eq!(deltas_to(&out, 2), vec![(CAPS, -5)]);
        // The same form twice in one request still cannot take more than is there.
        let mut w = World::with(SAFE, &[(CAPS, 5)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -4), (CAPS, -4)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -4, -4), (CAPS, -4, -1)]);
        assert_eq!(w.count(SAFE, CAPS), 0);
    }

    #[test]
    fn what_the_host_does_not_take_from_a_guest() {
        let mut w = World::with(SAFE, &[(CAPS, 5)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        // An unknown form, a put of one, a zero and a count past the bound: applied for 0.
        let out = s.request(&mut w, 1, SAFE, &[(0xBAD, -1), (0xBAD, 5), (CAPS, 0), (CAPS, i32::MIN), (CAPS, COUNT_MAX + 1), (CAPS, -COUNT_MAX - 1)], items);
        assert!(result_of(&out, 1).iter().all(|&(_, _, applied)| applied == 0), "{out:?}");
        assert_eq!(w.0[&SAFE], BTreeMap::from([(CAPS, 5)]), "nothing moved");
        assert!(w.0[&SAFE].keys().all(|&b| items(b)), "no unknown form in it");
        // A guest that did not open it, or opened another: refused whole, others unbothered.
        s.open(&mut w, 2, SAFE);
        let out = s.request(&mut w, 3, SAFE, &[(CAPS, -5)], items);
        assert_eq!(result_of(&out, 3), vec![(CAPS, -5, 0)]);
        assert!(deltas_to(&out, 2).is_empty());
        assert_eq!(w.count(SAFE, CAPS), 5);
        // A reference the host does not hold: nothing to take.
        s.open(&mut w, 1, 0x777);
        let out = s.request(&mut w, 1, 0x777, &[(CAPS, -1)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -1, 0)]);
        // Closed: no more requests count.
        s.close(1, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -1)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -1, 0)]);
        assert_eq!(w.count(SAFE, CAPS), 5);
        // A refused open leaves the guest watching nothing, told the open was refused.
        let out = s.refuse_open(2, SAFE);
        assert_eq!(out, vec![(2, Loot::Refused { reference: SAFE })]);
        assert!(!s.watching(2, SAFE));
    }

    #[test]
    fn the_hosts_own_takes_reach_the_guests_and_come_before_a_late_request() {
        let mut w = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        // The host's player took 7 (not through a request): the sweep tells the guest.
        w.take(SAFE, CAPS, 7);
        let out = s.sweep(&mut w);
        assert_eq!(out, vec![(1, Loot::Delta { reference: SAFE, moves: vec![(CAPS, -7)] })]);
        assert!(s.sweep(&mut w).is_empty(), "told once");
        // And a take before a sweep: its request meets what is there now, and the change is
        // told before the answer.
        w.take(SAFE, CAPS, 2);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -5)], items);
        assert_eq!(out[0], (1, Loot::Delta { reference: SAFE, moves: vec![(CAPS, -2)] }));
        assert_eq!(result_of(&out, 1), vec![(CAPS, -5, -1)]);
        assert_eq!(w.count(SAFE, CAPS), 0);
        // A container that is gone from the host's world: the guests see it empty, once.
        w.0.remove(&SAFE);
        assert_eq!(s.sweep(&mut w), vec![(1, Loot::Stock { reference: SAFE, last: true, items: vec![] })]);
        assert_eq!(s.watched().count(), 0);
        assert!(s.sweep(&mut w).is_empty());
    }

    #[test]
    fn a_refused_request_gives_everything_back_and_changes_nothing() {
        let mut w = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let out = s.refuse(1, SAFE, &[(CAPS, -4), (PISTOL, 1), (CAPS, 0)]);
        assert_eq!(out, vec![(1, Loot::Result { reference: SAFE, moves: vec![(CAPS, -4, 0), (PISTOL, 1, 0)] })]);
        assert_eq!(w.count(SAFE, CAPS), 10);
        assert!(s.sweep(&mut w).is_empty(), "nothing changed for anyone");
        // And the guest that was refused takes its items back out of its pockets.
        let mut g = Guest::default();
        g.open(SAFE, BTreeMap::from([(CAPS, 10)]));
        g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 10)] });
        g.frame(SAFE, &BTreeMap::from([(CAPS, 6)]));
        let Loot::Result { moves, .. } = &out[0].1 else { unreachable!() };
        let fixes = g.hear(&Loot::Result { reference: SAFE, moves: vec![moves[0]] });
        assert_eq!(fixes, vec![Fix::Player { base: CAPS, delta: -4 }, Fix::Container { reference: SAFE, base: CAPS, to: 10 }]);
    }

    #[test]
    fn a_guest_that_leaves_looks_at_nothing() {
        let mut w = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        s.forget(1);
        assert!(!s.watching(1, SAFE) && s.watching(2, SAFE));
        s.forget(2);
        assert_eq!(s.watched().count(), 0);
    }

    /// A guest's two copies as the game keeps them, followed by [`Fix`]es.
    #[derive(Default)]
    struct Pockets {
        container: BTreeMap<u32, i32>,
        player: BTreeMap<u32, i32>,
    }

    impl Pockets {
        fn apply(&mut self, fixes: &[Fix]) {
            for f in fixes {
                match *f {
                    Fix::Container { to, base, .. } => {
                        if to > 0 {
                            self.container.insert(base, to);
                        } else {
                            self.container.remove(&base);
                        }
                    }
                    Fix::Player { base, delta } => {
                        let n = (self.player.get(&base).copied().unwrap_or(0) + delta).max(0);
                        if n > 0 {
                            self.player.insert(base, n);
                        } else {
                            self.player.remove(&base);
                        }
                    }
                }
            }
        }
        /// What the player's menu does: move `n` of `base` out of the container (a take).
        fn take(&mut self, base: u32, n: i32) {
            let have = self.container.get(&base).copied().unwrap_or(0);
            let t = have.min(n);
            if t <= 0 {
                return;
            }
            if have == t {
                self.container.remove(&base);
            } else {
                self.container.insert(base, have - t);
            }
            *self.player.entry(base).or_insert(0) += t;
        }
    }

    /// Send what `guest` asked, deliver the host's answers back to every guest, run each
    /// side's fixes.
    struct Table {
        host: World,
        shared: Shared,
        guests: BTreeMap<u8, (Guest, Pockets)>,
    }

    impl Table {
        fn new(items: &[(u32, i32)], players: &[u8]) -> Table {
            let mut t = Table { host: World::with(SAFE, items), shared: Shared::default(), guests: BTreeMap::new() };
            for &p in players {
                // A guest's own game holds its own, different copy of the safe.
                let (mut g, mut k) = (Guest::default(), Pockets::default());
                k.container = BTreeMap::from([(CAPS, 999)]);
                let open = g.open(SAFE, k.container.clone());
                assert_eq!(open, Loot::Open { reference: SAFE });
                t.guests.insert(p, (g, k));
                let out = t.shared.open(&mut t.host, p, SAFE);
                t.deliver(out);
            }
            t
        }
        fn deliver(&mut self, out: Vec<Out>) {
            for (to, l) in out {
                let (g, k) = self.guests.get_mut(&to).unwrap();
                let fixes = g.hear(&l);
                k.apply(&fixes);
                g.wrote(SAFE, &k.container);
            }
        }
        /// The guest's menu moved items; its frame sends the asks.
        fn ask(&mut self, p: u8) -> Vec<Loot> {
            let (g, k) = self.guests.get_mut(&p).unwrap();
            g.frame(SAFE, &k.container)
        }
        fn host_decides(&mut self, p: u8, asks: Vec<Loot>) -> Vec<Out> {
            let mut out = Vec::new();
            for l in asks {
                let Loot::Request { reference, moves } = l else { panic!("a request") };
                out.extend(self.shared.request(&mut self.host, p, reference, &moves, items));
            }
            out
        }
    }

    #[test]
    fn a_guest_sees_the_hosts_contents_and_a_take_stays_taken() {
        let mut t = Table::new(&[(CAPS, 100), (STIMPAK, 2)], &[1]);
        // Its own different copy gave way to the host's.
        assert_eq!(t.guests[&1].1.container, BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]));
        t.guests.get_mut(&1).unwrap().1.take(CAPS, 40);
        let asks = t.ask(1);
        assert_eq!(asks, vec![Loot::Request { reference: SAFE, moves: vec![(CAPS, -40)] }]);
        let out = t.host_decides(1, asks);
        t.deliver(out);
        let (_, k) = &t.guests[&1];
        assert_eq!(k.player, BTreeMap::from([(CAPS, 40)]));
        assert_eq!(k.container, BTreeMap::from([(CAPS, 60), (STIMPAK, 2)]));
        assert_eq!(t.host.count(SAFE, CAPS), 60);
        assert!(t.ask(1).is_empty(), "an answered take asks for nothing more");
    }

    #[test]
    fn the_loser_of_a_race_gives_the_item_back_and_nothing_is_doubled() {
        let mut t = Table::new(&[(STIMPAK, 1)], &[1, 2]);
        // Both menus show the one stimpak and both players take it before hearing of the other.
        t.guests.get_mut(&1).unwrap().1.take(STIMPAK, 1);
        t.guests.get_mut(&2).unwrap().1.take(STIMPAK, 1);
        let (a1, a2) = (t.ask(1), t.ask(2));
        // Guest 2's request reaches the host first.
        let out2 = t.host_decides(2, a2);
        let out1 = t.host_decides(1, a1);
        t.deliver(out2);
        t.deliver(out1);
        let total = |t: &Table| t.guests.values().map(|(_, k)| k.player.get(&STIMPAK).copied().unwrap_or(0)).sum::<i32>();
        assert_eq!(t.guests[&2].1.player.get(&STIMPAK), Some(&1), "the first request won");
        assert_eq!(t.guests[&1].1.player.get(&STIMPAK), None, "the loser gave it back");
        assert_eq!(total(&t) + t.host.count(SAFE, STIMPAK), 1, "one item in the world, once");
        for (_, k) in t.guests.values() {
            assert!(k.container.is_empty(), "both menus show it gone");
        }
        assert!(t.ask(1).is_empty() && t.ask(2).is_empty(), "the corrections are not taken for moves");
    }

    #[test]
    fn a_guests_put_and_the_hosts_own_take_both_show_in_an_open_menu() {
        let mut t = Table::new(&[(CAPS, 10)], &[1, 2]);
        // Guest 1 puts a pistol in: moved at once in its copy, the host adds it, guest 2 sees it.
        {
            let k = &mut t.guests.get_mut(&1).unwrap().1;
            k.container.insert(PISTOL, 1);
        }
        let asks = t.ask(1);
        let out = t.host_decides(1, asks);
        t.deliver(out);
        assert_eq!(t.host.count(SAFE, PISTOL), 1);
        assert_eq!(t.guests[&2].1.container.get(&PISTOL), Some(&1));
        // The host's own player takes the caps; both open menus follow.
        t.host.take(SAFE, CAPS, 10);
        let out = t.shared.sweep(&mut t.host);
        t.deliver(out);
        for (_, k) in t.guests.values() {
            assert_eq!(k.container, BTreeMap::from([(PISTOL, 1)]));
        }
    }

    #[test]
    fn a_take_made_before_the_stock_arrives_is_still_decided_by_the_host() {
        // The guest's menu opens on its own copy (999 caps) and the player takes 5 at once.
        let mut host = World::with(SAFE, &[(CAPS, 3)]);
        let mut shared = Shared::default();
        let mut g = Guest::default();
        let mut k = Pockets { container: BTreeMap::from([(CAPS, 999)]), ..Pockets::default() };
        g.open(SAFE, k.container.clone());
        k.take(CAPS, 5);
        let asks = g.frame(SAFE, &k.container);
        // The host hears the open, then the take (the stream is ordered).
        let mut out = shared.open(&mut host, 1, SAFE);
        for l in asks {
            let Loot::Request { reference, moves } = l else { panic!() };
            out.extend(shared.request(&mut host, 1, reference, &moves, items));
        }
        for (_, l) in out {
            let fixes = g.hear(&l);
            k.apply(&fixes);
            g.wrote(SAFE, &k.container);
        }
        assert_eq!(host.count(SAFE, CAPS), 0);
        assert_eq!(k.player.get(&CAPS), Some(&3), "5 asked, 3 there: the guest keeps 3, not 5");
        assert!(k.container.is_empty());
    }

    #[test]
    fn closing_waits_for_the_answers_and_a_stock_for_a_closed_menu_is_ignored() {
        let mut g = Guest::default();
        let mut k = Pockets::default();
        g.open(SAFE, BTreeMap::from([(CAPS, 4)]));
        g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 4)] });
        k.container = BTreeMap::from([(CAPS, 4)]);
        g.wrote(SAFE, &k.container);
        k.take(CAPS, 4);
        let asks = g.frame(SAFE, &k.container);
        assert_eq!(asks.len(), 1);
        assert_eq!(g.close(SAFE), Some(Loot::Close { reference: SAFE }));
        assert!(g.knows(SAFE), "an ask is still unanswered");
        assert_eq!(g.open_ones().count(), 0);
        assert!(g.frame(SAFE, &BTreeMap::new()).is_empty(), "a closed menu asks no more");
        assert!(g.hear(&Loot::Delta { reference: SAFE, moves: vec![(CAPS, 1)] }).is_empty());
        // The host refused the take: the guest still gives it back after closing.
        let fixes = g.hear(&Loot::Result { reference: SAFE, moves: vec![(CAPS, -4, 0)] });
        assert_eq!(fixes, vec![Fix::Player { base: CAPS, delta: -4 }]);
        assert!(!g.knows(SAFE), "nothing left to answer");
        assert_eq!(g.close(SAFE), None);
        // A container it never opened: no word of the host's changes anything.
        assert!(g.hear(&Loot::Stock { reference: 0x5, last: true, items: vec![(CAPS, 9)] }).is_empty());
        assert!(g.hear(&Loot::Result { reference: 0x5, moves: vec![(CAPS, -1, 0)] }).is_empty());
        assert!(g.hear(&Loot::Refused { reference: 0x5 }).is_empty());
    }

    #[test]
    fn a_refused_open_leaves_the_guests_copy_intact_and_read_only() {
        let mut s = Shared::default();
        let mut g = Guest::default();
        let mut k = Pockets { container: BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]), player: BTreeMap::from([(PISTOL, 3)]) };
        assert_eq!(g.open(SAFE, k.container.clone()), Loot::Open { reference: SAFE });
        let refused = s.refuse_open(1, SAFE);
        assert_eq!(refused, vec![(1, Loot::Refused { reference: SAFE })]);
        // Refusal does NOT wipe the local container.
        assert!(g.hear(&refused[0].1).is_empty(), "local copy stays intact");
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]));
        // Any take attempt while refused sends nothing to the host and is reverted locally.
        k.take(CAPS, 10);
        assert!(g.frame(SAFE, &k.container).is_empty(), "refused open sends no requests");
        let fixes = g.revert_refused(SAFE, &k.container);
        k.apply(&fixes);
        g.wrote(SAFE, &k.container);
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]));
        assert_eq!(k.player, BTreeMap::from([(PISTOL, 3)]));
        // Any put attempt while refused is also reverted locally.
        k.player.insert(PISTOL, 2);
        k.container.insert(PISTOL, 1);
        assert!(g.frame(SAFE, &k.container).is_empty());
        let fixes = g.revert_refused(SAFE, &k.container);
        k.apply(&fixes);
        g.wrote(SAFE, &k.container);
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]));
        assert_eq!(k.player, BTreeMap::from([(PISTOL, 3)]));
        // Closing cleans up with no Close on the wire, and a later re-open can succeed.
        assert_eq!(g.close(SAFE), None);
        assert!(!g.knows(SAFE));
        assert_eq!(g.open(SAFE, k.container.clone()), Loot::Open { reference: SAFE });
        let mut host = World::with(SAFE, &[(CAPS, 10)]);
        let stock = s.open(&mut host, 1, SAFE);
        for (_, l) in &stock {
            let fixes = g.hear(l);
            k.apply(&fixes);
            g.wrote(SAFE, &k.container);
        }
        assert_eq!(k.container, BTreeMap::from([(CAPS, 10)]), "accepted re-open syncs normally");
    }

    #[test]
    fn a_take_before_refused_open_arrives_reverts_to_the_intact_local_copy() {
        let mut host = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        let mut g = Guest::default();
        let mut k = Pockets { container: BTreeMap::from([(CAPS, 50)]), player: BTreeMap::new() };
        g.open(SAFE, k.container.clone());
        // Guest takes 5 caps before hearing Refused.
        k.take(CAPS, 5);
        let asks = g.frame(SAFE, &k.container);
        assert_eq!(asks, vec![Loot::Request { reference: SAFE, moves: vec![(CAPS, -5)] }]);
        // Host refuses the open, then refuses the in-flight request (guest is not watching).
        let mut out = s.refuse_open(1, SAFE);
        let Loot::Request { reference, moves } = &asks[0] else { panic!() };
        out.extend(s.request(&mut host, 1, *reference, moves, items));
        for (_, l) in &out {
            let fixes = g.hear(l);
            k.apply(&fixes);
            g.wrote(SAFE, &k.container);
        }
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50)]), "container restored to intact local copy");
        assert!(k.player.is_empty(), "taken caps returned from pockets");
        assert_eq!(host.count(SAFE, CAPS), 10, "host untouched");
    }

    #[test]
    fn guest_puts_are_capped_per_request_without_losing_larger_stacks() {
        // Forged request with MOVES_MAX moves of COUNT_MAX each: host caps total to PUT_MAX.
        let mut host = World::with(SAFE, &[]);
        let mut s = Shared::default();
        s.open(&mut host, 1, SAFE);
        let forged = vec![(CAPS, COUNT_MAX); MOVES_MAX];
        let out = s.request(&mut host, 1, SAFE, &forged, items);
        assert_eq!(host.count(SAFE, CAPS), PUT_MAX, "total put capped to PUT_MAX per request");
        let res = result_of(&out, 1);
        assert_eq!(res[0], (CAPS, COUNT_MAX, PUT_MAX));
        assert!(res[1..].iter().all(|&(_, _, applied)| applied == 0));
        // Legitimate larger stack (2,500 caps) put by a guest: host accepts PUT_MAX and returns
        // the excess to the guest's pockets so nothing is silently lost.
        let mut t = Table::new(&[], &[1]);
        {
            let k = &mut t.guests.get_mut(&1).unwrap().1;
            k.container.insert(CAPS, 2_500);
        }
        let asks = t.ask(1);
        let out = t.host_decides(1, asks);
        t.deliver(out);
        let (_, k) = &t.guests[&1];
        assert_eq!(t.host.count(SAFE, CAPS), PUT_MAX);
        assert_eq!(k.container.get(&CAPS), Some(&PUT_MAX));
        assert_eq!(k.player.get(&CAPS), Some(&(2_500 - PUT_MAX)), "excess returned to pockets");
        assert_eq!(k.container.get(&CAPS).copied().unwrap_or(0) + k.player.get(&CAPS).copied().unwrap_or(0), 2_500, "zero silent loss");
        // Even a stack larger than COUNT_MAX (70,000 caps) is split into wire-valid steps and
        // loses nothing.
        let mut t2 = Table::new(&[], &[1]);
        {
            let k = &mut t2.guests.get_mut(&1).unwrap().1;
            k.container.insert(CAPS, 70_000);
        }
        let asks = t2.ask(1);
        assert!(asks.iter().all(|l| unpack_loot(&pack_loot(l)).is_some()), "every split request is wire-valid");
        let out = t2.host_decides(1, asks);
        t2.deliver(out);
        let (_, k2) = &t2.guests[&1];
        assert_eq!(t2.host.count(SAFE, CAPS), PUT_MAX);
        assert_eq!(k2.container.get(&CAPS).copied().unwrap_or(0) + k2.player.get(&CAPS).copied().unwrap_or(0), 70_000, "zero silent loss past COUNT_MAX");
        // Takes are NOT capped by PUT_MAX: taking 5,000 caps that are actually in the host's
        // container still succeeds in full.
        let mut t3 = Table::new(&[(CAPS, 5_000)], &[1]);
        t3.guests.get_mut(&1).unwrap().1.take(CAPS, 5_000);
        let asks = t3.ask(1);
        let out = t3.host_decides(1, asks);
        t3.deliver(out);
        assert_eq!(t3.host.count(SAFE, CAPS), 0);
        assert_eq!(t3.guests[&1].1.player.get(&CAPS), Some(&5_000));
    }
}
