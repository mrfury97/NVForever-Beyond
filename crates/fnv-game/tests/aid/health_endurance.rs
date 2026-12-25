//! #4345: synthetic replay of published-for-review original observations. Compare
//! Health and damage separately; do not infer death or callback order from either.
use super::*;

#[path = "checkpoint.rs"]
mod checkpoint;
#[path = "joint_named.rs"]
mod joint_named;
#[path = "natural_expiry.rs"]
mod natural_expiry;
#[path = "wait_settlement.rs"]
mod wait_settlement;

fn fixture_order(health_first: bool) -> Fixture {
    let mut f = fixture();
    let npc = f.data.actors.get_mut(&FormId(LOW_HP_NPC)).unwrap();
    npc.autocalc = true;
    npc.level_raw = 2;
    npc.attributes.as_mut().unwrap()[(ENDURANCE - STRENGTH) as usize] = 4;
    if health_first {
        f.data
            .effect_items
            .get_mut(&FormId(DUAL_BUFF))
            .unwrap()
            .reverse();
    }
    f
}

fn write(g: &mut Game, actor: FormId, op: u16, code: u16, value: f64) {
    call_on(
        g,
        actor,
        op,
        &[ArgValue::Enum(code), ArgValue::Value(Value::Num(value))],
    );
}

fn actor(g: &mut Game, overridden: bool) -> FormId {
    let r = g
        .world
        .place(FormId(LOW_HP_NPC), Some(FormId(CELL)), [0.; 3], [0.; 3], 1)
        .unwrap();
    assert_eq!(g.max_health(r), 25.);
    if overridden {
        write(g, r, 0x100F, HEALTH, 100.);
    }
    r
}

fn damage(g: &mut Game, r: FormId, d: f64) {
    write(g, r, 0x1181, HEALTH, d);
}

fn named(g: &mut Game, r: FormId, source: u32) {
    call_on(g, r, 0x1142, &[form(source)]);
}

fn select(g: &mut Game, r: FormId, code: u16) {
    let index = g
        .effects
        .iter()
        .filter(|e| {
            e.target == r
                && !e.permanent
                && !e.inactive
                && e.duration > 0.
                && e.effect != FormId(UMON)
        })
        .position(|e| e.source == FormId(DUAL_BUFF) && e.change.is_some_and(|c| c.code == code))
        .unwrap();
    let source =
        format!("Begin Function {{}}\nSetFunctionValue (RemoveNthTempEffect {index})\nEnd");
    assert_eq!(
        g.run_query(
            &source,
            fnv_game::game::RunCtx {
                self_ref: Some(r),
                ..Default::default()
            }
        )
        .unwrap(),
        fnv_script::vm::XVal::Num(1.)
    );
}

fn state(g: &mut Game, r: FormId) -> (f64, f64) {
    let [_, _, d] = actor_value_parts(g, r, HEALTH).unwrap();
    (actor_value(g, r, HEALTH).unwrap(), d)
}

fn check(g: &mut Game, r: FormId, expected: (f64, f64), label: impl std::fmt::Debug) {
    assert_eq!(state(g, r), expected, "{label:?}");
    assert!(!g.is_dead(r), "{label:?}");
}

// Removal Order and Timing, Original.csv: paused named-dispel rows. A 20-damage
// replay is also a negative control below the END-only comparison threshold.
fn joint(health_first: bool, d: f64, expected: (f64, f64)) {
    let f = fixture_order(health_first);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    damage(&mut g, r, d);
    check(&mut g, r, (160. - d, d), "entry");
    named(&mut g, r, DUAL_BUFF);
    check(&mut g, r, expected, (health_first, d));
    assert_eq!(actor_value_temporary(&g, r, HEALTH), 0.);
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
}

#[test]
fn joint_health_first() {
    joint(true, 140., (16., 84.));
}
#[test]
fn joint_endurance_first() {
    joint(false, 140., (16., 84.));
}
#[test]
fn joint_unaffected_damage() {
    for first in [true, false] {
        joint(first, 80., (20., 80.));
        joint(first, 20., (80., 20.));
    }
}
#[test]
fn joint_equality_and_one_point_above() {
    joint(true, 85., (15., 85.));
    joint(true, 86., (16., 84.));
}

