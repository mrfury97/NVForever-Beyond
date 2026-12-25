//! Actor functions: actor values, death, factions, voice, sex, race, flags.
//!
//! Actor value codes are the indices of `ActorValue` in `schemas/fnv/common.json`
//! [documented: xEdit; scripts.md §2.4]. What a value starts at (its record field or
//! formula) is `crate::actor_values`; docs/spec-notes/actor-values.md has the whole
//! model.
//!
//! A value is its base plus three pools [documented: GECK wiki ActorValue]:
//!
//! - the **base**: from the record or formula, or the number `SetActorValue` put in its
//!   place (`GetBaseActorValue` reads it);
//! - the **permanent modifier**: `ModActorValue` adds to it and `ForceActorValue` moves
//!   it so that the current value is the one asked for (`GetPermanentActorValue` reads
//!   base + this);
//! - the **damage**: `DamageActorValue` adds to it, `RestoreActorValue` takes from it and
//!   never past zero [documented: both pages; observed: Contreras' supplies restoring
//!   100 of a head condition damaged by 40 left it at 100, `L5.quest.effect_start`,
//!   layer5-captures.md §9.3 b]; combat's health and limb damage goes here;
//! - the **temporary modifier**: the Value Modifier effects with the Recover flag active
//!   on the actor (aid items, spells; `crate::aid`, docs/spec-notes/aid-items.md §3).
//!   Worn enchantments do not feed it yet (the Pip-Boy adds them itself).
//!
//! The permanent value (base + permanent modifier) of S.P.E.C.I.A.L. lives in the Layer
//! 4 world, where the carry weight rule and the menus read and write it; the override
//! and the permanent modifier of everything else, and of the attributes of actors the
//! world holds none for (creatures), live here.

use super::{base_of, none, yes, Args, Ctx};
use crate::game::Game;
use fnv_script::vm::Value;
use fnv_sim::forms::SPECIAL;
use fnv_sim::FormId;

fn special(code: u16) -> Option<&'static str> {
    (5..=11).contains(&code).then(|| SPECIAL[(code - 5) as usize])
}

/// The names of the actor value codes 0–76 ([`fnv_script::table::AV_NAMES`]).
pub use fnv_script::table::AV_NAMES;

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && *c != '_').flat_map(char::to_lowercase).collect()
}

/// An actor value code from its xEdit name (`Perception Condition`), without regard to
/// case and spaces.
pub fn av_by_name(name: &str) -> Option<u16> {
    let want = squash(name);
    AV_NAMES.iter().position(|n| squash(n) == want).map(|i| i as u16)
}

use fnv_script::table::SCRIPT_AV_NAMES;

/// An actor value code from its name: the script name (the decoder's, `encodings.json`,
/// e.g. `NightEye`, `PerceptionCondition`, else [`SCRIPT_AV_NAMES`], e.g. `PoisonResist`)
/// or the xEdit name, either without regard to case and spaces (`Nighteye`, `Night
/// Eye`), or a number.
pub fn av_code(g: &Game, name: &str) -> Result<u16, String> {
    if let Ok(n) = name.parse::<u16>() {
        return Ok(n);
    }
    let want = squash(name);
    if let Some(m) = g.data.table.enums.get("actor_value") {
        if let Some((&c, _)) = m.iter().find(|(_, n)| squash(n) == want) {
            return Ok(c);
        }
    }
    if let Some((c, _)) = SCRIPT_AV_NAMES.iter().find(|(_, n)| squash(n) == want) {
        return Ok(*c);
    }
    AV_NAMES.iter().position(|n| squash(n) == want).map(|i| i as u16).ok_or_else(|| format!("no actor value named {name:?}"))
}

/// While the host runs a guest's talk (Party mode) or a guest's companion line or command,
/// the guest's own value stands for the player's where the guest told it
/// (`crate::coop_party`, `crate::coop_companions::Traits`).
fn acting_value(g: &Game, actor: FormId, code: u16) -> Option<f64> {
    if actor != FormId::PLAYER_REF {
        return None;
    }
    g.party.stats.as_ref().or_else(|| g.coop_party.acting_stats())?.get(&code).copied()
}

/// The permanent modifier of an actor value (ModActorValue, ForceActorValue).
fn modifier(g: &Game, actor: FormId, code: u16) -> f64 {
    g.extra.get(&actor).and_then(|e| e.av_permanent.get(&code)).copied().unwrap_or(0.0)
}

/// The world's run-time value of an attribute: its permanent value, when it holds one.
fn world_special(g: &Game, actor: FormId, code: u16) -> Option<f64> {
    g.world.peek(actor)?.actor_values.get(special(code)?).map(|v| *v as f64)
}

/// The base value: SetActorValue's number, else the record's or the formula's.
fn base(g: &mut Game, actor: FormId, code: u16) -> Result<f64, String> {
    match base_override(g, actor, code) {
        Some(v) => Ok(v),
        None => g.base_actor_value(actor, code),
    }
}

fn base_override(g: &Game, actor: FormId, code: u16) -> Option<f64> {
    world_special(g, actor, code)
        .map(|v| v - modifier(g, actor, code))
        .or_else(|| g.extra.get(&actor)?.actor_values.get(&code).copied())
}

pub fn inspect_actor_value_base(g: &Game, actor: FormId, code: u16) -> Result<f64, String> {
    match base_override(g, actor, code) {
        Some(v) => Ok(v),
        None => g.inspect_base_actor_value(actor, code),
    }
}

fn damage_signed(code: u16, d: f64) -> f64 {
    if crate::aid::grows(code) { d } else { -d }
}

pub fn inspect_actor_value(g: &Game, actor: FormId, code: u16) -> Result<f64, String> {
    if let Some(v) = acting_value(g, actor, code) {
        return Ok(v);
    }
    if actor == FormId::PLAYER_REF && code == crate::actor_values::XP {
        return Ok(g.player.xp);
    }
    let raw = inspect_actor_value_base(g, actor, code)? + modifier(g, actor, code)
        + temporary(g, actor, code) + damage_signed(code, damage(g, actor, code));
    Ok(g.fold_codemod_av_layers(actor, code, raw))
}

/// The permanent value of an actor value (GetPermanentActorValue): base plus permanent
/// modifier.
pub(crate) fn permanent_value(g: &mut Game, actor: FormId, code: u16) -> Result<f64, String> {
    permanent(g, actor, code)
}

/// The permanent value: the base plus the permanent modifier.
fn permanent(g: &mut Game, actor: FormId, code: u16) -> Result<f64, String> {
    if let Some(v) = acting_value(g, actor, code) {
        return Ok(v);
    }
    Ok(base(g, actor, code)? + modifier(g, actor, code))
}

/// The permanent value of an actor value, 0 when it cannot be read.
pub(crate) fn actor_value_base(g: &mut Game, actor: FormId, code: u16) -> f64 {
    permanent(g, actor, code).unwrap_or(0.0)
}

pub(crate) fn inspect_permanent_actor_value(g: &Game, actor: FormId, code: u16) -> f64 {
    if let Some(v) = acting_value(g, actor, code) {
        return v;
    }
    inspect_actor_value_base(g, actor, code).map(|v| v + modifier(g, actor, code)).unwrap_or(0.0)
}

/// Add `d` to an actor value's damage part (as DamageActorValue).
pub fn add_damage(g: &mut Game, actor: FormId, code: u16, d: f64) {
    let total = damage(g, actor, code) + d.max(0.0);
    set_damage(g, actor, code, total);
    if code == crate::actor_values::FATIGUE && d > 0.0 {
        g.fatigue_changed(actor);
    }
}

/// The damage an actor value has taken (0 or more).
pub fn damage(g: &Game, actor: FormId, code: u16) -> f64 {
    g.extra.get(&actor).and_then(|e| e.av_damage.get(&code)).copied().unwrap_or(0.0)
}

/// A change of one of `actor`'s values, with JohnnyGuitar's actor value change
/// handlers told of it: every change of one of the player's values, whatever made it
/// (a script, an aid item's effect, a hit), and never another actor's [documented:
/// SetOnActorValueChangeEventHandler, "limited to Player's actor value changes"; the
/// derived skills, which do not dispatch it, are worked out on reading here and never
/// stored]. A change a handler itself makes is not told again [our choice: no loop].
/// ITR frenzy detection shares this write boundary so base values, permanent
/// modifiers, temporary effects and damage all use the same effective value.
fn told<R>(g: &mut Game, actor: FormId, code: u16, change: impl FnOnce(&mut Game) -> R) -> R {
    let tell_jg = actor == FormId::PLAYER_REF && !g.gaps.av_handlers.is_empty() && !g.gaps.av_telling;
    let tell_frenzy = code == crate::actor_values::BRAIN_CONDITION
        && g.handled("itr:onfrenzy")
        && !g.frenzy_handlers_running.contains(&actor)
        && (actor == FormId::PLAYER_REF || super::base_of(g, actor).is_some_and(|base| crate::ai::is_actor_base(g.world.forms, base)));
    if !tell_jg && !tell_frenzy {
        return change(g);
    }
    let before = actor_value(g, actor, code).ok();
    let out = change(g);
    if let (Some(old), Ok(new)) = (before, actor_value(g, actor, code)) {
        // Report this change before a frenzy callback can write another value.
        if tell_jg && new != old {
            (crate::ext_calls::EXTENDER.av_event)(g, actor, code, old, new);
        }
        if tell_frenzy && old > 0.0 && new <= 0.0 {
            g.frenzy_handlers_running.insert(actor);
            g.dispatch_event("ITR:OnFrenzy", vec![fnv_script::vm::XVal::Ref(actor.0)], None);
            g.frenzy_handlers_running.remove(&actor);
        }
    }
    out
}

fn set_damage(g: &mut Game, actor: FormId, code: u16, d: f64) {
    told(g, actor, code, |g| set_damage_untold(g, actor, code, d));
}

/// God mode (`tgm`) keeps a change off the player: its Action Points are never spent and
/// its rads never rise, whatever asks (a VATS attack, a tweak's cost, the world's
/// radiation, a script's DamageActorValue or ModActorValue) [design: owner decision
/// 2026-11-15, issue #2743; an aid effect's damage is kept off in `Game::change_value`,
/// and the needs' own rise goes on, as observed there].
pub(crate) fn god_spares(g: &Game, actor: FormId, code: u16) -> bool {
    actor == FormId::PLAYER_REF && g.toggles.god_mode && matches!(code, crate::actor_values::ACTION_POINTS | crate::aid::RAD_LEVEL)
}

/// The limb conditions god mode keeps whole: Perception (head), Endurance (torso), Left
/// and Right Attack, Left and Right Mobility Condition (codes 25–30, `AV_NAMES`); Brain
/// Condition (31) is left as it is: the issue names the six body parts [design, #2792].
const GOD_KEPT_LIMBS: std::ops::RangeInclusive<u16> = 25..=30;

/// God mode (`tgm`) keeps a script from hurting the player: a DamageActorValue on its
/// Health or a limb's condition does nothing, nor does a ModActorValue or ForceActorValue
/// that would lower them (the bear traps' scripts run `DamageActorValue Health 45` and
/// a leg's condition 50 on their victim, docs/spec-notes/traps.md §3). Restoring them, and
/// SetActorValue, go on as for Action Points and rads [design, #2792: the maintainer's
/// request on #2743, 2026-11-16, "no trap may damage the player in god mode"]. Hits and
/// effects are kept off before they get here (`nvf-play` `combat::hit_player`,
/// `Game::change_value`), so this is the script functions' check only: `add_modifier` is
/// also how an effect's modifier is held and released, and a release must still lower.
pub(crate) fn god_keeps_whole(g: &Game, actor: FormId, code: u16) -> bool {
    actor == FormId::PLAYER_REF && g.toggles.god_mode && (code == crate::actor_values::HEALTH || GOD_KEPT_LIMBS.contains(&code))
}

fn set_damage_untold(g: &mut Game, actor: FormId, code: u16, d: f64) {
    // God mode: the player's Action Points are not spent and rads do not rise.
    if matches!(code, crate::actor_values::ACTION_POINTS | crate::aid::RAD_LEVEL)
        && god_spares(g, actor, code)
        && d > damage(g, actor, code)
    {
        return;
    }
    let e = g.extra.entry(actor).or_default();
    if d > 0.0 {
        e.av_damage.insert(code, d);
    } else {
        e.av_damage.remove(&code);
    }
    sync_carry(g, actor, code);
}

