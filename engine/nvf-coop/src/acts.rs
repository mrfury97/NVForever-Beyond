//! What an actor did, on an optional negotiated lane (`docs/design/coop-net-core.md`,
//! feature `6398` revision `1`; `docs/design/coop-anim-sync.md`): the detail of an attack
//! or a reload that the core pose and state records only count or do not say, so a copy of
//! the actor on another screen plays the same clip.
//!
//! - [`Act`]: who did it ([`Who`]), its count, and what it was ([`What`]). An attack's count
//!   is the one the actor's pose (`crate::repl::ActorPose::attacks`) or state
//!   (`crate::net::PlayerState::attacks`) carries, which ties the two together. A peer
//!   without the lane still plays an attack for each new count, as a plain one.
//! - [`encode`] / [`decode`]: a packet's body, inside the kind 32 envelope: how many acts,
//!   then each act's tag, the length of what follows, and that. A tag this build does not
//!   know is skipped by its length, so a new kind of act needs no new revision.
//! - [`Receiver`]: each act once. The packets are unreliable and each goes
//!   [`crate::net::COPIES`] times.
//! - [`check`]: the host's check on a guest's packet. A guest tells only its own player's
//!   attacks; the NPCs are the host's.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::guard::Rate;
use crate::item_use::{newer, RESYNC};
use crate::net::{attack, COPIES};

/// Whose act it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    /// One of the host's NPCs, by its reference.
    Npc(u32),
    /// A player, by its id.
    Player(u8),
}

/// A swing's attack group and form, so that every game plays the same clip of a combo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swing {
    /// The attack group: [`Swing::OWN`], [`Swing::RIGHT`], [`Swing::LEFT`], or 3 to
    /// [`Swing::LAST`] for Attack3 to Attack9.
    pub group: u8,
    /// Its `_b` form (else its `_a` form).
    pub form_b: bool,
}

impl Swing {
    /// The weapon's own attack group (the first swing of a run).
    pub const OWN: u8 = 0;
    pub const RIGHT: u8 = 1;
    pub const LEFT: u8 = 2;
    /// The first and last numbered groups.
    pub const FIRST: u8 = 3;
    pub const LAST: u8 = 9;
    const FORM_B: u8 = 0x80;

    fn byte(self) -> u8 {
        self.group | if self.form_b { Self::FORM_B } else { 0 }
    }

    fn of(byte: u8) -> Self {
        Self { group: byte & !Self::FORM_B, form_b: byte & Self::FORM_B != 0 }
    }
}

/// An attack: what [`attack`] kind it was, and for a swing which one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attack {
    /// One of [`attack`]'s kinds: a shot, a swing, or a power attack and its direction.
    pub kind: u8,
    /// Which swing ([`attack::SWING`] only; the default for the others).
    pub swing: Swing,
    /// Which of its attack clips in turn it began with, for an actor whose clips go in turn
    /// (a creature); 0 for the others.
    pub turn: u8,
}

impl Attack {
    /// Whether the protocol defines it: a known kind, a known group, and a swing's group
    /// and form on a swing alone.
    pub fn valid(&self) -> bool {
        self.kind <= attack::POWER_RIGHT && self.swing.group <= Swing::LAST && (self.kind == attack::SWING || self.swing == Swing::default())
    }
}

/// What an actor did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Attack(Attack),
    /// A reload; `round`: one more round of a weapon loaded round by round (the reload clip
    /// again, after the opening clip or the round before).
    Reload { round: bool },
    /// How it moves from now on, until told otherwise: swimming, in the air, or neither
    /// (never both).
    Moves { swimming: bool, in_air: bool },
    /// A hit reaction, for where it was hit (`GetHitLocation`'s numbering, up to
    /// [`LOCATION_LAST`]; the torso's when its guard was broken).
    Reacts { location: u8 },
    /// Whether it limps on a crippled leg from now on, until told otherwise.
    Limps { on: bool },
}

/// The last hit location, the weapon's (`BodyPart::location` in `fnv-combat`) [documented:
/// xEdit wbBodyLocationEnum; GECK wiki GetHitLocation].
pub const LOCATION_LAST: u8 = 14;

impl What {
    /// Its tag on the wire.
    pub fn tag(&self) -> u8 {
        match self {
            What::Attack(_) => 1,
            What::Reload { .. } => 2,
            What::Moves { .. } => 3,
            What::Reacts { .. } => 4,
            What::Limps { .. } => 5,
        }
    }
}

/// One act of one actor: its `count`th of that kind (wrapping).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Act {
    pub who: Who,
    pub count: u16,
    pub what: What,
}

/// Acts in one packet at most [design: 1 + 64 * 12 bytes, within the 1024 of a lane's body].
pub const PER_PACKET: usize = 64;

