//! Synthetic stable checkpoints in the native save container.
use super::*;
use fnv_game::game::{AidEffectState, GameSnapshot};
use fnv_save::{EngineSnapshot, SaveBody, SaveHeader, SaveKind};
use serde_json::json;

const MEMBERSHIP: &str = "aid_ingestions_v1";

fn body(g: &Game) -> Json {
    serde_json::to_value(SaveBody::new(
        g.checked_snapshot().unwrap(),
        EngineSnapshot::new(),
    ))
    .unwrap()
}

fn disk<'a>(f: &'a Fixture, cfg: GameConfig, body: &Json) -> Game<'a> {
    let dir = std::env::var_os("NVF_TEST_SAVE_DIR")
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let thread = std::thread::current();
    let path = dir.join(format!(
        "fnv-aid-checkpoint-{}-{:?}.nvfsave",
        std::process::id(),
        thread.id()
    ));
    let bytes = serde_json::to_vec(body).unwrap();
    fnv_save::write(
        &path,
        &SaveHeader::new(SaveKind::Manual),
        &[],
        &bytes,
        false,
    )
    .unwrap();
    let read = fnv_save::read_body::<SaveBody<GameSnapshot>>(&path);
    std::fs::remove_file(&path).unwrap();
    let (_, _, read) = read.unwrap();
    restore(f, cfg, &read.game)
}

fn restore<'a>(f: &'a Fixture, cfg: GameConfig, snapshot: &GameSnapshot) -> Game<'a> {
    let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
    Game::restore(&f.data, world, cfg, snapshot).unwrap()
}

fn pools(g: &Game, r: FormId) -> (f64, f64) {
    (
        actor_value_temporary(g, r, HEALTH),
        actor_value_temporary(g, r, ENDURANCE),
    )
}

#[test]
fn disk_distinguishes_ingestion_from_snapshot_collision_and_legacy() {
    let f = timed(true, (9, 9));
    let mut ingested = game(&f);
    let mut split = game(&f);
    let r = actor(&mut ingested, true);
    assert_eq!(r, actor(&mut split, true));
    let ids = ingested.ingest(r, FormId(DUAL_BUFF)).effects;
    for index in 0..2 {
        let mods = fnv_game::aid::Mods {
            only: Some(index),
            ..Default::default()
        };
        split.apply_magic_item_with(r, FormId(DUAL_BUFF), Some(r), false, &mods);
    }
    for g in [&mut ingested, &mut split] {
        damage(g, r, 140.);
        g.advance_effects(1.);
    }
    let saved = body(&ingested);
    let separate = body(&split);
    let mut legacy = saved.clone();
    assert_eq!(
        legacy["game"]
            .as_object_mut()
            .unwrap()
            .shift_remove(MEMBERSHIP),
        Some(json!([[ids[0], ids[0]], [ids[1], ids[0]]]))
    );
    assert_eq!(
        serde_json::to_vec(&legacy).unwrap(),
        serde_json::to_vec(&separate).unwrap()
    );
    let typed: GameSnapshot = serde_json::from_value(saved["game"].clone()).unwrap();
    assert_eq!(
        typed.aid_ingestions_v1,
        [(ids[0], ids[0]), (ids[1], ids[0])]
    );
    let mut partial = saved.clone();
    partial["game"][MEMBERSHIP].as_array_mut().unwrap().pop();

    for (checkpoint, expected) in [
        (&saved, (16., 84.)),
        (&separate, (1., 99.)),
        (&legacy, (1., 99.)),
        (&partial, (1., 99.)),
    ] {
        for lane in ["wait", "named", "tick"] {
            let mut g = disk(&f, ingested.cfg, checkpoint);
            check(&mut g, r, (20., 140.), (lane, "restore"));
            assert_eq!(pools(&g, r), (60., 3.));
            match lane {
                "wait" => {
                    g.pass_wait_hours(1.);
                }
                "named" => named(&mut g, r, DUAL_BUFF),
                _ => {
                    g.cfg.frame_seconds = 8.;
                    g.tick();
                }
            }
            check(&mut g, r, expected, lane);
            assert_eq!(pools(&g, r), (0., 0.));
        }
    }
}

