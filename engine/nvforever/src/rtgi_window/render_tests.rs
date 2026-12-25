use super::*;
use crate::rtgi_window::jobs::pack_lamps;
use nvf_rtgi::{Directional, Lamp, LightState, V3};

const HERE: Place = Place { cell: 0x000D_A726, travels: 1, game: Some(3) };
const OTHER: Place = Place { cell: 0x0001_6D71, travels: 1, game: Some(3) };

/// What the render world makes of the points handed on, by what is bound: taken on only with their
/// own texture bound (solved, made for live writes) and the kernel there; waited for while their
/// texture is not bound yet or the kernel not made; dropped where they are another visit's, of a
/// scene let go, or older than the texture bound.
#[test]
fn points_are_taken_on_only_with_their_texture_bound() {
    let bound = |place: Place, revision: u64, solved: bool, live: bool| Some(((place, revision, solved), live));
    let mine = (HERE, 4, 2);
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, true, true), true), Decide::Take);
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, true, true), false), Decide::Wait, "the kernel not made yet");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 3, true, true), true), Decide::Wait, "the last texture still bound: theirs comes");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 1, false, false), true), Decide::Wait, "the empty texture bound");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, true, false), true), Decide::Wait, "not made for live writes");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, false, true), true), Decide::Wait, "not a solved one");
    assert_eq!(decide(mine, HERE, 2, None, true), Decide::Wait, "nothing bound");
    assert_eq!(decide(mine, HERE, 2, bound(OTHER, 4, true, true), true), Decide::Wait, "another visit's bound: theirs comes");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 5, true, true), true), Decide::Drop, "older than the texture bound");
    assert_eq!(decide(mine, OTHER, 2, bound(HERE, 4, true, true), true), Decide::Drop, "of a visit no longer driven");
    assert_eq!(decide(mine, HERE, 3, bound(HERE, 4, true, true), true), Decide::Drop, "of a scene let go");
}

