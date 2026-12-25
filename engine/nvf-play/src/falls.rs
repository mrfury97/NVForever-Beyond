//! Fall damage (docs/spec-notes/physics.md §6.12; the owner's playtest list 7 item 21): a
//! character that lands from higher than `fJumpFallHeightMin` loses health.
//!
//! - **Height.** From the highest point of the fall (the feet's, since the character left
//!   the ground) to where it lands [observed: the capture `sw_fall_breath` measured the
//!   height from the start feet to the landing feet, physics.md §6.6]. A character put
//!   somewhere else while in the air (a teleport, a `SetPos`) falls from where it was put
//!   [design: the capture's falls started from `SetPos`].
//! - **Damage.** `fJumpFallHeightMult × (h − fJumpFallHeightMin)^fJumpFallHeightExponent`
//!   health for a fall of `h` units above the minimum, nothing below it [observed: the
//!   capture's three land falls (695.6, 1495.4, 2995.3 units: 46.7, 1858.6, 9419.6 health)
//!   fit k·(h − 600)^1.65 with k ≈ 0.0252 within 0.8 %; FalloutNV.esm sets
//!   `fJumpFallHeightMin` 600 and `fJumpFallHeightExponent` 1.65; hypothesis: that the
//!   formula is these settings', and that the factor is the exe's `fJumpFallHeightMult`,
//!   which no plugin sets, so [`DEFAULT_MULT`] is the fitted 0.0252].
//! - **Not in water**: a fall into water does no damage [observed: same capture, every
//!   height]. A character that enters the water while falling forgets the fall.
//! - **Who.** The player, and the NPCs whose characters the physics walks
//!   (`PhysState::npcs`) by the same rule [hypothesis: FalloutNV.esm holds no NPC-specific
//!   fall setting], except in a worldspace flagged "Don't Allow NPC Fall Damage" (WRLD
//!   DATA bit 6 [documented: xEdit; GECK wiki GetWorldspaceFlag, 6 "Disallow NPC Fall
//!   Damage"]; Dead Money's West Town North and South [observed]), where NPCs take none
//!   and the player still does [hypothesis: the flag names NPCs only]. The damage is a hit with no attacker and no body part, through the
//!   combat rules' hit path (god mode spares the player); armour does not reduce it
//!   [hypothesis].
//! - **One leg** loses [`LEG_SHARE`] (half) of the fall's damage as condition points,
//!   straight off its condition (not as a share of the leg's pool), crippled at 0
//!   [observed: capture o6_00, three player falls, each hurt one leg and no other limb,
//!   by exactly half the Health lost, or to 0]. Which leg: a random one [hypothesis: the
//!   capture's right, left, right cannot tell random from alternating]. The same for NPCs
//!   [hypothesis: unmeasured].
//! - **Sound**: a damaging landing plays `FSTLandHardHeavy` for an actor in heavy body
//!   armour, else `FSTLandHardLight` (FalloutNV.esm SOUN 0x0005A725 and 0x0005A724, both
//!   the folder `fx\fst\landhard\`; no record names either [observed]; hypothesis: by
//!   their names, as the data's armour footsteps `FSTArmorLightSneak` /
//!   `FSTArmorHeavySneak`), the player's at the listener, an NPC's at its feet. It plays
//!   in god mode too: the landing is as hard [design]. The landing's own footstep
//!   (`FST…Land`) and the hit's combat lines go on as before.
//! - Not used: `fJumpFallVelocityMin` (2785 in FalloutNV.esm); what it limits is open.

use fnv_extender::traits::*;
use crate::combat::{apply_hit, ActorHit, CombatStats, HitFeedback};
use crate::activate::HudMessage;
use crate::script::{with_world, ScriptState};
use crate::sfx::{PlaySound, Sfx};
use crate::sim::SimState;
use crate::PlaySet;
use bevy::prelude::*;
use fnv_phys::character::CharacterStep;
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use std::collections::HashMap;

/// `fJumpFallHeightMin` when the load order lacks it [observed: 600 in FalloutNV.esm].
pub const DEFAULT_MIN: f32 = 600.0;
/// `fJumpFallHeightExponent` when the load order lacks it [observed: 1.65 in FalloutNV.esm].
pub const DEFAULT_EXPONENT: f32 = 1.65;
/// `fJumpFallHeightMult` when the load order lacks it (no plugin sets it) [observed: the
/// fit to the capture's falls, module notes].
pub const DEFAULT_MULT: f32 = 0.0252;

