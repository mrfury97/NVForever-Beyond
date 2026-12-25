//! The generic records the reliable stream ([`crate::rel`]) carries: changes to a
//! reference's components ([`Change`], each one's [`Value`]), what the other side holds
//! ([`Shadow`], so a change goes only when it differs), and digests of what a guest
//! holds ([`Digest`]), for the host to compare with its own and send again what differs.
//! The world's records ride it too: an object a guest's physics moves ([`Carry`]), a
//! player's dropped items ([`Loose`]) and the visible side effects of the host's scripts
//! ([`Effect`]). Beside the stream, the compact pose of each moving actor ([`ActorPose`],
//! unreliable, newest wins: `crate::net::Msg::Actors`).
//! Nothing here knows about the game: the values are what the game side reads and writes.
//!
//! An item on the reliable stream is a kind byte, then its records. Little-endian. Every
//! list is bounded (by its own bound, or by the item's [`crate::rel::ITEM_MAX`]), and the
//! world records' floats must be finite: an item that breaks either does not parse.

use std::collections::HashMap;

/// Reliable item kinds.
pub mod kind {
    /// Host to guest: changes ([`super::Change`]).
    pub const CHANGES: u8 = 1;
    /// Guest to host: what the guest holds of references ([`super::Digest`]).
    pub const DIGEST: u8 = 2;
    /// World sync's kinds are 0x10-0x2F (each co-op piece has its own range).
    /// Host to guest: script effects ([`super::Effect`]); guest to host, only the
    /// syncing screen's ask ([`super::Effect::Sync`]).
    pub const EFFECTS: u8 = 0x10;
    /// Guest to host: an object the guest's physics moves (held, or falling after a
    /// throw or a drop), with its pose ([`super::Carry`]).
    pub const CARRY: u8 = 0x11;
    /// Both ways: a player's dropped items ([`super::Loose`]).
    pub const LOOSE: u8 = 0x12;
    /// Both ways: shared loot, the host's one copy of every container and body
    /// ([`crate::loot::Loot`]).
    pub const LOOT: u8 = 0x17;
    /// Both ways: an explosion that went off in the sender's world ([`super::Blast`]).
    pub const BLAST: u8 = 0x13;
    /// Both ways: mines and traps ([`super::Trap`]).
    pub const TRAP: u8 = 0x14;
    /// Guest to host: the perks and traits the guest's character holds ([`super::pack_perks`]),
    /// for the scripts the host runs on its behalf (a trigger it walked into that asks
    /// `player.HasPerk`).
    pub const PERKS: u8 = 0x15;
    /// Host to guest: a shot whose flight the guest draws, for show only ([`super::Shot`]).
    pub const SHOT: u8 = 0x16;
    /// Both ways: an impact (a bullet's spark, decal, blood and sound) that took place in the
    /// sender's world ([`super::Impact`]).
    pub const IMPACT: u8 = 0x18;
}

/// What an inventory entry carries beyond its base form, as the game's inventory keeps it
/// and a drop or a pickup moves it unchanged: the condition (a fraction of full health),
/// the attached weapon mods (flag bits 1, 2, 4: slots 1 to 3), the loaded-magazine round
/// count a weapon was put away with, and the owner (a form). The default is a plain item
/// (nothing set), which is one flag byte on the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ItemData {
    pub condition: Option<f32>,
    pub mods: u8,
    pub magazine: Option<u16>,
    pub owner: Option<u32>,
}

impl ItemData {
    const HAS_CONDITION: u8 = 1;
    const HAS_MODS: u8 = 2;
    const HAS_MAGAZINE: u8 = 4;
    const HAS_OWNER: u8 = 8;
    /// The weapon mod slots there are (flag bits of [`ItemData::mods`]).
    pub const MODS_MASK: u8 = 7;
    /// The most rounds a saved magazine may hold [design: well above any clip, a drum
    /// with its mods].
    pub const MAGAZINE_MAX: u16 = 4096;

    /// Nothing set: a plain item.
    pub fn is_plain(&self) -> bool {
        *self == ItemData::default()
    }

    /// Whether every value is one a player's game keeps: the condition within 0 and 1,
    /// only the three mod slots, a magazine within [`ItemData::MAGAZINE_MAX`]. (Whether
    /// the mods fit the weapon is the game side's.)
    pub fn in_bounds(&self) -> bool {
        self.condition.is_none_or(|c| (0.0..=1.0).contains(&c)) && self.mods & !Self::MODS_MASK == 0 && self.magazine.is_none_or(|m| m <= Self::MAGAZINE_MAX)
    }

    /// The nearest values that are in bounds (a condition clamped to 0 to 1, unknown mod
    /// bits dropped, a magazine cut to its most).
    pub fn clamped(self) -> ItemData {
        ItemData {
            condition: self.condition.filter(|c| c.is_finite()).map(|c| c.clamp(0.0, 1.0)),
            mods: self.mods & Self::MODS_MASK,
            magazine: self.magazine.map(|m| m.min(Self::MAGAZINE_MAX)),
            owner: self.owner,
        }
    }

    pub fn write(&self, b: &mut Vec<u8>) {
        let flags = u8::from(self.condition.is_some()) | u8::from(self.mods != 0) << 1 | u8::from(self.magazine.is_some()) << 2 | u8::from(self.owner.is_some()) << 3;
        b.push(flags);
        if let Some(c) = self.condition {
            b.extend_from_slice(&c.to_le_bytes());
        }
        if self.mods != 0 {
            b.push(self.mods);
        }
        if let Some(m) = self.magazine {
            b.extend_from_slice(&m.to_le_bytes());
        }
        if let Some(o) = self.owner {
            b.extend_from_slice(&o.to_le_bytes());
        }
    }

    /// Read one (None: it does not parse, a flag is unknown or the condition is not
    /// finite). Values out of bounds parse: the check is [`ItemData::in_bounds`].
    pub fn read(r: &mut Reader) -> Option<ItemData> {
        let flags = r.u8()?;
        if flags & !(Self::HAS_CONDITION | Self::HAS_MODS | Self::HAS_MAGAZINE | Self::HAS_OWNER) != 0 {
            return None;
        }
        Some(ItemData {
            condition: if flags & Self::HAS_CONDITION != 0 { Some(r.finite()?) } else { None },
            mods: if flags & Self::HAS_MODS != 0 { r.u8()? } else { 0 },
            magazine: if flags & Self::HAS_MAGAZINE != 0 { Some(r.u16()?) } else { None },
            owner: if flags & Self::HAS_OWNER != 0 { Some(r.u32()?) } else { None },
        })
    }
}

/// The components of a reference.
pub mod comp {
    pub const ENABLED: u8 = 0;
    pub const PLACE: u8 = 1;
    pub const OPEN: u8 = 2;
    pub const LOCK: u8 = 3;
    pub const LIFE: u8 = 4;
    pub const LOOK: u8 = 5;
    pub const EXISTS: u8 = 6;
    pub const ANIM: u8 = 7;
    pub const ITEM: u8 = 8;
    pub const POSE: u8 = 9;
    /// Destroyed (`SetDestroyed`: a door or activator that can no longer be activated).
    pub const DESTROYED: u8 = 10;
    pub const HEALTH: u8 = 11;
    pub const COUNT: usize = 12;
}

/// A component's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Enabled, and taken away (deleted).
    Enabled { enabled: bool, deleted: bool },
    /// Where it is: its cell (0: a worldspace's persistent reference with none), position,
    /// rotation (radians) and the scale a script set (0: none).
    Place { cell: u32, pos: [f32; 3], rot: [f32; 3], scale: f32 },
    Open(bool),
    /// Locked and the lock's level; `has` false: no lock at all.
    Lock { has: bool, locked: bool, level: u8 },
    /// Dead.
    Life { dead: bool },
    /// What decides how an actor is drawn: its base, the level and rolls its leveled
    /// picks are read with, and what it wears and holds (the host's equipped items).
    Look { base: u32, level: u16, all_levels: bool, rolls: u8, worn: Vec<u32> },
    /// A reference the host's game created (a dynamic FormID): its base and where it
    /// was made.
    Exists { base: u32, cell: u32, pos: [f32; 3], rot: [f32; 3] },
    /// The furniture an actor uses (0: none) and the weapon it holds (0: none), and
    /// whether it is hostile to the players in the host's game (a guest's compass).
    /// `space`: its interior cell, or the worldspace it stands in, in the host's world
    /// (`crate::net::NpcState::space`; 0: not told).
    Anim { furniture: u32, weapon: u32, hostile: bool, space: u32 },
    /// An item a player dropped, lying in the host's world: its base, how many, and
    /// where it was made, and what it carries (`data`: condition, mods), so a pickup gets
    /// the item as it was dropped. Every player sees it and any one can take it.
    Item { base: u32, count: i32, cell: u32, pos: [f32; 3], rot: [f32; 3], data: ItemData },
    /// A dead actor's body as it lies at rest in the host's world: per ragdoll body (in
    /// the ragdoll's body order), its bone's place and turn (None: a body without a
    /// pose). A guest lays its copy down in it, at rest, instead of dropping it from a
    /// death pose of its own [observed: buckallobill, in game, FNV 1.4.0.525: without it,
    /// bodies knelt upright, or fell from the sky one by one, on a guest that came by
    /// after the deaths].
    Pose { bones: Vec<Option<PoseBone>> },
    /// Destroyed in the host's world: a door or activator the host's scripts (or a
    /// destruction stage) destroyed can no longer be activated, here either. Only the
    /// host's world decides it (`Game::set_destroyed`'s co-op rule: a guest's quest scripts
    /// do not destroy references).
    Destroyed(bool),
    /// An actor's health in the host's world, for the enemy health bar and the rest that
    /// reads it on a guest (the host owns it): its current and full Health, the DT and DR
    /// of the armour it wears (Living Anatomy's line), and whether it fights this guest's
    /// player (its combat target is the guest's stand-in). Sent for an actor that is hurt,
    /// and once more, with `full` 0, when it no longer is (the guest forgets it).
    Health { cur: f32, full: f32, dt: f32, dr: f32, fighting: bool },
}

/// One ragdoll body of a [`Value::Pose`]: its bone's place (game units, game space) and
/// turn (a unit quaternion x, y, z, w, each times [`PoseBone::Q`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseBone {
    pub at: [f32; 3],
    pub turn: [i16; 4],
}

impl PoseBone {
    pub const Q: f32 = 32767.0;

    /// From a unit quaternion (x, y, z, w).
    pub fn new(at: [f32; 3], q: [f32; 4]) -> PoseBone {
        PoseBone { at, turn: q.map(|v| (v.clamp(-1.0, 1.0) * Self::Q).round() as i16) }
    }

    /// The turn as a unit quaternion (x, y, z, w).
    pub fn quat(&self) -> [f32; 4] {
        let q = self.turn.map(|v| f32::from(v) / Self::Q);
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        if n > 1e-6 {
            q.map(|v| v / n)
        } else {
            [0.0, 0.0, 0.0, 1.0]
        }
    }
}

