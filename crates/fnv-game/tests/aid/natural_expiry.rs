//! Ordinary tick settlement for #4345. One-frame crossings are native
//! partition-consistency checks, not observations of the original engine.
use fnv_extender::traits::*;
use super::*;

#[path = "floating_expiry.rs"]
mod floating_expiry;

fn tick(g: &mut Game, dt: f64) {
    g.cfg.frame_seconds = dt;
    g.tick();
}

fn play(g: &mut Game, steps: &[f64]) {
    for &dt in steps {
        tick(g, dt);
    }
}

fn assert_ended_once(g: &Game, ids: &[u32]) {
    for &id in ids {
        assert_eq!(
            g.events
                .iter()
                .filter(
                    |e| matches!(e.kind, EventKind::EffectFinished { id: ended, .. } if ended == id)
                )
                .count(),
            1
        );
        assert!(!g.effects.iter().any(|e| e.id == id));
    }
}

#[test]
fn chronological_intermediates_at_exact_and_adjacent_frame_boundaries() {
    // Binary-exact delta, comfortably larger than the engine's existing due allowance.
    let edge = 1. / 1_048_576.;
    for order in [false, true] {
        for (h, e, mid, end) in [
            (4, 9, (1., 99.), (76., 24.)),
            (9, 4, (76., 84.), (16., 84.)),
            (4, 4, (16., 84.), (16., 84.)),
        ] {
            for bias in [0., edge] {
                let f = timed(order, (h, e));
                let mut g = game(&f);
                let r = actor(&mut g, true);
                let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
                damage(&mut g, r, 140.);
                tick(&mut g, 4. - edge);
                check(&mut g, r, (20., 140.), (order, h, e, "before"));
                assert_eq!(
                    g.effects.iter().filter(|fx| ids.contains(&fx.id)).count(),
                    2
                );
                tick(&mut g, edge + bias);
                check(&mut g, r, mid, (order, h, e, bias, "first"));
                if h != e {
                    tick(&mut g, 5. - bias);
                }
                check(&mut g, r, end, (order, h, e, bias, "last"));
                assert_ended_once(&g, &ids);
            }
        }
    }
}

#[test]
fn partitioned_and_crossed_deadlines_settle_the_same_passive_pools() {
    for order in [true, false] {
        for (h, e, d, expected) in [
            (4, 9, 140., (76., 24.)),
            (9, 4, 140., (16., 84.)),
            (9, 9, 140., (16., 84.)),
            (4, 9, 80., (76., 24.)),
            (9, 4, 80., (20., 80.)),
            (9, 9, 80., (20., 80.)),
            (9, 9, 85., (15., 85.)),
            (9, 9, 86., (16., 84.)),
        ] {
            for (name, steps) in [
                ("regular small", &[0.25; 36][..]),
                ("regular large", &[3.; 3][..]),
                ("irregular", &[1.25, 3.5, 0.125, 4.125][..]),
                ("single", &[9.][..]),
            ] {
                let f = timed(order, (h, e));
                let mut g = game(&f);
                let r = actor(&mut g, true);
                let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
                damage(&mut g, r, d);
                play(&mut g, steps);
                check(&mut g, r, expected, (order, h, e, d, name));
                assert_ended_once(&g, &ids);
            }
        }
    }
}

#[test]
fn unequal_ages_compare_remaining_time_not_authored_duration() {
    for order in [true, false] {
        for (h_elapsed, e_elapsed, expected) in [
            (7., 1., (76., 24.)),
            (4., 1., (16., 84.)),
            (5., 1., (16., 84.)),
        ] {
            // H duration 10, END duration 6; remaining times are 3/5, 6/5, 5/5.
            let f = timed(order, (10, 6));
            for steps in [&[6.][..], &[3., 2., 1.][..]] {
                let mut g = game(&f);
                let r = actor(&mut g, true);
                let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
                for fx in g.effects.iter_mut().filter(|fx| ids.contains(&fx.id)) {
                    fx.elapsed = if fx.change.is_some_and(|c| c.code == HEALTH) {
                        h_elapsed
                    } else {
                        e_elapsed
                    };
                }
                damage(&mut g, r, 140.);
                play(&mut g, steps);
                check(&mut g, r, expected, (order, h_elapsed, e_elapsed, steps));
                assert_ended_once(&g, &ids);
            }
        }
    }
}