/// The world's carry capacity (the menus' weight line, `fnv_sim::World::encumbrance`)
/// follows the actor's current Carry Weight: its formula reads the current Strength,
/// temporary modifiers included (Buffout's +2), and Carry Weight's own modifiers add to
/// it [documented: GECK wiki GetCalculatedMaxCarryWeight, "CarryWeight … Actor Values";
/// hypothesis: the current, not the permanent, Strength; aid-items.md §12]. Called when
/// Strength or Carry Weight changes, and every frame for the player (its Get Max Carry
/// Weight perks: Hoarder + 25 [documented: GECK wiki Entry Point, "run when the actor's max
/// carry weight is calculated"], `Game::sync_perk_weights`).
pub(crate) fn sync_carry(g: &mut Game, actor: FormId, code: u16) {
    use crate::actor_values::{CARRY_WEIGHT, STRENGTH};
    if code != STRENGTH && code != CARRY_WEIGHT {
        return;
    }
    let Ok(formula) = g.world.formula_capacity(actor) else { return };
    let Ok(capacity) = actor_value(g, actor, CARRY_WEIGHT) else { return };
    let capacity = if actor == FormId::PLAYER_REF { g.entry_point(actor, crate::perks::GET_MAX_CARRY_WEIGHT, capacity).0 } else { capacity };
    g.world.set_carry_bonus(actor, capacity - formula as f64);
}

/// The temporary modifier of an actor value (active effects + non-serialized codemod effects).
pub fn temporary(g: &Game, actor: FormId, code: u16) -> f64 {
    g.extra.get(&actor).and_then(|e| e.av_temporary.get(&code)).copied().unwrap_or(0.0)
        + g.codemod_av_temporary.get(&(actor, code)).copied().unwrap_or(0.0)
}

/// Change an effect's modifier and commit its bookkeeping before notifying scripts.
pub(crate) fn change_effect_modifier(
    g: &mut Game,
    actor: FormId,
    change: crate::aid::ValueChange,
    delta: f64,
    commit: impl FnOnce(&mut Game),
) {
    told(g, actor, change.code, |g| {
        if change.permanent_pool {
            let _ = add_modifier_untold(g, actor, change.code, delta);
        } else {
            add_temporary_untold(g, actor, change.code, delta);
        }
        commit(g);
    });
}

/// Read native END before an eligible one-slot release. Positive HP is required
/// before the write, not after it (aid-endurance-release.md).
pub(crate) fn endurance_before_aid_release(g: &Game, actor: FormId) -> Option<f64> {
    use crate::actor_values::{ENDURANCE, HEALTH};
    let stats = g.stats_def(actor)?;
    if g.coop_guest
        || g.world_logic_off
        || g.as_player(actor) == FormId::PLAYER_REF
        || &stats.sig != b"NPC_"
        || stats.base_health <= 0
        || stats.attributes.is_none()
        || !g.present(actor)
        || g.is_dead(actor)
        || g.is_out_cold(actor)
        || g.is_teammate(actor)
        || essential(g, actor)
        || g.is_ghost(actor)
        || g.actor_race(actor)
            .is_some_and(|race| g.data.child_races.contains(&race))
        || damage(g, actor, ENDURANCE) != 0.0
        || damage(g, actor, HEALTH) <= 0.0
        || [HEALTH, ENDURANCE].into_iter().any(|code| {
            let key = (actor, code);
            g.codemod_av_temporary.contains_key(&key) || g.codemod_av_layers.contains_key(&key)
        })
    {
        return None;
    }
    let hp = inspect_actor_value(g, actor, HEALTH).ok()?;
    let end = inspect_actor_value(g, actor, ENDURANCE).ok()?;
    (hp.is_finite() && hp > 0.0 && end.fract() == 0.0).then_some(end)
}

/// The repair comparison pool uses natural Health, without the base override
/// (aid-endurance-release.md [hypothesis]).
pub(crate) fn aid_release_health_pool(g: &Game, actor: FormId) -> Option<f64> {
    use crate::actor_values::HEALTH;
    let permanent = modifier(g, actor, HEALTH);
    let held = g
        .extra
        .get(&actor)
        .and_then(|e| e.av_temporary.get(&HEALTH))
        .copied()
        .unwrap_or(0.0);
    if permanent < 0.0 || held < 0.0 || permanent.fract() != 0.0 || held.fract() != 0.0 {
        return None;
    }
    let pool = g.max_health(actor) + permanent + held;
    (pool.is_finite() && pool >= 1.0).then_some(pool)
}

/// Repair damage without a new healing notification, only after END actually fell.
pub(crate) fn repair_health_after_endurance_release(g: &mut Game, actor: FormId, before: f64) {
    use crate::actor_values::{ENDURANCE, HEALTH};
    if !inspect_actor_value(g, actor, ENDURANCE).is_ok_and(|end| end.fract() == 0.0 && end < before)
    {
        return;
    }
    let Some(pool) = aid_release_health_pool(g, actor) else {
        return;
    };
    let d = damage(g, actor, HEALTH);
    if d.is_finite() && d > pool {
        set_damage_untold(g, actor, HEALTH, pool - 1.0);
    }
}

/// Inside `change_effect_modifier`, after the full bonus is gone. Only repair a
/// crossing of zero, without telling handlers of an intermediate value. Use native
/// pools, not a guest's readback. The NPC fallback is a design choice (aid-items.md §3).
pub(crate) fn keep_health_on_release(g: &mut Game, actor: FormId, applied: f64) {
    use crate::actor_values::HEALTH;
    if acting_value(g, actor, HEALTH).is_some() {
        return;
    }
    let Ok(after) = underlying_current(g, actor, HEALTH) else { return };
    let before = after + applied;
    if before > 0.0 && after <= 0.0 {
        set_damage_untold(g, actor, HEALTH, damage(g, actor, HEALTH) + after - before.min(1.0));
    }
}

fn add_temporary_untold(g: &mut Game, actor: FormId, code: u16, d: f64) {
    let e = g.extra.entry(actor).or_default();
    let m = e.av_temporary.get(&code).copied().unwrap_or(0.0) + d;
    if m.abs() > 1e-9 {
        e.av_temporary.insert(code, m);
    } else {
        e.av_temporary.remove(&code);
    }
    sync_carry(g, actor, code);
}

/// Take up to `amount` (0 or more) off an actor value's damage, as RestoreActorValue.
pub fn restore(g: &mut Game, actor: FormId, code: u16, amount: f64) {
    let d = damage(g, actor, code) - amount.max(0.0);
    set_damage(g, actor, code, d);
}

/// The current value: the permanent value and the temporary modifier, minus the damage.
/// The player's XP is the experience the game keeps [observed: data3, GetActorValue XP
/// reads RewardXPExact's 5 at once].
pub fn actor_value(g: &mut Game, actor: FormId, code: u16) -> Result<f64, String> {
    current_value(g, actor, code, true)
}

/// Vanilla writes and their watchers use the native pools even while a guest changes the readback.
fn underlying_current(g: &mut Game, actor: FormId, code: u16) -> Result<f64, String> {
    current_value(g, actor, code, false)
}

fn current_value(g: &mut Game, actor: FormId, code: u16, include_codemods: bool) -> Result<f64, String> {
    if let Some(v) = acting_value(g, actor, code) {
        return Ok(v);
    }
    // A co-op guest: the host's word on a hurt actor's Health (`Game::coop_vitals`).
    if code == crate::combat::HEALTH {
        if let Some(v) = g.coop_vitals.get(&actor) {
            return Ok(f64::from(v.health));
        }
    }
    if actor == FormId::PLAYER_REF && code == crate::actor_values::XP {
        return Ok(g.player.xp);
    }
    let permanent = permanent(g, actor, code)?;
    let temp = if include_codemods {
        temporary(g, actor, code)
    } else {
        g.extra.get(&actor).and_then(|e| e.av_temporary.get(&code)).copied().unwrap_or(0.0)
    };
    let raw = permanent + temp + damage_signed(code, damage(g, actor, code));
    Ok(if include_codemods { g.fold_codemod_av_layers(actor, code, raw) } else { raw })
}

/// The current value within the range the game calculates with (S.P.E.C.I.A.L. 1–10,
/// skills 0–100), 0 when it cannot be read [documented: GECK wiki
/// GetThresholdedActorValue].
pub fn actor_value_capped(g: &mut Game, actor: FormId, code: u16) -> f64 {
    crate::actor_values::capped(code, actor_value(g, actor, code).unwrap_or(0.0))
}

/// The value's parts: base, permanent modifier, damage (as GetActorValueInfo lists them).
pub fn actor_value_parts(g: &mut Game, actor: FormId, code: u16) -> Result<[f64; 3], String> {
    Ok([base(g, actor, code)?, modifier(g, actor, code), damage(g, actor, code)])
}

/// Put `v` in the base's place (as SetActorValue). An attribute's permanent value goes
/// to the world when the world holds attributes for the actor.
fn set_base(g: &mut Game, actor: FormId, code: u16, v: f64) -> Result<(), String> {
    told(g, actor, code, |g| set_base_untold(g, actor, code, v))
}

fn set_base_untold(g: &mut Game, actor: FormId, code: u16, v: f64) -> Result<(), String> {
    if let Some(name) = special(code) {
        // Something that has no attributes takes none.
        base(g, actor, code)?;
        if g.world.set_actor_value(actor, name, (v + modifier(g, actor, code)) as f32).is_ok() {
            sync_carry(g, actor, code);
            return Ok(());
        }
    }
    g.extra.entry(actor).or_default().actor_values.insert(code, v);
    g.invalidate_aggression(actor, code);
    sync_carry(g, actor, code);
    Ok(())
}

/// Add `d` to the permanent modifier (as ModActorValue).
pub(crate) fn add_modifier(g: &mut Game, actor: FormId, code: u16, d: f64) -> Result<(), String> {
    told(g, actor, code, |g| add_modifier_untold(g, actor, code, d))
}

fn add_modifier_untold(g: &mut Game, actor: FormId, code: u16, d: f64) -> Result<(), String> {
    // God mode: the player's rads do not rise ([`god_spares`]).
    if code == crate::aid::RAD_LEVEL && d > 0.0 && god_spares(g, actor, code) {
        return Ok(());
    }
    let before = permanent(g, actor, code)?;
    let e = g.extra.entry(actor).or_default();
    let m = e.av_permanent.get(&code).copied().unwrap_or(0.0) + d;
    if m != 0.0 {
        e.av_permanent.insert(code, m);
    } else {
        e.av_permanent.remove(&code);
    }
    if let Some(name) = special(code) {
        // The world's number is the permanent value; without one the base stays the
        // record's and the modifier is added on reading.
        let _ = g.world.set_actor_value(actor, name, (before + d) as f32);
    }
    sync_carry(g, actor, code);
    Ok(())
}

/// Move the base by `d`, leaving the modifier and the damage alone.
pub fn shift_base(g: &mut Game, actor: FormId, code: u16, d: f64) -> Result<(), String> {
    // God mode: the player's rads do not rise ([`god_spares`]): the world's radiation,
    // irradiated water, food and drink and a script's DamageActorValue all come here.
    if code == crate::aid::RAD_LEVEL && d > 0.0 && god_spares(g, actor, code) {
        return Ok(());
    }
    let v = base(g, actor, code)? + d;
    set_base(g, actor, code, v)
}

/// Make the current value exactly `v` with no modifier and no damage (for growing meters
/// such as rads and Hardcore needs, `v` sits in the damage pool with `base` at 0, matching
/// vanilla save AV3 state).
pub fn set_current(g: &mut Game, actor: FormId, code: u16, v: f64) -> Result<(), String> {
    if let Some(e) = g.extra.get_mut(&actor) {
        e.av_permanent.remove(&code);
    }
    if crate::aid::grows(code) {
        set_base(g, actor, code, 0.0)?;
        set_damage(g, actor, code, v.max(0.0));
        return Ok(());
    }
    set_damage(g, actor, code, 0.0);
    set_base(g, actor, code, v)
}

pub fn get_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    // Authored abilities and worn enchantments are in the modifiers (`crate::abilities`).
    g.sync_actor_effects(r);
    Ok(Value::Num(actor_value(g, r, a.code(0)?)?))
}

/// `GetBaseActorValue`: the base value, without the modifiers and the damage
/// [documented: GECK wiki ActorValue, GetBaseActorValue].
pub fn get_base_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(Value::Num(base(g, r, a.code(0)?)?))
}

/// `GetPermanentActorValue`: the base value plus the permanent modifier [documented:
/// GECK wiki ActorValue, "the combined base value + the permanent modifier"].
pub fn get_permanent_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.sync_actor_effects(r);
    Ok(Value::Num(permanent(g, r, a.code(0)?)?))
}

