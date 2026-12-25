use super::*;

const LIGHTINGS: [Lighting; 2] = [Lighting::Display, Lighting::Physical];
const VIEWS: [ViewKind; 7] = [ViewKind::World, ViewKind::Scope, ViewKind::ModRtt, ViewKind::WaterMirror, ViewKind::SceneCapture, ViewKind::RoomProbe, ViewKind::OwnCube];

/// Every key: 2 lightings x 7 views x 2^3 rows x 2 (a reflecting set or not).
fn all_keys() -> Vec<Key> {
    let mut keys = Vec::new();
    for lighting in LIGHTINGS {
        for view in VIEWS {
            for bits in 0..16u8 {
                let rows = Rows { reflections: bits & 1 != 0, authored: bits & 2 != 0, scene: bits & 4 != 0 };
                keys.push(Key { lighting, view, rows, reflecting_sets: bits & 8 != 0 });
            }
        }
    }
    keys
}

/// The table as the slice's plan writes it down (graphics-enhanced.md §3.29), row by row: the
/// lighting (none: both), the views, the condition on (`on`, `scene`) and the pairs.
type Row = (Option<Lighting>, &'static [ViewKind], fn(bool, bool) -> bool, &'static [Pair]);

/// Slice 3a (the scene capture under Physical lighting) split the Physical world camera's `on`
/// row by `scene` and the Physical row of the capture camera and the room probes in two; the
/// Display and own-cube rows are slice 1's.
fn written_rows() -> [Row; 13] {
    use Diffuse::{Black, Sky};
    use Lighting::{Display, Physical};
    use ViewKind::*;
    [
        (Some(Display), &[World], |on, _| !on, &[]),
        (Some(Display), &[World], |on, scene| on && !scene, &[(Black, Specular::Analytic)]),
        (Some(Display), &[World], |on, scene| on && scene, &[(Black, Specular::Captured), (Black, Specular::Analytic)]),
        (Some(Display), &[Scope, ModRtt, WaterMirror, SceneCapture], |_, _| true, &[]),
        (Some(Display), &[RoomProbe], |on, _| on, &[(Black, Specular::Analytic)]),
        (Some(Display), &[RoomProbe], |on, _| !on, &[]),
        (Some(Physical), &[World], |on, scene| on && !scene, &[(Sky, Specular::Analytic), (Sky, Specular::Sky), (Black, Specular::Analytic)]),
        (Some(Physical), &[World], |on, scene| on && scene, &[(Sky, Specular::Captured), (Sky, Specular::Analytic), (Sky, Specular::Sky), (Black, Specular::Analytic)]),
        (Some(Physical), &[World], |on, _| !on, &[(Sky, Specular::Sky)]),
        (Some(Physical), &[Scope, ModRtt, WaterMirror], |_, _| true, &[(Sky, Specular::Sky)]),
        (Some(Physical), &[SceneCapture], |_, _| true, &[(Sky, Specular::Sky)]),
        (Some(Physical), &[RoomProbe], |_, _| true, &[]),
        (None, &[OwnCube], |_, _| true, &[(Black, Specular::Analytic)]),
    ]
}

/// Every key falls under exactly one written row, and the table gives that row's pairs.
#[test]
fn the_table_is_the_written_rows_over_every_key() {
    let rows = written_rows();
    let keys = all_keys();
    assert_eq!(keys.len(), 2 * VIEWS.len() * 8 * 2);
    for key in keys {
        let on = key.rows.reflections && key.rows.authored && key.reflecting_sets;
        assert_eq!(key.on(), on, "{key:?}");
        let matching: Vec<&Row> = rows
            .iter()
            .filter(|(lighting, views, condition, _)| lighting.is_none_or(|l| l == key.lighting) && views.contains(&key.view) && condition(on, key.rows.scene))
            .collect();
        assert_eq!(matching.len(), 1, "one written row for {key:?}");
        assert_eq!(table(key), matching[0].3, "{key:?}");
    }
}

/// Reflections off (a row off or no reflecting set in the mount), the world camera never holds
/// a cube's specular, in either lighting: what main did with no cube made (reflection_sky.rs
/// `decide`).
#[test]
fn no_cube_on_the_world_camera_without_reflections_on() {
    for key in all_keys().into_iter().filter(|k| k.view == ViewKind::World && !k.on()) {
        assert!(table(key).iter().all(|(_, s)| *s == Specular::Sky), "{key:?}: {:?}", table(key));
    }
}

/// Under Physical lighting the world camera's black pair comes only after the sky's own pair,
/// which needs nothing but the sky's cubes: the synthetic pair never takes the place of the
/// sky's diffuse light while the sky has published it.
#[test]
fn the_physical_world_camera_never_prefers_black_to_the_sky() {
    for key in all_keys().into_iter().filter(|k| k.lighting == Lighting::Physical && k.view == ViewKind::World) {
        let pairs = table(key);
        let sky = pairs.iter().position(|p| *p == (Diffuse::Sky, Specular::Sky)).expect("the sky's pair");
        for (i, (diffuse, _)) in pairs.iter().enumerate() {
            if *diffuse == Diffuse::Black {
                assert!(i > sky, "{key:?}: {pairs:?}");
            }
        }
    }
}

/// Slice 3a: the capture camera never holds the synthetic cube or a capture, in any key (so a
/// capture never sees itself, and an authored surface in it reads no cube of the view's).
#[test]
fn the_capture_camera_never_holds_a_capture_or_a_synthetic_cube() {
    for key in all_keys().into_iter().filter(|k| k.view == ViewKind::SceneCapture) {
        assert!(table(key).iter().all(|(_, s)| *s == Specular::Sky), "{key:?}: {:?}", table(key));
    }
}

