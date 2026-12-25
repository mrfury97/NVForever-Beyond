//! JIP's physics functions on the engine's side (`fnv_extender::nvse_jip13`): a script's first
//! question about a reference is answered at once ([`PhysAnswer`], lent for the script
//! tick, #7900), and each frame the references the scripts asked about are told as the
//! physics has them (their bodies,
//! contacts, whether the player could grab them, an actor's ground), and what the
//! scripts asked is done (velocities, layers, properties, collision on and off, the
//! gravity, shoves along the ground).

use fnv_extender::traits::*;
use crate::combat::Knockback;
use crate::phys::PhysState;
use crate::script::ScriptState;
use crate::PlaySet;
use bevy::prelude::*;
use fnv_extender::nvse_jip13::{PhysBody, PhysRequest, PhysView};
use fnv_phys::script::BodyProperty;
use fnv_phys::world::{Filter, Owner};
use fnv_sim::FormId;

/// How long a shove pushes, seconds: SetVel's (`crate::console::SET_VEL_SECS`)
/// [hypothesis: a push without a fall slows as a SetVel push does].
const SHOVE_SECS: f32 = crate::console::SET_VEL_SECS;

/// The most a grabbed body may weigh, kilograms: `fGrabMaxWeightWalking`'s default
/// (`crate::grab`) [hypothesis: IsGrabbable asks of the walking limit].
const GRAB_MAX_MASS: f32 = 100.0;

/// How far below an actor's feet its ground is looked for, game units.
const GROUND_REACH: f32 = 24.0;

/// The physics world answering the scripts' first question about a reference during a
/// script tick (`fnv_game::phys_ask`, lent by `crate::script`): the view [`apply`] tells
/// every frame after, now (#7900).
pub(crate) struct PhysAnswer<'a, 'b>(pub(crate) &'a std::cell::RefCell<&'b mut PhysState>);

impl fnv_game::phys_ask::PhysAsk for PhysAnswer<'_, '_> {
    fn view(&self, r: FormId) -> Option<PhysView> {
        // Taken while a ray cast holds it: unanswered then, told from the next frame.
        let mut p = self.0.try_borrow_mut().ok()?;
        p.world.update_queries_no_hitvol();
        view_of(&mut p, r)
    }

    fn velocity(&self, r: FormId) -> Option<[f32; 3]> {
        let p = self.0.try_borrow().ok()?;
        if r == FormId::PLAYER_REF {
            p.player_velocity()
        } else {
            p.npc_velocity(r.0)
        }
    }
}

pub struct JipPhysicsPlugin;

impl Plugin for JipPhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, apply.after(PlaySet::Scripts).before(PlaySet::Ui));
    }
}

/// Whether a `SetActorVelocity` override for `r` asked for in this frame is dropped: the
/// player's when the frame is not `Playing` (the player does not move in a menu), an
/// actor's when the world does not step (`crate::coop_hold::world_goes_on`). The
/// override is for the next stepped frame; one asked for in MenuMode would otherwise
/// fire on the first frame after the menu closes (#8370) [design].
fn drops_actor_velocity(r: FormId, state: crate::PlayState, hold: crate::coop_hold::CoopHold) -> bool {
    if r == FormId::PLAYER_REF {
        state != crate::PlayState::Playing
    } else {
        !crate::coop_hold::world_goes_on(state, hold)
    }
}

/// Whether `r` moves as a character (the player, or an actor with a body in the physics)
/// rather than by its moving bodies: only a character's `SetActorVelocity` is held back by
/// [`drops_actor_velocity`]; a loose object's bodies take it as before [design].
fn is_character(p: &PhysState, r: FormId) -> bool {
    r == FormId::PLAYER_REF || p.npcs.contains_key(&r.0)
}

/// The velocity getters' actors (`Jip2State::velocity_asked`) synced from the physics into
/// `Jip2State::phys_velocity` for this frame (#8370). The set is pruned to the player and
/// the references that still have a character: a later question about one that left is
/// answered by the lent physics (`fnv_game::phys_ask::velocity`) and asks it in again
/// [design].
pub(crate) fn sync_asked_velocities(j: &mut fnv_extender::nvse_jip2::Jip2State, p: &PhysState) {
    let fnv_extender::nvse_jip2::Jip2State { velocity_asked, phys_velocity, .. } = j;
    phys_velocity.clear();
    velocity_asked.retain(|&r| {
        let v = if r == FormId::PLAYER_REF { p.player_velocity() } else { p.npc_velocity(r.0) };
        if let Some(v) = v {
            phys_velocity.insert(r, v);
            true
        } else {
            r == FormId::PLAYER_REF
        }
    });
}

/// The frame's state for [`drops_actor_velocity`] (an app without a `PlayState`: playing).
type FrameState<'w> = (Option<Res<'w, State<crate::PlayState>>>, Option<Res<'w, crate::coop_hold::CoopHold>>);

