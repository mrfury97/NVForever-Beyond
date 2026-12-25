//! Time passing for the player's body: Hardcore's needs (dehydration, hunger, sleep
//! deprivation) rising with time, the stages of rads and of the needs (their actor
//! effects), and the hours of a wait or a sleep advancing active effects and needs
//! (docs/spec-notes/aid-items.md §6, §11).
//!
//! - **Needs rise** in Hardcore mode only, by one point every `rate` seconds of game-mode
//!   time, `rate` being `fHCStarvationRate` (25 in FalloutNV.esm) for hunger and
//!   `fHCSleepDeprivationRate` (50) for sleep deprivation [observed: the two settings
//!   and their values; hypothesis: the unit. The game's help says dehydration rises
//!   fastest, starvation slower and sleep deprivation slowest ("HelpHardcoreNeeds",
//!   documented in the masters), so the larger number is the slower need: a number of
//!   seconds per point]. Dehydration's rate is in no master [observed]: the code reads
//!   `fHCDehydrationRate` if a plugin has it [hypothesis: the name, by analogy] and else
//!   takes [`DEHYDRATION_RATE`], 10 s [documented: the owner's Hardcore table,
//!   2026-10-23, "~12/h (1 every 10s)"; the same table gives hunger "1 every 25s" and
//!   sleep "1 every 50s", which the two settings agree with].
//! - **Waiting and sleeping** "will also affect your needs" [documented: the help
//!   message]: an hour waited counts as the seconds of play in which an hour passes at
//!   the TimeScale (3600 / 30 = 120 s) for the effects' timers [hypothesis]. Each need
//!   rises by whole points an hour, the hour's seconds over its rate rounded down
//!   (120 / 10, 25, 50 = 12, 4, 2) [observed: the owner, 2026-10-31, Hardcore save from
//!   all needs at 0, Pip-Boy values: 3 hours waited gave H2O 36, FOD 12, SLP 6
//!   (observer-checks.md item 4, #1177); hypothesis: the rounding down]. An hour slept
//!   first lowers sleep deprivation by [`SLEEP_RECOVERY_PER_HOUR`] (never below 0)
//!   [documented: the owner's Hardcore table, 2026-10-23, "~ -60/h Sleep"] and then
//!   raises it by the hour's points as a wait does [observed: 3 hours slept from 0 gave
//!   SLP 2, H2O 36, FOD 12, the same owner's check; hypothesis: the order, which is
//!   what leaves 2 and not 0; one case].
//! - **Stages**: RADS, DEHY, HUNG and SLPD records give from which value each stage holds
//!   and its actor effect (200 Minor … 1000 Fatal). The player has the effect of the
//!   highest stage reached, added as AddSpell adds it, and loses it when the value drops
//!   below [hypothesis]. Rads' stages hold in every mode, the needs' only in Hardcore
//!   [hypothesis: radiation sickness is no Hardcore feature; the needs' stage effects
//!   are taken away when Hardcore is turned off]. Turning Hardcore off also sets the
//!   needs back to 0 [owner 2026-10-25].
//! - **Sleep heals crippled limbs** outside Hardcore: an hour slept takes away all the
//!   damage of the player's limb conditions [observed: FalloutNV.esm MESG
//!   `HelpHealingLimbs`, "to heal a crippled limb, you have three choices: sleep in a
//!   bed, find a doctor, or use a Stimpak"; "In Hardcore Mode, you may only heal crippled
//!   limbs by using Doctor's Bags or by visiting a doctor"; hypothesis: the first hour
//!   heals them all] (docs/spec-notes/crippled-limbs.md §6). The same sleep restores
//!   all Health; in Hardcore it heals neither [observed: the owner, 2026-10-31, "outside
//!   Hardcore a sleep restores Health and every crippled limb in full"; #1177].
//! - Only the player has needs here [design].

use crate::aid::{AidExpiryMode, DEHYDRATION, HUNGER, RAD_LEVEL, SLEEP_DEPRIVATION};
use crate::combat::setting;
use crate::functions::actor as fa;
use crate::game::Game;
use crate::trace::EventKind;
use fnv_sim::FormId;