/// `SetActorValue`: the base value becomes the given number; the modifiers and the
/// damage stay [documented: GECK wiki ActorValue, "this base value can be overridden by
/// the SetActorValue command"].
pub fn set_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let code = a.code(0)?;
    if crate::actor_values::SKILLS.contains(&code) && crate::revision::keeps(ctx, r, || format!("the skill {} (points spent stay)", AV_NAMES[code as usize])) {
        return none();
    }
    if crate::actor_values::SPECIALS.contains(&code) && crate::revision::keeps(ctx, r, || format!("the attribute {} (points are moved on the attributes page)", AV_NAMES[code as usize])) {
        return none();
    }
    // The player's skill keeps its part from the attributes: SetActorValue sets the rest
    // [observed: gaps6, Guns 17 (all from the attributes at level 1, untagged) reads 67
    // after SetActorValue Guns 50, and 117 after 100, GetBaseActorValue the same;
    // o26_setav 2026-11-06, nvfdoc: `player.setav repair 35` from the console and from a
    // script read 52 with Repair 17 from the attributes, issue #1575].
    let v = a.num(1)?;
    // The tag bonus stays too, the points spent go [observed: o26_setav, nvfLanius at
    // level 50, 27 from the attributes: Repair 127 read 62 after SetAV 35 and Science 127
    // read 27 after SetAV 0, Guns 142 read 92 after SetAV 50, 15 above; that the 15 is
    // Guns' tag bonus (fAVDTagSkillBonus) is a hypothesis, the save's tags were not read].
    let v = if r == FormId::PLAYER_REF && crate::actor_values::SKILLS.contains(&code) { v + g.derived_skill(r, code) + g.tag_bonus(code) } else { v };
    set_base(g, r, code, v)?;
    none()
}

/// The actor value functions with JohnnyGuitar's NPC actor value change handlers told
/// of a change: (actor, code, old value, new value). The player's handlers are told
/// where the value is written ([`told`]) [observed: data3, ModAV Luck +1 gave (11, 10,
/// 11), -1 (11, 11, 10)].
fn watched(g: &mut Game, ctx: &Ctx, a: &Args, f: fn(&mut Game, &Ctx, &Args) -> Result<Value, String>) -> Result<Value, String> {
    let target = ctx.subject().ok().zip(a.code(0).ok()).filter(|_| g.jg8_listening(crate::ext_state::nvse_jg8::Ev::NpcActorValue));
    let before = target.and_then(|(r, c)| underlying_current(g, r, c).ok());
    let out = f(g, ctx, a)?;
    if let (Some((r, c)), Some(old)) = (target, before) {
        if let Ok(new) = underlying_current(g, r, c) {
            if new != old {
                (crate::ext_calls::EXTENDER.jg8_actor_value)(g, r, c, old, new);
            }
        }
    }
    Ok(out)
}

pub fn set_actor_value_watched(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    // UnsetAV's base to go back to (`crate::nvse_jg6`).
    (crate::ext_calls::EXTENDER.note_set_av)(g, ctx, a);
    watched(g, ctx, a, set_actor_value)
}
pub fn mod_actor_value_watched(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    watched(g, ctx, a, mod_actor_value)
}
pub fn force_actor_value_watched(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    watched(g, ctx, a, force_actor_value)
}
pub fn damage_actor_value_watched(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    watched(g, ctx, a, damage_actor_value)
}
pub fn restore_actor_value_watched(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    watched(g, ctx, a, restore_actor_value)
}

/// `ForceActorValue`: the current value becomes the given number, by changing the
/// permanent modifier by the difference [documented: GECK wiki ForceActorValue, the
/// equivalent ModActorValue; ActorValue, "will alter the permanent modifier"].
pub fn force_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let code = a.code(0)?;
    let diff = a.num(1)? - underlying_current(g, r, code)?;
    // God mode: not lowering the player's Health or a limb ([`god_keeps_whole`]).
    if diff < 0.0 && god_keeps_whole(g, r, code) {
        return none();
    }
    add_modifier(g, r, code, diff)?;
    none()
}

/// `ModActorValue`: the permanent modifier changes by the amount [documented: GECK wiki
/// ActorValue, the permanent pool].
pub fn mod_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let (code, d) = (a.code(0)?, a.num(1)?);
    // God mode: not lowering the player's Health or a limb ([`god_keeps_whole`]).
    if d < 0.0 && god_keeps_whole(g, r, code) {
        return none();
    }
    add_modifier(g, r, code, d)?;
    crate::revision::note_ability_mod(g, ctx, r, code, d);
    none()
}

/// `DamageActorValue`: the damage grows by the amount [documented: catalogue summary; a
/// negative amount heals at most the damage taken, hypothesis].
///
/// Rads and Hardcore's needs grow the other way: damage raises them, restoring lowers
/// them, never below 0 [hypothesis: as their aid effects, aid-items.md §3; the Cannibal
/// perk's script restores Hunger 50 with the health it gives].
/// Take `amount` from `actor`'s Fatigue, as DamageAV Fatigue does: at 0 it is knocked
/// out (an ammo effect's Fatigue Mod, logic-fields.md §3; [`Game::damage_fatigue`]).
pub(crate) fn damage_fatigue(g: &mut Game, actor: FormId, amount: f64) {
    if amount <= 0.0 {
        return;
    }
    let code = crate::actor_values::FATIGUE;
    let d = damage(g, actor, code) + amount;
    set_damage(g, actor, code, d);
    g.fatigue_changed(actor);
}

pub fn damage_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let code = a.code(0)?;
    if crate::aid::grows(code) {
        shift_growing(g, r, code, a.num(1)?)?;
        return none();
    }
    // Negative amounts damage by their magnitude [observed 2026-11-25:
    // w6d7_01_av_four_pools_set_mod_force_dmg_rest, dmgNeg1(4.0), hp dNeg10=-5.0].
    let amount = a.num(1)?.abs();
    // God mode (`god_keeps_whole`) and JIP `ToggleImmortalMode 2` (for Health) keep
    // scripted `DamageActorValue` from hurting the player [observed: Fallout: New Vegas
    // 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, probe jip_45_immortal_mode_damageav_bypass:
    // ToggleImmortalMode 2 kept Health at 200.0 across Player.DamageAV Health 10].
    if amount > 0.0
        && (god_keeps_whole(g, r, code)
            || (r == FormId::PLAYER_REF && g.immortal_mode() == 2 && code == crate::actor_values::HEALTH))
    {
        return none();
    }
    let amount = if code == crate::actor_values::HEALTH {
        g.itr_health_damage(r, None, amount)
    } else {
        amount
    };
    let is_limb = crate::actor_values::LIMB_CONDITIONS.contains(&code);
    let limb_before = if is_limb { Some(actor_value(g, r, code)?) } else { None };
    let mut d = damage(g, r, code) + amount;
    // Limb conditions floor at 0 under DamageAV [observed 2026-11-25:
    // w6d7_07_thresholded_av_and_negative_temp_floor, limb(0.0/0.0)].
    if is_limb && amount > 0.0 {
        let cap = (permanent(g, r, code)? + temporary(g, r, code)).max(0.0);
        d = d.min(cap);
    }
    set_damage(g, r, code, d);
    // JIP's health-damage handlers see DamageAV too, with no source [documented:
    // SetOnHealthDamageEventHandler; observed: ev.amount -1, ev.source.type].
    if code == crate::actor_values::HEALTH && amount > 0.0 {
        g.jip_event("healthdamage", Some(r), vec![fnv_script::vm::XVal::Num(-amount), fnv_script::vm::XVal::Ref(0)]);
        // Out of health: dead, or knocked out (docs/spec-notes/unconscious.md §2.2).
        g.health_lowered(r);
    }
    // Out of fatigue: knocked out (docs/spec-notes/unconscious.md §2.3).
    if code == crate::actor_values::FATIGUE {
        g.fatigue_changed(r);
    }
    // A limb's condition brought to 0 cripples it, and JIP's crippled-limb handlers are
    // told as for a hit's [observed: jip_events2, `DamageAV LeftAttackCondition 200` on
    // a placed NPC fired its handler with limb 2; docs/spec-notes/jip-events.md §5].
    if let Some(before) = limb_before {
        if before > 0.0 && actor_value(g, r, code)? <= 0.0 {
            let limb = code - crate::actor_values::LIMB_CONDITIONS.start();
            g.jip_event("crippledlimb", Some(r), vec![fnv_script::vm::XVal::Num(f64::from(limb))]);
        }
    }
    none()
}

/// `RestoreActorValue`: the damage shrinks by the amount, never below zero, so the value
/// never rises past its permanent part [documented: catalogue notes; observed:
/// `L5.quest.effect_start`].
pub fn restore_actor_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let code = a.code(0)?;
    if crate::aid::grows(code) {
        shift_growing_or_base(g, r, code, -a.num(1)?.max(0.0))?;
        return none();
    }
    // Negative amounts restore by their magnitude [observed 2026-11-25:
    // w6d7_01_av_four_pools_set_mod_force_dmg_rest, restNeg2(6.0), hp rNeg5=0.0].
    let d = damage(g, r, code) - a.num(1)?.abs();
    set_damage(g, r, code, d);
    none()
}

/// Move a value that grows (rads, needs) through its damage modifier pool, never below 0
/// and leaving the base actor value untouched [observed: vanilla 1.4.0.525 A/B save pairs
/// record natural growing rads/needs meters in AV3 (`av_damage`),
/// docs/spec-notes/save-files.md].
pub(crate) fn shift_growing(g: &mut Game, r: FormId, code: u16, by: f64) -> Result<(), String> {
    if code == crate::aid::RAD_LEVEL && by > 0.0 && god_spares(g, r, code) {
        return Ok(());
    }
    let next = (damage(g, r, code) + by).max(0.0);
    set_damage(g, r, code, next);
    Ok(())
}

/// Move a growing value (rads, needs) for `RestoreActorValue` and aid/need ticks:
/// positive deltas raise the damage pool (leaving `base` at 0), while negative deltas
/// drain the damage pool first and only reduce a non-zero `base` (e.g. from `SetAV`,
/// `.fos` AV2, or older pre-fix saves) if the damage pool is already empty.
pub(crate) fn shift_growing_or_base(g: &mut Game, r: FormId, code: u16, by: f64) -> Result<(), String> {
    if by >= 0.0 {
        return shift_growing(g, r, code, by);
    }
    let cur_dmg = damage(g, r, code);
    let take_dmg = (-by).min(cur_dmg);
    if take_dmg > 0.0 {
        set_damage(g, r, code, cur_dmg - take_dmg);
    }
    let rem = (-by) - take_dmg;
    if rem > 0.0 {
        let now = actor_value(g, r, code)?;
        let drop = rem.min(now.max(0.0));
        if drop > 0.0 {
            shift_base(g, r, code, -drop)?;
        }
    }
    Ok(())
}

pub fn get_dead(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.extra.get(&r).is_some_and(|e| e.dead))
}

/// `actor.KillActor [killer] [limb] [cause]`: the actor dies at once; its OnDeath blocks
/// run when the calling script has finished [hypothesis: `Game::on_death`], and the kill counts for GetDeadCount of its base (`Game::kill`,
/// shared with combat deaths). The cause is what GetCauseofDeath then reads [documented:
/// GECK wiki KillActor, "See GetCauseofDeath for death values"]. A valid body-part index is
/// dismembered, on a dead actor too ("KillActor can be called on dead actors to dismember
/// limbs" [documented: GECK wiki KillActor notes]); the engine, which knows the actor's
/// body parts, does it (docs/spec-notes/dismemberment.md §5).
pub fn kill_actor(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    // An essential actor is knocked out "for a few seconds" instead [documented: GECK
    // wiki KillActor notes] (docs/spec-notes/unconscious.md §2.2).
    if essential(g, r) && r != FormId::PLAYER_REF {
        g.knock_out(r, crate::unconscious::Cause::Essential, a.opt_form(0));
        return none();
    }
    let killer = a.opt_form(0);
    // BodyPart::location and GECK KillActor use indices 0 (torso) through 14 (weapon).
    let limb = a.int(1).ok().filter(|location| (0..=14).contains(location) && r != FormId::PLAYER_REF);
    let cause = a.int(2).ok();
    if g.kill_scripted(r, killer, limb, cause) {
        if let Some(cause) = cause {
            g.extra.entry(r).or_default().death_cause = Some(cause);
        }
    }
    if let Some(location) = limb.filter(|_| g.is_dead(r)) {
        g.combat_requests.push(crate::combat::CombatRequest::Dismember { actor: r, location, by: killer, explode: None, dressing: g.dressing_place() });
    }
    none()
}