/// Slice 3a: the capture camera is lit under Physical lighting whatever the rows, and never with
/// the display-value lighting (scene_cube.rs `drive` holds its faces for the light by this).
#[test]
fn the_capture_camera_is_lit_under_physical_lighting_only() {
    for key in all_keys().into_iter().filter(|k| k.view == ViewKind::SceneCapture) {
        let run = EnvironmentLightRun { lighting: key.lighting, rows: key.rows, reflecting_sets: key.reflecting_sets, gate: installed };
        assert_eq!(run.capture_lit(), key.lighting == Lighting::Physical, "{key:?}");
    }
}

/// Slice 3a: the sky's diffuse with a capture is in the Physical world camera's row only, and
/// only with reflections on and the scene cube installed; the black diffuse with a capture
/// only in the display-value lighting's.
#[test]
fn a_capture_pairs_only_with_the_skys_diffuse_where_the_scene_cube_is_installed() {
    for key in all_keys() {
        let pairs = table(key);
        let physical_scene = key.lighting == Lighting::Physical && key.view == ViewKind::World && key.on() && key.rows.scene;
        assert_eq!(pairs.contains(&(Diffuse::Sky, Specular::Captured)), physical_scene, "{key:?}: {pairs:?}");
        let display_scene = key.lighting == Lighting::Display && key.view == ViewKind::World && key.on() && key.rows.scene;
        assert_eq!(pairs.contains(&(Diffuse::Black, Specular::Captured)), display_scene, "{key:?}: {pairs:?}");
    }
}

/// Only the sky's own pair takes the preset's scale; every pair holding a cube's specular keeps
/// the unit, exactly, and so does the capture camera's sky pair (slice 3a; module notes,
/// "Intensity"), while the water mirror's still takes a dimming scale.
#[test]
fn every_pair_but_the_skys_own_keeps_the_unit() {
    let unit = light_unit();
    for scale in [0.0, 0.6, 1.0, 2.0] {
        for pair in [(Diffuse::Sky, Specular::Analytic), (Diffuse::Black, Specular::Analytic), (Diffuse::Black, Specular::Captured), (Diffuse::Sky, Specular::Captured)] {
            assert_eq!(intensity(ViewKind::World, pair, scale), (unit, true), "{pair:?} {scale}");
        }
        assert_eq!(intensity(ViewKind::SceneCapture, (Diffuse::Sky, Specular::Sky), scale), (unit, true), "the capture camera at {scale}");
    }
    assert_eq!(intensity(ViewKind::World, (Diffuse::Sky, Specular::Sky), 0.6), (unit * 0.6, false));
    assert_eq!(intensity(ViewKind::World, (Diffuse::Sky, Specular::Sky), 2.0), (unit, true));
    assert_eq!(intensity(ViewKind::WaterMirror, (Diffuse::Sky, Specular::Sky), 0.6), (unit * 0.6, false));
}

/// Slice 3a: the sky's diffuse with a capture needs the sky's cubes, the gate, a cube on the
/// view and the capture bound on it, each.
#[test]
fn the_skys_diffuse_with_a_capture_needs_all_four() {
    let mut images = Assets::<Image>::default();
    let (d, s, shown) = (images.add(Image::default()), images.add(Image::default()), images.add(Image::default()));
    let cube = ReflectionCube::new(&mut images);
    let pair = (Diffuse::Sky, Specular::Captured);
    let all = Avail { sky: Some((&d, &s)), cube: Some(&cube), gate: true, latched: false, captured: Some(&shown) };
    assert!(all.has(pair));
    assert_eq!(all.compose(pair), Some((d.clone(), shown.clone())), "the sky's diffuse, the shown cube's specular");
    for (without, what) in [(Avail { sky: None, ..all }, "the sky"), (Avail { gate: false, ..all }, "the gate"), (Avail { cube: None, ..all }, "a cube"), (Avail { captured: None, ..all }, "the bind")] {
        assert!(!without.has(pair), "without {what}");
    }
    assert!(!all.has((Diffuse::Black, Specular::Sky)), "never given");
}

/// The paired line is told when the synthetic specular takes the sky's on a view with a light,
/// never on a fall-back from a capture (slice 3a), a first insert or a pair kept.
#[test]
fn the_paired_line_is_not_told_on_a_fall_back_from_a_capture() {
    let (sky, paired, captured) = (Some((Diffuse::Sky, Specular::Sky)), Some((Diffuse::Sky, Specular::Analytic)), Some((Diffuse::Sky, Specular::Captured)));
    assert!(tells_pairing(true, sky, paired));
    assert!(tells_pairing(true, Some((Diffuse::Black, Specular::Analytic)), paired), "after the sky's first rebuild");
    assert!(!tells_pairing(true, captured, paired), "a fall-back from the capture");
    assert!(!tells_pairing(false, None, paired), "a first insert");
    assert!(!tells_pairing(true, paired, paired), "kept");
    assert!(!tells_pairing(true, paired, captured), "the capture bound");
}

/// Review of #6124: a view whose reflection cube is paired keeps the cube's unit intensity
/// under any visual preset; an unpaired view takes the preset's scale where it dims, and
/// is held at the unit where it would brighten ([`UNPAIRED_IBL_SCALE_MAX`]: no view is lit
/// brighter by the sky without a pack than with one). With the default preset (scale 1)
/// both are the unit, exactly.
#[test]
fn a_paired_view_keeps_the_unit_intensity_and_an_unpaired_one_takes_a_dimming_preset_scale() {
    let unit = light_unit();
    assert_eq!(view_ibl_intensity(1.0, false), (unit, true));
    assert_eq!(view_ibl_intensity(1.0, true), (unit, true));
    assert_eq!(view_ibl_intensity(1.5, true), (unit, true));
    assert_eq!(view_ibl_intensity(0.0, true), (unit, true));
    assert_eq!(view_ibl_intensity(0.6, false), (unit * 0.6, false));
    assert_eq!(view_ibl_intensity(0.0, false), (0.0, false));
    // A brightening preset (sky × ambient up to 4, physical_ibl.rs `ibl_preset_scale`) without
    // a paired cube: held at the paired view's unit, exactly.
    for scale in [1.0001, 1.5, 4.0] {
        assert_eq!(view_ibl_intensity(scale, false), (unit, true), "{scale}");
        assert!(view_ibl_intensity(scale, false).0 <= view_ibl_intensity(scale, true).0);
    }
}

