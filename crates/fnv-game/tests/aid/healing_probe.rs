//! #9002's probe (player report R-M9ZLG9B4, "i cant heal, sleep, water, food, all aid that
//! gives health does not work for me"): hurt the player's Health and two limbs (the
//! report's torso 88 and right arm 96.1), then eat, drink dirty water, use a Stimpak, wait
//! an hour and sleep an hour, in normal mode and in Hardcore, checking Health and the seven
//! limb conditions after each, and that the HUD's and the Pip-Boy's Health figures read
//! the value the rules hold. docs/spec-notes/aid-items.md §3, §6, §14;
//! docs/spec-notes/crippled-limbs.md §6.

use super::*;
use fnv_game::combat::LimbHit;

const TORSO: u16 = 26;
const RIGHT_ARM: u16 = 28;
const LIMBS: std::ops::RangeInclusive<u16> = 25..=31;

/// Health and the seven limb conditions (Perception … Brain).
fn body(g: &mut Game) -> (f64, [f64; 7]) {
    let mut limbs = [0.0; 7];
    for (i, code) in LIMBS.enumerate() {
        limbs[i] = av(g, code);
    }
    (av(g, HEALTH), limbs)
}

/// The HUD's Health bar reads `health_and_whole` (engine/nvf-play/src/hud.rs); the
/// Pip-Boy's HP reads base + modifiers + temporary − damage out of base + modifiers +
/// temporary (engine/nvf-play/src/pipboy/stats/read.rs). Both must be the value
/// GetActorValue gives and the whole healing stops at.
fn figures_match(g: &mut Game, step: &str) {
    let value = av(g, HEALTH);
    let t = actor_value_temporary(g, P, HEALTH);
    let (hud, hud_max) = fnv_game::functions::health_and_whole(g, P).unwrap();
    let [b, m, d] = actor_value_parts(g, P, HEALTH).unwrap();
    let (pip, pip_max) = (b + m + t - d, b + m + t);
    assert!(near(hud, value) && near(pip, value), "{step}: HUD {hud}, Pip-Boy {pip}, GetActorValue {value}");
    assert!(near(hud_max, pip_max), "{step}: HUD max {hud_max}, Pip-Boy max {pip_max}");
    assert!(value <= hud_max + 1e-6, "{step}: Health {value} over its whole {hud_max}");
}

/// The player whole, then hurt: Health down 60, the torso to 88 and the right arm to 96.1
/// by combat's limb damage (points), as the report's snapshot held them.
fn hurt(g: &mut Game) -> f64 {
    g.restore_health(P);
    g.heal_limbs(P);
    let full = av(g, HEALTH);
    add_actor_value_damage(g, P, HEALTH, 60.0);
    for (condition, damage) in [(TORSO, 12.0), (RIGHT_ARM, 3.9)] {
        g.damage_limb(P, LimbHit { condition, health_percent: 0.0, damage, points: true }, full);
    }
    let (health, limbs) = body(g);
    assert!(near(health, full - 60.0));
    assert!(near(limbs[(TORSO - 25) as usize], 88.0) && near(limbs[(RIGHT_ARM - 25) as usize], 96.1), "{limbs:?}");
    figures_match(g, "hurt");
    full
}

fn whole_limbs(limbs: &[f64; 7]) -> bool {
    limbs.iter().all(|&c| near(c, 100.0))
}

