//! Code Mods 0.3 Pillar 8 (`world-sim` / `world.sim`) engine adapter (`engine/nvforever`).
//!
//! Connects `nvf_play::codemod_p3h::Phase3hBridge` to:
//! - Deterministic off-screen A-Life simulation stepping (`step_simulation`)
//! - Live in-world materialization & dematerialization of streaming A-Life agents
//!   (caravans, patrol squads, convoy vehicles, creatures, economy nodes) grounded
//!   on exterior terrain via `PhysState::terrain_z`
//! - Real `RoomReverb` + `Sfx` + `SoundCover` spatial acoustic reverb/occlusion zone
//!   overrides with 100% exact vanilla `XCAS` restoration when leaving or unloading
//! - `events-v03` dispatch (`sim-agent-tick`, `sim-agent-materialized`, `sim-agent-dematerialized`)

use bevy::prelude::*;
use nvf_play::codemod_p3h::fnv_codemod::modifiers::OwnerScope;
use nvf_play::codemod_p3h::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p3h::fnv_codemod::phase3a::EventV03;
use nvf_play::codemod_p3h::fnv_codemod::phase3h::{SimAgentEventKind, SimAgentKind, SimAgentSpec};
use nvf_play::codemod_p3h::{Phase3hBridge, Phase3hEngineOp};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::reverb::RoomReverb;
use nvf_play::script::ScriptState;
use nvf_play::sfx::Sfx;
use nvf_play::sim::SimState;
use nvf_play::sound_cover::SoundCover;
use nvf_play::Location;
use std::collections::BTreeMap;

/// Marker component for materialized Code Mods 0.3 A-Life agent root entities.
#[derive(Component)]
pub struct CodemodSimAgentRoot;

#[derive(Resource, Default)]
struct WorldSimVisualState {
    materialized: BTreeMap<(OwnerScope, HandleToken), Entity>,
    reverb_override_active: bool,
}

/// Plugin driving Code Mods 0.3 Pillar 8 (`world-sim`) in `engine/nvforever`.
pub struct CodemodWorldSimPlugin;

impl Plugin for CodemodWorldSimPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldSimVisualState>().add_systems(
            Update,
            (
                step_and_apply_world_sim_system,
                evaluate_reverb_zones_system,
                dispatch_world_sim_events_system,
            )
                .chain(),
        );
    }
}

fn ground_bevy_pos(pos: [f32; 3], phys: Option<&PhysState>, is_exterior: bool) -> Vec3 {
    let gz = if is_exterior {
        phys.and_then(|p| p.terrain_z(pos[0], pos[1]))
            .unwrap_or(pos[2])
    } else {
        pos[2]
    };
    nvf_play::space::to_bevy([pos[0], pos[1], gz])
}

