//! rapier's character controller as published (0.36.1) against the vendored one, whose
//! repeated queries are made once (`vendor/rapier3d/README.nvforever.md`): the same
//! movement, grounded status and contacts, to the bit, over random hand-built scenes (no
//! game data).
//!
//! The reference below (`Reference`) is adapted from rapier3d 0.36.1,
//! `src/control/character_controller.rs` (Apache-2.0, the Rapier contributors;
//! `vendor/rapier3d/LICENSE`): its private functions as a trait, with two counters.
#![allow(clippy::too_many_arguments)]

use rapier3d::control::{CharacterAutostep, CharacterCollision, CharacterLength, EffectiveCharacterMovement, KinematicCharacterController};
use rapier3d::math::{Pose, Real, Vector};
use rapier3d::na::Vector2;
use rapier3d::parry::bounding_volume::BoundingVolume;
use rapier3d::parry::query::{DefaultQueryDispatcher, PersistentQueryDispatcher, ShapeCastHit, ShapeCastOptions};
use rapier3d::pipeline::{PhysicsWorld, QueryFilterFlags, QueryPipeline};
use rapier3d::prelude::*;
use std::cell::Cell;

thread_local! {
    /// Steps climbed and contacts with moving kinematic bodies in the reference.
    static STAIRS: Cell<usize> = const { Cell::new(0) };
    static CARRIED: Cell<usize> = const { Cell::new(0) };
}

fn count(of: &'static std::thread::LocalKey<Cell<usize>>) {
    of.set(of.get() + 1);
}

fn eval(length: CharacterLength, value: Real) -> Real {
    match length {
        CharacterLength::Relative(x) => value * x,
        CharacterLength::Absolute(x) => x,
    }
}

struct HitInfo {
    toi: ShapeCastHit,
    is_wall: bool,
    is_nonslip_slope: bool,
}

struct HitDecomposition {
    normal_part: Vector,
    horizontal_tangent: Vector,
    vertical_tangent: Vector,
}

impl HitDecomposition {
    fn unconstrained_slide_part(&self) -> Vector {
        self.normal_part + self.horizontal_tangent + self.vertical_tangent
    }
}

trait Reference {
    fn check_and_fix_penetrations(
        &self,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        result: &mut EffectiveCharacterMovement,
    );
    fn reference_move_shape(
        &self,
        dt: Real,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        desired_translation: Vector,
        events: &mut dyn FnMut(CharacterCollision),
    ) -> EffectiveCharacterMovement;
    fn snap_to_ground(
        &self,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        result: &mut EffectiveCharacterMovement,
    ) -> Option<(ColliderHandle, ShapeCastHit)>;
    fn reference_predict_ground(&self, up_extends: Real) -> Real;
    fn detect_grounded_status_and_apply_friction(
        &self,
        dt: Real,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        kinematic_friction_translation: Option<&mut Vector>,
        translation_remaining: Option<&mut Vector>,
    ) -> bool;
    fn is_grounded_at_contact_manifold(
        &self,
        manifold: &ContactManifold,
        character_pos: &Pose,
        dims: Vector2<Real>,
    ) -> bool;
    fn handle_slopes(
        &self,
        hit: &HitInfo,
        movement_input: Vector,
        translation_remaining: Vector,
        normal_nudge_factor: Real,
        result: &mut EffectiveCharacterMovement,
    ) -> Vector;
    fn split_into_components(&self, translation: Vector) -> [Vector; 2];
    fn compute_hit_info(&self, toi: ShapeCastHit) -> HitInfo;
    fn decompose_hit(&self, translation: Vector, hit: &ShapeCastHit) -> HitDecomposition;
    fn compute_dims(&self, character_shape: &dyn Shape) -> Vector2<Real>;
    fn handle_stairs(
        &self,
        queries: QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        stair_handle: ColliderHandle,
        hit: &HitInfo,
        translation_remaining: &mut Vector,
        result: &mut EffectiveCharacterMovement,
    ) -> bool;
}

