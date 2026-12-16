use super::*;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{CascadesVisibleEntities, VisibleMeshEntities};
use bevy::ecs::system::RunSystemOnce;
use bevy::light::cascade::{Cascade, Cascades};

#[test]
fn precomputed_outline_edges_match_direct_edge_overlap_checks() {
    let poly = hull([
        Vec2::new(-10.0, -5.0),
        Vec2::new(12.0, -3.0),
        Vec2::new(8.0, 9.0),
        Vec2::new(-7.0, 11.0),
        Vec2::new(0.0, 2.0),
    ]);
    let edges = outline_edges(&poly);
    let direct = |outline: &[Vec2], centre: Vec2, reach: Vec2| -> bool {
        (0..outline.len()).all(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            let n = (-(b - a).perp()).normalize_or_zero();
            n.dot(centre - a) - n.abs().dot(reach) <= 0.0
        })
    };
    for ix in -20..=20 {
        for iy in -20..=20 {
            let c = Vec2::new(ix as f32 * 0.9, iy as f32 * 0.9);
            for r in [Vec2::ZERO, Vec2::new(1.5, 0.7), Vec2::splat(4.0)] {
                assert_eq!(overlaps_edges(&edges, c, r), direct(&poly, c, r), "c={c:?} r={r:?}");
            }
        }
    }
}

#[test]
fn sun_casters_over_slice_skips_shared_mirror_and_held_cascades() {
    let mut world = World::new();
    let main_cam = world.spawn((GlobalTransform::IDENTITY, Projection::Perspective(PerspectiveProjection::default()))).id();
    let mirror_cam = world.spawn((GlobalTransform::IDENTITY, Projection::Perspective(PerspectiveProjection::default()))).id();
    // Caster far outside the view frustum so slice culling drops it whenever the cascade runs.
    let far_caster = world.spawn((
        Aabb::from_min_max(Vec3::splat(-1.0), Vec3::splat(1.0)),
        GlobalTransform::from_xyz(50_000.0, 50_000.0, 0.0),
    )).id();

    let mut visible = CascadesVisibleEntities::default();
    visible.entities.insert(main_cam, vec![
        VisibleMeshEntities { entities: vec![far_caster] },
        VisibleMeshEntities { entities: vec![far_caster] },
    ]);
    visible.entities.insert(mirror_cam, vec![
        VisibleMeshEntities { entities: vec![far_caster] },
        VisibleMeshEntities { entities: vec![far_caster] },
    ]);
    let mut cascades = Cascades::default();
    let dummy_cascade = || Cascade {
        world_from_cascade: Mat4::IDENTITY,
        clip_from_cascade: Mat4::IDENTITY,
        clip_from_world: Mat4::IDENTITY,
        texel_size: 1.0,
    };
    cascades.cascades.insert(main_cam, vec![dummy_cascade(), dummy_cascade()]);
    cascades.cascades.insert(mirror_cam, vec![dummy_cascade(), dummy_cascade()]);
    let config = CascadeShadowConfig { bounds: vec![100.0, 400.0], overlap_proportion: 0.2, minimum_distance: 5.0 };
    let sun = world.spawn((Sun, visible, cascades, config, GlobalTransform::IDENTITY)).id();

    world.insert_resource(crate::shadow_rate::MirrorShadowShare(Some((main_cam, mirror_cam))));
    // Hold cascade 1, leave cascade 0 active.
    world.insert_resource(bevy::pbr::HoldDirectionalShadowMaps(1u32 << 1));

    world.run_system_once(sun_casters_over_slice).unwrap();

    let vis = world.get::<CascadesVisibleEntities>(sun).unwrap();
    // Main camera cascade 0 ran and culled the far caster; cascade 1 was held and untouched.
    assert!(vis.entities[&main_cam][0].entities.is_empty(), "active cascade 0 must cull far caster");
    assert_eq!(vis.entities[&main_cam][1].entities, vec![far_caster], "held cascade 1 must be skipped");
    // Shared mirror camera was skipped entirely.
    assert_eq!(vis.entities[&mirror_cam][0].entities, vec![far_caster], "shared mirror view must be skipped");
    assert_eq!(vis.entities[&mirror_cam][1].entities, vec![far_caster]);
}

