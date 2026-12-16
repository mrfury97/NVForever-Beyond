//! Actors' bodies for the ways the AI plans for them (#5547) [design].
//!
//! The AI planned every actor's way with the same 24-unit clearance, no slope limit and
//! never as a large creature, so a Deathclaw was led through gaps it cannot pass and
//! across "No Large Creatures" navmesh, and walkers up slopes their character does not
//! climb. Each actor whose body `nvf_play::hitvol` measured (its drawn bounds' height,
//! a creature's BBX radius) is given here what its character is made of: the radius it
//! blocks others with (`nvf_play::blocking::walking_radius` over its capsule) and its
//! capsule's slope limit (`nvf_play::phys::npc_params`). `fnv_ai::Ai::path_params`
//! turns that into its clearance, its slope limit and whether it is large; an actor no
//! longer measured (out of the drawn area, dead) goes back to the defaults.

use crate::residents::Residents;
use bevy::prelude::*;
use fnv_ai::NavBody;
use fnv_sim::FormId;
use nvf_play::phys::PhysState;
use std::collections::{BTreeSet, HashMap};

pub struct NavBodiesPlugin;

impl Plugin for NavBodiesPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, give.after(nvf_play::PlaySet::Scripts).before(crate::residents::drive));
    }
}

/// The body of actor `id` as `phys` knows it: its walking character's, or the one its
/// measured height would be given.
pub(crate) fn body_of(phys: &PhysState, id: u32) -> NavBody {
    let (radius, slope) = phys.npcs.get(&id).map_or_else(
        || {
            let p = nvf_play::phys::npc_params(phys.actor_heights.get(&id).copied());
            (p.radius, p.max_slope_deg)
        },
        |n| (n.ch.params.radius, n.ch.params.max_slope_deg),
    );
    NavBody { radius: nvf_play::blocking::walking_radius(radius, phys.actor_block_radii.get(&id).copied()), max_slope_deg: Some(slope) }
}

/// Gives the AI each measured actor's body when it changes, and takes it back when the
/// actor is no longer measured.
fn give(phys: Option<Res<PhysState>>, residents: Option<ResMut<Residents>>, mut given: Local<HashMap<u32, NavBody>>) {
    let (Some(phys), Some(mut residents)) = (phys, residents) else { return };
    let measured: BTreeSet<u32> = phys.actor_heights.keys().chain(phys.actor_block_radii.keys()).copied().collect();
    given.retain(|&id, _| {
        let keep = measured.contains(&id);
        if !keep {
            residents.set_nav_body(FormId(id), None);
        }
        keep
    });
    for id in measured {
        let body = body_of(&phys, id);
        if given.get(&id) != Some(&body) {
            residents.set_nav_body(FormId(id), Some(body));
            given.insert(id, body);
        }
    }
}