/// Normal mode: food and dirty water give Health back over their seconds (Survival 55's
/// potency 2.1, rounded down), the Stimpak at once with a sixth to each limb, a wait
/// nothing, and an hour slept all Health and every limb (crippled or only hurt).
#[test]
fn healing_in_normal_mode_restores_health_and_limbs() {
    let f = fixture();
    let mut g = game(&f);
    assert!(!g.hardcore());
    let full = hurt(&mut g);
    let (_, hurt_limbs) = body(&mut g);

    // Food: 2 a second × 2.1 → 4, for 5 s: +20; limbs untouched.
    g.ingest(P, FormId(FOOD));
    g.frames(360);
    let (health, limbs) = body(&mut g);
    assert!(near(health, full - 40.0), "after food {health}");
    assert_eq!(limbs, hurt_limbs);
    figures_match(&mut g, "food");

    // Dirty water: 1 a second × 2.1 → 2, for 5 s: +10, and rads.
    g.ingest(P, FormId(DIRTY_WATER));
    g.frames(360);
    let (health, limbs) = body(&mut g);
    assert!(near(health, full - 30.0), "after dirty water {health}");
    assert!(av(&mut g, RAD_LEVEL) > 0.0);
    assert_eq!(limbs, hurt_limbs);
    figures_match(&mut g, "dirty water");

    // The Stimpak (the masters' shape, IsHardcore-gated): 30 × Medicine 15's 1.3 = 39 at
    // once; each limb a sixth of it, never past 100.
    g.ingest(P, FormId(STIM_GATED));
    let (health, limbs) = body(&mut g);
    assert!(near(health, full), "after the Stimpak {health} of {full}");
    let share = 39.0 * fnv_game::aid::PARTS_LIMB_SHARE;
    assert!(near(limbs[(TORSO - 25) as usize], 88.0 + share), "{limbs:?}");
    assert!(near(limbs[(RIGHT_ARM - 25) as usize], 100.0), "{limbs:?}");
    figures_match(&mut g, "stimpak");

    // An hour waited heals nothing; an hour slept heals everything.
    hurt(&mut g);
    let before = body(&mut g);
    let w = g.pass_hours(1.0, false);
    assert_eq!((w.health_restored, w.limbs_healed.len()), (0.0, 0));
    assert_eq!(body(&mut g), before);
    let s = g.pass_hours(1.0, true);
    assert!(near(s.health_restored, 60.0));
    let (health, limbs) = body(&mut g);
    assert!(near(health, full) && whole_limbs(&limbs), "after sleep {health} {limbs:?}");
    figures_match(&mut g, "sleep");
}

/// Hardcore: food, dirty water and the Stimpak give Health back over their seconds and
/// mend no limb; neither a wait nor a sleep heals (crippled-limbs.md §6, aid-items.md
/// §14).
#[test]
fn healing_in_hardcore_restores_health_over_time_and_no_limbs() {
    let f = fixture();
    let mut g = game(&f);
    g.set_hardcore(true);
    let full = hurt(&mut g);
    let (_, hurt_limbs) = body(&mut g);

    g.ingest(P, FormId(FOOD));
    g.frames(360);
    assert!(near(av(&mut g, HEALTH), full - 40.0), "after food {}", av(&mut g, HEALTH));
    g.ingest(P, FormId(DIRTY_WATER));
    g.frames(360);
    assert!(near(av(&mut g, HEALTH), full - 30.0), "after dirty water {}", av(&mut g, HEALTH));
    // 5 a second × 1.3 → 6, for 6 s: +36, capped at the whole.
    g.ingest(P, FormId(STIM_GATED));
    assert!(near(av(&mut g, HEALTH), full - 30.0), "nothing at once in Hardcore");
    g.frames(420);
    let (health, limbs) = body(&mut g);
    assert!(near(health, full), "after the Stimpak {health} of {full}");
    assert_eq!(limbs, hurt_limbs);
    figures_match(&mut g, "hardcore stimpak");

    hurt(&mut g);
    let before = body(&mut g);
    g.pass_hours(1.0, false);
    let s = g.pass_hours(1.0, true);
    assert_eq!((s.health_restored, s.limbs_healed.len()), (0.0, 0));
    assert_eq!(body(&mut g), before);
    figures_match(&mut g, "hardcore sleep");
}

/// The probe's first finding: the HUD read its whole from the Health formula
/// (`Game::max_health`), which a SetActorValue on Health (the fixture's 100 against the
/// formula's 200) or an ability's Health modifier leaves behind; healing stops at base +
/// modifiers, so the bar could never fill again. Its whole is now that of the Pip-Boy.
#[test]
fn the_hud_health_whole_is_where_healing_stops() {
    let f = fixture();
    let mut g = game(&f);
    g.restore_health(P);
    let full = av(&mut g, HEALTH);
    assert!(!near(g.max_health(P), full), "the fixture's SetActorValue sets a base apart from the formula");
    assert_eq!(fnv_game::functions::health_and_whole(&mut g, P).unwrap(), (full, full));
    // An ability's +12 raises the whole and the value; healing fills it.
    g.add_spell(P, FormId(HEALTH_ABILITY));
    add_actor_value_damage(&mut g, P, HEALTH, 30.0);
    g.ingest(P, FormId(STIM_GATED));
    let (health, whole) = fnv_game::functions::health_and_whole(&mut g, P).unwrap();
    assert!(near(whole, full + 12.0) && near(health, whole), "{health} of {whole}");
    figures_match(&mut g, "ability");
}