// Experimental Verification, Original.csv: b30/b31-140-h/e intermediate and final.
fn separate(first: u16, mid: (f64, f64), end: (f64, f64)) {
    for health_first in [true, false] {
        let f = fixture_order(health_first);
        let mut g = game(&f);
        let r = actor(&mut g, true);
        g.ingest(r, FormId(DUAL_BUFF));
        damage(&mut g, r, 140.);
        select(&mut g, r, first);
        check(&mut g, r, mid, (health_first, first, "first"));
        select(&mut g, r, if first == HEALTH { ENDURANCE } else { HEALTH });
        check(&mut g, r, end, (health_first, first, "second"));
    }
}

#[test]
fn separate_health_then_endurance() {
    separate(HEALTH, (1., 99.), (76., 24.));
}
#[test]
fn separate_endurance_then_health() {
    separate(ENDURANCE, (76., 84.), (16., 84.));
}

// Partial Endurance, Earlier-B-controls.csv. B10's synthetic entry damage is 105,
// vs 104.98 after recovery in the original; compare the exact paused exit pools.
fn b_control(extra: bool) {
    let f = fixture_order(false);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    select(&mut g, r, HEALTH);
    let independent = extra.then(|| g.ingest(r, FormId(SMALL_BUFF)).effects[0]);
    damage(&mut g, r, if extra { 105. } else { 80. });
    g.advance_effects(1.);
    let snapshot = g.snapshot();
    let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
    let mut g = fnv_extender::restore(&f.data, world, GameConfig::default(), &snapshot).unwrap();
    let timer = |g: &Game, id| {
        g.effects
            .iter()
            .find(|e| e.id == id)
            .map(|e| (e.duration, e.elapsed))
    };
    let before = independent.and_then(|id| timer(&g, id));
    select(&mut g, r, ENDURANCE);
    let end = if extra { (76., 49.) } else { (76., 24.) };
    check(&mut g, r, end, "END release");
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
    named(&mut g, r, DUAL_BUFF);
    check(&mut g, r, end, "repeat dispel");
    assert_eq!(before, independent.and_then(|id| timer(&g, id)));
    if extra {
        assert_eq!(actor_value_temporary(&g, r, HEALTH), 25.);
        named(&mut g, r, SMALL_BUFF);
        check(&mut g, r, (51., 49.), "independent release");
    }
}

#[test]
fn b08_terminal_endurance() {
    b_control(false);
}
#[test]
fn b10_other_health_is_held() {
    b_control(true);
}

fn end_only() -> Fixture {
    let mut f = fixture_order(false);
    f.data
        .effect_items
        .get_mut(&FormId(DUAL_BUFF))
        .unwrap()
        .retain(|e| e.actor_value == Some(ENDURANCE));
    f
}

// Equality/+1 isolate the hypothesis with a singleton END selection. The joint
// 85/86 boundary itself is directly measured; do not infer fractional rounding.
#[test]
fn terminal_threshold_and_permanent_vs_temporary_health() {
    let f = end_only();
    let just_above = f64::from(25_f32.next_up());
    for (perm, other, d, expected) in [
        (0., false, 24., (76., 24.)),
        (0., false, 25., (75., 25.)),
        (0., false, just_above, (76., 24.)),
        (25., false, 50., (75., 50.)),
        (25., false, 51., (76., 49.)),
        (0., true, 50., (75., 50.)),
        (0., true, 51., (76., 49.)),
    ] {
        let mut g = game(&f);
        let r = actor(&mut g, true);
        g.ingest(r, FormId(DUAL_BUFF));
        if other {
            g.ingest(r, FormId(SMALL_BUFF));
        }
        if perm > 0. {
            write(&mut g, r, 0x1010, HEALTH, perm);
        }
        damage(&mut g, r, d);
        select(&mut g, r, ENDURANCE);
        check(&mut g, r, expected, (perm, other, d));
        assert_eq!(
            actor_value_parts(&mut g, r, HEALTH).unwrap(),
            [100., perm, expected.1]
        );
        assert_eq!(
            actor_value_temporary(&g, r, HEALTH),
            if other { 25. } else { 0. }
        );
    }
}

