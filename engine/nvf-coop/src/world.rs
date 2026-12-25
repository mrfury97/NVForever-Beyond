//! The host's checks on the world's messages a guest sends, as far as they can be made
//! without the host's world: the [`crate::guard::Rule`]s the host's game registers on its
//! session with [`add_world_rules`] (`Link::add_rule` for each). What needs the world
//! (is the reference loaded, a door, within reach) is the game side's, after these.
//!
//! The guard's own checks come first ([`crate::guard`]): each kind's rate (hits, unlocks,
//! doors and revives per guest address; carries, drops and takes, digests and the
//! syncing screen's ask per guest and item kind), the world's host-only messages (Npcs,
//! Lines, Presence, Wear, Clock, Scene, Actors) dropped, a revive's perks cut to the
//! known bits, and every float of a message or a world item finite as it parses.
//!
//! The checks here, each [design]:
//! - **Hit** ([`check_hit`]): `dealt` finite, at least 0 and at most [`HIT_DEALT_MAX`];
//!   `location` -1 (no part), [`HitView::OBJECT`] or a body part, 0 to [`HIT_PART_MAX`];
//!   a limb's values finite, its health 0 to 100 percent; `weapon` 0 or one the host's
//!   [`crate::guard::FormCheck::carriable`] takes; and `weapon` the guest's weapon in hand by its last
//!   accepted state, or the one it held before for [`WEAPON_SWITCH_GRACE`] after a
//!   switch (a shot fired before it may land after it). A guest with no accepted state
//!   has no hits. What it names beyond its damage must be what it says: `ammo` 0 or an
//!   ammunition ([`crate::guard::FormCheck::ammo`]), `blast` 0 or an explosion, `poison`
//!   0 or an item a player can carry, and where it struck within [`BLAST_REACH`] of the
//!   guest's feet. Whether the weapon loads that ammunition is the game side's, which
//!   has the records.
//! - **Carry** ([`check_carry`]): the pose finite, and within [`CARRY_REACH`] of the
//!   guest's feet by its last accepted state.
//! - **Drop** (`Loose::Dropped`, [`check_loose`]): `count` 1 to [`DROP_COUNT_MAX`]; the
//!   pose finite and within [`DROP_REACH`] of the guest's feet; `base` a playable
//!   inventory item ([`crate::guard::FormCheck::item`]); what it carries
//!   ([`crate::repl::ItemData`]) in bounds (a condition 0 to 1, three mod slots) and, when
//!   the host knows its forms, fitting that item ([`crate::guard::FormCheck::item_data`]).
//!   The cell is the game side's.
//! - **Take** (`Loose::Took`): nothing here; the game side checks the reference.
//! - **Made, Refused, Granted** (`Loose`), and any change ([`crate::repl::kind::CHANGES`]): the
//!   host's only; dropped from a guest.
//! - **Shared loot** ([`check_loot`]): a guest sends only its opens, closes and requests;
//!   a request names at most [`crate::loot::MOVES_MAX`] moves of 1 to
//!   [`crate::loot::COUNT_MAX`], each of `base` an item ([`crate::guard::FormCheck::item`]);
//!   the rest is the host's only. Whether the container is one, within reach and open to
//!   share, and what it holds now, is the game side's and the host's arbiter's.
//! - **Blast** ([`check_blast`]): `explosion` not 0, the position finite and within
//!   [`BLAST_REACH`] of the guest's feet by its last accepted state, and, when the host
//!   knows its forms, an explosion record. The rate is the
//!   guard's (a burst of 24, 12 a second).
//! - **Impact** ([`check_impact`]): as a blast: `ipct` not 0 and, when the host knows its
//!   forms, an impact record, the position finite and within [`BLAST_REACH`] of the
//!   guest's feet. The rate is the guard's (a burst of 40, 30 a second).
//! - **Perks** ([`PerksRule`]): a list that parses, at most [`repl::MAX_PERKS`] forms,
//!   none 0. The game side keeps the forms that are perks of the load order. The rate is
//!   the guard's (a burst of 4, one a second).
//! - **Trap** ([`check_trap`]): a guest's skills and the mine it threw (`Trap::Lay`: the
//!   pose finite and within [`DROP_REACH`] of the guest's feet) and its disarm requests.
//!   Only the host can confirm a disarm, return an item or start a fuse.
//! - **Effects**: a guest's effects item holds the syncing screen's ask
//!   (`Effect::Sync { done: false }`) alone; any other effect is the host's only. The
//!   ask's rate is the guard's (one per 5 seconds).
//! - **Digest**: at most [`DIGEST_REFS_MAX`] references an item.
//! - **Revive**: `by` is the sender (the session takes the sender as the reviver either
//!   way; one that names another is a bad message). Another guest's revive is the host
//!   game's [`crate::net::Event::ReviveAsked`]; its target has it only through
//!   [`crate::net::Session::relay_revive`], after the game's checks.
//! - **ReviveAnswer**: `target` is the sender (a guest answers only revives of itself;
//!   the session takes the sender as the one answering either way).
//! - **Unlock, Door**: nothing beyond the rate here; the game side checks the reference,
//!   and only then passes it on ([`crate::net::Session::relay_unlock`],
//!   [`crate::net::Session::relay_door`]; [`crate::net::Session::note_bad`] for a refusal).
//!
//! A refusal's reason is [`Reason::Bounds`] for what does not parse or is not finite,
//! [`Reason::HostOnly`] for the host's own, and otherwise one of [`why`].

use std::time::Duration;

use crate::guard::{Ctx, Kind, LastState, Reason, Rule, Subject, Verdict};
use crate::loot::{self, Loot};
use crate::net::{HitView, Msg};
use crate::repl::{self, kind, Blast, Carry, Effect, Impact, Loose, Trap};

/// The most damage one hit may deal [design: well above any vanilla weapon's critical
/// hit with every bonus on it].
pub const HIT_DEALT_MAX: f32 = 10_000.0;
/// The last body part index a hit's location may name [design: the body part list's
/// slots].
pub const HIT_PART_MAX: i32 = 14;
/// How long after a guest's switch of weapon its hits may still name the one before
/// [design: a slow projectile or a thrown grenade in flight at the switch].
pub const WEAPON_SWITCH_GRACE: Duration = Duration::from_secs(3);
/// How far from the guest's feet a carried object may be, game units [design: grab
/// reach, a throw's flight, and the state's lag].
pub const CARRY_REACH: f32 = 1_500.0;
/// How far from the guest's feet a dropped item may come to rest, game units [design: a
/// drop and a throw radius].
pub const DROP_REACH: f32 = 1_000.0;
/// How far from the guest's feet an explosion of its may go off, game units [design: the
/// longest flight of a launcher's or a thrown shot and the state's lag, with room to
/// spare: a refusal counts against the guest, so it is for what no game's shot reaches].
pub const BLAST_REACH: f32 = 30_000.0;
/// The most of one item a drop may hold [design: one stack].
pub const DROP_COUNT_MAX: i32 = 65_535;
/// The most references one digest item may name [design: a crowded area's digest goes
/// in several items, each far under this].
pub const DIGEST_REFS_MAX: usize = 1_024;