/// Spawn a crisp, recognizable composite 3D visual for a materialized A-Life agent.
fn spawn_materialized_agent_visual(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    spec: &SimAgentSpec,
    bevy_pos: Vec3,
    yaw: f32,
) -> Entity {
    let root = commands
        .spawn((
            CodemodSimAgentRoot,
            Transform::from_translation(bevy_pos).with_rotation(Quat::from_rotation_y(-yaw)),
            Visibility::default(),
        ))
        .id();

    match spec.kind {
        SimAgentKind::Caravan => {
            // Procedural merchant supply wagon: wooden bed, arched canvas canopy,
            // 4 iron-rimmed wheels, cargo crates, red banner mast, and warm lantern.
            let wood = materials.add(StandardMaterial {
                base_color: Color::srgb(0.36, 0.22, 0.12),
                perceptual_roughness: 0.85,
                ..default()
            });
            let canvas = materials.add(StandardMaterial {
                base_color: Color::srgb(0.84, 0.77, 0.64),
                perceptual_roughness: 0.9,
                ..default()
            });
            let crimson = materials.add(StandardMaterial {
                base_color: Color::srgb(0.76, 0.14, 0.12),
                emissive: LinearRgba::new(0.28, 0.04, 0.03, 1.0),
                perceptual_roughness: 0.55,
                ..default()
            });
            let iron = materials.add(StandardMaterial {
                base_color: Color::srgb(0.18, 0.18, 0.20),
                metallic: 0.7,
                perceptual_roughness: 0.45,
                ..default()
            });
            let lantern = materials.add(StandardMaterial {
                base_color: Color::srgb(1.0, 0.85, 0.42),
                emissive: LinearRgba::new(3.5, 2.2, 0.65, 1.0),
                ..default()
            });

            commands.entity(root).with_children(|parent| {
                // Wagon bed (length along -Z/+Z, width along X, height along Y)
                parent.spawn((
                    Mesh3d(meshes.add(Cuboid::new(112.0, 26.0, 196.0))),
                    MeshMaterial3d(wood.clone()),
                    Transform::from_xyz(0.0, 44.0, 0.0),
                ));
                // Arched canvas canopy
                parent.spawn((
                    Mesh3d(meshes.add(Cylinder::new(56.0, 186.0))),
                    MeshMaterial3d(canvas),
                    Transform::from_xyz(0.0, 82.0, 0.0)
                        .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                ));
                // 4 wheels
                let wheel_mesh = meshes.add(Cylinder::new(28.0, 12.0));
                for (wx, wz) in [
                    (-60.0, -68.0),
                    (60.0, -68.0),
                    (-60.0, 68.0),
                    (60.0, 68.0),
                ] {
                    parent.spawn((
                        Mesh3d(wheel_mesh.clone()),
                        MeshMaterial3d(iron.clone()),
                        Transform::from_xyz(wx, 28.0, wz)
                            .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
                    ));
                }
                // Front supply crate (forward is -Z for Quat::from_rotation_y(-yaw))
                parent.spawn((
                    Mesh3d(meshes.add(Cuboid::new(42.0, 34.0, 38.0))),
                    MeshMaterial3d(wood.clone()),
                    Transform::from_xyz(0.0, 74.0, -108.0),
                ));
                // Tall merchant banner mast + pennant at rear (+Z)
                parent.spawn((
                    Mesh3d(meshes.add(Cylinder::new(3.0, 150.0))),
                    MeshMaterial3d(wood),
                    Transform::from_xyz(48.0, 130.0, 82.0),
                ));
                parent.spawn((
                    Mesh3d(meshes.add(Cuboid::new(4.0, 46.0, 74.0))),
                    MeshMaterial3d(crimson),
                    Transform::from_xyz(48.0, 182.0, 45.0),
                ));
                // Warm hanging lantern + soft point light at front (-Z)
                parent.spawn((
                    Mesh3d(meshes.add(Sphere::new(9.5))),
                    MeshMaterial3d(lantern),
                    Transform::from_xyz(-46.0, 102.0, -96.0),
                ));
                parent.spawn((
                    PointLight {
                        color: Color::srgb(1.0, 0.78, 0.42),
                        intensity: 24_000.0,
                        range: 420.0,
                        shadow_maps_enabled: false,
                        ..default()
                    },
                    Transform::from_xyz(-46.0, 112.0, -102.0),
                ));
            });
        }
        SimAgentKind::Vehicle => {
            let hull = materials.add(StandardMaterial {
                base_color: Color::srgb(0.28, 0.34, 0.25),
                metallic: 0.55,
                perceptual_roughness: 0.45,
                ..default()
            });
            let tire = materials.add(StandardMaterial {
                base_color: Color::srgb(0.12, 0.12, 0.14),
                perceptual_roughness: 0.85,
                ..default()
            });
            let lamp = materials.add(StandardMaterial {
                base_color: Color::srgb(1.0, 0.92, 0.65),
                emissive: LinearRgba::new(3.0, 2.4, 1.0, 1.0),
                ..default()
            });
            commands.entity(root).with_children(|parent| {
                parent.spawn((
                    Mesh3d(meshes.add(Cuboid::new(118.0, 42.0, 220.0))),
                    MeshMaterial3d(hull.clone()),
                    Transform::from_xyz(0.0, 46.0, 0.0),
                ));
                parent.spawn((
                    Mesh3d(meshes.add(Cuboid::new(100.0, 38.0, 92.0))),
                    MeshMaterial3d(hull),
                    Transform::from_xyz(0.0, 84.0, -22.0),
                ));
                let wheel = meshes.add(Cylinder::new(26.0, 18.0));
                for (wx, wz) in [
                    (-64.0, -72.0),
                    (64.0, -72.0),
                    (-64.0, 72.0),
                    (64.0, 72.0),
                ] {
                    parent.spawn((
                        Mesh3d(wheel.clone()),
                        MeshMaterial3d(tire.clone()),
                        Transform::from_xyz(wx, 26.0, wz)
                            .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
                    ));
                }
                for hx in [-38.0, 38.0] {
                    parent.spawn((
                        Mesh3d(meshes.add(Sphere::new(8.0))),
                        MeshMaterial3d(lamp.clone()),
                        Transform::from_xyz(hx, 52.0, -112.0),
                    ));
                }
            });
        }
        SimAgentKind::Squad | SimAgentKind::Creature | SimAgentKind::EconomyNode => {
            let (body_col, accent_col) = match spec.kind {
                SimAgentKind::Squad => (
                    Color::srgb(0.32, 0.36, 0.24),
                    Color::srgb(0.85, 0.65, 0.22),
                ),
                SimAgentKind::Creature => (
                    Color::srgb(0.46, 0.33, 0.24),
                    Color::srgb(0.72, 0.56, 0.40),
                ),
                SimAgentKind::EconomyNode => (
                    Color::srgb(0.30, 0.42, 0.48),
                    Color::srgb(0.25, 0.85, 0.78),
                ),
                _ => unreachable!(),
            };
            let body = materials.add(StandardMaterial {
                base_color: body_col,
                perceptual_roughness: 0.7,
                ..default()
            });
            let accent = materials.add(StandardMaterial {
                base_color: accent_col,
                emissive: LinearRgba::from(accent_col) * 1.5,
                ..default()
            });
            commands.entity(root).with_children(|parent| {
                parent.spawn((
                    Mesh3d(meshes.add(Capsule3d::new(22.0, 68.0))),
                    MeshMaterial3d(body),
                    Transform::from_xyz(0.0, 56.0, 0.0),
                ));
                parent.spawn((
                    Mesh3d(meshes.add(Sphere::new(11.0))),
                    MeshMaterial3d(accent),
                    Transform::from_xyz(0.0, 118.0, 0.0),
                ));
            });
        }
    }

    root
}

