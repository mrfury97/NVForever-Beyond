//! The window's work off the frame [design] (#3009 exterior S4): on a worker, a scene (the S1 scene
//! read again and made, the kernel's tables, the room on the device the way the entry builds it, in
//! two submits so that the tables' upload and the build's scratch are never held together) and the
//! points of a window in it (`Points::window`).

use super::collect::{self, Taken, WindowLimits, WindowShape, WindowSummary};
use super::link::{gate, Gpu, Install, LampLight, Link, SceneGpu, SceneRoom, Shared};
use super::schedule::{self, Place as Point};
use crate::rtgi_collect::assemble::{sample_sources, LampSeen, Stop, WINDOW_SAMPLING};
use crate::rtgi_collect::Disk;
use crate::rtgi_volume::Place;
use nvf_rtgi::{Cancel, Directional, LightState, PreparedScene, V3};
use nvf_rtgi_live::{scoped, Budget, Charge, PackedLight, Points, Reservation, Room, Tables};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// [design] How long the worker waits for the GPU's word on a submit, and for the last scene's
/// allowances to go.
const GPU_WAIT: Duration = Duration::from_secs(10);

pub(super) fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// What a scene's job is given.
pub(super) struct SceneJob {
    pub(super) watch_sources: bool,
    pub(super) visit: Place,
    pub(super) gen: u64,
    pub(super) taken: Taken,
    pub(super) disk: Disk,
    pub(super) limits: WindowLimits,
    pub(super) threads: usize,
    pub(super) rays: usize,
    pub(super) shape: WindowShape,
    /// The window wanted as the scene was taken: its points come with the scene.
    pub(super) low: Point,
    /// The scene's own frame: Bevy's world less this place times the spacing (`collect::build`).
    pub(super) origin: Point,
    pub(super) link: Link,
    pub(super) budget: Budget,
}

/// A scene made, on the CPU (for the points of later windows) and on the device.
pub(super) struct SceneDone {
    /// In its own frame, from `origin` (`collect::build`).
    pub(super) scene: Arc<PreparedScene>,
    pub(super) origin: Point,
    pub(super) tables: Arc<Tables>,
    pub(super) gpu: SceneGpu,
    pub(super) summary: WindowSummary,
    pub(super) build_ms: f64,
    pub(super) tables_ms: f64,
    pub(super) waited_ms: f64,
    pub(super) upload_ms: f64,
    pub(super) structures_ms: f64,
    pub(super) charge: Charge,
    pub(super) table_bytes: u64,
    /// The points of the window wanted at the take.
    pub(super) points: PointsDone,
    /// The window's points' box at the take, and the box the shapes and landscape were taken from.
    pub(super) boxes: [crate::rtgi_collect::capture::Bounds; 2],
    /// Its light as taken, for the driver's line.
    pub(super) light: SceneLight,
    pub(super) lamps: Vec<LampSeen>,
}

/// A scene's light as taken (the exterior window's sun, #3009): the ambient and the directionals
/// of that frame (the render world takes them again as they move) and how many lamps.
pub(super) struct SceneLight {
    pub(super) ambient: V3,
    pub(super) directionals: Vec<Directional>,
    pub(super) lamps: usize,
}

/// The points of a window.
pub(super) struct PointsDone {
    pub(super) gen: u64,
    pub(super) low: Point,
    pub(super) points: Result<Points, String>,
    pub(super) ms: f64,
}

