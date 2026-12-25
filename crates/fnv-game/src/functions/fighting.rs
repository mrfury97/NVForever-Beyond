//! Script functions over the combat AI (`crate::awareness`, `crate::combat_group`,
//! `crate::combat_style`, `crate::combat`): combat styles, combat groups, combat
//! targets, fleeing, knockouts, causes of death, armour and scripted shots
//! (docs/design/script-stubs.md §3.6).

use super::{none, yes, Args, Ctx};
use crate::awareness::State;
use crate::game::Game;
use fnv_script::vm::Value;
use fnv_sim::forms::ArmorClass;
use fnv_sim::FormId;
use std::collections::BTreeSet;

/// `actor.SetCombatStyle style`: the reference fights with that combat style from now
/// on; the base form's style is not changed [documented: catalogue notes]. Kept in
/// `RefExtra::combat_style`, which [`Game::combat_style`] reads after a package's style. A form that is not
/// a combat style is refused.
pub fn set_combat_style(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let style = a.form(0)?;
    if g.combat_style_origin(style).is_none() {
        return Err(format!("{style} is not a combat style"));
    }
    g.extra.entry(r).or_default().combat_style = Some(style);
    none()
}

/// `actor.GetGroupMemberCount`: how many are in the actor's combat group, itself
/// counted; 0 when it is not in combat [documented: catalogue summary, "0 if not an
/// actor or not in combat, 1 if fighting alone"]. The group is [`Game::combat_group`]
/// (every actor in a combat state that is its comrade and has a foe in common with it);
/// in combat is a combat state (Alert, Combat, Lost), as IsInCombat counts it
/// [hypothesis].
pub fn get_group_member_count(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if !g.awareness.state(r).in_combat() {
        return Ok(Value::Num(0.0));
    }
    Ok(Value::Num(g.combat_group(r).len() as f64))
}

/// `actor.GetGroupTargetCount`: how many targets the actor's combat group has; 0 when it
/// is not in combat or the group has none [documented: catalogue summary]. The targets
/// are every member's targets and the owners of its alarms ([`Game::foes_of`]), each
/// counted once [hypothesis: an alarm's owner, searched for, is still the group's
/// target].
pub fn get_group_target_count(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if !g.awareness.state(r).in_combat() {
        return Ok(Value::Num(0.0));
    }
    let foes: BTreeSet<FormId> = g.combat_group(r).into_iter().flat_map(|m| g.foes_of(m)).collect();
    Ok(Value::Num(foes.len() as f64))
}

/// `actor.IsCombatTarget target`: 1 when `target` is one of the actor's combat targets
/// [documented: catalogue summary]: on its target list while it is in a combat state
/// (`crate::awareness::Awareness::targets`) [hypothesis: a target it lost and searches
/// for still counts, the list keeping it], or matching `Game::combat_target_of(r)`
/// [hypothesis: unverified in the original whether `player.IsCombatTarget` mirrors
/// `player.GetCombatTarget`'s aimed/hit target or ITR's `ForceCombatTarget`].
pub fn is_combat_target(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let target = a.form(0)?;
    yes(
        g.combat_target_of(r) == Some(target)
            || g.awareness.get(r).is_some_and(|x| x.state.in_combat() && x.targets.contains_key(&target)),
    )
}

/// `actor.GetShouldAttack target`: 1 when the actor would attack `target` on detecting
/// it. No wiki page [documented: script-functions.md §4, one of eight functions without
/// one]; read from its name and its six uses, each `GetShouldAttack player == 0` before a
/// scene goes on (observed: decompiled FalloutNV.esm) [hypothesis]. Answered by
/// [`Game::would_attack`] (faction reactions, aggression, StartCombat, grudges).
pub fn get_should_attack(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let target = a.opt_form(0).unwrap_or(FormId::PLAYER_REF);
    yes(g.would_attack(r, target))
}