impl Reference for KinematicCharacterController {
    /// Pushes the character out of any non-sensor collider it is overlapping with, which is
    /// what stops an obstacle pushed into a non-moving character from tunneling through it
    /// ([`Self::move_shape`]'s shape-casts never run on a zero desired translation).
    ///
    /// The total correction per call is capped relative to the character’s height.
    fn check_and_fix_penetrations(
        &self,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        result: &mut EffectiveCharacterMovement,
    ) {
        let offset = eval(self.offset, dims.y);
        let max_correction = dims.y * 0.25;
        let mut applied = 0.0;

        // Run a few passes so that getting pushed out of one collider doesn’t leave the
        // character stuck inside another one.
        for _ in 0..4 {
            let character_aabb = character_shape
                .compute_aabb(&(Pose::from_translation(result.translation) * *character_pos))
                .loosened(offset);
            let mut corrected = false;

            for (_, collider) in queries.intersect_aabb_conservative(character_aabb) {
                if collider.is_sensor() {
                    continue;
                }

                let character_pos = Pose::from_translation(result.translation) * *character_pos;
                let pos12 = character_pos.inv_mul(collider.position());

                if let Ok(Some(contact)) =
                    queries
                        .dispatcher
                        .contact(&pos12, character_shape, collider.shape(), 0.0)
                {
                    if contact.dist < -1.0e-5 {
                        // Push out until the usual `offset` gap is restored.
                        let push = (offset - contact.dist).min(max_correction - applied);
                        if push <= 0.0 {
                            return; // The per-call correction budget is exhausted.
                        }

                        // `normal1` (expressed in the character’s local frame) points towards
                        // the obstacle: move backwards along it to resolve the overlap.
                        result.translation -= (character_pos.rotation * contact.normal1) * push;
                        applied += push;
                        corrected = true;
                    }
                }
            }

            if !corrected {
                break;
            }
        }
    }

    /// Computes the possible movement for a shape.
    fn reference_move_shape(
        &self,
        dt: Real,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        desired_translation: Vector,
        events: &mut dyn FnMut(CharacterCollision),
    ) -> EffectiveCharacterMovement {
        let mut result = EffectiveCharacterMovement {
            translation: Vector::ZERO,
            grounded: false,
            is_sliding_down_slope: false,
        };
        let dims = self.compute_dims(character_shape);

        // 1. Depenetrate, but only when there is no desired movement: the shape-casting
        //    loop below never runs then, so obstacles pushed into the character would
        //    tunnel through it (#485). When it moves, the shape-casts handle them instead.
        if rapier3d::utils::try_normalize_and_get_length(desired_translation, 1.0e-5).is_none() {
            self.check_and_fix_penetrations(
                queries,
                character_shape,
                character_pos,
                dims,
                &mut result,
            );
        }

        let mut translation_remaining = desired_translation;

        let grounded_at_starting_pos = self.detect_grounded_status_and_apply_friction(
            dt,
            queries,
            character_shape,
            &(Pose::from_translation(result.translation) * *character_pos),
            dims,
            None,
            None,
        );

        let mut max_iters = 20;
        let mut kinematic_friction_translation = Vector::ZERO;
        let offset = eval(self.offset, dims.y);
        let mut is_moving = false;

        while let Some((translation_dir, translation_dist)) =
            rapier3d::utils::try_normalize_and_get_length(translation_remaining, 1.0e-5)
        {
            if max_iters == 0 {
                break;
            } else {
                max_iters -= 1;
            }
            is_moving = true;

            // 2. Cast towards the movement direction.
            if let Some((handle, hit)) = queries.cast_shape(
                &(Pose::from_translation(result.translation) * *character_pos),
                translation_dir,
                character_shape,
                ShapeCastOptions {
                    target_distance: offset,
                    stop_at_penetration: false,
                    max_time_of_impact: translation_dist,
                    compute_impact_geometry_on_penetration: true,
                },
            ) {
                // We hit something, compute and apply the allowed interference-free translation.
                let allowed_dist = hit.time_of_impact;
                let allowed_translation = translation_dir * allowed_dist;
                result.translation += allowed_translation;
                translation_remaining -= allowed_translation;

                events(CharacterCollision {
                    handle,
                    character_pos: Pose::from_translation(result.translation) * *character_pos,
                    translation_applied: result.translation,
                    translation_remaining,
                    hit,
                });

                let hit_info = self.compute_hit_info(hit);

                // Try to go upstairs.
                if !self.handle_stairs(
                    *queries,
                    character_shape,
                    &(Pose::from_translation(result.translation) * *character_pos),
                    dims,
                    handle,
                    &hit_info,
                    &mut translation_remaining,
                    &mut result,
                ) {
                    // No stairs, try to move along slopes.
                    translation_remaining = self.handle_slopes(
                        &hit_info,
                        desired_translation,
                        translation_remaining,
                        self.normal_nudge_factor,
                        &mut result,
                    );
                }
            } else {
                // No interference along the path.
                result.translation += translation_remaining;
                result.grounded = self.detect_grounded_status_and_apply_friction(
                    dt,
                    queries,
                    character_shape,
                    &(Pose::from_translation(result.translation) * *character_pos),
                    dims,
                    None,
                    None,
                );
                break;
            }
            result.grounded = self.detect_grounded_status_and_apply_friction(
                dt,
                queries,
                character_shape,
                &(Pose::from_translation(result.translation) * *character_pos),
                dims,
                Some(&mut kinematic_friction_translation),
                Some(&mut translation_remaining),
            );

            if !self.slide {
                break;
            }
        }
        // When not moving, `detect_grounded_status_and_apply_friction` is not reached
        // so we call it explicitly here.
        if !is_moving {
            result.grounded = self.detect_grounded_status_and_apply_friction(
                dt,
                queries,
                character_shape,
                &(Pose::from_translation(result.translation) * *character_pos),
                dims,
                None,
                None,
            );
        }
        // If needed, and if we are not already grounded, snap to the ground.
        if grounded_at_starting_pos {
            self.snap_to_ground(
                queries,
                character_shape,
                &(Pose::from_translation(result.translation) * *character_pos),
                dims,
                &mut result,
            );
        }

        // Return the result.
        result
    }

