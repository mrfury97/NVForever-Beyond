//! The exterior window's scene (#3009): the box test and the clutter drop, a window's capture, the
//! landscape's triangles, and the scene put together of them. Worlds, meshes and heights are made
//! here for the tests: no game data.

use super::assemble::{sample_sources, Files, MeshSeen, Observed, PartSeen, SamplerBudget, Seen, Stop};
use super::capture::{Bounds, Capture, CaptureLimits, Census, Judged, WindowScope, MAX_WATCHED_BLENDS};
use super::land::{self, LandHeights};
use crate::rtgi_window::collect::{build, Taken, WindowLimits, WindowShape, UNTEXTURED};
use bevy::camera::primitives::Aabb;
use bevy::ecs::system::RunSystemOnce;
use bevy::math::{Affine3A, Vec3A};
use bevy::prelude::*;
use fnv_world::land::{SIDE, SPACING};
use fnv_world::CELL_SIZE;
use nvf_assets::texture::levels::{Drawn, ImageSource, Lost};
use nvf_assets::{ModelCache, NifMaterial, TextureCache};
use nvf_play::{DrawOnly, RefVisual};
use std::collections::HashSet;

fn bounds(min: [f32; 3], max: [f32; 3]) -> Bounds {
    Bounds { min: Vec3::from(min), max: Vec3::from(max) }
}

/// A window box 0..1000 on every axis, shapes of 50 units' diagonal or more.
fn scope(cells: HashSet<Entity>) -> WindowScope {
    WindowScope { cells, bounds: bounds([0.0; 3], [1000.0; 3]), smallest: 50.0 }
}

/// A cube of side `side` about its own origin.
fn cube(side: f32) -> Option<(Vec3, Vec3)> {
    Some((Vec3::splat(-side / 2.0), Vec3::splat(side / 2.0)))
}

#[test]
fn boxes_meet_on_a_face_and_are_carried_whole() {
    let b = bounds([0.0; 3], [10.0; 3]);
    assert!(b.meets(&bounds([10.0, 0.0, 0.0], [20.0, 10.0, 10.0])), "a shared face");
    assert!(b.meets(&bounds([10.0; 3], [11.0; 3])), "a shared corner");
    assert!(!b.meets(&bounds([10.5, 0.0, 0.0], [20.0, 10.0, 10.0])));
    assert!(!b.meets(&bounds([f32::NAN; 3], [f32::NAN; 3])), "no number meets nothing");
    assert_eq!(b.grown(5.0), bounds([-5.0; 3], [15.0; 3]));
    // A box turned a quarter about y and moved: the least box of its corners.
    let place = Affine3A::from_rotation_translation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), Vec3::new(100.0, 0.0, 0.0));
    let carried = Bounds::placed(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 2.0, 4.0), place);
    for (got, want) in carried.min.to_array().into_iter().zip([100.0, 0.0, -10.0]).chain(carried.max.to_array().into_iter().zip([104.0, 2.0, 0.0])) {
        assert!((got - want).abs() < 1e-4, "{carried:?}");
    }
}

/// In, out by its box, small by its own diagonal carried into the world: a turn keeps the size, a
/// scale changes it; a shape without a box or of no number is not taken.
#[test]
fn the_box_test_and_the_clutter_drop() {
    let w = scope(HashSet::new());
    let at = |x: f32| Affine3A::from_translation(Vec3::new(x, 500.0, 500.0));
    assert_eq!(w.judge(cube(100.0), at(500.0)), Judged::In);
    // Its box reaches into the window's from outside it.
    assert_eq!(w.judge(cube(100.0), at(1040.0)), Judged::In);
    assert_eq!(w.judge(cube(100.0), at(1060.0)), Judged::Out);
    assert_eq!(w.judge(cube(100.0), at(-60.0)), Judged::Out);
    // A 20-unit cube: diagonal 34.6, small; scaled three times: 103.9, kept.
    assert_eq!(w.judge(cube(20.0), at(500.0)), Judged::Small);
    assert_eq!(w.judge(cube(20.0), Affine3A::from_scale_rotation_translation(Vec3::splat(3.0), Quat::IDENTITY, Vec3::splat(500.0))), Judged::In);
    // A thin rod 40 long: small however it is turned (its world box grows, its diagonal does not).
    let rod = Some((Vec3::new(-20.0, -1.0, -1.0), Vec3::new(20.0, 1.0, 1.0)));
    let turned = Affine3A::from_rotation_translation(Quat::from_euler(EulerRot::XYZ, 0.6, 0.7, 0.8), Vec3::splat(500.0));
    assert_eq!(w.judge(rod, turned), Judged::Small);
    // Small far away is out first.
    assert_eq!(w.judge(cube(20.0), at(5000.0)), Judged::Out);
    assert_eq!(w.judge(None, at(500.0)), Judged::Out);
    assert_eq!(w.judge(Some((Vec3::ZERO, Vec3::new(f32::NAN, 100.0, 100.0))), at(500.0)), Judged::Out);
}

/// A world of exterior cells as the capture reads it: the stores, the light's resources, a camera.
fn world() -> World {
    let mut w = World::new();
    w.init_resource::<Assets<Mesh>>();
    w.init_resource::<Assets<NifMaterial>>();
    w.init_resource::<Assets<Image>>();
    w.init_resource::<ModelCache>();
    w.init_resource::<TextureCache>();
    w.insert_resource(GlobalAmbientLight { color: crate::lights::display_ambient([0.2, 0.3, 0.4]), brightness: 1.0, ..default() });
    w.spawn((Camera3d::default(), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }));
    w
}