/// A visual preset's blend moves the intensity a little each step: written only past a
/// thousandth of it, while Default (no scale) always lands on the unscaled value exactly.
#[test]
fn ibl_intensity_writes_on_a_relative_step_and_lands_exactly_on_default() {
    let unit = light_unit();
    assert!(unit > 100.0, "{unit}");
    // Default: any difference is written, none is not.
    assert!(!ibl_intensity_needs_write(unit, unit, true));
    assert!(ibl_intensity_needs_write(unit * 1.0001, unit, true));
    assert!(ibl_intensity_needs_write(unit * 0.5, unit, true));
    // Scaled: a creep of a ten-thousandth (≈0.1 at ~1,000, over the old absolute 1e-3) is not
    // written; a step past a thousandth is, up or down.
    let scaled = unit * 0.8;
    assert!(!ibl_intensity_needs_write(scaled, scaled * 1.0001, false));
    assert!(!ibl_intensity_needs_write(scaled, scaled * 0.9999, false));
    assert!(ibl_intensity_needs_write(scaled, scaled * 1.002, false));
    assert!(ibl_intensity_needs_write(scaled, scaled * 0.998, false));
    // To and from zero (a preset's 0) is a change; zero to zero is not.
    assert!(ibl_intensity_needs_write(scaled, 0.0, false));
    assert!(ibl_intensity_needs_write(0.0, scaled, false));
    assert!(!ibl_intensity_needs_write(0.0, 0.0, false));
    // A value that is not finite is always replaced.
    assert!(ibl_intensity_needs_write(f32::NAN, scaled, false));
    assert!(ibl_intensity_needs_write(f32::NAN, unit, true));
}

// The writer ([`write_lights`]): an `App` with no render world; the gate given by the run, so no
// test touches the process-wide one.

use bevy::light::LightProbe;
use nvf_assets::reflection_cube::test_support::mark_uploaded;

fn installed() -> GateState {
    GateState::Installed
}

fn pending() -> GateState {
    GateState::Pending
}

fn failed() -> GateState {
    GateState::Failed
}

/// An app with the writer for `lighting`, reflections `on` (both rows and a reflecting set)
/// and the scene cube installed or not.
fn writer_app(lighting: Lighting, on: bool, scene: bool, gate: fn() -> GateState) -> App {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>().add_plugins(EnvironmentLightPlugin(EnvironmentLightRun {
        lighting,
        rows: Rows { reflections: on, authored: on, scene },
        reflecting_sets: on,
        gate,
    }));
    app
}

fn new_cube(app: &mut App) -> ReflectionCube {
    ReflectionCube::new(&mut app.world_mut().resource_mut::<Assets<Image>>())
}

/// A cube with one fill, not yet on the GPU.
fn filled_cube(app: &mut App) -> ReflectionCube {
    let mut cube = new_cube(app);
    cube.fill(|_, _| Vec3::splat(0.5));
    cube
}

fn world_camera(app: &mut App) -> Entity {
    app.world_mut().spawn((Camera3d::default(), FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 })).id()
}

fn cube_of(app: &App, e: Entity) -> ReflectionCube {
    app.world().get::<ReflectionCube>(e).expect("a cube").clone()
}

/// The render world's write of the entity's last fill.
fn upload(app: &App, e: Entity) {
    mark_uploaded(app.world().get::<ReflectionCube>(e).expect("a cube"));
}

/// A new fill of the entity's cube, not yet written.
fn refill(app: &mut App, e: Entity, value: f32) {
    app.world_mut().get_mut::<ReflectionCube>(e).expect("a cube").fill(move |_, _| Vec3::splat(value));
}

fn light(app: &App, e: Entity) -> Option<EnvironmentMapLight> {
    app.world().get::<EnvironmentMapLight>(e).cloned()
}

/// The sky's cubes published as physical_ibl.rs publishes them, at the preset's `scale`.
fn publish_sky(app: &mut App, scale: f32) -> (Handle<Image>, Handle<Image>) {
    let cubes = {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        (images.add(Image::default()), images.add(Image::default()))
    };
    *app.world_mut().resource_mut::<SkyLight>() = SkyLight { cubes: Some(cubes.clone()), rebuilds: 1, scale };
    cubes
}

#[test]
fn views_are_told_apart_world_camera_first() {
    assert_eq!(classify(true, true, true, true, true, true, false), Some(ViewKind::World));
    assert_eq!(classify(false, true, true, false, false, true, false), Some(ViewKind::WaterMirror));
    assert_eq!(classify(false, false, true, false, false, false, false), Some(ViewKind::Scope));
    assert_eq!(classify(false, false, false, true, false, false, false), Some(ViewKind::SceneCapture));
    assert_eq!(classify(false, false, false, false, true, false, false), Some(ViewKind::RoomProbe));
    assert_eq!(classify(false, false, false, false, false, true, false), Some(ViewKind::OwnCube));
    assert_eq!(classify(false, false, false, false, false, false, true), Some(ViewKind::ModRtt));
    assert_eq!(classify(false, false, false, false, false, false, false), None, "a minigame's or menu's camera");
}