/// The guard's rate for a guest's packets, in copies [design: a packet a swing; an unarmed
/// flurry is a few a second].
pub const RATE: Rate = Rate { burst: 20.0 * COPIES as f32, per_sec: 10.0 * COPIES as f32 };

/// The actors [`Receiver`] keeps the counts of before it forgets the quiet ones [design:
/// far more than fight round a player at once].
const KEPT: usize = 512;

/// A packet's body; `None` when there is nothing to tell, too much, or an attack the
/// protocol does not define.
pub fn encode(acts: &[Act]) -> Option<Vec<u8>> {
    if acts.is_empty() || acts.len() > PER_PACKET {
        return None;
    }
    let mut b = vec![acts.len() as u8];
    for a in acts {
        let at = b.len();
        b.extend_from_slice(&[a.what.tag(), 0]);
        let (class, id) = match a.who {
            Who::Npc(r) => (0, r),
            Who::Player(p) => (1, u32::from(p)),
        };
        b.push(class);
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(&a.count.to_le_bytes());
        match a.what {
            What::Attack(k) if k.valid() => b.extend_from_slice(&[k.kind, k.swing.byte(), k.turn]),
            What::Attack(_) => return None,
            What::Reload { round } => b.push(u8::from(round)),
            What::Moves { swimming: true, in_air: true } => return None,
            What::Moves { swimming, in_air } => b.push(u8::from(swimming) | u8::from(in_air) << 1),
            What::Reacts { location } if location > LOCATION_LAST => return None,
            What::Reacts { location } => b.push(location),
            What::Limps { on } => b.push(u8::from(on)),
        }
        b[at + 1] = (b.len() - at - 2) as u8;
    }
    Some(b)
}

/// A body as [`encode`] wrote it, without the acts whose tag this build does not know.
/// `None` for one cut short or with bytes over, and for an act it does know with a value
/// the protocol does not define.
pub fn decode(b: &[u8]) -> Option<Vec<Act>> {
    let (&n, mut b) = b.split_first()?;
    if n == 0 || usize::from(n) > PER_PACKET {
        return None;
    }
    let mut acts = Vec::new();
    for _ in 0..n {
        let (&[tag, len], rest) = b.split_first_chunk::<2>()?;
        let (body, rest) = rest.split_at_checked(usize::from(len))?;
        b = rest;
        if !matches!(tag, 1..=5) {
            continue;
        }
        let (&[class, i0, i1, i2, i3, c0, c1], what) = body.split_first_chunk::<7>()?;
        let id = u32::from_le_bytes([i0, i1, i2, i3]);
        let who = match class {
            0 => Who::Npc(id),
            1 => Who::Player(u8::try_from(id).ok()?),
            _ => return None,
        };
        let what = match (tag, what) {
            (1, &[kind, swing, turn]) => What::Attack(Some(Attack { kind, swing: Swing::of(swing), turn }).filter(Attack::valid)?),
            (2, &[round @ (0 | 1)]) => What::Reload { round: round == 1 },
            (3, &[m @ 0..=2]) => What::Moves { swimming: m == 1, in_air: m == 2 },
            (4, &[location @ 0..=LOCATION_LAST]) => What::Reacts { location },
            (5, &[on @ (0 | 1)]) => What::Limps { on: on == 1 },
            _ => return None,
        };
        acts.push(Act { who, count: u16::from_le_bytes([c0, c1]), what });
    }
    b.is_empty().then_some(acts)
}

/// The host's check on a guest's packet: its own player's attacks and whether it limps, and
/// nothing else (its reloads are counted in its state, which says too whether it swims or is
/// in the air; how a hit staggers it is the host's to say).
pub fn check(sender: u8, acts: &[Act]) -> bool {
    acts.iter().all(|a| a.who == Who::Player(sender) && matches!(a.what, What::Attack(_) | What::Limps { .. }))
}

/// A state heard again this long after is no copy of the packet before [design: half the
/// second it is told again in].
const TOLD_AGAIN: Duration = Duration::from_millis(500);

/// How long after an act a new stream cannot be a new game's [design: a game takes longer to
/// load].
const JUST_NOW: Duration = Duration::from_secs(1);

/// The order and duplicate check on the acts heard: one run of counts per actor and tag.
#[derive(Default)]
pub struct Receiver {
    last: HashMap<(Who, u8), (u16, Instant)>,
}

