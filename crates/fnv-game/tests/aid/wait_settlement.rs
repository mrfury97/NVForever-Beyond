//! Wait context tests. Except for the separate original reference replay, these are
//! synthetic defensive checks, not observations of the original engine.
use super::*;

fn held(g: &Game, r: FormId) -> (f64, f64) {
    (
        actor_value_temporary(g, r, HEALTH),
        actor_value_temporary(g, r, ENDURANCE),
    )
}

fn finished(g: &Game, ids: &[u32]) -> Vec<u32> {
    g.events
        .iter()
        .filter_map(|event| match event.kind {
            EventKind::EffectFinished { id, .. } if ids.contains(&id) => Some(id),
            _ => None,
        })
        .collect()
}

#[test]
fn equal_deadlines_and_strict_threshold_in_both_listings() {
    for order in [false, true] {
        let f = timed(order, (9, 9));
        for (d, expected) in [(140., (16., 84.)), (85., (15., 85.)), (86., (16., 84.))] {
            clock(&f, d, &[], true, expected);
        }
    }
}

#[test]
fn solo_endurance_matches_ordinary_expiry() {
    let mut f = timed(true, (9, 9));
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .retain(|item| item.actor_value == Some(ENDURANCE));
    clock(&f, 80., &[9], false, (76., 24.));
    clock(&f, 80., &[], true, (76., 24.));
}