#[test]
fn sun_caster_projection_cache_matches_direct_projection_order_and_updates_when_moved() {
    let mut world = World::new();
    let main_proj = Projection::Perspective(PerspectiveProjection { fov: 70f32.to_radians(), aspect_ratio: 16.0 / 9.0, near: 5.0, far: 10_000.0, ..default() });
    let scope_proj = Projection::Perspective(PerspectiveProjection { fov: 20f32.to_radians(), aspect_ratio: 16.0 / 9.0, near: 5.0, far: 10_000.0, ..default() });
    let main_gt = GlobalTransform::from(Transform::from_xyz(10.0, 20.0, 30.0).looking_at(Vec3::new(10.0, 15.0, -100.0), Vec3::Y));
    let scope_gt = GlobalTransform::from(Transform::from_xyz(10.0, 20.0, 30.0).looking_at(Vec3::new(35.0, 15.0, -120.0), Vec3::Y));
    let main_cam = world.spawn((main_gt, main_proj.clone())).id();
    let scope_cam = world.spawn((scope_gt, scope_proj.clone())).id();

    let sun_gt = GlobalTransform::from(Transform::IDENTITY.looking_at(Vec3::new(-0.4, -0.8, -0.3), Vec3::Y));
    let light_from_world = Mat3::from_quat(sun_gt.rotation()).transpose();
    let (lx, ly) = (light_from_world.row(0), light_from_world.row(1));

    let missing_bounds = world.spawn_empty().id();
    let caster_specs = [
        (Vec3::new(10.0, 18.0, -10.0), Vec3::splat(4.0), Quat::from_rotation_y(0.3)),
        (Vec3::new(10.0, 18.0, -250.0), Vec3::new(12.0, 6.0, 8.0), Quat::from_rotation_x(0.5)),
        (Vec3::new(140.0, 18.0, -250.0), Vec3::splat(6.0), Quat::from_rotation_z(0.7)),
        (Vec3::new(-300.0, 18.0, -600.0), Vec3::splat(25.0), Quat::IDENTITY),
        (Vec3::new(5_000.0, 2_000.0, -50.0), Vec3::splat(3.0), Quat::IDENTITY),
    ];
    let mut all_casters: Vec<Entity> = caster_specs
        .iter()
        .map(|&(pos, half, rot)| {
            world.spawn((
                Aabb::from_min_max(-half, half),
                GlobalTransform::from(Transform::from_translation(pos).with_rotation(rot)),
            )).id()
        })
        .collect();
    // Place missing-bounds entity in the middle to verify exact admission & ordering.
    all_casters.insert(2, missing_bounds);

    let config = CascadeShadowConfig { bounds: vec![80.0, 350.0, 900.0], overlap_proportion: 0.2, minimum_distance: 5.0 };
    let texel_sizes = [0.25_f32, 1.0, 3.5];
    let make_cascades = || {
        texel_sizes
            .iter()
            .map(|&texel_size| Cascade {
                world_from_cascade: Mat4::IDENTITY,
                clip_from_cascade: Mat4::IDENTITY,
                clip_from_world: Mat4::IDENTITY,
                texel_size,
            })
            .collect::<Vec<_>>()
    };

    let mut visible = CascadesVisibleEntities::default();
    for cam in [main_cam, scope_cam] {
        visible.entities.insert(
            cam,
            (0..3).map(|_| VisibleMeshEntities { entities: all_casters.clone() }).collect(),
        );
    }
    let mut cascades = Cascades::default();
    cascades.cascades.insert(main_cam, make_cascades());
    cascades.cascades.insert(scope_cam, make_cascades());
    let sun = world.spawn((Sun, visible, cascades, config.clone(), sun_gt)).id();

    let expected_for = |w: &World, cam_gt: GlobalTransform, proj: &Projection, near: f32, far: f32, texel_size: f32| -> Vec<Entity> {
        let outline = hull(proj.get_frustum_corners(-near, -far).map(|p| {
            let wp = Vec3::from(cam_gt.affine().transform_point3a(p));
            Vec2::new(lx.dot(wp), ly.dot(wp))
        }));
        let edges = outline_edges(&outline);
        let margin = SLICE_MARGIN_TEXELS * texel_size;
        all_casters
            .iter()
            .copied()
            .filter(|&e| {
                let (Some(aabb), Some(gt)) = (w.get::<Aabb>(e), w.get::<GlobalTransform>(e)) else {
                    return true;
                };
                let (centre, base_reach) = project_caster_bounds(aabb, gt, lx, ly);
                overlaps_edges(&edges, centre, base_reach + Vec2::splat(margin))
            })
            .collect()
    };

    let mut schedule = Schedule::default();
    schedule.add_systems(sun_casters_over_slice);
    schedule.run(&mut world);

    let near_bounds: Vec<(f32, f32)> = std::iter::once(config.minimum_distance)
        .chain(config.bounds.iter().map(|b| b * (1.0 - config.overlap_proportion)))
        .zip(config.bounds.iter().copied())
        .collect();
    for (cam, cam_gt, proj) in [(main_cam, main_gt, &main_proj), (scope_cam, scope_gt, &scope_proj)] {
        let actual_lists = &world.get::<CascadesVisibleEntities>(sun).unwrap().entities[&cam];
        for (idx, (&(near, far), &texel_size)) in near_bounds.iter().zip(&texel_sizes).enumerate() {
            let expected = expected_for(&world, cam_gt, proj, near, far, texel_size);
            assert_eq!(actual_lists[idx].entities, expected, "cam={cam:?} cascade={idx}");
            assert!(actual_lists[idx].entities.contains(&missing_bounds), "missing-bounds caster must remain admitted");
        }
    }

    // Move the first caster far outside the frustum and re-run the same schedule instance
    // (preserving `Local` cache allocation) to confirm per-invocation invalidation.
    let moved = all_casters[0];
    *world.get_mut::<GlobalTransform>(moved).unwrap() = GlobalTransform::from_xyz(80_000.0, 80_000.0, 0.0);
    {
        let mut vis = world.get_mut::<CascadesVisibleEntities>(sun).unwrap();
        for lists in vis.entities.values_mut() {
            for list in lists.iter_mut() {
                list.entities = all_casters.clone();
            }
        }
    }
    schedule.run(&mut world);
    for (cam, cam_gt, proj) in [(main_cam, main_gt, &main_proj), (scope_cam, scope_gt, &scope_proj)] {
        let actual_lists = &world.get::<CascadesVisibleEntities>(sun).unwrap().entities[&cam];
        for (idx, (&(near, far), &texel_size)) in near_bounds.iter().zip(&texel_sizes).enumerate() {
            let expected = expected_for(&world, cam_gt, proj, near, far, texel_size);
            assert_eq!(actual_lists[idx].entities, expected, "after move cam={cam:?} cascade={idx}");
            assert!(!actual_lists[idx].entities.contains(&moved), "moved caster must not be served from stale cache");
        }
    }
}