/// A cuboid mesh of side `side`, gone to the GPU (its box kept, `final_aabb`), or still whole.
fn mesh(w: &mut World, side: f32, gone: bool) -> Handle<Mesh> {
    let mut m = Mesh::from(Cuboid::from_length(side));
    if gone {
        m.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
        m.take_gpu_data().unwrap();
    }
    w.resource_mut::<Assets<Mesh>>().add(m)
}

/// A reference's root under `cell`, and one shape of it at `x`, 500, 500.
fn shape(w: &mut World, cell: Option<Entity>, reference: u32, mesh: &Handle<Mesh>, material: &Handle<NifMaterial>, x: f32) -> Entity {
    let root = w.spawn(RefVisual(reference)).id();
    if let Some(cell) = cell {
        w.entity_mut(root).insert(ChildOf(cell));
    }
    let at = GlobalTransform::from_translation(Vec3::new(x, 500.0, 500.0));
    w.spawn((ChildOf(root), Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), at, InheritedVisibility::VISIBLE)).id()
}

/// Under the loaded exterior cells only, not drawn only; in the box, not small; a shared mesh once,
/// each placement an instance; a whole mesh's box from its entity, and none without one.
#[test]
fn a_window_takes_the_loaded_cells_shapes_in_its_box() {
    let mut w = world();
    let (near, far, interior) = (w.spawn(crate::world::CellEntity).id(), w.spawn(crate::world::CellEntity).id(), w.spawn(crate::world::CellEntity).id());
    let material = w.resource_mut::<Assets<NifMaterial>>().add(NifMaterial { base: StandardMaterial { alpha_mode: AlphaMode::Opaque, ..default() }, extension: default() });
    let (big, small, whole) = (mesh(&mut w, 100.0, true), mesh(&mut w, 10.0, true), mesh(&mut w, 100.0, false));
    shape(&mut w, Some(near), 0x100, &big, &material, 100.0);
    shape(&mut w, Some(far), 0x101, &big, &material, 900.0);
    shape(&mut w, Some(near), 0x102, &big, &material, 3000.0);
    shape(&mut w, Some(near), 0x103, &small, &material, 200.0);
    shape(&mut w, Some(interior), 0x104, &big, &material, 300.0);
    shape(&mut w, None, 0x105, &big, &material, 400.0);
    let ring = shape(&mut w, Some(near), 0x106, &big, &material, 500.0);
    w.entity_mut(ring).insert(DrawOnly);
    let boxed = shape(&mut w, Some(far), 0x107, &whole, &material, 600.0);
    w.entity_mut(boxed).insert(Aabb { center: Vec3A::ZERO, half_extents: Vec3A::splat(50.0) });
    let whole_again = mesh(&mut w, 100.0, false);
    shape(&mut w, Some(far), 0x108, &whole_again, &material, 700.0);

    let window = scope([near, far].into_iter().collect());
    let (o, census) = w.run_system_once(move |c: Capture| c.take_box(&window, &CaptureLimits::default(), true)).unwrap().unwrap();
    let mut refs: Vec<u32> = o.instances.iter().map(|s| s.reference).collect();
    refs.sort_unstable();
    assert_eq!(refs, [0x100, 0x101, 0x107]);
    let census_counts = Census { candidates: 9, taken: 3, outside: 2, clutter: 1, elsewhere: 3, ..census };
    assert_eq!(census, census_counts);
    // The two placements of one mesh share it; the whole mesh is copied.
    let of = |r: u32| o.instances.iter().find(|s| s.reference == r).unwrap().mesh;
    assert_eq!(of(0x100), of(0x101));
    assert_eq!(o.meshes.len(), 2);
    assert!(matches!(o.meshes[of(0x107)], MeshSeen::Live(_)));
    // No lamp or directional in this world; the ambient as a display value, as a room's capture has it.
    let e = bevy::camera::Exposure::default().exposure();
    assert!(o.lamps.is_empty() && o.directionals.is_empty() && o.rooms.is_empty() && o.ambient == [0.2 * e, 0.3 * e, 0.4 * e], "{:?}", o.ambient);
}

/// A solid shape in a loaded cell whose transform is no number is left out of a window and counted,
/// not a refusal of the whole window (#8341); the rest is taken as ever.
#[test]
fn a_window_leaves_out_a_shape_whose_transform_is_no_number() {
    let mut w = world();
    let cell = w.spawn(crate::world::CellEntity).id();
    let material = w.resource_mut::<Assets<NifMaterial>>().add(NifMaterial { base: StandardMaterial { alpha_mode: AlphaMode::Opaque, ..default() }, extension: default() });
    let big = mesh(&mut w, 100.0, true);
    shape(&mut w, Some(cell), 0x100, &big, &material, 100.0);
    shape(&mut w, Some(cell), 0x101, &big, &material, f32::NAN);
    let window = scope([cell].into_iter().collect());
    let (o, census) = w.run_system_once(move |c: Capture| c.take_box(&window, &CaptureLimits::default(), true)).unwrap().unwrap();
    assert_eq!(o.instances.iter().map(|s| s.reference).collect::<Vec<_>>(), [0x100]);
    assert_eq!((census.taken, census.unplaced), (1, 1));
}

