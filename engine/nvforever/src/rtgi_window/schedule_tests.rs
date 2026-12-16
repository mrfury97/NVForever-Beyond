use super::*;

const DIMS: [u32; 3] = [64, 24, 64];

#[test]
fn numbers_and_places_go_both_ways() {
    let low = [-1070, 40, 130];
    for i in [0, 1, 63, 64, 64 * 24 - 1, 64 * 24, 64 * 24 * 64 - 1] {
        let p = place(low, DIMS, i);
        assert_eq!(index(low, DIMS, p), Some(i), "{i} at {p:?}");
    }
    assert_eq!(place(low, DIMS, 1), [-1069, 40, 130], "x fastest");
    assert_eq!(place(low, DIMS, 64), [-1070, 41, 130], "then up");
    assert_eq!(place(low, DIMS, 64 * 24), [-1070, 40, 131], "then z");
    assert_eq!(index(low, DIMS, [-1071, 40, 130]), None);
    assert_eq!(index(low, DIMS, [-1070 + 64, 40, 130]), None);
    assert_eq!(places(low, DIMS).len(), 64 * 24 * 64);
    assert_eq!(places(low, [2, 1, 2]), vec![[-1070, 40, 130], [-1069, 40, 130], [-1070, 40, 131], [-1069, 40, 131]]);
}

#[test]
fn the_window_stays_while_the_camera_is_near_its_anchor() {
    let low = [0, 0, 0];
    // Anchor (32, 8, 32).
    assert_eq!(anchor(low, DIMS, 8), [32, 8, 32]);
    for camera in [[32, 8, 32], [40, 8, 32], [24, 12, 40], [32, 4, 24]] {
        assert_eq!(recentre(low, DIMS, 8, camera), None, "{camera:?}");
    }
}

#[test]
fn the_window_moves_in_steps_of_eight_on_the_axes_strayed_on() {
    let low = [0, 0, 0];
    assert_eq!(recentre(low, DIMS, 8, [41, 8, 32]), Some([8, 0, 0]), "nine across: one step");
    assert_eq!(recentre(low, DIMS, 8, [32, 8, 21]), Some([0, 0, -8]), "eleven back: one step");
    assert_eq!(recentre(low, DIMS, 8, [45, 8, 32]), Some([16, 0, 0]), "thirteen: the nearer of one and two steps");
    assert_eq!(recentre(low, DIMS, 8, [32, 13, 32]), Some([0, 8, 0]), "five up: a step");
    assert_eq!(recentre(low, DIMS, 8, [51, 3, 32]), Some([16, -8, 0]), "across and down at once");
    // After the move the camera is within half a step of the new anchor on every axis it strayed on.
    for camera in [[41, 8, 32], [45, 8, 32], [-100, 30, 77], [32, -20, 32]] {
        let new = recentre(low, DIMS, 8, camera).expect("strayed");
        assert_eq!(recentre(new, DIMS, 8, camera), None, "{camera:?} from {new:?}");
        let at = anchor(new, DIMS, 8);
        assert!((0..3).all(|k| (camera[k] - at[k]).abs() <= STEP / 2), "{camera:?} {at:?}");
    }
}

#[test]
fn the_overlap_of_two_windows() {
    let o = overlap([0, 0, 0], [8, 0, -8], DIMS).expect("they share most");
    assert_eq!(o, Overlap { from: [9, 1, 1], to: [1, 1, 9], size: [56, 24, 56] });
    assert_eq!(overlap([0, 0, 0], [0, 0, 0], DIMS), Some(Overlap { from: [1, 1, 1], to: [1, 1, 1], size: DIMS }), "the same window whole");
    assert_eq!(overlap([0, 0, 0], [64, 0, 0], DIMS), None, "side by side, nothing shared");
    assert_eq!(overlap([0, 0, 0], [0, -30, 0], DIMS), None);
    let o = overlap([0, 0, 0], [-8, 8, 0], DIMS).expect("shared");
    assert_eq!(o, Overlap { from: [1, 9, 1], to: [9, 1, 1], size: [56, 16, 64] });
}

