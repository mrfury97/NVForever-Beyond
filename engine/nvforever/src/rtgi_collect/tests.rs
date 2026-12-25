//! The capture of one frame, the worker and the aid's plugin; the dump's texture levels. Worlds and
//! meshes are made here: no game data.

use super::capture::{held_intensity, Capture, CaptureLimits};
use super::worker::{Polled, Worker};
use super::*;
use crate::light_shadows::{ShadowSource, SourceKind};
use crate::lights::{LightMotion, MovingLight};
use assemble::{MeshSeen, Observed, TextureSeen};
use bevy::camera::Exposure;
use bevy::ecs::system::RunSystemOnce;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::Mesh;
use nvf_assets::{ModelCache, NifMaterial, TextureCache};
use nvf_play::{DrawOnly, RefVisual};
use std::f32::consts::PI;
use std::sync::mpsc::channel;
use std::time::Duration;

const CELL: u32 = 0x0010_C8F4;

fn place(travels: u64) -> Place {
    Place { cell: CELL, travels, game: Some(7) }
}

/// A world of one interior: its cell entity, the camera, the stores and the light's resources.
fn world() -> (World, Entity) {
    let mut w = World::new();
    w.init_resource::<Assets<Mesh>>();
    w.init_resource::<Assets<NifMaterial>>();
    w.init_resource::<Assets<Image>>();
    w.init_resource::<ModelCache>();
    w.init_resource::<TextureCache>();
    w.insert_resource(GlobalAmbientLight { color: crate::lights::display_ambient([0.2, 0.3, 0.4]), brightness: 1.0, ..default() });
    w.spawn((Camera3d::default(), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }));
    let cell = w.spawn(crate::world::CellEntity).id();
    (w, cell)
}

fn material(w: &mut World, alpha_mode: AlphaMode, tweak: impl FnOnce(&mut NifMaterial)) -> Handle<NifMaterial> {
    let mut m = NifMaterial { base: StandardMaterial { alpha_mode, ..default() }, extension: default() };
    tweak(&mut m);
    w.resource_mut::<Assets<NifMaterial>>().add(m)
}

/// How a made mesh is held.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    /// It stays in the main world (a morph's).
    Stays,
    /// For the GPU alone, not extracted yet: its arrays can still be read.
    Fresh,
    /// For the GPU alone, extracted.
    Gone,
}

fn mesh(w: &mut World, held: Held) -> Handle<Mesh> {
    let mut m = Mesh::from(Cuboid::default());
    if held != Held::Stays {
        m.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
    }
    if held == Held::Gone {
        m.take_gpu_data().unwrap();
    }
    w.resource_mut::<Assets<Mesh>>().add(m)
}

/// A reference's root under `parent`, and one shape of it.
fn shape(w: &mut World, parent: impl Into<Option<Entity>>, reference: Option<u32>, mesh: &Handle<Mesh>, material: &Handle<NifMaterial>, x: f32) -> (Entity, Entity) {
    let root = w.spawn_empty().id();
    if let Some(parent) = parent.into() {
        w.entity_mut(root).insert(ChildOf(parent));
    }
    if let Some(r) = reference {
        w.entity_mut(root).insert(RefVisual(r));
    }
    let at = GlobalTransform::from_translation(Vec3::new(x, 0.0, 0.0));
    let shape = w.spawn((ChildOf(root), Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), at, InheritedVisibility::VISIBLE)).id();
    (root, shape)
}

/// The default camera's exposure.
fn e_of() -> f32 {
    Exposure::default().exposure()
}

fn take(w: &mut World, cell: Entity) -> Result<(Observed, capture::Census), String> {
    w.run_system_once(move |c: Capture| c.take(cell, CELL, &CaptureLimits::default())).unwrap()
}