/// The scene's job, on the worker.
pub(super) fn scene(job: SceneJob, cancel: Cancel) -> Result<SceneDone, String> {
    let SceneJob { watch_sources, visit, gen, taken, disk, limits, threads, rays, shape, low, origin, link, budget } = job;
    let boxes = [taken.window, taken.gathered];
    let start = Instant::now();
    let window = collect::build(taken, schedule::world_of(origin, shape.spacing), &disk, &limits, threads, cancel).map_err(|e| match e {
        Stop::Refused(why) => format!("the scene: {why}"),
        Stop::Cancelled => "the scene: cancelled".into(),
    })?;
    let build_ms = ms(start.elapsed());
    let start = Instant::now();
    let tables = Tables::until(&window.scene, &nvf_rtgi::directions(rays), cancel).map_err(|e| format!("the tables: {e}"))?;
    let light = pack_lamps(gen, 0, &window.light, cancel).map_err(|e| format!("the light: {e}"))?;
    let seen = SceneLight { ambient: window.light.ambient, directionals: window.light.directionals.clone(), lamps: window.light.lamps.len() };
    let tables_ms = ms(start.elapsed());
    // The last scene's room let go before this one is reserved, so that the most held is one scene:
    // the render world stops solving with it at its next frame (the texture keeps its values).
    let start = Instant::now();
    let (gpu, old, install) = {
        let mut s = link.lock();
        let gpu = s.gpu.clone().ok_or("no device")?;
        let (old, install) = retire_room(&mut s, visit, gen, cancel)?;
        (gpu, old, install)
    };
    drop(install);
    let released = old.as_ref().map(|o| o.released());
    drop(old);
    if let Some(released) = released {
        while released.strong_count() > 0 {
            if cancel() {
                return Err("cancelled while the last scene was let go".into());
            }
            if start.elapsed() > GPU_WAIT {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let waited_ms = ms(start.elapsed());
    let built = on_device(&gpu, &tables, &budget, watch_sources, cancel)?;
    let room = SceneRoom::new(built.room, light, built.held, gpu.queue.clone());
    let points = window_points(&window.scene, origin, &tables, &shape, gen, low, cancel);
    // Cancelled during the points (the visit ended): nothing finished is handed on; the room is let
    // go here, under the gate (its drop).
    if cancel() {
        return Err("cancelled after the points".into());
    }
    Ok(SceneDone {
        scene: Arc::new(window.scene),
        origin,
        tables: Arc::new(tables),
        gpu: Arc::new(room),
        summary: window.summary,
        build_ms,
        tables_ms,
        waited_ms,
        upload_ms: built.upload_ms,
        structures_ms: built.structures_ms,
        charge: built.charge,
        table_bytes: built.table_bytes,
        points,
        boxes,
        light: seen,
        lamps: window.lamps,
    })
}

/// Re-integrate only the chosen glow cards. Their positions use the installed scene's origin.
pub(super) fn emission(seen: crate::rtgi_collect::assemble::Observed, disk: Disk, origin: V3, cancel: Cancel) -> Result<nvf_rtgi_live::WindowEmission, String> {
    let mut samples = sample_sources(&seen, &disk, WINDOW_SAMPLING, cancel).map_err(|why| format!("{why:?}"))?;
    collect::local_emission_samples(&mut samples, origin);
    nvf_rtgi_live::WindowEmission::pack(&samples)
}

/// A worker can finish its CPU work after the driver ended its visit. Check ownership while
/// holding the same lock used to publish the retirement, before taking any shared objects.
fn retire_room(shared: &mut Shared, visit: Place, gen: u64, cancel: Cancel) -> Result<(Option<SceneGpu>, Option<Install>), String> {
    if cancel() || shared.visit != Some(visit) || gen < shared.retire_below || shared.scene.as_ref().is_some_and(|scene| scene.gen >= gen) {
        return Err("the scene no longer belongs to this visit and generation".into());
    }
    shared.retire_below = gen;
    shared.lamps = None;
    shared.emission = None;
    Ok((shared.scene.take(), shared.install.take()))
}

#[cfg(test)]
#[test]
fn stale_scene_jobs_cannot_retire_a_live_visit() {
    let visit = Place { cell: 1, travels: 2, game: Some(3) };
    let other_visit = Place { travels: 1, ..visit };
    let mut shared = Shared { visit: Some(visit), retire_below: 5, ..Shared::default() };

    assert!(retire_room(&mut shared, other_visit, 6, &|| false).is_err());
    assert!(retire_room(&mut shared, visit, 4, &|| false).is_err());
    assert!(retire_room(&mut shared, visit, 6, &|| true).is_err());
    assert_eq!(shared.retire_below, 5);

    assert!(retire_room(&mut shared, visit, 5, &|| false).is_ok(), "the first job after a visit reset can equal the watermark");
    assert!(retire_room(&mut shared, visit, 6, &|| false).is_ok());
    assert_eq!(shared.retire_below, 6);
}

pub(super) fn pack_lamps(gen: u64, revision: u64, light: &LightState, cancel: Cancel) -> Result<LampLight, String> {
    let packed = PackedLight::until(light, cancel)?;
    let display_sum = light.lamps.iter().map(|lamp| lamp.display.max_abs()).sum();
    Ok(LampLight { gen, revision, packed, display_sum })
}

/// The points of the window from `low` (Bevy's world) in a scene made in the frame of `origin`
/// (`collect::build`): every place of it, in their numbers' order (schedule.rs `places`), with the
/// triangles near each. They are laid out in that frame, `origin` taken off every place and off
/// `low`: a point's position is then (place - origin) x spacing, exact, and its texel (place - low
/// + 1) the same as in Bevy's world, so the texture is addressed as the shader reads it.
pub(super) fn window_points(scene: &PreparedScene, origin: Point, tables: &Tables, shape: &WindowShape, gen: u64, low: Point, cancel: Cancel) -> PointsDone {
    let start = Instant::now();
    let less = |p: Point| -> Point { std::array::from_fn(|k| p[k] - origin[k]) };
    let places: Vec<Point> = schedule::places(low, shape.points).into_iter().map(less).collect();
    let points = Points::window(shape.spacing, less(low), shape.points, &places, scene, tables, cancel).map_err(|e| format!("the points: {e}"));
    PointsDone { gen, low, points, ms: ms(start.elapsed()) }
}

/// A room on the device, and what it took.
struct Built {
    room: Room,
    held: Arc<[Reservation; 2]>,
    charge: Charge,
    table_bytes: u64,
    upload_ms: f64,
    structures_ms: f64,
}

/// A room not handed on yet: dropped under the gate on every way out.
struct Gated(Option<Room>);

impl Drop for Gated {
    fn drop(&mut self) {
        let _gate = gate();
        drop(self.0.take());
    }
}

/// Until the queue's word, the cancel or [`GPU_WAIT`].
fn wait(done: &mpsc::Receiver<()>, cancel: Cancel, what: &str) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match done.recv_timeout(Duration::from_millis(2)) {
            Ok(()) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => return Err(format!("{what}: {e}")),
        }
        if cancel() {
            return Err(format!("{what}: cancelled"));
        }
        if start.elapsed() > GPU_WAIT {
            return Err(format!("{what}: no word from the GPU in {} s", GPU_WAIT.as_secs()));
        }
    }
}

/// The room on the device as the entry builds it (nvf-rtgi-live entry/gpu.rs `build`): the
/// structures and the tables reserved and the build's scratch checked first; the tables made and
/// their upload submitted alone, its reservation let go by the queue once that submission is done,
/// which is waited for; then the scratch reserved and the build submitted, waited for too. Each
/// submitted part's allowances stay with the queue until it is done, also on a way out.
fn on_device(gpu: &Gpu, tables: &Tables, budget: &Budget, watch_sources: bool, cancel: Cancel) -> Result<Built, String> {
    let _inside = nvf_play::waits::RT_WINDOW.enter();
    let refused = |e: nvf_rtgi_live::Refusal| e.to_string();
    let charge = {
        let _gate = gate();
        nvf_rtgi_live::room_charge(&gpu.device, tables)
    };
    // As the entry: an empty texel table still takes a 16-byte binding (counted always).
    let table_bytes = tables.bytes() + 16 + if watch_sources { nvf_rtgi_live::WindowEmission::spare_bytes(tables) } else { 0 };
    let kept = budget.reserve("window structures", charge.kept).map_err(refused)?;
    let held = Arc::new([kept, budget.reserve("window tables", table_bytes).map_err(refused)?]);
    budget.check("window build scratch", charge.scratch).map_err(refused)?;
    let upload = budget.reserve("window table upload", table_bytes).map_err(refused)?;
    let start = Instant::now();
    let (sent, done) = mpsc::channel();
    let room = {
        let _gate = gate();
        let uploaded = (held.clone(), upload);
        let make_room = if watch_sources { Room::window } else { Room::new };
        let made = make_room(&gpu.device, tables).and_then(|room| scoped(&gpu.device, "the window's upload", || gpu.queue.submit([])).map(|_| room));
        gpu.queue.on_submitted_work_done(move || {
            drop(uploaded);
            let _ = sent.send(());
        });
        Gated(Some(made.map_err(|e| format!("the room: {e}"))?))
    };
    wait(&done, cancel, "the tables' upload")?;
    let upload_ms = ms(start.elapsed());
    let start = Instant::now();
    let scratch = budget.reserve("window build scratch", charge.scratch).map_err(refused)?;
    let (sent, built) = mpsc::channel();
    {
        let _gate = gate();
        let building = (held.clone(), scratch);
        let r = room.0.as_ref().expect("made");
        let submitted = scoped(&gpu.device, "the window's structures", || {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_window_build") });
            r.record_build(&mut encoder);
            gpu.queue.submit([encoder.finish()])
        });
        gpu.queue.on_submitted_work_done(move || {
            drop(building);
            let _ = sent.send(());
        });
        submitted.map_err(|e| format!("the structures: {e}"))?;
    }
    wait(&built, cancel, "the structures' build")?;
    let structures_ms = ms(start.elapsed());
    let mut room = room;
    Ok(Built { room: room.0.take().expect("made"), held, charge, table_bytes, upload_ms, structures_ms })
}