/// `actor.DetonatePlacedExplosives`: the actor's placed explosives that detonate (C-4)
/// go off [documented: GECK wiki Projectile, "Detonates"]. The projectiles are the
/// engine's: the request waits in `Game::combat_requests`.
pub fn detonate_placed_explosives(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.on.or(ctx.self_ref).unwrap_or(FormId::PLAYER_REF);
    g.combat_requests.push(crate::combat::CombatRequest::Detonate(r));
    none()
}

/// The body location of the actor's last hit, −1 for none [documented: catalogue notes;
/// explosions give −1].
pub fn get_hit_location(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(Value::Num(g.extra.get(&r).and_then(|e| e.last_hit).map_or(-1, |h| h.location) as f64))
}

/// 1 while the actor has a weapon out [documented: catalogue summary and notes of
/// IsWeaponOut: the value changes when the weapon is attached to the weapon node]. The
/// state is the animating side's ([`Game::set_weapon_out`]); an actor nobody reported
/// has its weapon away.
///
/// An actor the engine has not told about in the last second (not drawn: unloaded, far,
/// or just gone) reads the rule the engine draws by ([`Game::wants_weapon_out`]), as does
/// a dead one: 0 [hypothesis: a corpse holds nothing out]. [observed: Sunny Smiles at
/// rest read 0 drawn and undrawn, capture `fa_batch2_loaded_npcs`.]
pub fn is_weapon_out(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if g.is_dead(r) {
        return yes(false);
    }
    // "IsWeaponOut will always return 0 for Creatures without a weapon" [documented:
    // GECK wiki IsWeaponOut notes]; a creature's attacks alert it without drawing anything.
    if base_of(g, r).and_then(|b| g.data.sig(b)).as_ref() == Some(b"CREA") && super::items::equipped_weapon(g, r).is_none() {
        return yes(false);
    }
    // A co-op guest's shot, run as the player's: its weapon was out.
    if r == FormId::PLAYER_REF && g.shot_for_player.is_some() {
        return yes(true);
    }
    yes(g.weapon_is_out(r))
}

/// GetWeaponAnimType's value for a WEAP DNAM animation type (the record's numbering).
///
/// [documented: GECK wiki GetWeaponAnimType — the function tells 11 animation types
/// apart and has one catch-all value, several of the 13 (Fallout 3) or 14 (New Vegas)
/// record types sharing a value. The page's table itself is a template we have no copy
/// of.] The numbering here is a [hypothesis] fitted to the shipped scripts
/// (docs/spec-notes/combat-rules.md §14):
/// - the record's types in order starting at 1, the two pistol types sharing 4 and the
///   ballistic and energy rifles sharing 5, which leaves the 11 values 1–11;
/// - Thrown (New Vegas's 14th type) and anything else: the catch-all, 0.
///
/// [observed: `GetWeaponAnimType == 4` is tested together with `GetEquipped
/// NVWeapMS22Camera`, whose record type is 3, Pistol - Ballistic (1 Hand); the weapon
/// alarm scripts test `IsWeaponOut == 1 && GetWeaponAnimType != 1` (raised fists are no
/// alarm) and the tutorial's bottles `> 3 && < 9`, which is then every gun: pistols 4,
/// rifles 5, automatic rifles 6, Handle 7, Launcher 8.] Which types share a value besides
/// the pistols is the unchecked part.
pub fn weapon_anim_code(record_type: i64) -> i64 {
    match record_type {
        0..=2 => record_type + 1,
        3 | 4 => 4,
        5 | 7 => 5,
        6 => 6,
        8..=12 => record_type - 1,
        // OneHandThrown shares 9 with OneHandGrenade [observed: w6d6p3_30_get_weapon_anim_type_all_14].
        13 => 9,
        _ => 0,
    }
}

/// `actor.GetWeaponAnimType`: the animation type of the equipped weapon as
/// [`weapon_anim_code`] numbers it; an actor with no weapon equipped fights with its
/// hands, Hand to Hand, 1 [hypothesis: scripts treat `<= 1` as unarmed and `!= 1` as
/// armed].
pub fn get_weapon_anim_type(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(Value::Num(g.weapon_anim_type(r) as f64))
}

impl Game<'_> {
    /// What `GetWeaponAnimType` answers for `actor` ([`get_weapon_anim_type`]): the
    /// equipped weapon's type, else that of the weapon the animating side draws for it
    /// (`Game::set_held_weapon`: NPCs' weapons are not equipped in the inventories here).
    pub fn weapon_anim_type(&mut self, actor: FormId) -> i64 {
        let held = self.extra.get(&actor).and_then(|e| e.held_weapon);
        // A co-op guest's shot, run as the player's: its weapon.
        if let Some(w) = self.shot_for_player.filter(|w| actor == FormId::PLAYER_REF && w.0 != 0) {
            return self.data.weapon_anim_types.get(&w).copied().map_or(1, weapon_anim_code);
        }
        let record_type = super::items::equipped_weapon(self, actor).or(held).and_then(|w| self.data.weapon_anim_types.get(&w).copied());
        record_type.map_or(1, weapon_anim_code)
    }
}

/// `actor.ResurrectActor [anim]`: the actor comes back "from the dead or unconscious
/// state" [documented: GECK wiki ResurrectActor]. `anim` 0 (or none) generates a dead
/// actor again from its record, what scripts gave it gone; 1 has it stand up as it was
/// [observed: #7395's captures] (`crate::resurrect`, docs/spec-notes/resurrect.md).
pub fn resurrect_actor(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let animate = a.int(0).is_ok_and(|v| v != 0);
    g.resurrect_actor(r, animate);
    none()
}

pub fn get_dead_count(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let b = a.form(0)?;
    // A co-op guest's world reads the host's deaths (`crate::coop::HostStory`).
    if !ctx.in_condition {
        if let Some(n) = g.host_story(ctx.inst).and_then(|h| h.dead.get(&b)) {
            return Ok(Value::Num(f64::from(*n)));
        }
    }
    Ok(Value::Num(g.dead_count(b) as f64))
}

/// The factions and ranks the records give an actor: its base's `SNAM` list, or its
/// template's with the template flag "Factions" (docs/spec-notes/factions.md §2).
pub fn base_factions<'d>(g: &'d Game, r: FormId) -> &'d [(FormId, i8)] {
    base_of(g, r).and_then(|b| g.template_source(b, r, |d| d.template_factions)).map_or(&[], |(_, d)| &d.factions)
}

/// Faction rank of an actor: a run-time change, else the records' ([`base_factions`]);
/// −1 when not a member.
pub fn faction_rank(g: &Game, r: FormId, f: FormId) -> i32 {
    if let Some(&rank) = g.extra.get(&r).and_then(|e| e.factions.get(&f)) {
        return rank as i32;
    }
    // SetBaseFactionRank (session) / SetFactionRank (saved) base overrides.
    if let Some(rank) = factions_source(g, r).and_then(|s| g.base_rank_override(s, f)) {
        return rank.max(-1) as i32;
    }
    base_factions(g, r).iter().find(|(x, _)| *x == f).map(|(_, rank)| *rank as i32).unwrap_or(-1)
}

pub fn get_in_faction(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(faction_rank(g, r, a.form(0)?) >= 0)
}

pub fn get_faction_rank(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(Value::Num(faction_rank(g, r, a.form(0)?) as f64))
}

fn parse_faction_and_rank(a: &Args) -> Result<(FormId, i8), String> {
    let f = a.form(0)?;
    let rank = (a.num_or(1, 0.0) as i64).clamp(i64::from(i8::MIN), i64::from(i8::MAX)) as i8;
    Ok((f, rank))
}

/// `AddToFaction`: the actor reference joins at the rank without modifying its base
/// form [documented: `schemas/script/notes.json` `AddToFaction`, "Affects only the
/// reference, unlike SetFactionRank which affects the base form."]. Any negative rank
/// leaves `GetInFaction == 0` while preserving the signed i8 rank for `GetFactionRank`
/// (`SetFactionRank rF1 -5` reads `-5`, `GetInFaction == 0`) [observed: 2026-11-25,
/// FNV 1.4.0.525, `w6d8_27_faction_rank_bounds_mod_remove_samefaction`: `rkNeg=-5
/// inNeg=0`].
pub fn add_to_faction(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let (f, rank) = parse_faction_and_rank(a)?;
    g.extra.entry(r).or_default().factions.insert(f, rank);
    forget_factions(g, r);
    none()
}

/// `SetFactionRank`: sets the calling actor's rank in the faction on both the reference
/// (when called on a reference) and its base factions source (`FormChanges::base_faction_ranks`),
/// so later actors spawned from that base inherit the rank across saves [documented:
/// `schemas/script/notes.json` `SetFactionRank`, "The rank is written to the actor's base
/// object as well as the reference, so later actors spawned from that base already carry the
/// faction and rank."]. Propagating the base override to already-placed existing sibling
/// references is unverified against FNV [hypothesis]; applying the base override to unique
/// non-player actors as well while keeping `PlayerRef` per-reference (via `extra` precedence)
/// is a deliberate choice [design]. Any negative rank leaves `GetInFaction == 0` on the
/// reference while preserving the signed i8 rank for `GetFactionRank` [observed: 2026-11-25,
/// FNV 1.4.0.525, `w6d8_27_faction_rank_bounds_mod_remove_samefaction`: `rkNeg=-5 inNeg=0`];
/// writing `rank.max(-1)` to the saved base override (guarded on `FACT` forms) and clearing
/// any stale session `SetBaseFactionRank` entry matches `SetBaseFactionRank`'s negative-rank
/// removal while letting `SetFactionRank` override an earlier `SetBaseFactionRank` in the
/// same session [design].
pub fn set_faction_rank(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let (f, rank) = parse_faction_and_rank(a)?;
    let is_ref = base_of(g, r).is_some();
    if is_ref {
        g.extra.entry(r).or_default().factions.insert(f, rank);
    }
    if g.data.sig(f) == Some(*b"FACT") {
        if let Some(src) = resolve_factions_source(g, r) {
            g.forms.base_faction_ranks.entry(src).or_default().insert(f, rank.max(-1));
            g.other.jip11.base_ranks.remove(&(src, f));
            forget_all_factions(g);
            return none();
        }
    }
    if is_ref {
        forget_factions(g, r);
    }
    none()
}

pub fn remove_from_faction(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.extra.entry(r).or_default().factions.insert(a.form(0)?, -1);
    forget_factions(g, r);
    none()
}

/// A script changed `r`'s factions: the kept lists of them go ([`FactionKeep`]).
fn forget_factions(g: &Game, r: FormId) {
    for keep in keeps(g) {
        if let Ok(mut k) = keep.factions.write() {
            k.remove(&r);
        }
    }
    forget_relations(g);
}

/// The voice type can be given directly or as a form list of voice types.
pub fn get_is_voice_type(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let v = a.form(0)?;
    let Some(voice) = g.voice_type_of(r) else { return yes(false) };
    yes(voice == v || super::refs::list_members(g, v).contains(&voice))
}

/// The actor's sex now, SexChange's included (`crate::appearance`).
fn is_female(g: &Game, r: FormId) -> bool {
    g.actor_female(r)
}

/// Sex codes: 0 male, 1 female (scripts.md §2.4).
pub fn get_is_sex(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(is_female(g, r) == (a.code(0)? == 1))
}

pub fn get_pc_is_sex(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    yes(is_female(g, FormId::PLAYER_REF) == (a.code(0)? == 1))
}

/// `GetPCInFaction faction`: 1 if the player is a member of the faction, else 0
/// [documented: GECK wiki GetPCInFaction; `schemas/script/functions.json`, condition 132].
/// The player's side of GetInFaction, whatever the calling reference, so a condition
/// on any subject can ask about the player's factions; membership as GetInFaction
/// reads it (a negative rank is no member) [hypothesis: the same check].
pub fn get_pc_in_faction(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    yes(faction_rank(g, FormId::PLAYER_REF, a.form(0)?) >= 0)
}

/// `SexChange [sex] [resetAppearance]`: without a calling reference it changes the
/// player; without a sex it flips [documented: catalogue summary]; any actor
/// (`crate::appearance`).
pub fn sex_change(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject_or_player();
    let female = a.code(0).ok().map(|c| c == 1);
    let reset = a.int(1).is_ok_and(|v| v != 0);
    g.sex_change(r, female, reset);
    none()
}

