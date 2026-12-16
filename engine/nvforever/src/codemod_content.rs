//! Engine rendering and AI bridge for Code Mods 0.2 Phase 2C (`content` `.glb`
//! world objects & layered `.glb` model swaps, plus `ai-patrols` directive sync).

use bevy::prelude::*;
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2c::{FormModelSwap, ModelVisualEntry, Phase2cBridge};
use nvf_play::sim::SimState;
use nvf_play::{space, RefVisual};
use std::collections::{BTreeMap, BTreeSet};

/// Convert a Phase 2C `AiOrderSpec` into `fnv_ai::CodemodDirective`.
pub fn to_ai_directive(
    token: u64,
    order: &nvf_play::codemod_p2a::fnv_codemod::phase2c::AiOrderSpec,
) -> fnv_ai::CodemodDirective {
    use fnv_ai::{CodemodDirective, CodemodDirectiveKind, CodemodMoveSpeed};
    use nvf_play::codemod_p2a::fnv_codemod::phase2c::{AiOrderSpec, MoveSpeed};
    let map_speed = |s: MoveSpeed| match s {
        MoveSpeed::Walk => CodemodMoveSpeed::Walk,
        MoveSpeed::Jog => CodemodMoveSpeed::Jog,
        MoveSpeed::Run => CodemodMoveSpeed::Run,
    };
    let kind = match order {
        AiOrderSpec::Follow { target, distance } => CodemodDirectiveKind::Follow {
            target: fnv_sim::FormId(*target),
            distance: *distance,
        },
        AiOrderSpec::Patrol {
            waypoints,
            loop_route,
            speed,
            wait_secs,
        } => CodemodDirectiveKind::Patrol {
            waypoints: waypoints.clone(),
            loop_route: *loop_route,
            speed: map_speed(*speed),
            wait_secs: *wait_secs,
            current_wp: 0,
            wait_remaining: 0.0,
        },
        AiOrderSpec::Guard { pos, radius } => CodemodDirectiveKind::Guard {
            pos: *pos,
            radius: *radius,
        },
        AiOrderSpec::MoveTo { pos, speed } => CodemodDirectiveKind::MoveTo {
            pos: *pos,
            speed: map_speed(*speed),
        },
        AiOrderSpec::Sandbox { pos, radius } => CodemodDirectiveKind::Sandbox {
            pos: *pos,
            radius: *radius,
        },
        AiOrderSpec::Attack { target } => CodemodDirectiveKind::Attack {
            target: fnv_sim::FormId(*target),
        },
    };
    CodemodDirective {
        handle_token: token,
        kind,
    }
}

/// Marker component for a spawned Phase 2C `.glb`/procedural visual root.
#[derive(Component)]
pub struct CodemodContentVisual;

#[derive(Resource, Default)]
pub struct CodemodContentState {
    last_epoch: u64,
    /// Spawned runtime world-object visuals keyed by world `ref_id`.
    runtime_entities: BTreeMap<u32, (ModelVisualEntry, Entity)>,
    /// Active layered model swaps keyed by `ref_id`: `(swap, spawned_glb_entity, hidden_originals)`.
    swapped_refs: BTreeMap<u32, (FormModelSwap, Entity, Vec<Entity>)>,
}

