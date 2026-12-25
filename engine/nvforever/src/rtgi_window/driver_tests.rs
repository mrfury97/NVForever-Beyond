use super::*;
use crate::rtgi_window::collect::WindowShape;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const HERE: Place = Place { cell: 0x000D_A726, travels: 1, game: Some(3) };

fn aids() -> Aids {
    Aids { shape: WindowShape::default(), points: 512, rays: 256, emission_gain: 0.25 }
}

/// Until the flag says so, or a few seconds.
fn until(what: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !what() {
        if start.elapsed() > Duration::from_secs(5) {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

/// A result that counts its drops.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// A job's result finished after its worker was let go (not polled) is dropped on the worker's
/// thread: nothing of it waits in a channel (finding of 2026-11-28: a scene finished after `end()`
/// kept its room and its allowances).
#[test]
fn a_worker_let_go_drops_what_its_job_gives_after() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let (go, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let mut worker: Worker<Counted> = Worker::default();
    let (count, wait, cancelled) = (dropped.clone(), go.clone(), seen.clone());
    worker
        .start(HERE, move |cancel| {
            while !wait.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            cancelled.store(cancel(), Ordering::SeqCst);
            // Finished whatever the cancel says, as a scene's last stage did.
            Counted(count)
        })
        .unwrap();
    worker = Worker::default();
    assert!(!worker.busy());
    go.store(true, Ordering::SeqCst);
    assert!(until(|| dropped.load(Ordering::SeqCst) == 1), "the result was dropped by its own thread");
    assert!(seen.load(Ordering::SeqCst), "the job let go was asked to stop");
}

/// The driver's `let_go_work` (what `end` does first) leaves its workers idle and their jobs asked
/// to stop, whatever they were doing.
#[test]
fn the_driver_lets_its_work_go() {
    let mut d = Driver::new(Link::default(), aids());
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = stopped.clone();
    d.points
        .start(HERE, move |cancel| {
            assert!(until(cancel), "asked to stop");
            flag.store(true, Ordering::SeqCst);
            PointsDone { gen: 1, low: [0; 3], points: Err("cancelled".into()), ms: 0.0 }
        })
        .unwrap();
    assert!(d.points.busy());
    d.let_go_work();
    assert!(!d.points.busy() && !d.scenes.busy() && !d.lamps.busy());
    assert!(until(|| stopped.load(Ordering::SeqCst)), "the points' job stopped");
    assert!(matches!(d.points.poll(Some(HERE)), Polled::Idle), "nothing of it comes back");
}

#[test]
fn a_lamp_scan_packs_only_changes_and_coalesces_to_the_latest_rows() {
    let origin = Vec3::new(90_000.0, 64.0, -80_000.0);
    let point = LampSeen { position: [90_128.0, 96.0, -80_256.0], display: [0.25; 3], range: 512.0, cone: None };
    let spot = LampSeen { position: [90_512.0, 96.0, -80_256.0], cone: Some(([0.0, -1.0, 0.0], 0.25, 0.5)), ..point };
    let initial = vec![point, spot];
    let sample = |scan: &mut LampScan, rows| {
        let (light, rows) = light_of([0.0; 3], rows, Vec::new());
        scan.changed(rows, light, origin)
    };
    let (_, rows) = light_of([0.0; 3], initial.clone(), Vec::new());
    let mut scan = LampScan::new(rows);
    assert!(!sample(&mut scan, vec![spot, point]), "query order does not change the fixture grid");
    assert!(scan.pending.is_none());

    let brighter = LampSeen { display: [0.75; 3], ..point };
    assert!(sample(&mut scan, vec![brighter, spot]));
    assert!(!sample(&mut scan, vec![spot, brighter]));
    let now = Instant::now();
    scan.packing = Some(scan.revision);
    scan.finished(now, false);
    assert!(scan.ready(now).is_none(), "a failed pack is retried after a delay");
    assert!(scan.ready(now + RETRY).is_some(), "stable rows can recover");
    let moved = LampSeen { position: [90_064.0, 128.0, -79_872.0], range: 256.0, cone: Some(([1.0, 0.0, 0.0], 0.5, 0.75)), ..spot };
    assert!(sample(&mut scan, vec![moved]), "one lamp left and another changed its position, range, and cone");
    let waiting = scan.ready(now).expect("a new sample takes priority over retrying the last");
    assert_eq!(scan.revision, 2);
    assert_eq!(waiting.lamps.len(), 1);
    assert_eq!(waiting.lamps[0].position.0, [64.0, 64.0, 128.0]);
    assert_eq!(waiting.lamps[0].range, 256.0);
    assert_eq!(waiting.lamps[0].cone.unwrap().numbers()[..3], [1.0, 0.0, 0.0]);
    scan.packing = Some(scan.revision);
    assert!(sample(&mut scan, Vec::new()), "an empty grid is a change");
    scan.finished(now, true);
    assert!(scan.ready(now).unwrap().lamps.is_empty(), "a completed older pack leaves the newest rows waiting");
    scan.packing = Some(scan.revision);
    assert!(sample(&mut scan, initial), "the fixtures can return");
    scan.finished(now, false);
    assert_eq!(scan.ready(now).unwrap().lamps.len(), 2, "an older pack's failure does not delay the newest rows");
    scan.packing = Some(scan.revision);
    scan.finished(now, true);
    assert!(scan.ready(now).is_none(), "the latest successful pack clears the pending sample");
}

#[test]
fn a_lamp_scan_ignores_tiny_display_drift_but_tracks_cumulative_and_discrete_changes() {
    let origin = Vec3::ZERO;
    let point = LampSeen { position: [128.0, 96.0, -256.0], display: [0.25; 3], range: 512.0, cone: None };
    let bright = LampSeen { position: [512.0, 96.0, -256.0], display: [2.0; 3], range: 512.0, cone: None };
    let sample = |scan: &mut LampScan, rows| {
        let (light, rows) = light_of([0.0; 3], rows, Vec::new());
        scan.changed(rows, light, origin)
    };
    let (_, rows) = light_of([0.0; 3], vec![point, bright], Vec::new());
    let mut scan = LampScan::new(rows);

    assert!(
        !sample(&mut scan, vec![LampSeen { display: [0.253; 3], ..point }, LampSeen { display: [2.02; 3], ..bright }]),
        "tiny display drift stays within perceptual tolerance"
    );
    assert!(!sample(&mut scan, vec![LampSeen { display: [0.256; 3], ..point }, bright]));
    assert!(!sample(&mut scan, vec![LampSeen { display: [0.259; 3], ..point }, bright]));
    assert!(
        sample(&mut scan, vec![LampSeen { display: [0.262; 3], ..point }, bright]),
        "cumulative drift against the packed anchor triggers once past threshold"
    );
    assert!(
        sample(&mut scan, vec![LampSeen { display: [0.262; 3], ..point }, LampSeen { display: [2.05; 3], ..bright }]),
        "relative threshold triggers on bright lamps"
    );

    let dim = LampSeen { display: [0.005; 3], ..point };
    assert!(sample(&mut scan, vec![dim]));
    assert!(sample(&mut scan, vec![LampSeen { display: [0.0; 3], ..dim }]), "turning off always packs");
    assert!(sample(&mut scan, vec![LampSeen { display: [0.001; 3], ..dim }]), "turning on always packs");

    let on = LampSeen { display: [0.001; 3], ..dim };
    assert!(sample(&mut scan, vec![LampSeen { position: [129.0, 96.0, -256.0], ..on }]), "moved lamp always packs");
    let moved = LampSeen { position: [129.0, 96.0, -256.0], ..on };
    assert!(sample(&mut scan, vec![LampSeen { range: 256.0, ..moved }]), "range change always packs");
    let shorter = LampSeen { range: 256.0, ..moved };
    assert!(sample(&mut scan, vec![shorter, bright]), "added lamp always packs");
    assert!(sample(&mut scan, vec![shorter]), "removed lamp always packs");
}

const OTHER: Place = Place { cell: 0x0001_6D71, travels: 1, game: Some(3) };

/// Both writes of the request (the empty texture, a window's) go by one rule: in where there is
/// none, or over an older one of the same visit; never over another visit's, nor over a newer one.
#[test]
fn one_rule_for_every_write_of_the_request() {
    assert!(writes(None, (HERE, EMPTY_REVISION)) && writes(None, (HERE, FIRST)));
    assert!(!writes(Some((OTHER, 2)), (HERE, EMPTY_REVISION)), "the empty texture never over the interior entry's request");
    assert!(!writes(Some((OTHER, 1)), (HERE, FIRST)), "nor a window's");
    assert!(writes(Some((HERE, EMPTY_REVISION)), (HERE, FIRST)), "the window's over its own empty texture");
    assert!(writes(Some((HERE, FIRST)), (HERE, FIRST + 1)), "a recentred window over the last");
    assert!(!writes(Some((HERE, FIRST)), (HERE, EMPTY_REVISION)), "the empty texture never over a solved one of the visit");
    assert!(!writes(Some((HERE, FIRST + 1)), (HERE, FIRST)) && !writes(Some((HERE, FIRST)), (HERE, FIRST)), "nor an older or the same over a newer");
}

/// The driver counts a request its own only in the command that wrote it: refused, its revision
/// and window stay as they were, its points wait and the window pauses; written, they are its.
#[test]
fn the_request_is_the_drivers_only_where_it_was_written() {
    let mut d = Driver::new(Link::default(), aids());
    d.place = Some(HERE);
    d.handed = Some((1, [1, 2, 3]));
    assert_eq!(d.after_write(HERE, (FIRST, [1, 2, 3]), Some(Some((OTHER, 2))), 0.0), Some(false), "refused: its points wait");
    assert_eq!((d.revision, d.published, d.handed), (0, None, None), "nothing of the refused request counted");
    assert!(d.pausing(Instant::now()), "and the window pauses");
    assert_eq!(d.after_write(HERE, (FIRST, [1, 2, 3]), Some(None), 0.0), Some(false), "refused though nothing was there (taken meanwhile)");
    assert_eq!(d.after_write(HERE, (FIRST + 1, [1, 2, 3]), None, 0.0), Some(true), "written: its points handed on");
    assert_eq!((d.revision, d.published), (FIRST + 1, Some([1, 2, 3])));
    assert_eq!(d.after_write(HERE, (FIRST + 2, [9, 2, 3]), None, 0.0), Some(true));
    assert_eq!((d.revision, d.published), (FIRST + 2, Some([9, 2, 3])), "a recentred window's");
    assert_eq!(d.after_write(OTHER, (FIRST + 3, [0; 3]), None, 0.0), None, "of a visit no longer driven: nothing");
    d.stopped = true;
    assert_eq!(d.after_write(HERE, (FIRST + 3, [0; 3]), None, 0.0), None, "nor of one stopped");
    assert_eq!((d.revision, d.published), (FIRST + 2, Some([9, 2, 3])));
}

/// A request taken away pauses the window instead of ending it for the visit: after the pause it
/// starts again, with newer revisions than any of the visit's.
#[test]
fn a_window_whose_request_was_taken_away_starts_again_after_a_pause() {
    let world = World::new();
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let mut d = Driver::new(Link::default(), aids());
    (d.place, d.revision, d.asked, d.published) = (Some(HERE), FIRST, FIRST, Some([0; 3]));
    d.taken_away(&mut Commands::new(&mut queue, &world), HERE);
    assert!(!d.stopped && d.place == Some(HERE), "not stopped: the same visit");
    assert_eq!((d.revision, d.published, d.asked), (0, None, FIRST), "its request let go; the count of those asked kept");
    assert!(d.pausing(Instant::now()), "paused");
    assert!(!d.pausing(Instant::now() + RETRY + Duration::from_millis(1)), "and again after the pause");
    assert!(d.paused.is_none() && !d.pausing(Instant::now()), "a pause over is forgotten");
}

/// In the pause after the request was taken away, the render world has no visit (it drops what
/// is handed on) and points that come in are kept, not handed on: no request is written (#8341).
/// After it, the visit is the render world's again, so the window's next install is taken on.
#[test]
fn a_paused_window_writes_nothing_and_its_visit_comes_back_after() {
    let world = World::new();
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let mut d = Driver::new(Link::default(), aids());
    d.link.lock().visit = Some(HERE);
    (d.place, d.revision, d.asked, d.published) = (Some(HERE), FIRST, FIRST, Some([0; 3]));
    d.taken_away(&mut Commands::new(&mut queue, &world), HERE);
    assert_eq!(d.link.lock().visit, None, "let go in the pause");
    let mut held = bevy::ecs::world::CommandQueue::default();
    hand_on(&mut d, HERE, PointsDone { gen: 1, low: [4, 5, 6], points: Err("made up".into()), ms: 0.0 }, &mut Commands::new(&mut held, &world));
    assert!(held.is_empty(), "nothing written in the pause");
    assert_eq!(d.pending.as_ref().map(|p| (p.gen, p.low)), Some((1, [4, 5, 6])), "kept for after it");
    hand_on(&mut d, HERE, PointsDone { gen: 2, low: [7, 8, 9], points: Err("made up".into()), ms: 0.0 }, &mut Commands::new(&mut held, &world));
    assert_eq!(d.pending.as_ref().map(|p| (p.gen, p.low)), Some((2, [7, 8, 9])), "the newest kept");
    d.paused = None;
    d.resume(HERE);
    assert_eq!(d.link.lock().visit, Some(HERE), "the render world's visit again");
}

/// A visit whose window stopped (the render world's stock light, a kernel not made) stays so;
/// the next visit starts afresh, neither stopped nor paused.
#[test]
fn a_stopped_window_starts_afresh_at_the_next_visit() {
    let world = World::new();
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let mut d = Driver::new(Link::default(), aids());
    (d.place, d.stopped, d.paused) = (Some(HERE), true, Some(Instant::now() + RETRY));
    d.visit(&mut Commands::new(&mut queue, &world), Some(HERE));
    assert!(d.stopped, "the same visit stays stopped");
    d.visit(&mut Commands::new(&mut queue, &world), Some(OTHER));
    assert!(!d.stopped && d.paused.is_none() && d.place == Some(OTHER));
    assert_eq!(d.link.lock().visit, Some(OTHER), "the render world told");
}

/// The cleared window asked for at each recentre is its frame alone: no bytes made, zeroed or read
/// on the main thread (its texture is made zeroed, gpu.rs), its frame checked.
#[test]
fn the_cleared_window_is_its_frame_alone() {
    let shape = WindowShape::default();
    let v = cleared([10, -3, 7], &shape);
    assert!(v.rgba16f_le.is_empty());
    assert_eq!((v.atlas, atlas_bytes(&shape)), ([66, 26, 264], 8 * 66 * 26 * 264));
    let r = RtgiRequest::window_cleared(HERE, FIRST, Arc::new(v.clone()), 0.6, 1.0).expect("its frame");
    assert_eq!((r.place(), r.revision()), (HERE, FIRST));
    let mut given = v.clone();
    given.rgba16f_le = vec![0; 8];
    assert!(RtgiRequest::window_cleared(HERE, FIRST, Arc::new(given), 0.6, 1.0).is_err(), "bytes given");
    let mut off = v.clone();
    off.origin[0] += 1.0;
    assert!(RtgiRequest::window_cleared(HERE, FIRST, Arc::new(off), 0.6, 1.0).is_err(), "an origin off the spacing's multiples");
    let mut atlas = v;
    atlas.atlas[2] -= 1;
    assert!(RtgiRequest::window_cleared(HERE, FIRST, Arc::new(atlas), 0.6, 1.0).is_err(), "an atlas not of its dimensions");
}

/// The openness of the window's bounce: the look's (Faithful 0, Softer 0.5, Pronounced 1); with
/// the look's aid set, the look it asks for; the openness aid wins over both, clamped to 0..1.
#[test]
fn the_bounce_is_as_open_as_the_look_unless_its_aid_says() {
    use crate::rt_settings::Look;
    let none = || None::<String>;
    assert_eq!(Look::ALL.map(|l| open_of(none(), none(), l)), [0.0, 0.5, 1.0], "the looks [design]");
    assert_eq!(open_of(none(), Some("pronounced".into()), Look::Faithful), 1.0, "the look's aid: pronounced");
    assert_eq!(open_of(none(), Some("faithful".into()), Look::Pronounced), 0.0, "the look's aid: else the faithful look");
    assert_eq!(open_of(Some("0.3".into()), Some("pronounced".into()), Look::Softer), 0.3, "the openness aid wins");
    assert_eq!(open_of(Some(" 7 ".into()), none(), Look::Faithful), 1.0, "within 0..1");
    assert_eq!(open_of(Some("-1".into()), none(), Look::Pronounced), 0.0);
    assert_eq!(open_of(Some("wide".into()), none(), Look::Softer), 0.5, "no number: the look's");
}

/// The exterior window, solved and shown, never counts as an active bounce light volume for
/// SSGI's narrowing (#8342): that is for rooms; outdoors SSGI keeps its strength and radius.
#[test]
fn the_window_does_not_narrow_ssgi() {
    let v = cleared([0, 0, 0], &WindowShape::default());
    let shown = RtgiRequest::window_cleared(HERE, FIRST, Arc::new(v), 0.6, 1.0).expect("its frame");
    assert!(!crate::rtgi_volume::is_active(Some(&shown)), "a window at full share");
    assert!(!crate::rtgi_volume::is_active(Some(&RtgiRequest::window_empty(HERE, EMPTY_REVISION))));
}
