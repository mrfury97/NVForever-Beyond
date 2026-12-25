//! Which of a creature's body weapons it fights with (docs/design/combat-ai.md §19).
//!
//! A creature's "Embedded Weapon" records ("Checked if the weapon is a built in part of
//! the creature" [documented: GECK wiki Weapons]) are its arms: Mister Handy's buzzsaw
//! and flamer, Mister Gutsy's plasma gun and flamer, a protectron's hand and head lasers.
//! A creature with its own bite or swipe has that as one more arm (a fire gecko's bite
//! beside its flame). How the original picks among them is not documented; the rule here
//! is ours [design], built on the weapons' own ranges: "Min Range: Tells combat AI they
//! don't need to be closer than this value", "Max Range: … they don't want to be any
//! further away than this value" [documented: GECK wiki Weapons].
//!
//! - A melee arm is for a target within [`CLOSE`].
//! - A gun suits a target between its Min Range and its Max Range (0: no limit), and
//!   beyond its own explosion's radius ([`Arm::blast`]): `npc_combat` holds fire at a
//!   target within its blast, so a launcher taken up there would never fire [design;
//!   before, a Hardened Sentry Bot took up its missile launcher at 3 and 420 units, held
//!   fire within its 1000-unit blast and never took up its minigun again, observed
//!   2026-11-05, #1621]. A fresh choice wants the target beyond the blast by
//!   [`KEEP_SLACK`]; the arm in use is kept down to the blast itself, never within it.
//! - The arm in use is kept while the target stays within its band widened by
//!   [`KEEP_SLACK`], so a target on the edge does not make it switch back and forth.
//! - A creature's own attack goes before the gun in use once the target is within the
//!   distance it strikes from ([`Arm::strike`]), and is for a target within that distance
//!   where it is more than [`CLOSE`] [observed: a fire gecko beside a standing player
//!   used its own attack only, never its flame, campaign `creature_blows`, 2026-12-24,
//!   docs/spec-notes/combat-rules.md §10.2, #9836; before, its flame in use was kept
//!   wherever it suited].
//! - Otherwise: a melee arm when one suits; else the gun that suits with the most damage
//!   per second; else, the target beyond every gun's reach, the gun that reaches furthest
//!   (it closes in with it); else, the target nearer than every gun's Min Range, the
//!   melee arm if there is one, else the gun with the smallest Min Range (its blast
//!   counted as one).
//! - An arm that cannot be used (its limb crippled to 0, the caller's rule) is left out;
//!   with none left there is no choice. A combat style's Ranged Only leaves the melee
//!   arms out while a gun can be used ([`restrict_ranged`]). Its Melee Only leaves out the
//!   guns or the melee arms, by the distance and the last shot ([`restrict_melee_first`]).

/// One arm as the choice sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arm {
    /// A blow (a melee weapon, or the creature's own attack) rather than a shot.
    pub melee: bool,
    /// WEAP DNAM Min Range and Max Range, units (0: no limit); unused for melee.
    pub min_range: f32,
    pub max_range: f32,
    /// A creature's own attack: the distance it strikes from, units; 0 when not known, and
    /// for every weapon.
    pub strike: f32,
    /// Its projectile's explosion radius, units: it suits no target nearer (module
    /// notes); 0 without one, or when its combat style has Ignore Damaging Self (as
    /// `npc_combat`'s blast hold has it).
    pub blast: f32,
    /// Damage per second ([`damage_per_second`]), to rank guns that both suit.
    pub dps: f32,
    pub usable: bool,
}

/// A melee arm is for a target within this, units [design: about three body widths of a
/// person, a step and a blow].
pub const CLOSE: f32 = 192.0;

/// The arm in use keeps to its band widened by this share [design].
pub const KEEP_SLACK: f32 = 0.15;

/// Seconds a creature keeps an arm before it may switch again [design], so a target
/// moving about the edge of two bands does not make it switch every frame (each switch
/// plays the new arm's equip clip).
pub const SWITCH_SECONDS: f32 = 1.5;