/// Of the kernel's words, one a point by its number (0 written, 1 not held, 2 inside), only those
/// of the points solved are counted: valid, not held, inside.
#[test]
fn the_kernels_words_are_counted_over_the_points_solved() {
    let words: Vec<u8> = [0u32, 2, 1, 0, 7, 2, 0, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    let all = [true; 8];
    assert_eq!(count(&words, &all), [4, 2, 2], "an unknown word counts as not held");
    let some = [true, true, false, false, true, false, true, false];
    assert_eq!(count(&words, &some), [2, 1, 1]);
    assert_eq!(count(&words, &[false; 8]), [0, 0, 0]);
    assert_eq!(count(&words[..12], &all), [1, 1, 1], "no more than the words there are");
    assert_eq!(count(&words, &[true; 3]), [1, 1, 1], "no more than the points known");
}

fn light_grid(gen: u64, revision: u64, lamps: &[Lamp]) -> Arc<LampLight> {
    let light = LightState { lamps: lamps.to_vec(), ..LightState::default() };
    Arc::new(pack_lamps(gen, revision, &light, &|| false).unwrap())
}

fn sky(number: u64, display: f32) -> SkyLight {
    SkyLight { number, ambient: V3([display; 3]), directionals: vec![Directional { display: V3([display; 3]), to_source: V3([0.0, 1.0, 0.0]) }] }
}

#[test]
fn a_moving_sky_uses_the_latest_grid_including_an_empty_grid() {
    let lamp = Lamp { position: V3([100.0, 200.0, -500.0]), range: 256.0, display: V3([0.9; 3]), cone: None };
    let lamplit = light_grid(7, 1, &[lamp]);
    let base = WindowLight { lamps: light_grid(7, 0, &[]), sky: Some(sky(1, 0.1)) };
    let applied = base.next(Some(&lamplit), Some(sky(2, 0.2))).unwrap();
    assert_eq!(applied.packed().unwrap().lamps(), 1);
    let moved = applied.next(None, Some(sky(3, 0.3))).unwrap();
    let combined = LightState { lamps: vec![lamp], ambient: V3([0.3; 3]), directionals: sky(3, 0.3).directionals, ..LightState::default() };
    assert_eq!(moved.packed().unwrap().words(), PackedLight::of(&combined).unwrap().words(), "a later sky-only update kept the new lamp grid");
    let dark = light_grid(7, 2, &[]);
    let off = moved.next(Some(&dark), Some(sky(4, 0.4))).unwrap();
    assert_eq!(off.packed().unwrap().lamps(), 0);
    assert_eq!(off.packed().unwrap().directionals(), 1);
    assert!(off.next(Some(&lamplit), Some(sky(4, 0.4))).is_none(), "an older fixture revision cannot relight the window");
    assert!(off.next(Some(&light_grid(8, 1, &[lamp])), Some(sky(4, 0.4))).is_none(), "a grid in another scene's frame is never used");
}

#[test]
fn rebuilt_live_after_adjacent_atlas_refusal_reuploads_retained_non_identity_schedule_order() {
    use crate::rtgi_window::collect::WindowShape;
    use crate::rtgi_window::driver::{atlas_bytes, Driver, DriverTestState, PublishedTestSeed, WindowPublish, FIRST};
    use crate::rtgi_window::schedule::places;
    use nvf_rtgi::{directions, prepare, Instance, Material, Mesh, SceneInput, SceneLimits};
    use nvf_rtgi_live::{Budget, Points, Tables};

    let dims = [4, 1, 4];
    let n = (dims[0] * dims[1] * dims[2]) as usize;
    let per = 4u32;
    let low_a = [0, 0, 0];
    let shape = WindowShape::default();
    let spacing = shape.spacing;

    // Minimal valid PreparedScene + Tables + Points::window (whose initial GPU buffer starts at identity order 0..n).
    let mesh = Mesh { positions: vec![[0.0; 3], [8.0, 0.0, 0.0], [0.0, 8.0, 0.0]], indices: vec![0, 1, 2], ..Mesh::default() };
    let prepared = Arc::new(
        prepare(
            SceneInput {
                meshes: vec![mesh],
                materials: vec![Material::default()],
                instances: vec![Instance { mesh: 0, material: 0, world_from_local: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] }],
                textures: vec![],
            },
            &SceneLimits::default(),
            1,
            &|| false,
        )
        .unwrap(),
    );
    let tables = Arc::new(Tables::new(&prepared, &directions(8)).unwrap());
    let points = Points::window(spacing, low_a, dims, &places(low_a, dims), &prepared, &tables, &|| false).unwrap();
    let initial_words = points.words().unwrap();
    let order_offset = 7 * n;
    let identity_order: Vec<u32> = (0..n as u32).collect();
    assert_eq!(&initial_words[order_offset..order_offset + n], identity_order.as_slice(), "Points::words starts at identity order");

    // 1) Initial Live solve on low_a with an off-origin eye so the schedule order is non-identity.
    //    Budget fits one atlas plus order uploads, so a second adjacent atlas is refused.
    let aids = Aids { shape, points: 512, rays: 256, emission_gain: 0.25 };
    let budget = Budget::new(atlas_bytes(&shape) + 4 * n as u64);
    let _held_atlas = budget.reserve("existing window atlas", atlas_bytes(&shape)).unwrap();
    let mut driver = Driver::new(Link::default(), aids);
    driver.seed_published_for_test(PublishedTestSeed {
        here: HERE,
        gen: 1,
        low: low_a,
        revision: FIRST,
        budget: budget.clone(),
        scene: prepared.clone(),
        tables: tables.clone(),
    });

    let eye = Vec3::new(3.0, 0.0, 3.0);
    let mut schedule_gen = 0u64;
    let mut said = None;
    let mut schedule = rebuild_schedule(None, false, 1, &mut schedule_gen, low_a, dims);
    let mut gpu_order = initial_words[order_offset..order_offset + n].to_vec();
    let mut uploads = 0usize;
    let batch0 = prepare_batches(&mut schedule, eye, per, 1, &budget, &mut said, |order, _res| {
        uploads += 1;
        gpu_order.copy_from_slice(order);
        Ok(())
    });
    assert_eq!(batch0, 0..1);
    assert_eq!(uploads, 1);
    assert!(schedule.written);
    assert_ne!(schedule.order, identity_order, "off-origin eye yields non-identity order");
    assert_eq!(gpu_order, schedule.order);
    let retained_order = schedule.order.clone();

    // 2) Move camera to an adjacent window (low_b) and force atlas reservation refusal -> clears handed.
    let low_b = driver.update_want(Vec3::new(41.0, 8.0, 32.0) * spacing);
    assert_eq!(low_b, [8, 0, 0]);
    assert_eq!(driver.wants_points(1, low_b), Some(1));
    assert!(matches!(driver.admit_points(HERE, 1, low_b, true), WindowPublish::AtlasRefused));
    assert_eq!(
        driver.test_state(),
        DriverTestState {
            handed: None,
            published: Some(low_a),
            revision: FIRST,
            want: Some(low_b),
        }
    );

    // 3) Return camera to the published window (low_a) before retry -> discards pending low_b and
    //    permits a same-generation rebuild at the existing revision FIRST.
    assert_eq!(driver.update_want(Vec3::new(31.0, 8.0, 32.0) * spacing), low_a);
    assert!(matches!(driver.admit_points(HERE, 1, low_b, true), WindowPublish::Drop));
    assert_eq!(driver.wants_points(1, low_a), Some(1));
    assert!(matches!(driver.admit_points(HERE, 1, low_a, true), WindowPublish::Reuse { revision } if revision == FIRST));

    // 4) Rebuilt Live starts at identity order (Points::words) while rebuild_schedule retains
    //    the non-identity schedule without calling stale_all (same place, same gen, same low_a).
    let rebuilt_points = Points::window(spacing, low_a, dims, &places(low_a, dims), &prepared, &tables, &|| false).unwrap();
    let rebuilt_words = rebuilt_points.words().unwrap();
    let mut rebuilt_gpu_order = rebuilt_words[order_offset..order_offset + n].to_vec();
    assert_eq!(rebuilt_gpu_order, identity_order, "rebuilt Live starts with identity order in its buffer");

    schedule = rebuild_schedule(Some(schedule), true, 1, &mut schedule_gen, low_a, dims);
    assert!(!schedule.written, "rebuilt Live must mark retained schedule dirty for upload");
    assert_eq!(schedule.order, retained_order);
    let mut rebuilt_uploads = 0usize;
    let batch1 = prepare_batches(&mut schedule, eye, per, 1, &budget, &mut said, |order, _res| {
        rebuilt_uploads += 1;
        rebuilt_gpu_order.copy_from_slice(order);
        Ok(())
    });
    assert_eq!(rebuilt_uploads, 1, "rebuilt Live must upload retained order before solving");
    assert!(schedule.written);
    assert_eq!(batch1, 1..2);
    let dispatched: Vec<u32> = rebuilt_gpu_order[(batch1.start * per) as usize..(batch1.end * per) as usize].to_vec();
    assert_ne!(dispatched, identity_order[4..8], "first solve must not dispatch stale identity indices");
    assert_eq!(dispatched, retained_order[4..8]);

    // 5) Fresh-schedule control: two batches from a clean schedule produce the exact same order & indices.
    let mut ctrl_gen = 0u64;
    let mut ctrl = rebuild_schedule(None, false, 1, &mut ctrl_gen, low_a, dims);
    let mut ctrl_gpu_order = initial_words[order_offset..order_offset + n].to_vec();
    let _ = prepare_batches(&mut ctrl, eye, per, 1, &budget, &mut said, |order, _res| {
        ctrl_gpu_order.copy_from_slice(order);
        Ok(())
    });
    let ctrl_batch1 = prepare_batches(&mut ctrl, eye, per, 1, &budget, &mut said, |_, _| {
        panic!("control without rebuild should not re-upload");
    });
    assert_eq!(ctrl_batch1, batch1);
    assert_eq!(rebuilt_gpu_order, ctrl_gpu_order);
    assert_eq!(dispatched, ctrl_gpu_order[(ctrl_batch1.start * per) as usize..(ctrl_batch1.end * per) as usize]);

    // 6) Completed-pass control (next == n, plain == true): due() wraps next=0 without reordering;
    //    rebuild_schedule must still force order re-upload onto a freshly built Live.
    while schedule.next < n as u32 {
        let _ = prepare_batches(&mut schedule, eye, per, 1, &budget, &mut said, |_, _| panic!("no reorder mid-pass"));
    }
    let mut pass2_gpu_order = rebuilt_words[order_offset..order_offset + n].to_vec();
    schedule = rebuild_schedule(Some(schedule), true, 1, &mut schedule_gen, low_a, dims);
    let mut pass2_uploads = 0usize;
    let pass2_batch0 = prepare_batches(&mut schedule, eye, per, 1, &budget, &mut said, |order, _res| {
        pass2_uploads += 1;
        pass2_gpu_order.copy_from_slice(order);
        Ok(())
    });
    assert_eq!(pass2_uploads, 1);
    assert_eq!(pass2_batch0, 0..1);
    assert_eq!(&pass2_gpu_order[..per as usize], &retained_order[..per as usize]);
}