/// The most ragdoll bodies a [`Value::Pose`] carries.
pub const MAX_POSE_BONES: usize = 64;

impl Value {
    pub fn comp(&self) -> u8 {
        match self {
            Value::Enabled { .. } => comp::ENABLED,
            Value::Place { .. } => comp::PLACE,
            Value::Open(_) => comp::OPEN,
            Value::Lock { .. } => comp::LOCK,
            Value::Life { .. } => comp::LIFE,
            Value::Look { .. } => comp::LOOK,
            Value::Exists { .. } => comp::EXISTS,
            Value::Anim { .. } => comp::ANIM,
            Value::Item { .. } => comp::ITEM,
            Value::Pose { .. } => comp::POSE,
            Value::Destroyed(_) => comp::DESTROYED,
            Value::Health { .. } => comp::HEALTH,
        }
    }

    fn write(&self, b: &mut Vec<u8>) {
        match self {
            Value::Enabled { enabled, deleted } => b.push(u8::from(*enabled) | u8::from(*deleted) << 1),
            Value::Place { cell, pos, rot, scale } => {
                b.extend_from_slice(&cell.to_le_bytes());
                for v in pos.iter().chain(rot.iter()).chain(std::iter::once(scale)) {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
            Value::Open(o) => b.push(u8::from(*o)),
            Value::Lock { has, locked, level } => {
                b.push(u8::from(*has) | u8::from(*locked) << 1);
                b.push(*level);
            }
            Value::Life { dead } => b.push(u8::from(*dead)),
            Value::Destroyed(d) => b.push(u8::from(*d)),
            Value::Look { base, level, all_levels, rolls, worn } => {
                b.extend_from_slice(&base.to_le_bytes());
                b.extend_from_slice(&level.to_le_bytes());
                b.push(u8::from(*all_levels));
                b.push(*rolls);
                let n = worn.len().min(MAX_WORN);
                b.push(n as u8);
                for w in &worn[..n] {
                    b.extend_from_slice(&w.to_le_bytes());
                }
            }
            Value::Exists { base, cell, pos, rot } => {
                b.extend_from_slice(&base.to_le_bytes());
                b.extend_from_slice(&cell.to_le_bytes());
                for v in pos.iter().chain(rot.iter()) {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
            Value::Anim { furniture, weapon, hostile, space } => {
                b.extend_from_slice(&furniture.to_le_bytes());
                b.extend_from_slice(&weapon.to_le_bytes());
                b.push(u8::from(*hostile));
                b.extend_from_slice(&space.to_le_bytes());
            }
            Value::Item { base, count, cell, pos, rot, data } => {
                b.extend_from_slice(&base.to_le_bytes());
                b.extend_from_slice(&count.to_le_bytes());
                b.extend_from_slice(&cell.to_le_bytes());
                for v in pos.iter().chain(rot.iter()) {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                data.write(b);
            }
            Value::Health { cur, full, dt, dr, fighting } => {
                for v in [cur, full, dt, dr] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                b.push(u8::from(*fighting));
            }
            Value::Pose { bones } => {
                let n = bones.len().min(MAX_POSE_BONES);
                b.push(n as u8);
                for bone in &bones[..n] {
                    match bone {
                        None => b.push(0),
                        Some(p) => {
                            b.push(1);
                            for v in p.at {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            for v in p.turn {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                        }
                    }
                }
            }
        }
    }

    fn read(comp: u8, r: &mut Reader) -> Option<Value> {
        Some(match comp {
            comp::ENABLED => {
                let f = r.u8()?;
                Value::Enabled { enabled: f & 1 != 0, deleted: f & 2 != 0 }
            }
            comp::PLACE => {
                let cell = r.u32()?;
                // Every float finite, as everywhere else a peer's numbers are read: a NaN
                // scale or position would reach the object's transform (#4948).
                let (pos, rot) = (r.finite3()?, r.finite3()?);
                Value::Place { cell, pos, rot, scale: r.finite()? }
            }
            comp::OPEN => Value::Open(r.u8()? != 0),
            comp::LOCK => {
                let f = r.u8()?;
                Value::Lock { has: f & 1 != 0, locked: f & 2 != 0, level: r.u8()? }
            }
            comp::LIFE => Value::Life { dead: r.u8()? != 0 },
            comp::DESTROYED => Value::Destroyed(r.u8()? != 0),
            comp::LOOK => {
                let base = r.u32()?;
                let level = r.u16()?;
                let all_levels = r.u8()? != 0;
                let rolls = r.u8()?;
                let n = r.u8()? as usize;
                if n > MAX_WORN {
                    return None;
                }
                let worn = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
                Value::Look { base, level, all_levels, rolls, worn }
            }
            comp::EXISTS => {
                let base = r.u32()?;
                let cell = r.u32()?;
                let pos = r.finite3()?;
                Value::Exists { base, cell, pos, rot: r.finite3()? }
            }
            comp::ANIM => Value::Anim { furniture: r.u32()?, weapon: r.u32()?, hostile: r.u8()? != 0, space: r.u32()? },
            comp::ITEM => {
                let base = r.u32()?;
                let count = r.i32()?;
                let cell = r.u32()?;
                let pos = r.finite3()?;
                let rot = r.finite3()?;
                Value::Item { base, count, cell, pos, rot, data: ItemData::read(r)? }
            }
            comp::POSE => {
                let n = r.u8()? as usize;
                if n > MAX_POSE_BONES {
                    return None;
                }
                let mut bones = Vec::with_capacity(n);
                for _ in 0..n {
                    bones.push(match r.u8()? {
                        0 => None,
                        1 => {
                            let at = r.finite3()?;
                            let turn = [r.u16()? as i16, r.u16()? as i16, r.u16()? as i16, r.u16()? as i16];
                            Some(PoseBone { at, turn })
                        }
                        _ => return None,
                    });
                }
                Value::Pose { bones }
            }
            comp::HEALTH => Value::Health { cur: r.finite()?, full: r.finite()?, dt: r.finite()?, dr: r.finite()?, fighting: r.u8()? != 0 },
            _ => return None,
        })
    }

    /// A short hash of the value, for digests.
    pub fn hash(&self) -> u32 {
        let mut b = Vec::with_capacity(48);
        b.push(self.comp());
        self.write(&mut b);
        fnv1a(&b)
    }
}

/// The most worn items a look carries.
pub const MAX_WORN: usize = 16;

/// One change: reference `reference`'s component now has `value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub reference: u32,
    pub value: Value,
}

/// Pack changes into reliable items of at most `max` bytes each.
pub fn pack_changes(changes: &[Change], max: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur = vec![kind::CHANGES];
    let mut rec = Vec::with_capacity(64);
    for c in changes {
        rec.clear();
        rec.extend_from_slice(&c.reference.to_le_bytes());
        rec.push(c.value.comp());
        c.value.write(&mut rec);
        if cur.len() + rec.len() > max && cur.len() > 1 {
            out.push(std::mem::replace(&mut cur, vec![kind::CHANGES]));
        }
        cur.extend_from_slice(&rec);
    }
    if cur.len() > 1 {
        out.push(cur);
    }
    out
}

/// The changes of a [`kind::CHANGES`] item (None: it does not parse).
pub fn unpack_changes(item: &[u8]) -> Option<Vec<Change>> {
    let (&k, rest) = item.split_first()?;
    if k != kind::CHANGES {
        return None;
    }
    let mut r = Reader(rest);
    let mut out = Vec::new();
    while !r.0.is_empty() {
        let reference = r.u32()?;
        let comp = r.u8()?;
        out.push(Change { reference, value: Value::read(comp, &mut r)? });
    }
    Some(out)
}

/// A guest's digest: for each reference, a hash of the components it holds
/// ([`digest_of`]). The host compares with its own and sends again what differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    pub refs: Vec<(u32, u32)>,
}

/// One reference's digest from its components' values (in any order).
pub fn digest_of<'a>(values: impl IntoIterator<Item = &'a Value>) -> u32 {
    let mut hs: Vec<u32> = values.into_iter().map(Value::hash).collect();
    hs.sort_unstable();
    let mut b = Vec::with_capacity(hs.len() * 4);
    for h in hs {
        b.extend_from_slice(&h.to_le_bytes());
    }
    fnv1a(&b)
}

pub fn pack_digest(d: &Digest, max: usize) -> Vec<Vec<u8>> {
    let per = (max - 1) / 8;
    d.refs
        .chunks(per.max(1))
        .map(|c| {
            let mut b = vec![kind::DIGEST];
            for (r, h) in c {
                b.extend_from_slice(&r.to_le_bytes());
                b.extend_from_slice(&h.to_le_bytes());
            }
            b
        })
        .collect()
}

pub fn unpack_digest(item: &[u8]) -> Option<Digest> {
    let (&k, rest) = item.split_first()?;
    if k != kind::DIGEST || rest.len() % 8 != 0 {
        return None;
    }
    let mut r = Reader(rest);
    let mut refs = Vec::new();
    while !r.0.is_empty() {
        refs.push((r.u32()?, r.u32()?));
    }
    Some(Digest { refs })
}

/// An object a guest's physics moves (held with the grab key, or falling after it let
/// go): where its reference is now. The host puts its own copy there, so the host's game
/// and the other guests see the guest carry it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Carry {
    pub reference: u32,
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    /// Let go and at rest: the last of this object's poses.
    pub done: bool,
}

pub fn pack_carry(c: &Carry) -> Vec<u8> {
    let mut b = vec![kind::CARRY];
    b.extend_from_slice(&c.reference.to_le_bytes());
    for v in c.pos.iter().chain(c.rot.iter()) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.push(u8::from(c.done));
    b
}

/// A [`kind::CARRY`] item (None: it does not parse, or a float is not finite).
pub fn unpack_carry(item: &[u8]) -> Option<Carry> {
    let (&k, rest) = item.split_first()?;
    if k != kind::CARRY {
        return None;
    }
    let mut r = Reader(rest);
    let reference = r.u32()?;
    let (pos, rot) = (r.finite3()?, r.finite3()?);
    let done = r.u8()? != 0;
    r.0.is_empty().then_some(Carry { reference, pos, rot, done })
}

/// A player's dropped items: the host's world holds the one copy, so a drop shows for
/// everyone and a pickup takes it away for everyone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loose {
    /// Guest to host: the guest dropped `count` of `base` with `data` (the units of one
    /// entry of its inventory: one condition, one set of mods); its own reference `local`
    /// has come to rest there. The host makes it in its world.
    Dropped { local: u32, base: u32, count: i32, cell: u32, pos: [f32; 3], rot: [f32; 3], data: ItemData },
    /// Host to the dropping guest: its `local` reference is `host` in the host's world.
    Made { local: u32, host: u32 },
    /// Guest to host: the guest took the host's `reference`.
    Took { reference: u32 },
    /// Host to guest: someone took `reference` first: the guest gives back the `count` of
    /// `base` (the units with `data`) its own game put in its inventory.
    Refused { reference: u32, base: u32, count: i32, data: ItemData },
    /// Host to guest: the guest's `Took` of `reference` was first and in reach: the pickup
    /// is the guest's, and only now does the item go into its inventory (the guest holds
    /// the units its game picked up until this or a [`Loose::Refused`] comes).
    Granted { reference: u32 },
}

pub fn pack_loose(l: &Loose) -> Vec<u8> {
    let mut b = vec![kind::LOOSE];
    // A tag, then whole words.
    let mut u = |v: u32| b.extend_from_slice(&v.to_le_bytes());
    match *l {
        Loose::Dropped { local, base, count, cell, pos, rot, data } => {
            u(0);
            u(local);
            u(base);
            u(count as u32);
            u(cell);
            for v in pos.iter().chain(rot.iter()) {
                u(v.to_bits());
            }
            data.write(&mut b);
        }
        Loose::Made { local, host } => {
            u(1);
            u(local);
            u(host);
        }
        Loose::Took { reference } => {
            u(2);
            u(reference);
        }
        Loose::Refused { reference, base, count, data } => {
            u(3);
            u(reference);
            u(base);
            u(count as u32);
            data.write(&mut b);
        }
        Loose::Granted { reference } => {
            u(4);
            u(reference);
        }
    }
    b
}

/// A [`kind::LOOSE`] item (None: it does not parse, or a float is not finite).
pub fn unpack_loose(item: &[u8]) -> Option<Loose> {
    let (&k, rest) = item.split_first()?;
    if k != kind::LOOSE {
        return None;
    }
    let mut r = Reader(rest);
    let l = match r.u32()? {
        0 => {
            let (local, base, count, cell) = (r.u32()?, r.u32()?, r.i32()?, r.u32()?);
            let pos = r.finite3()?;
            let rot = r.finite3()?;
            Loose::Dropped { local, base, count, cell, pos, rot, data: ItemData::read(&mut r)? }
        }
        1 => Loose::Made { local: r.u32()?, host: r.u32()? },
        2 => Loose::Took { reference: r.u32()? },
        3 => Loose::Refused { reference: r.u32()?, base: r.u32()?, count: r.i32()?, data: ItemData::read(&mut r)? },
        4 => Loose::Granted { reference: r.u32()? },
        _ => return None,
    };
    r.0.is_empty().then_some(l)
}

/// An explosion that went off in the sender's game: the other players see and hear it
/// where it went off. Each game runs its own blasts (a guest's grenade and rocket as much
/// as the host's), and their damage already reaches the host's world as hits
/// ([`Msg::Hit`](crate::net::Msg)), so this carries the look and the sound only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blast {
    /// The EXPL's form id.
    pub explosion: u32,
    pub pos: [f32; 3],
    /// How it is drawn: [`Blast::OWN`], [`Blast::HIDDEN`] or [`Blast::SURFACE`].
    pub look: u8,
}

impl Blast {
    /// The EXPL's own model and light.
    pub const OWN: u8 = 0;
    /// Nothing of its own: it went off in or by water (its sound and screen effect still
    /// play).
    pub const HIDDEN: u8 = 1;
    /// The water's surface thrown up.
    pub const SURFACE: u8 = 2;
}

pub fn pack_blast(b: &Blast) -> Vec<u8> {
    let mut out = vec![kind::BLAST];
    out.extend_from_slice(&b.explosion.to_le_bytes());
    for v in b.pos {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.push(b.look);
    out
}

/// A [`kind::BLAST`] item (None: it does not parse, or a float is not finite).
pub fn unpack_blast(item: &[u8]) -> Option<Blast> {
    let (&k, rest) = item.split_first()?;
    if k != kind::BLAST {
        return None;
    }
    let mut r = Reader(rest);
    let b = Blast { explosion: r.u32()?, pos: r.finite3()?, look: r.u8().filter(|l| *l <= Blast::SURFACE)? };
    r.0.is_empty().then_some(b)
}

/// An impact that took place in the sender's game: a shot's spark or dust, its decal, its
/// blood and its sound, where the shot met a surface or an actor. The other players see
/// and hear it there. As with [`Blast`], each game decides its own shots (a hit's damage
/// reaches the host's world as hits), so this carries the look and the sound only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Impact {
    /// The IPCT's form id.
    pub ipct: u32,
    pub pos: [f32; 3],
    /// The surface's normal (a unit vector, within a tenth).
    pub normal: [f32; 3],
    /// The reference of the actor it struck (0: a surface), for the decal on its body.
    pub actor: u32,
    /// [`Impact::NO_SPRAY`], [`Impact::NO_DECAL`].
    pub flags: u8,
}

impl Impact {
    /// The impact shows no model (an actor flagged No Blood Spray).
    pub const NO_SPRAY: u8 = 1;
    /// The impact leaves no decal.
    pub const NO_DECAL: u8 = 2;
    /// Every bit a game may set.
    pub const KNOWN: u8 = 3;
}

pub fn pack_impact(i: &Impact) -> Vec<u8> {
    let mut out = vec![kind::IMPACT];
    out.extend_from_slice(&i.ipct.to_le_bytes());
    for v in i.pos.into_iter().chain(i.normal) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&i.actor.to_le_bytes());
    out.push(i.flags);
    out
}