/// Whether a gun's attack cycle has a magazine to empty and reload (#2739): any weapon
/// in hand does; a creature's embedded weapon (`embedded`) does once its creature's rig
/// is known to have the weapon's reload clip, `reload_clip` its length (nvforever
/// `attack_anims`' `AttackTimes::reloads`). It then reloads by the people's rule, for as
/// long as that clip runs (docs/spec-notes/combat-rules.md §4.1). Without the clip, or
/// until it is known, an embedded gun fires on without a magazine, as all of them did
/// before [design, #2739: the WEAP's Clip Size and Reload Animation are the data's
/// reload; its Reload Time is "Unused" [documented: GECK wiki Weapons], so the clip is the
/// only length. Only the `nvsecuritron`, `protectron` and `smspinebreaker` folders have
/// a reload clip [documented: fnvtool bsa list, Fallout - Meshes.bsa, main session
/// 2026-11-16]; the sentry bot's has none. Whether a creature without the clip pauses in
/// the original is observer check 221].
pub fn has_magazine(embedded: bool, reload_clip: Option<f32>) -> bool {
    !embedded || reload_clip.is_some_and(|len| len > 0.0)
}

/// A weapon's damage per second for the ranking: base damage times projectiles per
/// shot times shots per second (DNAM Attack Shots/Sec, else Fire Rate, else one).
pub fn damage_per_second(base_damage: i32, projectiles: u32, shots_per_sec: f32, fire_rate: f32) -> f32 {
    let rate = if shots_per_sec > 0.0 {
        shots_per_sec
    } else if fire_rate > 0.0 {
        fire_rate
    } else {
        1.0
    };
    base_damage.max(0) as f32 * projectiles.max(1) as f32 * rate
}

/// Whether arm `a` suits a target `d` units away, its band widened by `slack`.
pub fn suits(a: &Arm, d: f32, slack: f32) -> bool {
    if a.melee {
        d <= CLOSE.max(a.strike) * (1.0 + slack)
    } else {
        d >= a.min_range * (1.0 - slack) && d >= blast_floor(a, slack) && (a.max_range <= 0.0 || d <= a.max_range * (1.0 + slack))
    }
}

/// The nearest target a gun's blast lets it suit: the radius widened outward by
/// [`KEEP_SLACK`] less `slack`, so a fresh choice (no slack) wants the target clear of
/// the blast and the arm in use keeps to the radius itself (module notes).
fn blast_floor(a: &Arm, slack: f32) -> f32 {
    a.blast * (1.0 + (KEEP_SLACK - slack).max(0.0))
}

/// The nearest a gun suits: its Min Range or its blast, the further.
fn nearest(a: &Arm) -> f32 {
    a.min_range.max(blast_floor(a, 0.0))
}

/// A combat style's Ranged Only: "the combatant will always use ranged weapons as their
/// primary weapon" [documented: GECK wiki Combat Style]. Its melee arms are left out
/// (made unusable) while one of its guns can be used; with no gun left it still fights
/// with them [design, #2351: ranged as the primary weapon, not the only one].
pub fn restrict_ranged(arms: &mut [Arm]) {
    if arms.iter().any(|a| a.usable && !a.melee) {
        for a in arms.iter_mut().filter(|a| a.melee) {
            a.usable = false;
        }
    }
}

/// Within this distance of a target it can reach, a creature that goes for its own attack
/// first ([`restrict_melee_first`]) starts no shot, units [observed: the original's
/// lakelurk and its king, centaur and evolved centaur and suicide roboscorpion, 2026-12-24,
/// one or two trials a distance: the nearest shots began at 690 to 740 units, one of a
/// lakelurk's at 573, and none came in a fight begun at 750 or nearer; combat-ai.md §19,
/// #9851]. All had nearly the same limit with different weapon records, so it is one number
/// for all, 700 a round one among those shots [hypothesis]; no documented setting or field
/// gives it.
pub const MELEE_FIRST_WITHIN: f32 = 700.0;