impl Receiver {
    /// The acts not heard before: newer than the newest heard of that actor and tag, or the
    /// first in [`RESYNC`] (an actor's counts start again with its game). A state told again
    /// ([`What::Moves`], [`What::Limps`]) is taken too, that it still lasts being news, but not its copies.
    pub fn take(&mut self, mut acts: Vec<Act>, now: Instant) -> Vec<Act> {
        let quiet = |at: Instant| now.saturating_duration_since(at) >= RESYNC;
        if self.last.len() > KEPT {
            self.last.retain(|_, (_, at)| !quiet(*at));
        }
        acts.retain(|a| {
            let key = (a.who, a.what.tag());
            let new = self.last.get(&key).is_none_or(|&(last, at)| quiet(at) || newer(a.count, last) || (a.count == last && matches!(a.what, What::Moves { .. } | What::Limps { .. }) && now.saturating_duration_since(at) >= TOLD_AGAIN));
            if new {
                self.last.insert(key, (a.count, now));
            }
            new
        });
        acts
    }

    /// Forget a player (it left or its game started again).
    pub fn forget(&mut self, player: u8) {
        self.last.retain(|(who, _), _| *who != Who::Player(player));
    }

    /// Forget the host's NPCs (its stream started again, and their counts may have). Not one
    /// heard [`JUST_NOW`]: a host game started again cannot be that quick, so the same one
    /// goes on, and a late copy of that act is no new one.
    pub fn forget_npcs(&mut self, now: Instant) {
        self.last.retain(|(who, _), (_, at)| !matches!(who, Who::Npc(_)) || now.saturating_duration_since(*at) < JUST_NOW);
    }

