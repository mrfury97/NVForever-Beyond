//! Fixed surfaces just over an actor's feet: road decks whose navmesh runs under them (#6651).
//! At Grub n' Gulp the navmesh (NAVM 0x0015FA02) runs about 30 units under the top of the
//! static road slab HighwayEndCap01 (0x000F0E5B), which stands 55 units over the terrain
//! there [observed: `fnvtool nav near`, `fnvtool phys cell --drop`, issue #6651]. An actor
//! standing at the navmesh's height without a character was drawn inside the slab, and a
//! corpse killed there started its ragdoll straddling the deck and wedged into it.
//!
//! The rule [design, #6651; how the original settles this is a hypothesis, observer check
//! 6651-actor-under-a-road-deck]: feet that stand on nothing (no collision within
//! [`DECK_FOOT_GAP`] under them, or inside a solid) with a fixed, near-level surface other
//! than the terrain at most [`DECK_REACH`] over them stand on that surface: an actor drawn
//! standing is drawn on it (`PhysState::standing_drawn_feet`), and a ragdoll about to start
//! with its lowest bone so is lifted whole until each bone under such a surface is
//! `sinking::START_CLEARANCE` over it ([`PhysState::lift_onto_deck`], nvforever
//! `ragdoll.rs` `out_of_terrain`). docs/spec-notes/physics.md §6.11.1.

use super::sinking::{clearing_lift, Lift};
use super::{trace::owner_name, PhysState};
use fnv_phys::Filter;

/// How far over the feet (or a ragdoll's lowest bone) a fixed surface is looked for, game
/// units [design, #6651: the navmesh ran 29.5 under HighwayEndCap01's deck, observed: issue
/// #6651; well under the height of any character but the smallest, so a body standing at
/// such feet would be inside what lies over them].
pub const DECK_REACH: f32 = 40.0;

/// Feet with a collision this close under them stand on it, not on a deck over them, game
/// units [design, #6651: navmesh and authored heights lie within a few units of the floor
/// they were made on, up to 8 off the smoothed landscape (#2149); a radroach under a table
/// stands on the floor, not on the table top]. At Grub n' Gulp the terrain lay 25 under the
/// navmesh [observed: issue #6651].
pub const DECK_FOOT_GAP: f32 = 12.0;

/// A deck's surface is tilted at most this far from level (the cosine of its normal against
/// the world's up axis, either way up: a zero-thickness road mesh's triangles face up and
/// down at random, issue #6651) [design: a road or a floor, not a wall or a ramp's side].
pub const DECK_MIN_COS: f32 = 0.7;

/// The surface a deck query found: its bare height, its drawn height
/// (`PhysState::drawn_over`) and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Deck {
    pub bare: f32,
    pub drawn: f32,
    pub onto: String,
}

/// Whether a ray hit's surface is level enough for a deck ([`DECK_MIN_COS`]).
pub fn level_enough(normal: [f32; 3]) -> bool {
    normal[2].abs() >= DECK_MIN_COS
}

impl PhysState {
    /// The fixed, near-level surface other than the terrain whose top lies over `at` by more
    /// than `min_over` and at most [`DECK_REACH`], seen from `top` (the first such surface a
    /// ray straight down from there meets): `None` when there is none, when the ray starts
    /// inside a solid or when the first thing it meets is not level. Actors, loose bodies and
    /// the layers characters pass through are left out.
    fn deck_from(&mut self, at: [f32; 3], top: f32, min_over: f32) -> Option<Deck> {
        let mut filter = Filter { no_actors: true, no_terrain: true, no_dynamic: true, exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()), ..Default::default() };
        filter.exclude.extend(self.npcs.values().map(|b| b.ch.key()));
        let len = top - at[2];
        if len <= 0.0 {
            return None;
        }
        let hit = self.ray([at[0], at[1], top], [0.0, 0.0, -1.0], len, filter)?;
        let over = hit.point[2] - at[2];
        if hit.distance < 0.01 || !level_enough(hit.normal) || over <= min_over || over > DECK_REACH {
            return None;
        }
        Some(Deck { bare: hit.point[2], drawn: self.drawn_over(&hit), onto: owner_name(Some(hit.owner)) })
    }

    /// Whether `feet` stand on something: a collision (the terrain included) within
    /// [`DECK_FOOT_GAP`] under them, met by a ray from 1 unit over them that does not start
    /// inside a solid.
    fn footing(&mut self, feet: [f32; 3]) -> bool {
        let mut filter = Filter { no_actors: true, exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()), ..Default::default() };
        filter.exclude.extend(self.npcs.values().map(|b| b.ch.key()));
        self.ray([feet[0], feet[1], feet[2] + 1.0], [0.0, 0.0, -1.0], 1.0 + DECK_FOOT_GAP, filter).is_some_and(|h| h.distance >= 0.01)
    }

    /// The deck actor feet standing at `feet` without a character stand on (the module's
    /// rule): a fixed surface other than the terrain over them by more than the rest
    /// tolerance and at most [`DECK_REACH`], with nothing under the feet within
    /// [`DECK_FOOT_GAP`]. `None`: they stand where they are.
    pub fn deck_over_feet(&mut self, feet: [f32; 3]) -> Option<Deck> {
        if self.footing(feet) {
            return None;
        }
        self.deck_from(feet, feet[2] + DECK_REACH, super::REST_TOLERANCE)
    }

    /// How far a ragdoll about to start in the pose `points` (an index and a body's centre)
    /// must rise to come out of a deck it straddles: when its lowest body has a deck over it
    /// (seen from over the pose's highest body, so a pose wholly under a table top is left
    /// alone) more than `min_depth` over its centre and stands on nothing
    /// ([`DECK_FOOT_GAP`]), every body rises until each body with a deck over it is
    /// `sinking::START_CLEARANCE` over that deck. `None`: it starts as it is.
    pub fn lift_onto_deck(&mut self, points: &[(usize, [f32; 3])], min_depth: f32) -> Option<Lift> {
        let top = points.iter().map(|p| p.1[2]).fold(f32::NEG_INFINITY, f32::max) + 1.0;
        let lowest = points.iter().map(|p| p.1).min_by(|a, b| a[2].total_cmp(&b[2]))?;
        self.deck_from(lowest, top, min_depth)?;
        if self.footing(lowest) {
            return None;
        }
        let mut decks = Vec::new();
        for &(i, p) in points {
            if let Some(d) = self.deck_from(p, top, 0.0) {
                decks.push((i, p[2], d));
            }
        }
        let (index, up) = clearing_lift(decks.iter().map(|d| (d.0, d.1, d.2.bare)))?;
        let (_, z, d) = decks.into_iter().find(|d| d.0 == index)?;
        Some(Lift { index, under: d.bare - z, up, onto: d.onto })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_road_mesh_faces_up_or_down_and_a_wall_is_no_deck() {
        assert!(level_enough([0.0, 0.0, 1.0]));
        assert!(level_enough([0.0, 0.0, -1.0]), "a zero-thickness road's downward triangle");
        assert!(level_enough([0.5, 0.0, 0.8]));
        assert!(!level_enough([1.0, 0.0, 0.0]));
        assert!(!level_enough([0.8, 0.0, 0.6]));
    }
}