/// A shape whose transform is no number: a sampled source passed over, a window's solid shape left
/// out, an interior's solid shape refusing its scene (#8341).
#[test]
fn a_transform_that_is_no_number_refuses_only_an_interior() {
    use super::capture::{unplaced, Unplaced};
    assert_eq!(unplaced(true, true), Unplaced::Skip);
    assert_eq!(unplaced(false, true), Unplaced::Skip);
    assert_eq!(unplaced(true, false), Unplaced::LeftOut);
    assert_eq!(unplaced(false, false), Unplaced::Refuse);
}

/// A lamp at `at` of `range` under `parent` (none: a script's), shown.
fn lamp(w: &mut World, parent: Option<Entity>, at: [f32; 3], range: f32) -> Entity {
    let e = w.spawn((PointLight { range, intensity: 1000.0, color: Color::linear_rgb(1.0, 0.5, 0.25), ..default() }, GlobalTransform::from_translation(Vec3::from(at)), InheritedVisibility::VISIBLE)).id();
    if let Some(p) = parent {
        w.entity_mut(e).insert(ChildOf(p));
    }
    e
}

/// The window's light (#3009, the exterior window's sun): the lamps under its loaded exterior cells
/// whose sphere meets its box (one inside, one outside whose sphere reaches in), not those whose
/// sphere stays out, of another cell or of none; the directional and the ambient of the frame, as a
/// room's capture reads them; and the same directional and ambient alone (`Lighting::sky`).
#[test]
fn a_window_takes_the_lamps_that_reach_its_box_and_the_sun() {
    let mut w = world();
    let (near, interior) = (w.spawn(crate::world::CellEntity).id(), w.spawn(crate::world::CellEntity).id());
    let inside = lamp(&mut w, Some(near), [500.0; 3], 100.0);
    let reaching = lamp(&mut w, Some(near), [1050.0, 500.0, 500.0], 100.0);
    lamp(&mut w, Some(near), [1150.0, 500.0, 500.0], 100.0);
    lamp(&mut w, Some(interior), [500.0; 3], 100.0);
    lamp(&mut w, None, [400.0; 3], 100.0);
    let sun = Transform::IDENTITY.looking_to(Vec3::new(0.6, -0.8, 0.0), Vec3::Y);
    w.spawn((DirectionalLight { illuminance: 1000.0, color: Color::linear_rgb(0.9, 0.8, 0.7), ..default() }, GlobalTransform::from(sun), InheritedVisibility::VISIBLE));
    let window = scope([near].into_iter().collect());
    let (o, census) = w.run_system_once(move |c: Capture| c.take_box(&window, &CaptureLimits::default(), true)).unwrap().unwrap();
    let mut at: Vec<[f32; 3]> = o.lamps.iter().map(|l| l.position).collect();
    at.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(at, [[500.0; 3], [1050.0, 500.0, 500.0]], "{inside:?} {reaching:?}");
    assert_eq!(census.transient, 0);
    let e = bevy::camera::Exposure::default().exposure();
    let to_source = o.directionals.first().map(|d| d.to_source.0).unwrap_or_default();
    assert!(o.directionals.len() == 1 && (Vec3::from(to_source) - Vec3::new(-0.6, 0.8, 0.0)).length() < 1e-5, "{:?}", o.directionals);
    assert!((o.directionals[0].display.0[0] - 0.9 * 1000.0 * e / std::f32::consts::PI).abs() < 1e-5);
    let sky = w.run_system_once(|c: Capture| c.lighting().sky(CaptureLimits::default().lamps)).unwrap().unwrap();
    assert!(sky.lamps.is_empty() && sky.ambient == o.ambient && sky.directionals.len() == 1 && sky.directionals[0].display == o.directionals[0].display);
}

/// A bumpy, uneven grid, so that a swapped axis, a flip or the wrong diagonal shows.
fn bumpy() -> Vec<f32> {
    let bump = |k: usize| if k.is_multiple_of(7) { 40.0 } else { 0.0 };
    (0..SIDE * SIDE).map(|k| (k / SIDE) as f32 * 3.0 + (k % SIDE) as f32 * 0.5 + bump(k) - 200.0).collect()
}

#[test]
fn the_landscape_of_a_cell_faces_up_where_the_terrain_is_drawn() {
    let (grid, h) = ((2, -3), bumpy());
    let m = land::cell_mesh(grid, &h).unwrap();
    assert_eq!((m.positions.len(), m.indices.len() / 3), (SIDE * SIDE, 2 * (SIDE - 1) * (SIDE - 1)));
    assert!(m.normals.is_empty() && m.uv0.is_empty() && m.colors.is_empty());
    // LAND vertex (row r north, column c east) at the game's (x, y, h), in Bevy (x, h, -y).
    for (r, c) in [(0, 0), (0, SIDE - 1), (SIDE - 1, 0), (17, 5)] {
        let game = (grid.0 as f32 * CELL_SIZE + c as f32 * SPACING, grid.1 as f32 * CELL_SIZE + r as f32 * SPACING);
        let want = [game.0, h[r * SIDE + c], -game.1];
        let got = m.positions[r * SIDE + c];
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-2), "({r}, {c}): {got:?} for {want:?}");
    }
    // Every triangle's front (counter-clockwise, as the ray scene takes it) faces up.
    for t in m.indices.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        assert!((b - a).cross(c - a).y > 0.0, "{t:?}");
    }
    // The first square is split south-west to north-east.
    assert_eq!(&m.indices[..6], &[0, 1, SIDE as u32 + 1, 0, SIDE as u32 + 1, SIDE as u32]);
    assert!(land::cell_mesh(grid, &h[1..]).is_err());
}