#[test]
fn natural_health_and_legitimate_one_hp_are_not_inflated() {
    let f = end_only();
    let mut g = game(&f);
    let r = actor(&mut g, false);
    g.ingest(r, FormId(DUAL_BUFF));
    damage(&mut g, r, 24.);
    select(&mut g, r, ENDURANCE);
    check(&mut g, r, (1., 24.), "natural");

    let mut f = fixture_order(true);
    f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap()[0].magnitude = 88;
    let mut g = game(&f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    damage(&mut g, r, 140.);
    named(&mut g, r, DUAL_BUFF);
    check(&mut g, r, (1., 99.), "joint legitimate one");
}

#[test]
fn no_terminal_repair_for_ineligible_actor_states() {
    let f = end_only();
    for (player, hp, dead, down) in [
        (true, 20., false, false),
        (false, 0., false, false),
        (false, 20., true, false),
        (false, 20., false, true),
    ] {
        let mut g = game(&f);
        let r = if player { P } else { actor(&mut g, true) };
        g.ingest(r, FormId(DUAL_BUFF));
        // Bypass life transitions only to construct the deliberate exclusion states.
        add_actor_value_damage(&mut g, r, HEALTH, 100. - hp);
        g.extra.get_mut(&r).unwrap().dead = dead;
        if down {
            assert!(g.knock_out(r, fnv_game::unconscious::Cause::Essential, None));
        }
        select(&mut g, r, ENDURANCE);
        assert_eq!(
            state(&mut g, r),
            (hp, 100. - hp),
            "{:?}",
            (player, hp, dead, down)
        );
        assert_eq!(g.is_dead(r), dead);
        assert_eq!(g.knockout(r).is_some(), down);
        assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
    }
    for (guest, damaged_end) in [(true, false), (false, true)] {
        let mut g = game(&f);
        let r = actor(&mut g, true);
        g.ingest(r, FormId(DUAL_BUFF));
        damage(&mut g, r, 80.);
        if damaged_end {
            add_actor_value_damage(&mut g, r, ENDURANCE, 1.);
        }
        g.coop_guest = guest;
        g.world_logic_off = guest;
        select(&mut g, r, ENDURANCE);
        check(&mut g, r, (20., 80.), (guest, damaged_end));
        assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
    }
}

fn timed(health_first: bool, (h, e): (u32, u32)) -> Fixture {
    let mut f = fixture_order(health_first);
    for slot in f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap() {
        slot.duration = if slot.actor_value == Some(HEALTH) {
            h
        } else {
            e
        };
    }
    f
}

fn clock(f: &Fixture, d: f64, steps: &[u32], wait: bool, expected: (f64, f64)) {
    let mut g = game(f);
    let r = actor(&mut g, true);
    g.ingest(r, FormId(DUAL_BUFF));
    damage(&mut g, r, d);
    if wait {
        g.pass_wait_hours(1.);
    } else {
        for &dt in steps {
            g.cfg.frame_seconds = f64::from(dt);
            g.tick();
        }
    }
    check(&mut g, r, expected, (d, steps, wait));
    assert_eq!(actor_value_temporary(&g, r, HEALTH), 0.);
    assert_eq!(actor_value_temporary(&g, r, ENDURANCE), 0.);
}

// Order/Original.csv: recoveries measured after ordinary play and an actual menu
// hour. Exact synthetic values exclude recovery ticks. No ordinary timestep spans
// two distinct deadlines; no evidence claims that case or equates it with Wait.
#[test]
fn equal_deadlines_on_ordinary_ticks() {
    for order in [true, false] {
        let f = timed(order, (9, 9));
        for steps in [&[9][..], &[2, 1, 3, 3]] {
            clock(&f, 140., steps, false, (16., 84.));
        }
    }
}

#[test]
fn separated_deadlines_health_first_in_time() {
    for order in [true, false] {
        let f = timed(order, (4, 9));
        for steps in [&[4, 5][..], &[1, 2, 1, 2, 3]] {
            clock(&f, 140., steps, false, (76., 24.));
            clock(&f, 80., steps, false, (76., 24.));
        }
    }
}

#[test]
fn separated_deadlines_endurance_first_in_time() {
    for order in [true, false] {
        let f = timed(order, (9, 4));
        for steps in [&[4, 5][..], &[1, 2, 1, 2, 3]] {
            clock(&f, 140., steps, false, (16., 84.));
            clock(&f, 80., steps, false, (20., 80.));
        }
    }
}

#[test]
fn one_hour_wait_is_not_two_ordinary_ticks() {
    for (h, e) in [(4, 9), (9, 4)] {
        for order in [true, false] {
            let f = timed(order, (h, e));
            clock(&f, 140., &[], true, (16., 84.));
            clock(&f, 80., &[], true, (20., 80.));
        }
    }
}

fn witness(f: &mut Fixture, id: u32, body: &str) -> fnv_game::data::EffectItem {
    witness_source(f, id, format!("Begin ScriptEffectFinish\n{body}\nEnd"))
}

fn witness_source(f: &mut Fixture, id: u32, source: String) -> fnv_game::data::EffectItem {
    use fnv_game::data::{Compiled, EffectItem, MagicEffectDef};
    use fnv_game::game::GameEnv;
    use fnv_script::unit::{Header, ScriptKind, ScriptUnit, UnitOwner};
    let compiled = {
        let g = game(f);
        fnv_script::compile::compile(&source, &f.data.table, &GameEnv { g: &g }, None)
    };
    assert!(
        compiled.errors().next().is_none(),
        "{source}: {:?}",
        compiled.diags
    );
    let program = compiled.decode(&f.data.table).program;
    let script = ScriptUnit {
        plugin: "Aid.esm".into(),
        owner: UnitOwner::Script { form: id },
        kind: ScriptKind::Effect,
        header: Header {
            ref_count: compiled.refs.len() as u32,
            compiled_size: compiled.bytes.len() as u32,
            variable_count: compiled.variables.len() as u32,
            flags: 1,
        },
        variables: compiled.variables,
        refs: compiled.refs,
        has_scda: true,
        bytes: compiled.bytes,
        source: Some(source),
    };
    f.data.scripts.insert(FormId(id), f.data.units.len());
    f.data.units.push(Compiled::new(script, program, 0));
    let effect = FormId(id + 0x10);
    f.data.magic_effects.insert(
        effect,
        MagicEffectDef {
            archetype: 1,
            script: Some(FormId(id)),
            ..Default::default()
        },
    );
    EffectItem {
        effect,
        magnitude: 0,
        area: 0,
        duration: 9,
        actor_value: None,
        conditions: vec![],
    }
}

// Experimental Architecture.md b40/b41 and b42/b43. Give the first native
// witness the action in this synthetic fixture: assert numerical observations,
// not which record must execute first (#8606).
fn observed_joint(nested: bool) {
    let mut f = fixture_order(true);
    let first = witness(
        &mut f,
        0xB00,
        if nested {
            "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nDispel SmallBuff\nPrintC \"returned:%g\" (GetAV Health)"
        } else {
            "PrintC \"first:%g/%g\" (GetAV Health) (GetAV Endurance)\nRestoreAV Health 11\nPrintC \"returned:%g\" (GetAV Health)"
        },
    );
    let later = witness(
        &mut f,
        0xB01,
        "PrintC \"later:%g/%g\" (GetAV Health) (GetAV Endurance)",
    );
    let entries = f.data.effect_items.get_mut(&FormId(DUAL_BUFF)).unwrap();
    entries.insert(0, first);
    entries.push(later);
    if nested {
        let child = witness(
            &mut f,
            0xB02,
            "PrintC \"child:%g/%g\" (GetAV Health) (GetAV Endurance)",
        );
        f.data
            .effect_items
            .get_mut(&FormId(SMALL_BUFF))
            .unwrap()
            .push(child);
    }
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let mut ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    if nested {
        ids.extend(g.ingest(r, FormId(SMALL_BUFF)).effects);
    }
    damage(&mut g, r, 140.);
    named(&mut g, r, DUAL_BUFF);
    let end = if nested { (1., 99.) } else { (27., 73.) };
    let expected = if nested {
        vec!["first:16/4", "child:1/4", "returned:1", "later:1/4"]
    } else {
        vec!["first:16/4", "returned:27", "later:27/4"]
    };
    assert_eq!(
        (g.console_out.clone(), state(&mut g, r)),
        (expected.into_iter().map(str::to_owned).collect(), end)
    );
    for id in ids {
        assert_eq!(
            g.events
                .iter()
                .filter(
                    |e| matches!(e.kind, EventKind::EffectFinished { id: ended, .. } if ended == id)
                )
                .count(),
            1
        );
    }
}

#[test]
fn first_joint_finish_and_later_healing_reads() {
    observed_joint(false);
}
#[test]
fn first_joint_finish_and_nested_removal_reads() {
    observed_joint(true);
}

#[test]
fn selective_removal_notifies_once_and_keeps_reentrant_healing() {
    let f = fixture_order(false);
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let ids = g.ingest(r, FormId(DUAL_BUFF)).effects;
    g.ingest(r, FormId(SMALL_BUFF));
    damage(&mut g, r, 140.);
    g.run_query(
        r#"Begin Function {}
SetEventHandler "ITR:OnEffectRemoved" (begin function {ref actor, ref source, int slot, ref caster}
PrintC "removal:%g:%g" slot (actor.GetAV Health)
if slot == 0
actor.RestoreAV Health 11
endif
end)
End"#,
        Default::default(),
    )
    .unwrap();
    select(&mut g, r, ENDURANCE);
    // Q = 25 + 60 + 25; the ITR read is a native regression contract, not
    // an assertion about original extension callback scheduling.
    let before_health_release = state(&mut g, r);
    select(&mut g, r, HEALTH);
    let after_health_release = state(&mut g, r);
    assert_eq!(
        (before_health_release, after_health_release),
        ((87., 98.), (27., 98.))
    );
    assert_eq!(g.console_out, ["removal:0:76", "removal:1:27"]);
    for id in ids {
        assert_eq!(
            g.events
                .iter()
                .filter(
                    |e| matches!(e.kind, EventKind::EffectFinished { id: ended, .. } if ended == id)
                )
                .count(),
            1
        );
    }
    assert_eq!(actor_value_temporary(&g, r, HEALTH), 25.);
}

#[test]
fn selective_removal_settles_before_reentrant_independent_removal() {
    let f = end_only();
    let mut g = game(&f);
    let r = actor(&mut g, true);
    let end = g.ingest(r, FormId(DUAL_BUFF)).effects[0];
    let other = g.ingest(r, FormId(SMALL_BUFF)).effects[0];
    damage(&mut g, r, 105.);
    g.run_query(
        r#"Begin Function {}
SetEventHandler "ITR:OnEffectRemoved" (begin function {ref actor, ref source, int slot, ref caster}
if source == DualBuff
PrintC "before:%g" (actor.GetAV Health)
actor.Dispel SmallBuff
PrintC "after:%g" (actor.GetAV Health)
else
PrintC "nested:%g" (actor.GetAV Health)
endif
end)
End"#,
        Default::default(),
    )
    .unwrap();
    select(&mut g, r, ENDURANCE);
    check(&mut g, r, (51., 49.), "after nested removal");
    // Extension events may queue during reentry; the native Dispel itself is synchronous.
    let mut messages = g.console_out.clone();
    messages.sort();
    assert_eq!(messages, ["after:51", "before:76", "nested:51"]);
    for id in [end, other] {
        assert_eq!(
            g.events
                .iter()
                .filter(
                    |e| matches!(e.kind, EventKind::EffectFinished { id: ended, .. } if ended == id)
                )
                .count(),
            1
        );
    }
}
