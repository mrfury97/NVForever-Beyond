//! The RT effects' pure parts (rt_shadows.rs): the aid, the slots, their resolution, the admission's
//! counts, the state lines, the view's uniform, the spike's check, and the vendored keys.

use super::admit::{admit, fullest, rt_bindings, view_key, Refusal, RtCounts};
use super::choose::{choose, resolve, score, Slots, K, KEEP, NONE};
use super::render::{bytes_of, floats_of, frame_sizes, pick_room, slots_due, state_line, uniform_words, view_target, Pick, ViewState, SPIKE_TRIANGLE};
use super::spike::{classify, hit_square, passes, square_in_picture, Counts, SQUARE};
use super::{arm_of, refuse_of, Arm, Refuse};
use super::render::contact_word;
use crate::rtgi_volume::Place;
use bevy::pbr::{nvf_rt_effects_layout_entries, MeshPipelineKey, MeshPipelineViewLayoutKey};
use bevy::render::render_resource::{BindGroupLayoutEntry, BindingType, BufferBindingType, ShaderStages};
use bevy::render::settings::{WgpuFeatures, WgpuLimits};

// ---------------------------------------------------------------------------------------
// The aid.

#[test]
fn the_aid_has_its_arms_and_refuses_anything_else() {
    assert_eq!(arm_of(None), Ok(Arm::Off));
    assert_eq!(arm_of(Some("0")), Ok(Arm::Off));
    assert_eq!(arm_of(Some("")), Ok(Arm::Off));
    assert_eq!(arm_of(Some("1")), Ok(Arm::Plumb));
    assert_eq!(arm_of(Some("plumb")), Ok(Arm::Plumb));
    assert_eq!(arm_of(Some(" spike ")), Ok(Arm::Spike));
    assert!(arm_of(Some("on")).is_err());
    assert_eq!(refuse_of(Some("rays")), Some(Refuse::Rays));
    assert_eq!(refuse_of(Some("limit")), Some(Refuse::Limit));
    assert_eq!(refuse_of(Some("room")), Some(Refuse::Room));
    assert_eq!(refuse_of(Some("x")), None);
    assert_eq!(refuse_of(None), None);
}

// ---------------------------------------------------------------------------------------
// The slots.

#[test]
fn contact_tuning_fits_the_unused_slot_word() {
    let [strength, slope, range, pairs] = contact_word(0.55, 32.0, 42, 2).to_le_bytes();
    assert_eq!((range, pairs), (42, 2));
    assert!((f32::from(strength) / 255.0 - 0.55).abs() <= 0.5 / 255.0);
    assert!((f32::from(slope) / 127.5 - 32.0_f32.to_radians().tan()).abs() <= 0.5 / 127.5);
    assert_eq!(contact_word(0.0, 0.0, 2, 1).to_le_bytes(), [0, 0, 2, 1]);
}

#[test]
fn the_score_is_brightness_times_reach_over_distance_and_zero_for_nothing() {
    let near = score([1.0, 1.0, 1.0], 400.0, 100.0);
    let far = score([1.0, 1.0, 1.0], 400.0, 1000.0);
    assert!(near > far && far > 0.0);
    assert!(score([2.0, 2.0, 2.0], 400.0, 100.0) > near, "brighter");
    assert!(score([1.0, 1.0, 1.0], 800.0, 100.0) > near, "longer reach");
    assert!((score([1.0, 1.0, 1.0], 400.0, 0.0) - 4.0).abs() < 1e-5, "at the eye: reach over a quarter of the reach");
    assert_eq!(score([0.0; 3], 400.0, 10.0), 0.0);
    assert_eq!(score([1.0; 3], 0.0, 10.0), 0.0);
    assert_eq!(score([f32::NAN, 1.0, 1.0], 400.0, 10.0), 0.0);
    assert_eq!(score([f32::INFINITY, 1.0, 1.0], 400.0, 10.0), 0.0);
}

const EMPTY: Slots<u32> = [None; K];

#[test]
fn empty_candidates_leave_every_slot_empty() {
    assert_eq!(choose::<u32>(&[], &EMPTY), EMPTY);
    assert_eq!(choose(&[], &[Some(1), Some(2), None, None]), EMPTY, "lamps gone free their slots");
    assert_eq!(choose(&[(1, 0.0), (2, -1.0)], &EMPTY), EMPTY, "no light: never chosen");
}

#[test]
fn free_slots_take_the_best_lowest_index_first() {
    assert_eq!(choose(&[(1, 1.0), (2, 3.0), (3, 2.0)], &EMPTY), [Some(2), Some(3), Some(1), None]);
    let many: Vec<(u32, f32)> = (0..10).map(|i| (i, i as f32 + 1.0)).collect();
    assert_eq!(choose(&many, &EMPTY), [Some(9), Some(8), Some(7), Some(6)], "the K best of more");
    assert_eq!(choose(&[(5, 1.0), (4, 1.0)], &EMPTY), [Some(4), Some(5), None, None], "ties to the lower id");
}

#[test]
fn a_lamp_keeps_its_slot_by_index_while_it_is_a_candidate() {
    let held = [Some(7), None, Some(3), None];
    assert_eq!(choose(&[(3, 1.0), (7, 1.0)], &held), held, "same slots, same indices");
    assert_eq!(choose(&[(3, 1.0)], &held), [None, None, Some(3), None], "a lamp gone frees its slot alone");
    assert_eq!(choose(&[(3, 1.0), (7, 1.0), (9, 5.0)], &held), [Some(7), Some(9), Some(3), None], "a new lamp takes the first free slot");
}

#[test]
fn a_full_set_gives_a_slot_only_to_a_clearly_better_lamp() {
    let held = [Some(1), Some(2), Some(3), Some(4)];
    let base = [(1, 4.0), (2, 3.0), (3, 2.0), (4, 1.0)];
    let mut slightly = base.to_vec();
    slightly.push((5, 1.0 * KEEP));
    assert_eq!(choose(&slightly, &held), held, "not more than KEEP times the weakest: kept");
    let mut clearly = base.to_vec();
    clearly.push((5, 1.0 * KEEP + 0.01));
    assert_eq!(choose(&clearly, &held), [Some(1), Some(2), Some(3), Some(5)], "the weakest's slot, by index");
    let mut two = base.to_vec();
    two.extend([(5, 10.0), (6, 9.0)]);
    let got = choose(&two, &held);
    assert!(got.contains(&Some(5)) && got.contains(&Some(6)) && got.contains(&Some(1)) && got.contains(&Some(2)), "{got:?}: the two weakest gave way");
    assert_eq!((got[0], got[1]), (Some(1), Some(2)), "the stronger keep their indices");
    assert_eq!(got, [Some(1), Some(2), Some(6), Some(5)], "each challenger takes the weakest holder's slot then");
    assert_eq!(choose(&two, &held), got, "the same answer for the same input");
}

#[test]
fn slots_resolve_against_this_frames_indices_and_unknown_lamps_are_none() {
    let slots = [Some(10u32), None, Some(30), Some(40)];
    let index = |e: u32| match e {
        10 => Some(0usize),
        30 => Some(7),
        _ => None,
    };
    assert_eq!(resolve(&slots, index), [0, NONE, 7, NONE]);
    assert_eq!(resolve(&EMPTY, index), [NONE; K]);
    // Another frame's indices give that frame's numbers: nothing is cached.
    assert_eq!(resolve(&slots, |e| Some(e as usize + 1)), [11, NONE, 31, 41]);
    assert_eq!(resolve(&slots, |_| Some(usize::MAX)), [NONE, NONE, NONE, NONE], "an index past the words: none");
}

#[test]
fn the_views_uniform_holds_the_indices_the_count_k_the_mode_and_the_size() {
    let words = uniform_words([3, NONE, 9, NONE], 1, bevy::math::UVec2::new(640, 360), bevy::math::UVec2::new(2, 4));
    assert_eq!(words, [3, NONE, 9, NONE, 2, K as u32, 1, 0, 640, 360, 2, 4]);
    assert_eq!(uniform_words([NONE; K], 0, bevy::math::UVec2::ZERO, bevy::math::UVec2::ZERO)[6..10], [0, 0, 0, 0], "off, no size: the main pass takes nothing");
    let bytes = bytes_of(&words.map(f32::from_bits));
    assert_eq!(bytes.len(), 48, "rt_shadows.wesl `NvfRtSlots`");
    assert_eq!(&bytes[4..8], &NONE.to_le_bytes(), "the bits as they are");
    assert_eq!(floats_of(&bytes_of(&[1.0, -1.0, 2.5, 0.0])), Some([1.0, -1.0, 2.5, 0.0]));
    assert_eq!(floats_of(&[0; 12]), None);
}