#[test]
fn partitioned_independent_health_expires_before_or_after_the_pair() {
    for order in [true, false] {
        for independent_first in [true, false] {
            let (pair, independent, expected) = if independent_first {
                (9, 4, (16., 84.))
            } else {
                (4, 9, (1., 99.))
            };
            let mut f = timed(order, (pair, pair));
            f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = independent;
            let unrelated = f.data.effect_items.get_mut(&FormId(BUFF)).unwrap();
            unrelated.retain(|fx| fx.effect == FormId(MOD_STR));
            unrelated[0].duration = 12;
            f.data
                .ingestibles
                .get_mut(&FormId(BUFF))
                .unwrap()
                .addiction_chance = 0.;
            for steps in [&[4., 5.][..], &[9.][..], &[1.5, 3.25, 4.25][..]] {
                let mut g = game(&f);
                let r = actor(&mut g, true);
                // Reverse creation order relative to deadlines deliberately.
                let mut ids = Vec::new();
                for source in if independent_first {
                    [DUAL_BUFF, SMALL_BUFF]
                } else {
                    [SMALL_BUFF, DUAL_BUFF]
                } {
                    ids.extend(g.ingest(r, FormId(source)).effects);
                }
                let strength = g.ingest(r, FormId(BUFF)).effects[0];
                damage(&mut g, r, 140.);
                play(&mut g, steps);
                check(&mut g, r, expected, (order, independent_first, steps));
                assert_ended_once(&g, &ids);
                let effect = g.effects.iter().find(|e| e.id == strength).unwrap();
                assert_eq!((effect.elapsed, effect.duration), (9., 12.));
                assert_eq!(actor_value_temporary(&g, r, STRENGTH), 2.);
            }
        }
    }
}

fn observed_tie(nested: bool, health_first: bool) {
    let mut f = timed(health_first, (9, 9));
    let first = witness(
        &mut f,
        0xB00,
        if nested {
            "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nDispel SmallBuff\nPrintC \"returned:%g\" (GetAV Health)\nEnd\nBegin ScriptEffectUpdate\nPrintC \"update:%g/%g\" (GetAV Health) (GetAV Endurance)"
        } else {
            "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nRestoreAV Health 11\nPrintC \"returned:%g\" (GetAV Health)\nEnd\nBegin ScriptEffectUpdate\nPrintC \"update:%g/%g\" (GetAV Health) (GetAV Endurance)"
        },
    );
    let later = witness(
        &mut f,
        0xB01,
        "PrintC \"later:%g/%g\" (GetAV Health) (GetAV Endurance)",
    );
    let effects = f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap();
    effects.insert(0, first);
    effects.push(later);
    if nested {
        let child = witness(
            &mut f,
            0xB02,
            "PrintC \"child:%g/%g\" (GetAV Health) (GetAV Endurance)",
        );
        let effects = f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap();
        for e in effects.iter_mut() {
            e.duration = 12;
        }
        effects.push(fnv_game::data::EffectItem {
            duration: 12,
            ..child
        });
    }
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let mut ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    if nested {
        ids.extend(g.ingest(r, FormId(SMALL_BUFF)).effects);
    }
    damage(&mut g, r, 140.);
    tick(&mut g, 9.);
    let (expected, end) = if nested {
        (
            vec![
                "update:45/7",
                "first:16/4",
                "child:1/4",
                "returned:1",
                "later:1/4",
            ],
            (1., 99.),
        )
    } else {
        (
            vec!["update:20/7", "first:16/4", "returned:27", "later:27/4"],
            (27., 73.),
        )
    };
    assert_eq!(
        (g.console_out.clone(), state(&mut g, r)),
        (expected.into_iter().map(str::to_owned).collect(), end),
        "{health_first:?}"
    );
    assert_ended_once(&g, &ids);
}

#[test]
fn equal_deadline_finish_sees_settlement_and_live_healing_in_both_listings() {
    for order in [true, false] {
        observed_tie(false, order);
    }
}

#[test]
fn equal_deadline_finish_sees_nested_independent_release_in_both_listings() {
    for order in [true, false] {
        observed_tie(true, order);
    }
}