#[test]
fn the_first_available_pair_of_the_row_is_chosen() {
    let mut images = Assets::<Image>::default();
    let (d, s) = (images.add(Image::default()), images.add(Image::default()));
    let mut cube = ReflectionCube::new(&mut images);
    let row = [(Diffuse::Sky, Specular::Analytic), (Diffuse::Sky, Specular::Sky), (Diffuse::Black, Specular::Analytic)];
    let none = Avail::default();
    assert_eq!(choose(&row, &none), None);
    let sky = Avail { sky: Some((&d, &s)), gate: true, ..default() };
    assert_eq!(choose(&row, &sky), Some((Diffuse::Sky, Specular::Sky)));
    cube.fill(|_, _| Vec3::ONE);
    mark_uploaded(&cube);
    let paired = Avail { cube: Some(&cube), ..sky };
    assert_eq!(choose(&row, &paired), Some((Diffuse::Sky, Specular::Analytic)));
    assert_eq!(paired.compose((Diffuse::Sky, Specular::Analytic)), Some((d.clone(), cube.specular.clone())));
    let no_sky = Avail { sky: None, ..paired };
    assert_eq!(choose(&row, &no_sky), Some((Diffuse::Black, Specular::Analytic)), "before the sky's first rebuild");
    assert_eq!(no_sky.compose((Diffuse::Black, Specular::Analytic)), Some((cube.diffuse.clone(), cube.specular.clone())));
    assert_eq!(no_sky.compose((Diffuse::Sky, Specular::Sky)), None);
}

/// Display lighting (#2981): the world camera's light waits for the cube's first fill on the
/// GPU, then holds the synthetic pair at `light_unit()` and keeps it through a refill not yet
/// written and through a fade (the latch: main never took it off).
#[test]
fn a_display_world_camera_attaches_once_ready_and_keeps_its_cube() {
    let mut app = writer_app(Lighting::Display, true, false, installed);
    let camera = world_camera(&mut app);
    app.update();
    assert!(light(&app, camera).is_none(), "no cube, no light");
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert(cube);
    app.update();
    assert!(light(&app, camera).is_none(), "the fill is not on the GPU");
    upload(&app, camera);
    app.update();
    let cube = cube_of(&app, camera);
    let env = light(&app, camera).expect("attached");
    assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (cube.diffuse.clone(), cube.specular.clone(), light_unit()));
    assert_eq!((env.rotation, env.affects_lightmapped_mesh_diffuse), (Quat::IDENTITY, true));
    refill(&mut app, camera, 0.2);
    assert!(!cube_of(&app, camera).ready());
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(cube.specular.clone()), "kept through a refill");
    upload(&app, camera);
    let target = nvf_assets::reflection_cube::specular_levels(|_, _| Vec3::splat(0.8));
    app.world_mut().get_mut::<ReflectionCube>(camera).unwrap().fade_to(target, 0.5);
    app.world_mut().get_mut::<ReflectionCube>(camera).unwrap().advance_fade(0.1);
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(cube.specular.clone()), "kept through a fade");
}

/// Display lighting with reflections off, or the gate not installed: no light on the world
/// camera, whatever it carries.
#[test]
fn no_display_light_without_reflections_or_the_gate() {
    let cases: [(bool, fn() -> GateState); 3] = [(false, installed), (true, pending), (true, failed)];
    for (on, gate) in cases {
        let mut app = writer_app(Lighting::Display, on, false, gate);
        let camera = world_camera(&mut app);
        let cube = filled_cube(&mut app);
        app.world_mut().entity_mut(camera).insert(cube);
        upload(&app, camera);
        app.update();
        app.update();
        assert!(light(&app, camera).is_none(), "on={on} gate={:?}", gate());
    }
}

/// The gate failed: the error is told once, and only when a view has a cube.
#[test]
fn a_failed_gate_is_told_once() {
    let mut app = writer_app(Lighting::Display, true, false, failed);
    world_camera(&mut app);
    app.update();
    assert_eq!(app.world().resource::<EnvironmentLight>().gate_told, 0, "no cube yet");
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert(cube);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<EnvironmentLight>().gate_told, 1, "told once in three frames");
}

/// The scene capture (#6035): bound, the world camera holds the shown cube beside the synthetic
/// pair's black diffuse at `light_unit()`; a fall-back shows the synthetic cube again at once,
/// though its refill is not written (as scene_cube.rs's fall-backs did); without a cube, no
/// light.
#[test]
fn the_capture_binds_with_black_diffuse_and_falls_back_to_the_synthetic_cube() {
    let mut app = writer_app(Lighting::Display, true, true, installed);
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert(cube);
    upload(&app, camera);
    app.update();
    let cube = cube_of(&app, camera);
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(cube.specular.clone()), "the synthetic cube first");
    let shown = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown.clone()));
    app.update();
    let env = light(&app, camera).expect("bound");
    assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (cube.diffuse.clone(), shown.clone(), light_unit()));
    // A capture bound on another camera is not this one's.
    let other = world_camera(&mut app);
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((other, shown.clone()));
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(cube.specular.clone()));
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown.clone()));
    app.update();
    // A refill not yet written, then the room changes: the synthetic cube at once.
    refill(&mut app, camera, 0.3);
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(shown.clone()), "the capture stays through a synthetic refill");
    app.world_mut().resource_mut::<CapturedLight>().bound = None;
    app.update();
    assert!(!cube_of(&app, camera).ready());
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(cube.specular.clone()), "the fall-back shows the synthetic cube unwritten");
    // The world camera loses its cube: no light.
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown));
    app.world_mut().entity_mut(camera).remove::<ReflectionCube>();
    app.update();
    assert!(light(&app, camera).is_none(), "no cube, no capture either");
}