/// The install handed on is decided on and taken under one lock (#8341): where the decision is to
/// take or drop it, the one decided on is the one taken out; a wait leaves it in place.
#[test]
fn the_install_is_decided_on_and_taken_at_once() {
    let mut install = Some(7u32);
    let (d, taken) = take_shared(&mut install, |i| {
        assert_eq!(*i, 7);
        Decide::Take
    });
    assert_eq!((d, taken, install), (Some(Decide::Take), Some(7), None));
    let mut install = Some(8u32);
    assert_eq!(take_shared(&mut install, |_| Decide::Drop), (Some(Decide::Drop), Some(8)));
    assert_eq!(install, None, "a dropped install leaves the link");
    let mut install = Some(9u32);
    assert_eq!(take_shared(&mut install, |_| Decide::Wait), (Some(Decide::Wait), None));
    assert_eq!(install, Some(9), "a waited-for install stays");
    let mut none: Option<u32> = None;
    assert_eq!(take_shared(&mut none, |_| unreachable!("nothing to decide on")), (None, None));
}

/// Refused points are tried again after a few frames where the last points' buffers were let go
/// in the same frame (their bytes still on the queue), after the full wait otherwise (#8341).
#[test]
fn a_refusal_while_the_last_buffers_drain_is_tried_again_soon() {
    assert!(retry_frames(true) < retry_frames(false));
    assert_eq!(retry_frames(false), RETRY_FRAMES);
    assert!(retry_frames(true) >= 1);
}