/// A [`kind::IMPACT`] item (None: it does not parse, a float is not finite, the normal is
/// not a unit vector or a flag is unknown).
pub fn unpack_impact(item: &[u8]) -> Option<Impact> {
    let (&k, rest) = item.split_first()?;
    if k != kind::IMPACT {
        return None;
    }
    let mut r = Reader(rest);
    let i = Impact { ipct: r.u32()?, pos: r.finite3()?, normal: r.finite3()?, actor: r.u32()?, flags: r.u8().filter(|f| f & !Impact::KNOWN == 0)? };
    let len = i.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
    ((0.9..=1.1).contains(&len) && r.0.is_empty()).then_some(i)
}

/// The most perks and traits a [`pack_perks`] item carries [design: a character holds a
/// few dozen at most; far above that is a broken or hostile sender].
pub const MAX_PERKS: usize = 256;

/// The perks and traits (PERK FormIDs) a guest's character holds, for the host to answer
/// `player.HasPerk` of the scripts it runs on that guest's behalf ([`kind::PERKS`]). Sent
/// when they change and when the stream starts; the newest list replaces the last.
pub fn pack_perks(perks: &[u32]) -> Vec<u8> {
    let n = perks.len().min(MAX_PERKS);
    let mut out = vec![kind::PERKS];
    out.extend_from_slice(&(n as u16).to_le_bytes());
    for p in &perks[..n] {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

/// A [`kind::PERKS`] item (None: it does not parse, names more than [`MAX_PERKS`], names
/// the form 0, or has bytes left over).
pub fn unpack_perks(item: &[u8]) -> Option<Vec<u32>> {
    let (&k, rest) = item.split_first()?;
    if k != kind::PERKS {
        return None;
    }
    let mut r = Reader(rest);
    let n = usize::from(r.u16()?);
    if n > MAX_PERKS {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(r.u32().filter(|p| *p != 0)?);
    }
    r.0.is_empty().then_some(out)
}

/// Mines and traps. The host's world holds the one set of them and runs them (who sets
/// one off, its fuse, its blast). The host alone creates disarm rewards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trap {
    /// Guest to host: what the guest's own character brings to a mine: its Explosives, and
    /// whether its perks keep mines from going off for it (Light Step). The host's stand-in
    /// for the guest has neither, so the host keeps the guest's word (clamped) for the fuse
    /// a mine burns at and whether the stand-in sets one off. Sent again whenever one changes.
    Skills { explosives: u8, light_step: bool },
    /// Guest to host: a mine the guest threw has come to rest at `pos` in cell `cell`
    /// (0: none), turned `heading` (radians). The host makes it, owned by the guest's
    /// stand-in, and it reaches every player as any made reference does.
    Lay { proj: u32, cell: u32, pos: [f32; 3], heading: f32 },
    /// Host to guest: a thrown mine ([`Trap::Lay`]) was refused or could not be made: `item`
    /// is the mine's own item, the guest's again.
    Returned { item: u32 },
    /// Host to guest: the mine `reference` was set off and burns for `millis` ms, so the
    /// guest's copy blinks and ticks as the host's does.
    Fuse { reference: u32, millis: u16 },
    /// Guest to host. No local reward until confirmed.
    Disarm { reference: u32, pick_up: bool },
    /// Host to disarmer only. Zero item means the reward is in the world.
    /// Otherwise grant this item directly, retaining its owner (zero for none).
    Disarmed { reference: u32, item: u32, owner: u32 },
}

pub fn pack_trap(t: &Trap) -> Vec<u8> {
    let mut b = vec![kind::TRAP];
    let mut u = |v: u32| b.extend_from_slice(&v.to_le_bytes());
    match *t {
        Trap::Skills { explosives, light_step } => {
            u(0);
            u(u32::from(explosives) | u32::from(light_step) << 8);
        }
        Trap::Lay { proj, cell, pos, heading } => {
            u(1);
            u(proj);
            u(cell);
            for v in pos.iter().chain(std::iter::once(&heading)) {
                u(v.to_bits());
            }
        }
        Trap::Returned { item } => {
            u(2);
            u(item);
        }
        Trap::Disarm { reference, pick_up } => {
            u(4);
            u(reference);
            u(u32::from(pick_up));
        }
        Trap::Disarmed { reference, item, owner } => {
            u(5);
            u(reference);
            u(item);
            u(owner);
        }
        Trap::Fuse { reference, millis } => {
            u(3);
            u(reference);
            u(u32::from(millis));
        }
    }
    b
}

/// A [`kind::TRAP`] item (None: it does not parse, a float is not finite, or a value is
/// out of its range).
pub fn unpack_trap(item: &[u8]) -> Option<Trap> {
    let (&k, rest) = item.split_first()?;
    if k != kind::TRAP {
        return None;
    }
    let mut r = Reader(rest);
    let t = match r.u32()? {
        0 => {
            let w = r.u32()?;
            if w >> 8 > 1 {
                return None;
            }
            Trap::Skills { explosives: w as u8, light_step: w >> 8 == 1 }
        }
        1 => {
            let (proj, cell) = (r.u32()?, r.u32()?);
            let pos = r.finite3()?;
            Trap::Lay { proj, cell, pos, heading: r.finite()? }
        }
        2 => Trap::Returned { item: r.u32()? },
        3 => {
            let (reference, millis) = (r.u32()?, r.u32()?);
            Trap::Fuse { reference, millis: u16::try_from(millis).ok()? }
        }
        4 => {
            let (reference, flag) = (r.u32()?, r.u32()?);
            if reference == 0 || flag > 1 { return None; }
            Trap::Disarm { reference, pick_up: flag != 0 }
        }
        5 => {
            let (reference, item, owner) = (r.u32()?, r.u32()?, r.u32()?);
            if reference == 0 || (item == 0 && owner != 0) { return None; }
            Trap::Disarmed { reference, item, owner }
        }
        _ => return None,
    };
    r.0.is_empty().then_some(t)
}

/// A shot that left in the host's game, for the guests to draw: its flame, spray, beam or
/// flying round. A projectile exists only in the game that simulates it, so a guest saw
/// the muzzle flash alone; this carries what its own copy of the flight needs, which it
/// draws and lets land (the impact and its sound) without a hit or any damage: those are
/// the host's world's and reach the guest as its changes, hits and blasts ([`Blast`]).
/// Host to guest only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// The PROJ's form id.
    pub projectile: u32,
    /// The weapon that fired it (its impact data set names the impact it leaves).
    pub weapon: u32,
    /// The actor that fired it (its reference; the player's is the player's reference).
    pub shooter: u32,
    /// Where it left (game space) and the way it flew (unit).
    pub origin: [f32; 3],
    pub dir: [f32; 3],
    /// How long ago it left, milliseconds: the guest advances its copy by this much.
    pub age_ms: u16,
}