#[test]
fn update_mutation_precedes_the_live_joint_comparator() {
    let mut f = timed(true, (9, 9));
    let first = witness(&mut f, 0xB00,
        "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nEnd\nBegin ScriptEffectUpdate\nPrintC \"before:%g\" (GetAV Health)\nDispel SmallBuff\nPrintC \"after:%g\" (GetAV Health)");
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, first);
    f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = 12;
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let mut ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    ids.extend(g.ingest(r, FormId(SMALL_BUFF)).effects);
    damage(&mut g, r, 140.);
    tick(&mut g, 9.);
    check(&mut g, r, (16., 84.), "updated held pool");
    assert_eq!(g.console_out, ["before:45", "after:20", "first:16/4"]);
    assert_ended_once(&g, &ids);
}

#[test]
fn direct_cast_restore_and_bulk_clock_remain_outside_the_ordinary_lane() {
    for (cast, restore, bulk) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let f = timed(true, (9, 9));
        let mut g = game(&f);
        let r = actor(&mut g, true);
        if cast {
            call_on(&mut g, r, 0x11D9, &[form(DUAL_BUFF)]);
        } else {
            g.ingest(r, FormId(DUAL_BUFF));
        }
        damage(&mut g, r, 140.);
        if restore {
            tick(&mut g, 1.);
            let mut legacy = g.snapshot();
            legacy.aid_ingestions_v1.clear();
            let snapshot: fnv_game::game::GameSnapshot =
                serde_json::from_slice(&serde_json::to_vec(&legacy).unwrap()).unwrap();
            let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
            g = fnv_extender::restore(&f.data, world, GameConfig::default(), &snapshot).unwrap();
            tick(&mut g, 8.);
        } else if bulk {
            g.advance_effects(9.);
        } else {
            tick(&mut g, 9.);
        }
        check(&mut g, r, (1., 99.), (cast, restore, bulk));
    }
}

#[test]
fn unproven_earlier_or_ambiguous_simultaneous_loss_does_not_opt_in() {
    for (other_duration, cast) in [(4, true), (9, false)] {
        let mut f = timed(true, (9, 9));
        let observer = witness(
            &mut f,
            0xB00,
            "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)",
        );
        f.data
            .effect_items
            .get_mut(&FormId(DUAL_BUFF))
            .unwrap()
            .insert(0, observer);
        f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = other_duration;
        let mut g = game(&f);
        let r = actor(&mut g, true);
        g.ingest(r, FormId(DUAL_BUFF));
        if cast {
            call_on(&mut g, r, 0x11D9, &[form(SMALL_BUFF)]);
        } else {
            g.ingest(r, FormId(SMALL_BUFF));
        }
        damage(&mut g, r, 140.);
        tick(&mut g, 9.);
        assert_eq!(
            g.console_out,
            ["first:45/7"],
            "{:?}",
            (other_duration, cast)
        );
        check(
            &mut g,
            r,
            (1., 99.),
            "unsupported expiration ordering remains legacy",
        );
    }
}

#[test]
fn update_extension_prevents_stale_numeric_settlement() {
    let mut f = timed(false, (9, 9));
    let retimer = witness(&mut f, 0xB00,
        "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nEnd\nBegin ScriptEffectUpdate\nCastImmediateOnSelf DualBuff");
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, retimer);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    tick(&mut g, 9.);
    check(&mut g, r, (20., 140.), "extended H/END still held");
    for &id in &ids[1..] {
        let e = g.effects.iter().find(|e| e.id == id).unwrap();
        assert_eq!((e.elapsed, e.duration), (9., 18.));
    }
}