#[test]
fn prepare_sun_slice_hulls_culls_inline_without_marking_out_of_slice_visible() {
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    let mut world = World::new();
    world.init_resource::<bevy::light::NvfDirLightSliceHulls>();
    let cam_proj = Projection::Perspective(PerspectiveProjection {
        fov: 70f32.to_radians(),
        aspect_ratio: 16.0 / 9.0,
        near: 5.0,
        far: 10_000.0,
        ..default()
    });
    let cam_gt = GlobalTransform::IDENTITY;
    let main_cam = world.spawn((cam_gt, cam_proj)).id();
    let mirror_cam = world.spawn((cam_gt, Projection::Perspective(PerspectiveProjection::default()))).id();

    // Both casters lie inside the wide ortho cascade frustum, but only `inside_caster`
    // overlaps the camera's frustum slice hull.
    let inside_caster = world.spawn((
        Mesh3d(Handle::default()),
        Aabb::from_min_max(Vec3::splat(-4.0), Vec3::splat(4.0)),
        GlobalTransform::from_xyz(0.0, 0.0, -40.0),
        InheritedVisibility::VISIBLE,
        ViewVisibility::HIDDEN,
    )).id();
    let outside_caster = world.spawn((
        Mesh3d(Handle::default()),
        Aabb::from_min_max(Vec3::splat(-4.0), Vec3::splat(4.0)),
        GlobalTransform::from_xyz(5_000.0, 5_000.0, -40.0),
        InheritedVisibility::VISIBLE,
        ViewVisibility::HIDDEN,
    )).id();

    let partial_caster = world.spawn((
        Mesh3d(Handle::default()),
        Aabb::from_min_max(Vec3::new(-24.0, -4.0, -4.0), Vec3::new(24.0, 4.0, 4.0)),
        GlobalTransform::from_xyz(140.0, 0.0, -40.0),
        InheritedVisibility::VISIBLE,
        ViewVisibility::HIDDEN,
    )).id();
    let vanished = world.spawn_empty().id();
    world.despawn(vanished);

    let clip = bevy::math::proj::orthographic(-20_000.0, 20_000.0, -20_000.0, 20_000.0, -20_000.0, 20_000.0);
    let frustum = bevy::camera::primitives::Frustum(bevy::shape::ViewFrustum::from_clip_from_world(&clip));
    let cascade = Cascade {
        world_from_cascade: Mat4::IDENTITY,
        clip_from_cascade: clip,
        clip_from_world: clip,
        texel_size: 1.0,
    };
    let mut cascades = Cascades::default();
    cascades.cascades.insert(main_cam, vec![cascade.clone(), cascade.clone()]);
    cascades.cascades.insert(mirror_cam, vec![cascade.clone(), cascade.clone()]);
    let mut frusta = bevy::camera::primitives::CascadesFrusta::default();
    frusta.frusta.insert(main_cam, vec![frustum, frustum]);
    frusta.frusta.insert(mirror_cam, vec![frustum, frustum]);
    let mut visible = CascadesVisibleEntities::default();
    visible.entities.insert(main_cam, vec![
        VisibleMeshEntities::default(),
        VisibleMeshEntities { entities: vec![outside_caster, vanished] },
    ]);
    visible.entities.insert(mirror_cam, vec![
        VisibleMeshEntities { entities: vec![outside_caster] },
        VisibleMeshEntities { entities: vec![outside_caster] },
    ]);

    let light_vis = ViewVisibility::VISIBLE;
    let config = CascadeShadowConfig { bounds: vec![100.0, 400.0], overlap_proportion: 0.2, minimum_distance: 5.0 };
    let sun = world.spawn((
        Sun,
        DirectionalLight { shadow_maps_enabled: true, ..default() },
        frusta,
        visible,
        cascades,
        config,
        GlobalTransform::IDENTITY,
        light_vis,
    )).id();

    world.insert_resource(crate::shadow_rate::MirrorShadowShare(Some((main_cam, mirror_cam))));
    let mut skip = bevy::light::NvfSkipDirLightShadowView { held_mask: 1u32 << 1, ..default() };
    skip.push_view(mirror_cam);
    world.insert_resource(skip);
    world.insert_resource(bevy::pbr::HoldDirectionalShadowMaps(1u32 << 1));

    world.run_system_once(prepare_sun_slice_hulls).unwrap();
    let hulls = world.resource::<bevy::light::NvfDirLightSliceHulls>();
    assert_eq!(hulls.entries.len(), 1, "shared mirror view must not build slice hulls");
    assert!(hulls.entries[0].2[0].is_some(), "active cascade 0 must have a slice hull");
    assert!(hulls.entries[0].2[1].is_none(), "held cascade 1 must not have a slice hull");

    world.run_system_once(bevy::light::check_dir_light_mesh_visibility).unwrap();
    let vis = world.get::<CascadesVisibleEntities>(sun).unwrap();
    let mut active = [inside_caster, partial_caster];
    active.sort_unstable();
    assert_eq!(vis.entities[&main_cam][0].entities, active, "inline hull keeps fully and partially intersecting casters");
    assert_eq!(vis.entities[&main_cam][1].entities, vec![outside_caster], "held cascade retires the despawned caster");
    assert!(world.get::<ViewVisibility>(inside_caster).unwrap().get(), "in-slice caster marked visible");
    // Held cascade 1 retains `outside_caster` in `held_defer`; re-verify with held_mask=0 that
    // an out-of-slice caster is NEVER marked ViewVisibility::VISIBLE.
    world.resource_mut::<bevy::light::NvfSkipDirLightShadowView>().held_mask = 0;
    world.resource_mut::<bevy::pbr::HoldDirectionalShadowMaps>().0 = 0;
    *world.get_mut::<ViewVisibility>(inside_caster).unwrap() = ViewVisibility::HIDDEN;
    *world.get_mut::<ViewVisibility>(outside_caster).unwrap() = ViewVisibility::HIDDEN;
    world.run_system_once(prepare_sun_slice_hulls).unwrap();
    world.run_system_once(bevy::light::check_dir_light_mesh_visibility).unwrap();
    assert!(world.get::<ViewVisibility>(inside_caster).unwrap().get());
    assert!(!world.get::<ViewVisibility>(outside_caster).unwrap().get(), "out-of-slice caster must stay HIDDEN");

    // `sun_casters_over_slice` must be a fast no-op for pre-culled cascades.
    world.run_system_once(sun_casters_over_slice).unwrap();
    let vis = world.get::<CascadesVisibleEntities>(sun).unwrap();
    assert_eq!(vis.entities[&main_cam][0].entities, active);
    assert_eq!(vis.entities[&main_cam][1].entities, active);
}