/// Whether a gun is a flame ("Flame" projectile) for a target out of reach only: its
/// bearer never gets a shot off on the way to one it can reach. By the weapon's Max Range
/// alone (`max_range`, times the combat style's multiplier; 0: no limit), not its
/// projectile's [observed, 2026-12-24: the fire gecko never flamed a player it could
/// reach, Gojira, whose weapon's Max Range is far longer and whose projectile's is not, did
/// and never struck, #9836; that the Max Range tells them apart is a hypothesis: their
/// weapon lists differ too].
pub fn short_flame(flame: bool, max_range: f32) -> bool {
    flame && max_range > 0.0 && max_range <= MELEE_FIRST_WITHIN
}

/// Seconds from such a creature's last shot to its change of weapon [observed: 2.2 to 2.7,
/// the same trials].
pub const MELEE_FIRST_AFTER_SHOT: f32 = 2.5;

/// A creature with a body gun and an attack of its own whose combat style is Melee Only, or
/// whose guns are [`short_flame`]s (not a Ranged Only one; the caller's rule): which of the two kinds
/// it may use of its target `d` units away, the other left out (made unusable). The gun
/// beyond [`MELEE_FIRST_WITHIN`], until [`MELEE_FIRST_AFTER_SHOT`] is over (`since_shot`,
/// its last shot in this fight) and while no way reaches its target (`out_of_reach`)
/// [observed: with the player on a roof they took it up again]; else its own attack
/// [hypothesis, #9851]. A target that moves off is shot at again beyond the limit widened by
/// [`KEEP_SLACK`] [design: the trials' player stood still]. With only one kind to use,
/// nothing is left out.
pub fn restrict_melee_first(arms: &mut [Arm], d: f32, current: Option<usize>, since_shot: Option<f32>, out_of_reach: bool) {
    let has = |melee: bool| arms.iter().any(|a| a.usable && a.melee == melee);
    if !has(true) || !has(false) {
        return;
    }
    let striking = current.and_then(|i| arms.get(i)).map(|a| a.melee);
    let limit = MELEE_FIRST_WITHIN * if striking == Some(true) { 1.0 + KEEP_SLACK } else { 1.0 };
    let settling = striking == Some(false) && since_shot.is_some_and(|t| t < MELEE_FIRST_AFTER_SHOT);
    let shoots = out_of_reach || d > limit || settling;
    for a in arms.iter_mut().filter(|a| a.melee == shoots) {
        a.usable = false;
    }
}

/// The gun arm to take up when the gun in use (`current`) has spent its magazine, its
/// target `d` units away: the usable gun other than it that suits the distance with the
/// most damage per second; none when there is no such arm (it reloads instead). It is
/// judged by the band an arm in use keeps ([`KEEP_SLACK`]: a blast's radius itself), as a
/// gun of the fight under way, not a fresh choice [design: the observer's bots fired
/// missiles from 1,100-1,330 units, inside a fresh choice's widened blast floor]. A
/// creature with several guns so takes turns with them, a turn lasting one magazine
/// [hypothesis, #2739, fitted to observer check 221: a sentry bot's missile launcher
/// (Clip Size 1) gives one missile a turn, its laser gatling (40) about two bursts, its
/// minigun (255) 6-18 s; combat-rules.md §4.1].
pub fn next_turn(arms: &[Arm], d: f32, current: Option<usize>) -> Option<usize> {
    (0..arms.len())
        .filter(|&i| Some(i) != current && arms[i].usable && !arms[i].melee && suits(&arms[i], d, KEEP_SLACK))
        .max_by(|&a, &b| arms[a].dps.total_cmp(&arms[b].dps))
}

/// Whether a creature with `arms` takes turns with its guns ([`next_turn`]): it can use
/// more than one.
pub fn takes_turns(arms: &[Arm]) -> bool {
    arms.iter().filter(|a| a.usable && !a.melee).count() > 1
}