/// Seconds of play per point of dehydration when no plugin sets the rate [documented:
/// the owner's Hardcore table, 2026-10-23, "1 every 10s", about 12 an hour; no master
/// has the setting. Before, a guess of 12.5]. The fastest need, as the help message says.
pub const DEHYDRATION_RATE: f64 = 10.0;

/// Points of sleep deprivation an hour of sleep takes away [documented: the owner's
/// Hardcore table, 2026-10-23, "~ -60/h Sleep"; nothing in the masters says. Before, a
/// guess of 100].
pub const SLEEP_RECOVERY_PER_HOUR: f64 = 60.0;

/// The needs, their rate settings and the rates used without them.
pub const NEEDS: [(u16, &str, f64); 3] = [
    (DEHYDRATION, "fHCDehydrationRate", DEHYDRATION_RATE),
    (HUNGER, "fHCStarvationRate", 25.0),
    (SLEEP_DEPRIVATION, "fHCSleepDeprivationRate", 50.0),
];

/// The TimeScale used when the world has none (game seconds per real second).
const DEFAULT_TIME_SCALE: f64 = 30.0;

/// What passing hours did ([`Game::pass_hours`], [`Game::pass_wait_hours`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Passed {
    /// The seconds of play the hours stood for.
    pub seconds: f64,
    /// The needs before and after (Hardcore only).
    pub needs: Vec<(u16, f64, f64)>,
    /// Effects on the player that ended meanwhile.
    pub effects_ended: usize,
    /// Crippled limbs the sleep healed (condition codes).
    pub limbs_healed: Vec<u16>,
    /// The Health the sleep restored (outside Hardcore).
    pub health_restored: f64,
}

/// Points of a need for `step` hour(s) whose whole hour's share is `share` points: whole
/// points of a share of one or more, else the share added to `carry` and its whole points
/// taken out ([`Game::need_hour_points`]).
pub fn hour_points(share: f64, step: f64, carry: &mut f64) -> f64 {
    if share >= 1.0 {
        return share.floor() * step;
    }
    *carry += share * step;
    let whole = (*carry + 1e-9).floor();
    *carry = (*carry - whole).max(0.0);
    whole
}

