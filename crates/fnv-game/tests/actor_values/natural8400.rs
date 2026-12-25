//! #8400: synthetic child of actor_values.rs. No installed files or extender required.
use super::*;
use av::{ENDURANCE, HEALTH};

fn stats(auto: bool) -> Fixture {
    let mut f = fixture();
    // Same synthetic supplier, level 4, END 4. Its copy inherits Stats but has
    // conflicting local level, attributes and Health. Only the supplier changes.
    let d = f.data.actors.get_mut(&FormId(NPC_GUARD)).unwrap();
    d.autocalc = auto;
    d.base_health = 47;
    f
}

fn check(g: &mut Game, id: u32, end: f64, hp: f64) {
    assert_eq!(get(g, id, ENDURANCE), end);
    assert_eq!(call(g, GET_BASE, id, &[code(HEALTH)]), hp, "computed base");
    assert_eq!(g.max_health(FormId(id)), hp, "natural maximum");
}

#[test]
fn initial_values_and_inheritance() {
    for (auto, hp) in [(false, 62.), (true, 77.)] {
        let f = stats(auto);
        let mut g = game(&f);
        for id in [GUARD_REF, COPY_REF] {
            assert_eq!(g.actor_level(FormId(id)), 4.);
            check(&mut g, id, 4., hp);
            assert_eq!(get(&mut g, id, HEALTH), hp);
        }
    }
}

#[test]
fn auto_negative_mod() {
    let f = stats(true);
    let mut g = game(&f);
    check(&mut g, GUARD_REF, 4., 77.);
    call(&mut g, MOD, GUARD_REF, &[code(ENDURANCE), n(-1.)]);
    check(&mut g, GUARD_REF, 3., 77.);
    assert_eq!(get(&mut g, GUARD_REF, HEALTH), 77.);
}

#[test]
fn auto_set_is_not_authored_endurance() {
    let f = stats(true);
    let mut g = game(&f);
    call(&mut g, SET, GUARD_REF, &[code(ENDURANCE), n(7.)]);
    check(&mut g, GUARD_REF, 7., 77.);
}

#[test]
fn inherited_auto_positive_mod_after_restore() {
    let f = stats(true);
    let mut g = game(&f);
    call(&mut g, MOD, COPY_REF, &[code(ENDURANCE), n(2.)]);
    let world = World::restore(&f.forms, &f.refs, &g.world.snapshot()).unwrap();
    let mut back = fnv_extender::restore(&f.data, world, GameConfig::default(), &g.snapshot()).unwrap();
    check(&mut back, GUARD_REF, 4., 77.);
    check(&mut back, COPY_REF, 6., 77.);
}

#[test]
fn auto_level_changes_only_the_level_term() {
    let f = stats(true);
    let mut g = game(&f);
    call(&mut g, MOD, GUARD_REF, &[code(ENDURANCE), n(2.)]);
    call(&mut g, 0x1133, GUARD_REF, &[n(8.)]); // SetLevel
    assert_eq!(g.actor_level(FormId(GUARD_REF)), 8.);
    check(&mut g, GUARD_REF, 6., 97.);
}

#[test]
fn auto_uses_live_coefficients_not_frozen_hp() {
    use fnv_sim::settings::Setting::Float;
    let mut f = stats(true);
    f.forms.settings.insert("favdnpchealthendurancemult".into(), Float(5.));
    f.forms.settings.insert("favdnpchealthlevelmult".into(), Float(5.));
    let mut g = game(&f);
    check(&mut g, GUARD_REF, 4., 77.);
    g.world.change_setting("fAVDNPCHealthEnduranceMult", Float(8.)).unwrap();
    g.world.change_setting("fAVDNPCHealthLevelMult", Float(7.)).unwrap();
    check(&mut g, GUARD_REF, 4., 92.);
    call(&mut g, MOD, GUARD_REF, &[code(ENDURANCE), n(1.)]);
    check(&mut g, GUARD_REF, 5., 92.);
}

#[test]
fn switching_the_supplier_flag_uses_neither_setav_nor_modav_on_auto() {
    let f = stats(false);
    let mut g = game(&f);
    call(&mut g, SET, COPY_REF, &[code(ENDURANCE), n(8.)]);
    call(&mut g, MOD, COPY_REF, &[code(ENDURANCE), n(-1.)]);
    check(&mut g, COPY_REF, 7., 77.);
    // Move to a distinct level so ignoring the switch cannot pass by coincidence.
    call(&mut g, 0x1133, COPY_REF, &[n(6.)]);
    g.run_query("Begin Function {}\nSetActorBaseFlagsLow 16 Guard\nEnd\n", fnv_game::game::RunCtx::default()).unwrap();
    check(&mut g, GUARD_REF, 4., 77.);
    check(&mut g, COPY_REF, 7., 87.);
}