/// The share of a fall's damage one leg's condition loses, in condition points (module
/// notes) [observed].
pub const LEG_SHARE: f32 = 0.5;

/// The hard landing's sounds: in heavy armour, otherwise (module notes).
pub const HARD_LANDING_HEAVY: &str = "FSTLandHardHeavy";
pub const HARD_LANDING_LIGHT: &str = "FSTLandHardLight";

/// A start of step this far from where the last step ended was a placement, not a
/// fall [design].
const PLACED_JUMP: f32 = 50.0;

/// The fall damage settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FallRules {
    pub min: f32,
    pub exponent: f32,
    pub mult: f32,
}

impl Default for FallRules {
    fn default() -> Self {
        FallRules { min: DEFAULT_MIN, exponent: DEFAULT_EXPONENT, mult: DEFAULT_MULT }
    }
}

impl FallRules {
    /// From the load order's settings, with the defaults above.
    pub fn from_world(w: &fnv_sim::World) -> FallRules {
        let d = FallRules::default();
        FallRules {
            min: w.setting_f32("fJumpFallHeightMin").unwrap_or(d.min),
            exponent: w.setting_f32("fJumpFallHeightExponent").unwrap_or(d.exponent),
            mult: w.setting_f32("fJumpFallHeightMult").unwrap_or(d.mult),
        }
    }

    /// Health lost by a fall of `height` units onto land.
    pub fn damage(&self, height: f32) -> f32 {
        let over = height - self.min;
        if over <= 0.0 {
            return 0.0;
        }
        (self.mult * over.powf(self.exponent)).max(0.0)
    }
}

struct Airborne {
    apex: f32,
    last: f32,
    seconds: f32,
}

/// The falls in progress, by character.
#[derive(Resource, Default)]
pub struct Falls {
    open: HashMap<u32, Airborne>,
    rules: Option<FallRules>,
    /// By worldspace: whether it is flagged "Don't Allow NPC Fall Damage".
    no_npc_damage: HashMap<u32, bool>,
    /// The player's character id ([`Falls::note_player`]).
    player: Option<u32>,
    /// Picks the hurt leg; seeded the same each run [design: repeatable tests].
    rng: Option<ChaCha8Rng>,
    /// The hard landing's sounds, heavy and light, once looked up.
    sounds: Option<[Option<FormId>; 2]>,
    /// The top of the player's fall a loaded save was made in, under the player's Keep
    /// Fall Height on Load tweak: the player's next step in the air falls from at least
    /// there ([`FALL_SAVE_HOOK`]) [design: docs/design/tweaks.md].
    loaded_top: Option<f32>,
}

/// WRLD DATA "Don't Allow NPC Fall Damage" (module notes).
pub const WORLD_NO_NPC_FALL_DAMAGE: u8 = 0x40;

/// A character landed after falling `height` units (feet to feet).
#[derive(Message, Clone, Copy, Debug)]
pub struct Fell {
    pub actor: FormId,
    pub height: f32,
    /// Simulation seconds elapsed before the landing step.
    pub air_time: f32,
    /// The feet where it landed (game space).
    pub feet: [f32; 3],
}

/// The leg a fall hurts: Left Mobility Condition when `roll` is even, else Right.
pub fn fall_leg(roll: u64) -> u16 {
    if roll.is_multiple_of(2) {
        fnv_game::combat::LEFT_MOBILITY
    } else {
        fnv_game::combat::RIGHT_MOBILITY
    }
}

/// The limb hit of a fall of `damage`: [`LEG_SHARE`] of it off leg `leg`, in points.
pub fn leg_hit(leg: u16, damage: f32) -> fnv_game::combat::LimbHit {
    fnv_game::combat::LimbHit { condition: leg, health_percent: 0.0, damage: (damage * LEG_SHARE) as f64, points: true }
}