#[test]
fn an_overlap_copies_once_a_slab() {
    let o = overlap([0, 0, 0], [8, 0, -8], DIMS).expect("shared");
    let copies = slab_copies(&o, DIMS, 4);
    assert_eq!(copies.len(), 4);
    // 64 + 2 texels from a slab to the next along z.
    assert_eq!(copies[0], ([9, 1, 1], [1, 1, 9], [56, 24, 56]));
    assert_eq!(copies[3], ([9, 1, 1 + 3 * 66], [1, 1, 9 + 3 * 66], [56, 24, 56]));
    // No copy reaches past its slab, nor into the next one's shell.
    for (from, to, size) in copies {
        let (fs, ts) = (from[2] % 66, to[2] % 66);
        assert!(fs >= 1 && fs + size[2] <= 65 && ts >= 1 && ts + size[2] <= 65);
        assert!(from[0] + size[0] <= 65 && to[1] + size[1] <= 25);
    }
}

#[test]
fn a_pass_takes_never_solved_nearest_first_then_sweeps() {
    let dims = [4, 1, 4];
    let mut s = Schedule::new([0, 0, 0], dims);
    let eye = Vec3::new(0.0, 0.0, 0.0);
    let first = s.take(eye, 4, 1);
    assert_eq!(first, 0..1);
    assert!(!s.written, "a new order is to be written first");
    // The four nearest to the corner: (0,0), (1,0), (0,1), (1,1).
    let mut got: Vec<u32> = s.order[..4].to_vec();
    got.sort_unstable();
    assert_eq!(got, vec![0, 1, 4, 5]);
    assert_eq!(s.counts(), [12, 0, 4]);
    s.written = true;
    assert_eq!(s.take(eye, 4, 2), 1..3);
    assert!(s.written, "the same order");
    assert_eq!(s.take(eye, 4, 8), 3..4, "the pass's last batch");
    assert_eq!(s.counts(), [0, 0, 16]);
    assert_eq!(s.sweep(), 1.0);
    // The next frame starts a new pass, nearest first again: the camera stood, so the same order
    // (by distance alone, every point was never solved), not made or written again.
    let order = s.order.clone();
    assert_eq!(s.take(eye, 4, 1), 0..1);
    assert_eq!(s.passes, 1);
    assert!(s.written, "the same order: nothing to write");
    assert_eq!(s.order, order);
    // A pass that ends with the camera moved makes it again, from there.
    s.take(eye, 4, 8);
    let far = Vec3::new(3.0, 0.0, 3.0);
    assert_eq!(s.take(far, 4, 1), 0..1);
    assert_eq!(s.passes, 2);
    assert!(!s.written, "made again from the far corner");
    assert_eq!(s.order[0], 15, "nearest to it first");
}

/// The order is the exact nearest-first one to a quarter of a spacing: within each state, no point
/// comes after one more than a quarter of a spacing further off; every point once.
#[test]
fn the_order_is_nearest_first_to_a_quarter_spacing() {
    let mut s = Schedule::new([-40, 7, 300], DIMS);
    let eye = Vec3::new(-8.3, 15.6, 333.1);
    s.take(eye, 512, 3);
    s.stale_all();
    // Ordered, not taken: the states are those it was made by.
    s.due(eye + Vec3::splat(5.0), 512, 1);
    let mut seen = vec![false; s.len()];
    for i in &s.order {
        assert!(!std::mem::replace(&mut seen[*i as usize], true), "{i} twice");
    }
    assert!(seen.iter().all(|s| *s), "every point");
    let from = s.from.expect("made");
    let far = |i: u32| {
        let p = place(s.low, DIMS, i as usize);
        (Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) - from).length()
    };
    for w in s.order.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (sa, sb) = (s.state[a as usize], s.state[b as usize]);
        assert!(sa <= sb, "by state first");
        if sa == sb {
            assert!(far(b) + 0.25 >= far(a), "{a} at {} before {b} at {}", far(a), far(b));
        }
    }
}

/// A batch size that changes in the middle of a pass (a relight with another number of
/// directionals) repeats a few points and skips none: the pass counts points, not batches.
#[test]
fn a_batch_size_changed_in_a_pass_skips_no_point() {
    let mut s = Schedule::new([0, 0, 0], [8, 1, 8]);
    let eye = Vec3::ZERO;
    s.take(eye, 10, 2);
    assert_eq!((s.next, s.counts()[2]), (20, 20));
    s.written = true;
    // Batches of 6: the one the 20 points taken end in (18..24) comes next.
    assert_eq!(s.take(eye, 6, 1), 3..4);
    assert_eq!((s.next, s.counts()[2]), (24, 24), "18..20 again, none skipped");
    // Batches of 16: 16..32 next, 16..24 again.
    assert_eq!(s.take(eye, 16, 1), 1..2);
    assert_eq!((s.next, s.counts()[2]), (32, 32));
    // To the pass's end at any size: every point solved once at least.
    while s.passes == 0 && s.next < 64 {
        s.take(eye, 7, 1);
    }
    assert_eq!(s.counts(), [0, 0, 64]);
}