/// `AgeRace steps`: the actor's race moves along its age links (`crate::appearance`).
pub fn age_race(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject_or_player();
    let steps = a.int(0)?;
    g.age_race(r, steps).ok_or_else(|| format!("{} has no race", g.data.name(r)))?;
    none()
}

pub fn get_is_race(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    // The character creator's choice and AgeRace stand for the record's.
    yes(g.actor_race(r) == Some(a.form(0)?))
}

/// Playable flag on the calling NPC's effective race [documented: schemas/script/functions.json;
/// <https://geckwiki.com/index.php?title=GetIsPlayableRace>].
pub fn get_is_playable_race(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let Some(npc) = ctx.subject().ok().filter(|&r| {
        r == FormId::PLAYER_REF || (r.0 != 0 && g.def_following(r, |_| false).is_some_and(|d| &d.sig == b"NPC_"))
    }) else {
        return yes(false);
    };
    let flags = g.actor_race(npc)
        .filter(|&race| g.data.sig(g.unclone(race)) == Some(*b"RACE"))
        .and_then(|race| crate::live_reads::record_value(g, race, "DATA", "flags"))
        .and_then(|flags| flags.num().ok())
        .unwrap_or(0.0) as u32;
    yes(flags & 1 != 0)
}

#[cfg(test)]
mod playable_race_tests;

/// Calling actor's walk speed in units per second [documented: schemas/script/functions.json;
/// <https://geckwiki.com/index.php?title=GetWalkSpeed>; hypothesis: docs/spec-notes/get-walk-speed.md].
pub fn get_walk_speed(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let Some(actor) = ctx.subject().ok().filter(|&r| {
        r == FormId::PLAYER_REF || (r.0 != 0 && g.def_following(r, |_| false).is_some())
    }) else {
        return Ok(Value::Num(0.0));
    };
    let base = crate::combat::setting(g, "fMoveBaseSpeed", 77.0);
    let base = if base.is_finite() { base.max(0.0) } else { 0.0 };
    let speed = base * g.move_speed_mult(actor) * g.leg_speed_mult(actor);
    Ok(Value::Num(if speed.is_finite() && speed > 0.0 { speed } else { 0.0 }))
}

#[cfg(test)]
mod walk_speed_tests;

pub fn get_is_class(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.traits_class(r) == Some(a.form(0)?))
}

/// `GetPCIsClass class`: 1 when the player's class is `class` [documented:
/// schemas/script/functions.json, condition 129, summary from the GECK wiki page
/// GetPCIsClass, "Returns 1 if the player's class matches the given class form"]. The
/// player's side of [`get_is_class`] whatever the calling reference, as GetPCIsSex and
/// GetPCInFaction (#9047); the class as GetIsClass reads it, SetClass's included.
pub fn get_pc_is_class(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    yes(g.traits_class(FormId::PLAYER_REF) == Some(a.form(0)?))
}

macro_rules! flag {
    ($set:ident, $get:ident, $field:ident) => {
        pub fn $set(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
            let r = ctx.subject()?;
            g.extra.entry(r).or_default().$field = a.num_or(0, 1.0) != 0.0;
            none()
        }
        #[allow(dead_code)]
        pub fn $get(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
            let r = ctx.subject()?;
            yes(g.extra.get(&r).is_some_and(|e| e.$field))
        }
    };
}

/// `SetGhost flag`: projectiles pass, no damage, enemies ignore it (`Game::is_ghost`).
/// SetGhost 0 also clears a base Is Ghost flag (actor-flags.md §3).
pub fn set_ghost(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let on = a.num_or(0, 1.0) != 0.0;
    let e = g.extra.entry(r).or_default();
    (e.ghost, e.ghost_off) = (on, !on);
    none()
}

/// `GetPlantedExplosive`: "Returns whether a live explosive has been planted on an
/// actor" [documented: GECK wiki GetPlantedExplosive]; true once
/// `fProjectileInventoryGrenadeFreakoutTime` has passed [documented: GECK wiki Projectile
/// notes] (`crate::pickpocket`).
pub fn get_planted_explosive(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.has_planted_explosive(r))
}

/// `GetIsGhost`: SetGhost or the base's Is Ghost flag.
pub fn get_ghost(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.is_ghost(r))
}

flag!(set_restrained, get_restrained, restrained);
flag!(set_unconscious_flag, get_unconscious, unconscious);

/// `SetUnconscious flag`. On a dead actor it brings it back first, with no get-up
/// animation [documented: GECK wiki SetUnconscious notes, "Using this on dead actors will
/// cause them to be resurrected, but will not cause them to play a "get up" animation"];
/// that it then lies unconscious under a flag of 1 is [hypothesis]. Unconscious, it
/// detects no one from this call on (`Game::forget_detected_by`). Set by the actor's own
/// OnLoad block it is noted as such (`RefExtra::unconscious_on_load`, #9541); a later 1
/// from elsewhere keeps the note, a 0 from anywhere ends it.
pub fn set_unconscious(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if g.is_dead(r) {
        g.resurrect(r, false);
    }
    let done = set_unconscious_flag(g, ctx, a)?;
    let own_onload = g.onload_of == Some(r);
    let e = g.extra.entry(r).or_default();
    e.unconscious_on_load = e.unconscious && (e.unconscious_on_load || own_onload);
    if e.unconscious {
        g.forget_detected_by(r);
    }
    Ok(done)
}
/// `actor.SetPlayerTeammate flag`: ignored on the player (`Player.SetPlayerTeammate 1`
/// leaves `GetPlayerTeammate == 0` and `GetPlayerTeammateCount == 0`) [observed:
/// 2026-11-25, FNV 1.4.0.525, `w6d8_13_teammate_count_vs_getteammates_on_death`:
/// `plrTm=0 cPlr=0`].
pub fn set_player_teammate(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if r == FormId::PLAYER_REF {
        return none();
    }
    g.extra.entry(r).or_default().teammate = a.num_or(0, 1.0) != 0.0;
    none()
}

pub fn get_player_teammate(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.has_teammate_flag(r))
}

/// 1 for an actor whose race has the Child flag (RACE DATA) [documented: catalogue
/// summary of IsChild].
pub fn is_child(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.actor_race(r).is_some_and(|race| g.data.child_races.contains(&race)))
}

/// 1 for a creature of the given type (CREA DATA type) [documented: catalogue summary];
/// 0 for NPCs.
pub fn get_is_creature_type(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let t = a.code(0)? as i64;
    // The Traits source's type (`Game::creature_type`, #7380).
    yes(g.creature_type(r) == Some(t))
}

/// Whether `r` is spared death: knocked out at zero health instead of killed (combat,
/// harmful effects, DamageActorValue, KillActor, KillAllActors, planted explosives).
/// Outside Hardcore the player's teammate is, flag or not, unless JIP's
/// ToggleTeammateKillable made it killable; in Hardcore a teammate is not, flag or not
/// (docs/spec-notes/unconscious.md §2.2a). Everyone else: [`essential_flagged`].
pub fn essential(g: &Game, r: FormId) -> bool {
    if g.is_teammate(r) {
        // "Essential flagged teammates are not essential in Hardcore (New Vegas)"
        // [documented: GECK wiki SetPlayerTeammate notes]: a companion killed in
        // Hardcore dies, flag or not.
        if teammates_unprotected(g) {
            return false;
        }
        // No hired companion carries the Essential flag and no script sets it, yet
        // their OnDeath blocks exist for Hardcore: outside it the engine keeps a
        // teammate alive [hypothesis: unconscious.md §2.2a, observer-checks.md check
        // 165]. ToggleTeammateKillable "Sets the specified teammate referance as
        // killable" [documented: GECK wiki, JIP].
        if !g.jip_flags.contains(&(r, "killable")) {
            return true;
        }
    }
    essential_flagged(g, r)
}

/// Whether the Hardcore rule that teammates are not essential holds: in Hardcore, or,
/// with the player's Hardcore Tweaks on, as their Essential Companions switch says
/// [design: docs/design/tweaks.md].
fn teammates_unprotected(g: &Game) -> bool {
    if g.tweaks.hardcore_tweaks { !g.tweaks.hardcore_essential_companions } else { g.hardcore() }
}

/// Essential by flag, what `IsActorRefEssential` reads ("Returns 1 if the calling actor is
/// flagged as essential" [documented: GECK wiki IsEssential]): the reference's own flag
/// (SetActorRefEssential) or its base's (ACBS, changed by SetEssential). The reference
/// flag cannot clear the base's [documented: catalogue notes of SetActorRefEssential].
/// A teammate in Hardcore reads 0 (the SetPlayerTeammate note, [`essential`]).
///
/// SetEssential writes the named base's own ACBS Essential bit [observed:
/// docs/spec-notes/save-files.md, NPC_ change flag bit 1], so its write is read where
/// that bit is: on the Base Data source, the template a `Use Base Data` chain ends at
/// (#7072). A child whose Base Data comes from a template reads the template's write,
/// and a write on the child itself (or on a middle link of the chain) is hidden by the
/// template as its own ACBS bit is [hypothesis: ext-last-core.md §10]. A reference
/// placed with a leveled list or a temporary clone keeps reading its placed base's
/// write as before [design]; leveled spawns are left to their own check
/// (docs/spec-notes/unconscious.md §2 rule 2, the spawned trooper).
pub fn essential_flagged(g: &Game, r: FormId) -> bool {
    if teammates_unprotected(g) && g.is_teammate(r) {
        return false;
    }
    let base = base_of(g, r);
    let source = g.base_data_source(r);
    let set_on = match (base, source) {
        (Some(b), Some((id, _))) if g.data.actors.contains_key(&b) => Some(id),
        _ => base,
    };
    let base_flag = set_on
        .and_then(|b| g.forms.essential.get(&b).copied())
        .unwrap_or_else(|| source.is_some_and(|(id, d)| g.acbs_flag(id, d, crate::actor_values::acbs::ESSENTIAL, |d| d.essential)));
    base_flag || g.extra.get(&r).and_then(|e| e.essential).unwrap_or(false)
}

/// `SetEssential base flag`: the base form's flag, for every reference [documented:
/// catalogue summary].
pub fn set_essential(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let b = a.form(0)?;
    let b = base_of(g, b).filter(|_| g.world.placed.get(b).is_some()).unwrap_or(b);
    g.forms.essential.insert(b, a.num_or(1, 1.0) != 0.0);
    none()
}

pub fn set_actor_ref_essential(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.extra.entry(r).or_default().essential = Some(a.num_or(0, 1.0) != 0.0);
    none()
}

pub fn is_essential(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    // Outside Hardcore, teammates report IsEssential = 1; in Hardcore, 0
    // [observed 2026-11-25: w6d7_41_essential_teammate_hardcore_and_ref_flag,
    // tm(flag=1,nhEss=1,nhDead=0,hcEss=0,hcDead=1)].
    yes(essential(g, r))
}

pub fn is_actor_ref_essential(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    // Kept strictly on flag-only semantics so unprobed IsActorRefEssential stays unchanged.
    yes(essential_flagged(g, r))
}

/// `actor.SetActorFullName message`: the base's name becomes the message's title, for
/// every reference [documented: catalogue notes; GECK wiki SetActorFullName: "changes
/// the name of the base object, so all instances of that NPC/creature will have a new
/// name", and it works on talking activators too]. Shown through
/// [`Game::script_name`]; saved with the rest of `Game::forms`.
pub fn set_actor_full_name(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let m = a.form(0)?;
    let b = base_of(g, r).unwrap_or(r);
    g.forms.saved_names.remove(&b);
    g.names_changed();
    g.forms.names.insert(b, m);
    none()
}

impl<'a> Game<'a> {
    /// The name `SetActorFullName` or a converted `.fos` save gave a base form
    /// (`FormChanges::saved_names`, else the title (FULL) of the message in
    /// `FormChanges::names`) [documented: GECK wiki SetActorFullName summary].
    /// `None` when no saved rename exists.
    pub fn script_name(&self, base: FormId) -> Option<&str> {
        let data: &'a crate::data::GameData = self.data;
        self.forms
            .saved_names
            .get(&base)
            .map(String::as_str)
            .or_else(|| self.forms.names.get(&base).and_then(|m| data.messages.get(m)).and_then(|d| d.title.as_deref()))
    }
}

/// 1 when the given actor killed the caller (KillActor's killer) [documented:
/// catalogue summary].
pub fn is_killer(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let k = a.form(0)?;
    yes(g.extra.get(&r).and_then(|e| e.killer) == Some(k))
}

