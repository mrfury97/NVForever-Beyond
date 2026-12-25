//! A killing hit's OnDeath runs after the frame's dismemberment rolls (#7230).

use super::*;
use crate::hitvol::PosedParts;
use crate::sim::test_world::{placed, sim};
use crate::PlaySet;
use fnv_combat::data::BodyPart;
use fnv_game::combat::HitInfo;
use fnv_game::game::RunCtx;

const TARGET: FormId = FormId(0x801);

/// The shot: it kills, and queues its head explosion for [`resolve`], as combat does.
fn killing_head_shot(mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>, mut d: ResMut<Dismemberment>, mut fired: Local<bool>) {
    if std::mem::replace(&mut *fired, true) {
        return;
    }
    let died = with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.hit(TARGET, 1000.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..Default::default() }).died);
    assert!(died);
    d.checks.push(Check {
        target: TARGET,
        part: 0,
        on_hit: OnHit::Normal,
        crippled: true,
        corpse: false,
        overkill: 900.0,
        max_health: 100.0,
        by: Some(FormId::PLAYER_REF),
        point: V3::default(),
        dir: V3::default(),
        scripted: Some(Fate::Explode),
        roll: None,
        dressing: false,
    });
}

#[test]
fn the_killing_hits_ondeath_sees_the_head_it_exploded() {
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.game.cfg.resolve_scripted_dismemberment = true;
    rt.game
        .run_source(
            r#"SetEventHandler "OnDeath" (Begin Function {ref target, ref killer}
PrintC "head gone %g" (target.IsLimbGone 1)
End)"#,
            RunCtx::default(),
        )
        .unwrap();
    let mut actor = placed(TARGET.0, FormId::PLAYER_BASE.0);
    actor.sig = *b"ACHR";
    let bptd = FormId(0x900);
    let mut combat_forms = fnv_combat::CombatForms::default();
    combat_forms.body_parts.insert(bptd, BodyPartData {
        edid: None,
        model: None,
        ragdoll: None,
        parts: vec![BodyPart { part_type: Some("Head 1".into()), flags: vec!["Explodable".into()], ..BodyPart::default() }],
    });
    let mut parts = ActorParts::default();
    parts.by_ref.insert(TARGET.0, PosedParts { data: bptd, segments: Vec::new(), weapon: None });
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(sim(vec![], vec![actor]))
        .insert_resource(Combat::from_forms(combat_forms))
        .insert_resource(parts)
        .init_resource::<Dismemberment>()
        .add_message::<Dismembered>()
        .add_systems(Update, (killing_head_shot, resolve).chain().in_set(PlaySet::Activation));
    app.update();
    let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert!(game.is_dead(TARGET));
    assert_eq!(game.limbs_gone(TARGET), [(1, true)]);
    assert_eq!(game.console_out, ["head gone 1"]);
}