#[test]
fn sun_casters_over_slice_restricts_grass_chunks_to_cascade_zero() {
    let mut world = World::new();
    let main_cam = world.spawn((GlobalTransform::IDENTITY, Projection::Perspective(PerspectiveProjection::default()))).id();
    // Place both a grass chunk and a normal prop right in front of the camera (z = -50),
    // inside both cascade 0 and cascade 1.
    let grass_caster = world.spawn((
        Aabb::from_min_max(Vec3::splat(-5.0), Vec3::splat(5.0)),
        GlobalTransform::from_xyz(0.0, 0.0, -50.0),
        crate::grass::GrassChunk::test_stub(),
    )).id();
    let rock_caster = world.spawn((
        Aabb::from_min_max(Vec3::splat(-5.0), Vec3::splat(5.0)),
        GlobalTransform::from_xyz(0.0, 0.0, -50.0),
    )).id();

    let mut visible = CascadesVisibleEntities::default();
    visible.entities.insert(main_cam, vec![
        VisibleMeshEntities { entities: vec![grass_caster, rock_caster] },
        VisibleMeshEntities { entities: vec![grass_caster, rock_caster] },
    ]);
    let mut cascades = Cascades::default();
    let dummy_cascade = || Cascade {
        world_from_cascade: Mat4::IDENTITY,
        clip_from_cascade: Mat4::IDENTITY,
        clip_from_world: Mat4::IDENTITY,
        texel_size: 1.0,
    };
    cascades.cascades.insert(main_cam, vec![dummy_cascade(), dummy_cascade()]);
    let config = CascadeShadowConfig { bounds: vec![100.0, 400.0], overlap_proportion: 0.2, minimum_distance: 5.0 };
    let sun = world.spawn((Sun, visible, cascades, config, GlobalTransform::IDENTITY)).id();

    world.run_system_once(sun_casters_over_slice).unwrap();

    let vis = world.get::<CascadesVisibleEntities>(sun).unwrap();
    assert_eq!(vis.entities[&main_cam][0].entities, vec![grass_caster, rock_caster], "grass casts in cascade 0");
    assert_eq!(vis.entities[&main_cam][1].entities, vec![rock_caster], "grass stripped from cascade 1+");
}