// ---------------------------------------------------------------------------------------
// The admission.

fn entry(binding: u32, ty: BindingType, visibility: ShaderStages) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry { binding, visibility, ty, count: None }
}

#[test]
fn counts_take_the_fragment_stages_buffers_and_structures() {
    let uniform = BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
    let storage = BindingType::Buffer { ty: BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None };
    let structure = BindingType::AccelerationStructure { vertex_return: false };
    let entries = [
        entry(0, uniform, ShaderStages::VERTEX_FRAGMENT),
        entry(1, storage, ShaderStages::FRAGMENT),
        entry(2, storage, ShaderStages::VERTEX),
        entry(3, structure, ShaderStages::FRAGMENT),
        BindGroupLayoutEntry { count: std::num::NonZeroU32::new(4), ..entry(4, storage, ShaderStages::FRAGMENT) },
    ];
    let c = RtCounts::of(&entries);
    assert_eq!(c, RtCounts { storage: 1, uniforms: 1, structures: 1, textures: 0 }, "a vertex-only buffer and a binding array are not counted");
    assert_eq!(c.combined(), 3);
    assert_eq!(c.plus(c), RtCounts { storage: 2, uniforms: 2, structures: 2, textures: 0 });
    // Alternatives (the mesh layouts, one of which a pipeline has): the fullest one, never the
    // sum of each kind's maximum.
    let a = RtCounts { storage: 5, uniforms: 1, structures: 0, textures: 0 };
    let b = RtCounts { storage: 2, uniforms: 3, structures: 1, textures: 0 };
    assert_eq!(fullest([a, b]), a);
    assert_eq!(fullest([]), RtCounts::default());
}

#[test]
fn the_rt_bindings_are_one_structure_and_one_uniform_in_the_fragment_stage() {
    assert_eq!(rt_bindings(), RtCounts { storage: 0, uniforms: 1, structures: 1, textures: 2 }, "and since S1b the visibility and its distances");
    let entries = nvf_rt_effects_layout_entries(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS);
    assert_eq!(entries.iter().map(|e| e.0).collect::<Vec<_>>(), [58, 59, 60, 61]);
    for (b, e) in entries {
        assert_eq!(e.build(b, ShaderStages::VERTEX_FRAGMENT).visibility, ShaderStages::FRAGMENT, "binding {b}: the vertex stage's counts stay upstream's");
    }
    assert!(nvf_rt_effects_layout_entries(MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME).is_empty(), "without the bit: none");
    assert!(view_key().contains(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS | MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME));
}

#[test]
fn the_admission_needs_ray_queries_and_every_limit() {
    let rays = WgpuFeatures::EXPERIMENTAL_RAY_QUERY;
    let fragment = RtCounts { storage: 6, uniforms: 9, structures: 1, textures: 2 };
    let one = [("NIF", fragment)];
    let roomy = WgpuLimits { max_acceleration_structures_per_shader_stage: 16, max_storage_buffers_per_shader_stage: 8, max_uniform_buffers_per_shader_stage: 12, max_buffers_and_acceleration_structures_per_shader_stage: 64, max_bindings_per_bind_group: 1000, ..WgpuLimits::default() };
    assert_eq!(admit(rays, &roomy, &one), Ok(fragment));
    assert_eq!(admit(WgpuFeatures::empty(), &roomy, &one), Err(Refusal::NoRayQueries));
    for (short, what) in [
        (WgpuLimits { max_acceleration_structures_per_shader_stage: 0, ..roomy.clone() }, "acceleration structures"),
        (WgpuLimits { max_storage_buffers_per_shader_stage: 5, ..roomy.clone() }, "storage buffers"),
        (WgpuLimits { max_uniform_buffers_per_shader_stage: 8, ..roomy.clone() }, "uniform buffers"),
        (WgpuLimits { max_buffers_and_acceleration_structures_per_shader_stage: 15, ..roomy.clone() }, "buffers and acceleration structures"),
        (WgpuLimits { max_bindings_per_bind_group: 56, ..roomy.clone() }, "bindings of a group"),
        // Binding 61 is the view group's highest since the RT bindings moved to 58-61 (#8342): a
        // group of 61 bindings (0-60) is short.
        (WgpuLimits { max_bindings_per_bind_group: 61, ..roomy.clone() }, "bindings of a group"),
        (WgpuLimits { max_sampled_textures_per_shader_stage: 1, ..roomy.clone() }, "sampled textures"),
    ] {
        match admit(rays, &short, &one) {
            Err(Refusal::Limit(why)) => assert!(why.contains(what) && why.ends_with("(NIF)"), "{why}"),
            other => panic!("{what}: {other:?}"),
        }
    }
    assert_eq!(admit(rays, &WgpuLimits { max_bindings_per_bind_group: 62, ..roomy.clone() }, &one), Ok(fragment), "62 bindings: 0-61");
    assert!(Refusal::NoRayQueries.text().contains("no ray queries"));
    assert!(Refusal::Room("x".into()).text().contains("room was refused"));
    assert!(Refusal::Limit("y".into()).text().contains("limit is short"));
    assert!(Refusal::KnownCrash.text().contains("known crash") && Refusal::KnownCrash.text().contains("#8069"), "the bounce light's rule, said the same way");
}

#[test]
fn each_pipeline_is_admitted_as_it_can_exist_not_as_a_sum_of_maxima() {
    let rays = WgpuFeatures::EXPERIMENTAL_RAY_QUERY;
    // Two materials, one heavy in storage buffers and one in uniforms: each fits a combined
    // limit of 10; their maxima summed (6 + 6 + 1) would not.
    let pipelines = [("A", RtCounts { storage: 6, uniforms: 1, structures: 1, textures: 0 }), ("B", RtCounts { storage: 1, uniforms: 6, structures: 1, textures: 0 })];
    let limits = WgpuLimits { max_acceleration_structures_per_shader_stage: 1, max_storage_buffers_per_shader_stage: 8, max_uniform_buffers_per_shader_stage: 8, max_buffers_and_acceleration_structures_per_shader_stage: 10, max_bindings_per_bind_group: 1000, ..WgpuLimits::default() };
    assert_eq!(admit(rays, &limits, &pipelines), Ok(pipelines[0].1), "every pipeline fits; the fullest given back");
    let tight = WgpuLimits { max_buffers_and_acceleration_structures_per_shader_stage: 7, ..limits.clone() };
    match admit(rays, &tight, &pipelines) {
        Err(Refusal::Limit(why)) => assert!(why.starts_with("8 buffers and acceleration structures") && why.ends_with("(A)"), "{why}: the first that does not fit, named"),
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// The state lines.

#[test]
fn a_state_line_is_said_once_a_change() {
    let mut said = None;
    let off = ViewState::Off("the device has no ray queries".into());
    let line = state_line(&mut said, &off).expect("the first");
    assert!(line.starts_with("rt shadows: off for the world view: the device has no ray queries"), "{line}");
    assert!(line.contains("the ALC shadows and the reflection cube act as chosen"));
    assert_eq!(state_line(&mut said, &off), None, "the same: nothing said");
    let on = ViewState::On("x".into());
    assert_eq!(state_line(&mut said, &on).as_deref(), Some("rt shadows: on for the world view: x"));
    assert_eq!(state_line(&mut said, &on), None);
    assert!(state_line(&mut said, &off).is_some(), "back again: said again");
}

// ---------------------------------------------------------------------------------------
// The spike.

/// A picture of `w` x `h` with the spike's checkerboard drawn (green on hit squares, magenta on
/// miss squares, at `square` pixels), flipped where `reversed`.
fn board(w: u32, h: u32, square: f32, reversed: bool, bgra: bool) -> Vec<u8> {
    let green = [10u8, 200, 20, 255];
    let magenta = [210u8, 30, 190, 255];
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let hit = ((((x as f32 + 0.5) / square).floor() as u32 + ((y as f32 + 0.5) / square).floor() as u32) & 1) == 0;
            let p = if hit != reversed { green } else { magenta };
            out.extend(if bgra { [p[2], p[1], p[0], p[3]] } else { p });
        }
    }
    out
}