/// The factions an actor is in now: the records' ([`base_factions`]) unless removed, and
/// those added at run time.
pub fn factions_of(g: &Game, r: FormId) -> Vec<FormId> {
    // Kept while asked again and again ([`FactionKeep`]).
    let kept = keep(g).map(|k| &k.factions);
    if let Some(f) = kept.and_then(|k| k.read().ok()?.get(&r).cloned()) {
        return f;
    }
    let out = factions_now(g, r);
    if let Some(mut k) = kept.and_then(|k| k.write().ok()) {
        k.insert(r, out.clone());
    }
    out
}

/// Each actor's factions ([`factions_of`]) and how it stands towards others by them
/// ([`faction_relation`]), kept while something asks them again and again: a detection
/// round (`Game::begin_detection_round`) and a frame of the combat AI
/// (`Game::begin_faction_frame`). They change only by script (AddToFaction, SetEnemy and
/// the like) and crimes (SetPCEnemyOfFaction's rule), which forget them
/// ([`forget_factions`], [`forget_relations`]).
///
/// Read under a shared lock: a detection round works out its pairs' hostility on several
/// threads at once (`Game::round_hostility`, #1799), and almost every ask is a read.
#[derive(Debug, Default)]
pub struct FactionKeep {
    factions: std::sync::RwLock<std::collections::HashMap<FormId, Vec<FormId>>>,
    relations: std::sync::RwLock<std::collections::HashMap<(FormId, FormId), i64>>,
}

/// The keep in use: the detection round's while one runs, else the combat AI frame's.
fn keep<'a>(g: &'a Game) -> Option<&'a FactionKeep> {
    g.detection_round.as_ref().map(|round| &round.kept).or(g.faction_frame.as_ref())
}

/// Every keep there is, for forgetting.
fn keeps<'a>(g: &'a Game) -> impl Iterator<Item = &'a FactionKeep> {
    g.detection_round.as_ref().map(|round| &round.kept).into_iter().chain(g.faction_frame.as_ref())
}

/// The actor base that supplies `r`'s factions (its template chain's "Factions" source).
fn factions_source(g: &Game, r: FormId) -> Option<FormId> {
    if g.other.jip11.base_ranks.is_empty() && g.forms.base_faction_ranks.is_empty() {
        return None;
    }
    resolve_factions_source(g, r)
}

/// Resolve the actor base that supplies `r`'s factions, whether `r` is a placed
/// reference (via `base_of` and its "Factions" template chain) or already an actor base.
fn resolve_factions_source(g: &Game, r: FormId) -> Option<FormId> {
    if let Some(b) = base_of(g, r) {
        let src = if g.data.actors.contains_key(&b) {
            g.data.base_template_source(b, |d| d.template_factions)
        } else {
            g.template_source(b, r, |d| d.template_factions).map_or(b, |(id, _)| id)
        };
        return is_actor_base(g, src).then_some(src);
    }
    is_actor_base(g, r).then(|| g.data.base_template_source(r, |d| d.template_factions))
}

/// SetBaseFactionRank or SetFactionRank changed a base: every kept faction list goes.
pub fn forget_all_factions(g: &Game) {
    for keep in keeps(g) {
        if let Ok(mut k) = keep.factions.write() {
            k.clear();
        }
    }
    forget_relations(g);
}

fn factions_now(g: &Game, r: FormId) -> Vec<FormId> {
    let mut out: Vec<FormId> = base_factions(g, r).iter().map(|f| f.0).collect();
    if let Some(s) = factions_source(g, r) {
        out.extend(g.base_rank_overrides(s).into_iter().map(|(f, _)| f));
    }
    if let Some(e) = g.extra.get(&r) {
        out.extend(e.factions.keys().copied());
    }
    // In the records' order (the NPC_/CREA SNAM list), the run-time additions after: the
    // order decides a faction enemy flag against a friendly faction
    // ([`player_enemy_of_factions`]).
    let mut seen = std::collections::HashSet::new();
    out.retain(|&f| seen.insert(f) && faction_rank(g, r, f) >= 0);
    out
}

/// The group combat reaction of faction `a` towards `b`: a run-time SetEnemy/SetAlly,
/// else FACT XNAM, else neutral (0) [documented: catalogue notes of
/// GetFactionCombatReaction: 0 neutral for unlisted pairs, 1 enemy, 2 ally, 3 friend].
pub fn reaction(g: &Game, a: FormId, b: FormId) -> i64 {
    // SetAllyTemp's and SetEnemyTemp's first (`nvse_showoff3`).
    if let Some(&v) = g.showoff.temp_reactions.get(&(a, b)) {
        return v;
    }
    if let Some(&v) = g.forms.faction_reactions.get(&a).and_then(|m| m.get(&b)) {
        return v;
    }
    g.data.faction_reactions.get(&a).and_then(|l| l.iter().find(|x| x.0 == b)).map(|x| x.1).unwrap_or(0)
}

pub fn get_faction_combat_reaction(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    Ok(Value::Num(reaction(g, a.form(0)?, a.form(1)?) as f64))
}

/// How actor `r` stands towards actor `o` by their factions (0 neutral, 1 enemy, 2 ally,
/// 3 friend) [documented: GECK wiki GetFactionRelation]. One direction: the reactions
/// of `r`'s factions towards `o`'s, which need not be those of `o`'s towards `r`'s
/// [documented: GECK wiki SetEnemy, each faction has its own reaction list;
/// docs/spec-notes/factions.md §4]. How several factions combine: a friend or an ally
/// first, then an enemy, as allies and friends "cannot attack each other under any
/// circumstances" [documented: GECK wiki GetFactionCombatReaction], so one shared
/// friendly pair keeps the peace (Vulpes Inculta, in VCaesarsLegionFaction and
/// ArmorNCRFactionNVEnemy, among the Legion, #2560); friend before ally is a
/// [hypothesis]. The player counts as an enemy of an actor in a faction the player is
/// a crime enemy of, before anything else.
pub fn faction_relation(g: &Game, r: FormId, o: FormId) -> i64 {
    // Kept while asked again and again ([`FactionKeep`]).
    let kept = keep(g).map(|k| &k.relations);
    if let Some(v) = kept.and_then(|k| k.read().ok()?.get(&(r, o)).copied()) {
        return v;
    }
    let v = factions_relation(g, &factions_of(g, r), o);
    if let Some(mut k) = kept.and_then(|k| k.write().ok()) {
        k.insert((r, o), v);
    }
    v
}

/// Factions, faction reactions or the player's faction enemies changed: the kept faction
/// relations go ([`FactionKeep`]).
pub fn forget_relations(g: &Game) {
    for keep in keeps(g) {
        if let Ok(mut k) = keep.relations.write() {
            k.clear();
        }
    }
}

/// Whether `id` (or its uncloned original) is an actor base form (`NPC_` / `CREA` / player).
pub(crate) fn is_actor_base(g: &Game, id: FormId) -> bool {
    let orig = g.unclone(id);
    orig == FormId::PLAYER_BASE || g.data.actors.contains_key(&orig)
}

/// How the factions `mine` together stand towards actor `o`, combined as
/// [`faction_relation`] does (0 neutral, 1 enemy, 2 ally, 3 friend). A media location
/// controller's conditional faction asks this of the player (docs/spec-notes/audio.md §13).
pub fn factions_relation(g: &Game, mine: &[FormId], o: FormId) -> i64 {
    factions_between(g, mine, o, &factions_of(g, o))
}

/// Whether the player is an enemy of an actor in the factions `mine` (in the actor's
/// order, [`factions_of`]) by a faction enemy flag (SetPCEnemyOfFaction, a witnessed
/// crime). The original reads it against the actor's other factions' reactions to the
/// player's (`theirs`) [observed: the Mojave Outpost captures (#6699) and probes
/// `w6d8_26_multifaction_precedence_and_disguise_override`, `w6d8p2_26_multifaction_swap_order`,
/// disguises.md §3]:
/// - another faction that is the player's **ally** keeps the peace, whatever the order;
/// - else the **first** of the actor's factions that is either flagged or the player's
///   friend decides: flagged first, an enemy; friend first, not. A disguised NCR trooper
///   (NCRFactionNV before ArmorNCRFactionNV in its record) turns on the player flagged an
///   enemy of NCRFactionNV, Ranger Ghost (ArmorNCRFactionNV first) stays a friend.
///
/// A flagged faction's own reaction does not count: a crime among the player's friends
/// stays a crime.
pub fn player_enemy_of_factions(g: &Game, mine: &[FormId], theirs: &[FormId]) -> bool {
    player_enemy_of_factions_by(g, mine, theirs, &|x, y| reaction(g, x, y))
}

/// [`player_enemy_of_factions`] with the faction reactions read by `react` (another
/// player's own disguises, `crate::coop_standing::reaction_wearing`).
pub fn player_enemy_of_factions_by(g: &Game, mine: &[FormId], theirs: &[FormId], react: &dyn Fn(FormId, FormId) -> i64) -> bool {
    let enemy_of = &g.player.enemy_of;
    if enemy_of.is_empty() || !mine.iter().any(|f| enemy_of.contains(f)) {
        return false;
    }
    let towards = |x: FormId, want: i64| theirs.iter().any(|&y| react(x, y) == want);
    if mine.iter().any(|&x| !enemy_of.contains(&x) && towards(x, 2)) {
        return false;
    }
    for &x in mine {
        if enemy_of.contains(&x) {
            return true;
        }
        if towards(x, 3) {
            return false;
        }
    }
    true
}

/// [`factions_relation`] with `o`'s factions given (`theirs`): reads no kept factions, so
/// it takes no lock (a detection round's pairs on several threads, #1799).
pub fn factions_between(g: &Game, mine: &[FormId], o: FormId, theirs: &[FormId]) -> i64 {
    factions_between_by(g, mine, o, theirs, &|x, y| reaction(g, x, y))
}

/// [`factions_between`] with the faction reactions read by `react` (another player's own
/// disguises, `crate::coop_standing::reaction_wearing`).
pub fn factions_between_by(g: &Game, mine: &[FormId], o: FormId, theirs: &[FormId], react: &dyn Fn(FormId, FormId) -> i64) -> i64 {
    if o == FormId::PLAYER_REF && player_enemy_of_factions_by(g, mine, theirs, react) {
        return 1;
    }
    // Ally (2) outranks Friend (3) when an actor has both reactions toward the target
    // [observed: 2026-11-25, FNV 1.4.0.525, w6d8_26_multifaction_precedence_and_disguise_override
    // (alFr=2) and w6d8p2_26_multifaction_swap_order (frAl=2)].
    let mut best = 0;
    for &x in mine {
        for &y in theirs {
            match react(x, y) {
                2 => return 2,
                3 => best = 3,
                1 if best == 0 => best = 1,
                _ => {}
            }
        }
    }
    best
}

/// Whether a mine owned by `owner` spares `actor`: its owner itself; the player's
/// teammates for a mine of the player's; for a faction's mine, a member of that faction
/// or of a faction it counts as an ally or a friend [owner 2026-10-19: "anyone who is not
/// part of or ally to the faction that the mine owner is will activate it"; documented:
/// GECK wiki Traps, a faction's members do not set off its mines; hypothesis: which way
/// the reaction is read, the owning faction's towards the actor's]. A mine without an
/// owner spares nobody.
pub fn mine_spares(g: &Game, owner: Option<FormId>, actor: FormId) -> bool {
    let Some(owner) = owner else { return false };
    if owner == actor {
        return true;
    }
    if owner == FormId::PLAYER_REF {
        return g.is_teammate(actor);
    }
    let theirs = factions_of(g, actor);
    theirs.contains(&owner) || theirs.iter().any(|&f| matches!(reaction(g, owner, f), 2 | 3))
}

/// Whether `actor`, within an armed floor mine's trigger radius, can set it off: alive,
/// not a creature flagged "Flies" ([`Game::flies`]: "floor projectiles like mines do not
/// get triggered" [documented: GECK wiki Animation Tab], #7360), and not spared by the
/// mine's `owner` ([`mine_spares`]). Light Step's entry point is applied after this, by
/// the engine.
pub fn sets_off_mine(g: &Game, owner: Option<FormId>, actor: FormId) -> bool {
    !g.is_dead(actor) && !g.flies(actor) && !mine_spares(g, owner, actor)
}

/// `actor.GetFactionRelation other` ([`faction_relation`]).
pub fn get_faction_relation(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(Value::Num(faction_relation(g, r, a.form(0)?) as f64))
}