/// From reflection_sky/tests.rs (the light inherited from an older cube): a camera whose cube
/// is replaced, or a new camera that carries an older cube's light, shows no older cube while
/// its own fill is not on the GPU, then its own.
#[test]
fn a_replaced_camera_or_cube_shows_no_older_cube() {
    let mut app = writer_app(Lighting::Display, true, false, installed);
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert(cube);
    upload(&app, camera);
    app.update();
    let old = light(&app, camera).expect("attached");
    // The cube replaced on the same camera.
    let replacement = filled_cube(&mut app);
    let replacement_spec = replacement.specular.clone();
    app.world_mut().entity_mut(camera).insert(replacement);
    app.update();
    assert!(light(&app, camera).is_none(), "the old cube's light goes when the cube changes");
    upload(&app, camera);
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(replacement_spec));
    // A new camera carrying the old light, with no cube, then with a cube of its own.
    app.world_mut().despawn(camera);
    let back = world_camera(&mut app);
    app.world_mut().entity_mut(back).insert(old);
    app.update();
    assert!(light(&app, back).is_none(), "an older cube's light goes");
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(back).insert(cube);
    app.update();
    assert!(light(&app, back).is_none(), "waits for its own fill");
    upload(&app, back);
    app.update();
    assert_eq!(light(&app, back).map(|l| l.specular_map), Some(cube_of(&app, back).specular));
}

/// Physical lighting (#5367, #6124, #6954): the sky's pair from the first frame, at the preset's
/// scale held at 1; the cube's specular pairs beside the sky's diffuse at `light_unit()` once
/// some fill is on the GPU, and stays paired through a refill and a fade; with the gate pending
/// or failed it never pairs.
#[test]
fn physical_pairs_the_cube_once_on_the_gpu_and_keeps_it() {
    for gate in [installed as fn() -> GateState, pending, failed] {
        let mut app = writer_app(Lighting::Physical, true, false, gate);
        let (sky_d, sky_s) = publish_sky(&mut app, 0.6);
        let camera = world_camera(&mut app);
        let cube = filled_cube(&mut app);
        app.world_mut().entity_mut(camera).insert(cube);
        app.update();
        let env = light(&app, camera).expect("the sky's light on the first frame");
        assert_eq!((env.diffuse_map, env.specular_map.clone()), (sky_d.clone(), sky_s.clone()));
        assert!((env.intensity - light_unit() * 0.6).abs() <= 1e-3 * light_unit());
        upload(&app, camera);
        app.update();
        let spec = cube_of(&app, camera).specular;
        let env = light(&app, camera).unwrap();
        if gate() != GateState::Installed {
            assert_eq!(env.specular_map, sky_s, "never paired with the gate {:?}", gate());
            continue;
        }
        assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d.clone(), spec.clone(), light_unit()));
        refill(&mut app, camera, 0.2);
        app.update();
        assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(spec.clone()), "still paired through a refill");
        upload(&app, camera);
        let target = nvf_assets::reflection_cube::specular_levels(|_, _| Vec3::splat(0.8));
        app.world_mut().get_mut::<ReflectionCube>(camera).unwrap().fade_to(target, 0.5);
        app.world_mut().get_mut::<ReflectionCube>(camera).unwrap().advance_fade(0.1);
        app.update();
        let env = light(&app, camera).unwrap();
        assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d, spec, light_unit()), "paired while it fades");
    }
}

/// Review of #6124 (from physical_ibl.rs): under a dimming preset (scale 0.6) and a brightening
/// one (2) the paired view holds `light_unit()` frame after frame, and a view without a cube
/// takes the dimming scale and is held at the unit under the brightening one: no step in
/// intensity when the cube pairs there. The water mirror and a scope's lens take the sky's pair
/// and never a cube's, even one put on them.
#[test]
fn physical_presets_scale_only_unpaired_views() {
    let unit = light_unit();
    for (scale, scaled) in [(0.6, unit * 0.6), (2.0, unit)] {
        let held = scaled == unit;
        let near = |got: f32| if held { got == unit } else { (got - scaled).abs() <= 1e-3 * scaled };
        let mut app = writer_app(Lighting::Physical, true, false, installed);
        let (_, sky_s) = publish_sky(&mut app, scale);
        let paired = world_camera(&mut app);
        let cube = filled_cube(&mut app);
        app.world_mut().entity_mut(paired).insert(cube);
        let water = app.world_mut().spawn((Camera3d::default(), ReflectionCamera)).id();
        let rtt = app.world_mut().spawn((Camera3d::default(), CodemodRttCamera)).id();
        let lens = app.world_mut().spawn((Camera3d::default(), LensCamera)).id();
        let cube = filled_cube(&mut app);
        app.world_mut().entity_mut(lens).insert(cube);
        app.update();
        for e in [paired, water, lens, rtt] {
            assert!(near(light(&app, e).unwrap().intensity), "held={held} {e}");
        }
        let before = light(&app, paired).unwrap().intensity;
        upload(&app, paired);
        upload(&app, lens);
        for frame in 0..3 {
            app.update();
            let env = light(&app, paired).unwrap();
            assert_eq!((env.specular_map.clone(), env.intensity), (cube_of(&app, paired).specular, unit), "held={held} frame {frame}");
            if held {
                assert_eq!(env.intensity, before, "no step when the cube pairs");
            }
            for e in [water, lens, rtt] {
                let env = light(&app, e).unwrap();
                assert_eq!(env.specular_map, sky_s, "held={held} frame {frame}: never a cube's");
                assert!(near(env.intensity), "held={held} frame {frame}: {}", env.intensity);
            }
        }
    }
}

fn add_image(app: &mut App) -> Handle<Image> {
    app.world_mut().resource_mut::<Assets<Image>>().add(Image::default())
}

fn capture_camera(app: &mut App) -> Entity {
    app.world_mut().spawn((Camera3d::default(), SceneCubeCamera)).id()
}

fn source(app: &App, e: Entity) -> Option<Pair> {
    app.world().resource::<EnvironmentLight>().sources.get(&e).copied()
}