#[test]
fn the_cells_under_a_box() {
    // Bevy x 100..5000 is the game's x; Bevy z -100..-4000 the game's y 100..4000.
    assert_eq!(land::cells_meeting(&bounds([100.0, 0.0, -4000.0], [5000.0, 10.0, -100.0])).unwrap(), [(0, 0), (1, 0)]);
    // Exactly on cell edges: only the squares with more than an edge inside.
    assert_eq!(land::cells_meeting(&bounds([-4096.0, 0.0, -4096.0], [4096.0, 0.0, 0.0])).unwrap(), [(-1, 0), (0, 0)]);
    // The default window grown by its margin, anywhere: at most 3 x 3, 4 x 4 on edges.
    let shape = WindowShape::default();
    for camera in [Vec3::ZERO, Vec3::new(4095.0, 0.0, -1.0), Vec3::new(-81_000.5, 7000.0, 33_333.3)] {
        let n = land::cells_meeting(&shape.bounds_at(camera).grown(crate::rtgi_window::collect::MARGIN)).unwrap().len();
        assert!((4..=land::MOST_CELLS).contains(&n), "{camera}: {n}");
    }
    assert!(land::cells_meeting(&bounds([0.0, 0.0, -4000.0], [80_000.0, 0.0, 0.0])).is_err());
    assert!(land::cells_meeting(&bounds([f32::NAN; 3], [0.0; 3])).is_err());
}

#[test]
fn the_window_is_on_multiples_of_its_spacing() {
    let shape = WindowShape::default();
    for camera in [Vec3::ZERO, Vec3::new(100.5, -37.0, -6400.0), Vec3::new(-1.0, 1.0, 63.9)] {
        let b = shape.bounds_at(camera);
        for v in b.min.to_array().into_iter().chain(b.max.to_array()) {
            assert_eq!(v % 64.0, 0.0, "{camera}: {b:?}");
        }
        assert!(b.min.cmple(camera).all() && camera.cmple(b.max).all(), "{camera}: {b:?}");
        assert_eq!(b.max - b.min, Vec3::new(63.0, 23.0, 63.0) * 64.0);
        assert!(camera.y - b.min.y >= 512.0 && camera.y - b.min.y < 576.0);
    }
    // Moving within one spacing moves no point.
    assert_eq!(shape.bounds_at(Vec3::new(1.0, 1.0, 1.0)), shape.bounds_at(Vec3::new(63.0, 63.0, 63.0)));
}

/// Files for a window built of copied meshes and made heights alone.
struct Made {
    heights: Vec<f32>,
}

impl Files for Made {
    type File = Vec<u8>;

    fn model_file(&self, path: &str, _: usize) -> Result<Self::File, String> {
        Err(format!("{path}: no files here"))
    }
    fn texture_file(&self, _: &str) -> Result<Self::File, Lost> {
        Err(Lost::Broken("no textures here".into()))
    }
    fn meshes(&self, _: &Self::File, _: &[(u32, &str, Option<bevy::shape::Aabb3d>)]) -> Result<Vec<nvf_rtgi::Mesh>, String> {
        unreachable!("window fixture has no model files")
    }
    fn texture(&self, _: &Self::File, _: &ImageSource, _: &Drawn, _: bool) -> Result<nvf_rtgi::Texture, Lost> {
        unreachable!("window fixture has no textures")
    }
    fn actor(&self, _: u32) -> bool {
        false
    }
}

impl LandHeights for Made {
    fn heights(&self, land: u32) -> Option<Vec<f32>> {
        (land == 0x10).then(|| self.heights.clone())
    }
}