    fn snap_to_ground(
        &self,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        result: &mut EffectiveCharacterMovement,
    ) -> Option<(ColliderHandle, ShapeCastHit)> {
        if let Some(snap_distance) = self.snap_to_ground {
            if result.translation.dot(self.up) <= 0.0 {
                let snap_distance = eval(snap_distance, dims.y);
                let offset = eval(self.offset, dims.y);
                if let Some((hit_handle, hit)) = queries.cast_shape(
                    character_pos,
                    -self.up,
                    character_shape,
                    ShapeCastOptions {
                        target_distance: offset,
                        stop_at_penetration: false,
                        max_time_of_impact: snap_distance,
                        compute_impact_geometry_on_penetration: true,
                    },
                ) {
                    // Apply the snap.
                    result.translation -= self.up * hit.time_of_impact;
                    result.grounded = true;
                    return Some((hit_handle, hit));
                }
            }
        }

        None
    }

    fn reference_predict_ground(&self, up_extends: Real) -> Real {
        eval(self.offset, up_extends) + 0.05
    }
    fn detect_grounded_status_and_apply_friction(
        &self,
        dt: Real,
        queries: &QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        mut kinematic_friction_translation: Option<&mut Vector>,
        mut translation_remaining: Option<&mut Vector>,
    ) -> bool {
        let prediction = self.reference_predict_ground(dims.y);

        // TODO: allow custom dispatchers.
        let dispatcher = DefaultQueryDispatcher;

        let mut manifolds: Vec<ContactManifold> = vec![];
        let character_aabb = character_shape
            .compute_aabb(character_pos)
            .loosened(prediction);

        let mut grounded = false;

        'outer: for (_, collider) in queries.intersect_aabb_conservative(character_aabb) {
            manifolds.clear();
            let pos12 = character_pos.inv_mul(collider.position());
            let _ = dispatcher.contact_manifolds(
                &pos12,
                character_shape,
                collider.shape(),
                prediction,
                &mut manifolds,
                &mut None,
            );

            if let (Some(kinematic_friction_translation), Some(translation_remaining)) = (
                kinematic_friction_translation.as_deref_mut(),
                translation_remaining.as_deref_mut(),
            ) {
                let init_kinematic_friction_translation = *kinematic_friction_translation;
                let kinematic_parent = collider
                    .parent()
                    .and_then(|p| queries.bodies.get(p))
                    .filter(|rb| rb.is_kinematic());

                for m in &manifolds {
                    if self.is_grounded_at_contact_manifold(m, character_pos, dims) {
                        grounded = true;
                    }

                    if let Some(kinematic_parent) = kinematic_parent {
                        let mut num_active_contacts = 0;
                        let mut manifold_center = Vector::ZERO;
                        let normal = -(character_pos.rotation * m.local_n1);

                        for contact in &m.points {
                            if contact.dist <= prediction {
                                num_active_contacts += 1;
                                let contact_point = collider.position() * contact.local_p2;
                                let target_vel = kinematic_parent.velocity_at_point(contact_point);

                                let normal_target_mvt = target_vel.dot(normal) * dt;
                                let normal_current_mvt = translation_remaining.dot(normal);

                                manifold_center += contact_point;
                                *translation_remaining +=
                                    normal * (normal_target_mvt - normal_current_mvt);
                            }
                        }

                        if num_active_contacts > 0 {
                            count(&CARRIED);
                            let target_vel = kinematic_parent
                                .velocity_at_point(manifold_center / num_active_contacts as Real);
                            let tangent_platform_mvt =
                                (target_vel - normal * target_vel.dot(normal)) * dt;
                            // Apply larger-absolute-value-wins component-wise
                            if tangent_platform_mvt.x.abs() > kinematic_friction_translation.x.abs()
                            {
                                kinematic_friction_translation.x = tangent_platform_mvt.x;
                            }
                            if tangent_platform_mvt.y.abs() > kinematic_friction_translation.y.abs()
                            {
                                kinematic_friction_translation.y = tangent_platform_mvt.y;
                            }
                            if tangent_platform_mvt.z.abs() > kinematic_friction_translation.z.abs()
                            {
                                kinematic_friction_translation.z = tangent_platform_mvt.z;
                            }
                        }
                    }
                }

                *translation_remaining +=
                    *kinematic_friction_translation - init_kinematic_friction_translation;
            } else {
                for m in &manifolds {
                    if self.is_grounded_at_contact_manifold(m, character_pos, dims) {
                        grounded = true;
                        break 'outer; // We can stop the search early.
                    }
                }
            }
        }
        grounded
    }

    fn is_grounded_at_contact_manifold(
        &self,
        manifold: &ContactManifold,
        character_pos: &Pose,
        dims: Vector2<Real>,
    ) -> bool {
        let normal = -(character_pos.rotation * manifold.local_n1);

        // For the controller to be grounded, the angle between the contact normal and the up vector
        // has to be smaller than acos(1.0e-3) = 89.94 degrees.
        if normal.dot(self.up) >= 1.0e-3 {
            let prediction = self.reference_predict_ground(dims.y);
            for contact in &manifold.points {
                if contact.dist <= prediction {
                    return true;
                }
            }
        }
        false
    }

    fn handle_slopes(
        &self,
        hit: &HitInfo,
        movement_input: Vector,
        translation_remaining: Vector,
        normal_nudge_factor: Real,
        result: &mut EffectiveCharacterMovement,
    ) -> Vector {
        let [_vertical_input, horizontal_input] = self.split_into_components(movement_input);
        let horiz_input_decomp = self.decompose_hit(horizontal_input, &hit.toi);
        let decomp = self.decompose_hit(translation_remaining, &hit.toi);

        // An object is trying to slip if the tangential movement induced by its vertical movement
        // points downward.
        let slipping_intent = self.up.dot(horiz_input_decomp.vertical_tangent) < 0.0;
        // An object is slipping if its vertical movement points downward.
        let slipping = self.up.dot(decomp.vertical_tangent) < 0.0;

        // An object is trying to climb if its vertical input motion points upward.
        let climbing_intent = self.up.dot(_vertical_input) > 0.0;
        // An object is climbing if the tangential movement induced by its vertical movement points upward.
        let climbing = self.up.dot(decomp.vertical_tangent) > 0.0;

        let allowed_movement = if hit.is_wall && climbing && !climbing_intent {
            // Can’t climb the slope, remove the vertical tangent motion induced by the forward motion.
            decomp.horizontal_tangent + decomp.normal_part
        } else if hit.is_nonslip_slope && slipping && !slipping_intent {
            // Prevent the vertical movement from sliding down.
            decomp.horizontal_tangent + decomp.normal_part
        } else {
            // Let it slide (including climbing the slope).
            result.is_sliding_down_slope = true;
            decomp.unconstrained_slide_part()
        };

        allowed_movement + hit.toi.normal1 * normal_nudge_factor
    }

    fn split_into_components(&self, translation: Vector) -> [Vector; 2] {
        let vertical_translation = self.up * (self.up.dot(translation));
        let horizontal_translation = translation - vertical_translation;
        [vertical_translation, horizontal_translation]
    }

    fn compute_hit_info(&self, toi: ShapeCastHit) -> HitInfo {
        let angle_with_floor = self.up.angle_between(toi.normal1);
        let is_ceiling = self.up.dot(toi.normal1) < 0.0;
        let is_wall = angle_with_floor >= self.max_slope_climb_angle && !is_ceiling;
        let is_nonslip_slope = angle_with_floor <= self.min_slope_slide_angle;

        HitInfo {
            toi,
            is_wall,
            is_nonslip_slope,
        }
    }

    fn decompose_hit(&self, translation: Vector, hit: &ShapeCastHit) -> HitDecomposition {
        let dist_to_surface = translation.dot(hit.normal1);
        let normal_part;
        let penetration_part;

        if dist_to_surface < 0.0 {
            normal_part = Vector::ZERO;
            penetration_part = dist_to_surface * hit.normal1;
        } else {
            penetration_part = Vector::ZERO;
            normal_part = dist_to_surface * hit.normal1;
        }

        let tangent = translation - normal_part - penetration_part;
        let horizontal_tangent_dir = hit.normal1.cross(self.up);

        let horizontal_tangent_dir = horizontal_tangent_dir.try_normalize().unwrap_or_default();
        let horizontal_tangent = tangent.dot(horizontal_tangent_dir) * horizontal_tangent_dir;
        let vertical_tangent = tangent - horizontal_tangent;

        HitDecomposition {
            normal_part,
            horizontal_tangent,
            vertical_tangent,
        }
    }

    fn compute_dims(&self, character_shape: &dyn Shape) -> Vector2<Real> {
        let extents = character_shape.compute_local_aabb().extents();
        let up_extent = extents.dot(self.up.abs());
        let side_extent = (extents - (self.up).abs() * up_extent).length();
        Vector2::new(side_extent, up_extent)
    }
    fn handle_stairs(
        &self,
        mut queries: QueryPipeline,
        character_shape: &dyn Shape,
        character_pos: &Pose,
        dims: Vector2<Real>,
        stair_handle: ColliderHandle,
        hit: &HitInfo,
        translation_remaining: &mut Vector,
        result: &mut EffectiveCharacterMovement,
    ) -> bool {
        let Some(autostep) = self.autostep else {
            return false;
        };

        // Only try to autostep on walls.
        if !hit.is_wall {
            return false;
        }

        let offset = eval(self.offset, dims.y);
        let min_width = eval(autostep.min_width, dims.x) + offset;
        let max_height = eval(autostep.max_height, dims.y) + offset;

        if !autostep.include_dynamic_bodies {
            if queries
                .colliders
                .get(stair_handle)
                .and_then(|co| co.parent())
                .and_then(|p| queries.bodies.get(p))
                .map(|b| b.is_dynamic())
                == Some(true)
            {
                // The "stair" is a dynamic body, which the user wants to ignore.
                return false;
            }

            queries.filter.flags |= QueryFilterFlags::EXCLUDE_DYNAMIC;
        }

        let shifted_character_pos = Pose::from_parts(
            character_pos.translation + self.up * max_height,
            character_pos.rotation,
        );

        let Some(horizontal_dir) =
            (*translation_remaining - self.up * translation_remaining.dot(self.up)).try_normalize()
        else {
            return false;
        };

        if queries
            .cast_shape(
                character_pos,
                self.up,
                character_shape,
                ShapeCastOptions {
                    target_distance: offset,
                    stop_at_penetration: false,
                    max_time_of_impact: max_height,
                    compute_impact_geometry_on_penetration: true,
                },
            )
            .is_some()
        {
            // We can’t go up.
            return false;
        }

        if queries
            .cast_shape(
                &shifted_character_pos,
                horizontal_dir,
                character_shape,
                ShapeCastOptions {
                    target_distance: offset,
                    stop_at_penetration: false,
                    max_time_of_impact: min_width,
                    compute_impact_geometry_on_penetration: true,
                },
            )
            .is_some()
        {
            // We don’t have enough room on the stair to stay on it.
            return false;
        }

        // Check that we are not getting into a ramp that is too steep
        // after stepping.
        if let Some((_, hit)) = queries.cast_shape(
            &Pose::from_parts(
                shifted_character_pos.translation + horizontal_dir * min_width,
                shifted_character_pos.rotation,
            ),
            -self.up,
            character_shape,
            ShapeCastOptions {
                target_distance: offset,
                stop_at_penetration: false,
                max_time_of_impact: max_height,
                compute_impact_geometry_on_penetration: true,
            },
        ) {
            let [vertical_slope_translation, horizontal_slope_translation] = self
                .split_into_components(*translation_remaining)
                .map(|remaining| subtract_hit(remaining, &hit));

            let slope_translation = horizontal_slope_translation + vertical_slope_translation;
            let angle_with_floor = self.up.angle_between(hit.normal1);
            let climbing = self.up.dot(slope_translation) >= 0.0;

            if climbing && angle_with_floor > self.max_slope_climb_angle {
                return false; // The target ramp is too steep.
            }
        }

        // We can step, we need to find the actual step height.
        let step_height = max_height
            - queries
                .cast_shape(
                    &Pose::from_parts(
                        shifted_character_pos.translation + horizontal_dir * min_width,
                        shifted_character_pos.rotation,
                    ),
                    -self.up,
                    character_shape,
                    ShapeCastOptions {
                        target_distance: offset,
                        stop_at_penetration: false,
                        max_time_of_impact: max_height,
                        compute_impact_geometry_on_penetration: true,
                    },
                )
                .map(|hit| hit.1.time_of_impact)
                .unwrap_or(max_height);

        // Remove the step height from the vertical part of the self.
        let step = self.up * step_height;
        *translation_remaining -= step;

        // Advance the collider on the step horizontally, to make sure further
        // movement won’t just get stuck on its edge.
        let horizontal_nudge =
            horizontal_dir * horizontal_dir.dot(*translation_remaining).min(min_width);
        *translation_remaining -= horizontal_nudge;

        result.translation += step + horizontal_nudge;
        count(&STAIRS);
        true
    }
}