impl Falls {
    /// One physics step of character `id`. A ground contact ends the tracked fall
    /// and returns its height and airborne seconds.
    pub fn step(&mut self, id: u32, start_z: f32, s: &CharacterStep, dt: f32) -> Option<(f32, f32)> {
        // The loaded save's fall top goes with the player's first step after the load.
        let loaded = if self.player == Some(id) { self.loaded_top.take() } else { None };
        if s.swimming {
            self.open.remove(&id);
            return None;
        }
        let end = s.feet[2];
        if s.grounded {
            let fall = self.open.remove(&id);
            return s.landed_speed.and(fall).map(|fall| {
                let placed = (start_z - fall.last).abs() > PLACED_JUMP;
                let apex = if placed { start_z } else { fall.apex.max(start_z) };
                let height = (apex.max(loaded.unwrap_or(f32::MIN)) - end).max(0.0);
                (height, if placed { 0.0 } else { fall.seconds })
            });
        }
        let fall = self.open.entry(id).or_insert(Airborne { apex: start_z, last: start_z, seconds: 0.0 });
        if (start_z - fall.last).abs() > PLACED_JUMP {
            fall.apex = start_z;
            fall.seconds = 0.0;
        }
        fall.apex = fall.apex.max(start_z).max(end).max(loaded.unwrap_or(f32::MIN));
        fall.last = end;
        fall.seconds += dt;
        None
    }

    /// The top of the player's fall now, when the player is in the air.
    pub fn player_top(&self) -> Option<f32> {
        self.player.and_then(|id| self.open.get(&id)).map(|e| e.apex)
    }

    /// The player's character id, for ResetFallTime.
    pub fn note_player(&mut self, id: u32) {
        self.player = Some(id);
    }

    /// ResetFallTime: the fall is measured from where the character is now
    /// (`fnv_extender::nvse_jip11`) [documented: "as if he had just started falling"].
    pub fn reset(&mut self, actor: FormId) {
        let id = if actor == FormId::PLAYER_REF { self.player } else { Some(actor.0) };
        if let Some(e) = id.and_then(|id| self.open.get_mut(&id)) {
            e.apex = e.last;
        }
    }

    /// End the landing event's airborne intervals at a save load.
    pub(crate) fn reset_landing_airtime(&mut self) {
        for fall in self.open.values_mut() {
            fall.seconds = 0.0;
        }
    }

    /// Forget a character's fall (seated, flying, put down on something).
    pub fn forget(&mut self, id: u32) {
        self.open.remove(&id);
    }
}

pub struct FallsPlugin;

impl Plugin for FallsPlugin {
    fn build(&self, app: &mut App) {
        crate::save::add_save_hook(app, FALL_SAVE_HOOK);
        app.init_resource::<Falls>().add_message::<Fell>()
            .add_systems(Update, report_landings.in_set(PlaySet::Activation).before(hurt))
            .add_systems(Update, hurt.in_set(PlaySet::Activation).after(crate::combat::CombatSteps).run_if(resource_exists::<SimState>).run_if(resource_exists::<CombatStats>).run_if(resource_exists::<HitFeedback>));
    }
}

/// The top of the player's fall when a save is made in the air (a height in game units),
/// kept with the save; a loaded one is used only under the player's Keep Fall Height on
/// Load tweak, else the fall counts from where the load put the player, as before
/// [design: docs/design/tweaks.md].
pub const FALL_SAVE_HOOK: crate::save::SaveHook = crate::save::SaveHook {
    key: "player_fall_top",
    save: |w| w.get_resource::<Falls>()?.player_top().map(serde_json::Value::from),
    load: |w, v| {
        let keep = w.get_resource::<crate::tweaks::TweakSettings>().is_some_and(|t| t.keep_fall_height_on_load);
        let top = v.as_f64().map(|t| t as f32).filter(|t| keep && t.is_finite());
        if let Some(mut f) = w.get_resource_mut::<Falls>() {
            f.loaded_top = top;
        }
    },
    remap: None,
};

fn report_landings(mut fell: MessageReader<Fell>, mut sim: Option<ResMut<SimState>>, mut script: Option<ResMut<ScriptState>>) {
    let Some((rt, sim)) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.has_itr_actor_landed_handlers()).zip(sim.as_deref_mut()) else {
        fell.clear();
        return;
    };
    for landing in fell.read().filter(|landing| landing.air_time > 0.0) {
        with_world(rt, sim, |rt| rt.game.itr_actor_landed(landing.actor, landing.air_time));
    }
}

/// The body part locations a deadly fall takes off with the Fall Deaths Cause
/// Dismemberment tweak: Left Leg 1 and Right Leg 1 (`fnv_combat::data` part types) [design: docs/design/tweaks.md].
const FALL_DISMEMBER_LOCATIONS: [i32; 2] = [7, 10];

fn landing_damage(script: Option<&mut ScriptState>, sim: &mut SimState, actor: FormId, rules: FallRules, height: f32, mult: f64) -> f32 {
    crate::codemods::hook(script, sim, fnv_game::code_mod::Hook::FallDamage { actor }, rules.damage(height) * mult as f32)
}

