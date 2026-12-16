//! Powered ragdolls of living actors (code mods 0.4 `physical-rig`,
//! docs/design/code-mods-0.4-animation.md §6.5): each body of a ragdoll is
//! **kinematic** (moved to a pose the engine gives, as animation has it),
//! **powered** (dynamic, its joint's motors turning it towards a target) or
//! **limp** (dynamic, the joint's own damping only, as a corpse's).
//!
//! A target is the rotation of a body's bone relative to the bone of the body
//! its joint attaches to (its joint parent), as an animation pose gives it. It
//! becomes the rotation of the joint's frame on the body relative to the
//! frame on the parent, and each free angular axis's motor is set to that
//! rotation's angle about it as rapier measures it: the axis's component of the
//! rotation's quaternion is `sin(angle / 2)` [documented: rapier3d 0.36.1
//! `motor_angular_generic` compares `ang_err.xyz()[axis]` with
//! `sin(target_pos / 2)`]. Motors run at every physics step; the caller sets
//! targets once a frame.

use super::{frame, loose_pose, RagdollReport, RagdollStart, JOINT_DAMPING};
use crate::layers;
use crate::world::{Owner, PhysWorld};
use fnv_collide::ragdoll::JointKind;
use fnv_collide::Iso;
use rapier3d::math::Rotation;
use rapier3d::prelude::*;

/// One body of a living ragdoll touching something ([`PhysWorld::ragdoll_touches`]):
/// where (game units), the normal (a unit vector from the thing into the body), the
/// impulse the contact gave in the last step (mass × game units a second), and the
/// actor or reference touched (an actor's ragdoll or hit volume, a placed reference, a
/// character; none for the terrain).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigTouch {
    pub body: usize,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub impulse: f32,
    pub other: Option<u32>,
}

/// How one body of a living actor's ragdoll moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyMode {
    Kinematic,
    Powered,
    Limp,
}

/// A powered body's target for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotorTarget {
    /// The body, by index in the ragdoll's bodies.
    pub body: usize,
    /// Its bone's rotation relative to its joint parent's bone, `[x, y, z, w]`.
    pub rel: [f32; 4],
    /// Motor stiffness and damping per angular axis, and the most torque each
    /// axis may apply (rapier's units; `f32::INFINITY` for no cap).
    pub stiffness: f32,
    pub damping: f32,
    pub max_torque: f32,
}

/// The joint frames (`fa` on the body, `fb` on its parent) of a stored
/// constraint, in each body's space; `None` for a ball or spring joint.
fn joint_frames(kind: &JointKind) -> Option<(Rotation, Rotation)> {
    match *kind {
        JointKind::Ragdoll { twist_a, plane_a, twist_b, plane_b, .. } => Some((frame(twist_a, plane_a)?, frame(twist_b, plane_b)?)),
        JointKind::Hinge { axis_a, perp_a, axis_b, perp_b, .. } => Some((frame(axis_a, perp_a)?, frame(axis_b, perp_b)?)),
        _ => None,
    }
}

/// Per angular axis, the motor angle for a joint-frame rotation `q`.
pub fn axis_angles(q: Rotation) -> [f32; 3] {
    let q = if q.w < 0.0 { -q } else { q };
    [q.x, q.y, q.z].map(|s| 2.0 * s.clamp(-1.0, 1.0).asin())
}