/// Two placements of one shape and the landscape of one of two squares (the other without
/// heights): counted apart; opaque textures not read.
#[test]
fn a_window_scene_of_shapes_and_landscape() {
    let quad = nvf_rtgi::Mesh { positions: vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 100.0, 0.0], [0.0, 100.0, 0.0]], indices: vec![0, 1, 2, 0, 2, 3], ..default() };
    let textured = nvf_rtgi::Material { texture: Some(0), base: [1.0, 0.5, 1.0, 1.0], ..default() };
    let place = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let seen = |r: u32, x: f32| Seen { reference: r, mesh: 0, material: 0, world_from_local: place(x), part: PartSeen::default() };
    let observed = Observed {
        instances: vec![seen(0x200, 0.0), seen(0x201, 500.0)],
        meshes: vec![MeshSeen::Live(quad)],
        materials: vec![textured],
        textures: vec![super::assemble::TextureSeen::Lost("not read".into())],
        ..default()
    };
    let flat = vec![10.0; SIDE * SIDE];
    let taken = Taken { observed, census: Census::default(), lands: vec![((0, 0), 0x10), ((1, 0), 0x11)], window: bounds([0.0; 3], [1.0; 3]), gathered: bounds([0.0; 3], [1.0; 3]), camera: Vec3::new(1000.0, 500.0, -1000.0) };
    let files = Made { heights: flat };
    let mut with_card = taken.clone();
    let card = Seen { material: with_card.observed.materials.len(), ..seen(0x202, 100.0) };
    with_card.observed.materials.push(nvf_rtgi::Material { emission: [1.0; 3], ..default() });
    with_card.observed.emissive_blends.push(card);
    let exhausted = SamplerBudget::Window(std::time::Duration::ZERO);
    let mut limits = WindowLimits::default();
    limits.assembly.sampling = Some(exhausted);
    assert!(matches!(sample_sources(&with_card.observed, &files, exhausted, &|| false), Err(Stop::Refused(_))),
        "a timed-out relight must not publish an empty replacement");
    let timed_out = build(with_card, Vec3::ZERO, &files, &limits, 1, &|| false).unwrap();
    assert!(timed_out.summary.tally.translucent_timed_out);
    assert_eq!(timed_out.summary.tally.translucent_dropped, 1);
    assert!(timed_out.scene.emission_samples().is_empty());

    let window = build(taken, Vec3::ZERO, &files, &WindowLimits::default(), 1, &|| false).map_err(|e| format!("{e:?}")).unwrap();
    let s = window.summary;
    assert_eq!((s.placed, s.unique, s.terrain_cells, s.lands_missing), (2, 1, 1, 1));
    assert_eq!((s.terrain_triangles, s.triangles), (2048, 2048 + 4));
    assert_eq!(s.sharing(), 2.0);
    assert_eq!((s.tally.grey, s.tally.white), (0, 0), "no texture was read");
    assert!(s.scene_bytes > 0);
    let stats = window.scene.stats();
    assert_eq!(timed_out.scene.stats().triangles, stats.triangles);
    assert_eq!((stats.triangles, stats.degenerate, stats.instances), (2052, 0, 0));
    // Straight down onto the flat landscape: its front, its colour.
    let hit = window.scene.transport(&nvf_rtgi::Ray::new(nvf_rtgi::V3::new(1000.0, 500.0, -1000.0), nvf_rtgi::V3::new(0.0, -1.0, 0.0)), f32::INFINITY).unwrap();
    assert!(!hit.hidden && (hit.p.0[1] - 10.0).abs() < 1e-3);
    assert!((hit.albedo(nvf_rtgi::Lookup::Color)[0] - land::ALBEDO[0]).abs() < 1e-5);
    // Straight up from below: its hidden back, which stops the ray (the window's sky moments,
    // nvf-rtgi `sky` and the live kernel's window mode, count it as a back).
    let hit = window.scene.transport(&nvf_rtgi::Ray::new(nvf_rtgi::V3::new(1000.0, -200.0, -1000.0), nvf_rtgi::V3::new(0.0, 1.0, 0.0)), f32::INFINITY).unwrap();
    assert!(hit.hidden && !hit.front && (hit.p.0[1] - 10.0).abs() < 1e-3);
    // A window point 110 below the landscape is inside (m = 0); one 54 above it is not. Of the
    // one below, the rays up meet the back but the flattest few, which leave the cell's side.
    let rays = nvf_rtgi::directions(256);
    let below = nvf_rtgi::sky(&window.scene, nvf_rtgi::V3::new(2048.0, -100.0, -2048.0), &rays);
    assert!(below.inside() && below.hits > 100 && below.backs > below.hits * 9 / 10, "{below:?}");
    let above = nvf_rtgi::sky(&window.scene, nvf_rtgi::V3::new(2048.0, 64.0, -2048.0), &rays);
    assert!(!above.inside() && above.hits > 100 && above.s0 >= 0.5, "{above:?}");
    // The shape's opaque texture stands for grey: its base times the grey.
    let hit = window.scene.transport(&nvf_rtgi::Ray::new(nvf_rtgi::V3::new(50.0, 50.0, 50.0), nvf_rtgi::V3::new(0.0, 0.0, -1.0)), f32::INFINITY).unwrap();
    assert!((hit.albedo(nvf_rtgi::Lookup::Color)[1] - 0.5 * UNTEXTURED).abs() < 1e-5, "{:?}", hit.albedo(nvf_rtgi::Lookup::Color));
}

/// Heights by LAND record.
struct Everywhere(std::collections::HashMap<u32, Vec<f32>>);

impl Files for Everywhere {
    type File = Vec<u8>;

    fn model_file(&self, path: &str, _: usize) -> Result<Self::File, String> {
        Err(format!("{path}: no files here"))
    }
    fn texture_file(&self, _: &str) -> Result<Self::File, Lost> {
        Err(Lost::Broken("no textures here".into()))
    }
    fn meshes(&self, _: &Self::File, _: &[(u32, &str, Option<bevy::shape::Aabb3d>)]) -> Result<Vec<nvf_rtgi::Mesh>, String> {
        unreachable!("window fixture has no model files")
    }
    fn texture(&self, _: &Self::File, _: &ImageSource, _: &Drawn, _: bool) -> Result<nvf_rtgi::Texture, Lost> {
        unreachable!("window fixture has no textures")
    }
    fn actor(&self, _: u32) -> bool {
        false
    }
}