impl Game<'_> {
    /// Whether Hardcore mode is on (SetHardcore, else the configuration).
    pub fn hardcore(&self) -> bool {
        self.player.hardcore.unwrap_or(self.world.config().hardcore)
    }

    /// Turn Hardcore mode on or off (SetHardcore): the needs, and the weight of
    /// ammunition, which the simulation counts by its own switch
    /// (`fnv_sim::World::set_hardcore`) [observed: FalloutNV.esm's Hardcore help text,
    /// "ammunition has weight"]. Turning it off marks the game as not always Hardcore
    /// (IsAlwaysHardcore). Turning it off also clears the needs (dehydration, hunger,
    /// sleep deprivation back to 0) and takes away their stages' effects at once
    /// [owner 2026-10-25: "turning off hardcore mode needs to clear all hardcore values
    /// and negative effects"]; turned on again, the needs start from nothing.
    pub fn set_hardcore(&mut self, on: bool) {
        self.player.hardcore = Some(on);
        self.player.hardcore_was_off |= !on;
        self.world.set_hardcore(on);
        if !on {
            let p = FormId::PLAYER_REF;
            for (code, _, _) in NEEDS {
                let _ = fa::set_current(self, p, code, 0.0);
            }
            self.player.need_carry.clear();
            self.update_need_stages();
        }
    }

    /// Seconds of play per point of a need.
    pub fn need_rate(&self, code: u16) -> f64 {
        NEEDS.iter().find(|n| n.0 == code).map_or(f64::INFINITY, |&(_, name, default)| setting(self, name, default)).max(1e-3)
    }

    /// Raise (or, negative, lower) a need of the player, never below 0.
    pub(crate) fn shift_need(&mut self, code: u16, by: f64) {
        if by != 0.0 {
            let _ = fa::shift_growing_or_base(self, FormId::PLAYER_REF, code, by);
        }
    }

    /// One frame of game-mode time for the player's needs and stages.
    pub(crate) fn tick_needs(&mut self, dt: f64) {
        if self.hardcore() && dt > 0.0 {
            for (code, _, _) in NEEDS {
                let rate = self.need_rate(code);
                self.shift_need(code, dt / rate);
            }
        }
        self.update_need_stages();
    }

    /// The game's TimeScale (game seconds per second of play).
    pub fn time_scale(&self) -> f64 {
        self.world.time_scale().filter(|s| *s > 0.0).unwrap_or(DEFAULT_TIME_SCALE)
    }

    /// Points a need rises in `step` (at most one) hour waited or slept: the hour's share,
    /// its seconds of play over the need's rate, rounded down to whole points (module
    /// notes). A share under one point (TimeScale above 72 for sleep deprivation) would
    /// round to nothing, so it builds up from hour to hour instead and gives a point
    /// whenever a whole one is reached [design: keeps the long-run rate; the original at
    /// TimeScale 30, where every share is over one point, is matched as before].
    pub fn need_hour_points(&mut self, code: u16, step: f64) -> f64 {
        let share = 3600.0 / self.time_scale() / self.need_rate(code);
        hour_points(share, step, self.player.need_carry.entry(code).or_default())
    }

    /// `hours` of a wait or a sleep have passed on the clock (the caller moved the
    /// calendar): active effects advance by the seconds of play those hours stand for,
    /// needs rise (Hardcore) hour by hour, a sleep lowers sleep deprivation, and stages
    /// follow. A sleep outside Hardcore restores Health and heals crippled limbs.
    pub fn pass_hours(&mut self, hours: f64, sleeping: bool) -> Passed {
        self.pass_hours_healing(hours, sleeping, true)
    }

    /// As [`Game::pass_hours`]; `heal` false keeps a sleep from healing (the Sleep
    /// Healing Min Duration tweak before its hours are slept, docs/design/tweaks.md).
    pub fn pass_hours_healing(&mut self, hours: f64, sleeping: bool, heal: bool) -> Passed {
        self.pass_hours_inner(hours, sleeping, heal, None)
    }

    /// Advance one menu Wait step (the menu calls once per hour). Unlike generic
    /// clock advancement, a proven Health/END pair due in this step can expire jointly.
    pub fn pass_wait_hours(&mut self, hours: f64) -> Passed {
        self.pass_hours_inner(hours, false, false, Some(AidExpiryMode::Wait))
    }

    fn pass_hours_inner(
        &mut self,
        hours: f64,
        sleeping: bool,
        heal: bool,
        aid_expiry: Option<AidExpiryMode>,
    ) -> Passed {
        let seconds = hours.max(0.0) * 3600.0 / self.time_scale();
        let p = FormId::PLAYER_REF;
        let started: Vec<u32> = self.effects.iter().filter(|e| e.target == p).map(|e| e.id).collect();
        self.advance_effects_with_aid_expiry(seconds, aid_expiry);
        // Explosions' radiation zones fade over the hours waited too (radiation.md §2.1).
        self.age_radiation_zones(seconds);
        let effects_ended = started.iter().filter(|id| !self.effects.iter().any(|e| e.id == **id)).count();
        let mut needs = Vec::new();
        if self.hardcore() {
            let from: Vec<f64> = NEEDS.iter().map(|n| fa::actor_value(self, p, n.0).unwrap_or(0.0)).collect();
            let mut left = hours.max(0.0);
            while left > 0.0 {
                let step = left.min(1.0);
                left -= step;
                for (code, _, _) in NEEDS {
                    if sleeping && code == SLEEP_DEPRIVATION {
                        self.shift_need(code, -SLEEP_RECOVERY_PER_HOUR * step);
                    }
                    let by = self.need_hour_points(code, step);
                    self.shift_need(code, by);
                }
            }
            for (i, (code, _, _)) in NEEDS.into_iter().enumerate() {
                needs.push((code, from[i], fa::actor_value(self, p, code).unwrap_or(0.0)));
            }
        }
        self.update_need_stages();
        // The player's Hardcore Tweaks set that rule apart from the mode [design:
        // docs/design/tweaks.md].
        let sleep_heals = if self.tweaks.hardcore_tweaks { self.tweaks.hardcore_sleep_heals } else { !self.hardcore() };
        let healing = heal && sleeping && hours > 0.0 && sleep_heals;
        let limbs_healed = if healing { self.heal_limbs(p) } else { Vec::new() };
        let health_restored = if healing { self.restore_health(p) } else { 0.0 };
        self.emit(EventKind::TimePassed { hours, seconds, sleeping });
        Passed { seconds, needs, effects_ended, limbs_healed, health_restored }
    }

    /// Take away the damage of every limb condition of `r`; the crippled ones healed.
    pub fn heal_limbs(&mut self, r: FormId) -> Vec<u16> {
        let crippled: Vec<u16> = crate::combat::LIMB_CONDITIONS.filter(|&c| self.is_crippled(r, c)).collect();
        if let Some(e) = self.extra.get_mut(&r) {
            for code in crate::combat::LIMB_CONDITIONS {
                e.av_damage.remove(&code);
            }
        }
        crippled
    }

    /// Take away all the damage to `r`'s Health; the amount restored.
    pub fn restore_health(&mut self, r: FormId) -> f64 {
        let code = crate::actor_values::HEALTH;
        let d = fa::damage(self, r, code);
        fa::restore(self, r, code, d);
        d
    }

    /// Threshold for a radiation or Hardcore need stage: `SetHardcoreStageThreshold`
    /// override when present, else the authored stage threshold.
    pub(crate) fn stage_threshold(&self, stage: FormId, authored: u32) -> u32 {
        self.jip2.stage_thresholds.get(&stage).copied().unwrap_or(authored)
    }

    /// The player gets the effect of the stage each need (and rads) has reached, and
    /// loses that of a stage left.
    pub(crate) fn update_need_stages(&mut self) {
        for code in [RAD_LEVEL, DEHYDRATION, HUNGER, SLEEP_DEPRIVATION] {
            self.update_need_stage(code);
        }
    }

    pub fn update_need_stage(&mut self, code: u16) {
        let data = self.data;
        let p = FormId::PLAYER_REF;
        let Some(stages) = data.need_stages.get(&code) else { return };
        let hardcore = self.hardcore();
        let held = self.player.need_stages.get(&code).copied();
        let value = fa::actor_value(self, p, code).unwrap_or(0.0);
        let want = if code == RAD_LEVEL || hardcore { stages.iter().rev().find(|s| value >= self.stage_threshold(s.stage, s.threshold) as f64) } else { None };
        if want.map(|s| s.stage) == held {
            return;
        }
        if let Some(old) = held.and_then(|h| stages.iter().find(|s| s.stage == h)) {
            // The record's effect and SetHardcoreStageEffect's (`crate::nvse_jip11`).
            let gone: Vec<FormId> = [Some(old.spell), self.stage_spell(old.stage, old.spell)].into_iter().flatten().collect();
            if let Some(x) = self.extra.get_mut(&p) {
                x.spells.retain(|s| !gone.contains(s));
            }
            self.dispel(p, None, |e| gone.contains(&e.source));
        }
        match want {
            Some(s) => {
                self.player.need_stages.insert(code, s.stage);
                if let Some(spell) = self.stage_spell(s.stage, s.spell) {
                    self.add_spell(p, spell);
                }
            }
            None => {
                self.player.need_stages.remove(&code);
            }
        }
        self.emit(EventKind::NeedStage { actor: p, value: code, level: value, stage: want.map(|s| s.stage), spell: want.map(|s| s.spell) });
        // The masters' words for a dehydration or sleep stage changing, in the corner
        // [observed: FalloutNV.esm sDehydrationIncrease / Decrease / NotSick,
        // sSleepDeprevationIncrease / Decrease / NotSick; hypothesis: which change says
        // which, and that hunger and radiation say nothing (no such settings); observer
        // check 194]. The player's Disable Needs Messages tweak keeps them off
        // [design: docs/design/tweaks.md].
        let pos = |s: Option<FormId>| s.and_then(|s| stages.iter().position(|x| x.stage == s));
        let change = need_change(pos(held), pos(want.map(|s| s.stage)));
        let prefix = match code {
            DEHYDRATION if !self.tweaks.no_dehydration_messages => Some("sDehydration"),
            SLEEP_DEPRIVATION if !self.tweaks.no_sleep_messages => Some("sSleepDeprevation"),
            _ => None,
        };
        if let (Some(prefix), Some(change)) = (prefix, change) {
            let name = format!("{prefix}{change}");
            if let Some(fnv_sim::settings::Setting::Str(text)) = self.world.setting_value(&name).cloned() {
                if !text.trim().is_empty() {
                    // The player's Custom Popup Icons tweak gives the line a picture.
                    let icon = self.tweaks.need_icons.then(|| need_icon(code)).flatten().map(str::to_string);
                    self.emit(EventKind::NoteShown { text, icon, seconds: NEED_NOTE_SECONDS });
                }
            }
        }
    }
}

