//! #4345 named-dispel controls. The original 19 cases remain unchanged.
use super::*;

fn assert_finished(g: &Game, ids: &[u32]) {
    let finished: Vec<u32> = g
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::EffectFinished { id, .. } if ids.contains(&id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(finished, ids, "unchanged native finish order, exactly once");
    assert!(g.effects.iter().all(|e| !ids.contains(&e.id)));
}

#[test]
fn unverified_self_cast_and_mixed_extensions_keep_the_legacy_path() {
    let f = fixture_order(true);
    for (cast_first, extend) in [(true, false), (true, true), (false, true)] {
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let cast = |g: &mut Game| {
            call_on(g, r, 0x11D9, &[form(DUAL_BUFF)]);
        };
        let ingest = |g: &mut Game| {
            g.ingest(r, FormId(DUAL_BUFF));
        };
        if cast_first {
            cast(&mut g);
        } else {
            ingest(&mut g);
        }
        let ids: Vec<_> = g
            .effects
            .iter()
            .filter(|e| e.target == r)
            .map(|e| e.id)
            .collect();
        assert_eq!(ids.len(), 2);
        if extend {
            if cast_first {
                ingest(&mut g);
            } else {
                cast(&mut g);
            }
        }
        check(&mut g, r, (160., 0.), (cast_first, extend, "held"));
        damage(&mut g, r, 140.);
        named(&mut g, r, DUAL_BUFF);
        check(&mut g, r, (1., 99.), (cast_first, extend));
        assert_finished(&g, &ids);
    }
}

#[test]
fn separately_created_ingestion_groups_are_not_a_joint_pair() {
    let f = fixture_order(true);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let old = g.ingest(r, FormId(DUAL_BUFF)).effects;
    select(&mut g, r, HEALTH);
    let new = g.ingest(r, FormId(DUAL_BUFF)).effects;
    assert_eq!(new.len(), 1);
    assert!(g
        .effects
        .iter()
        .any(|e| e.id == old[1] && e.change.is_some_and(|c| c.code == ENDURANCE)));
    check(&mut g, r, (160., 0.), "mixed cohorts are held");
    damage(&mut g, r, 140.);
    named(&mut g, r, DUAL_BUFF);
    check(&mut g, r, (1., 99.), "mixed cohorts keep legacy removal");
    assert_finished(&g, &[old[1], new[0]]);
}

#[test]
fn indexed_removal_settles_an_authored_modifier_without_ingestion_proof() {
    let f = fixture_order(true);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.apply_magic_item(r, FormId(DUAL_BUFF), Some(r), false);
    assert_eq!(ids.len(), 2);
    assert!(g
        .effects
        .iter()
        .filter(|e| ids.contains(&e.id))
        .all(|e| { e.aid_state == fnv_game::game::AidEffectState::Unproven }));
    damage(&mut g, r, 140.);
    select(&mut g, r, ENDURANCE);
    check(
        &mut g,
        r,
        (76., 84.),
        "authored indexed END with Health still held",
    );
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
    assert_eq!(actor_value_temporary(&g, r, HEALTH), 60.);
}

#[test]
fn indexed_removal_requires_authored_modifier() {
    let mut f = fixture_order(true);
    f.data
        .magic_effects
        .get_mut(&FormId(TEST_END_MOD))
        .unwrap()
        .flags = 0;
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.run_query(
        "Begin Function {}\nSetBaseEffectFlag TestEndModifier 1 1\nEnd",
        Default::default(),
    )
    .unwrap();
    g.ingest(r, FormId(DUAL_BUFF));
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 3.);
    g.run_query(
        "Begin Function {}\nSetBaseEffectFlag TestEndModifier 1 0\nEnd",
        Default::default(),
    )
    .unwrap();
    damage(&mut g, r, 140.);
    select(&mut g, r, ENDURANCE);
    check(
        &mut g,
        r,
        (20., 140.),
        "unsupported indexed END release must stay legacy",
    );
}