/// The world rules' reasons ([`Reason::Rule`]).
pub mod why {
    pub const NO_STATE: &str = "no accepted state";
    pub const HIT_DEALT: &str = "hit damage out of bounds";
    pub const HIT_LOCATION: &str = "hit location unknown";
    pub const HIT_LIMB: &str = "hit limb out of bounds";
    pub const HIT_WEAPON_FORM: &str = "hit weapon not a weapon";
    pub const HIT_WEAPON_HELD: &str = "hit weapon not in hand";
    pub const HIT_AMMO_FORM: &str = "hit ammo not an ammunition";
    pub const HIT_BLAST_FORM: &str = "hit blast not an explosion";
    pub const HIT_POISON_FORM: &str = "hit poison not an item";
    pub const HIT_POINT: &str = "hit point out of reach";
    pub const CARRY_REACH: &str = "carry out of reach";
    pub const DROP_COUNT: &str = "drop count out of bounds";
    pub const DROP_REACH: &str = "drop out of reach";
    pub const DROP_ITEM: &str = "drop not an item";
    pub const DROP_DATA: &str = "drop condition or mods out of bounds";
    pub const BLAST_REACH: &str = "blast out of reach";
    pub const LOOT_ITEM: &str = "shared loot of a form that is not an item";
    pub const LOOT_REFERENCE: &str = "shared loot of no reference";
    pub const BLAST_FORM: &str = "blast not an explosion";
    pub const IMPACT_REACH: &str = "impact out of reach";
    pub const IMPACT_FORM: &str = "impact not an impact record";
    pub const TRAP_REACH: &str = "mine out of reach";
    pub const EFFECTS_ONE: &str = "effects item not one ask";
    pub const DIGEST_REFS: &str = "digest too long";
    pub const REVIVE_BY: &str = "revive by another";
    pub const REVIVE_ANSWER_FOR: &str = "revive answer for another";
}

/// Register the world's checks: `add` is the host's [`crate::net::Link::add_rule`] (or
/// [`crate::net::Session::add_rule`], [`crate::guard::Guard::add_rule`]).
pub fn add_world_rules(add: &mut impl FnMut(Kind, Box<dyn Rule>)) {
    add(Kind::Hit, Box::new(HitRule));
    add(Kind::Revive, Box::new(ReviveRule));
    add(Kind::ReviveAnswer, Box::new(ReviveAnswerRule));
    add(Kind::Item(kind::CARRY), Box::new(CarryRule));
    add(Kind::Item(kind::LOOSE), Box::new(LooseRule));
    add(Kind::Item(kind::LOOT), Box::new(LootRule));
    add(Kind::Item(kind::BLAST), Box::new(BlastRule));
    add(Kind::Item(kind::IMPACT), Box::new(ImpactRule));
    add(Kind::Item(kind::PERKS), Box::new(PerksRule));
    add(Kind::Item(kind::TRAP), Box::new(TrapRule));
    add(Kind::Item(kind::EFFECTS), Box::new(EffectsRule));
    add(Kind::Item(kind::DIGEST), Box::new(DigestRule));
    add(Kind::Item(kind::CHANGES), Box::new(HostOnlyItem));
    add(Kind::Item(kind::SHOT), Box::new(HostOnlyItem));
}

fn rule(why: &'static str) -> Verdict {
    Verdict::Drop(Reason::Rule(why))
}

fn finite(v: &[f32]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Whether the guest of `last` may name `weapon` in a hit at `now`: the one in hand, or
/// the one before within [`WEAPON_SWITCH_GRACE`] of the switch.
fn holds(last: &LastState, weapon: u32, now: std::time::Instant) -> bool {
    weapon == last.weapon || last.weapon_before.is_some_and(|(w, at)| w == weapon && now.saturating_duration_since(at) <= WEAPON_SWITCH_GRACE)
}

/// A guest's hit on the host's world (module notes).
pub fn check_hit(ctx: &Ctx, hit: &HitView) -> Verdict {
    if !(hit.dealt.is_finite() && (0.0..=HIT_DEALT_MAX).contains(&hit.dealt)) {
        return rule(why::HIT_DEALT);
    }
    if !(hit.location == HitView::NO_PART || hit.location == HitView::OBJECT || (0..=HIT_PART_MAX).contains(&hit.location)) {
        return rule(why::HIT_LOCATION);
    }
    if let Some(l) = hit.limb {
        if !(l.damage.is_finite() && l.health_percent.is_finite() && (0.0..=100.0).contains(&l.health_percent)) {
            return rule(why::HIT_LIMB);
        }
    }
    if hit.weapon != 0 && ctx.forms.is_some_and(|f| !f.carriable(hit.weapon)) {
        return rule(why::HIT_WEAPON_FORM);
    }
    if let Some(f) = ctx.forms {
        if hit.ammo != 0 && !f.ammo(hit.ammo) {
            return rule(why::HIT_AMMO_FORM);
        }
        if hit.blast != 0 && !f.explosion(hit.blast) {
            return rule(why::HIT_BLAST_FORM);
        }
        if hit.poison != 0 && !f.item(hit.poison) {
            return rule(why::HIT_POISON_FORM);
        }
    }
    let Some(last) = ctx.last else { return rule(why::NO_STATE) };
    if !holds(&last, hit.weapon, ctx.now) {
        return rule(why::HIT_WEAPON_HELD);
    }
    if hit.at.is_some_and(|at| distance(at.point, last.feet) > BLAST_REACH) {
        return rule(why::HIT_POINT);
    }
    Verdict::Accept
}

/// An object a guest's physics moves (module notes).
pub fn check_carry(ctx: &Ctx, c: &Carry) -> Verdict {
    if !finite(&c.pos) || !finite(&c.rot) {
        return Verdict::Drop(Reason::Bounds);
    }
    let Some(last) = ctx.last else { return rule(why::NO_STATE) };
    if distance(c.pos, last.feet) > CARRY_REACH {
        return rule(why::CARRY_REACH);
    }
    Verdict::Accept
}

/// A guest's dropped items, or its take (module notes).
pub fn check_loose(ctx: &Ctx, l: &Loose) -> Verdict {
    match *l {
        Loose::Dropped { base, count, pos, rot, data, .. } => {
            if !(1..=DROP_COUNT_MAX).contains(&count) {
                return rule(why::DROP_COUNT);
            }
            if !finite(&pos) || !finite(&rot) {
                return Verdict::Drop(Reason::Bounds);
            }
            if ctx.forms.is_some_and(|f| !f.item(base)) {
                return rule(why::DROP_ITEM);
            }
            // What it carries: a condition within 0 and 1, mods this weapon has [design].
            if !data.in_bounds() || ctx.forms.is_some_and(|f| !f.item_data(base, &data)) {
                return rule(why::DROP_DATA);
            }
            let Some(last) = ctx.last else { return rule(why::NO_STATE) };
            if distance(pos, last.feet) > DROP_REACH {
                return rule(why::DROP_REACH);
            }
            Verdict::Accept
        }
        // The game side checks the reference.
        Loose::Took { .. } => Verdict::Accept,
        Loose::Made { .. } | Loose::Refused { .. } | Loose::Granted { .. } => Verdict::Drop(Reason::HostOnly),
    }
}

/// A guest's shared-loot message (module notes).
pub fn check_loot(ctx: &Ctx, l: &Loot) -> Verdict {
    match l {
        Loot::Open { reference } | Loot::Close { reference } => {
            if *reference == 0 {
                return rule(why::LOOT_REFERENCE);
            }
            Verdict::Accept
        }
        Loot::Request { reference, moves } => {
            if *reference == 0 {
                return rule(why::LOOT_REFERENCE);
            }
            if moves.is_empty() || moves.len() > loot::MOVES_MAX || moves.iter().any(|&(_, n)| n == 0 || n.unsigned_abs() > loot::COUNT_MAX as u32) {
                return Verdict::Drop(Reason::Bounds);
            }
            if ctx.forms.is_some_and(|f| moves.iter().any(|&(base, _)| !f.item(base))) {
                return rule(why::LOOT_ITEM);
            }
            Verdict::Accept
        }
        Loot::Stock { .. } | Loot::Result { .. } | Loot::Delta { .. } | Loot::Refused { .. } => Verdict::Drop(Reason::HostOnly),
    }
}

/// A guest's explosion: the position finite, and within [`BLAST_REACH`] of the guest's feet by
/// its last accepted state, and the form not 0 (module notes).
pub fn check_blast(ctx: &Ctx, b: &Blast) -> Verdict {
    if b.explosion == 0 || !finite(&b.pos) {
        return Verdict::Drop(Reason::Bounds);
    }
    if ctx.forms.is_some_and(|f| !f.explosion(b.explosion)) {
        return rule(why::BLAST_FORM);
    }
    let Some(last) = ctx.last else { return rule(why::NO_STATE) };
    if distance(b.pos, last.feet) > BLAST_REACH {
        return rule(why::BLAST_REACH);
    }
    Verdict::Accept
}

/// A guest's impact: the position finite and within [`BLAST_REACH`] of the guest's feet by its
/// last accepted state, and the form not 0 and, when the host knows its forms, an impact
/// record (module notes).
pub fn check_impact(ctx: &Ctx, i: &Impact) -> Verdict {
    if i.ipct == 0 || !finite(&i.pos) {
        return Verdict::Drop(Reason::Bounds);
    }
    if ctx.forms.is_some_and(|f| !f.impact(i.ipct)) {
        return rule(why::IMPACT_FORM);
    }
    let Some(last) = ctx.last else { return rule(why::NO_STATE) };
    if distance(i.pos, last.feet) > BLAST_REACH {
        return rule(why::IMPACT_REACH);
    }
    Verdict::Accept
}

/// A guest's mine messages (module notes).
pub fn check_trap(ctx: &Ctx, t: &Trap) -> Verdict {
    match *t {
        Trap::Skills { .. } | Trap::Disarm { .. } => Verdict::Accept,
        Trap::Lay { proj, pos, heading, .. } => {
            if proj == 0 || !finite(&pos) || !heading.is_finite() {
                return Verdict::Drop(Reason::Bounds);
            }
            let Some(last) = ctx.last else { return rule(why::NO_STATE) };
            if distance(pos, last.feet) > DROP_REACH {
                return rule(why::TRAP_REACH);
            }
            Verdict::Accept
        }
        Trap::Disarmed { .. } | Trap::Returned { .. } | Trap::Fuse { .. } => Verdict::Drop(Reason::HostOnly),
    }
}

/// A guest's effects (module notes).
pub fn check_effects(effects: &[Effect]) -> Verdict {
    match effects {
        [Effect::Sync { done: false, .. }] => Verdict::Accept,
        [_] => Verdict::Drop(Reason::HostOnly),
        _ => rule(why::EFFECTS_ONE),
    }
}

/// The item a rule judges, unpacked; a message or an item that does not parse is out of
/// bounds.
fn item<T>(subject: &Subject, unpack: impl Fn(&[u8]) -> Option<T>) -> Result<T, Verdict> {
    match subject {
        Subject::Item(b) => unpack(b).ok_or(Verdict::Drop(Reason::Bounds)),
        Subject::Msg(_) => Err(Verdict::Drop(Reason::Bounds)),
    }
}

/// [`check_hit`] on [`Kind::Hit`].
pub struct HitRule;

impl Rule for HitRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match subject {
            Subject::Msg(Msg::Hit { hit, .. }) => check_hit(ctx, hit),
            _ => Verdict::Drop(Reason::Bounds),
        }
    }
}