/// Apply the falls' damage.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn hurt(
    mut falls: ResMut<Falls>,
    mut fell: MessageReader<Fell>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    (mut stats, mut feedback): (ResMut<CombatStats>, ResMut<HitFeedback>),
    mut hud: Option<ResMut<HudMessage>>,
    mut messages: MessageWriter<ActorHit>,
    play: Option<Res<crate::PlayWorld>>,
    (sfx, mut sounds): (Option<Res<Sfx>>, MessageWriter<PlaySound>),
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    (mut dm, combat, parts): (Option<ResMut<crate::dismember::Dismemberment>>, Option<Res<crate::combat::Combat>>, Option<Res<crate::hitvol::ActorParts>>),
) {
    // The player's tweak: no hard-landing sound for the player in god mode [design: docs/design/tweaks.md].
    let quiet_god = tweaks.as_ref().is_some_and(|t| t.god_mode_quiet_landing) && crate::combat::god_mode();
    // ResetFallTime's actors (`fnv_extender::nvse_jip11`).
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        for a in rt.game.take_fall_resets() {
            falls.reset(a);
        }
    }
    for f in fell.read() {
        let rules = *falls.rules.get_or_insert_with(|| FallRules::from_world(&sim.world));
        // The player's tweak: Endurance raises the safe height [design: docs/design/tweaks.md].
        let per = script.as_deref().and_then(|s| s.rt.as_ref()).map_or(0.0, |rt| rt.game.tweaks.fall_height_per_endurance);
        let rules = if per != 0.0 && f.actor == FormId::PLAYER_REF {
            let end = script.as_deref_mut().and_then(|s| s.rt.as_mut()).and_then(|rt| fnv_game::functions::actor_value(&mut rt.game, FormId::PLAYER_REF, fnv_game::actor_values::ENDURANCE).ok()).unwrap_or(5.0) as f32;
            FallRules { min: rules.min * (1.0 + per * (end - 5.0)).max(0.1), ..rules }
        } else {
            rules
        };
        // ITR's SetFallDamageMult: the actor's multiplier, else the global one
        // (`fnv_extender::nvse_itr1`, docs/spec-notes/ext-itr.md §2).
        let mult = script.as_deref().and_then(|s| s.rt.as_ref()).map_or(1.0, |rt| rt.game.fall_damage_mult(f.actor));
        // The player's tweak scales the fall in power armour [design: docs/design/tweaks.md].
        let armored = tweaks.as_ref().map_or(1.0, |t| t.power_armor_fall_damage).ne(&1.0) && crate::tweaks::wears_power_armor(&sim.world, f.actor);
        let mult = if armored { mult * f64::from(tweaks.as_ref().map_or(1.0, |t| t.power_armor_fall_damage)) } else { mult };
        let dmg = landing_damage(script.as_deref_mut(), &mut sim, f.actor, rules, f.height, mult);
        // The player's tweak: a fall of at least the tweak's height on a crippled leg says
        // the player's pain line, the damage's own chance aside [design: docs/design/tweaks.md].
        if f.actor == FormId::PLAYER_REF {
            if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                let at = rt.game.tweaks.crippled_fall_pain;
                if at > 0.0 && f.height >= at && crate::script::with_world(rt, &mut sim, |rt| crippled_leg(&mut rt.game)) {
                    let said = crate::script::with_world(rt, &mut sim, |rt| rt.game.combat_line(FormId::PLAYER_REF, None, "Hit"));
                    info!("falls: the player lands on a crippled leg from {:.0} units: pain line {} (tweak)", f.height, if said.is_some() { "said" } else { "none found" });
                }
            }
        }
        if dmg <= 0.0 {
            debug!("falls: {} lands from {:.0} units, no damage (from {:.0})", f.actor, f.height, rules.min);
            continue;
        }
        if f.actor != FormId::PLAYER_REF {
            if let (Some(w), Some(play)) = (sim.world.worldspace_of(f.actor), play.as_deref()) {
                let spared = *falls.no_npc_damage.entry(w.0).or_insert_with(|| crate::pipboy::data::read::world_flags(play.0.lo, play.0.schema, w.0) & WORLD_NO_NPC_FALL_DAMAGE != 0);
                if spared {
                    info!("falls: {} lands from {:.0} units: no damage, worldspace {w} does not allow NPC fall damage ({dmg:.1} spared)", f.actor, f.height);
                    continue;
                }
            }
        }
        // The hard landing's sound.
        if let Some(sfx) = sfx.as_deref().filter(|_| !(quiet_god && f.actor == FormId::PLAYER_REF)) {
            let found = *falls.sounds.get_or_insert_with(|| [HARD_LANDING_HEAVY, HARD_LANDING_LIGHT].map(|e| sfx.forms.sounds.iter().find(|(_, s)| s.edid.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(e))).map(|(f, _)| *f)));
            let heavy = fnv_game::combat::worn_armor_class(&sim.world, f.actor) == fnv_sim::forms::ArmorClass::Heavy;
            let (edid, sound) = if heavy { (HARD_LANDING_HEAVY, found[0]) } else { (HARD_LANDING_LIGHT, found[1]) };
            match sound {
                Some(sound) => {
                    let at = (f.actor != FormId::PLAYER_REF).then_some(f.feet);
                    info!("falls: {} hard landing, sound {edid}", f.actor);
                    sounds.write(PlaySound { sound, at });
                }
                None => warn!("falls: no sound {edid} in the plugins"),
            }
        }
        let roll = falls.rng.get_or_insert_with(|| ChaCha8Rng::seed_from_u64(0xFA11_1E65)).next_u64();
        let leg = fall_leg(roll);
        let info = fnv_game::combat::HitInfo { location: -1, limb: Some(leg_hit(leg, dmg)), ..Default::default() };
        let r = apply_hit(script.as_deref_mut(), &mut sim, f.actor, dmg, info, &mut stats, &mut feedback, hud.as_deref_mut(), &mut messages, &[], false, None);
        match &r {
            Some(r) => info!(
                "falls: {} lands from {:.0} units: {dmg:.1} fall damage, {:.1} dealt, health {:.0}/{:.0}{}",
                f.actor,
                f.height,
                r.dealt,
                r.health,
                r.max_health,
                if r.immune { " (immune: god mode)" } else if r.died { ", dead" } else { "" }
            ),
            None => info!("falls: {} lands from {:.0} units: {dmg:.1} fall damage (no script runtime)", f.actor, f.height),
        }
        // The player's tweak: a fall that kills takes the legs off [design: docs/design/tweaks.md].
        let killed = r.as_ref().is_some_and(|r| r.died);
        if killed && f.actor != FormId::PLAYER_REF && script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.fall_deaths_dismember) {
            if let (Some(dm), Some(c), Some(parts)) = (dm.as_deref_mut(), combat.as_deref(), parts.as_deref()) {
                for location in FALL_DISMEMBER_LOCATIONS {
                    if let Some(check) = crate::dismember::scripted_check(c, parts, &sim, f.actor, location, None, None) {
                        dm.checks.push(check);
                    }
                }
                info!("falls: {} died of the fall: its legs go (tweak)", f.actor);
            }
        }
        if let Some(((code, condition), crippled)) = r.and_then(|r| r.limb.map(|l| (l, r.crippled))) {
            let side = if code == fnv_game::combat::LEFT_MOBILITY { "left" } else { "right" };
            info!("falls: {} {side} leg condition {condition:.1}{}", f.actor, if crippled { ", crippled" } else { "" });
        }
    }
}