#[allow(clippy::too_many_arguments)]
fn spawn_model_entity(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: Option<&mut Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
    asset_cache: Option<&mut crate::codemod_gltf_pbr::CodemodAssetCache>,
    inverse_bindposes: Option<&mut Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>,
    images: &mut Assets<Image>,
    bridge2a: Option<&Phase2aBridge>,
    mod_id: &str,
    model_asset: &str,
    transform: Transform,
    attach_ref_visual: Option<u32>,
) -> Entity {
    let lower = model_asset.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("procedural:") {
        let mesh = match rest {
            "sphere" => meshes.add(Sphere::new(32.0)),
            "cylinder" => meshes.add(Cylinder::new(24.0, 64.0)),
            "plane" => meshes.add(Plane3d::default().mesh().size(64.0, 64.0)),
            _ => meshes.add(Cuboid::new(48.0, 48.0, 48.0)),
        };
        let mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.85, 0.65, 0.25),
            perceptual_roughness: 0.45,
            metallic: 0.2,
            ..default()
        });
        let mut e = commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            transform,
            Visibility::Inherited,
            CodemodContentVisual,
        ));
        if let Some(rid) = attach_ref_visual {
            e.insert(RefVisual(rid));
        }
        return e.id();
    }
    if (lower.ends_with(".glb") || lower.ends_with(".gltf")) && bridge2a.is_some() {
        if let Some(b2a) = bridge2a {
            match crate::codemod_gltf::load_and_spawn_gltf(
                commands,
                b2a,
                mod_id,
                model_asset,
                None,
                transform,
                Visibility::Inherited,
                asset_cache,
                meshes,
                materials,
                pbr_materials,
                images,
                inverse_bindposes,
            ) {
                Ok((root, _)) => {
                    commands.entity(root).insert(CodemodContentVisual);
                    if let Some(rid) = attach_ref_visual {
                        commands.entity(root).insert(RefVisual(rid));
                    }
                    return root;
                }
                Err(err) => {
                    warn!("codemod[{mod_id}]: content glTF `{model_asset}` load failed: {err}");
                }
            }
        }
    }
    // Fallback upright beacon box if asset could not be decoded.
    let mesh = meshes.add(Cuboid::new(36.0, 64.0, 36.0));
    let mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.25, 0.78, 0.72),
        perceptual_roughness: 0.5,
        ..default()
    });
    let mut e = commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(mat),
        transform,
        Visibility::Inherited,
        CodemodContentVisual,
    ));
    if let Some(rid) = attach_ref_visual {
        e.insert(RefVisual(rid));
    }
    e.id()
}

/// Sync Phase 2C AI directives, runtime `.glb` world objects, and layered `.glb` model swaps.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn drive_codemod_content(
    mut commands: Commands,
    bridge2c: Option<Res<Phase2cBridge>>,
    bridge2a: Option<Res<Phase2aBridge>>,
    sim: Option<Res<SimState>>,
    mut residents: Option<ResMut<crate::residents::Residents>>,
    mut state: ResMut<CodemodContentState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut ref_visuals: Query<
        (Entity, &RefVisual, &GlobalTransform, &mut Visibility),
        Without<CodemodContentVisual>,
    >,
) {
    let Some(bridge2c) = bridge2c else {
        return;
    };

    // 1. Drain pending `ai-patrols` directives into `Residents::ai`.
    let (ai_sets, ai_clears) = bridge2c.drain_ai_updates();
    if !ai_sets.is_empty() || !ai_clears.is_empty() {
        if let Some(ref mut res) = residents {
            res.apply_codemod_ai(ai_sets, ai_clears);
        }
    }

    let epoch = bridge2c.visual_epoch();
    let swaps = bridge2c.model_swaps_snapshot();
    let epoch_changed = epoch != state.last_epoch;

    // 2. Sync runtime world objects (`define-world-object` + `spawn-world-ref`).
    if epoch_changed {
        let wanted = bridge2c.runtime_visuals_snapshot();
        // Despawn retired runtime visuals.
        let retired: Vec<u32> = state
            .runtime_entities
            .keys()
            .copied()
            .filter(|id| wanted.get(id) != state.runtime_entities.get(id).map(|(v, _)| v))
            .collect();
        for ref_id in retired {
            if let Some((_, entity)) = state.runtime_entities.remove(&ref_id) {
                commands.entity(entity).try_despawn();
            }
        }
        // Spawn new runtime visuals upright (`space::view_rotation`).
        for (ref_id, entry) in wanted {
            if state.runtime_entities.contains_key(&ref_id) {
                continue;
            }
            let pos = space::to_bevy(entry.position);
            let game_rot = Quat::from_euler(
                EulerRot::ZYX,
                -entry.rotation[2],
                -entry.rotation[1],
                -entry.rotation[0],
            );
            let rot = space::view_rotation(game_rot);
            let transform = Transform {
                translation: pos,
                rotation: rot,
                scale: Vec3::splat(entry.scale),
            };
            let entity = spawn_model_entity(
                &mut commands,
                &mut meshes,
                &mut materials,
                pbr_materials.as_deref_mut(),
                asset_cache.as_deref_mut(),
                inverse_bindposes.as_deref_mut(),
                &mut images,
                bridge2a.as_deref(),
                &entry.mod_id,
                &entry.model_asset,
                transform,
                Some(ref_id),
            );
            state.runtime_entities.insert(ref_id, (entry, entity));
        }
        state.last_epoch = epoch;
    }

    // 3. Sync layered `.glb`/`.gltf` model swaps on vanilla/mod `RefVisual` entities.
    let Some(sim) = sim else {
        return;
    };
    if swaps.is_empty() && state.swapped_refs.is_empty() {
        return;
    }

    // Restore any refs whose base form no longer has an active model swap, whose swap changed,
    // or whose original `RefVisual` entities have all been despawned (e.g. cell unload).
    let mut to_restore = Vec::new();
    for (&ref_id, (active_swap, _, originals)) in &state.swapped_refs {
        let all_unloaded = originals.iter().all(|e| ref_visuals.get(*e).is_err());
        let current_swap = sim
            .base_of(ref_id)
            .and_then(|b| swaps.get(&b.0));
        if all_unloaded || current_swap != Some(active_swap) {
            to_restore.push(ref_id);
        }
    }
    for ref_id in to_restore {
        if let Some((_, glb_entity, originals)) = state.swapped_refs.remove(&ref_id) {
            commands.entity(glb_entity).try_despawn();
            for orig in originals {
                if let Ok((_, _, _, mut vis)) = ref_visuals.get_mut(orig) {
                    *vis = Visibility::Inherited;
                }
            }
        }
    }

    if swaps.is_empty() {
        return;
    }

    // Group matching visible `RefVisual` entities by `ref_id` so multi-shape refs swap once cleanly.
    let mut candidates: BTreeMap<u32, (FormModelSwap, Vec3, Quat, Vec3, Vec<Entity>)> = BTreeMap::new();
    let already_swapped: BTreeSet<u32> = state.swapped_refs.keys().copied().collect();
    for (entity, rv, gt, _) in &ref_visuals {
        if already_swapped.contains(&rv.0) {
            continue;
        }
        let Some(base) = sim.base_of(rv.0) else {
            continue;
        };
        let Some(swap) = swaps.get(&base.0) else {
            continue;
        };
        let (scale, rot, trans) = safe_decompose_transform(gt);
        candidates
            .entry(rv.0)
            .and_modify(|e| e.4.push(entity))
            .or_insert_with(|| (swap.clone(), trans, rot, scale, vec![entity]));
    }

    for (ref_id, (swap, trans, rot, orig_scale, originals)) in candidates {
        for &orig in &originals {
            if let Ok((_, _, _, mut vis)) = ref_visuals.get_mut(orig) {
                *vis = Visibility::Hidden;
            }
        }
        // `RefVisual` lives under the -90° X world root (Z-up NIF -> Y-up Bevy);
        // right-multiply +90° X so Y-up glTF/GLB assets stand upright with vanilla yaw.
        let upright_rot = rot * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let transform = Transform {
            translation: trans,
            rotation: upright_rot,
            scale: orig_scale,
        };
        let glb_entity = spawn_model_entity(
            &mut commands,
            &mut meshes,
            &mut materials,
            pbr_materials.as_deref_mut(),
            asset_cache.as_deref_mut(),
            inverse_bindposes.as_deref_mut(),
            &mut images,
            bridge2a.as_deref(),
            &swap.mod_id,
            &swap.model_asset,
            transform,
            None,
        );
        state.swapped_refs.insert(ref_id, (swap, glb_entity, originals));
    }
}