/// A revive's `by` is its sender, on [`Kind::Revive`].
pub struct ReviveRule;

impl Rule for ReviveRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match subject {
            Subject::Msg(Msg::Revive { by, .. }) if ctx.from_id == Some(*by) => Verdict::Accept,
            Subject::Msg(Msg::Revive { .. }) => rule(why::REVIVE_BY),
            _ => Verdict::Drop(Reason::Bounds),
        }
    }
}

/// A revive answer's `target` is its sender, on [`Kind::ReviveAnswer`].
pub struct ReviveAnswerRule;

impl Rule for ReviveAnswerRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match subject {
            Subject::Msg(Msg::ReviveAnswer { target, .. }) if ctx.from_id == Some(*target) => Verdict::Accept,
            Subject::Msg(Msg::ReviveAnswer { .. }) => rule(why::REVIVE_ANSWER_FOR),
            _ => Verdict::Drop(Reason::Bounds),
        }
    }
}

/// [`check_carry`] on [`kind::CARRY`] items.
pub struct CarryRule;

impl Rule for CarryRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_carry) {
            Ok(c) => check_carry(ctx, &c),
            Err(v) => v,
        }
    }
}

/// A guest's perks: a list that parses (at most [`repl::MAX_PERKS`], no form 0). The game
/// side keeps only the forms that are perks in the load order.
pub struct PerksRule;

impl Rule for PerksRule {
    fn check(&self, _: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_perks) {
            Ok(_) => Verdict::Accept,
            Err(v) => v,
        }
    }
}

/// [`check_blast`] on [`kind::BLAST`] items.
pub struct BlastRule;

impl Rule for BlastRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_blast) {
            Ok(b) => check_blast(ctx, &b),
            Err(v) => v,
        }
    }
}

/// [`check_impact`] on [`kind::IMPACT`] items.
pub struct ImpactRule;

impl Rule for ImpactRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_impact) {
            Ok(i) => check_impact(ctx, &i),
            Err(v) => v,
        }
    }
}

/// [`check_trap`] on [`kind::TRAP`] items.
pub struct TrapRule;

impl Rule for TrapRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_trap) {
            Ok(t) => check_trap(ctx, &t),
            Err(v) => v,
        }
    }
}

/// [`check_loose`] on [`kind::LOOSE`] items.
pub struct LooseRule;

impl Rule for LooseRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_loose) {
            Ok(l) => check_loose(ctx, &l),
            Err(v) => v,
        }
    }
}

/// [`check_loot`] on [`kind::LOOT`] items.
pub struct LootRule;

impl Rule for LootRule {
    fn check(&self, ctx: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, loot::unpack_loot) {
            Ok(l) => check_loot(ctx, &l),
            Err(v) => v,
        }
    }
}

/// [`check_effects`] on [`kind::EFFECTS`] items.
pub struct EffectsRule;

impl Rule for EffectsRule {
    fn check(&self, _: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_effects) {
            Ok(e) => check_effects(&e),
            Err(v) => v,
        }
    }
}

/// At most [`DIGEST_REFS_MAX`] references, on [`kind::DIGEST`] items.
pub struct DigestRule;

impl Rule for DigestRule {
    fn check(&self, _: &Ctx, subject: &Subject) -> Verdict {
        match item(subject, repl::unpack_digest) {
            Err(v) => v,
            Ok(d) if d.refs.len() > DIGEST_REFS_MAX => rule(why::DIGEST_REFS),
            Ok(_) => Verdict::Accept,
        }
    }
}

/// An item kind only the host sends.
pub struct HostOnlyItem;