impl PhysWorld {
    /// Build living actor `s.form_id`'s ragdoll for a code mod's rig: as
    /// [`PhysWorld::add_ragdoll`] (awake, no starting velocity), then every body
    /// kinematic, to follow the pose the engine gives, and its colliders on the
    /// living actors' hit layer (BIPED), not a corpse's: rays find the actor
    /// alive there, and characters do not take it for a corpse. Its death
    /// builds the ragdoll again as a corpse's.
    pub fn add_living_ragdoll(&mut self, s: &RagdollStart) -> RagdollReport {
        let report = self.add_ragdoll(&RagdollStart { velocity: [0.0; 3], asleep: false, ..*s });
        let Some(r) = self.ragdolls.get_mut(&s.form_id) else { return report };
        r.living = true;
        let handles: Vec<RigidBodyHandle> = r.bodies.iter().flatten().copied().collect();
        for h in handles {
            let Some(b) = self.w.bodies.get_mut(h) else { continue };
            b.set_body_type(RigidBodyType::KinematicPositionBased, true);
            let colliders = b.colliders().to_vec();
            for c in colliders {
                let Some(co) = self.w.colliders.get_mut(c) else { continue };
                if let Some(Owner::Actor { form_id, part, .. }) = Owner::decode(co.user_data) {
                    co.user_data = Owner::Actor { form_id, layer: layers::BIPED, part }.encode();
                }
            }
        }
        report
    }

    /// Each body's spin now (radians a second, game axes), in the ragdoll's
    /// body order; `None` for a body that was not built.
    pub fn ragdoll_spins(&self, form_id: u32) -> Option<Vec<Option<[f32; 3]>>> {
        let r = self.ragdolls.get(&form_id)?;
        Some(r.bodies.iter().map(|b| self.w.bodies.get((*b)?).map(|b| b.angvel().to_array())).collect())
    }

    /// Each body's mass as built, in the ragdoll's body order (0 for a body
    /// that was not built): the weights of [`PhysWorld::ragdoll_mass_center`].
    pub fn ragdoll_masses(&self, form_id: u32) -> Option<Vec<f32>> {
        let r = self.ragdolls.get(&form_id)?;
        Some(r.bodies.iter().map(|b| b.and_then(|h| self.w.bodies.get(h)).map_or(0.0, |b| b.mass())).collect())
    }