/// `actor.ForceFlee [cell] [reference]`: ends any conversation the actor is in at once
/// [documented: catalogue summary and notes] and starts fleeing (`IsFleeing == 1`,
/// `GetCurrentAIProcedure == 16` `FLEE`) even outside combat [observed: 2026-11-25,
/// Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730),
/// `w6d8_21_forceflee_and_isfleeing_fleenotcombat`]. The threat is its combat target,
/// else the first of its foes ([`Game::foes_of`]), else `FormId::PLAYER_REF` when no
/// combat threat or foe is present [design]. The flight is the combat AI's
/// ([`Game::start_flight`]); given a reference, its spot is that reference's place,
/// flown to as Away [hypothesis: the AI runs there rather than to a door or cover]; a
/// cell is not used (the AI picks the spot) [engineering choice: no way to a cell yet].
/// Whether the actor stops at the spot is the AI's.
pub fn force_flee(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if r == FormId::PLAYER_REF {
        return none();
    }
    if g.dialogue.as_ref().is_some_and(|d| d.actor == r) {
        g.end_dialogue();
    }
    // Outside combat, ForceFlee still starts fleeing (IsFleeing=1, procedure 16 FLEE)
    // [observed: 2026-11-25, FNV 1.4.0.525, w6d8_21_forceflee_and_isfleeing_fleenotcombat:
    // fl0=0 flP=0 aiP=1 prP=11 flF1=1 prF1=16]. Fall back to fleeing away from the player
    // when no combat threat is listed [design].
    let from = g
        .awareness
        .get(r)
        .and_then(|x| x.combat_target().map(|(t, _)| t))
        .or_else(|| g.foes_of(r).into_iter().next())
        .unwrap_or(FormId::PLAYER_REF);
    let at = position(g, from).unwrap_or_default();
    g.start_flight(r, from, at);
    // Marked as a function's flight, so `RemoveScriptPackage` can end it (and only it)
    // [documented: schemas/script/notes.json, RemoveScriptPackage].
    if let Some(f) = g.awareness.tactics.flights.get_mut(&r) {
        f.forced = true;
    }
    if let Some(spot) = a.opt_form(1).and_then(|d| position(g, d)) {
        if let Some(f) = g.awareness.tactics.flights.get_mut(&r) {
            f.spot = Some((spot, crate::combat_group::FleeBy::Away));
        }
    }
    none()
}

/// `actor.GetConcussed`: 1 while the actor is concussed [documented: GECK wiki
/// GetConcussed; the rule: `crate::magic_archetypes`, magic-archetypes.md §2].
pub fn get_concussed(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    Ok(Value::Num(if g.is_concussed(r) { 1.0 } else { 0.0 }))
}

/// `actor.GetKnockedState`: −1 knocked out by fatigue, 0 normal, 1 knocked out
/// (unconscious essentials, paralysis, negative fatigue), 2 knocked down [documented:
/// GECK wiki GetKnockedState]. Here −1 for a fatigue knockout, 1 for an essential one
/// (`crate::unconscious`) or paralysis [documented], 2 for an explosion's knockdown, else 0.
/// `SetUnconscious 1` alone reads 0 (`GetUnconscious == 1`, `GetLifeState == 3`) [observed:
/// 2026-11-25, FNV 1.4.0.525, `w6d8_10_set_unconscious_knocked_lifestate_resurrect`:
/// `u1=1 k1=0 l1=3 d1=0 u2=1 k2=0 l2=3 d2=0 u3=0 k3=0 l3=0 u4=0`]. An actor PushActorAway laid down reads 0 until it is
/// up, also when it is knocked out meanwhile [documented: the page's notes]. Getting up
/// reads 0 [observed: an essential RingoRef knocked out by KillActor read 1 for 10 s and 0
/// from the sample his get-up began, AI observer campaign `functions_round` 2026-10-19,
/// docs/spec-notes/unconscious.md §2.10; the other causes' getting up assumed the same].
pub fn get_knocked_state(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    use crate::unconscious::Cause;
    let r = ctx.subject()?;
    let state = match g.knockout(r) {
        Some(k) if !k.lying() => 0.0,
        Some(k) if k.pushed => 0.0,
        Some(k) => match k.cause {
            Cause::Fatigue => -1.0,
            Cause::Essential | Cause::Paralyzed => 1.0,
            Cause::KnockedDown => 2.0,
            Cause::Pushed => 0.0,
        },
        None => 0.0,
    };
    Ok(Value::Num(state))
}