impl Rule for HostOnlyItem {
    fn check(&self, _: &Ctx, _: &Subject) -> Verdict {
        Verdict::Drop(Reason::HostOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repl::ItemData;
    use crate::guard::{FormCheck, Guard};
    use crate::net::{HitAt, LimbView, Place, PlayerState};
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Instant;

    const GUN: u32 = 0x0E37;
    const KNIFE: u32 = 0x0E38;
    const BAD: u32 = 0x0BAD;

    struct Forms;

    impl FormCheck for Forms {
        fn carriable(&self, form: u32) -> bool {
            form == GUN || form == KNIFE
        }
        fn wearable(&self, _: u32) -> bool {
            true
        }
        fn furniture(&self, _: u32) -> bool {
            true
        }
        fn item(&self, form: u32) -> bool {
            form != BAD
        }
        /// A gun has mod slots 1 and 2 only; a knife none.
        fn item_data(&self, form: u32, data: &ItemData) -> bool {
            let slots = match form {
                GUN => 0b011,
                _ => 0,
            };
            data.mods & !slots == 0
        }
        fn explosion(&self, form: u32) -> bool {
            form != BAD
        }
        fn impact(&self, form: u32) -> bool {
            form != BAD
        }
        fn ammo(&self, form: u32) -> bool {
            form != BAD
        }
    }

    fn last(weapon: u32, at: Instant) -> LastState {
        LastState { place: Place::Exterior(0xDA726), feet: [0.0, 0.0, 100.0], weapon, weapon_before: None, at }
    }

    fn ctx<'a>(kind: Kind, last: Option<LastState>, now: Instant, forms: Option<&'a dyn FormCheck>) -> Ctx<'a> {
        Ctx { from_id: Some(1), kind, now, last, forms }
    }

    fn hit() -> HitView {
        HitView {
            target: 0x00AB_C104,
            dealt: 25.0,
            weapon: GUN,
            location: 1,
            critical: false,
            power: false,
            limb: Some(LimbView { condition: 25, health_percent: 50.0, damage: 10.0, points: true }),
            flags: 0,
            ammo: 0,
            blast: 0,
            poison: 0,
            at: None,
        }
    }

    fn refused(why: &'static str) -> Verdict {
        Verdict::Drop(Reason::Rule(why))
    }

    #[test]
    fn a_plausible_hit_passes() {
        let now = Instant::now();
        let c = ctx(Kind::Hit, Some(last(GUN, now)), now, Some(&Forms));
        assert_eq!(check_hit(&c, &hit()), Verdict::Accept);
        for location in [HitView::NO_PART, HitView::OBJECT, 0, HIT_PART_MAX] {
            assert_eq!(check_hit(&c, &HitView { location, ..hit() }), Verdict::Accept, "{location}");
        }
        assert_eq!(check_hit(&c, &HitView { limb: None, dealt: 0.0, ..hit() }), Verdict::Accept);
        assert_eq!(check_hit(&c, &HitView { dealt: HIT_DEALT_MAX, ..hit() }), Verdict::Accept);
        // Unarmed: weapon 0 with nothing in hand.
        let c = ctx(Kind::Hit, Some(last(0, now)), now, Some(&Forms));
        assert_eq!(check_hit(&c, &HitView { weapon: 0, ..hit() }), Verdict::Accept);
    }

    #[test]
    fn a_hits_damage_out_of_bounds_is_dropped() {
        let now = Instant::now();
        let c = ctx(Kind::Hit, Some(last(GUN, now)), now, Some(&Forms));
        for dealt in [HIT_DEALT_MAX + 1.0, 1.0e9, -1.0, -0.001, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(check_hit(&c, &HitView { dealt, ..hit() }), refused(why::HIT_DEALT), "{dealt}");
        }
    }

    #[test]
    fn a_hits_location_must_be_known() {
        let now = Instant::now();
        let c = ctx(Kind::Hit, Some(last(GUN, now)), now, Some(&Forms));
        for location in [-2, -999, -1001, HIT_PART_MAX + 1, i32::MAX, i32::MIN] {
            assert_eq!(check_hit(&c, &HitView { location, ..hit() }), refused(why::HIT_LOCATION), "{location}");
        }
    }

    #[test]
    fn a_hits_limb_must_be_in_bounds() {
        let now = Instant::now();
        let c = ctx(Kind::Hit, Some(last(GUN, now)), now, Some(&Forms));
        let limb = |health_percent: f64, damage: f64| HitView { limb: Some(LimbView { condition: 25, health_percent, damage, points: false }), ..hit() };
        for (h, d) in [(100.5, 1.0), (-1.0, 1.0), (f64::NAN, 1.0), (50.0, f64::INFINITY), (50.0, f64::NAN)] {
            assert_eq!(check_hit(&c, &limb(h, d)), refused(why::HIT_LIMB), "{h} {d}");
        }
        assert_eq!(check_hit(&c, &limb(0.0, 0.0)), Verdict::Accept);
        assert_eq!(check_hit(&c, &limb(100.0, 0.0)), Verdict::Accept);
    }

    #[test]
    fn a_hits_weapon_must_be_one_and_in_hand() {
        let now = Instant::now();
        let c = ctx(Kind::Hit, Some(last(GUN, now)), now, Some(&Forms));
        assert_eq!(check_hit(&c, &HitView { weapon: BAD, ..hit() }), refused(why::HIT_WEAPON_FORM));
        // What it names beyond its damage is what it says it is, by the host's records.
        assert_eq!(check_hit(&c, &HitView { ammo: 0x0001_5169, blast: 0x0001_540D, poison: 0x0001_5170, ..hit() }), Verdict::Accept);
        assert_eq!(check_hit(&c, &HitView { ammo: BAD, ..hit() }), refused(why::HIT_AMMO_FORM));
        assert_eq!(check_hit(&c, &HitView { blast: BAD, ..hit() }), refused(why::HIT_BLAST_FORM));
        assert_eq!(check_hit(&c, &HitView { poison: BAD, ..hit() }), refused(why::HIT_POISON_FORM));
        // Where it struck is somewhere a shot of the guest's could reach.
        let at = |point| Some(HitAt { point, dir: [0.0, 1.0, 0.0] });
        assert_eq!(check_hit(&c, &HitView { at: at([500.0, 2_000.0, 150.0]), ..hit() }), Verdict::Accept);
        assert_eq!(check_hit(&c, &HitView { at: at([BLAST_REACH * 2.0, 0.0, 0.0]), ..hit() }), refused(why::HIT_POINT));
        // A weapon, but not the one in hand; fists while holding a gun.
        assert_eq!(check_hit(&c, &HitView { weapon: KNIFE, ..hit() }), refused(why::HIT_WEAPON_HELD));
        assert_eq!(check_hit(&c, &HitView { weapon: 0, ..hit() }), refused(why::HIT_WEAPON_HELD));
        // Without the host's form check only the hand is looked at.
        let c = ctx(Kind::Hit, Some(last(BAD, now)), now, None);
        assert_eq!(check_hit(&c, &HitView { weapon: BAD, ..hit() }), Verdict::Accept);
        // No accepted state: no hits.
        let c = ctx(Kind::Hit, None, now, Some(&Forms));
        assert_eq!(check_hit(&c, &hit()), refused(why::NO_STATE));
    }

    #[test]
    fn a_hit_of_the_weapon_before_a_switch_passes_for_a_while() {
        let now = Instant::now();
        let switched = LastState { weapon_before: Some((GUN, now)), ..last(KNIFE, now) };
        let at = |t: Duration| check_hit(&ctx(Kind::Hit, Some(switched), now + t, Some(&Forms)), &hit());
        assert_eq!(at(Duration::ZERO), Verdict::Accept);
        assert_eq!(at(WEAPON_SWITCH_GRACE), Verdict::Accept);
        assert_eq!(at(WEAPON_SWITCH_GRACE + Duration::from_millis(1)), refused(why::HIT_WEAPON_HELD));
    }

