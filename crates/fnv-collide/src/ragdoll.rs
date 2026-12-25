//! The jointed rigid bodies of a mesh (docs/spec-notes/ragdoll.md): a skeleton's Havok
//! bodies, one per bone that has one, and the constraints that join them. This is the
//! data a ragdoll is built from; `fnv_phys::ragdoll` turns it into bodies and joints.
//!
//! Everything is in game units ([`crate::nif::HAVOK_SCALE`] and the node's scale applied)
//! and in the **body's frame**, which is its node's frame (composed with the body
//! transform for bhkRigidBodyT, as for shapes, collision.md §4).
//!
//! The angle conventions ([`RagdollJoint::rest`]) are the readings under which the
//! skeletons' bind poses lie inside their own limits (ragdoll.md §3).

use crate::nif::{extract_collision, HAVOK_SCALE};
use crate::shape::{CollisionObject, Iso};
use fnv_nif::file::NifFile;
use fnv_nif::scene::Decoded;
use fnv_nif::{Struct, Value};
use serde::Serialize;
use std::collections::HashMap;

/// One body of a ragdoll.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RagdollBody {
    /// The collision object: its node (the bone), shape, mass, friction, layer.
    pub object: CollisionObject,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// The body's stored translation (game units) and rotation: its pose in the mesh
    /// root's frame when the file was made [observed: equal to the node's bind pose in
    /// `characters\_male\skeleton.nif`, ragdoll.md §2]. Not used to place anything.
    pub stored: Iso,
    /// Game units per stored Havok unit on this body ([`HAVOK_SCALE`] × its node's scale):
    /// what a Ragdoll Template's pivots are multiplied by.
    #[serde(skip)]
    pub unit: f32,
    /// The stored inertia tensor (the rigid body info's `inertia_tensor`), kg·game unit²,
    /// rows of a 3×3 matrix in the body's frame; `None` when it is missing or not a usable
    /// tensor (ragdoll.md §2).
    pub inertia: Option<[f32; 9]>,
}

/// A stored inertia tensor (three rows of four floats, kg·Havok unit²) in kg·game unit²
/// for a body with `unit` game units per Havok unit: `None` unless every entry is finite,
/// the matrix symmetric and its diagonal positive (so a broken or empty tensor leaves the
/// physics engine's own, from the shapes).
pub fn stored_inertia(rows: &[f32], unit: f32) -> Option<[f32; 9]> {
    if rows.len() < 11 {
        return None;
    }
    let m: [f32; 9] = std::array::from_fn(|i| rows[(i / 3) * 4 + i % 3] * unit * unit);
    let ok = m.iter().all(|v| v.is_finite())
        && [0, 4, 8].iter().all(|&i| m[i] > 0.0)
        && [(1, 3), (2, 6), (5, 7)].iter().all(|&(a, b)| (m[a] - m[b]).abs() <= 1e-3 * (m[0] + m[4] + m[8]));
    ok.then_some(m)
}

impl RagdollBody {
    /// The body's frame in the mesh root's frame, bind pose.
    pub fn rest(&self) -> Iso {
        self.object.node_transform.compose(&self.object.body_transform)
    }
}

/// How a joint limits the attached body `a` against body `b`. Axes are unit vectors in
/// the frame of the body their name ends with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JointKind {
    /// A ball joint with a cone, two plane cones and a twist range (bhkRagdollConstraint).
    Ragdoll {
        twist_a: [f32; 3],
        plane_a: [f32; 3],
        twist_b: [f32; 3],
        plane_b: [f32; 3],
        cone_max: f32,
        plane_min: f32,
        plane_max: f32,
        twist_min: f32,
        twist_max: f32,
    },
    /// A hinge about `axis`, with an angle range when limited (bhkLimitedHingeConstraint,
    /// bhkHingeConstraint). `perp` is the direction in the hinge's plane the angle is
    /// measured from.
    Hinge { axis_a: [f32; 3], perp_a: [f32; 3], axis_b: [f32; 3], perp_b: [f32; 3], limits: Option<[f32; 2]> },
    /// A prismatic (slider) joint along `sliding`, with `rotation` orthogonal to it
    /// defining the locked orientation frame (bhkPrismaticConstraint). `min_distance` and
    /// `max_distance` are in game units (stored Havok units in a [`TemplateConstraint`]).
    Prismatic {
        sliding_a: [f32; 3],
        rotation_a: [f32; 3],
        sliding_b: [f32; 3],
        rotation_b: [f32; 3],
        min_distance: f32,
        max_distance: f32,
    },
    /// A free ball joint (bhkBallAndSocketConstraint).
    Ball,
    /// The pivots stay `length` apart (bhkStiffSpringConstraint).
    Spring { length: f32 },
    /// A constraint type that is read but not converted; held as a ball joint.
    Other { constraint_type: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RagdollJoint {
    /// Block index of the constraint.
    pub block: usize,
    /// Indices into [`Ragdoll::bodies`]: the attached body and the one it is attached to.
    pub a: usize,
    pub b: usize,
    /// The joint's point in each body's frame, game units.
    pub pivot_a: [f32; 3],
    pub pivot_b: [f32; 3],
    pub kind: JointKind,
    /// The constraint's stored `max_friction` (unit unknown), 0 when it has none.
    pub max_friction: f32,
    /// The `strength` of the malleable constraint wrapping it, if one does.
    pub strength: Option<f32>,
}

/// A joint's angles for a pair of body rotations, in the stored limits' terms.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct JointAngles {
    /// Ragdoll: angle between the two twist axes (limit `cone_max`).
    pub cone: f32,
    /// Ragdoll: how far a's twist axis leans towards b's plane axis (limits `plane_*`).
    pub plane: f32,
    /// Ragdoll: rotation about the twist axis (limits `twist_*`). Hinge: the hinge angle.
    pub twist: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Ragdoll {
    pub bodies: Vec<RagdollBody>,
    pub joints: Vec<RagdollJoint>,
    /// Constraints that could not be followed.
    pub problems: Vec<String>,
}

fn v3(s: &Struct, name: &str) -> Option<[f32; 3]> {
    let v = s.floats(name)?;
    (v.len() >= 3).then(|| [v[0], v[1], v[2]])
}

pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let n = dot(v, v).sqrt();
    (n.is_finite() && n > 1e-6).then(|| v.map(|x| x / n))
}