/// Slice 3a, the Display capture test above under Physical lighting: bound, the world camera
/// holds the shown cube beside the sky's diffuse at `light_unit()` under a dimming preset;
/// the capture stays through a synthetic refill; a fall-back shows the synthetic specular
/// beside the sky's diffuse at once, its refill not written, with no paired line.
#[test]
fn physical_binds_the_capture_beside_the_skys_diffuse_and_falls_back_to_the_pair() {
    let mut app = writer_app(Lighting::Physical, true, true, installed);
    let (sky_d, _) = publish_sky(&mut app, 0.6);
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert(cube);
    upload(&app, camera);
    app.update();
    let cube = cube_of(&app, camera);
    let env = light(&app, camera).expect("paired");
    assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d.clone(), cube.specular.clone(), light_unit()), "the synthetic specular first");
    let shown = add_image(&mut app);
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown.clone()));
    app.update();
    let env = light(&app, camera).expect("bound");
    assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d.clone(), shown.clone(), light_unit()));
    assert_eq!(source(&app, camera), Some((Diffuse::Sky, Specular::Captured)));
    // A capture bound on another camera is not this one's.
    let other = world_camera(&mut app);
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((other, shown.clone()));
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(cube.specular.clone()));
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown.clone()));
    app.update();
    // A refill not yet written, then the room changes: the synthetic specular at once.
    refill(&mut app, camera, 0.3);
    app.update();
    assert_eq!(light(&app, camera).map(|l| l.specular_map), Some(shown.clone()), "the capture stays through a synthetic refill");
    let before = source(&app, camera);
    app.world_mut().resource_mut::<CapturedLight>().bound = None;
    app.update();
    assert!(!cube_of(&app, camera).ready());
    let env = light(&app, camera).expect("the fall-back");
    assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d, cube.specular.clone(), light_unit()), "the pair, its refill unwritten");
    let after = source(&app, camera);
    assert_eq!(after, Some((Diffuse::Sky, Specular::Analytic)));
    assert!(!tells_pairing(true, before, after), "no paired line on the fall-back");
    // The world camera loses its cube: the sky's own pair, no capture.
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown));
    app.world_mut().entity_mut(camera).remove::<ReflectionCube>();
    app.update();
    assert_eq!(source(&app, camera), Some((Diffuse::Sky, Specular::Sky)), "no cube, no capture either");
}

/// Slice 3a: under Physical lighting the capture camera holds the sky's pair at `light_unit()`
/// frame after frame under a dimming and a brightening preset, while the water mirror takes
/// the dimming scale; with the display-value lighting it holds nothing.
#[test]
fn the_capture_camera_takes_the_skys_pair_at_the_world_cameras_unit() {
    let unit = light_unit();
    for (scale, water) in [(0.6, unit * 0.6), (2.0, unit)] {
        let mut app = writer_app(Lighting::Physical, true, true, installed);
        let (sky_d, sky_s) = publish_sky(&mut app, scale);
        let capture = capture_camera(&mut app);
        let mirror = app.world_mut().spawn((Camera3d::default(), ReflectionCamera)).id();
        for frame in 0..3 {
            app.update();
            let env = light(&app, capture).expect("the sky's light on the capture camera");
            assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d.clone(), sky_s.clone(), unit), "{scale} frame {frame}");
            let got = light(&app, mirror).unwrap().intensity;
            assert!((got - water).abs() <= 1e-3 * water, "{scale} frame {frame}: the water mirror {got}");
        }
    }
    let mut app = writer_app(Lighting::Display, true, true, installed);
    publish_sky(&mut app, 1.0);
    let capture = capture_camera(&mut app);
    app.update();
    app.update();
    assert!(light(&app, capture).is_none(), "no light with the display-value lighting");
}

/// Slice 3a: a capture published as bound on the capture camera itself is never shown there,
/// in either lighting (it has no cube, and its row holds no capture).
#[test]
fn a_capture_published_on_the_capture_camera_is_never_shown_there() {
    for lighting in LIGHTINGS {
        let mut app = writer_app(lighting, true, true, installed);
        let (_, sky_s) = publish_sky(&mut app, 1.0);
        let capture = capture_camera(&mut app);
        let shown = add_image(&mut app);
        app.world_mut().resource_mut::<CapturedLight>().bound = Some((capture, shown));
        app.update();
        app.update();
        let specular = light(&app, capture).map(|l| l.specular_map);
        match lighting {
            Lighting::Physical => assert_eq!(specular, Some(sky_s), "the sky's specular"),
            Lighting::Display => assert_eq!(specular, None, "no light"),
        }
    }
}

/// Slice 3a: with the gate pending or failed no capture is shown under Physical lighting, bound
/// or not: the world camera keeps the sky's own pair.
#[test]
fn no_capture_is_shown_under_physical_without_the_gate() {
    for gate in [pending as fn() -> GateState, failed] {
        let mut app = writer_app(Lighting::Physical, true, true, gate);
        let (sky_d, sky_s) = publish_sky(&mut app, 1.0);
        let camera = world_camera(&mut app);
        let cube = filled_cube(&mut app);
        app.world_mut().entity_mut(camera).insert(cube);
        upload(&app, camera);
        let shown = add_image(&mut app);
        app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown));
        app.update();
        app.update();
        let env = light(&app, camera).expect("the sky's light");
        assert_eq!((env.diffuse_map, env.specular_map), (sky_d, sky_s), "gate {:?}", gate());
    }
}

