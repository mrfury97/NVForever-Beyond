//! Supported close, distinct deadlines written through the public timer API.
use super::*;

fn set_timer(g: &mut Game, actor: FormId, effect: &str, duration: f64, remaining: f64) {
    let source = format!(
        "array_var effects\narray_var row\nBegin Function {{}}\n\
         let effects := GetActiveEffectsInfo {effect}\nlet row := effects[0]\n\
         let row[\"Duration\"] := {duration}\nlet row[\"TimeLeft\"] := {remaining}\n\
         SetActiveEffectsInfo effects\nEnd"
    );
    g.run_query(
        &source,
        fnv_game::game::RunCtx {
            self_ref: Some(actor),
            ..Default::default()
        },
    )
    .unwrap();
}

fn timer(g: &Game, actor: FormId, effect: u32) -> (f64, f64) {
    let e = g
        .effects
        .iter()
        .find(|e| e.target == actor && e.effect == FormId(effect))
        .unwrap();
    (e.duration, e.elapsed)
}

#[test]
fn public_timer_can_express_distinct_one_ulp_deadlines() {
    let later = 1_f64.next_up();
    for order in [false, true] {
        let f = timed(order, (1, 1));
        for (late_effect, late_form, expected) in [
            ("TestEndModifier", TEST_END_MOD, (76., 24.)),
            ("TestHealthModifier", TEST_HEALTH_MOD, (16., 84.)),
        ] {
            let mut g = game(&f);
            let r = actor(&mut g, true);
            g.ingest(r, FormId(DUAL_BUFF));
            set_timer(&mut g, r, late_effect, later, later);
            assert_eq!(timer(&g, r, late_form), (later, 0.));
            damage(&mut g, r, 140.);
            tick(&mut g, 1.);
            let actual = state(&mut g, r);
            assert_eq!(actual, expected);
        }
    }
}