#[test]
fn the_spike_check_wants_each_colour_in_its_own_squares() {
    let (w, h) = (256, 192);
    for bgra in [false, true] {
        let c = classify(&board(w, h, SQUARE, false, bgra), w, bgra, SQUARE);
        assert!(c.hit > 0 && c.miss > 0 && c.wrong == 0, "{c:?}");
        assert!(passes(c), "{c:?}");
    }
    let reversed = classify(&board(w, h, SQUARE, true, false), w, false, SQUARE);
    assert_eq!((reversed.hit, reversed.miss), (0, 0), "hit and miss swapped: all in the wrong squares");
    assert!(!passes(reversed));
    let grey = vec![120u8; (w * h * 4) as usize];
    assert!(!passes(classify(&grey, w, false, SQUARE)), "nothing coloured");
    let all_green: Vec<u8> = (0..w * h).flat_map(|_| [10u8, 200, 20, 255]).collect();
    assert!(!passes(classify(&all_green, w, false, SQUARE)), "unrelated green everywhere: half of it in the miss squares");
    // A main pass drawn at half the size and scaled up: squares of twice the pixels.
    let scaled = classify(&board(w, h, 2.0 * SQUARE, false, false), w, false, 2.0 * SQUARE);
    assert!(passes(scaled), "{scaled:?}");
    assert!(!passes(classify(&board(w, h, 2.0 * SQUARE, false, false), w, false, SQUARE)), "the wrong scale is a failure, not a pass");
    // Edges are not judged; the first square is a hit's.
    assert_eq!(hit_square(0, 0, SQUARE), None);
    assert_eq!(hit_square(32, 32, SQUARE), Some(true));
    assert_eq!(hit_square(96, 32, SQUARE), Some(false));
    assert_eq!(hit_square(96, 96, SQUARE), Some(true));
    assert!(!passes(Counts { hit: 100, miss: 100, wrong: 11, all: 1000 }) && passes(Counts { hit: 100, miss: 100, wrong: 10, all: 1000 }), "at most 5 % in the other's squares");
    // The one triangle holds the +z ray's meeting point (0, 0, 1) and not the -z one's.
    let [a, b, c] = SPIKE_TRIANGLE;
    assert!(a[2] == 1.0 && b[2] == 1.0 && c[2] == 1.0);
    let cross = |p: [f32; 3], q: [f32; 3]| (q[0] - p[0]) * (0.0 - p[1]) - (q[1] - p[1]) * (0.0 - p[0]);
    let (s1, s2, s3) = (cross(a, b), cross(b, c), cross(c, a));
    assert!((s1 > 0.0 && s2 > 0.0 && s3 > 0.0) || (s1 < 0.0 && s2 < 0.0 && s3 < 0.0), "the axis passes through the triangle");
}

// ---------------------------------------------------------------------------------------
// The visit.

fn place(cell: u32, travels: u64) -> Place {
    Place { cell, travels, game: Some(1) }
}

#[test]
fn the_plumbing_takes_only_the_current_visits_room() {
    let (doc, saloon) = (place(0x1, 3), place(0x2, 4));
    assert_eq!(pick_room(Some(doc), true, Some((doc, "room")), None, None, false), Pick::Room(doc, "room"));
    // A travel: extraction sees the new visit before the live updates publish its room; the last
    // visit's room is not bound to the new view, not for a frame.
    assert!(matches!(pick_room(Some(saloon), true, Some((doc, "room")), None, None, false), Pick::Off(why) if why.starts_with("no room")));
    // The same cell entered again is another visit.
    assert!(matches!(pick_room(Some(place(0x1, 5)), true, Some((doc, "room")), None, None, false), Pick::Off(_)));
    assert!(matches!(pick_room(None, true, Some((doc, "room")), None, None, false), Pick::Off(why) if why.starts_with("no room")), "outdoors");
}