/// Whether either of the player's legs is crippled.
fn crippled_leg(g: &mut fnv_game::Game) -> bool {
    [fnv_game::combat::LEFT_MOBILITY, fnv_game::combat::RIGHT_MOBILITY].into_iter().any(|c| g.is_crippled(FormId::PLAYER_REF, c))
}

#[cfg(test)]
mod tests {
    #[path = "itr_actor_landed.rs"]
    mod itr_actor_landed;

    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn fall_damage_uses_the_code_mod_hook_after_landing_rules() {
        let mut script = ScriptState::over_no_plugins();
        let mut sim = crate::codemods::m3b_tests::sim();
        let rules = FallRules::default();
        let actor = FormId(20);
        let height = 700.0;
        let multiplier = 1.23456789;
        let base = rules.damage(height) * multiplier as f32;
        assert_eq!(landing_damage(Some(&mut script), &mut sim, actor, rules, height, multiplier).to_bits(), base.to_bits());
        crate::codemods::m3b_tests::load_hooks(&mut script);
        assert_eq!(landing_damage(Some(&mut script), &mut sim, actor, rules, height, multiplier), 12.25);
    }

    fn step(z: f32, grounded: bool, landed: Option<f32>, swimming: bool) -> CharacterStep {
        CharacterStep { feet: [0.0, 0.0, z], grounded, sliding: false, landed_speed: landed, jump_started: false, gap: 0.0, swimming, touched: Vec::new() }
    }

