//! Corpse condition changes leave selection intact and skip live feedback.

use super::critical_damage_hit_tests::app;
use super::*;
use fnv_game::combat::{HitInfo, LimbHit};

const TARGET: FormId = FormId(0x0000_0A46);
const RIFLE: FormId = FormId(0x0000_0A41);

#[test]
fn corpse_limb_wear_preserves_selection_at_every_condition() {
    let mut a = app();
    let w = WeaponStats::default();
    let head_cond = fnv_game::combat::limb_condition("Perception Condition").unwrap();

    // Kill TARGET (1000 HP) with a torso hit; head condition stays intact at 100.
    let kill = a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.hit(TARGET, 1000.0, HitInfo { attacker: Some(FormId::PLAYER_REF), weapon: Some(RIFLE), ..HitInfo::default() })
        })
    });
    assert!(kill.died);
    // Live killing blow on an intact limb still checks dismemberment (preserving observed dismember_odds).
    let live_with_intact_limb = HitResult { died: true, limb: Some((head_cond, 80.0)), max_health: 1000.0, ..HitResult::default() };
    assert!(dismember_check(TARGET, Some(1), &w, &live_with_intact_limb, Some(FormId::PLAYER_REF), [0.0; 3], [0.0, 1.0, 0.0]).is_some());

    // Synthetic pool of 250 points. A 25-point loss leaves 90 percent.
    let head_hit = |damage: f64| HitInfo {
        attacker: Some(FormId::PLAYER_REF),
        weapon: Some(RIFLE),
        limb: Some(LimbHit { condition: head_cond, health_percent: 25.0, damage, points: false }),
        ..HitInfo::default()
    };
    let stray = a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.hit(TARGET, 25.0, head_hit(25.0)))
    });
    assert!(stray.corpse && stray.immune && stray.dealt == 0.0);
    let (code, cond) = stray.limb.expect("corpse limb hit reports remaining limb condition");
    assert_eq!(code, head_cond);
    assert!((cond - 90.0).abs() < 1e-3, "expected head condition 90.0 after 25/250 damage, got {cond}");
    assert!(!stray.crippled);
    let selected = |result: &HitResult| {
        dismember_check(TARGET, Some(1), &w, result, Some(FormId::PLAYER_REF), [0.0; 3], [0.0, 1.0, 0.0])
            .expect("condition must not filter a valid corpse part")
    };
    let intact = selected(&stray);
    assert!(intact.corpse && !intact.crippled);
    assert_eq!(intact.part, 1);
    assert_eq!(intact.overkill, 25.0);

    let breaking = a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.hit(TARGET, 250.0, head_hit(250.0)))
    });
    assert!(breaking.corpse && breaking.crippled);
    assert_eq!(breaking.limb, Some((head_cond, 0.0)));
    let check = selected(&breaking);
    assert!(check.corpse && check.crippled);

    // Condition remains zero without a second transition or live credit.
    let repeat = a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.hit(TARGET, 25.0, head_hit(25.0)))
    });
    assert!(repeat.corpse && repeat.immune && !repeat.crippled && !repeat.died);
    assert_eq!(repeat.limb, Some((head_cond, 0.0)));
    assert_eq!((repeat.dealt, repeat.xp), (0.0, 0.0));
    let depleted = selected(&repeat);
    assert!(depleted.corpse && depleted.crippled);
    assert_eq!((depleted.part, depleted.overkill, depleted.max_health), (intact.part, intact.overkill, intact.max_health));

    // Exercise the odds branch that reads the condition flag. The corpse flag
    // alone already selects the same odds for both inputs on main.
    let part = fnv_combat::data::BodyPart {
        part_type: Some("Torso".into()),
        flags: vec!["Explodable".into()],
        ..Default::default()
    };
    let odds = |check: &crate::dismember::Check| {
        let blow = fnv_combat::dismember::Blow {
            corpse: check.corpse,
            crippled: check.crippled,
            bloody_mess: true,
            on_hit: check.on_hit,
            overkill: check.overkill,
            max_health: check.max_health,
            ..Default::default()
        };
        fnv_combat::dismember::chances(&part, &blow, &Default::default())
    };
    assert!(odds(&intact).0 > 0.0);
    assert_eq!(odds(&intact), odds(&depleted));

    // A corpse hit without a specific limb (e.g. explosion blast) continues to allow dismemberment.
    let blast_corpse = HitResult { corpse: true, immune: true, overkill: 60.0, max_health: 1000.0, limb: None, ..HitResult::default() };
    assert!(dismember_check(TARGET, Some(1), &w, &blast_corpse, Some(FormId::PLAYER_REF), [0.0; 3], [0.0, 1.0, 0.0]).is_some());
}