    /// Forget every actor (the host's game started again, or this guest moved to another).
    pub fn clear(&mut self) {
        self.last.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swing(who: Who, count: u16) -> Act {
        Act { who, count, what: What::Attack(Attack { kind: attack::SWING, swing: Swing { group: 7, form_b: true }, turn: 4 }) }
    }

    fn moves(npc: u32, count: u16, swimming: bool, in_air: bool) -> Act {
        Act { who: Who::Npc(npc), count, what: What::Moves { swimming, in_air } }
    }

    fn all() -> Vec<Act> {
        vec![
            swing(Who::Npc(0x0010_A2B3), 65535),
            swing(Who::Player(3), 9),
            Act { who: Who::Npc(0xFF00_0801), count: 1, what: What::Attack(Attack { kind: attack::POWER_LEFT, ..Attack::default() }) },
            Act { who: Who::Npc(7), count: 2, what: What::Attack(Attack::default()) },
            Act { who: Who::Npc(7), count: 3, what: What::Reload { round: true } },
            Act { who: Who::Npc(7), count: 4, what: What::Reload { round: false } },
            moves(7, 1, true, false),
            moves(7, 2, false, true),
            moves(7, 3, false, false),
            Act { who: Who::Npc(7), count: 1, what: What::Reacts { location: LOCATION_LAST } },
            Act { who: Who::Player(2), count: 1, what: What::Reacts { location: 0 } },
            Act { who: Who::Npc(7), count: 1, what: What::Limps { on: true } },
            Act { who: Who::Player(3), count: 2, what: What::Limps { on: false } },
        ]
    }

    #[test]
    fn a_packet_goes_over_whole_and_one_cut_short_does_not_parse() {
        let b = encode(&all()).unwrap();
        assert_eq!(decode(&b), Some(all()));
        for end in 0..b.len() {
            assert!(decode(&b[..end]).is_none(), "cut at {end}");
        }
        assert!(decode(&[b.as_slice(), &[0]].concat()).is_none(), "bytes over");
        assert!(encode(&[]).is_none());
        // A full packet fits a lane's body; one act more is refused.
        let full = vec![swing(Who::Npc(1), 1); PER_PACKET];
        assert!(encode(&full).is_some_and(|b| b.len() <= 1024));
        assert!(encode(&[full, vec![swing(Who::Npc(1), 1)]].concat()).is_none());
    }

    /// A later build's kind of act is passed over; what follows it is still heard.
    #[test]
    fn an_unknown_tag_is_skipped_by_its_length() {
        let known = encode(&[swing(Who::Npc(5), 1)]).unwrap();
        let mut b = vec![2, 200, 3, 9, 9, 9];
        b.extend_from_slice(&known[1..]);
        assert_eq!(decode(&b), Some(vec![swing(Who::Npc(5), 1)]));
        b[2] = 250;
        assert!(decode(&b).is_none(), "a length past the end");
    }

    #[test]
    fn a_value_the_protocol_does_not_define_is_refused_both_ways() {
        let bad = [
            Attack { kind: attack::POWER_RIGHT + 1, ..Attack::default() },
            Attack { kind: attack::SWING, swing: Swing { group: Swing::LAST + 1, form_b: false }, turn: 0 },
            Attack { kind: attack::POWER, swing: Swing { group: 0, form_b: true }, turn: 0 },
            Attack { kind: attack::SHOT, swing: Swing { group: Swing::LEFT, form_b: false }, turn: 0 },
        ];
        let good = encode(&[swing(Who::Npc(5), 1)]).unwrap();
        for k in bad {
            assert!(encode(&[Act { what: What::Attack(k), ..swing(Who::Npc(5), 1) }]).is_none(), "{k:?}");
            let mut b = good.clone();
            let at = b.len() - 3;
            (b[at], b[at + 1]) = (k.kind, k.swing.byte());
            assert!(decode(&b).is_none(), "{k:?}");
        }
        // Swimming and in the air at once.
        assert!(encode(&[moves(5, 1, true, true)]).is_none());
        let mut b = encode(&[moves(5, 1, true, false)]).unwrap();
        *b.last_mut().unwrap() = 3;
        assert!(decode(&b).is_none());
        // A hit location no body has, and a limp that is neither.
        assert!(encode(&[Act { who: Who::Npc(5), count: 1, what: What::Reacts { location: LOCATION_LAST + 1 } }]).is_none());
        for (what, bad) in [(What::Reacts { location: 3 }, LOCATION_LAST + 1), (What::Limps { on: true }, 2)] {
            let mut b = encode(&[Act { who: Who::Npc(5), count: 1, what }]).unwrap();
            *b.last_mut().unwrap() = bad;
            assert!(decode(&b).is_none(), "{what:?}");
        }
        // A class no actor has, and a player id over a byte.
        for (at, v) in [(3, 2), (5, 1)] {
            let mut b = encode(&[swing(Who::Player(1), 1)]).unwrap();
            b[at] = v;
            assert!(decode(&b).is_none(), "at {at}");
        }
    }

    #[test]
    fn each_act_is_taken_once_and_in_order() {
        let t = Instant::now();
        let mut r = Receiver::default();
        let (npc, player) = (Who::Npc(1), Who::Player(1));
        let take = |r: &mut Receiver, who, count, at| !r.take(vec![swing(who, count)], at).is_empty();
        assert!(take(&mut r, npc, 65535, t));
        assert!(!take(&mut r, npc, 65535, t), "a copy");
        assert!(take(&mut r, npc, 0, t), "the count wraps");
        assert!(!take(&mut r, npc, 65535, t), "late");
        assert!(take(&mut r, player, 0, t), "a player's own run, whatever number an NPC has");
        // A state told again is taken, its copies and an older one are not.
        let moves = |count| Act { who: npc, count, what: What::Moves { swimming: true, in_air: false } };
        for (count, after, taken) in [(2, Duration::ZERO, 1), (2, Duration::ZERO, 0), (2, TOLD_AGAIN, 1), (1, TOLD_AGAIN, 0)] {
            assert_eq!(r.take(vec![moves(count)], t + after).len(), taken, "{count} {after:?}");
        }
        // Its reloads are a run of their own.
        assert_eq!(r.take(vec![Act { who: npc, count: 0, what: What::Reload { round: false } }], t).len(), 1);
        // Its game started again: a lower count, after a quiet spell or once forgotten.
        assert!(take(&mut r, npc, 1, t));
        assert!(!take(&mut r, npc, 0, t + RESYNC - Duration::from_millis(1)));
        assert!(take(&mut r, npc, 0, t + RESYNC));
        r.forget(1);
        assert!(take(&mut r, player, 0, t));
        assert!(take(&mut r, player, 5, t));
        // Not forgotten: it was heard just now, so the same game goes on.
        r.forget_npcs(t + RESYNC);
        assert!(!take(&mut r, npc, 0, t + RESYNC));
        r.forget_npcs(t + RESYNC + JUST_NOW);
        assert!(take(&mut r, npc, 0, t) && !take(&mut r, player, 5, t), "the players' counts are not the host's");
        r.clear();
        assert!(take(&mut r, npc, 0, t));
    }

    #[test]
    fn the_receiver_does_not_grow_with_every_actor_heard() {
        let t = Instant::now();
        let mut r = Receiver::default();
        for n in 0..=KEPT as u32 {
            r.take(vec![swing(Who::Npc(n), 1)], t);
        }
        r.take(vec![swing(Who::Npc(u32::MAX), 1)], t + RESYNC);
        assert_eq!(r.last.len(), 1);
    }

    #[test]
    fn a_guest_tells_only_its_own_players_attacks() {
        assert!(check(2, &[swing(Who::Player(2), 1)]));
        let own = |what| check(2, &[Act { who: Who::Player(2), count: 1, what }]);
        assert!(own(What::Limps { on: true }) && !own(What::Reacts { location: 0 }) && !own(What::Moves { swimming: true, in_air: false }));
        assert!(!check(2, &[swing(Who::Player(1), 1)]));
        assert!(!check(2, &[swing(Who::Npc(2), 1)]));
        assert!(!check(2, &[swing(Who::Player(2), 1), Act { who: Who::Player(2), count: 1, what: What::Reload { round: false } }]));
    }
}
