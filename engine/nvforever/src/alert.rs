//! How actors in a combat state look (docs/design/alert.md §5): the state itself is the
//! game's (`fnv_game::awareness`, fed by `detection.rs`).
//!
//! - **Weapon**: an actor in the alerted animation state (a combat state, or SetAlert)
//!   draws its weapon; back in Normal it holsters it again [documented: Alert is "weapon
//!   out", GECK wiki Category:Detection]. Only actors drawn with a weapon in hand or
//!   holster (`--actor-weapons`, holstered by default) have one to draw. Its current
//!   package has its say too [documented: GECK wiki Packages, Flags tab]: "Weapon
//!   Drawn" ("Actor will have weapon out during package") draws it, and "Weapons
//!   Unequipped" ("will not show any visible weapon while running this package, even if
//!   he has one equipped") holsters it and hides it, unless the actor is in a combat
//!   state [hypothesis: a fight comes first] (owner's playtest list 5 item 34: Sunny ran
//!   to the geckos without her weapon drawn; VCG02SunnyTravelToWell1 has Weapon Drawn).
//!   An actor fleeing a fight holsters it until it fights again [owner 2026-10-17;
//!   docs/design/combat-ai.md §12.2.1].
//! - **Warning** (`Game::warning_to`, not alerted): the actor draws its weapon and holds
//!   it while it says its warnings (GuardTrespass) [owner decision 2026-10-25: the
//!   original's warning guard drew and holstered his gun every 2.5 s (Gomorrah's
//!   cash-room guard, capture `warnings` cashroom_near, idles.md §14.3), which looks like
//!   an unintended quirk; draw and hold instead].
//! - **Head**: an Alert or Lost actor looks at where its latest alarm is (what it
//!   noticed, heard or last saw), at chest height; one in Combat looks at its target.
//!   The look is a [`LookOverride`] this module puts on and takes off again, never over
//!   one put there by something else (a conversation, a script's Look).
//! - **Body**: actors the AI moves (`--npc-packages`) turn and search there
//!   (`fnv_ai::alert`); the others stand where they are and only turn their heads.

use crate::actors::ActorWorld;
use crate::head_look::{LookAt, LookOverride};
use crate::limbs::ActorRig;
use crate::weapons::{WeaponHold, WeaponMode};
use bevy::prelude::*;
use fnv_game::awareness::State;
use fnv_game::package::flags;
use fnv_sim::FormId;
use nvf_play::player::EYE_HEIGHT;
use nvf_play::script::ScriptState;

pub struct AlertPlugin;

impl Plugin for AlertPlugin {
    fn build(&self, app: &mut App) {
        // [design, #2512] Flush package hiding before weapon-part visibility is composed.
        // After the warnings of the turn are told (`provoked::log_notes`): the draw a
        // warning causes is logged after that warning, not before it in the same frame as
        // an order left open between the two systems had it (#3403).
        app.add_systems(Update, show.after(nvf_play::PlaySet::Scripts).after(crate::provoked::log_notes).before(crate::weapons::reparent));
    }
}

/// On an actor's root while this module turns its head.
#[derive(Component)]
struct AlertLook(LookAt);

/// [design: show] On an actor's root while its package hides its weapon (Weapons Unequipped).
#[derive(Component)]
pub(crate) struct WeaponHidden;

/// The chest, as a fraction of the eye height (as `detection.rs` measures).
const CHEST: f32 = 0.75;

type Actors<'w> = (Entity, &'w ActorRig, Option<&'w mut WeaponHold>, Option<&'w LookOverride>, Option<&'w AlertLook>, Has<WeaponHidden>, (Has<crate::coop::Remote>, Has<crate::coop::Puppet>));

/// Puts this module's head look on an actor. The actor can be gone by the time the command
/// is applied (the host's disable despawned it in the same frame, a guest's copy of it
/// with it), so a missing entity is not an error [#8914].
fn put_look(commands: &mut Commands, e: Entity, at: LookAt) {
    commands.entity(e).try_insert((LookOverride(at), AlertLook(at)));
}

/// Takes this module's head look off again (same rule as [`put_look`]).
fn take_look(commands: &mut Commands, e: Entity) {
    commands.entity(e).try_remove::<(LookOverride, AlertLook)>();
}