fn subtract_hit(translation: Vector, hit: &ShapeCastHit) -> Vector {
    let surface_correction = (-translation).dot(hit.normal1).max(0.0);
    // This fixes some instances of moving through walls
    let surface_correction = surface_correction * (1.0 + 1.0e-5);
    translation + hit.normal1 * surface_correction
}

struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
}

/// Uneven or flat ground, stairs, a ramp, walls and clutter; some of it moving or loose.
fn scene(r: &mut Rng) -> PhysicsWorld {
    let mut w = PhysicsWorld::new();
    const N: u32 = 24;
    let rough = if r.chance(0.5) { r.range(0.05, 0.5) } else { 0.0 };
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for y in 0..=N {
        for x in 0..=N {
            points.push(Vector::new(x as f32 - 12.0, y as f32 - 12.0, rough * r.unit()));
        }
    }
    for y in 0..N {
        for x in 0..N {
            let i = y * (N + 1) + x;
            triangles.extend([[i, i + 1, i + N + 1], [i + 1, i + N + 2, i + N + 1]]);
        }
    }
    let ground = w.insert_body(RigidBodyBuilder::fixed());
    w.insert_collider(ColliderBuilder::trimesh(points, triangles).unwrap(), Some(ground));
    let (at, rise) = (r.range(1.0, 3.0), r.range(0.1, 0.45));
    for i in 0..5 {
        let b = w.insert_body(RigidBodyBuilder::fixed().translation(Vector::new(at + i as f32 * 0.6, 0.0, rough + rise * (i as f32 + 0.5))));
        w.insert_collider(ColliderBuilder::cuboid(0.3, 2.0, rise * 0.5), Some(b));
    }
    for _ in 0..40 {
        let p = Vector::new(r.range(-6.0, 6.0), r.range(-6.0, 6.0), r.range(0.0, 1.6));
        let turn = Vector::new(r.range(-0.6, 0.6), r.range(-0.6, 0.6), r.range(-3.0, 3.0));
        let body = match r.unit() {
            x if x < 0.2 => RigidBodyBuilder::kinematic_velocity_based().linvel(Vector::new(r.range(-2.0, 2.0), r.range(-2.0, 2.0), r.range(-0.5, 0.5))).angvel(Vector::new(0.0, 0.0, r.range(-1.0, 1.0))),
            x if x < 0.35 => RigidBodyBuilder::dynamic(),
            _ => RigidBodyBuilder::fixed(),
        };
        let b = w.insert_body(body.translation(p).rotation(turn));
        let c = if r.chance(0.2) { ColliderBuilder::ball(r.range(0.1, 0.6)) } else { ColliderBuilder::cuboid(r.range(0.1, 1.2), r.range(0.1, 1.2), r.range(0.05, 0.6)) };
        w.insert_collider(c.sensor(r.chance(0.05)), Some(b));
    }
    w.step();
    w
}