/// What is taken of one frame is that frame's: a door moved, a material edited under its handle,
/// a reference hidden. What is left out and why; copied arrays of a mesh that stays in the main
/// world, and meshes without a source, one still readable before its extraction: not copied.
#[test]
fn one_frame_is_taken_as_it_is() {
    let (mut w, cell) = world();
    let (cpu, gpu, fresh) = (mesh(&mut w, Held::Stays), mesh(&mut w, Held::Gone), mesh(&mut w, Held::Fresh));
    let image = w.resource_mut::<Assets<Image>>().add(Image::default());
    let opaque = material(&mut w, AlphaMode::Opaque, |m| m.base.base_color_texture = Some(image.clone()));
    let cut = material(&mut w, AlphaMode::Blend, |m| m.extension.alpha_cut = 0.5);
    let blended = material(&mut w, AlphaMode::Blend, |_| {});
    let added = material(&mut w, AlphaMode::Add, |_| {});
    let first = material(&mut w, AlphaMode::Opaque, |m| m.extension.first_person = true);
    let (_, door) = shape(&mut w, cell, Some(0x100), &cpu, &opaque, 1.0);
    let (hidden_root, hidden) = shape(&mut w, cell, Some(0x101), &cpu, &opaque, 2.0);
    shape(&mut w, cell, Some(0x102), &gpu, &cut, 3.0);
    shape(&mut w, cell, Some(0x103), &cpu, &blended, 4.0);
    shape(&mut w, cell, Some(0x104), &cpu, &added, 5.0);
    shape(&mut w, cell, Some(0x105), &cpu, &first, 6.0);
    shape(&mut w, cell, None, &cpu, &opaque, 7.0);
    let other = w.spawn(crate::world::CellEntity).id();
    shape(&mut w, other, Some(0x106), &cpu, &opaque, 8.0);
    let (_, ring) = shape(&mut w, cell, Some(0x107), &cpu, &opaque, 9.0);
    w.entity_mut(ring).insert(DrawOnly);
    let (_, skinned) = shape(&mut w, cell, Some(0x108), &cpu, &opaque, 10.0);
    w.entity_mut(skinned).insert(SkinnedMesh::default());
    // Made by a script: under no cell, and in.
    shape(&mut w, None, Some(0x109), &cpu, &opaque, 11.0);
    let (_, culled) = shape(&mut w, cell, Some(0x10A), &cpu, &opaque, 12.0);
    w.entity_mut(culled).insert((crate::rooms::RoomHidden(None), bevy::camera::visibility::RenderLayers::layer(29)));
    shape(&mut w, cell, Some(0x10B), &fresh, &opaque, 13.0);

    let (o, census) = take(&mut w, cell).unwrap();
    let mut refs: Vec<u32> = o.instances.iter().map(|s| s.reference).collect();
    refs.sort_unstable();
    assert_eq!(refs, [0x100, 0x101, 0x102, 0x109, 0x10A, 0x10B]);
    assert_eq!((census.candidates, census.taken, census.actors_and_effects, census.unseen, census.elsewhere, census.see_through), (13, 6, 2, 1, 2, 2));
    // One copied mesh shared by four, two without a source: lost surfaces, for the worker to judge.
    assert_eq!(o.meshes.len(), 3);
    assert_eq!(o.meshes.iter().filter(|m| matches!(m, MeshSeen::Live(a) if a.positions.len() == 24 && a.indices.len() == 36)).count(), 1);
    assert_eq!(o.meshes.iter().filter(|m| matches!(m, MeshSeen::Lost)).count(), 2);
    assert_eq!(census.live_bytes, 24 * (12 + 12 + 8) + 36 * 4);
    assert_eq!(o.textures, [TextureSeen::Lost("not in the texture caches".into())]);
    let cut_number = o.instances.iter().find(|s| s.reference == 0x102).unwrap().material;
    assert_eq!(o.materials[cut_number].cutoff, 0.5);
    assert_eq!(o.ambient, [0.2 * Exposure::default().exposure(), 0.3 * Exposure::default().exposure(), 0.4 * Exposure::default().exposure()]);

    // The next frame: the door has moved, the material is edited under its handle, a reference is hidden.
    *w.get_mut::<GlobalTransform>(door).unwrap() = GlobalTransform::from_translation(Vec3::new(1.0, 50.0, 0.0));
    w.resource_mut::<Assets<NifMaterial>>().get_mut(&opaque).unwrap().base.base_color = Color::linear_rgb(0.25, 0.5, 0.75);
    *w.get_mut::<InheritedVisibility>(hidden).unwrap() = InheritedVisibility::HIDDEN;
    let (o, _) = take(&mut w, cell).unwrap();
    let door = o.instances.iter().find(|s| s.reference == 0x100).unwrap();
    assert_eq!(door.world_from_local[1][3], 50.0);
    assert_eq!(o.materials[door.material].base, [0.25, 0.5, 0.75, 1.0]);
    assert!(o.instances.iter().all(|s| s.reference != 0x101), "{hidden_root:?} is hidden");
}