/// The references a dropped `SetActorVelocity` was logged for since the game last played:
/// one line each per menu, not one a frame from a MenuMode block.
#[derive(Default)]
struct DroppedLogged(std::collections::HashSet<FormId>);

fn apply(
    script: Option<ResMut<ScriptState>>,
    phys: Option<ResMut<PhysState>>,
    mut knocks: MessageWriter<Knockback>,
    (mut gravity, mut logged): (Local<Option<[f32; 3]>>, Local<DroppedLogged>),
    (state, hold): FrameState,
) {
    let (Some(mut script), Some(mut phys)) = (script, phys) else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    let g = &mut rt.game;
    let p = &mut *phys;
    let state = state.map_or(crate::PlayState::Playing, |s| *s.get());
    let hold = hold.as_deref().copied().unwrap_or_default();
    if state == crate::PlayState::Playing && !logged.0.is_empty() {
        logged.0.clear();
    }
    for req in g.take_phys_requests() {
        match req {
            PhysRequest::Velocity { r, body, linvel, angvel } => {
                p.world.set_script_velocity(r.0, body, linvel, angvel);
            }
            PhysRequest::Property { r, body, property, value } => {
                if let Some(prop) = BodyProperty::from_index(property) {
                    p.world.set_script_property(r.0, body, prop, value);
                }
            }
            PhysRequest::Layer { r, body, layer } => {
                p.world.set_script_layer(r.0, body, layer);
            }
            PhysRequest::Collision { r, on } => {
                let n = p.world.set_script_collision(r.0, on);
                info!("jip physics: {r} collision {} ({n} colliders)", if on { "on" } else { "off" });
            }
            PhysRequest::Gravity(v) => {
                let own = *gravity.get_or_insert_with(|| p.world.script_gravity());
                let to = v.unwrap_or(own);
                p.world.set_script_gravity(to);
                info!("jip physics: the moving bodies' gravity {to:?}");
            }
            PhysRequest::Shove { r, dir, speed } => {
                if speed != 0.0 {
                    let s = speed.signum();
                    knocks.write(Knockback { form_id: r.0, dir: [dir[0] * s, dir[1] * s], speed: speed.abs(), secs: SHOVE_SECS, attacker: 0, blow: 0, power: false });
                }
            }
            PhysRequest::ActorVelocity { r, velocity } => {
                if is_character(p, r) && drops_actor_velocity(r, state, hold) {
                    if logged.0.insert(r) {
                        info!("jip physics: SetActorVelocity on {r} dropped: asked for while the game is not playing ({state:?}); it holds for the next stepped frame only");
                    }
                    continue;
                }
                if !p.apply_script_velocity(r.0, velocity) {
                    for (axis, val) in velocity.into_iter().enumerate() {
                        if let Some(v) = val.and_then(fnv_phys::clamp_char_axis) {
                            p.world.set_ref_velocity(r.0, axis, v);
                        }
                    }
                }
            }
        }
    }
    let watched: Vec<FormId> = g.phys_watched().collect();
    if watched.is_empty() {
        return;
    }
    p.world.update_queries_no_hitvol();
    for r in watched {
        let view = view_of(p, r);
        g.set_phys_view(r, view);
    }
}

/// A reference's physics as the scripts see it; `None` when it has none.
pub(crate) fn view_of(p: &mut PhysState, r: FormId) -> Option<PhysView> {
    let ch = if r == FormId::PLAYER_REF { p.player.as_ref() } else { p.npcs.get(&r.0).map(|n| &n.ch) };
    let ground = ch.and_then(|c| {
        if !c.grounded {
            return None;
        }
        let from = [c.feet[0], c.feet[1], c.feet[2] + 2.0];
        let down = [0.0, 0.0, -1.0];
        let filter = Filter::excluding(c.key());
        let h = p.world.queries_for_ray(from, down, GROUND_REACH, &filter).ray(from, down, GROUND_REACH, &filter);
        Some(match h {
            Some(h) => {
                let on = match h.owner {
                    Owner::Ref { form_id, .. } | Owner::Actor { form_id, .. } => Some(FormId(form_id)),
                    _ => None,
                };
                (on, h.material)
            }
            None => (None, None),
        })
    });
    let bodies: Vec<PhysBody> = p
        .world
        .script_bodies(r.0)
        .into_iter()
        .map(|b| PhysBody {
            node: b.node,
            layer: b.layer,
            dynamic: b.dynamic,
            linvel: b.linvel,
            angvel: b.angvel,
            rotation: b.rotation,
            mass: b.mass,
            friction: b.friction,
            restitution: b.restitution,
            linear_damping: b.linear_damping,
            angular_damping: b.angular_damping,
            inertia: b.inertia,
        })
        .collect();
    if bodies.is_empty() && ch.is_none() {
        return None;
    }
    let mut contacts: Vec<FormId> = p
        .world
        .ref_contacts(r.0)
        .into_iter()
        .filter(|(_, _, d)| *d <= 0.5)
        .filter_map(|(_, o, _)| match o? {
            Owner::Ref { form_id, .. } | Owner::Actor { form_id, .. } if form_id != r.0 => Some(FormId(form_id)),
            _ => None,
        })
        .collect();
    contacts.sort();
    contacts.dedup();
    let grabbable = ch.is_none() && bodies.iter().any(|b| b.dynamic) && p.world.ref_mass(r.0).is_some_and(|m| m <= GRAB_MAX_MASS);
    Some(PhysView { bodies, contacts, grabbable, ground, phantom: false })
}