#[test]
fn permanent_health_stays_in_its_pool_after_wait() {
    let f = timed(true, (4, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    write(&mut g, r, 0x1010, HEALTH, 10.);
    damage(&mut g, r, 140.);
    g.pass_wait_hours(1.);
    check(
        &mut g,
        r,
        (16., 94.),
        "natural 25, permanent +10, held +60 at the comparator",
    );
    assert_eq!(
        actor_value_parts(&mut g, r, HEALTH).unwrap(),
        [100., 10., 94.]
    );
    assert_eq!(held(&g, r), (0., 0.));
}

#[test]
fn partial_wait_keeps_live_slots_and_ordinary_play_resumes() {
    for order in [false, true] {
        for (durations, remaining, wait_hp, play_hp) in [
            ((4, 129), (0., 3.), (1., 99.), (76., 24.)),
            // A due END slot settles against Health that is still held; the
            // later Health expiry does not repair the damage a second time.
            ((129, 4), (60., 0.), (76., 84.), (16., 84.)),
            ((129, 129), (60., 3.), (20., 140.), (16., 84.)),
        ] {
            let f = timed(order, durations);
            let mut g = game(&f);
            let r = actor(&mut g, true);
            let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
            damage(&mut g, r, 140.);
            let pass = g.pass_wait_hours(1.);
            assert_eq!(pass.seconds, 120.);
            assert_eq!(held(&g, r), remaining);
            check(&mut g, r, wait_hp, (order, durations, "Wait"));
            for e in g.effects.iter().filter(|e| ids.contains(&e.id)) {
                assert_eq!((e.elapsed, e.duration), (120., 129.));
            }
            // Return to gameplay for the last deadline, then repeat Wait. No ID or
            // damage settled during gameplay can be removed or repaired again.
            g.cfg.frame_seconds = 9.;
            g.tick();
            assert_eq!(held(&g, r), (0., 0.));
            check(&mut g, r, play_hp, (order, durations, "resumed"));
            g.pass_wait_hours(1.);
            check(&mut g, r, play_hp, (order, durations, "second Wait"));
            let mut removed = finished(&g, &ids);
            removed.sort_unstable();
            assert_eq!(removed, ids);
        }
    }
}

#[test]
fn independent_held_health_and_unrelated_timer_survive_wait() {
    let mut f = timed(true, (4, 9));
    f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = 250;
    let strength = f.data.effect_items.get_mut(&FormId(BUFF)).unwrap();
    strength.retain(|fx| fx.effect == FormId(MOD_STR));
    strength[0].duration = 250;
    f.data
        .ingestibles
        .get_mut(&FormId(BUFF))
        .unwrap()
        .addiction_chance = 0.;
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    let h = g.ingest(r, FormId(SMALL_BUFF)).effects[0];
    let s = g.ingest(r, FormId(BUFF)).effects[0];
    damage(&mut g, r, 140.);
    for elapsed in [120., 240.] {
        g.pass_wait_hours(1.);
        check(&mut g, r, (16., 109.), elapsed);
        assert_eq!(held(&g, r), (25., 0.));
        assert_eq!(actor_value_temporary(&g, r, STRENGTH), 2.);
        for id in [h, s] {
            let timer = g.effects.iter().find(|e| e.id == id).unwrap();
            assert_eq!((timer.elapsed, timer.duration), (elapsed, 250.));
        }
        assert_eq!(finished(&g, &ids), ids);
    }
}

#[test]
fn previously_removed_endurance_is_not_reapplied_or_reversed() {
    let f = timed(true, (4, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    select(&mut g, r, ENDURANCE);
    check(&mut g, r, (76., 84.), "selected END already settled");
    for _ in 0..2 {
        g.pass_wait_hours(1.);
        check(&mut g, r, (16., 84.), "only remaining Health release");
        assert_eq!(held(&g, r), (0., 0.));
        assert_eq!(finished(&g, &ids), [ids[1], ids[0]]);
    }
}

#[test]
fn callbacks_keep_list_order_and_observe_joint_state_then_live_healing() {
    for order in [false, true] {
        let mut f = timed(order, (4, 9));
        let before = witness_source(&mut f, 0xB00, "Begin ScriptEffectUpdate\nPrintC \"update:%g/%g\" (GetAV Health) (GetAV Endurance)\nEnd\nBegin ScriptEffectFinish\nPrintC \"finish:%g/%g\" (GetAV Health) (GetAV Endurance)\nRestoreAV Health 11\nEnd".into());
        let after = witness(
            &mut f,
            0xB01,
            "PrintC \"after:%g/%g\" (GetAV Health) (GetAV Endurance)",
        );
        let entries = f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap();
        entries.insert(0, before);
        entries.push(after);
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
        damage(&mut g, r, 140.);
        g.pass_wait_hours(1.);
        assert_eq!(
            g.console_out,
            ["update:20/7", "finish:16/4", "after:27/4"],
            "{order}"
        );
        assert_eq!(finished(&g, &ids), ids);
        check(&mut g, r, (27., 73.), order);
        g.pass_wait_hours(1.);
        check(&mut g, r, (27., 73.), order);
        assert_eq!(finished(&g, &ids), ids);
    }
}

#[test]
fn old_same_source_witness_does_not_anchor_a_new_pair() {
    let mut f = timed(true, (4, 9));
    let mut w = witness(
        &mut f,
        0xB00,
        "PrintC \"old:%g/%g\" (GetAV Health) (GetAV Endurance)",
    );
    w.duration = 60;
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, w);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let first = g.ingest(r, FormId(DUAL_BUFF)).effects;
    g.advance_effects(9.);
    let second = g.ingest(r, FormId(DUAL_BUFF)).effects;
    let old = g.effects.iter().find(|e| e.id == first[0]).unwrap();
    assert_eq!((old.elapsed, old.duration), (9., 120.));
    assert_eq!(second.len(), 2, "only the new pair gets fresh IDs");
    let ordered = [first[0], second[0], second[1]];
    damage(&mut g, r, 140.);
    g.pass_wait_hours(1.);
    assert_eq!(g.console_out, ["old:20/7"]);
    assert_eq!(finished(&g, &ordered), ordered);
    check(
        &mut g,
        r,
        (16., 84.),
        "only the new pair anchors its settlement",
    );
}

#[test]
fn nested_script_clock_does_not_steal_wait_teardown() {
    nested_clock_keeps_teardown_order(true);
}

#[test]
fn nested_script_clock_does_not_steal_ordinary_teardown() {
    nested_clock_keeps_teardown_order(false);
}

fn nested_clock_keeps_teardown_order(wait: bool) {
    let mut f = timed(true, (4, if wait { 9 } else { 4 }));
    let mut w = witness(
        &mut f,
        0xB00,
        "PrintC \"between:%g/%g\" (GetAV Health) (GetAV Endurance)",
    );
    if !wait {
        w.duration = 4;
    }
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(1, w);
    // Real GLOBs for the public SetGameHour callback, appended to the same synthetic load order.
    let globals = [
        (0x8B1, "GameYear", 2290_f32),
        (0x8B2, "GameMonth", 3.),
        (0x8B3, "GameDay", 15.),
        (0x8B4, "GameHour", 12.),
        (0x8B5, "GameDaysPassed", 4.),
        (0x8B6, "TimeScale", 30.),
    ]
    .map(|(id, name, value)| {
        record(
            b"GLOB",
            0,
            id,
            &[
                sub(b"EDID", z(name)),
                sub(b"FNAM", vec![b'f']),
                sub(b"FLTV", f32b(value)),
            ],
        )
    })
    .concat();
    let bytes = [plugin_bytes(), top(b"GLOB", &globals)].concat();
    let plugins = vec![Plugin::parse(&bytes, "Aid.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let schema =
        Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    f.forms = FormStore::build(&order, &schema);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    g.run_query(
        r#"Begin Function {}
SetEventHandler "ITR:OnEffectRemoved" (begin function {ref actor, ref source, int slot, ref caster}
if source == DualBuff && slot == 0
SetGameHour 13.01
endif
end)
End"#,
        Default::default(),
    )
    .unwrap();
    assert_eq!(g.world.advance_hours(1.).unwrap().hour, 13.);
    if wait {
        g.pass_wait_hours(1.);
    } else {
        g.cfg.frame_seconds = 4.;
        g.tick();
    }
    assert_eq!(g.world.calendar().unwrap().hour, 13.01);
    assert!(g.events.iter().any(
        |e| matches!(e.kind, EventKind::TimePassed { seconds, .. } if (1. ..2.).contains(&seconds))
    ));
    assert_eq!(finished(&g, &ids), ids);
    assert_eq!(g.console_out, ["between:16/4"]);
    check(
        &mut g,
        r,
        (16., 84.),
        "one numeric settlement, three finishes in the outer order",
    );
}

#[test]
fn timed_recovery_after_pair_is_not_overwritten() {
    let f = timed(true, (4, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    g.ingest(r, FormId(FOOD));
    damage(&mut g, r, 140.);
    let passed = g.pass_wait_hours(1.);
    assert_eq!(passed.health_restored, 0.); // Sleep healing did not execute.
    check(
        &mut g,
        r,
        (26., 74.),
        "10 points of ordinary effect recovery",
    );
}

#[test]
fn only_the_menu_wait_lane_changes_relative_to_generic_bulk() {
    let f = timed(true, (4, 9));
    for method in 0..4 {
        let mut g = game(&f);
        let r = actor(&mut g, true);
        g.ingest(r, FormId(DUAL_BUFF));
        damage(&mut g, r, 140.);
        match method {
            0 => {
                g.pass_wait_hours(1.);
            }
            1 => {
                g.pass_hours(1., false);
            } // shared by scripted advances and travel
            2 => {
                g.pass_hours_healing(1., true, true);
            }
            _ => g.advance_effects(120.),
        }
        check(
            &mut g,
            r,
            if method == 0 { (16., 84.) } else { (1., 99.) },
            method,
        );
    }
}

#[test]
fn actor_and_authority_exclusions_match_generic_bulk() {
    let f = timed(true, (4, 9));
    for case in 0..4 {
        let mut endpoints = Vec::new();
        for wait in [false, true] {
            let mut g = game(&f);
            let r = if case == 0 { P } else { actor(&mut g, true) };
            g.ingest(r, FormId(DUAL_BUFF));
            damage(&mut g, r, 140.);
            match case {
                1 => {
                    g.coop_guest = true;
                    g.world_logic_off = true;
                }
                2 => {
                    add_actor_value_damage(&mut g, r, ENDURANCE, 1.);
                }
                3 => {
                    g.extra.get_mut(&r).unwrap().dead = true;
                }
                _ => {}
            }
            if wait {
                g.pass_wait_hours(1.);
            } else {
                g.pass_hours(1., false);
            }
            endpoints.push((state(&mut g, r), held(&g, r), g.is_dead(r)));
        }
        assert_eq!(endpoints[0], endpoints[1], "exclusion {case}");
    }
}

#[test]
fn update_extension_prevents_stale_wait_settlement() {
    let mut f = timed(false, (70, 90));
    let w = witness(
        &mut f,
        0xB00,
        "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nEnd\nBegin ScriptEffectUpdate\nCastImmediateOnSelf DualBuff",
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
    g.pass_wait_hours(1.);
    check(
        &mut g,
        r,
        (20., 140.),
        "Update extended both modifiers before settlement",
    );
    assert_eq!(held(&g, r), (60., 3.));
    assert_eq!(g.console_out, ["first:20/7"]);
    for &id in &ids[1..] {
        let e = g.effects.iter().find(|e| e.id == id).unwrap();
        assert_eq!(e.elapsed, 120.);
        assert!(e.duration > e.elapsed);
    }
}

#[test]
fn update_extension_of_health_does_not_promote_a_collected_pair_to_solo_wait() {
    let mut f = timed(true, (70, 90));
    let w = witness_source(
        &mut f,
        0xB00,
        "Begin ScriptEffectUpdate\nModNthTempEffectTimeLeft 1 250\nEnd".into(),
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
    g.pass_wait_hours(1.);
    check(
        &mut g,
        r,
        (20., 140.),
        "the collected pair is no longer valid",
    );
    assert_eq!(held(&g, r), (60., 0.));
    assert_eq!(finished(&g, &ids), [ids[0], ids[2]]);
    assert!(g
        .effects
        .iter()
        .any(|e| e.id == ids[1] && e.elapsed < e.duration));
}

#[test]
fn separately_due_health_is_not_pooled_into_the_pair() {
    let mut f = timed(true, (4, 9));
    f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = 5;
    let mut endpoints = Vec::new();
    for wait in [false, true] {
        let mut g = game(&f);
        let r = actor(&mut g, true);
        g.ingest(r, FormId(DUAL_BUFF));
        g.ingest(r, FormId(SMALL_BUFF));
        damage(&mut g, r, 140.);
        if wait {
            g.pass_wait_hours(1.);
        } else {
            g.pass_hours(1., false);
        }
        endpoints.push(state(&mut g, r));
        assert_eq!(held(&g, r), (0., 0.));
    }
    assert_eq!(endpoints[0], endpoints[1]);
}

#[test]
fn restored_pair_has_no_live_ingestion_proof() {
    let f = timed(true, (4, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    damage(&mut g, r, 140.);
    let mut legacy = g.snapshot();
    legacy.aid_ingestions_v1.clear();
    let snapshot: fnv_game::game::GameSnapshot =
        serde_json::from_slice(&serde_json::to_vec(&legacy).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
    let mut g = fnv_extender::restore(&f.data, world, GameConfig::default(), &snapshot).unwrap();
    g.pass_wait_hours(1.);
    check(&mut g, r, (1., 99.), "restored pair stays on legacy path");
}