#[allow(clippy::too_many_arguments)]
fn step_and_apply_world_sim_system(
    mut commands: Commands,
    time: Res<Time>,
    bridge: Option<Res<Phase3hBridge>>,
    player: Option<Res<Player>>,
    location: Option<Res<Location>>,
    phys: Option<Res<PhysState>>,
    mut state: ResMut<WorldSimVisualState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut transforms: Query<&mut Transform, With<CodemodSimAgentRoot>>,
) {
    let Some(bridge) = bridge else { return };
    let is_exterior = location.as_deref().is_none_or(|l| l.interior.is_none());

    if bridge.has_agents() {
        if let (Some(player), Some(location)) = (player.as_deref(), location.as_deref()) {
            bridge.step_simulation(
                time.delta_secs(),
                location.world,
                player.feet,
                location.interior.is_some(),
            );
        }
    }

    for op in bridge.drain_engine_ops() {
        match op {
            Phase3hEngineOp::MaterializeAgent {
                owner,
                token,
                spec,
                pos,
                yaw,
            } => {
                if let Some(old) = state.materialized.remove(&(owner.clone(), token)) {
                    commands.entity(old).try_despawn();
                }
                let bevy_pos = ground_bevy_pos(pos, phys.as_deref(), is_exterior);
                let entity = spawn_materialized_agent_visual(
                    &mut commands,
                    &mut meshes,
                    &mut materials,
                    &spec,
                    bevy_pos,
                    yaw,
                );
                state.materialized.insert((owner, token), entity);
            }
            Phase3hEngineOp::UpdateMaterializedAgent {
                owner,
                token,
                pos,
                yaw,
            } => {
                if let Some(&entity) = state.materialized.get(&(owner, token)) {
                    if let Ok(mut tf) = transforms.get_mut(entity) {
                        tf.translation = ground_bevy_pos(pos, phys.as_deref(), is_exterior);
                        tf.rotation = Quat::from_rotation_y(-yaw);
                    }
                }
            }
            Phase3hEngineOp::DematerializeAgent { owner, token } => {
                if let Some(entity) = state.materialized.remove(&(owner, token)) {
                    commands.entity(entity).try_despawn();
                }
            }
            Phase3hEngineOp::RetireOwner { owner } => {
                let to_remove: Vec<(OwnerScope, HandleToken)> = state
                    .materialized
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for key in to_remove {
                    if let Some(entity) = state.materialized.remove(&key) {
                        commands.entity(entity).try_despawn();
                    }
                }
            }
        }
    }
}