impl LandHeights for Everywhere {
    fn heights(&self, land: u32) -> Option<Vec<f32>> {
        self.0.get(&land).cloned()
    }
}

/// The window of a real run's shape, made here (no game data): a camera at the game's (-67900,
/// 1400, 8490), Bevy (-67900, 8490, -1400), in the west of the map, over a landscape that rises
/// one stored step (8 units) a LAND row to the north, 8320 at the game's y 0: each cell's VHGT offset
/// 1040 + 32 y steps, so that its edges meet its neighbours'. Its nine cells, the landscape's
/// box as built, the ground under the camera faced from above, and the window's points under it
/// inside by the CPU's reference of the kernel's rule (backs > hits / 4), those over it not.
#[test]
fn a_real_shaped_window_stands_on_its_landscape() {
    let camera = Vec3::new(-67900.0, 8490.0, -1400.0);
    let shape = WindowShape::default();
    let window = shape.bounds_at(camera);
    let gathered = window.grown(crate::rtgi_window::collect::MARGIN);
    assert_eq!((window.min, gathered.min, gathered.max), (Vec3::new(-69952.0, 7936.0, -3456.0), Vec3::new(-72000.0, 5888.0, -5504.0), Vec3::new(-63872.0, 11456.0, 2624.0)));
    let cells = land::cells_meeting(&gathered).unwrap();
    assert_eq!(cells, [(-18, -1), (-17, -1), (-16, -1), (-18, 0), (-17, 0), (-16, 0), (-18, 1), (-17, 1), (-16, 1)]);
    // VHGT: each row's first step 1 (but the first row's), the rest 0.
    let steps: Vec<i8> = (0..SIDE * SIDE).map(|k| i8::from(k % SIDE == 0 && k > 0)).collect();
    let of = |g: (i32, i32)| fnv_world::land::heights_from_vhgt(1040.0 + 32.0 * g.1 as f32, &steps);
    assert_eq!((of((-17, 0))[0], of((-17, 0))[SIDE * SIDE - 1], of((-17, -1))[SIDE * SIDE - 1]), (8320.0, 8576.0, 8320.0));
    let lands: Vec<((i32, i32), u32)> = cells.iter().enumerate().map(|(i, g)| (*g, 0x100 + i as u32)).collect();
    let records = Everywhere(lands.iter().map(|(g, id)| (*id, of(*g))).collect());
    let taken = Taken { observed: Observed::default(), census: Census::default(), lands, window, gathered, camera };
    let built = build(taken, Vec3::ZERO, &records, &WindowLimits::default(), 1, &|| false).map_err(|e| format!("{e:?}")).unwrap();
    let s = built.summary;
    assert_eq!((s.terrain_cells, s.terrain_triangles, s.placed, s.unique), (9, 9 * 2048, 0, 0));
    // Game x -73728..-61440, y -4096..8192: Bevy z -8192..4096.
    // To a hundredth of a unit: the corners pass through `game_to_bevy`'s float products.
    let (built_box, wanted) = (s.landscape.expect("the landscape's box"), bounds([-73728.0, 8064.0, -8192.0], [-61440.0, 8832.0, 4096.0]));
    assert!(built_box.min.abs_diff_eq(wanted.min, 0.01) && built_box.max.abs_diff_eq(wanted.max, 0.01), "{built_box:?}");
    // The camera's game y 1400 is 10.94 rows into cell (-17, 0): the ground at 8320 + 8 x 10.94.
    let g = s.footing.expect("ground under the camera");
    assert!(g.front && (g.ground - (8320.0 + 8.0 * 1400.0 / SPACING)).abs() < 0.5, "{g:?}");
    assert!(g.below.inside() && g.below.hits == g.below.backs && g.below.hits >= 120 && g.below.s0 > 0.4, "{g:?}");
    let line = s.to_string();
    assert!(line.contains("landscape y 8064..8832 over x -73728..-61440, z -8192..4096") && line.contains("camera (-67900, 8490, -1400)") && line.contains(", inside"), "{line}");
    // The window's column of points through the camera: under the ground inside, over it not.
    let directions = nvf_rtgi::directions(256);
    let mut under = 0;
    for k in 0..shape.points[1] {
        let p = Vec3::new(window.min.x + 32.0 * 64.0, window.min.y + k as f32 * 64.0, window.min.z + 32.0 * 64.0);
        let sky = nvf_rtgi::sky(&built.scene, nvf_rtgi::V3(p.to_array()), &directions);
        let ground = 8320.0 + 8.0 * -p.z / SPACING;
        assert_eq!(sky.inside(), p.y < ground, "{p}: {sky:?}");
        under += usize::from(sky.inside());
    }
    assert_eq!(under, 8, "the points at 7936..8384 under the ground at about 8400");
}