/// After a seamless door the room entered is drawn on slot B or C (#8339): its shapes are taken,
/// the place left's on slot A (no layers of their own) are not, and a room-culled one still is.
#[test]
fn interior_geometry_follows_the_active_place_slot() {
    use crate::place_layers::{PlaceSlots, Slot};
    use bevy::camera::visibility::RenderLayers;

    for current in [Slot::B, Slot::C] {
        let (mut w, cell) = world();
        w.insert_resource(PlaceSlots { current, staged: Some(Slot::A) });
        let camera = w.query_filtered::<Entity, With<crate::fly::FlyCam>>().single(&w).unwrap();
        w.entity_mut(camera).insert(RenderLayers::layer(current.place()));
        let mesh = mesh(&mut w, Held::Stays);
        let opaque = material(&mut w, AlphaMode::Opaque, |_| {});
        let other = w.spawn(crate::world::CellEntity).id();

        let (_, active) = shape(&mut w, cell, Some(0x100), &mesh, &opaque, 1.0);
        w.entity_mut(active).insert(RenderLayers::layer(current.place()));
        let (_, room_hidden) = shape(&mut w, cell, Some(0x101), &mesh, &opaque, 2.0);
        w.entity_mut(room_hidden).insert((crate::rooms::RoomHidden(Some(RenderLayers::layer(current.place()))), RenderLayers::none()));
        shape(&mut w, cell, Some(0x102), &mesh, &opaque, 3.0);
        shape(&mut w, other, Some(0x103), &mesh, &opaque, 4.0);
        let (_, left_hidden) = shape(&mut w, other, Some(0x104), &mesh, &opaque, 5.0);
        w.entity_mut(left_hidden).insert((crate::rooms::RoomHidden(None), RenderLayers::none()));

        let (observed, census) = take(&mut w, cell).unwrap();
        let mut refs: Vec<_> = observed.instances.iter().map(|s| s.reference).collect();
        refs.sort_unstable();
        assert_eq!(refs, [0x100, 0x101], "{current:?}");
        assert_eq!((census.unseen, census.elsewhere), (2, 1), "{current:?}");
    }
}

/// Both texture slots resolve against the same frame and share an image number when they match.
#[test]
fn glow_is_captured_from_the_current_drawn_material() {
    let (mut w, cell) = world();
    let mesh = mesh(&mut w, Held::Stays);
    let base = w.resource_mut::<Assets<Image>>().add(Image::default());
    let glow = w.resource_mut::<Assets<Image>>().add(Image::default());
    let handle = material(&mut w, AlphaMode::Opaque, |m| {
        m.base.base_color_texture = Some(base.clone());
        m.base.emissive_texture = Some(glow);
        m.base.emissive = LinearRgba::rgb(0.125, 0.25, 2.0);
    });
    shape(&mut w, cell, Some(0x100), &mesh, &handle, 1.0);
    let (first, _) = take(&mut w, cell).unwrap();
    let m = first.materials[0];
    assert_eq!((first.textures.len(), m.texture, m.glow, m.emission), (2, Some(0), Some(1), [0.125, 0.25, 2.0]));
    {
        let mut materials = w.resource_mut::<Assets<NifMaterial>>();
        let mut drawn = materials.get_mut(&handle).unwrap();
        drawn.base.emissive = LinearRgba::rgb(0.0, 0.1, 0.75);
        drawn.base.emissive_texture = Some(base);
    }
    let (next, _) = take(&mut w, cell).unwrap();
    let m = next.materials[0];
    assert_eq!((next.textures.len(), m.texture, m.glow, m.emission), (1, Some(0), Some(0), [0.0, 0.1, 0.75]));
}

