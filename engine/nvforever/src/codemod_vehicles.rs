//! Articulated multi-node `.glb` / `.gltf` & procedural vehicle renderer for
//! Code Mods 0.2 Phase 2D (`engine/nvforever`).
//!
//! Spawns each active vehicle from `Phase2dBridge::render_snapshot()`, tracks
//! named glTF child nodes (`part_name -> (Entity, base_transform)`), syncs the
//! chassis pose via similarity conjugation (`Rx(-90°) * q * Rx(+90°)`) so Y-up
//! `.glb` vehicles sit cleanly upright in Bevy space, and applies real-time
//! `set-part-transform` offsets for spinning wheels, steering wheels, rotors,
//! and aiming turrets.

use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2d::{PartTransform, Phase2dBridge};
use std::collections::{BTreeMap, BTreeSet};

/// Synthetic world-reference FormID base for spawned Code Mods vehicles so VATS
/// object targeting maps `FormId -> HandleToken` without aliasing raw tokens.
const VEHICLE_VATS_REF_BASE: u32 = 0x7E90_0000;

struct RenderedVehicle {
    root: Entity,
    asset: String,
    parts: BTreeMap<String, (Entity, Transform)>,
    ref_id: u32,
    last_collider_pos: [f32; 3],
}

fn vehicle_collider_box(center: [f32; 3]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let [cx, cy, cz] = center;
    let (hx, hy, hz) = (48.0, 90.0, 28.0);
    let verts = vec![
        [cx - hx, cy - hy, cz - hz],
        [cx + hx, cy - hy, cz - hz],
        [cx + hx, cy + hy, cz - hz],
        [cx - hx, cy + hy, cz - hz],
        [cx - hx, cy - hy, cz + hz],
        [cx + hx, cy - hy, cz + hz],
        [cx + hx, cy + hy, cz + hz],
        [cx - hx, cy + hy, cz + hz],
    ];
    let indices = vec![
        [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
        [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
        [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
    ];
    (verts, indices)
}

#[derive(Resource, Default)]
pub struct CodemodVehiclesRenderState {
    vehicles: BTreeMap<HandleToken, RenderedVehicle>,
    next_ref_seq: u32,
}

fn view_rotation(q: [f32; 4]) -> Quat {
    let raw = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    let game_q = if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    };
    let z_to_y = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    (z_to_y * game_q * z_to_y.conjugate()).normalize()
}

fn chassis_transform(pos: [f32; 3], rot: [f32; 4]) -> Transform {
    Transform {
        translation: nvf_play::space::to_bevy(pos),
        rotation: view_rotation(rot),
        scale: Vec3::ONE,
    }
}

fn apply_part_override(base: Transform, ov: PartTransform) -> Transform {
    let delta_pos = nvf_play::space::to_bevy(ov.local_pos);
    let delta_rot = view_rotation(ov.local_rot);
    let scale = Vec3::new(
        base.scale.x * ov.local_scale[0],
        base.scale.y * ov.local_scale[1],
        base.scale.z * ov.local_scale[2],
    );
    Transform {
        translation: base.translation + delta_pos,
        rotation: (base.rotation * delta_rot).normalize(),
        scale,
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn drive_vehicles(
    (bridge2d, bridge2a, p4b): (
        Option<Res<Phase2dBridge>>,
        Option<Res<Phase2aBridge>>,
        Option<Res<nvf_play::codemod_p4b::Phase4bBridge>>,
    ),
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut state: ResMut<CodemodVehiclesRenderState>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut transforms: Query<&mut Transform>,
) {
    let Some(bridge2d) = bridge2d else { return };
    let snapshot = bridge2d.render_snapshot();
    let active_tokens: BTreeSet<HandleToken> = snapshot.iter().map(|v| v.token).collect();

    // 1. Despawn retired or unloaded vehicles cleanly.
    let stale: Vec<HandleToken> = state
        .vehicles
        .keys()
        .copied()
        .filter(|t| !active_tokens.contains(t))
        .collect();
    for tok in stale {
        if let Some(rv) = state.vehicles.remove(&tok) {
            commands.entity(rv.root).try_despawn();
            if let Some(phys) = phys.as_deref_mut() {
                phys.world.remove_ref(rv.ref_id);
            }
        }
        if let Some(p4b) = p4b.as_deref() {
            p4b.unbind_vehicle_ref(tok);
        }
    }

    // 2. Spawn new vehicles and sync chassis + articulated part transforms.
    for item in snapshot {
        let tf = chassis_transform(item.pos, item.rot);
        let needs_spawn = match state.vehicles.get(&item.token) {
            Some(existing) => existing.asset != item.asset,
            None => true,
        };
        if needs_spawn {
            if let Some(old) = state.vehicles.remove(&item.token) {
                commands.entity(old.root).try_despawn();
                if let Some(phys) = phys.as_deref_mut() {
                    phys.world.remove_ref(old.ref_id);
                }
                if let Some(p4b) = p4b.as_deref() {
                    p4b.unbind_vehicle_ref(item.token);
                }
            }
            let lower = item.asset.to_ascii_lowercase();
            let (root, parts) = if (lower.ends_with(".glb") || lower.ends_with(".gltf"))
                && bridge2a.is_some()
            {
                let b2a = bridge2a.as_deref().unwrap();
                match crate::codemod_gltf::load_and_spawn_gltf(
                    &mut commands,
                    b2a,
                    &item.mod_id,
                    &item.asset,
                    None,
                    tf,
                    Visibility::Visible,
                    asset_cache.as_deref_mut(),
                    &mut meshes,
                    &mut materials,
                    pbr_materials.as_deref_mut(),
                    &mut images,
                    inverse_bindposes.as_deref_mut(),
                ) {
                    Ok(spawned) => spawned,
                    Err(e) => {
                        warn!(
                            "codemod[vehicles]: failed to load glTF {} for mod {}: {e}",
                            item.asset, item.mod_id
                        );
                        bridge2d.report_load_failed(item.token);
                        continue;
                    }
                }
            } else {
                let mesh_h = meshes.add(
                    crate::codemod_vfx::procedural_mesh(&item.asset)
                        .unwrap_or_else(|| Mesh::from(Cuboid::new(96.0, 48.0, 180.0))),
                );
                let mat_h = materials.add(StandardMaterial {
                    base_color: Color::srgb(0.65, 0.35, 0.18),
                    perceptual_roughness: 0.7,
                    ..default()
                });
                let e = commands
                    .spawn((Mesh3d(mesh_h), MeshMaterial3d(mat_h), tf, Visibility::Visible))
                    .id();
                (e, BTreeMap::new())
            };
            let ref_id = VEHICLE_VATS_REF_BASE.wrapping_add(state.next_ref_seq);
            state.next_ref_seq = state.next_ref_seq.wrapping_add(1);
            if let Some(phys) = phys.as_deref_mut() {
                let (verts, indices) = vehicle_collider_box(item.pos);
                phys.world.add_static_trimesh(ref_id, &verts, &indices);
                phys.world.update_queries();
            }
            if let Some(p4b) = p4b.as_deref() {
                p4b.bind_vehicle_ref(item.token, ref_id);
                p4b.update_bound_object_pose(ref_id, item.pos);
            }
            state.vehicles.insert(
                item.token,
                RenderedVehicle {
                    root,
                    asset: item.asset,
                    parts,
                    ref_id,
                    last_collider_pos: item.pos,
                },
            );
        }

        if let Some(rv) = state.vehicles.get_mut(&item.token) {
            if let Some(p4b) = p4b.as_deref() {
                p4b.update_bound_object_pose(rv.ref_id, item.pos);
            }
            let dx = item.pos[0] - rv.last_collider_pos[0];
            let dy = item.pos[1] - rv.last_collider_pos[1];
            let dz = item.pos[2] - rv.last_collider_pos[2];
            if dx * dx + dy * dy + dz * dz > 16.0 {
                if let Some(phys) = phys.as_deref_mut() {
                    phys.world.remove_ref(rv.ref_id);
                    let (verts, indices) = vehicle_collider_box(item.pos);
                    phys.world.add_static_trimesh(rv.ref_id, &verts, &indices);
                    phys.world.update_queries();
                }
                rv.last_collider_pos = item.pos;
            }
            if let Ok(mut root_tf) = transforms.get_mut(rv.root) {
                *root_tf = tf;
            }
            for (part_name, (entity, base_tf)) in &rv.parts {
                if let Some(ov) = item.part_transforms.get(part_name) {
                    if let Ok(mut part_tf) = transforms.get_mut(*entity) {
                        *part_tf = apply_part_override(*base_tf, *ov);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };
    use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{HandleKind, OwnedResource};
    use nvf_play::codemod_p2a::fnv_codemod::phase2d::{
        DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec,
    };
    use nvf_play::codemod_p2a::fnv_codemod::phase4b::{
        Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget,
    };
    use nvf_play::codemod_p2a::fnv_codemod::ScopeEvent;

    #[test]
    fn spawned_vehicle_is_discovered_by_vats_and_cleaned_up_on_despawn() {
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "veh-vats-e2e",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let veh_tok = HandleToken::new(88).unwrap();
        let wp_tok = HandleToken::new(89).unwrap();

        let p2d = Phase2dBridge::new();
        p2d.apply_actions(&[
            Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: VehicleSpec {
                        vehicle_key: "buggy".into(),
                        name: "Test Buggy".into(),
                        asset: "procedural:box".into(),
                        drive_kind: DriveKind::Wheeled,
                        mass: 900.0,
                        half_extents: [42.0, 84.0, 14.0],
                        com_offset: [0.0, 0.0, -8.0],
                        wheels: vec![],
                        seats: vec![],
                        trunk_capacity: None,
                        tuning: None,
                    },
                },
            },
            Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: veh_tok,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 180.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);

        let p4b = nvf_play::codemod_p4b::Phase4bBridge::new();
        p4b.execute(Phase4bCommand::RegisterVatsPart {
            owner: owner.clone(),
            token: wp_tok,
            target: VatsTarget::Vehicle(veh_tok),
            spec: VatsPartSpec {
                part_id: "engine".into(),
                display_name: "Engine Block".into(),
                bone_or_node: "Hood".into(),
                local_offset: [0.0, 0.0, 10.0],
                hit_radius: 20.0,
                hit_chance_mod: 0.0,
                damage_mult: 2.0,
                max_hp: 50.0,
                destructible: true,
            },
        })
        .unwrap();

        let mut app = App::new();
        app.insert_resource(p2d.clone());
        app.insert_resource(p4b.clone());
        app.init_resource::<nvf_play::phys::PhysState>();
        app.init_resource::<CodemodVehiclesRenderState>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.add_systems(Update, drive_vehicles);

        // 1. Run production `drive_vehicles` (NO manual bind_vehicle_ref or collider setup!).
        app.update();

        // 2. Run production VATS candidate discovery (`classic_targets_for` via `classic_vats_discover_objects`).
        let discovered = {
            let mut phys = app.world_mut().resource_mut::<nvf_play::phys::PhysState>();
            nvf_play::vats_mode::classic_vats_discover_objects(
                1000.0,
                [0.0, 1.0, 0.0],
                Some(&p4b),
                &mut phys,
                [0.0, 0.0, 112.0],
            )
        };
        assert_eq!(discovered.len(), 1, "spawned vehicle with custom weakpoint must be discovered by VATS");
        let ref_id = discovered[0];
        assert_ne!(ref_id, veh_tok.get() as u32, "synthetic FormId must be distinct from raw HandleToken");
        assert_eq!(p4b.vehicle_token_for_ref(ref_id), Some(veh_tok));
        assert!(p4b.bound_object_pose(ref_id).is_some());

        // 3. Despawn vehicle via Phase2dBridge + production `drive_vehicles` -> binding AND PhysWorld collider removed!
        p2d.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner,
            released: vec![(veh_tok, OwnedResource::new(HandleKind::Vehicle, 0))],
        })]);
        app.update();

        assert_eq!(p4b.vehicle_token_for_ref(ref_id), None, "despawned vehicle binding must be removed");
        assert_eq!(p4b.bound_object_pose(ref_id), None, "despawned vehicle pose must be removed");
        let removed_again = app
            .world_mut()
            .resource_mut::<nvf_play::phys::PhysState>()
            .world
            .remove_ref(ref_id);
        assert!(!removed_again, "despawned vehicle PhysWorld collider must already be removed");
    }
}