/// From nvf_assets reflection_cube/tests.rs: a room probe (display lighting, reflections on) and
/// any other entity with a cube of its own (the reflection field's camera A, in either
/// lighting) hold the synthetic pair at `light_unit()` once the fill is on the GPU; no room
/// probe has one without reflections on or under Physical lighting.
#[test]
fn room_probes_and_own_cubes_hold_their_cube() {
    for (lighting, on) in [(Lighting::Display, true), (Lighting::Display, false), (Lighting::Physical, true)] {
        let mut app = writer_app(lighting, on, false, installed);
        let probe = filled_cube(&mut app);
        let probe = app.world_mut().spawn((LightProbe::default(), crate::reflection_sky::room_probes::RoomProbe::new(7), probe)).id();
        let own = filled_cube(&mut app);
        let own = app.world_mut().spawn((Camera3d::default(), own)).id();
        app.update();
        assert!(light(&app, probe).is_none() && light(&app, own).is_none(), "not on the GPU yet");
        upload(&app, probe);
        upload(&app, own);
        app.update();
        let env = light(&app, own).expect("the own cube's light");
        assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (cube_of(&app, own).diffuse, cube_of(&app, own).specular, light_unit()), "{lighting:?}");
        let probe_light = light(&app, probe);
        if lighting == Lighting::Display && on {
            let env = probe_light.expect("the probe's light");
            assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (cube_of(&app, probe).diffuse, cube_of(&app, probe).specular, light_unit()));
        } else {
            assert!(probe_light.is_none(), "{lighting:?} on={on}");
        }
    }
}

/// A 3D camera the table does not know (a minigame's, a menu's) is left alone, its light too.
#[test]
fn other_cameras_are_untouched() {
    for lighting in LIGHTINGS {
        let mut app = writer_app(lighting, true, false, installed);
        publish_sky(&mut app, 1.0);
        let other = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        assert!(light(&app, other).is_none(), "{lighting:?}: none given");
        let theirs = EnvironmentMapLight { intensity: 3.0, ..default() };
        app.world_mut().entity_mut(other).insert(theirs);
        app.update();
        assert_eq!(light(&app, other).map(|l| l.intensity), Some(3.0), "{lighting:?}: none taken");
    }
}

/// The frames on which each watched view's light was marked changed, after the writer.
#[derive(Resource, Default)]
struct ChangedFrames(Vec<bool>);

#[derive(Component)]
struct Watched;

fn record_changed(lights: Query<Ref<EnvironmentMapLight>, With<Watched>>, mut frames: ResMut<ChangedFrames>) {
    for light in &lights {
        frames.0.push(light.is_changed());
    }
}

fn watch(app: &mut App) {
    app.init_resource::<ChangedFrames>().add_systems(PostUpdate, record_changed.after(EnvironmentLightSystems::Write));
}

fn changed(app: &App) -> Vec<bool> {
    app.world().resource::<ChangedFrames>().0.clone()
}

/// Review of #6124 (finding 3), for every writer at once: a light is marked changed on the frame
/// it is given and never on a frame that keeps it: display lighting steady, Physical paired
/// steady, Physical unpaired with the preset's scale creeping by less than a thousandth, the
/// capture published again each frame, and a refill.
#[test]
fn a_kept_light_is_not_marked_changed() {
    // Display, steady; then a refill (the latch keeps the light as it is).
    let mut app = writer_app(Lighting::Display, true, false, installed);
    watch(&mut app);
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert((cube, Watched));
    upload(&app, camera);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(changed(&app), [true, false, false], "display steady");
    refill(&mut app, camera, 0.1);
    app.update();
    app.update();
    assert_eq!(changed(&app)[3..], [false, false], "a refill");

    // Physical, paired from the first frame.
    let mut app = app_physical_watched();
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert((cube, Watched));
    upload(&app, camera);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(changed(&app), [true, false, false], "physical paired steady");

    // Physical, unpaired, the scale creeping below the write step.
    let mut app = app_physical_watched();
    let camera = world_camera(&mut app);
    app.world_mut().entity_mut(camera).insert(Watched);
    for step in 0..3 {
        app.world_mut().resource_mut::<SkyLight>().scale = 0.8 * (1.0 + 2e-4 * step as f32);
        app.update();
    }
    assert_eq!(changed(&app), [true, false, false], "physical unpaired, creeping scale");

    // The capture, published again each frame.
    let mut app = writer_app(Lighting::Display, true, true, installed);
    watch(&mut app);
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert((cube, Watched));
    upload(&app, camera);
    let shown = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    app.world_mut().resource_mut::<CapturedLight>().bound = Some((camera, shown.clone()));
    for refresh in 0..3 {
        *app.world_mut().resource_mut::<CapturedLight>() = CapturedLight { bound: Some((camera, shown.clone())), refresh };
        app.update();
    }
    assert_eq!(changed(&app), [true, false, false], "the capture published each frame");

    // Slice 3a: Physical, the capture beside the sky's diffuse, published again each frame.
    let mut app = writer_app(Lighting::Physical, true, true, installed);
    watch(&mut app);
    publish_sky(&mut app, 1.0);
    let camera = world_camera(&mut app);
    let cube = filled_cube(&mut app);
    app.world_mut().entity_mut(camera).insert((cube, Watched));
    upload(&app, camera);
    let shown = add_image(&mut app);
    for refresh in 0..3 {
        *app.world_mut().resource_mut::<CapturedLight>() = CapturedLight { bound: Some((camera, shown.clone())), refresh };
        app.update();
    }
    assert_eq!(changed(&app), [true, false, false], "physical, the capture published each frame");

    // Slice 3a: the capture camera steady while the preset's scale moves by more than the write
    // step (it keeps the unit).
    let mut app = writer_app(Lighting::Physical, true, true, installed);
    watch(&mut app);
    publish_sky(&mut app, 0.6);
    let capture = capture_camera(&mut app);
    app.world_mut().entity_mut(capture).insert(Watched);
    for step in 0..3 {
        app.world_mut().resource_mut::<SkyLight>().scale = 0.6 * (1.0 + 0.05 * step as f32);
        app.update();
    }
    assert_eq!(changed(&app), [true, false, false], "capture camera steady");
}

fn app_physical_watched() -> App {
    let mut app = writer_app(Lighting::Physical, true, false, installed);
    watch(&mut app);
    publish_sky(&mut app, 1.0);
    app
}