#[cfg(test)]
#[path = "unconscious_knocked_state_tests.rs"]
mod unconscious_knocked_state_tests;

/// `source.PushActorAway target force`: knocks the target down and throws it away from
/// the source with the force (towards it when negative; straight up without a source); no
/// effect on the dead, immobile creatures or actors flagged No Knockdowns [documented:
/// GECK wiki PushActorAway]. The rules are [`Game::push_actor_away`]; the player is
/// knocked down too (docs/spec-notes/unconscious.md §5.4).
pub fn push_actor_away(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let target = a.form(0)?;
    let force = a.num_or(1, 0.0);
    g.push_actor_away(ctx.subject().ok(), target, force);
    none()
}

/// The GetCauseofDeath code of a direct hit by a weapon of WEAP DNAM animation type
/// `record_type`, or by a hit with no weapon (`None`, a creature's attack or fists).
/// Direct kills with the 10mm Pistol, Varmint Rifle, Sniper Rifle, and Laser Rifle
/// return `1` [observed: w6d6_42_live_kill_dismember_no_dismember_and_bm,
/// w6d6p2_44_cause_of_death_and_beanbag, w6d6p3_44b_cause_of_death_gun_expl_killactor].
/// Extending `1` to unmeasured gun animation types in `3..=8` is [hypothesis].
/// The remaining direct-hit mappings (including 0 for types 9..=12) are [hypothesis].
/// Fatal blasts bypass this table.
pub fn cause_code(record_type: Option<i64>) -> i32 {
    match record_type {
        None | Some(0) => 4,
        Some(1 | 2) => 3,
        Some(3..=8) => 1,
        Some(9..=12) => 0,
        Some(13) => 5,
        Some(_) => -1,
    }
}

/// `actor.GetCauseofDeath`: how the actor died, by [`cause_code`] of the hit that killed it
/// (`RefExtra::killing_hit`; an earlier wound or a hit on the corpse does not count), unless
/// KillActor named a cause (`RefExtra::death_cause`); −1 while it lives, or dead with no
/// killing hit (KillActor, an effect's or a script's damage, dead from the start)
/// [hypothesis: "none"].
/// Poison and radiation deaths are not told apart yet.
pub fn get_cause_of_death(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if !g.is_dead(r) {
        return Ok(Value::Num(-1.0));
    }
    if let Some(cause) = g.extra.get(&r).and_then(|e| e.death_cause) {
        return Ok(Value::Num(cause as f64));
    }
    let Some(hit) = g.extra.get(&r).and_then(|e| e.killing_hit) else { return Ok(Value::Num(-1.0)) };
    // The lethal 40 mm blast reported -1 [observed: w6d6p4_44c_cod_40mm_explosion].
    // Applying this result to fatal blasts in general is [hypothesis].
    if hit.explosion {
        return Ok(Value::Num(-1.0));
    }
    let record_type = match hit.weapon {
        Some(w) => Some(g.data.weapon_anim_types.get(&w).copied().unwrap_or(-1)),
        None => None,
    };
    Ok(Value::Num(cause_code(record_type) as f64))
}

/// `actor.IsLimbGone limb [last]`: 1 when the body part at location `limb` (GetHitLocation's
/// numbering), or any from `limb` to `last`, has been severed or exploded [documented: GECK
/// wiki IsLimbGone] (`RefExtra::limbs_gone`, docs/spec-notes/dismemberment.md §5).
pub fn is_limb_gone(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let first = a.int(0)?;
    let last = a.int(1).unwrap_or(first);
    // Reversed ranges (first > last) return 0 [observed: w6d6_41_kill_actor_limb_gone_and_cause_of_death].
    if first > last {
        return yes(false);
    }
    yes(g.extra.get(&r).is_some_and(|e| e.limbs_gone.range(first..=last).next().is_some()))
}