fn show(mut commands: Commands, script: Option<Res<ScriptState>>, world: Option<Res<ActorWorld>>, mut actors: Query<Actors>) {
    let Some(game) = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) else { return };
    let drawn_by_default = world.is_some_and(|w| w.weapon_mode == WeaponMode::Drawn);
    for (e, rig, hold, forced, ours, hidden, (remote, puppet)) in &mut actors {
        let id = FormId(rig.reference);
        // A co-op copy of another game's actor (a guest's copy of the host's NPC, a
        // player's puppet) draws and holsters as that game sends: decided here from this
        // game's own alarm, the White Glove Society's drawn weapons were holstered again
        // every frame on a guest and they fought empty-handed (Beyond the Beef,
        // 2026-12-01 [observed]).
        let hold = hold.filter(|_| !remote && !puppet);
        if let Some(mut hold) = hold {
            let fighting = game.awareness.state(id).in_combat();
            let unequipped = !fighting && game.package_has(id, flags::WEAPONS_UNEQUIPPED);
            let fleeing = fighting && game.awareness.tactics.flights.contains_key(&id);
            let want = game.wants_weapon_out(id) || (drawn_by_default && !unequipped && !fleeing);
            if hold.test.is_none() && hold.drawn != want {
                hold.drawn = want;
                let why = if fleeing {
                    " (it flees)"
                } else if game.active_weapon_use(id).is_some() {
                    " (a weapon use)"
                } else if !fighting && want != game.draws_weapon(id) {
                    " (its package's flags)"
                } else if !fighting && want && game.warning_to(id).is_some() {
                    " (it warns the player)"
                } else {
                    ""
                };
                info!("alert: {} {id} {} its weapon{why}", game.data.name(id), if want { "draws" } else { "holsters" });
            }
            // Hidden while holstered under Weapons Unequipped; a creature's body weapon is
            // part of its body (its `Weapon` node carries body parts).
            let hide = unequipped && !hold.body && hold.anim.stage == fnv_actor::weapon::Stage::Holstered;
            if hide != hidden {
                // [design, #2512] reparent combines this marker with clip visibility
                // for model shapes, including parts mounted on separate back bones.
                if let Some(&part) = rig.nodes.get(hold.stance.weapon_node) {
                    commands.entity(part).try_insert(if hide { Visibility::Hidden } else { Visibility::Inherited });
                }
                if hide {
                    commands.entity(e).try_insert(WeaponHidden);
                } else {
                    commands.entity(e).try_remove::<WeaponHidden>();
                }
            }
        }
        let aware = game.awareness.get(id);
        let look = aware.and_then(|a| match a.state {
            // One it only still knows of: where it last knew it to be (#9215).
            State::Combat => a.combat_target().map(|(t, x)| match t {
                _ if !a.perceives(t) => LookAt::Point([x.at[0], x.at[1], x.at[2] + EYE_HEIGHT * CHEST]),
                FormId::PLAYER_REF => LookAt::Player,
                _ => LookAt::Actor(t.0),
            }),
            State::Alert | State::Lost => a.search_alarm().map(|x| LookAt::Point([x.at[0], x.at[1], x.at[2] + EYE_HEIGHT * CHEST])),
            State::Normal => None,
        });
        // Our look is on unless something else has put its own in its place since.
        let active = ours.is_some_and(|o| forced.is_some_and(|f| f.0 == o.0));
        match look {
            Some(at) if active && ours.is_some_and(|o| o.0 == at) => {}
            Some(at) if active || forced.is_none() => {
                put_look(&mut commands, e, at);
            }
            // Another's look comes first.
            Some(_) => {
                if ours.is_some() {
                    commands.entity(e).try_remove::<AlertLook>();
                }
            }
            None if active => {
                take_look(&mut commands, e);
            }
            None if ours.is_some() => {
                commands.entity(e).try_remove::<AlertLook>();
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static ERRORS: AtomicUsize = AtomicUsize::new(0);

    fn count_errors(_: BevyError, _: bevy::ecs::error::ErrorContext) {
        ERRORS.fetch_add(1, Ordering::SeqCst);
    }

    /// An actor despawned in the frame its look is put on or taken off is not an error
    /// (the guest of a co-op run logged one per disabled mongrel at Nipton, #8914).
    #[test]
    fn a_look_for_an_actor_that_is_gone_is_not_an_error() {
        let mut app = App::new();
        app.set_error_handler(count_errors);
        let gone = app.world_mut().spawn((LookOverride(LookAt::Player), AlertLook(LookAt::Player))).id();
        let kept = app.world_mut().spawn((LookOverride(LookAt::Player), AlertLook(LookAt::Player))).id();
        ERRORS.store(0, Ordering::SeqCst);
        app.world_mut().commands().entity(gone).despawn();
        take_look(&mut app.world_mut().commands(), gone);
        put_look(&mut app.world_mut().commands(), gone, LookAt::Player);
        take_look(&mut app.world_mut().commands(), kept);
        app.world_mut().flush();
        assert_eq!(ERRORS.load(Ordering::SeqCst), 0);
        assert!(app.world().get::<AlertLook>(kept).is_none(), "a live actor's look still comes off");
    }
}