    /// The ragdoll's centre of mass (game units), its velocity (game units a second) and
    /// its mass: every built body's, weighed by its mass, kinematic ones too (code mods
    /// 0.4 `physical-rig.center-of-mass`, for a balance controller).
    pub fn ragdoll_mass_center(&self, form_id: u32) -> Option<([f32; 3], [f32; 3], f32)> {
        let r = self.ragdolls.get(&form_id)?;
        let (mut at, mut vel, mut mass) = (Vector::ZERO, Vector::ZERO, 0.0);
        for b in r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)) {
            let m = b.mass();
            at += b.center_of_mass() * m;
            vel += b.linvel() * m;
            mass += m;
        }
        (mass > 0.0).then(|| ((at / (mass * self.k)).to_array(), (vel / (mass * self.k)).to_array(), mass))
    }

    /// What each body of the ragdoll touches after the last step, its own bodies left
    /// out: one [`RigTouch`] for each body and thing touched, at the contact that pushed
    /// hardest (the deepest when none pushed). Only a dynamic body (powered or limp)
    /// touches the ground and the world's fixed bodies: kinematic ones are not in contact
    /// with them in the physics engine [documented: rapier's default active collision
    /// types leave kinematic–fixed pairs out].
    pub fn ragdoll_touches(&self, form_id: u32) -> Vec<RigTouch> {
        let mut out = Vec::new();
        let Some(r) = self.ragdolls.get(&form_id) else { return out };
        let k = self.k;
        for (i, h) in r.bodies.iter().enumerate() {
            let Some(b) = h.and_then(|h| self.w.bodies.get(h)) else { continue };
            for &c in b.colliders() {
                for pair in self.w.contact_pairs_with(c).filter(|p| p.has_any_active_contact()) {
                    let mine_first = pair.collider1 == c;
                    let other = if mine_first { pair.collider2 } else { pair.collider1 };
                    let co = self.w.colliders.get(other);
                    let parent = co.and_then(|co| co.parent());
                    let owner = match parent.and_then(|p| self.ragdoll_of.get(&p)) {
                        Some(&(f, _)) if f == form_id => continue,
                        Some(&(f, _)) => Some(f),
                        None => match co.and_then(|co| Owner::decode(co.user_data)) {
                            Some(Owner::Ref { form_id: f, .. } | Owner::Actor { form_id: f, .. }) => Some(f),
                            Some(Owner::Character { id }) => Some(id),
                            _ => None,
                        },
                    };
                    let Some(pose) = self.w.colliders.get(c).map(|co| *co.position()) else { continue };
                    let mut best: Option<(f32, f32, RigTouch)> = None;
                    for m in pair.solver_manifolds() {
                        // The solver's manifolds (its contact clusters, where it made
                        // them) hold the impulses it found. The normal points from collider 1 to collider 2: turned
                        // so it points from the other thing into the body.
                        let n = if mine_first { -m.data.normal } else { m.data.normal };
                        for p in &m.points {
                            let at = pose.transform_point(if mine_first { p.local_p1 } else { p.local_p2 });
                            let rank = (p.data.impulse.abs(), -p.dist);
                            if best.as_ref().is_none_or(|b| rank > (b.0, b.1)) {
                                let touch = RigTouch { body: i, point: (at / k).to_array(), normal: n.to_array(), impulse: p.data.impulse.abs() / k, other: owner };
                                best = Some((rank.0, rank.1, touch));
                            }
                        }
                    }
                    if let Some((_, _, t)) = best {
                        out.push(t);
                    }
                }
            }
        }
        out
    }

    /// Apply `impulse` (mass × game units a second) at `point` (game units) to
    /// body `body` of actor `form_id`'s ragdoll. False unless that body is
    /// dynamic (powered or limp) or the values are not finite.
    pub fn ragdoll_impulse(&mut self, form_id: u32, body: usize, point: [f32; 3], impulse: [f32; 3]) -> bool {
        let k = self.k;
        let Some(Some(h)) = self.ragdolls.get(&form_id).and_then(|r| r.bodies.get(body)).copied() else { return false };
        let (j, p) = (Vector::from(impulse) * k, Vector::from(point) * k);
        if !j.is_finite() || !p.is_finite() {
            return false;
        }
        let Some(b) = self.w.bodies.get_mut(h) else { return false };
        if !b.is_dynamic() {
            return false;
        }
        b.apply_impulse_at_point(j, p, true);
        true
    }

    /// Whether body `body` of actor `form_id`'s ragdoll is kinematic.
    pub fn ragdoll_body_kinematic(&self, form_id: u32, body: usize) -> Option<bool> {
        let r = self.ragdolls.get(&form_id)?;
        let h = (*r.bodies.get(body)?)?;
        Some(self.w.bodies.get(h)?.is_kinematic())
    }

    /// Set body `body` of actor `form_id`'s ragdoll to `mode`. A kinematic body
    /// moves to the pose [`PhysWorld::set_ragdoll_kinematic_pose`] gives it; a
    /// limp one has its joint's motors put back to damping. False without that
    /// ragdoll or body, or for one held at rest.
    pub fn set_ragdoll_body_mode(&mut self, form_id: u32, body: usize, mode: BodyMode) -> bool {
        let Some(r) = self.ragdolls.get(&form_id) else { return false };
        if r.at_rest {
            return false;
        }
        let Some(Some(handle)) = r.bodies.get(body).copied() else { return false };
        let joints = joints_of(r, body);
        let kind = match mode {
            BodyMode::Kinematic => RigidBodyType::KinematicPositionBased,
            BodyMode::Powered | BodyMode::Limp => RigidBodyType::Dynamic,
        };
        let Some(b) = self.w.bodies.get_mut(handle) else { return false };
        if b.body_type() != kind {
            b.set_body_type(kind, true);
        }
        if mode == BodyMode::Limp {
            for h in joints {
                if let Some(j) = self.w.impulse_joints.get_mut(h, true) {
                    let g = &mut j.data;
                    for axis in [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ] {
                        if g.motor(axis).is_some() {
                            g.set_motor(axis, 0.0, 0.0, 0.0, JOINT_DAMPING);
                            g.set_motor_max_force(axis, f32::MAX);
                        }
                    }
                }
            }
        }
        true
    }

    /// Move a kinematic body of actor `form_id`'s ragdoll so that its bone is
    /// at `node` (game units) after the next step. False when it is not
    /// kinematic.
    pub fn set_ragdoll_kinematic_pose(&mut self, form_id: u32, body: usize, node: &Iso) -> bool {
        let Some(r) = self.ragdolls.get(&form_id) else { return false };
        let (Some(Some(handle)), Some(local)) = (r.bodies.get(body).copied(), r.local.get(body)) else { return false };
        let Some(pose) = loose_pose(&node.compose(local), self.k) else { return false };
        let Some(b) = self.w.bodies.get_mut(handle) else { return false };
        if !b.is_kinematic() {
            return false;
        }
        b.set_next_kinematic_position(pose);
        true
    }

    /// Turn powered bodies towards their targets: set the motors of each
    /// target body's joint to its parent. Returns how many joints were set.
    /// Bodies that are not dynamic, joints that are cut and ball or spring
    /// joints (no frames to measure against) are skipped.
    pub fn set_ragdoll_motors(&mut self, form_id: u32, targets: &[MotorTarget]) -> usize {
        let Some(r) = self.ragdolls.get(&form_id) else { return 0 };
        if r.at_rest {
            return 0;
        }
        let k = self.k;
        let mut set = Vec::new();
        for t in targets {
            let Some((ji, j)) = r.data.joints.iter().enumerate().find(|(_, j)| j.a == t.body) else { continue };
            let (Some(&Some(handle)), Some(local_a), Some(local_b)) = (r.bodies.get(t.body), r.local.get(j.a), r.local.get(j.b)) else { continue };
            if !self.w.bodies.get(handle).is_some_and(|b| b.is_dynamic()) {
                continue;
            }
            let Some(&main) = r.joints.get(ji).and_then(|v| v.first()) else { continue };
            let Some((fa, fb)) = joint_frames(&j.kind) else { continue };
            let (Some(la), Some(lb)) = (loose_pose(local_a, k), loose_pose(local_b, k)) else { continue };
            let rel = Rotation::from_xyzw(t.rel[0], t.rel[1], t.rel[2], t.rel[3]);
            if !rel.is_finite() || rel.length_squared() < 1e-6 {
                continue;
            }
            // body b's frame to body a's frame: fb⁻¹ · Lb⁻¹ · rel · La · fa.
            let q = (fb.inverse() * lb.rotation.inverse() * rel.normalize() * la.rotation * fa).normalize();
            set.push((main, axis_angles(q), *t));
        }
        let mut n = 0;
        for (handle, angles, t) in set {
            let Some(j) = self.w.impulse_joints.get_mut(handle, true) else { continue };
            let g = &mut j.data;
            for (axis, mask, angle) in [(JointAxis::AngX, JointAxesMask::ANG_X, angles[0]), (JointAxis::AngY, JointAxesMask::ANG_Y, angles[1]), (JointAxis::AngZ, JointAxesMask::ANG_Z, angles[2])] {
                if g.locked_axes.contains(mask) {
                    continue;
                }
                g.set_motor(axis, angle, 0.0, t.stiffness.max(0.0), t.damping.max(0.0));
                g.set_motor_max_force(axis, if t.max_torque.is_finite() { t.max_torque.max(0.0) } else { f32::MAX });
            }
            n += 1;
        }
        n
    }
}

/// The world joints holding `body` to its joint parent.
fn joints_of(r: &super::RagdollBodies, body: usize) -> Vec<ImpulseJointHandle> {
    r.data
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| j.a == body)
        .flat_map(|(ji, _)| r.joints.get(ji).into_iter().flatten().copied())
        .collect()
}