#[test]
fn hand_set_tracks_permanent_inputs_not_level() {
    let f = stats(false);
    let mut g = game(&f);
    for (op, value, end, hp) in [(MOD, 2., 6., 72.), (MOD, -3., 3., 57.), (SET, 7., 6., 72.)] {
        call(&mut g, op, COPY_REF, &[code(ENDURANCE), n(value)]);
        check(&mut g, COPY_REF, end, hp);
        assert_eq!(get(&mut g, COPY_REF, HEALTH), hp);
    }
    call(&mut g, 0x1133, COPY_REF, &[n(8.)]);
    assert_eq!(g.actor_level(FormId(COPY_REF)), 8.);
    check(&mut g, COPY_REF, 6., 72.);
}

#[test]
fn endurance_damage_is_not_a_permanent_input() {
    for (auto, hp) in [(true, 77.), (false, 62.)] {
        let f = stats(auto);
        let mut g = game(&f);
        call(&mut g, DAMAGE, GUARD_REF, &[code(ENDURANCE), n(1.)]);
        check(&mut g, GUARD_REF, 3., hp);
        call(&mut g, RESTORE, GUARD_REF, &[code(ENDURANCE), n(1.)]);
        check(&mut g, GUARD_REF, 4., hp);
    }
}

#[test]
fn override_and_damage_are_separate_from_the_natural_maximum() {
    let f = stats(true);
    let mut g = game(&f);
    call(&mut g, SET, GUARD_REF, &[code(HEALTH), n(123.)]);
    call(&mut g, DAMAGE, GUARD_REF, &[code(HEALTH), n(11.)]);
    call(&mut g, MOD, GUARD_REF, &[code(ENDURANCE), n(-1.)]);
    assert_eq!(call(&mut g, GET_BASE, GUARD_REF, &[code(HEALTH)]), 123.);
    assert_eq!(get(&mut g, GUARD_REF, HEALTH), 112.);
    assert_eq!(g.max_health(FormId(GUARD_REF)), 77.);
}

#[test]
fn player_and_creature_keep_their_own_rules() {
    let f = stats(true);
    let mut g = game(&f);
    for (id, delta) in [(PLAYER, 20.), (CREA_REF, 0.)] {
        let hp = g.max_health(FormId(id));
        let end = get(&mut g, id, ENDURANCE);
        call(&mut g, MOD, id, &[code(ENDURANCE), n(1.)]);
        check(&mut g, id, end + 1., hp + delta);
    }
}

#[test]
fn missing_attributes_keep_the_permanent_endurance_fallback() {
    let mut f = stats(true);
    f.data.actors.get_mut(&FormId(NPC_GUARD)).unwrap().attributes = None;
    let mut g = game(&f);
    check(&mut g, GUARD_REF, 4., 77.);
    call(&mut g, SET, GUARD_REF, &[code(ENDURANCE), n(7.)]);
    call(&mut g, MOD, GUARD_REF, &[code(ENDURANCE), n(-1.)]);
    check(&mut g, GUARD_REF, 6., 87.);
    assert_eq!(g.max_health(FormId(CONT_REF)), 100.);
}

#[test]
fn disabling_auto_calc_reactivates_the_permanent_inputs() {
    let f = stats(true);
    let mut g = game(&f);
    call(&mut g, SET, COPY_REF, &[code(ENDURANCE), n(8.)]);
    call(&mut g, MOD, COPY_REF, &[code(ENDURANCE), n(-2.)]);
    g.run_query("Begin Function {}\nSetActorBaseFlagsLow 0 Guard\nEnd\n", fnv_game::game::RunCtx::default()).unwrap();
    check(&mut g, COPY_REF, 6., 72.);
    call(&mut g, MOD, COPY_REF, &[code(ENDURANCE), n(-1.)]);
    check(&mut g, COPY_REF, 5., 67.);
}

#[test]
fn health_percentage_uses_the_natural_base_without_changing_damage() {
    let f = stats(true);
    let mut g = game(&f);
    call(&mut g, DAMAGE, GUARD_REF, &[code(HEALTH), n(10.)]);
    call(&mut g, MOD, GUARD_REF, &[code(ENDURANCE), n(-1.)]);
    assert_eq!(fnv_game::functions::actor_value_parts(&mut g, FormId(GUARD_REF), HEALTH).unwrap(), [77., 0., 10.]);
    assert_eq!(get(&mut g, GUARD_REF, HEALTH), 67.);
    assert!(close(call(&mut g, GET_HEALTH_PERCENTAGE, GUARD_REF, &[]), 67. / 77.));
    assert!(!g.is_dead(FormId(GUARD_REF)));
}