/// `actor.GetKillingBlowLimb`: the location of the hit that killed the actor, −1 while it
/// lives or when no hit killed it [documented: GECK wiki GetKillingBlowLimb]
/// (`RefExtra::killing_hit`).
pub fn get_killing_blow_limb(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if !g.is_dead(r) {
        return Ok(Value::Num(-1.0));
    }
    Ok(Value::Num(g.extra.get(&r).and_then(|e| e.killing_hit).map_or(-1, |h| h.location) as f64))
}

/// `actor.GetArmorRating`: the total damage resistance of the armour the actor has
/// equipped [documented: catalogue summary]: the sum of the equipped ARMO's DNAM DR
/// (stored × 100, [documented: xEdit wbDiv(100)]), each piece scaled by its condition
/// (`Game::armour_rating`), plus the actor's Damage Resistance actor value, so a
/// `ModAV DamageResist` counts [hypothesis: reported in #4331 from an uncommitted
/// probe, `w6d6p3_10b_armor_rating_dr1000`: a DR 10 piece reads 10.00 at full
/// condition, 25.00 after `ModAV DamageResist 15`, 8.00 at 25 % condition;
/// docs/spec-notes/actor-values.md]. The result is a whole number, rounded to the
/// nearest [hypothesis: the same report]; at the observed 0.8 condition slope (#7272) the
/// 25 % case is 8.0 before rounding. New Vegas armour protects by its DT, and
/// most armour has DR 0 [observed: `fnvtool esm decode`]; the one shipped use scales
/// the target's rating by 0.15 (FalloutNV.esm `SCPT 0x0011D9EF`) [observed]. Equipped
/// is the world's equipped flags.
pub fn get_armor_rating(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    // The armour sum is `Game::armour_rating`, shared with the combat AI's threat ratios.
    let armour = g.armour_rating(r);
    let av = super::actor::actor_value(g, r, crate::actor_values::DAMAGE_RESISTANCE).unwrap_or(0.0);
    Ok(Value::Num((armour + av).round()))
}

/// `actor.GetArmorRatingUpperBody` returns 0, 1, or 2 for no torso armour, light,
/// or medium/heavy [documented: schemas/script/functions.json, entry for
/// <https://geckwiki.com/index.php?title=GetArmorRatingUpperBody>]. Torso slot selection follows `Game::body_armor`
/// [hypothesis: docs/spec-notes/armor-rating-upper-body.md].
pub(super) fn get_armor_rating_upper_body(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let Some(actor) = ctx.subject().ok().filter(|&r| {
        r == FormId::PLAYER_REF || (r.0 != 0 && g.def_following(r, |_| false).is_some())
    }) else {
        return Ok(Value::ZERO);
    };
    let rating = match g.body_armor(actor) {
        None => 0.0,
        Some((_, ArmorClass::Light)) => 1.0,
        Some((_, ArmorClass::Medium | ArmorClass::Heavy)) => 2.0,
    };
    Ok(Value::Num(rating))
}

/// `ref.FireWeapon weapon`: the reference fires one shot of the weapon straight ahead;
/// it need not be an actor [documented: catalogue summary and notes]. A reference that is
/// not an actor fires from its model's `ProjectileNode` when its model has one and the
/// engine has published the model's nodes (from the shot after the first ask on), else
/// from its centre (#3128: a pitching machine's balls left its origin on the floor, its
/// ProjectileNode is 70 units up at the wheels [observed: Traps\PitchingMachine01.NIF])
/// [hypothesis: the original starts the shot there, as the node's name says].
/// The shot is the engine's: the request waits in `Game::combat_requests`
/// (`CombatRequest::Fire`). Not done [engineering choice, noted]: the node's aim, the
/// player's ammunition and spread; the fired weapon's enchantments and on-hit blocks do
/// not take effect [documented], and none run here.
pub fn fire_weapon(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let from = ctx.subject()?;
    let weapon = a.form(0)?;
    let actor = from == FormId::PLAYER_REF || matches!(super::base_of(g, from).and_then(|b| g.data.sig(b)).as_ref(), Some(b"NPC_") | Some(b"CREA"));
    let node = if actor { None } else { crate::nif_blocks::node_place(g, from, PROJECTILE_NODE, true) };
    let (muzzle, aim) = muzzle_and_aim(node);
    // The model's nodes not published yet (this ask is the first): the shot waits for
    // them a few frames rather than leave from the floor (#9035: TTW's pitching machine's
    // first ball left its origin, inside a gas cloud's volume, and set the gas off at
    // once) [design].
    if !actor && muzzle.is_none() && crate::nif_blocks::model_of(g, from).is_some() && !g.scene_has_tree(from) {
        g.fire_waiting.push((from, weapon, FIRE_WAIT_FRAMES));
        return none();
    }
    g.combat_requests.push(crate::combat::CombatRequest::Fire { from, weapon, muzzle, aim });
    none()
}