    #[test]
    fn a_carry_must_be_near_the_guest() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::CARRY), Some(last(0, now)), now, None);
        let carry = |pos: [f32; 3]| Carry { reference: 0x00AB_C108, pos, rot: [0.0, 0.0, 1.0], done: false };
        assert_eq!(check_carry(&c, &carry([100.0, -50.0, 150.0])), Verdict::Accept);
        assert_eq!(check_carry(&c, &carry([CARRY_REACH - 1.0, 0.0, 100.0])), Verdict::Accept);
        assert_eq!(check_carry(&c, &carry([10_000.0, 0.0, 100.0])), refused(why::CARRY_REACH));
        assert_eq!(check_carry(&c, &carry([0.0, 0.0, 100.0 + CARRY_REACH + 1.0])), refused(why::CARRY_REACH));
        for bad in [f32::NAN, f32::INFINITY] {
            assert_eq!(check_carry(&c, &carry([bad, 0.0, 0.0])), Verdict::Drop(Reason::Bounds));
            assert_eq!(check_carry(&c, &Carry { rot: [0.0, bad, 0.0], ..carry([0.0; 3]) }), Verdict::Drop(Reason::Bounds));
        }
        assert_eq!(check_carry(&ctx(Kind::Item(kind::CARRY), None, now, None), &carry([0.0; 3])), refused(why::NO_STATE));
    }

    #[test]
    fn a_guests_mine_messages_are_its_own_and_the_hosts_answers_are_not_a_guests() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::TRAP), Some(last(0, now)), now, None);
        let lay = |pos: [f32; 3]| Trap::Lay { proj: 0x43FA, cell: 0x33, pos, heading: 0.5 };
        assert_eq!(check_trap(&c, &lay([100.0, 0.0, 100.0])), Verdict::Accept);
        assert_eq!(check_trap(&c, &lay([DROP_REACH - 1.0, 0.0, 100.0])), Verdict::Accept);
        assert_eq!(check_trap(&c, &lay([DROP_REACH + 50.0, 0.0, 100.0])), refused(why::TRAP_REACH), "thrown from far off");
        assert_eq!(check_trap(&c, &lay([f32::NAN, 0.0, 0.0])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_trap(&c, &Trap::Lay { proj: 1, cell: 0, pos: [0.0; 3], heading: f32::INFINITY }), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_trap(&c, &Trap::Lay { proj: 0, cell: 0, pos: [0.0; 3], heading: 0.0 }), Verdict::Drop(Reason::Bounds), "no projectile");
        assert_eq!(check_trap(&ctx(Kind::Item(kind::TRAP), None, now, None), &lay([0.0; 3])), refused(why::NO_STATE));
        assert_eq!(check_trap(&c, &Trap::Skills { explosives: 255, light_step: true }), Verdict::Accept, "clamped by the host's game side");
        // Only the host gives a mine back or counts a fuse down.
        assert_eq!(check_trap(&c, &Trap::Disarm { reference: 17, pick_up: true }), Verdict::Accept);
        assert_eq!(check_trap(&c, &Trap::Disarmed { reference: 17, item: 1, owner: 0 }), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_trap(&c, &Trap::Returned { item: 2 }), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_trap(&c, &Trap::Fuse { reference: 1, millis: 1000 }), Verdict::Drop(Reason::HostOnly));
    }

    fn dropped(count: i32, pos: [f32; 3]) -> Loose {
        Loose::Dropped { local: 0xFF80_0001, base: 0x00AB_C109, count, cell: 0x33, pos, rot: [0.0, 0.0, 0.5], data: ItemData::default() }
    }

    #[test]
    fn a_drop_must_be_an_item_near_the_guest() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::LOOSE), Some(last(0, now)), now, Some(&Forms));
        let near = [50.0, 50.0, 100.0];
        assert_eq!(check_loose(&c, &dropped(1, near)), Verdict::Accept);
        assert_eq!(check_loose(&c, &dropped(DROP_COUNT_MAX, near)), Verdict::Accept);
        for count in [0, -1, i32::MIN, DROP_COUNT_MAX + 1, 1_000_000] {
            assert_eq!(check_loose(&c, &dropped(count, near)), refused(why::DROP_COUNT), "{count}");
        }
        assert_eq!(check_loose(&c, &dropped(1, [5_000.0, 0.0, 100.0])), refused(why::DROP_REACH));
        assert_eq!(check_loose(&c, &dropped(1, [f32::NAN, 0.0, 0.0])), Verdict::Drop(Reason::Bounds));
        let Loose::Dropped { local, count, cell, pos, rot, .. } = dropped(1, near) else { unreachable!() };
        assert_eq!(check_loose(&c, &Loose::Dropped { local, base: BAD, count, cell, pos, rot, data: ItemData::default() }), refused(why::DROP_ITEM));
        assert_eq!(check_loose(&ctx(Kind::Item(kind::LOOSE), None, now, None), &dropped(1, near)), refused(why::NO_STATE));
        // A take is the game side's to check; Made and Refused are the host's only.
        assert_eq!(check_loose(&c, &Loose::Took { reference: 0xFF00_0042 }), Verdict::Accept);
        assert_eq!(check_loose(&c, &Loose::Made { local: 1, host: 2 }), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_loose(&c, &Loose::Refused { reference: 1, base: 2, count: 3, data: ItemData::default() }), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_loose(&c, &Loose::Granted { reference: 1 }), Verdict::Drop(Reason::HostOnly), "a guest cannot grant itself a pickup");
    }

    #[test]
    fn a_drop_carries_its_condition_and_mods_within_bounds() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::LOOSE), Some(last(0, now)), now, Some(&Forms));
        let near = [50.0, 50.0, 100.0];
        let gun = |data: ItemData| match dropped(1, near) {
            Loose::Dropped { local, count, cell, pos, rot, .. } => Loose::Dropped { local, base: GUN, count, cell, pos, rot, data },
            _ => unreachable!(),
        };
        // A damaged gun with its first mod: kept as it is.
        assert_eq!(check_loose(&c, &gun(ItemData { condition: Some(0.37), mods: 1, ..Default::default() })), Verdict::Accept);
        assert_eq!(check_loose(&c, &gun(ItemData { condition: Some(0.0), mods: 3, magazine: Some(12), owner: Some(0x14) })), Verdict::Accept);
        assert_eq!(check_loose(&c, &gun(ItemData { condition: Some(1.0), ..Default::default() })), Verdict::Accept);
        // A condition past full or below none, a mod slot there is none of, a mod this gun
        // does not have, a magazine past any clip: refused.
        for bad in [
            ItemData { condition: Some(1.01), ..Default::default() },
            ItemData { condition: Some(-0.01), ..Default::default() },
            ItemData { condition: Some(250.0), ..Default::default() },
            ItemData { mods: 8, ..Default::default() },
            ItemData { mods: 4, ..Default::default() },
            ItemData { magazine: Some(ItemData::MAGAZINE_MAX + 1), ..Default::default() },
        ] {
            assert_eq!(check_loose(&c, &gun(bad)), refused(why::DROP_DATA), "{bad:?}");
        }
        // A form with no mod slot takes none.
        let Loose::Dropped { local, count, cell, pos, rot, .. } = gun(ItemData::default()) else { unreachable!() };
        let knife = |data| Loose::Dropped { local, base: KNIFE, count, cell, pos, rot, data };
        assert_eq!(check_loose(&c, &knife(ItemData { condition: Some(0.5), ..Default::default() })), Verdict::Accept);
        assert_eq!(check_loose(&c, &knife(ItemData { mods: 1, ..Default::default() })), refused(why::DROP_DATA));
        // The same through the guard, on the wire.
        let mut g = guard(0, now);
        let wire = |data| repl::pack_loose(&gun(data));
        assert_eq!(g.admit_item(1, &wire(ItemData { condition: Some(0.5), ..Default::default() }), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &wire(ItemData { condition: Some(7.0), ..Default::default() }), now), refused(why::DROP_DATA));
        // A condition that is not a number does not parse.
        assert_eq!(g.admit_item(1, &wire(ItemData { condition: Some(f32::NAN), ..Default::default() }), now), Verdict::Drop(Reason::Bounds));
    }

    #[test]
    fn a_guests_perks_are_a_list_that_parses() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::PERKS), Some(last(0, now)), now, None);
        let check = |item: Vec<u8>| PerksRule.check(&c, &Subject::Item(&item));
        assert_eq!(check(repl::pack_perks(&[0x000E_D568, 0x0001_5A2C])), Verdict::Accept);
        assert_eq!(check(repl::pack_perks(&[])), Verdict::Accept);
        assert_eq!(check(repl::pack_perks(&[0x10, 0])), Verdict::Drop(Reason::Bounds));
        let mut long = repl::pack_perks(&[0x10]);
        long.push(7);
        assert_eq!(check(long), Verdict::Drop(Reason::Bounds));
        let mut many = vec![kind::PERKS];
        many.extend_from_slice(&((repl::MAX_PERKS + 1) as u16).to_le_bytes());
        many.extend(std::iter::repeat_n(1u8, 4 * (repl::MAX_PERKS + 1)));
        assert_eq!(check(many), Verdict::Drop(Reason::Bounds));
    }

    #[test]
    fn a_guest_sends_only_the_syncing_ask() {
        assert_eq!(check_effects(&[Effect::Sync { serial: 1, done: false }]), Verdict::Accept);
        assert_eq!(check_effects(&[Effect::Sync { serial: 1, done: true }]), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_effects(&[Effect::Games { extra: true }]), Verdict::Drop(Reason::HostOnly), "a guest cannot switch the party's extra games on");
        assert_eq!(check_effects(&[Effect::Rules { friendly_fire: true }]), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_effects(&[Effect::HitCompanion { actor: 0, last: true }]), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_effects(&[Effect::Lobby { rows: vec![("friendly-fire".into(), "1".into())] }]), Verdict::Drop(Reason::HostOnly), "a guest cannot set the party's lobby settings");
        assert_eq!(check_effects(&[Effect::Standing { shared: true, reps: vec![(0x0011_E662, [0.0, 0.0])] }]), Verdict::Drop(Reason::HostOnly), "a guest cannot set the party's faction standing");
        assert_eq!(check_effects(&[Effect::Summon { interior: 1, world: 0, pos: [0.0; 3], yaw: 0.0 }]), Verdict::Drop(Reason::HostOnly));
        // What a host's script shows or plays for one player alone is the host's to send.
        assert_eq!(check_effects(&[Effect::Shown { message: 0x0017_4AC6 }]), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_effects(&[Effect::Heard { sound: 0x0016_1FC6, system: false }]), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check_effects(&[]), refused(why::EFFECTS_ONE));
        assert_eq!(check_effects(&[Effect::Sync { serial: 1, done: false }, Effect::Sync { serial: 2, done: false }]), refused(why::EFFECTS_ONE));
    }

    #[test]
    fn an_impact_is_checked_as_a_blast_is() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::IMPACT), Some(last(0, now)), now, Some(&Forms));
        let at = |pos| Impact { ipct: 0x0001_540D, pos, normal: [0.0, 0.0, 1.0], actor: 0, flags: 0 };
        assert_eq!(check_impact(&c, &at([500.0, 0.0, 100.0])), Verdict::Accept);
        assert_eq!(check_impact(&c, &at([50_000.0, 0.0, 100.0])), refused(why::IMPACT_REACH));
        assert_eq!(check_impact(&c, &Impact { ipct: BAD, ..at([0.0; 3]) }), refused(why::IMPACT_FORM));
        assert_eq!(check_impact(&c, &Impact { ipct: 0, ..at([0.0; 3]) }), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_impact(&c, &at([f32::INFINITY, 0.0, 0.0])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_impact(&ctx(Kind::Item(kind::IMPACT), None, now, None), &at([0.0; 3])), refused(why::NO_STATE));
    }

    #[test]
    fn a_guests_blast_goes_off_near_it() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::BLAST), Some(last(0, now)), now, Some(&Forms));
        let at = |pos| Blast { explosion: 0x0001_540D, pos, look: Blast::OWN };
        assert_eq!(check_blast(&c, &at([500.0, 0.0, 100.0])), Verdict::Accept);
        assert_eq!(check_blast(&c, &at([50_000.0, 0.0, 100.0])), refused(why::BLAST_REACH));
        assert_eq!(check_blast(&c, &at([20_000.0, 0.0, 100.0])), Verdict::Accept, "a long rocket flight is no one's fault");
        assert_eq!(check_blast(&c, &Blast { explosion: BAD, ..at([0.0; 3]) }), refused(why::BLAST_FORM));
        assert_eq!(check_blast(&c, &at([f32::INFINITY, 0.0, 0.0])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_blast(&c, &Blast { explosion: 0, ..at([0.0; 3]) }), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_blast(&ctx(Kind::Item(kind::BLAST), None, now, None), &at([0.0; 3])), refused(why::NO_STATE));
    }

    #[test]
    fn a_guests_shared_loot_is_opens_closes_and_requests_of_items() {
        let now = Instant::now();
        let c = ctx(Kind::Item(kind::LOOT), None, now, Some(&Forms));
        let req = |moves: Vec<(u32, i32)>| Loot::Request { reference: 0x0010_4C10, moves };
        assert_eq!(check_loot(&c, &Loot::Open { reference: 0x0010_4C10 }), Verdict::Accept);
        assert_eq!(check_loot(&c, &Loot::Close { reference: 0x0010_4C10 }), Verdict::Accept);
        assert_eq!(check_loot(&c, &Loot::Open { reference: 0 }), refused(why::LOOT_REFERENCE));
        assert_eq!(check_loot(&c, &req(vec![(0xF, -50), (0x1_5169, 3)])), Verdict::Accept);
        assert_eq!(check_loot(&c, &req(vec![(0xF, -50), (BAD, 1)])), refused(why::LOOT_ITEM), "an unknown form is refused");
        assert_eq!(check_loot(&c, &req(vec![])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_loot(&c, &req(vec![(0xF, 0)])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_loot(&c, &req(vec![(0xF, loot::COUNT_MAX + 1)])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_loot(&c, &req(vec![(0xF, i32::MIN)])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_loot(&c, &req(vec![(0xF, 1); loot::MOVES_MAX + 1])), Verdict::Drop(Reason::Bounds));
        assert_eq!(check_loot(&c, &Loot::Request { reference: 0, moves: vec![(0xF, 1)] }), refused(why::LOOT_REFERENCE));
        // The host's own messages are not a guest's to send.
        for host_only in [
            Loot::Stock { reference: 1, last: true, items: vec![(0xF, 100)] },
            Loot::Result { reference: 1, moves: vec![(0xF, -1, -1)] },
            Loot::Delta { reference: 1, moves: vec![(0xF, 1)] },
            Loot::Refused { reference: 1 },
        ] {
            assert_eq!(check_loot(&c, &host_only), Verdict::Drop(Reason::HostOnly), "{host_only:?}");
        }
    }

    // ---- through the guard -------------------------------------------------------

    fn addr() -> SocketAddr {
        SocketAddr::from(([10, 0, 0, 1], 5000))
    }

    /// A guard with the world's rules and the host's forms, guest 1 standing at the
    /// origin holding `weapon`.
    fn guard(weapon: u32, now: Instant) -> Guard {
        let mut g = Guard::new(Some(Arc::new(Forms)));
        add_world_rules(&mut |k, r| g.add_rule(k, r));
        let mut s = PlayerState::at(Place::Exterior(0xDA726), [0.0, 0.0, 100.0], 0.0);
        s.weapon = weapon;
        assert_eq!(g.check(addr(), Some(1), &mut Msg::State { id: 1, seq: 1, state: s }, now), Verdict::Accept);
        g
    }

    #[test]
    fn the_world_rules_judge_through_the_guard() {
        let now = Instant::now();
        let mut g = guard(GUN, now);
        let msg = |h: HitView| Msg::Hit { id: 1, by: 0, hit: h };
        assert_eq!(g.check(addr(), Some(1), &mut msg(hit()), now), Verdict::Accept);
        // An over-cap hit is dropped, counted and held against the guest.
        assert_eq!(g.check(addr(), Some(1), &mut msg(HitView { dealt: 1.0e6, ..hit() }), now), refused(why::HIT_DEALT));
        assert_eq!(g.check(addr(), Some(1), &mut msg(HitView { weapon: KNIFE, ..hit() }), now), refused(why::HIT_WEAPON_HELD));
        assert!(g.stats().dropped.contains(&(Kind::Hit, Reason::Rule(why::HIT_DEALT), 1)));
        assert_eq!(g.bad(1), 2);
        // A switch of weapon in a later state: the gun still lands for a while.
        let mut s = PlayerState::at(Place::Exterior(0xDA726), [1.0, 0.0, 100.0], 0.0);
        s.weapon = KNIFE;
        let later = now + Duration::from_millis(50);
        assert_eq!(g.check(addr(), Some(1), &mut Msg::State { id: 1, seq: 2, state: s }, later), Verdict::Accept);
        assert_eq!(g.check(addr(), Some(1), &mut msg(hit()), later), Verdict::Accept);
        assert_eq!(g.check(addr(), Some(1), &mut msg(HitView { weapon: KNIFE, ..hit() }), later), Verdict::Accept);
        let much_later = later + WEAPON_SWITCH_GRACE + Duration::from_secs(1);
        assert_eq!(g.check(addr(), Some(1), &mut msg(hit()), much_later), refused(why::HIT_WEAPON_HELD));
    }

    #[test]
    fn a_revive_must_name_its_sender() {
        let now = Instant::now();
        let mut g = guard(0, now);
        assert_eq!(g.check(addr(), Some(1), &mut Msg::Revive { target: 0, by: 1, perks: 0 }, now), Verdict::Accept);
        assert_eq!(g.check(addr(), Some(1), &mut Msg::Revive { target: 0, by: 2, perks: 0 }, now), refused(why::REVIVE_BY));
        assert_eq!(g.check(addr(), Some(1), &mut Msg::Revive { target: 2, by: 0, perks: 0 }, now), refused(why::REVIVE_BY));
    }

    #[test]
    fn a_revive_answer_must_come_from_its_target() {
        let now = Instant::now();
        let mut g = guard(0, now);
        assert_eq!(g.check(addr(), Some(1), &mut Msg::ReviveAnswer { target: 1, by: 0, answer: 0 }, now), Verdict::Accept);
        assert_eq!(g.check(addr(), Some(1), &mut Msg::ReviveAnswer { target: 2, by: 0, answer: 0 }, now), refused(why::REVIVE_ANSWER_FOR));
    }

    #[test]
    fn unlocks_and_doors_are_held_to_their_rate() {
        let now = Instant::now();
        let mut g = guard(0, now);
        let unlock = crate::guard::default_rate(Kind::Unlock).unwrap();
        let passed = (0..1000).filter(|_| g.check(addr(), Some(1), &mut Msg::Unlock { reference: 7, terminal: false }, now) == Verdict::Accept).count();
        assert_eq!(passed, unlock.burst as usize);
        let door = crate::guard::default_rate(Kind::Door).unwrap();
        let passed = (0..1000).filter(|_| g.check(addr(), Some(1), &mut Msg::Door { reference: 7, open: true }, now) == Verdict::Accept).count();
        assert_eq!(passed, door.burst as usize);
        // The rate is not held against the guest.
        assert_eq!(g.bad(1), 0);
    }

    #[test]
    fn items_far_or_broken_are_dropped() {
        let now = Instant::now();
        let mut g = guard(0, now);
        let carry = |pos: [f32; 3]| repl::pack_carry(&Carry { reference: 0x00AB_C108, pos, rot: [0.0; 3], done: false });
        assert_eq!(g.admit_item(1, &carry([10.0, 0.0, 100.0]), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &carry([10_000.0, 0.0, 100.0]), now), refused(why::CARRY_REACH));
        // A NaN does not parse: out of bounds.
        assert_eq!(g.admit_item(1, &carry([f32::NAN, 0.0, 100.0]), now), Verdict::Drop(Reason::Bounds));
        assert_eq!(g.admit_item(1, &repl::pack_loose(&dropped(0, [0.0; 3])), now), refused(why::DROP_COUNT));
        assert_eq!(g.admit_item(1, &repl::pack_loose(&dropped(-3, [0.0; 3])), now), refused(why::DROP_COUNT));
        assert_eq!(g.admit_item(1, &repl::pack_loose(&dropped(1_000_000, [0.0; 3])), now), refused(why::DROP_COUNT));
        assert_eq!(g.admit_item(1, &repl::pack_loose(&dropped(1, [0.0, f32::NAN, 0.0])), now), Verdict::Drop(Reason::Bounds));
        assert_eq!(g.admit_item(1, &repl::pack_loose(&dropped(5, [0.0, 0.0, 50.0])), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &repl::pack_loose(&Loose::Made { local: 1, host: 2 }), now), Verdict::Drop(Reason::HostOnly));
        // Digests: at most DIGEST_REFS_MAX references.
        let digest = |n: usize| [vec![kind::DIGEST], (0..n as u32).flat_map(|i| [i.to_le_bytes(), 7u32.to_le_bytes()]).flatten().collect()].concat();
        assert_eq!(g.admit_item(1, &digest(DIGEST_REFS_MAX), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &digest(DIGEST_REFS_MAX + 1), now), refused(why::DIGEST_REFS));
        assert_eq!(g.admit_item(1, &[kind::DIGEST, 1, 2, 3], now), Verdict::Drop(Reason::Bounds));
        // Changes are the host's.
        let change = repl::pack_changes(&[repl::Change { reference: 1, value: repl::Value::Open(true) }], 1100).remove(0);
        assert_eq!(g.admit_item(1, &change, now), Verdict::Drop(Reason::HostOnly));
    }

    #[test]
    fn shared_loot_items_go_through_the_guard() {
        let now = Instant::now();
        let mut g = guard(0, now);
        let item = |l: Loot| loot::pack_loot(&l);
        assert_eq!(g.admit_item(1, &item(Loot::Open { reference: 0x10 }), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &item(Loot::Request { reference: 0x10, moves: vec![(0xF, -2)] }), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &item(Loot::Request { reference: 0x10, moves: vec![(BAD, -2)] }), now), refused(why::LOOT_ITEM));
        assert_eq!(g.admit_item(1, &item(Loot::Delta { reference: 0x10, moves: vec![(0xF, 2)] }), now), Verdict::Drop(Reason::HostOnly));
        // Bytes that are not a message: out of bounds. A burst past the rate is dropped.
        assert_eq!(g.admit_item(1, &[kind::LOOT, 4, 1, 0, 0, 0, 200, 0, 0, 0], now), Verdict::Drop(Reason::Bounds));
        let rate = crate::guard::default_rate(Kind::Item(kind::LOOT)).unwrap();
        let passed = (0..1000).filter(|_| g.admit_item(1, &item(Loot::Open { reference: 0x10 }), now) == Verdict::Accept).count();
        assert!(passed <= rate.burst as usize, "{passed}");
    }

    #[test]
    fn a_second_syncing_ask_inside_its_cooldown_is_dropped() {
        let now = Instant::now();
        let mut g = guard(0, now);
        let ask = |serial: u32| repl::pack_effects(&[Effect::Sync { serial, done: false }], 1100).remove(0);
        assert_eq!(g.admit_item(1, &ask(1), now), Verdict::Accept);
        assert_eq!(g.admit_item(1, &ask(2), now + Duration::from_secs(4)), Verdict::Drop(Reason::Rate));
        assert_eq!(g.admit_item(1, &ask(3), now + Duration::from_secs(10)), Verdict::Accept);
        // Any other effect from a guest is the host's only.
        let rules = repl::pack_effects(&[Effect::Rules { friendly_fire: true }], 1100).remove(0);
        assert_eq!(g.admit_item(1, &rules, now + Duration::from_secs(20)), Verdict::Drop(Reason::HostOnly));
        // A guest that says Hello again (its game started again) may ask at once.
        assert_eq!(g.admit_item(1, &ask(4), now + Duration::from_secs(30)), Verdict::Accept);
        g.forget(1);
        assert_eq!(g.admit_item(1, &ask(1), now + Duration::from_secs(31)), Verdict::Accept);
        // Another guest has its own.
        assert_eq!(g.admit_item(2, &ask(1), now + Duration::from_secs(31)), Verdict::Accept);
    }

    // ---- through the session -----------------------------------------------------

    /// Over the in-memory transport: a guest's carry far away and a second syncing ask
    /// never reach the host's game; the near carry and the first ask do.
    #[test]
    fn the_host_session_drops_what_the_world_rules_refuse() {
        use crate::net::{Event, Session};
        use crate::seam::memory::pair;
        use crate::seam::SharedSecret;
        let (h, g) = pair(SocketAddr::from(([10, 0, 0, 1], 1)), SocketAddr::from(([10, 0, 0, 2], 2)));
        let secret = || SharedSecret::new(0x5EC2_E7AB_CDEF_0123).unwrap();
        let mut host = Session::host_on(Box::new(h), Box::new(secret()));
        add_world_rules(&mut |k, r| host.add_rule(k, r));
        let mut a = Session::join_on(Box::new(g), Box::new(secret()), &[SocketAddr::from(([10, 0, 0, 1], 1))], 0, "A", 1);
        a.set_state(PlayerState::at(Place::Exterior(0xDA726), [0.0, 0.0, 100.0], 0.0));
        let mut clock = Instant::now();
        let mut seen: Vec<Event> = Vec::new();
        let tick = |host: &mut Session, a: &mut Session, seen: &mut Vec<Event>, clock: &mut Instant| {
            *clock += Duration::from_millis(10);
            host.tick(*clock);
            a.tick(*clock);
            seen.extend(host.take_events());
            a.take_events();
        };
        // Welcomed, its state taken, and the host's stream heard (the guest's goes then).
        for _ in 0..50 {
            tick(&mut host, &mut a, &mut seen, &mut clock);
        }
        assert!(seen.iter().any(|e| matches!(e, Event::State { id: 1, .. })), "{seen:?}");
        assert!(host.send_reliable(Some(1), vec![kind::CHANGES]));
        for _ in 0..20 {
            tick(&mut host, &mut a, &mut seen, &mut clock);
        }
        let near = repl::pack_carry(&Carry { reference: 0x10, pos: [10.0, 0.0, 100.0], rot: [0.0; 3], done: false });
        let far = repl::pack_carry(&Carry { reference: 0x11, pos: [10_000.0, 0.0, 100.0], rot: [0.0; 3], done: false });
        let ask = repl::pack_effects(&[Effect::Sync { serial: 1, done: false }], 1100).remove(0);
        for item in [near.clone(), far.clone(), ask.clone(), ask.clone()] {
            assert!(a.send_reliable(None, item));
        }
        seen.clear();
        for _ in 0..50 {
            tick(&mut host, &mut a, &mut seen, &mut clock);
        }
        let items: Vec<Vec<u8>> = seen.iter().filter_map(|e| if let Event::Reliable { id: 1, item } = e { Some(item.clone()) } else { None }).collect();
        assert_eq!(items, vec![near, ask]);
        let stats = host.guard_stats();
        assert!(stats.dropped.contains(&(Kind::Item(kind::CARRY), Reason::Rule(why::CARRY_REACH), 1)), "{stats:?}");
        assert!(stats.dropped.contains(&(Kind::Item(kind::EFFECTS), Reason::Rate, 1)), "{stats:?}");
        assert_eq!(host.bad_messages(1), 1);
    }

    #[test]
    fn a_guests_lay_the_guard_drops_comes_back_for_the_game_to_give_the_mine_again() {
        use crate::net::{Event, Session};
        use crate::seam::memory::pair;
        use crate::seam::SharedSecret;
        let (h, g) = pair(SocketAddr::from(([10, 0, 0, 1], 1)), SocketAddr::from(([10, 0, 0, 2], 2)));
        let secret = || SharedSecret::new(0x5EC2_E7AB_CDEF_0123).unwrap();
        let mut host = Session::host_on(Box::new(h), Box::new(secret()));
        add_world_rules(&mut |k, r| host.add_rule(k, r));
        let mut a = Session::join_on(Box::new(g), Box::new(secret()), &[SocketAddr::from(([10, 0, 0, 1], 1))], 0, "A", 1);
        a.set_state(PlayerState::at(Place::Exterior(0xDA726), [0.0, 0.0, 100.0], 0.0));
        let mut clock = Instant::now();
        let mut seen: Vec<Event> = Vec::new();
        let mut tick = |host: &mut Session, a: &mut Session, seen: &mut Vec<Event>| {
            clock += Duration::from_millis(10);
            host.tick(clock);
            a.tick(clock);
            seen.extend(host.take_events());
            a.take_events();
        };
        for _ in 0..50 {
            tick(&mut host, &mut a, &mut seen);
        }
        assert!(host.send_reliable(Some(1), vec![kind::CHANGES]));
        for _ in 0..20 {
            tick(&mut host, &mut a, &mut seen);
        }
        let lay = |proj: u32, x: f32| repl::pack_trap(&Trap::Lay { proj, cell: 0, pos: [x, 0.0, 100.0], heading: 0.0 });
        let (near, far) = (lay(0x4300, 10.0), lay(0x4301, 10_000.0));
        for item in [near.clone(), far] {
            assert!(a.send_reliable(None, item));
        }
        seen.clear();
        for _ in 0..50 {
            tick(&mut host, &mut a, &mut seen);
        }
        let items: Vec<Vec<u8>> = seen.iter().filter_map(|e| if let Event::Reliable { id: 1, item } = e { Some(item.clone()) } else { None }).collect();
        let back = repl::pack_trap(&Trap::Returned { item: 0x4301 });
        assert_eq!(items, vec![near, back], "the lay in reach goes on; the one from too far off is told as dropped");
    }
}