#[test]
fn retimed_earlier_health_is_not_silently_counted_at_a_later_boundary() {
    let mut f = timed(true, (9, 9));
    let retimer = witness_source(
        &mut f,
        0xB00,
        r#"array_var effects
array_var row
Begin ScriptEffectUpdate
let effects := GetActiveEffectsInfo SmallBuff
let row := effects[0]
let row["Duration"] := 8
let row["TimeLeft"] := 8
SetActiveEffectsInfo effects
let effects := GetActiveEffectsInfo SmallBuff
let row := effects[0]
PrintC "retimed:%g" row["TimeLeft"]
End
Begin ScriptEffectFinish
PrintC "first:%g/%g" (GetAV Health) (GetAV Endurance)
End"#
            .into(),
    );
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, retimer);
    for (duration, cast) in [(4, false), (12, true)] {
        f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = duration;
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let mut ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
        if cast {
            call_on(&mut g, r, 0x11D9, &[form(SMALL_BUFF)]);
            ids.extend(
                g.effects
                    .iter()
                    .filter(|e| e.target == r && e.source == FormId(SMALL_BUFF))
                    .map(|e| e.id),
            );
        } else {
            ids.extend(g.ingest(r, FormId(SMALL_BUFF)).effects);
        }
        damage(&mut g, r, 140.);
        tick(&mut g, 9.);
        // Both a retimed planned loss and an unproven loss newly pulled into
        // this tick invalidate the prefix rather than skipping a held bonus.
        assert_eq!(
            g.console_out,
            ["retimed:8", "first:45/7"],
            "{:?}",
            (duration, cast)
        );
        check(&mut g, r, (1., 99.), "retimed prefix takes the legacy path");
        assert_ended_once(&g, &ids);
    }
}

#[test]
fn finish_cannot_extend_an_ordinary_expiry_already_committed() {
    let mut f = timed(true, (9, 9));
    let w = witness(
        &mut f,
        0xB00,
        "PrintC \"retime-result:%g\" (ModNthTempEffectTimeLeft 1 9)",
    );
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, w);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    tick(&mut g, 9.);
    assert_ended_once(&g, &ids);
    check(
        &mut g,
        r,
        (16., 84.),
        "expired tied pair cannot leave a zero-held live slot",
    );
}

pub(super) fn older_ordinary_witness(f: &mut Fixture) {
    let mut script = witness(
        &mut *f,
        0xB00,
        "PrintC \"old:%g/%g\" (GetAV Health) (GetAV Endurance)",
    );
    script.duration = 3;
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, script);
}

pub(super) fn align_older_ordinary_witness(g: &mut Game, r: FormId) -> [u32; 3] {
    let first = g.ingest(r, FormId(DUAL_BUFF)).effects;
    g.advance_effects(2.);
    let second = g.ingest(r, FormId(DUAL_BUFF)).effects;
    assert_eq!(second.len(), 2);
    let old = g.effects.iter().find(|e| e.id == first[0]).unwrap();
    assert_eq!((old.elapsed, old.duration), (2., 6.));
    assert_ne!(
        old.aid_state,
        g.effects
            .iter()
            .find(|e| e.id == second[0])
            .unwrap()
            .aid_state
    );
    g.run_query(
        r#"array_var effects
array_var old
Begin Function {}
let effects := GetActiveEffectsInfo DualBuff
let old := effects[0]
let old["TimeLeft"] := 2
SetActiveEffectsInfo effects
End"#,
        fnv_game::game::RunCtx {
            self_ref: Some(r),
            ..Default::default()
        },
    )
    .unwrap();
    let ids = [first[0], second[0], second[1]];
    assert!(ids.iter().all(|id| g
        .effects
        .iter()
        .any(|e| e.id == *id && e.duration - e.elapsed == 2.)));
    damage(g, r, 140.);
    ids
}