/// A ProjectileNode's place and the way its +Y axis points in the world (the reference
/// turned as the engine draws it, `nif_blocks::node_place`, #9109): a shot from the node
/// leaves along it [hypothesis, #9035: TTW's pitching machine (zJuryStreetGrocer
/// 0x0A0CC324) faces a grocery freezer two steps away; its node sits 18 units to one side
/// at the wheels and points its +Y that way, 7.5 degrees up, toward the fire extinguisher
/// 0x0A0CC325 566 units across the room; Traps\PitchingMachine01.NIF, observed: `fnvtool
/// nif decode`; references from `fnvtool world refs`].
fn muzzle_and_aim(node: Option<([f32; 3], crate::nif_blocks::Mat)>) -> (Option<[f32; 3]>, Option<[f32; 3]>) {
    match node {
        Some((p, m)) => {
            let y = [m[0][1], m[1][1], m[2][1]];
            let len = (y[0] * y[0] + y[1] * y[1] + y[2] * y[2]).sqrt();
            (Some(p), (len > 1e-4).then(|| y.map(|v| v / len)))
        }
        None => (None, None),
    }
}

/// Frames a FireWeapon shot waits for its reference's model nodes ([`fire_weapon`]).
const FIRE_WAIT_FRAMES: u8 = 10;

/// The waiting FireWeapon shots ([`Game::fire_waiting`]): each goes once its ProjectileNode
/// is known, or from the centre when its wait is over.
pub(crate) fn fire_waiting(g: &mut Game) {
    if g.fire_waiting.is_empty() {
        return;
    }
    for (from, weapon, left) in std::mem::take(&mut g.fire_waiting) {
        let (muzzle, aim) = muzzle_and_aim(crate::nif_blocks::node_place(g, from, PROJECTILE_NODE, true));
        if muzzle.is_some() || g.scene_has_tree(from) || left == 0 {
            g.combat_requests.push(crate::combat::CombatRequest::Fire { from, weapon, muzzle, aim });
        } else {
            g.fire_waiting.push((from, weapon, left - 1));
        }
    }
}

/// The node a model's shots start from [observed: the name in trap models,
/// Traps\PitchingMachine01.NIF; documented: GECK wiki FireWeaponEx takes a node].
pub const PROJECTILE_NODE: &str = "ProjectileNode";

/// `Exists [target]` (combat dialogue conditions): 1 when the condition's subject and
/// target are different references [documented: catalogue summary]. In combat dialogue
/// the target is a near member of the speaker's combat group, or the speaker itself when
/// none is near [documented: catalogue notes]; NVForever's combat lines take the foe as
/// the target (`Game::detection_bark`), so for a subject in a combat state the answer is
/// whether its combat group has another member ([`Game::combat_group`]) [hypothesis:
/// "near" not measured]. Elsewhere the condition's target (`Game::condition_target`).
pub fn exists(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    if g.awareness.state(r) != State::Normal {
        return yes(g.combat_group(r).len() > 1);
    }
    yes(g.condition_target.is_some_and(|t| t != r))
}

fn position(g: &Game, r: FormId) -> Option<[f32; 3]> {
    g.world.peek(r).map(|s| s.pos).or_else(|| g.world.placed.get(r).map(|p| p.pos))
}