/// The limits of one constraint info struct, by Havok constraint type number
/// [documented: nif.xml hkConstraintType]: 0 ball and socket, 1 hinge, 2 limited hinge,
/// 6 prismatic, 7 ragdoll, 8 stiff spring. Returns the kind, the pivots (stored units)
/// and `max_friction`.
fn read_info(ty: i64, c: &Struct) -> Option<(JointKind, [f32; 3], [f32; 3], f32)> {
    let pivots = (v3(c, "pivot_a")?, v3(c, "pivot_b")?);
    let friction = c.float("max_friction").or_else(|| c.float("friction")).unwrap_or(0.0);
    let ax = |n: &str| v3(c, n).and_then(unit);
    let perp = |s: [f32; 3], rot: &str, plane: &str| {
        v3(c, rot)
            .and_then(|v| {
                let d = dot(v, s);
                unit([v[0] - d * s[0], v[1] - d * s[1], v[2] - d * s[2]])
            })
            .or_else(|| v3(c, plane).and_then(|p| unit(cross(p, s))))
    };
    let kind = match ty {
        0 => JointKind::Ball,
        1 | 2 => JointKind::Hinge {
            axis_a: ax("axis_a")?,
            perp_a: ax("perp_axis_in_a1")?,
            axis_b: ax("axis_b")?,
            perp_b: ax("perp_axis_in_b1")?,
            limits: (ty == 2).then_some(()).and_then(|()| Some([c.float("min_angle")?, c.float("max_angle")?])),
        },
        6 => {
            let sliding_a = ax("sliding_a")?;
            let sliding_b = ax("sliding_b")?;
            JointKind::Prismatic {
                sliding_a,
                rotation_a: perp(sliding_a, "rotation_a", "plane_a")?,
                sliding_b,
                rotation_b: perp(sliding_b, "rotation_b", "plane_b")?,
                min_distance: c.float("min_distance")?,
                max_distance: c.float("max_distance")?,
            }
        }
        7 => JointKind::Ragdoll {
            twist_a: ax("twist_a")?,
            plane_a: ax("plane_a")?,
            twist_b: ax("twist_b")?,
            plane_b: ax("plane_b")?,
            cone_max: c.float("cone_max_angle")?,
            plane_min: c.float("plane_min_angle")?,
            plane_max: c.float("plane_max_angle")?,
            twist_min: c.float("twist_min_angle")?,
            twist_max: c.float("twist_max_angle")?,
        },
        8 => JointKind::Spring { length: c.float("length")? },
        other => JointKind::Other { constraint_type: other },
    };
    Some((kind, pivots.0, pivots.1, friction))
}

/// The field of a wrapped constraint that holds the info for its type.
fn wrapped(w: &Struct) -> Option<(i64, &Struct, Option<f32>)> {
    let ty = w.int("constraint_type")?;
    let name = match ty {
        0 => "ball_and_socket",
        1 => "hinge",
        2 => "limited_hinge",
        6 => "prismatic",
        7 => "ragdoll",
        8 => "stiff_spring",
        13 => {
            // A malleable constraint inside a breakable one.
            let (ty, inner, _) = wrapped(w.strukt("malleable")?)?;
            return Some((ty, inner, w.strukt("malleable")?.float("strength")));
        }
        _ => return None,
    };
    Some((ty, w.strukt(name)?, w.float("strength")))
}