/// Lamps that shine, in display values, a moving one at its middle; a spot's cone; lights that
/// follow the player or live a moment, and directionals of another layer, left out; the display
/// sum's mark, a shape too deep, and every limit.
#[test]
fn the_light_and_the_limits() {
    let (mut w, cell) = world();
    let at = |x: f32| GlobalTransform::from_translation(Vec3::new(x, 1.0, 2.0));
    let moving = MovingLight { motion: LightMotion::Flicker, full: 900.0, seed: 0.0 };
    w.spawn((PointLight { color: Color::WHITE, intensity: 100.0, range: 256.0, ..default() }, at(1.0), InheritedVisibility::VISIBLE, moving));
    w.spawn((SpotLight { color: Color::WHITE, intensity: 100.0, range: 128.0, inner_angle: 0.25, outer_angle: 0.5, ..default() }, at(2.0), InheritedVisibility::VISIBLE));
    w.spawn((PointLight::default(), at(3.0), InheritedVisibility::HIDDEN));
    w.spawn((PointLight::default(), at(4.0), InheritedVisibility::VISIBLE, ShadowSource(SourceKind::MuzzleFlash)));
    w.spawn((PointLight::default(), at(5.0), InheritedVisibility::VISIBLE, ShadowSource(SourceKind::Explosion)));
    w.spawn((SpotLight::default(), at(6.0), InheritedVisibility::VISIBLE, crate::flashlight::PlayerFlashlight));
    let sun = DirectionalLight { illuminance: 2.0 * PI, ..default() };
    w.spawn((sun, GlobalTransform::IDENTITY, InheritedVisibility::VISIBLE));
    w.spawn((sun, GlobalTransform::IDENTITY, InheritedVisibility::VISIBLE, bevy::camera::visibility::RenderLayers::layer(5)));
    w.spawn((sun, GlobalTransform::IDENTITY, InheritedVisibility::VISIBLE, crate::player_body::ArmsShade));
    w.spawn((PointLight::default(), at(7.0), InheritedVisibility::VISIBLE, nvf_play::photo_lights::PhotoLightSource(0)));
    // Lights a script attached: to an actor's node and to the player's go with them, to a placed
    // object of the room it stays.
    let attached = || (PointLight::default(), InheritedVisibility::VISIBLE, ShadowSource(SourceKind::Attached));
    let player = w.spawn((ChildOf(cell), RefVisual(0x14))).id();
    w.spawn((attached(), at(8.0), ChildOf(player)));
    let shelf = w.spawn((ChildOf(cell), RefVisual(0x200))).id();
    let node = w.spawn(ChildOf(shelf)).id();
    w.spawn((attached(), at(9.0), ChildOf(node)));
    // As the player's rigs are drawn: under the world's root, no reference or rig above the
    // bone; the mirror marked the light when it attached it.
    let player_root = w.spawn(crate::world::WorldRoot).id();
    let bone = w.spawn(ChildOf(player_root)).id();
    w.spawn((attached(), at(10.0), ChildOf(bone), crate::nif_mirror::OnActor));
    let (o, census) = take(&mut w, cell).unwrap();
    assert_eq!((o.lamps.len(), o.directionals.len(), census.transient), (3, 1, 7));
    assert!(o.lamps.iter().any(|l| l.position[0] == 9.0) && o.lamps.iter().all(|l| l.position[0] != 8.0));
    assert!(o.directionals[0].display.0.iter().all(|c| (c - 2.0 * e_of()).abs() <= 1e-6 * c));
    let e = Exposure::default().exposure();
    let point = o.lamps.iter().find(|l| l.position[0] == 1.0).unwrap();
    assert!((point.display[0] - 900.0 * 0.9 * e / (4.0 * PI * PI)).abs() <= 1e-6 * point.display[0] && point.range == 256.0);
    let spot = o.lamps.iter().find(|l| l.cone.is_some()).unwrap();
    assert_eq!(spot.cone, Some(([0.0, 0.0, -1.0], 0.25, 0.5)));
    assert_eq!((held_intensity(5.0, None), LightMotion::Pulse.mean(), LightMotion::FlickerSlow.mean()), (5.0, 0.75, 0.9));

    let limited = |w: &mut World, limits: CaptureLimits| w.run_system_once(move |c: Capture| c.take(cell, CELL, &limits)).unwrap().unwrap_err();
    assert_eq!(limited(&mut w, CaptureLimits { lamps: 1, ..default() }), "more than 1 lamps and directionals");
    assert_eq!(limited(&mut w, CaptureLimits { lamps: 3, ..default() }), "more than 3 lamps and directionals");
    let (cpu, opaque) = (mesh(&mut w, Held::Stays), material(&mut w, AlphaMode::Opaque, |_| {}));
    shape(&mut w, cell, Some(0x100), &cpu, &opaque, 0.0);
    shape(&mut w, cell, Some(0x101), &cpu, &opaque, 1.0);
    assert_eq!(limited(&mut w, CaptureLimits { candidates: 1, ..default() }), "more than 1 shapes with a NIF material");
    assert_eq!(limited(&mut w, CaptureLimits { live_bytes: 100, ..default() }), "more than 100 bytes of arrays still on the CPU");
    let (_, nan) = shape(&mut w, cell, Some(0x102), &cpu, &opaque, f32::NAN);
    assert_eq!(limited(&mut w, default()), "reference 0x00000102: a transform that is no number");
    w.entity_mut(nan).despawn();
    // 64 entities between a shape and its cell: too deep to be sure what it is under.
    let mut parent = cell;
    for _ in 0..63 {
        parent = w.spawn(ChildOf(parent)).id();
    }
    let (_, deep) = shape(&mut w, parent, Some(0x103), &cpu, &opaque, 2.0);
    assert_eq!(limited(&mut w, default()), "a shape or lamp more than 64 entities below its root");
    w.entity_mut(deep).despawn();
    w.resource_mut::<GlobalAmbientLight>().color = Color::WHITE;
    assert_eq!(limited(&mut w, default()), "the ambient light does not carry the display sum's mark");
}