impl Shot {
    /// The longest `age_ms` a guest honours, milliseconds [design].
    pub const AGE_MAX_MS: u16 = 250;
}

pub fn pack_shot(s: &Shot) -> Vec<u8> {
    let mut out = vec![kind::SHOT];
    for v in [s.projectile, s.weapon, s.shooter] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in s.origin.into_iter().chain(s.dir) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&s.age_ms.to_le_bytes());
    out
}

/// A [`kind::SHOT`] item (None: it does not parse, a float is not finite, the projectile
/// is 0 or the direction is not a unit vector within a tenth).
pub fn unpack_shot(item: &[u8]) -> Option<Shot> {
    let (&k, rest) = item.split_first()?;
    if k != kind::SHOT {
        return None;
    }
    let mut r = Reader(rest);
    let s = Shot { projectile: r.u32()?, weapon: r.u32()?, shooter: r.u32()?, origin: r.finite3()?, dir: r.finite3()?, age_ms: r.u16()? };
    let len = (s.dir[0] * s.dir[0] + s.dir[1] * s.dir[1] + s.dir[2] * s.dir[2]).sqrt();
    (r.0.is_empty() && s.projectile != 0 && (0.9..=1.1).contains(&len)).then_some(s)
}

/// The least time between two shots of one shooter and projectile that go to the guests,
/// seconds: a flamer or a continuous beam fires many projectiles a second, each of which
/// draws a stretch of flame or beam that lasts longer than this, so ten a second look
/// like the whole stream [design: bandwidth; the original game's rates are not known here].
pub const SHOT_GAP: f32 = 0.1;

/// Lets a shooter's shots through no faster than [`SHOT_GAP`] a projectile ([`Shot`]).
#[derive(Default, Debug)]
pub struct ShotGate {
    last: HashMap<(u32, u32), f32>,
}

impl ShotGate {
    /// Entries kept at most; the stale ones go first [design].
    const KEPT: usize = 256;

    /// Whether `shooter`'s shot of `projectile` at `now` (seconds, any steady clock) goes
    /// on; if it does, it is the one the next is measured from.
    pub fn allow(&mut self, shooter: u32, projectile: u32, now: f32) -> bool {
        if let Some(&at) = self.last.get(&(shooter, projectile)) {
            if now >= at && now - at < SHOT_GAP {
                return false;
            }
        }
        if self.last.len() >= Self::KEPT {
            self.last.retain(|_, at| now >= *at && now - *at < 2.0);
        }
        if self.last.len() >= Self::KEPT {
            self.last.clear();
        }
        self.last.insert((shooter, projectile), now);
        true
    }
}

/// A visible side effect of a host script, played by each guest; and, the other way,
/// the syncing screen's ask ([`Effect::Sync`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// A sound form, at a reference (0: none) or a place, as the host played it.
    Sound { sound: u32, at_ref: u32, pos: [f32; 3] },
    /// A music type asked for (MUSC FormID), 0: back to the location's.
    Music { music: u32 },
    /// A script moved the host's player (MoveTo, a DLC's start): every guest goes with
    /// it, to this cell (an interior's, or 0 with `world` for an exterior) and place.
    /// Doors and fast travel move only the one who used them.
    Summon { interior: u32, world: u32, pos: [f32; 3], yaw: f32 },
    /// The session's rules the host set in the lobby: whether players can hurt each
    /// other. Sent when they change and when a guest's stream starts.
    Rules { friendly_fire: bool },
    /// A script played animation group `group` (the bytecode's code) on reference `on`
    /// with start flag `flag`. `settled`: what the host's scripts last asked of it before
    /// this guest's stream started, shown as a draw shows it, not played anew.
    Anim { on: u32, group: u16, flag: u8, settled: bool },
    /// A script reset reference `on`'s animation state (`Reset3DState`).
    AnimReset { on: u32 },
    /// A checkpoint took the host's player's items of form type `code` (40: weapons) into
    /// `container`, all but those in form list `except` (0: none) (a Strip casino's
    /// weapon check): each guest hands over its own the same; `back`: the container gave
    /// them back to the host's player, and each guest gets its own back.
    Checkpoint { container: u32, code: i32, except: u32, back: bool },
    /// A body part of `actor` went on the host (severed, or `exploded`): part `part` of
    /// body part data `data`, GetHitLocation's `location`, hit at `point` going `dir`;
    /// each guest takes it off and throws the same gore.
    Dismember { actor: u32, data: u32, part: u16, location: i32, exploded: bool, point: [f32; 3], dir: [f32; 3] },
    /// The syncing screen's hand-shake: a guest that has just joined or come back after
    /// going down asks (`done` false) once it stands in its place; the host sends that
    /// guest its whole area again and then answers (`done` true) with the same
    /// `serial`, after those changes on the same ordered stream.
    Sync { serial: u32, done: bool },
    /// The host's "Extra co-op games" choice for the whole party (the Lobby page): whether
    /// the games NVForever adds (player against player Caravan, arm wrestling, drinking)
    /// are on. Sent when it changes and when a guest's stream starts.
    Games { extra: bool },
    /// The host's lobby settings (`nvf_play::lobby_settings`), every row by key with its
    /// kept text (a switch's 1 or 0, a choice's name): sent when one changes and when a
    /// guest's stream starts, shown to a guest read-only. A new row needs no new message.
    Lobby { rows: Vec<(String, String)> },
    /// One entry of the host's protected companion roster. Zero starts a new roster.
    HitCompanion { actor: u32, last: bool },
    /// Shared faction standing (the host's `shared-faction-standing` lobby row,
    /// `fnv_game::coop_standing`): `shared` on, the host's real reputations (REPU FormID,
    /// infamy, fame), at most [`STANDING_MAX`], for a guest's Pip-Boy to show; `shared`
    /// off, the guest shows its own again. Sent when the row or a value changes and when a
    /// guest's stream starts.
    Standing { shared: bool, reps: Vec<(u32, [f32; 2])> },
    /// A message (MESG) a host script showed for one player alone (`ShowMessage` run on
    /// that player's behalf, a trigger it walked into): sent to that guest only, shown as
    /// the script's own message is, in the corner.
    Shown { message: u32 },
    /// A sound (SOUN) a host script played for one player alone (`PlaySound`, not placed,
    /// run on that player's behalf): sent to that guest only; `system`: PlaySound's flag.
    Heard { sound: u32, system: bool },
}

/// Reputations an [`Effect::Standing`] carries at most (FalloutNV.esm has 13 REPU records; the add-ons and mods add more).
pub const STANDING_MAX: usize = 32;

pub fn pack_effects(effects: &[Effect], max: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur = vec![kind::EFFECTS];
    for e in effects {
        let mut rec = Vec::with_capacity(24);
        match e {
            Effect::Sound { sound, at_ref, pos } => {
                rec.push(0);
                rec.extend_from_slice(&sound.to_le_bytes());
                rec.extend_from_slice(&at_ref.to_le_bytes());
                for v in pos {
                    rec.extend_from_slice(&v.to_le_bytes());
                }
            }
            Effect::Music { music } => {
                rec.push(1);
                rec.extend_from_slice(&music.to_le_bytes());
            }
            Effect::Summon { interior, world, pos, yaw } => {
                rec.push(2);
                rec.extend_from_slice(&interior.to_le_bytes());
                rec.extend_from_slice(&world.to_le_bytes());
                for v in pos.iter().chain([yaw]) {
                    rec.extend_from_slice(&v.to_le_bytes());
                }
            }
            Effect::Rules { friendly_fire } => {
                rec.push(3);
                rec.push(u8::from(*friendly_fire));
            }
            Effect::Anim { on, group, flag, settled } => {
                rec.push(4);
                rec.extend_from_slice(&on.to_le_bytes());
                rec.extend_from_slice(&group.to_le_bytes());
                rec.push(*flag);
                rec.push(u8::from(*settled));
            }
            Effect::AnimReset { on } => {
                rec.push(5);
                rec.extend_from_slice(&on.to_le_bytes());
            }
            Effect::Checkpoint { container, code, except, back } => {
                rec.push(6);
                rec.extend_from_slice(&container.to_le_bytes());
                rec.extend_from_slice(&code.to_le_bytes());
                rec.extend_from_slice(&except.to_le_bytes());
                rec.push(u8::from(*back));
            }
            Effect::Shown { message } => {
                rec.push(16);
                rec.extend_from_slice(&message.to_le_bytes());
            }
            Effect::Heard { sound, system } => {
                rec.push(17);
                rec.extend_from_slice(&sound.to_le_bytes());
                rec.push(u8::from(*system));
            }
            Effect::Dismember { actor, data, part, location, exploded, point, dir } => {
                rec.push(7);
                rec.extend_from_slice(&actor.to_le_bytes());
                rec.extend_from_slice(&data.to_le_bytes());
                rec.extend_from_slice(&part.to_le_bytes());
                rec.extend_from_slice(&location.to_le_bytes());
                rec.push(u8::from(*exploded));
                for v in point.iter().chain(dir) {
                    rec.extend_from_slice(&v.to_le_bytes());
                }
            }
            Effect::Sync { serial, done } => {
                rec.push(8);
                rec.extend_from_slice(&serial.to_le_bytes());
                rec.push(u8::from(*done));
            }
            Effect::Games { extra } => {
                rec.push(12);
                rec.push(u8::from(*extra));
            }
            Effect::Standing { shared, reps } => {
                rec.push(18);
                rec.push(u8::from(*shared));
                let reps: Vec<&(u32, [f32; 2])> = reps.iter().filter(|(_, v)| v.iter().all(|x| x.is_finite())).take(STANDING_MAX).collect();
                rec.push(reps.len() as u8);
                for (rep, [infamy, fame]) in reps {
                    rec.extend_from_slice(&rep.to_le_bytes());
                    rec.extend_from_slice(&infamy.to_le_bytes());
                    rec.extend_from_slice(&fame.to_le_bytes());
                }
            }
            Effect::Lobby { rows } => {
                rec.push(11);
                // At most 255 rows of at most 255 bytes a key and a value.
                let rows: Vec<&(String, String)> = rows.iter().filter(|(k, v)| k.len() <= 255 && v.len() <= 255).take(255).collect();
                rec.push(rows.len() as u8);
                for (k, v) in rows {
                    rec.push(k.len() as u8);
                    rec.extend_from_slice(k.as_bytes());
                    rec.push(v.len() as u8);
                    rec.extend_from_slice(v.as_bytes());
                }
            }
            Effect::HitCompanion { actor, last } => {
                rec.push(13);
                rec.extend_from_slice(&actor.to_le_bytes());
                rec.push(u8::from(*last));
            }
        }
        if cur.len() + rec.len() > max && cur.len() > 1 {
            out.push(std::mem::replace(&mut cur, vec![kind::EFFECTS]));
        }
        cur.extend_from_slice(&rec);
    }
    if cur.len() > 1 {
        out.push(cur);
    }
    out
}