/// `SetEnemy f1 f2 [flag12 flag21]`: each direction becomes enemy (flag 0, the default)
/// or neutral (1) [documented: catalogue notes].
pub fn set_enemy(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let (f1, f2) = (a.form(0)?, a.form(1)?);
    g.showoff.temp_reactions.remove(&(f1, f2));
    g.showoff.temp_reactions.remove(&(f2, f1));
    let v = |x: f64| if x != 0.0 { 0 } else { 1 };
    let (r12, r21) = (v(a.num_or(2, 0.0)), v(a.num_or(3, 0.0)));
    g.forms.faction_reactions.entry(f1).or_default().insert(f2, r12);
    g.forms.faction_reactions.entry(f2).or_default().insert(f1, r21);
    forget_relations(g);
    none()
}

/// `SetAlly f1 f2 [flag12 flag21]`: each direction becomes ally (flag 0, the default)
/// or friend (1) [documented: catalogue notes].
pub fn set_ally(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let (f1, f2) = (a.form(0)?, a.form(1)?);
    g.showoff.temp_reactions.remove(&(f1, f2));
    g.showoff.temp_reactions.remove(&(f2, f1));
    let v = |x: f64| if x != 0.0 { 3 } else { 2 };
    let (r12, r21) = (v(a.num_or(2, 0.0)), v(a.num_or(3, 0.0)));
    g.forms.faction_reactions.entry(f1).or_default().insert(f2, r12);
    g.forms.faction_reactions.entry(f2).or_default().insert(f1, r21);
    forget_relations(g);
    none()
}

/// The actor leaves every faction it is in [documented: catalogue summary].
pub fn remove_from_all_factions(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    for f in factions_of(g, r) {
        g.extra.entry(r).or_default().factions.insert(f, -1);
    }
    forget_factions(g, r);
    none()
}

/// The caller's rank minus the target's in a faction [documented: catalogue summary];
/// a non-member's rank counts as −1 [hypothesis].
pub fn get_faction_rank_difference(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let f = a.form(0)?;
    let t = a.form(1)?;
    Ok(Value::Num((faction_rank(g, r, f) - faction_rank(g, t, f)) as f64))
}

/// `SetPCEnemyOfFaction faction flag` [documented: catalogue summary]. A flag a script
/// sets stays until a script clears it; one a crime set ends with its crimes
/// (`Game::expire_crimes`) [design, #2467].
pub fn set_pc_enemy_of_faction(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let f = a.form(0)?;
    g.script_enemy_of(f, a.num_or(1, 1.0) != 0.0);
    none()
}

pub fn get_pc_enemy_of_faction(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    g.expire_crimes();
    yes(g.player.enemy_of.contains(&a.form(0)?))
}

/// Resolve a faction parameter passed as a FormID (CTDA / bytecode / ref expression) or
/// editorID string (source calls where `functions.json` types `FactionID` as `string`),
/// requiring a `FACT` record [design].
fn faction_arg(g: &Game, a: &Args, i: usize) -> Result<FormId, String> {
    let id = if let Some(f) = a.peek_form(i) {
        f
    } else if let Some(edid) = a.peek_str(i) {
        g.data.by_edid(edid).ok_or_else(|| format!("unknown faction {edid:?}"))?
    } else {
        return Err(format!("parameter {} is not a faction", i + 1));
    };
    if g.data.sig(id).as_ref() != Some(b"FACT") {
        return Err(format!("parameter {} ({id}) is not a faction", i + 1));
    }
    Ok(id)
}

/// `GetPCExpelled faction`: 1 when the player has been expelled from `faction`
/// [documented: GECK wiki GetPCExpelled; `schemas/script/functions.json`, 0x10C1 / CTDA 193].
pub fn get_pc_expelled(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    yes(g.player.expelled_from.contains(&faction_arg(g, a, 0)?))
}

/// `SetPCExpelled faction flag`: sets the player's expelled flag for `faction` when
/// `flag != 0` or clears it when `flag == 0`, preserving existing player faction rank and
/// membership [documented: GECK wiki SetPCExpelled; observed: `w6d5_24_player_source_setpcexpelled_edges`,
/// rank stays `2` and `GetInFaction` stays `1` across expel/unexpel; hypothesis: interior
/// faction-owned cell eviction is not performed in core rules].
pub(crate) fn set_pc_expelled(g: &mut Game, a: &Args) -> Result<(), String> {
    let f = faction_arg(g, a, 0)?;
    let expel = a.int(1)? != 0;
    if expel {
        g.player.expelled_from.insert(f);
    } else {
        g.player.expelled_from.remove(&f);
    }
    Ok(())
}

pub fn clear_faction_player_enemy_flag(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    g.clear_enemy_of(a.form(0)?);
    forget_relations(g);
    none()
}

/// 1 when the player is a crime enemy of any faction the caller is in [documented:
/// catalogue summary].
pub fn get_actor_faction_player_enemy(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.expire_crimes();
    yes(factions_of(g, r).iter().any(|f| g.player.enemy_of.contains(f)))
}

flag!(ignore_crime, get_ignore_crime, ignore_crime);
flag!(set_ignore_friendly_hits, get_ignore_friendly_hits, ignore_friendly_hits);

/// `actor.SetLevel level [levelToPC min max]`: the player's level, or an actor's
/// (with the level-to-player flag `level` is a thousandths multiplier of the player's
/// level, `round(pc_level * level / 1000)`, kept within min and max when given)
/// [observed 2026-11-25: `w6d7p2_11b_setlevel_pct_and_faction_rank_diff`]. On the player
/// the experience becomes the total for that level, (N − 1)((N − 2)/2 · `iXPBumpBase` +
/// `iXPBase`) from the settings as they are now (550 at 3, 2500 at 6, 200 going down to
/// 2; 6500 at 6 with `iXPBase` 1000), and no level-up menu opens; Max Health follows the
/// level (5 a level, `combat`'s health formula) [observed: observer batch
/// o37 on #6977]. Skills and other stats stay [documented: catalogue notes, "alters the
/// level number but no stats"]. On another actor only the level changes too: its
/// inventory is not rolled again [observed: capture ac1, 2026-10-18: three Stimpaks
/// given to Easy Pete were still carried after SetLevel 7, and his item count stayed 8
/// after a second SetLevel 7; the catalogue's note that it "regenerates the inventory"
/// did not show]. With the flag, thousandths scaling and bounds match the original:
/// player level 1, `SetLevel 2 1 5 20` gives 5 (`round(1 * 2 / 1000) = 0 -> min 5`)
/// [observed: ac1, Joe Cobb].
pub fn set_level(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject_or_player();
    let mut level = a.int(0)?;
    if r == FormId::PLAYER_REF {
        let now = g.player_level();
        if crate::revision::keeps(ctx, r, || format!("the level ({now})")) {
            return none();
        }
        g.player.level = Some(level);
        g.player.xp = crate::experience::xp_for_level(g, level);
        g.sync_player_level();
        return none();
    }
    if a.num_or(1, 0.0) != 0.0 {
        // With levelToPCFlag != 0, level is a thousandths multiplier of player level
        // [observed 2026-11-25: w6d7p2_11b_setlevel_pct_and_faction_rank_diff,
        // pc10(500=5,1000=10,2000=20,min15=15,max12=12)].
        let pc = g.player.level.unwrap_or(g.world.config().player_level as i32) as f64;
        level = (pc * (level as f64) / 1000.0).round() as i32;
        if let Ok(min) = a.int(2) {
            level = level.max(min);
        }
        if let Some(max) = a.int(3).ok().filter(|&m| m > 0) {
            level = level.min(max);
        }
    }
    g.extra.entry(r).or_default().level = Some(level);
    none()
}

/// How many actors are the player's teammates now [documented: catalogue summary].
pub fn get_player_teammate_count(g: &mut Game, _ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let native = g.extra.values().filter(|e| e.teammate && !e.dead).count();
    let mod_only = g.companions.mod_companions.keys().filter(|&&actor| {
        !g.extra.get(&actor).is_some_and(|e| e.teammate || e.dead)
    }).count();
    Ok(Value::Num((native + mod_only) as f64))
}

/// `ResetHealth`: the actor's health is restored and its crippled limbs cured: the
/// damage of Health and of the limb conditions goes [documented: GECK wiki ResetHealth].
pub fn reset_health(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if let Some(e) = g.extra.get_mut(&r) {
        e.av_damage.remove(&crate::combat::HEALTH);
        for code in crate::combat::LIMB_CONDITIONS {
            e.av_damage.remove(&code);
        }
    }
    none()
}

/// Recorded on the actor and made its current package (the package runs in Layer 6).
pub fn add_script_package(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let p = a.form(0)?;
    // An actor holds one script package: a second call replaces the first
    // [documented: GECK wiki AddScriptPackage notes, actor-behaviour.md §1.4; observed:
    // od_08_script_packages, owner-decision-captures.md item 8].
    let e = g.extra.entry(r).or_default();
    // The package added again while it is still the current one and its goal was met
    // begins afresh: its goal is forgotten and the AI takes it up anew
    // (`RefExtra::ai_reset`), as for a package it did not have [hypothesis: the GECK
    // wiki's "takes precedence over all other packages until it is done" read for each
    // call; the Lucky 38 elevator's OnActivate adds its Dialogue package
    // Lucky38VictorElevatorTalkToPlayer on every talk and waits for the conversation
    // (delaycounter 1 until MenuMode 1009), so a second talk after Stay Here never
    // opened one and the floor box never came back, issue #2424]. A call while it
    // still runs changes nothing, so a script adding it every frame does not restart it.
    let restart = e.current_package == Some(p) && e.package_goal_met;
    if restart {
        e.package_goal_met = false;
        e.package_reached = false;
        e.ai_reset = true;
        // Begun afresh here: `set_package` does not restart a finished errand a second time.
        e.package_invalidated = false;
    }
    e.script_package = Some(p);
    if g.hold_for_talk(r, Some(p)) {
        // The speaker of a co-op conversation takes it up once the conversation closes,
        // begun afresh then (#7046).
        if restart {
            g.restart_package_or_hold(r, p);
        }
    } else if g.runs_packages() {
        g.set_package(r, Some(p));
        // `set_package` keeps the package it already runs as it is: begun afresh, it
        // also gets its duration, start doors and begin script again (#7046).
        if restart {
            g.restart_package(r, p);
        }
    } else {
        g.extra.entry(r).or_default().current_package = Some(p);
    }
    none()
}

/// The script package is dropped and the actor chooses from its own list again: with
/// one slot, a package added before the last AddScriptPackage does not come back
/// [observed: od_08_script_packages, owner-decision-captures.md item 8]. It also ends a
/// flight a function started (`ForceFlee`), with or without a script package, and the
/// actor chooses its package again; the combat AI's own morale flights stay [documented:
/// GECK wiki RemoveScriptPackage, schemas/script/notes.json: "it cancels one a function
/// started"; that morale flights stay is [design]].
pub fn remove_script_package(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let ended_flee = g.awareness.tactics.flights.get(&r).is_some_and(|f| f.forced);
    if ended_flee {
        g.end_flight(r);
    }
    if let Some(e) = g.extra.get_mut(&r) {
        if let Some(p) = e.script_package.take() {
            g.package_idle_stops.push((r, p));
        }
        // Chosen only for a held speaker: the choice draws a random roll, so single player must not make it.
        let asked = if g.in_player_conversation(r) { g.select_package(r) } else { None };
        if g.hold_for_talk(r, asked) {
        } else if !g.runs_packages() {
            g.extra.entry(r).or_default().current_package = None;
        } else {
            g.evaluate_package(r);
        }
    } else if ended_flee && g.runs_packages() {
        // No extra entry yet (ForceFlee without AddScriptPackage): still choose again.
        g.evaluate_package(r);
    }
    none()
}

/// `EvaluatePackage`: see [`Game::evaluate_package`].
///
/// It also drops a walk-up StartConversation of the actor still pending
/// ([`Game::walk_up_greet`]): the actor does not come over [observed: the original, issue
/// #4919, save nvftest: a Goodsprings settler (Sandbox, no Dialogue package) called
/// `StartConversation player` from 1,200, 2,887 and 6,274 units walked up and talked each
/// time; with `evp` after the call in the same script he stayed in his sandbox for 96 s;
/// Nelson's explorers do so (nvNelsonExplorerBarkSCRIPT), which is why none came over in
/// observer check 45]. Only the script's call does: the engine's own package choices keep
/// the walk-up [hypothesis: not observed apart].
pub fn evaluate_package(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if g.walk_up_greets.remove(&r).is_some() {
        tracing::info!("dialogue: {r} EvaluatePackage drops its pending StartConversation walk-up (#4919)");
    }
    g.evaluate_package(r);
    none()
}