/// A world whose cell has a line of `below` entities, a shallow shape hanging from its 10th and a
/// deep one from its last, spawned in either order; what the capture says.
fn line_of(below: usize, deep_first: bool) -> Result<usize, String> {
    let (mut w, cell) = world();
    let (cpu, opaque) = (mesh(&mut w, Held::Stays), material(&mut w, AlphaMode::Opaque, |_| {}));
    let mut line = vec![cell];
    for _ in 0..below {
        let next = w.spawn(ChildOf(*line.last().unwrap())).id();
        line.push(next);
    }
    let hang = |w: &mut World, at: Entity, r: u32| {
        shape(w, at, Some(r), &cpu, &opaque, 0.0);
    };
    if deep_first {
        hang(&mut w, line[below], 0x1);
        hang(&mut w, line[10], 0x2);
    } else {
        hang(&mut w, line[10], 0x2);
        hang(&mut w, line[below], 0x1);
    }
    take(&mut w, cell).map(|(o, _)| o.instances.len())
}

/// How deep a shape may be does not depend on which shape is climbed first: 64 entities above it
/// are allowed (the cell, `below` of the line, its reference's root), 65 are not.
#[test]
fn depth_does_not_depend_on_order() {
    for deep_first in [true, false] {
        assert_eq!(line_of(62, deep_first), Ok(2), "deep first: {deep_first}");
        assert_eq!(line_of(63, deep_first), Err("a shape or lamp more than 64 entities below its root".into()), "deep first: {deep_first}");
    }
}

/// A shape 64 deep that is an attached lamp too is climbed as a shape, then found again as a lamp:
/// the same answer, in.
#[test]
fn a_shape_asked_again_as_a_lamp_is_as_deep() {
    let (mut w, cell) = world();
    let (cpu, opaque) = (mesh(&mut w, Held::Stays), material(&mut w, AlphaMode::Opaque, |_| {}));
    let mut parent = cell;
    for _ in 0..62 {
        parent = w.spawn(ChildOf(parent)).id();
    }
    let (_, both) = shape(&mut w, parent, Some(0x300), &cpu, &opaque, 0.0);
    w.entity_mut(both).insert((PointLight::default(), ShadowSource(SourceKind::Attached)));
    let (o, census) = take(&mut w, cell).unwrap();
    assert_eq!((o.instances.len(), o.lamps.len(), census.transient), (1, 1, 0));
}