/// The jointed bodies of a decoded mesh: every solid collision object, and every
/// constraint listed by a body whose two entities are among them.
pub fn ragdoll(file: &NifFile, dec: &Decoded) -> Ragdoll {
    let ex = extract_collision(file, dec);
    let mut out = Ragdoll { problems: ex.problems.clone(), ..Default::default() };
    let index: HashMap<usize, usize> = ex.objects.iter().enumerate().map(|(i, o)| (o.body_block, i)).collect();
    let mut scales = Vec::with_capacity(ex.objects.len());
    for o in &ex.objects {
        let info = dec.get(o.body_block as i32).and_then(|b| b.strukt("rigid_body_info"));
        let f = HAVOK_SCALE * o.node_to_root.scale;
        let mut stored = o.body_iso();
        stored.translation = stored.translation.map(|v| v * HAVOK_SCALE);
        out.bodies.push(RagdollBody {
            object: o.to_object(),
            linear_damping: info.and_then(|s| s.float("linear_damping")).unwrap_or(0.0),
            angular_damping: info.and_then(|s| s.float("angular_damping")).unwrap_or(0.0),
            stored,
            unit: f,
            inertia: info.and_then(|s| s.floats("inertia_tensor")).and_then(|t| stored_inertia(t, f)),
        });
        scales.push(f);
    }
    for o in &ex.objects {
        let Some(body) = dec.get(o.body_block as i32) else { continue };
        for &r in body.refs("constraints").unwrap_or_default() {
            let Some(con) = dec.get(r) else {
                out.problems.push(format!("constraint {r} missing or undecodable"));
                continue;
            };
            let ty_name = file.blocks[r as usize].type_name.as_str();
            if !ty_name.ends_with("Constraint") {
                out.problems.push(format!("{ty_name} {r} in a constraint list is not a constraint"));
                continue;
            }
            let ends = con.strukt("constraint_info").and_then(|i| Some((i.block_ref("entity_a")?, i.block_ref("entity_b")?)));
            let ends = ends.and_then(|(a, b)| Some((*index.get(&(a as usize))?, *index.get(&(b as usize))?)));
            let Some((a, b)) = ends.filter(|(a, b)| a != b) else {
                out.problems.push(format!("{ty_name} {r}: its entities are not two bodies of this mesh"));
                continue;
            };
            let read = match ty_name {
                "bhkBallAndSocketConstraint" => con.strukt("constraint").map(|c| (0, c, None)),
                "bhkHingeConstraint" => con.strukt("constraint").map(|c| (1, c, None)),
                "bhkLimitedHingeConstraint" => con.strukt("constraint").map(|c| (2, c, None)),
                "bhkPrismaticConstraint" => con.strukt("constraint").map(|c| (6, c, None)),
                "bhkRagdollConstraint" => con.strukt("constraint").map(|c| (7, c, None)),
                "bhkStiffSpringConstraint" => con.strukt("constraint").map(|c| (8, c, None)),
                "bhkMalleableConstraint" => con.strukt("constraint").and_then(wrapped),
                "bhkBreakableConstraint" => con.strukt("constraint_data").and_then(wrapped),
                _ => None,
            };
            let Some((kind, pa, pb, max_friction, strength)) = read.and_then(|(ty, c, s)| read_info(ty, c).map(|(k, pa, pb, f)| (k, pa, pb, f, s))) else {
                out.problems.push(format!("{ty_name} {r}: not readable"));
                continue;
            };
            let kind = match kind {
                JointKind::Spring { length } => JointKind::Spring { length: length * scales[a] },
                JointKind::Prismatic { sliding_a, rotation_a, sliding_b, rotation_b, min_distance, max_distance } => JointKind::Prismatic {
                    sliding_a,
                    rotation_a,
                    sliding_b,
                    rotation_b,
                    // Body b's unit: the limits are offsets along b's sliding axis, the
                    // frame the joint measures them in (fnv-phys `joint`) [hypothesis: the
                    // unit of a body pair of unequal scales is not documented].
                    min_distance: min_distance * scales[b],
                    max_distance: max_distance * scales[b],
                },
                k => k,
            };
            out.joints.push(RagdollJoint {
                block: r as usize,
                a,
                b,
                pivot_a: pa.map(|v| v * scales[a]),
                pivot_b: pb.map(|v| v * scales[b]),
                kind,
                max_friction,
                strength,
            });
        }
    }
    out
}

/// One constraint of a Ragdoll Template bone, in stored (Havok) units.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TemplateConstraint {
    pub kind: JointKind,
    pub pivot_a: [f32; 3],
    pub pivot_b: [f32; 3],
    pub max_friction: f32,
    pub strength: Option<f32>,
    /// The bone the constraint attaches to, when its `entity_b` points at another
    /// bhkRagdollTemplateData of the file (ragdoll.md §6: hypothesis); `None` otherwise.
    pub attached_to: Option<String>,
}

/// One bhkRagdollTemplateData: overrides for the body and constraints of the skeleton
/// bone of the same name (ragdoll.md §6).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TemplateBone {
    pub name: String,
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
    /// Read; its meaning is not documented and it is not used.
    pub radius: f32,
    pub material: Option<u32>,
    pub constraints: Vec<TemplateConstraint>,
}

/// A Ragdoll Template file (`.rdt`, ragdoll.md §6).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RagdollTemplate {
    pub bones: Vec<TemplateBone>,
    pub problems: Vec<String>,
}