/// Safely decompose a `GlobalTransform`, guarding against singular/zero-scale matrices
/// that would panic inside `to_scale_rotation_translation()`.
fn safe_decompose_transform(gt: &GlobalTransform) -> (Vec3, Quat, Vec3) {
    if gt.affine().matrix3.determinant().abs() > 1e-8 {
        gt.to_scale_rotation_translation()
    } else {
        (Vec3::ONE, Quat::IDENTITY, gt.translation())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_decompose_transform_handles_singular_and_scaled_matrices() {
        let singular = GlobalTransform::from(Transform {
            translation: Vec3::new(10.0, 20.0, 30.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ZERO,
        });
        let (s, r, t) = safe_decompose_transform(&singular);
        assert_eq!(s, Vec3::ONE);
        assert_eq!(r, Quat::IDENTITY);
        assert_eq!(t, Vec3::new(10.0, 20.0, 30.0));

        let valid = GlobalTransform::from(Transform {
            translation: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::from_rotation_y(0.75),
            scale: Vec3::new(1.5, 1.5, 1.5),
        });
        let (s2, r2, t2) = safe_decompose_transform(&valid);
        assert!((s2 - Vec3::splat(1.5)).length() < 1e-4);
        assert!((r2 * Vec3::X - Quat::from_rotation_y(0.75) * Vec3::X).length() < 1e-4);
        assert!((t2 - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-4);
    }
}