#[test]
fn corpse_arm_depletion_skips_disarm_and_cripple_feedback() {
    use fnv_game::combat::{LEFT_ARM, RIGHT_ARM};

    let mut a = app();
    let arm_hit = |a: &mut App, condition| {
        a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            let mut stats = CombatStats::default();
            let mut feedback = HitFeedback::default();
            let mut hud = HudMessage::default();
            let info = HitInfo {
                attacker: Some(FormId::PLAYER_REF),
                weapon: Some(RIFLE),
                limb: Some(LimbHit { condition, health_percent: 25.0, damage: 300.0, points: false }),
                ..HitInfo::default()
            };
            let mut events = World::new();
            events.init_resource::<Messages<ActorHit>>();
            let mut state = bevy::ecs::system::SystemState::<MessageWriter<ActorHit>>::new(&mut events);
            let result = apply_hit(
                Some(&mut script), &mut sim, TARGET, 300.0, info, &mut stats, &mut feedback,
                Some(&mut hud), &mut state.get_mut(&mut events).expect("actor hit writer"), &[], false, None,
            )
            .expect("the actor hit is resolved");
            if result.corpse {
                assert_eq!((stats.damage, stats.kills, stats.xp), (0.0, 0, 0.0));
            }
            (result, events.resource::<Messages<ActorHit>>().len(), feedback.disarms, hud.text().to_owned())
        })
    };

    let (live, event, disarms, hud) = arm_hit(&mut a, LEFT_ARM);
    assert!(live.crippled && !live.died && !live.corpse);
    assert_eq!(event, 1);
    assert_eq!(disarms, vec![TARGET]);
    assert!(hud.ends_with("crippled"));

    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        let kill = with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.hit(TARGET, 1000.0, HitInfo::default())
        });
        assert!(kill.died);
    });

    let (corpse, event, disarms, hud) = arm_hit(&mut a, RIGHT_ARM);
    assert!(corpse.corpse && corpse.crippled);
    assert_eq!(corpse.limb, Some((RIGHT_ARM, 0.0)));
    assert_eq!(event, 0);
    assert!(disarms.is_empty(), "corpse limb wear cannot schedule a weapon drop");
    assert!(hud.is_empty(), "corpse limb wear cannot queue a cripple notice");
}

#[test]
fn player_corpse_arm_depletion_skips_flinch_feedback() {
    use fnv_game::combat::LEFT_ARM;

    let mut a = app();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        let rt = script.rt.as_mut().unwrap();
        assert!(with_world(rt, &mut sim, |rt| rt.game.kill(FormId::PLAYER_REF, None)));
        let info = HitInfo {
            limb: Some(LimbHit { condition: LEFT_ARM, health_percent: 25.0, damage: 300.0, points: true }),
            ..HitInfo::default()
        };
        let mut stats = CombatStats::default();
        let mut feedback = HitFeedback::default();
        let mut hud = HudMessage::default();
        let result = hit_player(rt, &mut sim, 300.0, info, &mut stats, Some(&mut hud), &[], &mut feedback, &[])
            .expect("the player hit is resolved");

        assert!(result.corpse && result.crippled);
        assert_eq!(result.limb, Some((LEFT_ARM, 0.0)));
        assert_eq!(stats.player_damage, 0.0);
        assert!(feedback.player_hits.is_empty(), "corpse limb wear cannot queue a flinch");
        assert!(feedback.player_hurt.is_empty());
        assert!(hud.text().is_empty());
    });
}

#[test]
fn god_mode_player_corpse_skips_wear_and_flinch() {
    // God mode is process-wide. Isolate the switch from other player tests.
    const CHILD: &str = "NVF_TEST_CORPSE_GOD_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "combat::corpse_limb_depletion_tests::god_mode_player_corpse_skips_wear_and_flinch", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && stderr.contains("god-mode corpse checked"), "{stderr}");
        return;
    }
    let mut a = app();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        let rt = script.rt.as_mut().unwrap();
        let arm = fnv_game::combat::LEFT_ARM;
        let info = HitInfo {
            limb: Some(LimbHit { condition: arm, health_percent: 25.0, damage: 300.0, points: true }),
            ..HitInfo::default()
        };
        set_god_mode(true);
        let mut stats = CombatStats::default();
        let mut feedback = HitFeedback::default();
        let live = hit_player(rt, &mut sim, 300.0, info, &mut stats, None, &[], &mut feedback, &[]).unwrap();
        assert!(live.immune && !live.corpse);
        assert_eq!(feedback.player_hits.len(), 1);
        assert!(with_world(rt, &mut sim, |rt| rt.game.kill(FormId::PLAYER_REF, None)));
        let condition = |rt: &mut crate::script::Runtime, sim: &mut SimState| {
            with_world(rt, sim, |rt| fnv_game::functions::actor_value(&mut rt.game, FormId::PLAYER_REF, arm).unwrap())
        };
        let before = condition(rt, &mut sim);
        assert!(before > 0.0);
        let mut feedback = HitFeedback::default();
        let dead = hit_player(rt, &mut sim, 300.0, info, &mut stats, None, &[], &mut feedback, &[]).unwrap();
        assert!(dead.immune && dead.corpse && !dead.crippled && dead.limb.is_none());
        assert_eq!(condition(rt, &mut sim), before);
        assert_eq!(stats.player_hits, 2);
        assert_eq!(stats.player_damage, 0.0);
        assert!(feedback.player_hits.is_empty() && feedback.player_hurt.is_empty());
    });
    eprintln!("god-mode corpse checked");
}