#[cfg(test)]
mod actor_velocity_gate_tests {
    use super::*;
    use crate::coop_hold::CoopHold;
    use crate::PlayState;

    /// A `SetActorVelocity` asked for in a menu never reaches the next stepped frame: the
    /// player's is dropped in any state but `Playing`, an actor's only while the world
    /// stands (#8370).
    #[test]
    fn menu_time_actor_velocity_is_dropped_for_the_player_and_standing_actors() {
        let npc = FormId(0x0001_2345);
        let alone = CoopHold::default();
        assert!(!drops_actor_velocity(FormId::PLAYER_REF, PlayState::Playing, alone));
        assert!(!drops_actor_velocity(npc, PlayState::Playing, alone));
        for state in [PlayState::Menu, PlayState::Dialogue, PlayState::Loading] {
            assert!(drops_actor_velocity(FormId::PLAYER_REF, state, alone), "{state:?}");
            assert!(drops_actor_velocity(npc, state, alone), "{state:?}");
        }
        // Co-op, another player in play: the world goes on behind this player's menu, so
        // the actors' overrides stay; the player still stands.
        let others_play = CoopHold::of(&[false], true);
        assert!(drops_actor_velocity(FormId::PLAYER_REF, PlayState::Menu, others_play));
        assert!(!drops_actor_velocity(npc, PlayState::Menu, others_play));
    }

    /// A character of made-up size and speed for `p` (the player, or an actor's body).
    fn add_body(p: &mut PhysState, id: u32, at: [f32; 3], v: [f32; 3]) {
        let mut ch = p.world.add_character(id, fnv_phys::CharacterParams::default(), at);
        ch.velocity = [v[0], v[1]];
        ch.vertical_speed = v[2];
        if id == FormId::PLAYER_REF.0 {
            p.player = Some(ch);
            return;
        }
        let standing_height = ch.params.height;
        p.npcs.insert(
            id,
            crate::phys::NpcBody {
                prev_feet: ch.feet,
                ch,
                velocity: [0.0; 2],
                script_vel: crate::phys::ScriptVelocity::default(),
                jump: false,
                sink: 0.0,
                lift: Default::default(),
                standing_height,
                sneak_crouch: false,
                step_accum: 0.0,
                last_step_dt: 0.0,
            },
        );
    }

    /// Only a character's override is gated; a loose object (no character) is not.
    #[test]
    fn only_characters_are_gated() {
        let mut p = PhysState::default();
        let (npc, loose) = (0x7701, FormId(0x7799));
        assert!(is_character(&p, FormId::PLAYER_REF));
        assert!(!is_character(&p, FormId(npc)));
        add_body(&mut p, npc, [100.0, 0.0, 10.0], [0.0; 3]);
        assert!(is_character(&p, FormId(npc)));
        assert!(!is_character(&p, loose));
    }

    /// The sync fills the asked actors that have a character and prunes the rest, the
    /// player always kept (#8370). Made-up values.
    #[test]
    fn asked_velocities_are_synced_and_pruned_to_characters() {
        let mut p = PhysState::default();
        let npc = 0x7701;
        add_body(&mut p, FormId::PLAYER_REF.0, [0.0, 0.0, 10.0], [50.0, -25.0, 12.0]);
        add_body(&mut p, npc, [100.0, 0.0, 10.0], [15.0, 20.0, -5.0]);
        let mut j = fnv_extender::nvse_jip2::Jip2State::default();
        j.velocity_asked.extend([FormId::PLAYER_REF, FormId(npc), FormId(0x7799)]);
        j.phys_velocity.insert(FormId(0x7798), [1.0, 2.0, 3.0]);
        sync_asked_velocities(&mut j, &p);
        assert_eq!(j.phys_velocity.len(), 2, "last frame's values go");
        assert_eq!(j.phys_velocity[&FormId::PLAYER_REF], [50.0, -25.0, 12.0]);
        assert_eq!(j.phys_velocity[&FormId(npc)], [15.0, 20.0, -5.0]);
        assert!(!j.velocity_asked.contains(&FormId(0x7799)), "a loose object is not synced");
        // The actor's body leaves the physics, the player's too: the actor is pruned, the
        // player kept.
        p.npcs.remove(&npc);
        p.player = None;
        sync_asked_velocities(&mut j, &p);
        assert!(j.phys_velocity.is_empty());
        assert_eq!(j.velocity_asked.iter().copied().collect::<Vec<_>>(), vec![FormId::PLAYER_REF]);
    }
}