#[test]
fn indexed_removal_rejects_live_duration_on_authored_instant_effect() {
    let f = fixture_order(true);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    damage(&mut g, r, 140.);
    let snapshot = g.snapshot();
    let mut updated = fixture_order(true);
    updated
        .data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()[1]
        .duration = 0;
    let world = World::restore(&updated.forms, &updated.refs, &snapshot.sim).unwrap();
    let mut restored = fnv_extender::restore(&updated.data, world, g.cfg, &snapshot).unwrap();
    assert_eq!(actor_value_temporary(&restored, r, ENDURANCE), 3.);
    select(&mut restored, r, ENDURANCE);
    check(
        &mut restored,
        r,
        (20., 140.),
        "live timer cannot qualify an authored instant slot",
    );
}

#[test]
fn runtime_recover_edit_does_not_establish_authored_eligibility() {
    let mut f = fixture_order(true);
    f.data
        .magic_effects
        .get_mut(&FormId(TEST_END_MOD))
        .unwrap()
        .flags = 0;
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.run_query(
        "Begin Function {}\nSetBaseEffectFlag TestEndModifier 1 1\nEnd",
        Default::default(),
    )
    .unwrap();
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 3.);
    // Changing it back cannot retroactively certify how the held modifier started.
    g.run_query(
        "Begin Function {}\nSetBaseEffectFlag TestEndModifier 1 0\nEnd",
        Default::default(),
    )
    .unwrap();
    damage(&mut g, r, 140.);
    named(&mut g, r, DUAL_BUFF);
    check(&mut g, r, (1., 99.), "runtime Recover is not authored");
    assert_finished(&g, &ids);
}

#[test]
fn same_source_finish_reentry_returns_without_a_second_reversal() {
    let mut f = fixture_order(true);
    let first = witness(&mut f, 0xB00,
        "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nRestoreAV Health 11\nDispel DualBuff\nPrintC \"returned:%g\" (GetAV Health)");
    let later = witness(
        &mut f,
        0xB01,
        "PrintC \"later:%g/%g\" (GetAV Health) (GetAV Endurance)",
    );
    let entries = f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap();
    entries.insert(0, first);
    entries.push(later);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    named(&mut g, r, DUAL_BUFF);
    assert_eq!(
        (g.console_out.clone(), state(&mut g, r)),
        (
            // The unchanged runtime continues this outer witness after nested Finish.
            vec![
                "first:16/4".to_owned(),
                "later:27/4".to_owned(),
                "returned:27".to_owned()
            ],
            (27., 73.)
        )
    );
    assert_finished(&g, &ids);
}

#[test]
fn named_pair_finishes_settled_even_below_the_repair_threshold() {
    // Experimental b40-80-d: first Finish 20/4; healing by 11 leaves 31/69.
    let mut f = fixture_order(true);
    let first = witness(
        &mut f,
        0xB00,
        "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nRestoreAV Health 11",
    );
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, first);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 80.);
    named(&mut g, r, DUAL_BUFF);
    assert_eq!(
        (g.console_out.clone(), state(&mut g, r)),
        (vec!["first:20/4".to_owned()], (31., 69.))
    );
    assert_finished(&g, &ids);
}

#[test]
fn serialized_restore_preserves_pools_and_timers_but_cannot_prove_ingestion() {
    let f = fixture_order(true);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    g.advance_effects(1.);
    let mut snapshot = g.checked_snapshot().unwrap();
    snapshot.aid_ingestions_v1.clear(); // Legacy checkpoint fixture.
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    let saved: fnv_game::game::GameSnapshot = serde_json::from_slice(&bytes).unwrap();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    let mut g = fnv_extender::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
    check(&mut g, r, (20., 140.), "restore");
    for id in &ids {
        let effect = g.effects.iter().find(|e| e.id == *id).unwrap();
        assert_eq!((effect.elapsed, effect.duration), (1., 9.));
    }
    named(&mut g, r, DUAL_BUFF);
    check(
        &mut g,
        r,
        (1., 99.),
        "unknown application provenance after restore",
    );
    assert_finished(&g, &ids);
}

#[test]
fn named_pair_keeps_legacy_actor_exclusions() {
    let f = fixture_order(true);
    for (player, dead, guest, expected) in [
        (true, false, false, (1., 99.)),
        (false, true, false, (-40., 140.)),
        (false, false, true, (1., 99.)),
    ] {
        let mut g = game(&f);
        let r = if player { P } else { actor(&mut g, true) };
        let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
        damage(&mut g, r, 140.);
        g.extra.get_mut(&r).unwrap().dead = dead;
        g.coop_guest = guest;
        g.world_logic_off = guest;
        named(&mut g, r, DUAL_BUFF);
        assert_eq!(state(&mut g, r), expected, "{:?}", (player, dead, guest));
        assert_eq!(g.is_dead(r), dead);
        assert_finished(&g, &ids);
    }
}