#[test]
fn a_refusal_and_a_failed_binding_are_their_visits_own() {
    let (doc, saloon) = (place(0x1, 3), place(0x2, 4));
    let refused = (doc, "the kernel: x".to_string());
    match pick_room::<&str>(Some(doc), true, None, Some(&refused), None, false) {
        Pick::Off(why) => assert!(why.contains("room was refused") && why.contains("00000001 visit 3: the kernel: x"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(pick_room(Some(saloon), true, Some((saloon, "room")), Some(&refused), None, false), Pick::Room(saloon, "room"), "the last visit's refusal is not the new one's");
    let failed = (doc, "oom".to_string());
    match pick_room(Some(doc), true, Some((doc, "room")), None, Some(&failed), false) {
        Pick::Off(why) => assert!(why.contains("its group for the effects was not made: oom"), "{why}: latched, the room not bound again"),
        other => panic!("{other:?}"),
    }
    assert_eq!(pick_room(Some(saloon), true, Some((saloon, "room")), None, Some(&failed), false), Pick::Room(saloon, "room"));
    match pick_room(Some(doc), true, Some((doc, "room")), None, None, true) {
        Pick::Off(why) => assert!(why.contains("room was refused: test aid"), "{why}: the aid refuses before the room is bound (no probe)"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn without_a_single_world_camera_nothing_is_bound_or_probed() {
    let doc = place(0x1, 3);
    // No view: the room is not picked, so `bind_room` (the group and the visit's one probe) never
    // runs, and the probe never goes out from the origin.
    match pick_room(Some(doc), false, Some((doc, "room")), None, None, false) {
        Pick::Off(why) => assert!(why.contains("no single world camera"), "{why}"),
        other => panic!("{other:?}"),
    }
    // The flag the spike's check reads follows the view that gets the structure.
    let cam = bevy::prelude::Entity::from_raw_u32(7).unwrap();
    assert_eq!(view_target(Some(cam), true), Some(cam));
    assert_eq!(view_target(None, true), None, "a structure but no view: the flag stays off");
    assert_eq!(view_target(Some(cam), false), None);
}

#[test]
fn the_frames_sizes_come_from_the_render_worlds_view() {
    use bevy::math::UVec2;
    let (full, half) = (UVec2::new(1280, 720), UVec2::new(640, 360));
    assert_eq!(frame_sizes(Some(full), Some(full), None), Some([full, full]), "no upscaler: the viewport");
    assert_eq!(frame_sizes(Some(full), Some(full), Some(half)), Some([half, full]), "the upscaler's override (render world)");
    assert_eq!(frame_sizes(None, None, Some(half)), None, "no output size: unknown");
    assert_eq!(square_in_picture(1280, Some([full, full])), SQUARE);
    assert_eq!(square_in_picture(1280, Some([half, full])), 2.0 * SQUARE, "a half-size main pass: squares twice as wide");
    assert_eq!(square_in_picture(2560, Some([full, full])), 2.0 * SQUARE, "a picture twice the output");
    assert_eq!(square_in_picture(1280, None), SQUARE, "unknown: as drawn");
}

#[test]
fn the_first_resolution_is_said_once_a_visit_whatever_the_indices_did() {
    let (doc, saloon) = (place(0x1, 3), place(0x2, 4));
    let some = [4, NONE, NONE, NONE];
    assert_eq!(slots_due(Some(doc), None, &some), Some(doc));
    assert_eq!(slots_due(Some(doc), Some(doc), &some), None, "said for the visit");
    assert_eq!(slots_due(Some(saloon), Some(doc), &some), Some(saloon), "the next visit, the same indices: said again");
    assert_eq!(slots_due(Some(doc), None, &[NONE; K]), None, "nothing resolved");
    assert_eq!(slots_due(None, None, &some), None, "no visit");
}

/// Only the world camera gets the RT bindings: extraction takes the camera by this filter
/// (fly.rs `WorldCamera`), which the reflection camera and extra cameras do not pass; shadow views
/// and prepasses are views of their own that never carry the component.
#[test]
fn only_the_world_camera_passes_the_extractions_filter() {
    use crate::fly::FlyCam;
    use crate::reflection::ReflectionCamera;
    use bevy::prelude::{Camera3d, Entity, World};
    let mut world = World::new();
    let fly = || FlyCam { yaw: 0.0, pitch: 0.0, speed: 1.0 };
    let main = world.spawn((Camera3d::default(), fly())).id();
    world.spawn((Camera3d::default(), fly(), ReflectionCamera));
    world.spawn(Camera3d::default());
    let found: Vec<Entity> = world.query_filtered::<Entity, crate::fly::WorldCamera>().iter(&world).collect();
    assert_eq!(found, [main]);
}

// ---------------------------------------------------------------------------------------
// The vendored keys.

/// The RT bit keeps its place, below the packed fields, and the bounce volume's keeps its place.
#[test]
fn the_rt_bit_keeps_its_place_below_the_packed_fields() {
    // Bit 34 and layout bit 24 by the slot table (#6214): 33 and 23 are held for #5963.
    assert_eq!(MeshPipelineKey::NVF_RT_EFFECTS.bits(), 1 << 34);
    assert_eq!(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS.bits(), 1 << 24);
    let skin = MeshPipelineViewLayoutKey::from(MeshPipelineKey::NVF_SKIN_ALBEDO);
    assert_eq!(MeshPipelineViewLayoutKey::NVF_SKIN_ALBEDO.bits(), 1 << 21);
    assert!(skin.contains(MeshPipelineViewLayoutKey::NVF_SKIN_ALBEDO));
    assert!(!skin.contains(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS));
    // Not the last flag since the surface buffer's bit 35 (#6151; pinned by nvf-shader-tests
    // `slot_table` and nvforever surface_buffer.rs): below it, and so below the fields.
    assert!(MeshPipelineKey::NVF_RT_EFFECTS.bits() < MeshPipelineKey::LAST_FLAG.bits());
    assert_eq!(MeshPipelineKey::NVF_RTGI_VOLUME.bits(), 1 << 30);
    assert_eq!(((MeshPipelineKey::LAST_FLAG.bits() << 1) - 1) & MeshPipelineKey::ALL_RESERVED_BITS.bits(), 0, "flags below the fields");
    let key = MeshPipelineKey::from_msaa_samples(4) | MeshPipelineKey::BLEND_ALPHA | MeshPipelineKey::NVF_RT_EFFECTS;
    assert_eq!(key.msaa_samples(), 4);
    assert_eq!(key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS), MeshPipelineKey::BLEND_ALPHA);
    assert_eq!(MeshPipelineViewLayoutKey::from(key) & MeshPipelineViewLayoutKey::NVF_RT_EFFECTS, MeshPipelineViewLayoutKey::NVF_RT_EFFECTS, "the key's bit gives the layout's");
    assert!(!MeshPipelineViewLayoutKey::from(MeshPipelineKey::NVF_RTGI_VOLUME).contains(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS));
}

// ---------------------------------------------------------------------------------------
// The pipeline list (vendored bevy_render nvf_manifest.rs; its own tests are not built here).

mod list {
    use bevy::render::render_resource::{PipelineManifest, PipelineRecipe, PipelineRecipeLayout, PipelineRecipeStage};
    use bevy::render::render_resource::{BindGroupLayoutEntry, BindingType, BufferBindingType, ShaderStages};
    use bevy::shader::ShaderDefVal;

    fn recipe(label: &str, defs: &[&'static str], structure: bool) -> PipelineRecipe {
        let mut entries = vec![BindGroupLayoutEntry { binding: 0, visibility: ShaderStages::FRAGMENT, ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }];
        if structure {
            entries.push(BindGroupLayoutEntry { binding: 53, visibility: ShaderStages::FRAGMENT, ty: BindingType::AccelerationStructure { vertex_return: false }, count: None });
        }
        PipelineRecipe::Compute {
            label: Some(label.into()),
            layout: vec![PipelineRecipeLayout { label: "group".into(), entries }],
            immediate_size: 0,
            stage: PipelineRecipeStage { shader: format!("s/{label}"), defs: defs.iter().map(|d| ShaderDefVal::from(*d)).collect(), entry: None, constants: vec![] },
            zero_init: true,
        }
    }

    /// A saved list of these recipes, all asked in the last run, under the header this
    /// bevy_render writes.
    fn saved(recipes: &[PipelineRecipe]) -> Vec<u8> {
        let mut bytes = PipelineManifest::new().to_bytes();
        for (o, r) in recipes.iter().enumerate() {
            bytes.extend_from_slice(serde_json::json!({ "r": 1, "o": o, "p": r }).to_string().as_bytes());
            bytes.push(b'\n');
        }
        bytes
    }

    #[test]
    fn the_nif_spikes_recipes_need_ray_queries_by_their_def_or_their_layout() {
        assert!(!recipe("plain", &["NVF_RTGI_VOLUME", "NVF_AMBIENT_OCCLUSION"], false).needs_ray_queries());
        assert!(recipe("spike", &[nvf_assets::nif_material::RT_SPIKE_DEF], false).needs_ray_queries());
        assert!(recipe("plumb", &[], true).needs_ray_queries(), "the view layout's structure alone (the plumbing arm, no def)");
    }

    #[test]
    fn recipes_that_trace_rays_never_displace_ordinary_ones_under_the_cap() {
        use bevy::render::render_resource::{MAX_REBUILT, RAY_RESERVE};
        // The ordinary ones asked in the run before, those that trace rays in the last run (so
        // first in the queue's order): before the slice's cap the latter would have pushed some
        // ordinary ones out.
        let mut bytes = PipelineManifest::new().to_bytes();
        bytes = String::from_utf8(bytes).unwrap().replace("run 1", "run 2").into_bytes();
        let line = |r: u32, o: usize, p: &PipelineRecipe| format!("{}\n", serde_json::json!({ "r": r, "o": o, "p": p }));
        let plain: String = (0..MAX_REBUILT).map(|i| line(1, i, &recipe(&format!("p{i}"), &[], false))).collect();
        let rays: String = (0..5).map(|i| line(2, i, &recipe(&format!("t{i}"), &[nvf_assets::nif_material::RT_SPIKE_DEF], true))).collect();
        let without = PipelineManifest::new();
        without.load(&[bytes.clone(), plain.clone().into_bytes()].concat());
        let mixed = PipelineManifest::new();
        mixed.load(&[bytes, plain.into_bytes(), rays.into_bytes()].concat());
        assert_eq!(without.queued(), MAX_REBUILT);
        assert_eq!(mixed.queued(), MAX_REBUILT, "the ordinary budget as before: all of them, none displaced");
        const { assert!(RAY_RESERVE >= 5) };
        assert_eq!(mixed.admit_ray_queries(), 5, "the reserve beyond the cap: those that trace rays always get some");
        assert_eq!(mixed.queued(), MAX_REBUILT + 5, "the ordinary ones untouched");
    }

    #[test]
    fn the_summary_waits_for_every_released_recipe() {
        use bevy::render::render_resource::RayStats;
        let r = |released, replayed, failed, claimed, dropped| RayStats { held: released, released, replayed, failed, claimed, dropped, loaded: true };
        assert!(!RayStats { loaded: false, ..r(0, 0, 0, 0, 0) }.complete(), "the file not read yet: no line");
        assert!(r(0, 0, 0, 0, 0).complete());
        assert!(!r(3, 2, 0, 0, 0).complete(), "one still to come: no line");
        assert!(r(3, 1, 1, 0, 1).complete());
        assert!(r(3, 2, 0, 1, 0).complete());
    }

    #[test]
    fn ray_query_recipes_are_held_until_the_rt_admission_and_kept_in_the_file() {
        let bytes = saved(&[recipe("plain", &[], false), recipe("spike", &[nvf_assets::nif_material::RT_SPIKE_DEF], true), recipe("plumb", &[], true)]);
        let off = PipelineManifest::new();
        assert_eq!(off.load(&bytes), 3, "all listed");
        assert_eq!((off.held_back(), off.queued()), (2, 1), "only the plain one built ahead");
        let kept = off.to_bytes();
        assert_eq!(kept.split(|b| *b == b'\n').filter(|l| !l.is_empty()).count(), 3 + 3, "the header and all three kept for a run with rays");
        // The aid on and the feature there change nothing before the admission (render.rs
        // tells the list only once each pipeline's limits were counted).
        let on = PipelineManifest::new();
        assert_eq!(on.load(&kept), 3);
        assert_eq!((on.held_back(), on.queued()), (2, 1), "held until admitted");
        assert_eq!(on.admit_ray_queries(), 2);
        assert_eq!(on.queued(), 3, "admitted: all built ahead");
        let r = on.ray_stats();
        assert_eq!((r.held, r.released, r.replayed, r.failed, r.claimed), (2, 2, 0, 0, 0));
    }
}

// ---------------------------------------------------------------------------------------
// Slice S1b: the hard arm.

mod hard {
    use super::super::pass::{half_contact_at, half_shader_text, half_size, lamp_words, nearer_neighbour, params_words, shader_text, texel_at, LampIn, RoomIn, ViewIn, END_GAP, LIFT, PARAMS_BYTES};
    use super::super::render::{drawn_fits, may_count, next_sample, rt_pipelines, sample_rates, PipeState, RtPipelines, SampleStep};
    use crate::rtgi_volume::Place;
    use super::super::spike::paired_sizes;
    use super::super::{arm_of, Arm, Mode};
    use bevy::math::{IVec2, Mat4, UVec2, Vec2, Vec3, Vec4};

    #[test]
    fn the_hard_arm_and_the_keys_cycle() {
        assert_eq!(arm_of(Some("hard")), Ok(Arm::Hard));
        assert_eq!(Mode::default(), Mode::Hard, "on at the start");
        assert_eq!(Mode::Hard.next(), Mode::Debug);
        assert_eq!(Mode::Debug.next(), Mode::Off);
        assert_eq!(Mode::Off.next(), Mode::Hard, "off, then the shadows again");
        assert_eq!((Mode::Off as u8, Mode::Hard as u8, Mode::Debug as u8), (0, 1, 2), "rt_shadows.wesl reads 0 off, 2 the debug view");
    }

    #[test]
    fn the_half_size_rounds_up() {
        assert!(super::super::pass::is_half(UVec2::new(640, 360), UVec2::new(1280, 720)));
        assert!(super::super::pass::is_half(UVec2::new(641, 361), UVec2::new(1281, 721)));
        assert!(!super::super::pass::is_half(UVec2::new(640, 360), UVec2::new(1920, 1080)));
        assert_eq!(half_size(UVec2::new(1280, 720)), UVec2::new(640, 360));
        assert_eq!(half_size(UVec2::new(1281, 721)), UVec2::new(641, 361));
        assert_eq!(half_size(UVec2::new(1, 1)), UVec2::new(1, 1));
    }

    #[test]
    fn a_slots_words_are_its_place_reach_and_cone() {
        assert_eq!(lamp_words(None), [Vec4::ZERO, Vec4::new(0.0, 0.0, 0.0, -2.0)], "empty: no reach");
        let point = LampIn { at: Vec3::new(1.0, 2.0, 3.0), range: 400.0, spot: None };
        assert_eq!(lamp_words(Some(point)), [Vec4::new(1.0, 2.0, 3.0, 400.0), Vec4::new(0.0, 0.0, 0.0, -2.0)]);
        let spot = LampIn { spot: Some((Vec3::new(0.0, 0.0, -2.0), std::f32::consts::FRAC_PI_3)), ..point };
        let [_, cone] = lamp_words(Some(spot));
        assert!((cone.truncate() - Vec3::NEG_Z).length() < 1e-6, "the direction made unit");
        assert!((cone.w - 0.5).abs() < 1e-6, "the cosine of the outer half angle");
        assert_eq!(lamp_words(Some(LampIn { range: f32::NAN, ..point }))[0].w, 0.0, "no number: empty");
        assert_eq!(lamp_words(Some(LampIn { range: -1.0, ..point }))[0].w, 0.0);
    }

    #[test]
    fn the_pass_uniform_is_laid_out_as_the_shader_reads_it() {
        let world_from_view = Mat4::from_translation(Vec3::new(10.0, 20.0, 30.0));
        // Reverse-Z, infinitely far, right-handed (as Bevy's perspective projection): fov 1, 16:9, near 5.
        let f = 1.0 / 0.5f32.tan();
        let clip_from_view = Mat4::from_cols(Vec4::new(f * 9.0 / 16.0, 0.0, 0.0, 0.0), Vec4::new(0.0, f, 0.0, 0.0), Vec4::new(0.0, 0.0, 0.0, -1.0), Vec4::new(0.0, 0.0, 5.0, 0.0));
        let lamps = [Some(LampIn { at: Vec3::ONE, range: 100.0, spot: None }), None, None, None];
        let words = params_words(ViewIn { world_from_view, clip_from_view, origin: UVec2::new(3, 5) }, UVec2::new(640, 360), UVec2::new(1280, 720), RoomIn { opaque: 7, textures_at: 11, colors_at: 13, mask: 0x0d }, &lamps);
        assert_eq!(words.len() as u64 * 4, PARAMS_BYTES);
        let f = |i: usize| f32::from_bits(words[i]);
        // The eye and the lift.
        assert_eq!([f(20), f(21), f(22), f(23)], [10.0, 20.0, 30.0, LIFT]);
        // The sizes, the viewport's origin, the shadow rays' mask, the room and the end gap.
        assert_eq!(words[24..36], [640, 360, 1280, 720, 3, 5, 0x0d, 0, 7, 11, 13, END_GAP]);
        // The first slot's reach, the empty slots'.
        assert_eq!(f(39), 100.0);
        assert_eq!(f(43), -2.0, "a point light");
        assert_eq!(f(47), 0.0, "the second slot empty");
        // world_from_clip takes a point on the view's axis back to the world: the eye's view z of a
        // point in front of it is minus its distance.
        let m = Mat4::from_cols_array(&std::array::from_fn(f));
        let row_z = Vec4::new(f(16), f(17), f(18), f(19));
        let ahead = world_from_view.transform_point3(Vec3::new(0.0, 0.0, -50.0));
        let clip = (clip_from_view * world_from_view.inverse()) * ahead.extend(1.0);
        let back = m * clip;
        assert!(((back.truncate() / back.w) - ahead).length() < 1e-3, "{back:?}");
        assert!((row_z.dot(ahead.extend(1.0)) + 50.0).abs() < 1e-3, "the view distance 50");
    }

    #[test]
    fn the_pass_shader_takes_either_kind_of_depth() {
        assert!(shader_text(false).unwrap().contains(&format!("const MATERIAL_WORDS: u32 = {}u;", nvf_rtgi_live::MATERIAL_WORDS)));
        assert!(shader_text(false).unwrap().contains("var depth: texture_depth_2d;"));
        assert!(shader_text(true).unwrap().contains("var depth: texture_depth_multisampled_2d;"));
        assert!(!shader_text(false).unwrap().contains("DEPTH_TEXTURE"));
    }

    #[test]
    fn half_contact_recovers_below_the_size_cap_but_stays_off_after_refusal() {
        let cap = UVec2::new(1920, 1080);
        let over = UVec2::new(1921, 1080);
        let small = UVec2::new(640, 360);
        assert_eq!([cap, over, small].map(|size| half_contact_at(true, size)), [true, false, true]);
        assert_eq!([cap, over, small].map(|size| half_contact_at(false, size)), [false; 3]);
    }

    #[test]
    fn half_contact_validates_for_either_depth_and_preserves_the_direct_kernel() {
        use wgpu::naga;
        for multisampled in [true, false] {
            let source = half_shader_text(multisampled).unwrap();
            // The direct kernel's lamp block once a slot (no loop: pass.wgsl) and the contact's one query.
            assert_eq!(source.matches("rayQueryInitialize(").count(), super::super::choose::K + 1);
            assert_eq!(source.matches("textureLoad(").count(), 1);
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default() | naga::valid::Capabilities::RAY_QUERY)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            assert!(source.contains("texture_storage_2d<rg32float, write>"));
            assert!(source.contains("atomicAdd(&counts[3]"));
            assert!(shader_text(multisampled).unwrap().contains("texture_storage_2d<r32float, write>"));
        }
    }

    #[test]
    fn pass_and_half_contact_guard_non_finite_rays() {
        let pass = include_str!("pass.wgsl");
        assert!(pass.contains("if !(d > 1e-7) || first_person(d) {"));
        // One branch, as before #8340: the lamp block sits at the depth it was run at on the Radeon 780M
        // (pass.wgsl, the comment above LAMP_SLOTS_BEGIN), so its marker is 12 spaces in, under one `if`.
        assert!(pass.contains("        if d > 1e-7 && !first_person(d) && raw_dist > 0.0 && raw_dist < 60000.0 && all(abs(world) < vec3<f32>(1e15)) {"));
        // No ray from a first-person shape's texel, the share the same as nvf_assets' (#8342).
        let share = nvf_assets::nif_material::FIRST_PERSON_DEPTH_SHARE;
        assert_eq!(share, 0.015625);
        assert!(pass.contains(&format!("const FIRST_PERSON_DEPTH_SHARE: f32 = {share};")), "pass.wgsl's share");
        assert!(pass.lines().any(|l| l == "            // LAMP_SLOTS_BEGIN"));
        assert!(!pass.contains("if raw_dist > 0.0"));
        assert!(pass.contains("n = select(vec3<f32>(0.0), normalize(n), ok);"));
        assert!(pass.contains("let ok = n2 > 1e-12 && n2 < 1e30;"));
        let half = include_str!("half_contact.wgsl");
        assert!(half.contains("if !(dot(n, n) >= 1e-8 && dot(n, n) < 1e30 && abs(n.y) < 0.90) { return 0.0; }"));
        assert!(half.contains("if !(dir2 > 1e-12 && dir2 < 1e30 && reach > 0.15 && reach < 1e6 && all(abs(origin) < vec3<f32>(1e15)))"));
    }

    /// The real kernel's lamps in the form the device was seen to run [observed: on a Radeon 780M under
    /// AMD's own Vulkan driver every form of the lamp loop tried crashed; the diagnostic variant
    /// `unrolled`, a start-up rewrite of the kernel text behind a debug switch on a local branch with
    /// the same code lines as this text, ran 18 of 18; then this text itself ran 14 of 14 there,
    /// driver 26.11.2]:
    /// pass.wgsl's one block written once a slot, no `for` or `loop` in or around it, no `continue`;
    /// each slot its own `k`, query, candidate loop and channel write; valid for either depth, plain
    /// and with contact.
    #[test]
    fn the_kernel_writes_its_lamp_block_once_a_slot_with_no_loop() {
        use super::super::choose::K;
        use super::super::pass::{SLOTS_BEGIN, SLOTS_END};
        use wgpu::naga;
        let file = include_str!("pass.wgsl");
        assert!(file.contains(&format!("const K: u32 = {K}u;")), "pass.wgsl's K is choose::K");
        assert_eq!((file.matches(SLOTS_BEGIN).count(), file.matches(SLOTS_END).count()), (1, 1), "the lamp block's markers");
        assert_eq!(file.matches("rayQueryInitialize").count(), 1, "the block held once in the file");
        let count = |t: &str, what: &str| t.matches(what).count();
        let lines = |t: &str| t.lines().map(str::trim).collect::<Vec<_>>().join("\n");
        for multisampled in [true, false] {
            for source in [shader_text(multisampled).unwrap(), half_shader_text(multisampled).unwrap()] {
                let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
                naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default() | naga::valid::Capabilities::RAY_QUERY)
                    .validate(&module)
                    .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
                let lamps = &source[source.find(SLOTS_BEGIN).expect("the begin marker")..source.find(SLOTS_END).expect("the end marker")];
                assert!(!lamps.contains("for (") && !lamps.contains("loop {") && !lamps.contains("continuing {"), "no loop around the lamps");
                assert_eq!(count(lamps, "continue;"), 0);
                assert_eq!(count(lamps, "rayQueryInitialize"), K, "one query a slot");
                assert!((0..K).all(|k| count(lamps, &format!("let k = {k}u;")) == 1), "one block a slot");
                assert_eq!(count(lamps, "let k = "), K);
                assert_eq!(count(lamps, "vis[k] = 0.0;"), K, "each slot's own channel");
                assert_eq!(count(lamps, "rays += 1u;"), K);
                assert_eq!(count(lamps, "rayQueryGetCandidateIntersection"), K);
                // The candidate loop, whole and the same in each slot (the file's own lines).
                let candidates = lines(&file[file.find("while rayQueryProceed(&rq) {").unwrap()..file.find("if rayQueryGetCommittedIntersection(&rq)").unwrap()]);
                assert_eq!(lines(lamps).matches(&candidates).count(), K, "the candidate loop once a slot");
                // The direct kernel's queries are the lamps' alone (the contact's own beside them).
                let outside = source.replacen(lamps, "", 1);
                assert_eq!(count(&outside, "rayQueryInitialize") > 0, source.contains("fn half_contact("), "no lamp query outside the block");
                assert!(!source.contains("for (var k"), "no loop over the slots anywhere");
                // No loop wrapped around the block either: the lamp part, from the rays' origin to the
                // texel's visibility store, its comments left out. Scoped to it: the contact kernel's
                // own `for` around its queries (half_contact.wgsl, among the functions above the entry
                // point; its call comes before the origin) is not the lamp part.
                let part = &source[source.find("let origin = world + n").expect("the rays' origin")..source.find("textureStore(visibility, vec2<i32>(id.xy), vis);").expect("the visibility store")];
                let code: Vec<&str> = part.lines().map(|l| l.split("//").next().unwrap_or_default().trim()).filter(|l| !l.is_empty()).collect();
                assert!(code.iter().all(|l| !l.contains("for (") && !l.contains("loop {") && !l.contains("continuing {") && !l.contains("continue;")), "no loop in the lamp part");
                let whiles: Vec<&&str> = code.iter().filter(|l| l.contains("while")).collect();
                assert!(whiles.len() == K && whiles.iter().all(|l| **l == "while rayQueryProceed(&rq) {"), "the candidate loops alone: {whiles:?}");
            }
        }
    }

    #[test]
    fn a_jittered_projection_is_inverted_as_the_prepass_drew_with_it() {
        // Bevy jitters clip_from_view (TemporalJitter::jitter_projection: a sub-pixel offset in its
        // third column); the pass inverts the very matrix the prepass drew with: a point projected
        // with the jittered matrix comes back to itself.
        let world_from_view = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let f = 1.0 / 0.5f32.tan();
        let mut clip_from_view = Mat4::from_cols(Vec4::new(f * 9.0 / 16.0, 0.0, 0.0, 0.0), Vec4::new(0.0, f, 0.0, 0.0), Vec4::new(0.0, 0.0, 0.0, -1.0), Vec4::new(0.0, 0.0, 5.0, 0.0));
        clip_from_view.z_axis.x += 0.3 / 640.0;
        clip_from_view.z_axis.y -= 0.2 / 360.0;
        let words = params_words(ViewIn { world_from_view, clip_from_view, origin: UVec2::ZERO }, UVec2::new(640, 360), UVec2::new(1280, 720), RoomIn { opaque: 0, textures_at: 0, colors_at: 0, mask: 0xff }, &[None; 4]);
        let m = Mat4::from_cols_array(&std::array::from_fn(|i| f32::from_bits(words[i])));
        let p = world_from_view.transform_point3(Vec3::new(4.0, -2.0, -40.0));
        let clip = clip_from_view * world_from_view.inverse() * p.extend(1.0);
        let back = m * clip;
        assert!(((back.truncate() / back.w) - p).length() < 1e-3);
    }

    #[test]
    fn the_upsample_maps_a_texels_pixel_centre_onto_it() {
        // Texel i holds pixel 2i, centre 2i + 0.5: the fragment there reads texel i itself, no part
        // of the next.
        for i in [0, 1, 7, 100] {
            let (base, part) = texel_at(Vec2::splat(2.0 * i as f32 + 0.5));
            assert_eq!(base, IVec2::splat(i));
            assert_eq!(part, Vec2::ZERO);
        }
        // The pixel between (2i + 1, centre 2i + 1.5): half of each.
        let (base, part) = texel_at(Vec2::new(3.5, 3.5));
        assert_eq!((base, part), (IVec2::splat(1), Vec2::splat(0.5)));
        // The old mapping (frag / 2 - 0.5) put texel i's own pixel a quarter texel before it.
        let old = |r: f32| r * 0.5 - 0.5;
        assert_eq!(old(4.5), 1.75, "the shift that was");
    }

    #[test]
    fn the_normal_takes_the_neighbour_on_the_texels_own_surface() {
        // A silhouette to the right (a far wall behind): the left neighbour, on the same surface.
        assert_eq!(nearer_neighbour(100.0, Some(101.0), Some(900.0)), -1);
        // To the left: the right one.
        assert_eq!(nearer_neighbour(100.0, Some(900.0), Some(99.0)), 1);
        // Nothing drawn on one side: the other; on neither: none.
        assert_eq!(nearer_neighbour(100.0, None, Some(500.0)), 1);
        assert_eq!(nearer_neighbour(100.0, Some(500.0), None), -1);
        assert_eq!(nearer_neighbour(100.0, None, None), 0);
    }

    #[test]
    fn the_drawn_rectangle_must_lie_in_the_prepass_depth() {
        let depth = UVec2::new(1280, 720);
        assert!(drawn_fits(UVec2::ZERO, depth, depth));
        assert!(drawn_fits(UVec2::new(0, 0), UVec2::new(853, 480), depth), "an upscaler's top-left region");
        assert!(!drawn_fits(UVec2::new(10, 0), depth, depth), "past the right edge");
        assert!(!drawn_fits(UVec2::ZERO, UVec2::new(1920, 1080), depth), "a resize not yet in the prepass");
        assert!(!drawn_fits(UVec2::ZERO, UVec2::ZERO, depth));
    }

    #[test]
    fn a_visits_sample_is_taken_once_with_its_own_visit_and_size() {
        let doc = Place { cell: 1, travels: 0, game: Some(1) };
        let saloon = Place { cell: 2, travels: 1, game: Some(1) };
        let s = UVec2::new(640, 360);
        let big = UVec2::new(960, 540);
        assert_eq!(next_sample(None, None, doc, s), SampleStep::Start, "the first");
        assert_eq!(next_sample(Some((doc, s)), None, doc, s), SampleStep::Keep, "counting");
        assert_eq!(next_sample(None, Some((doc, s)), doc, s), SampleStep::Keep, "sampled already: nothing to count");
        assert_eq!(next_sample(Some((doc, s)), None, saloon, s), SampleStep::Start, "a travel: anew");
        assert_eq!(next_sample(Some((doc, s)), None, doc, big), SampleStep::Start, "a resize: anew");
        // Size A sampled, B begun, A back before B finished: B's partial sample is dropped, never
        // reported with A's dispatches in it.
        assert_eq!(next_sample(Some((doc, big)), Some((doc, s)), doc, s), SampleStep::Drop);
        assert_eq!(sample_rates(1200, 60, 120), Some((10.0, 0.5)));
        assert_eq!(sample_rates(1, 1, 0), None);
    }

    /// The contact line follows the entry's admitted line of its visit (rt-bounce-look-pronounced):
    /// a frame with contact rays counts only once that line was said for the same visit.
    #[test]
    fn contact_frames_count_only_after_the_visits_admitted_line() {
        let doc = Place { cell: 1, travels: 0, game: Some(1) };
        let saloon = Place { cell: 2, travels: 1, game: Some(1) };
        assert!(!may_count(true, || Some(None), saloon), "not yet admitted");
        assert!(!may_count(true, || Some(Some(doc)), saloon), "the last visit's line, not this one's");
        assert!(may_count(true, || Some(Some(saloon)), saloon), "admitted");
        assert!(may_count(false, || panic!("no lock without contact rays"), saloon), "no contact rays: the lamp shadows' count as before, the word not asked");
        assert!(may_count(true, || None, saloon), "no entry: as before");
    }

    #[test]
    fn rt_pipelines_are_told_by_their_layout_and_pass() {
        use bevy::render::render_resource::{BindGroupLayoutDescriptor, PipelineDescriptor, RenderPipelineDescriptor};
        let structure = wgpu::BindGroupLayoutEntry { binding: 53, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::AccelerationStructure { vertex_return: false }, count: None };
        let make = |rt: bool, prepass: bool| {
            let mut d = RenderPipelineDescriptor::default();
            if rt {
                d.layout.push(BindGroupLayoutDescriptor { label: "view".into(), entries: vec![structure] });
            }
            if prepass {
                d.vertex.shader_defs.push("PREPASS_PIPELINE".into());
            }
            PipelineDescriptor::RenderPipelineDescriptor(Box::new(d))
        };
        let all = [
            (make(true, false), PipeState::Pending),
            (make(true, false), PipeState::Ready),
            (make(true, false), PipeState::Ready),
            (make(true, false), PipeState::Failed),
            (make(false, false), PipeState::Pending),
            (make(true, true), PipeState::Ready),
        ];
        let rt = rt_pipelines(all.iter().map(|(d, r)| (d, *r)));
        assert_eq!((rt.pending, rt.ready, rt.failed, rt.prepass), (1, 2, 1, 1), "a failed one is not pending; a prepass one counted apart (none in the game)");
        // The ready set is the same for the same pipelines, another for others.
        let same = rt_pipelines(all.iter().map(|(d, r)| (d, *r)));
        assert_eq!(rt.set, same.set);
        // A shader Bevy waits for (it queues the pipeline again) is not a failure.
        assert_eq!(PipeState::of_error(&bevy::shader::ShaderCacheError::ShaderImportNotYetAvailable), PipeState::Pending);
        let fewer = rt_pipelines(all.iter().take(2).map(|(d, r)| (d, *r)));
        assert_ne!(rt.set, fewer.set);
        assert_eq!(RtPipelines::default().set, 0);
    }

    #[test]
    fn the_spikes_picture_is_judged_by_the_sizes_it_was_asked_with() {
        let a = [UVec2::new(640, 360), UVec2::new(1280, 720)];
        let b = [UVec2::new(960, 540), UVec2::new(1280, 720)];
        assert_eq!(paired_sizes((Some(a), 3), (Some(a), 3), 1280), Some(Some(a)));
        assert_eq!(paired_sizes((Some(a), 3), (Some(b), 4), 1280), None, "an upscaler's change between: asked again");
        assert_eq!(paired_sizes((Some(a), 3), (Some(a), 5), 1280), None, "a change and its reverse between: seen by the count");
        assert_eq!(paired_sizes((Some(a), 3), (Some(a), 3), 1920), None, "a picture of another width");
        assert_eq!(paired_sizes((None, 0), (None, 0), 1280), Some(None), "unknown both times: as drawn");
        assert_eq!(paired_sizes((None, 0), (Some(a), 1), 1280), None);
    }

    /// The hook in the vendored `pbr_functions` (`NVF_LIGHTS_RT_SHADOWS`, #6219): in the
    /// display-value run with the hard arm, the slotted lamps' lines are in the point and the
    /// spot loops, and the ambient occlusion's lamp lines they replace stay under the def's
    /// absence; without the arm those lines are as the occlusion's hook has them.
    #[test]
    fn the_hook_keeps_the_stock_lines() {
        use crate::lights::{hook_text, PbrFunctionsRun};
        let rt = hook_text::hooked(PbrFunctionsRun { physical: false, sss: false, rt_hard: true, pairing: false });
        let plain = hook_text::display();
        assert!(crate::sun_visibility::tests::balanced(&rt));
        assert_eq!(rt.matches("@if(NVF_RT_SHADOWS)\n        let nvf_rt_slot = nvf_rt_slot_of(light_id);").count(), 2, "the point and the spot loops");
        assert!(!plain.contains("nvf_rt_slot"), "nothing of the hook without the arm");
        let stock = plain.matches("@if(NVF_AMBIENT_OCCLUSION)\n        if nvf_display").count();
        assert!(stock >= 2, "the occlusion's lamp lines, point and spot");
        assert!(!rt.contains("@if(NVF_AMBIENT_OCCLUSION)\n        if nvf_display"), "the AO lines now carry the def's absence");
        assert_eq!(rt.matches("@if(NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)\n        if nvf_display").count(), stock, "each kept under !NVF_RT_SHADOWS");
        // The gate is in either text (the display-value sum's).
        assert!(rt.contains("    if specular_occlusion > 0.0 {\n"));
    }
}

#[test]
fn alc_keeps_the_slotted_lamps_unless_the_pass_is_available() {
    use super::{slots_acting, Mode};
    assert!(slots_acting(Mode::Hard, true));
    assert!(slots_acting(Mode::Debug, true));
    assert!(!slots_acting(Mode::Off, true), "F6 off: ALC as chosen");
    assert!(!slots_acting(Mode::Hard, false), "the pass failed or stopped dispatching: the lamps back to ALC");
}

#[test]
fn a_travels_watch_goes_on_past_the_binding_for_the_pipelines_it_brings() {
    use super::render::{watch_step, TravelWatch, WATCH_FRAMES};
    let visit = crate::rtgi_volume::Place { cell: 2, travels: 1, game: Some(1) };
    let mut w = TravelWatch { visit, most: 0, bound_frames: None, at_crossing: 0, asked: None };
    // Before the view has its structure: nothing pending yet (the loading screen made the rest).
    for _ in 0..5 {
        let (n, due) = watch_step(w, 0, false);
        assert!(!due);
        w = n;
    }
    // Bound: the RT pipelines are asked for in the frames after, and the watch sees them.
    let (n, due) = watch_step(w, 0, true);
    assert!(!due, "not at the binding itself");
    w = n;
    let (n, _) = watch_step(w, 37, true);
    w = n;
    let mut said = None;
    for i in 0..WATCH_FRAMES {
        let (n, due) = watch_step(w, if i < 10 { 12 } else { 0 }, true);
        w = n;
        if due {
            said = Some(w);
            break;
        }
    }
    let w = said.expect("said within the watch's frames");
    assert_eq!(w.most, 37, "the most seen, in the frames after the binding");
    assert_eq!(w.bound_frames, Some(WATCH_FRAMES));
}

#[test]
fn availability_is_the_visits_own_and_ages() {
    use super::render::available;
    use super::Mode;
    let doc = crate::rtgi_volume::Place { cell: 1, travels: 0, game: Some(1) };
    let saloon = crate::rtgi_volume::Place { cell: 2, travels: 1, game: Some(1) };
    assert!(available(Mode::Hard, Some((doc, 100)), Some(doc), 105, false));
    assert!(!available(Mode::Hard, Some((doc, 100)), Some(saloon), 101, false), "the last room's dispatch is not the new room's");
    assert!(!available(Mode::Hard, Some((doc, 100)), Some(doc), 200, false), "a node that stopped ages out");
    assert!(!available(Mode::Hard, Some((doc, 100)), Some(doc), 101, true), "the depth kind's pipeline failed");
    assert!(!available(Mode::Off, Some((doc, 100)), Some(doc), 101, false));
    assert!(!available(Mode::Hard, None, Some(doc), 0, false), "never dispatched");
}

#[test]
fn a_travels_line_says_whether_the_visit_is_the_cell_it_asked_for() {
    use super::render::asked_words;
    let saloon = crate::rtgi_volume::Place { cell: 0x1234, travels: 1, game: Some(1) };
    assert_eq!(asked_words(saloon, Some(0x1234)), "yes");
    assert_eq!(asked_words(saloon, Some(0x9999)), "no");
    assert_eq!(asked_words(saloon, None), "not known");
}

/// The console's `coc` sends nvf_play's `TravelRequest` (console.rs), the loading screen a `Travel`:
/// either records the interior asked for.
#[test]
fn a_travel_request_and_a_travel_record_the_interior_asked_for() {
    use bevy::prelude::*;
    let mut app = App::new();
    app.add_message::<nvf_play::loading::TravelRequest>().add_message::<nvf_play::Travel>().init_resource::<super::AskedCell>().add_systems(Update, super::asked_cell);
    let travel = |interior: Option<u32>| nvf_play::Travel { world: None, interior, feet: [0.0; 3], heading_deg: 0.0, pitch_deg: None };
    app.world_mut().write_message(nvf_play::loading::TravelRequest(travel(Some(0x0001_2345))));
    app.update();
    let read = |app: &App| *app.world().resource::<super::AskedCell>().0.lock().unwrap();
    assert_eq!(read(&app), Some(0x0001_2345), "the coc's request");
    app.world_mut().write_message(travel(Some(0x0006_7890)));
    app.update();
    assert_eq!(read(&app), Some(0x0006_7890), "the travel the screen sent");
    app.update();
    assert_eq!(read(&app), Some(0x0006_7890), "kept while nothing travels");
}

#[test]
fn the_watch_takes_the_interior_asked_as_its_view_is_bound() {
    use super::render::{asked_at_binding, TravelWatch};
    let visit = crate::rtgi_volume::Place { cell: 0x0006_7890, travels: 1, game: Some(1) };
    let w = TravelWatch { visit, most: 0, bound_frames: None, at_crossing: 0, asked: None };
    assert_eq!(asked_at_binding(w, Some(1)), None, "before the binding: not taken (the request may be the last travel's)");
    let bound = TravelWatch { bound_frames: Some(0), ..w };
    assert_eq!(asked_at_binding(bound, Some(0x0006_7890)), Some(0x0006_7890));
    let later = TravelWatch { bound_frames: Some(5), asked: Some(0x0006_7890), ..w };
    assert_eq!(asked_at_binding(later, Some(0x0009_9999)), Some(0x0006_7890), "kept: a next travel's request does not replace it");
}

/// Slice S2's aids: the bounce light's structure traced as it was, a number of instances, the top
/// level built every frame, the doors' seconds; anything else is refused.
#[test]
fn s2s_aids_take_their_texts_and_refuse_anything_else() {
    use super::{s2_aids_of, S2Aids};
    assert_eq!(s2_aids_of(None, None, None, None), Ok(S2Aids::default()));
    let all = s2_aids_of(Some("room"), Some(" 200 "), Some("every"), Some("4.5")).unwrap();
    assert_eq!(all, S2Aids { room_only: true, count: Some(200), every: true, doors: Some(4.5) });
    assert_eq!(s2_aids_of(None, Some("0"), None, None).unwrap().count, Some(0));
    assert!(s2_aids_of(Some("static"), None, None, None).is_err());
    assert!(s2_aids_of(None, Some("lots"), None, None).is_err());
    assert!(s2_aids_of(None, Some("99999"), None, None).is_err(), "past the most movables");
    assert!(s2_aids_of(None, None, Some("always"), None).is_err());
    assert!(s2_aids_of(None, None, None, Some("-1")).is_err());
    assert!(s2_aids_of(None, None, None, Some("soon")).is_err());
    assert!(super::s2_line(&all).contains("NVF_PLAY_DEBUG_RT_SHADOWS_SCENE=room"));
}

/// The door check counts the probed leaves of the doors the aid opened: how many left their opening,
/// their ray before, and after their old opening's ray (to meet nothing) and their new place's (to meet
/// their own leaf); a leaf of a door not opened counts in nothing, one opened that stayed counts as
/// not left.
#[test]
fn the_door_check_counts_the_opened_leaves() {
    use super::render::{away, check_counts};
    let opened = [true, false, true];
    let left = [true, false, true];
    let after = [(false, false), (true, true), (true, true), (true, false), (false, false), (true, true)];
    assert_eq!(check_counts(&opened, &left, &[true, true, true], &after), (2, 2, 2, 2, 2), "the unopened leaf's rays are not counted");
    let closed_copy = [(true, false), (true, true), (true, true), (true, true), (false, false), (true, true)];
    assert_eq!(check_counts(&opened, &left, &[true, false, false], &closed_copy), (2, 2, 1, 1, 2), "a copy left in the old opening is met there");
    assert_eq!(check_counts(&opened, &[true, false, false], &[true, true, true], &after), (2, 1, 2, 1, 1), "an opened leaf that stayed counts as not left");
    assert_eq!(check_counts(&opened, &left, &[], &[]), (2, 2, 0, 0, 0), "an answer not there counts as nothing proven");
    let same = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    assert!(!away(Some(same)));
    let mut turned = same;
    turned[0] = 0.0;
    turned[2] = 1.0;
    assert!(away(Some(turned)));
    assert!(away(None), "gone");
}

/// The bounce light's results are not changed by slice S2: its kernel's three ray queries (the
/// gather, the near triangles', and the one shadow-ray window that the lamps' shadow rays and the
/// exterior window's rays towards the sun share since #7336, `clear_window`)
/// still meet every instance (mask 0xff) of
/// its own one-instance structure, which the effects never build into or mask.
#[test]
fn the_bounce_kernels_ray_masks_stay_whole() {
    let inits: Vec<&str> = nvf_rtgi_live::WGSL.lines().filter(|l| l.contains("rayQueryInitialize(")).collect();
    assert_eq!(inits.len(), 3, "{inits:?}");
    assert!(inits.iter().all(|l| l.contains("RayDesc(") && l.contains(", 0xffu,")), "{inits:?}");
}

/// A pass not available to its lamps (no structure, refused, not dispatching) gives the main pass no
/// slot, at once: none of its lamps is taken as RT-shadowed (their ambient occlusion kept, ALC's).
#[test]
fn an_unavailable_pass_names_no_slot_to_the_main_pass() {
    use super::render::{available, slots_shown};
    let place = crate::rtgi_volume::Place { cell: 1, travels: 0, game: Some(1) };
    assert_eq!(slots_shown([3, NONE, 9, 1], true), [3, NONE, 9, 1]);
    assert_eq!(slots_shown([3, NONE, 9, 1], false), [NONE; K]);
    // Not traced (refused): unavailable in the very frame, whatever the last dispatch.
    let traced = false;
    assert!(!(traced && available(super::Mode::Hard, Some((place, 10)), Some(place), 11, false)));
}

/// A structure let go to be made again with references placed on their own is waited for until
/// the queue is past it, so that the two are never counted on the budget at once (#8341); one of
/// another visit is forgotten.
#[test]
fn a_structure_made_again_waits_for_the_last_ones_drain() {
    use super::render::{drain_wait, Drain};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let here = crate::rtgi_volume::Place { cell: 0x0001_0203, travels: 2, game: Some(1) };
    let other = crate::rtgi_volume::Place { travels: 3, ..here };
    let mut draining = None;
    assert_eq!(drain_wait(&mut draining, here), Drain::None, "nothing let go");
    let done = Arc::new(AtomicBool::new(false));
    draining = Some((here, done.clone()));
    assert_eq!(drain_wait(&mut draining, here), Drain::Waiting, "the queue not past it");
    assert_eq!(drain_wait(&mut draining, here), Drain::Waiting, "nor in the next frame");
    done.store(true, Ordering::Release);
    assert_eq!(drain_wait(&mut draining, here), Drain::Drained, "built now");
    assert!(draining.is_none(), "and forgotten");
    assert_eq!(drain_wait(&mut draining, here), Drain::None);
    draining = Some((here, Arc::new(AtomicBool::new(false))));
    assert_eq!(drain_wait(&mut draining, other), Drain::None, "another visit's");
    assert!(draining.is_none(), "forgotten");
}

/// With the lamp shadows off (the contact rays alone, `Mode::Off`) no lamp's housing is judged:
/// no direct ray is traced for them, and a housing would only rebuild the top level (#8342).
#[test]
fn no_housing_is_judged_with_the_lamp_shadows_off() {
    use super::render::housing_lamps;
    use super::Mode;
    use bevy::math::Vec3;
    let mut at = [None; K];
    at[0] = Some(Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(housing_lamps(Mode::Off, at), [None; K]);
    assert_eq!(housing_lamps(Mode::Hard, at), at);
    assert_eq!(housing_lamps(Mode::Debug, at), at);
}