fn evaluate_reverb_zones_system(
    bridge: Option<Res<Phase3hBridge>>,
    player: Option<Res<Player>>,
    location: Option<Res<Location>>,
    (mut room, mut sfx): (Option<ResMut<RoomReverb>>, Option<ResMut<Sfx>>),
    mut cover: Option<ResMut<SoundCover>>,
    mut state: ResMut<WorldSimVisualState>,
    time: Res<Time<Real>>,
) {
    let Some(bridge) = bridge else { return };
    let (Some(player), Some(location)) = (player.as_deref(), location.as_deref()) else {
        return;
    };
    let world_id = location.world;
    let cell_id = location.interior;
    let listener_pos = player.eye();

    // Publish current vanilla acoustic-space preset so `world-sim.preset-at` has fallback data.
    if let Some(ref room) = room {
        bridge.publish_vanilla_preset(world_id, cell_id, room.vanilla_preset);
    }

    // Apply listener-attached reverb override (`set-listener-override`) independently of spatial zones.
    if let (Some(ref mut room), Some(ref mut sfx)) = (room.as_deref_mut(), sfx.as_deref_mut()) {
        let (target, clear_fade_ms) = bridge.active_listener_override_and_clear_fade();
        let target_preset = target.map(|(preset_params, fade_ms)| {
            (
                *nvf_play::codemod_audio_live::params_to_preset(preset_params),
                fade_ms,
            )
        });
        room.sync_listener_override(sfx, target_preset, clear_fade_ms, time.delta_secs());
    }

    let active = if bridge.has_reverb_zones() {
        bridge.evaluate_reverb(world_id, cell_id, listener_pos)
    } else {
        None
    };

    match active {
        Some(info) => {
            state.reverb_override_active = true;
            if let (Some(ref mut room), Some(ref mut sfx)) = (room.as_deref_mut(), sfx.as_deref_mut())
            {
                let preset = bridge.resolve_active_reverb_preset(&info);
                room.set_mod_override(sfx, preset, info.wet_scale * info.blend_factor);
            }
            if let Some(ref mut cover) = cover {
                cover.mod_occlusion_boost = (info.occlusion_boost * info.blend_factor).clamp(0.0, 1.0);
            }
        }
        None => {
            if state.reverb_override_active {
                state.reverb_override_active = false;
                if let (Some(ref mut room), Some(ref mut sfx)) =
                    (room.as_deref_mut(), sfx.as_deref_mut())
                {
                    room.clear_mod_override(sfx);
                }
                if let Some(ref mut cover) = cover {
                    cover.mod_occlusion_boost = 0.0;
                }
            }
        }
    }
}