pub(super) fn named_recast_witness(f: &mut Fixture) {
    let script = witness(f, 0xB00, "CastImmediateOnSelf DualBuff");
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, script);
}

pub(super) fn assert_named_recast(g: &mut Game, r: FormId, old: &[u32]) {
    named(g, r, DUAL_BUFF);
    assert_finished(g, old);
    let numeric: Vec<_> = g
        .effects
        .iter()
        .filter(|e| e.target == r && e.source == FormId(DUAL_BUFF) && e.change.is_some())
        .collect();
    assert_eq!(
        numeric.len(),
        2,
        "a recast must not extend IDs awaiting teardown"
    );
    assert!(numeric
        .iter()
        .all(|e| !old.contains(&e.id) && e.elapsed == 0.));
    assert_eq!(actor_value_temporary(g, r, HEALTH), 60.);
    assert_eq!(actor_value_temporary(g, r, ENDURANCE), 3.);
    check(
        g,
        r,
        (76., 84.),
        "only new held values survive named teardown",
    );
}

#[test]
fn named_finish_recast_survives_teardown() {
    for listing in [true, false] {
        let mut f = fixture_order(listing);
        named_recast_witness(&mut f);
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let old = g.ingest(r, FormId(DUAL_BUFF)).effects;
        damage(&mut g, r, 140.);
        assert_named_recast(&mut g, r, &old);
    }
}

#[test]
fn named_pair_settles_without_early_unrelated_release_or_duplicate_notices() {
    let mut f = fixture_order(true);
    let first = witness(&mut f, 0xB00,
        "PrintC \"first:%g/%g/%g\" (GetAV Health) (GetAV Endurance) (GetAV Strength)\nRestoreAV Health 11");
    let later = witness(
        &mut f,
        0xB01,
        "PrintC \"later:%g/%g/%g\" (GetAV Health) (GetAV Endurance) (GetAV Strength)",
    );
    let entries = f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap();
    entries.insert(0, first);
    entries.insert(
        1,
        fnv_game::data::EffectItem {
            effect: FormId(MOD_STR),
            magnitude: 2,
            area: 0,
            duration: 9,
            actor_value: Some(STRENGTH),
            conditions: vec![],
        },
    );
    entries.push(later);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let independent = g.ingest(r, FormId(SMALL_BUFF)).effects[0];
    write(&mut g, r, 0x1010, HEALTH, 10.);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 150.);
    g.run_query(
        r#"Begin Function {}
SetEventHandler "ITR:OnEffectRemoved" (begin function {ref actor, ref source, int slot, ref caster}
PrintC "removed:%g:%g" slot (actor.GetAV Health)
end)
End"#,
        Default::default(),
    )
    .unwrap();
    named(&mut g, r, DUAL_BUFF);
    // Synthetic extension of the measured comparator: 25 natural + 10 permanent
    // + 25 independent + 60 selected = 120. Store 119, then honor actual healing.
    check(&mut g, r, (27., 108.), "named pair and live healing");
    assert_eq!(
        actor_value_parts(&mut g, r, HEALTH).unwrap(),
        [100., 10., 108.]
    );
    assert_eq!(actor_value_temporary(&g, r, HEALTH), 25.);
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
    assert_eq!(actor_value_temporary(&g, r, STRENGTH), 0.);
    assert_eq!(
        g.effects
            .iter()
            .find(|e| e.id == independent)
            .map(|e| (e.elapsed, e.duration)),
        Some((0., 8.))
    );
    assert_eq!(
        g.console_out,
        [
            "first:16/4/7",
            "removed:0:27",
            "removed:1:27",
            "removed:2:27",
            "removed:3:27",
            "later:27/4/5",
            "removed:4:27"
        ]
    );
    assert_finished(&g, &ids);
    named(&mut g, r, SMALL_BUFF);
    check(&mut g, r, (2., 108.), "independent health removed later");
    assert_finished(&g, &[independent]);
}
