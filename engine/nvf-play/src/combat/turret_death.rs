//! A creature killed by a hit sets off its destruction stage (docs/spec-notes/turret-death.md,
//! #8149, #9129): the game asks at the death (`CombatRequest::BlowUp`,
//! `fnv_game::turret_death`); here `Game::blow_up` reaches the stages of its destruction
//! data (a turret's one 0 % stage disables it, so no ragdoll is built and no corpse is
//! left), and the stages' explosions go off and their debris flies from the middle of its
//! body.
//!
//! Log: `turret death: <name> <id> blew up: explosion <id>, <n> pieces of debris <id> (its
//! destruction stage); removed | left standing`.

use super::*;
use crate::hitvol::ActorParts;
use crate::script::Runtime;

/// Where a turret's explosion goes off: the middle of its drawn body parts (a ceiling
/// turret hangs below its reference's spot), else its reference's spot [design].
pub(super) fn blast_point(parts: &ActorParts, sim: &SimState, actor: FormId) -> Option<V3> {
    if let Some(p) = parts.by_ref.get(&actor.0).filter(|p| !p.segments.is_empty()) {
        let n = p.segments.len() as f32;
        let sum = p.segments.iter().fold([0.0f32; 3], |s, g| [s[0] + (g.a[0] + g.b[0]) * 0.5, s[1] + (g.a[1] + g.b[1]) * 0.5, s[2] + (g.a[2] + g.b[2]) * 0.5]);
        return Some([sum[0] / n, sum[1] / n, sum[2] / n]);
    }
    sim.world.peek(actor).map(|s| s.pos)
}

/// `CombatRequest::BlowUp`: set off the creature's destruction stages, their explosions
/// and debris. Returns whether it was removed (a stage's Disable).
pub(super) fn blow_up(c: &mut Combat, parts: &ActorParts, sim: &mut SimState, rt: &mut Runtime, actor: FormId) -> bool {
    let name = sim.ref_name(Some(&rt.game), actor.0).map_or_else(|| actor.to_string(), |n| n.into_owned());
    if !rt.game.is_dead(actor) {
        info!("turret death: {name} {actor} is alive again: not blown up");
        return false;
    }
    // Where it is, read before its stage may disable it.
    let at = blast_point(parts, sim, actor);
    let Some(ch) = with_world(rt, sim, |rt| rt.game.blow_up(actor)) else {
        info!("turret death: {name} {actor}: no destruction stage left to go off");
        return false;
    };
    let id = |f: Option<FormId>| f.map_or_else(|| "none".to_string(), |f| f.to_string());
    let pieces: i32 = ch.debris.iter().map(|&(_, n)| n).sum();
    let what = format!("explosion {}, {pieces} pieces of debris {} (its destruction stage)", id(ch.explosions.first().copied()), id(ch.debris.first().map(|&(d, _)| d)));
    match at {
        Some(at) => {
            c.boom.extend(ch.explosions.iter().map(|&x| QueuedBlast { id: x, at, cause: None, normal: None, source: Some(actor), emitter: None, placed: None }));
            c.debris.extend(ch.debris.iter().filter(|&&(_, n)| n > 0).map(|&(d, n)| ObjectDebris { reference: actor, at, debris: d, count: n, outlives: true }));
        }
        None => info!("turret death: {name} {actor}: nowhere in the world to explode"),
    }
    info!("turret death: {name} {actor} blew up: {what}; {}", if ch.disabled { "removed" } else { "left standing" });
    ch.disabled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hitvol::{PartSegment, PosedParts};
    use crate::script::ScriptState;
    use fnv_combat::data::Limb;
    use fnv_sim::{SimConfig, World as SimWorld};

    /// A turret's blast goes off at the middle of its drawn body parts (a ceiling turret
    /// hangs below its reference's spot), not at the spot itself.
    #[test]
    fn the_blast_goes_off_at_the_middle_of_the_drawn_body() {
        let script = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let sim = SimState { forms, refs, world: SimWorld::new(forms, refs, SimConfig::default()) };
        let turret = FormId(0x1001);
        let mut parts = ActorParts::default();
        assert_eq!(blast_point(&parts, &sim, turret), None, "not drawn and not in the world");
        parts.by_ref.insert(
            turret.0,
            PosedParts {
                data: FormId(0x900),
                segments: vec![
                    PartSegment { part: 0, limb: Limb::Torso, a: [0.0, 0.0, 100.0], b: [0.0, 0.0, 60.0], radius: None, fitted: false },
                    PartSegment { part: 1, limb: Limb::Torso, a: [20.0, 0.0, 60.0], b: [20.0, 0.0, 20.0], radius: None, fitted: false },
                ],
                weapon: None,
            },
        );
        assert_eq!(blast_point(&parts, &sim, turret), Some([10.0, 0.0, 60.0]));
    }
}