#[test]
fn repeated_disk_checkpoints_do_not_replay_or_resettle() {
    let mut f = timed(true, (4, 9));
    let script = witness_source(&mut f, 0xB00, "Begin ScriptEffectStart\nPrintC \"start\"\nEnd\nBegin ScriptEffectFinish\nPrintC \"finish:%g/%g\" (GetAV Health) (GetAV Endurance)\nEnd".into());
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .insert(0, script);
    f.data.effect_items.get_mut(&FormId(SMALL_BUFF)).unwrap()[0].duration = 250;
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    let other = g.ingest(r, FormId(SMALL_BUFF)).effects[0];
    assert_eq!(g.console_out, ["start"]);
    damage(&mut g, r, 140.);
    g.advance_effects(1.);
    let snap = g.snapshot();
    assert_eq!(snap.aid_ingestions_v1.len(), 4);
    for _ in 0..3 {
        g = disk(&f, g.cfg, &body(&g));
        check(&mut g, r, (45., 140.), "before settlement");
        assert_eq!(pools(&g, r), (85., 3.));
        assert_eq!(g.snapshot().effects, snap.effects);
        assert_eq!(g.snapshot().aid_ingestions_v1, snap.aid_ingestions_v1);
        assert!(g.console_out.is_empty());
    }
    g.pass_wait_hours(1.);
    assert_eq!(g.console_out, ["finish:16/4"]);
    let finished = |g: &Game| {
        g.events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::EffectFinished { id, .. } if ids.contains(&id) => Some(id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(finished(&g), ids);
    check(&mut g, r, (16., 109.), "after settlement");
    assert_eq!(pools(&g, r), (25., 0.));

    g = disk(&f, g.cfg, &body(&g));
    assert_eq!(g.snapshot().aid_ingestions_v1, [(other, other)]);
    g.pass_wait_hours(1.);
    check(&mut g, r, (16., 109.), "after another restore and Wait");
    assert_eq!(pools(&g, r), (25., 0.));
    assert!(g.console_out.is_empty());
    assert!(finished(&g).is_empty());
    let effect = g.effects.iter().find(|e| e.id == other).unwrap();
    assert_eq!((effect.elapsed, effect.duration), (241., 250.));
}

#[test]
fn disk_preserves_callback_group_boundaries_and_named_recast() {
    for listing in [true, false] {
        let mut f = timed(listing, (2, 2));
        natural_expiry::older_ordinary_witness(&mut f);
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let [witness, first, second] = natural_expiry::align_older_ordinary_witness(&mut g, r);
        let mut g = disk(&f, g.cfg, &body(&g));
        assert_eq!(
            g.snapshot().aid_ingestions_v1,
            [(witness, witness), (first, first), (second, first)]
        );
        g.cfg.frame_seconds = 2.;
        g.tick();
        assert_eq!(g.console_out, ["old:20/7"]);
        check(
            &mut g,
            r,
            (16., 84.),
            "only the restored pair anchors ordinary settlement",
        );

        let mut f = fixture_order(listing);
        joint_named::named_recast_witness(&mut f);
        let mut g = game(&f);
        let r = actor(&mut g, true);
        let old = g.ingest(r, FormId(DUAL_BUFF)).effects;
        damage(&mut g, r, 140.);
        let mut g = disk(&f, g.cfg, &body(&g));
        assert_eq!(g.snapshot().aid_ingestions_v1.len(), 3);
        joint_named::assert_named_recast(&mut g, r, &old);
        let mut g = disk(&f, g.cfg, &body(&g));
        assert!(
            g.snapshot().aid_ingestions_v1.is_empty(),
            "the direct recast gains no ingestion proof"
        );
        assert_eq!(pools(&g, r), (60., 3.));
        check(
            &mut g,
            r,
            (76., 84.),
            "the replacement's held values survive another load",
        );
    }
}

#[test]
fn disk_drops_only_proof_using_a_pool_with_a_missing_contribution() {
    let lost = FormId(0x01000b20);
    for (relevant, ingested, parts) in [
        (true, true, false),
        (true, false, false),
        (true, false, true),
        (false, true, false),
    ] {
        let mut f = timed(true, (9, 9));
        let source = FormId(DUAL_BUFF);
        let mut effects = f.data.effect_items[&source].clone();
        if !relevant {
            effects.truncate(1);
            effects[0].effect = FormId(MOD_STR);
            effects[0].actor_value = Some(STRENGTH);
        }
        if parts {
            for (index, effect) in effects.iter_mut().enumerate() {
                let mut def = f.data.magic_effects[&effect.effect].clone();
                def.archetype = fnv_game::data::ARCHETYPE_VALUE_AND_PARTS;
                effect.effect = FormId(lost.0 + 1 + index as u32);
                f.data.magic_effects.insert(effect.effect, def);
            }
        }
        f.data.effect_items.insert(lost, effects);
        f.data.sigs.insert(lost, *b"ALCH");
        f.data
            .ingestibles
            .insert(lost, f.data.ingestibles[&source].clone());
        let mut g = game(&f);
        let affected = actor(&mut g, true);
        let clean = actor(&mut g, true);
        if ingested {
            g.ingest(affected, lost);
        } else {
            g.apply_magic_item_with(affected, lost, Some(affected), false, &Default::default());
        }
        let survivor = g.ingest(affected, source).effects;
        let unaffected = g.ingest(clean, source).effects;
        damage(&mut g, affected, if relevant { 180. } else { 140. });
        damage(&mut g, clean, 140.);
        let saved = body(&g);
        let mut typed: SaveBody<GameSnapshot> = serde_json::from_value(saved).unwrap();
        assert_eq!(
            typed.game.drop_gone(|id| id == lost),
            if relevant { 2 } else { 1 }
        );
        // Some callers reserialize the remapped snapshot before restore.
        let mut loaded = disk(&f, g.cfg, &serde_json::to_value(typed).unwrap());
        let group = |g: &Game, ids: &[u32]| {
            g.snapshot()
                .aid_ingestions_v1
                .into_iter()
                .filter(|(id, _)| ids.contains(id))
                .count()
        };
        assert_eq!(group(&loaded, &survivor), if relevant { 0 } else { 2 });
        assert_eq!(group(&loaded, &unaffected), 2);
        assert_eq!(
            pools(&loaded, affected),
            if relevant { (120., 6.) } else { (60., 3.) }
        );
        // Suppressed proof stays suppressed on a second intact load.
        loaded = disk(&f, loaded.cfg, &body(&loaded));
        assert_eq!(group(&loaded, &survivor), if relevant { 0 } else { 2 });
        named(&mut loaded, affected, DUAL_BUFF);
        named(&mut loaded, clean, DUAL_BUFF);
        check(
            &mut loaded,
            affected,
            if relevant { (1., 159.) } else { (16., 84.) },
            (relevant, ingested, parts),
        );
        check(
            &mut loaded,
            clean,
            (16., 84.),
            "other actor retains valid proof",
        );
        assert_eq!(
            pools(&loaded, affected),
            if relevant { (60., 3.) } else { (0., 0.) }
        );
    }
}

#[test]
fn disk_keeps_a_surviving_member_without_its_anchor() {
    let f = timed(true, (9, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    select(&mut g, r, HEALTH);
    damage(&mut g, r, 80.);
    let mut g = disk(&f, g.cfg, &body(&g));
    assert_eq!(g.snapshot().aid_ingestions_v1, [(ids[1], ids[0])]);
    check(&mut g, r, (20., 80.), "remaining END");
    assert_eq!(pools(&g, r), (0., 3.));
    g.cfg.frame_seconds = 9.;
    g.tick();
    check(&mut g, r, (76., 24.), "ordinary END settlement");
    assert_eq!(pools(&g, r), (0., 0.));
}

#[test]
fn disk_rejects_a_missing_anchor_before_slot_zero() {
    let f = timed(true, (9, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    let [h, e] = ids[..] else {
        panic!("expected a pair")
    };
    let mut checkpoint = body(&g);
    checkpoint["game"]["effects"][0]["id"] = json!(h + 1);
    checkpoint["game"]["effects"][1]["id"] = json!(e + 1);
    checkpoint["game"]["next_effect"] = json!(e + 2);
    checkpoint["game"][MEMBERSHIP] = json!([[h + 1, h], [e + 1, h]]);
    let mut loaded = disk(&f, g.cfg, &checkpoint);
    assert!(loaded.snapshot().aid_ingestions_v1.is_empty());
    check(
        &mut loaded,
        r,
        (20., 140.),
        "the held state does not change",
    );
    named(&mut loaded, r, DUAL_BUFF);
    check(
        &mut loaded,
        r,
        (1., 99.),
        "impossible provenance uses legacy removal",
    );
}

#[test]
fn disk_rejects_duplicate_claims_without_dropping_an_unrelated_group() {
    let f = timed(true, (9, 9));
    let mut g = game(&f);
    let a = actor(&mut g, true);
    let b = actor(&mut g, true);
    let first = g.ingest(a, FormId(DUAL_BUFF)).effects;
    let second = g.ingest(b, FormId(DUAL_BUFF)).effects;
    let mut checkpoint = body(&g);
    checkpoint["game"][MEMBERSHIP]
        .as_array_mut()
        .unwrap()
        .push(json!([first[1], first[0]]));
    let loaded = disk(&f, g.cfg, &checkpoint);
    assert_eq!(
        loaded.snapshot().aid_ingestions_v1,
        [(second[0], second[0]), (second[1], second[0])]
    );
}

#[test]
fn disk_rejects_bad_membership_without_rejecting_base_state() {
    let f = timed(true, (9, 9));
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    damage(&mut g, r, 140.);
    let [h, e] = ids[..] else {
        panic!("expected a pair")
    };
    let checkpoint = body(&g);
    let mut legacy = checkpoint.clone();
    let old = legacy["game"].as_object_mut().unwrap();
    let known = old.remove(MEMBERSHIP).unwrap();
    old.insert("aid_ingestions_v2".into(), known);
    let verify = |value: &Json, fixture: &Fixture| {
        let g = disk(fixture, g.cfg, value);
        assert!(g
            .effects
            .iter()
            .all(|e| e.aid_state == AidEffectState::Unproven));
        assert_eq!(pools(&g, r), (60., 3.));
    };
    verify(&legacy, &f);
    for invalid in [
        json!({"malformed": true}),
        json!([[h, h], [e, "not an ID"]]),
        json!([[h, h], [e, h], ["0x01000001", h]]),
        json!([[h, h], [e, h], [e, h]]),
        json!([[h, h], [e, h], [e + 1, h]]),
        json!([[h, e], [e, e]]),
    ] {
        let mut edited = checkpoint.clone();
        edited["game"][MEMBERSHIP] = invalid;
        verify(&edited, &f);
    }
    let mut reordered = checkpoint.clone();
    reordered["game"][MEMBERSHIP] = json!([[h, h], [e, h], [e + 1, h]]);
    let mut loaded: SaveBody<GameSnapshot> = serde_json::from_value(reordered).unwrap();
    assert_eq!(loaded.game.drop_gone(|_| false), 0);
    let mut remapped = restore(&f, g.cfg, &loaded.game);
    named(&mut remapped, r, DUAL_BUFF);
    check(
        &mut remapped,
        r,
        (1., 99.),
        "dangling claim still invalidates its group after reorder",
    );
    for (field, value) in [
        ("id", json!(h)),
        ("index", json!(0)),
        ("source", json!(FormId(SMALL_BUFF))),
        ("target", json!(FormId(0xff000099))),
        ("caster", json!(P)),
    ] {
        let mut edited = checkpoint.clone();
        edited["game"]["effects"][1][field] = value;
        verify(&edited, &f);
    }
    let mut reused_id = checkpoint.clone();
    reused_id["game"]["next_effect"] = json!(e);
    verify(&reused_id, &f);
    let mut incompatible = timed(true, (9, 9));
    incompatible
        .data
        .magic_effects
        .get_mut(&FormId(TEST_END_MOD))
        .unwrap()
        .flags = 0;
    verify(&checkpoint, &incompatible);
}