/// Far from the world's origin (Jacobstown, game (-11064, 98317), Bevy z -98317): in Bevy's world
/// the landscape's corners pass the kernel's tables' bound (1e5) and the tables refuse the scene;
/// built in the frame of a multiple of the spacing by the camera (the driver's), the same scene is
/// taken, its summary stays in Bevy's world, and a point traced in the local frame sees what it
/// sees in Bevy's (finding of 2026-11-28: refused and rebuilt every 10 s there).
#[test]
fn a_far_window_is_made_in_a_frame_of_its_own() {
    let camera = Vec3::new(-11064.0, 4500.0, -98317.0);
    let shape = WindowShape::default();
    let window = shape.bounds_at(camera);
    let gathered = window.grown(crate::rtgi_window::collect::MARGIN);
    let lands: Vec<((i32, i32), u32)> = land::cells_meeting(&gathered).unwrap().into_iter().enumerate().map(|(i, g)| (g, 0x100 + i as u32)).collect();
    let records = Everywhere(lands.iter().map(|(_, id)| (*id, vec![4000.0; SIDE * SIDE])).collect());
    let taken = Taken { observed: Observed::default(), census: Census::default(), lands, window, gathered, camera };
    let directions = nvf_rtgi::directions(64);
    let world = build(taken.clone(), Vec3::ZERO, &records, &WindowLimits::default(), 1, &|| false).map_err(|e| format!("{e:?}")).unwrap();
    assert!(nvf_rtgi_live::Tables::new(&world.scene, &directions).is_err(), "in Bevy's world a corner passes 1e5");
    let origin = (camera / 64.0).round() * 64.0;
    let local = build(taken, origin, &records, &WindowLimits::default(), 1, &|| false).map_err(|e| format!("{e:?}")).unwrap();
    assert!(nvf_rtgi_live::Tables::new(&local.scene, &directions).is_ok(), "in its own frame the scene is taken");
    let (w, l) = (world.summary, local.summary);
    assert_eq!((l.landscape, l.camera, l.terrain_cells, l.terrain_triangles), (w.landscape, w.camera, w.terrain_cells, w.terrain_triangles), "the summary in Bevy's world");
    let (wf, lf) = (w.footing.expect("ground under the camera"), l.footing.expect("ground under the camera"));
    assert!(wf.front && lf.front && (wf.ground - 4000.0).abs() < 0.05 && (lf.ground - 4000.0).abs() < 0.05, "{wf:?} {lf:?}");
    assert!(wf.below.inside() && lf.below.inside(), "{wf:?} {lf:?}");
    // A point a spacing over the ground and one under it, in either frame.
    let directions = nvf_rtgi::directions(256);
    for (y, inside) in [(4064.0, false), (3936.0, true)] {
        let p = Vec3::new(window.min.x + 2048.0, y, window.min.z + 2048.0);
        let (sw, sl) = (nvf_rtgi::sky(&world.scene, nvf_rtgi::V3(p.to_array()), &directions), nvf_rtgi::sky(&local.scene, nvf_rtgi::V3((p - origin).to_array()), &directions));
        assert_eq!((sw.hits, sw.backs, sw.inside(), sl.inside()), (sl.hits, sl.backs, inside, inside), "{p}: {sw:?} {sl:?}");
    }
}

#[test]
fn discovery_resumes_inside_a_wide_cell() {
    let mut w = world();
    let cell = w.spawn_empty().id();
    let mut expected = HashSet::new();
    for _ in 0..9 {
        let parent = w.spawn(ChildOf(cell)).id();
        expected.insert(parent);
        expected.insert(w.spawn(ChildOf(parent)).id());
    }
    let mut cursor = vec![(cell, 0)];
    let mut found = HashSet::new();
    while !cursor.is_empty() {
        let (next, page) = w.run_system_once(move |capture: Capture| {
            let page = capture.discovery_page(&mut cursor, 3);
            (std::mem::take(&mut cursor), page)
        }).unwrap();
        assert!(page.len() <= 3);
        for id in page { assert!(found.insert(id)); }
        cursor = next;
    }
    assert_eq!(found, expected);
}

#[test]
fn a_small_dark_translucent_shape_is_watched_until_it_lights() {
    let mut w = world();
    let cell = w.spawn(crate::world::CellEntity).id();
    let handle = w.resource_mut::<Assets<NifMaterial>>().add(NifMaterial {
        base: StandardMaterial { alpha_mode: AlphaMode::Blend, unlit: true, ..default() },
        extension: default(),
    });
    let tiny = mesh(&mut w, 10.0, true);
    let entity = shape(&mut w, Some(cell), 0x101, &tiny, &handle, 350.0);
    let inspect = |w: &mut World, known: Option<Vec<Entity>>| {
        let area = scope(HashSet::from([cell]));
        w.run_system_once(move |capture: Capture| capture.translucent_watch(&area, known.as_deref(), 100))
            .unwrap().unwrap()
    };
    let dark = inspect(&mut w, None);
    assert_eq!(dark.len(), 1);
    assert_eq!((dark[0].entity, dark[0].reference, dark[0].scale, dark[0].active), (entity, 0x101, 1.0, false));
    w.resource_mut::<Assets<NifMaterial>>().get_mut(&handle).unwrap().base.emissive = LinearRgba::rgb(0.2, 0.3, 0.4);
    let lit = inspect(&mut w, Some(vec![entity]));
    assert!(lit[0].active);
    w.entity_mut(entity).insert(InheritedVisibility::HIDDEN);
    let hidden = inspect(&mut w, Some(vec![entity]));
    assert!(!hidden[0].active);
}