    #[test]
    fn damage_fits_the_capture() {
        let r = FallRules::default();
        assert_eq!(r.damage(300.0), 0.0);
        assert_eq!(r.damage(600.0), 0.0);
        // sw_fall_breath: 695.6 -> 46.7, 1495.4 -> 1858.6, 2995.3 -> 9419.6 (within 1 %).
        for (h, want) in [(695.6, 46.7), (1495.4, 1858.6), (2995.3, 9419.6)] {
            let got = r.damage(h);
            assert!((got - want).abs() / want < 0.01, "{h}: {got} vs {want}");
        }
    }

    #[test]
    fn one_leg_takes_half_the_fall() {
        use fnv_game::combat::{LEFT_MOBILITY, RIGHT_MOBILITY};
        // o6_00: Health -49.88 at +700, the right leg -24.94.
        let l = leg_hit(RIGHT_MOBILITY, 49.88);
        assert!(l.points && l.condition == RIGHT_MOBILITY);
        assert!((l.damage - 24.94).abs() < 1e-3);
        // The pick takes both legs.
        let mut rng = ChaCha8Rng::seed_from_u64(0xFA11_1E65);
        let legs: Vec<u16> = (0..16).map(|_| fall_leg(rng.next_u64())).collect();
        assert!(legs.contains(&LEFT_MOBILITY) && legs.contains(&RIGHT_MOBILITY));
    }

    #[test]
    fn height_is_from_the_top_of_the_fall() {
        let mut f = Falls::default();
        // A jump: up 60 from 100, then down to 0 (a ledge 100 below).
        assert_eq!(f.step(1, 100.0, &step(130.0, false, None, false), DT), None);
        assert_eq!(f.step(1, 130.0, &step(160.0, false, None, false), DT), None);
        assert_eq!(f.step(1, 160.0, &step(80.0, false, None, false), DT), None);
        let (h, _) = f.step(1, 80.0, &step(0.0, true, Some(500.0), false), DT).expect("landed");
        assert!((h - 160.0).abs() < 1e-3);
        // Walking on: no fall.
        assert_eq!(f.step(1, 0.0, &step(0.0, true, None, false), DT), None);
    }

    #[test]
    fn a_loaded_fall_top_counts_for_the_player_once() {
        let mut f = Falls::default();
        f.note_player(14);
        // Saved falling from 900; loaded, the player is put at 500 in the air.
        f.loaded_top = Some(900.0);
        f.step(14, 500.0, &step(490.0, false, None, false), DT);
        assert_eq!(f.player_top(), Some(900.0));
        let (h, _) = f.step(14, 490.0, &step(0.0, true, Some(800.0), false), DT).expect("landed");
        assert!((h - 900.0).abs() < 1e-3);
        // Only once, and only for the player.
        f.loaded_top = Some(900.0);
        f.step(5, 500.0, &step(490.0, false, None, false), DT);
        assert_eq!(f.loaded_top, Some(900.0));
        f.step(14, 100.0, &step(90.0, false, None, false), DT);
        f.step(14, 90.0, &step(80.0, false, None, false), DT);
        assert_eq!(f.player_top(), Some(900.0));
        f.step(14, 80.0, &step(0.0, true, Some(10.0), false), DT);
        f.step(14, 100.0, &step(90.0, false, None, false), DT);
        assert_eq!(f.player_top(), Some(100.0));
    }

    #[test]
    fn water_and_placement() {
        let mut f = Falls::default();
        f.step(2, 2000.0, &step(1990.0, false, None, false), DT);
        // Into the water: forgotten.
        assert_eq!(f.step(2, 1990.0, &step(0.0, false, None, true), DT), None);
        assert_eq!(f.step(2, 0.0, &step(0.0, true, Some(10.0), false), DT), None);
        // Falling from 3000, put at 700 mid-air: the fall counts from 700.
        f.step(3, 3000.0, &step(2990.0, false, None, false), DT);
        f.step(3, 700.0, &step(690.0, false, None, false), DT);
        let (h, _) = f.step(3, 690.0, &step(0.0, true, Some(900.0), false), DT).expect("landed");
        assert!((h - 700.0).abs() < 1e-3);
    }
}