/// Wait, at most a minute, until the worker has finished.
fn finished<T: Send + 'static>(worker: &mut Worker<T>, current: Option<Place>) -> Polled<T> {
    let start = std::time::Instant::now();
    loop {
        match worker.poll(current) {
            Polled::Busy => assert!(start.elapsed() < Duration::from_secs(60), "the worker ends"),
            other => return other,
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A travel while the worker is blocked: it is told to stop, nothing is joined, no second one
/// starts, and what it gives afterwards is dropped; then the current visit gets its own. A panic is
/// a result of its own.
#[test]
fn a_travel_drops_a_blocked_workers_result() {
    let mut worker: Worker<u32> = Worker::default();
    let (release, wait) = channel::<()>();
    let (told, heard) = channel::<bool>();
    worker
        .start(place(1), move |cancel| {
            wait.recv().unwrap();
            told.send(cancel()).unwrap();
            1
        })
        .unwrap();
    assert_eq!(worker.poll(Some(place(1))), Polled::Busy);
    // Another visit to the same cell.
    assert_eq!(worker.poll(Some(place(2))), Polled::Busy);
    assert_eq!(worker.start(place(2), |_| 2), Err("the worker is busy".into()));
    // Back where it began: still the cancelled one's.
    assert_eq!(worker.poll(Some(place(1))), Polled::Busy);
    release.send(()).unwrap();
    assert!(heard.recv().unwrap(), "it was told to stop");
    assert_eq!(finished(&mut worker, Some(place(1))), Polled::Stale);
    assert_eq!(worker.poll(Some(place(2))), Polled::Idle);
    worker.start(place(2), |cancel| u32::from(!cancel()) * 2).unwrap();
    assert_eq!(finished(&mut worker, Some(place(2))), Polled::Done(Ok(2)));
    worker.start(place(2), |_| panic!("made to fail")).unwrap();
    assert_eq!(finished(&mut worker, Some(place(2))), Polled::Done(Err("made to fail".into())));
}

/// Without the aid nothing of it is in the app: no resource, no system.
#[test]
fn the_plugin_is_absent_without_the_aid() {
    let systems = |app: &mut App| app.get_schedule_mut(Last).map_or(0, |s| s.systems_len());
    let mut app = App::new();
    let before = systems(&mut app);
    add(&mut app, false);
    assert!(!app.world().contains_resource::<Aid>());
    assert_eq!(systems(&mut app), before);
    add(&mut app, true);
    assert!(app.world().contains_resource::<Aid>());
    assert_eq!(systems(&mut app), before + 1);
}

/// The dump's texture is one chain from the first level read, zeros where a level is not read.
#[test]
fn a_dumped_texture_is_one_chain() {
    let level = |side: usize, v: u8| nvf_rtgi::Level { width: side, height: side / 2, texels: vec![[v; 4]; side * side / 2] };
    let t = Texture { levels: vec![level(8, 1), level(2, 2)], srgb: true, wrap: [nvf_rtgi::Wrap::Repeat; 2] };
    let (w, h, mips, data) = dump::chain(&t).unwrap();
    assert_eq!((w, h, mips, data.len()), (8, 4, 3, 4 * (32 + 8 + 2)));
    assert!(data[..128].iter().all(|b| *b == 1) && data[128..160].iter().all(|b| *b == 0) && data[160..].iter().all(|b| *b == 2));
    let broken = Texture { levels: vec![level(8, 1), level(16, 2)], ..t.clone() };
    assert!(dump::chain(&broken).is_none());
}

/// A visit's dump is a whole pair in a folder of its own, published by one rename; another of the
/// same visit gets a fresh folder, and no stage is left behind.
#[test]
fn a_dump_is_a_whole_pair_of_its_visit() {
    let folder = std::env::temp_dir().join(format!("nvf-rtgi-collect-dump-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let mesh = nvf_rtgi::Mesh { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], indices: vec![0, 1, 2], ..default() };
    let floor = vec![[nvf_rtgi::V3([0.0; 3]), nvf_rtgi::V3([1.0, 0.0, 0.0]), nvf_rtgi::V3([0.0, 0.0, 1.0])]];
    let scene = nvf_rtgi::SceneInput { meshes: vec![mesh], instances: vec![nvf_rtgi::Instance { mesh: 0, material: 0, world_from_local: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] }], materials: vec![default()], textures: vec![None] };
    let c = Collected { scene, emission_samples: Vec::new(), light: default(), lamps: Vec::new(), floor, rooms: Vec::new(), seeds: default(), tally: default(), parts: Vec::new() };
    for _ in 0..2 {
        dump::publish(&folder, place(3), &c).unwrap();
    }
    let listed = |dir: &std::path::Path| {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    let key = format!("{CELL:08X}-visit-3-game-0000000000000007");
    assert_eq!(listed(&folder), [key.clone(), format!("{key}-2")]);
    let dir = folder.join(&key);
    assert_eq!(listed(&dir), ["scene.bin", "scene.json"]);
    assert_eq!(listed(&folder.join(format!("{key}-2"))), ["scene.bin", "scene.json"]);
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("scene.json")).unwrap()).unwrap();
    assert_eq!((doc["schema"].as_str(), doc["bin_bytes"].as_u64()), (Some("nvf.scene-dump/1"), Some(std::fs::metadata(dir.join("scene.bin")).unwrap().len())));
    let _ = std::fs::remove_dir_all(&folder);
}