/// The template of a decoded `.rdt` file: the bones its bhkRagdollTemplate lists. `None`
/// when the file has no bhkRagdollTemplate.
pub fn template(file: &NifFile, dec: &Decoded) -> Option<RagdollTemplate> {
    let list = file.blocks.iter().position(|b| b.type_name == "bhkRagdollTemplate")?;
    let mut out = RagdollTemplate::default();
    let is_data = |r: i32| file.blocks.get(r as usize).is_some_and(|b| b.type_name == "bhkRagdollTemplateData");
    let name_of = |r: i32| dec.get(r).and_then(|d| d.text("name")).map(str::to_string);
    for &r in dec.get(list as i32).and_then(|t| t.refs("bones")).unwrap_or_default() {
        let Some(d) = dec.get(r).filter(|_| is_data(r)) else {
            out.problems.push(format!("bone {r} is not a decodable bhkRagdollTemplateData"));
            continue;
        };
        let Some(name) = name_of(r) else {
            out.problems.push(format!("bone {r} has no name"));
            continue;
        };
        let mut constraints = Vec::new();
        for (k, w) in d.list("constraints").unwrap_or_default().iter().enumerate() {
            let Value::Struct(w) = w else { continue };
            let read = wrapped(w).and_then(|(ty, c, strength)| read_info(ty, c).map(|(kind, pa, pb, f)| (kind, pa, pb, f, strength)));
            let Some((kind, pivot_a, pivot_b, max_friction, strength)) = read else {
                out.problems.push(format!("{name}: constraint {k} not readable"));
                continue;
            };
            let attached_to = w.strukt("constraint_info").and_then(|i| i.block_ref("entity_b")).filter(|&b| is_data(b)).and_then(name_of);
            constraints.push(TemplateConstraint { kind, pivot_a, pivot_b, max_friction, strength, attached_to });
        }
        out.bones.push(TemplateBone {
            name,
            mass: d.float("mass").unwrap_or(0.0),
            restitution: d.float("restitution").unwrap_or(0.0),
            friction: d.float("friction").unwrap_or(0.0),
            radius: d.float("radius").unwrap_or(0.0),
            material: d.strukt("material").and_then(|m| m.int("material")).map(|m| m as u32),
            constraints,
        });
    }
    Some(out)
}

/// What [`Ragdoll::apply_template`] changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TemplateApplied {
    /// Template bones that matched a body of the ragdoll.
    pub bones: usize,
    /// Joints replaced, and joints added (a constraint naming a pair the skeleton does
    /// not join).
    pub joints_replaced: usize,
    pub joints_added: usize,
    /// What could not be applied: bones the ragdoll has no body on, constraints with no
    /// joint to replace, values left as they were.
    pub skipped: Vec<String>,
}

impl Ragdoll {
    /// Lay a Ragdoll Template over the skeleton's bodies and joints (ragdoll.md §6). Per
    /// template bone, the body on the bone of that name (case ignored) takes its mass,
    /// friction, restitution and material; its constraints replace the joints that body
    /// is attached by (the joints whose `a` it is), the k-th the k-th, or the one to the
    /// bone `entity_b` names when it names one. A mass or friction that is not a positive
    /// (mass) or non-negative (friction) number is left as it was [design].
    pub fn apply_template(&mut self, t: &RagdollTemplate) -> TemplateApplied {
        let mut out = TemplateApplied::default();
        let body_named = |bodies: &[RagdollBody], name: &str| bodies.iter().position(|b| b.object.node.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)));
        for bone in &t.bones {
            let Some(i) = body_named(&self.bodies, &bone.name) else {
                out.skipped.push(format!("{}: no body on that bone", bone.name));
                continue;
            };
            out.bones += 1;
            let body = &mut self.bodies[i];
            let o = &mut body.object;
            if bone.mass.is_finite() && bone.mass > 0.0 {
                // The same shape heavier or lighter: its inertia in proportion.
                if o.mass > 0.0 {
                    body.inertia = body.inertia.map(|t| t.map(|v| v * bone.mass / o.mass));
                }
                o.mass = bone.mass;
            } else {
                out.skipped.push(format!("{}: mass {} kept at {}", bone.name, bone.mass, o.mass));
            }
            if bone.friction.is_finite() && bone.friction >= 0.0 {
                o.friction = bone.friction;
            } else {
                out.skipped.push(format!("{}: friction {} kept at {}", bone.name, bone.friction, o.friction));
            }
            if bone.restitution.is_finite() {
                o.restitution = bone.restitution;
            }
            if bone.material.is_some() {
                o.material = bone.material;
            }
            let own: Vec<usize> = (0..self.joints.len()).filter(|&j| self.joints[j].a == i).collect();
            // Each of the skeleton's joints is replaced once at most.
            let mut used = vec![false; own.len()];
            for (k, c) in bone.constraints.iter().enumerate() {
                let to = c.attached_to.as_deref().and_then(|n| body_named(&self.bodies, n)).filter(|&b| b != i);
                let free = |n: usize, used: &[bool]| (!used[n]).then_some(own[n]);
                let target = match to {
                    Some(b) => (0..own.len()).find(|&n| !used[n] && self.joints[own[n]].b == b).map(|n| { used[n] = true; Ok(own[n]) }).unwrap_or(Err(b)),
                    None => match (k < own.len()).then(|| free(k, &used)).flatten() {
                        Some(j) => {
                            used[k] = true;
                            Ok(j)
                        }
                        None => {
                            out.skipped.push(format!("{}: constraint {k} has no joint to replace", bone.name));
                            continue;
                        }
                    },
                };
                let b = match target {
                    Ok(j) => self.joints[j].b,
                    Err(b) => b,
                };
                let (ua, ub) = (self.bodies[i].unit, self.bodies[b].unit);
                let kind = match c.kind {
                    JointKind::Spring { length } => JointKind::Spring { length: length * ua },
                    JointKind::Prismatic { sliding_a, rotation_a, sliding_b, rotation_b, min_distance, max_distance } => JointKind::Prismatic {
                        sliding_a,
                        rotation_a,
                        sliding_b,
                        rotation_b,
                        // Body b's unit, as in `ragdoll` [hypothesis].
                        min_distance: min_distance * ub,
                        max_distance: max_distance * ub,
                    },
                    k => k,
                };
                let joint = |block| RagdollJoint {
                    block,
                    a: i,
                    b,
                    pivot_a: c.pivot_a.map(|v| v * ua),
                    pivot_b: c.pivot_b.map(|v| v * ub),
                    kind,
                    max_friction: c.max_friction,
                    strength: c.strength,
                };
                match target {
                    Ok(j) => {
                        self.joints[j] = joint(self.joints[j].block);
                        out.joints_replaced += 1;
                    }
                    Err(_) => {
                        self.joints.push(joint(usize::MAX));
                        out.joints_added += 1;
                    }
                }
            }
        }
        out
    }
}