/// Batches whose order the device does not have yet (its write refused) are not counted solved:
/// `due` alone leaves every state and the pass as they were.
#[test]
fn batches_count_solved_only_once_their_order_is_written() {
    let mut s = Schedule::new([0, 0, 0], [4, 1, 4]);
    let batches = s.due(Vec3::ZERO, 4, 2);
    assert_eq!(batches, 0..2);
    assert!(!s.written);
    assert_eq!((s.counts(), s.next), ([16, 0, 0], 0), "nothing counted: the order is not on the device");
    // The next frame, the order written: the same batches.
    assert_eq!(s.due(Vec3::ZERO, 4, 2), 0..2);
    s.written = true;
    s.solved(0..2, 4);
    assert_eq!((s.counts(), s.next), ([8, 0, 8], 8));
}

#[test]
fn the_order_is_made_again_when_the_camera_moves_while_points_are_left() {
    let dims = [8, 1, 8];
    let mut s = Schedule::new([0, 0, 0], dims);
    s.take(Vec3::ZERO, 4, 1);
    s.written = true;
    let far = Vec3::new(7.0, 0.0, 7.0);
    s.take(far, 4, 1);
    assert!(!s.written, "made again from the far corner");
    // Its first batch was the four never solved nearest to the far corner, now solved.
    let mut got: Vec<u32> = s.order[..4].to_vec();
    got.sort_unstable();
    assert_eq!(got, vec![54, 55, 62, 63]);
    // The points solved before come last.
    assert!(s.order[60..].iter().all(|i| [0, 1, 8, 9].contains(i)));
}

#[test]
fn a_scene_swap_makes_every_point_stale_and_never_solved_ones_go_first() {
    let dims = [4, 1, 4];
    let mut s = Schedule::new([0, 0, 0], dims);
    s.take(Vec3::ZERO, 4, 2);
    s.stale_all();
    assert_eq!(s.counts(), [8, 8, 0]);
    s.take(Vec3::ZERO, 4, 1);
    // The first batch is of points never solved, though stale ones are nearer.
    assert!(s.order[..4].iter().all(|i| s.state[*i as usize] == State::Fresh));
    assert_eq!(s.counts(), [4, 8, 4]);
    let stale_first = s.order[8..].iter().position(|i| s.state[*i as usize] == State::Stale);
    assert!(stale_first.is_some());
}

#[test]
fn a_moved_window_keeps_the_states_of_the_places_it_keeps() {
    let dims = [4, 1, 4];
    let mut s = Schedule::new([0, 0, 0], dims);
    s.take(Vec3::ZERO, 16, 1);
    assert_eq!(s.counts(), [0, 0, 16]);
    let m = s.moved([2, 0, 0]);
    assert_eq!(m.counts(), [8, 0, 8], "half kept, half new");
    assert_eq!(m.state[index([2, 0, 0], dims, [3, 0, 0]).unwrap()], State::Fresh);
    assert_eq!(m.state[index([2, 0, 0], dims, [4, 0, 0]).unwrap()], State::Never);
    assert!(m.order.is_empty(), "a pass starts again");
}

/// The exterior's light is taken again once it moved past the step: not for a creep below it, for
/// the sun turned past it, a brighter ambient or another number of directionals; nor for what is
/// the same.
#[test]
fn the_sky_is_taken_again_once_it_moved() {
    let sun = |x: f32, r: f32| Directional { display: V3::new(r, 0.5, 0.4), to_source: V3::new(x, (1.0 - x * x).sqrt(), 0.0) };
    let ambient = V3::new(0.2, 0.2, 0.25);
    let was = [sun(0.6, 0.7)];
    assert!(!sky_moved((ambient, &was), (ambient, &was)));
    assert!(!sky_moved((ambient, &was), (ambient, &[sun(0.6005, 0.7005)])), "a creep below the step");
    assert!(sky_moved((ambient, &was), (ambient, &[sun(0.603, 0.7)])), "the sun turned");
    assert!(sky_moved((ambient, &was), (ambient, &[sun(0.6, 0.71)])), "a brighter sun");
    assert!(sky_moved((ambient, &was), (V3::new(0.2, 0.21, 0.25), &was)), "a brighter ambient");
    assert!(sky_moved((ambient, &was), (ambient, &[])) && sky_moved((ambient, &[]), (ambient, &was)), "night and day");
}