fn dispatch_world_sim_events_system(
    bridge: Option<Res<Phase3hBridge>>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
) {
    let Some(bridge) = bridge else { return };
    let events = bridge.drain_pending_events();
    if events.is_empty() {
        return;
    }
    let (Some(ref mut script), Some(ref mut sim)) = (script.as_deref_mut(), sim.as_deref_mut())
    else {
        return;
    };
    let Some(rt) = script.rt.as_mut() else {
        return;
    };
    for ev in events {
        let wrapped = match ev.event_kind {
            SimAgentEventKind::Tick => EventV03::SimAgentTick(ev),
            SimAgentEventKind::Materialized => EventV03::SimAgentMaterialized(ev),
            SimAgentEventKind::Dematerialized => EventV03::SimAgentDematerialized(ev),
        };
        nvf_play::codemods::dispatch_event_v03(rt, sim, wrapped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::audio_decide::{DecideCtx, SoundInfo, decide, next_sound_id};
    use nvf_play::codemod_p3h::fnv_codemod::{RetireReason, ScopeEvent};
    use nvf_play::codemod_p3h::fnv_codemod::modifiers::{
        InstanceGeneration, SessionEpoch, TierKind,
    };
    use nvf_play::codemod_p3h::fnv_codemod::phase3h::{
        Phase3hAction, Phase3hCommand, Phase3hHost, ReverbPresetParams,
    };
    use nvf_play::reverb::{RoomSend, preset};
    use std::time::Duration;

    #[test]
    fn listener_override_ramp_reaches_new_sound_decisions_on_scheduled_updates() {
        let mut app = App::new();
        let bridge = Phase3hBridge::new();
        app.insert_resource(bridge.clone())
            .insert_resource(Time::<()>::default())
            .insert_resource(Time::<Real>::default())
            .insert_resource(Assets::<Mesh>::default())
            .insert_resource(Assets::<StandardMaterial>::default())
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 64.0,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            })
            .insert_resource(Location { world: 1, interior: Some(2) })
            .insert_resource(RoomReverb::default())
            .insert_resource(Sfx::new(Default::default()))
            .add_plugins(CodemodWorldSimPlugin);
        app.world_mut().resource_mut::<RoomReverb>().vanilla_preset =
            Some(preset(Some("Stone Corridor")).unwrap());

        let owner = OwnerScope::new(SessionEpoch(1), "audio-mod", InstanceGeneration(1), TierKind::Gameplay);
        let set_override = |preset, fade_ms| {
            bridge.apply_actions(&[Phase3hAction::Command {
                owner: owner.clone(),
                command: Phase3hCommand::SetListenerOverride { preset, fade_ms },
            }]);
        };
        let advance_and_decide = |app: &mut App, elapsed_ms| -> Option<RoomSend> {
            let world = app.world_mut();
            world.resource_mut::<Time<Real>>().advance_by(Duration::from_millis(elapsed_ms));
            world.run_schedule(Update);
            let sfx = world.resource::<Sfx>();
            decide(
                &SoundInfo {
                    id: next_sound_id(),
                    form: None,
                    path: "sound\\fx\\test.wav".into(),
                    category: "other".into(),
                    source: None,
                    position: Some([0.0; 3]),
                    looping: false,
                    reverb_control: 0,
                    min_distance: 0.0,
                    max_distance: 100.0,
                    distance_gain: 1.0,
                },
                &DecideCtx {
                    room_preset: sfx.room_reverb.clone(),
                    room_wet_scale: sfx.room_reverb_wet_scale,
                    reverb_enabled: true,
                    voice_reverb_enabled: true,
                    occlusion_muffle: 0.0,
                    is_voice: false,
                    is_placed: true,
                    skip_reverb: false,
                    initial_decision: None,
                    category_rules: None,
                },
            )
            .reverb
        };

        set_override(Some(ReverbPresetParams::default()), 500);
        assert!(advance_and_decide(&mut app, 0).is_none());
        let halfway = advance_and_decide(&mut app, 250).unwrap();
        assert_eq!(halfway.preset.name, "Custom");
        assert_eq!(halfway.send, 0.5);
        assert_eq!(advance_and_decide(&mut app, 250).unwrap().send, 1.0);

        set_override(None, 500);
        assert_eq!(advance_and_decide(&mut app, 0).unwrap().send, 1.0);
        let fading_out = advance_and_decide(&mut app, 250).unwrap();
        assert_eq!(fading_out.preset.name, "Custom");
        assert_eq!(fading_out.send, 0.5);
        let restored = advance_and_decide(&mut app, 250).unwrap();
        assert_eq!(restored.preset.name, "Stone Corridor");
        assert_eq!(restored.send, 1.0);
        set_override(Some(ReverbPresetParams::default()), 500);
        assert_eq!(advance_and_decide(&mut app, 250).unwrap().send, 0.5);
        set_override(None, 500);
        assert_eq!(advance_and_decide(&mut app, 0).unwrap().send, 0.5);
        // An unrelated visual retirement or clear must not shorten the gameplay owner's ramp.
        let visual = owner.with_tier(TierKind::Visual);
        bridge.apply_actions(&[
            Phase3hAction::Command {
                owner: visual.clone(),
                command: Phase3hCommand::SetListenerOverride { preset: None, fade_ms: 0 },
            },
            Phase3hAction::Scope(ScopeEvent::OwnerRetired {
                owner: visual,
                reason: RetireReason::VisualFault,
                targets: vec![],
                released: vec![],
            }),
        ]);
        let partial = advance_and_decide(&mut app, 250).unwrap();
        assert_eq!(partial.preset.name, "Custom");
        assert_eq!(partial.send, 0.25);
        assert_eq!(advance_and_decide(&mut app, 250).unwrap().preset.name, "Stone Corridor");
        assert!(app.world().resource::<RoomReverb>().listener_override.is_none());
    }
}
