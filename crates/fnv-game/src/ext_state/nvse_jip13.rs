//! What `nvse_jip13` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::nif_blocks::Mat;
use crate::nif_blocks::drawn_angles;
use crate::nif_blocks::node_place;
use crate::game::Game;
use fnv_sim::FormId;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// One body of a reference as the engine tells it (`fnv_phys::script::ScriptBody`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhysBody {
    pub node: Option<String>,
    pub layer: u8,
    pub dynamic: bool,
    /// Game units a second, world axes.
    pub linvel: [f32; 3],
    /// Radians a second, world axes.
    pub angvel: [f32; 3],
    /// Row-major body to world.
    pub rotation: [f32; 9],
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub inertia: [f32; 3],
}

/// A watched reference's physics as the engine tells it each frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhysView {
    pub bodies: Vec<PhysBody>,
    /// The references its colliders touch.
    pub contacts: Vec<FormId>,
    /// The player could take it with the grab.
    pub grabbable: bool,
    /// An actor's ground: what it stands on (`None`: the terrain) and the ground's
    /// collision material; `None` in the air.
    pub ground: Option<(Option<FormId>, Option<u32>)>,
    /// Its model has a phantom (non-solid) collision shape.
    pub phantom: bool,
}

/// What the scripts ask of the engine's physics and movement.
#[derive(Debug, Clone, PartialEq)]
pub enum PhysRequest {
    /// A body's velocities, game units and radians a second, world axes.
    Velocity { r: FormId, body: usize, linvel: Option<[f32; 3]>, angvel: Option<[f32; 3]> },
    /// A body's property, JIP's index 0-7.
    Property { r: FormId, body: usize, property: i32, value: f32 },
    Layer { r: FormId, body: usize, layer: u8 },
    Collision { r: FormId, on: bool },
    /// The moving bodies' gravity, game units a second squared; `None` the world's own.
    Gravity(Option<[f32; 3]>),
    /// An actor is shoved along `dir` (unit, game x y) at `speed` game units a second
    /// without falling.
    Shove { r: FormId, dir: [f32; 2], speed: f32 },
    /// One-frame per-axis velocity override on an actor, game units a second, world axes
    /// (`SetActorVelocity`) [documented: GECK wiki SetActorVelocity].
    ActorVelocity { r: FormId, velocity: [Option<f32>; 3] },
}

/// SynchronizePosition's follow: the reference kept at the target's node.
#[derive(Debug, Clone, PartialEq)]
pub struct Sync {
    pub target: FormId,
    pub node: String,
    pub rotation: bool,
    pub z: f32,
}

#[derive(Debug, Default)]
pub struct Jip13State {
    pub watched: BTreeSet<FormId>,
    pub views: BTreeMap<FormId, PhysView>,
    pub requests: Vec<PhysRequest>,
    /// The collision switched off (ToggleObjectCollision 0).
    pub collision_off: BTreeSet<FormId>,
    /// SetLocalGravityVector's gravity, and the interior cell it was set in (`None`: the
    /// exteriors) [documented: an interior's lasts until it is loaded again].
    pub gravity: Option<([f32; 3], Option<FormId>)>,
    pub syncs: BTreeMap<FormId, Sync>,
    /// MoveToFadeDelay's moves: when, the reference, the marker.
    pub fade_delays: Vec<(f64, FormId, FormId)>,
    /// The reticle's node as the engine tells it.
    pub reticle_node: Option<String>,
    /// FaceObject's and Turn's turns: the actor and the heading (radians, clockwise from
    /// north) it turns on the spot to, playing its turn (`nvforever::locomotion`).
    pub turns: Vec<(FormId, f32)>,
    /// Travel packages made for TravelToRef and MoveAwayFrom.
    pub made_packages: u32,
}

impl Game<'_> {
    /// A watched reference's physics this frame (`None`: not in the physics world).
    pub fn set_phys_view(&mut self, r: FormId, v: Option<PhysView>) {
        match v {
            Some(v) => self.other.jip13.views.insert(r, v),
            None => self.other.jip13.views.remove(&r),
        };
    }

    pub fn view(&mut self, r: FormId) -> Option<&PhysView> {
        // The first question about `r`: the engine's answerer, when one is lent, tells its
        // physics now, so the answer does not wait for the next frame (#7900).
        if self.other.jip13.watched.insert(r) && !self.other.jip13.views.contains_key(&r) {
            if let Some(Some(v)) = crate::phys_ask::view(r) {
                self.other.jip13.views.insert(r, v);
            }
        }
        self.other.jip13.views.get(&r)
    }
}

/// The angles a reference keeps (radians) for the rotation it is drawn with.
pub fn angles_of(m: &Mat) -> [f32; 3] {
    drawn_angles(m).map(f32::to_radians)
}

impl Game<'_> {
    /// Each frame (`Game::tick`): MoveToFadeDelay's moves come due, SynchronizePosition's
    /// references follow their nodes, the gravity of an interior left goes back.
    pub fn jip13_tick(&mut self) {
        let now = self.time;
        let due: Vec<(FormId, FormId)> = self.other.jip13.fade_delays.iter().filter(|(t, _, _)| *t <= now).map(|&(_, r, m)| (r, m)).collect();
        self.other.jip13.fade_delays.retain(|(t, _, _)| *t > now);
        for (r, marker) in due {
            crate::functions::refs::start_fade_move(self, r, marker, [0.0; 3]);
        }
        let syncs: Vec<(FormId, Sync)> = self.other.jip13.syncs.iter().map(|(r, s)| (*r, s.clone())).collect();
        for (r, s) in syncs {
            let Some((pos, rot)) = node_place(self, s.target, &s.node, true) else { continue };
            let cell = self.cell_of(s.target);
            let pos = [pos[0], pos[1], pos[2] + s.z];
            let angles = if s.rotation { Some(angles_of(&rot)) } else { None };
            crate::functions::refs::put_ref(self, r, cell, pos, angles);
        }
        if let Some((_, Some(cell))) = self.other.jip13.gravity {
            if self.cell_of(FormId::PLAYER_REF) != Some(cell) {
                self.other.jip13.gravity = None;
                self.other.jip13.requests.push(PhysRequest::Gravity(None));
            }
        }
    }
}