impl RagdollJoint {
    /// The joint's angles when body a's frame is `a` and body b's is `b` (any common
    /// frame). Conventions (ragdoll.md §3): `plane` is the angle by which a's twist axis
    /// leaves the plane square to b's plane axis, positive towards that axis; `twist` is
    /// the rotation of a against b about the twist axis once the swing is taken out; a
    /// hinge's angle is that of a's `perp` from b's `perp`, positive about b's axis.
    pub fn angles(&self, a: &Iso, b: &Iso) -> JointAngles {
        match self.kind {
            JointKind::Ragdoll { twist_a, plane_a, twist_b, plane_b, .. } => {
                let (ta, tb, pb) = (a.rotate(twist_a), b.rotate(twist_b), b.rotate(plane_b));
                // a's frame (twist, plane, twist × plane) in b's: its twist component.
                let (pa, mb) = (a.rotate(plane_a), cross(tb, pb));
                let ma = cross(ta, pa);
                // Rotation matrix of a's frame in b's frame, m[i][j] = b_i · a_j.
                let fb = [tb, pb, mb];
                let fa = [ta, pa, ma];
                let m = |i: usize, j: usize| dot(fb[i], fa[j]);
                // Quaternion x and w of that rotation; the twist about x is 2·atan2(x, w).
                let w = (1.0 + m(0, 0) + m(1, 1) + m(2, 2)).max(0.0).sqrt() / 2.0;
                let x = if w > 1e-4 { (m(2, 1) - m(1, 2)) / (4.0 * w) } else { (1.0 + m(0, 0) - m(1, 1) - m(2, 2)).max(0.0).sqrt() / 2.0 };
                let mut twist = 2.0 * x.atan2(w);
                if twist > std::f32::consts::PI {
                    twist -= std::f32::consts::TAU;
                }
                JointAngles { cone: dot(ta, tb).clamp(-1.0, 1.0).acos(), plane: dot(ta, pb).clamp(-1.0, 1.0).asin(), twist }
            }
            JointKind::Hinge { perp_a, axis_b, perp_b, .. } => {
                let (a1, xb, b1) = (a.rotate(perp_a), b.rotate(axis_b), b.rotate(perp_b));
                JointAngles { twist: dot(a1, cross(xb, b1)).atan2(dot(a1, b1)), ..Default::default() }
            }
            _ => JointAngles::default(),
        }
    }

    /// Whether `angles` lie inside the joint's limits, each widened by `slack` radians.
    pub fn within(&self, angles: &JointAngles, slack: f32) -> bool {
        let inside = |v: f32, lo: f32, hi: f32| v >= lo - slack && v <= hi + slack;
        match self.kind {
            JointKind::Ragdoll { cone_max, plane_min, plane_max, twist_min, twist_max, .. } => {
                inside(angles.cone, 0.0, cone_max) && inside(angles.plane, plane_min, plane_max) && inside(angles.twist, twist_min, twist_max)
            }
            JointKind::Hinge { limits: Some([lo, hi]), .. } => inside(angles.twist, lo, hi),
            _ => true,
        }
    }