// The one writer (module notes): no other source file of nvforever or nvf_assets constructs
// Bevy's `EnvironmentMapLight`, takes it mutably or removes it. Read as text (the precedent of
// mesh_blend_shader_tests.rs), tests included, `//` comments left out. An import renamed with
// `as` fails it (writes through the alias would not be seen). Blind spots: a clone of a light
// read elsewhere and inserted; `<EnvironmentMapLight as Default>::default()`; whole-entity
// writes (`EntityMut`, `clear()`, a despawn); crates other than nvforever and nvf_assets; a `//`
// inside a string literal, which cuts the rest of its line.

const LIGHT: &str = "EnvironmentMapLight";

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where `source` writes the light: (line, how). A name that only ends or begins with it
/// (`GeneratedEnvironmentMapLight`, `AtmosphereEnvironmentMapLight`) is another component.
fn light_writes(source: &str) -> Vec<(usize, &'static str)> {
    let text: String = source.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let mut found = Vec::new();
    for (at, _) in text.match_indices(LIGHT) {
        let end = at + LIGHT.len();
        if text[..at].chars().next_back().is_some_and(is_ident) || text[end..].chars().next().is_some_and(is_ident) {
            continue;
        }
        let line = text[..at].matches('\n').count() + 1;
        let after = text[end..].trim_start();
        if after.starts_with('{') || after.starts_with("::") {
            found.push((line, "constructed"));
            continue;
        }
        if after.starts_with("as ") {
            found.push((line, "renamed"));
            continue;
        }
        // What comes before, without white space (`&'static mut ` is `&'staticmut`).
        let mut from = at.saturating_sub(160);
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        let before: String = text[from..at].chars().filter(|c| !c.is_whitespace()).collect();
        let lifetime_then = |open: &str, close: &str| {
            before.rfind(open).is_some_and(|p| {
                let rest = &before[p + open.len()..];
                rest.len() > close.len() && rest.ends_with(close) && rest[..rest.len() - close.len()].chars().all(is_ident)
            })
        };
        let open_tuple = |call: &str| before.rfind(call).is_some_and(|p| !before[p..].contains(')'));
        let how = if before.ends_with("Mut<") || before.ends_with("&mut") || lifetime_then("Mut<'", ",") || lifetime_then("&'", "mut") || before.ends_with("get_mut::<") {
            Some("taken mutably")
        } else if before.ends_with("remove::<") || before.ends_with("take::<") || before.ends_with("remove_with_requires::<") || open_tuple("remove::<(") || open_tuple("take::<(") {
            Some("removed")
        } else {
            None
        };
        if let Some(how) = how {
            found.push((line, how));
        }
    }
    found
}

/// Every `.rs` file under `dir`, recursively.
fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn the_source_check_tells_writes_from_reads() {
    for allowed in [
        "use bevy::light::{EnvironmentMapLight, GeneratedEnvironmentMapLight};",
        "use bevy::light::EnvironmentMapLight;",
        "Query<(Entity, Option<&EnvironmentMapLight>)>",
        "Option<&'static EnvironmentMapLight>",
        "Query<Ref<EnvironmentMapLight>>",
        "Has<EnvironmentMapLight>",
        "world.entity(e).contains::<EnvironmentMapLight>()",
        "commands.entity(e).insert(GeneratedEnvironmentMapLight { intensity: 1.0, ..default() });",
        "commands.entity(e).remove::<GeneratedEnvironmentMapLight>();",
        "AtmosphereEnvironmentMapLight::default()",
        "// EnvironmentMapLight { in a comment }",
        "let x = 1; // commands.entity(e).remove::<EnvironmentMapLight>();",
    ] {
        assert!(light_writes(allowed).is_empty(), "{allowed}: {:?}", light_writes(allowed));
    }
    for (forbidden, how) in [
        ("Query<Option<Mut<EnvironmentMapLight>>>", "taken mutably"),
        ("Option<Mut<'static, EnvironmentMapLight>>", "taken mutably"),
        ("Query<Option<&mut EnvironmentMapLight>>", "taken mutably"),
        ("Option<&'static mut EnvironmentMapLight>", "taken mutably"),
        ("world.get_mut::<EnvironmentMapLight>(e)", "taken mutably"),
        ("commands.entity(e).remove::<EnvironmentMapLight>();", "removed"),
        ("commands.entity(e).remove::<(Skybox, EnvironmentMapLight)>();", "removed"),
        ("world.entity_mut(e).take::<EnvironmentMapLight>();", "removed"),
        ("commands.entity(e).insert(EnvironmentMapLight::default());", "constructed"),
        ("insert(EnvironmentMapLight {\n    intensity: 1.0,\n    ..default()\n})", "constructed"),
        ("fn light(&self) -> EnvironmentMapLight {", "constructed"),
        ("use bevy::light::EnvironmentMapLight as Light;", "renamed"),
        ("use bevy::light::{EnvironmentMapLight as Light, LightProbe};", "renamed"),
        ("commands.entity(e).remove_with_requires::<EnvironmentMapLight>();", "removed"),
    ] {
        assert_eq!(light_writes(forbidden), [(1, how)], "{forbidden}");
    }
    assert_eq!(light_writes("a\nb\n    remove::<EnvironmentMapLight>()"), [(3, "removed")], "the line is counted");
}

/// Every source file of nvforever and nvf_assets but this module's: none writes the light.
#[test]
fn no_other_file_writes_the_light() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let own = manifest.join("src").join("environment_light");
    let mut files = Vec::new();
    for root in [manifest.join("src"), manifest.join("../nvf-assets/src")] {
        rust_files(&root, &mut files);
    }
    assert!(files.len() > 100, "the sources were found: {}", files.len());
    let mut writes = Vec::new();
    for file in files {
        if file.starts_with(&own) || file == own.with_extension("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&file).unwrap();
        for (line, how) in light_writes(&source) {
            writes.push(format!("{}:{line}: {how}", file.display()));
        }
    }
    assert!(writes.is_empty(), "only environment_light.rs writes Bevy's EnvironmentMapLight (module notes):\n{}", writes.join("\n"));
}