/// The effects of a [`kind::EFFECTS`] item (None: it does not parse, or a float is not
/// finite). Codes 9 and 10 are kept for the grass fire's effects, which this build does
/// not read. Code 11 is the lobby settings, code 12 the extra-games choice, code 13 a
/// companion and code 18 the shared faction standing.
pub fn unpack_effects(item: &[u8]) -> Option<Vec<Effect>> {
    let (&k, rest) = item.split_first()?;
    if k != kind::EFFECTS {
        return None;
    }
    let mut r = Reader(rest);
    let mut out = Vec::new();
    while !r.0.is_empty() {
        out.push(match r.u8()? {
            0 => Effect::Sound { sound: r.u32()?, at_ref: r.u32()?, pos: r.finite3()? },
            1 => Effect::Music { music: r.u32()? },
            2 => Effect::Summon { interior: r.u32()?, world: r.u32()?, pos: r.finite3()?, yaw: r.finite()? },
            3 => Effect::Rules { friendly_fire: r.u8()? != 0 },
            4 => Effect::Anim { on: r.u32()?, group: r.u16()?, flag: r.u8()?, settled: r.u8()? != 0 },
            5 => Effect::AnimReset { on: r.u32()? },
            6 => Effect::Checkpoint { container: r.u32()?, code: r.i32()?, except: r.u32()?, back: r.u8()? != 0 },
            7 => Effect::Dismember { actor: r.u32()?, data: r.u32()?, part: r.u16()?, location: r.i32()?, exploded: r.u8()? != 0, point: r.finite3()?, dir: r.finite3()? },
            8 => Effect::Sync { serial: r.u32()?, done: r.u8()? != 0 },
            12 => Effect::Games { extra: r.u8()? != 0 },
            13 => Effect::HitCompanion { actor: r.u32()?, last: r.u8()? != 0 },
            18 => {
                let shared = r.u8()? != 0;
                let n = r.u8()? as usize;
                if n > STANDING_MAX {
                    return None;
                }
                let mut reps = Vec::with_capacity(n);
                for _ in 0..n {
                    reps.push((r.u32()?, [r.finite()?, r.finite()?]));
                }
                Effect::Standing { shared, reps }
            }
            11 => {
                let n = r.u8()?;
                let mut rows = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let k = r.string()?;
                    let v = r.string()?;
                    rows.push((k, v));
                }
                Effect::Lobby { rows }
            }
            16 => Effect::Shown { message: r.u32()? },
            17 => Effect::Heard { sound: r.u32()?, system: r.u8()? != 0 },
            _ => return None,
        });
    }
    Some(out)
}

/// What the host knows each guest holds, by reference and component: a change goes
/// only when the value differs from it (a reference that changed five times in a
/// tick goes once). The reliable stream delivers every change, so what was sent is what
/// the guest has; when the stream starts again ([`Shadow::clear`]) everything goes again.
#[derive(Default)]
pub struct Shadow {
    held: HashMap<(u32, u8), Value>,
}

impl Shadow {
    /// Whether `value` must go (and note it as sent).
    pub fn take(&mut self, reference: u32, value: &Value) -> bool {
        let key = (reference, value.comp());
        if self.held.get(&key) == Some(value) {
            return false;
        }
        self.held.insert(key, value.clone());
        true
    }

    /// The guest no longer has `reference` as sent (a digest said otherwise): every
    /// component goes again.
    pub fn forget(&mut self, reference: u32) {
        self.held.retain(|(r, _), _| *r != reference);
    }

    /// The references the guest holds a value of component `comp` for, as sent.
    pub fn refs_with(&self, comp: u8) -> Vec<u32> {
        self.held.keys().filter(|(_, c)| *c == comp).map(|(r, _)| *r).collect()
    }

    /// What the guest holds of `reference`, as sent.
    pub fn of(&self, reference: u32) -> impl Iterator<Item = &Value> {
        self.held.iter().filter(move |((r, _), _)| *r == reference).map(|(_, v)| v)
    }

    /// The references the guest holds a value of component `comp` for, as sent.
    pub fn holding(&self, comp: u8) -> impl Iterator<Item = (u32, &Value)> {
        self.held.iter().filter(move |((_, c), _)| *c == comp).map(|((r, _), v)| (*r, v))
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

// ---- the compact actor stream ---------------------------------------------------------

/// One moving actor's pose, [`ACTOR_BYTES`] on the wire (against 46 for
/// `crate::net::NpcState`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActorPose {
    pub reference: u32,
    /// Feet, game units (quantised to a quarter unit, ±2 million units).
    pub feet: [f32; 3],
    /// Heading, radians (quantised to 1/65536 of a turn).
    pub heading: f32,
    /// Aim up or down, radians (to about 0.7 degree).
    pub pitch: f32,
    /// `crate::net::npc_flag` bits.
    pub flags: u8,
    /// Attacks begun (wrapping).
    pub attacks: u8,
    /// `crate::net::NpcState::blocks`: blocking, and the blows its block took.
    pub blocks: u8,
}

pub const ACTOR_BYTES: usize = 19;
/// Actor poses per packet (fits the 1200-byte budget with the header).
pub const ACTORS_PER_PACKET: usize = 60;
const QUARTER: f32 = 4.0;
const I24_MAX: i32 = (1 << 23) - 1;

fn put_i24(b: &mut Vec<u8>, v: f32) {
    // A float that is not finite goes as 0 (`as` takes NaN to 0).
    let q = (v * QUARTER).round().clamp(-(I24_MAX as f32), I24_MAX as f32) as i32;
    b.extend_from_slice(&q.to_le_bytes()[..3]);
}

fn get_i24(r: &mut Reader) -> Option<f32> {
    let b = r.take(3)?;
    let v = i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 0x80 != 0 { 0xFF } else { 0 }]);
    // -2^23 is one step past what `put_i24` writes (#4948).
    Some(v.max(-I24_MAX) as f32 / QUARTER)
}

impl ActorPose {
    pub fn write(&self, b: &mut Vec<u8>) {
        b.extend_from_slice(&self.reference.to_le_bytes());
        for v in self.feet {
            put_i24(b, v);
        }
        let turn = self.heading.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        b.extend_from_slice(&((turn * 65536.0).round() as u32 as u16).to_le_bytes());
        b.push(((self.pitch / std::f32::consts::FRAC_PI_2).clamp(-1.0, 1.0) * 127.0).round() as i8 as u8);
        b.push(self.flags);
        b.push(self.attacks);
        b.push(self.blocks);
    }

    /// A pose as [`ActorPose::write`] wrote it; every value read is finite.
    pub fn read(r: &mut Reader) -> Option<ActorPose> {
        let reference = r.u32()?;
        let feet = [get_i24(r)?, get_i24(r)?, get_i24(r)?];
        let heading = f32::from(r.u16()?) / 65536.0 * std::f32::consts::TAU;
        // -128 is past straight down; `write` never sends it (#4948).
        let pitch = f32::from((r.u8()? as i8).max(-127)) / 127.0 * std::f32::consts::FRAC_PI_2;
        Some(ActorPose { reference, feet, heading, pitch, flags: r.u8()?, attacks: r.u8()?, blocks: r.u8()? })
    }

    /// The same pose as the guest will draw it (quantised), to compare with the last sent.
    pub fn quantised(&self) -> ActorPose {
        let mut b = Vec::with_capacity(ACTOR_BYTES);
        self.write(&mut b);
        ActorPose::read(&mut Reader(&b)).expect("own encoding")
    }
}

/// How often an actor's pose goes to a guest: at `distance` game units from the guest,
/// `in_view` when it is in front of the guest. Hz [design].
pub fn pose_hz(distance: f32, in_view: bool) -> f32 {
    // 20 m and 60 m, at 70 units a metre (about 1.43 cm a unit).
    const NEAR: f32 = 20.0 * 70.0;
    const FAR: f32 = 60.0 * 70.0;
    match (distance, in_view) {
        (d, true) if d <= NEAR => 20.0,
        (d, _) if d <= NEAR => 10.0,
        (d, true) if d <= FAR => 10.0,
        _ => 3.0,
    }
}

/// The top rate (Hz) an actor's pose goes at ([`pose_hz`]'s nearest, in-view tier), and
/// what an actor in a fight or close to the guest gets at any angle (#6393).
pub const FIGHT_HZ: f32 = 20.0;
/// How far out a fighting actor (aiming, or just attacked) is sent at [`FIGHT_HZ`]: 60 m
/// at 70 units a metre [design].
pub const FIGHT_REACH: f32 = 60.0 * 70.0;
/// How close an actor is sent at [`FIGHT_HZ`] whatever it does or the way the guest
/// looks: 10 m [design].
pub const CLOSE_REACH: f32 = 10.0 * 70.0;

/// [`pose_hz`] for an actor that may be in a fight (`fighting`: it aims or has just
/// attacked). Its attacks land on a guest at once, so it is drawn about as far behind as
/// they are, which needs its newest poses: [`FIGHT_HZ`] out to [`FIGHT_REACH`], and for
/// any actor within [`CLOSE_REACH`] [design].
pub fn pose_hz_for(distance: f32, in_view: bool, fighting: bool) -> f32 {
    if distance <= CLOSE_REACH || (fighting && distance <= FIGHT_REACH) {
        return FIGHT_HZ;
    }
    pose_hz(distance, in_view)
}

/// Whether `at` is in front of a player at `eye` looking along `yaw` (compass radians),
/// within a generous 120 degree cone [design].
pub fn in_view(eye: [f32; 3], yaw: f32, at: [f32; 3]) -> bool {
    let (dx, dy) = (at[0] - eye[0], at[1] - eye[1]);
    let d = dx.hypot(dy);
    if d < 1.0 {
        return true;
    }
    // Compass heading: 0 north (+Y), π/2 east (+X).
    let (fx, fy) = (yaw.sin(), yaw.cos());
    (dx * fx + dy * fy) / d >= (60f32).to_radians().cos()
}