    /// Distance between the joint's point as each body places it, for body frames `a`
    /// and `b` (translations in game units).
    pub fn pivot_gap(&self, a: &Iso, b: &Iso) -> f32 {
        let (p, q) = (a.apply(self.pivot_a), b.apply(self.pivot_b));
        (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>().sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rot(axis: usize, a: f32) -> Iso {
        let (s, c) = a.sin_cos();
        let rotation = match axis {
            0 => [1.0, 0.0, 0.0, 0.0, c, -s, 0.0, s, c],
            1 => [c, 0.0, s, 0.0, 1.0, 0.0, -s, 0.0, c],
            _ => [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0],
        };
        Iso { translation: [0.0; 3], rotation }
    }

    fn joint(kind: JointKind) -> RagdollJoint {
        RagdollJoint { block: 0, a: 0, b: 1, pivot_a: [0.0; 3], pivot_b: [0.0, 7.0, 0.0], kind, max_friction: 0.0, strength: None }
    }

    const X: [f32; 3] = [1.0, 0.0, 0.0];
    const Y: [f32; 3] = [0.0, 1.0, 0.0];

    #[test]
    fn ragdoll_angles_follow_single_axis_turns() {
        let j = joint(JointKind::Ragdoll {
            twist_a: X,
            plane_a: Y,
            twist_b: X,
            plane_b: Y,
            cone_max: 0.8,
            plane_min: -0.9,
            plane_max: 0.5,
            twist_min: -0.2,
            twist_max: 0.2,
        });
        let at = |a: &Iso| j.angles(a, &Iso::IDENTITY);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
        // About the twist axis: twist only.
        let t = at(&rot(0, 0.15));
        assert!(close(t.twist, 0.15) && close(t.cone, 0.0) && close(t.plane, 0.0), "{t:?}");
        // About z the twist axis leans towards the plane axis: plane and cone.
        let t = at(&rot(2, 0.4));
        assert!(close(t.plane, 0.4) && close(t.cone, 0.4) && close(t.twist, 0.0), "{t:?}");
        let t = at(&rot(2, -0.7));
        assert!(close(t.plane, -0.7) && close(t.cone, 0.7), "{t:?}");
        // About the plane axis: the cone only.
        let t = at(&rot(1, 0.6));
        assert!(close(t.cone, 0.6) && close(t.plane, 0.0) && close(t.twist, 0.0), "{t:?}");
        assert!(j.within(&at(&rot(2, -0.7)), 0.0) && !j.within(&at(&rot(2, 0.7)), 0.0));
        assert!(!j.within(&at(&rot(0, 0.3)), 0.0) && j.within(&at(&rot(0, 0.3)), 0.11));
        // Moving both bodies together changes nothing.
        let both = rot(1, 1.1);
        let t = j.angles(&both.compose(&rot(2, 0.4)), &both);
        assert!(close(t.plane, 0.4) && close(t.twist, 0.0), "{t:?}");
    }

    #[test]
    fn hinge_angle_is_positive_about_the_axis() {
        let j = joint(JointKind::Hinge { axis_a: X, perp_a: Y, axis_b: X, perp_b: Y, limits: Some([-0.9, 1.5]) });
        let t = j.angles(&rot(0, 1.2), &Iso::IDENTITY);
        assert!((t.twist - 1.2).abs() < 1e-5 && j.within(&t, 0.0));
        let t = j.angles(&rot(0, -1.2), &Iso::IDENTITY);
        assert!((t.twist + 1.2).abs() < 1e-5 && !j.within(&t, 0.0));
    }

    #[test]
    fn pivots_meet_when_the_bodies_are_placed_to_match() {
        let j = joint(JointKind::Ball);
        let b = Iso { translation: [10.0, 0.0, 5.0], rotation: rot(2, 0.5).rotation };
        let a = Iso { translation: b.apply([0.0, 7.0, 0.0]), rotation: Iso::IDENTITY.rotation };
        assert!(j.pivot_gap(&a, &b) < 1e-5);
        assert!((j.pivot_gap(&Iso::IDENTITY, &Iso::IDENTITY) - 7.0).abs() < 1e-6);
    }

    #[test]
    fn iso_inverse_undoes() {
        let i = Iso { translation: [3.0, -2.0, 7.0], rotation: rot(2, 0.7).compose(&rot(0, -0.4)).rotation };
        let p = i.inverse().apply(i.apply([1.0, 2.0, 3.0]));
        assert!((p[0] - 1.0).abs() < 1e-5 && (p[1] - 2.0).abs() < 1e-5 && (p[2] - 3.0).abs() < 1e-5);
    }

    #[test]
    fn stored_inertia_is_read_by_rows_and_scaled_to_game_units() {
        // Three rows of four floats; the fourth column is not part of the matrix.
        let rows = [2.0, 0.5, 0.0, 9.0, 0.5, 3.0, 0.0, 9.0, 0.0, 0.0, 4.0, 9.0];
        let t = stored_inertia(&rows, 7.0).unwrap();
        assert_eq!(t, [98.0, 24.5, 0.0, 24.5, 147.0, 0.0, 0.0, 0.0, 196.0]);
        // Missing, empty, broken or lopsided tensors leave the physics engine's own.
        assert_eq!(stored_inertia(&rows[..8], 7.0), None);
        assert_eq!(stored_inertia(&[0.0; 12], 7.0), None);
        let mut nan = rows;
        nan[5] = f32::NAN;
        assert_eq!(stored_inertia(&nan, 7.0), None);
        let mut lopsided = rows;
        lopsided[1] = 1.5;
        assert_eq!(stored_inertia(&lopsided, 7.0), None);
    }

    fn st(fields: Vec<(&str, Value)>) -> Struct {
        Struct { fields: fields.into_iter().map(|(n, v)| (n.into(), v)).collect() }
    }

    fn v4(v: [f32; 3]) -> Value {
        Value::Floats(vec![v[0], v[1], v[2], 0.0])
    }

    fn prismatic_struct(
        a: ([f32; 3], [f32; 3], [f32; 3], [f32; 3]),
        b: ([f32; 3], [f32; 3], [f32; 3], [f32; 3]),
        limits: [f32; 2],
        friction: f32,
    ) -> Struct {
        st(vec![
            ("sliding_a", v4(a.0)),
            ("rotation_a", v4(a.1)),
            ("plane_a", v4(a.2)),
            ("pivot_a", v4(a.3)),
            ("sliding_b", v4(b.0)),
            ("rotation_b", v4(b.1)),
            ("plane_b", v4(b.2)),
            ("pivot_b", v4(b.3)),
            ("min_distance", Value::Float(limits[0])),
            ("max_distance", Value::Float(limits[1])),
            ("friction", Value::Float(friction)),
        ])
    }

    #[test]
    fn prismatic_read_info_decodes_axes_limits_and_friction() {
        const Z: [f32; 3] = [0.0, 0.0, 1.0];
        let c = prismatic_struct(
            ([2.0, 0.0, 0.0], [1.0, 3.0, 0.0], Z, [0.5, -0.25, 0.0]),
            (Z, X, Y, [0.0, 1.0, -0.5]),
            [-0.4, 1.2],
            18.5,
        );
        let (kind, pa, pb, friction) = read_info(6, &c).unwrap();
        assert_eq!(pa, [0.5, -0.25, 0.0]);
        assert_eq!(pb, [0.0, 1.0, -0.5]);
        assert_eq!(friction, 18.5);
        match kind {
            JointKind::Prismatic { sliding_a, rotation_a, sliding_b, rotation_b, min_distance, max_distance } => {
                assert_eq!(sliding_a, X);
                assert!((rotation_a[0]).abs() < 1e-6 && (rotation_a[1] - 1.0).abs() < 1e-6 && (rotation_a[2]).abs() < 1e-6, "{rotation_a:?}");
                assert_eq!(sliding_b, Z);
                assert_eq!(rotation_b, X);
                assert_eq!((min_distance, max_distance), (-0.4, 1.2));
            }
            other => panic!("expected Prismatic, got {other:?}"),
        }
        // `angles` and `within` leave prismatic joints at default / true.
        let j = joint(kind);
        assert_eq!(j.angles(&rot(0, 0.5), &Iso::IDENTITY), JointAngles::default());
        assert!(j.within(&JointAngles::default(), 0.0));
    }

    #[test]
    fn prismatic_read_info_falls_back_to_plane_cross_sliding_and_rejects_degenerate() {
        const Z: [f32; 3] = [0.0, 0.0, 1.0];
        // Zero rotation_a and collinear rotation_b both fall back to unit(plane × sliding),
        // preserving right-handed (sliding, rotation, plane).
        let c = prismatic_struct(
            (X, [0.0, 0.0, 0.0], Z, [0.0; 3]),
            (Z, [0.0, 0.0, -4.0], Y, [0.0; 3]),
            [0.0, 0.0],
            0.0,
        );
        let (kind, _, _, _) = read_info(6, &c).unwrap();
        match kind {
            JointKind::Prismatic { sliding_a, rotation_a, sliding_b, rotation_b, min_distance, max_distance } => {
                assert_eq!((sliding_a, rotation_a), (X, Y));
                assert_eq!((sliding_b, rotation_b), (Z, X));
                assert_eq!((min_distance, max_distance), (0.0, 0.0));
            }
            other => panic!("expected Prismatic, got {other:?}"),
        }
        // Degenerate sliding axis fails cleanly.
        let bad_sliding = prismatic_struct(([0.0; 3], Y, Z, [0.0; 3]), (Z, X, Y, [0.0; 3]), [0.0, 1.0], 0.0);
        assert!(read_info(6, &bad_sliding).is_none());
        let nan_sliding = prismatic_struct(([f32::NAN, 0.0, 0.0], Y, Z, [0.0; 3]), (Z, X, Y, [0.0; 3]), [0.0, 1.0], 0.0);
        assert!(read_info(6, &nan_sliding).is_none());
        // Degenerate rotation + plane (both zero or collinear with sliding) fails cleanly.
        let bad_rot_plane = prismatic_struct((X, [0.0; 3], [2.0, 0.0, 0.0], [0.0; 3]), (Z, X, Y, [0.0; 3]), [0.0, 1.0], 0.0);
        assert!(read_info(6, &bad_rot_plane).is_none());
        let both_zero = prismatic_struct((X, Y, Z, [0.0; 3]), (Z, [0.0; 3], [0.0; 3], [0.0; 3]), [0.0, 1.0], 0.0);
        assert!(read_info(6, &both_zero).is_none());
    }

    #[test]
    fn prismatic_scales_limits_from_havok_to_game_units_in_ragdoll_and_template() {
        use crate::shape::{CollisionObject, Motion, Shape};
        use fnv_nif::file::RawBlock;
        use fnv_nif::header::{Footer, Header, V20_2_0_7};

        const Z: [f32; 3] = [0.0, 0.0, 1.0];
        let id_mat = Value::Floats(Iso::IDENTITY.rotation.to_vec());
        let node = |name: &str, scale: f32, co: i32, children: Vec<i32>| {
            (
                "NiNode",
                st(vec![
                    ("name", Value::Str { index: None, text: Some(name.into()) }),
                    ("translation", Value::Floats(vec![0.0, 0.0, 0.0])),
                    ("rotation", id_mat.clone()),
                    ("scale", Value::Float(scale)),
                    ("collision_object", Value::Ref(co)),
                    ("children", Value::RefList(children)),
                ]),
            )
        };
        let co = |body: i32| ("bhkCollisionObject", st(vec![("body", Value::Ref(body))]));
        let rb = |shape: i32, constraints: Vec<i32>| {
            (
                "bhkRigidBody",
                st(vec![
                    ("shape", Value::Ref(shape)),
                    ("constraints", Value::RefList(constraints)),
                    ("rigid_body_info", Value::Struct(st(vec![("mass", Value::Float(4.0))]))),
                ]),
            )
        };
        let sphere = ("bhkSphereShape", st(vec![("radius", Value::Float(1.0))]));
        let con_block = |a: i32, b: i32, info: Struct| {
            (
                "bhkPrismaticConstraint",
                st(vec![
                    ("constraint_info", Value::Struct(st(vec![("entity_a", Value::Ref(a)), ("entity_b", Value::Ref(b))]))),
                    ("constraint", Value::Struct(info)),
                ]),
            )
        };
        // Block 0: root (child 1 = body_a scaled 2.0, child 2 = body_b scaled 1.0)
        // Block 3,4: co_a, rb_a (body index 0, scale = 7 * 2 = 14)
        // Block 5,6: co_b, rb_b (body index 1, scale = 7 * 1 = 7)
        // Block 7: sphere
        // Block 8: non-zero prismatic; Block 9: 0..=0 prismatic
        let list = vec![
            node("Root", 1.0, -1, vec![1, 2]),
            node("Upper", 2.0, 3, vec![]),
            node("Base", 1.0, 5, vec![]),
            co(4),
            rb(7, vec![8, 9]),
            co(6),
            rb(7, vec![]),
            sphere,
            con_block(4, 6, prismatic_struct((Z, X, Y, [0.5, 0.0, 0.0]), (Z, X, Y, [0.0, 1.0, 0.0]), [-0.5, 1.25], 14.0)),
            con_block(4, 6, prismatic_struct((Z, X, Y, [0.0; 3]), (Z, X, Y, [0.0; 3]), [0.0, 0.0], 0.0)),
        ];
        let raw: Vec<RawBlock> = list.iter().map(|(t, _)| RawBlock { type_name: (*t).to_string(), range: 0..0 }).collect();
        let lineage: Vec<Vec<String>> = list
            .iter()
            .map(|(t, _)| if *t == "NiNode" { vec!["NiNode".into(), "NiAVObject".into()] } else { vec![(*t).into()] })
            .collect();
        let dec = Decoded { blocks: list.into_iter().map(|(_, s)| Ok(s)).collect(), lineage };
        let file = NifFile {
            header: Header {
                header_string: Vec::new(),
                version: V20_2_0_7,
                endian: 1,
                user_version: 11,
                num_blocks: raw.len() as u32,
                bs: None,
                block_types: Vec::new(),
                block_type_index: Vec::new(),
                block_sizes: None,
                max_string_length: None,
                strings: None,
                groups: Vec::new(),
            },
            blocks: raw,
            footer: Footer { roots: vec![0] },
            trailing: 0,
            header_len: 0,
            size_table_ignored: false,
        };
        let r = ragdoll(&file, &dec);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert_eq!(r.joints.len(), 2);
        let j0 = &r.joints[0];
        assert_eq!((j0.pivot_a, j0.pivot_b, j0.max_friction), ([7.0, 0.0, 0.0], [0.0, 7.0, 0.0], 14.0));
        assert_eq!(
            j0.kind,
            JointKind::Prismatic {
                sliding_a: Z,
                rotation_a: X,
                sliding_b: Z,
                rotation_b: X,
                min_distance: -3.5,
                max_distance: 8.75,
            }
        );
        assert_eq!(
            r.joints[1].kind,
            JointKind::Prismatic {
                sliding_a: Z,
                rotation_a: X,
                sliding_b: Z,
                rotation_b: X,
                min_distance: 0.0,
                max_distance: 0.0,
            }
        );

        // Template application also scales min_distance and max_distance by body b's `unit`,
        // leaving 0..=0 at 0..=0.
        let mk_body = |name: &str, unit: f32| RagdollBody {
            object: CollisionObject {
                node: Some(name.into()),
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Keyframed,
                layer: 8,
                mass: 5.0,
                friction: 0.3,
                restitution: 0.0,
                shape: Shape::Sphere { radius: 1.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.1,
            angular_damping: 0.05,
            stored: Iso::IDENTITY,
            unit,
            inertia: None,
        };
        let mut target = Ragdoll {
            bodies: vec![mk_body("PartA", 10.5), mk_body("PartB", 7.0)],
            joints: vec![
                RagdollJoint { block: 1, a: 0, b: 1, pivot_a: [0.0; 3], pivot_b: [0.0; 3], kind: JointKind::Ball, max_friction: 0.0, strength: None },
                RagdollJoint { block: 2, a: 0, b: 1, pivot_a: [0.0; 3], pivot_b: [0.0; 3], kind: JointKind::Ball, max_friction: 0.0, strength: None },
            ],
            problems: Vec::new(),
        };
        let tmpl = RagdollTemplate {
            bones: vec![TemplateBone {
                name: "PartA".into(),
                mass: 5.0,
                restitution: 0.0,
                friction: 0.3,
                radius: 1.0,
                material: None,
                constraints: vec![
                    TemplateConstraint {
                        kind: JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: -0.4, max_distance: 0.6 },
                        pivot_a: [0.2, 0.0, 0.0],
                        pivot_b: [0.0, 0.5, 0.0],
                        max_friction: 9.0,
                        strength: None,
                        attached_to: None,
                    },
                    TemplateConstraint {
                        kind: JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: 0.0, max_distance: 0.0 },
                        pivot_a: [0.0; 3],
                        pivot_b: [0.0; 3],
                        max_friction: 0.0,
                        strength: None,
                        attached_to: None,
                    },
                ],
            }],
            problems: Vec::new(),
        };
        let applied = target.apply_template(&tmpl);
        assert_eq!((applied.bones, applied.joints_replaced, applied.joints_added), (1, 2, 0));
        match target.joints[0].kind {
            JointKind::Prismatic { min_distance, max_distance, .. } => {
                assert!((min_distance - (-2.8)).abs() < 1e-5 && (max_distance - 4.2).abs() < 1e-5, "{min_distance}, {max_distance}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(target.joints[0].max_friction, 9.0);
        match target.joints[1].kind {
            JointKind::Prismatic { min_distance, max_distance, .. } => assert_eq!((min_distance, max_distance), (0.0, 0.0)),
            other => panic!("{other:?}"),
        }
    }
}