/// 1 when the actor's current package is the given one [documented: catalogue summary].
pub fn get_is_current_package(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let p = a.form(0)?;
    yes(g.asked_package(r) == Some(p))
}

/// `GetActorValue Health` over `GetBaseActorValue Health`, 1.0 when the base is 0, with
/// no upper bound (effects raising Health give more than 1) [documented: GECK wiki
/// GetHealthPercentage notes, the code the function is equivalent to]; a dead actor is at
/// 0 [hypothesis: KillActor leaves its health as it was here].
pub fn get_health_percentage(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if g.extra.get(&r).is_some_and(|e| e.dead) {
        return Ok(Value::Num(0.0));
    }
    let base = base(g, r, crate::combat::HEALTH)?;
    let now = actor_value(g, r, crate::combat::HEALTH)?;
    Ok(Value::Num(if base != 0.0 { (now / base).max(0.0) } else { 1.0 }))
}

/// `actor.GetFatiguePercentage`: the actor's current Fatigue divided by its base
/// [documented: GECK wiki GetFatiguePercentage]; 1 when the base is 0, as
/// [`get_health_percentage`]. Not held at 0: fatigue below 0 knocks an actor out
/// (`crate::unconscious`), and the ratio then reads below 0 [hypothesis].
pub fn get_fatigue_percentage(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let base = base(g, r, crate::actor_values::FATIGUE)?;
    let now = actor_value(g, r, crate::actor_values::FATIGUE)?;
    Ok(Value::Num(if base != 0.0 { now / base } else { 1.0 }))
}

/// `actor.GetTimeDead`: hours since the actor died; 0 when it is not dead, is disabled,
/// or was disabled after dying [documented: GECK wiki GetTimeDead]. By GameDaysPassed
/// at its death (`RefExtra::died_day`); 0 for a corpse laid out at the start of the game
/// [hypothesis: nobody killed it, so no time was kept].
pub fn get_time_dead(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let Some(day) = g.extra.get(&r).filter(|e| e.dead).and_then(|e| e.died_day) else { return Ok(Value::Num(0.0)) };
    if !g.world.get(r).is_ok_and(|s| s.enabled()) {
        return Ok(Value::Num(0.0));
    }
    let now = g.game_days().unwrap_or(day);
    Ok(Value::Num(((now - day) * 24.0).max(0.0)))
}

/// `GetLastHitCritical`: 1 when the last hit the actor took was a critical [documented:
/// GECK wiki GetLastHitCritical, "The information is available in the ON HIT script
/// block"]; the last hit is kept after the block too (`RefExtra::last_hit`) [hypothesis].
pub fn get_last_hit_critical(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.extra.get(&r).and_then(|e| e.last_hit).is_some_and(|h| h.critical))
}

/// `actor.SameFaction other`: 1 when both are members of at least one faction in common
/// [documented: GECK wiki SameFaction]; members as GetInFaction counts them (rank 0 or
/// more, [`factions_of`]).
pub fn same_faction(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let Some(other) = a.opt_form(0) else { return yes(false) };
    let mine = factions_of(g, r);
    yes(factions_of(g, other).iter().any(|f| mine.contains(f)))
}

/// `actor.SameFactionAsPC`: 1 when the calling actor is in a faction the player is in too
/// [documented: GECK wiki SameFactionAsPC, "Returns 1 if the calling actor is in the same
/// faction as the player"]; as [`same_faction`] with the player as the other actor (#8788).
pub fn same_faction_as_pc(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let mine = factions_of(g, r);
    yes(factions_of(g, FormId::PLAYER_REF).iter().any(|f| mine.contains(f)))
}

/// Whether `a` and `b` have the same race now, as GetIsRace reads each (the creator's
/// choice, MatchRace's and ITR's changes included); two actors without a race are not
/// the same race [hypothesis].
fn same_race_of(g: &Game, a: FormId, b: FormId) -> bool {
    g.actor_race(a).is_some_and(|race| g.actor_race(b) == Some(race))
}

/// `actor.SameRace other`: 1 when the calling actor and `other` share a race
/// [documented: schemas/script/functions.json, condition 43, summary from the GECK wiki
/// page SameRace, "Yields 1 when the calling actor and the target actor share a race"]
/// (#9047).
pub fn same_race(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let Some(other) = a.opt_form(0) else { return yes(false) };
    yes(same_race_of(g, r, other))
}

/// `actor.SameRaceAsPC`: 1 when the calling actor has the player's race [documented:
/// schemas/script/functions.json, condition 134, summary from the GECK wiki page
/// SameRaceAsPC, "Returns 1 if the calling actor has the same race as the player"]; as
/// [`same_race`] with the player as the other actor (#9047).
pub fn same_race_as_pc(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(same_race_of(g, r, FormId::PLAYER_REF))
}

/// `actor.SameSex other`: 1 when the calling actor is the same sex as `other`
/// [documented: GECK wiki SameSex]; each actor's sex now, SexChange's included.
pub fn same_sex(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let Some(other) = a.opt_form(0) else { return yes(false) };
    yes(is_female(g, r) == is_female(g, other))
}

/// `actor.SameSexAsPC`: 1 when the calling actor is the same sex as the player
/// [documented: GECK wiki SameSexAsPC, "Returns 1 if the calling actor is the same sex as
/// the player"]; as [`same_sex`] with the player as the other actor (#3787).
pub fn same_sex_as_pc(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(is_female(g, r) == is_female(g, FormId::PLAYER_REF))
}

/// The disposition HasFriendDisposition counts as a friend's: 50 [observed 2026-11-25:
/// w6d7p3_44b_friend_disposition_sweep, fd(49=0, 50=1); w6d7_44, fd(65=1..75=1)].
pub const FRIEND_DISPOSITION: f64 = 50.0;

/// `actor.HasFriendDisposition`: 1 when the actor's disposition towards the player is at
/// or above the friend level [documented: GECK wiki HasFriendDisposition, "equal or
/// greater to the friend disposition game setting"; hypothesis: towards the player, as
/// FriendDispositionBoost's "friend level with the player"], [`FRIEND_DISPOSITION`].
pub fn has_friend_disposition(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(disposition(g, r, FormId::PLAYER_REF) >= FRIEND_DISPOSITION)
}

/// `ref.GetIsObjectType type`: 1 when the calling object, a reference's base or the
/// form itself, is of form type `type` [documented: GECK wiki GetIsObjectType, "Returns
/// 1 if the object is the specified form type"], by the form type codes
/// (`fnv_script::vm::form_type_code`).
pub fn get_is_object_type(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let code = a.code(0)?;
    let form = base_of(g, r).unwrap_or(r);
    yes(g.world.forms.sig(form).and_then(|s| fnv_script::vm::form_type_code(&s)) == Some(code))
}

/// IsFacingUp, the bipeds' idle manager check of a knocked down actor's side
/// [documented: GECK wiki IsFacingUp]: 1 for a standing actor [observed, function probes
/// `fp1_queries` 2026-10-17: it read 1 on Ringo standing in the gas station]; for a
/// knocked-out one whether the engine saw its front come to rest facing up, 1 until then
/// (docs/spec-notes/unconscious.md §2.8).
pub fn is_facing_up(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.knockout(r).and_then(|k| k.facing_up).unwrap_or(true))
}

/// IsLeftUp, the quadrupeds' check: 1 when the knocked down actor lies with its left side
/// facing up [documented: GECK wiki IsLeftUp, "Bipeds should use IsFacingUp instead"],
/// a different side from IsFacingUp's front (#7380). 1 for a standing actor [observed,
/// `fp1_queries`, as IsFacingUp] and until the engine saw the body come to rest.
pub fn is_left_up(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.knockout(r).and_then(|k| k.left_up).unwrap_or(true))
}

/// `GetOwnerLastTarget`: "the most recent target of whoever owns the calling reference"
/// [documented: catalogue summary]: the actor the calling item's holder (an item
/// script's instance), or the calling actor, last hit (`RefExtra::last_target`), else
/// its combat target [hypothesis: the hit target is the target meant; the weapon scripts
/// that call it run in OnHit, docs/spec-notes/unconscious.md §1].
pub fn get_owner_last_target(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let owner = match ctx.inst {
        Some(crate::game::InstKey::Item { holder, .. }) => Some(holder),
        _ => ctx.on.or(ctx.self_ref),
    };
    let Some(owner) = owner else { return Ok(Value::NONE) };
    let target = g.extra.get(&owner).and_then(|e| e.last_target).or_else(|| g.awareness.get(owner).and_then(|a| a.combat_target()).map(|t| t.0));
    Ok(target.map_or(Value::NONE, |t| Value::Ref(t.0)))
}

/// `actor.GetDisposition target`: the actor's record's Disposition Base (ACBS) plus
/// `fDispTargetCharMult` × (the target's Charisma − 5), kept within 0 to 100; a value
/// SetDisposition gave for that target instead [observed, function probes 2026-10-17
/// (`fp1_queries`, `fp5_actions`): every Goodsprings resident (base 35) read 35 towards a
/// player of Charisma 5, 85 at Charisma 10 and 0 at Charisma 1; Ringo towards Sunny Smiles
/// (Charisma 4) 25; Karma ±1000 changed nothing; after `SetDisposition player 20` it read
/// 20. The GMST is 10 in FalloutNV.esm and the slope observed is 10: that the GMST is the
/// factor, the anchor 5 and the upper bound 100 are hypothesis]. The wiki's "all
/// modifiers" (factions, crimes, the actor's own Charisma via `fDispActorCharMult`) are
/// not applied: the actor's Charisma (3 to 6 among those probed) made no difference.
pub fn get_disposition(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let target = a.form(0)?;
    Ok(Value::Num(disposition(g, actor, target)))
}

/// `actor`'s disposition towards `target`, as GetDisposition reads it.
fn disposition(g: &mut Game, actor: FormId, target: FormId) -> f64 {
    if let Some(v) = g.extra.get(&actor).and_then(|x| x.dispositions.get(&target)) {
        return *v;
    }
    // Disposition Base is on the Traits tab, so the Traits source supplies it (#7059).
    let base = g.traits_def(actor).map_or(0, |d| d.disposition_base) as f64;
    let cha = crate::actor_values::capped(crate::actor_values::CHARISMA, actor_value(g, target, crate::actor_values::CHARISMA).unwrap_or(5.0));
    let mult = crate::combat::setting(g, "fDispTargetCharMult", 10.0);
    (base + mult * (cha - 5.0)).clamp(0.0, 100.0).round()
}

/// `actor.SetDisposition target value`: GetDisposition towards `target` reads `value`
/// from now on [documented: GECK wiki SetDisposition; observed: 20 after
/// `SetDisposition player 20`]. Kept in the saved state.
pub fn set_disposition(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let target = a.form(0)?;
    let v = a.num(1)?;
    g.extra.entry(actor).or_default().dispositions.insert(target, v);
    none()
}

// ---- Cannibal and Mister Sandman (`crate::activate_choices`) ------------------------

/// `victim.StartCannibal eater`: the calling actor is eaten by `eater` (the player when
/// not given) [documented: catalogue summary].
pub fn start_cannibal(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let victim = ctx.subject()?;
    let eater = a.opt_form(0).unwrap_or(FormId::PLAYER_REF);
    g.start_cannibal(victim, eater);
    none()
}

/// `victim.StartMisterSandman killer`: the sleeping calling actor is killed by `killer`
/// at the act's end [observed: Mister Sandman's entry script `StartMisterSandman Player`,
/// capture ac5c]. A victim not asleep is refused (the original crashed,
/// `crate::activate_choices`).
pub fn start_mister_sandman(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let victim = ctx.subject()?;
    let killer = a.opt_form(0).unwrap_or(FormId::PLAYER_REF);
    if !g.start_mister_sandman(victim, killer) {
        return Err(format!("{} is not asleep: StartMisterSandman refused", g.data.name(victim)));
    }
    none()
}

/// 1 while the calling actor is in the cannibalism animation [documented: catalogue
/// summary].
pub fn get_cannibal(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.in_perk_act(r, crate::activate_choices::Act::Cannibal))
}

/// 1 while the calling actor carries out a Mister Sandman kill [documented: catalogue
/// summary].
pub fn get_sandman(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.in_perk_act(r, crate::activate_choices::Act::Sandman))
}

/// 1 when the player has eaten the calling actor [documented: catalogue summary]; it
/// stays so (saved with the reference) [hypothesis: the wiki leaves it untested].
pub fn has_been_eaten(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.extra.get(&r).is_some_and(|e| e.eaten))
}

#[cfg(test)]
#[path = "../w6d_actor_functions_parity_tests.rs"]
mod w6d_actor_functions_parity_tests;