fn character(r: &mut Rng) -> SharedShape {
    match r.unit() {
        x if x < 0.3 => SharedShape::capsule_z(0.55, 0.3),
        x if x < 0.4 => SharedShape::ball(0.4),
        _ => {
            // A cylinder with a cone below and above, as the game's characters are.
            let ring = |radius: f32, z: f32| (0..12).map(move |i| (i as f32 / 12.0 * std::f32::consts::TAU).sin_cos()).map(move |(s, c)| Vector::new(radius * c, radius * s, z));
            let points: Vec<_> = ring(0.05, -0.9).chain(ring(0.3, -0.5)).chain(ring(0.3, 0.5)).chain(ring(0.05, 0.9)).collect();
            SharedShape::convex_hull(&points).unwrap()
        }
    }
}

fn bits(v: Vector) -> [u32; 3] {
    v.to_array().map(f32::to_bits)
}

type Moved = (([u32; 3], bool, bool), Vec<(ColliderHandle, [u32; 3], [u32; 3], [u32; 3], u32, [u32; 3], [u32; 3], [u32; 3])>);

fn outcome(m: &EffectiveCharacterMovement, hits: &[CharacterCollision]) -> Moved {
    let hits = hits
        .iter()
        .map(|h| (h.handle, bits(h.character_pos.translation), bits(h.translation_applied), bits(h.translation_remaining), h.hit.time_of_impact.to_bits(), bits(h.hit.normal1), bits(h.hit.witness1), bits(h.hit.witness2)))
        .collect();
    ((bits(m.translation), m.grounded, m.is_sliding_down_slope), hits)
}