/// The arm (index into `arms`) to fight a target `d` units away with, `current` the one
/// in use (module notes).
pub fn choose(arms: &[Arm], d: f32, current: Option<usize>) -> Option<usize> {
    let usable: Vec<usize> = (0..arms.len()).filter(|&i| arms[i].usable).collect();
    if usable.is_empty() {
        return None;
    }
    if let Some(own) = usable.iter().copied().find(|&i| arms[i].melee && d <= arms[i].strike) {
        return Some(own);
    }
    if let Some(c) = current.filter(|c| usable.contains(c) && suits(&arms[*c], d, KEEP_SLACK)) {
        return Some(c);
    }
    let melee = usable.iter().copied().find(|&i| arms[i].melee);
    if let Some(m) = melee.filter(|&m| suits(&arms[m], d, 0.0)) {
        return Some(m);
    }
    let guns: Vec<usize> = usable.iter().copied().filter(|&i| !arms[i].melee).collect();
    let by = |key: &dyn Fn(&Arm) -> f32, among: &mut dyn Iterator<Item = usize>| among.max_by(|&a, &b| key(&arms[a]).total_cmp(&key(&arms[b])));
    if let Some(g) = by(&|a| a.dps, &mut guns.iter().copied().filter(|&i| suits(&arms[i], d, 0.0))) {
        return Some(g);
    }
    let reach = |a: &Arm| if a.max_range <= 0.0 { f32::INFINITY } else { a.max_range };
    let beyond_all = guns.iter().all(|&i| d > reach(&arms[i]));
    if beyond_all && !guns.is_empty() {
        return by(&reach, &mut guns.iter().copied());
    }
    melee.or_else(|| by(&|a| -nearest(a), &mut guns.iter().copied()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gun(min: f32, max: f32, dps: f32) -> Arm {
        Arm { melee: false, min_range: min, max_range: max, strike: 0.0, blast: 0.0, dps, usable: true }
    }
    fn blade() -> Arm {
        Arm { melee: true, min_range: 0.0, max_range: 0.0, strike: 0.0, blast: 0.0, dps: 0.0, usable: true }
    }

    /// #2739: a sentry bot's launcher (blast 1000) and gatling take turns where both suit
    /// the target; inside the blast the gatling has no turn to give, and it reloads.
    #[test]
    fn a_spent_gun_hands_its_turn_to_another_that_suits() {
        let launcher = Arm { blast: 1000.0, ..gun(500.0, 0.0, 150.0) };
        let gatling = gun(0.0, 0.0, 400.0);
        let arms = [gatling, launcher];
        assert!(takes_turns(&arms));
        assert_eq!(next_turn(&arms, 1300.0, Some(0)), Some(1));
        assert_eq!(next_turn(&arms, 1300.0, Some(1)), Some(0));
        assert_eq!(next_turn(&arms, 1100.0, Some(0)), Some(1), "outside the blast itself");
        assert_eq!(next_turn(&arms, 600.0, Some(0)), None, "the launcher's blast");
        assert!(!takes_turns(&[gatling, blade()]));
        assert!(!takes_turns(&[gatling, Arm { usable: false, ..launcher }]));
    }

    #[test]
    fn a_flame_is_short_by_its_weapons_max_range() {
        assert!(short_flame(true, 600.0));
        assert!(!short_flame(true, 5000.0));
        assert!(!short_flame(true, 0.0), "no limit");
        assert!(!short_flame(false, 600.0), "not a flame");
    }

    #[test]
    fn melee_first_shoots_from_afar_and_at_a_target_out_of_reach() {
        // A made-up gun that reaches less far than the limit, and an attack of its own.
        let arms = [gun(100.0, 500.0, 10.0), Arm { strike: 150.0, ..blade() }];
        let pick = |d: f32, current: Option<usize>, since_shot: Option<f32>, out: bool| {
            let mut a = arms;
            restrict_melee_first(&mut a, d, current, since_shot, out);
            choose(&a, d, current)
        };
        let (fires, strikes) = (Some(0), Some(1));
        // From afar the gun, whatever its Max Range; within the limit its own attack.
        assert_eq!(pick(2000.0, None, None, false), fires);
        assert_eq!(pick(710.0, fires, None, false), fires);
        assert_eq!(pick(690.0, fires, None, false), strikes);
        // Not before its last shot is over.
        assert_eq!(pick(690.0, fires, Some(1.0), false), fires);
        assert_eq!(pick(400.0, fires, Some(MELEE_FIRST_AFTER_SHOT), false), strikes);
        // A target that moves off: only well beyond the limit.
        assert_eq!(pick(800.0, strikes, Some(9.0), false), strikes);
        assert_eq!(pick(900.0, strikes, Some(9.0), false), fires);
        // One it cannot get to, at any distance.
        assert_eq!(pick(600.0, strikes, None, true), fires);
        assert_eq!(pick(60.0, strikes, None, true), fires);
        // Its gun lost: its own attack at any distance.
        let mut lame = [Arm { usable: false, ..arms[0] }, arms[1]];
        restrict_melee_first(&mut lame, 2000.0, None, None, false);
        assert_eq!(choose(&lame, 2000.0, None), strikes);
    }

    /// Mister Handy (CrMisterHandy): MisterHandyBuzzsaw (melee) and MisterHandyFlamer2HL
    /// (Min Range 128, Max Range 600, 2 damage at 8 shots a second) [observed:
    /// FalloutNV.esm].
    fn handy() -> Vec<Arm> {
        vec![blade(), gun(128.0, 600.0, damage_per_second(2, 1, 8.0, 8.0))]
    }

    /// Mister Gutsy (CrMisterGutsy): MisterGutsyPlasma1HP (512 to 1024, 60 damage at 2.5
    /// a second) and MisterGutsyFlamer2HL (128 to 600, 6 damage at 8 a second) [observed:
    /// FalloutNV.esm].
    fn gutsy() -> Vec<Arm> {
        vec![gun(512.0, 1024.0, damage_per_second(60, 1, 2.5, 1.0)), gun(128.0, 600.0, damage_per_second(6, 1, 8.0, 8.0))]
    }

    #[test]
    fn mister_handy_saws_up_close_and_burns_further_out() {
        let a = handy();
        assert_eq!(choose(&a, 80.0, None), Some(0));
        assert_eq!(choose(&a, 350.0, None), Some(1));
        // Beyond the flamer's reach it closes in with the flamer, its only gun.
        assert_eq!(choose(&a, 2000.0, None), Some(1));
        // Between the saw's reach and the flamer's Min Range: the flamer suits from 128.
        assert_eq!(choose(&a, 150.0, None), Some(0));
        assert_eq!(choose(&a, 200.0, None), Some(1));
    }

    #[test]
    fn mister_gutsy_shoots_plasma_far_and_burns_near() {
        let a = gutsy();
        assert_eq!(choose(&a, 900.0, None), Some(0));
        assert_eq!(choose(&a, 300.0, None), Some(1));
        // Both suit: the plasma gun deals more per second.
        assert_eq!(choose(&a, 560.0, None), Some(0));
        // Too far for both: the plasma gun reaches further.
        assert_eq!(choose(&a, 3000.0, None), Some(0));
        // Nearer than both Min Ranges: the flamer's is the smaller.
        assert_eq!(choose(&a, 60.0, None), Some(1));
    }

    #[test]
    fn the_arm_in_use_is_kept_near_the_edge_of_its_band() {
        let a = gutsy();
        // The flamer at 650 (Max 600, kept to 690).
        assert_eq!(choose(&a, 650.0, Some(1)), Some(1));
        assert_eq!(choose(&a, 700.0, Some(1)), Some(0));
        // The plasma gun at 470 (Min 512, kept down to 435).
        assert_eq!(choose(&a, 470.0, Some(0)), Some(0));
        assert_eq!(choose(&a, 420.0, Some(0)), Some(1));
        let h = handy();
        assert_eq!(choose(&h, 215.0, Some(0)), Some(0));
        assert_eq!(choose(&h, 230.0, Some(0)), Some(1));
    }

    /// Hardened Sentry Bot (CrSentryBotMGHard): SentryBotMinigun2HR (500 to 2000, 9
    /// damage at 15 a second) and SentryBotMissileLauncher2HL (500 to 2000, 20 damage at
    /// 1.58 a second; MissileExplosion radius 1000) [observed: FalloutNV.esm, `fnvtool
    /// combat weapon`].
    fn sentry() -> Vec<Arm> {
        let mut launcher = gun(500.0, 2000.0, damage_per_second(20, 1, 1.578_947_4, 1.0));
        launcher.blast = 1000.0;
        vec![gun(500.0, 2000.0, damage_per_second(9, 1, 15.0, 15.0)), launcher]
    }

    #[test]
    fn a_sentry_bot_keeps_its_minigun_inside_its_launchers_blast() {
        let a = sentry();
        // Nearer than both Min Ranges: the minigun's 500 is nearer than the blast.
        for d in [3.0, 300.0, 420.0, 561.0, 900.0, 1100.0] {
            assert_eq!(choose(&a, d, None), Some(0), "at {d}");
            assert_eq!(choose(&a, d, Some(0)), Some(0), "kept at {d}");
            // The launcher in use is given up within its blast (kept beyond it).
            assert_eq!(choose(&a, d, Some(1)), if d < 1000.0 { Some(0) } else { Some(1) }, "launcher at {d}");
        }
        // Without the minigun: the launcher only beyond its blast, kept down to it.
        let mut a = sentry();
        a[0].usable = false;
        assert_eq!(choose(&a, 1200.0, None), Some(1));
        assert_eq!(choose(&a, 1050.0, Some(1)), Some(1));
        assert!(!suits(&a[1], 990.0, KEEP_SLACK));
        assert!(!suits(&a[1], 1100.0, 0.0));
        // Its only gun: taken up anyway (`npc_combat` keeps clear of the blast).
        assert_eq!(choose(&a, 400.0, None), Some(1));
    }

    #[test]
    fn a_blast_ignored_by_the_style_does_not_bar_the_launcher() {
        let mut a = sentry();
        a[1].blast = 0.0;
        a[1].dps = 500.0;
        assert_eq!(choose(&a, 600.0, None), Some(1));
    }

    #[test]
    fn a_crippled_arm_is_left_out() {
        let mut a = gutsy();
        a[1].usable = false;
        assert_eq!(choose(&a, 300.0, None), Some(0));
        assert_eq!(choose(&a, 300.0, Some(1)), Some(0));
        a[0].usable = false;
        assert_eq!(choose(&a, 300.0, None), None);
    }

    #[test]
    fn a_creature_with_a_bite_bites_near_and_breathes_fire_further() {
        let a = vec![blade(), gun(0.0, 512.0, 30.0)];
        assert_eq!(choose(&a, 100.0, None), Some(0));
        assert_eq!(choose(&a, 400.0, None), Some(1));
    }

    /// #9836: a fire gecko near the player only breathed fire; the original's only used
    /// its own attack. The flame in use is kept on the way in and given up once the target
    /// is in the reach of its own attack, which is then kept while the target is close.
    #[test]
    fn a_creatures_own_attack_goes_before_the_flame_in_use_within_its_reach() {
        let own = |strike: f32| Arm { strike, ..blade() };
        let a = vec![own(130.0), gun(0.0, 600.0, 30.0)];
        assert_eq!(choose(&a, 400.0, Some(1)), Some(1));
        assert_eq!(choose(&a, 160.0, Some(1)), Some(1), "still on its way in");
        assert_eq!(choose(&a, 130.0, Some(1)), Some(0));
        assert_eq!(choose(&a, 160.0, Some(0)), Some(0), "no switch back at the edge of its reach");
        assert_eq!(choose(&a, 400.0, Some(0)), Some(1));
        // A reach beyond `CLOSE`: its own attack for all of it.
        let big = vec![own(260.0), gun(0.0, 600.0, 30.0)];
        assert_eq!(choose(&big, 250.0, None), Some(0));
        assert_eq!(choose(&big, 250.0, Some(1)), Some(0));
        assert_eq!(choose(&big, 290.0, Some(0)), Some(0));
        // Not known yet, or its style is Ranged Only: the flame in use stays.
        assert_eq!(choose(&[own(0.0), a[1]], 100.0, Some(1)), Some(1));
        let mut ranged = a.clone();
        restrict_ranged(&mut ranged);
        assert_eq!(choose(&ranged, 100.0, Some(1)), Some(1));
    }

    /// #2351: a combat style's Ranged Only keeps a creature to its guns while one can be
    /// used; with none left its melee arm comes back.
    #[test]
    fn ranged_only_leaves_the_melee_arms_out_while_a_gun_can_be_used() {
        let mut a = handy();
        restrict_ranged(&mut a);
        assert!(!a[0].usable && a[1].usable);
        // At its feet it keeps the flamer (the smallest Min Range), not the saw.
        assert_eq!(choose(&a, 80.0, None), Some(1));
        assert_eq!(choose(&a, 80.0, Some(0)), Some(1));
        // The flamer lost to a crippled limb: the saw again.
        let mut a = handy();
        a[1].usable = false;
        restrict_ranged(&mut a);
        assert!(a[0].usable);
        assert_eq!(choose(&a, 80.0, None), Some(0));
        // Guns alone: nothing changes.
        let mut g = gutsy();
        restrict_ranged(&mut g);
        assert_eq!(g, gutsy());
    }

    #[test]
    fn an_embedded_gun_has_a_magazine_once_its_reload_clip_is_known() {
        // A weapon in hand always has one.
        assert!(has_magazine(false, None));
        assert!(has_magazine(false, Some(1.5)));
        // A body gun: only with a reload clip of some length in its creature's rig.
        assert!(!has_magazine(true, None));
        assert!(!has_magazine(true, Some(0.0)));
        assert!(has_magazine(true, Some(2.0)));
    }

    /// #2739: a semi-automatic body gun with a one-round magazine (the sentry bot's
    /// launcher: Clip Size 1, 1.5789 Attack Shots/Sec [documented: fnvtool esm decode,
    /// FalloutNV.esm]) driven as `npc_combat` drives it (trigger pulled when ready, a reload
    /// asked for as soon as the magazine is empty) fires every interval without a magazine,
    /// and every interval plus its reload with one. The reload's 2.0 s is the test's own.
    #[test]
    fn a_one_round_body_gun_waits_for_its_reload_between_shots() {
        use crate::attack::{ClipTiming, Cycle, Event, Input, Timing};
        use crate::data::WeaponStats;
        use crate::tuning::CombatTuning;
        let t = CombatTuning::default();
        let w = WeaponStats { clip_size: 1, ammo_use: 1, attack_shots_per_sec: 1.578_947_4, attack_mult: 1.0, anim_mult: 1.0, embedded: true, ..WeaponStats::default() };
        let reload = Some(2.0);
        let timing = Timing::of(&w, &ClipTiming { reload_len: reload, ..ClipTiming::default() }, &t);
        let shot_times = |magazine: bool| {
            let mut c = Cycle::new(&w, timing, !magazine, 1);
            let (dt, mut now, mut held, mut shots) = (1.0 / 120.0, 0.0f32, false, Vec::new());
            while now < 10.0 {
                // A fresh pull each time it is ready, as `npc_combat` pulls a semi-automatic.
                let trigger = !held && !c.reloading();
                held = trigger;
                let empty = c.magazine < c.ammo_use && c.regen.is_none();
                for e in c.step(&t, Input { trigger, reload: empty && !c.reloading(), dt, carried: u32::MAX / 2 }) {
                    if matches!(e, Event::Fired { .. }) {
                        shots.push(now);
                    }
                }
                now += dt;
            }
            shots
        };
        let gaps = |s: &[f32]| s.windows(2).map(|p| p[1] - p[0]).collect::<Vec<_>>();
        let interval = 1.0 / 1.578_947_4;
        // No magazine: a shot every interval (about 0.63 s), as on main before #2739.
        let free = gaps(&shot_times(false));
        assert!(free.len() > 10 && free.iter().all(|g| (g - interval).abs() < 0.05), "{free:?}");
        // A magazine of one: the reload comes between every two shots.
        let loaded = gaps(&shot_times(true));
        assert!(loaded.len() >= 3 && loaded.iter().all(|g| (g - (interval + 2.0)).abs() < 0.05), "{loaded:?}");
        assert!(has_magazine(w.embedded, reload));
    }

    #[test]
    fn damage_per_second_falls_back_to_the_fire_rate_then_one() {
        assert_eq!(damage_per_second(10, 2, 0.0, 3.0), 60.0);
        assert_eq!(damage_per_second(10, 0, 0.0, 0.0), 10.0);
    }
}