// ---- reading ------------------------------------------------------------------------

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    /// A string of at most 255 bytes: its length, then its UTF-8 (None unless valid).
    pub fn string(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }

    pub fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }

    /// A float, None unless finite.
    pub fn finite(&mut self) -> Option<f32> {
        self.f32().filter(|v| v.is_finite())
    }

    /// Three finite floats.
    pub fn finite3(&mut self) -> Option<[f32; 3]> {
        Some([self.finite()?, self.finite()?, self.finite()?])
    }
}

pub fn fnv1a(b: &[u8]) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for &x in b {
        h ^= u32::from(x);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[cfg(test)]
mod tests {
    #[test]
    fn item_kinds_are_unique() {
        // Each reliable item kind byte names one item: two pieces of co-op sharing a byte
        // (the shot and the mines once did) would read each other's items.
        let kinds = [kind::CHANGES, kind::DIGEST, kind::EFFECTS, kind::CARRY, kind::LOOSE, kind::BLAST, kind::TRAP, kind::PERKS, kind::SHOT, kind::IMPACT];
        for (i, a) in kinds.iter().enumerate() {
            assert!(!kinds[i + 1..].contains(a), "item kind {a:#x} is used twice");
        }
        assert!(!kinds.contains(&kind::LOOT), "shared loot needs its own item kind");
    }

    use super::*;

    /// Piece 1's kinds are 0x00-0x0F and the world's 0x10-0x2F; every one is a kind the
    /// guard lets through, and none shares a number.
    #[test]
    fn the_kinds_are_ones_the_guard_lets_through() {
        let all = [kind::CHANGES, kind::DIGEST, kind::EFFECTS, kind::CARRY, kind::LOOSE, kind::BLAST, kind::TRAP, kind::PERKS, kind::SHOT, kind::IMPACT];
        for k in all {
            assert!(k <= crate::guard::ITEM_KIND_MAX);
        }
        assert!(crate::guard::item_kind_known(kind::LOOT));
        assert!((0x10..=0x2F).contains(&kind::LOOT));
        assert!(!all.contains(&kind::LOOT));
        assert!(all.iter().enumerate().all(|(i, a)| all[i + 1..].iter().all(|b| a != b)));
        assert!(all[..2].iter().all(|k| *k <= 0x0F) && all[2..].iter().all(|k| (0x10..=0x2F).contains(k)));
    }

    #[test]
    fn every_trap_message_round_trips_and_refuses_what_is_not_one() {
        let all = [
            Trap::Skills { explosives: 100, light_step: true },
            Trap::Skills { explosives: 0, light_step: false },
            Trap::Lay { proj: 0x0000_43FA, cell: 0x0010_4C00, pos: [-12000.5, 300.0, 64.25], heading: 1.5 },
            Trap::Returned { item: 0x433C },
            Trap::Fuse { reference: 0x0017_2DDA, millis: 2030 },
            Trap::Disarm { reference: 17, pick_up: false },
            Trap::Disarm { reference: 18, pick_up: true },
            Trap::Disarmed { reference: 17, item: 0, owner: 0 },
            Trap::Disarmed { reference: 18, item: 19, owner: 20 },
        ];
        for t in all {
            assert_eq!(unpack_trap(&pack_trap(&t)), Some(t));
            let mut long = pack_trap(&t);
            long.push(0);
            assert_eq!(unpack_trap(&long), None, "trailing bytes: {t:?}");
            assert_eq!(unpack_trap(&pack_trap(&t)[..pack_trap(&t).len() - 1]), None, "short: {t:?}");
        }
        for bad in [f32::NAN, f32::INFINITY] {
            assert_eq!(unpack_trap(&pack_trap(&Trap::Lay { proj: 1, cell: 0, pos: [0.0, bad, 0.0], heading: 0.0 })), None, "position not finite");
            assert_eq!(unpack_trap(&pack_trap(&Trap::Lay { proj: 1, cell: 0, pos: [0.0; 3], heading: bad })), None, "heading not finite");
        }
        assert_eq!(unpack_trap(&[kind::LOOSE, 2, 0, 0, 0, 1, 0, 0, 0]), None, "another kind");
        assert_eq!(unpack_trap(&pack_trap(&Trap::Disarm { reference: 0, pick_up: false })), None);
        assert_eq!(unpack_trap(&pack_trap(&Trap::Disarmed { reference: 0, item: 0, owner: 0 })), None);
        let mut bad = pack_trap(&Trap::Disarm { reference: 17, pick_up: true });
        bad[9] = 2;
        assert_eq!(unpack_trap(&bad), None);
        assert_eq!(unpack_trap(&pack_trap(&Trap::Disarmed { reference: 17, item: 0, owner: 1 })), None);
        assert_eq!(unpack_trap(&[kind::TRAP, 9, 0, 0, 0]), None, "a tag there is not");
        assert_eq!(unpack_trap(&[kind::TRAP, 0, 0, 0, 0, 0, 2, 0, 0]), None, "a flag that is neither 0 nor 1");
        assert_eq!(unpack_trap(&[kind::TRAP, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0]), None, "a fuse past 65 seconds");
        assert_eq!(unpack_trap(&[kind::TRAP]), None, "empty");
    }

    #[test]
    fn a_shot_round_trips_and_refuses_what_is_not_one() {
        let s = Shot { projectile: 0x0001_2345, weapon: 0x0001_2346, shooter: 0x0010_4F0A, origin: [-12000.5, 300.0, 64.25], dir: [0.0, 1.0, 0.0], age_ms: 40 };
        assert_eq!(unpack_shot(&pack_shot(&s)), Some(s));
        let mut bad = pack_shot(&s);
        bad.push(0);
        assert_eq!(unpack_shot(&bad), None, "trailing bytes");
        assert_eq!(unpack_shot(&pack_shot(&s)[..10]), None, "short");
        assert_eq!(unpack_shot(&pack_shot(&Shot { origin: [f32::NAN, 0.0, 0.0], ..s })), None, "not finite");
        assert_eq!(unpack_shot(&pack_shot(&Shot { projectile: 0, ..s })), None, "no projectile");
        assert_eq!(unpack_shot(&pack_shot(&Shot { dir: [0.0; 3], ..s })), None, "no direction");
        assert_eq!(unpack_shot(&pack_shot(&Shot { dir: [5.0, 0.0, 0.0], ..s })), None, "not a unit direction");
        assert_eq!(unpack_shot(&[kind::BLAST, 0, 0, 0, 0]), None, "another kind");
        assert_eq!(unpack_blast(&pack_shot(&s)), None, "and not a blast");
    }

    #[test]
    fn a_flamer_goes_through_ten_times_a_second_not_every_shot() {
        let mut gate = ShotGate::default();
        // A flamer fires every 1/32 s for a second: one in four goes (a tenth of a second
        // is the gap, so the fourth frame, 0.125 s).
        let sent = (0..32).filter(|i| gate.allow(7, 0x55, *i as f32 / 32.0)).count();
        assert_eq!(sent, 8, "{sent}");
        // Another shooter, or another projectile, is its own stream.
        let mut gate = ShotGate::default();
        assert!(gate.allow(7, 0x55, 0.0));
        assert!(!gate.allow(7, 0x55, 0.05));
        assert!(gate.allow(8, 0x55, 0.05) && gate.allow(7, 0x56, 0.05));
        assert!(gate.allow(7, 0x55, 0.1 + 1e-3));
        // A clock that went back lets it through; the table stays bounded.
        assert!(gate.allow(7, 0x55, 0.0));
        for i in 0..1000u32 {
            gate.allow(i, 1, 5.0);
        }
        assert!(gate.last.len() <= ShotGate::KEPT);
    }

    #[test]
    fn a_blast_round_trips_and_refuses_what_is_not_one() {
        let b = Blast { explosion: 0x0001_540D, pos: [-12000.5, 300.0, 64.25], look: Blast::SURFACE };
        assert_eq!(unpack_blast(&pack_blast(&b)), Some(b));
        let mut bad = pack_blast(&b);
        bad.push(0);
        assert_eq!(unpack_blast(&bad), None, "trailing bytes");
        assert_eq!(unpack_blast(&pack_blast(&b)[..8]), None, "short");
        assert_eq!(unpack_blast(&pack_blast(&Blast { pos: [f32::NAN, 0.0, 0.0], ..b })), None, "not finite");
        assert_eq!(unpack_blast(&[kind::LOOSE, 0, 0, 0, 0]), None, "another kind");
        assert_eq!(unpack_blast(&pack_blast(&Blast { look: 3, ..b })), None, "a look there is not");
    }

    #[test]
    fn an_impact_round_trips_and_refuses_what_is_not_one() {
        let i = Impact { ipct: 0x0001_540D, pos: [-12000.5, 300.0, 64.25], normal: [0.0, 0.0, 1.0], actor: 0x0010_2030, flags: Impact::NO_DECAL };
        assert_eq!(unpack_impact(&pack_impact(&i)), Some(i));
        let mut bad = pack_impact(&i);
        bad.push(0);
        assert_eq!(unpack_impact(&bad), None, "trailing bytes");
        assert_eq!(unpack_impact(&pack_impact(&i)[..8]), None, "short");
        assert_eq!(unpack_impact(&pack_impact(&Impact { pos: [f32::NAN, 0.0, 0.0], ..i })), None, "not finite");
        assert_eq!(unpack_impact(&pack_impact(&Impact { normal: [0.0, 0.0, 3.0], ..i })), None, "a normal that is not a unit one");
        assert_eq!(unpack_impact(&pack_impact(&Impact { flags: 0x80, ..i })), None, "a flag there is not");
        assert_eq!(unpack_impact(&pack_blast(&Blast { explosion: 1, pos: [0.0; 3], look: 0 })), None, "another kind");
    }

    fn every_kind() -> Vec<Change> {
        vec![
            Change { reference: 0x00AB_C001, value: Value::Enabled { enabled: true, deleted: false } },
            Change { reference: 0x5, value: Value::Place { cell: 0x1234, pos: [1.5, -2.0, 300.25], rot: [0.0, 0.1, 3.0], scale: 0.0 } },
            Change { reference: 0x6, value: Value::Open(true) },
            Change { reference: 0x7, value: Value::Lock { has: true, locked: false, level: 50 } },
            Change { reference: 0x8, value: Value::Life { dead: true } },
            Change { reference: 0x0013_3881, value: Value::Destroyed(true) },
            Change { reference: 0x9, value: Value::Look { base: 0x1F, level: 12, all_levels: true, rolls: 2, worn: vec![0x10, 0x11, 0x12] } },
            Change { reference: 0xFF00_0001, value: Value::Exists { base: 0x22, cell: 0x33, pos: [1.0; 3], rot: [0.5; 3] } },
            Change { reference: 0xA, value: Value::Anim { furniture: 0x44, weapon: 0x55, hostile: true, space: 0x0010_4C00 } },
            Change { reference: 0xFF00_0002, value: Value::Item { base: 0x15169, count: 3, cell: 0x33, pos: [1.0, 2.0, 3.0], rot: [0.0, 0.0, 1.5], data: ItemData::default() } },
            Change { reference: 0xB, value: Value::Health { cur: 37.5, full: 120.0, dt: 15.0, dr: 0.25, fighting: true } },
            Change { reference: 0xFF00_0003, value: Value::Pose { bones: vec![Some(PoseBone::new([10.0, -20.5, 300.0], [0.0, 0.0, 0.70710677, 0.70710677])), None, Some(PoseBone { at: [1.0, 2.0, 3.0], turn: [-32767, 0, 0, 1] })] } },
        ]
    }

    #[test]
    fn every_change_round_trips() {
        let all = every_kind();
        let items = pack_changes(&all, 1100);
        assert_eq!(items.len(), 1);
        assert_eq!(unpack_changes(&items[0]).unwrap(), all);
        // Many are cut into items under the budget, nothing lost.
        let many: Vec<Change> = (0..500).flat_map(|_| every_kind()).collect();
        let items = pack_changes(&many, 1100);
        assert!(items.len() > 1 && items.iter().all(|i| i.len() <= 1100));
        let back: Vec<Change> = items.iter().flat_map(|i| unpack_changes(i).unwrap()).collect();
        assert_eq!(back, many);
        // A cut item does not parse.
        assert!(unpack_changes(&items[0][..items[0].len() - 1]).is_none());
    }

    #[test]
    fn a_change_goes_once_until_it_differs() {
        let mut s = Shadow::default();
        let v = Value::Open(true);
        assert!(s.take(1, &v));
        assert!(!s.take(1, &v));
        assert!(s.take(1, &Value::Open(false)));
        assert!(s.take(1, &Value::Enabled { enabled: true, deleted: false }));
        s.forget(1);
        assert!(s.take(1, &Value::Open(false)));
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn a_digest_is_the_same_whatever_the_order() {
        let a = [Value::Open(true), Value::Enabled { enabled: false, deleted: false }];
        let b = [a[1].clone(), a[0].clone()];
        assert_eq!(digest_of(&a), digest_of(&b));
        assert_ne!(digest_of(&a), digest_of(&[Value::Open(true)]));
        let d = Digest { refs: (0..300).map(|i| (i, i * 7)).collect() };
        let items = pack_digest(&d, 1100);
        assert!(items.len() == 3);
        let back: Vec<(u32, u32)> = items.iter().flat_map(|i| unpack_digest(i).unwrap().refs).collect();
        assert_eq!(back, d.refs);
    }

    /// A component this build does not know does not parse: the whole item is dropped.
    #[test]
    fn an_unknown_component_does_not_parse() {
        let mut item = pack_changes(&[Change { reference: 1, value: Value::Open(true) }], 1100).remove(0);
        item[5] = comp::COUNT as u8;
        assert!(unpack_changes(&item).is_none());
    }

    /// A health goes as 17 bytes after its reference and component, its floats are finite,
    /// and the shadow sends it once until it differs.
    #[test]
    fn a_health_round_trips_and_goes_once_until_it_differs() {
        let v = Value::Health { cur: 37.5, full: 120.0, dt: 15.0, dr: 0.25, fighting: true };
        let item = pack_changes(&[Change { reference: 0xA, value: v.clone() }], 1100).remove(0);
        // kind, reference (u32), component, then four floats and a flag.
        assert_eq!(item.len(), 1 + 4 + 1 + 17, "compact");
        assert_eq!(unpack_changes(&item).unwrap(), vec![Change { reference: 0xA, value: v.clone() }]);
        for at in 0..4 {
            let f = |i: usize| if i == at { f32::NAN } else { 1.0 };
            let bad = Value::Health { cur: f(0), full: f(1), dt: f(2), dr: f(3), fighting: false };
            assert!(unpack_changes(&pack_changes(&[Change { reference: 1, value: bad }], 1100).remove(0)).is_none(), "float {at} not finite");
        }
        assert!(unpack_changes(&item[..item.len() - 1]).is_none(), "cut");
        let mut s = Shadow::default();
        assert!(s.take(0xA, &v));
        assert!(!s.take(0xA, &v), "unchanged: not again");
        assert!(s.take(0xA, &Value::Health { cur: 30.0, full: 120.0, dt: 15.0, dr: 0.25, fighting: true }), "hurt more");
        assert!(s.take(0xA, &Value::Health { cur: 30.0, full: 120.0, dt: 15.0, dr: 0.25, fighting: false }), "out of the fight");
        assert_eq!(v.comp(), comp::HEALTH);
        assert_ne!(v.comp(), Value::Destroyed(true).comp());
        let both = vec![
            Change { reference: 0xA, value: Value::Destroyed(true) },
            Change { reference: 0xA, value: v.clone() },
        ];
        assert_eq!(unpack_changes(&pack_changes(&both, 1100).remove(0)).unwrap(), both);
        assert_ne!(v.hash(), Value::Health { cur: 38.0, full: 120.0, dt: 15.0, dr: 0.25, fighting: true }.hash());
    }

    /// The world components' lists keep to their bounds, and their floats are finite.
    #[test]
    fn world_components_out_of_bounds_do_not_parse() {
        let pose = |n: usize| Change { reference: 1, value: Value::Pose { bones: vec![None; n] } };
        let mut item = pack_changes(&[pose(MAX_POSE_BONES)], 1100).remove(0);
        assert!(unpack_changes(&item).is_some());
        // Its count byte, one past the bound (the extra body is there too).
        item[6] = MAX_POSE_BONES as u8 + 1;
        item.push(0);
        assert!(unpack_changes(&item).is_none());
        for bad in [f32::NAN, f32::INFINITY] {
            let item = pack_changes(&[Change { reference: 1, value: Value::Item { base: 1, count: 1, cell: 2, pos: [0.0, bad, 0.0], rot: [0.0; 3], data: ItemData::default() } }], 1100).remove(0);
            assert!(unpack_changes(&item).is_none());
            let item = pack_changes(&[Change { reference: 1, value: Value::Pose { bones: vec![Some(PoseBone { at: [bad, 0.0, 0.0], turn: [0; 4] })] } }], 1100).remove(0);
            assert!(unpack_changes(&item).is_none());
        }
    }

    #[test]
    fn a_pose_bone_keeps_its_turn() {
        let q = [0.1f32, -0.2, 0.3, 0.9];
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        let unit = q.map(|v| v / n);
        let back = PoseBone::new([0.0; 3], unit).quat();
        assert!(back.iter().zip(&unit).all(|(a, b)| (a - b).abs() < 1e-4), "{back:?}");
    }

    /// A weapon at 41 %, with its first and third mod, put away with 7 rounds, owned.
    const DAMAGED: ItemData = ItemData { condition: Some(0.41), mods: 5, magazine: Some(7), owner: Some(0x0001_3BA3) };

    #[test]
    fn what_an_item_carries_comes_back_whole_and_a_plain_one_costs_a_byte() {
        for data in [ItemData::default(), DAMAGED, ItemData { condition: Some(0.0), ..Default::default() }, ItemData { mods: 2, ..Default::default() }, ItemData { condition: Some(1.0), magazine: Some(0), ..Default::default() }] {
            let mut b = Vec::new();
            data.write(&mut b);
            let mut r = Reader(&b);
            assert_eq!(ItemData::read(&mut r), Some(data));
            assert!(r.0.is_empty(), "{data:?} read in full");
            for cut in 0..b.len() {
                assert_eq!(ItemData::read(&mut Reader(&b[..cut])), None, "{data:?} cut at {cut}");
            }
        }
        let mut b = Vec::new();
        ItemData::default().write(&mut b);
        assert_eq!(b, [0], "a plain item: one flag byte");
        let mut b = Vec::new();
        ItemData { condition: Some(0.5), ..Default::default() }.write(&mut b);
        assert_eq!(b.len(), 5, "a condition alone: the flag and the float");
        // An unknown flag, and a condition that is not a number, do not parse.
        assert_eq!(ItemData::read(&mut Reader(&[0x10])), None);
        let mut nan = vec![1u8];
        nan.extend_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(ItemData::read(&mut Reader(&nan)), None);
    }

    #[test]
    fn what_an_item_carries_has_bounds() {
        assert!(ItemData::default().in_bounds() && DAMAGED.in_bounds());
        assert!(ItemData { condition: Some(1.0), ..Default::default() }.in_bounds());
        for bad in [ItemData { condition: Some(1.5), ..Default::default() }, ItemData { condition: Some(-0.1), ..Default::default() }, ItemData { mods: 8, ..Default::default() }, ItemData { magazine: Some(ItemData::MAGAZINE_MAX + 1), ..Default::default() }] {
            assert!(!bad.in_bounds(), "{bad:?}");
            assert!(bad.clamped().in_bounds(), "{bad:?} clamped");
        }
        assert_eq!(ItemData { condition: Some(1.5), ..DAMAGED }.clamped().condition, Some(1.0));
        assert_eq!(ItemData { condition: Some(-3.0), ..DAMAGED }.clamped().condition, Some(0.0));
        assert_eq!(DAMAGED.clamped(), DAMAGED, "in bounds: unchanged");
    }

    #[test]
    fn a_players_dropped_item_carries_its_data_to_every_player() {
        let c = Change { reference: 0xFF00_0002, value: Value::Item { base: 0x15169, count: 1, cell: 0x33, pos: [1.0, 2.0, 3.0], rot: [0.0; 3], data: DAMAGED } };
        let plain = Change { value: Value::Item { base: 0x15169, count: 1, cell: 0x33, pos: [1.0, 2.0, 3.0], rot: [0.0; 3], data: ItemData::default() }, ..c.clone() };
        for ch in [&c, &plain] {
            let item = pack_changes(std::slice::from_ref(ch), 1100).remove(0);
            assert_eq!(unpack_changes(&item), Some(vec![ch.clone()]));
        }
        // The data is part of the value a digest compares: a copy at full health differs.
        assert_ne!(c.value.hash(), plain.value.hash());
        let (a, b) = (pack_changes(&[c], 1100).remove(0), pack_changes(&[plain], 1100).remove(0));
        assert_eq!(a.len(), b.len() + 4 + 1 + 2 + 4, "condition, mods, magazine and owner: 11 bytes over a plain one");
    }

    #[test]
    fn an_empty_magazine_is_not_no_magazine() {
        let none = ItemData { condition: Some(0.5), ..Default::default() };
        let empty = ItemData { magazine: Some(0), ..none };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        none.write(&mut a);
        empty.write(&mut b);
        assert_ne!(a, b);
        assert_eq!(b.len(), a.len() + 2);
        assert_eq!(ItemData::read(&mut Reader(&a)), Some(none));
        assert_eq!(ItemData::read(&mut Reader(&b)), Some(empty));
        assert!(!empty.is_plain() && empty.in_bounds());
        assert!(!ItemData { magazine: Some(0), ..Default::default() }.is_plain(), "a plain item has no data; an empty magazine is data");
        let (x, y) = (Value::Item { base: 1, count: 1, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data: none }, Value::Item { base: 1, count: 1, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data: empty });
        assert_ne!(x.hash(), y.hash(), "a copy with a refilled magazine is not the host's");
    }

    #[test]
    fn every_loose_message_round_trips() {
        let all = [
            Loose::Dropped { local: 0xFF80_0001, base: 0x15169, count: 3, cell: 0x33, pos: [1.5, -2.0, 300.0], rot: [0.0, 0.1, 3.0], data: ItemData::default() },
            Loose::Dropped { local: 1, base: 2, count: -5, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data: ItemData::default() },
            Loose::Made { local: 0xFF80_0001, host: 0xFF00_0042 },
            Loose::Took { reference: 0xFF00_0042 },
            Loose::Refused { reference: 0xFF00_0042, base: 0x15169, count: 3, data: ItemData::default() },
            Loose::Dropped { local: 3, base: 0x15169, count: 1, cell: 0x33, pos: [1.0; 3], rot: [0.0; 3], data: DAMAGED },
            Loose::Refused { reference: 0xFF00_0042, base: 0x15169, count: 1, data: DAMAGED },
            Loose::Granted { reference: 0xFF00_0042 },
            // An empty magazine is a magazine of 0, not no magazine.
            Loose::Dropped { local: 4, base: 0x15169, count: 1, cell: 0, pos: [1.0; 3], rot: [0.0; 3], data: ItemData { magazine: Some(0), ..DAMAGED } },
        ];
        for l in all {
            let b = pack_loose(&l);
            assert_eq!(unpack_loose(&b), Some(l));
            assert_eq!(unpack_loose(&b[..b.len() - 1]), None);
            let mut long = b.clone();
            long.push(0);
            assert_eq!(unpack_loose(&long), None, "trailing bytes");
            assert!(unpack_carry(&b).is_none() && unpack_changes(&b).is_none());
        }
        for bad in [f32::NAN, f32::NEG_INFINITY] {
            let l = Loose::Dropped { local: 1, base: 2, count: 1, cell: 0, pos: [0.0, 0.0, bad], rot: [0.0; 3], data: ItemData::default() };
            assert_eq!(unpack_loose(&pack_loose(&l)), None);
            let l = Loose::Dropped { local: 1, base: 2, count: 1, cell: 0, pos: [0.0; 3], rot: [bad, 0.0, 0.0], data: ItemData::default() };
            assert_eq!(unpack_loose(&pack_loose(&l)), None);
        }
    }

    #[test]
    fn a_carried_object_reaches_the_host_as_sent() {
        let c = Carry { reference: 0x0010_4C10, pos: [1.5, -2.25, 900.0], rot: [0.1, 0.0, -3.0], done: true };
        assert_eq!(unpack_carry(&pack_carry(&c)), Some(c));
        assert_eq!(unpack_carry(&pack_carry(&c)[..10]), None);
        assert!(unpack_digest(&pack_carry(&c)).is_none());
        let mut long = pack_carry(&c);
        long.push(1);
        assert_eq!(unpack_carry(&long), None, "trailing bytes");
        for bad in [f32::NAN, f32::INFINITY] {
            assert_eq!(unpack_carry(&pack_carry(&Carry { pos: [bad, 0.0, 0.0], ..c })), None);
            assert_eq!(unpack_carry(&pack_carry(&Carry { rot: [0.0, 0.0, bad], ..c })), None);
        }
    }

    #[test]
    fn a_guests_perks_round_trip_and_refuse_what_is_not_a_list() {
        let perks = vec![0x000E_D568, 0x0001_5A2C, 0x0100_0801];
        assert_eq!(unpack_perks(&pack_perks(&perks)), Some(perks.clone()));
        assert_eq!(unpack_perks(&pack_perks(&[])), Some(Vec::new()), "a character with none");
        let mut long = pack_perks(&perks);
        long.push(0);
        assert_eq!(unpack_perks(&long), None, "trailing bytes");
        assert_eq!(unpack_perks(&pack_perks(&perks)[..6]), None, "short");
        assert_eq!(unpack_perks(&pack_perks(&[0x10, 0])), None, "the form 0");
        assert_eq!(unpack_perks(&[kind::BLAST, 0, 0]), None, "another kind");
        // A count past the bound does not parse, whatever follows it.
        let mut many = vec![kind::PERKS];
        many.extend_from_slice(&((MAX_PERKS + 1) as u16).to_le_bytes());
        many.extend(std::iter::repeat_n(1u8, 4 * (MAX_PERKS + 1)));
        assert_eq!(unpack_perks(&many), None);
        // Packing keeps to the bound.
        let all: Vec<u32> = (1..=(MAX_PERKS as u32 + 10)).collect();
        assert_eq!(unpack_perks(&pack_perks(&all)).map(|p| p.len()), Some(MAX_PERKS));
    }

    #[test]
    fn effects_round_trip() {
        let e = vec![
            Effect::Sound { sound: 0x1, at_ref: 0x2, pos: [3.0, 4.0, 5.0] },
            Effect::Music { music: 0x77 },
            Effect::Summon { interior: 0, world: 0xDA726, pos: [-1.5, 2.25, 300.0], yaw: 1.25 },
            Effect::Summon { interior: 0x1234, world: 0, pos: [0.0; 3], yaw: 0.0 },
            Effect::Rules { friendly_fire: true },
            Effect::Rules { friendly_fire: false },
            Effect::HitCompanion { actor: 0, last: false },
            Effect::HitCompanion { actor: 0x1234, last: true },
            Effect::HitCompanion { actor: 0, last: true },
            Effect::Lobby { rows: vec![("friendly-fire".into(), "1".into()), ("level".into(), "Normal".into())] },
            Effect::Lobby { rows: Vec::new() },
            Effect::Anim { on: 0x00AB_C002, group: 0x10, flag: 1, settled: false },
            Effect::Anim { on: 0xFF00_0001, group: 0x2A, flag: 0, settled: true },
            Effect::AnimReset { on: 0x0010_4C16 },
            Effect::Checkpoint { container: 0x0012_795C, code: 40, except: 0x0012_9876, back: false },
            Effect::Checkpoint { container: 0x0012_795C, code: -1, except: 0, back: true },
            Effect::Dismember { actor: 0x0008_D74C, data: 0x0001_3F0B, part: 1, location: 1, exploded: true, point: [26574.0, -33489.0, 7043.0], dir: [0.0, -1.0, 0.0] },
            Effect::Sync { serial: 7, done: false },
            Effect::Sync { serial: 7, done: true },
            Effect::Games { extra: true },
            Effect::Games { extra: false },
            Effect::Standing { shared: true, reps: vec![(0x0011_E662, [80.0, 2.5]), (0x0012_9A7A, [0.0, 0.0])] },
            Effect::Standing { shared: false, reps: Vec::new() },
            Effect::Shown { message: 0x0017_4AC6 },
            Effect::Heard { sound: 0x0016_1FC6, system: false },
            Effect::Heard { sound: 0x0016_1FC6, system: true },
        ];
        let items = pack_effects(&e, 1100);
        assert_eq!(unpack_effects(&items[0]).unwrap(), e);
        // A float that is not finite, or an effect this build does not read (the grass
        // fire's codes), does not parse.
        let bad = pack_effects(&[Effect::Summon { interior: 0, world: 1, pos: [0.0; 3], yaw: f32::NAN }], 1100).remove(0);
        assert!(unpack_effects(&bad).is_none());
        assert!(unpack_effects(&[kind::EFFECTS, 9, 0, 0, 0, 0]).is_none());
        assert!(unpack_effects(&[kind::EFFECTS, 10, 0, 0, 0, 0]).is_none());
        assert!(unpack_effects(&[kind::EFFECTS, 13, 0, 0, 0, 0]).is_none(), "truncated companion");
    }

    #[test]
    fn a_pose_is_19_bytes_and_close_enough() {
        let p = ActorPose { reference: 0x0010_2030, feet: [-123_456.3, 98_765.6, -1_234.9], heading: 5.0, pitch: -0.4, flags: 0x15, attacks: 200, blocks: 0x83 };
        let mut b = Vec::new();
        p.write(&mut b);
        assert_eq!(b.len(), ACTOR_BYTES);
        let q = ActorPose::read(&mut Reader(&b)).unwrap();
        assert_eq!(q.reference, p.reference);
        for k in 0..3 {
            assert!((q.feet[k] - p.feet[k]).abs() <= 0.125 + 1e-3, "{k}: {} vs {}", q.feet[k], p.feet[k]);
        }
        assert!((q.heading - p.heading).abs() < 1e-3);
        assert!((q.pitch - p.pitch).abs() < 0.013);
        assert_eq!((q.flags, q.attacks, q.blocks), (p.flags, p.attacks, p.blocks));
        // Quantising twice changes nothing (what is compared with the last sent).
        assert_eq!(q.quantised(), q);
        // Not finite on the way in: finite on the way out.
        let nan = ActorPose { feet: [f32::NAN; 3], heading: f32::NAN, pitch: f32::INFINITY, ..p }.quantised();
        assert!(nan.feet.iter().chain([&nan.heading, &nan.pitch]).all(|v| v.is_finite()));
        // The packet budget holds.
        const _: () = assert!(ACTORS_PER_PACKET * ACTOR_BYTES + 16 <= 1200);
    }

    /// A fighting actor is sent at the top rate out to 60 m, any actor within 10 m too,
    /// behind the guest as well; the rest keep their rates (#6393).
    #[test]
    fn fighting_and_close_actors_go_at_the_top_rate() {
        let m = 70.0;
        // 30 m, behind the guest: 10 Hz, but 20 Hz once it fights.
        assert_eq!(pose_hz_for(30.0 * m, false, false), 3.0);
        assert_eq!(pose_hz_for(30.0 * m, false, true), FIGHT_HZ);
        assert_eq!(pose_hz_for(50.0 * m, true, true), FIGHT_HZ);
        // Past 60 m a fight changes nothing.
        assert_eq!(pose_hz_for(61.0 * m, true, true), pose_hz(61.0 * m, true));
        // Within 10 m, behind the guest and not fighting: still the top rate.
        assert_eq!(pose_hz_for(9.0 * m, false, false), FIGHT_HZ);
        assert_eq!(pose_hz_for(15.0 * m, false, false), 10.0);
        // As before for a quiet actor in view.
        assert_eq!(pose_hz_for(500.0, true, false), pose_hz(500.0, true));
    }

    #[test]
    fn near_actors_in_view_go_most_often() {
        assert_eq!(pose_hz(500.0, true), 20.0);
        assert_eq!(pose_hz(500.0, false), 10.0);
        assert_eq!(pose_hz(3000.0, true), 10.0);
        assert_eq!(pose_hz(3000.0, false), 3.0);
        assert_eq!(pose_hz(9000.0, true), 3.0);
        // Facing north (+Y): ahead is in view, behind is not.
        assert!(in_view([0.0; 3], 0.0, [0.0, 100.0, 0.0]));
        assert!(!in_view([0.0; 3], 0.0, [0.0, -100.0, 0.0]));
        assert!(in_view([0.0; 3], std::f32::consts::FRAC_PI_2, [100.0, 10.0, 0.0]));
    }
}