#[test]
fn ordinary_older_witness_does_not_anchor_a_new_pair() {
    for listing in [true, false] {
        let mut f = timed(listing, (2, 2));
        older_ordinary_witness(&mut f);
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let ids = align_older_ordinary_witness(&mut g, r);
        tick(&mut g, 2.);
        assert_eq!(g.console_out, ["old:20/7"]);
        assert_ended_once(&g, &ids);
        assert_eq!(
            g.events
                .iter()
                .filter_map(|event| match event.kind {
                    EventKind::EffectFinished { id, .. } if ids.contains(&id) => Some(id),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            ids
        );
        check(&mut g, r, (16., 84.), listing);
    }
}

#[test]
fn ordinary_nonrunning_witness_cannot_anchor_pair() {
    check_nonrunning_witness(false);
    check_nonrunning_witness(true);
}

fn check_nonrunning_witness(disabled: bool) {
    let mut f = timed(true, (4, 4));
    let script_id = FormId(0xB00);
    let mut script = if disabled {
        witness(&mut f, script_id.0, "PrintC \"finish\"")
    } else {
        witness_source(
            &mut f,
            script_id.0,
            "Begin ScriptEffectUpdate\nPrintC \"update\"\nEnd".into(),
        )
    };
    script.duration = 4;
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, script);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    if disabled {
        // Seed the same runtime state written by SetScriptDisabled. This fixture's
        // compiled effect script is not a placed/form-store record for command lookup.
        assert!(g.other.jip10.disabled_scripts.insert(script_id));
        assert!(g.is_script_disabled(script_id));
    }
    g.run_query(
        r#"Begin Function {}
SetEventHandler "ITR:OnEffectRemoved" (begin function {ref actor, ref source, int slot, ref caster}
if source == DualBuff && slot == 0
PrintC "removed:%g/%g" (actor.GetAV Health) (actor.GetAV Endurance)
endif
end)
End"#,
        Default::default(),
    )
    .unwrap();
    tick(&mut g, 4.);
    let expected: &[&str] = if disabled {
        &["removed:20/7"]
    } else {
        &["update", "removed:20/7"]
    };
    assert_eq!(g.console_out, expected);
    assert_ended_once(&g, &ids);
    check(
        &mut g,
        r,
        (16., 84.),
        "numeric slots still settle their own pair",
    );
}

#[test]
fn finish_recast_does_not_merge_into_an_expiry_already_committed() {
    let mut f = timed(true, (9, 9));
    let w = witness(&mut f, 0xB00, "CastImmediateOnSelf DualBuff");
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, w);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    tick(&mut g, 9.);
    assert_ended_once(&g, &ids);
    let numeric: Vec<_> = g
        .effects
        .iter()
        .filter(|e| e.target == r && e.change.is_some())
        .collect();
    assert_eq!(numeric.len(), 2);
    for e in numeric {
        assert_eq!(
            (e.elapsed, e.duration),
            (0., 9.),
            "new entries do not get visited by the old tick"
        );
    }
    assert_eq!(actor_value_temporary(&g, r, HEALTH), 60.);
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 3.);
    check(
        &mut g,
        r,
        (76., 84.),
        "newly cast modifiers survive the old release",
    );
}

#[test]
#[ignore = "#4345 deferred unequal-age binary64 precision diagnostic; intentionally red with --ignored"]
fn decimal_partition_with_unequal_ages_preserves_the_mathematical_tie() {
    // Deliberate precision discriminator: the binary64 remaining values can
    // diverge after .1 s. Keep the desired check red if identity is not proven.
    let f = timed(true, (1, 9));
    let mut outcomes = Vec::new();
    for steps in [&[1.][..], &[0.1, 0.9][..]] {
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
        g.effects
            .iter_mut()
            .find(|e| e.id == ids[1])
            .unwrap()
            .elapsed = 8.;
        damage(&mut g, r, 140.);
        play(&mut g, steps);
        outcomes.push(state(&mut g, r));
        assert_ended_once(&g, &ids);
    }
    assert_eq!(outcomes, [(16., 84.), (16., 84.)]);
}

#[test]
#[ignore = "manual release-build whole-Game::tick timing, not a pass/fail latency gate"]
fn measure_ordinary_frame_cost() {
    use std::time::Instant;
    for (name, actor_count, duration, dt, frames) in [
        ("empty", 0, 3600, 0.125, 64),
        ("sparse", 1, 3600, 0.125, 64),
        ("dense", 64, 3600, 0.125, 64),
        ("simultaneous", 64, 9, 9., 1),
    ] {
        let f = timed(true, (duration, duration));
        for sample in 0..15 {
            let mut g = game(&f);
            let mut refs = Vec::new();
            for _ in 0..actor_count {
                let r = actor(&mut g, true);
                g.ingest(r, FormId(DUAL_BUFF));
                // Eligible damage, with a quiet synthetic cell and no callbacks.
                damage(&mut g, r, 140.);
                refs.push(r);
            }
            for _ in 0..4 {
                // Warm the same current state without approaching a deadline.
                tick(&mut g, 0.125);
            }
            let start = Instant::now();
            for _ in 0..frames {
                tick(&mut g, dt);
            }
            let ns = start.elapsed().as_nanos();
            assert_eq!(
                g.effects
                    .iter()
                    .filter(|e| refs.contains(&e.target))
                    .count(),
                if frames == 1 {
                    0
                } else {
                    actor_count as usize * 2
                }
            );
            println!("frame_cost,{name},{sample},{frames},{ns}");
        }
    }
}