/// The picture a need's message has under the player's Custom Popup Icons tweak: the
/// masters' water for dehydration, their Healing Rate for sleep (rest heals) [design: our
/// picks among the interface's icons; the tweak names none].
pub fn need_icon(code: u16) -> Option<&'static str> {
    match code {
        DEHYDRATION => Some(r"Interface\Icons\PipboyImages_small\Items_small\glow_items_water.dds"),
        SLEEP_DEPRIVATION => Some(r"Interface\Icons\PipboyImages_small\Derived Statistics_small\glow_healing_rate.dds"),
        _ => None,
    }
}

/// How long a need's message shows, seconds [design].
const NEED_NOTE_SECONDS: f32 = 3.0;

/// The setting's last word for a need's stage moving from place `from` to `to` among its
/// stages (`None`: no stage): `Increase` going up, `Decrease` going down to another stage,
/// `NotSick` leaving the last; nothing when it stays [hypothesis, observer check 194].
pub fn need_change(from: Option<usize>, to: Option<usize>) -> Option<&'static str> {
    match (from, to) {
        (None, Some(_)) => Some("Increase"),
        (Some(a), Some(b)) if b > a => Some("Increase"),
        (Some(a), Some(b)) if b < a => Some("Decrease"),
        (Some(_), None) => Some("NotSick"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_change_picks_its_message() {
        assert_eq!(need_change(None, Some(0)), Some("Increase"));
        assert_eq!(need_change(Some(0), Some(2)), Some("Increase"));
        assert_eq!(need_change(Some(2), Some(1)), Some("Decrease"));
        assert_eq!(need_change(Some(1), None), Some("NotSick"));
        assert_eq!(need_change(Some(1), Some(1)), None);
    }

    #[test]
    fn the_masters_rates_make_dehydration_fastest_and_sleep_slowest() {
        let rate = |c: u16| NEEDS.iter().find(|n| n.0 == c).unwrap().2;
        assert!(rate(DEHYDRATION) < rate(HUNGER) && rate(HUNGER) < rate(SLEEP_DEPRIVATION));
        // An hour waited at TimeScale 30 is 120 s of play: 4.8 points of hunger, which
        // waits and sleeps round down to 4.
        assert!((120.0 / rate(HUNGER) - 4.8).abs() < 1e-9);
    }

    #[test]
    fn a_share_under_a_point_builds_up_over_the_hours() {
        // TimeScale 120: an hour is 30 s of play, 0.6 of a point of sleep deprivation;
        // ten hours give 6, not 0.
        let mut carry = 0.0;
        let hours: Vec<f64> = (0..10).map(|_| hour_points(3600.0 / 120.0 / 50.0, 1.0, &mut carry)).collect();
        assert_eq!(hours, [0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0]);
        // At TimeScale 30 hunger's 4.8 stays 4 an hour, as the original gave (#1177).
        let mut carry = 0.0;
        assert_eq!((0..3).map(|_| hour_points(4.8, 1.0, &mut carry)).sum::<f64>(), 12.0);
        assert_eq!(carry, 0.0);
    }
}