#[test]
fn the_controller_moves_as_rapiers_own_to_the_bit() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut moves, mut hits, mut grounded, mut airborne) = (0, 0, 0, 0);
    for s in 0..120 {
        let w = scene(&mut r);
        let shape = character(&mut r);
        let mut filter = QueryFilter::default();
        if r.chance(0.8) {
            filter = filter.exclude_sensors();
        }
        let q = w.query_pipeline_with_filter(filter);
        for _ in 0..4 {
            let c = KinematicCharacterController {
                up: Vector::Z,
                offset: CharacterLength::Absolute(r.range(0.005, 0.03)),
                slide: r.chance(0.8),
                autostep: r.chance(0.8).then(|| CharacterAutostep { max_height: CharacterLength::Absolute(0.5), min_width: CharacterLength::Absolute(0.1), include_dynamic_bodies: r.chance(0.5) }),
                max_slope_climb_angle: r.range(0.6, 1.0),
                min_slope_slide_angle: r.range(0.5, 1.0),
                // The game's characters never snap; the published default does.
                snap_to_ground: r.chance(0.3).then_some(CharacterLength::Absolute(0.2)),
                ..Default::default()
            };
            let mut at = Pose::from_translation(Vector::new(r.range(-5.0, 5.0), r.range(-3.0, 3.0), r.range(0.9, 2.5)));
            let heading = r.range(-3.2, 3.2);
            for step in 0..40 {
                let speed = if step % 13 == 12 { 0.0 } else { r.range(0.01, 0.3) };
                let want = Vector::new(heading.cos() * speed, heading.sin() * speed, if r.chance(0.7) { -0.05 * r.unit() } else { 0.0 });
                let (mut now, mut then) = (Vec::new(), Vec::new());
                let a = c.move_shape(1.0 / 60.0, &q, &*shape, &at, want, |h| now.push(h));
                let b = c.reference_move_shape(1.0 / 60.0, &q, &*shape, &at, want, &mut |h| then.push(h));
                assert_eq!(outcome(&a, &now), outcome(&b, &then), "scene {s}, step {step}, {c:?}");
                moves += 1;
                hits += now.len();
                if a.grounded { grounded += 1 } else { airborne += 1 }
                at.translation += a.translation;
            }
        }
    }
    // The scenes reach every part that changed.
    let (stairs, carried) = (STAIRS.get(), CARRIED.get());
    assert!(hits > moves / 4 && grounded > 1000 && airborne > 1000 && stairs > 100 && carried > 100, "{moves} moves, {hits} hits, {grounded} grounded, {airborne} airborne, {stairs} steps climbed, {carried} carried");
}