#[test]
fn translucent_watch_retains_active_blends_ahead_of_inactive_blends() {
    let mut w = world();
    let cell = w.spawn(crate::world::CellEntity).id();
    let inactive_mat = w.resource_mut::<Assets<NifMaterial>>().add(NifMaterial {
        base: StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() },
        extension: default(),
    });
    let active_mat = w.resource_mut::<Assets<NifMaterial>>().add(NifMaterial {
        base: StandardMaterial { alpha_mode: AlphaMode::Blend, emissive: LinearRgba::rgb(1.0, 0.5, 0.25), ..default() },
        extension: default(),
    });
    let tiny = mesh(&mut w, 10.0, true);
    for i in 0..(MAX_WATCHED_BLENDS + 16) {
        shape(&mut w, Some(cell), 0x1000 + i as u32, &tiny, &inactive_mat, 350.0);
    }
    let mut active_ids = HashSet::new();
    for i in 0..8 {
        active_ids.insert(shape(&mut w, Some(cell), 0x5000 + i as u32, &tiny, &active_mat, 350.0));
    }

    let area = scope(HashSet::from([cell]));
    let rows = w
        .run_system_once(move |capture: Capture| capture.translucent_watch(&area, None, MAX_WATCHED_BLENDS + 64))
        .unwrap()
        .unwrap();
    assert_eq!(rows.len(), MAX_WATCHED_BLENDS);
    assert!(rows[..8].iter().all(|row| row.active && active_ids.contains(&row.entity)), "active blends must not be evicted by inactive blends");
    assert!(rows[8..].iter().all(|row| !row.active));

    for i in 0..MAX_WATCHED_BLENDS {
        shape(&mut w, Some(cell), 0x6000 + i as u32, &tiny, &active_mat, 350.0);
    }
    let area = scope(HashSet::from([cell]));
    let overflow = w
        .run_system_once(move |capture: Capture| capture.translucent_watch(&area, None, 3 * MAX_WATCHED_BLENDS))
        .unwrap()
        .unwrap();
    assert_eq!(overflow.len(), MAX_WATCHED_BLENDS + 8);
    assert!(overflow.iter().all(|row| row.active), "inactive blends must never displace active blends");
}

#[test]
fn a_shared_live_mesh_pays_the_solid_allowance_in_either_capture_order() {
    let observe = |blend_first: bool, include_solid: bool, bytes: usize| {
        let mut w = world();
        let cell = w.spawn(crate::world::CellEntity).id();
        let handle = mesh(&mut w, 100.0, false);
        let mut materials = w.resource_mut::<Assets<NifMaterial>>();
        let blend = materials.add(NifMaterial {
            base: StandardMaterial { alpha_mode: AlphaMode::Blend, emissive: LinearRgba::rgb(1.0, 0.0, 0.0), ..default() },
            extension: default(),
        });
        let solid = materials.add(NifMaterial { base: StandardMaterial::default(), extension: default() });
        let blend = (0x101, blend);
        let solid = (0x102, solid);
        let sequence = if !include_solid {
            vec![blend]
        } else if blend_first {
            vec![blend, solid]
        } else {
            vec![solid, blend]
        };
        for (id, material) in sequence {
            let e = shape(&mut w, Some(cell), id, &handle, &material, 350.0);
            w.entity_mut(e).insert(Aabb { center: Vec3A::ZERO, half_extents: Vec3A::splat(50.0) });
        }
        let area = scope(HashSet::from([cell]));
        let limits = CaptureLimits { live_bytes: bytes, ..default() };
        w.run_system_once(move |capture: Capture| capture.take_box(&area, &limits, true).map(|(seen, census)| {
            (seen.instances.len(), seen.emissive_blends.len(), seen.meshes.len(), census.live_bytes)
        })).unwrap()
    };
    let blend_first = observe(true, true, 2 << 20).unwrap();
    assert_eq!(blend_first, observe(false, true, 2 << 20).unwrap());
    assert_eq!((blend_first.0, blend_first.1, blend_first.2), (1, 1, 1));
    assert!(blend_first.3 > 0);
    for order in [true, false] {
        assert!(observe(order, true, 0).unwrap_err().contains("arrays still on the CPU"));
    }
    assert_eq!(observe(true, false, 0).unwrap(), (0, 1, 1, 0));
}

/// Textures are numbered by their keys without their texels copied (#8341): equal ones (file,
/// usage, colour space, wrap and every texel) one number, others in the keys' order whatever the
/// order seen.
#[test]
fn textures_are_numbered_by_borrowed_keys() {
    use super::assemble::{texture_numbers, TextureKey};
    use nvf_rtgi::{Level, Texture, Wrap};
    let tex = |texel: u8| Texture { levels: vec![Level { width: 1, height: 1, texels: vec![[texel; 4]] }], srgb: true, wrap: [Wrap::Repeat; 2] };
    let (a, a_again, b, grey) = (tex(10), tex(10), tex(10), tex(128));
    let seen = [(3, "b.dds", &b), (0, "a.dds", &a), (7, "a.dds", &a_again), (5, "a.dds", &grey)];
    let numbers = texture_numbers(seen.iter().map(|(t, path, texture)| (*t, TextureKey::of(path, 0, texture))));
    assert_eq!(numbers.count, 3, "the two equal ones are one");
    assert_eq!(numbers.of[&0], numbers.of[&7]);
    assert_eq!((numbers.of[&0], numbers.of[&5], numbers.of[&3]), (0, 1, 2), "by file, then texels");
}
