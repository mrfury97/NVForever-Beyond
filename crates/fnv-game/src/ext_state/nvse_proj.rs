//! What `nvse_proj` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::HashMap;

/// A shot in flight, by its temporary reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub source: FormId,
    pub weapon: FormId,
    /// The base damage it deals on impact: the weapon's own at first [documented:
    /// GetProjectileRefDamage, "By default, this equals the base damage of the source
    /// weapon"; observed: proj1, 22 for the 10mm pistol].
    pub damage: f32,
    pub speed_mult: f32,
    /// Seconds since it was fired.
    pub age: f32,
    /// Seconds left of a flight the engine found over at once (a hitscan shot that met
    /// nothing): the reference stays that long, as the bullet would fly.
    pub left: Option<f32>,
    /// What it hit, once it has: the reference (0 for the terrain) and the Havok material.
    pub impact: Option<(FormId, Option<u32>)>,
    /// Game units flown.
    pub travelled: f32,
    /// The ammunition it was fired with: the one the shooter's weapon uses when it is the
    /// weapon fired [hypothesis: the engine does not say which round it fired]
    /// (GetProjectileRefAmmo, `crate::nvse_one111`).
    pub ammo: Option<FormId>,
}

/// This file's session state (not saved: shots do not outlive a save's load).
#[derive(Debug, Default)]
pub struct ProjState {
    pub shots: HashMap<FormId, Shot>,
    /// Successful script SetPos requests, consumed once by the actual flight.
    /// Engine projectile_moved publication must not queue its own writes.
    pub position_sets: HashMap<FormId, [f32; 3]>,
    /// Shots over: their references are no longer valid forms (IsFormValid 0).
    pub gone: std::collections::HashSet<FormId>,
}

impl Game<'_> {
    pub fn projectile_placed_by_script(&mut self, r: FormId, at: [f32; 3]) {
        if self.gaps.projs.shots.contains_key(&r) {
            self.gaps.projs.position_sets.insert(r, at);
        }
    }
}

impl Game<'_> {
    /// One frame of `dt` seconds for the shots flying on ([`Game::projectile_flies_on`]).
    pub fn projectiles_tick(&mut self, dt: f32) {
        let mut done = Vec::new();
        for (r, s) in self.gaps.projs.shots.iter_mut() {
            if let Some(l) = s.left.as_mut() {
                s.age += dt;
                *l -= dt;
                if *l <= 0.0 {
                    done.push(*r);
                }
            }
        }
        for r in done {
            self.projectile_gone(r);
        }
    }

    /// The shot is over: its reference goes [observed: proj1, IsFormValid 0 on the kept
    /// reference 30 frames on]. What the scripts left set on it, for the hit.
    pub fn projectile_gone(&mut self, r: FormId) -> Option<Shot> {
        self.gaps.projs.position_sets.remove(&r);
        let s = self.gaps.projs.shots.remove(&r)?;
        self.retire_projectile(r);
        Some(s)
    }

    pub fn retire_projectile(&mut self, r: FormId) {
        self.gaps.projs.position_sets.remove(&r);
        // Its fuse goes with it (`crate::nvse_jip14`, #2018).
        self.other.jip14.fuses.remove(&r);
        self.other.jip14.fuse_sets.retain(|&(x, _)| x != r);
        let _ = self.world.set_deleted(r, true);
        self.gaps.projs.gone.insert(r);
    }
}
